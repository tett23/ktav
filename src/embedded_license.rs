use crate::{FontInfo, LicenseKind, sha256};
use serde::{Deserialize, Serialize};
use sofel_font::inspect::{FontInspection, FsType, LicenseInfo, NameEntry, NameTable, NameText};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseStatus {
    Unreadable,
    Missing,
    Unverified,
    Verified,
    Incomplete,
}

impl LicenseStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable",
            Self::Missing => "missing",
            Self::Unverified => "unverified",
            Self::Verified => "verified",
            Self::Incomplete => "incomplete",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "status", content = "value")]
pub enum EmbeddingFlags {
    Missing,
    Unreadable,
    Value(u16),
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmbeddedName {
    pub record_index: usize,
    pub platform_id: u16,
    pub encoding_id: u16,
    pub language_id: u16,
    pub text: EmbeddedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language_tag: Option<EmbeddedText>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "status", content = "value")]
pub enum EmbeddedText {
    Decoded(String),
    UnsupportedEncoding,
    InvalidString,
    UnreadableString,
}

impl From<NameText> for EmbeddedText {
    fn from(text: NameText) -> Self {
        match text {
            NameText::Decoded(value) => Self::Decoded(value),
            NameText::UnsupportedEncoding => Self::UnsupportedEncoding,
            NameText::InvalidString => Self::InvalidString,
            NameText::UnreadableString => Self::UnreadableString,
        }
    }
}

impl From<NameEntry> for EmbeddedName {
    fn from(record: NameEntry) -> Self {
        Self {
            record_index: record.record_index,
            platform_id: record.platform_id,
            encoding_id: record.encoding_id,
            language_id: record.language_id,
            text: record.text.into(),
            language_tag: record.language_tag.map(Into::into),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct EmbeddedLicense {
    pub status: LicenseStatus,
    pub kind: Option<LicenseKind>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub description: Vec<EmbeddedName>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub url: Vec<EmbeddedName>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub copyright: Vec<EmbeddedName>,
    pub fs_type: EmbeddingFlags,
    #[serde(skip)]
    pub(crate) os2_version: Option<u16>,
    #[serde(skip)]
    pub(crate) reserved_names_known: bool,
    #[serde(skip)]
    pub(crate) multiple_faces: bool,
}

impl EmbeddedLicense {
    pub(crate) fn inspect(
        inspection: &FontInspection<'_>,
        bytes: &[u8],
        face: u32,
        include_text: bool,
    ) -> Self {
        inspection.inspect_license(face).map_or_else(
            |_| Self::unreadable(),
            |info| {
                let version = crate::purpose::metrics(bytes, face).map(|(version, _)| version);
                Self::from_info(info, include_text, version, inspection.face_count() > 1)
            },
        )
    }

    pub(crate) fn from_bytes(bytes: &[u8], face: u32, include_text: bool) -> Self {
        FontInspection::new(bytes).map_or_else(
            |_| Self::unreadable(),
            |inspection| Self::inspect(&inspection, bytes, face, include_text),
        )
    }

    pub(crate) fn from_font(font: &FontInfo, include_text: bool) -> Self {
        let Ok(bytes) = std::fs::read(&font.path) else {
            return Self::unreadable();
        };
        if sha256(&bytes) != font.sha256 {
            return Self::unreadable();
        }
        Self::from_bytes(&bytes, font.face, include_text)
    }

    /// The verified original terms and copyright statement, in one notice.
    pub(crate) fn notice(&self) -> Option<String> {
        if self.kind != Some(LicenseKind::Ofl11) {
            return None;
        }
        let text = self.description.iter().find_map(embedded_text)?;
        let mut statements = Vec::new();
        for statement in self.copyright.iter().filter_map(embedded_text) {
            if !statements.contains(&statement) {
                statements.push(statement);
            }
        }
        (!statements.is_empty()).then(|| format!("{}\n\n{text}", statements.join("\n")))
    }

    pub(crate) fn unreadable() -> Self {
        Self {
            status: LicenseStatus::Unreadable,
            kind: None,
            description: Vec::new(),
            url: Vec::new(),
            copyright: Vec::new(),
            fs_type: EmbeddingFlags::Unreadable,
            os2_version: None,
            reserved_names_known: false,
            multiple_faces: false,
        }
    }

    fn from_info(
        info: LicenseInfo,
        include_text: bool,
        os2_version: Option<u16>,
        multiple_faces: bool,
    ) -> Self {
        let (status, kind) = assess(&info);
        let fs_type = match info.fs_type {
            FsType::Missing => EmbeddingFlags::Missing,
            FsType::Unreadable => EmbeddingFlags::Unreadable,
            FsType::Value(value) => EmbeddingFlags::Value(value),
        };
        // OFL defines reserved names by declarations after the copyright
        // statement. Keep ambiguous or unreadable declarations out of compose.
        let reserved_names_known = info.copyright.iter().all(|record| {
            matches!(&record.text, NameText::Decoded(value)
                if !normalize(value).to_lowercase().contains("reserved font name"))
        });
        Self {
            status,
            kind,
            description: records(info.description, include_text),
            url: records(info.url, true),
            copyright: records(info.copyright, include_text),
            fs_type,
            os2_version,
            reserved_names_known,
            multiple_faces,
        }
    }
}

fn embedded_text(record: &EmbeddedName) -> Option<&str> {
    match &record.text {
        EmbeddedText::Decoded(value) if !value.trim().is_empty() => Some(value),
        _ => None,
    }
}

fn records(entries: Vec<NameEntry>, include: bool) -> Vec<EmbeddedName> {
    if include {
        entries.into_iter().map(Into::into).collect()
    } else {
        Vec::new()
    }
}

fn decoded(record: &NameEntry) -> Option<&str> {
    match &record.text {
        NameText::Decoded(value) if !value.trim().is_empty() => Some(value.trim()),
        _ => None,
    }
}

fn assess(info: &LicenseInfo) -> (LicenseStatus, Option<LicenseKind>) {
    use LicenseStatus::*;
    if info.name_table == NameTable::Unreadable
        || info
            .description
            .iter()
            .chain(&info.url)
            .any(|record| !matches!(record.text, NameText::Decoded(_)))
    {
        return (Unreadable, None);
    }
    let descriptions = info
        .description
        .iter()
        .filter_map(decoded)
        .map(normalize)
        .collect::<Vec<_>>();
    let has_url = info.url.iter().any(|record| decoded(record).is_some());
    let Some(first) = descriptions.first() else {
        return (if has_url { Incomplete } else { Missing }, None);
    };
    if descriptions.iter().any(|text| text != first) {
        return (Unverified, None);
    }

    let canonical = normalize(include_str!("catalog/ofl-1.1.txt"));
    if first == &canonical
        && info
            .copyright
            .iter()
            .any(|notice| decoded(notice).is_some())
    {
        return (Verified, Some(LicenseKind::Ofl11));
    }

    let incomplete =
        first.starts_with("http://") || first.starts_with("https://") || first.len() < 350;
    (if incomplete { Incomplete } else { Unverified }, None)
}

fn normalize(text: &str) -> String {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.chars().all(|character| character == '-'))
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}
