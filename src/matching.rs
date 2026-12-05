//! Identify project fonts by bytes and resolve verified local license documents.

use crate::{DocumentRole, Error, FontInfo, LicenseKind, Origin, Result, sha256};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", content = "result", rename_all = "snake_case")]
pub enum Match {
    Matched(Box<FontInfo>),
    Ambiguous(Vec<FontInfo>),
    Unregistered,
}

/// Identifies a project font among catalog and imported entries.
///
/// A missing face or document selection does not disambiguate editions that
/// share the same font bytes. Supplied documents must match the exact document
/// set or the exact public set of an import with private documents.
pub fn resolve(
    font_path: &Path,
    face: Option<u32>,
    documents: &[PathBuf],
    candidates: &[FontInfo],
) -> Result<Match> {
    let font_digest = digest_file(font_path)?;
    let document_digests = documents
        .iter()
        .map(|path| digest_file(path))
        .collect::<Result<BTreeSet<_>>>()?;

    let mut matches: Vec<_> = candidates
        .iter()
        .filter(|font| matches!(font.origin, Origin::Catalog | Origin::Import))
        .filter(|font| font.sha256 == font_digest)
        .filter(|font| face.is_none_or(|face| font.face == face))
        .filter(|font| document_digests.is_empty() || matches_documents(font, &document_digests))
        .cloned()
        .collect();
    matches.sort_by(|left, right| left.id.cmp(&right.id));
    matches.dedup();

    if matches.len() > 1 {
        Ok(Match::Ambiguous(matches))
    } else {
        Ok(matches
            .pop()
            .map_or(Match::Unregistered, |font| Match::Matched(Box::new(font))))
    }
}

/// Recognizes a local font's license only when its current files match
/// reviewed evidence and all matching entries establish the same rule.
///
/// Resolved documents keep their local paths. Their roles come from the
/// verified catalog documents so reporting can distinguish a license and
/// its accompanying notices.
pub fn verified_license(font: &FontInfo, catalog_fonts: &[FontInfo]) -> Option<FontInfo> {
    if font.origin == Origin::Catalog
        || !font.available
        || font.licenses.is_empty()
        || digest_file(&font.path).ok().as_ref() != Some(&font.sha256)
    {
        return None;
    }
    if !font
        .licenses
        .iter()
        .all(|document| digest_file(&document.path).ok().as_ref() == Some(&document.sha256))
    {
        return None;
    }

    let document_hashes: BTreeSet<_> = font
        .licenses
        .iter()
        .map(|document| document.sha256.as_str())
        .collect();
    let mut reviewed = catalog_fonts.iter().filter(|candidate| {
        candidate.origin == Origin::Catalog
            && candidate.available
            && !candidate.license_unconfirmed
            && candidate.license_kind.is_some()
            && candidate.sha256 == font.sha256
            && candidate.face == font.face
            && candidate
                .licenses
                .iter()
                .any(|document| document.role == DocumentRole::License)
            && candidate
                .licenses
                .iter()
                .map(|document| document.sha256.as_str())
                .collect::<BTreeSet<_>>()
                == document_hashes
    });
    let review = reviewed.next()?;
    let rule = license_rule(review);
    if reviewed.any(|candidate| license_rule(candidate) != rule) {
        return None;
    }

    let mut resolved = font.clone();
    resolved.license_kind = review.license_kind;
    resolved.license_unconfirmed = false;
    resolved.licenses = review
        .licenses
        .iter()
        .map(|expected| {
            let mut source = font
                .licenses
                .iter()
                .filter(|document| document.sha256 == expected.sha256)
                .min_by_key(|document| {
                    (
                        document.role != expected.role,
                        document.role == DocumentRole::Private,
                    )
                })?
                .clone();
            source.role = expected.role;
            Some(source)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(resolved)
}

fn matches_documents(candidate: &FontInfo, supplied: &BTreeSet<String>) -> bool {
    let same_hashes = |public_only: bool| {
        candidate
            .licenses
            .iter()
            .filter(|document| !public_only || document.role != DocumentRole::Private)
            .map(|document| &document.sha256)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .eq(supplied)
    };
    same_hashes(false) || (candidate.origin == Origin::Import && same_hashes(true))
}

fn license_rule(font: &FontInfo) -> (Option<LicenseKind>, BTreeSet<(&str, u8)>) {
    let documents = font
        .licenses
        .iter()
        .map(|document| {
            let role = match document.role {
                DocumentRole::License => 0,
                DocumentRole::Notice => 1,
                DocumentRole::Private => 2,
            };
            (document.sha256.as_str(), role)
        })
        .collect();
    (font.license_kind, documents)
}

fn digest_file(path: &Path) -> Result<String> {
    let metadata = fs::metadata(path).map_err(|error| read_error(path, error))?;
    if !metadata.is_file() {
        return Err(Error::new(
            "invalid_path",
            format!("Expected a file at {}", path.display()),
        ));
    }
    fs::read(path)
        .map(|bytes| sha256(&bytes))
        .map_err(|error| read_error(path, error))
}

fn read_error(path: &Path, error: io::Error) -> Error {
    let error = Error::from(error);
    Error::new(error.code, format!("{}: {}", path.display(), error.message))
}
