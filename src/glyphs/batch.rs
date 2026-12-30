//! Version-one font edits received from an editing client (ADR 0055).

use super::edit::{self, AddedGlyph, Edit, EditFont, EditManifest, MetricsEdit, Replacement};
use super::manifest::{name_is_valid, utf16_text};
use super::outline::{Contour, Segment};
use crate::compose::Source;
use crate::font_data::Face;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use super::BaselineAxis;
pub use crate::compose_layout::batch::{
    AxisRange, GlyphSet, PairCondition, PairView, PositionValue, SubstitutedFeature,
};
pub use edit::batch_view::{
    BaselineView, Component, FontView, GlyphView, GlyphsView, MetricsView, NameView, OutlineView,
    QuadraticPoint, inspect, inspect_at, inspect_glyphs, parse_glyphs,
};

/// An ordered set of edits for one exact edition and face.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub version: u32,
    pub sha256: String,
    pub face: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<BTreeMap<String, f64>>,
    pub edits: Vec<Operation>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "op", deny_unknown_fields)]
pub enum Operation {
    AddGlyph {
        name: String,
        outline: Outline,
    },
    ReplaceOutline {
        glyph: Glyph,
        outline: Outline,
    },
    SetAdvance {
        glyph: Glyph,
        value: i64,
    },
    MapCharacter {
        codepoint: u32,
        glyph: Glyph,
    },
    SetName {
        id: u16,
        text: String,
    },
    SetPair {
        left: Glyph,
        right: Glyph,
        value: i64,
    },
    SetVerticalAdvance {
        glyph: Glyph,
        value: i64,
    },
    SetVerticalPair {
        left: Glyph,
        right: Glyph,
        value: i64,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Glyph {
    Existing(u32),
    Added(String),
}

/// Coordinates are in font units, with Y increasing upward.
pub type Outline = Vec<Vec<Command>>;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "op", deny_unknown_fields)]
pub enum Command {
    Move {
        to: [f64; 2],
    },
    Line {
        to: [f64; 2],
    },
    Quad {
        control: [f64; 2],
        to: [f64; 2],
    },
    Cubic {
        first: [f64; 2],
        second: [f64; 2],
        to: [f64; 2],
    },
    Close,
}

pub(super) struct Plan<'a> {
    pub(super) batch: &'a Batch,
    pub(super) manifest: EditManifest,
    pub(super) added: Vec<Vec<Contour>>,
    pub(super) replacements: BTreeMap<u16, Vec<Contour>>,
    pub(super) mapping: BTreeMap<u32, u16>,
    pub(super) names: BTreeMap<u16, String>,
    pub(super) pairs: BTreeMap<(u16, u16), (i16, usize)>,
    pub(super) advance_operations: BTreeMap<u16, usize>,
    pub(super) vertical_advances: BTreeMap<u16, (u16, usize)>,
    pub(super) vertical_pairs: BTreeMap<(u16, u16), (i16, usize)>,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new("invalid_batch", message)
}

pub(crate) fn at_operation(mut error: Error, index: usize) -> Error {
    error.message = format!("Operation {}: {}", index + 1, error.message);
    error
}

fn insert_new<K: Ord, V>(map: &mut BTreeMap<K, V>, key: K, value: V, field: &str) -> Result<()> {
    match map.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(value);
            Ok(())
        }
        std::collections::btree_map::Entry::Occupied(_) => {
            Err(invalid(format!("The {field} is set more than once.")))
        }
    }
}

fn contours(outline: &Outline) -> Result<Vec<Contour>> {
    let point = |point: [f64; 2]| -> Result<[f64; 2]> {
        if point.iter().all(|coordinate| {
            coordinate.is_finite()
                && (f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&coordinate.round())
        }) {
            Ok(point)
        } else {
            Err(invalid(
                "An outline coordinate is outside the signed 16-bit range.",
            ))
        }
    };
    outline
        .iter()
        .map(|contour| {
            let Some((Command::Close, initial)) = contour.split_last() else {
                return Err(invalid("A contour must end with close."));
            };
            let Some((Command::Move { to }, commands)) = initial.split_first() else {
                return Err(invalid("A contour must start with move."));
            };
            let mut segments = vec![Segment::Move(point(*to)?)];
            for command in commands {
                segments.push(match *command {
                    Command::Line { to } => Segment::Line(point(to)?),
                    Command::Quad { control, to } => Segment::Quad([point(control)?, point(to)?]),
                    Command::Cubic { first, second, to } => {
                        Segment::Cubic([point(first)?, point(second)?, point(to)?])
                    }
                    Command::Move { .. } | Command::Close => {
                        return Err(invalid("A contour contains an interior move or close."));
                    }
                });
            }
            Ok(segments)
        })
        .collect()
}

impl<'a> Plan<'a> {
    fn new(batch: &'a Batch, source: &Source<'_>, face: &Face<'_>) -> Result<Self> {
        let names = face.name().map_err(|error| invalid(error.to_string()))?;
        let unit = face
            .head()
            .map_err(|error| invalid(error.to_string()))?
            .units_per_em();
        let count = face
            .num_glyphs()
            .map_err(|error| invalid(error.to_string()))?;
        let count = u16::try_from(count).map_err(|_| invalid("Too many source glyphs."))?;
        let mut plan = Self {
            batch,
            manifest: EditManifest {
                source: source.font.id.clone(),
                font: EditFont {
                    family: crate::sfnt::family_name(&names)
                        .unwrap_or_else(|| source.font.family.clone()),
                    version: None,
                    ascender: None,
                    descender: None,
                },
                replacements: Vec::new(),
                glyphs: Vec::new(),
                metrics: Vec::new(),
                unmaps: Vec::new(),
                variation_sequences: Vec::new(),
                alternates: Vec::new(),
                base: PathBuf::new(),
            },
            added: Vec::new(),
            replacements: BTreeMap::new(),
            mapping: BTreeMap::new(),
            names: BTreeMap::new(),
            pairs: BTreeMap::new(),
            advance_operations: BTreeMap::new(),
            vertical_advances: BTreeMap::new(),
            vertical_pairs: BTreeMap::new(),
        };
        let has_vertical = face.has(b"vhea") && face.has(b"vmtx");
        let mut declared = BTreeMap::new();
        let cmap = face.cmap().map_err(|error| invalid(error.to_string()))?;
        let advance_limit = if face.has(b"CFF ") {
            i16::MAX as u16
        } else {
            u16::MAX
        };
        for (index, operation) in batch.edits.iter().enumerate() {
            let resolve = |glyph: &Glyph, declared: &BTreeMap<String, u16>| match glyph {
                Glyph::Existing(id) => u16::try_from(*id)
                    .ok()
                    .filter(|id| *id < count)
                    .ok_or_else(|| invalid(format!("The source has no glyph {id}."))),
                Glyph::Added(name) => declared
                    .get(name)
                    .copied()
                    .ok_or_else(|| invalid(format!("No previous operation added glyph {name:?}."))),
            };
            let result = (|| {
                match operation {
                    Operation::AddGlyph { name, outline } => {
                        if !name_is_valid(name) || name == ".notdef" {
                            return Err(invalid(format!("Invalid added glyph name {name:?}.")));
                        }
                        let next = usize::from(count) + plan.added.len();
                        if next >= super::GLYPH_LIMIT {
                            return Err(invalid("The output would have too many glyphs."));
                        }
                        insert_new(&mut declared, name.clone(), next as u16, "glyph name")?;
                        plan.added.push(contours(outline)?);
                        plan.manifest.glyphs.push(AddedGlyph {
                            name: name.clone(),
                            svg: PathBuf::new(),
                            codepoint: None,
                            advance: Some(unit),
                            monochrome: true,
                        });
                    }
                    Operation::ReplaceOutline { glyph, outline } => {
                        let id = resolve(glyph, &declared)?;
                        let updated = contours(outline)?;
                        insert_new(&mut plan.replacements, id, updated, "outline")?;
                        if id < count {
                            plan.manifest.replacements.push(Replacement {
                                target: format!("gid:{id}"),
                                svg: PathBuf::new(),
                                advance: None,
                                monochrome: true,
                            });
                        }
                    }
                    Operation::SetAdvance { glyph, value } => {
                        let id = resolve(glyph, &declared)?;
                        let value = u16::try_from(*value)
                            .ok()
                            .filter(|value| *value <= advance_limit)
                            .ok_or_else(|| {
                                invalid(format!("The advance must be in 0..={advance_limit}."))
                            })?;
                        insert_new(&mut plan.advance_operations, id, index, "advance")?;
                        let target = if id < count {
                            format!("gid:{id}")
                        } else {
                            plan.manifest.glyphs[usize::from(id - count)].name.clone()
                        };
                        plan.manifest.metrics.push(MetricsEdit {
                            target,
                            advance: Some(value),
                            left_side_bearing: None,
                        });
                    }
                    Operation::MapCharacter { codepoint, glyph } => {
                        let id = resolve(glyph, &declared)?;
                        if char::from_u32(*codepoint).is_none() || id == 0 {
                            return Err(invalid(
                                "The mapping needs a Unicode scalar and a glyph other than .notdef.",
                            ));
                        }
                        if cmap.map_codepoint(*codepoint).is_some_and(|existing| {
                            existing.to_u32() != u32::from(id) && existing.to_u32() != 0
                        }) {
                            return Err(invalid(format!(
                                "The source already maps U+{codepoint:04X} to another glyph."
                            )));
                        }
                        insert_new(&mut plan.mapping, *codepoint, id, "character mapping")?;
                    }
                    Operation::SetName { id, text } => {
                        if matches!(id, 0 | 8 | 13 | 14) {
                            return Err(invalid(format!(
                                "Name ID {id} identifies the copyright, maker or license."
                            )));
                        }
                        let name = utf16_text("name", Some(text.clone()), 255)?
                            .filter(|text| !text.trim().is_empty())
                            .ok_or_else(|| invalid("The replacement name is empty."))?;
                        if *id == 6
                            && (name.len() > 63
                                || !name.bytes().all(|byte| {
                                    (33..=126).contains(&byte) && !b"[](){}<>/%".contains(&byte)
                                }))
                        {
                            return Err(invalid("Name ID 6 must be a valid PostScript name."));
                        }
                        if *id == 1 {
                            plan.manifest.font.family = name.clone();
                        }
                        insert_new(&mut plan.names, *id, name, "name")?;
                    }
                    Operation::SetPair { left, right, value } => {
                        let pair = (resolve(left, &declared)?, resolve(right, &declared)?);
                        let value = i16::try_from(*value).map_err(|_| {
                            invalid("The kerning value is outside the signed 16-bit range.")
                        })?;
                        insert_new(&mut plan.pairs, pair, (value, index), "pair")?;
                    }
                    Operation::SetVerticalAdvance { glyph, value } => {
                        if batch.version < 2 {
                            return Err(invalid("SetVerticalAdvance requires batch version 2."));
                        }
                        if !has_vertical {
                            return Err(invalid(
                                "The source font has no vhea/vmtx vertical metrics.",
                            ));
                        }
                        let id = resolve(glyph, &declared)?;
                        let value = u16::try_from(*value).map_err(|_| {
                            invalid(format!("The vertical advance must be in 0..={}.", u16::MAX))
                        })?;
                        insert_new(
                            &mut plan.vertical_advances,
                            id,
                            (value, index),
                            "vertical advance",
                        )?;
                    }
                    Operation::SetVerticalPair { left, right, value } => {
                        if batch.version < 2 {
                            return Err(invalid("SetVerticalPair requires batch version 2."));
                        }
                        let pair = (resolve(left, &declared)?, resolve(right, &declared)?);
                        let value = i16::try_from(*value).map_err(|_| {
                            invalid(
                                "The vertical kerning value is outside the signed 16-bit range.",
                            )
                        })?;
                        insert_new(
                            &mut plan.vertical_pairs,
                            pair,
                            (value, index),
                            "vertical pair",
                        )?;
                    }
                }
                Ok(())
            })();
            result.map_err(|error| at_operation(error, index))?;
        }
        for id in plan
            .replacements
            .keys()
            .filter(|id| **id >= count)
            .copied()
            .collect::<Vec<_>>()
        {
            plan.added[usize::from(id - count)] = plan.replacements.remove(&id).unwrap();
        }
        Ok(plan)
    }
}

/// Applies a batch to an exact source and publishes the edited edition.
pub fn edit(batch: &Batch, source: &Source<'_>, destination: &Path) -> Result<Edit> {
    if !matches!(batch.version, 1 | 2) {
        return Err(invalid(format!(
            "Batch version {} is not supported.",
            batch.version
        )));
    }
    if batch.version == 1 && batch.axes.is_some() {
        return Err(invalid("Batch version 1 does not support variation axes."));
    }
    if batch.face != source.font.face
        || batch.sha256 != source.font.sha256
        || batch.sha256 != crate::sha256(source.bytes)
    {
        return Err(invalid(
            "The font SHA-256 or face does not match the batch.",
        ));
    }
    let instantiated = if batch.version >= 2 {
        crate::var_instance::instantiate(source.bytes, batch.face, batch.axes.as_ref())?
    } else {
        None
    };
    let effective_bytes = instantiated
        .as_ref()
        .map_or(source.bytes, |inst| inst.bytes.as_slice());
    let face = Face::from_index(effective_bytes, batch.face)
        .map_err(|error| invalid(error.to_string()))?;
    let plan = Plan::new(batch, source, &face)?;
    edit::apply_batch(&plan, source, instantiated, destination)
}
