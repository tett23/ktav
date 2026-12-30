//! Safe discovery and assessment of project-bundled license documents (ADR 0084, ADR 0090).

use crate::{
    DocumentRole, EmbeddedLicense, EmbeddedText, FontInfo, LicenseDocument, LicenseKind,
    LicenseStatus, embedded_license,
    license::{self, TermsItem},
    license_text,
    permissions::{self, DirectoryFile},
};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

const GENERIC_STEMS: &[&str] = &["license", "licence", "ofl", "copying", "ufl"];
const PREFIXES: &[&str] = &["license-", "licence-", "ofl-", "copying-", "ufl-"];
const SUFFIXES: &[&str] = &["-license", "-licence", "-ofl"];
const FONT_EXTENSIONS: &[&str] = &["otf", "ttf", "ttc", "otc", "woff", "woff2"];

/// Extensions of files that may hold terms under any name.
const DOCUMENT_EXTENSIONS: &[&str] = &["txt", "md", "html", "htm", "pdf", "rtf"];

/// A license document whose name may refer to the font.
pub(crate) struct Candidate {
    path: PathBuf,
    sha256: String,
    /// `None` when the file is not UTF-8 or is too large.
    text: Option<String>,
    /// `LICENSE` and similar names, which do not say which font the document is for.
    generic: bool,
    pub applied: bool,
}

impl Candidate {
    pub(crate) fn readable(&self) -> bool {
        self.text.is_some()
    }

    /// Whether the font uses this document and it has the full text of `kind`.
    pub(crate) fn applies_text_of(&self, kind: LicenseKind) -> bool {
        self.applied && self.text.as_deref().and_then(full_text_kind) == Some(kind)
    }

    fn evidence(&self) -> LicenseDocument {
        LicenseDocument {
            path: self.path.clone(),
            sha256: self.sha256.clone(),
            role: DocumentRole::License,
        }
    }
}

impl From<Candidate> for TermsItem {
    fn from(candidate: Candidate) -> Self {
        Self::Document {
            path: candidate.path,
            sha256: candidate.sha256,
            applied: candidate.applied,
            text: candidate.text,
        }
    }
}

pub(crate) enum ProjectDocOutcome {
    /// No readable license document existed for the font in its directory.
    None,
    /// Matching document(s) unambiguously confirmed a single `LicenseKind` with no conflicts.
    Matched {
        kind: LicenseKind,
        documents: Vec<LicenseDocument>,
        attachments: Vec<(PathBuf, Vec<u8>)>,
    },
    /// Matching document(s) existed, but verification failed due to conflict, unknown terms, or missing notice.
    Rejected {
        reason: &'static str,
        /// What went wrong and how to fix it, when the reason code is not enough.
        detail: Option<String>,
        /// Whether a user who read the terms may add a permission (ADR 0090).
        permission_allowed: bool,
        evidence_documents: Vec<LicenseDocument>,
    },
}

/// The candidate documents next to `font`, sorted by path.
pub(crate) fn candidates(root: &Path, font: &FontInfo) -> Vec<Candidate> {
    let names = FontNames::new(font);
    files(root, font, |name| {
        matches!(names.relation(name), Relation::Generic | Relation::Named)
    })
    .into_iter()
    .filter_map(|entry| {
        let generic = file_name(&entry.path)
            .is_some_and(|name| matches!(names.relation(name), Relation::Generic));
        let (sha256, text) = permissions::read_license_document(entry.file?).ok()?;
        Some(Candidate {
            path: entry.path,
            sha256,
            text,
            generic,
            applied: false,
        })
    })
    .collect()
}

/// Paths of other documents next to `font`, which ktav does not read.
pub(crate) fn nearby_documents(root: &Path, font: &FontInfo) -> Vec<PathBuf> {
    let names = FontNames::new(font);
    files(root, font, |name| {
        has_extension(name, DOCUMENT_EXTENSIONS)
            && matches!(names.relation(name), Relation::Unrelated)
    })
    .into_iter()
    .filter(|entry| entry.file.is_some())
    .map(|entry| entry.path)
    .collect()
}

fn files(root: &Path, font: &FontInfo, keep: impl Fn(&str) -> bool) -> Vec<DirectoryFile> {
    let folder = font.path.parent().unwrap_or_else(|| Path::new(""));
    permissions::project_dir_files(root, folder, keep).unwrap_or_default()
}

/// Whether every font file next to `font`, itself included, holds only its family.
/// A file that cannot be read as a font counts as another family.
fn single_family(root: &Path, font: &FontInfo) -> bool {
    let fonts = files(root, font, |name| has_extension(name, FONT_EXTENSIONS));
    !fonts.is_empty()
        && fonts.into_iter().all(|entry| {
            let mut bytes = Vec::new();
            entry
                .file
                .is_some_and(|mut file| file.read_to_end(&mut bytes).is_ok())
                && crate::read_faces(&bytes)
                    .is_ok_and(|faces| faces.iter().all(|face| face.family == font.family))
        })
}

/// Reads the license of `font` from `candidates` and marks the ones it applies.
/// `known` is a license established by other evidence, such as the catalog.
pub(crate) fn assess(
    root: &Path,
    font: &FontInfo,
    embedded: &EmbeddedLicense,
    known: Option<LicenseKind>,
    candidates: &mut [Candidate],
) -> ProjectDocOutcome {
    let evidence = |candidates: &[Candidate], keep: fn(&Candidate) -> bool| {
        candidates
            .iter()
            .filter(|candidate| keep(candidate))
            .map(Candidate::evidence)
            .collect::<Vec<_>>()
    };
    let rejected = |reason, permission_allowed, evidence_documents| ProjectDocOutcome::Rejected {
        reason,
        detail: None,
        permission_allowed,
        evidence_documents,
    };
    if !candidates.iter().any(Candidate::readable) {
        return ProjectDocOutcome::None;
    }

    // Check embedded table health before letting documents supplement it.
    if embedded.status == LicenseStatus::Unreadable {
        let documents = evidence(candidates, Candidate::readable);
        return rejected("embedded_license_unreadable", false, documents);
    }
    if embedded.review_blocked {
        let documents = evidence(candidates, Candidate::readable);
        return rejected("embedded_license_unverified", false, documents);
    }

    // A generic name does not say which font the document is for (ADR 0090).
    let has_generic = candidates
        .iter()
        .any(|candidate| candidate.generic && candidate.readable());
    let generic_applies = has_generic
        && (embedded.kind.is_some()
            || (embedded.status == LicenseStatus::Missing && single_family(root, font)));
    for candidate in candidates.iter_mut() {
        candidate.applied = candidate.readable() && (!candidate.generic || generic_applies);
    }
    if !candidates.iter().any(|candidate| candidate.applied) {
        return ProjectDocOutcome::Rejected {
            reason: "license_document_not_specific",
            detail: Some(not_specific(font, embedded, candidates)),
            permission_allowed: true,
            evidence_documents: Vec::new(),
        };
    }
    let evidence_documents = evidence(candidates, |candidate| candidate.applied);
    if embedded.kind.is_none() && (embedded.internal_conflict || embedded.invalid_spdx) {
        return rejected("embedded_license_unverified", true, evidence_documents);
    }

    let texts = || {
        candidates
            .iter()
            .filter(|candidate| candidate.applied)
            .filter_map(|candidate| Some((&candidate.path, candidate.text.as_deref()?)))
    };
    let mut resolved = known.or(embedded.kind);
    let mut document_kind = None;
    let mut unknown = false;
    let mut unsupported = false;
    for (path, text) in texts() {
        match identify_document_kind(text) {
            DocKind::Known(kind) => {
                if let Some(existing) = resolved
                    && existing != kind
                {
                    return ProjectDocOutcome::Rejected {
                        reason: "license_conflict",
                        detail: Some(conflict(path, kind, existing)),
                        permission_allowed: false,
                        evidence_documents,
                    };
                }
                resolved = Some(kind);
                document_kind = Some(kind);
            }
            DocKind::Conflict => {
                return rejected("license_conflict", false, evidence_documents);
            }
            DocKind::Unsupported => unsupported = true,
            DocKind::Unknown => unknown = true,
        }
    }
    let policy = document_kind.and_then(|kind| Some((kind, license::policy(kind)?)));
    let Some((kind, policy)) = policy.filter(|_| !unknown && !unsupported) else {
        return rejected(
            "license_document_unverified",
            !unsupported,
            evidence_documents,
        );
    };

    if policy.requires_attribution {
        let has_font_copyright = embedded
            .copyright
            .iter()
            .any(|record| matches!(&record.text, EmbeddedText::Decoded(v) if !v.trim().is_empty()));
        if !has_font_copyright && !texts().any(|(_, text)| license_text::notice(text)) {
            return rejected("license_document_unverified", true, evidence_documents);
        }
    }

    let attachments = texts()
        .map(|(path, text)| (path.clone(), text.as_bytes().to_vec()))
        .collect();
    ProjectDocOutcome::Matched {
        kind,
        documents: evidence_documents,
        attachments,
    }
}

fn not_specific(font: &FontInfo, embedded: &EmbeddedLicense, candidates: &[Candidate]) -> String {
    let paths: Vec<_> = candidates
        .iter()
        .filter(|candidate| candidate.generic && candidate.readable())
        .map(|candidate| candidate.path.display().to_string())
        .collect();
    let cause = if embedded.status == LicenseStatus::Missing {
        "the folder also has fonts of other families or a font that cannot be read"
    } else {
        "the font has license terms of its own that ktav cannot identify"
    };
    let family: String = font
        .family
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect();
    let name = if family.is_empty() {
        font.path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        family
    };
    format!(
        "{} was not applied to this font, because its name does not say which font it is for and {cause}. If it is the license of this font, rename it to LICENSE-{name}.txt. If not, read the terms of this font and register a permission.",
        paths.join(", ")
    )
}

fn conflict(path: &Path, document: LicenseKind, known: LicenseKind) -> String {
    let id = |kind| license::policy(kind).map_or("another license", |policy| policy.id);
    format!(
        "{} has the {} license, but other evidence for this font shows {}. If the document is for another font, rename it to LICENSE-<name of that font>.txt.",
        path.display(),
        id(document),
        id(known)
    )
}

enum DocKind {
    Known(LicenseKind),
    Conflict,
    /// A known license that ktav has no rules for, such as GNU GPL.
    Unsupported,
    Unknown,
}

/// The license whose full text `text` has, unlike a mere SPDX identifier.
fn full_text_kind(text: &str) -> Option<LicenseKind> {
    license_text::kind(text)
        .or_else(|| embedded_license::identify_canonical_text(&embedded_license::normalize(text)))
}

fn identify_document_kind(text: &str) -> DocKind {
    let text_kind = full_text_kind(text);
    let spdx = embedded_license::spdx_kinds(text);
    let mut kinds = text_kind.into_iter().chain(spdx.iter().copied().flatten());
    let first = kinds.next();
    if text_kind == Some(LicenseKind::Other) {
        DocKind::Unsupported
    } else if kinds.any(|kind| Some(kind) != first) {
        DocKind::Conflict
    } else {
        match first {
            None => DocKind::Unknown,
            // A known license next to an identifier that ktav does not know.
            Some(_) if spdx.contains(&None) => DocKind::Conflict,
            Some(kind) => DocKind::Known(kind),
        }
    }
}

/// How the name of a file relates to a font.
enum Relation {
    /// A license document that does not name a font.
    Generic,
    /// A license document that names this font.
    Named,
    /// A license document that names another font.
    OtherFont,
    /// A font, or any other file.
    Unrelated,
}

/// The keys that a license document may use to name a font.
struct FontNames {
    stem: String,
    family: String,
}

impl FontNames {
    fn new(font: &FontInfo) -> Self {
        let stem = font.path.file_stem().and_then(|stem| stem.to_str());
        Self {
            stem: stem.map(normalize_key).unwrap_or_default(),
            family: normalize_key(&font.family),
        }
    }

    fn relation(&self, file_name: &str) -> Relation {
        let Some(stem) = Path::new(file_name).file_stem().and_then(|s| s.to_str()) else {
            return Relation::Unrelated;
        };
        if has_extension(file_name, FONT_EXTENSIONS) {
            return Relation::Unrelated;
        }
        let lower = stem.to_ascii_lowercase();
        if GENERIC_STEMS.contains(&lower.as_str()) {
            return Relation::Generic;
        }
        let key = PREFIXES
            .iter()
            .find_map(|prefix| lower.strip_prefix(prefix))
            .or_else(|| {
                SUFFIXES
                    .iter()
                    .find_map(|suffix| lower.strip_suffix(suffix))
            })
            .map(normalize_key)
            .unwrap_or_default();
        if key.is_empty() {
            Relation::Unrelated
        } else if self.stem.starts_with(&key) || self.family.starts_with(&key) {
            Relation::Named
        } else {
            Relation::OtherFont
        }
    }
}

fn file_name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

fn has_extension(file_name: &str, extensions: &[&str]) -> bool {
    Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn normalize_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
