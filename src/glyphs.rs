//! Fonts built from SVG glyphs and a TOML manifest: `ktav font build`
//! (ADR 0045). Not implemented yet: the tests of ADR 0045 fail.

#[cfg(test)]
mod tests;

use crate::{Error, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};

fn not_implemented() -> Error {
    Error::new("not_implemented", "ADR 0045 is not implemented yet.")
}

/// A manifest of `ktav font build`.
#[derive(Clone, Debug)]
pub struct Manifest;

impl Manifest {
    pub fn from_path(_path: &Path) -> Result<Manifest> {
        Err(not_implemented())
    }

    pub fn parse(_text: &str, _base: &Path) -> Result<Manifest> {
        Err(not_implemented())
    }
}

/// The files of a build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Build {
    pub font: PathBuf,
    pub record: PathBuf,
}

type Layout = Vec<(Vec<(u16, Vec<u8>)>, Vec<[u8; 4]>)>;

#[allow(dead_code)]
struct Seams {
    write_gsub: fn(&[[u8; 4]], &Layout) -> Result<Vec<u8>>,
    findings: fn(&[u8]) -> Vec<String>,
}

impl Default for Seams {
    fn default() -> Self {
        Seams {
            write_gsub: |_, _| Err(not_implemented()),
            findings: |_| Vec::new(),
        }
    }
}

pub fn build(manifest: &Manifest, destination: &Path) -> Result<Build> {
    build_with(manifest, destination, &Seams::default())
}

fn build_with(_manifest: &Manifest, _destination: &Path, _seams: &Seams) -> Result<Build> {
    Err(not_implemented())
}
