//! Horizontal PairPos editing and provenance for ADR 0055.

use super::{
    FontRef, KernPairs, LangSys, Members, Obj, OutLangSys, Reader, Result, Selection, SourceLayout,
    SourceSubtable, Table, Value, Written, pair_subtables, read_layout_bytes, read_layout_mode,
    unsupported, value_size, write_layout,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PairView {
    pub left: u16,
    pub right: u16,
    pub x_advance: i16,
    pub y_advance: i16,
    pub lookup: u16,
    pub subtable: u16,
    pub first: PositionValue,
    pub second: PositionValue,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PositionValue {
    /// xPlacement, yPlacement, xAdvance and yAdvance.
    pub values: [i16; 4],
    /// Outer and inner VariationIndex for each value.
    pub variations: [Option<(u16, u16)>; 4],
}

impl From<&Value> for PositionValue {
    fn from(value: &Value) -> Self {
        Self {
            values: value.values,
            variations: value.variations,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AxisRange {
    pub axis: u16,
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SubstitutedFeature {
    pub feature: u16,
    pub tag: String,
    pub lookups: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PairCondition {
    Class {
        lookup: u16,
        subtable: u16,
        coverage: Vec<u16>,
        left_classes: BTreeMap<u16, u16>,
        right_classes: BTreeMap<u16, u16>,
        values: Vec<Vec<[PositionValue; 2]>>,
    },
    Context {
        lookup: u16,
        subtable: u16,
        backtrack: Vec<GlyphSet>,
        input: Vec<GlyphSet>,
        lookahead: Vec<GlyphSet>,
        calls: Vec<(u16, u16)>,
    },
    FeatureVariation {
        axes: Vec<AxisRange>,
        features: Vec<SubstitutedFeature>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GlyphSet {
    Only(BTreeSet<u16>),
    Except(BTreeSet<u16>),
}

impl From<&Members> for GlyphSet {
    fn from(members: &Members) -> Self {
        match members {
            Members::Only(set) => Self::Only(set.clone()),
            Members::Except(set) => Self::Except(set.clone()),
        }
    }
}

pub(crate) fn pairs(font: &FontRef<'_>) -> Result<(Vec<PairView>, Vec<PairCondition>)> {
    let Some(layout) = read_layout_mode(font, Table::Gpos, true)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let mut fixed = Vec::new();
    let mut conditional = Vec::new();
    for (i, lookup) in layout.lookups.iter().enumerate() {
        let features: Vec<_> = layout
            .features
            .iter()
            .filter(|(_, references)| references.contains(&(i as u16)))
            .map(|(tag, _)| super::tag_text(tag))
            .collect();
        for (j, subtable) in lookup.subtables.iter().enumerate() {
            let (lookup, subtable_index) = (i as u16, j as u16);
            match subtable {
                SourceSubtable::PairGlyphs { sets, .. } => {
                    fixed.extend(sets.iter().flat_map(|(left, pairs)| {
                        pairs.iter().map(|(right, first, second)| PairView {
                            left: *left,
                            right: *right,
                            x_advance: first.values[2],
                            y_advance: first.values[3],
                            lookup,
                            subtable: subtable_index,
                            first: PositionValue::from(first),
                            second: PositionValue::from(second),
                            features: features.clone(),
                        })
                    }))
                }
                SourceSubtable::PairClasses {
                    coverage,
                    class1,
                    class2,
                    records,
                    ..
                } => {
                    conditional.push(PairCondition::Class {
                        lookup,
                        subtable: subtable_index,
                        coverage: coverage.clone(),
                        left_classes: class1.clone(),
                        right_classes: class2.clone(),
                        values: records
                            .iter()
                            .map(|row| {
                                row.iter()
                                    .map(|(left, right)| [left.into(), right.into()])
                                    .collect()
                            })
                            .collect(),
                    });
                }
                SourceSubtable::Context(rules) => {
                    conditional.extend(rules.iter().map(|rule| PairCondition::Context {
                        lookup,
                        subtable: subtable_index,
                        backtrack: rule.backtrack.iter().map(GlyphSet::from).collect(),
                        input: rule.input.iter().map(GlyphSet::from).collect(),
                        lookahead: rule.lookahead.iter().map(GlyphSet::from).collect(),
                        calls: rule.records.clone(),
                    }))
                }
                _ => {}
            }
        }
    }
    conditional.extend(feature_variations(font, &layout)?);
    Ok((fixed, conditional))
}

/// Returns the effective additive pair adjustment (`xAdvance` or `yAdvance`)
/// across all lookups in `kern` (or `vkrn`), if at least one lookup matches.
pub(crate) fn effective_pair(
    font: &FontRef<'_>,
    left: u16,
    right: u16,
    vertical: bool,
) -> Result<Option<i32>> {
    let Some(layout) = read_layout_mode(font, Table::Gpos, true)? else {
        return Ok(None);
    };
    let mode = if vertical {
        PairMode::Vertical
    } else {
        PairMode::Horizontal
    };
    let feature_tag = mode.feature_tag();
    let idx = mode.value_index();
    let feature_lookups: BTreeSet<u16> = layout
        .features
        .iter()
        .filter(|(tag, _)| *tag == feature_tag)
        .flat_map(|(_, indices)| indices.iter().copied())
        .collect();
    let mut total = 0i32;
    let mut matched_any = false;
    for lookup_index in feature_lookups {
        let lookup = &layout.lookups[usize::from(lookup_index)];
        for subtable in &lookup.subtables {
            if let Some(adj) = class_adjustment(subtable, left, right, mode)? {
                total += adj;
                matched_any = true;
                break;
            }
            if let SourceSubtable::PairGlyphs { sets, .. } = subtable
                && let Some((_, pairs)) = sets.iter().find(|(l, _)| *l == left)
                && let Some((_, first, second)) = pairs.iter().find(|(r, _, _)| *r == right)
            {
                total += i32::from(first.values[idx]) + i32::from(second.values[idx]);
                matched_any = true;
                break;
            }
        }
    }
    Ok(matched_any.then_some(total))
}

/// The axis ranges and feature substitutions of GPOS 1.1, in record order.
fn feature_variations(font: &FontRef<'_>, layout: &SourceLayout) -> Result<Vec<PairCondition>> {
    let Some(r) = Reader::of(font, b"GPOS", "GPOS") else {
        return Ok(Vec::new());
    };
    if r.u16(2)? != 1 {
        return Ok(Vec::new());
    }
    let at = r.u32(10)? as usize;
    if at == 0 {
        return Ok(Vec::new());
    }
    if (r.u16(at)?, r.u16(at + 2)?) != (1, 0) {
        return Err(unsupported(
            "The GPOS FeatureVariations version is unsupported.",
        ));
    }
    (0..r.u32(at + 4)? as usize)
        .map(|index| {
            let record = at + 8 + index * 8;
            let set_offset = r.u32(record)? as usize;
            let subs_offset = r.u32(record + 4)? as usize;
            let axes = if set_offset == 0 {
                Vec::new()
            } else {
                let set = at + set_offset;
                (0..usize::from(r.u16(set)?))
                    .map(|index| {
                        let offset = r.u32(set + 2 + index * 4)? as usize;
                        let condition = set + offset;
                        if r.u16(condition)? != 1 {
                            return Err(unsupported(
                                "The GPOS axis-condition format is unsupported.",
                            ));
                        }
                        Ok(AxisRange {
                            axis: r.u16(condition + 2)?,
                            min: f64::from(r.i16(condition + 4)?) / 16384.0,
                            max: f64::from(r.i16(condition + 6)?) / 16384.0,
                        })
                    })
                    .collect::<Result<_>>()?
            };
            let features = if subs_offset == 0 {
                Vec::new()
            } else {
                let substitutions = at + subs_offset;
                if (r.u16(substitutions)?, r.u16(substitutions + 2)?) != (1, 0) {
                    return Err(unsupported(
                        "The GPOS FeatureTableSubstitution version is unsupported.",
                    ));
                }
                (0..usize::from(r.u16(substitutions + 4)?))
                    .map(|index| {
                        let record = substitutions + 6 + index * 6;
                        let feature = r.u16(record)?;
                        let alternate = substitutions + r.u32(record + 2)? as usize;
                        let lookups = (0..usize::from(r.u16(alternate + 2)?))
                            .map(|index| {
                                r.u16(alternate + 4 + index * 2).and_then(|lookup| {
                                    if usize::from(lookup) < layout.lookups.len() {
                                        Ok(lookup)
                                    } else {
                                        Err(r.malformed())
                                    }
                                })
                            })
                            .collect::<Result<_>>()?;
                        let (tag, _) = layout
                            .features
                            .get(usize::from(feature))
                            .ok_or_else(|| r.malformed())?;
                        Ok(SubstitutedFeature {
                            feature,
                            tag: super::tag_text(tag),
                            lookups,
                        })
                    })
                    .collect::<Result<_>>()?
            };
            Ok(PairCondition::FeatureVariation { axes, features })
        })
        .collect()
}

fn class_covers(subtable: &SourceSubtable, left: u16, right: u16) -> bool {
    let SourceSubtable::PairClasses {
        coverage,
        class1,
        class2,
        counts,
        ..
    } = subtable
    else {
        return false;
    };
    coverage.contains(&left)
        && class1.get(&left).copied().unwrap_or(0) < counts.0
        && class2.get(&right).copied().unwrap_or(0) < counts.1
}

fn contains(members: &Members, id: u16) -> bool {
    match members {
        Members::Only(ids) => ids.contains(&id),
        Members::Except(ids) => !ids.contains(&id),
    }
}

fn contextual_pair(
    layout: &SourceLayout,
    subtable: &SourceSubtable,
    left: u16,
    right: u16,
    active: &mut BTreeSet<u16>,
) -> bool {
    let SourceSubtable::Context(rules) = subtable else {
        return false;
    };
    rules.iter().any(|rule| {
        rule.records.iter().any(|(position, lookup)| {
            let position = usize::from(*position);
            rule.input
                .get(position)
                .is_some_and(|members| contains(members, left))
                && rule
                    .input
                    .get(position + 1)
                    .or_else(|| rule.lookahead.first())
                    .is_none_or(|members| contains(members, right))
                && active.insert(*lookup)
                && {
                    let found =
                        layout.lookups[usize::from(*lookup)]
                            .subtables
                            .iter()
                            .any(|child| {
                                class_covers(child, left, right)
                                    || matches!(child, SourceSubtable::PairGlyphs { sets, .. }
                                if sets.iter().any(|(first, rest)| *first == left
                                    && rest.iter().any(|(second, _, _)| *second == right)))
                                    || contextual_pair(layout, child, left, right, active)
                            });
                    active.remove(lookup);
                    found
                }
        })
    })
}

#[derive(Default)]
struct Lookup {
    flag: u16,
    mark_set: Option<u16>,
    parts: Vec<(u16, usize)>,
}

fn raw_lookups(r: &Reader<'_>) -> Result<Vec<Lookup>> {
    let Some(list) = r.offset(0, 8)? else {
        return Ok(Vec::new());
    };
    (0..usize::from(r.u16(list)?))
        .map(|index| {
            let at = r.required(list, list + 2 + index * 2)?;
            let kind = r.u16(at)?;
            let flag = r.u16(at + 2)?;
            let count = usize::from(r.u16(at + 4)?);
            let mark_set = (flag & 0x10 != 0)
                .then(|| r.u16(at + 6 + count * 2))
                .transpose()?;
            let parts = (0..count)
                .map(|index| {
                    let subtable = r.required(at, at + 6 + index * 2)?;
                    if kind == 9 {
                        Ok((
                            r.u16(subtable + 2)?,
                            subtable + r.u32(subtable + 4)? as usize,
                        ))
                    } else {
                        Ok((kind, subtable))
                    }
                })
                .collect::<Result<_>>()?;
            Ok(Lookup {
                flag,
                mark_set,
                parts,
            })
        })
        .collect()
}

/// Whether an existing pair needs a wider first ValueRecord.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AdvanceField {
    Fixed(usize),
    Missing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PairSite {
    lookup: u16,
    subtable: usize,
    advance: AdvanceField,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PairMode {
    Horizontal,
    Vertical,
}

impl PairMode {
    const fn feature_tag(self) -> [u8; 4] {
        match self {
            Self::Horizontal => *b"kern",
            Self::Vertical => *b"vkrn",
        }
    }

    const fn value_bit(self) -> u16 {
        match self {
            Self::Horizontal => 0x0004,
            Self::Vertical => 0x0008,
        }
    }

    const fn value_index(self) -> usize {
        match self {
            Self::Horizontal => 2,
            Self::Vertical => 3,
        }
    }

    fn subtables(self, pairs: &KernPairs) -> Result<Vec<(u16, Vec<u8>)>> {
        pair_subtables(pairs, self.value_bit(), self.value_index())
    }
}

/// The first advance field of a particular PairPos format 1 record.
fn find_advance(
    r: &Reader<'_>,
    table: usize,
    left: u16,
    right: u16,
    mode: PairMode,
) -> Result<Option<AdvanceField>> {
    if r.u16(table)? != 1 {
        return Ok(None);
    }
    let coverage = r.coverage(r.required(table, table + 2)?)?;
    let Some(index) = coverage.iter().position(|glyph| *glyph == left) else {
        return Ok(None);
    };
    if index >= usize::from(r.u16(table + 8)?) {
        return Err(r.malformed());
    }
    let pairset = r.required(table, table + 10 + index * 2)?;
    let left_format = r.u16(table + 4)?;
    let right_format = r.u16(table + 6)?;
    let size = 2 + value_size(left_format) + value_size(right_format);
    let bit = mode.value_bit();
    let preceding_mask = bit - 1;
    for index in 0..usize::from(r.u16(pairset)?) {
        let record = pairset + 2 + index * size;
        if r.u16(record)? == right {
            let advance = if left_format & bit == 0 {
                AdvanceField::Missing
            } else {
                AdvanceField::Fixed(
                    record + 2 + 2 * (left_format & preceding_mask).count_ones() as usize,
                )
            };
            return Ok(Some(advance));
        }
    }
    Ok(None)
}

/// Copies a Device or VariationIndex table so its parent can move independently.
fn device_table(r: &Reader<'_>, at: usize) -> Result<Obj> {
    let start = r.u16(at)?;
    let end = r.u16(at + 2)?;
    let format = r.u16(at + 4)?;
    let count = match format {
        0x8000 => 0,
        1..=3 => {
            let sizes = end.checked_sub(start).ok_or_else(|| r.malformed())?;
            ((usize::from(sizes) + 1) << format).div_ceil(16)
        }
        _ => {
            return Err(unsupported(format!(
                "GPOS has an unsupported Device format {format}."
            )));
        }
    };
    let size = 6 + count * 2;
    let bytes = r.data.get(at..at + size).ok_or_else(|| r.malformed())?;
    Ok(Obj {
        data: bytes.to_vec(),
        ..Default::default()
    })
}

/// Writes a value record into a PairSet. Device offsets are relative to that PairSet.
fn copy_pair_value(
    mut out: Obj,
    r: &Reader<'_>,
    pairset: usize,
    mut at: usize,
    format: u16,
    value_bit: u16,
    advance: Option<i16>,
) -> Result<Obj> {
    for bit in [1, 2, 4, 8, 16, 32, 64, 128] {
        if bit == value_bit
            && let Some(value) = advance
        {
            out = out.i16(value);
        } else if format & bit != 0 {
            out = if bit < 16 {
                out.u16(r.u16(at)?)
            } else {
                out.link(
                    r.offset(pairset, at)?
                        .map(|child| device_table(r, child))
                        .transpose()?,
                )
            };
        }
        if format & bit != 0 {
            at += 2;
        }
    }
    Ok(out)
}

/// Rewrites a PairPos format 1 subtable with a fixed first advance field.
fn rewrite_pair_subtable(
    r: &Reader<'_>,
    table: usize,
    changes: &KernPairs,
    mode: PairMode,
) -> Result<Vec<u8>> {
    let firsts = r.coverage(r.required(table, table + 2)?)?;
    let left_format = r.u16(table + 4)?;
    let right_format = r.u16(table + 6)?;
    let count = r.u16(table + 8)?;
    let left_size = value_size(left_format);
    let size = 2 + left_size + value_size(right_format);
    if firsts.len() != usize::from(count) {
        return Err(r.malformed());
    }
    let bit = mode.value_bit();
    let mut out = Obj::new()
        .u16(1)
        .link(Some(super::coverage(firsts.iter().copied())))
        .words(&[left_format | bit, right_format, count]);
    for (index, left) in firsts.into_iter().enumerate() {
        let source_set = r.required(table, table + 10 + index * 2)?;
        let count = r.u16(source_set)?;
        let mut set = Obj::new().u16(count);
        for index in 0..usize::from(count) {
            let at = source_set + 2 + index * size;
            let right = r.u16(at)?;
            let advance = changes
                .get(&left)
                .and_then(|rights| rights.get(&right))
                .copied()
                .or_else(|| (left_format & bit == 0).then_some(0));
            set = copy_pair_value(
                set.u16(right),
                r,
                source_set,
                at + 2,
                left_format,
                bit,
                advance,
            )?;
            set = copy_pair_value(
                set,
                r,
                source_set,
                at + 2 + left_size,
                right_format,
                bit,
                None,
            )?;
        }
        out = out.link(Some(set));
    }
    out.build()
        .ok_or_else(|| unsupported("The edited PairPos exceeds its 16-bit offset limits."))
}

fn class_adjustment(
    subtable: &SourceSubtable,
    left: u16,
    right: u16,
    mode: PairMode,
) -> Result<Option<i32>> {
    let SourceSubtable::PairClasses {
        coverage,
        class1,
        class2,
        counts,
        records,
        ..
    } = subtable
    else {
        return Ok(None);
    };
    if !coverage.contains(&left) {
        return Ok(None);
    }
    let c1 = class1.get(&left).copied().unwrap_or(0);
    let c2 = class2.get(&right).copied().unwrap_or(0);
    if c1 >= counts.0 || c2 >= counts.1 {
        return Ok(None);
    }
    let (first, second) = &records[usize::from(c1)][usize::from(c2)];
    let idx = mode.value_index();
    if first.variations[idx].is_some() || second.variations[idx].is_some() {
        return Err(unsupported("A variation rule overlaps the requested pair."));
    }
    Ok(Some(
        i32::from(first.values[idx]) + i32::from(second.values[idx]),
    ))
}

fn fixed_edit(
    layout: &SourceLayout,
    raw: &[Lookup],
    r: &Reader<'_>,
    feature_lookups: &BTreeSet<u16>,
    left: u16,
    right: u16,
    mode: PairMode,
) -> Result<(Option<PairSite>, i32)> {
    let mut site = None;
    let mut class_total = 0i32;
    let tag = mode.feature_tag();
    for &index in feature_lookups {
        let lookup = &layout.lookups[usize::from(index)];
        let lookup_raw = &raw[usize::from(index)];
        let mut matched_in_lookup = false;
        for (part, (subtable, &(kind, bytes))) in
            lookup.subtables.iter().zip(&lookup_raw.parts).enumerate()
        {
            if contextual_pair(layout, subtable, left, right, &mut BTreeSet::new()) {
                return Err(unsupported(
                    "A class or contextual rule overlaps the requested pair.",
                ));
            }
            if !matched_in_lookup && let Some(adj) = class_adjustment(subtable, left, right, mode)?
            {
                class_total += adj;
                matched_in_lookup = true;
                continue;
            }
            if kind != 2 {
                continue;
            }
            if let Some(advance) = find_advance(r, bytes, left, right, mode)? {
                let shared = layout
                    .features
                    .iter()
                    .any(|(feature_tag, refs)| *feature_tag != tag && refs.contains(&index));
                if shared
                    || site
                        .replace(PairSite {
                            lookup: index,
                            subtable: part,
                            advance,
                        })
                        .is_some()
                {
                    return Err(unsupported(
                        "The requested pair is in shared or overlapping lookups.",
                    ));
                }
                matched_in_lookup = true;
            }
        }
    }
    Ok((site, class_total))
}

fn selection(layout: &SourceLayout, index: u16, feature_tag: [u8; 4]) -> Selection {
    let language = |language: &LangSys| {
        let mut lang = super::edit::out_lang(layout, language);
        match &mut lang.required {
            Some((tag, refs)) if *tag == feature_tag => refs.push(index),
            _ => {
                lang.features.entry(feature_tag).or_default().insert(index);
            }
        }
        lang
    };
    layout
        .scripts
        .iter()
        .map(|(tag, script)| {
            let default = language(script.default.as_ref().unwrap_or(&LangSys::default()));
            let languages = script
                .languages
                .iter()
                .map(|(tag, source)| (*tag, language(source)))
                .collect();
            (*tag, (default, languages))
        })
        .collect()
}

enum SubtableTarget<'a> {
    Original(usize),
    Written(&'a [u8]),
}

fn layout_limit() -> crate::Error {
    unsupported("The edited GPOS exceeds its size limits.")
}

fn short(length: usize) -> Result<u16> {
    u16::try_from(length).map_err(|_| layout_limit())
}

/// Writes a lookup directory that points either to an unchanged subtable in
/// the original GPOS or to a freshly written subtable. Each extension keeps
/// the original subtable type and each lookup keeps its original flags.
fn write_lookup_area(
    out: &mut Vec<u8>,
    original: &[u8],
    lookups: &[Lookup],
    replacements: &BTreeMap<(u16, usize), Vec<u8>>,
    added: &[(u16, Vec<u8>)],
) -> Result<usize> {
    let list = out.len();
    let count = lookups.len() + usize::from(!added.is_empty());
    out.extend(short(count)?.to_be_bytes());
    out.resize(out.len() + 2 * count, 0);

    let source_parts = lookups.iter().enumerate().map(|(index, lookup)| {
        let parts = lookup
            .parts
            .iter()
            .enumerate()
            .map(|(part, &(kind, target))| {
                let target = replacements
                    .get(&(index as u16, part))
                    .map_or(SubtableTarget::Original(target), |bytes| {
                        SubtableTarget::Written(bytes)
                    });
                (kind, target)
            })
            .collect::<Vec<_>>();
        (lookup.flag, lookup.mark_set, parts)
    });
    let additional = (!added.is_empty()).then(|| {
        let parts = added
            .iter()
            .map(|(kind, bytes)| (*kind, SubtableTarget::Written(bytes)))
            .collect();
        (0, None, parts)
    });
    let mut links = Vec::new();
    for (index, (flag, mark_set, parts)) in source_parts.chain(additional).enumerate() {
        let entry = list + 2 + 2 * index;
        let offset = short(out.len() - list)?;
        out[entry..entry + 2].copy_from_slice(&offset.to_be_bytes());
        out.extend(9u16.to_be_bytes());
        out.extend(flag.to_be_bytes());
        out.extend(short(parts.len())?.to_be_bytes());
        let header = 6 + parts.len() * 2 + usize::from(mark_set.is_some()) * 2;
        for part in 0..parts.len() {
            out.extend(short(header + part * 8)?.to_be_bytes());
        }
        if let Some(set) = mark_set {
            out.extend(set.to_be_bytes());
        }
        for (kind, target) in parts {
            links.push((out.len(), target));
            out.extend(1u16.to_be_bytes());
            out.extend(kind.to_be_bytes());
            out.extend([0; 4]);
        }
    }

    let set_link = |out: &mut [u8], extension: usize, target: usize| -> Result<()> {
        let offset = target.checked_sub(extension).ok_or_else(layout_limit)?;
        let offset = u32::try_from(offset).map_err(|_| layout_limit())?;
        out[extension + 4..extension + 8].copy_from_slice(&offset.to_be_bytes());
        Ok(())
    };
    let mut original_links = Vec::new();
    for (extension, target) in links {
        match target {
            SubtableTarget::Original(target) => original_links.push((extension, target)),
            SubtableTarget::Written(bytes) => {
                let target = out.len();
                set_link(out, extension, target)?;
                out.extend(bytes);
                out.resize(out.len().next_multiple_of(2), 0);
            }
        }
    }
    let original_at = out.len();
    for (extension, target) in original_links {
        set_link(out, extension, original_at + target)?;
    }
    out.extend(original);
    Ok(original_at)
}

fn replace_pair_subtables(
    reader: &Reader<'_>,
    raw: &[u8],
    lookups: &[Lookup],
    widened: &BTreeMap<(u16, usize), Vec<u8>>,
) -> Result<Vec<u8>> {
    let has_variations_field = reader.u16(2)? == 1;
    let header_size = if has_variations_field { 14 } else { 10 };
    let mut out = raw
        .get(..header_size)
        .ok_or_else(|| reader.malformed())?
        .to_vec();
    let original_at = write_lookup_area(&mut out, raw, lookups, widened, &[])?;
    // The complete original ScriptList and FeatureList are still in the
    // output. Keeping them in place within the copied bytes preserves
    // optional and required features and their feature parameters.
    for field in [4, 6] {
        if let Some(target) = reader.offset(0, field)? {
            out[field..field + 2].copy_from_slice(&short(original_at + target)?.to_be_bytes());
        }
    }
    out[8..10].copy_from_slice(&(header_size as u16).to_be_bytes());
    if has_variations_field {
        let offset = reader.u32(10)?;
        if offset != 0 {
            let target =
                u32::try_from(original_at + offset as usize).map_err(|_| layout_limit())?;
            out[10..14].copy_from_slice(&target.to_be_bytes());
        }
    }
    Ok(out)
}

fn append(
    raw: &[u8],
    lookups: &[Lookup],
    layout: &SourceLayout,
    added: &KernPairs,
    widened: &BTreeMap<(u16, usize), Vec<u8>>,
    mode: PairMode,
) -> Result<Vec<u8>> {
    let new = mode.subtables(added)?;
    if layout.scripts.is_empty() {
        return Err(unsupported(
            "The original GPOS has lookups but no script systems.",
        ));
    }
    let mut out = write_layout(
        &selection(layout, short(lookups.len())?, mode.feature_tag()),
        &[],
        Table::Gpos,
    )?;
    out.truncate(out.len() - 2);
    write_lookup_area(&mut out, raw, lookups, widened, &new)?;
    Ok(out)
}

fn edit_mode(
    gpos_data: Option<&[u8]>,
    changes: &BTreeMap<(u16, u16), (i16, usize)>,
    mode: PairMode,
) -> Result<Vec<u8>> {
    let mut added = KernPairs::new();
    let Some(data) = gpos_data else {
        for (&(left, right), &(value, _)) in changes {
            added.entry(left).or_default().insert(right, value);
        }
        let lookups = [Written {
            flag: 0,
            mark_set: None,
            parts: mode.subtables(&added)?,
        }];
        let tag = mode.feature_tag();
        let selection = [*b"DFLT", *b"latn"]
            .into_iter()
            .map(|script| {
                (
                    script,
                    (
                        OutLangSys {
                            required: None,
                            features: BTreeMap::from([(tag, BTreeSet::from([0]))]),
                        },
                        BTreeMap::new(),
                    ),
                )
            })
            .collect();
        return write_layout(&selection, &lookups, Table::Gpos);
    };
    let reader = Reader {
        data,
        name: "GPOS",
        allow_variations: false,
    };
    let layout = read_layout_bytes(data, Table::Gpos, false)?;
    let lookups = raw_lookups(&reader)?;
    let feature_tag = mode.feature_tag();
    let feature_lookups = layout
        .features
        .iter()
        .filter(|(tag, _)| *tag == feature_tag)
        .flat_map(|(_, indices)| indices.iter().copied())
        .collect();
    let mut raw = reader.data.to_vec();
    let mut rewrites = BTreeMap::<(u16, usize), KernPairs>::new();
    for (&(left, right), &(value, index)) in changes {
        let (site, class_total) = fixed_edit(
            &layout,
            &lookups,
            &reader,
            &feature_lookups,
            left,
            right,
            mode,
        )
        .map_err(|error| crate::glyphs::batch::at_operation(error, index))?;
        let effective = i16::try_from(i32::from(value) - class_total).map_err(|_| {
            crate::glyphs::batch::at_operation(
                unsupported("The kerning delta exceeds the signed 16-bit range."),
                index,
            )
        })?;
        match site {
            Some(site) => {
                let table = lookups[usize::from(site.lookup)].parts[site.subtable].1;
                let shared = lookups
                    .iter()
                    .flat_map(|lookup| &lookup.parts)
                    .filter(|(_, offset)| *offset == table)
                    .take(2)
                    .count()
                    > 1;
                if let AdvanceField::Fixed(at) = site.advance
                    && !shared
                {
                    raw[at..at + 2].copy_from_slice(&effective.to_be_bytes());
                } else {
                    rewrites
                        .entry((site.lookup, site.subtable))
                        .or_default()
                        .entry(left)
                        .or_default()
                        .insert(right, effective);
                }
            }
            None => {
                added.entry(left).or_default().insert(right, effective);
            }
        }
    }
    let widened = rewrites
        .into_iter()
        .map(|((lookup, part), changes)| {
            let table = lookups[usize::from(lookup)].parts[part].1;
            Ok((
                (lookup, part),
                rewrite_pair_subtable(&reader, table, &changes, mode)?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    if added.is_empty() {
        return if widened.is_empty() {
            Ok(raw)
        } else {
            replace_pair_subtables(&reader, &raw, &lookups, &widened)
        };
    }
    if let Some(at) = reader.offset(0, 6)? {
        for index in 0..usize::from(reader.u16(at)?) {
            let feature = reader.required(at, at + 2 + index * 6 + 4)?;
            if reader.u16(feature)? != 0 {
                return Err(unsupported(
                    "Adding a pair would discard GPOS feature parameters.",
                ));
            }
        }
    }
    append(&raw, &lookups, &layout, &added, &widened, mode)
}

pub(crate) fn edit(
    font: &FontRef<'_>,
    horizontal: &BTreeMap<(u16, u16), (i16, usize)>,
    vertical: &BTreeMap<(u16, u16), (i16, usize)>,
) -> Result<Vec<u8>> {
    let mut gpos = font.table_data(b"GPOS").map(<[u8]>::to_vec);
    if !horizontal.is_empty() {
        gpos = Some(edit_mode(
            gpos.as_deref(),
            horizontal,
            PairMode::Horizontal,
        )?);
    }
    if !vertical.is_empty() {
        gpos = Some(edit_mode(gpos.as_deref(), vertical, PairMode::Vertical)?);
    }
    Ok(gpos.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::super::{SourceLookup, SourceRule, Value, coverage, write_built_gpos};
    use super::*;

    fn subtable() -> SourceSubtable {
        SourceSubtable::PairGlyphs {
            formats: (4, 0),
            sets: vec![(
                1,
                vec![(
                    2,
                    Value {
                        values: [0, 35, -80, 0],
                        ..Default::default()
                    },
                    Value::default(),
                )],
            )],
        }
    }

    fn layout(
        kind: u16,
        subtable: SourceSubtable,
        parts: &[(u16, usize)],
    ) -> (SourceLayout, Vec<Lookup>) {
        let source_lookup = |kind, subtable| SourceLookup {
            kind,
            flag: 0,
            mark_set: None,
            subtables: vec![subtable],
        };
        (
            SourceLayout {
                scripts: BTreeMap::new(),
                features: vec![(*b"kern", vec![0])],
                lookups: vec![
                    source_lookup(kind, subtable),
                    source_lookup(2, self::subtable()),
                ],
            },
            vec![Lookup {
                parts: parts.to_vec(),
                ..Default::default()
            }],
        )
    }

    #[test]
    fn adr0077_i2_class_adjustment_reads_existing_delta_without_rejecting() {
        let class = SourceSubtable::PairClasses {
            formats: (4, 0),
            coverage: vec![1],
            class1: BTreeMap::new(),
            class2: BTreeMap::new(),
            counts: (1, 1),
            records: vec![vec![(
                Value {
                    values: [0, 0, -10, 0],
                    ..Default::default()
                },
                Value::default(),
            )]],
        };
        let (layout, raw) = layout(2, class, &[(2, 0)]);
        let reader = Reader {
            data: &[],
            name: "GPOS",
            allow_variations: false,
        };
        let (site, class_total) = fixed_edit(
            &layout,
            &raw,
            &reader,
            &BTreeSet::from([0]),
            1,
            2,
            PairMode::Horizontal,
        )
        .unwrap();
        assert_eq!(site, None);
        assert_eq!(class_total, -10);
    }

    #[test]
    fn adr0055_i2_a_context_called_pair_cannot_be_edited_as_an_individual_pair() {
        let context = SourceSubtable::Context(vec![SourceRule {
            backtrack: vec![Members::Only(BTreeSet::from([3]))],
            input: vec![Members::Only(BTreeSet::from([1]))],
            lookahead: vec![Members::Only(BTreeSet::from([2]))],
            records: vec![(0, 1)],
        }]);
        let (layout, raw) = layout(8, context, &[(8, 0)]);
        let reader = Reader {
            data: &[],
            name: "GPOS",
            allow_variations: false,
        };
        let kern = BTreeSet::from([0]);
        let error =
            fixed_edit(&layout, &raw, &reader, &kern, 1, 2, PairMode::Horizontal).unwrap_err();
        assert!(error.message.contains("class or contextual"));
        assert_eq!(
            fixed_edit(&layout, &raw, &reader, &kern, 1, 3, PairMode::Horizontal).unwrap(),
            (None, 0)
        );
    }

    #[test]
    fn adr0055_a1_pair_can_gain_a_fixed_x_advance_without_losing_device_values() {
        let device = |words: &[u16]| Some(Obj::new().words(words));
        let advance_device = [12, 12, 1, 0x4000];
        let placement_device = [13, 13, 2, 0xF000];
        let pair_set = Obj::new()
            .u16(2)
            .u16(2)
            .i16(-17)
            .link(device(&advance_device))
            .i16(29)
            .link(device(&placement_device))
            .u16(3)
            .i16(21)
            .link(None)
            .i16(-7)
            .link(None);
        let pair = Obj::new()
            .u16(1)
            .link(Some(coverage([1].into_iter())))
            .words(&[0x42, 0x21, 1])
            .link(Some(pair_set))
            .build()
            .unwrap();
        let gpos = write_built_gpos(&[*b"DFLT"], &vec![(vec![(2, pair)], vec![*b"kern"])]).unwrap();
        let font = crate::compose_ttf::sfnt([0, 1, 0, 0], vec![(*b"GPOS", gpos)]).unwrap();
        let font = FontRef::new(&font).unwrap();
        let edited = edit(
            &font,
            &BTreeMap::from([((1, 2), (-75, 0))]),
            &BTreeMap::new(),
        )
        .unwrap();

        let reader = Reader {
            data: &edited,
            name: "GPOS",
            allow_variations: false,
        };
        let lookups = raw_lookups(&reader).unwrap();
        assert_eq!(lookups[0].parts.len(), 1);
        let table = lookups[0].parts[0].1;
        assert_eq!(
            (
                reader.u16(table + 4).unwrap(),
                reader.u16(table + 6).unwrap()
            ),
            (0x46, 0x21)
        );
        let pairset = reader.required(table, table + 10).unwrap();
        let words = |start: usize, count: usize| {
            (0..count)
                .map(|i| reader.u16(start + 2 * i).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(words(pairset + 2, 3), [2, (-17i16) as u16, (-75i16) as u16]);
        assert_eq!(reader.i16(pairset + 10).unwrap(), 29);
        let first_device = reader.required(pairset, pairset + 8).unwrap();
        let second_device = reader.required(pairset, pairset + 12).unwrap();
        assert_eq!(words(first_device, 4), advance_device);
        assert_eq!(words(second_device, 4), placement_device);
        assert_eq!(words(pairset + 14, 6), [3, 21, 0, 0, (-7i16) as u16, 0]);
    }

    #[test]
    fn adr0055_a1_widened_pairset_keeps_variation_indices_in_both_value_records() {
        let variation = |outer, inner| Some(Obj::new().words(&[outer, inner, 0x8000]));
        let pair_set = Obj::new()
            .words(&[1, 2])
            .link(variation(3, 5))
            .link(variation(7, 11));
        let table = Obj::new()
            .u16(1)
            .link(Some(coverage([1].into_iter())))
            .words(&[0x10, 0x80, 1])
            .link(Some(pair_set))
            .build()
            .unwrap();
        let reader = Reader {
            data: &table,
            name: "GPOS",
            allow_variations: true,
        };
        let changes = BTreeMap::from([(1, BTreeMap::from([(2, 83)]))]);
        let edited = rewrite_pair_subtable(&reader, 0, &changes, PairMode::Horizontal).unwrap();
        let reader = Reader {
            data: &edited,
            ..reader
        };
        let result = super::super::read_subtable(&reader, 2, 0, 0).unwrap();
        let SourceSubtable::PairGlyphs { sets, .. } = result else {
            panic!("expected PairPos format 1");
        };
        let (right, first, second) = &sets[0].1[0];
        assert_eq!(*right, 2);
        assert_eq!(first.values[2], 83);
        assert_eq!(first.variations[0], Some((3, 5)));
        assert_eq!(second.variations[3], Some((7, 11)));
    }
}
