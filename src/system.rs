use crate::embedded_license::EmbeddedLicense;
use crate::{Error, FontInfo, Origin, Result, SearchQuery, sha256, take_search_match};
use sofel_font::{
    inspect::FontInspection,
    read::{
        name::{Name, TAG},
        sfnt::{FontFile, Sfnt},
    },
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

mod index;

#[derive(Clone, Copy)]
pub(crate) enum IndexUse<'a> {
    Disabled,
    Reuse(&'a Path),
    Refresh(&'a Path),
}

impl<'a> IndexUse<'a> {
    pub(crate) fn from_path(path: Option<&'a Path>, refresh: bool) -> Self {
        match (path, refresh) {
            (None, _) => Self::Disabled,
            (Some(path), false) => Self::Reuse(path),
            (Some(path), true) => Self::Refresh(path),
        }
    }

    fn path(self) -> Option<&'a Path> {
        match self {
            Self::Disabled => None,
            Self::Reuse(path) | Self::Refresh(path) => Some(path),
        }
    }
}

pub(crate) fn visit_fonts(
    paths: Vec<PathBuf>,
    index_use: IndexUse<'_>,
    query: &SearchQuery,
    include_text: bool,
    range: Range<usize>,
    visit: impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    visit_selected(
        paths,
        index_use,
        Selection {
            query,
            id: None,
            range,
        },
        include_text,
        visit,
    )
}

pub(crate) fn font(
    id: &str,
    include_text: bool,
    index_path: Option<&Path>,
) -> Result<Option<(FontInfo, EmbeddedLicense)>> {
    find_font(platform_paths()?, index_path, id, include_text)
}

fn find_font(
    paths: Vec<PathBuf>,
    index_path: Option<&Path>,
    id: &str,
    include_text: bool,
) -> Result<Option<(FontInfo, EmbeddedLicense)>> {
    let mut found = None;
    visit_selected(
        paths,
        IndexUse::from_path(index_path, false),
        Selection {
            query: &SearchQuery::new(None, Some(Origin::System)),
            id: Some(id),
            range: 0..1,
        },
        include_text,
        |font, license| {
            found = Some((font, license));
            Ok(())
        },
    )?;
    Ok(found)
}

pub(crate) fn clear_index(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(())
        }
        result => Ok(result?),
    }
}

struct Selection<'a> {
    query: &'a SearchQuery,
    id: Option<&'a str>,
    range: Range<usize>,
}

impl Selection<'_> {
    fn take(&mut self, font: &FontInfo) -> bool {
        self.query.matches(font)
            && self.id.is_none_or(|id| id == font.id)
            && take_search_match(&mut self.range)
    }
}

fn visit_selected(
    paths: Vec<PathBuf>,
    index_use: IndexUse<'_>,
    selection: Selection<'_>,
    include_text: bool,
    visit: impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    visit_selected_with_workers(paths, index_use, selection, include_text, workers, visit)
}

enum PreparedItem {
    #[cfg_attr(not(unix), allow(dead_code))]
    Duplicate {
        key: Option<String>,
    },
    CachedHit {
        path: PathBuf,
        key: String,
    },
    NeedsLoad {
        path: PathBuf,
        key: Option<String>,
        normalized: bool,
    },
}

enum LoadedItem {
    Indexed {
        entry: index::Entry,
        bytes: Option<Vec<u8>>,
    },
    Unindexed {
        bytes: Option<(Vec<u8>, String)>,
    },
}

impl PreparedItem {
    fn load(&self, has_index: bool, include_text: bool) -> LoadedItem {
        let Self::NeedsLoad {
            path, normalized, ..
        } = self
        else {
            unreachable!("only NeedsLoad items are loaded");
        };
        let Ok(mut file) = fs::File::open(path) else {
            return LoadedItem::Unindexed { bytes: None };
        };
        let Ok(metadata) = file.metadata() else {
            return LoadedItem::Unindexed { bytes: None };
        };
        if !metadata.is_file() {
            return LoadedItem::Unindexed { bytes: None };
        }
        let stamp = (has_index && *normalized)
            .then(|| index::Stamp::of(&metadata))
            .flatten();
        let Some((bytes, digest)) = read_open_font_file(&mut file, metadata.len()) else {
            return LoadedItem::Unindexed { bytes: None };
        };
        if let Some(stamp) = stamp
            && let Some(entry) = inspect_for_index(stamp, &bytes, digest.clone())
        {
            return LoadedItem::Indexed {
                entry,
                bytes: include_text.then_some(bytes),
            };
        }
        let valid = (FontInspection::new(&bytes).is_ok() && FontFile::new(&bytes).is_ok())
            .then_some((bytes, digest));
        LoadedItem::Unindexed { bytes: valid }
    }
}

fn load_batch_parallel(
    items: &[PreparedItem],
    batch: &[usize],
    workers: usize,
    has_index: bool,
    include_text: bool,
) -> Vec<(usize, LoadedItem)> {
    let worker_count = workers.min(batch.len()).max(1);
    if worker_count <= 1 {
        return batch
            .iter()
            .map(|&idx| (idx, items[idx].load(has_index, include_text)))
            .collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<LoadedItem>>> =
        (0..batch.len()).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    let pos = next.fetch_add(1, Ordering::Relaxed);
                    if pos >= batch.len() {
                        break;
                    }
                    let loaded = items[batch[pos]].load(has_index, include_text);
                    *slots[pos].lock().unwrap() = Some(loaded);
                }
            });
        }
    });
    batch
        .iter()
        .copied()
        .zip(
            slots
                .into_iter()
                .map(|slot| slot.into_inner().unwrap().unwrap()),
        )
        .collect()
}

fn visit_selected_with_workers(
    paths: Vec<PathBuf>,
    index_use: IndexUse<'_>,
    mut selection: Selection<'_>,
    include_text: bool,
    workers: usize,
    mut visit: impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    if selection.range.is_empty() {
        return Ok(());
    }
    let paths: BTreeMap<_, _> = paths
        .into_iter()
        .map(|path| match fs::canonicalize(&path) {
            Ok(path) => (path, true),
            Err(_) => (path, false),
        })
        .collect();
    let index_path = index_use.path();
    let mut updated = index_path.map(index::read);
    let mut changed = false;
    if let Some(updated) = &mut updated {
        let listed: BTreeSet<_> = paths.keys().map(|path| index::path_key(path)).collect();
        let previous_len = updated.len();
        updated.retain(|key, _| listed.contains(key));
        changed = updated.len() != previous_len;
    }

    #[cfg(unix)]
    let mut files = BTreeSet::new();
    let mut items = Vec::with_capacity(paths.len());
    let mut needs_load_count = 0usize;
    for (path, normalized) in paths {
        let metadata = fs::metadata(&path).ok().filter(fs::Metadata::is_file);
        let key = index_path.map(|_| index::path_key(&path));
        #[cfg(unix)]
        if let Some(metadata) = &metadata {
            use std::os::unix::fs::MetadataExt;
            if !files.insert((metadata.dev(), metadata.ino())) {
                items.push(PreparedItem::Duplicate { key });
                continue;
            }
        }

        if let (Some(updated_map), Some(key)) = (&updated, &key) {
            let stamp = metadata
                .as_ref()
                .filter(|_| normalized)
                .and_then(index::Stamp::of);
            if matches!(index_use, IndexUse::Reuse(_))
                && updated_map
                    .get(key)
                    .is_some_and(|entry| stamp.as_ref().is_some_and(|stamp| entry.matches(stamp)))
            {
                items.push(PreparedItem::CachedHit {
                    path,
                    key: key.clone(),
                });
                continue;
            }
            needs_load_count += 1;
            items.push(PreparedItem::NeedsLoad {
                path,
                key: Some(key.clone()),
                normalized,
            });
        } else {
            needs_load_count += 1;
            items.push(PreparedItem::NeedsLoad {
                path,
                key: None,
                normalized,
            });
        }
    }

    let parallel =
        workers > 1 && (matches!(index_use, IndexUse::Refresh(_)) || needs_load_count > 2);
    let batch_limit = if !parallel {
        1
    } else if selection.range.end == usize::MAX && !include_text {
        usize::MAX
    } else {
        workers.saturating_mul(4).max(4)
    };
    let mut loaded_slots: Vec<Option<LoadedItem>> = (0..items.len()).map(|_| None).collect();

    for idx in 0..items.len() {
        match &items[idx] {
            PreparedItem::Duplicate { key } => {
                if let (Some(updated_map), Some(key)) = (&mut updated, key) {
                    changed |= updated_map.remove(key).is_some();
                }
                continue;
            }
            PreparedItem::CachedHit { path, key } => {
                if let Some(entry) = updated.as_ref().and_then(|map| map.get(key)) {
                    visit_indexed(path, entry, None, &mut selection, include_text, &mut visit)?;
                }
            }
            PreparedItem::NeedsLoad { path, key, .. } => {
                if loaded_slots[idx].is_none() {
                    let has_index = updated.is_some();
                    if batch_limit == 1 {
                        loaded_slots[idx] = Some(items[idx].load(has_index, include_text));
                    } else {
                        let batch: Vec<usize> = (idx..items.len())
                            .filter(|&i| {
                                matches!(items[i], PreparedItem::NeedsLoad { .. })
                                    && loaded_slots[i].is_none()
                            })
                            .take(batch_limit)
                            .collect();
                        for (slot_idx, loaded) in
                            load_batch_parallel(&items, &batch, workers, has_index, include_text)
                        {
                            loaded_slots[slot_idx] = Some(loaded);
                        }
                    }
                }
                let loaded = loaded_slots[idx].take().unwrap();
                match loaded {
                    LoadedItem::Indexed { entry, bytes } => {
                        visit_indexed(
                            path,
                            &entry,
                            bytes.as_deref(),
                            &mut selection,
                            include_text,
                            &mut visit,
                        )?;
                        if let (Some(updated_map), Some(key)) = (&mut updated, key) {
                            // Recheck before publishing a stamp for the bytes that were read.
                            let still_matches = fs::metadata(path)
                                .ok()
                                .and_then(|metadata| index::Stamp::of(&metadata))
                                .is_some_and(|stamp| entry.matches(&stamp));
                            if !still_matches {
                                changed |= updated_map.remove(key).is_some();
                            } else if updated_map.get(key) != Some(&entry) {
                                updated_map.insert(key.clone(), entry);
                                changed = true;
                            }
                        }
                    }
                    LoadedItem::Unindexed { bytes } => {
                        if let (Some(updated_map), Some(key)) = (&mut updated, key) {
                            changed |= updated_map.remove(key).is_some();
                        }
                        let loaded_ref = bytes
                            .as_ref()
                            .map(|(data, digest)| (data.as_slice(), digest.as_str()));
                        visit_unindexed(
                            path,
                            loaded_ref,
                            &mut selection,
                            include_text,
                            &mut visit,
                        )?;
                    }
                }
            }
        }
        if selection.range.end == 0 {
            break;
        }
    }

    if changed && let (Some(path), Some(updated)) = (index_path, updated) {
        // A read-only cache must not change the result.
        let _ = index::write(path, updated);
    }
    Ok(())
}

const MAX_FONT_FILE_BYTES: usize = 512 * 1024 * 1024;

fn read_open_font_file(file: &mut fs::File, len: u64) -> Option<(Vec<u8>, String)> {
    read_font_reader(file, len, MAX_FONT_FILE_BYTES)
}

fn read_font_reader<R: std::io::Read>(
    reader: &mut R,
    len: u64,
    max_bytes: usize,
) -> Option<(Vec<u8>, String)> {
    let initial_len = usize::try_from(len).ok()?;
    if initial_len > max_bytes {
        return None;
    }
    let mut bytes = vec![0u8; initial_len];
    let mut filled = 0usize;
    let mut hash = sha256::Sha256::new();
    loop {
        if filled == bytes.len() {
            let mut probe = [0u8; 1];
            match std::io::Read::read(reader, &mut probe) {
                Ok(0) => {
                    bytes.truncate(filled);
                    return Some((bytes, sha256::hex(hash.finalize())));
                }
                Ok(_) => {
                    if filled >= max_bytes {
                        return None;
                    }
                    let next_len = bytes
                        .len()
                        .saturating_add(sha256::STREAM_BUFFER_SIZE)
                        .min(max_bytes);
                    bytes.resize(next_len, 0);
                    bytes[filled] = probe[0];
                    hash.update(probe);
                    filled += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
            continue;
        }

        match std::io::Read::read(reader, &mut bytes[filled..]) {
            Ok(0) => {
                bytes.truncate(filled);
                return Some((bytes, sha256::hex(hash.finalize())));
            }
            Ok(n) => {
                hash.update(&bytes[filled..filled + n]);
                filled += n;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

fn read_font_file(path: &Path) -> Option<(Vec<u8>, String)> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok().map_or(0, |metadata| metadata.len());
    read_open_font_file(&mut file, len)
}

fn sfnt(file: FontFile<'_>, face: u32) -> Option<Sfnt<'_>> {
    match file {
        FontFile::Sfnt(sfnt) => Some(sfnt),
        FontFile::Collection(collection) => collection.font(face).ok(),
        FontFile::Dfont(_) => None,
    }
}

fn inspect_for_index(stamp: index::Stamp, bytes: &[u8], sha256: String) -> Option<index::Entry> {
    let inspection = FontInspection::new(bytes).ok()?;
    let file = FontFile::new(bytes).ok()?;
    let faces: Vec<_> = (0..inspection.face_count())
        .map(|face| {
            let sfnt = sfnt(file, face);
            index::Face {
                labels: names(sfnt),
                available: sfnt.is_some(),
                license: EmbeddedLicense::inspect(&inspection, bytes, face, false).into(),
            }
        })
        .collect();
    if !faces.iter().any(|face| face.available) {
        return None;
    }
    Some(index::Entry {
        stamp,
        sha256,
        faces,
    })
}

fn visit_indexed(
    path: &Path,
    entry: &index::Entry,
    read_bytes: Option<&[u8]>,
    selection: &mut Selection<'_>,
    include_text: bool,
    visit: &mut impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    let mut loaded_bytes = None;
    for (face, metadata) in entry.faces.iter().enumerate() {
        let face = face as u32;
        let mut font = row(path, face, metadata.labels.clone(), metadata.available);
        font.id = identity(path, &entry.sha256, face);
        if !selection.take(&font) {
            continue;
        }
        font.sha256.clone_from(&entry.sha256);
        let mut license = EmbeddedLicense::from(&metadata.license);
        if include_text {
            let bytes = read_bytes.or_else(|| {
                loaded_bytes
                    .get_or_insert_with(|| {
                        read_font_file(path)
                            .filter(|(_, digest)| digest == &entry.sha256)
                            .map(|(bytes, _)| bytes)
                    })
                    .as_deref()
            });
            if let Some(bytes) = bytes {
                let with_text = EmbeddedLicense::from_bytes(bytes, face, true);
                license.description = with_text.description;
                license.copyright = with_text.copyright;
            }
        }
        visit_with_license(font, license, visit)?;
        if selection.range.end == 0 {
            break;
        }
    }
    Ok(())
}

fn visit_unindexed(
    path: &Path,
    loaded: Option<(&[u8], &str)>,
    selection: &mut Selection<'_>,
    include_text: bool,
    visit: &mut impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    let parsed = loaded.and_then(|(bytes, digest)| {
        Some((
            bytes,
            digest,
            FontInspection::new(bytes).ok()?,
            FontFile::new(bytes).ok()?,
        ))
    });
    let Some((bytes, digest, inspection, file)) = parsed else {
        let mut font = row(path, 0, [None, None, None], false);
        font.id = identity(path, "", 0);
        if selection.take(&font) {
            visit(font, EmbeddedLicense::unreadable())?;
        }
        return Ok(());
    };
    for face in 0..inspection.face_count() {
        let mut id = String::new();
        if let Some(expected) = selection.id {
            id = identity(path, digest, face);
            if id != expected {
                continue;
            }
        }
        let sfnt = sfnt(file, face);
        let mut font = row(path, face, names(sfnt), sfnt.is_some());
        font.id = id;
        if !selection.take(&font) {
            continue;
        }
        font.sha256 = digest.to_owned();
        if font.id.is_empty() {
            font.id = identity(path, &font.sha256, face);
        }
        visit_with_license(
            font,
            EmbeddedLicense::inspect(&inspection, bytes, face, include_text),
            visit,
        )?;
        if selection.range.end == 0 {
            break;
        }
    }
    Ok(())
}

fn visit_with_license(
    font: FontInfo,
    license: EmbeddedLicense,
    visit: &mut impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    #[cfg(target_os = "linux")]
    let doc_root = Some(Path::new("/usr/share/doc"));
    #[cfg(not(target_os = "linux"))]
    let doc_root: Option<&Path> = None;
    visit_with_license_in(font, license, doc_root, visit)
}

fn visit_with_license_in(
    mut font: FontInfo,
    mut license: EmbeddedLicense,
    doc_root: Option<&Path>,
    visit: &mut impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    font.license_kind = license.kind;
    font.license_unconfirmed = license.kind.is_none();
    if let Some(root) = doc_root {
        supplement_from_dep5(&mut font, &mut license, root);
    }
    visit(font, license)
}

pub(crate) fn supplement_from_dep5(
    font: &mut FontInfo,
    license: &mut EmbeddedLicense,
    doc_root: &Path,
) {
    use crate::embedded_license::LicenseStatus;
    if license.kind.is_some()
        || !matches!(
            license.status,
            LicenseStatus::Missing | LicenseStatus::Incomplete
        )
    {
        return;
    }
    let Some((kind, copyright_path, digest)) = find_dep5_license(&font.path, doc_root) else {
        return;
    };
    font.licenses.push(crate::LicenseDocument {
        path: copyright_path,
        sha256: digest,
        role: crate::DocumentRole::License,
    });
    font.license_kind = Some(kind);
    font.license_unconfirmed = false;
    license.kind = Some(kind);
    license.status = LicenseStatus::Verified;
}

fn find_dep5_license(
    font_path: &Path,
    doc_root: &Path,
) -> Option<(crate::LicenseKind, PathBuf, String)> {
    let dir_hints = font_package_hints(font_path);
    let mut candidate_paths = Vec::new();
    for hint in &dir_hints {
        for pkg in [
            hint.clone(),
            format!("fonts-{hint}"),
            format!("ttf-{hint}"),
            format!("otf-{hint}"),
        ] {
            let path = doc_root.join(&pkg).join("copyright");
            if path.is_file() && !candidate_paths.contains(&path) {
                candidate_paths.push(path);
            }
        }
    }
    let mut matches = Vec::new();
    for path in &candidate_paths {
        if let Some(found) = check_dep5_file(path, font_path, false) {
            matches.push(found);
        }
    }
    if matches.is_empty()
        && let Ok(entries) = fs::read_dir(doc_root)
    {
        let mut extra_paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path().join("copyright"))
            .filter(|path| path.is_file() && !candidate_paths.contains(path))
            .collect();
        extra_paths.sort();
        for path in extra_paths {
            let pkg_name = path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("");
            let is_hinted = dir_hints.iter().any(|hint| {
                pkg_name == hint
                    || pkg_name.strip_prefix("fonts-") == Some(hint.as_str())
                    || pkg_name.strip_prefix("ttf-") == Some(hint.as_str())
                    || pkg_name.strip_prefix("otf-") == Some(hint.as_str())
            });
            if let Some(found) = check_dep5_file(&path, font_path, !is_hinted) {
                matches.push(found);
            }
        }
    }
    let first = matches.first()?;
    if matches.iter().all(|(kind, _, _)| *kind == first.0) {
        Some(first.clone())
    } else {
        None
    }
}

fn check_dep5_file(
    copyright_path: &Path,
    font_path: &Path,
    require_specific: bool,
) -> Option<(crate::LicenseKind, PathBuf, String)> {
    let bytes = fs::read(copyright_path).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let kind = parse_dep5_for_font(text, font_path, require_specific)?;
    Some((kind, copyright_path.to_path_buf(), sha256(&bytes)))
}

fn font_package_hints(font_path: &Path) -> Vec<String> {
    let mut hints = Vec::new();
    let mut current = font_path.parent();
    while let Some(dir) = current {
        if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if !matches!(
                lower.as_str(),
                "fonts" | "truetype" | "opentype" | "type1" | "share" | "usr" | "local"
            ) && !hints.contains(&lower)
            {
                hints.push(lower);
            }
        }
        current = dir.parent();
    }
    hints
}

pub(crate) fn parse_dep5_for_font(
    text: &str,
    font_path: &Path,
    require_specific: bool,
) -> Option<crate::LicenseKind> {
    let paragraphs = dep5_paragraphs(text);
    let header = paragraphs.first()?;
    if !dep5_field(header, "format").is_some_and(|format| format.contains("copyright-format/1.0")) {
        return None;
    }
    let mut matched_license: Option<&str> = None;
    for paragraph in &paragraphs[1..] {
        let Some(files) = dep5_field(paragraph, "files") else {
            continue;
        };
        if dep5_files_match(files, font_path, require_specific) {
            matched_license = dep5_field(paragraph, "license");
        }
    }
    let license_field = matched_license?;
    let short_name = license_field.lines().next()?.trim();
    crate::license::kind_from_spdx(short_name)
}

fn dep5_paragraphs(text: &str) -> Vec<Vec<(String, String)>> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
        } else if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = current.last_mut() {
                value.push('\n');
                value.push_str(&line[1..]);
            }
        } else if let Some((key, value)) = line.split_once(':') {
            current.push((key.trim().to_owned(), value.trim().to_owned()));
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
}

fn dep5_field<'a>(paragraph: &'a [(String, String)], key: &str) -> Option<&'a str> {
    paragraph
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

fn dep5_files_match(files: &str, font_path: &Path, require_specific: bool) -> bool {
    let file_name = font_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let path_str = font_path.to_string_lossy();
    let trimmed_path = path_str.trim_start_matches('/');
    let mut suffixes = vec![trimmed_path];
    for (idx, ch) in trimmed_path.char_indices() {
        if ch == '/' {
            suffixes.push(&trimmed_path[idx + 1..]);
        }
    }
    files.split_whitespace().any(|pattern| {
        if pattern.starts_with("debian/") {
            return false;
        }
        if require_specific && (file_name.is_empty() || !pattern.contains(file_name)) {
            return false;
        }
        glob_match(pattern, file_name) || suffixes.iter().any(|suffix| glob_match(pattern, suffix))
    })
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star_p, mut star_t) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn identity(path: &Path, file_digest: &str, face: u32) -> String {
    let mut digest = crate::sha256::Sha256::new();
    digest.update(path.as_os_str().as_encoded_bytes());
    digest.update(b"\0");
    digest.update(file_digest.as_bytes());
    digest.update(face.to_be_bytes());
    format!("system-{}", crate::sha256::hex(digest.finalize()))
}

fn names(sfnt: Option<Sfnt<'_>>) -> [Option<String>; 3] {
    let Some(table) = sfnt
        .and_then(|sfnt| sfnt.table(TAG))
        .and_then(|table| Name::new(table).ok())
    else {
        return [None, None, None];
    };
    let select = |ids: &[u16]| {
        ids.iter().find_map(|id| {
            table
                .records()
                .filter(|record| record.name_id == *id)
                .filter_map(|record| {
                    let text: String = table.decode_record(&record).ok()?.collect();
                    (!text.trim().is_empty()).then_some((record.language_id == 0x0409, text))
                })
                .max_by_key(|(english, _)| *english)
                .map(|(_, text)| text)
        })
    };
    [select(&[16, 1, 4]), select(&[17, 2]), select(&[5])]
}

fn row(path: &Path, face: u32, labels: [Option<String>; 3], available: bool) -> FontInfo {
    let [family, style, version] = labels;
    FontInfo {
        id: String::new(),
        origin: Origin::System,
        family: family.unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        }),
        style: style.unwrap_or_default(),
        version,
        source: Some("system".into()),
        source_url: None,
        path: path.into(),
        face,
        sha256: String::new(),
        licenses: Vec::new(),
        license_kind: None,
        license_unconfirmed: true,
        available,
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn is_macos_bundled(path: &Path) -> bool {
    is_bundled_file(path, Path::new("/System/Library/Fonts"))
}

#[cfg(target_os = "macos")]
fn is_bundled_file(path: &Path, root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(real_path) = fs::canonicalize(path) else {
        return false;
    };
    if !real_path.starts_with(root) {
        return false;
    }
    let (Ok(file), Ok(directory)) = (fs::metadata(real_path), fs::metadata(root)) else {
        return false;
    };
    file.is_file() && directory.is_dir() && file.dev() == directory.dev()
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn is_macos_bundled(_path: &Path) -> bool {
    false
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn unavailable(message: impl Into<String>) -> Error {
    Error::new("system_fonts_unavailable", message)
}

#[cfg(target_os = "macos")]
pub(crate) fn platform_paths() -> Result<Vec<PathBuf>> {
    use core_foundation::{
        array::{CFArray, CFArrayRef},
        base::TCFType,
        url::CFURL,
    };

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        fn CTFontManagerCopyAvailableFontURLs() -> CFArrayRef;
    }

    // Core Text returns an owned CFArray containing CFURLs. Balance its retain
    // count through CFArray and keep the URL references inside the array's life.
    let urls = unsafe { CTFontManagerCopyAvailableFontURLs() };
    if urls.is_null() {
        return Err(unavailable("Core Text could not list available fonts."));
    }
    let urls: CFArray<CFURL> = unsafe { CFArray::wrap_under_create_rule(urls) };
    Ok(urls.iter().filter_map(|url| url.to_path()).collect())
}

#[cfg(target_os = "linux")]
pub(crate) fn platform_paths() -> Result<Vec<PathBuf>> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt, process::Command};
    let output = Command::new("fc-list")
        .args(["--format", r"%{file}\n"])
        .output()
        .map_err(|error| {
            unavailable(format!(
                "Fontconfig could not list available fonts: {error}"
            ))
        })?;
    if !output.status.success() {
        return Err(unavailable(format!(
            "Fontconfig could not list available fonts: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(OsString::from_vec(path.to_vec())))
        .filter(|path| path.is_absolute())
        .collect())
}

#[cfg(target_os = "windows")]
pub(crate) fn platform_paths() -> Result<Vec<PathBuf>> {
    let windir = std::env::var_os("WINDIR").filter(|value| !value.is_empty());
    let local_app_data = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty());
    Ok(collect_windows_font_paths(
        windir.as_deref(),
        local_app_data.as_deref(),
    ))
}

#[cfg(any(target_os = "windows", test))]
fn collect_windows_font_paths(
    windir: Option<&std::ffi::OsStr>,
    local_app_data: Option<&std::ffi::OsStr>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let system_root = windir
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts");
    roots.push(system_root);
    if let Some(local) = local_app_data.filter(|value| !value.is_empty()) {
        roots.push(
            Path::new(local)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }
    let mut paths = Vec::new();
    for root in roots {
        collect_windows_font_files(&root, 0, &mut paths);
    }
    paths.sort();
    paths
}

#[cfg(any(target_os = "windows", test))]
fn collect_windows_font_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    const MAX_DEPTH: usize = 8;
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            collect_windows_font_files(&path, depth + 1, out);
        } else if file_type.is_file() && is_windows_font_extension(&path) {
            out.push(path);
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn is_windows_font_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("ttf")
                || ext.eq_ignore_ascii_case("otf")
                || ext.eq_ignore_ascii_case("ttc")
                || ext.eq_ignore_ascii_case("otc")
        })
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn platform_paths() -> Result<Vec<PathBuf>> {
    Err(unavailable(
        "System font enumeration is unavailable on this platform.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LicenseKind, LicenseStatus};

    fn scan(
        paths: Vec<PathBuf>,
        query: Option<&str>,
        include_text: bool,
    ) -> Vec<(FontInfo, EmbeddedLicense)> {
        scan_selected(paths, query, include_text, None)
    }

    fn scan_selected(
        paths: Vec<PathBuf>,
        query: Option<&str>,
        include_text: bool,
        id: Option<&str>,
    ) -> Vec<(FontInfo, EmbeddedLicense)> {
        let mut result = Vec::new();
        visit_selected(
            paths,
            IndexUse::Disabled,
            Selection {
                query: &SearchQuery::new(query, Some(Origin::System)),
                id,
                range: 0..usize::MAX,
            },
            include_text,
            |font, license| {
                result.push((font, license));
                Ok(())
            },
        )
        .unwrap();
        result
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn adr0019_i2_rejects_paths_outside_the_system_directory() {
        use std::os::unix::fs::symlink;

        let directory = crate::tempfile::tempdir().unwrap();
        let base = fs::canonicalize(directory.path()).unwrap();
        let root = base.join("Fonts");
        let outside = base.join("FontsOther");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        let bundled = root.join("Bundled.ttf");
        let user = outside.join("User.ttf");
        let escaped = root.join("Link.ttf");
        fs::write(&bundled, b"example").unwrap();
        fs::write(&user, b"example").unwrap();
        symlink(&user, &escaped).unwrap();
        assert!(is_bundled_file(&bundled, &root));
        assert!(!is_bundled_file(&root, &root));
        assert!(!is_bundled_file(&user, &root));
        assert!(!is_bundled_file(&escaped, &root));
    }

    fn font_bytes(records: &[(u16, &str)]) -> Vec<u8> {
        let mut names = Vec::new();
        let mut strings = Vec::new();
        for word in [0u16, records.len() as u16, 6 + 12 * records.len() as u16] {
            names.extend(word.to_be_bytes());
        }
        for &(id, name) in records {
            let offset = strings.len() as u16;
            strings.extend(name.encode_utf16().flat_map(u16::to_be_bytes));
            let length = strings.len() as u16 - offset;
            for word in [3u16, 1, 0x0409, id, length, offset] {
                names.extend(word.to_be_bytes());
            }
        }
        names.extend(strings);
        let mut font = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
        font.extend(b"name");
        for value in [0, 28, names.len() as u32] {
            font.extend(value.to_be_bytes());
        }
        font.extend(names);
        font
    }

    #[test]
    fn adr0027_i2_visits_system_rows_before_inspecting_the_next_file() {
        let directory = crate::tempfile::tempdir().unwrap();
        let first = directory.path().join("a.ttf");
        let second = directory.path().join("b.ttf");
        fs::write(&first, font_bytes(&[(1, "First")])).unwrap();
        fs::write(&second, font_bytes(&[(1, "Before")])).unwrap();
        let mut families = Vec::new();
        visit_fonts(
            vec![second.clone(), first],
            IndexUse::Disabled,
            &SearchQuery::new(None, Some(Origin::System)),
            false,
            0..2,
            |font, _| {
                if families.is_empty() {
                    fs::write(&second, font_bytes(&[(1, "After")]))?;
                }
                families.push(font.family);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(families, ["First", "After"]);
    }

    #[test]
    fn adr0018_i3_a3_system_and_import_use_the_same_editions_and_permissions() {
        use crate::{FontPurpose, FontSelection, Library};

        let directory = crate::tempfile::tempdir().unwrap();
        let path = directory.path().join("compare.ttf");
        let bytes = font_bytes(&[
            (0, "Copyright Fixture Author"),
            (1, "Compare Font"),
            (2, "Regular"),
            (13, include_str!("catalog/ofl-1.1.txt")),
        ]);
        let mut with_flags = bytes[..12].to_vec();
        with_flags[4..12].copy_from_slice(&[0, 2, 0, 32, 0, 1, 0, 0]);
        with_flags.extend_from_slice(b"OS/2");
        for field in [0, 44, 96] {
            with_flags.extend(u32::to_be_bytes(field));
        }
        with_flags.extend_from_slice(&bytes[12..28]);
        with_flags[36..40].copy_from_slice(&u32::to_be_bytes(140));
        let mut flags = [0; 96];
        flags[..2].copy_from_slice(&3u16.to_be_bytes());
        flags[8..10].copy_from_slice(&0x0100u16.to_be_bytes());
        with_flags.extend(flags);
        with_flags.extend_from_slice(&bytes[28..]);
        fs::write(&path, &with_flags).unwrap();

        let library = Library::open(&directory.path().join("state")).unwrap();
        library.imports().import(&path, &[], &[]).unwrap();
        let (font, license) = scan(vec![path.clone()], None, false).remove(0);
        let subset = FontPurpose::PdfEmbed { whole_font: false };
        let whole = FontPurpose::PdfEmbed { whole_font: true };
        for (purpose, expected) in [
            (
                subset,
                FontSelection::Disabled("embedding_no_subsetting".into()),
            ),
            (whole, FontSelection::Enabled),
        ] {
            let system_selection = crate::purpose::select(&font, Some(&license), None, purpose);
            let imported = library
                .search_details_for(None, Some(Origin::Import), false, purpose)
                .unwrap();
            assert_eq!(system_selection, expected);
            assert_eq!(imported.fonts[0].selection, expected);
        }
        assert_eq!(
            scan_selected(vec![path.clone()], None, false, Some(&font.id)).len(),
            1
        );
        with_flags.push(0);
        fs::write(&path, with_flags).unwrap();
        assert!(scan_selected(vec![path], None, false, Some(&font.id)).is_empty());
    }

    #[test]
    fn adr0018_i1_duplicate_paths_and_invalid_files_keep_distinct_rows() {
        let directory = crate::tempfile::tempdir().unwrap();
        let source = directory.path().join("example.ttf");
        let other = directory.path().join("other.ttf");
        let invalid = directory.path().join("unreadable.ttf");
        fs::write(&source, font_bytes(&[(1, "Example"), (2, "Regular")])).unwrap();
        fs::write(&other, font_bytes(&[(1, "Example"), (2, "Bold")])).unwrap();
        fs::write(&invalid, b"not a font").unwrap();
        let results = scan(vec![source.clone(), other, source, invalid], None, false);

        assert_eq!(results.len(), 3);
        assert_eq!(
            results
                .iter()
                .filter(|(font, _)| font.family == "Example")
                .count(),
            2
        );
        assert_eq!(
            results.iter().filter(|(font, _)| !font.available).count(),
            1
        );
        assert!(results.iter().all(|(font, license)| {
            if font.available {
                license.status == LicenseStatus::Missing
            } else {
                license.status == LicenseStatus::Unreadable
            }
        }));
    }

    #[test]
    fn adr0018_i2_refuses_extra_terms_before_the_canonical_license() {
        let directory = crate::tempfile::tempdir().unwrap();
        let source = directory.path().join("restricted.ttf");
        let extra = "Copyright Example Author. Redistribution requires permission.";
        let description = format!("{extra}\n{}", include_str!("catalog/ofl-1.1.txt"));
        fs::write(
            &source,
            font_bytes(&[(1, "Example"), (0, extra), (13, &description)]),
        )
        .unwrap();
        let result = scan(vec![source], None, true).remove(0).1;
        assert_eq!(result.status, LicenseStatus::Unverified);
        assert_eq!(result.kind, None);
    }

    #[test]
    fn adr0018_i2_uses_exact_embedded_terms_and_preserves_a_url_only_record() {
        let directory = crate::tempfile::tempdir().unwrap();
        let source = directory.path().join("verified.ttf");
        let ofl = include_str!("catalog/ofl-1.1.txt");
        fs::write(
            &source,
            font_bytes(&[(1, "Example"), (0, "Copyright Example Author"), (13, ofl)]),
        )
        .unwrap();
        let urls = directory.path().join("url.ttf");
        fs::write(
            &urls,
            font_bytes(&[(1, "Example"), (14, "https://example.test/terms")]),
        )
        .unwrap();
        let hidden = scan(vec![source.clone()], None, false).remove(0).1;
        assert_eq!(hidden.kind, Some(LicenseKind::Ofl11));
        assert!(hidden.description.is_empty());
        let shown = scan(vec![source], None, true).remove(0).1;
        assert_eq!(shown.status, LicenseStatus::Verified);
        assert_eq!(shown.description.len(), 1);
        assert_eq!(shown.copyright.len(), 1);
        let with_url = scan(vec![urls], None, false).remove(0).1;
        assert_eq!(with_url.status, LicenseStatus::Incomplete);
        assert_eq!(with_url.url.len(), 1);
    }
    #[cfg(unix)]
    fn indexed_rows(
        paths: &[PathBuf],
        index_path: Option<&Path>,
        filter: &SearchQuery,
        include_text: bool,
        purpose: crate::FontPurpose,
        range: Range<usize>,
    ) -> Vec<crate::FontSearchEntry> {
        let mut rows = Vec::new();
        crate::library::visit_system_search(
            paths.to_vec(),
            IndexUse::from_path(index_path, false),
            filter,
            include_text,
            purpose,
            range,
            |row| {
                rows.push(row);
                Ok(())
            },
        )
        .unwrap();
        rows
    }

    #[cfg(unix)]
    #[test]
    fn adr0066_i1_cached_search_preserves_order_selection_and_ranges() {
        let temp = crate::tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache.json");
        let first = temp.path().join("a.ttf");
        let second = temp.path().join("b.ttf");
        fs::write(&first, font_bytes(&[(1, "First")])).unwrap();
        fs::write(&second, font_bytes(&[(1, "Second")])).unwrap();
        let paths = [second, first];
        let query = SearchQuery::new(None, Some(Origin::System));

        for purpose in [
            crate::FontPurpose::Project,
            crate::FontPurpose::Compose,
            crate::FontPurpose::PdfEmbed { whole_font: false },
        ] {
            let expected = indexed_rows(&paths, None, &query, true, purpose, 0..2);
            assert_eq!(expected[0].font.family, "First");
            assert_eq!(expected[1].font.family, "Second");
            for range in [0..2, 1..2] {
                let actual =
                    indexed_rows(&paths, Some(&cache), &query, true, purpose, range.clone());
                assert_eq!(
                    serde_json::to_vec(&actual).unwrap(),
                    serde_json::to_vec(&expected[range]).unwrap()
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn adr0066_i2_publish_only_a_successful_search_with_changed_entries() {
        use std::os::unix::fs::MetadataExt;

        let temp = crate::tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let cache = root.join("cache.json");
        let first = root.join("a.ttf");
        let second = root.join("b.ttf");
        let third = root.join("c.ttf");
        let paths = [first.clone(), second.clone()];
        let query = SearchQuery::new(None, Some(Origin::System));
        let run =
            |paths: &[PathBuf],
             choice,
             range,
             visit: &mut dyn FnMut(FontInfo, EmbeddedLicense) -> Result<()>| {
                visit_fonts(paths.to_vec(), choice, &query, false, range, visit)
            };
        fs::write(&first, font_bytes(&[(1, "First")])).unwrap();
        fs::write(&second, font_bytes(&[(1, "Second")])).unwrap();
        run(&paths, IndexUse::Reuse(&cache), 0..2, &mut |_, _| Ok(())).unwrap();
        let snapshot = || {
            let metadata = fs::metadata(&cache).unwrap();
            (
                fs::read(&cache).unwrap(),
                metadata.ino(),
                metadata.modified().unwrap(),
            )
        };
        let before = snapshot();
        run(&paths, IndexUse::Refresh(&cache), 0..1, &mut |_, _| Ok(())).unwrap();
        assert_eq!(snapshot(), before);

        fs::write(&first, font_bytes(&[(1, "Updated First")])).unwrap();
        let error = run(&paths, IndexUse::Refresh(&cache), 0..2, &mut |font, _| {
            if font.family == "Second" {
                return Err(Error::new(
                    "test_stop",
                    "Stop after changing the previous entry",
                ));
            }
            assert_eq!(font.family, "Updated First");
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.code, "test_stop");
        assert_eq!(snapshot(), before);

        fs::write(&third, font_bytes(&[(1, "Third")])).unwrap();
        let paths = [first.clone(), third.clone()];
        run(&paths, IndexUse::Refresh(&cache), 0..2, &mut |_, _| Ok(())).unwrap();
        let entries = index::read(&cache);
        assert_eq!(entries.len(), 2);
        assert!(!entries.contains_key(&index::path_key(&second)));
        assert_eq!(
            entries[&index::path_key(&first)].faces[0].labels[0].as_deref(),
            Some("Updated First")
        );
        assert!(entries.contains_key(&index::path_key(&third)));
    }

    #[cfg(unix)]
    #[test]
    fn adr0041_i1_cached_and_uncached_rows_are_byte_identical() {
        use crate::FontPurpose;

        let temp = crate::tempfile::tempdir().unwrap();
        let path = temp.path().join("licensed.ttf");
        let other = temp.path().join("other.ttf");
        let absent = temp.path().join("absent.ttf");
        let cache = temp.path().join("cache/system-fonts.json");
        fs::write(
            &path,
            font_bytes(&[
                (1, "Licensed Example"),
                (0, "Copyright Fixture Author"),
                (13, include_str!("catalog/ofl-1.1.txt")),
                (14, "https://example.invalid/license"),
            ]),
        )
        .unwrap();
        fs::write(&other, font_bytes(&[(1, "Other")])).unwrap();
        for (word, origin, purpose, range, include_text) in [
            (
                None,
                Some(Origin::System),
                FontPurpose::Project,
                0..usize::MAX,
                false,
            ),
            (Some("Licensed"), None, FontPurpose::Print, 0..1, true),
            (
                None,
                None,
                FontPurpose::PdfEmbed { whole_font: true },
                1..3,
                true,
            ),
            (
                Some("absent"),
                Some(Origin::Local),
                FontPurpose::Project,
                0..1,
                false,
            ),
        ] {
            let filter = SearchQuery::new(word, origin);
            let paths = vec![path.clone(), other.clone(), absent.clone()];
            let expected =
                indexed_rows(&paths, None, &filter, include_text, purpose, range.clone());
            for _ in 0..2 {
                let actual = indexed_rows(
                    &paths,
                    Some(&cache),
                    &filter,
                    include_text,
                    purpose,
                    range.clone(),
                );
                assert_eq!(
                    serde_json::to_vec(&actual).unwrap(),
                    serde_json::to_vec(&expected).unwrap()
                );
            }
        }
        assert!(
            !String::from_utf8(fs::read(&cache).unwrap())
                .unwrap()
                .contains("Copyright Fixture Author")
        );
        let font_id = scan(vec![path.clone()], None, false).remove(0).0.id;
        let lookup = |index_path| {
            find_font(
                vec![path.clone(), other.clone()],
                index_path,
                &font_id,
                true,
            )
            .unwrap()
            .unwrap()
        };
        let (uncached, before) = lookup(None);
        let (cached, after) = lookup(Some(cache.as_path()));
        assert_eq!(
            serde_json::to_vec(&uncached).unwrap(),
            serde_json::to_vec(&cached).unwrap()
        );
        assert_eq!(before, after);
    }

    #[cfg(unix)]
    #[test]
    fn adr0041_i2_file_replacements_and_metadata_changes_invalidate_the_stamp() {
        use std::fs::FileTimes;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        use std::time::{Duration, SystemTime};

        let temp = crate::tempfile::tempdir().unwrap();
        let path = temp.path().join("sample.ttf");
        let replacement = temp.path().join("replace.ttf");
        fs::write(&path, font_bytes(&[(1, "First")])).unwrap();
        let set_modified = |seconds| {
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(
                    FileTimes::new()
                        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)),
                )
                .unwrap();
        };
        let entry = || {
            let metadata = fs::metadata(&path).unwrap();
            let bytes = fs::read(&path).unwrap();
            inspect_for_index(
                index::Stamp::of(&metadata).unwrap(),
                &bytes,
                crate::sha256(&bytes),
            )
            .unwrap()
        };
        // A same-size write may otherwise keep both timestamps in the same tick.
        set_modified(1_000_000_000);
        let first = entry();
        assert!(first.matches(&entry().stamp));
        fs::write(&path, font_bytes(&[(1, "After")])).unwrap();
        assert!(!first.matches(&entry().stamp));

        let second = entry();
        set_modified(1_100_000_000);
        assert!(!second.matches(&entry().stamp));

        let third = entry();
        let before = fs::metadata(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(before.mode() ^ 0o100)).unwrap();
        let after = fs::metadata(&path).unwrap();
        assert_ne!(before.mode(), after.mode());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        let same_ctime =
            (before.ctime(), before.ctime_nsec()) == (after.ctime(), after.ctime_nsec());
        // The unit test for individual stamp fields always exercises a changed ctime.
        assert_eq!(
            third.matches(&index::Stamp::of(&after).unwrap()),
            same_ctime
        );

        let fourth = entry();
        fs::copy(&path, &replacement).unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert!(!fourth.matches(&entry().stamp));
    }

    #[cfg(unix)]
    #[test]
    fn adr0041_i3_unreadable_or_mismatched_indexes_are_rebuilt() {
        let temp = crate::tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache.json");
        let path = temp.path().join("font.ttf");
        fs::write(&path, font_bytes(&[(1, "Cache Recovery")])).unwrap();
        let filter = SearchQuery::new(None, Some(Origin::System));
        let run = || {
            indexed_rows(
                std::slice::from_ref(&path),
                Some(&cache),
                &filter,
                false,
                crate::FontPurpose::Project,
                0..1,
            )
        };
        let expected = serde_json::to_vec(&run()).unwrap();
        let original = fs::read(&cache).unwrap();
        let mut wrong_format: serde_json::Value = serde_json::from_slice(&original).unwrap();
        wrong_format["format_version"] = 999.into();
        let mut wrong_version: serde_json::Value = serde_json::from_slice(&original).unwrap();
        wrong_version["ktav_version"] = "unrelated".into();
        for corrupt in [
            Vec::new(),
            b"{\"files\":{".to_vec(),
            serde_json::to_vec(&wrong_format).unwrap(),
            serde_json::to_vec(&wrong_version).unwrap(),
        ] {
            fs::write(&cache, corrupt).unwrap();
            assert_eq!(serde_json::to_vec(&run()).unwrap(), expected);
            assert_eq!(fs::read(&cache).unwrap(), original);
        }
    }

    #[cfg(unix)]
    #[test]
    fn adr0041_i4_partial_scans_retain_unprocessed_entries_and_prune_removed_paths() {
        let temp = crate::tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let first = root.join("a.ttf");
        let second = root.join("b.ttf");
        let removed = root.join("c.ttf");
        let added = root.join("d.ttf");
        let invalid = root.join("e.ttf");
        let hardlink = root.join("f.ttf");
        let directory = root.join("g.ttf");
        let absent = root.join("h.ttf");
        let cache = root.join("cache.json");
        let filter = SearchQuery::new(None, Some(Origin::System));
        let font = |path: &Path, family: &str| fs::write(path, font_bytes(&[(1, family)])).unwrap();
        let run = |paths: &[PathBuf], range| {
            indexed_rows(
                paths,
                Some(&cache),
                &filter,
                false,
                crate::FontPurpose::Project,
                range,
            )
        };
        let contents = || index::read(&cache);
        let has = |path| contents().contains_key(&index::path_key(path));
        font(&first, "First");
        font(&second, "Second");
        font(&removed, "Removed");
        run(&[first.clone(), second.clone(), removed.clone()], 0..1);
        assert_eq!(contents().len(), 1);
        assert!(has(&first));
        let id = scan(vec![second.clone()], None, false).remove(0).0.id;
        let found = find_font(
            vec![first.clone(), second.clone(), removed.clone()],
            Some(&cache),
            &id,
            false,
        )
        .unwrap();
        assert_eq!(found.unwrap().0.id, id);
        assert!(has(&second));
        assert!(!has(&removed));
        run(
            &[first.clone(), second.clone(), removed.clone()],
            0..usize::MAX,
        );
        assert!(has(&removed));

        let second_key = index::path_key(&second);
        let old_entries = contents();
        let old_second = &old_entries[&second_key];
        font(&first, "New First");
        font(&second, "New Second");
        font(&added, "Added");
        fs::write(&invalid, b"not a font").unwrap();
        fs::hard_link(&added, &hardlink).unwrap();
        fs::create_dir(&directory).unwrap();
        let paths = [
            first.clone(),
            second.clone(),
            added.clone(),
            invalid.clone(),
            hardlink.clone(),
            directory.clone(),
            absent.clone(),
        ];
        assert_eq!(run(&paths, 0..1)[0].font.family, "New First");
        assert_eq!(&contents()[&second_key], old_second);
        assert!(!has(&removed));
        assert_eq!(run(&paths, 0..usize::MAX)[1].font.family, "New Second");
        assert!(has(&added));
        for excluded in [&invalid, &hardlink, &directory, &absent] {
            assert!(!has(excluded));
        }

        fs::write(&first, b"invalid").unwrap();
        fs::remove_file(&second).unwrap();
        fs::create_dir(&second).unwrap();
        let rows = run(&paths, 0..usize::MAX);
        assert!(rows[..2].iter().all(|row| !row.font.available));
        assert!(!has(&first));
        assert!(!has(&second));
    }

    #[cfg(unix)]
    #[test]
    fn adr0041_i5_i6_i11_rows_stream_and_only_successful_changes_replace_the_index() {
        use std::os::unix::fs::MetadataExt;

        let temp = crate::tempfile::tempdir().unwrap();
        let first = temp.path().join("a.ttf");
        let second = temp.path().join("b.ttf");
        let cache = temp.path().join("cache.json");
        fs::write(&first, font_bytes(&[(1, "First")])).unwrap();
        fs::write(&second, font_bytes(&[(1, "Before")])).unwrap();
        let filter = SearchQuery::new(None, Some(Origin::System));
        let run = |visit: &mut dyn FnMut(FontInfo, EmbeddedLicense) -> Result<()>| {
            visit_fonts(
                vec![first.clone(), second.clone()],
                IndexUse::Reuse(&cache),
                &filter,
                false,
                0..usize::MAX,
                visit,
            )
        };
        let mut families = Vec::new();
        run(&mut |font, _| {
            if families.is_empty() {
                fs::write(&second, font_bytes(&[(1, "After")]))?;
            }
            families.push(font.family);
            Ok(())
        })
        .unwrap();
        assert_eq!(families, ["First", "After"]);

        let meta = || {
            let info = fs::metadata(&cache).unwrap();
            (info.ino(), info.modified().unwrap())
        };
        let original = fs::read(&cache).unwrap();
        let before = meta();
        run(&mut |_, _| Ok(())).unwrap();
        assert_eq!(meta(), before);

        fs::write(&first, font_bytes(&[(1, "New First")])).unwrap();
        let error = run(&mut |_, _| Err(Error::new("test_stop", "Stop search"))).unwrap_err();
        assert_eq!(error.code, "test_stop");
        assert_eq!(fs::read(&cache).unwrap(), original);
        assert_eq!(meta(), before);
    }

    #[cfg(unix)]
    #[test]
    fn adr0062_i1_i2_a1_refresh_uses_current_rows_and_keeps_unprocessed_entries() {
        let temp = crate::tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let first = root.join("a.ttf");
        let second = root.join("b.ttf");
        let cache = root.join("cache.json");
        fs::write(
            &first,
            font_bytes(&[
                (1, "Current Family"),
                (0, "Copyright Fixture Author"),
                (13, include_str!("catalog/ofl-1.1.txt")),
                (14, "https://example.invalid/license"),
            ]),
        )
        .unwrap();
        fs::write(&second, font_bytes(&[(1, "Another Family")])).unwrap();
        let wildcard = SearchQuery::new(None, Some(Origin::System));
        let find_current = SearchQuery::new(Some("Current"), Some(Origin::System));
        let run = |index, query: &SearchQuery, range| {
            let mut rows = Vec::new();
            crate::library::visit_system_search(
                vec![first.clone(), second.clone()],
                index,
                query,
                true,
                crate::FontPurpose::Print,
                range,
                |row| {
                    rows.push(row);
                    Ok(())
                },
            )
            .unwrap();
            rows
        };
        let expected = run(IndexUse::Disabled, &find_current, 0..1);
        assert_eq!(expected.len(), 1);
        assert!(
            !expected[0]
                .embedded_license
                .as_ref()
                .unwrap()
                .description
                .is_empty()
        );
        run(IndexUse::Reuse(&cache), &wildcard, 0..usize::MAX);
        let mut entries = index::read(&cache);
        let first_key = index::path_key(&first);
        let second_key = index::path_key(&second);
        entries.get_mut(&first_key).unwrap().faces[0].labels[0] = Some("Stale First".into());
        entries.get_mut(&second_key).unwrap().faces[0].labels[0] = Some("Stale Second".into());
        let second_before = serde_json::to_vec(&entries[&second_key]).unwrap();
        index::write(&cache, entries).unwrap();
        assert!(run(IndexUse::Reuse(&cache), &find_current, 0..1).is_empty());

        let refreshed = run(IndexUse::Refresh(&cache), &find_current, 0..1);
        assert_eq!(
            serde_json::to_vec(&refreshed).unwrap(),
            serde_json::to_vec(&expected).unwrap(),
        );
        let entries = index::read(&cache);
        assert_eq!(
            entries[&first_key].faces[0].labels[0].as_deref(),
            Some("Current Family")
        );
        assert_eq!(
            serde_json::to_vec(&entries[&second_key]).unwrap(),
            second_before
        );
        assert_eq!(
            run(IndexUse::Reuse(&cache), &find_current, 0..1)[0]
                .font
                .family,
            "Current Family"
        );

        let blocked_cache = root.join("blocked");
        fs::create_dir(&blocked_cache).unwrap();
        let refreshed = run(IndexUse::Refresh(&blocked_cache), &find_current, 0..1);
        assert_eq!(
            serde_json::to_vec(&refreshed).unwrap(),
            serde_json::to_vec(&expected).unwrap(),
        );
        assert!(blocked_cache.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn adr0062_i2_an_interrupted_refresh_preserves_the_index() {
        let temp = crate::tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let first = root.join("a.ttf");
        let second = root.join("b.ttf");
        let cache = root.join("cache.json");
        fs::write(&first, font_bytes(&[(1, "First")])).unwrap();
        fs::write(&second, font_bytes(&[(1, "Second")])).unwrap();
        let filter = SearchQuery::new(None, Some(Origin::System));
        let scan = |index, visit: &mut dyn FnMut(FontInfo, EmbeddedLicense) -> Result<()>| {
            visit_fonts(
                vec![first.clone(), second.clone()],
                index,
                &filter,
                true,
                0..2,
                visit,
            )
        };
        scan(IndexUse::Reuse(&cache), &mut |_, _| Ok(())).unwrap();
        let mut entries = index::read(&cache);
        entries.get_mut(&index::path_key(&first)).unwrap().faces[0].labels[0] =
            Some("Old First".into());
        index::write(&cache, entries).unwrap();
        let before = fs::read(&cache).unwrap();
        let mut seen = Vec::new();
        let result = scan(IndexUse::Refresh(&cache), &mut |font, _| {
            seen.push(font.family);
            if seen.len() == 2 {
                return Err(Error::new("test_stop", "Stop refreshing"));
            }
            Ok(())
        });
        assert_eq!(seen, ["First", "Second"]);
        assert_eq!(result.unwrap_err().code, "test_stop");
        assert_eq!(fs::read(&cache).unwrap(), before);
    }

    #[cfg(unix)]
    fn ttc_bytes(faces: &[Vec<u8>]) -> Vec<u8> {
        let header_len = 12 + 4 * faces.len();
        let mut collection = b"ttcf\0\x01\0\0".to_vec();
        collection.extend((faces.len() as u32).to_be_bytes());
        let mut offset = header_len as u32;
        let mut offsets = Vec::with_capacity(faces.len());
        for face in faces {
            offset = offset.next_multiple_of(4);
            offsets.push(offset);
            collection.extend(offset.to_be_bytes());
            offset += face.len() as u32;
        }
        for (offset, face) in offsets.into_iter().zip(faces) {
            let mut adjusted = face.clone();
            adjusted[20..24].copy_from_slice(&(offset + 28).to_be_bytes());
            collection.resize(offset as usize, 0);
            collection.extend(adjusted);
        }
        collection
    }

    #[cfg(unix)]
    #[test]
    fn adr0072_i2_parallel_refresh_matches_serial_order_and_index() {
        let temp = crate::tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let a = root.join("01-alpha.ttf");
        let b = root.join("02-collection.ttc");
        let c = root.join("03-gamma.ttf");
        let d = root.join("04-delta.ttf");
        let e = root.join("05-epsilon.ttf");
        fs::write(&a, font_bytes(&[(1, "Alpha"), (13, "MIT License")])).unwrap();
        fs::write(
            &b,
            ttc_bytes(&[
                font_bytes(&[(1, "Collection One"), (2, "Regular")]),
                font_bytes(&[(1, "Collection Two"), (2, "Bold")]),
            ]),
        )
        .unwrap();
        fs::write(&c, font_bytes(&[(1, "Gamma"), (0, "Copyright Gamma")])).unwrap();
        fs::write(&d, font_bytes(&[(1, "Delta")])).unwrap();
        fs::write(&e, font_bytes(&[(1, "Epsilon")])).unwrap();
        let paths = vec![e, c, a, d, b];
        let query = SearchQuery::new(None, Some(Origin::System));

        let collect =
            |index_use: IndexUse<'_>, include_text: bool, range: Range<usize>, workers| {
                let mut rows = Vec::new();
                visit_selected_with_workers(
                    paths.clone(),
                    index_use,
                    Selection {
                        query: &query,
                        id: None,
                        range,
                    },
                    include_text,
                    workers,
                    |font, license| {
                        rows.push((font, license));
                        Ok(())
                    },
                )
                .unwrap();
                rows
            };

        for include_text in [false, true] {
            for range in [0..usize::MAX, 0..3, 1..4] {
                let serial_cache = root.join("serial.json");
                let parallel_cache = root.join("parallel.json");
                let _ = fs::remove_file(&serial_cache);
                let _ = fs::remove_file(&parallel_cache);

                let serial_refresh = collect(
                    IndexUse::Refresh(&serial_cache),
                    include_text,
                    range.clone(),
                    1,
                );
                let parallel_refresh = collect(
                    IndexUse::Refresh(&parallel_cache),
                    include_text,
                    range.clone(),
                    4,
                );
                assert_eq!(
                    serde_json::to_vec(&parallel_refresh).unwrap(),
                    serde_json::to_vec(&serial_refresh).unwrap(),
                );
                assert_eq!(
                    serde_json::to_vec(&index::read(&parallel_cache)).unwrap(),
                    serde_json::to_vec(&index::read(&serial_cache)).unwrap(),
                );

                let serial_reuse = collect(
                    IndexUse::Reuse(&serial_cache),
                    include_text,
                    range.clone(),
                    1,
                );
                let parallel_reuse =
                    collect(IndexUse::Reuse(&parallel_cache), include_text, range, 4);
                assert_eq!(
                    serde_json::to_vec(&parallel_reuse).unwrap(),
                    serde_json::to_vec(&serial_refresh).unwrap(),
                );
                assert_eq!(
                    serde_json::to_vec(&serial_reuse).unwrap(),
                    serde_json::to_vec(&serial_refresh).unwrap(),
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn adr0072_i3_unreadable_or_corrupt_files_do_not_break_index() {
        let temp = crate::tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let valid_a = root.join("01-valid.ttf");
        let corrupt = root.join("02-corrupt.ttf");
        let missing = root.join("03-missing.ttf");
        let valid_b = root.join("04-valid.ttf");
        let cache = root.join("cache.json");

        fs::write(&valid_a, font_bytes(&[(1, "Valid One")])).unwrap();
        fs::write(&corrupt, b"not a valid font file").unwrap();
        fs::write(&valid_b, font_bytes(&[(1, "Valid Two")])).unwrap();

        let paths = vec![
            valid_a.clone(),
            corrupt.clone(),
            missing.clone(),
            valid_b.clone(),
        ];
        let query = SearchQuery::new(None, Some(Origin::System));
        let mut rows = Vec::new();
        visit_selected_with_workers(
            paths,
            IndexUse::Refresh(&cache),
            Selection {
                query: &query,
                id: None,
                range: 0..usize::MAX,
            },
            false,
            4,
            |font, _| {
                rows.push((font.path, font.family, font.available));
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(
            rows,
            vec![
                (valid_a.clone(), "Valid One".into(), true),
                (corrupt.clone(), "02-corrupt".into(), false),
                (missing.clone(), "03-missing".into(), false),
                (valid_b.clone(), "Valid Two".into(), true),
            ]
        );

        let entries = index::read(&cache);
        assert_eq!(entries.len(), 2);
        assert!(entries.contains_key(&index::path_key(&valid_a)));
        assert!(entries.contains_key(&index::path_key(&valid_b)));
        assert!(!entries.contains_key(&index::path_key(&corrupt)));
        assert!(!entries.contains_key(&index::path_key(&missing)));
    }

    struct ChunkedReader<'a> {
        data: &'a [u8],
        pos: usize,
        max_chunk: usize,
        interrupt_every: usize,
        calls: usize,
        fail_after: Option<usize>,
    }

    impl std::io::Read for ChunkedReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.calls += 1;
            if let Some(fail_at) = self.fail_after
                && self.calls >= fail_at
            {
                return Err(std::io::Error::other("simulated read failure"));
            }
            if self.interrupt_every > 0 && self.calls.is_multiple_of(self.interrupt_every) {
                return Err(std::io::Error::from(std::io::ErrorKind::Interrupted));
            }
            let remaining = &self.data[self.pos..];
            if remaining.is_empty() {
                return Ok(0);
            }
            let n = remaining.len().min(buf.len()).min(self.max_chunk);
            buf[..n].copy_from_slice(&remaining[..n]);
            self.pos += n;
            Ok(n)
        }
    }

    fn patterned_bytes(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| (i.wrapping_mul(31) ^ (i >> 7)) as u8)
            .collect()
    }

    #[test]
    fn adr0075_i1_direct_read_matches_contents_and_sha256() {
        let sizes = [
            0,
            1000,
            sha256::STREAM_BUFFER_SIZE,
            sha256::STREAM_BUFFER_SIZE + 12345,
        ];
        let temp = crate::tempfile::tempdir().unwrap();

        for size in sizes {
            let expected = patterned_bytes(size);
            let expected_hex = sha256::hex(sha256::digest(&expected));

            let path = temp.path().join(format!("font-{size}.bin"));
            fs::write(&path, &expected).unwrap();
            let mut file = fs::File::open(&path).unwrap();
            let file_len = file.metadata().unwrap().len();
            let (actual, actual_hex) = read_open_font_file(&mut file, file_len).unwrap();
            assert_eq!(actual, expected);
            assert_eq!(actual_hex, expected_hex);

            let mut reader = ChunkedReader {
                data: &expected,
                pos: 0,
                max_chunk: 7,
                interrupt_every: 3,
                calls: 0,
                fail_after: None,
            };
            let (chunked, chunked_hex) =
                read_font_reader(&mut reader, size as u64, MAX_FONT_FILE_BYTES).unwrap();
            assert_eq!(chunked, expected);
            assert_eq!(chunked_hex, expected_hex);
        }
    }

    #[test]
    fn adr0075_i2_handles_size_mismatch_and_limits() {
        // Shrunk input: reported len is larger than actual EOF, must truncate without trailing zeros.
        let shrunk = patterned_bytes(123);
        let mut reader = std::io::Cursor::new(&shrunk);
        let (bytes, hex) = read_font_reader(&mut reader, 1024, 2048).unwrap();
        assert_eq!(bytes, shrunk);
        assert_eq!(hex, sha256::hex(sha256::digest(&shrunk)));

        // Grown input: reported len is smaller than actual input (including from 0), within limit.
        let grown = patterned_bytes(sha256::STREAM_BUFFER_SIZE + 50);
        for reported_len in [0, 100] {
            let mut reader = std::io::Cursor::new(&grown);
            let (bytes, hex) =
                read_font_reader(&mut reader, reported_len, grown.len() + 1024).unwrap();
            assert_eq!(bytes, grown);
            assert_eq!(hex, sha256::hex(sha256::digest(&grown)));
        }

        // Exact limit succeeds.
        let exact = patterned_bytes(256);
        let mut reader = std::io::Cursor::new(&exact);
        let (bytes, hex) = read_font_reader(&mut reader, 256, 256).unwrap();
        assert_eq!(bytes, exact);
        assert_eq!(hex, sha256::hex(sha256::digest(&exact)));

        // Over limit via metadata len (including u64::MAX) returns None immediately.
        let mut empty = std::io::Cursor::new(b"");
        assert!(read_font_reader(&mut empty, 257, 256).is_none());
        assert!(read_font_reader(&mut empty, u64::MAX, MAX_FONT_FILE_BYTES).is_none());
        assert!(
            read_font_reader(
                &mut empty,
                (MAX_FONT_FILE_BYTES + 1) as u64,
                MAX_FONT_FILE_BYTES
            )
            .is_none()
        );

        // Over limit via file growth returns None.
        let over = patterned_bytes(257);
        for reported_len in [100, 256] {
            let mut reader = std::io::Cursor::new(&over);
            assert!(read_font_reader(&mut reader, reported_len, 256).is_none());
        }

        // Non-Interrupted I/O error returns None.
        let data = patterned_bytes(64);
        let mut failing = ChunkedReader {
            data: &data,
            pos: 0,
            max_chunk: 16,
            interrupt_every: 0,
            calls: 0,
            fail_after: Some(2),
        };
        assert!(read_font_reader(&mut failing, 64, 256).is_none());
    }

    #[test]
    fn adr0076_i3_windows_system_font_roots_collect_and_skip_missing() {
        let dir = crate::tempfile::tempdir().unwrap();
        let windir = dir.path().join("Windows");
        let system_fonts = windir.join("Fonts");
        let nested = system_fonts.join("Sub");
        fs::create_dir_all(&nested).unwrap();
        let ttf = system_fonts.join("Example.ttf");
        let otf = nested.join("Nested.OTF");
        let ignored = system_fonts.join("desktop.ini");
        fs::write(&ttf, b"ttf").unwrap();
        fs::write(&otf, b"otf").unwrap();
        fs::write(&ignored, b"ini").unwrap();

        let missing_local = dir.path().join("MissingLocalAppData");
        let collected =
            collect_windows_font_paths(Some(windir.as_os_str()), Some(missing_local.as_os_str()));
        assert_eq!(collected, vec![ttf.clone(), otf.clone()]);

        let local_app_data = dir.path().join("LocalAppData");
        let user_fonts = local_app_data.join("Microsoft/Windows/Fonts");
        fs::create_dir_all(&user_fonts).unwrap();
        let user_ttc = user_fonts.join("User.ttc");
        fs::write(&user_ttc, b"ttc").unwrap();

        let collected_both =
            collect_windows_font_paths(Some(windir.as_os_str()), Some(local_app_data.as_os_str()));
        assert_eq!(collected_both, vec![user_ttc, ttf, otf]);
    }

    #[test]
    fn adr0079_i4_linux_dep5_copyright_lookup_and_fallback() {
        let dir = crate::tempfile::tempdir().unwrap();
        let doc_root = dir.path().join("usr/share/doc");
        let font_dir = dir.path().join("usr/share/fonts/truetype/sample");
        fs::create_dir_all(&font_dir).unwrap();
        let font_path = font_dir.join("Sample-Regular.ttf");
        fs::write(&font_path, font_bytes(&[(1, "Sample"), (2, "Regular")])).unwrap();

        let make_font = || {
            let bytes = fs::read(&font_path).unwrap();
            let license = EmbeddedLicense::from_bytes(&bytes, 0, false);
            let mut info = row(&font_path, 0, [Some("Sample".into()), None, None], true);
            info.sha256 = sha256(&bytes);
            info.id = identity(&font_path, &info.sha256, 0);
            (info, license)
        };

        // Missing copyright file falls back to Missing / unconfirmed.
        let (mut info, mut license) = make_font();
        supplement_from_dep5(&mut info, &mut license, &doc_root);
        assert_eq!(license.status, LicenseStatus::Missing);
        assert_eq!(info.license_kind, None);
        assert!(info.license_unconfirmed);
        assert!(info.licenses.is_empty());

        // Non-DEP-5 copyright file falls back.
        let pkg_dir = doc_root.join("fonts-sample");
        fs::create_dir_all(&pkg_dir).unwrap();
        let copyright_path = pkg_dir.join("copyright");
        fs::write(&copyright_path, "Free-form copyright text without Format").unwrap();
        let (mut info, mut license) = make_font();
        supplement_from_dep5(&mut info, &mut license, &doc_root);
        assert_eq!(license.status, LicenseStatus::Missing);
        assert_eq!(info.license_kind, None);

        // Files pattern mismatch falls back.
        fs::write(
            &copyright_path,
            "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n\nFiles: Other-*.ttf\nCopyright: 2026 Example\nLicense: CC-BY-4.0\n",
        )
        .unwrap();
        let (mut info, mut license) = make_font();
        supplement_from_dep5(&mut info, &mut license, &doc_root);
        assert_eq!(license.status, LicenseStatus::Missing);
        assert_eq!(info.license_kind, None);

        // Multi-stanza DEP-5: later matching stanza overrides and records path + SHA-256.
        let dep5 = "\
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/

Files: *
Copyright: 2026 Example
License: MIT

Files: Sample-*.ttf
Copyright: 2026 Example
License: CC-BY-4.0
";
        fs::write(&copyright_path, dep5).unwrap();
        let expected_sha = sha256(dep5.as_bytes());
        let (mut info, mut license) = make_font();
        supplement_from_dep5(&mut info, &mut license, &doc_root);
        assert_eq!(license.status, LicenseStatus::Verified);
        assert_eq!(license.kind, Some(LicenseKind::CcBy40));
        assert_eq!(info.license_kind, Some(LicenseKind::CcBy40));
        assert!(!info.license_unconfirmed);
        assert_eq!(info.licenses.len(), 1);
        assert_eq!(info.licenses[0].path, copyright_path);
        assert_eq!(info.licenses[0].sha256, expected_sha);

        // Unknown SPDX in DEP-5 License field falls back.
        fs::write(
            &copyright_path,
            "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n\nFiles: *\nCopyright: 2026 Example\nLicense: Custom-1.0\n",
        )
        .unwrap();
        let (mut info, mut license) = make_font();
        supplement_from_dep5(&mut info, &mut license, &doc_root);
        assert_eq!(license.status, LicenseStatus::Missing);
        assert_eq!(info.license_kind, None);
    }

    #[test]
    fn adr0079_a2_dep5_system_font_license_assessment() {
        use crate::{FontPurpose, FontSelection};

        let dir = crate::tempfile::tempdir().unwrap();
        let doc_root = dir.path().join("usr/share/doc");
        let pkg_dir = doc_root.join("fonts-dep5demo");
        fs::create_dir_all(&pkg_dir).unwrap();
        fs::write(
            pkg_dir.join("copyright"),
            "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n\nFiles: *.ttf\nCopyright: 2026 Example\nLicense: MPL-2.0\n",
        )
        .unwrap();

        let font_dir = dir.path().join("usr/share/fonts/truetype/dep5demo");
        fs::create_dir_all(&font_dir).unwrap();
        let font_path = font_dir.join("Demo.ttf");
        let base = font_bytes(&[(1, "Dep5Demo"), (2, "Regular")]);
        let mut bytes = base[..12].to_vec();
        bytes[4..12].copy_from_slice(&[0, 2, 0, 32, 0, 1, 0, 0]);
        bytes.extend_from_slice(b"OS/2");
        for field in [0, 44, 96] {
            bytes.extend(u32::to_be_bytes(field));
        }
        bytes.extend_from_slice(&base[12..28]);
        bytes[36..40].copy_from_slice(&u32::to_be_bytes(140));
        let mut os2 = [0u8; 96];
        os2[..2].copy_from_slice(&3u16.to_be_bytes());
        bytes.extend(os2);
        bytes.extend_from_slice(&base[28..]);
        fs::write(&font_path, &bytes).unwrap();
        let mut info = row(&font_path, 0, [Some("Dep5Demo".into()), None, None], true);
        info.sha256 = sha256(&bytes);
        info.id = identity(&font_path, &info.sha256, 0);
        let embedded = EmbeddedLicense::from_bytes(&bytes, 0, false);

        let mut captured = None;
        visit_with_license_in(info, embedded, Some(&doc_root), &mut |f, l| {
            captured = Some((f, l));
            Ok(())
        })
        .unwrap();
        let (font, license) = captured.unwrap();
        assert_eq!(font.license_kind, Some(LicenseKind::Mpl20));
        assert!(!font.license_unconfirmed);
        assert_eq!(
            crate::purpose::select(
                &font,
                Some(&license),
                None,
                FontPurpose::PdfEmbed { whole_font: false }
            ),
            FontSelection::Enabled
        );
        let html = crate::license::check(
            crate::license::Format::Html,
            crate::license::Use::Bundled,
            &[font],
        );
        assert_eq!(html.status, crate::license::Status::Required);
        assert_eq!(html.documents.len(), 1);
    }
}
