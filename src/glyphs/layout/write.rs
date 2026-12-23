//! Writes a resolved GSUB or GPOS (ADR 0086). Every lookup is an extension
//! lookup, and a subtable that overflows its 16-bit offsets is halved.

use super::{Adjustment, Anchors, Attachment, Feature, FeatureVariation, LangSys, Layout, Lookup};
use super::{Context, DEFAULT_LANGUAGE, PairValue, Pairs, Params, Point, Rules};
use crate::compose_emoji::{self, lookup_subtables};
use crate::compose_layout::{Obj, Table, Written, assemble, class_def, coverage};
use crate::glyphs::layout_overflow;
use crate::glyphs::value::{anchor, value_record};
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};

/// The ValueFormat of X_ADVANCE, for values that are all 0.
const X_ADVANCE: u16 = 0x0004;

pub(in crate::glyphs) fn write(layout: &Layout, table: Table) -> Result<Vec<u8>> {
    let systems = || layout.scripts.values().flat_map(BTreeMap::values);
    let features: BTreeSet<&Feature> = systems()
        .flat_map(|system| system.required.iter().chain(&system.features))
        .collect();
    let feature_list = count(features.len())?;
    let indices: BTreeMap<&Feature, u16> = features.iter().copied().zip(0..).collect();
    let lookups = layout
        .lookups
        .iter()
        .map(written)
        .collect::<Result<Vec<_>>>()
        .map_err(layout_overflow)?;
    let feature_list = features.iter().fold(feature_list, |obj, feature| {
        let table = feature_table(feature.params.as_ref(), &feature.lookups);
        obj.tag(&feature.tag.0).link(Some(table))
    });
    let mut script_list = count(layout.scripts.len())?;
    for (script, languages) in &layout.scripts {
        let others = languages
            .iter()
            .filter(|(tag, _)| **tag != DEFAULT_LANGUAGE);
        let default = languages.get(&DEFAULT_LANGUAGE);
        let script_table = others.clone().fold(
            Obj::new()
                .link(default.map(|system| lang_sys(system, &indices)))
                .u16(others.count() as u16),
            |obj, (tag, system)| obj.tag(&tag.0).link(Some(lang_sys(system, &indices))),
        );
        script_list = script_list.tag(&script.0).link(Some(script_table));
    }
    let variations =
        (!layout.variations.is_empty()).then(|| feature_variations(&layout.variations, &indices));
    assemble(
        &script_list,
        &feature_list,
        &lookups,
        variations.as_ref(),
        table,
    )
    .map_err(layout_overflow)
}

fn feature_table(parameters: Option<&Params>, lookups: &BTreeSet<u16>) -> Obj {
    let lookups: Vec<u16> = lookups.iter().copied().collect();
    Obj::new()
        .link(parameters.map(params))
        .u16(lookups.len() as u16)
        .words(&lookups)
}

fn feature_variations(variations: &[FeatureVariation], indices: &BTreeMap<&Feature, u16>) -> Obj {
    let count = variations.len() as u32;
    let header = Obj::new().words(&[1, 0, (count >> 16) as u16, count as u16]);
    variations.iter().fold(header, |obj, variation| {
        let conditions = &variation.conditions;
        let set = conditions.iter().fold(
            Obj::new().u16(conditions.len() as u16),
            |obj, (axis, first, last)| {
                obj.link32(Obj::new().words(&[1, *axis]).i16(*first).i16(*last))
            },
        );
        let header = Obj::new().words(&[1, 0, variation.features.len() as u16]);
        let substitutions = variation
            .features
            .iter()
            .fold(header, |obj, (feature, lookups)| {
                obj.u16(indices[feature])
                    .link32(feature_table(feature.params.as_ref(), lookups))
            });
        obj.link32(set).link32(substitutions)
    })
}

/// A table that starts with a 16-bit count.
fn count(count: usize) -> Result<Obj> {
    u16::try_from(count)
        .map(|count| Obj::new().u16(count))
        .map_err(|_| overflow())
}

fn overflow() -> Error {
    Error::new(
        "layout_overflow",
        "A layout table exceeds its 16-bit offset limits.",
    )
}

fn lang_sys(system: &LangSys, indices: &BTreeMap<&Feature, u16>) -> Obj {
    let features: Vec<u16> = system
        .features
        .iter()
        .map(|feature| indices[feature])
        .collect();
    Obj::new()
        .u16(0)
        .u16(
            system
                .required
                .as_ref()
                .map_or(0xFFFF, |feature| indices[feature]),
        )
        .u16(features.len() as u16)
        .words(&features)
}

fn params(params: &Params) -> Obj {
    match params {
        Params::StylisticSet { label } => Obj::new().words(&[0, *label]),
        Params::CharacterVariant {
            label,
            tooltip,
            sample,
            parameters: (first, named),
            characters,
        } => {
            let header = [
                0,
                *label,
                *tooltip,
                *sample,
                *named,
                *first,
                characters.len() as u16,
            ];
            characters
                .iter()
                .fold(Obj::new().words(&header), |obj, character| {
                    obj.uint24(*character)
                })
        }
        Params::Size(values) => Obj::new().words(values),
    }
}

fn written(lookup: &Lookup) -> Result<Written> {
    Ok(Written {
        flag: lookup.flag,
        mark_set: lookup.mark_set,
        parts: subtables(&lookup.rules)?,
    })
}

type Parts = Vec<(u16, Vec<u8>)>;

/// The subtables of a lookup with their lookup types.
fn subtables(rules: &Rules) -> Result<Parts> {
    use compose_emoji::Lookup;
    let typed = |kind: u16, parts: Vec<Vec<u8>>| -> Parts {
        parts.into_iter().map(|part| (kind, part)).collect()
    };
    match rules {
        Rules::Single(rules) => lookup_subtables(&Lookup::Single(rules.clone())),
        Rules::Multiple(rules) => lookup_subtables(&Lookup::Multiple(rules.clone())),
        Rules::Alternate(rules) => lookup_subtables(&Lookup::Alternate(rules.clone())),
        Rules::Ligature(sets) => lookup_subtables(&Lookup::Ligature(sets.clone())),
        Rules::Reverse(rules) => lookup_subtables(&Lookup::Reverse(rules.clone())),
        Rules::Context(rules) => contexts(rules, 5, context),
        Rules::Chain(rules) => contexts(rules, 6, chain),
        Rules::PositionContext(rules) => contexts(rules, 7, context),
        Rules::PositionChain(rules) => contexts(rules, 8, chain),
        Rules::Adjust(values) => {
            let values: Vec<(u16, Adjustment)> = values.iter().map(|(g, v)| (*g, *v)).collect();
            Ok(typed(1, halved(&values, &adjust)?))
        }
        Rules::Pair(pairs) => Ok(typed(2, pair_parts(pairs)?)),
        Rules::Cursive(anchors) => {
            let anchors: Vec<_> = anchors.iter().map(|(g, a)| (*g, *a)).collect();
            Ok(typed(3, halved(&anchors, &cursive)?))
        }
        Rules::MarkToBase(rules) => Ok(typed(4, attachment_parts(rules, &anchor_matrix)?)),
        Rules::MarkToLigature(rules) => Ok(typed(5, attachment_parts(rules, &ligature_array)?)),
        Rules::MarkToMark(rules) => Ok(typed(6, attachment_parts(rules, &anchor_matrix)?)),
    }
}

/// The bytes of a table of items, in as many parts as its offsets need.
fn halved<T>(items: &[T], table: &dyn Fn(&[T]) -> Obj) -> Result<Vec<Vec<u8>>> {
    if let Some(bytes) = table(items).build() {
        return Ok(vec![bytes]);
    }
    if items.len() < 2 {
        return Err(overflow());
    }
    let (first, second) = items.split_at(items.len() / 2);
    let mut parts = halved(first, table)?;
    parts.extend(halved(second, table)?);
    Ok(parts)
}

/// One format 3 subtable for each rule, in order.
fn contexts(rules: &[Context], kind: u16, table: fn(&Context) -> Obj) -> Result<Parts> {
    rules
        .iter()
        .map(|rule| Ok((kind, table(rule).build().ok_or_else(overflow)?)))
        .collect()
}

fn coverages(obj: Obj, positions: &[BTreeSet<u16>]) -> Obj {
    positions.iter().fold(obj, |obj, glyphs| {
        obj.link(Some(coverage(glyphs.iter().copied())))
    })
}

fn records(obj: Obj, rule: &Context) -> Obj {
    rule.records
        .iter()
        .fold(obj, |obj, (at, lookup)| obj.words(&[*at, *lookup]))
}

fn context(rule: &Context) -> Obj {
    let header = [3, rule.input.len() as u16, rule.records.len() as u16];
    records(coverages(Obj::new().words(&header), &rule.input), rule)
}

fn chain(rule: &Context) -> Obj {
    let obj = [&rule.backtrack, &rule.input, &rule.lookahead]
        .into_iter()
        .fold(Obj::new().u16(3), |obj, positions| {
            coverages(obj.u16(positions.len() as u16), positions)
        });
    records(obj.u16(rule.records.len() as u16), rule)
}

/// The ValueFormat that holds all the values, or X_ADVANCE for zeros.
fn format<'a>(values: impl Iterator<Item = &'a Adjustment>) -> u16 {
    match values.fold(0, |format, value| format | value.format()) {
        0 => X_ADVANCE,
        format => format,
    }
}

/// SinglePos format 2.
fn adjust(values: &[(u16, Adjustment)]) -> Obj {
    let format = format(values.iter().map(|(_, value)| value));
    let obj = Obj::new()
        .u16(2)
        .link(Some(coverage(values.iter().map(|(glyph, _)| *glyph))))
        .u16(format)
        .u16(values.len() as u16);
    values
        .iter()
        .fold(obj, |obj, (_, value)| value_record(obj, format, *value))
}

/// The glyph pairs, then the class pairs, so that a glyph pair wins. Pairs
/// with and without a second value are in different subtables: a shaper
/// passes over the second glyph when the subtable can move it.
fn pair_parts(pairs: &Pairs) -> Result<Vec<Vec<u8>>> {
    let mut parts = Vec::new();
    for seconds in [false, true] {
        let mut sets: BTreeMap<u16, Vec<(u16, PairValue)>> = BTreeMap::new();
        for ((left, right), value) in &pairs.glyphs {
            if (value.1 == Adjustment::default()) != seconds {
                sets.entry(*left).or_default().push((*right, *value));
            }
        }
        let sets: Vec<_> = sets.into_iter().collect();
        if !sets.is_empty() {
            parts.extend(halved(&sets, &|sets| glyph_pairs(sets, seconds))?);
        }
    }
    for seconds in [false, true] {
        let rows: Vec<Row<'_>> = pairs
            .classes
            .iter()
            .filter(|(_, row)| row.keys().any(|value| value.1 != Adjustment::default()) == seconds)
            .collect();
        if !rows.is_empty() {
            parts.extend(halved(&rows, &|rows| class_pairs(rows, seconds))?);
        }
    }
    Ok(parts)
}

fn formats<'a>(values: impl Iterator<Item = &'a PairValue> + Clone, seconds: bool) -> (u16, u16) {
    (
        format(values.clone().map(|(first, _)| first)),
        if seconds {
            format(values.map(|(_, second)| second))
        } else {
            0
        },
    )
}

fn pair_value(obj: Obj, formats: (u16, u16), value: PairValue) -> Obj {
    value_record(value_record(obj, formats.0, value.0), formats.1, value.1)
}

/// PairPos format 1.
fn glyph_pairs(sets: &[(u16, Vec<(u16, PairValue)>)], seconds: bool) -> Obj {
    let values = sets.iter().flat_map(|(_, set)| set.iter().map(|(_, v)| v));
    let formats = formats(values, seconds);
    let obj = Obj::new()
        .u16(1)
        .link(Some(coverage(sets.iter().map(|(left, _)| *left))))
        .words(&[formats.0, formats.1, sets.len() as u16]);
    sets.iter().fold(obj, |obj, (_, set)| {
        let set = set
            .iter()
            .fold(Obj::new().u16(set.len() as u16), |obj, (right, value)| {
                pair_value(obj.u16(*right), formats, *value)
            });
        obj.link(Some(set))
    })
}

/// A first class and the second glyphs of each of its values.
type Row<'a> = (&'a BTreeSet<u16>, &'a BTreeMap<PairValue, BTreeSet<u16>>);

/// PairPos format 2. The first row's glyphs have the class 0, which the
/// coverage limits to them; the second class 0 is every glyph in no pair.
/// The second glyphs with the same value in every row are one class.
fn class_pairs(rows: &[Row<'_>], seconds: bool) -> Obj {
    let mut users: BTreeMap<u16, Vec<PairValue>> = BTreeMap::new();
    let width = rows.len();
    for (index, (_, row)) in rows.iter().enumerate() {
        for (value, rights) in *row {
            for glyph in rights {
                users
                    .entry(*glyph)
                    .or_insert_with(|| vec![PairValue::default(); width])[index] = *value;
            }
        }
    }
    // The glyphs with one column of values are one second class.
    let mut columns: BTreeMap<Vec<PairValue>, u16> = BTreeMap::new();
    let mut class2 = BTreeMap::new();
    for (glyph, column) in users {
        let next = columns.len() as u16 + 1;
        class2.insert(glyph, *columns.entry(column).or_insert(next));
    }
    let mut by_class: Vec<(u16, Vec<PairValue>)> = columns
        .into_iter()
        .map(|(column, class)| (class, column))
        .collect();
    by_class.sort_unstable_by_key(|(class, _)| *class);
    let class1 = rows
        .iter()
        .zip(0u16..)
        .skip(1)
        .flat_map(|((lefts, _), class)| lefts.iter().map(move |glyph| (*glyph, class)))
        .collect();
    let covered: BTreeSet<u16> = rows.iter().flat_map(|(lefts, _)| *lefts).copied().collect();
    let formats = formats(rows.iter().flat_map(|(_, row)| row.keys()), seconds);
    let obj = Obj::new()
        .u16(2)
        .link(Some(coverage(covered.into_iter())))
        .words(&[formats.0, formats.1])
        .link(Some(class_def(&class1)))
        .link(Some(class_def(&class2)))
        .words(&[rows.len() as u16, by_class.len() as u16 + 1]);
    (0..rows.len()).fold(obj, |obj, row| {
        by_class.iter().fold(
            pair_value(obj, formats, PairValue::default()),
            |obj, (_, column)| pair_value(obj, formats, column[row]),
        )
    })
}

/// The entry and the exit of a cursive glyph.
type EntryExit = (Option<Point>, Option<Point>);

fn cursive(records: &[(u16, EntryExit)]) -> Obj {
    let obj = Obj::new()
        .u16(1)
        .link(Some(coverage(records.iter().map(|(glyph, _)| *glyph))))
        .u16(records.len() as u16);
    records.iter().fold(obj, |obj, (_, (entry, exit))| {
        obj.link(entry.as_ref().map(anchor))
            .link(exit.as_ref().map(anchor))
    })
}

/// The BaseArray or Mark2Array of targets.
fn anchor_matrix(targets: &[(u16, &Anchors)]) -> Obj {
    targets
        .iter()
        .flat_map(|(_, anchors)| *anchors)
        .fold(Obj::new().u16(targets.len() as u16), |obj, point| {
            obj.link(point.as_ref().map(anchor))
        })
}

fn ligature_array(targets: &[(u16, &Vec<Anchors>)]) -> Obj {
    targets.iter().fold(
        Obj::new().u16(targets.len() as u16),
        |obj, (_, components)| {
            let attach = components
                .iter()
                .flatten()
                .fold(Obj::new().u16(components.len() as u16), |obj, point| {
                    obj.link(point.as_ref().map(anchor))
                });
            obj.link(Some(attach))
        },
    )
}

type ResolvedMark = (u16, (u16, Point));

/// Makes the array of the anchors of targets.
type TargetArray<'a, T> = &'a dyn Fn(&[(u16, &T)]) -> Obj;

fn attachment_parts<T>(rules: &Attachment<T>, array: TargetArray<'_, T>) -> Result<Vec<Vec<u8>>> {
    let marks: Vec<ResolvedMark> = rules.marks.iter().map(|(g, mark)| (*g, *mark)).collect();
    let targets: Vec<(u16, &T)> = rules.targets.iter().map(|(g, t)| (*g, t)).collect();
    attach(rules.classes, &marks, &targets, array)
}

/// MarkBasePos, MarkLigPos or MarkMarkPos. A table that overflows is halved
/// by its targets, or by its marks when it has more of them.
fn attach<T>(
    classes: u16,
    marks: &[ResolvedMark],
    targets: &[(u16, &T)],
    array: TargetArray<'_, T>,
) -> Result<Vec<Vec<u8>>> {
    let mark_array = marks.iter().fold(
        Obj::new().u16(marks.len() as u16),
        |obj, (_, (class, point))| obj.u16(*class).link(Some(anchor(point))),
    );
    let table = Obj::new()
        .u16(1)
        .link(Some(coverage(marks.iter().map(|(glyph, _)| *glyph))))
        .link(Some(coverage(targets.iter().map(|(glyph, _)| *glyph))))
        .u16(classes)
        .link(Some(mark_array))
        .link(Some(array(targets)));
    if let Some(bytes) = table.build() {
        return Ok(vec![bytes]);
    }
    let by_targets = targets.len() > 1
        && (marks.len() < 2 || targets.len() * usize::from(classes) >= marks.len());
    if !by_targets && marks.len() < 2 {
        return Err(overflow());
    }
    let mut parts;
    if by_targets {
        let (first, second) = targets.split_at(targets.len() / 2);
        parts = attach(classes, marks, first, array)?;
        parts.extend(attach(classes, marks, second, array)?);
    } else {
        let (first, second) = marks.split_at(marks.len() / 2);
        parts = attach(classes, first, targets, array)?;
        parts.extend(attach(classes, second, targets, array)?);
    }
    Ok(parts)
}
