//! Shared font catalog and project font management operations.

pub mod base64;
pub mod cache;
pub mod catalog;
pub mod compose;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
mod compose_cff;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
mod compose_color;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
mod compose_emoji;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
mod compose_identity;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
mod compose_layout;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub mod compose_ttf;
pub mod deflate;
mod embedded_license;
mod font_data;
#[doc(hidden)]
pub mod fuzzing;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub mod glyphs;
pub mod gzip;
pub mod imports;
mod library;
pub mod license;
pub mod local;
pub mod matching;
mod model;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub mod permissions;
mod platform;
pub mod probe;
mod purpose;
mod sfnt;
pub mod sha256;
mod system;
pub mod tar;
pub mod tempfile;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
mod var_instance;
pub mod zip;

pub use embedded_license::{
    EmbeddedLicense, EmbeddedName, EmbeddedText, EmbeddingFlags, LicenseStatus,
};
pub use imports::{LicenseSource, check_source_url};
pub use library::{
    FontSearchEntry, FontSearchResult, InstallResult, Library, PreparedFont, default_state_dir,
    default_system_font_index,
};
pub use model::{DocumentRole, Error, FontInfo, LicenseDocument, LicenseKind, Origin, Result};
pub use purpose::{FontPurpose, FontSelection, FontSelectionBasis};
pub use sfnt::{FaceMetadata, read_faces};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

#[cfg(test)]
pub(crate) mod sha256_test_observer {
    use std::cell::RefCell;

    thread_local! {
        static INPUTS: RefCell<Vec<(Vec<u8>, usize)>> = const { RefCell::new(Vec::new()) };
    }

    pub(crate) fn observe(bytes: &[u8]) {
        INPUTS.with_borrow_mut(|inputs| {
            for (input, count) in inputs {
                *count += usize::from(input == bytes);
            }
        });
    }

    pub(crate) fn count<T>(inputs: &[&[u8]], run: impl FnOnce() -> T) -> (T, Vec<usize>) {
        INPUTS.with_borrow_mut(|tracked| {
            *tracked = inputs.iter().map(|input| (input.to_vec(), 0)).collect();
        });
        let output = run();
        let counts = INPUTS.with_borrow_mut(|tracked| tracked.drain(..).map(|(_, n)| n).collect());
        (output, counts)
    }
}

/// Returns a lowercase hexadecimal SHA-256 digest.
pub fn sha256(bytes: &[u8]) -> String {
    #[cfg(test)]
    sha256_test_observer::observe(bytes);
    sha256::hex(sha256::digest(bytes))
}

/// Searches family names and styles in the given order.
pub fn search<'a>(
    fonts: impl IntoIterator<Item = &'a FontInfo>,
    query: Option<&str>,
    origin: Option<Origin>,
) -> Vec<&'a FontInfo> {
    let query = SearchQuery::new(query, origin);
    fonts
        .into_iter()
        .filter(|font| query.matches(font))
        .collect()
}

pub(crate) struct SearchQuery {
    text: String,
    origin: Option<Origin>,
}

impl SearchQuery {
    fn new(query: Option<&str>, origin: Option<Origin>) -> Self {
        Self {
            text: query.unwrap_or("").trim().to_lowercase(),
            origin,
        }
    }

    fn matches(&self, font: &FontInfo) -> bool {
        self.origin.is_none_or(|origin| {
            origin == font.origin || (origin == Origin::Local && font.origin == Origin::Import)
        }) && (self.text.is_empty()
            || format!("{} {}", font.family, font.style)
                .to_lowercase()
                .contains(&self.text))
    }
}

// Advance through one matching row of a nonempty range and report whether to emit it.
fn take_search_match(range: &mut std::ops::Range<usize>) -> bool {
    range.end -= 1;
    let selected = range.start == 0;
    range.start = range.start.saturating_sub(1);
    selected
}

/// A file already selected and verified by the catalog or local font library.
pub struct CopyItem<'a> {
    pub name: &'a OsStr,
    pub bytes: &'a [u8],
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct CopyResult {
    pub saved: Vec<PathBuf>,
    pub reused: Vec<PathBuf>,
}

/// Copies a set of files into a caller-selected destination.
pub fn copy_files(destination: &Path, items: &[CopyItem<'_>]) -> Result<CopyResult> {
    let mut files = BTreeMap::new();
    for item in items {
        let mut components = Path::new(item.name).components();
        if !matches!(components.next(), Some(Component::Normal(name)) if name == item.name)
            || components.next().is_some()
        {
            return Err(Error::new(
                "invalid_filename",
                format!(
                    "Expected a file name, got {}",
                    Path::new(item.name).display()
                ),
            ));
        }

        let path = destination.join(item.name);
        if let Some(previous) = files.insert(path.clone(), item.bytes)
            && previous != item.bytes
        {
            return Err(conflict(&path));
        }
    }

    let mut result = CopyResult::default();
    let mut pending = Vec::new();
    for (path, bytes) in files {
        if already_present(&path, bytes)? {
            result.reused.push(path);
        } else {
            pending.push((path, bytes));
        }
    }
    if pending.is_empty() {
        return Ok(result);
    }

    fs::create_dir_all(destination)?;
    let staged: Vec<_> = pending
        .into_iter()
        .map(|(path, bytes)| {
            let mut tempfile = tempfile::NamedTempFile::new_in(destination)?;
            tempfile.write_all(bytes)?;
            Ok::<_, Error>((path, bytes, tempfile))
        })
        .collect::<Result<_>>()?;

    for (path, bytes, tempfile) in staged {
        match publish(tempfile, &path, bytes) {
            Ok(true) => result.saved.push(path),
            Ok(false) => result.reused.push(path),
            Err(error) => {
                for saved in &result.saved {
                    if let Err(rollback) = fs::remove_file(saved) {
                        return Err(Error::new(
                            "rollback_failed",
                            format!("{error}. Could not remove {}: {rollback}", saved.display()),
                        ));
                    }
                }
                return Err(error);
            }
        }
    }
    Ok(result)
}

fn already_present(path: &Path, bytes: &[u8]) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.is_file() && fs::read(path)? == bytes {
                Ok(true)
            } else {
                Err(conflict(path))
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn publish(tempfile: tempfile::NamedTempFile, path: &Path, bytes: &[u8]) -> Result<bool> {
    match tempfile.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            if already_present(path, bytes)? {
                Ok(false)
            } else {
                Err(conflict(path))
            }
        }
        Err(error) => Err(error.error.into()),
    }
}

fn conflict(path: &Path) -> Error {
    let mut error = Error::new("conflict", format!("File conflict at {}", path.display()));
    error.path = Some(path.to_path_buf());
    error
}
