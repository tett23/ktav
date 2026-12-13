//! Read-only views of exact source editions for batch editing.

use super::{UNICODE_SUBTABLES, glyf, long_metrics, table, tables, unsupported_source};
use crate::compose_cff::{self, Segment};
use crate::compose_layout::batch as position;
use crate::compose_ttf::Transform;
use crate::font_data::{Face, GlyphId};
use crate::glyphs::batch::{Command, Outline};
use crate::probe::Axis;
use crate::{Result, sha256};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FontView {
    pub sha256: String,
    pub face: u32,
    pub units_per_em: u16,
    pub names: Vec<NameView>,
    pub characters: BTreeMap<u32, u16>,
    pub glyphs: Vec<GlyphView>,
    pub axes: Vec<Axis>,
    pub pairs: Vec<position::PairView>,
    pub conditional_pairs: Vec<position::PairCondition>,
    /// A layout the current reader could not interpret.
    pub positioning_unavailable: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NameView {
    pub id: u16,
    pub platform: u16,
    pub encoding: u16,
    pub language: u16,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GlyphView {
    pub id: u16,
    pub name: Option<String>,
    pub advance: u16,
    pub left_side_bearing: i16,
    pub vertical: Option<(u16, i16)>,
    pub outline: OutlineView,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum OutlineView {
    Empty,
    Quadratic { contours: Vec<Vec<QuadraticPoint>> },
    Composite { components: Vec<Component> },
    Cubic { contours: Outline },
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct QuadraticPoint {
    pub x: f64,
    pub y: f64,
    pub on_curve: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Component {
    pub glyph: u16,
    pub flags: u16,
    pub args: (i32, i32),
    pub matrix: [f64; 4],
}

fn quadratic(raw: &[u8]) -> Result<OutlineView> {
    Ok(match glyf::parse(raw)? {
        glyf::Parsed::Empty => OutlineView::Empty,
        glyf::Parsed::Simple { contours, .. } => OutlineView::Quadratic {
            contours: contours
                .into_iter()
                .map(|points| {
                    points
                        .into_iter()
                        .map(|(x, y, on_curve)| QuadraticPoint { x, y, on_curve })
                        .collect()
                })
                .collect(),
        },
        glyf::Parsed::Composite(components) => OutlineView::Composite {
            components: components
                .into_iter()
                .map(|component| Component {
                    glyph: component.glyph,
                    flags: component.flags,
                    args: component.args,
                    matrix: component.matrix,
                })
                .collect(),
        },
    })
}

fn cubic(face: &Face<'_>, id: u16) -> Result<OutlineView> {
    let transform = Transform {
        x_scale: 1.0,
        y_scale: 1.0,
        x_offset: 0.0,
        y_offset: 0.0,
    };
    let path = compose_cff::cff_path(face, GlyphId::new(u32::from(id)), transform)?;
    let mut contours: Outline = Vec::new();
    for segment in path {
        match segment {
            Segment::Move(to) => {
                if let Some(previous) = contours.last_mut() {
                    previous.push(Command::Close);
                }
                contours.push(vec![Command::Move { to }]);
            }
            Segment::Line(to) => contours
                .last_mut()
                .ok_or_else(|| unsupported_source("A CFF path has no initial move."))?
                .push(Command::Line { to }),
            Segment::Cubic([first, second, to]) => contours
                .last_mut()
                .ok_or_else(|| unsupported_source("A CFF path has no initial move."))?
                .push(Command::Cubic { first, second, to }),
        }
    }
    if let Some(previous) = contours.last_mut() {
        previous.push(Command::Close);
    }
    Ok(OutlineView::Cubic { contours })
}

/// Reads one face from immutable original bytes, without normalization or hinting.
pub fn inspect(bytes: &[u8], face_index: u32) -> Result<FontView> {
    let read = |error: crate::font_data::FontError| unsupported_source(error.to_string());
    let face = Face::from_index(bytes, face_index).map_err(read)?;
    let count = u16::try_from(face.num_glyphs().map_err(read)?)
        .map_err(|_| unsupported_source("Too many glyphs."))?;
    let names = face.name().map_err(read)?;
    let names = names
        .records()
        .map(|record| {
            Ok(NameView {
                id: record.name_id,
                platform: record.platform_id,
                encoding: record.encoding_id,
                language: record.language_id,
                text: names.string(&record).map_err(read)?,
            })
        })
        .collect::<Result<_>>()?;
    let cmap = face.cmap().map_err(read)?;
    let characters = UNICODE_SUBTABLES
        .iter()
        .find_map(|key| {
            cmap.records()
                .filter(|record| (record.platform_id, record.encoding_id) == *key)
                .find_map(|record| record.subtable().ok())
        })
        .map(|subtable| {
            subtable
                .pairs(0x10_FFFF, u32::from(count))
                .filter(|(codepoint, glyph)| {
                    char::from_u32(*codepoint).is_some()
                        && glyph.to_u32() != 0
                        && glyph.to_u32() < u32::from(count)
                })
                .map(|(codepoint, glyph)| (codepoint, glyph.to_u32() as u16))
                .collect()
        })
        .unwrap_or_default();
    let horizontal = long_metrics(table(&face, b"hhea")?, table(&face, b"hmtx")?, count)?;
    let vertical = face
        .table_data(b"vhea")
        .zip(face.table_data(b"vmtx"))
        .map(|(header, metrics)| long_metrics(header, metrics, count))
        .transpose()?;
    let post = face
        .table_data(b"post")
        .map(|data| tables::Post::read(data, count))
        .transpose()?;
    let glyf = face
        .table_data(b"glyf")
        .zip(face.table_data(b"loca"))
        .map(|(glyphs, offsets)| glyf::read(table(&face, b"head")?, offsets, glyphs, count))
        .transpose()?;
    let glyphs = (0..count)
        .map(|id| {
            let index = usize::from(id);
            let (advance, left_side_bearing) = horizontal[index];
            let outline = match &glyf {
                Some(glyf) => quadratic(glyf[index])?,
                None if face.has(b"CFF ") || face.has(b"CFF2") => cubic(&face, id)?,
                None => OutlineView::Unavailable,
            };
            Ok(GlyphView {
                id,
                name: post
                    .as_ref()
                    .and_then(|post| post.name(id))
                    .map(str::to_owned),
                advance,
                left_side_bearing,
                vertical: vertical.as_ref().map(|metrics| metrics[index]),
                outline,
            })
        })
        .collect::<Result<_>>()?;
    let axes = face
        .fvar()
        .ok()
        .map(|variation| {
            variation
                .axes()
                .map(|axis| {
                    let fixed = |bits| f64::from(bits) / 65536.0;
                    Axis {
                        tag: axis.tag.to_string(),
                        min: fixed(axis.min.0),
                        default: fixed(axis.default.0),
                        max: fixed(axis.max.0),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let (pairs, conditional_pairs, positioning_unavailable) = match position::pairs(&face) {
        Ok((pairs, conditional)) => (pairs, conditional, None),
        Err(error) => (Vec::new(), Vec::new(), Some(error.message)),
    };
    Ok(FontView {
        sha256: sha256(bytes),
        face: face_index,
        units_per_em: face.head().map_err(read)?.units_per_em(),
        names,
        characters,
        glyphs,
        axes,
        pairs,
        conditional_pairs,
        positioning_unavailable,
    })
}
