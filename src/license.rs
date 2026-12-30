//! Report publication requirements for the exact font editions in an output.

use crate::{
    DocumentRole, FontInfo, FontSelection, FontSelectionBasis, LicenseDocument, LicenseKind,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

pub use crate::terms::{Terms, TermsItem};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Pdf,
    Html,
    Epub,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Use {
    Embedded,
    Bundled,
    Generic,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    None,
    Required,
    Review,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Reference {
    pub rule: &'static str,
    pub url: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RequiredDocument {
    pub path: PathBuf,
    pub sha256: String,
    pub role: DocumentRole,
    pub font_ids: Vec<String>,
    pub required: bool,
    /// Present for an attachment recovered from the font instead of a sidecar file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FontReport {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    pub sha256: String,
    pub face: u32,
    pub available: bool,
    pub family: String,
    pub source: Option<String>,
    pub version: Option<String>,
    pub license_kind: Option<LicenseKind>,
    pub status: Status,
    pub reason: Option<String>,
    pub references: Vec<Reference>,
    pub documents: Vec<RequiredDocument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_documents: Vec<LicenseDocument>,
    pub body_credit_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<FontSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_basis: Option<FontSelectionBasis>,
    pub manual_confirmation_eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_permission_id: Option<String>,
    /// What to read before adding a project permission for this font.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terms: Option<Terms>,
    /// Other documents in the font's folder. They do not affect the decision.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nearby_documents: Vec<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LicenseReport {
    pub format: Format,
    pub usage: Use,
    pub status: Status,
    pub fonts: Vec<FontReport>,
    pub documents: Vec<RequiredDocument>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyleftScope {
    None,
    Weak,
    Strong,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LicensePolicy {
    pub id: &'static str,
    pub allows_modification: bool,
    pub requires_attribution: bool,
    pub copyleft: CopyleftScope,
    pub allows_embedding: bool,
    pub rfn_restriction: bool,
    pub requires_license_text: bool,
    pub requires_notice: bool,
}

pub const POLICIES: &[(LicenseKind, LicensePolicy)] = &[
    (
        LicenseKind::Ofl11,
        LicensePolicy {
            id: "OFL-1.1",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::Strong,
            allows_embedding: true,
            rfn_restriction: true,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::Ipa10,
        LicensePolicy {
            id: "IPA",
            allows_modification: false,
            requires_attribution: true,
            copyleft: CopyleftScope::Strong,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: false,
        },
    ),
    (
        LicenseKind::Mit,
        LicensePolicy {
            id: "MIT",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::None,
            allows_embedding: false,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::Apache20,
        LicensePolicy {
            id: "Apache-2.0",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::None,
            allows_embedding: false,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::CcBy40,
        LicensePolicy {
            id: "CC-BY-4.0",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::None,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::CcByNd40,
        LicensePolicy {
            id: "CC-BY-ND-4.0",
            allows_modification: false,
            requires_attribution: true,
            copyleft: CopyleftScope::None,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::Cc010,
        LicensePolicy {
            id: "CC0-1.0",
            allows_modification: true,
            requires_attribution: false,
            copyleft: CopyleftScope::None,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: false,
            requires_notice: false,
        },
    ),
    (
        LicenseKind::Bsd2Clause,
        LicensePolicy {
            id: "BSD-2-Clause",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::None,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::Bsd3Clause,
        LicensePolicy {
            id: "BSD-3-Clause",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::None,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::Mpl20,
        LicensePolicy {
            id: "MPL-2.0",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::Weak,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
    (
        LicenseKind::Ufl10,
        LicensePolicy {
            id: "UFL-1.0",
            allows_modification: true,
            requires_attribution: true,
            copyleft: CopyleftScope::Strong,
            allows_embedding: true,
            rfn_restriction: false,
            requires_license_text: true,
            requires_notice: true,
        },
    ),
];

/// Returns the policy table entry for a known license kind.
pub fn policy(kind: LicenseKind) -> Option<&'static LicensePolicy> {
    POLICIES
        .iter()
        .find(|(entry_kind, _)| *entry_kind == kind)
        .map(|(_, policy)| policy)
}

/// Maps a single standard SPDX identifier (or Debian DEP-5 short name) to `LicenseKind`.
pub fn kind_from_spdx(identifier: &str) -> Option<LicenseKind> {
    let trimmed = identifier.trim();
    if trimmed.is_empty()
        || trimmed.contains(char::is_whitespace)
        || trimmed.contains(',')
        || trimmed.contains('(')
        || trimmed.contains(')')
    {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("OFL-1.1")
        || trimmed.eq_ignore_ascii_case("OFL-1.1-RFN")
        || trimmed.eq_ignore_ascii_case("OFL-1.1-no-RFN")
        || trimmed.eq_ignore_ascii_case("SIL-OFL-1.1")
    {
        Some(LicenseKind::Ofl11)
    } else if trimmed.eq_ignore_ascii_case("MIT") || trimmed.eq_ignore_ascii_case("Expat") {
        Some(LicenseKind::Mit)
    } else if trimmed.eq_ignore_ascii_case("Apache-2.0") {
        Some(LicenseKind::Apache20)
    } else if trimmed.eq_ignore_ascii_case("IPA") || trimmed.eq_ignore_ascii_case("IPA-1.0") {
        Some(LicenseKind::Ipa10)
    } else if trimmed.eq_ignore_ascii_case("CC-BY-4.0") {
        Some(LicenseKind::CcBy40)
    } else if trimmed.eq_ignore_ascii_case("CC-BY-ND-4.0") {
        Some(LicenseKind::CcByNd40)
    } else if trimmed.eq_ignore_ascii_case("CC0-1.0") {
        Some(LicenseKind::Cc010)
    } else if trimmed.eq_ignore_ascii_case("BSD-2-Clause") {
        Some(LicenseKind::Bsd2Clause)
    } else if trimmed.eq_ignore_ascii_case("BSD-3-Clause") {
        Some(LicenseKind::Bsd3Clause)
    } else if trimmed.eq_ignore_ascii_case("MPL-2.0") {
        Some(LicenseKind::Mpl20)
    } else if trimmed.eq_ignore_ascii_case("UFL-1.0")
        || trimmed.eq_ignore_ascii_case("Ubuntu-font-1.0")
    {
        Some(LicenseKind::Ufl10)
    } else {
        None
    }
}

/// Deterministically evaluates a `LicensePolicy` for a `FontPurpose` and `OS/2.fsType`.
pub fn evaluate_policy(
    policy: &LicensePolicy,
    purpose: crate::FontPurpose,
    os2_version: Option<u16>,
    fs_type: Option<u16>,
) -> crate::FontSelection {
    if purpose.is_local_use() {
        return crate::FontSelection::Enabled;
    }
    match purpose {
        crate::FontPurpose::Compose if !policy.allows_modification => {
            return crate::FontSelection::Disabled("modification_prohibited".into());
        }
        crate::FontPurpose::PdfEmbed { .. } if !policy.allows_embedding => {
            return crate::FontSelection::Disabled("license_review_required".into());
        }
        _ => {}
    }
    match (os2_version, fs_type) {
        (Some(version), Some(flags)) => {
            if let Some(reason) = crate::purpose::embedding_restriction(version, flags, purpose) {
                crate::FontSelection::Disabled(reason.into())
            } else {
                crate::FontSelection::Enabled
            }
        }
        _ => crate::FontSelection::Disabled("embedding_unverified".into()),
    }
}

const OFL_TEXT: &str = "https://openfontlicense.org/open-font-license-official-text/";
const OFL_FAQ: &str = "https://openfontlicense.org/ofl-faq/";
const IPA_TEXT: &str = "https://moji.or.jp/ipafont/license/";
const MACOS_SLA: Reference = Reference {
    rule: "macOS Software License Agreement Section 2E",
    url: "https://www.apple.com/legal/sla/docs/macOSGoldenGate.pdf#page=3",
};

/// Uses the caller's verified font and document records. A record whose license
/// could not be verified for that edition yields a review item.
pub fn check(format: Format, usage: Use, fonts: &[FontInfo]) -> LicenseReport {
    let supported = supported_use(format, usage);
    let fonts: Vec<_> = fonts
        .iter()
        .map(|font| assess(font, usage, supported))
        .collect();
    let status = aggregate_status(&fonts, supported);
    let documents = group_documents(&fonts);

    LicenseReport {
        format,
        usage,
        status,
        fonts,
        documents,
    }
}

fn supported_use(format: Format, usage: Use) -> bool {
    matches!(
        (format, usage),
        (Format::Pdf, Use::Embedded) | (Format::Html | Format::Epub, Use::Bundled | Use::Generic)
    )
}

fn aggregate_status(fonts: &[FontReport], supported: bool) -> Status {
    if supported {
        fonts
            .iter()
            .map(|font| font.status)
            .max()
            .unwrap_or(Status::None)
    } else {
        Status::Review
    }
}

fn assess(font: &FontInfo, usage: Use, supported: bool) -> FontReport {
    let mut report = FontReport {
        id: font.id.clone(),
        path: None,
        sha256: font.sha256.clone(),
        face: font.face,
        available: font.available,
        family: font.family.clone(),
        source: font.source.clone(),
        version: font.version.clone(),
        license_kind: font.license_kind,
        status: Status::None,
        reason: None,
        references: Vec::new(),
        documents: Vec::new(),
        evidence_documents: Vec::new(),
        body_credit_required: None,
        selection: None,
        selection_basis: None,
        manual_confirmation_eligible: false,
        manual_permission_id: None,
        terms: None,
        nearby_documents: Vec::new(),
    };
    if !supported {
        return review(report, "Review how this output includes its font files.");
    }
    if usage == Use::Generic {
        report.body_credit_required = Some(false);
        return report;
    }
    if !font.available {
        return review(report, "The selected font file is unavailable.");
    }
    let Some(kind) = font.license_kind else {
        if font.license_unconfirmed
            || !font
                .licenses
                .iter()
                .any(|document| document.role == DocumentRole::License)
        {
            return review(
                report,
                "The license document for this font edition has not been verified.",
            );
        }
        return review(report, "The license of this font edition is unconfirmed.");
    };
    let Some(policy) = policy(kind) else {
        return review(report, "Review the terms of this unsupported license.");
    };
    if font.license_unconfirmed
        || (policy.requires_license_text
            && !font
                .licenses
                .iter()
                .any(|document| document.role == DocumentRole::License))
    {
        return review(
            report,
            "The license document for this font edition has not been verified.",
        );
    }
    assess_policy(font, kind, policy, usage, report)
}

fn assess_policy(
    font: &FontInfo,
    kind: LicenseKind,
    policy: &LicensePolicy,
    usage: Use,
    mut report: FontReport,
) -> FontReport {
    report.references = references_for(kind, usage);
    if usage == Use::Embedded {
        if !policy.allows_embedding {
            return review(report, embedding_review_reason(kind));
        }
        report.body_credit_required = Some(false);
        return report;
    }
    report.body_credit_required = Some(false);
    if !policy.requires_license_text && !policy.requires_attribution && !policy.requires_notice {
        report.status = Status::None;
        return report;
    }
    report.status = Status::Required;
    let notices = if kind == LicenseKind::Apache20 {
        Notices::Recommended
    } else if policy.requires_notice {
        Notices::Required
    } else {
        Notices::None
    };
    report.documents = bundle_documents(font, notices);
    report
}

pub(crate) fn embedding_review_reason(kind: LicenseKind) -> &'static str {
    match kind {
        LicenseKind::Mit => {
            "Review which portions of the font are embedded and how the MIT notice applies."
        }
        LicenseKind::Apache20 => {
            "Review how the Apache redistribution conditions apply to this embedding."
        }
        _ => "Review how this license applies to document embedding.",
    }
}

pub(crate) fn references_for(kind: LicenseKind, usage: Use) -> Vec<Reference> {
    match (kind, usage) {
        (LicenseKind::Ofl11, Use::Embedded) => vec![Reference {
            rule: "OFL FAQ 1.10, 1.12, and 1.13",
            url: OFL_FAQ,
        }],
        (LicenseKind::Ofl11, _) => vec![
            Reference {
                rule: "OFL 1.1 Condition 2",
                url: OFL_TEXT,
            },
            Reference {
                rule: "OFL FAQ 1.15, 1.16, and 2.10",
                url: OFL_FAQ,
            },
        ],
        (LicenseKind::Ipa10, Use::Embedded) => vec![Reference {
            rule: "IPA Font License Agreement 1.0 Article 2(5)",
            url: IPA_TEXT,
        }],
        (LicenseKind::Ipa10, _) => vec![Reference {
            rule: "IPA Font License Agreement 1.0 Articles 2(6) and 3(2)",
            url: IPA_TEXT,
        }],
        (LicenseKind::Mit, _) => vec![Reference {
            rule: "MIT License: copyright and permission notice",
            url: "https://opensource.org/license/mit",
        }],
        (LicenseKind::Apache20, _) => vec![Reference {
            rule: "Apache License 2.0 Section 4",
            url: "https://www.apache.org/licenses/LICENSE-2.0",
        }],
        (LicenseKind::CcBy40, _) => vec![Reference {
            rule: "CC BY 4.0 Section 3 (Attribution)",
            url: "https://creativecommons.org/licenses/by/4.0/legalcode",
        }],
        (LicenseKind::CcByNd40, _) => vec![Reference {
            rule: "CC BY-ND 4.0 Sections 2 and 3 (NoDerivatives, Attribution)",
            url: "https://creativecommons.org/licenses/by-nd/4.0/legalcode",
        }],
        (LicenseKind::Cc010, _) => vec![Reference {
            rule: "CC0 1.0 Public Domain Dedication",
            url: "https://creativecommons.org/publicdomain/zero/1.0/legalcode",
        }],
        (LicenseKind::Bsd2Clause, _) => vec![Reference {
            rule: "BSD 2-Clause License: copyright and conditions notice",
            url: "https://opensource.org/license/bsd-2-clause",
        }],
        (LicenseKind::Bsd3Clause, _) => vec![Reference {
            rule: "BSD 3-Clause License: copyright and conditions notice",
            url: "https://opensource.org/license/bsd-3-clause",
        }],
        (LicenseKind::Mpl20, _) => vec![Reference {
            rule: "MPL 2.0 Section 3.1–3.2 (File-level Copyleft)",
            url: "https://www.mozilla.org/en-US/MPL/2.0/",
        }],
        (LicenseKind::Ufl10, _) => vec![Reference {
            rule: "Ubuntu Font Licence 1.0 Sections 2 and 3 (Copyleft)",
            url: "https://ubuntu.com/legal/font-licence",
        }],
        (LicenseKind::Other, _) => Vec::new(),
    }
}

#[derive(Clone, Copy)]
enum Notices {
    None,
    Required,
    Recommended,
}

fn bundle_documents(font: &FontInfo, notices: Notices) -> Vec<RequiredDocument> {
    font.licenses
        .iter()
        .filter_map(|document| {
            let required = match (document.role, notices) {
                (DocumentRole::License, _) | (DocumentRole::Notice, Notices::Required) => true,
                (DocumentRole::Notice, Notices::Recommended) => false,
                _ => return None,
            };
            Some(attachment(font, document, required))
        })
        .collect()
}

fn review(mut report: FontReport, reason: &str) -> FontReport {
    report.status = Status::Review;
    report.reason = Some(reason.to_owned());
    report
}

fn attachment(font: &FontInfo, document: &LicenseDocument, required: bool) -> RequiredDocument {
    RequiredDocument {
        path: document.path.clone(),
        sha256: document.sha256.clone(),
        role: document.role,
        font_ids: vec![font.id.clone()],
        required,
        text: None,
    }
}

pub(crate) struct OutputDecision {
    pub selection: Option<FontSelection>,
    pub selection_basis: Option<FontSelectionBasis>,
    pub attachment: Option<(PathBuf, Vec<u8>)>,
    pub attachments: Vec<(PathBuf, Vec<u8>)>,
    pub evidence_documents: Vec<LicenseDocument>,
    pub manual_confirmation_eligible: bool,
}

pub(crate) fn set_selections(report: &mut LicenseReport, decisions: Vec<OutputDecision>) {
    for (
        font,
        OutputDecision {
            selection,
            selection_basis,
            attachment,
            attachments,
            evidence_documents,
            manual_confirmation_eligible,
        },
    ) in report.fonts.iter_mut().zip(decisions)
    {
        if selection_basis == Some(FontSelectionBasis::MacosSla) {
            font.status = Status::None;
            font.reason = None;
            font.references = vec![MACOS_SLA];
            font.documents.clear();
            font.body_credit_required = Some(false);
        }
        if let Some(FontSelection::Disabled(reason)) = &selection {
            font.status = Status::Review;
            font.reason
                .get_or_insert_with(|| format!("The font is not enabled for this use ({reason})."));
            font.documents.clear();
            font.body_credit_required = None;
        }
        font.selection = selection;
        font.selection_basis = selection_basis;
        font.evidence_documents = evidence_documents;
        font.manual_confirmation_eligible = manual_confirmation_eligible;
        for (path, bytes) in attachment.into_iter().chain(attachments) {
            if let Some(doc) = font.documents.iter_mut().find(|doc| doc.path == path) {
                doc.text = String::from_utf8(bytes).ok();
            }
        }
    }
    refresh_summary(report);
}

pub(crate) fn apply_manual_permission(
    report: &mut LicenseReport,
    permission: &crate::permissions::Permission,
) {
    let row = &mut report.fonts[0];
    row.selection = Some(FontSelection::Enabled);
    row.selection_basis = Some(FontSelectionBasis::ManualPermission);
    row.manual_permission_id = Some(permission.id.clone());
    row.reason = None;
    row.body_credit_required = Some(false);
    row.documents = permission
        .documents
        .iter()
        .map(|document| RequiredDocument {
            path: document.path.clone(),
            sha256: document.sha256.clone(),
            role: DocumentRole::License,
            font_ids: vec![row.id.clone()],
            required: true,
            text: None,
        })
        .collect();
    row.status = if row.documents.is_empty() {
        Status::None
    } else {
        Status::Required
    };
    report.status = row.status;
    report.documents = row.documents.clone();
}

/// Stops a permission whose terms are no longer the ones that the user read.
pub(crate) fn reject_changed_terms(report: &mut LicenseReport) {
    let row = &mut report.fonts[0];
    let documents: Vec<String> = row
        .terms
        .iter()
        .flat_map(|terms| &terms.items)
        .filter_map(|item| match item {
            TermsItem::Document { path, .. } => Some(path.display().to_string()),
            _ => None,
        })
        .collect();
    let documents = if documents.is_empty() {
        "no license documents".into()
    } else {
        documents.join(", ")
    };
    let folder = row
        .path
        .as_deref()
        .and_then(std::path::Path::parent)
        .filter(|folder| !folder.as_os_str().is_empty())
        .map_or_else(
            || "The font's folder".into(),
            |folder| folder.display().to_string(),
        );
    row.reason = Some(format!(
        "The terms next to this font are not the ones reviewed for its permission. {folder} now has {documents}. Read the current terms and register the permission again."
    ));
    row.selection = Some(FontSelection::Disabled("permission_terms_changed".into()));
    row.selection_basis = None;
    row.status = Status::Review;
    row.documents.clear();
    row.body_credit_required = None;
    refresh_summary(report);
}

fn refresh_summary(report: &mut LicenseReport) {
    report.status = aggregate_status(&report.fonts, supported_use(report.format, report.usage));
    report.documents = group_documents(&report.fonts);
}

fn group_documents(fonts: &[FontReport]) -> Vec<RequiredDocument> {
    let mut documents = BTreeMap::<&str, RequiredDocument>::new();
    for document in fonts.iter().flat_map(|font| &font.documents) {
        let grouped = documents
            .entry(&document.sha256)
            .or_insert_with(|| document.clone());
        grouped.required |= document.required;
        if grouped.text.is_none() {
            grouped.text.clone_from(&document.text);
        }
        for id in &document.font_ids {
            if !grouped.font_ids.contains(id) {
                grouped.font_ids.push(id.clone());
            }
        }
    }
    documents.into_values().collect()
}
