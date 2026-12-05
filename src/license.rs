//! Report publication requirements for the exact font editions in an output.

use crate::{DocumentRole, FontInfo, LicenseDocument, LicenseKind};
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
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FontReport {
    pub id: String,
    pub family: String,
    pub source: Option<String>,
    pub version: Option<String>,
    pub license_kind: Option<LicenseKind>,
    pub status: Status,
    pub reason: Option<String>,
    pub references: Vec<Reference>,
    pub documents: Vec<RequiredDocument>,
    pub body_credit_required: Option<bool>,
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

/// Uses the caller's verified font and document records. A record whose license
/// could not be verified for that edition yields a review item.
pub fn check(format: Format, usage: Use, fonts: &[FontInfo]) -> LicenseReport {
    let supported = matches!(
        (format, usage),
        (Format::Pdf, Use::Embedded) | (Format::Html | Format::Epub, Use::Bundled | Use::Generic)
    );
    let fonts: Vec<_> = fonts
        .iter()
        .map(|font| assess(font, usage, supported))
        .collect();
    let status = if supported {
        fonts
            .iter()
            .map(|font| font.status)
            .max()
            .unwrap_or(Status::None)
    } else {
        Status::Review
    };
    let documents = group_documents(&fonts);

    LicenseReport {
        format,
        usage,
        status,
        fonts,
        documents,
    }
}

fn assess(font: &FontInfo, usage: Use, supported: bool) -> FontReport {
    let mut report = FontReport {
        id: font.id.clone(),
        family: font.family.clone(),
        source: font.source.clone(),
        version: font.version.clone(),
        license_kind: font.license_kind,
        status: Status::None,
        reason: None,
        references: Vec::new(),
        documents: Vec::new(),
        body_credit_required: None,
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
        report.documents = font
            .licenses
            .iter()
            .filter(|document| document.role != DocumentRole::Private)
            .map(|document| attachment(font, document, true))
            .collect();
    }
    report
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
    }
}

fn group_documents(fonts: &[FontReport]) -> Vec<RequiredDocument> {
    let mut documents = BTreeMap::<&str, RequiredDocument>::new();
    for document in fonts.iter().flat_map(|font| &font.documents) {
        let grouped = documents
            .entry(&document.sha256)
            .or_insert_with(|| document.clone());
        grouped.required |= document.required;
        for id in &document.font_ids {
            if !grouped.font_ids.contains(id) {
                grouped.font_ids.push(id.clone());
            }
        }
    }
    documents.into_values().collect()
}
