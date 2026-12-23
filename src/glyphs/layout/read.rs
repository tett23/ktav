//! Reads a GSUB or GPOS of this writer back with sofel (ADR 0086). The
//! subtables of a lookup join into the rules that they came from; anything
//! that the writer does not make is an error.

use super::{Anchors, Attachment, Context, Feature, FeatureVariation, LangSys, Layout, Lookup};
use super::{DEFAULT_LANGUAGE, PairValue, Pairs, Params, Point, Reverse, Rules, Tag};
use crate::compose_layout::Table;
use crate::font_data::{Face, coverage_glyphs, sofel};
use crate::glyphs::invalid_output;
use crate::glyphs::value::{read_adjustment, read_anchor};
use crate::{Error, Result};
use sofel::ReadError;
use sofel::gpos::{AnchorMatrix, AnchorResult, MarkArray, PosSubtable};
use sofel::gsub::{GlyphArrays, SubstSubtable};
use sofel::layout::{
    ChainedSequenceContext, ClassDef, Coverage, CoverageArray, FeatureList, GlyphArray,
    LayoutTable, LookupRecords, SequenceContext,
};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::glyphs) fn unreadable(error: ReadError) -> Error {
    invalid_output(format!("The output cannot be read back: {error}"))
}

/// The error of a table that this writer does not make.
pub(in crate::glyphs) fn unexpected() -> Error {
    invalid_output("The output has a layout table of another form.")
}

/// The value of an offset that must not be null.
pub(in crate::glyphs) fn present<T>(table: std::result::Result<Option<T>, ReadError>) -> Result<T> {
    table.map_err(unreadable)?.ok_or_else(unexpected)
}

pub(in crate::glyphs) fn read(face: &Face<'_>, table: Table) -> Result<Option<Layout>> {
    let tag = match table {
        Table::Gsub => b"GSUB",
        Table::Gpos => b"GPOS",
    };
    let Some(data) = face.table_data(tag) else {
        return Ok(None);
    };
    let layout = LayoutTable::new(data).map_err(unreadable)?;
    let features = present(layout.feature_list())?;
    let list = present(layout.lookup_list())?;
    let lookups = (0..list.len())
        .map(|index| {
            let lookup = present(list.lookup(index))?;
            Ok(Lookup {
                flag: lookup.flag(),
                mark_set: lookup.mark_filtering_set(),
                rules: rules(&lookup, table)?,
            })
        })
        .collect::<Result<_>>()?;
    let script_list = present(layout.script_list())?;
    let mut scripts = BTreeMap::new();
    for index in 0..script_list.len() {
        let script = present(script_list.script(index))?;
        let mut languages = BTreeMap::new();
        if let Some(system) = script.default_lang_sys().map_err(unreadable)? {
            languages.insert(DEFAULT_LANGUAGE, lang_sys(&system, &features)?);
        }
        for index in 0..script.num_lang_sys() {
            let system = present(script.lang_sys(index))?;
            let tag = script.lang_sys_tag(index).ok_or_else(unexpected)?;
            languages.insert(Tag(tag.0), lang_sys(&system, &features)?);
        }
        let tag = script_list.tag(index).ok_or_else(unexpected)?;
        scripts.insert(Tag(tag.0), languages);
    }
    Ok(Some(Layout {
        lookups,
        scripts,
        variations: variations(&layout, &features)?,
    }))
}

fn variations(
    layout: &LayoutTable<'_>,
    features: &FeatureList<'_>,
) -> Result<Vec<FeatureVariation>> {
    let Some(table) = layout.feature_variations().map_err(unreadable)? else {
        return Ok(Vec::new());
    };
    (0..table.len())
        .map(|index| {
            let record = table.record(index).ok_or_else(unexpected)?;
            let set = present(record.conditions())?;
            let conditions = (0..set.len())
                .map(|i| {
                    present(set.condition(i))?
                        .axis_range()
                        .ok_or_else(unexpected)
                })
                .collect::<Result<_>>()?;
            let substitutions = present(record.substitutions())?;
            let features = (0..substitutions.len())
                .map(|i| {
                    let record = substitutions.record(i).ok_or_else(unexpected)?;
                    let table = present(record.feature())?;
                    let words = table.as_chunks::<2>().0;
                    let mut words = words.iter().map(|word| u16::from_be_bytes(*word)).skip(1);
                    let count = usize::from(words.next().ok_or_else(unexpected)?);
                    let lookups = words.take(count).collect();
                    Ok((feature(features, record.feature_index())?, lookups))
                })
                .collect::<Result<_>>()?;
            Ok(FeatureVariation {
                conditions,
                features,
            })
        })
        .collect()
}

fn lang_sys(system: &sofel::layout::LangSys<'_>, features: &FeatureList<'_>) -> Result<LangSys> {
    let required = match system.required_feature_index() {
        0xFFFF => None,
        index => Some(feature(features, index)?),
    };
    let features = (0..system.num_features())
        .map(|i| {
            let index = system.feature_index(i).ok_or_else(unexpected)?;
            feature(features, index)
        })
        .collect::<Result<_>>()?;
    Ok(LangSys { required, features })
}

fn feature(features: &FeatureList<'_>, index: u16) -> Result<Feature> {
    let index = usize::from(index);
    let feature = present(features.feature(index))?;
    let tag = Tag(features.tag(index).ok_or_else(unexpected)?.0);
    let lookups = (0..feature.num_lookups())
        .map(|i| feature.lookup_index(i).ok_or_else(unexpected))
        .collect::<Result<_>>()?;
    let params = match usize::from(feature.feature_params_offset()) {
        0 => None,
        offset => Some(
            feature
                .data()
                .get(offset..)
                .and_then(|data| params(tag, data))
                .ok_or_else(unexpected)?,
        ),
    };
    Ok(Feature {
        tag,
        lookups,
        params,
    })
}

fn params(tag: Tag, data: &[u8]) -> Option<Params> {
    let word = |index: usize| {
        let bytes = data.get(2 * index..2 * index + 2)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    };
    match &tag.0 {
        b"size" => Some(Params::Size([
            word(0)?,
            word(1)?,
            word(2)?,
            word(3)?,
            word(4)?,
        ])),
        [b's', b's', ..] if word(0)? == 0 => Some(Params::StylisticSet { label: word(1)? }),
        [b'c', b'v', ..] if word(0)? == 0 => Some(Params::CharacterVariant {
            label: word(1)?,
            tooltip: word(2)?,
            sample: word(3)?,
            parameters: (word(5)?, word(4)?),
            characters: data
                .get(14..14 + 3 * usize::from(word(6)?))?
                .as_chunks::<3>()
                .0
                .iter()
                .map(|[a, b, c]| u32::from_be_bytes([0, *a, *b, *c]))
                .collect(),
        }),
        _ => None,
    }
}

/// Adds an entry that a former subtable must not contradict.
fn join<K: Ord, V: PartialEq>(map: &mut BTreeMap<K, V>, key: K, value: V) -> Result<()> {
    match map.get(&key) {
        Some(former) if *former != value => Err(unexpected()),
        Some(_) => Ok(()),
        None => {
            map.insert(key, value);
            Ok(())
        }
    }
}

/// Adds the entries of a subtable to the rules of its lookup, which are
/// empty before the first subtable.
macro_rules! entries {
    ($rules:expr, $kind:ident) => {
        match $rules.get_or_insert_with(|| Rules::$kind(Default::default())) {
            Rules::$kind(entries) => entries,
            _ => return Err(unexpected()),
        }
    };
}

fn rules(lookup: &sofel::layout::Lookup<'_>, table: Table) -> Result<Rules> {
    let mut rules = None;
    for index in 0..lookup.num_subtables() {
        match table {
            Table::Gsub => {
                let subtable = sofel::gsub::subtable(lookup, index).map_err(unreadable)?;
                substitution(&mut rules, subtable)?;
            }
            Table::Gpos => {
                let subtable = sofel::gpos::subtable(lookup, index).map_err(unreadable)?;
                position(&mut rules, subtable)?;
            }
        }
    }
    rules.ok_or_else(unexpected)
}

fn glyph_list(array: &GlyphArray<'_>) -> Vec<u16> {
    array.iter().map(|glyph| glyph as u16).collect()
}

fn substitution(rules: &mut Option<Rules>, subtable: SubstSubtable<'_>) -> Result<()> {
    match subtable {
        SubstSubtable::SingleList {
            coverage,
            substitutes,
        } => {
            let entries = entries!(rules, Single);
            for (from, to) in paired(&coverage, glyph_list(&substitutes))? {
                join(entries, from, to)?;
            }
        }
        SubstSubtable::Multiple {
            coverage,
            sequences,
        } => {
            let entries = entries!(rules, Multiple);
            for (from, to) in paired(&coverage, arrays(&sequences)?)? {
                join(entries, from, to)?;
            }
        }
        SubstSubtable::Alternate {
            coverage,
            alternate_sets,
        } => {
            let entries = entries!(rules, Alternate);
            for (from, to) in paired(&coverage, arrays(&alternate_sets)?)? {
                join(entries, from, to)?;
            }
        }
        SubstSubtable::Ligature {
            coverage,
            ligature_sets,
        } => {
            let entries = entries!(rules, Ligature);
            let sets = (0..ligature_sets.len())
                .map(|i| {
                    let set = present(ligature_sets.get(i))?;
                    (0..set.len())
                        .map(|i| {
                            let ligature = present(set.get(i))?;
                            Ok((glyph_list(&ligature.components), ligature.glyph.0 as u16))
                        })
                        .collect()
                })
                .collect::<Result<Vec<_>>>()?;
            for (first, set) in paired(&coverage, sets)? {
                join(entries, first, set)?;
            }
        }
        SubstSubtable::Context(rule) => entries!(rules, Context).push(context(&rule)?),
        SubstSubtable::ChainContext(rule) => entries!(rules, Chain).push(chain(&rule)?),
        SubstSubtable::ReverseChainSingle {
            coverage,
            backtrack,
            lookahead,
            substitutes,
        } => {
            let singles = paired(&coverage, glyph_list(&substitutes))?;
            entries!(rules, Reverse).push(Reverse {
                backtrack: positions(&backtrack)?,
                lookahead: positions(&lookahead)?,
                rules: singles.collect(),
            });
        }
        SubstSubtable::SingleDelta { .. } => return Err(unexpected()),
    }
    Ok(())
}

/// The covered glyphs with their values, which must be as many.
fn paired<T>(coverage: &Coverage<'_>, values: Vec<T>) -> Result<impl Iterator<Item = (u16, T)>> {
    let glyphs = coverage_glyphs(coverage);
    if glyphs.len() == values.len() {
        Ok(glyphs.into_iter().zip(values))
    } else {
        Err(unexpected())
    }
}

fn arrays(arrays: &GlyphArrays<'_>) -> Result<Vec<Vec<u16>>> {
    (0..arrays.len())
        .map(|i| present(arrays.get(i)).map(|array| glyph_list(&array)))
        .collect()
}

fn positions(coverages: &CoverageArray<'_>) -> Result<Vec<BTreeSet<u16>>> {
    (0..coverages.len())
        .map(|i| present(coverages.get(i)).map(|c| coverage_glyphs(&c).into_iter().collect()))
        .collect()
}

fn records(lookups: &LookupRecords<'_>) -> Vec<(u16, u16)> {
    lookups
        .iter()
        .map(|record| (record.sequence_index, record.lookup_index))
        .collect()
}

fn context(rule: &SequenceContext<'_>) -> Result<Context> {
    match rule {
        SequenceContext::Coverages { coverages, lookups } => Ok(Context {
            input: positions(coverages)?,
            records: records(lookups),
            ..Context::default()
        }),
        _ => Err(unexpected()),
    }
}

fn chain(rule: &ChainedSequenceContext<'_>) -> Result<Context> {
    match rule {
        ChainedSequenceContext::Coverages {
            backtrack,
            input,
            lookahead,
            lookups,
        } => Ok(Context {
            backtrack: positions(backtrack)?,
            input: positions(input)?,
            lookahead: positions(lookahead)?,
            records: records(lookups),
        }),
        _ => Err(unexpected()),
    }
}

fn position(rules: &mut Option<Rules>, subtable: PosSubtable<'_>) -> Result<()> {
    match subtable {
        PosSubtable::SingleArray { coverage, values } => {
            let entries = entries!(rules, Adjust);
            let values = (0..values.len())
                .map(|i| read_adjustment(&values.get(i).ok_or_else(unexpected)?))
                .collect::<Result<_>>()?;
            for (glyph, value) in paired(&coverage, values)? {
                join(entries, glyph, value)?;
            }
        }
        PosSubtable::PairGlyphs {
            coverage,
            pair_sets,
            ..
        } => {
            let Pairs { glyphs, .. } = entries!(rules, Pair);
            let sets = (0..pair_sets.len())
                .map(|i| present(pair_sets.get(i)))
                .collect::<Result<_>>()?;
            for (left, set) in paired(&coverage, sets)? {
                for i in 0..set.len() {
                    let (right, first, second) = set.record(i).ok_or_else(unexpected)?;
                    let value = (read_adjustment(&first)?, read_adjustment(&second)?);
                    join(glyphs, (left, right.0 as u16), value)?;
                }
            }
        }
        PosSubtable::PairClasses {
            coverage,
            class_def1,
            class_def2,
            class1_count,
            class2_count,
            values,
            ..
        } => {
            let Pairs { classes, .. } = entries!(rules, Pair);
            let mut lefts: BTreeMap<u16, BTreeSet<u16>> = BTreeMap::new();
            for glyph in coverage_glyphs(&coverage) {
                let class = class_def1.get(sofel::GlyphId(u32::from(glyph))) as u16;
                lefts.entry(class).or_default().insert(glyph);
            }
            let rights = class_members(&class_def2);
            for class1 in 0..class1_count {
                let mut row = BTreeMap::new();
                for class2 in 0..class2_count {
                    let (first, second) = values.get(class1, class2).ok_or_else(unexpected)?;
                    let value = (read_adjustment(&first)?, read_adjustment(&second)?);
                    if value == PairValue::default() {
                        continue;
                    }
                    let glyphs = rights.get(&class2).ok_or_else(unexpected)?;
                    row.entry(value)
                        .or_insert_with(BTreeSet::new)
                        .extend(glyphs);
                }
                let left = lefts.remove(&class1).ok_or_else(unexpected)?;
                if classes.insert(left, row).is_some() {
                    return Err(unexpected());
                }
            }
        }
        PosSubtable::Cursive {
            coverage,
            entry_exits,
        } => {
            let entries = entries!(rules, Cursive);
            let anchors = (0..entry_exits.len())
                .map(|i| {
                    let (entry, exit) = entry_exits.get(i).ok_or_else(unexpected)?;
                    Ok((point(entry)?, point(exit)?))
                })
                .collect::<Result<_>>()?;
            for (glyph, anchors) in paired(&coverage, anchors)? {
                join(entries, glyph, anchors)?;
            }
        }
        PosSubtable::MarkBase {
            mark_coverage,
            base_coverage,
            class_count,
            marks,
            bases,
        } => attach(
            entries!(rules, MarkToBase),
            class_count,
            marks_of(&mark_coverage, &marks)?,
            paired(&base_coverage, matrix(&bases)?)?,
        )?,
        PosSubtable::MarkMark {
            mark1_coverage,
            mark2_coverage,
            class_count,
            marks,
            mark2s,
        } => attach(
            entries!(rules, MarkToMark),
            class_count,
            marks_of(&mark1_coverage, &marks)?,
            paired(&mark2_coverage, matrix(&mark2s)?)?,
        )?,
        PosSubtable::MarkLig {
            mark_coverage,
            ligature_coverage,
            class_count,
            marks,
            ligatures,
        } => {
            let ligatures = (0..ligatures.len())
                .map(|i| matrix(&present(ligatures.get(i))?))
                .collect::<Result<_>>()?;
            attach(
                entries!(rules, MarkToLigature),
                class_count,
                marks_of(&mark_coverage, &marks)?,
                paired(&ligature_coverage, ligatures)?,
            )?;
        }
        PosSubtable::Context(rule) => entries!(rules, PositionContext).push(context(&rule)?),
        PosSubtable::ChainContext(rule) => entries!(rules, PositionChain).push(chain(&rule)?),
        PosSubtable::Single { .. } => return Err(unexpected()),
    }
    Ok(())
}

/// The glyphs of each class but 0.
pub(in crate::glyphs) fn class_members(table: &ClassDef<'_>) -> BTreeMap<u16, BTreeSet<u16>> {
    let mut members: BTreeMap<u16, BTreeSet<u16>> = BTreeMap::new();
    for (first, last, class) in (0..table.num_records()).filter_map(|i| table.range(i)) {
        members
            .entry(class as u16)
            .or_default()
            .extend(first.0 as u16..=last.0 as u16);
    }
    members
}

fn point(anchor: AnchorResult<'_>) -> Result<Option<Point>> {
    anchor
        .map_err(unreadable)?
        .map(|anchor| read_anchor(&anchor))
        .transpose()
}

fn matrix(matrix: &AnchorMatrix<'_>) -> Result<Vec<Anchors>> {
    (0..matrix.rows())
        .map(|row| {
            (0..matrix.cols())
                .map(|class| point(matrix.get(row, class)))
                .collect()
        })
        .collect()
}

type Marks = Vec<(u16, (u16, Point))>;

fn marks_of(coverage: &Coverage<'_>, marks: &MarkArray<'_>) -> Result<Marks> {
    let records = (0..marks.len())
        .map(|i| {
            let (class, anchor) = marks.get(i).ok_or_else(unexpected)?;
            Ok((class, point(anchor)?.ok_or_else(unexpected)?))
        })
        .collect::<Result<_>>()?;
    Ok(paired(coverage, records)?.collect())
}

fn attach<T: PartialEq>(
    rules: &mut Attachment<T>,
    classes: u16,
    marks: Marks,
    targets: impl Iterator<Item = (u16, T)>,
) -> Result<()> {
    if rules.classes != 0 && rules.classes != classes {
        return Err(unexpected());
    }
    rules.classes = classes;
    for (glyph, mark) in marks {
        join(&mut rules.marks, glyph, mark)?;
    }
    for (glyph, target) in targets {
        join(&mut rules.targets, glyph, target)?;
    }
    Ok(())
}
