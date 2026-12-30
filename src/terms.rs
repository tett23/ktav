//! The license terms that a user reads before adding a project permission (ADR 0090).

use crate::{EmbeddedLicense, EmbeddedText, LicenseKind, sha256};
use serde::Serialize;
use std::{fmt, path::PathBuf};

/// Everything ktav found about the license of a font that needs a review.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Terms {
    /// The SHA-256 of `items` as JSON.
    pub digest: String,
    /// Name table records, then documents by path, then a bundled license text.
    pub items: Vec<TermsItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum TermsItem {
    /// A name table record: copyright (0), license description (13), or license URL (14).
    Embedded {
        name_id: u16,
        language_id: u16,
        text: String,
    },
    /// A document in the font's folder. `text` is `None` when the file is not UTF-8 or
    /// is too large, so the user has to open it.
    Document {
        path: PathBuf,
        sha256: String,
        /// Whether ktav took the document as the license of this font.
        applied: bool,
        text: Option<String>,
    },
    /// The text bundled with ktav, when no document has the text of a known license.
    Standard {
        kind: LicenseKind,
        sha256: String,
        text: String,
    },
}

impl Terms {
    pub(crate) fn new(
        embedded: &EmbeddedLicense,
        documents: impl IntoIterator<Item = TermsItem>,
        standard: Option<LicenseKind>,
    ) -> Self {
        let mut records: Vec<_> = [
            (0, &embedded.copyright),
            (13, &embedded.description),
            (14, &embedded.url),
        ]
        .into_iter()
        .flat_map(|(name_id, records)| records.iter().map(move |record| (name_id, record)))
        .collect();
        records.sort_by_key(|(_, record)| record.record_index);
        let items: Vec<TermsItem> = records
            .into_iter()
            .map(|(name_id, record)| TermsItem::Embedded {
                name_id,
                language_id: record.language_id,
                text: match &record.text {
                    EmbeddedText::Decoded(text) => text.clone(),
                    _ => "[This record cannot be read.]".into(),
                },
            })
            .chain(documents)
            .chain(standard.and_then(|kind| {
                standard_text(kind).map(|text| TermsItem::Standard {
                    kind,
                    sha256: sha256(text.as_bytes()),
                    text: text.into(),
                })
            }))
            .collect();
        let json = serde_json::to_vec(&items).expect("terms consist of strings and numbers");
        Self {
            digest: sha256(&json),
            items,
        }
    }
}

/// The licenses whose PDF embedding a user may permit after reading them.
pub(crate) fn standard_text(kind: LicenseKind) -> Option<&'static str> {
    match kind {
        LicenseKind::Mit => Some(include_str!("catalog/licenses/MIT.txt")),
        LicenseKind::Apache20 => Some(include_str!("catalog/licenses/Apache-2.0.txt")),
        _ => None,
    }
}

impl fmt::Display for Terms {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for item in &self.items {
            match item {
                TermsItem::Embedded {
                    name_id,
                    language_id,
                    text,
                } => {
                    let label = match name_id {
                        0 => "Copyright",
                        13 => "License description",
                        _ => "License URL",
                    };
                    writeln!(
                        formatter,
                        "--- {label} in the font (name ID {name_id}, language 0x{language_id:04x}) ---\n{}",
                        text.trim_end()
                    )?;
                }
                TermsItem::Document {
                    path,
                    sha256,
                    applied,
                    text,
                } => {
                    let applied = if *applied { "" } else { ", not applied" };
                    writeln!(
                        formatter,
                        "--- {} ({sha256}{applied}) ---\n{}",
                        path.display(),
                        text.as_deref().map_or(
                            "This file is not UTF-8 text or is larger than 1 MiB. Open it to read it.",
                            str::trim_end
                        )
                    )?;
                }
                TermsItem::Standard { kind, sha256, text } => {
                    let name = crate::license::policy(*kind).map_or("license", |policy| policy.id);
                    writeln!(
                        formatter,
                        "--- {name}, standard text ({sha256}) ---\n{}",
                        text.trim_end()
                    )?;
                }
            }
        }
        write!(formatter, "--- Digest: {} ---", self.digest)
    }
}
