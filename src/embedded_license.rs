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
    #[serde(skip)]
    pub(crate) internal_conflict: bool,
    #[serde(skip)]
    pub(crate) invalid_spdx: bool,
    /// The records name more than one known license, or one that ktav has no rules for,
    /// so reading the terms cannot settle them (ADR 0090).
    #[serde(skip)]
    pub(crate) review_blocked: bool,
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
        let body = if short_notice_kind(text) == Some(LicenseKind::Ofl11) {
            include_str!("catalog/ofl-1.1.txt")
        } else {
            text
        };
        let mut statements = Vec::new();
        for statement in self.copyright.iter().filter_map(embedded_text) {
            if !statements.contains(&statement) {
                statements.push(statement);
            }
        }
        (!statements.is_empty()).then(|| format!("{}\n\n{body}", statements.join("\n")))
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
            internal_conflict: false,
            invalid_spdx: false,
            review_blocked: false,
        }
    }

    fn from_info(
        info: LicenseInfo,
        include_text: bool,
        os2_version: Option<u16>,
        multiple_faces: bool,
    ) -> Self {
        let Assessment {
            status,
            kind,
            internal_conflict,
            invalid_spdx,
        } = assess_detail(&info);
        let kinds = declared_kinds(&info);
        let review_blocked = matches!(unique_kind(&kinds), UniqueKind::Conflict)
            || kinds.contains(&LicenseKind::Other);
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
            internal_conflict,
            invalid_spdx,
            review_blocked,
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

struct Assessment {
    status: LicenseStatus,
    kind: Option<LicenseKind>,
    internal_conflict: bool,
    invalid_spdx: bool,
}

#[cfg(test)]
fn assess(info: &LicenseInfo) -> (LicenseStatus, Option<LicenseKind>) {
    let result = assess_detail(info);
    (result.status, result.kind)
}

fn assess_detail(info: &LicenseInfo) -> Assessment {
    use LicenseStatus::*;
    let out = |status, kind, internal_conflict, invalid_spdx| Assessment {
        status,
        kind,
        internal_conflict,
        invalid_spdx,
    };
    if info.name_table == NameTable::Unreadable
        || info
            .description
            .iter()
            .chain(&info.url)
            .any(|record| !matches!(record.text, NameText::Decoded(_)))
    {
        return out(Unreadable, None, false, false);
    }
    let raw_descriptions: Vec<&str> = info.description.iter().filter_map(decoded).collect();
    let descriptions: Vec<String> = raw_descriptions.iter().map(|s| normalize(s)).collect();
    let urls: Vec<&str> = info.url.iter().filter_map(decoded).collect();
    let has_url = !urls.is_empty();
    let urls_conflict = urls
        .first()
        .is_some_and(|first| urls.iter().any(|url| !url.eq_ignore_ascii_case(first)));

    let mut url_kinds = Vec::new();
    for url in &urls {
        if let Some(kind) = kind_from_url(url) {
            url_kinds.push(kind);
        }
    }
    let url_kind = match unique_kind(&url_kinds) {
        UniqueKind::Conflict => return out(Unverified, None, true, false),
        UniqueKind::Single(kind) => Some(kind),
        UniqueKind::None => None,
    };

    let Some(first) = descriptions.first() else {
        if let Some(kind) = url_kind
            && url_kinds.len() == urls.len()
        {
            return out(Verified, Some(kind), urls_conflict, false);
        }
        return out(
            if has_url { Incomplete } else { Missing },
            None,
            urls_conflict,
            false,
        );
    };

    if descriptions.iter().any(|text| text != first) {
        return out(Unverified, None, true, false);
    }

    // Check SPDX-License-Identifier lines across descriptions.
    if let Some(spdx_result) = identify_spdx(raw_descriptions[0]) {
        return match spdx_result {
            Some(kind) => {
                if let Some(u_kind) = url_kind
                    && u_kind != kind
                {
                    out(Unverified, None, true, false)
                } else {
                    out(Verified, Some(kind), urls_conflict, false)
                }
            }
            None => out(Unverified, None, urls_conflict, true),
        };
    }

    let has_copyright = info
        .copyright
        .iter()
        .any(|notice| decoded(notice).is_some());

    let canonical = normalize(include_str!("catalog/ofl-1.1.txt"));
    if first == &canonical && has_copyright {
        return if url_kind.is_some_and(|u| u != LicenseKind::Ofl11) {
            out(Unverified, None, true, false)
        } else {
            out(Verified, Some(LicenseKind::Ofl11), urls_conflict, false)
        };
    }

    // ADR 0084, ADR 0090: a short notice needs a known URL of the same license in
    // every name ID 14 record, and a copyright statement.
    if let Some(kind) = short_notice_kind(raw_descriptions[0])
        && url_kind == Some(kind)
        && url_kinds.len() == urls.len()
        && has_copyright
    {
        return out(Verified, Some(kind), urls_conflict, false);
    }

    if let Some(kind) = identify_canonical_text(first) {
        return if url_kind.is_some_and(|u| u != kind) {
            out(Unverified, None, true, false)
        } else {
            out(Verified, Some(kind), urls_conflict, false)
        };
    }

    if let Some(kind) = kind_from_url(first) {
        return if url_kind.is_some_and(|u| u != kind) {
            out(Unverified, None, true, false)
        } else {
            out(Verified, Some(kind), urls_conflict, false)
        };
    }

    let incomplete =
        first.starts_with("http://") || first.starts_with("https://") || first.len() < 350;
    out(
        if incomplete { Incomplete } else { Unverified },
        None,
        urls_conflict,
        false,
    )
}

const OFL_SHORT_NOTICES: &[&str] = &[
    "This Font Software is licensed under the SIL Open Font License, Version 1.1. This Font Software is distributed on an \"AS IS\" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.",
    "This Font Software is licensed under the SIL Open Font License, Version 1.1. This Font Software is distributed on an 'AS IS' BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.",
    "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: http://scripts.sil.org/OFL. This Font Software is distributed on an 'AS IS' BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.",
    "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: http://scripts.sil.org/OFL. This Font Software is distributed on an \"AS IS\" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.",
    "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: https://scripts.sil.org/OFL. This Font Software is distributed on an 'AS IS' BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.",
    "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: https://scripts.sil.org/OFL. This Font Software is distributed on an \"AS IS\" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.",
];

fn normalize_short_notice(text: &str) -> String {
    let replaced: String = text
        .chars()
        .map(|ch| match ch {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            other => other,
        })
        .collect();
    normalize(&replaced)
}

/// OFL 1.1 notices that end with the URL of the FAQ, and the Apache 2.0 notice.
/// Each may end with a period (ADR 0090).
const SHORTEST_NOTICES: &[(LicenseKind, &str)] = &[
    (
        LicenseKind::Ofl11,
        "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: http://scripts.sil.org/OFL",
    ),
    (
        LicenseKind::Ofl11,
        "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: https://scripts.sil.org/OFL",
    ),
    (
        LicenseKind::Ofl11,
        "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: https://openfontlicense.org",
    ),
    (
        LicenseKind::Apache20,
        "Licensed under the Apache License, Version 2.0",
    ),
];

/// The license that `text` announces when it is exactly a known short notice.
fn short_notice_kind(text: &str) -> Option<LicenseKind> {
    let normalized = normalize_short_notice(text);
    if OFL_SHORT_NOTICES.contains(&normalized.as_str()) {
        return Some(LicenseKind::Ofl11);
    }
    let sentence = normalized.strip_suffix('.').unwrap_or(&normalized);
    SHORTEST_NOTICES
        .iter()
        .find(|(_, notice)| *notice == sentence)
        .map(|(kind, _)| *kind)
}

/// Every known license that the description and URL records name, whether or not
/// the records are enough to verify it.
fn declared_kinds(info: &LicenseInfo) -> Vec<LicenseKind> {
    let descriptions = info
        .description
        .iter()
        .filter_map(decoded)
        .flat_map(|text| {
            let normalized = normalize(text);
            spdx_kinds(text)
                .into_iter()
                .flatten()
                .chain(crate::license_text::kind(text))
                .chain(identify_canonical_text(&normalized))
                .chain(kind_from_url(&normalized))
                .chain(short_notice_kind(text))
        });
    let urls = info
        .url
        .iter()
        .filter_map(decoded)
        .filter_map(kind_from_url);
    descriptions.chain(urls).collect()
}

enum UniqueKind {
    None,
    Single(LicenseKind),
    Conflict,
}

fn unique_kind(kinds: &[LicenseKind]) -> UniqueKind {
    let Some(&first) = kinds.first() else {
        return UniqueKind::None;
    };
    if kinds.iter().all(|&k| k == first) {
        UniqueKind::Single(first)
    } else {
        UniqueKind::Conflict
    }
}

/// The license of each `SPDX-License-Identifier:` line, or `None` for an unknown one.
pub(crate) fn spdx_kinds(text: &str) -> Vec<Option<LicenseKind>> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line
                .trim()
                .trim_start_matches(['#', '/', '*', ';', '-'])
                .trim()
                .split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case("SPDX-License-Identifier")
                .then(|| crate::license::kind_from_spdx(value.trim().trim_end_matches("*/").trim()))
        })
        .collect()
}

/// Returns `Some(Some(kind))` when `SPDX-License-Identifier:` lines unambiguously
/// resolve to one known `LicenseKind`, `Some(None)` when an SPDX line is present
/// but unknown/conflicting, or `None` when no SPDX line is present.
pub(crate) fn identify_spdx(text: &str) -> Option<Option<LicenseKind>> {
    let kinds = spdx_kinds(text);
    let first = *kinds.first()?;
    Some(first.filter(|_| kinds.iter().all(|kind| *kind == first)))
}

pub(crate) fn identify_canonical_text(normalized: &str) -> Option<LicenseKind> {
    let candidates: &[(&str, LicenseKind)] = &[
        (include_str!("catalog/licenses/MIT.txt"), LicenseKind::Mit),
        (
            include_str!("catalog/licenses/Apache-2.0.txt"),
            LicenseKind::Apache20,
        ),
        (include_str!("catalog/licenses/IPA.txt"), LicenseKind::Ipa10),
        (
            include_str!("catalog/licenses/Ubuntu-font-1.0.txt"),
            LicenseKind::Ufl10,
        ),
    ];
    for &(template, kind) in candidates {
        if normalized == normalize(template) {
            return Some(kind);
        }
    }
    None
}

pub(crate) fn kind_from_url(raw: &str) -> Option<LicenseKind> {
    let trimmed = raw.trim();
    if trimmed.split_whitespace().count() != 1 {
        return None;
    }
    let normalized = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let normalized = normalized.strip_suffix("/legalcode").unwrap_or(&normalized);
    if let Some(spdx_id) = normalized.strip_prefix("spdx.org/licenses/") {
        let spdx_id = spdx_id
            .strip_suffix(".html")
            .or_else(|| spdx_id.strip_suffix(".json"))
            .unwrap_or(spdx_id);
        return crate::license::kind_from_spdx(spdx_id);
    }
    match normalized {
        "openfontlicense.org"
        | "openfontlicense.org/open-font-license-official-text"
        | "scripts.sil.org/ofl" => Some(LicenseKind::Ofl11),
        "opensource.org/license/mit" | "opensource.org/licenses/mit" => Some(LicenseKind::Mit),
        "www.apache.org/licenses/license-2.0" | "apache.org/licenses/license-2.0" => {
            Some(LicenseKind::Apache20)
        }
        "moji.or.jp/ipafont/license" | "ipafont.ipa.go.jp/ipa_font_license_v1.html" => {
            Some(LicenseKind::Ipa10)
        }
        "creativecommons.org/licenses/by/4.0" => Some(LicenseKind::CcBy40),
        "creativecommons.org/licenses/by-nd/4.0" => Some(LicenseKind::CcByNd40),
        "creativecommons.org/publicdomain/zero/1.0" => Some(LicenseKind::Cc010),
        "opensource.org/license/bsd-2-clause" | "opensource.org/licenses/bsd-2-clause" => {
            Some(LicenseKind::Bsd2Clause)
        }
        "opensource.org/license/bsd-3-clause" | "opensource.org/licenses/bsd-3-clause" => {
            Some(LicenseKind::Bsd3Clause)
        }
        "www.mozilla.org/en-us/mpl/2.0" | "mozilla.org/mpl/2.0" => Some(LicenseKind::Mpl20),
        "ubuntu.com/legal/font-licence" => Some(LicenseKind::Ufl10),
        _ => None,
    }
}

pub(crate) fn normalize(text: &str) -> String {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.chars().all(|character| character == '-'))
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_entry(text: &str) -> NameEntry {
        NameEntry {
            record_index: 0,
            platform_id: 3,
            encoding_id: 1,
            language_id: 0x0409,
            text: NameText::Decoded(text.to_owned()),
            language_tag: None,
        }
    }

    fn license_info(description: Vec<&str>, url: Vec<&str>) -> LicenseInfo {
        LicenseInfo {
            name_table: NameTable::Readable,
            fs_type: FsType::Value(0),
            description: description.into_iter().map(name_entry).collect(),
            url: url.into_iter().map(name_entry).collect(),
            copyright: Vec::new(),
        }
    }

    #[test]
    fn adr0079_i3_unknown_spdx_falls_back_to_review() {
        let unknown = license_info(vec!["SPDX-License-Identifier: Custom-1.0"], vec![]);
        assert_eq!(assess(&unknown), (LicenseStatus::Unverified, None));

        let conflicting_spdx = license_info(
            vec!["SPDX-License-Identifier: MIT\nSPDX-License-Identifier: CC-BY-4.0"],
            vec![],
        );
        assert_eq!(assess(&conflicting_spdx), (LicenseStatus::Unverified, None));

        let conflicting_with_url = license_info(
            vec!["SPDX-License-Identifier: MIT"],
            vec!["https://creativecommons.org/licenses/by/4.0/"],
        );
        assert_eq!(
            assess(&conflicting_with_url),
            (LicenseStatus::Unverified, None)
        );

        for (spdx, expected) in [
            ("CC-BY-4.0", LicenseKind::CcBy40),
            ("CC-BY-ND-4.0", LicenseKind::CcByNd40),
            ("CC0-1.0", LicenseKind::Cc010),
            ("BSD-2-Clause", LicenseKind::Bsd2Clause),
            ("BSD-3-Clause", LicenseKind::Bsd3Clause),
            ("MPL-2.0", LicenseKind::Mpl20),
            ("UFL-1.0", LicenseKind::Ufl10),
        ] {
            let info = license_info(vec![&format!("SPDX-License-Identifier: {spdx}")], vec![]);
            assert_eq!(assess(&info), (LicenseStatus::Verified, Some(expected)));
        }

        let by_url = license_info(vec![], vec!["https://spdx.org/licenses/CC0-1.0.html"]);
        assert_eq!(
            assess(&by_url),
            (LicenseStatus::Verified, Some(LicenseKind::Cc010))
        );
    }
}
