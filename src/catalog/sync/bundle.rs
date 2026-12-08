//! The fonts of a ZIP or tree distribution and the license documents that apply to them
//! (ADR 0017).
//!
//! A license document is a file named `OFL`, `LICENSE`, `LICENCE`, `COPYING` or `UFL`,
//! with any extension. The documents that apply to a font are those in the directories
//! from the distribution's root to the font. Every one of them must be a full license
//! text of the table of ADR 0017, all of the same kind, and the font must have a
//! copyright notice in one of them or in its own name table. Otherwise the whole
//! distribution is excluded.

use super::{FontMember, Member, Package, font_file, license};
use crate::{LicenseKind, read_faces, sfnt::has_copyright_notice};
use std::collections::BTreeMap;

/// Whether a path names a license document.
pub(super) fn license_document(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    ["OFL", "LICENSE", "LICENCE", "COPYING", "UFL"]
        .iter()
        .any(|word| stem.eq_ignore_ascii_case(word))
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// The license documents among `paths` in the directories from the root to `font`.
fn applicable<'a>(paths: &'a [String], font: &str) -> Vec<&'a str> {
    let font_directory = directory(font);
    paths
        .iter()
        .map(String::as_str)
        .filter(|path| license_document(path))
        .filter(|path| {
            let parent = directory(path);
            parent.is_empty()
                || font_directory == parent
                || font_directory.starts_with(&format!("{parent}/"))
        })
        .collect()
}

/// The fonts of a tree and the license documents that apply to them, sorted.
pub(super) fn selection(paths: &[String]) -> Vec<String> {
    let mut selected: Vec<String> = paths
        .iter()
        .filter(|path| font_file(path))
        .flat_map(|font| {
            std::iter::once(font.clone())
                .chain(applicable(paths, font).into_iter().map(str::to_owned))
        })
        .collect();
    selected.sort_unstable();
    selected.dedup();
    selected
}

/// The documents and fonts of a distribution that may be included.
pub(super) struct Decided {
    documents: Vec<(String, Vec<u8>)>,
    fonts: Vec<(String, Vec<u8>, Vec<String>, LicenseKind)>,
}

impl Decided {
    /// The package, with each member's URL and SHA-256 from `origin`.
    pub(super) fn package(
        self,
        source: &str,
        release: &str,
        origin: impl Fn(&str) -> (String, String),
    ) -> Package {
        let member = |path: String, bytes: Vec<u8>| {
            let (url, archive_sha256) = origin(&path);
            Member {
                member: path,
                url,
                archive_sha256,
                bytes,
            }
        };
        Package {
            source: source.to_owned(),
            release: release.to_owned(),
            documents: self
                .documents
                .into_iter()
                .map(|(path, bytes)| member(path, bytes))
                .collect(),
            fonts: self
                .fonts
                .into_iter()
                .map(|(path, bytes, documents, license_kind)| FontMember {
                    file: member(path, bytes),
                    documents,
                    license_kind,
                })
                .collect(),
        }
    }
}

/// Decides a distribution whose files are `paths`, reading each with `read`.
pub(super) fn decide(
    paths: &[String],
    mut read: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Decided, String> {
    let mut fonts: Vec<&String> = paths.iter().filter(|path| font_file(path)).collect();
    fonts.sort_unstable();
    fonts.dedup();
    if fonts.is_empty() {
        return Err("No TTF, OTF, TTC or OTC file".into());
    }
    let mut texts = BTreeMap::<&str, (Vec<u8>, LicenseKind, bool)>::new();
    let mut decided = Vec::new();
    for font in fonts {
        let documents = applicable(paths, font);
        if documents.is_empty() {
            return Err(format!("No license document applies to {font}"));
        }
        for document in &documents {
            if !texts.contains_key(document) {
                let bytes = read(document)?;
                let text = String::from_utf8_lossy(&bytes);
                let kind = license::kind(&text).ok_or_else(|| {
                    format!("{document}: Not a full license text of a known kind")
                })?;
                let notice = license::notice(&text);
                texts.insert(document, (bytes, kind, notice));
            }
        }
        let kinds: Vec<LicenseKind> = documents.iter().map(|d| texts[d].1).collect();
        if kinds.iter().any(|kind| *kind != kinds[0]) {
            return Err(format!(
                "License documents of different kinds apply to {font}"
            ));
        }
        let bytes = read(font)?;
        read_faces(&bytes).map_err(|error| format!("{font}: {}", error.message))?;
        if !documents.iter().any(|d| texts[d].2) && !has_copyright_notice(&bytes) {
            return Err(format!("No copyright notice applies to {font}"));
        }
        decided.push((
            font.clone(),
            bytes,
            documents.iter().map(|d| (*d).to_owned()).collect(),
            kinds[0],
        ));
    }
    Ok(Decided {
        documents: texts
            .into_iter()
            .map(|(path, (bytes, _, _))| (path.to_owned(), bytes))
            .collect(),
        fonts: decided,
    })
}
