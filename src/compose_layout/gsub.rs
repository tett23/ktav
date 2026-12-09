//! The `GSUB` of composite fonts that carry the features of each face
//! (ADR 0035).
//!
//! Each region gets the lookups of its face, restricted to the glyph set of
//! the region. A region with vertical copies gets an orientation lookup
//! first, and every lookup of the region gets rules of both orientations.

use super::{
    LayoutGlyph, Members, Region, Result, SourceLayout, SourceLookup, SourceSubtable, Table,
    Written, read_layout, select, unsupported, write_layout,
};
use crate::compose_emoji::{self, ContextRule, Lookup, ReverseRule};
use crate::font_data::Face as FontRef;
use std::collections::{BTreeMap, BTreeSet};

/// What the output `GSUB` carries for one region.
pub(crate) enum Block {
    /// The lookups of the face. With `vertical`, the region has vertical
    /// copies and an orientation lookup.
    Face { vertical: bool },
    /// Lookups of output glyphs, each with the features that use it.
    /// Contextual rules call lookups of the block, counted from 0.
    Built(BuiltLookups),
}

/// Lookups of output glyphs, each with the features that use it.
pub(crate) type BuiltLookups = Vec<(Lookup, Vec<[u8; 4]>)>;

/// The output lookup flag and mark glyph set of a lookup of a region.
type Flags<'f> = dyn Fn(usize, &SourceLookup) -> Result<(u16, Option<u16>)> + 'f;

/// The output `GSUB`: the lookups of ADR 0031 that come first, and a block
/// for each region.
pub(crate) struct GsubPlan<'p> {
    pub(crate) sequences: &'p [Lookup],
    pub(crate) blocks: Vec<Block>,
}

/// A substitution rule: its lookup type, inputs and outputs.
#[derive(Debug)]
struct Rule {
    kind: u16,
    inputs: Vec<u16>,
    outputs: Vec<u16>,
}

/// The `GSUB` rules of a face that its features reach.
#[derive(Debug)]
pub(crate) struct FaceGsub {
    rules: Vec<Rule>,
}

impl FaceGsub {
    pub(crate) fn read(font: &FontRef<'_>) -> Result<Self> {
        let rules = read_layout(font, Table::Gsub)?
            .as_ref()
            .map(reachable_rules)
            .unwrap_or_default();
        Ok(Self { rules })
    }

    /// The glyph set of a region whose characters have `initial`.
    pub(crate) fn closure(&self, initial: &BTreeSet<u16>) -> BTreeSet<u16> {
        let mut set = initial.clone();
        loop {
            let before = set.len();
            for rule in &self.rules {
                if rule.inputs.iter().all(|glyph| set.contains(glyph)) {
                    set.extend(rule.outputs.iter().copied());
                }
            }
            if set.len() == before {
                return set;
            }
        }
    }

    /// The synthesized glyph classes of the glyph set (ADR 0035, GDEF).
    pub(crate) fn classes(&self, initial: BTreeMap<u16, u16>) -> Result<BTreeMap<u16, u16>> {
        let rules: Vec<(u16, &[u16], &[u16])> = self
            .rules
            .iter()
            .map(|rule| (rule.kind, &rule.inputs[..], &rule.outputs[..]))
            .collect();
        synthesize(initial, &rules)
    }
}

/// The classes that the shaper gives glyphs that substitutions reach, from
/// the classes of the characters' glyphs. `rules` are (lookup type, inputs,
/// outputs). Stops when a glyph gets two classes.
pub(crate) fn synthesize(
    initial: BTreeMap<u16, u16>,
    rules: &[(u16, &[u16], &[u16])],
) -> Result<BTreeMap<u16, u16>> {
    let mut classes = initial;
    loop {
        let mut changed = false;
        for (kind, inputs, outputs) in rules {
            let Some(input) = inputs
                .iter()
                .map(|glyph| classes.get(glyph).copied())
                .collect::<Option<Vec<u16>>>()
            else {
                continue;
            };
            let class = match (kind, &input[..]) {
                (2, [2]) if outputs.len() >= 2 => 1,
                (4, [first, rest @ ..]) => {
                    if rest.iter().all(|class| *class == 3) && matches!(first, 1 | 3) {
                        *first
                    } else {
                        2
                    }
                }
                (_, [first, ..]) => *first,
                _ => continue,
            };
            for output in *outputs {
                match classes.get(output) {
                    None => {
                        classes.insert(*output, class);
                        changed = true;
                    }
                    Some(previous) if *previous != class => {
                        return Err(unsupported(format!(
                            "Substitutions give glyph {output} the glyph classes {previous} and {class}; a composite font cannot give it both."
                        )));
                    }
                    Some(_) => {}
                }
            }
        }
        if !changed {
            return Ok(classes);
        }
    }
}

/// The lookups that a feature of a language system reaches, with the
/// lookups that contextual rules call.
fn reachable(layout: &SourceLayout) -> BTreeSet<usize> {
    let mut lookups: BTreeSet<usize> = layout
        .scripts
        .values()
        .flat_map(|script| script.default.iter().chain(script.languages.values()))
        .flat_map(|lang| lang.required.iter().chain(&lang.features))
        .flat_map(|feature| &layout.features[usize::from(*feature)].1)
        .map(|lookup| usize::from(*lookup))
        .collect();
    loop {
        let called: BTreeSet<usize> = lookups
            .iter()
            .flat_map(|index| &layout.lookups[*index].subtables)
            .filter_map(|subtable| match subtable {
                SourceSubtable::Context(rules) => Some(rules),
                _ => None,
            })
            .flatten()
            .flat_map(|rule| &rule.records)
            .map(|(_, called)| usize::from(*called))
            .collect();
        if called.is_subset(&lookups) {
            return lookups;
        }
        lookups.extend(called);
    }
}

fn reachable_rules(layout: &SourceLayout) -> Vec<Rule> {
    let rule = |kind, inputs, outputs| Rule {
        kind,
        inputs,
        outputs,
    };
    reachable(layout)
        .into_iter()
        .map(|index| &layout.lookups[index])
        .flat_map(|lookup| {
            lookup
                .subtables
                .iter()
                .flat_map(move |subtable| -> Vec<Rule> {
                    match subtable {
                        SourceSubtable::Substitute(rules) => rules
                            .iter()
                            .map(|(from, to)| rule(1, vec![*from], vec![*to]))
                            .collect(),
                        SourceSubtable::Sequences(rules) => rules
                            .iter()
                            .map(|(from, to)| rule(lookup.kind, vec![*from], to.clone()))
                            .collect(),
                        SourceSubtable::Ligatures(sets) => sets
                            .iter()
                            .flat_map(|(first, ligatures)| {
                                ligatures.iter().map(move |(rest, ligature)| {
                                    rule(
                                        4,
                                        std::iter::once(*first)
                                            .chain(rest.iter().copied())
                                            .collect(),
                                        vec![*ligature],
                                    )
                                })
                            })
                            .collect(),
                        SourceSubtable::Reverse { rules, .. } => rules
                            .iter()
                            .map(|(from, to)| rule(8, vec![*from], vec![*to]))
                            .collect(),
                        _ => Vec::new(),
                    }
                })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Projection

/// The copies of one region: (vertical, source glyph) to the output glyph.
pub(super) struct Copies {
    pub(super) map: BTreeMap<(bool, u16), u16>,
}

impl Copies {
    fn of(&self, vertical: bool, source: u16) -> Option<u16> {
        self.map.get(&(vertical, source)).copied()
    }

    fn all(&self, vertical: bool, sources: &[u16]) -> Option<Vec<u16>> {
        sources
            .iter()
            .map(|source| self.of(vertical, *source))
            .collect()
    }

    fn members(&self, vertical: bool, members: &Members) -> BTreeSet<u16> {
        match members {
            Members::Only(sources) => sources
                .iter()
                .filter_map(|source| self.of(vertical, *source))
                .collect(),
            Members::Except(sources) => self
                .map
                .iter()
                .filter(|((v, source), _)| *v == vertical && !sources.contains(source))
                .map(|(_, output)| *output)
                .collect(),
        }
    }

    fn set(&self, vertical: bool, sources: &BTreeSet<u16>) -> BTreeSet<u16> {
        sources
            .iter()
            .filter_map(|source| self.of(vertical, *source))
            .collect()
    }
}

/// The lookup of a region from a source lookup. Contextual rules call
/// lookups counted from `first`.
pub(super) fn project(
    lookup: &SourceLookup,
    copies: &Copies,
    orientations: &[bool],
    first: usize,
) -> Result<Lookup> {
    let subtables = &lookup.subtables;
    Ok(match lookup.kind {
        1 => {
            let mut out = BTreeMap::new();
            for subtable in subtables {
                if let SourceSubtable::Substitute(rules) = subtable {
                    for &vertical in orientations {
                        for (from, to) in rules {
                            if let (Some(from), Some(to)) =
                                (copies.of(vertical, *from), copies.of(vertical, *to))
                            {
                                out.entry(from).or_insert(to);
                            }
                        }
                    }
                }
            }
            Lookup::Single(out)
        }
        2 | 3 => {
            let mut out = BTreeMap::new();
            for subtable in subtables {
                if let SourceSubtable::Sequences(rules) = subtable {
                    for &vertical in orientations {
                        for (from, to) in rules {
                            if let (Some(from), Some(to)) =
                                (copies.of(vertical, *from), copies.all(vertical, to))
                            {
                                out.entry(from).or_insert(to);
                            }
                        }
                    }
                }
            }
            if lookup.kind == 2 {
                Lookup::Multiple(out)
            } else {
                Lookup::Alternate(out)
            }
        }
        4 => {
            let mut out = BTreeMap::<u16, Vec<(Vec<u16>, u16)>>::new();
            for subtable in subtables {
                if let SourceSubtable::Ligatures(sets) = subtable {
                    for &vertical in orientations {
                        for (first, ligatures) in sets {
                            let Some(first) = copies.of(vertical, *first) else {
                                continue;
                            };
                            for (rest, ligature) in ligatures {
                                if let (Some(rest), Some(ligature)) =
                                    (copies.all(vertical, rest), copies.of(vertical, *ligature))
                                {
                                    out.entry(first).or_default().push((rest, ligature));
                                }
                            }
                        }
                    }
                }
            }
            Lookup::Ligature(out)
        }
        5 | 6 => {
            let mut out = Vec::new();
            for subtable in subtables {
                let SourceSubtable::Context(rules) = subtable else {
                    continue;
                };
                for rule in rules {
                    for &vertical in orientations {
                        let positions = |members: &[Members]| -> Option<Vec<BTreeSet<u16>>> {
                            members
                                .iter()
                                .map(|members| {
                                    let glyphs = copies.members(vertical, members);
                                    (!glyphs.is_empty()).then_some(glyphs)
                                })
                                .collect()
                        };
                        let (Some(backtrack), Some(input), Some(lookahead)) = (
                            positions(&rule.backtrack),
                            positions(&rule.input),
                            positions(&rule.lookahead),
                        ) else {
                            continue;
                        };
                        out.push(ContextRule {
                            backtrack,
                            input,
                            lookahead,
                            records: rule
                                .records
                                .iter()
                                .map(|(sequence, called)| {
                                    u16::try_from(first + usize::from(*called))
                                        .map(|called| (*sequence, called))
                                        .map_err(|_| {
                                            unsupported("The output has too many GSUB lookups.")
                                        })
                                })
                                .collect::<Result<_>>()?,
                        });
                    }
                }
            }
            Lookup::Context(out)
        }
        8 => {
            let mut out = Vec::new();
            for subtable in subtables {
                let SourceSubtable::Reverse {
                    backtrack,
                    lookahead,
                    rules,
                } = subtable
                else {
                    continue;
                };
                for &vertical in orientations {
                    let positions = |sets: &[BTreeSet<u16>]| -> Option<Vec<BTreeSet<u16>>> {
                        sets.iter()
                            .map(|sources| {
                                let glyphs = copies.set(vertical, sources);
                                (!glyphs.is_empty()).then_some(glyphs)
                            })
                            .collect()
                    };
                    let (Some(backtrack), Some(lookahead)) =
                        (positions(backtrack), positions(lookahead))
                    else {
                        continue;
                    };
                    let mut kept = BTreeMap::new();
                    for (from, to) in rules {
                        if let (Some(from), Some(to)) =
                            (copies.of(vertical, *from), copies.of(vertical, *to))
                        {
                            kept.entry(from).or_insert(to);
                        }
                    }
                    if !kept.is_empty() {
                        out.push(ReverseRule {
                            backtrack,
                            lookahead,
                            rules: kept,
                        });
                    }
                }
            }
            Lookup::Reverse(out)
        }
        kind => {
            return Err(unsupported(format!(
                "GSUB lookup type {kind} cannot be carried."
            )));
        }
    })
}

/// Shifts the lookups that contextual rules call by `start`.
fn shifted(lookup: &Lookup, start: usize) -> Result<Lookup> {
    Ok(match lookup {
        Lookup::Context(rules) => Lookup::Context(
            rules
                .iter()
                .map(|rule| {
                    Ok(ContextRule {
                        records: rule
                            .records
                            .iter()
                            .map(|(sequence, called)| {
                                u16::try_from(start + usize::from(*called))
                                    .map(|called| (*sequence, called))
                                    .map_err(|_| {
                                        unsupported("The output has too many GSUB lookups.")
                                    })
                            })
                            .collect::<Result<_>>()?,
                        ..rule.clone()
                    })
                })
                .collect::<Result<_>>()?,
        ),
        other => other.clone(),
    })
}

/// A lookup ready to write. A lookup without rules keeps one empty subtable
/// of its type, so that readers know the type of the extension lookup.
pub(super) fn written(lookup: &Lookup, flag: u16, mark_set: Option<u16>) -> Result<Written> {
    let mut parts = compose_emoji::lookup_subtables(lookup)?;
    if parts.is_empty() {
        let (kind, fields): (u16, &[u16]) = match lookup {
            Lookup::Single(_) => (1, &[2, 6, 0, 1, 0]),
            Lookup::Multiple(_) => (2, &[1, 6, 0, 1, 0]),
            Lookup::Alternate(_) => (3, &[1, 6, 0, 1, 0]),
            Lookup::Ligature(_) => (4, &[1, 6, 0, 1, 0]),
            Lookup::Context(_) => (6, &[3, 0, 1, 12, 0, 0, 1, 0]),
            Lookup::Reverse(_) => (8, &[1, 10, 0, 0, 0, 1, 0]),
        };
        parts.push((
            kind,
            fields
                .iter()
                .flat_map(|field| field.to_be_bytes())
                .collect(),
        ));
    }
    Ok(Written {
        flag,
        mark_set,
        parts,
    })
}

/// Writes the output `GSUB` (ADR 0035, the order of the lookups).
/// Whether the output `GSUB` has a lookup: a lookup of ADR 0031, an
/// orientation lookup, a lookup of a face, or a built lookup (ADR 0036).
pub(super) fn has_lookups(
    plan: &GsubPlan<'_>,
    regions: &[Region<'_>],
    layouts: &BTreeMap<&str, Option<SourceLayout>>,
) -> bool {
    !plan.sequences.is_empty()
        || regions
            .iter()
            .zip(&plan.blocks)
            .any(|(region, block)| match block {
                Block::Face { vertical } => {
                    *vertical
                        || layouts
                            .get(region.font_id)
                            .and_then(Option::as_ref)
                            .is_some_and(|layout| !layout.lookups.is_empty())
                }
                Block::Built(built) => !built.is_empty(),
            })
}

pub(super) fn gsub_table(
    plan: &GsubPlan<'_>,
    regions: &[Region<'_>],
    glyphs: &[LayoutGlyph],
    layouts: &BTreeMap<&str, Option<SourceLayout>>,
    flags: &Flags<'_>,
) -> Result<Vec<u8>> {
    let mut copies: Vec<Copies> = regions
        .iter()
        .map(|_| Copies {
            map: BTreeMap::new(),
        })
        .collect();
    for glyph in glyphs {
        copies[glyph.region]
            .map
            .entry((glyph.vertical, glyph.source))
            .and_modify(|output| *output = (*output).min(glyph.output))
            .or_insert(glyph.output);
    }
    let mut lookups = plan
        .sequences
        .iter()
        .map(|lookup| written(lookup, 0, None))
        .collect::<Result<Vec<_>>>()?;
    let mut extras = BTreeMap::<[u8; 4], BTreeSet<u16>>::new();
    if !plan.sequences.is_empty() {
        extras.entry(*b"ccmp").or_default().insert(0);
    }
    let index = |position: usize| {
        u16::try_from(position).map_err(|_| unsupported("The output has too many GSUB lookups."))
    };
    let mut first_lookup = Vec::new();
    for (number, (region, block)) in regions.iter().zip(&plan.blocks).enumerate() {
        let start = lookups.len();
        let copies = &copies[number];
        match block {
            Block::Face { vertical } => {
                if *vertical {
                    let rules: BTreeMap<u16, u16> = copies
                        .map
                        .iter()
                        .filter(|((v, _), _)| !*v)
                        .filter_map(|((_, source), output)| {
                            copies.of(true, *source).map(|vertical| (*output, vertical))
                        })
                        .collect();
                    lookups.push(written(&Lookup::Single(rules), 0, None)?);
                    for tag in [*b"vert", *b"vrt2"] {
                        extras.entry(tag).or_default().insert(index(start)?);
                    }
                }
                first_lookup.push(lookups.len());
                let orientations: &[bool] = if *vertical { &[false, true] } else { &[false] };
                let first = lookups.len();
                if let Some(layout) = layouts.get(region.font_id).and_then(Option::as_ref) {
                    for lookup in &layout.lookups {
                        let (flag, mark_set) = flags(number, lookup)?;
                        let projected = project(lookup, copies, orientations, first)
                            .map_err(|e| super::in_face(e, region.font_id))?;
                        lookups.push(written(&projected, flag, mark_set)?);
                    }
                }
            }
            Block::Built(built) => {
                first_lookup.push(start);
                for (lookup, tags) in built {
                    let position = index(lookups.len())?;
                    lookups.push(written(&shifted(lookup, start)?, 0, None)?);
                    for tag in tags {
                        extras.entry(*tag).or_default().insert(position);
                    }
                }
            }
        }
    }
    let mut selection = select(regions, layouts, &first_lookup, Table::Gsub)?;
    for (default, others) in selection.values_mut() {
        for lang in std::iter::once(default).chain(others.values_mut()) {
            for (tag, indices) in &extras {
                lang.features.entry(*tag).or_default().extend(indices);
            }
        }
    }
    write_layout(&selection, &lookups, Table::Gsub)
}
