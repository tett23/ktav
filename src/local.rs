//! Persistent registrations of font files at their original paths.

use crate::{
    CopyItem, CopyResult, DocumentRole, Error, FontInfo, LicenseDocument, Origin, Result,
    copy_files, read_faces, sha256,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Registration {
    pub id: String,
    pub path: PathBuf,
}

/// Opens the same reference index for processes using the same state directory.
#[derive(Clone, Debug)]
pub struct LocalStore {
    directory: PathBuf,
}

#[derive(Default, Deserialize, Serialize)]
struct Index {
    registrations: BTreeMap<String, RegistrationEntry>,
    files: BTreeMap<PathBuf, IndexedFile>,
}

#[derive(Deserialize, Serialize)]
struct RegistrationEntry {
    registration: Registration,
    directory: bool,
    files: BTreeSet<PathBuf>,
}

#[derive(Deserialize, Serialize)]
struct IndexedFile {
    faces: Vec<FontInfo>,
    license: Option<Association>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Association {
    font_sha256: String,
    document: LicenseDocument,
}

impl LocalStore {
    pub fn open(state_dir: &Path) -> Result<Self> {
        let directory = state_dir.join("local");
        fs::create_dir_all(&directory)?;
        Ok(Self { directory })
    }

    /// Registers and indexes a file or a directory without moving its contents.
    pub fn register(&self, path: &Path) -> Result<Registration> {
        let path = path
            .canonicalize()
            .map_err(|error| file_error(path, error))?;
        let metadata = fs::metadata(&path).map_err(|error| file_error(&path, error))?;
        if !metadata.is_file() && !metadata.is_dir() {
            return Err(Error::new(
                "invalid_path",
                format!("Expected a file or directory at {}", path.display()),
            ));
        }

        let _lock = self.lock(true)?;
        let mut index = self.load()?;
        let registration = Registration {
            id: format!("ref-{}", path_digest(&path)),
            path,
        };
        index
            .registrations
            .entry(registration.id.clone())
            .or_insert_with(|| RegistrationEntry {
                registration: registration.clone(),
                directory: metadata.is_dir(),
                files: BTreeSet::new(),
            });
        index.scan(&registration.id, true)?;
        self.save(&index)?;
        Ok(registration)
    }

    pub fn registrations(&self) -> Result<Vec<Registration>> {
        let _lock = self.lock(false)?;
        Ok(self
            .load()?
            .registrations
            .into_values()
            .map(|entry| entry.registration)
            .collect())
    }

    /// Refreshes the index while retaining previously seen files that are missing.
    pub fn rescan(&self, registration_id: Option<&str>) -> Result<Vec<Registration>> {
        let _lock = self.lock(true)?;
        let mut index = self.load()?;
        let ids: Vec<String> = match registration_id {
            Some(id) => vec![id.to_owned()],
            None => index.registrations.keys().cloned().collect(),
        };
        let mut scanned = Vec::with_capacity(ids.len());
        for id in ids {
            scanned.push(index.scan(&id, false)?);
        }
        self.save(&index)?;
        Ok(scanned)
    }

    pub fn unregister(&self, registration_id: &str) -> Result<Registration> {
        let _lock = self.lock(true)?;
        let mut index = self.load()?;
        let removed = index
            .registrations
            .remove(registration_id)
            .ok_or_else(|| unknown_registration(registration_id))?;
        let referenced: BTreeSet<_> = index
            .registrations
            .values()
            .flat_map(|entry| &entry.files)
            .collect();
        index.files.retain(|path, _| referenced.contains(path));
        self.save(&index)?;
        Ok(removed.registration)
    }

    pub fn fonts(&self) -> Result<Vec<FontInfo>> {
        let _lock = self.lock(false)?;
        Ok(self
            .load()?
            .files
            .into_iter()
            .flat_map(|(path, file)| file.info(&path))
            .collect())
    }

    pub fn font(&self, font_id: &str) -> Result<FontInfo> {
        let _lock = self.lock(false)?;
        let index = self.load()?;
        let (path, file) = index.find(font_id)?;
        file.info(path)
            .into_iter()
            .find(|face| face.id == font_id)
            .ok_or_else(|| unknown_font(font_id))
    }

    /// Associates one document with all faces in the same file.
    pub fn set_license(&self, font_id: &str, document_path: &Path) -> Result<FontInfo> {
        let _lock = self.lock(true)?;
        let mut index = self.load()?;
        let (path, _) = index.find(font_id)?;
        let path = path.clone();
        let bytes = read_file(&path).map_err(|error| file_error(&path, error))?;
        let mut file = IndexedFile::read(&path, &bytes, None)?;
        if !file.faces.iter().any(|face| face.id == font_id) {
            return Err(unknown_font(font_id));
        }

        let document = document_path
            .canonicalize()
            .map_err(|error| file_error(document_path, error))?;
        let document_bytes = read_file(&document).map_err(|error| file_error(&document, error))?;
        file.license = Some(Association {
            font_sha256: sha256(&bytes),
            document: LicenseDocument {
                path: document,
                sha256: sha256(&document_bytes),
                role: DocumentRole::License,
            },
        });
        let face = file
            .info(&path)
            .into_iter()
            .find(|face| face.id == font_id)
            .ok_or_else(|| unknown_font(font_id))?;
        index.files.insert(path, file);
        self.save(&index)?;
        Ok(face)
    }

    /// Copies a reference font and its associated document after checking both hashes.
    pub fn copy(&self, font_id: &str, destination: &Path) -> Result<CopyResult> {
        let _lock = self.lock(false)?;
        let index = self.load()?;
        let (path, file) = index.find(font_id)?;
        let font = read_file(path).map_err(|error| file_error(path, error))?;
        let license = file.license.as_ref().ok_or_else(|| stale_license(path))?;
        if sha256(&font) != license.font_sha256 {
            return Err(stale_license(path));
        }

        let document_path = &license.document.path;
        let document =
            read_file(document_path).map_err(|error| file_error(document_path, error))?;
        if sha256(&document) != license.document.sha256 {
            return Err(stale_license(path));
        }

        let document_name = license_output_name(document_path)?;
        copy_files(
            destination,
            &[
                CopyItem {
                    name: path.file_name().ok_or_else(|| missing_filename(path))?,
                    bytes: &font,
                },
                CopyItem {
                    name: &document_name,
                    bytes: &document,
                },
            ],
        )
    }

    fn lock(&self, write: bool) -> Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join("references.lock"))?;
        if write {
            file.lock()?;
        } else {
            file.lock_shared()?;
        }
        Ok(file)
    }

    fn load(&self) -> Result<Index> {
        match File::open(self.directory.join("references.json")) {
            Ok(file) => Ok(serde_json::from_reader(BufReader::new(file))?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Index::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn save(&self, index: &Index) -> Result<()> {
        let mut file = crate::tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(&mut file, index)?;
        file.as_file().sync_all()?;
        file.persist(self.directory.join("references.json"))
            .map_err(|error| error.error)?;
        Ok(())
    }
}

impl Index {
    fn scan(&mut self, id: &str, initial: bool) -> Result<Registration> {
        let entry = self
            .registrations
            .get_mut(id)
            .ok_or_else(|| unknown_registration(id))?;
        let path = &entry.registration.path;
        let candidates = if entry.directory {
            directory_fonts(path)?
        } else {
            vec![path.clone()]
        };

        for path in candidates {
            let bytes = match read_file(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == io::ErrorKind::NotFound && !initial => continue,
                Err(error) => return Err(file_error(&path, error)),
            };
            let association = self.files.get(&path).and_then(|file| file.license.clone());
            let file = match IndexedFile::read(&path, &bytes, association) {
                Ok(file) => file,
                Err(error) if entry.directory && error.code == "invalid_font" => continue,
                Err(error) => return Err(error),
            };

            entry.files.insert(path.clone());
            self.files.insert(path, file);
        }

        Ok(entry.registration.clone())
    }

    fn find(&self, id: &str) -> Result<(&PathBuf, &IndexedFile)> {
        self.files
            .iter()
            .find(|(_, file)| file.faces.iter().any(|face| face.id == id))
            .ok_or_else(|| unknown_font(id))
    }
}

impl IndexedFile {
    fn read(path: &Path, bytes: &[u8], license: Option<Association>) -> Result<Self> {
        let sha256 = sha256(bytes);
        let location = path_digest(path);
        let faces = read_faces(bytes)
            .map_err(|error| {
                Error::new(error.code, format!("{}: {}", path.display(), error.message))
            })?
            .into_iter()
            .map(|metadata| FontInfo {
                id: format!("local-{location}:{}", metadata.face),
                origin: Origin::Local,
                family: metadata.family,
                style: metadata.style,
                version: metadata.version,
                source: None,
                source_url: None,
                path: path.to_owned(),
                face: metadata.face,
                sha256: sha256.clone(),
                licenses: vec![],
                license_kind: None,
                license_unconfirmed: true,
                available: true,
            })
            .collect();
        Ok(Self { faces, license })
    }

    fn info(&self, path: &Path) -> Vec<FontInfo> {
        let mut font = open_file(path).ok();
        let association = self.license.as_ref().filter(|license| {
            let mut bytes = Vec::new();
            font.as_mut()
                .is_some_and(|font| font.read_to_end(&mut bytes).is_ok())
                && sha256(&bytes) == license.font_sha256
                && read_file(&license.document.path)
                    .is_ok_and(|bytes| sha256(&bytes) == license.document.sha256)
        });

        self.faces
            .iter()
            .cloned()
            .map(|mut face| {
                face.available = font.is_some();
                face.license_unconfirmed = association.is_none();
                if let Some(association) = association {
                    face.licenses.push(association.document.clone());
                }
                face
            })
            .collect()
    }
}

fn directory_fonts(root: &Path) -> Result<Vec<PathBuf>> {
    match root.canonicalize() {
        Ok(path) if path == root => {}
        Ok(_) => return Ok(Vec::new()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(file_error(root, error)),
    }

    let mut fonts = Vec::new();
    let mut directories = vec![root.to_owned()];
    while let Some(path) = directories.pop() {
        for entry in fs::read_dir(&path).map_err(|error| file_error(&path, error))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file() && is_font_path(&path) {
                fonts.push(path);
            }
        }
    }
    fonts.sort_unstable();
    Ok(fonts)
}

fn is_font_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["ttf", "otf", "ttc", "otc"]
                .iter()
                .any(|font_extension| extension.eq_ignore_ascii_case(font_extension))
        })
}

fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = open_file(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn open_file(path: &Path) -> io::Result<File> {
    if path.canonicalize()? != path || !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "The registered file is no longer at its original location",
        ));
    }
    File::open(path)
}

fn path_digest(path: &Path) -> String {
    sha256(path.as_os_str().as_encoded_bytes())
}

/// Preserves a LICENSE prefix or adds it to a document filename.
pub fn license_output_name(path: &Path) -> Result<OsString> {
    let name = path.file_name().ok_or_else(|| missing_filename(path))?;
    if name.as_encoded_bytes().starts_with(b"LICENSE") {
        Ok(name.to_owned())
    } else {
        let mut prefixed = OsString::from("LICENSE-");
        prefixed.push(name);
        Ok(prefixed)
    }
}

fn missing_filename(path: &Path) -> Error {
    Error::new(
        "invalid_filename",
        format!("Missing filename at {}", path.display()),
    )
}

fn unknown_registration(id: &str) -> Error {
    Error::new(
        "unknown_registration",
        format!("Unknown registration: {id}"),
    )
}

fn unknown_font(id: &str) -> Error {
    Error::new("unknown_font", format!("Unknown local font: {id}"))
}

fn stale_license(path: &Path) -> Error {
    Error::new(
        "license_unconfirmed",
        format!(
            "The font and its license have not been confirmed: {}",
            path.display()
        ),
    )
}

fn file_error(path: &Path, error: io::Error) -> Error {
    let error = Error::from(error);
    Error::new(error.code, format!("{}: {}", path.display(), error.message))
}
