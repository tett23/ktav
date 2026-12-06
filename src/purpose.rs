//! Selection rules for a specific use of a font edition.

use crate::{
    DocumentRole, EmbeddedLicense, EmbeddedText, EmbeddingFlags, FontInfo, LicenseKind,
    LicenseStatus, Origin,
};
use serde::{Serialize, Serializer};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FontPurpose {
    /// Reference the font in a project on this device.
    #[default]
    Project,
    /// Display or print on this device.
    Print,
    /// Embed into a PDF, using the whole font only when explicitly selected.
    PdfEmbed { whole_font: bool },
    /// Include the unmodified font with an HTML output.
    HtmlBundle,
    /// Include the unmodified font with an EPUB output.
    EpubBundle,
    /// Use the font as a source for a derived composite font.
    Compose,
}

impl FontPurpose {
    /// The command-line name of this use.
    pub fn name(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Print => "print",
            Self::PdfEmbed { .. } => "pdf-embed",
            Self::HtmlBundle => "html-bundle",
            Self::EpubBundle => "epub-bundle",
            Self::Compose => "compose",
        }
    }

    pub(crate) fn is_local_use(self) -> bool {
        matches!(self, Self::Project | Self::Print)
    }
}

impl Serialize for FontPurpose {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// The system agreement used to select a font for a particular search purpose.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSelectionBasis {
    MacosSla,
    ManualPermission,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "status", content = "reason")]
pub enum FontSelection {
    Enabled,
    Disabled(String),
}

pub(crate) fn select(
    font: &FontInfo,
    embedded: Option<&EmbeddedLicense>,
    metrics: Option<(u16, u16)>,
    purpose: FontPurpose,
) -> FontSelection {
    let disabled = |reason: &str| FontSelection::Disabled(reason.to_owned());
    if !font.available {
        return disabled("font_unavailable");
    }
    let kind = if let Some(embedded) = embedded {
        let Some(kind) = embedded.kind else {
            return disabled(&format!("embedded_license_{}", embedded.status.name()));
        };
        kind
    } else {
        let Some(kind) = font.license_kind.filter(|_| !font.license_unconfirmed) else {
            return disabled("license_unconfirmed");
        };
        kind
    };
    if purpose.is_local_use() {
        return FontSelection::Enabled;
    }
    if purpose == FontPurpose::Compose {
        if font.origin == Origin::Local {
            return disabled("composition_source_unsupported");
        }
        if font
            .licenses
            .iter()
            .any(|doc| doc.role == DocumentRole::Private)
        {
            return disabled("font_license_unverified");
        }
        if !matches!(kind, LicenseKind::Mit | LicenseKind::Ofl11) {
            return disabled("composition_license_unverified");
        }
        if embedded.is_some_and(|license| !license.reserved_names_known) {
            return disabled("reserved_font_names_unverified");
        }
        if font.version.as_deref().is_none_or(str::is_empty)
            || font.source.as_deref().is_none_or(str::is_empty)
        {
            return disabled("font_edition_unverified");
        }
    } else if matches!(purpose, FontPurpose::PdfEmbed { .. })
        && !matches!(kind, LicenseKind::Ofl11 | LicenseKind::Ipa10)
        || !matches!(
            kind,
            LicenseKind::Ofl11 | LicenseKind::Ipa10 | LicenseKind::Mit | LicenseKind::Apache20
        )
    {
        return disabled("license_review_required");
    }
    technical_restriction(embedded, metrics, purpose).map_or(FontSelection::Enabled, disabled)
}

pub(crate) fn technical_restriction(
    embedded: Option<&EmbeddedLicense>,
    metrics: Option<(u16, u16)>,
    purpose: FontPurpose,
) -> Option<&'static str> {
    let flags = match embedded {
        Some(license) => match (license.fs_type, license.os2_version) {
            (EmbeddingFlags::Value(flags), Some(version)) => Some((version, flags)),
            _ => None,
        },
        None => metrics,
    };
    let Some((version, flags)) = flags else {
        return Some("embedding_unverified");
    };
    if let Some(reason) = embedding_restriction(version, flags, purpose) {
        return Some(reason);
    }
    if is_bundle(purpose) && embedded.is_some_and(|license| license.multiple_faces) {
        return Some("collection_bundling_unverified");
    }
    None
}

/// Applies the macOS selection rules to a font already identified as bundled.
pub(crate) fn macos_search_selection(
    purpose: FontPurpose,
    flags: EmbeddingFlags,
) -> Option<FontSelection> {
    let reason = match purpose {
        FontPurpose::Compose => return None,
        FontPurpose::Project | FontPurpose::Print => return Some(FontSelection::Enabled),
        FontPurpose::HtmlBundle | FontPurpose::EpubBundle => "macos_font_bundling_restricted",
        FontPurpose::PdfEmbed { whole_font: true } => "macos_pdf_subset_required",
        FontPurpose::PdfEmbed { whole_font: false } => match flags {
            EmbeddingFlags::Value(0 | 4 | 8) => return Some(FontSelection::Enabled),
            EmbeddingFlags::Value(value) if value & 0x0200 != 0 => "embedding_bitmaps_only",
            EmbeddingFlags::Value(value) if value & 0x0100 != 0 => "embedding_no_subsetting",
            EmbeddingFlags::Value(2) => "embedding_restricted",
            _ => "embedding_unverified",
        },
    };
    Some(FontSelection::Disabled(reason.to_owned()))
}

/// A manual grant can fill missing evidence. Uninterpreted license prose and
/// conflicting records may themselves impose conditions, so they require review.
pub(crate) fn manual_confirmation_eligible(
    font: &FontInfo,
    embedded: &EmbeddedLicense,
    purpose: FontPurpose,
    selection: &FontSelection,
) -> bool {
    if !matches!(selection, FontSelection::Disabled(_))
        || !font.available
        || font.license_kind.is_some()
        || !font.licenses.is_empty()
        || !matches!(
            embedded.status,
            LicenseStatus::Missing | LicenseStatus::Incomplete | LicenseStatus::Unverified
        )
        || technical_restriction(Some(embedded), None, purpose).is_some()
    {
        return false;
    }
    let is_pointer = |text: &str| {
        (text.starts_with("https://") || text.starts_with("http://"))
            && text.split_whitespace().count() == 1
    };
    if !embedded.description.iter().all(|record| {
        matches!(&record.text, EmbeddedText::Decoded(text)
            if text.trim().is_empty() || is_pointer(text.trim()))
    }) {
        return false;
    }
    let mut addresses = embedded
        .description
        .iter()
        .chain(&embedded.url)
        .filter_map(|record| match &record.text {
            EmbeddedText::Decoded(text) if !text.trim().is_empty() => Some(text.trim()),
            _ => None,
        });
    match addresses.next() {
        None => true,
        Some(first) => is_pointer(first) && addresses.all(|address| address == first),
    }
}

pub(crate) fn is_bundle(purpose: FontPurpose) -> bool {
    matches!(purpose, FontPurpose::HtmlBundle | FontPurpose::EpubBundle)
}

pub(crate) fn embedding_restriction(
    version: u16,
    flags: u16,
    purpose: FontPurpose,
) -> Option<&'static str> {
    let usage = flags & 0x000e;
    // The two high flags did not exist in OS/2 versions 0 and 1.
    let limits = if version >= 2 { flags & 0x0300 } else { 0 };
    if flags & 1 != 0
        || (version >= 2 && flags & !0x030e != 0)
        || (version >= 3 && usage.count_ones() > 1)
    {
        return Some("embedding_unverified");
    }
    // OS/2 versions 0 through 2 permit the least restrictive set bit.
    let permission = [8, 4, 2].into_iter().find(|bit| usage & bit != 0);
    if permission == Some(2) {
        return Some("embedding_restricted");
    }
    if limits & 0x0200 != 0 {
        return Some("embedding_bitmaps_only");
    }
    match purpose {
        FontPurpose::PdfEmbed { whole_font: false } if limits & 0x0100 != 0 => {
            Some("embedding_no_subsetting")
        }
        FontPurpose::HtmlBundle | FontPurpose::EpubBundle if permission.is_some() => {
            Some("embedding_restricted")
        }
        FontPurpose::Compose if permission.is_some() || limits != 0 => {
            Some("embedding_restriction")
        }
        _ => None,
    }
}

pub(crate) fn metrics(bytes: &[u8], face: u32) -> Option<(u16, u16)> {
    use read_fonts::{FontRef, TableProvider};

    let table = FontRef::from_index(bytes, face).ok()?.os2().ok()?;
    (table.version() != u16::MAX).then(|| (table.version(), table.fs_type()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adr0019_i3_a2_macos_pdf_selection_requires_explicit_subset_permission() {
        let subset = FontPurpose::PdfEmbed { whole_font: false };
        for flags in [0, 4, 8] {
            assert_eq!(
                macos_search_selection(subset, EmbeddingFlags::Value(flags)),
                Some(FontSelection::Enabled)
            );
        }
        for (flags, reason) in [
            (EmbeddingFlags::Value(2), "embedding_restricted"),
            (EmbeddingFlags::Value(12), "embedding_unverified"),
            (EmbeddingFlags::Value(0x0108), "embedding_no_subsetting"),
            (EmbeddingFlags::Value(0x0200), "embedding_bitmaps_only"),
            (EmbeddingFlags::Missing, "embedding_unverified"),
            (EmbeddingFlags::Unreadable, "embedding_unverified"),
        ] {
            assert_eq!(
                macos_search_selection(subset, flags),
                Some(FontSelection::Disabled(reason.into()))
            );
        }
        assert_eq!(
            macos_search_selection(
                FontPurpose::PdfEmbed { whole_font: true },
                EmbeddingFlags::Value(0)
            ),
            Some(FontSelection::Disabled("macos_pdf_subset_required".into()))
        );
        assert_eq!(
            macos_search_selection(FontPurpose::Compose, EmbeddingFlags::Value(0)),
            None
        );
    }

    #[test]
    fn adr0018_i3_embedding_bits_account_for_the_os2_version() {
        let subset = FontPurpose::PdfEmbed { whole_font: false };
        let whole = FontPurpose::PdfEmbed { whole_font: true };
        assert_eq!(embedding_restriction(1, 0x8100, subset), None);
        assert_eq!(
            embedding_restriction(1, 0x0001, subset),
            Some("embedding_unverified")
        );
        assert_eq!(embedding_restriction(2, 0x000a, subset), None);
        assert_eq!(
            embedding_restriction(3, 0x000a, subset),
            Some("embedding_unverified")
        );
        assert_eq!(
            embedding_restriction(3, 0x0100, subset),
            Some("embedding_no_subsetting")
        );
        assert_eq!(embedding_restriction(3, 0x0100, whole), None);
        assert_eq!(
            embedding_restriction(3, 0x0200, whole),
            Some("embedding_bitmaps_only")
        );
        assert_eq!(
            embedding_restriction(3, 0x0004, FontPurpose::HtmlBundle),
            Some("embedding_restricted")
        );
    }
}
