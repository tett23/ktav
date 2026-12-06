//! Portable permissions for the font editions in a Golem workspace.
use crate::{
    Error, FontPurpose, Result,
    license::{Format, Use},
    sha256,
};
use rustix::fs::{AtFlags, Mode, OFlags, mkdirat, open, openat, renameat, unlinkat};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, BufReader, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const STORE_DIR: &str = ".ktav";
const STORE_FILE: &str = "font-permissions.json";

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

pub(crate) fn project_root(project: &Path) -> Result<PathBuf> {
    let root = project.canonicalize()?;
    project_file(&root, Path::new("manifest.toml"))?;
    Ok(root)
}

pub(crate) fn project_bytes(root: &Path, relative: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    project_file(root, relative)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn font_permissions(root: &Path) -> Result<Vec<Permission>> {
    match store_directory(root, false)? {
        None => Ok(Vec::new()),
        Some(directory) => Ok(load(&directory)?.permissions),
    }
}

fn project_file(root: &Path, relative: &Path) -> Result<File> {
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
            let file = openat(&directory, part, REGULAR, Mode::empty()).map_err(io::Error::from)?;
            let file = File::from(file);
            if file.metadata()?.is_file() {
                return Ok(file);
            }
            break;
        }
        directory = openat(&directory, part, DIRECTORY, Mode::empty()).map_err(io::Error::from)?;
    }
    Err(Error::new(
        "invalid_project_path",
        "Expected a regular file inside the workspace.",
    ))
}

fn validate_relative(path: &Path) -> Result<()> {
    let normalized = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(segment) => Some(segment),
            _ => None,
        })
        .collect::<PathBuf>();
    if normalized.as_os_str().is_empty() || normalized.as_os_str() != path.as_os_str() {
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

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

const REGULAR: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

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
    if !opened.metadata()?.is_file() {
        return Err(invalid_store("Use a regular font permissions file."));
    }
    let store: Store = serde_json::from_reader(BufReader::new(opened))?;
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

fn invalid_store(message: &str) -> Error {
    Error::new("invalid_font_permissions", message)
}
