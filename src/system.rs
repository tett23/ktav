use crate::embedded_license::EmbeddedLicense;
use crate::{Error, FontInfo, Origin, Result, SearchQuery, sha256, take_search_match};
use sofel_font::{
    inspect::FontInspection,
    read::{
        name::{Name, TAG},
        sfnt::{FontFile, Sfnt},
    },
};
use std::collections::BTreeSet;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub(crate) fn visit_fonts(
    paths: Vec<PathBuf>,
    query: &SearchQuery,
    include_text: bool,
    range: Range<usize>,
    visit: impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    visit_selected(paths, query, include_text, None, range, visit)
}

pub(crate) fn font(id: &str, include_text: bool) -> Result<Option<(FontInfo, EmbeddedLicense)>> {
    let mut found = None;
    visit_selected(
        platform_paths()?,
        &SearchQuery::new(None, Some(Origin::System)),
        include_text,
        Some(id),
        0..1,
        |font, license| {
            found = Some((font, license));
            Ok(())
        },
    )?;
    Ok(found)
}

fn visit_selected(
    paths: Vec<PathBuf>,
    query: &SearchQuery,
    include_text: bool,
    id: Option<&str>,
    mut range: Range<usize>,
    mut visit: impl FnMut(FontInfo, EmbeddedLicense) -> Result<()>,
) -> Result<()> {
    if range.is_empty() {
        return Ok(());
    }
    let paths: BTreeSet<_> = paths
        .into_iter()
        .map(|path| fs::canonicalize(&path).unwrap_or(path))
        .collect();
    #[cfg(unix)]
    let mut files = BTreeSet::new();
    for path in paths {
        let bytes = match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if !files.insert((metadata.dev(), metadata.ino())) {
                        continue;
                    }
                }
                fs::read(&path).ok()
            }
            _ => None,
        };
        let parsed = bytes.as_deref().and_then(|bytes| {
            Some((
                bytes,
                FontInspection::new(bytes).ok()?,
                FontFile::new(bytes).ok()?,
            ))
        });
        let Some((bytes, inspection, file)) = parsed else {
            let mut font = row(&path, 0, [None, None, None], false);
            font.id = identity(&path, "", 0);
            if query.matches(&font)
                && id.is_none_or(|id| id == font.id)
                && take_search_match(&mut range)
            {
                visit(font, EmbeddedLicense::unreadable())?;
                if range.end == 0 {
                    return Ok(());
                }
            }
            continue;
        };
        let mut digest = None;
        for face in 0..inspection.face_count() {
            if let Some(expected) = id {
                let hash = digest.get_or_insert_with(|| sha256(bytes));
                if identity(&path, hash, face) != expected {
                    continue;
                }
            }
            let sfnt = match file {
                FontFile::Sfnt(sfnt) => Some(sfnt),
                FontFile::Collection(collection) => collection.font(face).ok(),
                FontFile::Dfont(_) => None,
            };
            let label = names(sfnt);
            let mut font = row(&path, face, label, sfnt.is_some());
            if !query.matches(&font) || !take_search_match(&mut range) {
                continue;
            }
            font.sha256 = digest.get_or_insert_with(|| sha256(bytes)).clone();
            font.id = identity(&path, &font.sha256, face);
            let license = EmbeddedLicense::inspect(&inspection, bytes, face, include_text);
            font.license_kind = license.kind;
            font.license_unconfirmed = license.kind.is_none();
            visit(font, license)?;
            if range.end == 0 {
                return Ok(());
            }
        }
    }
    Ok(())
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

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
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
            &SearchQuery::new(query, Some(Origin::System)),
            include_text,
            id,
            0..usize::MAX,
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
}
