//! Inspect, validate, shape and render one font file (ADR 0033).

use crate::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::num::NonZeroU16;
use std::path::Path;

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
        let _ = (path, face);
        Err(Error::new("not_implemented", "font probing"))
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
    pub axes: Vec<Axis>,
    pub tables: Vec<TableEntry>,
    pub gsub: Option<Layout>,
    pub gpos: Option<Layout>,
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
        Err(Error::new("not_implemented", "font probing"))
    }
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
        Err(Error::new("not_implemented", "font probing"))
    }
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

    pub fn png(&self) -> Vec<u8> {
        Vec::new()
    }
}

pub fn inspect(target: &Target) -> Result<Inspection> {
    let _ = target;
    Err(Error::new("not_implemented", "font probing"))
}

pub fn validate(target: &Target) -> Validation {
    Validation {
        source: target.source.clone(),
        valid: false,
        errors: 0,
        warnings: 0,
        findings: Vec::new(),
        layout: Vec::new(),
        layout_total: None,
    }
}

pub fn shape(target: &Target, request: &ShapeRequest) -> Result<Shaping> {
    let _ = (target, request);
    Err(Error::new("not_implemented", "font probing"))
}

pub fn render(target: &Target, request: &RenderRequest) -> Result<Image> {
    let _ = (target, request);
    Err(Error::new("not_implemented", "font probing"))
}
