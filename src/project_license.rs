//! Safe discovery and assessment of project-bundled license documents (ADR 0084).

use crate::{
    DocumentRole, EmbeddedLicense, EmbeddedText, FontInfo, LicenseDocument, LicenseKind,
    LicenseStatus, embedded_license, license, license_text,
    permissions::{self, MAX_LICENSE_DOCUMENT_BYTES},
    sha256,
};
use std::path::{Path, PathBuf};

const GENERIC_STEMS: &[&str] = &["license", "licence", "ofl", "copying", "ufl"];
const PREFIXES: &[&str] = &["license-", "licence-", "ofl-", "copying-", "ufl-"];
const SUFFIXES: &[&str] = &["-license", "-licence", "-ofl"];
const FONT_EXTENSIONS: &[&str] = &["otf", "ttf", "ttc", "otc", "woff", "woff2"];

pub(crate) enum ProjectDocOutcome {
    /// No matching license document existed in the font's directory.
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
        evidence_documents: Vec<LicenseDocument>,
    },
}

pub(crate) fn assess(
    root: &Path,
    font: &FontInfo,
    embedded: &EmbeddedLicense,
) -> ProjectDocOutcome {
    let dir = font.path.parent().unwrap_or_else(|| Path::new(""));
    let font_stem = font
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(normalize_key)
        .unwrap_or_default();
    let font_family = normalize_key(&font.family);

    let Ok(candidates) = permissions::project_dir_files(
        root,
        dir,
        |name| matches_candidate_name(name, &font_stem, &font_family),
        MAX_LICENSE_DOCUMENT_BYTES,
    ) else {
        return ProjectDocOutcome::None;
    };
    if candidates.is_empty() {
        return ProjectDocOutcome::None;
    }

    let evidence_documents: Vec<LicenseDocument> = candidates
        .iter()
        .map(|(path, text)| LicenseDocument {
            path: path.clone(),
            sha256: sha256(text.as_bytes()),
            role: DocumentRole::License,
        })
        .collect();

    // Check embedded table health and internal consistency before letting documents supplement.
    if embedded.status == LicenseStatus::Unreadable {
        return ProjectDocOutcome::Rejected {
            reason: "embedded_license_unreadable",
            evidence_documents,
        };
    }
    if embedded.internal_conflict || embedded.invalid_spdx {
        return ProjectDocOutcome::Rejected {
            reason: "embedded_license_unverified",
            evidence_documents,
        };
    }

    let mut resolved_kind: Option<LicenseKind> = None;
    let mut has_doc_copyright = false;
    for (_, text) in &candidates {
        match identify_document_kind(text) {
            DocKind::Known(kind) => {
                if let Some(existing) = resolved_kind
                    && existing != kind
                {
                    return ProjectDocOutcome::Rejected {
                        reason: "license_conflict",
                        evidence_documents,
                    };
                }
                resolved_kind = Some(kind);
            }
            DocKind::Conflict => {
                return ProjectDocOutcome::Rejected {
                    reason: "license_conflict",
                    evidence_documents,
                };
            }
            DocKind::Unknown => {
                return ProjectDocOutcome::Rejected {
                    reason: "license_document_unverified",
                    evidence_documents,
                };
            }
        }
        has_doc_copyright |= license_text::notice(text);
    }

    let Some(kind) = resolved_kind else {
        return ProjectDocOutcome::Rejected {
            reason: "license_document_unverified",
            evidence_documents,
        };
    };
    let Some(policy) = license::policy(kind) else {
        return ProjectDocOutcome::Rejected {
            reason: "license_document_unverified",
            evidence_documents,
        };
    };

    if let Some(embedded_kind) = embedded.kind
        && embedded_kind != kind
    {
        return ProjectDocOutcome::Rejected {
            reason: "license_conflict",
            evidence_documents,
        };
    }

    if policy.requires_attribution {
        let has_font_copyright = embedded
            .copyright
            .iter()
            .any(|record| matches!(&record.text, EmbeddedText::Decoded(v) if !v.trim().is_empty()));
        if !has_doc_copyright && !has_font_copyright {
            return ProjectDocOutcome::Rejected {
                reason: "license_document_unverified",
                evidence_documents,
            };
        }
    }

    let attachments = candidates
        .into_iter()
        .map(|(path, text)| (path, text.into_bytes()))
        .collect();
    ProjectDocOutcome::Matched {
        kind,
        documents: evidence_documents,
        attachments,
    }
}

enum DocKind {
    Known(LicenseKind),
    Conflict,
    Unknown,
}

fn identify_document_kind(text: &str) -> DocKind {
    let text_kind = license_text::kind(text)
        .or_else(|| embedded_license::identify_canonical_text(&embedded_license::normalize(text)));
    let spdx_result = embedded_license::identify_spdx(text);
    match (text_kind, spdx_result) {
        (Some(LicenseKind::Other), _) => DocKind::Unknown,
        (_, Some(None)) => DocKind::Conflict,
        (Some(t_kind), Some(Some(s_kind))) if t_kind != s_kind => DocKind::Conflict,
        (Some(t_kind), _) => DocKind::Known(t_kind),
        (None, Some(Some(s_kind))) => DocKind::Known(s_kind),
        (None, None) => DocKind::Unknown,
    }
}

fn matches_candidate_name(file_name: &str, font_stem: &str, font_family: &str) -> bool {
    if file_name.starts_with('.') {
        return false;
    }
    let path = Path::new(file_name);
    if let Some(ext) = path.extension().and_then(|e| e.to_str())
        && FONT_EXTENSIONS
            .iter()
            .any(|font_ext| ext.eq_ignore_ascii_case(font_ext))
    {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = stem.to_ascii_lowercase();
    if GENERIC_STEMS.contains(&lower.as_str()) {
        return true;
    }
    let key_part = PREFIXES
        .iter()
        .find_map(|prefix| lower.strip_prefix(prefix))
        .or_else(|| {
            SUFFIXES
                .iter()
                .find_map(|suffix| lower.strip_suffix(suffix))
        });
    let Some(raw_key) = key_part else {
        return false;
    };
    let key = normalize_key(raw_key);
    if key.is_empty() {
        return false;
    }
    (!font_stem.is_empty() && (font_stem == key || font_stem.starts_with(&key)))
        || (!font_family.is_empty() && (font_family == key || font_family.starts_with(&key)))
}

fn normalize_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
