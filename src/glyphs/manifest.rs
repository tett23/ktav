//! The TOML manifest of `ktav font build` (ADR 0045, 入力の形).

use super::base_jstf::{Baseline, Justification};
use super::gdef::GlyphDefinitions;
use super::layout::{FeatureEntry, LookupEntry, Older};
use super::math::Math;
use super::profile::{Cut, Profile};
use super::value::{Scalar, Values};
use super::variants::{self, Alternate, RawAlternate, RawVariationSequence, VariationSequence};
use super::variation::{
    self, Axis, AxisValue, Location, Master, NamedInstance, Space, Substitution, Variation,
};
use super::{invalid_manifest, opentype};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A manifest: the face, the glyphs, the ligatures and the glyph variants
/// (ADR 0046).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Manifest {
    pub font: Font,
    #[serde(rename = "glyph")]
    pub glyphs: Vec<Glyph>,
    #[serde(rename = "ligature")]
    pub ligatures: Vec<Ligature>,
    #[serde(rename = "variation_sequence", skip_serializing_if = "Vec::is_empty")]
    pub variation_sequences: Vec<VariationSequence>,
    #[serde(rename = "alternate", skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<Alternate>,
    /// The kern pairs (ADR 0050).
    #[serde(rename = "kerning", skip_serializing_if = "Vec::is_empty")]
    pub kerning: Vec<Kerning>,
    #[serde(rename = "contextual", skip_serializing_if = "Vec::is_empty")]
    pub contextual: Vec<Contextual>,
    /// The glyph lists that `@name` refers to (ADR 0086).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, Vec<String>>,
    #[serde(rename = "lookup", skip_serializing_if = "Vec::is_empty")]
    pub lookups: Vec<LookupEntry>,
    #[serde(rename = "feature", skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<FeatureEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gdef: Option<GlyphDefinitions>,
    #[serde(rename = "baseline", skip_serializing_if = "Vec::is_empty")]
    pub baselines: Vec<Baseline>,
    #[serde(rename = "justification", skip_serializing_if = "Vec::is_empty")]
    pub justifications: Vec<Justification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub math: Option<Math>,
    /// The axes and the masters (ADR 0087).
    #[serde(flatten)]
    pub variation: Variation,
    /// The other shapes of the font (ADR 0087).
    #[serde(rename = "profile", skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
    /// What the profile of this manifest leaves out.
    #[serde(skip)]
    pub(super) cut: Cut,
    /// The folder that relative SVG paths are read from.
    #[serde(skip)]
    pub base: PathBuf,
}

/// `[font]` with its defaults applied.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Font {
    pub family: String,
    pub version: String,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license_url: Option<String>,
    /// The characters that separate words (ADR 0049).
    #[serde(serialize_with = "codepoints_text")]
    pub word_separators: Vec<u32>,
    #[serde(skip_serializing_if = "Outline::is_cff")]
    pub outline: Outline,
    /// Whether contours may overlap, so TrueType outlines are rounded
    /// without a check of their arrangement (ADR 0087).
    #[serde(skip_serializing_if = "variation::is_false")]
    pub overlap: bool,
    #[serde(flatten)]
    pub face: FaceDetails,
}

/// The keys of `[font]` that ADR 0086 adds, as the manifest gives them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FaceDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typographic_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typographic_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic_angle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_pitch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panose: Option<[u8; 10]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_height: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cap_height: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline_position: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline_thickness: Option<i16>,
}

impl FaceDetails {
    pub(crate) fn style(&self) -> &str {
        self.style.as_deref().unwrap_or("Regular")
    }

    pub(crate) fn italic_angle(&self) -> f64 {
        self.italic_angle.unwrap_or(0.0)
    }

    pub(crate) fn is_bold(&self) -> bool {
        matches!(self.style(), "Bold" | "Bold Italic")
    }

    pub(crate) fn is_italic(&self) -> bool {
        matches!(self.style(), "Italic" | "Bold Italic") || self.italic_angle() != 0.0
    }
}

/// The outline format of the generated font.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outline {
    #[default]
    Cff,
    Glyf,
}

impl Outline {
    fn is_cff(&self) -> bool {
        *self == Self::Cff
    }
}

/// One `[[contextual]]` substitution in reading order.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Contextual {
    pub before: Vec<String>,
    pub input: String,
    pub after: Vec<String>,
    pub replacement: String,
}

/// One `[[glyph]]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Glyph {
    pub name: String,
    pub svg: PathBuf,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "codepoint_text"
    )]
    pub codepoint: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance: Option<u16>,
    pub monochrome: bool,
}

/// The ligature features, in the order of their lookups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Feature {
    Rlig,
    Liga,
    Dlig,
}

impl Feature {
    pub(crate) fn tag(self) -> [u8; 4] {
        match self {
            Feature::Rlig => *b"rlig",
            Feature::Liga => *b"liga",
            Feature::Dlig => *b"dlig",
        }
    }
}

/// Where a ligature applies (ADR 0049).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Boundary {
    /// Anywhere (ADR 0045).
    None,
    /// Only where neither the glyph before nor the glyph after is a word
    /// glyph.
    Word,
}

/// One `[[ligature]]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ligature {
    pub components: Vec<String>,
    pub glyph: String,
    pub feature: Feature,
    pub boundary: Boundary,
}

/// One `[[kerning]]` (ADR 0050): `value` is added to the advance of
/// `left` when `right` follows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Kerning {
    pub left: String,
    pub right: String,
    pub value: Scalar,
}

fn codepoints_text<S: serde::Serializer>(
    codepoints: &[u32],
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.collect_seq(codepoints.iter().map(|value| format!("U+{value:04X}")))
}

fn codepoint_text<S: serde::Serializer>(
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
struct RawManifest {
    font: RawFont,
    #[serde(default)]
    glyph: Vec<RawGlyph>,
    #[serde(default)]
    ligature: Vec<RawLigature>,
    #[serde(default)]
    variation_sequence: Vec<RawVariationSequence>,
    #[serde(default)]
    alternate: Vec<RawAlternate>,
    #[serde(default)]
    kerning: Vec<RawKerning>,
    #[serde(default)]
    contextual: Vec<Contextual>,
    #[serde(default)]
    groups: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    lookup: Vec<toml::Table>,
    #[serde(default)]
    feature: Vec<FeatureEntry>,
    gdef: Option<GlyphDefinitions>,
    #[serde(default)]
    baseline: Vec<Baseline>,
    #[serde(default)]
    justification: Vec<Justification>,
    math: Option<Math>,
    #[serde(default)]
    axis: Vec<Axis>,
    #[serde(default)]
    master: Vec<Master>,
    #[serde(default)]
    instance: Vec<NamedInstance>,
    #[serde(default)]
    axis_value: Vec<AxisValue>,
    #[serde(default)]
    substitution: Vec<Substitution>,
    #[serde(default)]
    profile: Vec<Profile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFont {
    family: String,
    version: String,
    units_per_em: Option<i64>,
    ascender: Option<i64>,
    descender: Option<i64>,
    copyright: Option<String>,
    license: Option<String>,
    license_url: Option<String>,
    word_separators: Option<Vec<String>>,
    #[serde(default)]
    outline: Outline,
    style: Option<String>,
    typographic_family: Option<String>,
    typographic_style: Option<String>,
    weight: Option<i64>,
    width: Option<i64>,
    italic_angle: Option<f64>,
    fixed_pitch: Option<bool>,
    panose: Option<[u8; 10]>,
    x_height: Option<i64>,
    cap_height: Option<i64>,
    underline_position: Option<i64>,
    underline_thickness: Option<i64>,
    #[serde(default)]
    overlap: bool,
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
struct RawLigature {
    components: Vec<String>,
    glyph: String,
    feature: Option<String>,
    boundary: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKerning {
    left: String,
    right: String,
    value: Scalar,
}

/// The longest glyph name, including the names of color layers.
pub(crate) const NAME_LIMIT: usize = 63;

impl Manifest {
    /// Reads and checks a manifest file. Relative SVG paths are resolved
    /// from the manifest's folder.
    pub fn from_path(path: &Path) -> Result<Manifest> {
        let text = std::fs::read_to_string(path).map_err(|error| {
            with_path(
                invalid_manifest(format!("Could not read {}: {error}", path.display())),
                path,
            )
        })?;
        let base = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_owned();
        Manifest::parse(&text, &base).map_err(|error| with_path(error, path))
    }

    /// Checks a manifest's text; `base` is the folder of relative SVG paths.
    pub fn parse(text: &str, base: &Path) -> Result<Manifest> {
        let raw: RawManifest =
            toml::from_str(text).map_err(|error| invalid_manifest(error.to_string()))?;
        let font = font(raw.font)?;
        let glyphs = raw
            .glyph
            .into_iter()
            .map(glyph)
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
        let ligatures = raw
            .ligature
            .into_iter()
            .map(ligature)
            .collect::<Result<Vec<_>>>()?;
        let mut seen = BTreeMap::new();
        for ligature in &ligatures {
            for name in ligature.components.iter().chain([&ligature.glyph]) {
                if !names.contains(name.as_str()) {
                    return Err(Error::new(
                        "unknown_glyph",
                        format!("A ligature refers to the missing glyph {name:?}."),
                    ));
                }
            }
            if seen.insert(&ligature.components, ()).is_some() {
                return Err(Error::new(
                    "duplicate_ligature",
                    format!(
                        "Two ligatures have the components {:?}.",
                        ligature.components
                    ),
                ));
            }
        }
        let variation_sequences = raw
            .variation_sequence
            .into_iter()
            .map(variants::variation_sequence)
            .collect::<Result<Vec<_>>>()?;
        let alternates = raw
            .alternate
            .into_iter()
            .map(variants::alternate)
            .collect::<Result<Vec<_>>>()?;
        variants::check_sequences(&variation_sequences)?;
        let references = variation_sequences
            .iter()
            .map(|sequence| &sequence.glyph)
            .chain(
                alternates
                    .iter()
                    .flat_map(|entry| [&entry.glyph, &entry.alternate]),
            );
        for name in references {
            if !names.contains(name.as_str()) {
                return Err(variants::unknown_glyph(name));
            }
        }
        let variation = Variation {
            axes: raw.axis,
            masters: raw.master,
            instances: raw.instance,
            axis_values: raw.axis_value,
            substitutions: raw.substitution,
        };
        variation.check(&glyphs)?;
        let kerning = raw
            .kerning
            .into_iter()
            .map(kerning)
            .collect::<Result<Vec<_>>>()?;
        let mut pairs = BTreeSet::new();
        for entry in &kerning {
            for name in [&entry.left, &entry.right] {
                if !names.contains(name.as_str()) {
                    return Err(Error::new(
                        "unknown_glyph",
                        format!("A kerning pair refers to the missing glyph {name:?}."),
                    ));
                }
            }
            if !pairs.insert((&entry.left, &entry.right)) {
                return Err(Error::new(
                    "duplicate_kerning",
                    format!(
                        "Two kerning pairs have the left {:?} and the right {:?}.",
                        entry.left, entry.right
                    ),
                ));
            }
        }
        check_contextual(&raw.contextual, &names)?;
        let lookups = raw
            .lookup
            .into_iter()
            .map(LookupEntry::read)
            .collect::<Result<Vec<_>>>()?;
        raw.feature.iter().try_for_each(FeatureEntry::check)?;
        let manifest = Manifest {
            font,
            glyphs,
            ligatures,
            variation_sequences,
            alternates,
            kerning,
            contextual: raw.contextual,
            groups: raw.groups,
            lookups,
            features: raw.feature,
            gdef: raw.gdef,
            baselines: raw.baseline,
            justifications: raw.justification,
            math: raw.math,
            variation,
            profiles: raw.profile,
            cut: Cut::default(),
            base: base.to_owned(),
        };
        // ADR 0086: find the errors of names and rules before any SVG is
        // read. The build resolves the manifest again with the glyph boxes.
        let count = u16::try_from(manifest.glyphs.len() + 1).unwrap_or(u16::MAX);
        let space = Space::new(&manifest.variation, &Location::new())?;
        let values = Values::new(&space, &manifest.variation.masters);
        for entry in &manifest.kerning {
            values.scalar(&entry.value)?;
        }
        opentype::resolve(&manifest, Older::default(), &values, count, &|_| None)?;
        manifest.check_profiles()?;
        Ok(manifest)
    }
}

fn check_contextual(rules: &[Contextual], names: &BTreeSet<&str>) -> Result<()> {
    let mut conditions = BTreeSet::new();
    for rule in rules {
        if rule.before.is_empty() && rule.after.is_empty() {
            return Err(invalid_manifest(
                "A contextual substitution requires a glyph before or after its input.",
            ));
        }
        for name in rule
            .before
            .iter()
            .chain(&rule.after)
            .chain([&rule.input, &rule.replacement])
        {
            if !names.contains(name.as_str()) {
                return Err(unknown_contextual_glyph(name));
            }
        }
        if !conditions.insert((&rule.before, &rule.input, &rule.after)) {
            return Err(invalid_manifest(format!(
                "Two contextual substitutions have the same condition for {:?}.",
                rule.input
            )));
        }
    }
    Ok(())
}

pub(super) fn unknown_contextual_glyph(name: &str) -> Error {
    Error::new(
        "unknown_glyph",
        format!("A contextual substitution refers to the missing glyph {name:?}."),
    )
}

fn with_path(mut error: Error, path: &Path) -> Error {
    error.path = Some(path.to_owned());
    error
}

pub(crate) fn utf16_text(key: &str, value: Option<String>, limit: usize) -> Result<Option<String>> {
    match value {
        Some(text) if !(1..=limit).contains(&text.encode_utf16().count()) => Err(invalid_manifest(
            format!("Use a {key} of 1 to {limit} UTF-16 code units."),
        )),
        value => Ok(value),
    }
}

pub(crate) fn ranged(key: &str, value: i64, range: std::ops::RangeInclusive<i64>) -> Result<i64> {
    if range.contains(&value) {
        Ok(value)
    } else {
        Err(invalid_manifest(format!(
            "Use a {key} from {} to {}.",
            range.start(),
            range.end()
        )))
    }
}

/// Rounds half away from zero, as `f64::round` does.
pub(crate) fn round(value: f64) -> i64 {
    value.round() as i64
}

/// Checks the keys of ADR 0086 (書体の情報).
fn face_details(raw: &RawFont) -> Result<FaceDetails> {
    let number = |key: &str, value: Option<i64>, range: std::ops::RangeInclusive<i64>| {
        value.map(|value| ranged(key, value, range)).transpose()
    };
    let int16 = |key: &str, value: Option<i64>, least: i64| {
        number(key, value, least..=32767).map(|value| value.map(|value| value as i16))
    };
    if raw.typographic_family.is_some() != raw.typographic_style.is_some() {
        return Err(invalid_manifest(
            "Use typographic_family and typographic_style together.",
        ));
    }
    if let Some(angle) = raw.italic_angle
        && !(angle > -90.0 && angle < 90.0)
    {
        return Err(invalid_manifest(
            "Use an italic_angle greater than -90 and less than 90.",
        ));
    }
    Ok(FaceDetails {
        style: utf16_text("style", raw.style.clone(), 255)?,
        typographic_family: utf16_text("typographic_family", raw.typographic_family.clone(), 255)?,
        typographic_style: utf16_text("typographic_style", raw.typographic_style.clone(), 255)?,
        weight: number("weight", raw.weight, 1..=1000)?.map(|value| value as u16),
        width: number("width", raw.width, 1..=9)?.map(|value| value as u16),
        italic_angle: raw.italic_angle,
        fixed_pitch: raw.fixed_pitch,
        panose: raw.panose,
        x_height: int16("x_height", raw.x_height, 0)?,
        cap_height: int16("cap_height", raw.cap_height, 0)?,
        underline_position: int16("underline_position", raw.underline_position, -32768)?,
        underline_thickness: int16("underline_thickness", raw.underline_thickness, 0)?,
    })
}

fn font(raw: RawFont) -> Result<Font> {
    let face = face_details(&raw)?;
    let family = utf16_text("family", Some(raw.family), 255)?.unwrap();
    if !version_is_valid(&raw.version) {
        return Err(invalid_manifest(format!(
            "Use a version like 1.000 with an integer part of at most 32767, not {:?}.",
            raw.version
        )));
    }
    let units_per_em = ranged("units_per_em", raw.units_per_em.unwrap_or(1000), 16..=16384)?;
    let ascender = ranged(
        "ascender",
        raw.ascender
            .unwrap_or_else(|| round(units_per_em as f64 * 0.88)),
        1..=32767,
    )?;
    let descender = ranged(
        "descender",
        raw.descender.unwrap_or(ascender - units_per_em),
        -32768..=0,
    )?;
    let license_url = utf16_text("license_url", raw.license_url, 8191)?;
    if let Some(url) = &license_url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Err(invalid_manifest(
            "Use a license_url that starts with http:// or https://.",
        ));
    }
    let word_separators = match raw.word_separators {
        None => vec![0x20],
        Some(texts) => {
            let codepoints = texts
                .iter()
                .map(|text| codepoint(text))
                .collect::<Result<Vec<_>>>()?;
            let mut seen = BTreeSet::new();
            if let Some(repeated) = codepoints.iter().find(|value| !seen.insert(**value)) {
                return Err(invalid_manifest(format!(
                    "word_separators has U+{repeated:04X} twice."
                )));
            }
            codepoints
        }
    };
    Ok(Font {
        family,
        version: raw.version,
        units_per_em: units_per_em as u16,
        ascender: ascender as i16,
        descender: descender as i16,
        copyright: utf16_text("copyright", raw.copyright, 8191)?,
        license: utf16_text("license", raw.license, 8191)?,
        license_url,
        word_separators,
        outline: raw.outline,
        face,
        overlap: raw.overlap,
    })
}

pub(crate) fn version_is_valid(version: &str) -> bool {
    let Some((integer, fraction)) = version.split_once('.') else {
        return false;
    };
    let digits =
        |part: &str| (1..=5).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    digits(integer) && digits(fraction) && integer.parse::<u32>().is_ok_and(|value| value <= 32767)
}

/// Whether a glyph name follows ADR 0045's rules.
pub(crate) fn name_is_valid(name: &str) -> bool {
    name == ".notdef"
        || ((1..=NAME_LIMIT).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
            && !name.starts_with(|c: char| c.is_ascii_digit() || c == '.'))
}

fn glyph(raw: RawGlyph) -> Result<Glyph> {
    if !name_is_valid(&raw.name) {
        return Err(invalid_manifest(format!(
            "The glyph name {:?} must have 1 to 63 ASCII letters, digits, '.' and '_', and must not start with a digit or '.'.",
            raw.name
        )));
    }
    let codepoint = raw.codepoint.as_deref().map(codepoint).transpose()?;
    if raw.name == ".notdef" && codepoint.is_some() {
        return Err(invalid_manifest(".notdef must not have a codepoint."));
    }
    let advance = raw
        .advance
        .map(|value| ranged("advance", value, 0..=32767).map(|value| value as u16))
        .transpose()?;
    Ok(Glyph {
        name: raw.name,
        svg: PathBuf::from(raw.svg),
        codepoint,
        advance,
        monochrome: raw.monochrome,
    })
}

pub(crate) fn codepoint(text: &str) -> Result<u32> {
    text.strip_prefix("U+")
        .filter(|hex| (4..=6).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .filter(|value| char::from_u32(*value).is_some())
        .ok_or_else(|| {
            invalid_manifest(format!(
                "Use a codepoint of U+ and 4 to 6 hexadecimal digits up to U+10FFFF, outside the surrogates, not {text:?}."
            ))
        })
}

fn ligature(raw: RawLigature) -> Result<Ligature> {
    if raw.components.len() < 2 {
        return Err(invalid_manifest(
            "A ligature needs at least two components.",
        ));
    }
    let feature = match raw.feature.as_deref() {
        None | Some("liga") => Feature::Liga,
        Some("rlig") => Feature::Rlig,
        Some("dlig") => Feature::Dlig,
        Some(other) => {
            return Err(invalid_manifest(format!(
                "Use liga, rlig or dlig as the ligature feature, not {other:?}."
            )));
        }
    };
    let boundary = match raw.boundary.as_deref() {
        None | Some("none") => Boundary::None,
        Some("word") => Boundary::Word,
        Some(other) => {
            return Err(invalid_manifest(format!(
                "Use none or word as the ligature boundary, not {other:?}."
            )));
        }
    };
    Ok(Ligature {
        components: raw.components,
        glyph: raw.glyph,
        feature,
        boundary,
    })
}

/// Checks a `[[kerning]]` (ADR 0050, マニフェストのキー). The glyph names
/// are checked against the manifest by the caller.
fn kerning(raw: RawKerning) -> Result<Kerning> {
    if raw.left == ".notdef" || raw.right == ".notdef" {
        return Err(invalid_manifest(".notdef cannot be in a kerning pair."));
    }
    if raw.value.is_zero() {
        return Err(invalid_manifest(
            "Use a kerning value other than 0; a pair of 0 changes nothing.",
        ));
    }
    Ok(Kerning {
        left: raw.left,
        right: raw.right,
        value: raw.value,
    })
}
