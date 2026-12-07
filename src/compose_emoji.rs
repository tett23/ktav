//! The emoji face's variation sequences and `ccmp` substitutions (ADR 0031).

use crate::{Error, Result};
use read_fonts::{
    FontRef, TableProvider,
    tables::{
        cmap::CmapSubtable,
        gsub::{
            LigatureSubst, MultipleSubst, SingleSubst, SubstitutionChainContext,
            SubstitutionSequenceContext, SubstitutionSubtables,
        },
        layout::{ClassDef, CoverageTable, SequenceLookupRecord},
    },
    types::{GlyphId, GlyphId16, Tag},
};
use std::collections::{BTreeMap, BTreeSet};

const VS15: u32 = 0xFE0E;
const VS16: u32 = 0xFE0F;

/// Refuses format 14 records that the output cannot carry: non-default
/// records, and records of selectors other than U+FE0E and U+FE0F.
pub(crate) fn check_variation_sequences(font: &FontRef<'_>) -> Result<()> {
    let cmap = font.cmap().map_err(read_error)?;
    for record in cmap.encoding_records() {
        let CmapSubtable::Format14(table) =
            record.subtable(cmap.offset_data()).map_err(read_error)?
        else {
            continue;
        };
        for selector in table.var_selector() {
            let value = selector.var_selector().to_u32();
            let defaults = selector
                .default_uvs(table.offset_data())
                .transpose()
                .map_err(read_error)?;
            let mapped = selector
                .non_default_uvs(table.offset_data())
                .transpose()
                .map_err(read_error)?;
            if let Some(entry) = mapped
                .as_ref()
                .and_then(|mapped| mapped.uvs_mapping().first())
            {
                return Err(unsupported(format!(
                    "Cannot carry the non-default variation sequence U+{:04X} U+{value:04X} of the emoji face.",
                    entry.unicode_value().to_u32()
                )));
            }
            if value != VS15 && value != VS16 {
                let first = defaults
                    .as_ref()
                    .and_then(|defaults| defaults.ranges().first())
                    .map(|range| range.start_unicode_value().to_u32());
                return Err(unsupported(match first {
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
#[derive(Clone, Debug, Default)]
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
#[derive(Clone, Debug, Default)]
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
#[derive(Default)]
pub(crate) struct EmojiLayout {
    lookups: BTreeMap<u16, SourceLookup>,
    feature: BTreeSet<u16>,
}

impl EmojiLayout {
    pub(crate) fn read(font: &FontRef<'_>) -> Result<Self> {
        if font.table_data(Tag::new(b"GSUB")).is_none() {
            return Ok(Self::default());
        }
        let bad = |error| unsupported(format!("Cannot preserve GSUB: {error}"));
        let gsub = font.gsub().map_err(bad)?;
        if gsub.feature_variations().is_some() {
            return Err(unsupported("Cannot preserve GSUB feature variations."));
        }
        let features = gsub.feature_list().map_err(bad)?;
        let mut feature = BTreeSet::new();
        for record in features.feature_records() {
            let tag = record.feature_tag();
            match &tag.to_be_bytes() {
                b"ccmp" => feature.extend(
                    record
                        .feature(features.offset_data())
                        .map_err(bad)?
                        .lookup_list_indices()
                        .iter()
                        .map(|index| index.get()),
                ),
                b"vert" | b"vrt2" => {}
                _ => return Err(unsupported(format!("Cannot preserve GSUB feature {tag}."))),
            }
        }
        let list = gsub.lookup_list().map_err(bad)?.lookups();
        let mut lookups = BTreeMap::new();
        let mut pending: Vec<u16> = feature.iter().copied().collect();
        while let Some(index) = pending.pop() {
            if lookups.contains_key(&index) {
                continue;
            }
            let lookup = list.get(usize::from(index)).map_err(bad)?;
            let flag = lookup.lookup_flag().to_bits();
            if flag != 0 {
                return Err(unsupported(format!(
                    "Cannot preserve GSUB lookup flag 0x{flag:04X} of ccmp lookup {index}."
                )));
            }
            let parsed = read_lookup(lookup.subtables().map_err(bad)?, index)?;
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

fn read_lookup(subtables: SubstitutionSubtables<'_>, index: u16) -> Result<SourceLookup> {
    let bad = |error| unsupported(format!("Cannot preserve GSUB: {error}"));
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
    Ok(match subtables {
        SubstitutionSubtables::Single(tables) => {
            let mut rules = BTreeMap::new();
            for table in tables.iter() {
                match table.map_err(bad)? {
                    SingleSubst::Format1(table) => {
                        for glyph in table.coverage().map_err(bad)?.iter() {
                            let output =
                                (glyph.to_u32() as u16).wrapping_add_signed(table.delta_glyph_id());
                            rules.entry(glyph.to_u32() as u16).or_insert(output);
                        }
                    }
                    SingleSubst::Format2(table) => {
                        let coverage = table.coverage().map_err(bad)?;
                        let outputs = table.substitute_glyph_ids();
                        if coverage.iter().count() != outputs.len() {
                            return Err(unsupported("Invalid GSUB coverage size."));
                        }
                        for (glyph, output) in coverage.iter().zip(outputs) {
                            rules
                                .entry(glyph.to_u32() as u16)
                                .or_insert(output.get().to_u16());
                        }
                    }
                    _ => return Err(wrong_format()),
                }
            }
            SourceLookup::Single(rules)
        }
        SubstitutionSubtables::Multiple(tables) => {
            let mut rules = BTreeMap::new();
            for table in tables.iter() {
                let MultipleSubst::Format1(table) = table.map_err(bad)? else {
                    return Err(wrong_format());
                };
                let coverage = table.coverage().map_err(bad)?;
                for (glyph, sequence) in coverage.iter().zip(table.sequences().iter()) {
                    let sequence = sequence.map_err(bad)?;
                    rules.entry(glyph.to_u32() as u16).or_insert_with(|| {
                        sequence
                            .substitute_glyph_ids()
                            .iter()
                            .map(|glyph| glyph.get().to_u16())
                            .collect()
                    });
                }
            }
            SourceLookup::Multiple(rules)
        }
        SubstitutionSubtables::Ligature(tables) => {
            let mut rules: BTreeMap<u16, Vec<(Vec<u16>, u16)>> = BTreeMap::new();
            for table in tables.iter() {
                let LigatureSubst::Format1(table) = table.map_err(bad)? else {
                    return Err(wrong_format());
                };
                let coverage = table.coverage().map_err(bad)?;
                for (glyph, set) in coverage.iter().zip(table.ligature_sets().iter()) {
                    let entries = rules.entry(glyph.to_u32() as u16).or_default();
                    for ligature in set.map_err(bad)?.ligatures().iter() {
                        let ligature = ligature.map_err(bad)?;
                        entries.push((
                            ligature
                                .component_glyph_ids()
                                .iter()
                                .map(|glyph| glyph.get().to_u16())
                                .collect(),
                            ligature.ligature_glyph().to_u16(),
                        ));
                    }
                }
            }
            SourceLookup::Ligature(rules)
        }
        SubstitutionSubtables::Contextual(tables) => SourceLookup::Context(
            tables
                .iter()
                .map(|table| read_context(table.map_err(bad)?, index))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect(),
        ),
        SubstitutionSubtables::ChainContextual(tables) => SourceLookup::Context(
            tables
                .iter()
                .map(|table| read_chain(table.map_err(bad)?, index))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect(),
        ),
        SubstitutionSubtables::EmptyExtension => SourceLookup::Context(Vec::new()),
        SubstitutionSubtables::Alternate(_) => return Err(wrong_type(3)),
        SubstitutionSubtables::Reverse(_) => return Err(wrong_type(8)),
    })
}

fn glyph_set(coverage: CoverageTable<'_>) -> BTreeSet<u16> {
    coverage.iter().map(|glyph| glyph.to_u32() as u16).collect()
}

fn records(records: &[SequenceLookupRecord]) -> Vec<(u16, u16)> {
    records
        .iter()
        .map(|record| (record.sequence_index(), record.lookup_list_index()))
        .collect()
}

/// The glyphs of each class, and of every non-zero class together.
struct Classes {
    members: BTreeMap<u16, BTreeSet<u16>>,
    assigned: BTreeSet<u16>,
}

impl Classes {
    fn read(table: ClassDef<'_>) -> Self {
        let mut members: BTreeMap<u16, BTreeSet<u16>> = BTreeMap::new();
        for (glyph, class) in table.iter().filter(|(_, class)| *class != 0) {
            members
                .entry(class as u16)
                .or_default()
                .insert(glyph.to_u32() as u16);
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

fn only(glyphs: impl IntoIterator<Item = GlyphId16>) -> Members {
    Members::Only(glyphs.into_iter().map(GlyphId16::to_u16).collect())
}

fn read_context(table: SubstitutionSequenceContext<'_>, index: u16) -> Result<Vec<SourceRule>> {
    let bad = |error| unsupported(format!("Cannot preserve GSUB: {error}"));
    let mut rules = Vec::new();
    match table {
        SubstitutionSequenceContext::Format1(table) => {
            let coverage = table.coverage().map_err(bad)?;
            for (first, set) in coverage.iter().zip(table.seq_rule_sets().iter()) {
                let Some(set) = set.transpose().map_err(bad)? else {
                    continue;
                };
                for rule in set.seq_rules().iter() {
                    let rule = rule.map_err(bad)?;
                    let mut input = vec![Members::Only(BTreeSet::from([first.to_u32() as u16]))];
                    input.extend(rule.input_sequence().iter().map(|g| only([g.get()])));
                    rules.push(SourceRule {
                        backtrack: Vec::new(),
                        input,
                        lookahead: Vec::new(),
                        records: records(rule.seq_lookup_records()),
                    });
                }
            }
        }
        SubstitutionSequenceContext::Format2(table) => {
            let coverage = glyph_set(table.coverage().map_err(bad)?);
            let classes = Classes::read(table.class_def().map_err(bad)?);
            for (class, set) in (0u16..).zip(table.class_seq_rule_sets().iter()) {
                let Some(set) = set.transpose().map_err(bad)? else {
                    continue;
                };
                for rule in set.class_seq_rules().iter() {
                    let rule = rule.map_err(bad)?;
                    let mut input = vec![classes.first(&coverage, class)];
                    input.extend(rule.input_sequence().iter().map(|c| classes.of(c.get())));
                    rules.push(SourceRule {
                        backtrack: Vec::new(),
                        input,
                        lookahead: Vec::new(),
                        records: records(rule.seq_lookup_records()),
                    });
                }
            }
        }
        SubstitutionSequenceContext::Format3(table) => {
            let input = table
                .coverages()
                .iter()
                .map(|coverage| coverage.map(|c| Members::Only(glyph_set(c))))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(bad)?;
            rules.push(SourceRule {
                backtrack: Vec::new(),
                input,
                lookahead: Vec::new(),
                records: records(table.seq_lookup_records()),
            });
        }
        #[allow(unreachable_patterns)]
        _ => {
            return Err(unsupported(format!(
                "Cannot preserve a GSUB subtable format of ccmp lookup {index}."
            )));
        }
    }
    Ok(rules)
}

fn read_chain(table: SubstitutionChainContext<'_>, index: u16) -> Result<Vec<SourceRule>> {
    let bad = |error| unsupported(format!("Cannot preserve GSUB: {error}"));
    let mut rules = Vec::new();
    match table {
        SubstitutionChainContext::Format1(table) => {
            let coverage = table.coverage().map_err(bad)?;
            for (first, set) in coverage.iter().zip(table.chained_seq_rule_sets().iter()) {
                let Some(set) = set.transpose().map_err(bad)? else {
                    continue;
                };
                for rule in set.chained_seq_rules().iter() {
                    let rule = rule.map_err(bad)?;
                    let mut input = vec![Members::Only(BTreeSet::from([first.to_u32() as u16]))];
                    input.extend(rule.input_sequence().iter().map(|g| only([g.get()])));
                    rules.push(SourceRule {
                        backtrack: rule
                            .backtrack_sequence()
                            .iter()
                            .map(|g| only([g.get()]))
                            .collect(),
                        input,
                        lookahead: rule
                            .lookahead_sequence()
                            .iter()
                            .map(|g| only([g.get()]))
                            .collect(),
                        records: records(rule.seq_lookup_records()),
                    });
                }
            }
        }
        SubstitutionChainContext::Format2(table) => {
            let coverage = glyph_set(table.coverage().map_err(bad)?);
            let backtrack = Classes::read(table.backtrack_class_def().map_err(bad)?);
            let input_classes = Classes::read(table.input_class_def().map_err(bad)?);
            let lookahead = Classes::read(table.lookahead_class_def().map_err(bad)?);
            for (class, set) in (0u16..).zip(table.chained_class_seq_rule_sets().iter()) {
                let Some(set) = set.transpose().map_err(bad)? else {
                    continue;
                };
                for rule in set.chained_class_seq_rules().iter() {
                    let rule = rule.map_err(bad)?;
                    let mut input = vec![input_classes.first(&coverage, class)];
                    input.extend(
                        rule.input_sequence()
                            .iter()
                            .map(|c| input_classes.of(c.get())),
                    );
                    rules.push(SourceRule {
                        backtrack: rule
                            .backtrack_sequence()
                            .iter()
                            .map(|c| backtrack.of(c.get()))
                            .collect(),
                        input,
                        lookahead: rule
                            .lookahead_sequence()
                            .iter()
                            .map(|c| lookahead.of(c.get()))
                            .collect(),
                        records: records(rule.seq_lookup_records()),
                    });
                }
            }
        }
        SubstitutionChainContext::Format3(table) => {
            let [backtrack, input, lookahead] = [
                table.backtrack_coverages(),
                table.input_coverages(),
                table.lookahead_coverages(),
            ]
            .map(|coverages| {
                coverages
                    .iter()
                    .map(|coverage| coverage.map(|c| Members::Only(glyph_set(c))))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(bad)
            });
            rules.push(SourceRule {
                backtrack: backtrack?,
                input: input?,
                lookahead: lookahead?,
                records: records(table.seq_lookup_records()),
            });
        }
        #[allow(unreachable_patterns)]
        _ => {
            return Err(unsupported(format!(
                "Cannot preserve a GSUB subtable format of ccmp lookup {index}."
            )));
        }
    }
    Ok(rules)
}

/// Writes a GSUB with the default language system of `DFLT`. Every lookup
/// is an extension lookup so that large `ccmp` tables keep 16-bit offsets.
pub(crate) fn write_gsub(
    lookups: &[Lookup],
    features: &BTreeMap<[u8; 4], Vec<u16>>,
) -> Result<Vec<u8>> {
    let feature_count = short(features.len())?;
    let mut scripts = words(&[1]);
    scripts.extend(b"DFLT");
    scripts.extend(words(&[8, 4, 0, 0, u16::MAX, feature_count]));
    scripts.extend((0..feature_count).flat_map(u16::to_be_bytes));

    let mut feature_list = words(&[feature_count]);
    let mut feature_tables = Vec::new();
    let feature_base = 2 + 6 * features.len();
    for (tag, indices) in features {
        feature_list.extend(tag);
        feature_list.extend(short(feature_base + feature_tables.len())?.to_be_bytes());
        feature_tables.extend(words(&[0, short(indices.len())?]));
        feature_tables.extend(words(indices));
    }
    feature_list.extend(feature_tables);

    let subtables = lookups
        .iter()
        .map(lookup_subtables)
        .collect::<Result<Vec<_>>>()?;
    let mut lookup_list = words(&[short(lookups.len())?]);
    let mut lookup_tables = Vec::new();
    let list_header = 2 + 2 * lookups.len();
    let lookup_area: usize = subtables.iter().map(|tables| 6 + 10 * tables.len()).sum();
    let mut payload = Vec::new();
    for tables in &subtables {
        let start = list_header + lookup_tables.len();
        lookup_list.extend(short(start)?.to_be_bytes());
        lookup_tables.extend(words(&[7, 0, short(tables.len())?]));
        let extensions = 6 + 2 * tables.len();
        lookup_tables.extend(
            (0..tables.len()).flat_map(|index| ((extensions + 8 * index) as u16).to_be_bytes()),
        );
        for (index, (kind, data)) in tables.iter().enumerate() {
            let extension = start + extensions + 8 * index;
            let target = list_header + lookup_area + payload.len();
            lookup_tables.extend(words(&[1, *kind]));
            lookup_tables.extend(long(target - extension)?.to_be_bytes());
            payload.extend(data);
            payload.resize(payload.len().next_multiple_of(2), 0);
        }
    }
    short(list_header + lookup_area)?;
    lookup_list.extend(lookup_tables);
    lookup_list.extend(payload);

    let mut table = words(&[
        1,
        0,
        10,
        short(10 + scripts.len())?,
        short(10 + scripts.len() + feature_list.len())?,
    ]);
    table.extend(scripts);
    table.extend(feature_list);
    table.extend(lookup_list);
    Ok(table)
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

fn long(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| unsupported("The output GSUB exceeds its size limit."))
}

fn read_error(error: read_fonts::ReadError) -> Error {
    unsupported(error.to_string())
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}

pub(crate) fn glyph_u16(glyph: GlyphId) -> u16 {
    glyph.to_u32() as u16
}
