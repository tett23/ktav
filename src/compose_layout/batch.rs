//! Horizontal PairPos editing and provenance for ADR 0055.

use super::{
    FontRef, KernPairs, LangSys, Members, OutLangSys, Reader, Result, Selection, SourceLayout,
    SourceSubtable, Table, Value, Written, kern_subtables, read_gpos, read_layout_mode,
    unsupported, value_size, write_layout,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PairView {
    pub left: u16,
    pub right: u16,
    pub x_advance: i16,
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

/// The location of the first xAdvance field of a particular PairPos record.
fn fixed_offset(r: &Reader<'_>, table: usize, left: u16, right: u16) -> Result<Option<usize>> {
    if r.u16(table)? != 1 {
        return Ok(None);
    }
    let coverage = r.coverage(r.required(table, table + 2)?)?;
    let Some(index) = coverage.iter().position(|glyph| *glyph == left) else {
        return Ok(None);
    };
    let pairset = r.required(table, table + 10 + index * 2)?;
    let left_format = r.u16(table + 4)?;
    let right_format = r.u16(table + 6)?;
    let size = 2 + value_size(left_format) + value_size(right_format);
    for index in 0..usize::from(r.u16(pairset)?) {
        let record = pairset + 2 + index * size;
        if r.u16(record)? == right {
            if left_format & 4 == 0 || left_format & 0x40 != 0 {
                return Err(unsupported(
                    "The source pair has no fixed first xAdvance field.",
                ));
            }
            return Ok(Some(
                record + 2 + 2 * (left_format & 3).count_ones() as usize,
            ));
        }
    }
    Ok(None)
}

fn fixed_edit(
    layout: &SourceLayout,
    raw: &[Lookup],
    r: &Reader<'_>,
    kern: &BTreeSet<u16>,
    left: u16,
    right: u16,
) -> Result<Option<usize>> {
    let mut offset = None;
    for &index in kern {
        let lookup = &layout.lookups[usize::from(index)];
        let lookup_raw = &raw[usize::from(index)];
        for (subtable, &(kind, bytes)) in lookup.subtables.iter().zip(&lookup_raw.parts) {
            if class_covers(subtable, left, right)
                || contextual_pair(layout, subtable, left, right, &mut BTreeSet::new())
            {
                return Err(unsupported(
                    "A class or contextual rule overlaps the requested pair.",
                ));
            }
            if kind != 2 {
                continue;
            }
            if let Some(at) = fixed_offset(r, bytes, left, right)? {
                let shared = layout
                    .features
                    .iter()
                    .any(|(tag, refs)| tag != b"kern" && refs.contains(&index));
                if shared || offset.replace(at).is_some() {
                    return Err(unsupported(
                        "The requested pair is in shared or overlapping lookups.",
                    ));
                }
            }
        }
    }
    Ok(offset)
}

fn selection(layout: &SourceLayout, index: u16) -> Selection {
    let language = |language: &LangSys| {
        let mut lang = super::edit::out_lang(layout, language);
        match &mut lang.required {
            Some((tag, refs)) if tag == b"kern" => refs.push(index),
            _ => {
                lang.features.entry(*b"kern").or_default().insert(index);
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

/// Retains the existing subtable bytes and relative references. The new
/// lookup list forwards to them using extension offsets.
fn append(
    raw: Vec<u8>,
    lookups: &[Lookup],
    layout: &SourceLayout,
    added: &KernPairs,
) -> Result<Vec<u8>> {
    let new = kern_subtables(added)?;
    if layout.scripts.is_empty() {
        return Err(unsupported(
            "The original GPOS has lookups but no script systems.",
        ));
    }
    let limit = || unsupported("The edited GPOS exceeds its size limits.");
    let short = |length| u16::try_from(length).map_err(|_| limit());
    let mut out = write_layout(&selection(layout, short(lookups.len())?), &[], Table::Gpos)?;
    out.truncate(out.len() - 2);
    let list = out.len();
    out.extend(short(lookups.len() + 1)?.to_be_bytes());
    out.resize(out.len() + (lookups.len() + 1) * 2, 0);
    let mut original_links = Vec::new();
    let extra = Lookup {
        flag: 0,
        mark_set: None,
        parts: new
            .iter()
            .enumerate()
            .map(|(index, (kind, _))| (*kind, index))
            .collect(),
    };
    let mut new_links = Vec::new();
    for (index, lookup) in lookups.iter().chain(std::iter::once(&extra)).enumerate() {
        let start = out.len();
        out[list + 2 + 2 * index..list + 4 + 2 * index]
            .copy_from_slice(&short(start - list)?.to_be_bytes());
        out.extend(9u16.to_be_bytes());
        out.extend(lookup.flag.to_be_bytes());
        out.extend(short(lookup.parts.len())?.to_be_bytes());
        let header = 6 + lookup.parts.len() * 2 + usize::from(lookup.mark_set.is_some()) * 2;
        for part in 0..lookup.parts.len() {
            out.extend(short(header + part * 8)?.to_be_bytes());
        }
        if let Some(set) = lookup.mark_set {
            out.extend(set.to_be_bytes());
        }
        let links = if index == lookups.len() {
            &mut new_links
        } else {
            &mut original_links
        };
        for &(kind, target) in &lookup.parts {
            links.push((out.len(), target));
            out.extend(1u16.to_be_bytes());
            out.extend(kind.to_be_bytes());
            out.extend([0; 4]);
        }
    }
    let set_link = |out: &mut [u8], at: usize, target: usize| -> Result<()> {
        let delta = u32::try_from(target - at).map_err(|_| limit())?;
        out[at + 4..at + 8].copy_from_slice(&delta.to_be_bytes());
        Ok(())
    };
    for ((at, _), (_, bytes)) in new_links.into_iter().zip(new) {
        let target = out.len();
        set_link(&mut out, at, target)?;
        out.extend(bytes);
        out.resize(out.len().next_multiple_of(2), 0);
    }
    let original = out.len();
    for (at, target) in original_links {
        set_link(&mut out, at, original + target)?;
    }
    out.extend(raw);
    Ok(out)
}

pub(crate) fn edit(
    font: &FontRef<'_>,
    changes: &BTreeMap<(u16, u16), (i16, usize)>,
) -> Result<Vec<u8>> {
    let mut added = KernPairs::new();
    let Some(reader) = Reader::of(font, b"GPOS", "GPOS") else {
        for (&(left, right), &(value, _)) in changes {
            added.entry(left).or_default().insert(right, value);
        }
        let lookups = [Written {
            flag: 0,
            mark_set: None,
            parts: kern_subtables(&added)?,
        }];
        let selection = [*b"DFLT", *b"latn"]
            .into_iter()
            .map(|tag| {
                (
                    tag,
                    (
                        OutLangSys {
                            required: None,
                            features: BTreeMap::from([(*b"kern", BTreeSet::from([0]))]),
                        },
                        BTreeMap::new(),
                    ),
                )
            })
            .collect();
        return write_layout(&selection, &lookups, Table::Gpos);
    };
    let layout = read_gpos(font)?.ok_or_else(|| reader.malformed())?;
    let lookups = raw_lookups(&reader)?;
    let kern = layout
        .features
        .iter()
        .filter(|(tag, _)| tag == b"kern")
        .flat_map(|(_, indices)| indices.iter().copied())
        .collect();
    let mut raw = reader.data.to_vec();
    for (&(left, right), &(value, index)) in changes {
        match fixed_edit(&layout, &lookups, &reader, &kern, left, right)
            .map_err(|error| crate::glyphs::batch::at_operation(error, index))?
        {
            Some(at) => raw[at..at + 2].copy_from_slice(&value.to_be_bytes()),
            None => {
                added.entry(left).or_default().insert(right, value);
            }
        }
    }
    if added.is_empty() {
        return Ok(raw);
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
    append(raw, &lookups, &layout, &added)
}

#[cfg(test)]
mod tests {
    use super::super::{SourceLookup, SourceRule, Value};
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
    fn adr0055_i2_a_class_adjustment_cannot_be_edited_as_an_individual_pair() {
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
        let error = fixed_edit(&layout, &raw, &reader, &BTreeSet::from([0]), 1, 2).unwrap_err();
        assert!(error.message.contains("class or contextual"));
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
        let error = fixed_edit(&layout, &raw, &reader, &kern, 1, 2).unwrap_err();
        assert!(error.message.contains("class or contextual"));
        assert_eq!(
            fixed_edit(&layout, &raw, &reader, &kern, 1, 3).unwrap(),
            None
        );
    }
}
