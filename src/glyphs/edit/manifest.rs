//! The TOML manifest of `ktav font edit` (ADR 0047, 入力の形 and キー).

use super::super::invalid_manifest;
use super::super::manifest::{codepoint, name_is_valid, ranged, utf16_text, version_is_valid};
use super::super::variants::{
    self, Alternate, RawAlternate, RawVariationSequence, VariationSequence,
};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// An edit manifest with its defaults applied.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EditManifest {
    /// The font ID of `[source]`.
    #[serde(serialize_with = "source_table")]
    pub source: String,
    pub font: EditFont,
    #[serde(rename = "replace", skip_serializing_if = "Vec::is_empty")]
    pub replacements: Vec<Replacement>,
    #[serde(rename = "glyph", skip_serializing_if = "Vec::is_empty")]
    pub glyphs: Vec<AddedGlyph>,
    #[serde(rename = "metrics", skip_serializing_if = "Vec::is_empty")]
    pub metrics: Vec<MetricsEdit>,
    #[serde(
        rename = "unmap",
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "unmap_tables"
    )]
    pub unmaps: Vec<u32>,
    #[serde(rename = "variation_sequence", skip_serializing_if = "Vec::is_empty")]
    pub variation_sequences: Vec<VariationSequence>,
    #[serde(rename = "alternate", skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<Alternate>,
    /// The folder that relative SVG paths are read from.
    #[serde(skip)]
    pub base: PathBuf,
}

/// `[font]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EditFont {
    pub family: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ascender: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub descender: Option<i16>,
}

/// One `[[replace]]`. The target is `U+` or `gid:`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Replacement {
    pub target: String,
    pub svg: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance: Option<u16>,
    pub monochrome: bool,
}

/// One `[[glyph]]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AddedGlyph {
    pub name: String,
    pub svg: PathBuf,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_codepoint"
    )]
    pub codepoint: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance: Option<u16>,
    pub monochrome: bool,
}

/// One `[[metrics]]`, with at least one of the values.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MetricsEdit {
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_side_bearing: Option<i16>,
}

/// A glyph reference (ADR 0047, 字形の参照).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reference<'a> {
    /// The glyph of a character in the source cmap.
    Codepoint(u32),
    /// A glyph id of the source font.
    Gid(u32),
    /// The name of a `[[glyph]]`.
    Name(&'a str),
}

/// Parses a reference: `U+` with 4 to 6 hexadecimal digits, `gid:` with a
/// decimal number, or a name.
pub(crate) fn reference(text: &str) -> Result<Reference<'_>> {
    if text.starts_with("U+") {
        codepoint(text).map(Reference::Codepoint)
    } else if let Some(digits) = text.strip_prefix("gid:") {
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse::<u32>().ok())
            .flatten()
            .map(Reference::Gid)
            .ok_or_else(|| {
                invalid_manifest(format!(
                    "Use gid: and a decimal glyph number, not {text:?}."
                ))
            })
    } else {
        Ok(Reference::Name(text))
    }
}

fn source_table<S: serde::Serializer>(
    font: &str,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(1))?;
    map.serialize_entry("font", font)?;
    map.end()
}

fn unmap_tables<S: serde::Serializer>(
    codepoints: &[u32],
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::{SerializeMap, SerializeSeq};
    struct Unmap(u32);
    impl Serialize for Unmap {
        fn serialize<S: serde::Serializer>(
            &self,
            serializer: S,
        ) -> std::result::Result<S::Ok, S::Error> {
            let mut map = serializer.serialize_map(Some(1))?;
            map.serialize_entry("codepoint", &format!("U+{:04X}", self.0))?;
            map.end()
        }
    }
    let mut seq = serializer.serialize_seq(Some(codepoints.len()))?;
    for codepoint in codepoints {
        seq.serialize_element(&Unmap(*codepoint))?;
    }
    seq.end()
}

fn optional_codepoint<S: serde::Serializer>(
    codepoint: &Option<u32>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    match codepoint {
        Some(value) => serializer.serialize_str(&format!("U+{value:04X}")),
        None => serializer.serialize_none(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEdit {
    source: RawSource,
    font: RawFont,
    #[serde(default)]
    replace: Vec<RawReplace>,
    #[serde(default)]
    glyph: Vec<RawGlyph>,
    #[serde(default)]
    metrics: Vec<RawMetrics>,
    #[serde(default)]
    unmap: Vec<RawUnmap>,
    #[serde(default)]
    variation_sequence: Vec<RawVariationSequence>,
    #[serde(default)]
    alternate: Vec<RawAlternate>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSource {
    font: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFont {
    family: String,
    version: Option<String>,
    ascender: Option<i64>,
    descender: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReplace {
    target: String,
    svg: String,
    advance: Option<i64>,
    #[serde(default)]
    monochrome: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGlyph {
    name: String,
    svg: String,
    codepoint: Option<String>,
    advance: Option<i64>,
    #[serde(default)]
    monochrome: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMetrics {
    target: String,
    advance: Option<i64>,
    left_side_bearing: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUnmap {
    codepoint: String,
}

/// An advance of ADR 0047: 0 to 65535 here. `CFF ` fonts allow up to 32767,
/// which the edit checks once it knows the outline format.
fn advance(value: Option<i64>) -> Result<Option<u16>> {
    value
        .map(|value| ranged("advance", value, 0..=65535).map(|value| value as u16))
        .transpose()
}

impl EditManifest {
    /// Reads and checks a manifest file. Relative SVG paths are resolved
    /// from the manifest's folder.
    pub fn from_path(path: &Path) -> Result<EditManifest> {
        let with_path = |mut error: Error| {
            error.path = Some(path.to_owned());
            error
        };
        let text = std::fs::read_to_string(path).map_err(|error| {
            with_path(invalid_manifest(format!(
                "Could not read {}: {error}",
                path.display()
            )))
        })?;
        let base = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_owned();
        EditManifest::parse(&text, &base).map_err(with_path)
    }

    /// Checks a manifest's text; `base` is the folder of relative SVG paths.
    pub fn parse(text: &str, base: &Path) -> Result<EditManifest> {
        let raw: RawEdit =
            toml::from_str(text).map_err(|error| invalid_manifest(error.to_string()))?;
        let family = utf16_text("family", Some(raw.font.family), 255)?.unwrap();
        if let Some(version) = &raw.font.version
            && !version_is_valid(version)
        {
            return Err(invalid_manifest(format!(
                "Use a version like 1.000 with an integer part of at most 32767, not {version:?}."
            )));
        }
        let font = EditFont {
            family,
            version: raw.font.version,
            ascender: raw
                .font
                .ascender
                .map(|value| ranged("ascender", value, 1..=32767).map(|value| value as i16))
                .transpose()?,
            descender: raw
                .font
                .descender
                .map(|value| ranged("descender", value, -32768..=0).map(|value| value as i16))
                .transpose()?,
        };

        let replacements = raw
            .replace
            .into_iter()
            .map(|raw| {
                if matches!(reference(&raw.target)?, Reference::Name(_)) {
                    return Err(invalid_manifest(format!(
                        "A [[replace]] target is U+ or gid:, not {:?}.",
                        raw.target
                    )));
                }
                Ok(Replacement {
                    target: raw.target,
                    svg: PathBuf::from(raw.svg),
                    advance: advance(raw.advance)?,
                    monochrome: raw.monochrome,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let glyphs = raw
            .glyph
            .into_iter()
            .map(|raw| {
                if raw.name == ".notdef" || !name_is_valid(&raw.name) {
                    return Err(invalid_manifest(format!(
                        "The glyph name {:?} must have 1 to 63 ASCII letters, digits, '.' and '_', must not start with a digit or '.', and must not be .notdef.",
                        raw.name
                    )));
                }
                Ok(AddedGlyph {
                    name: raw.name,
                    svg: PathBuf::from(raw.svg),
                    codepoint: raw.codepoint.as_deref().map(codepoint).transpose()?,
                    advance: advance(raw.advance)?,
                    monochrome: raw.monochrome,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut names = BTreeSet::new();
        let mut codepoints = BTreeSet::new();
        for glyph in &glyphs {
            if !names.insert(glyph.name.as_str()) {
                return Err(Error::new(
                    "duplicate_glyph_name",
                    format!("Two glyphs are named {:?}.", glyph.name),
                ));
            }
            if let Some(codepoint) = glyph.codepoint
                && !codepoints.insert(codepoint)
            {
                return Err(Error::new(
                    "duplicate_codepoint",
                    format!("Two glyphs have U+{codepoint:04X}."),
                ));
            }
        }

        let metrics = raw
            .metrics
            .into_iter()
            .map(|raw| {
                if raw.advance.is_none() && raw.left_side_bearing.is_none() {
                    return Err(invalid_manifest(format!(
                        "The [[metrics]] of {:?} needs advance or left_side_bearing.",
                        raw.target
                    )));
                }
                reference(&raw.target)?;
                Ok(MetricsEdit {
                    target: raw.target,
                    advance: advance(raw.advance)?,
                    left_side_bearing: raw
                        .left_side_bearing
                        .map(|value| {
                            ranged("left_side_bearing", value, -32768..=32767)
                                .map(|value| value as i16)
                        })
                        .transpose()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let mut unmaps = Vec::new();
        for raw in raw.unmap {
            let value = codepoint(&raw.codepoint)?;
            if unmaps.contains(&value) {
                return Err(Error::new(
                    "duplicate_edit",
                    format!("Two [[unmap]] have U+{value:04X}."),
                ));
            }
            unmaps.push(value);
        }

        let variation_sequences = raw
            .variation_sequence
            .into_iter()
            .map(variants::variation_sequence)
            .collect::<Result<Vec<_>>>()?;
        variants::check_sequences(&variation_sequences)?;
        let alternates = raw
            .alternate
            .into_iter()
            .map(variants::alternate)
            .collect::<Result<Vec<_>>>()?;

        let references = metrics
            .iter()
            .map(|entry| &entry.target)
            .chain(variation_sequences.iter().map(|sequence| &sequence.glyph))
            .chain(
                alternates
                    .iter()
                    .flat_map(|entry| [&entry.glyph, &entry.alternate]),
            );
        for text in references {
            if let Reference::Name(name) = reference(text)?
                && !names.contains(name)
            {
                return Err(variants::unknown_glyph(name));
            }
        }

        Ok(EditManifest {
            source: raw.source.font,
            font,
            replacements,
            glyphs,
            metrics,
            unmaps,
            variation_sequences,
            alternates,
            base: base.to_owned(),
        })
    }
}
