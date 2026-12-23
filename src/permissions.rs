//! Portable permissions for the font editions in a Golem workspace.
use crate::{
    Error, FontPurpose, Result,
    license::{Format, Use},
    sha256,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, BufReader, Read},
    path::{Component, Path, PathBuf},
};

const STORE_DIR: &str = ".ktav";
const STORE_FILE: &str = "font-permissions.json";
pub(crate) const MAX_LICENSE_DOCUMENT_BYTES: usize = 1_048_576;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionUse {
    PdfSubset,
    PdfWhole,
    HtmlBundle,
    EpubBundle,
}

impl PermissionUse {
    pub fn from_output(format: Format, usage: Use, whole_font: bool) -> Result<Self> {
        match (format, usage, whole_font) {
            (Format::Pdf, Use::Embedded, false) => Ok(Self::PdfSubset),
            (Format::Pdf, Use::Embedded, true) => Ok(Self::PdfWhole),
            (Format::Html, Use::Bundled, false) => Ok(Self::HtmlBundle),
            (Format::Epub, Use::Bundled, false) => Ok(Self::EpubBundle),
            _ => Err(Error::new(
                "invalid_font_use",
                "Choose PDF embedding, or HTML or EPUB bundling.",
            )),
        }
    }

    pub(crate) fn output(self) -> (Format, Use) {
        match self {
            Self::PdfSubset | Self::PdfWhole => (Format::Pdf, Use::Embedded),
            Self::HtmlBundle => (Format::Html, Use::Bundled),
            Self::EpubBundle => (Format::Epub, Use::Bundled),
        }
    }
}

impl From<PermissionUse> for FontPurpose {
    fn from(value: PermissionUse) -> Self {
        match value {
            PermissionUse::PdfSubset => Self::PdfEmbed { whole_font: false },
            PermissionUse::PdfWhole => Self::PdfEmbed { whole_font: true },
            PermissionUse::HtmlBundle => Self::HtmlBundle,
            PermissionUse::EpubBundle => Self::EpubBundle,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectFont {
    pub path: PathBuf,
    pub face: u32,
    pub sha256: String,
}

impl ProjectFont {
    pub(crate) fn validate(&self) -> Result<()> {
        validate_relative(&self.path)?;
        validate_digest(&self.sha256)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PermissionDocument {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Permission {
    pub id: String,
    #[serde(flatten)]
    pub font: ProjectFont,
    pub purpose: PermissionUse,
    pub basis: String,
    pub documents: Vec<PermissionDocument>,
}

impl Permission {
    fn id(&self) -> Result<String> {
        Ok(sha256(&serde_json::to_vec(&(
            &self.font,
            self.purpose,
            &self.basis,
            &self.documents,
        ))?))
    }

    fn validate(&self) -> Result<()> {
        self.font.validate()?;
        if self.basis.trim().is_empty() || self.id != self.id()? {
            return Err(invalid_store("Invalid font permission identity or basis."));
        }
        let mut paths = BTreeSet::new();
        for document in &self.documents {
            validate_relative(&document.path)?;
            validate_digest(&document.sha256)?;
            if !paths.insert(&document.path) {
                return Err(invalid_store("Duplicate font permission document."));
            }
        }
        Ok(())
    }

    pub(crate) fn verify_documents(&self, root: &Path) -> Result<()> {
        for document in &self.documents {
            let bytes = project_bytes(root, &document.path).map_err(|error| {
                let mut failure = Error::new("license_document_unavailable", error.to_string());
                failure.path = Some(document.path.clone());
                failure
            })?;
            if sha256(&bytes) != document.sha256 {
                let mut error = Error::new(
                    "license_document_changed",
                    "A permission document has changed.",
                );
                error.path = Some(document.path.clone());
                return Err(error);
            }
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Store {
    version: u32,
    permissions: Vec<Permission>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: 1,
            permissions: Vec::new(),
        }
    }
}

/// Lists the permissions stored in this workspace, without consulting the local font library.
pub fn list(project: &Path) -> Result<Vec<Permission>> {
    let root = project_root(project)?;
    font_permissions(&root)
}

/// Removes the exact permission record identified by the ID returned by list or add.
pub fn revoke(project: &Path, id: &str) -> Result<Permission> {
    let root = project_root(project)?;
    update(&root, |store| {
        let index = store
            .permissions
            .iter()
            .position(|record| record.id == id)
            .ok_or_else(|| Error::new("unknown_font_permission", "No such font permission."))?;
        Ok(store.permissions.remove(index))
    })
}

pub(crate) fn add(
    root: &Path,
    font: &ProjectFont,
    purpose: PermissionUse,
    basis: &str,
    documents: &[PathBuf],
) -> Result<Permission> {
    let basis = basis.trim();
    if basis.is_empty() {
        return Err(Error::new(
            "missing_permission_basis",
            "Specify the basis for this permission.",
        ));
    }
    let documents = documents
        .iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|path| {
            Ok(PermissionDocument {
                path: path.clone(),
                sha256: sha256(&project_bytes(root, path)?),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut record = Permission {
        id: String::new(),
        font: font.clone(),
        purpose,
        basis: basis.to_owned(),
        documents,
    };
    record.id = record.id()?;
    update(root, |store| {
        if sha256(&project_bytes(root, &font.path)?) != font.sha256 {
            return Err(Error::new(
                "font_changed",
                "The selected project font has changed.",
            ));
        }
        record.verify_documents(root)?;
        store.permissions.retain(|old| {
            old.font.path != font.path
                || (old.font.sha256 == font.sha256
                    && (old.font.face != font.face || old.purpose != purpose))
        });
        store.permissions.push(record.clone());
        store.permissions.sort_by(|a, b| {
            (&a.font.path, a.font.face, a.purpose).cmp(&(&b.font.path, b.font.face, b.purpose))
        });
        Ok(record)
    })
}

const PROJECT_NEXT_STEP: &str =
    "Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.";

/// Resolves `--project` to the canonical folder of a Golem workspace (ADR 0085).
pub(crate) fn project_root(project: &Path) -> Result<PathBuf> {
    let root = project.canonicalize().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => project_not_found(
            project,
            format!("No project folder at {}.", project.display()),
        ),
        io::ErrorKind::NotADirectory => not_a_project_folder(project),
        _ => error.into(),
    })?;
    if !root.is_dir() {
        return Err(not_a_project_folder(project));
    }
    project_file(&root, Path::new("manifest.toml")).map_err(|error| {
        if error.code == "not_found" {
            Error {
                path: Some(root.join("manifest.toml")),
                ..Error::new(
                    "project_manifest_not_found",
                    format!(
                        "No manifest.toml in {}. {PROJECT_NEXT_STEP}",
                        root.display()
                    ),
                )
            }
        } else {
            error
        }
    })?;
    Ok(root)
}

fn not_a_project_folder(project: &Path) -> Error {
    project_not_found(project, format!("{} is not a folder.", project.display()))
}

fn project_not_found(project: &Path, problem: String) -> Error {
    Error {
        path: Some(project.to_owned()),
        ..Error::new(
            "project_not_found",
            format!("{problem} {PROJECT_NEXT_STEP}"),
        )
    }
}

pub(crate) fn project_bytes(root: &Path, relative: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    project_file(root, relative)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn project_dir_files(
    root: &Path,
    relative_dir: &Path,
    keep: impl Fn(&str) -> bool,
    max_bytes: usize,
) -> Result<Vec<(PathBuf, String)>> {
    if !relative_dir.as_os_str().is_empty() {
        validate_relative(relative_dir)?;
    }
    store::project_dir_files(root, relative_dir, keep, max_bytes)
}

fn read_utf8_capped(file: File, max_bytes: usize) -> Option<String> {
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > max_bytes {
        return None;
    }
    String::from_utf8(bytes).ok()
}

pub(crate) fn font_permissions(root: &Path) -> Result<Vec<Permission>> {
    store::font_permissions(root)
}

fn project_file(root: &Path, relative: &Path) -> Result<File> {
    store::project_file(root, relative)
}

fn validate_relative(path: &Path) -> Result<()> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::Normal(segment) => parts.push(segment),
            _ => {
                return Err(Error::new(
                    "invalid_project_path",
                    "Expected a normalized workspace-relative path.",
                ));
            }
        }
    }
    if parts.is_empty() {
        return Err(Error::new(
            "invalid_project_path",
            "Expected a normalized workspace-relative path.",
        ));
    }
    let normalized = parts.iter().collect::<PathBuf>();
    let matches = if let (Some(raw), Some(norm)) = (path.to_str(), normalized.to_str()) {
        if cfg!(windows) {
            raw.replace('/', "\\") == norm
        } else {
            raw == norm
        }
    } else {
        normalized.as_os_str() == path.as_os_str()
    };
    if !matches {
        return Err(Error::new(
            "invalid_project_path",
            "Expected a normalized workspace-relative path.",
        ));
    }
    Ok(())
}

fn validate_digest(value: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(Error::new(
            "invalid_sha256",
            "Expected a lowercase hexadecimal SHA-256.",
        ));
    }
    Ok(())
}

fn parse_store(file: File) -> Result<Store> {
    if !file.metadata()?.is_file() {
        return Err(invalid_store("Use a regular font permissions file."));
    }
    let store: Store = serde_json::from_reader(BufReader::new(file))?;
    if store.version != 1 {
        return Err(invalid_store("Unknown font permissions version."));
    }
    let mut keys = BTreeSet::new();
    for record in &store.permissions {
        record.validate()?;
        if !keys.insert((&record.font.path, record.font.face, record.purpose)) {
            return Err(invalid_store(
                "Duplicate edition and use in font permissions.",
            ));
        }
    }
    Ok(store)
}

fn update<T>(root: &Path, edit: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
    store::update(root, edit)
}

#[cfg(unix)]
mod store {
    use super::{
        Error, Permission, Result, STORE_DIR, STORE_FILE, Store, invalid_store, parse_store,
        validate_relative,
    };
    use rustix::fs::{AtFlags, Mode, OFlags, mkdirat, open, openat, renameat, unlinkat};
    use rustix::io::Errno;
    use std::{
        fs::File,
        io::{self, Write},
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    const DIRECTORY: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    const REGULAR: OFlags = OFlags::RDONLY
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC)
        .union(OFlags::NONBLOCK);

    pub(super) fn font_permissions(root: &Path) -> Result<Vec<Permission>> {
        match store_directory(root, false)? {
            None => Ok(Vec::new()),
            Some(directory) => Ok(load(&directory)?.permissions),
        }
    }

    pub(super) fn project_file(root: &Path, relative: &Path) -> Result<File> {
        validate_relative(relative)?;
        let path = root.join(relative).canonicalize()?;
        let relative = path
            .strip_prefix(root)
            .ok()
            .filter(|relative| !relative.as_os_str().is_empty())
            .ok_or_else(|| {
                Error::new(
                    "invalid_project_path",
                    "Expected a regular file inside the workspace.",
                )
            })?;
        let mut directory = open(root, DIRECTORY, Mode::empty()).map_err(io::Error::from)?;
        let mut parts = relative.iter().peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                let file =
                    openat(&directory, part, REGULAR, Mode::empty()).map_err(io::Error::from)?;
                let file = File::from(file);
                if file.metadata()?.is_file() {
                    return Ok(file);
                }
                break;
            }
            directory =
                openat(&directory, part, DIRECTORY, Mode::empty()).map_err(io::Error::from)?;
        }
        Err(Error::new(
            "invalid_project_path",
            "Expected a regular file inside the workspace.",
        ))
    }

    pub(super) fn project_dir_files(
        root: &Path,
        relative_dir: &Path,
        keep: impl Fn(&str) -> bool,
        max_bytes: usize,
    ) -> Result<Vec<(PathBuf, String)>> {
        let dir_path = if relative_dir.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(relative_dir)
        };
        let canonical_dir = match dir_path.canonicalize() {
            Ok(path) => path,
            Err(_) => return Ok(Vec::new()),
        };
        let Ok(verified_rel) = canonical_dir.strip_prefix(root) else {
            return Ok(Vec::new());
        };
        let mut directory = match open(root, DIRECTORY, Mode::empty()) {
            Ok(fd) => fd,
            Err(_) => return Ok(Vec::new()),
        };
        for part in verified_rel.iter() {
            directory = match openat(&directory, part, DIRECTORY, Mode::empty()) {
                Ok(fd) => fd,
                Err(_) => return Ok(Vec::new()),
            };
        }
        let entries = match std::fs::read_dir(&canonical_dir) {
            Ok(entries) => entries,
            Err(_) => return Ok(Vec::new()),
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if !keep(name) {
                continue;
            }
            let Ok(fd) = openat(&directory, name, REGULAR, Mode::empty()) else {
                continue;
            };
            let canonical_file = match canonical_dir.join(name).canonicalize() {
                Ok(path) => path,
                Err(_) => continue,
            };
            if canonical_file.strip_prefix(root).is_err() {
                continue;
            }
            let Some(text) = super::read_utf8_capped(File::from(fd), max_bytes) else {
                continue;
            };
            let rel = if verified_rel.as_os_str().is_empty() {
                PathBuf::from(name)
            } else {
                let mut parts: Vec<String> = verified_rel
                    .components()
                    .filter_map(|c| match c {
                        std::path::Component::Normal(s) => s.to_str().map(ToOwned::to_owned),
                        _ => None,
                    })
                    .collect();
                parts.push(name.to_owned());
                PathBuf::from(parts.join("/"))
            };
            found.push((rel, text));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }

    fn store_directory(root: &Path, create: bool) -> Result<Option<File>> {
        let workspace = open(root, DIRECTORY, Mode::empty()).map_err(io::Error::from)?;
        if create {
            match mkdirat(
                &workspace,
                STORE_DIR,
                Mode::RWXU | Mode::RGRP | Mode::XGRP | Mode::ROTH | Mode::XOTH,
            ) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(io::Error::from(error).into()),
            }
        }
        match openat(&workspace, STORE_DIR, DIRECTORY, Mode::empty()) {
            Ok(directory) => Ok(Some(File::from(directory))),
            Err(Errno::NOENT) if !create => Ok(None),
            Err(Errno::LOOP | Errno::NOTDIR) => Err(invalid_store(
                "Use a regular .ktav directory inside the workspace.",
            )),
            Err(error) => Err(io::Error::from(error).into()),
        }
    }

    fn load(directory: &File) -> Result<Store> {
        let opened = match openat(directory, STORE_FILE, REGULAR, Mode::empty()) {
            Ok(file) => File::from(file),
            Err(Errno::NOENT) => return Ok(Store::default()),
            Err(Errno::LOOP) => return Err(invalid_store("Use a regular font permissions file.")),
            Err(error) => return Err(io::Error::from(error).into()),
        };
        parse_store(opened)
    }

    pub(super) fn update<T>(root: &Path, edit: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let directory = store_directory(root, true)?.expect("a successful creation opens .ktav");
        directory.lock()?;
        let mut store = load(&directory)?;
        let result = edit(&mut store)?;
        write_store(&directory, &store)?;
        Ok(result)
    }

    fn write_store(directory: &File, store: &Store) -> Result<()> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let (name, mut staging) = loop {
            let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
            let name = format!(".font-permissions.{}.{serial}.tmp", std::process::id());
            match openat(directory, name.as_str(), flags, Mode::RUSR | Mode::WUSR) {
                Ok(staging) => break (name, File::from(staging)),
                Err(Errno::EXIST) => continue,
                Err(error) => return Err(io::Error::from(error).into()),
            }
        };
        let result = (|| {
            serde_json::to_writer_pretty(&mut staging, store)?;
            staging.write_all(b"\n")?;
            staging.sync_all()?;
            renameat(directory, name.as_str(), directory, STORE_FILE).map_err(io::Error::from)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(directory, name.as_str(), AtFlags::empty());
        }
        result
    }
}

#[cfg(not(unix))]
mod store {
    use super::{
        Error, Permission, Result, STORE_DIR, STORE_FILE, Store, invalid_store, parse_store,
        validate_relative,
    };
    use crate::tempfile::NamedTempFile;
    use std::{
        fs::{self, File, OpenOptions},
        io::{self, Write},
        path::{Path, PathBuf},
    };

    const LOCK_FILE: &str = ".font-permissions.lock";

    pub(super) fn font_permissions(root: &Path) -> Result<Vec<Permission>> {
        let dir = root.join(STORE_DIR);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.file_type().is_dir() => load(&dir).map(|store| store.permissions),
            Ok(_) => Err(invalid_store(
                "Use a regular .ktav directory inside the workspace.",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn project_file(root: &Path, relative: &Path) -> Result<File> {
        validate_relative(relative)?;
        let path = root.join(relative).canonicalize()?;
        let relative = path
            .strip_prefix(root)
            .ok()
            .filter(|relative| !relative.as_os_str().is_empty())
            .ok_or_else(|| {
                Error::new(
                    "invalid_project_path",
                    "Expected a regular file inside the workspace.",
                )
            })?;
        let mut current = PathBuf::from(root);
        let mut parts = relative.iter().peekable();
        while let Some(part) = parts.next() {
            current.push(part);
            let meta = fs::symlink_metadata(&current)?;
            if meta.file_type().is_symlink() {
                break;
            }
            if parts.peek().is_none() && meta.file_type().is_file() {
                return Ok(File::open(&current)?);
            }
            if !meta.file_type().is_dir() {
                break;
            }
        }
        Err(Error::new(
            "invalid_project_path",
            "Expected a regular file inside the workspace.",
        ))
    }

    pub(super) fn project_dir_files(
        root: &Path,
        relative_dir: &Path,
        keep: impl Fn(&str) -> bool,
        max_bytes: usize,
    ) -> Result<Vec<(PathBuf, String)>> {
        let dir_path = if relative_dir.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(relative_dir)
        };
        let canonical_dir = match dir_path.canonicalize() {
            Ok(path) => path,
            Err(_) => return Ok(Vec::new()),
        };
        let Ok(verified_rel) = canonical_dir.strip_prefix(root) else {
            return Ok(Vec::new());
        };
        let mut current = PathBuf::from(root);
        for part in verified_rel.iter() {
            current.push(part);
            let Ok(meta) = fs::symlink_metadata(&current) else {
                return Ok(Vec::new());
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Ok(Vec::new());
            }
        }
        let entries = match fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(_) => return Ok(Vec::new()),
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if !keep(name) {
                continue;
            }
            let candidate = current.join(name);
            let Ok(meta) = fs::symlink_metadata(&candidate) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                continue;
            }
            let Ok(canonical_file) = candidate.canonicalize() else {
                continue;
            };
            if canonical_file.strip_prefix(root).is_err() {
                continue;
            }
            let Ok(file) = File::open(&candidate) else {
                continue;
            };
            let Some(text) = super::read_utf8_capped(file, max_bytes) else {
                continue;
            };
            let rel = if verified_rel.as_os_str().is_empty() {
                PathBuf::from(name)
            } else {
                let mut parts: Vec<String> = verified_rel
                    .components()
                    .filter_map(|c| match c {
                        std::path::Component::Normal(s) => s.to_str().map(ToOwned::to_owned),
                        _ => None,
                    })
                    .collect();
                parts.push(name.to_owned());
                PathBuf::from(parts.join("/"))
            };
            found.push((rel, text));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }

    fn ensure_store_directory(root: &Path) -> Result<PathBuf> {
        let dir = root.join(STORE_DIR);
        // Another process may create it first, so what is there decides.
        match fs::create_dir(&dir) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error.into()),
            _ => {}
        }
        if fs::symlink_metadata(&dir)?.file_type().is_dir() {
            Ok(dir)
        } else {
            Err(invalid_store(
                "Use a regular .ktav directory inside the workspace.",
            ))
        }
    }

    fn load(directory: &Path) -> Result<Store> {
        let path = directory.join(STORE_FILE);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                Err(invalid_store("Use a regular font permissions file."))
            }
            Ok(_) => parse_store(File::open(&path)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Store::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn update<T>(root: &Path, edit: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let directory = ensure_store_directory(root)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(LOCK_FILE))?;
        lock.lock()?;
        let mut store = load(&directory)?;
        let result = edit(&mut store)?;
        write_store(&directory, &store)?;
        Ok(result)
    }

    fn write_store(directory: &Path, store: &Store) -> Result<()> {
        let mut staging = NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut staging, store)?;
        staging.write_all(b"\n")?;
        staging.as_file().sync_all()?;
        staging
            .persist(directory.join(STORE_FILE))
            .map_err(|error| error.error)?;
        Ok(())
    }
}

fn invalid_store(message: &str) -> Error {
    Error::new("invalid_font_permissions", message)
}
