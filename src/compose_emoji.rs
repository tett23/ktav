//! The emoji face's variation sequences and `ccmp` substitutions (ADR 0031).

use crate::font_data::{
    Face as FontRef, FontError, GlyphId, coverage_glyphs, non_null,
    sofel::{
        ReadError,
        gsub::{self, SubstSubtable},
        layout::{
            ChainedSequenceContext, ClassDef, Coverage, CoverageArray, GlyphArray, LayoutTable,
            Lookup as LayoutLookup, LookupRecords, SequenceContext,
        },
    },
};
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};

const VS15: u32 = 0xFE0E;
const VS16: u32 = 0xFE0F;

/// Refuses format 14 records that the output cannot carry: non-default
/// records, and records of selectors other than U+FE0E and U+FE0F.
#[cfg(test)]
pub(crate) fn check_variation_sequences(font: &FontRef<'_>) -> Result<()> {
    validate_variation_sequences(font).map_err(|issue| match issue {
        VariationIssue::Read(error) => read_error(error),
        VariationIssue::Unsupported(message) => unsupported(message),
    })
}

pub(crate) enum VariationIssue {
    Read(FontError),
    Unsupported(String),
}

pub(crate) fn validate_variation_sequences(
    font: &FontRef<'_>,
) -> std::result::Result<(), VariationIssue> {
    let cmap = font.cmap().map_err(VariationIssue::Read)?;
    for record in cmap.records() {
        let table = record.subtable().map_err(VariationIssue::Read)?;
        if table.format() != 14 {
            continue;
        }
        for selector in table.variation_selectors().map_err(VariationIssue::Read)? {
            let value = selector.selector;
            if let Some((character, _)) =
                selector.mappings.as_ref().and_then(|mapped| mapped.first())
            {
                return Err(VariationIssue::Unsupported(format!(
                    "Cannot carry the non-default variation sequence U+{character:04X} U+{value:04X} of the emoji face."
                )));
            }
            if value != VS15 && value != VS16 {
                let first = selector
                    .defaults
                    .as_ref()
                    .and_then(|defaults| defaults.first().copied());
                return Err(VariationIssue::Unsupported(match first {
                    Some(character) => format!(
                        "Cannot carry the variation sequence U+{character:04X} U+{value:04X} of the emoji face."
                    ),
                    None => format!(
                        "Cannot carry variation sequences with U+{value:04X} of the emoji face."
                    ),
                }));
            }
        }
    }
    Ok(())
}

/// Glyphs of one position of a contextual rule before it meets the emoji glyphs.
#[derive(Clone, Debug)]
enum Members {
    Only(BTreeSet<u16>),
    Except(BTreeSet<u16>),
}

impl Members {
    fn within(&self, set: &BTreeSet<u16>) -> BTreeSet<u16> {
        match self {
            Self::Only(glyphs) => glyphs.intersection(set).copied().collect(),
            Self::Except(glyphs) => set.difference(glyphs).copied().collect(),
        }
    }
}

#[derive(Clone, Debug)]
struct SourceRule {
    backtrack: Vec<Members>,
    input: Vec<Members>,
    lookahead: Vec<Members>,
    records: Vec<(u16, u16)>,
}

#[derive(Clone, Debug)]
enum SourceLookup {
    Single(BTreeMap<u16, u16>),
    Multiple(BTreeMap<u16, Vec<u16>>),
    Ligature(BTreeMap<u16, Vec<(Vec<u16>, u16)>>),
    Context(Vec<SourceRule>),
}

/// A chained rule with glyph sets in each position, closest backtrack first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ContextRule {
    pub(crate) backtrack: Vec<BTreeSet<u16>>,
    pub(crate) input: Vec<BTreeSet<u16>>,
    pub(crate) lookahead: Vec<BTreeSet<u16>>,
    pub(crate) records: Vec<(u16, u16)>,
}

/// The ligatures of one first glyph: the other components and the ligature.
type LigatureSet = Vec<(Vec<u16>, u16)>;

/// A reverse chained single substitution with glyph sets in each context
/// position, closest backtrack first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReverseRule {
    pub(crate) backtrack: Vec<BTreeSet<u16>>,
    pub(crate) lookahead: Vec<BTreeSet<u16>>,
    pub(crate) rules: BTreeMap<u16, u16>,
}

/// An output lookup. Every rule refers to output glyphs and lookups.
#[derive(Clone, Debug)]
pub(crate) enum Lookup {
    Single(BTreeMap<u16, u16>),
    Multiple(BTreeMap<u16, Vec<u16>>),
    Alternate(BTreeMap<u16, Vec<u16>>),
    Ligature(BTreeMap<u16, Vec<(Vec<u16>, u16)>>),
    Context(Vec<ContextRule>),
    Reverse(Vec<ReverseRule>),
}

/// The `ccmp` lookups of the emoji face and the lookups they call.
#[derive(Debug, Default)]
pub(crate) struct EmojiLayout {
    lookups: BTreeMap<u16, SourceLookup>,
    feature: BTreeSet<u16>,
}

impl EmojiLayout {
    pub(crate) fn read(font: &FontRef<'_>) -> Result<Self> {
        let Some(data) = font.table_data(b"GSUB") else {
            return Ok(Self::default());
        };
        let bad = |error: ReadError| unsupported(format!("Cannot preserve GSUB: {error}"));
        let gsub = LayoutTable::new(data).map_err(bad)?;
        if gsub
            .feature_variations_offset()
            .is_some_and(|offset| offset != 0)
        {
            return Err(unsupported("Cannot preserve GSUB feature variations."));
        }
        let features = gsub.feature_list().and_then(non_null).map_err(bad)?;
        let mut feature = BTreeSet::new();
        for index in 0..features.len() {
            let tag = features
                .tag(index)
                .ok_or(ReadError::OutOfBounds)
                .map_err(bad)?;
            match &tag.0 {
                b"ccmp" => {
                    let record = features.feature(index).and_then(non_null).map_err(bad)?;
                    feature
                        .extend((0..record.num_lookups()).filter_map(|i| record.lookup_index(i)));
                }
                b"vert" | b"vrt2" => {}
                _ => {
                    return Err(unsupported(format!(
                        "Cannot preserve GSUB feature {}.",
                        crate::font_data::tag_text(&tag.0)
                    )));
                }
            }
        }
        let list = gsub.lookup_list().and_then(non_null).map_err(bad)?;
        let mut lookups = BTreeMap::new();
        let mut pending: Vec<u16> = feature.iter().copied().collect();
        while let Some(index) = pending.pop() {
            if lookups.contains_key(&index) {
                continue;
            }
            let lookup = list
                .lookup(usize::from(index))
                .and_then(non_null)
                .map_err(bad)?;
            let flag = lookup.flag();
            if flag != 0 {
                return Err(unsupported(format!(
                    "Cannot preserve GSUB lookup flag 0x{flag:04X} of ccmp lookup {index}."
                )));
            }
            let parsed = read_lookup(&lookup, index)?;
            if let SourceLookup::Context(rules) = &parsed {
                pending.extend(
                    rules
                        .iter()
                        .flat_map(|rule| rule.records.iter().map(|r| r.1)),
                );
            }
            lookups.insert(index, parsed);
        }
        Ok(Self { lookups, feature })
    }

    /// Adds the outputs of single, multiple and ligature rules whose inputs
    /// are all in the set, until the set stops growing.
    pub(crate) fn closure(&self, initial: BTreeSet<u16>) -> BTreeSet<u16> {
        let step = |set: &BTreeSet<u16>| -> BTreeSet<u16> {
            self.lookups
                .values()
                .flat_map(|lookup| -> Vec<u16> {
                    match lookup {
                        SourceLookup::Single(rules) => rules
                            .iter()
                            .filter(|(from, _)| set.contains(from))
                            .map(|(_, to)| *to)
                            .collect(),
                        SourceLookup::Multiple(rules) => rules
                            .iter()
                            .filter(|(from, _)| set.contains(from))
                            .flat_map(|(_, to)| to.iter().copied())
                            .collect(),
                        SourceLookup::Ligature(rules) => rules
                            .iter()
                            .filter(|(first, _)| set.contains(first))
                            .flat_map(|(_, entries)| entries)
                            .filter(|(rest, _)| rest.iter().all(|glyph| set.contains(glyph)))
                            .map(|(_, ligature)| *ligature)
                            .collect(),
                        SourceLookup::Context(_) => Vec::new(),
                    }
                })
                .chain(set.iter().copied())
                .collect()
        };
        let mut set = initial;
        loop {
            let next = step(&set);
            if next.len() == set.len() {
                return set;
            }
            set = next;
        }
    }

    /// The lookup type, inputs and outputs of each single, multiple and
    /// ligature rule, for the synthesized glyph classes (ADR 0035).
    pub(crate) fn rules(&self) -> Vec<(u16, Vec<u16>, Vec<u16>)> {
        self.lookups
            .values()
            .flat_map(|lookup| -> Vec<(u16, Vec<u16>, Vec<u16>)> {
                match lookup {
                    SourceLookup::Single(rules) => rules
                        .iter()
                        .map(|(from, to)| (1, vec![*from], vec![*to]))
                        .collect(),
                    SourceLookup::Multiple(rules) => rules
                        .iter()
                        .map(|(from, to)| (2, vec![*from], to.clone()))
                        .collect(),
                    SourceLookup::Ligature(rules) => rules
                        .iter()
                        .flat_map(|(first, entries)| {
                            entries.iter().map(|(rest, ligature)| {
                                (
                                    4,
                                    std::iter::once(*first)
                                        .chain(rest.iter().copied())
                                        .collect(),
                                    vec![*ligature],
                                )
                            })
                        })
                        .collect(),
                    SourceLookup::Context(_) => Vec::new(),
                }
            })
            .collect()
    }

    /// The kept rules of the lookups, renumbered from `first` in source
    /// order, and the renumbered `ccmp` lookups. `glyphs` maps every glyph
    /// of the closure to its output glyph.
    pub(crate) fn output(
        &self,
        glyphs: &BTreeMap<u16, u16>,
        first: u16,
    ) -> (Vec<Lookup>, Vec<u16>) {
        let indices: BTreeMap<u16, u16> = self
            .lookups
            .keys()
            .zip(first..)
            .map(|(&source, output)| (source, output))
            .collect();
        let has = |glyph: &u16| glyphs.contains_key(glyph);
        let set: BTreeSet<u16> = glyphs.keys().copied().collect();
        let lookups = self
            .lookups
            .values()
            .map(|lookup| match lookup {
                SourceLookup::Single(rules) => Lookup::Single(
                    rules
                        .iter()
                        .filter(|(from, to)| has(from) && has(to))
                        .map(|(from, to)| (glyphs[from], glyphs[to]))
                        .collect(),
                ),
                SourceLookup::Multiple(rules) => Lookup::Multiple(
                    rules
                        .iter()
                        .filter(|(from, to)| has(from) && to.iter().all(has))
                        .map(|(from, to)| (glyphs[from], to.iter().map(|g| glyphs[g]).collect()))
                        .collect(),
                ),
                SourceLookup::Ligature(rules) => Lookup::Ligature(
                    rules
                        .iter()
                        .filter(|(first, _)| has(first))
                        .map(|(first, entries)| {
                            (
                                glyphs[first],
                                entries
                                    .iter()
                                    .filter(|(rest, ligature)| {
                                        rest.iter().all(has) && has(ligature)
                                    })
                                    .map(|(rest, ligature)| {
                                        (rest.iter().map(|g| glyphs[g]).collect(), glyphs[ligature])
                                    })
                                    .collect::<Vec<_>>(),
                            )
                        })
                        .filter(|(_, entries)| !entries.is_empty())
                        .collect(),
                ),
                SourceLookup::Context(rules) => Lookup::Context(
                    rules
                        .iter()
                        .filter_map(|rule| {
                            let positions = |members: &[Members]| -> Option<Vec<BTreeSet<u16>>> {
                                members
                                    .iter()
                                    .map(|members| {
                                        let kept: BTreeSet<u16> = members
                                            .within(&set)
                                            .iter()
                                            .map(|g| glyphs[g])
                                            .collect();
                                        (!kept.is_empty()).then_some(kept)
                                    })
                                    .collect()
                            };
                            Some(ContextRule {
                                backtrack: positions(&rule.backtrack)?,
                                input: positions(&rule.input)?,
                                lookahead: positions(&rule.lookahead)?,
                                records: rule
                                    .records
                                    .iter()
                                    .map(|&(sequence, lookup)| (sequence, indices[&lookup]))
                                    .collect(),
                            })
                        })
                        .collect(),
                ),
            })
            .collect();
        let feature = self.feature.iter().map(|index| indices[index]).collect();
        (lookups, feature)
    }
}

fn read_lookup(lookup: &LayoutLookup<'_>, index: u16) -> Result<SourceLookup> {
    let bad = |error: ReadError| unsupported(format!("Cannot preserve GSUB: {error}"));
    let wrong_type = |kind: u16| {
        unsupported(format!(
            "Cannot preserve GSUB lookup type {kind} of ccmp lookup {index}."
        ))
    };
    let wrong_format = || {
        unsupported(format!(
            "Cannot preserve a GSUB subtable format of ccmp lookup {index}."
        ))
    };
    let count = lookup.num_subtables();
    let kind = match lookup.lookup_type() {
        gsub::EXTENSION if count == 0 => return Ok(SourceLookup::Context(Vec::new())),
        gsub::EXTENSION => gsub::effective_type(lookup),
        kind => kind,
    };
    match kind {
        gsub::ALTERNATE => return Err(wrong_type(3)),
        gsub::REVERSE_CHAIN_SINGLE => return Err(wrong_type(8)),
        gsub::SINGLE | gsub::MULTIPLE | gsub::LIGATURE | gsub::CONTEXT | gsub::CHAIN_CONTEXT => {}
        _ => return Err(bad(ReadError::InvalidValue)),
    }
    let subtables = (0..count)
        .map(|i| {
            let data = subtable_bytes(lookup, i).map_err(bad)?;
            check_context_offsets(kind, data).map_err(bad)?;
            let table = gsub::subtable(lookup, i).map_err(bad)?;
            Ok((format_of(data), table))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(match kind {
        gsub::SINGLE => {
            let mut rules = BTreeMap::new();
            for (_, table) in subtables {
                match table {
                    SubstSubtable::SingleDelta {
                        coverage,
                        delta,
                        mask: 0xFFFF,
                    } => {
                        for glyph in coverage_glyphs(&coverage) {
                            rules
                                .entry(glyph)
                                .or_insert(glyph.wrapping_add(delta as u16));
                        }
                    }
                    SubstSubtable::SingleList {
                        coverage,
                        substitutes,
                    } if substitutes.width() == 2 => {
                        let coverage = coverage_glyphs(&coverage);
                        if coverage.len() != substitutes.len() {
                            return Err(unsupported("Invalid GSUB coverage size."));
                        }
                        for (glyph, output) in coverage.into_iter().zip(substitutes.iter()) {
                            rules.entry(glyph).or_insert(output as u16);
                        }
                    }
                    _ => return Err(wrong_format()),
                }
            }
            SourceLookup::Single(rules)
        }
        gsub::MULTIPLE => {
            let mut rules = BTreeMap::new();
            for (format, table) in subtables {
                let SubstSubtable::Multiple {
                    coverage,
                    sequences,
                } = table
                else {
                    return Err(wrong_format());
                };
                if format != 1 {
                    return Err(wrong_format());
                }
                for (i, glyph) in coverage_glyphs(&coverage)
                    .into_iter()
                    .enumerate()
                    .take(sequences.len())
                {
                    let sequence = sequences.get(i).and_then(non_null).map_err(bad)?;
                    rules
                        .entry(glyph)
                        .or_insert_with(|| glyphs(&sequence).collect());
                }
            }
            SourceLookup::Multiple(rules)
        }
        gsub::LIGATURE => {
            let mut rules: BTreeMap<u16, Vec<(Vec<u16>, u16)>> = BTreeMap::new();
            for (format, table) in subtables {
                let SubstSubtable::Ligature {
                    coverage,
                    ligature_sets,
                } = table
                else {
                    return Err(wrong_format());
                };
                if format != 1 {
                    return Err(wrong_format());
                }
                for (i, glyph) in coverage_glyphs(&coverage)
                    .into_iter()
                    .enumerate()
                    .take(ligature_sets.len())
                {
                    let entries = rules.entry(glyph).or_default();
                    let set = ligature_sets.get(i).and_then(non_null).map_err(bad)?;
                    for j in 0..set.len() {
                        let ligature = set.get(j).and_then(non_null).map_err(bad)?;
                        entries.push((
                            glyphs(&ligature.components).collect(),
                            ligature.glyph.0 as u16,
                        ));
                    }
                }
            }
            SourceLookup::Ligature(rules)
        }
        gsub::CONTEXT => SourceLookup::Context(
            subtables
                .into_iter()
                .map(|(format, table)| match table {
                    SubstSubtable::Context(table) if format <= 3 => read_context(table),
                    _ => Err(wrong_format()),
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect(),
        ),
        _ => SourceLookup::Context(
            subtables
                .into_iter()
                .map(|(format, table)| match table {
                    SubstSubtable::ChainContext(table) if format <= 3 => read_chain(table),
                    _ => Err(wrong_format()),
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect(),
        ),
    })
}

/// Rejects a null or unreadable Coverage or ClassDef offset in a
/// context (format 1 and 2) or chained context (format 1 and 2) subtable.
/// sofel reads those as empty tables; ktav keeps them errors (ADR 0040 I3).
pub(crate) fn check_context_offsets(kind: u16, data: &[u8]) -> std::result::Result<(), ReadError> {
    let fields: &[(usize, bool)] = match (kind, format_of(data)) {
        (gsub::CONTEXT | gsub::CHAIN_CONTEXT, 1) => &[(2, true)],
        (gsub::CONTEXT, 2) => &[(2, true), (4, false)],
        (gsub::CHAIN_CONTEXT, 2) => &[(2, true), (4, false), (6, false), (8, false)],
        _ => &[],
    };
    fields.iter().try_for_each(|&(at, coverage)| {
        let offset = data
            .get(at..at + 2)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
            .ok_or(ReadError::Truncated {
                needed: at + 2,
                available: data.len(),
            })?;
        let table = match offset {
            0 => None,
            offset => data.get(offset..),
        }
        .ok_or(ReadError::OutOfBounds)?;
        match format_of(table) {
            1 | 2 if coverage => Coverage::new(table).map(|_| ()),
            1 | 2 => ClassDef::new(table).map(|_| ()),
            format => Err(ReadError::UnknownFormat(format)),
        }
    })
}

/// The bytes of subtable `i`, after an extension.
fn subtable_bytes<'a>(
    lookup: &LayoutLookup<'a>,
    i: usize,
) -> std::result::Result<&'a [u8], ReadError> {
    let data = lookup.subtable_data(i).ok_or(ReadError::OutOfBounds)?;
    if lookup.lookup_type() != gsub::EXTENSION {
        return Ok(data);
    }
    let offset = data
        .get(4..8)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
        .ok_or(ReadError::Truncated {
            needed: 8,
            available: data.len(),
        })?;
    data.get(offset..).ok_or(ReadError::OutOfBounds)
}

fn format_of(data: &[u8]) -> u16 {
    data.get(..2)
        .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
}

fn glyphs<'a>(array: &GlyphArray<'a>) -> impl Iterator<Item = u16> + 'a {
    array.iter().map(|glyph| glyph as u16)
}

fn glyph_set(coverage: &Coverage<'_>) -> BTreeSet<u16> {
    coverage_glyphs(coverage).into_iter().collect()
}

fn records(records: &LookupRecords<'_>) -> Vec<(u16, u16)> {
    (0..records.len())
        .filter_map(|i| records.get(i))
        .map(|record| (record.sequence_index, record.lookup_index))
        .collect()
}

fn coverage_sets(coverages: &CoverageArray<'_>) -> std::result::Result<Vec<Members>, ReadError> {
    (0..coverages.len())
        .map(|i| {
            coverages
                .get(i)
                .and_then(non_null)
                .map(|coverage| Members::Only(glyph_set(&coverage)))
        })
        .collect()
}

/// The glyphs of each class, and of every non-zero class together.
struct Classes {
    members: BTreeMap<u16, BTreeSet<u16>>,
    assigned: BTreeSet<u16>,
}

impl Classes {
    fn read(table: &ClassDef<'_>) -> Self {
        let mut members: BTreeMap<u16, BTreeSet<u16>> = BTreeMap::new();
        for (glyph, class) in class_entries(table).filter(|(_, class)| *class != 0) {
            members.entry(class).or_default().insert(glyph);
        }
        let assigned = members.values().flatten().copied().collect();
        Self { members, assigned }
    }

    fn of(&self, class: u16) -> Members {
        if class == 0 {
            Members::Except(self.assigned.clone())
        } else {
            Members::Only(self.members.get(&class).cloned().unwrap_or_default())
        }
    }

    fn first(&self, coverage: &BTreeSet<u16>, class: u16) -> Members {
        Members::Only(match self.of(class) {
            Members::Only(glyphs) => glyphs.intersection(coverage).copied().collect(),
            Members::Except(glyphs) => coverage.difference(&glyphs).copied().collect(),
        })
    }
}

/// The glyphs and classes of a ClassDef, in table order.
fn class_entries<'a>(table: &ClassDef<'a>) -> Box<dyn Iterator<Item = (u16, u16)> + 'a> {
    let table = *table;
    match table.format() {
        1 => {
            let start = table.start_glyph().0;
            Box::new((0..table.num_records()).filter_map(move |i| {
                Some((
                    start.wrapping_add(i as u32) as u16,
                    table.class_value(i)? as u16,
                ))
            }))
        }
        2 => Box::new((0..table.num_records()).flat_map(move |i| {
            table.range(i).into_iter().flat_map(|(first, last, class)| {
                (first.0 as u16..=last.0 as u16).map(move |glyph| (glyph, class as u16))
            })
        })),
        _ => Box::new(std::iter::empty()),
    }
}

fn only(glyphs: impl IntoIterator<Item = u16>) -> Members {
    Members::Only(glyphs.into_iter().collect())
}

fn read_context(table: SequenceContext<'_>) -> Result<Vec<SourceRule>> {
    let bad = |error: ReadError| unsupported(format!("Cannot preserve GSUB: {error}"));
    let mut rules = Vec::new();
    match table {
        SequenceContext::Glyphs {
            coverage,
            rule_sets,
        } => {
            for (i, first) in coverage_glyphs(&coverage)
                .into_iter()
                .enumerate()
                .take(rule_sets.len())
            {
                let Some(set) = rule_sets.get(i).map_err(bad)? else {
                    continue;
                };
                for j in 0..set.len() {
                    let rule = set.get(j).and_then(non_null).map_err(bad)?;
                    let mut input = vec![Members::Only(BTreeSet::from([first]))];
                    input.extend(glyphs(&rule.input).map(|g| only([g])));
                    rules.push(SourceRule {
                        backtrack: Vec::new(),
                        input,
                        lookahead: Vec::new(),
                        records: records(&rule.lookups),
                    });
                }
            }
        }
        SequenceContext::Classes {
            coverage,
            class_def,
            rule_sets,
        } => {
            let coverage = glyph_set(&coverage);
            let classes = Classes::read(&class_def);
            for (class, i) in (0u16..).zip(0..rule_sets.len()) {
                let Some(set) = rule_sets.get(i).map_err(bad)? else {
                    continue;
                };
                for j in 0..set.len() {
                    let rule = set.get(j).and_then(non_null).map_err(bad)?;
                    let mut input = vec![classes.first(&coverage, class)];
                    input.extend(glyphs(&rule.input).map(|c| classes.of(c)));
                    rules.push(SourceRule {
                        backtrack: Vec::new(),
                        input,
                        lookahead: Vec::new(),
                        records: records(&rule.lookups),
                    });
                }
            }
        }
        SequenceContext::Coverages { coverages, lookups } => {
            rules.push(SourceRule {
                backtrack: Vec::new(),
                input: coverage_sets(&coverages).map_err(bad)?,
                lookahead: Vec::new(),
                records: records(&lookups),
            });
        }
    }
    Ok(rules)
}

fn read_chain(table: ChainedSequenceContext<'_>) -> Result<Vec<SourceRule>> {
    let bad = |error: ReadError| unsupported(format!("Cannot preserve GSUB: {error}"));
    let mut rules = Vec::new();
    match table {
        ChainedSequenceContext::Glyphs {
            coverage,
            rule_sets,
        } => {
            for (i, first) in coverage_glyphs(&coverage)
                .into_iter()
                .enumerate()
                .take(rule_sets.len())
            {
                let Some(set) = rule_sets.get(i).map_err(bad)? else {
                    continue;
                };
                for j in 0..set.len() {
                    let rule = set.get(j).and_then(non_null).map_err(bad)?;
                    let mut input = vec![Members::Only(BTreeSet::from([first]))];
                    input.extend(glyphs(&rule.input).map(|g| only([g])));
                    rules.push(SourceRule {
                        backtrack: glyphs(&rule.backtrack).map(|g| only([g])).collect(),
                        input,
                        lookahead: glyphs(&rule.lookahead).map(|g| only([g])).collect(),
                        records: records(&rule.lookups),
                    });
                }
            }
        }
        ChainedSequenceContext::Classes {
            coverage,
            backtrack_class_def,
            input_class_def,
            lookahead_class_def,
            rule_sets,
        } => {
            let coverage = glyph_set(&coverage);
            let backtrack = Classes::read(&backtrack_class_def);
            let input_classes = Classes::read(&input_class_def);
            let lookahead = Classes::read(&lookahead_class_def);
            for (class, i) in (0u16..).zip(0..rule_sets.len()) {
                let Some(set) = rule_sets.get(i).map_err(bad)? else {
                    continue;
                };
                for j in 0..set.len() {
                    let rule = set.get(j).and_then(non_null).map_err(bad)?;
                    let mut input = vec![input_classes.first(&coverage, class)];
                    input.extend(glyphs(&rule.input).map(|c| input_classes.of(c)));
                    rules.push(SourceRule {
                        backtrack: glyphs(&rule.backtrack).map(|c| backtrack.of(c)).collect(),
                        input,
                        lookahead: glyphs(&rule.lookahead).map(|c| lookahead.of(c)).collect(),
                        records: records(&rule.lookups),
                    });
                }
            }
        }
        ChainedSequenceContext::Coverages {
            backtrack,
            input,
            lookahead,
            lookups,
        } => {
            rules.push(SourceRule {
                backtrack: coverage_sets(&backtrack).map_err(bad)?,
                input: coverage_sets(&input).map_err(bad)?,
                lookahead: coverage_sets(&lookahead).map_err(bad)?,
                records: records(&lookups),
            });
        }
    }
    Ok(rules)
}

/// The subtables of an output lookup, each with its lookup type.
pub(crate) fn lookup_subtables(lookup: &Lookup) -> Result<Vec<(u16, Vec<u8>)>> {
    Ok(match lookup {
        Lookup::Single(rules) => chunks(rules.iter().collect(), |part| {
            Ok(4 + 4 * part.len() + coverage_size(part.iter().map(|(from, _)| **from)))
        })?
        .into_iter()
        .map(|part| (1, single(&part)))
        .collect(),
        Lookup::Multiple(rules) => chunks(rules.iter().collect(), |part| {
            let fixed = 6 + 2 * part.len() + coverage_size(part.iter().map(|(from, _)| **from));
            Ok(fixed
                + part
                    .iter()
                    .rev()
                    .skip(1)
                    .map(|(_, to)| 2 + 2 * to.len())
                    .sum::<usize>())
        })?
        .into_iter()
        .map(|part| (2, multiple(&part)))
        .collect(),
        Lookup::Alternate(rules) => chunks(rules.iter().collect(), |part| {
            let fixed = 6 + 2 * part.len() + coverage_size(part.iter().map(|(from, _)| **from));
            Ok(fixed
                + part
                    .iter()
                    .rev()
                    .skip(1)
                    .map(|(_, to)| 2 + 2 * to.len())
                    .sum::<usize>())
        })?
        .into_iter()
        .map(|part| (3, multiple(&part)))
        .collect(),
        Lookup::Ligature(rules) => chunks(rules.iter().collect(), |part| {
            let fixed = 6 + 2 * part.len() + coverage_size(part.iter().map(|(first, _)| **first));
            Ok(fixed
                + part
                    .iter()
                    .rev()
                    .skip(1)
                    .map(|(_, set)| ligature_set_size(set))
                    .sum::<usize>())
        })?
        .into_iter()
        .map(|part| ligature(&part).map(|data| (4, data)))
        .collect::<Result<_>>()?,
        Lookup::Context(rules) => rules
            .iter()
            .map(|rule| chain(rule).map(|data| (6, data)))
            .collect::<Result<_>>()?,
        Lookup::Reverse(rules) => rules
            .iter()
            .filter(|rule| !rule.rules.is_empty())
            .map(|rule| reverse(rule).map(|data| (8, data)))
            .collect::<Result<_>>()?,
    })
}

/// Splits entries so that the offset to the last entry of each part fits 16 bits.
fn chunks<T: Copy>(
    entries: Vec<T>,
    last_offset: impl Fn(&[T]) -> Result<usize>,
) -> Result<Vec<Vec<T>>> {
    let mut parts: Vec<Vec<T>> = Vec::new();
    let mut current: Vec<T> = Vec::new();
    for entry in entries {
        current.push(entry);
        if current.len() > 1 && last_offset(&current)? > usize::from(u16::MAX) {
            let last = current.pop().unwrap();
            parts.push(std::mem::replace(&mut current, vec![last]));
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    Ok(parts)
}

fn single(rules: &[(&u16, &u16)]) -> Vec<u8> {
    let count = rules.len() as u16;
    let mut table = words(&[2, 6 + 2 * count, count]);
    table.extend(rules.iter().flat_map(|(_, to)| to.to_be_bytes()));
    table.extend(coverage(rules.iter().map(|(from, _)| **from)));
    table
}

fn multiple(rules: &[(&u16, &Vec<u16>)]) -> Vec<u8> {
    let header = 6 + 2 * rules.len();
    let mut table = words(&[1, header as u16, rules.len() as u16]);
    let mut data = coverage(rules.iter().map(|(from, _)| **from));
    for (_, to) in rules {
        table.extend(((header + data.len()) as u16).to_be_bytes());
        data.extend(words(&[to.len() as u16]));
        data.extend(words(to));
    }
    table.extend(data);
    table
}

fn ligature_set_size(set: &[(Vec<u16>, u16)]) -> usize {
    2 + set
        .iter()
        .map(|(rest, _)| 2 + 4 + 2 * rest.len())
        .sum::<usize>()
}

fn ligature(rules: &[(&u16, &LigatureSet)]) -> Result<Vec<u8>> {
    let header = 6 + 2 * rules.len();
    let mut table = words(&[1, header as u16, rules.len() as u16]);
    let mut data = coverage(rules.iter().map(|(first, _)| **first));
    for (_, entries) in rules {
        table.extend(((header + data.len()) as u16).to_be_bytes());
        let mut set = words(&[short(entries.len())?]);
        let mut ligatures = Vec::new();
        let start = 2 + 2 * entries.len();
        for (rest, glyph) in entries.iter() {
            set.extend(short(start + ligatures.len())?.to_be_bytes());
            ligatures.extend(words(&[*glyph, short(rest.len() + 1)?]));
            ligatures.extend(words(rest));
        }
        set.extend(ligatures);
        data.extend(set);
    }
    table.extend(data);
    Ok(table)
}

fn chain(rule: &ContextRule) -> Result<Vec<u8>> {
    let groups = [&rule.backtrack, &rule.input, &rule.lookahead];
    let positions: usize = groups.iter().map(|group| group.len()).sum();
    let header = 10 + 2 * positions + 4 * rule.records.len();
    let mut table = words(&[3]);
    let mut data = Vec::new();
    for group in groups {
        table.extend(short(group.len())?.to_be_bytes());
        for glyphs in group {
            table.extend(short(header + data.len())?.to_be_bytes());
            data.extend(coverage(glyphs.iter().copied()));
        }
    }
    table.extend(short(rule.records.len())?.to_be_bytes());
    for (sequence, lookup) in &rule.records {
        table.extend(words(&[*sequence, *lookup]));
    }
    table.extend(data);
    Ok(table)
}

fn reverse(rule: &ReverseRule) -> Result<Vec<u8>> {
    let positions = rule.backtrack.len() + rule.lookahead.len();
    let header = 10 + 2 * positions + 2 * rule.rules.len();
    let mut table = words(&[1, short(header)?]);
    let mut data = coverage(rule.rules.keys().copied());
    for group in [&rule.backtrack, &rule.lookahead] {
        table.extend(short(group.len())?.to_be_bytes());
        for glyphs in group {
            table.extend(short(header + data.len())?.to_be_bytes());
            data.extend(coverage(glyphs.iter().copied()));
        }
    }
    table.extend(short(rule.rules.len())?.to_be_bytes());
    table.extend(rule.rules.values().flat_map(|to| to.to_be_bytes()));
    table.extend(data);
    Ok(table)
}

fn ranges(glyphs: impl Iterator<Item = u16>) -> Vec<(u16, u16)> {
    glyphs.fold(Vec::new(), |mut ranges: Vec<(u16, u16)>, glyph| {
        match ranges.last_mut() {
            Some((_, last)) if last.checked_add(1) == Some(glyph) => *last = glyph,
            _ => ranges.push((glyph, glyph)),
        }
        ranges
    })
}

fn coverage_size(glyphs: impl Iterator<Item = u16> + Clone) -> usize {
    (4 + 2 * glyphs.clone().count()).min(4 + 6 * ranges(glyphs).len())
}

/// Writes coverage format 1 or 2, whichever is smaller. The glyphs ascend.
fn coverage(glyphs: impl Iterator<Item = u16> + Clone) -> Vec<u8> {
    let list: Vec<u16> = glyphs.collect();
    let ranges = ranges(list.iter().copied());
    if 6 * ranges.len() < 2 * list.len() {
        let mut table = words(&[2, ranges.len() as u16]);
        let mut index = 0u16;
        for (first, last) in ranges {
            table.extend(words(&[first, last, index]));
            index += last - first + 1;
        }
        table
    } else {
        let mut table = words(&[1, list.len() as u16]);
        table.extend(words(&list));
        table
    }
}

fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn short(value: usize) -> Result<u16> {
    u16::try_from(value)
        .map_err(|_| unsupported("The output GSUB exceeds its 16-bit offset limits."))
}

#[cfg(test)]
fn read_error(error: FontError) -> Error {
    unsupported(error.to_string())
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}

pub(crate) fn glyph_u16(glyph: GlyphId) -> u16 {
    glyph.to_u32() as u16
}

#[cfg(test)]
mod adr0040_context_offsets {
    use super::{check_context_offsets, gsub};

    /// A Coverage of format 1 with one glyph.
    const COVERAGE: [u8; 6] = [0, 1, 0, 1, 0, 5];
    /// A ClassDef of format 1 with one glyph.
    const CLASS_DEF: [u8; 8] = [0, 1, 0, 5, 0, 1, 0, 1];

    /// A subtable of `header` (u16 fields) followed by `tables`, with
    /// the fields at `slots` pointing at the tables in order. Offset
    /// fields not in `slots` keep their value from `header`.
    fn subtable(header: &[u16], slots: &[usize], tables: &[&[u8]]) -> Vec<u8> {
        let mut fields = header.to_vec();
        let mut at = 2 * header.len();
        for (slot, table) in slots.iter().zip(tables) {
            fields[*slot] = at as u16;
            at += table.len();
        }
        let mut data: Vec<u8> = fields.iter().flat_map(|v| v.to_be_bytes()).collect();
        tables
            .iter()
            .for_each(|table| data.extend_from_slice(table));
        data
    }

    #[test]
    fn adr0040_i3_context_format_1_and_2_need_coverage_and_class_def() {
        let ok1 = subtable(&[1, 0, 0], &[1], &[&COVERAGE]);
        let null1 = subtable(&[1, 0, 0], &[], &[]);
        let ok2 = subtable(&[2, 0, 0, 0], &[1, 2], &[&COVERAGE, &CLASS_DEF]);
        let null_class = subtable(&[2, 0, 0, 0], &[1], &[&COVERAGE]);
        let out_of_bounds = subtable(&[2, 0, 0xfff0, 0], &[1], &[&COVERAGE]);
        assert!(check_context_offsets(gsub::CONTEXT, &ok1).is_ok());
        assert!(check_context_offsets(gsub::CONTEXT, &null1).is_err());
        assert!(check_context_offsets(gsub::CONTEXT, &ok2).is_ok());
        assert!(check_context_offsets(gsub::CONTEXT, &null_class).is_err());
        let mut bad = ok2.clone();
        bad[4..6].copy_from_slice(&0xfff0u16.to_be_bytes());
        assert!(check_context_offsets(gsub::CONTEXT, &bad).is_err());
        assert!(check_context_offsets(gsub::CONTEXT, &out_of_bounds).is_err());
    }

    #[test]
    fn adr0040_i3_chain_context_format_2_needs_three_class_defs() {
        let tables: [&[u8]; 4] = [&COVERAGE, &CLASS_DEF, &CLASS_DEF, &CLASS_DEF];
        let ok = subtable(&[2, 0, 0, 0, 0, 0], &[1, 2, 3, 4], &tables);
        assert!(check_context_offsets(gsub::CHAIN_CONTEXT, &ok).is_ok());
        for missing in 1..5 {
            let slots: Vec<usize> = (1..5).filter(|s| *s != missing).collect();
            let kept: Vec<&[u8]> = slots.iter().map(|s| tables[s - 1]).collect();
            let data = subtable(&[2, 0, 0, 0, 0, 0], &slots, &kept);
            assert!(
                check_context_offsets(gsub::CHAIN_CONTEXT, &data).is_err(),
                "null offset at field {missing}"
            );
        }
        let null1 = subtable(&[1, 0, 0], &[], &[]);
        assert!(check_context_offsets(gsub::CHAIN_CONTEXT, &null1).is_err());
    }

    #[test]
    fn adr0040_i3_a_24_bit_coverage_format_is_an_error_in_a_16_bit_context() {
        let coverage3: [u8; 8] = [0, 3, 0, 0, 1, 0, 0, 5];
        let data = subtable(&[1, 0, 0], &[1], &[&coverage3]);
        assert!(check_context_offsets(gsub::CONTEXT, &data).is_err());
    }
}
