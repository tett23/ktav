//! Report publication requirements for the exact font editions in an output.

use crate::{
    DocumentRole, FontInfo, FontSelection, FontSelectionBasis, LicenseDocument, LicenseKind,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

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
    pub body_credit_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<FontSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_basis: Option<FontSelectionBasis>,
    pub manual_confirmation_eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_permission_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LicenseReport {
    pub format: Format,
    pub usage: Use,
    pub status: Status,
    pub fonts: Vec<FontReport>,
    pub documents: Vec<RequiredDocument>,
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
        body_credit_required: None,
        selection: None,
        selection_basis: None,
        manual_confirmation_eligible: false,
        manual_permission_id: None,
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
    match font.license_kind {
        Some(LicenseKind::Ofl11) => ofl(font, usage, report),
        Some(LicenseKind::Ipa10) => ipa(font, usage, report),
        Some(LicenseKind::Mit) => permissive(
            font,
            usage,
            report,
            Reference {
                rule: "MIT License: copyright and permission notice",
                url: "https://opensource.org/license/mit",
            },
            Notices::Required,
            "Review which portions of the font are embedded and how the MIT notice applies.",
        ),
        Some(LicenseKind::Apache20) => permissive(
            font,
            usage,
            report,
            Reference {
                rule: "Apache License 2.0 Section 4",
                url: "https://www.apache.org/licenses/LICENSE-2.0",
            },
            Notices::Recommended,
            "Review how the Apache redistribution conditions apply to this embedding.",
        ),
        Some(_) => review(report, "Review the terms of this unsupported license."),
        None => review(report, "The license of this font edition is unconfirmed."),
    }
}

fn ofl(font: &FontInfo, usage: Use, mut report: FontReport) -> FontReport {
    report.body_credit_required = Some(false);
    if usage == Use::Embedded {
        report.references.push(Reference {
            rule: "OFL FAQ 1.10, 1.12, and 1.13",
            url: OFL_FAQ,
        });
    } else {
        report.status = Status::Required;
        report.references = vec![
            Reference {
                rule: "OFL 1.1 Condition 2",
                url: OFL_TEXT,
            },
            Reference {
                rule: "OFL FAQ 1.15, 1.16, and 2.10",
                url: OFL_FAQ,
            },
        ];
        report.documents = bundle_documents(font, Notices::Required);
    }
    report
}

fn ipa(font: &FontInfo, usage: Use, mut report: FontReport) -> FontReport {
    report.body_credit_required = Some(false);
    let rule = if usage == Use::Embedded {
        "IPA Font License Agreement 1.0 Article 2(5)"
    } else {
        report.status = Status::Required;
        report.documents = bundle_documents(font, Notices::None);
        "IPA Font License Agreement 1.0 Articles 2(6) and 3(2)"
    };
    report.references.push(Reference {
        rule,
        url: IPA_TEXT,
    });
    report
}

fn permissive(
    font: &FontInfo,
    usage: Use,
    mut report: FontReport,
    reference: Reference,
    notices: Notices,
    embedding_review: &str,
) -> FontReport {
    report.references.push(reference);
    if usage == Use::Embedded {
        return review(report, embedding_review);
    }
    report.status = Status::Required;
    report.body_credit_required = Some(false);
    report.documents = bundle_documents(font, notices);
    report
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
    pub manual_confirmation_eligible: bool,
}

pub(crate) fn set_selections(report: &mut LicenseReport, decisions: Vec<OutputDecision>) {
    for (
        font,
        OutputDecision {
            selection,
            selection_basis,
            attachment,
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
        font.manual_confirmation_eligible = manual_confirmation_eligible;
        if let Some((path, bytes)) = attachment
            && let Some(doc) = font.documents.iter_mut().find(|doc| doc.path == path)
        {
            doc.text = String::from_utf8(bytes).ok();
        }
    }
    refresh_summary(report);
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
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
