//! Glyphs of existing fonts edited: `ktav font edit` (ADR 0047). Not
//! implemented yet: the tests of ADR 0047 fail.

#[cfg(test)]
mod tests;

use crate::compose::{PreflightReport, Source};
use crate::compose_layout::BuiltLayout;
use crate::font_data::Face;
use crate::{Error, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};

fn not_implemented() -> Error {
    Error::new("not_implemented", "ADR 0047 is not implemented yet.")
}

/// An edit manifest of `ktav font edit`.
#[derive(Clone, Debug)]
pub struct EditManifest {
    /// The font ID of `[source]`.
    pub source: String,
}

impl EditManifest {
    pub fn from_path(_path: &Path) -> Result<EditManifest> {
        Err(not_implemented())
    }

    pub fn parse(_text: &str, _base: &Path) -> Result<EditManifest> {
        Err(not_implemented())
    }
}

/// The files of an edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Edit {
    pub font: PathBuf,
    pub record: PathBuf,
}

/// Writes the output `GSUB` of a face with added lookups.
type GsubWriter = fn(&Face<'_>, &BuiltLayout) -> Result<Vec<u8>>;

/// The `GSUB` writer and the validator that tests replace to reach the
/// errors that no input causes (ADR 0047, I10).
#[allow(dead_code)]
struct Seams {
    write_gsub: GsubWriter,
    findings: fn(&[u8]) -> Vec<crate::probe::Finding>,
}

impl Default for Seams {
    fn default() -> Self {
        Seams {
            write_gsub: |_, _| Err(not_implemented()),
            findings: |_| Vec::new(),
        }
    }
}

/// Checks the license of the source font and the output names without
/// writing anything.
pub fn preflight(_edit: &EditManifest, _source: &Source<'_>) -> Result<PreflightReport> {
    Err(not_implemented())
}

/// Edits the source font into `destination`, which must not exist.
pub fn edit(edit: &EditManifest, source: &Source<'_>, destination: &Path) -> Result<Edit> {
    edit_with(edit, source, destination, &Seams::default())
}

fn edit_with(
    _edit: &EditManifest,
    _source: &Source<'_>,
    _destination: &Path,
    _seams: &Seams,
) -> Result<Edit> {
    Err(not_implemented())
}
