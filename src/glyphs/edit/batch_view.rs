//! Read-only views of exact source editions for batch editing.

use super::{LongMetrics, UNICODE_SUBTABLES, glyf, table, tables, unsupported_source};
use crate::compose_cff::{CffReader, Segment, curve_box};
use crate::compose_layout::batch as position;
use crate::compose_ttf::Transform;
use crate::font_data::{Face, sofel, vertical_origin_y};
use crate::glyphs::BaselineAxis;
use crate::glyphs::batch::{Command, Outline};
use crate::probe::Axis;
use crate::var_instance::{self, GlyfInstance, resolve_axes};
use crate::{Error, Result, sha256};
use serde::Serialize;
use sofel::base::Base;
use sofel::cff::dict::BlendWeights;
use sofel::delta_set_index_map::DeltaSetIndexMap;
use sofel::hvar::{Hvar, Vvar};
use sofel::item_variation::ItemVariationStore;
use sofel_font::var::{HbF32, Instance, Location, StoreKind};
use sofel_font::{Direction, Font};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FontView {
    pub sha256: String,
    pub face: u32,
    pub units_per_em: u16,
    pub names: Vec<NameView>,
    pub characters: BTreeMap<u32, u16>,
    pub glyphs: Vec<GlyphView>,
    pub axes: Vec<Axis>,
    /// The value of every axis that the view is read at (ADR 0091).
    pub axis_values: BTreeMap<String, f64>,
    pub metrics: MetricsView,
    pub pairs: Vec<position::PairView>,
    pub conditional_pairs: Vec<position::PairCondition>,
    /// A layout the current reader could not interpret.
    pub positioning_unavailable: Option<String>,
}

/// Selected glyphs of a face, without the data of the whole font (ADR 0091).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GlyphsView {
    pub sha256: String,
    pub face: u32,
    pub units_per_em: u16,
    pub axis_values: BTreeMap<String, f64>,
    pub metrics: MetricsView,
    /// The selected glyphs and their components, by glyph ID.
    pub glyphs: Vec<GlyphView>,
}

/// Metrics that the tables of the font hold. `None` and an empty list mean
/// that the font does not have the value; nothing is estimated (ADR 0091).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MetricsView {
    pub x_height: Option<i32>,
    pub cap_height: Option<i32>,
    /// The typographic ascender, descender and line gap of `OS/2`.
    pub typo: Option<(i32, i32, i32)>,
    /// The Windows ascent and descent of `OS/2`.
    pub win: Option<(i32, i32)>,
    /// The ascender, descender and line gap.
    pub hhea: (i32, i32, i32),
    /// The ascender, descender and line gap.
    pub vhea: Option<(i32, i32, i32)>,
    pub baselines: Vec<BaselineView>,
    /// Whether `OS/2` declares a Chinese, Japanese or Korean code page.
    pub cjk: bool,
}

/// One baseline of `BASE`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BaselineView {
    pub axis: BaselineAxis,
    pub script: String,
    pub tag: String,
    pub value: i32,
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
    /// The y coordinate of the vertical origin in `VORG`.
    pub vertical_origin: Option<i32>,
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

fn cubic(path: Vec<Segment>) -> Result<OutlineView> {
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

const FONT_UNITS: Transform = Transform {
    x_scale: 1.0,
    y_scale: 1.0,
    x_offset: 0.0,
    y_offset: 0.0,
};

fn read_error(error: crate::font_data::FontError) -> Error {
    unsupported_source(error.to_string())
}

/// The nearest integer, with a half rounded up as HarfBuzz rounds deltas.
fn rounded(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

fn rounded_i16(value: f64) -> i16 {
    rounded(value).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

fn rounded_u16(value: f64) -> u16 {
    rounded(value).clamp(0, i32::from(u16::MAX)) as u16
}

/// The glyph IDs of a list such as `34,3977` (ADR 0091).
pub fn parse_glyphs(list: &str) -> Result<Vec<u16>> {
    list.split(',')
        .map(|item| {
            item.parse()
                .ok()
                .filter(|_| item.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or_else(|| {
                    invalid_glyphs(format!("Expected a glyph ID such as 34, got {item:?}."))
                })
        })
        .collect()
}

fn invalid_glyphs(message: impl Into<String>) -> Error {
    Error::new("invalid_glyphs", message)
}

/// Reads one face from immutable original bytes, without normalization or hinting.
pub fn inspect(bytes: &[u8], face_index: u32) -> Result<FontView> {
    inspect_at(bytes, face_index, &BTreeMap::new())
}

/// Reads one face with its outlines and metrics at `axes`. An axis that
/// `axes` leaves out has its default value (ADR 0091).
pub fn inspect_at(bytes: &[u8], face_index: u32, axes: &BTreeMap<String, f64>) -> Result<FontView> {
    let face = Face::from_index(bytes, face_index).map_err(read_error)?;
    let count = glyph_count(&face)?;
    let names = face.name().map_err(read_error)?;
    let names = names
        .records()
        .map(|record| {
            Ok(NameView {
                id: record.name_id,
                platform: record.platform_id,
                encoding: record.encoding_id,
                language: record.language_id,
                text: names.string(&record).map_err(read_error)?,
            })
        })
        .collect::<Result<_>>()?;
    let cmap = face.cmap().map_err(read_error)?;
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
    let view = read(bytes, face_index, &face, None, axes)?;
    let (pairs, conditional_pairs, positioning_unavailable) = match position::pairs(&face) {
        Ok((pairs, conditional)) => (pairs, conditional, None),
        Err(error) => (Vec::new(), Vec::new(), Some(error.message)),
    };
    Ok(FontView {
        sha256: view.sha256,
        face: view.face,
        units_per_em: view.units_per_em,
        names,
        characters,
        glyphs: view.glyphs,
        axes: axis_views(&face),
        axis_values: view.axis_values,
        metrics: view.metrics,
        pairs,
        conditional_pairs,
        positioning_unavailable,
    })
}

/// Reads only `glyphs` and the glyphs that they use as components, at `axes`
/// (ADR 0091).
pub fn inspect_glyphs(
    bytes: &[u8],
    face_index: u32,
    glyphs: &[u16],
    axes: &BTreeMap<String, f64>,
) -> Result<GlyphsView> {
    let face = Face::from_index(bytes, face_index).map_err(read_error)?;
    read(bytes, face_index, &face, Some(glyphs), axes)
}

fn glyph_count(face: &Face<'_>) -> Result<u16> {
    u16::try_from(face.num_glyphs().map_err(read_error)?)
        .map_err(|_| unsupported_source("Too many glyphs."))
}

fn axis_views(face: &Face<'_>) -> Vec<Axis> {
    face.fvar()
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
        .unwrap_or_default()
}

/// The tables that the glyphs of one face are read from.
struct Tables<'a> {
    horizontal: LongMetrics<'a>,
    vertical: Option<LongMetrics<'a>>,
    names: Option<tables::PostNames<'a>>,
    origins: Option<sofel::vorg::Vorg<'a>>,
    glyf: Option<glyf::Table<'a>>,
}

impl<'a> Tables<'a> {
    fn new(face: &Face<'a>, count: u16) -> Result<Self> {
        Ok(Self {
            horizontal: LongMetrics::new(table(face, b"hhea")?, table(face, b"hmtx")?, count)?,
            vertical: face
                .table_data(b"vhea")
                .zip(face.table_data(b"vmtx"))
                .map(|(header, metrics)| LongMetrics::new(header, metrics, count))
                .transpose()?,
            names: face
                .table_data(b"post")
                .map(|data| tables::PostNames::read(data, count))
                .transpose()?
                .flatten(),
            origins: face.vorg().ok(),
            glyf: face
                .table_data(b"glyf")
                .zip(face.table_data(b"loca"))
                .map(|(glyphs, offsets)| glyf::Table::new(table(face, b"head")?, offsets, glyphs))
                .transpose()?,
        })
    }

    /// The stored metrics of a glyph with `outline`.
    fn glyph(&self, id: u16, outline: OutlineView) -> Result<GlyphView> {
        let (advance, left_side_bearing) = self.horizontal.get(id)?;
        Ok(GlyphView {
            id,
            name: self
                .names
                .as_ref()
                .and_then(|names| names.name(usize::from(id)))
                .map(|name| name.into_owned()),
            advance,
            left_side_bearing,
            vertical: self
                .vertical
                .as_ref()
                .map(|metrics| metrics.get(id))
                .transpose()?,
            vertical_origin: self
                .origins
                .as_ref()
                .map(|origins| i32::from(vertical_origin_y(origins, id.into()))),
            outline,
        })
    }
}

/// Reads all glyphs, or `selected` and their components.
fn read(
    bytes: &[u8],
    face_index: u32,
    face: &Face<'_>,
    selected: Option<&[u16]>,
    axes: &BTreeMap<String, f64>,
) -> Result<GlyphsView> {
    let count = glyph_count(face)?;
    if let Some(selected) = selected {
        if selected.is_empty() {
            return Err(invalid_glyphs("Expected at least one glyph ID."));
        }
        if let Some(missing) = selected.iter().find(|id| **id >= count) {
            return Err(invalid_glyphs(format!(
                "The font has no glyph {missing}; it has {count} glyphs."
            )));
        }
    }
    let resolved = resolve_axes(face, Some(axes))?;
    let views = axis_views(face);
    let axis_values: BTreeMap<_, _> = views
        .iter()
        .map(|axis| {
            let value = axes.get(&axis.tag).copied().unwrap_or(axis.default);
            (axis.tag.clone(), value)
        })
        .collect();
    let tables = Tables::new(face, count)?;
    let ids: Vec<u16> = match (selected, &tables.glyf) {
        (None, Some(glyf)) => {
            for id in 0..count {
                glyf.glyph(id)?;
            }
            (0..count).collect()
        }
        (None, None) => (0..count).collect(),
        (Some(selected), Some(glyf)) => with_components(glyf, selected, count)?,
        (Some(selected), None) => {
            let selected: BTreeSet<u16> = selected.iter().copied().collect();
            selected.into_iter().collect()
        }
    };
    let varied = views
        .iter()
        .any(|axis| axis_values[&axis.tag] != axis.default);
    let (metrics, glyphs) = match resolved.filter(|_| varied) {
        None => (metrics(face, None)?, stored_glyphs(face, &tables, &ids)?),
        Some(resolved) => {
            let font = Font::new(bytes, face_index).map_err(|error| {
                unsupported_source(format!("Unable to open variable font: {error:?}"))
            })?;
            let mut location = Location::new(&font, None, &resolved.variations);
            for kind in [StoreKind::Hvar, StoreKind::Vvar, StoreKind::Mvar] {
                location.prepare_store(&font, kind);
            }
            location.prepare_gvar(&font);
            let instance = font.instance(&location);
            let glyphs = if face.has(b"CFF2") && tables.glyf.is_none() {
                varied_cff_glyphs(face, &tables, &ids, &instance)?
            } else {
                varied_glyf_glyphs(face, &tables, &ids, &instance)?
            };
            (metrics(face, Some(&instance))?, glyphs)
        }
    };
    Ok(GlyphsView {
        sha256: sha256(bytes),
        face: face_index,
        units_per_em: face.head().map_err(read_error)?.units_per_em(),
        axis_values,
        metrics,
        glyphs,
    })
}

/// `selected` and the glyphs that they reach as components. Components that
/// the font does not have are left out, and a glyph is followed once.
fn with_components(glyf: &glyf::Table<'_>, selected: &[u16], count: u16) -> Result<Vec<u16>> {
    let mut found = BTreeSet::new();
    let mut open = selected.to_vec();
    while let Some(id) = open.pop() {
        if id < count
            && found.insert(id)
            && let glyf::Parsed::Composite(components) = glyf::parse(glyf.glyph(id)?)?
        {
            open.extend(components.iter().map(|component| component.glyph));
        }
    }
    Ok(found.into_iter().collect())
}

/// The glyphs as the font stores them, at the default axis values.
fn stored_glyphs(face: &Face<'_>, tables: &Tables<'_>, ids: &[u16]) -> Result<Vec<GlyphView>> {
    let cff = match ids.first() {
        Some(first) if tables.glyf.is_none() && (face.has(b"CFF ") || face.has(b"CFF2")) => {
            Some(CffReader::new(face, (*first).into())?)
        }
        _ => None,
    };
    let blend = cff.as_ref().map(CffReader::default_blend);
    ids.iter()
        .map(|&id| {
            let outline = match (&tables.glyf, &cff, &blend) {
                (Some(glyf), ..) => quadratic(glyf.glyph(id)?)?,
                (None, Some(cff), Some(blend)) => cubic(cff.path(id.into(), FONT_UNITS, blend)?)?,
                _ => OutlineView::Unavailable,
            };
            tables.glyph(id, outline)
        })
        .collect()
}

/// TrueType glyphs at the location of `instance`, as `instantiate` writes
/// them (ADR 0091).
fn varied_glyf_glyphs(
    face: &Face<'_>,
    tables: &Tables<'_>,
    ids: &[u16],
    instance: &Instance<'_, '_, '_, '_>,
) -> Result<Vec<GlyphView>> {
    let mut reader = GlyfInstance::new(face, *instance)?;
    let varied = ids
        .iter()
        .map(|&id| Ok((id, reader.glyph(id)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let lookup = |id: u16| varied.get(&id).map(|glyph| glyph.parsed.clone());
    let origins = tables
        .origins
        .as_ref()
        .and(face.table_data(b"VVAR"))
        .map(MetricDeltas::vertical)
        .transpose()?;
    varied
        .iter()
        .map(|(&id, glyph)| {
            let (data, metrics) = var_instance::placed(id, glyph, &lookup)?;
            let mut view = tables.glyph(id, quadratic(&data)?)?;
            view.advance = metrics.advance;
            view.left_side_bearing = metrics.lsb;
            view.vertical = metrics.vertical;
            if let (Some(origin), Some(deltas)) = (&mut view.vertical_origin, &origins) {
                *origin = rounded(
                    f64::from(*origin) + deltas.mapped(&deltas.origin, instance, id).unwrap_or(0.0),
                );
            }
            Ok(view)
        })
        .collect()
}

/// The deltas that `HVAR` or `VVAR` gives to the metrics of a glyph.
struct MetricDeltas<'a> {
    kind: StoreKind,
    store: ItemVariationStore<'a>,
    advance: Option<DeltaSetIndexMap<'a>>,
    bearing: Option<DeltaSetIndexMap<'a>>,
    origin: Option<DeltaSetIndexMap<'a>>,
}

impl<'a> MetricDeltas<'a> {
    fn horizontal(data: &'a [u8]) -> Result<Self> {
        let read = |error| unsupported_source(format!("Unable to read HVAR: {error}"));
        let table = Hvar::new(data).map_err(read)?;
        Ok(Self {
            kind: StoreKind::Hvar,
            store: table.store().map_err(read)?,
            advance: table.advance_map().map_err(read)?,
            bearing: table.lsb_map().map_err(read)?,
            origin: None,
        })
    }

    fn vertical(data: &'a [u8]) -> Result<Self> {
        let read = |error| unsupported_source(format!("Unable to read VVAR: {error}"));
        let table = Vvar::new(data).map_err(read)?;
        Ok(Self {
            kind: StoreKind::Vvar,
            store: table.store().map_err(read)?,
            advance: table.advance_map().map_err(read)?,
            bearing: table.tsb_map().map_err(read)?,
            origin: table.vorg_map().map_err(read)?,
        })
    }

    /// The delta at an index of the store: the outer index in the high word.
    fn delta(&self, instance: &Instance<'_, '_, '_, '_>, index: u32) -> f64 {
        instance
            .item_delta_with_store::<HbF32>(
                self.kind,
                &self.store,
                (index >> 16) as u16,
                index as u16,
            )
            .map_or(0.0, f64::from)
    }

    /// Without a map, the glyph ID is the index.
    fn advance(&self, instance: &Instance<'_, '_, '_, '_>, id: u16) -> f64 {
        let id = u32::from(id);
        self.delta(instance, self.advance.map_or(id, |map| map.map(id)))
    }

    /// The delta of a metric that varies only with a map.
    fn mapped(
        &self,
        map: &Option<DeltaSetIndexMap<'_>>,
        instance: &Instance<'_, '_, '_, '_>,
        id: u16,
    ) -> Option<f64> {
        map.as_ref()
            .map(|map| self.delta(instance, map.map(u32::from(id))))
    }
}

/// CFF2 glyphs at the location of `instance`. A side bearing without a map
/// follows the end of the outline (ADR 0091).
fn varied_cff_glyphs(
    face: &Face<'_>,
    tables: &Tables<'_>,
    ids: &[u16],
    instance: &Instance<'_, '_, '_, '_>,
) -> Result<Vec<GlyphView>> {
    let Some(first) = ids.first() else {
        return Ok(Vec::new());
    };
    let cff = CffReader::new(face, (*first).into())?;
    let default = cff.default_blend();
    let blend = cff.blend_at(instance);
    let horizontal = face
        .table_data(b"HVAR")
        .map(MetricDeltas::horizontal)
        .transpose()?;
    let vertical = face
        .table_data(b"VVAR")
        .map(MetricDeltas::vertical)
        .transpose()?;
    ids.iter()
        .map(|&id| {
            let path = |blend: &dyn BlendWeights| cff.path(id.into(), FONT_UNITS, blend);
            let varied = path(&blend)?;
            let left = horizontal
                .as_ref()
                .and_then(|deltas| deltas.mapped(&deltas.bearing, instance, id));
            let top = vertical
                .as_ref()
                .and_then(|deltas| deltas.mapped(&deltas.bearing, instance, id));
            // How far the left end and the top of the outline move.
            let moved = if left.is_some() && (top.is_some() || tables.vertical.is_none()) {
                None
            } else {
                curve_box(&path(&default)?).zip(curve_box(&varied)).map(
                    |((from, from_high), (to, to_high))| {
                        [to[0] - from[0], to_high[1] - from_high[1]]
                    },
                )
            };
            let mut view = tables.glyph(id, cubic(varied)?)?;
            if let Some(deltas) = &horizontal {
                view.advance = rounded_u16(f64::from(view.advance) + deltas.advance(instance, id));
            }
            let origin = vertical
                .as_ref()
                .filter(|_| view.vertical_origin.is_some())
                .and_then(|deltas| deltas.mapped(&deltas.origin, instance, id))
                .unwrap_or(0.0);
            if let Some(delta) = left.or(moved.map(|[left, _]| left)) {
                view.left_side_bearing = rounded_i16(f64::from(view.left_side_bearing) + delta);
            }
            if let Some((advance, bearing)) = &mut view.vertical {
                if let Some(deltas) = &vertical {
                    *advance = rounded_u16(f64::from(*advance) + deltas.advance(instance, id));
                }
                if let Some(delta) = top.or(moved.map(|[_, top]| origin - top)) {
                    *bearing = rounded_i16(f64::from(*bearing) + delta);
                }
            }
            if let Some(value) = &mut view.vertical_origin {
                *value = rounded(f64::from(*value) + origin);
            }
            Ok(view)
        })
        .collect()
}

/// The metrics of the tables, at the location of `instance` or at the
/// default axis values.
fn metrics(face: &Face<'_>, instance: Option<&Instance<'_, '_, '_, '_>>) -> Result<MetricsView> {
    let varied = |value: i32, tag: &[u8; 4]| match instance {
        Some(instance) => {
            rounded(f64::from(value) + f64::from(instance.metrics_variation(sofel::Tag::new(tag))))
        }
        None => value,
    };
    let hhea = face.hhea().map_err(read_error)?;
    let vhea = face
        .table_data(b"vhea")
        .and_then(|data| sofel::hhea::Hhea::new(data, sofel::CountWidth::U16).ok());
    let os2 = face.os2().ok();
    // The fields after the code pages belong to version 2 and later.
    let height = |value: Option<i16>, tag| {
        value
            .filter(|value| *value != 0 && os2.is_some_and(|os2| os2.version() >= 2))
            .map(|value| varied(i32::from(value), tag))
    };
    Ok(MetricsView {
        x_height: height(os2.and_then(|os2| os2.sx_height()), b"xhgt"),
        cap_height: height(os2.and_then(|os2| os2.s_cap_height()), b"cpht"),
        typo: os2.map(|os2| {
            (
                varied(i32::from(os2.s_typo_ascender()), b"hasc"),
                varied(i32::from(os2.s_typo_descender()), b"hdsc"),
                varied(i32::from(os2.s_typo_line_gap()), b"hlgp"),
            )
        }),
        win: os2.map(|os2| {
            (
                varied(i32::from(os2.us_win_ascent()), b"hcla"),
                varied(i32::from(os2.us_win_descent()), b"hcld"),
            )
        }),
        hhea: (
            i32::from(hhea.ascender()),
            i32::from(hhea.descender()),
            i32::from(hhea.line_gap()),
        ),
        vhea: vhea.map(|vhea| {
            (
                varied(i32::from(vhea.ascender()), b"vasc"),
                varied(i32::from(vhea.descender()), b"vdsc"),
                varied(i32::from(vhea.line_gap()), b"vlgp"),
            )
        }),
        baselines: baselines(face, instance),
        cjk: os2
            .filter(|os2| os2.version() >= 1)
            .and_then(|os2| os2.ul_code_page_range())
            // JIS, simplified Chinese, Hangul, traditional Chinese, Johab.
            .is_some_and(|[low, _]| low & (0x1F << 17) != 0),
    })
}

/// The values of `BASE`, in the order of its records.
fn baselines(face: &Face<'_>, instance: Option<&Instance<'_, '_, '_, '_>>) -> Vec<BaselineView> {
    let Some(base) = face
        .table_data(b"BASE")
        .and_then(|data| Base::new(data).ok())
    else {
        return Vec::new();
    };
    let mut views = Vec::new();
    for (axis, direction) in [
        (BaselineAxis::Horizontal, Direction::Horizontal),
        (BaselineAxis::Vertical, Direction::Vertical),
    ] {
        let Some(table) = base.axis(direction == Direction::Vertical).ok().flatten() else {
            continue;
        };
        let (Some(tags), Some(scripts)) = (
            table.base_tag_list().ok().flatten(),
            table.base_script_list().ok().flatten(),
        ) else {
            continue;
        };
        for index in 0..scripts.len() {
            let Some((script, _)) = scripts.record(index) else {
                continue;
            };
            let Some(values) = scripts
                .script(index)
                .ok()
                .flatten()
                .and_then(|script| script.base_values().ok().flatten())
            else {
                continue;
            };
            for column in 0..tags.len() {
                let Some((tag, coord)) = tags.tag(column).zip(values.coord(column).ok().flatten())
                else {
                    continue;
                };
                // `Instance::baseline` searches for the tags, so it reads
                // this record only when the search finds it.
                let value = instance
                    .filter(|_| {
                        scripts.find(script) == Some(index) && tags.find(tag) == Some(column)
                    })
                    .and_then(|instance| instance.baseline(tag, direction, script))
                    .unwrap_or_else(|| i32::from(coord.coordinate()));
                views.push(BaselineView {
                    axis,
                    script: script.to_string(),
                    tag: tag.to_string(),
                    value,
                });
            }
        }
    }
    views
}
