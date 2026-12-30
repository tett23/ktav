//! Inspect, validate, shape and render one font file (ADR 0033).

use crate::compose::{CompositeKind, VirtualCompositeConfig};
use crate::font_data::{Cmap, Face, Names, Subtable};
use crate::{Error, Result, sfnt};
use serde::{Deserialize, Serialize};
use sofel_color::{PaintOptions, Palette, Scratch as ColorScratch, scaled_glyph_extents};
use sofel_font::inspect::{self as sofel_inspect, FaceError, FontInspection};
use sofel_font::read::{self as sofel_read, GlyphId};
use sofel_font::var::{Location, Variation};
use sofel_font::{Font, HbScale};
use sofel_glyph_render::{
    FaceImage, RenderedImage, render_glyph_color, render_text_color, render_text_gray_sfnt,
};
use sofel_outline::{Outlines, Scratch};
use sofel_raster::{Rasterizer, RgbaImage};
use sofel_shape::{
    Direction, Feature, Language, Scale, Script, SegmentProperties, ShapePlan, UnicodeBuffer,
    shape_with_extents,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod core_text;

/// The bytes of one font file and the optional face to examine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    /// The font ID or the path given by the caller.
    pub source: String,
    pub bytes: Vec<u8>,
    pub face: Option<u32>,
}

impl Target {
    /// Reads a font file without registering it in the library.
    pub fn from_file(path: &Path, face: Option<u32>) -> Result<Target> {
        let bytes = fs::read(path).map_err(|error| {
            let mut error = Error::new(
                "font_file_unreadable",
                format!("Could not read {}: {error}", path.display()),
            );
            error.path = Some(path.to_path_buf());
            error
        })?;
        Ok(Target {
            source: path.display().to_string(),
            bytes,
            face,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Inspection {
    pub source: String,
    pub faces: Vec<FaceInspection>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FaceInspection {
    pub face: u32,
    pub family: Option<String>,
    pub style: Option<String>,
    pub version: Option<String>,
    pub postscript_name: Option<String>,
    pub units_per_em: Option<u16>,
    pub glyph_count: Option<u16>,
    pub ascender: Option<i16>,
    pub descender: Option<i16>,
    pub line_gap: Option<i16>,
    pub fs_type: Option<u16>,
    pub character_count: Option<usize>,
    pub outlines: Vec<String>,
    pub color: Vec<String>,
    pub emoji: Option<EmojiInspection>,
    pub axes: Vec<Axis>,
    pub tables: Vec<TableEntry>,
    pub gsub: Option<Layout>,
    pub gpos: Option<Layout>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct EmojiInspection {
    pub unicode_version: &'static str,
    pub class_size: usize,
    pub mapped: usize,
    pub outline: Option<usize>,
    pub color: Option<usize>,
    pub composable: EmojiComposability,
    pub local_preview_backend: Option<LocalPreviewBackend>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocalPreviewBackend {
    CoreText,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct EmojiComposability {
    pub accepted: bool,
    pub reason: Option<&'static str>,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Axis {
    pub tag: String,
    pub min: f64,
    pub default: f64,
    pub max: f64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TableEntry {
    pub tag: String,
    pub length: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Layout {
    pub status: TableStatus,
    pub complete: bool,
    pub scripts: Vec<ScriptLayout>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableStatus {
    Missing,
    Unreadable,
    Present,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ScriptLayout {
    pub script: String,
    pub languages: Vec<LanguageLayout>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LanguageLayout {
    /// `None` for the script's default language system.
    pub language: Option<String>,
    pub required: Option<FeatureRef>,
    pub features: Vec<FeatureRef>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FeatureRef {
    pub index: u16,
    pub tag: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Validation {
    pub source: String,
    pub valid: bool,
    pub errors: usize,
    pub warnings: usize,
    pub findings: Vec<Finding>,
    pub layout: Vec<LayoutDamage>,
    pub layout_total: Option<LayoutTotal>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Finding {
    /// The face in a collection; `None` for a single face or the whole file.
    pub font: Option<u32>,
    pub table: String,
    pub offset: u32,
    pub severity: Severity,
    pub kind: String,
    pub message: String,
    pub details: BTreeMap<String, DetailValue>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum DetailValue {
    Uint(u32),
    Int(i32),
    Tag(String),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LayoutDamage {
    pub font: Option<u32>,
    pub damage_count: usize,
    pub complete: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LayoutTotal {
    pub face_count: usize,
    pub damage_count: usize,
    pub complete: bool,
}

/// Text and shaping options as the caller wrote them; [`shape`] checks them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShapeRequest {
    pub text: String,
    pub features: Option<String>,
    pub direction: Option<String>,
    pub script: Option<String>,
    pub language: Option<String>,
}

impl ShapeRequest {
    /// Checks the text and the options without reading a font.
    pub fn check(&self) -> Result<()> {
        self.parse().map(|_| ())
    }

    fn parse(&self) -> Result<ShapeOptions> {
        if self.text.contains(['\0', '\n', '\r']) {
            return Err(Error::new(
                "invalid_text",
                "The text must not contain U+0000, U+000A or U+000D.",
            ));
        }
        let features = self
            .features
            .as_deref()
            .map(|list| {
                feature_items(list)
                    .map(|item| {
                        Feature::parse(item.as_bytes())
                            .ok_or_else(|| invalid_option(format!("Unknown feature {item:?}.")))
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?
            .unwrap_or_default();
        let direction = self
            .direction
            .as_deref()
            .map(|value| match value {
                "ltr" | "rtl" | "ttb" | "btt" => Ok(Direction::from_bytes(value.as_bytes())),
                _ => Err(invalid_option(format!(
                    "Expected ltr, rtl, ttb or btt, got {value:?}."
                ))),
            })
            .transpose()?
            .flatten();
        let script = self
            .script
            .as_deref()
            .map(|value| {
                Some(value)
                    .filter(|value| {
                        value.len() == 4 && value.bytes().all(|b| b.is_ascii_alphabetic())
                    })
                    .and_then(|value| Script::from_iso15924(value.as_bytes()))
                    .ok_or_else(|| {
                        invalid_option(format!(
                            "Expected a four-letter ISO 15924 script, got {value:?}."
                        ))
                    })
            })
            .transpose()?;
        let language = self
            .language
            .as_deref()
            .map(|value| {
                Language::new(value.as_bytes())
                    .ok_or_else(|| invalid_option(format!("Invalid language {value:?}.")))
            })
            .transpose()?;
        Ok(ShapeOptions {
            features,
            properties: SegmentProperties {
                direction,
                script,
                language,
            },
        })
    }
}

/// Splits a feature list as `sofel shape --features` does: drops one pair of
/// matching quotes around the list, splits on `,` and space, and drops empty
/// items (ADR 0037).
fn feature_items(list: &str) -> impl Iterator<Item = &str> {
    let unquoted = ['"', '\'']
        .into_iter()
        .find(|quote| list.starts_with(*quote) && list.ends_with(*quote))
        .map_or(list, |_| list.get(1..list.len() - 1).unwrap_or_default());
    unquoted.split([',', ' ']).filter(|item| !item.is_empty())
}

struct ShapeOptions {
    features: Vec<Feature>,
    properties: SegmentProperties,
}

/// Axis values for a variable font (ADR 0087). The default is the default
/// of every axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Variations(Vec<Variation>);

impl Variations {
    /// Reads a list such as `wght=700,wdth=75`, separated by commas or
    /// spaces, without reading a font.
    pub fn parse(list: &str) -> Result<Variations> {
        feature_items(list)
            .map(|item| {
                Variation::parse(item)
                    .filter(|variation| variation.value.is_finite())
                    .ok_or_else(|| {
                        invalid_option(format!(
                            "Expected an axis value such as wght=700, got {item:?}."
                        ))
                    })
            })
            .collect::<Result<_>>()
            .map(Variations)
    }

    /// The values of a list by axis, for readers that take each axis once
    /// (ADR 0091).
    pub fn axis_values(list: &str) -> Result<BTreeMap<String, f64>> {
        let Variations(variations) = Self::parse(list)?;
        let mut values = BTreeMap::new();
        for (variation, item) in variations.iter().zip(feature_items(list)) {
            // `Variation` holds a 32-bit value; the text has the exact one.
            let value = item
                .rsplit(['=', '\'', '"'])
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or(f64::from(variation.value));
            let tag = variation.tag.to_string();
            if values.insert(tag.clone(), value).is_some() {
                return Err(Error::new(
                    "invalid_axes",
                    format!("The axis {tag:?} has more than one value."),
                ));
            }
        }
        Ok(values)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The location of the values in a font. A value outside its axis is
    /// at the end of the axis.
    fn location<'data>(&self, font: &Font<'data>) -> Result<Location<'data>> {
        if let Some(missing) = self
            .0
            .iter()
            .find(|variation| font.find_var_axis(variation.tag).is_none())
        {
            return Err(invalid_option(format!(
                "The font has no axis {:?}.",
                missing.tag.to_string()
            )));
        }
        Ok(if self.is_empty() {
            Location::default_ref().clone()
        } else {
            Location::new(font, None, &self.0)
        })
    }
}

fn invalid_option(message: String) -> Error {
    Error::new("invalid_shape_option", message)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Shaping {
    pub source: String,
    pub face: u32,
    pub units_per_em: u16,
    pub glyphs: Vec<ShapedGlyph>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    pub cluster: u32,
    pub x_advance: i32,
    pub y_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub x: i64,
    pub y: i64,
    pub extents: Option<GlyphExtents>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct GlyphExtents {
    pub x_bearing: i32,
    pub y_bearing: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderRequest {
    pub ppem: NonZeroU16,
    pub subject: Subject,
    /// `Some(palette)` draws color glyphs and bitmap strikes.
    pub color: Option<u16>,
}

impl RenderRequest {
    /// Checks the text and the shaping options without reading a font.
    pub fn check(&self) -> Result<()> {
        self.parse().map(|_| ())
    }

    fn parse(&self) -> Result<Drawing<'_>> {
        match &self.subject {
            Subject::Text(request) if request.text.is_empty() => {
                Err(Error::new("invalid_text", "The text to render is empty."))
            }
            Subject::Text(request) => Ok(Drawing::Text(&request.text, request.parse()?)),
            Subject::Glyph(glyph) => Ok(Drawing::Glyph(*glyph)),
            Subject::Char(character) => Ok(Drawing::Char(*character)),
        }
    }
}

/// A checked [`Subject`].
enum Drawing<'a> {
    Text(&'a str, ShapeOptions),
    Glyph(u32),
    Char(char),
}

/// What [`render`] draws.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Subject {
    Text(ShapeRequest),
    Glyph(u32),
    Char(char),
}

/// A rendered image with at least one pixel that is not background.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Image {
    color: bool,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Image {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn left(&self) -> i32 {
        self.left
    }

    pub fn top(&self) -> i32 {
        self.top
    }

    pub fn is_color(&self) -> bool {
        self.color
    }

    /// Coverage (0 is background) for grayscale, straight RGBA for color.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Encodes the image as PNG: grayscale with ink black, or straight RGBA.
    pub fn png(&self) -> Vec<u8> {
        if self.color {
            sofel_png::encode_rgba(self.width, self.height, &self.pixels)
        } else {
            let gray = self
                .pixels
                .iter()
                .map(|coverage| 255 - coverage)
                .collect::<Vec<_>>();
            sofel_png::encode_gray(self.width, self.height, &gray)
        }
        .expect("render returns non-empty images whose pixels match their size")
    }

    fn gray(image: FaceImage) -> Result<Image> {
        Image::checked(
            false,
            image.left,
            image.top,
            image.width,
            image.rows,
            image.pixels,
        )
    }

    fn rgba(image: RgbaImage) -> Result<Image> {
        Image::checked(
            true,
            image.left,
            image.top,
            image.width,
            image.rows,
            image.pixels,
        )
    }

    fn checked(
        color: bool,
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    ) -> Result<Image> {
        let channels = if color { 4 } else { 1 };
        let expected = usize::try_from(u64::from(width) * u64::from(height) * channels).ok();
        if width == 0 || height == 0 || expected != Some(pixels.len()) {
            return Err(render_failed("The image is empty."));
        }
        let inked = if color {
            pixels.chunks(4).any(|pixel| pixel[3] != 0)
        } else {
            pixels.iter().any(|coverage| *coverage != 0)
        };
        if !inked {
            return Err(render_failed("The image has no ink."));
        }
        Ok(Image {
            color,
            left,
            top,
            width,
            height,
            pixels,
        })
    }
}

fn render_failed(message: impl std::fmt::Display) -> Error {
    Error::new("render_failed", format!("Could not render: {message}"))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CompositeInspection {
    pub kind: CompositeKind,
    pub source: PathBuf,
    pub font: Option<PathBuf>,
    pub virtual_config: Option<PathBuf>,
    pub composition: Option<PathBuf>,
}

#[derive(Deserialize)]
struct CompositionHeader {
    kind: Option<CompositeKind>,
    font_sha256: Option<String>,
}

fn inconsistent_composite(message: impl Into<String>) -> Error {
    Error::new("inconsistent_composite_artifact", message)
}

fn validate_virtual_config(path: &Path) -> Result<()> {
    let text = fs::read_to_string(path).map_err(|error| {
        inconsistent_composite(format!(
            "Could not read virtual composite config {}: {error}",
            path.display()
        ))
    })?;
    let config: VirtualCompositeConfig = toml::from_str(&text).map_err(|error| {
        inconsistent_composite(format!(
            "Invalid virtual composite config {}: {error}",
            path.display()
        ))
    })?;
    if config.kind != CompositeKind::Virtual {
        return Err(inconsistent_composite(format!(
            "{} must declare kind = \"virtual\".",
            path.display()
        )));
    }
    Ok(())
}

fn inspect_composite_dir(dir: &Path, source: PathBuf) -> Result<CompositeInspection> {
    let font_ttf = dir.join("font.ttf");
    let font_otf = dir.join("font.otf");
    let has_ttf = font_ttf.is_file();
    let has_otf = font_otf.is_file();
    if has_ttf && has_otf {
        return Err(inconsistent_composite(format!(
            "Directory {} contains both font.ttf and font.otf.",
            dir.display()
        )));
    }
    let physical_font = if has_ttf {
        Some(font_ttf)
    } else if has_otf {
        Some(font_otf)
    } else {
        None
    };
    let virtual_path = dir.join("virtual-composite.toml");
    let has_virtual = virtual_path.is_file();
    let composition_path = dir.join("composition.json");
    let has_composition = composition_path.is_file();

    if has_composition {
        let bytes = fs::read(&composition_path).map_err(|error| {
            inconsistent_composite(format!(
                "Could not read {}: {error}",
                composition_path.display()
            ))
        })?;
        let header: CompositionHeader = serde_json::from_slice(&bytes).map_err(|error| {
            inconsistent_composite(format!(
                "Invalid composition metadata {}: {error}",
                composition_path.display()
            ))
        })?;
        return match header.kind {
            Some(CompositeKind::Materialized) => {
                if physical_font.is_none() || has_virtual {
                    return Err(inconsistent_composite(format!(
                        "{} declares materialized composite, but physical font or virtual-composite.toml is inconsistent.",
                        composition_path.display()
                    )));
                }
                Ok(CompositeInspection {
                    kind: CompositeKind::Materialized,
                    source,
                    font: physical_font,
                    virtual_config: None,
                    composition: Some(composition_path),
                })
            }
            Some(CompositeKind::Virtual) => {
                if !has_virtual || physical_font.is_some() {
                    return Err(inconsistent_composite(format!(
                        "{} declares virtual composite, but physical font or virtual-composite.toml is inconsistent.",
                        composition_path.display()
                    )));
                }
                validate_virtual_config(&virtual_path)?;
                Ok(CompositeInspection {
                    kind: CompositeKind::Virtual,
                    source,
                    font: None,
                    virtual_config: Some(virtual_path),
                    composition: Some(composition_path),
                })
            }
            None => {
                if physical_font.is_some() && header.font_sha256.is_some() && !has_virtual {
                    Ok(CompositeInspection {
                        kind: CompositeKind::Materialized,
                        source,
                        font: physical_font,
                        virtual_config: None,
                        composition: Some(composition_path),
                    })
                } else {
                    Err(inconsistent_composite(format!(
                        "{} lacks kind and does not match a legacy materialized composite.",
                        composition_path.display()
                    )))
                }
            }
        };
    }

    if has_virtual && physical_font.is_none() {
        validate_virtual_config(&virtual_path)?;
        Ok(CompositeInspection {
            kind: CompositeKind::Virtual,
            source,
            font: None,
            virtual_config: Some(virtual_path),
            composition: None,
        })
    } else {
        Err(inconsistent_composite(format!(
            "Directory {} does not contain a consistent composite artifact.",
            dir.display()
        )))
    }
}

/// Inspects a composite output directory, metadata file, virtual config, or single font file.
pub fn inspect_composite(path: &Path) -> Result<CompositeInspection> {
    if !path.exists() {
        let mut error = Error::new(
            "font_file_unreadable",
            format!("Could not read {}: path does not exist", path.display()),
        );
        error.path = Some(path.to_path_buf());
        return Err(error);
    }
    if path.is_dir() {
        return inspect_composite_dir(path, path.to_path_buf());
    }
    match path.file_name().and_then(|name| name.to_str()) {
        Some("composition.json") => {
            let dir = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            inspect_composite_dir(dir, path.to_path_buf())
        }
        Some("virtual-composite.toml") => {
            validate_virtual_config(path)?;
            let dir = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            if dir.join("font.ttf").is_file() || dir.join("font.otf").is_file() {
                return Err(inconsistent_composite(format!(
                    "Virtual composite config {} coexists with a physical font file.",
                    path.display()
                )));
            }
            let composition_path = dir.join("composition.json");
            let composition = if composition_path.is_file() {
                let bytes = fs::read(&composition_path).map_err(|error| {
                    inconsistent_composite(format!(
                        "Could not read {}: {error}",
                        composition_path.display()
                    ))
                })?;
                let header: CompositionHeader =
                    serde_json::from_slice(&bytes).map_err(|error| {
                        inconsistent_composite(format!(
                            "Invalid composition metadata {}: {error}",
                            composition_path.display()
                        ))
                    })?;
                if header.kind != Some(CompositeKind::Virtual) {
                    return Err(inconsistent_composite(format!(
                        "{} does not declare kind = \"virtual\".",
                        composition_path.display()
                    )));
                }
                Some(composition_path)
            } else {
                None
            };
            Ok(CompositeInspection {
                kind: CompositeKind::Virtual,
                source: path.to_path_buf(),
                font: None,
                virtual_config: Some(path.to_path_buf()),
                composition,
            })
        }
        _ => {
            let target = Target::from_file(path, None)?;
            let _ = sofel_file(&target)?;
            Ok(CompositeInspection {
                kind: CompositeKind::Materialized,
                source: path.to_path_buf(),
                font: Some(path.to_path_buf()),
                virtual_config: None,
                composition: None,
            })
        }
    }
}

pub fn inspect(target: &Target) -> Result<Inspection> {
    inspect_at(target, Some(Path::new(&target.source)))
}

/// Inspects a target with its local file path, if one exists.
pub fn inspect_at(target: &Target, path: Option<&Path>) -> Result<Inspection> {
    let inspection = sofel_file(target)?;
    let faces = match target.face {
        Some(face) => vec![checked_face(&inspection, face)?],
        None => (0..inspection.face_count()).collect(),
    };
    Ok(Inspection {
        source: target.source.clone(),
        faces: faces
            .into_iter()
            .map(|face| {
                let mut info = inspect_face(&target.bytes, &inspection, face);
                if let Some(backend) = local_preview_backend(path, &info)
                    && let Some(emoji) = &mut info.emoji
                {
                    emoji.local_preview_backend = Some(backend);
                }
                info
            })
            .collect(),
    })
}

fn local_preview_backend(
    path: Option<&Path>,
    face: &FaceInspection,
) -> Option<LocalPreviewBackend> {
    #[cfg(target_os = "macos")]
    if face.emoji.is_some()
        && face.face == 0
        && face.postscript_name.as_deref() == Some(core_text::POSTSCRIPT_NAME)
        && path.is_some_and(core_text::available)
    {
        return Some(LocalPreviewBackend::CoreText);
    }
    let _ = (path, face);
    None
}

fn sofel_file(target: &Target) -> Result<FontInspection<'_>> {
    // sofel's inspection also opens dfont (sofel root ADR 0194); `inspect`,
    // `shape` and `render` keep taking only an sfnt or a collection
    // (ADR 0033, ADR 0040).
    let sfnt = target
        .bytes
        .get(..4)
        .is_some_and(|tag| matches!(tag, [0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf"));
    if !sfnt {
        return Err(Error::new(
            "invalid_font",
            format!("{} is not a readable sfnt or collection.", target.source),
        ));
    }
    FontInspection::new(&target.bytes).map_err(|error| {
        Error::new(
            "invalid_font",
            format!(
                "{} is not a readable sfnt or collection: {error}",
                target.source
            ),
        )
    })
}

fn checked_face(inspection: &FontInspection<'_>, face: u32) -> Result<u32> {
    if face < inspection.face_count() {
        Ok(face)
    } else {
        Err(Error::new(
            "invalid_font",
            format!(
                "Face {face} does not exist; the file has {} faces.",
                inspection.face_count()
            ),
        ))
    }
}

fn emoji_result(composition_check: Option<EmojiInspection>) -> Option<EmojiInspection> {
    composition_check
}

#[cfg(test)]
#[test]
fn adr0043_i9_emoji_result_is_absent_without_composition_support() {
    assert!(emoji_result(None).is_none());
}

fn inspect_face(bytes: &[u8], inspection: &FontInspection<'_>, face: u32) -> FaceInspection {
    let layout = match inspection.inspect_face(face) {
        Ok(info) => Some((layout(&info.gsub), layout(&info.gpos))),
        Err(FaceError::Unreadable(_) | FaceError::IndexOutOfRange) => None,
    };
    let (gsub, gpos) = layout.unzip();
    let font = Face::from_index(bytes, face).ok();
    let names = font.as_ref().and_then(|font| font.name().ok());
    let name = |pick: fn(&Names<'_>) -> Option<String>| names.as_ref().and_then(pick);
    let hhea = font.as_ref().and_then(|font| font.hhea().ok());
    let tables = font
        .as_ref()
        .map(|font| {
            font.records()
                .map(|record| TableEntry {
                    tag: record.tag.to_string(),
                    length: record.length,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let present = |candidates: &[&str]| {
        candidates
            .iter()
            .filter(|tag| tables.iter().any(|table| table.tag == **tag))
            .map(|tag| (*tag).to_owned())
            .collect::<Vec<_>>()
    };
    let emoji = crate::compose_ttf::inspect_emoji(bytes, face);
    FaceInspection {
        face,
        family: name(sfnt::family_name),
        style: name(sfnt::style_name),
        version: name(|names| sfnt::name(names, sfnt::VERSION_STRING)),
        postscript_name: name(|names| sfnt::name(names, sfnt::POSTSCRIPT_NAME)),
        units_per_em: font
            .as_ref()
            .and_then(|font| font.head().ok())
            .map(|head| head.units_per_em()),
        glyph_count: font
            .as_ref()
            .and_then(|font| font.num_glyphs().ok())
            .map(|count| count as u16),
        ascender: hhea.as_ref().map(|hhea| hhea.ascender()),
        descender: hhea.as_ref().map(|hhea| hhea.descender()),
        line_gap: hhea.as_ref().map(|hhea| hhea.line_gap()),
        fs_type: font
            .as_ref()
            .and_then(|font| font.os2().ok())
            .map(|os2| os2.fs_type()),
        character_count: font
            .as_ref()
            .and_then(|font| font.cmap().ok())
            .map(|cmap| character_count(&cmap)),
        outlines: present(&["glyf", "CFF ", "CFF2"]),
        color: present(&["COLR", "CBDT", "sbix", "SVG "]),
        emoji: emoji_result(emoji),
        axes: font
            .as_ref()
            .and_then(|font| font.fvar().ok())
            .map(|fvar| {
                fvar.axes()
                    .map(|axis| Axis {
                        tag: axis.tag.to_string(),
                        min: fixed(axis.min.0),
                        default: fixed(axis.default.0),
                        max: fixed(axis.max.0),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        tables,
        gsub,
        gpos,
    }
}

/// Unicode subtables in the order HarfBuzz prefers them, without symbol maps.
const UNICODE_ENCODINGS: [(u16, u16); 7] =
    [(3, 10), (0, 6), (0, 4), (3, 1), (0, 3), (0, 1), (0, 0)];

fn character_count(cmap: &Cmap<'_>) -> usize {
    UNICODE_ENCODINGS
        .iter()
        .find_map(|&(platform, encoding)| {
            cmap.records()
                .filter(|record| record.platform_id == platform && record.encoding_id == encoding)
                .find_map(|record| record.subtable().ok())
        })
        .map(|subtable| mapped_characters(&subtable))
        .unwrap_or(0)
}

fn mapped_characters(subtable: &Subtable<'_>) -> usize {
    subtable
        .pairs(u32::MAX, u32::MAX)
        .map(|(codepoint, _)| codepoint)
        .collect::<BTreeSet<_>>()
        .len()
}

/// A 16.16 fixed-point number.
fn fixed(bits: i32) -> f64 {
    f64::from(bits) / 65536.0
}

fn layout(info: &sofel_inspect::LayoutInfo) -> Layout {
    Layout {
        status: match info.table_status {
            sofel_inspect::TableStatus::Missing => TableStatus::Missing,
            sofel_inspect::TableStatus::Unreadable => TableStatus::Unreadable,
            sofel_inspect::TableStatus::Present => TableStatus::Present,
        },
        complete: info.enumeration_complete,
        scripts: info
            .scripts
            .iter()
            .map(|script| ScriptLayout {
                script: script.tag.to_string(),
                languages: script
                    .languages
                    .iter()
                    .map(|language| LanguageLayout {
                        language: match language.language {
                            sofel_inspect::Language::Default => None,
                            sofel_inspect::Language::Tagged(tag) => Some(tag.to_string()),
                        },
                        required: language.required.map(feature_ref),
                        features: language.optional.iter().copied().map(feature_ref).collect(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn feature_ref(feature: sofel_inspect::FeatureRef) -> FeatureRef {
    FeatureRef {
        index: feature.index,
        tag: feature.tag.map(|tag| tag.to_string()),
    }
}

pub fn validate(target: &Target) -> Validation {
    let result = sofel_validate::validate(&target.bytes);
    let findings = result
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let inner = &diagnostic.diagnostic;
            let mut details = BTreeMap::new();
            inner.kind.details(&mut |key, value| {
                details.insert(
                    key.to_owned(),
                    match value {
                        sofel_read::DetailValue::Uint(value) => DetailValue::Uint(value),
                        sofel_read::DetailValue::Int(value) => DetailValue::Int(value),
                        sofel_read::DetailValue::Tag(tag) => DetailValue::Tag(tag.to_string()),
                    },
                );
            });
            Finding {
                font: diagnostic.font,
                table: inner.table.to_string(),
                offset: inner.offset,
                severity: match inner.severity {
                    sofel_read::Severity::Error => Severity::Error,
                    sofel_read::Severity::Warning => Severity::Warning,
                },
                kind: inner.kind.id().to_owned(),
                message: inner.kind.to_string(),
                details,
            }
        })
        .collect::<Vec<_>>();
    let count = |severity| {
        findings
            .iter()
            .filter(|finding| finding.severity == severity)
            .count()
    };
    let errors = count(Severity::Error);
    Validation {
        source: target.source.clone(),
        valid: errors == 0,
        errors,
        warnings: count(Severity::Warning),
        layout: result
            .layout_damage
            .iter()
            .map(|damage| LayoutDamage {
                font: damage.font,
                damage_count: damage.summary.damage_count(),
                complete: damage.summary.complete(),
            })
            .collect(),
        layout_total: result.total_layout_damage.map(|total| LayoutTotal {
            face_count: total.face_count,
            damage_count: total.damage_count,
            complete: total.complete,
        }),
        findings,
    }
}

/// Opens the face that `shape` and `render` use (checks 4 to 6 of ADR 0033).
fn open_font(target: &Target) -> Result<(u32, Font<'_>)> {
    let face = checked_face(&sofel_file(target)?, target.face.unwrap_or(0))?;
    let font = Font::new(&target.bytes, face).map_err(|error| {
        Error::new(
            "invalid_font",
            format!("Could not open face {face} of {}: {error}", target.source),
        )
    })?;
    Ok((face, font))
}

pub fn shape(target: &Target, request: &ShapeRequest) -> Result<Shaping> {
    shape_at(target, request, &Variations::default())
}

/// Shapes with a variable font at the axis values (ADR 0087).
pub fn shape_at(
    target: &Target,
    request: &ShapeRequest,
    variations: &Variations,
) -> Result<Shaping> {
    let options = request.parse()?;
    let (face, font) = open_font(target)?;
    let location = variations.location(&font)?;
    let instance = font.instance(&location);
    let outlines = Outlines::new(instance);
    let units_per_em = font.units_per_em();
    let upem = i32::from(units_per_em);
    let scale = Scale::new(HbScale::for_font(&font, upem, upem), 0, 0);
    let mut buffer = UnicodeBuffer::new();
    let text = request.text.chars().map(u32::from).collect::<Vec<_>>();
    buffer.push_utf32(&text, 0, None);
    let properties = options.properties.guess(&buffer, None);
    let plan = ShapePlan::new(instance, properties, &options.features);
    let unscaled = HbScale::unscaled(&font);
    let color_scratch = RefCell::new(ColorScratch::default());
    let shaped = shape_with_extents(instance, &scale, &plan, buffer, &|glyph| {
        instance
            .glyf_extents(glyph)
            .or_else(|| {
                scaled_glyph_extents(
                    &outlines,
                    glyph.0,
                    &unscaled,
                    &mut color_scratch.borrow_mut(),
                )
            })
            .or_else(|| outlines.glyph_extents(glyph))
    });
    let glyphs = shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions())
        .scan((0i64, 0i64), |pen, (info, position)| {
            let glyph = ShapedGlyph {
                glyph_id: info.glyph,
                cluster: info.cluster,
                x_advance: position.x_advance,
                y_advance: position.y_advance,
                x_offset: position.x_offset,
                y_offset: position.y_offset,
                x: pen.0 + i64::from(position.x_offset),
                y: pen.1 + i64::from(position.y_offset),
                extents: outlines
                    .glyph_extents(GlyphId(info.glyph))
                    .map(|extents| GlyphExtents {
                        x_bearing: extents.x_bearing,
                        y_bearing: extents.y_bearing,
                        width: extents.width,
                        height: extents.height,
                    }),
            };
            *pen = (
                pen.0 + i64::from(position.x_advance),
                pen.1 + i64::from(position.y_advance),
            );
            Some(glyph)
        })
        .collect();
    Ok(Shaping {
        source: target.source.clone(),
        face,
        units_per_em,
        glyphs,
    })
}

/// Renders the installed Apple Color Emoji face with the macOS preview backend.
pub fn render_core_text(
    target: &Target,
    path: Option<&Path>,
    request: &RenderRequest,
) -> Result<Image> {
    let Subject::Text(shaping) = &request.subject else {
        return Err(render_failed("Core Text requires --text"));
    };
    if shaping.features.is_some()
        || shaping.direction.is_some()
        || shaping.script.is_some()
        || shaping.language.is_some()
    {
        return Err(render_failed("Core Text does not support shaping options"));
    }
    if request.color.is_some_and(|palette| palette != 0) {
        return Err(render_failed(
            "Core Text does not support palette selection",
        ));
    }
    request.check()?;
    #[cfg(target_os = "macos")]
    return core_text::render(target, path, &shaping.text, request.ppem.get());

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (target, path);
        Err(render_failed("Core Text is available only on macOS"))
    }
}

pub fn render(target: &Target, request: &RenderRequest) -> Result<Image> {
    render_at(target, request, &Variations::default())
}

/// Renders a variable font at the axis values (ADR 0087).
pub fn render_at(
    target: &Target,
    request: &RenderRequest,
    variations: &Variations,
) -> Result<Image> {
    let drawing = request.parse()?;
    let (_, font) = open_font(target)?;
    let location = variations.location(&font)?;
    let outlines = Outlines::new(font.instance(&location));
    let ppem = request.ppem.get();
    let paint = request.color.map(|palette| PaintOptions {
        palette: Palette::Font(palette),
        ppem,
        ..PaintOptions::default()
    });
    let glyph = match drawing {
        Drawing::Text(text, shaping) => {
            return match paint {
                None => render_text_gray_sfnt(
                    &outlines,
                    ppem,
                    text,
                    &shaping.features,
                    Some(shaping.properties),
                )
                .map_err(render_failed)
                .and_then(Image::gray),
                Some(paint) => render_text_color(
                    &outlines,
                    ppem,
                    &paint,
                    true,
                    text,
                    &shaping.features,
                    Some(shaping.properties),
                )
                .map_err(render_failed)
                .and_then(Image::rgba),
            };
        }
        Drawing::Glyph(glyph) if glyph < font.num_glyphs() => GlyphId(glyph),
        Drawing::Glyph(glyph) => {
            return Err(render_failed(format!(
                "glyph {glyph} does not exist; the font has {} glyphs",
                font.num_glyphs()
            )));
        }
        Drawing::Char(character) => font.nominal_glyph(u32::from(character)).ok_or_else(|| {
            render_failed(format!("U+{:04X} is not in the cmap", u32::from(character)))
        })?,
    };
    let mut scratch = Scratch::default();
    let mut raster = Rasterizer::new();
    match paint {
        None => sofel_glyph_render::render(&outlines, glyph, ppem, &mut scratch, &mut raster)
            .map_err(render_failed)
            .and_then(|bitmap| Image::gray(FaceImage::from(bitmap))),
        Some(paint) => {
            match render_glyph_color(
                &outlines,
                glyph,
                ppem,
                &paint,
                true,
                &mut scratch,
                &mut raster,
            )
            .map_err(render_failed)?
            {
                RenderedImage::Gray(image) => Image::gray(image),
                RenderedImage::Rgba(image) => Image::rgba(image),
            }
        }
    }
}
