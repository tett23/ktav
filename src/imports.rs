//! Local copies of user-supplied fonts and their associated documentation.

use crate::{
    CopyItem, CopyResult, DocumentRole, Error, FontInfo, LicenseDocument, Origin, Result,
    copy_files, local::license_output_name, read_faces, sha256,
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Write},
    path::{Component, Path, PathBuf},
};

/// Manages imported packages in a state directory shared with the reference index.
#[derive(Clone, Debug)]
pub struct Imports {
    directory: PathBuf,
}

/// Evidence from a file or a UTF-8 license body to keep with an import.
#[derive(Clone, Debug)]
pub enum LicenseSource {
    Path(PathBuf),
    Text(Vec<u8>),
}

#[derive(Clone, Deserialize, Serialize)]
struct Blob {
    name: String,
    digest: String,
}

#[derive(Deserialize, Serialize)]
struct StoredDocument {
    blob: Blob,
    role: DocumentRole,
}

#[derive(Deserialize, Serialize)]
struct Face {
    index: u32,
    family: String,
    style: String,
    version: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Record {
    original: PathBuf,
    #[serde(default)]
    source_url: Option<String>,
    font: Blob,
    faces: Vec<Face>,
    documents: Vec<StoredDocument>,
}

struct Payload {
    blob: Blob,
    bytes: Vec<u8>,
}

struct Document {
    payload: Payload,
    role: DocumentRole,
}

impl Imports {
    pub fn open(state_dir: &Path) -> Result<Self> {
        let directory = state_dir.join("local/fonts");
        fs::create_dir_all(&directory)?;
        Ok(Self {
            directory: directory.canonicalize()?,
        })
    }

    /// Imports a font and optional private documents and public notices.
    pub fn import(
        &self,
        font: &Path,
        licenses: &[PathBuf],
        notices: &[PathBuf],
    ) -> Result<Vec<FontInfo>> {
        let licenses: Vec<_> = licenses.iter().cloned().map(LicenseSource::Path).collect();
        self.import_with_source(font, &licenses, notices, None)
    }

    /// Imports a font with its optional source URL and private license evidence.
    pub fn import_with_source(
        &self,
        font: &Path,
        licenses: &[LicenseSource],
        notices: &[PathBuf],
        source_url: Option<&str>,
    ) -> Result<Vec<FontInfo>> {
        if let Some(url) = source_url {
            check_source_url(url)?;
        }
        let original = font
            .canonicalize()
            .map_err(|error| path_error(font, error))?;
        let font = Payload::read(&original)?;
        let documents = licenses
            .iter()
            .map(|license| match license {
                LicenseSource::Path(path) => Document::read(path, DocumentRole::Private),
                LicenseSource::Text(text) => Document::license_text(text),
            })
            .chain(
                notices
                    .iter()
                    .map(|path| Document::read(path, DocumentRole::Notice)),
            )
            .collect::<Result<Vec<_>>>()?;
        let _lock = self.lock(true)?;
        self.publish(original, font, documents, source_url, true)
    }

    pub fn fonts(&self) -> Result<Vec<FontInfo>> {
        let _lock = self.lock(false)?;
        let mut entries = fs::read_dir(&self.directory)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_unstable_by_key(|entry| entry.file_name());
        let mut fonts = Vec::new();
        for entry in entries {
            let name = entry.file_name();
            if let Some(key) = name.to_str().filter(|key| is_group_key(key))
                && entry.file_type()?.is_dir()
            {
                let directory = entry.path();
                let record = Record::open(&directory)?;
                fonts.extend(record.fonts(&directory, key));
            }
        }
        Ok(fonts)
    }

    pub fn font(&self, font_id: &str) -> Result<FontInfo> {
        let _lock = self.lock(false)?;
        let (directory, record, key, _) = self.entry(font_id)?;
        record
            .fonts(&directory, key)
            .into_iter()
            .find(|face| face.id == font_id)
            .ok_or_else(|| unknown_font(font_id))
    }

    /// Adds a private document to a new package, keeping the previous version.
    pub fn set_license(&self, font_id: &str, document: &Path) -> Result<FontInfo> {
        self.add_license(font_id, || Document::read(document, DocumentRole::Private))
    }

    pub(crate) fn set_license_text(&self, font_id: &str, text: &[u8]) -> Result<FontInfo> {
        let document = Document::license_text(text)?;
        self.add_license(font_id, || Ok(document))
    }

    fn add_license(
        &self,
        font_id: &str,
        read_document: impl FnOnce() -> Result<Document>,
    ) -> Result<FontInfo> {
        let _lock = self.lock(true)?;
        let (directory, record, _, face) = self.entry(font_id)?;
        let font = Payload::verified(&record.font_path(&directory), &record.font)?;
        let mut documents = record
            .documents
            .iter()
            .enumerate()
            .map(|(index, document)| {
                let path = document_path(&directory, index, &document.blob);
                Ok(Document {
                    payload: Payload::verified(&path, &document.blob)?,
                    role: document.role,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        documents.push(read_document()?);
        self.publish(
            record.original,
            font,
            documents,
            record.source_url.as_deref(),
            false,
        )?
        .into_iter()
        .find(|entry| entry.face == face)
        .ok_or_else(|| unknown_font(font_id))
    }

    pub(crate) fn set_source_url(&self, font_id: &str, url: Option<&str>) -> Result<FontInfo> {
        if let Some(url) = url {
            check_source_url(url)?;
        }
        let _lock = self.lock(true)?;
        let (directory, mut record, key, _) = self.entry(font_id)?;
        record.update_source_url(&directory, url)?;
        record
            .fonts(&directory, key)
            .into_iter()
            .find(|entry| entry.id == font_id)
            .ok_or_else(|| unknown_font(font_id))
    }

    /// Copies an imported font, attaching public notices only for ordinary copies.
    pub fn copy(&self, font_id: &str, destination: &Path, local_use: bool) -> Result<CopyResult> {
        let _lock = self.lock(false)?;
        let (directory, record, _, _) = self.entry(font_id)?;
        let font = Payload::verified(&record.font_path(&directory), &record.font)?;
        let mut documents = Vec::<(OsString, Vec<u8>)>::new();
        if !local_use {
            for (index, document) in record.documents.iter().enumerate() {
                if document.role == DocumentRole::Notice {
                    let path = document_path(&directory, index, &document.blob);
                    let bytes = Payload::verified(&path, &document.blob)?.bytes;
                    let filename = license_output_name(Path::new(&document.blob.name))?;
                    documents.push((filename, bytes));
                }
            }
            if documents.is_empty() {
                return Err(Error::new(
                    "license_unconfirmed",
                    format!("No public notices are set for {font_id}"),
                ));
            }
        }

        let mut items = Vec::with_capacity(1 + documents.len());
        items.push(CopyItem {
            name: std::ffi::OsStr::new(&font.blob.name),
            bytes: &font.bytes,
        });
        items.extend(
            documents
                .iter()
                .map(|(name, bytes)| CopyItem { name, bytes }),
        );
        copy_files(destination, &items)
    }

    // The caller holds the exclusive import lock across lookup and publication.
    fn publish(
        &self,
        original: PathBuf,
        font: Payload,
        mut documents: Vec<Document>,
        source_url: Option<&str>,
        replace_source_url: bool,
    ) -> Result<Vec<FontInfo>> {
        let faces: Vec<Face> = read_faces(&font.bytes)
            .map_err(|error| {
                Error::new(
                    error.code,
                    format!("{}: {}", original.display(), error.message),
                )
            })?
            .into_iter()
            .map(|face| Face {
                index: face.face,
                family: face.family,
                style: face.style,
                version: face.version,
            })
            .collect();
        documents.sort_unstable_by(|left, right| {
            let key = |doc: &Document| doc.role == DocumentRole::Notice;
            key(left)
                .cmp(&key(right))
                .then(left.payload.blob.digest.cmp(&right.payload.blob.digest))
                .then(left.payload.blob.name.cmp(&right.payload.blob.name))
        });
        documents.dedup_by(|left, right| {
            left.role == right.role && left.payload.blob.digest == right.payload.blob.digest
        });

        let key = group_key(&font, &documents);
        let destination = self.directory.join(&key);
        if destination.is_dir() {
            let mut existing = Record::open(&destination)?;
            existing.verify(&destination)?;
            if source_url.is_some() && (replace_source_url || existing.source_url.is_none()) {
                existing.update_source_url(&destination, source_url)?;
            }
            return Ok(existing.fonts(&destination, &key));
        }

        let temporary = crate::tempfile::tempdir_in(&self.directory)?;
        let record = Record {
            original,
            source_url: source_url.map(str::to_owned),
            font: font.blob,
            faces,
            documents: documents
                .iter()
                .map(|document| StoredDocument {
                    blob: document.payload.blob.clone(),
                    role: document.role,
                })
                .collect(),
        };
        write_file(&record.font_path(temporary.path()), &font.bytes)?;
        for (index, document) in documents.iter().enumerate() {
            write_file(
                &document_path(temporary.path(), index, &document.payload.blob),
                &document.payload.bytes,
            )?;
        }
        write_file(
            &temporary.path().join("record.json"),
            &serde_json::to_vec(&record)?,
        )?;
        fs::rename(temporary.path(), &destination)?;
        Ok(record.fonts(&destination, &key))
    }

    fn entry<'a>(&self, font_id: &'a str) -> Result<(PathBuf, Record, &'a str, u32)> {
        let Some((key, face)) = font_id.split_once(':').filter(|(key, _)| is_group_key(key)) else {
            return Err(unknown_font(font_id));
        };
        let face: u32 = face.parse().map_err(|_| unknown_font(font_id))?;
        if format!("{key}:{face}") != font_id {
            return Err(unknown_font(font_id));
        }

        let directory = self.directory.join(key);
        let record = Record::open(&directory).map_err(|error| {
            if error.code == "not_found" {
                unknown_font(font_id)
            } else {
                error
            }
        })?;
        if !record.faces.iter().any(|item| item.index == face) {
            return Err(unknown_font(font_id));
        }
        Ok((directory, record, key, face))
    }

    fn lock(&self, write: bool) -> Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join(".lock"))?;
        if write {
            file.lock()?;
        } else {
            file.lock_shared()?;
        }
        Ok(file)
    }
}

impl Record {
    fn open(directory: &Path) -> Result<Self> {
        let path = directory.join("record.json");
        let file = File::open(&path).map_err(|error| path_error(&path, error))?;
        let record: Self = serde_json::from_reader(BufReader::new(file))?;
        if !valid_name(&record.font.name)
            || record
                .documents
                .iter()
                .any(|document| !valid_name(&document.blob.name))
        {
            return Err(Error::new(
                "invalid_filename",
                format!("An import contains an invalid filename: {}", path.display()),
            ));
        }
        Ok(record)
    }

    fn update_source_url(&mut self, directory: &Path, url: Option<&str>) -> Result<()> {
        if self.source_url.as_deref() != url {
            self.source_url = url.map(str::to_owned);
            let mut staged = crate::tempfile::NamedTempFile::new_in(directory)?;
            serde_json::to_writer(&mut staged, self)?;
            staged.as_file().sync_all()?;
            staged
                .persist(directory.join("record.json"))
                .map_err(|error| error.error)?;
        }
        Ok(())
    }

    fn font_path(&self, directory: &Path) -> PathBuf {
        directory.join("font").join(&self.font.name)
    }

    fn verify(&self, directory: &Path) -> Result<()> {
        Payload::verified(&self.font_path(directory), &self.font)?;
        for (index, document) in self.documents.iter().enumerate() {
            let path = document_path(directory, index, &document.blob);
            Payload::verified(&path, &document.blob)?;
        }
        Ok(())
    }

    fn fonts(&self, directory: &Path, key: &str) -> Vec<FontInfo> {
        let path = self.font_path(directory);
        let available = path.is_file();
        let licenses: Vec<_> = self
            .documents
            .iter()
            .enumerate()
            .map(|(index, document)| LicenseDocument {
                path: document_path(directory, index, &document.blob),
                sha256: document.blob.digest.clone(),
                role: document.role,
            })
            .collect();

        self.faces
            .iter()
            .map(|face| FontInfo {
                id: format!("{key}:{}", face.index),
                origin: Origin::Import,
                family: face.family.clone(),
                style: face.style.clone(),
                version: face.version.clone(),
                source: Some(self.original.display().to_string()),
                source_url: self.source_url.clone(),
                path: path.clone(),
                face: face.index,
                sha256: self.font.digest.clone(),
                licenses: licenses.clone(),
                license_kind: None,
                license_unconfirmed: true,
                available,
            })
            .collect()
    }
}

impl Payload {
    fn read(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| valid_name(name))
            .ok_or_else(|| {
                Error::new(
                    "invalid_filename",
                    format!("Expected a filename at {}", path.display()),
                )
            })?
            .to_owned();
        let bytes = read_regular(path)?;
        Ok(Self {
            blob: Blob {
                name,
                digest: sha256(&bytes),
            },
            bytes,
        })
    }

    fn verified(path: &Path, expected: &Blob) -> Result<Self> {
        let file = Self::read(path)?;
        if file.blob.digest == expected.digest {
            Ok(file)
        } else {
            Err(Error::new(
                "hash_mismatch",
                format!("The imported file has changed: {}", path.display()),
            ))
        }
    }
}

impl Document {
    fn license_text(text: &[u8]) -> Result<Self> {
        if text.is_empty() || std::str::from_utf8(text).is_err() {
            return Err(Error::new(
                "invalid_license_text",
                "Expected non-empty UTF-8 license text",
            ));
        }
        Ok(Self {
            payload: Payload {
                blob: Blob {
                    name: "license.txt".into(),
                    digest: sha256(text),
                },
                bytes: text.to_vec(),
            },
            role: DocumentRole::Private,
        })
    }

    fn read(path: &Path, role: DocumentRole) -> Result<Self> {
        Ok(Self {
            payload: Payload::read(path)?,
            role,
        })
    }
}

/// Checks the syntax of a source URL without normalizing or fetching it.
pub fn check_source_url(url: &str) -> Result<()> {
    let valid = |url: &str| {
        let Some((scheme, tail)) = url.split_once("://") else {
            return false;
        };
        let authority = tail.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.split(':').next().unwrap_or_default();
        url.len() <= 2048
            && (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !host.is_empty()
            && !url
                .bytes()
                .any(|byte| byte == b' ' || byte.is_ascii_control())
            && authority.is_ascii()
            && !authority.contains(['@', '<', '>', '"', '{', '}', '|', '\\', '^', '`'])
    };
    if !valid(url) {
        return Err(Error::new(
            "invalid_url",
            "Expected an HTTP or HTTPS source URL",
        ));
    }
    Ok(())
}

fn group_key(font: &Payload, documents: &[Document]) -> String {
    let mut evidence = format!("ktav-import-1\n{}\n", font.blob.digest);
    for document in documents {
        let usage = match document.role {
            DocumentRole::License => "license",
            DocumentRole::Notice => "notice",
            DocumentRole::Private => "private",
        };
        evidence.push_str(usage);
        evidence.push_str(&document.payload.blob.digest);
        evidence.push('\n');
    }
    format!("import-{}", sha256(evidence.as_bytes()))
}

fn is_group_key(key: &str) -> bool {
    key.strip_prefix("import-").is_some_and(|digest| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    })
}

fn valid_name(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(part)) if part == name)
        && components.next().is_none()
}

fn document_path(directory: &Path, index: usize, blob: &Blob) -> PathBuf {
    directory
        .join("documents")
        .join(index.to_string())
        .join(&blob.name)
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn read_regular(path: &Path) -> Result<Vec<u8>> {
    let metadata = fs::metadata(path).map_err(|error| path_error(path, error))?;
    if !metadata.is_file() {
        return Err(Error::new(
            "invalid_path",
            format!("Expected a file at {}", path.display()),
        ));
    }
    fs::read(path).map_err(|error| path_error(path, error))
}

fn path_error(path: &Path, error: io::Error) -> Error {
    let error = Error::from(error);
    Error::new(error.code, format!("{}: {}", path.display(), error.message))
}

fn unknown_font(font_id: &str) -> Error {
    Error::new("unknown_font", format!("Unknown imported font: {font_id}"))
}
