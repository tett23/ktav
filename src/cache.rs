//! Local extraction cache for verified catalog fonts and their documents.

use crate::catalog::Catalog;
use crate::local::license_output_name;
use crate::{CopyItem, CopyResult, Error, FontInfo, Origin, Result, copy_files, sha256};
use serde::Serialize;
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

const BUNDLE_PREFIX: &str = "bundle-";
const STAGING_PREFIX: &str = ".extract-";

#[derive(Debug)]
pub struct Cache {
    directory: PathBuf,
    lock: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FetchResult {
    pub id: String,
    pub reused: bool,
}

struct Bundle {
    files: Vec<Vec<u8>>,
    reused: bool,
}

impl Cache {
    pub fn open(state: &Path) -> Result<Self> {
        let parent = state.join("cache");
        Ok(Self {
            directory: parent.join("fonts"),
            lock: parent.join("fonts.lock"),
        })
    }

    /// Extract or reuse one complete, verified bundle for a current catalog font.
    pub fn fetch(&self, catalog: &Catalog, font: &FontInfo) -> Result<FetchResult> {
        let font = catalog_font(catalog, font)?;
        let _lock = self.lock()?;
        let bundle = self.bundle(catalog, font)?;
        Ok(FetchResult {
            id: font.id.clone(),
            reused: bundle.reused,
        })
    }

    /// Copy the font and accompanying documents while retaining the cache lock.
    pub fn copy(
        &self,
        catalog: &Catalog,
        font: &FontInfo,
        destination: &Path,
    ) -> Result<CopyResult> {
        let font = catalog_font(catalog, font)?;
        let _lock = self.lock()?;
        let mut names = vec![
            font.path
                .file_name()
                .ok_or_else(|| Error::new("invalid_catalog", "Catalog font has no file name"))?
                .to_os_string(),
        ];
        for document in &font.licenses {
            names.push(license_output_name(&document.path)?);
        }
        let bundle = self.bundle(catalog, font)?;
        let files = names
            .iter()
            .zip(&bundle.files)
            .map(|(name, bytes)| CopyItem { name, bytes })
            .collect::<Vec<_>>();
        copy_files(destination, &files)
    }

    /// Remove managed bundles and abandoned extraction directories.
    pub fn clear(&self) -> Result<usize> {
        let _lock = self.lock()?;
        let mut deleted = 0;
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let kind = entry.file_type()?;
            if kind.is_dir() && is_bundle_name(&name) {
                fs::remove_dir_all(entry.path())?;
                deleted += 1;
            } else if kind.is_dir() && is_staging_name(&name) {
                fs::remove_dir_all(entry.path())?;
            }
        }
        Ok(deleted)
    }

    fn lock(&self) -> Result<File> {
        let parent = self.lock.parent().ok_or_else(|| {
            Error::new("invalid_cache", "The cache lock needs a parent directory")
        })?;
        ensure_directory(parent)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.lock)?;
        file.lock()?;
        ensure_directory(&self.directory)?;
        Ok(file)
    }

    fn bundle(&self, catalog: &Catalog, font: &FontInfo) -> Result<Bundle> {
        let paths = std::iter::once((font.path.as_path(), font.sha256.as_str()))
            .chain(
                font.licenses
                    .iter()
                    .map(|doc| (doc.path.as_path(), doc.sha256.as_str())),
            )
            .collect::<Vec<_>>();
        // Do not include the font ID or face number. Faces in the same
        // collection reference the same file and documents.
        let key = sha256(&serde_json::to_vec(&(&font.source, &font.version, &paths))?);
        let entry = self.directory.join(format!("{BUNDLE_PREFIX}{key}"));
        if let Some(files) = verified_contents(&entry, &paths)? {
            return Ok(Bundle {
                files,
                reused: true,
            });
        }

        let files = paths
            .iter()
            .map(|(path, hash)| {
                let data = catalog.bytes(path)?;
                if sha256(&data) != *hash {
                    return Err(Error::new(
                        "hash_mismatch",
                        format!("Catalog member {}: SHA-256 mismatch", path.display()),
                    ));
                }
                Ok(data)
            })
            .collect::<Result<Vec<_>>>()?;
        let staging = crate::tempfile::Builder::new()
            .prefix(STAGING_PREFIX)
            .tempdir_in(&self.directory)?;
        for (index, bytes) in files.iter().enumerate() {
            fs::write(staging.path().join(index.to_string()), bytes)?;
        }
        remove_invalid_entry(&entry)?;
        fs::rename(staging.path(), &entry)?;
        Ok(Bundle {
            files,
            reused: false,
        })
    }
}

fn catalog_font<'a>(catalog: &'a Catalog, font: &FontInfo) -> Result<&'a FontInfo> {
    if font.origin != Origin::Catalog {
        return Err(Error::new(
            "not_catalog_font",
            "Only catalog fonts can be fetched",
        ));
    }
    catalog
        .fonts()
        .iter()
        .find(|candidate| candidate.id == font.id)
        .ok_or_else(|| Error::new("not_found", format!("No catalog font {}", font.id)))
}

fn verified_contents(entry: &Path, paths: &[(&Path, &str)]) -> Result<Option<Vec<Vec<u8>>>> {
    if !metadata(entry)?.is_some_and(|metadata| metadata.is_dir()) {
        return Ok(None);
    }
    let mut files = Vec::with_capacity(paths.len());
    for (index, (_, digest)) in paths.iter().enumerate() {
        let path = entry.join(index.to_string());
        if !metadata(&path)?.is_some_and(|metadata| metadata.is_file()) {
            return Ok(None);
        }
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if sha256(&data) != *digest {
            return Ok(None);
        }
        files.push(data);
    }
    Ok(Some(files))
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn ensure_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    if !metadata(path)?.is_some_and(|metadata| metadata.is_dir()) {
        return Err(Error::new(
            "invalid_cache",
            format!("Cache directory {} is not a directory", path.display()),
        ));
    }
    Ok(())
}

fn remove_invalid_entry(path: &Path) -> Result<()> {
    if let Some(metadata) = metadata(path)? {
        if metadata.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn is_bundle_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix(BUNDLE_PREFIX))
        .is_some_and(|key| {
            key.len() == 64
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

fn is_staging_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix(STAGING_PREFIX))
        .is_some_and(|suffix| {
            suffix.len() == 6 && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}
