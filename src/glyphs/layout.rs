//! `[groups]`, `[[lookup]]` and `[[feature]]` (ADR 0086): their TOML shapes
//! and the GSUB and GPOS that they describe, with glyph ids and lookup
//! indices in place of names.
//!
//! [`write`] turns the resolved tables into bytes and [`read`] turns the
//! bytes back into the same types, so a build compares the two.

mod narrow;
mod read;
mod schema;
#[cfg(test)]
mod tests;
mod write;

pub(super) use read::{class_members, present, read, unexpected, unreadable};
pub use schema::{
    ApplyLookup, ChainRule, CursiveAnchors, FeatureEntry, Ignore, LigatureRule, LookupEntry,
    LookupRules, Mark, PairRule, ReverseRule, SequenceRule, SizeFeature, Tag,
};
pub(super) use write::write;

use super::value::{self, Value, Values};
use super::variation::Condition;
use super::{Manifest, invalid_manifest};
use crate::compose_emoji::{self, ContextRule as Context, ReverseRule as Reverse};
use crate::compose_layout::{KernPairs, KernVariations, Table};
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};

/// The language tag of a script's default language system.
pub(super) const DEFAULT_LANGUAGE: Tag = Tag(*b"dflt");

type Adjustment = value::Adjustment<Value>;
type Point = value::Point<Value>;

/// The first name ID for the strings of features.
pub(super) const FIRST_NAME_ID: u16 = 256;

/// The most glyphs that one list expands to.
const LIST_LIMIT: usize = 65535;

/// Glyph names and groups.
pub(super) struct Names<'a> {
    ids: BTreeMap<&'a str, u16>,
    groups: &'a BTreeMap<String, Vec<String>>,
}

impl<'a> Names<'a> {
    /// Checks every group, so that a cycle or a missing glyph in a group
    /// that nothing uses is an error too.
    pub(super) fn new(
        ids: BTreeMap<&'a str, u16>,
        groups: &'a BTreeMap<String, Vec<String>>,
    ) -> Result<Self> {
        let names = Names { ids, groups };
        for group in groups.keys() {
            names.group(group, &mut Vec::new(), &mut Vec::new())?;
        }
        Ok(names)
    }

    pub(super) fn glyph(&self, name: &str) -> Result<u16> {
        if name.starts_with('@') {
            return Err(invalid_manifest(format!(
                "The group {name:?} is used where one glyph is needed."
            )));
        }
        self.ids.get(name).copied().ok_or_else(|| {
            Error::new(
                "unknown_glyph",
                format!("A layout rule refers to the missing glyph {name:?}."),
            )
        })
    }

    /// The glyphs of a list in order, with its groups expanded.
    pub(super) fn list(&self, items: &[String]) -> Result<Vec<u16>> {
        let mut glyphs = Vec::new();
        self.expand(items, &mut Vec::new(), &mut glyphs)?;
        Ok(glyphs)
    }

    /// The glyphs of a list that must have one.
    pub(super) fn set(&self, items: &[String], what: &str) -> Result<BTreeSet<u16>> {
        let glyphs: BTreeSet<u16> = self.list(items)?.into_iter().collect();
        if glyphs.is_empty() {
            return Err(invalid_manifest(format!("{what} has no glyph.")));
        }
        Ok(glyphs)
    }

    fn expand<'b>(
        &'b self,
        items: &'b [String],
        open: &mut Vec<&'b str>,
        glyphs: &mut Vec<u16>,
    ) -> Result<()> {
        for item in items {
            match item.strip_prefix('@') {
                Some(group) => self.group(group, open, glyphs)?,
                None => glyphs.push(self.glyph(item)?),
            }
            if glyphs.len() > LIST_LIMIT {
                return Err(invalid_manifest(
                    "A glyph list expands to more than 65535 glyphs.",
                ));
            }
        }
        Ok(())
    }

    fn group<'b>(
        &'b self,
        name: &'b str,
        open: &mut Vec<&'b str>,
        glyphs: &mut Vec<u16>,
    ) -> Result<()> {
        if open.contains(&name) {
            return Err(invalid_manifest(format!(
                "The group {name:?} contains itself."
            )));
        }
        let items = self
            .groups
            .get(name)
            .ok_or_else(|| invalid_manifest(format!("There is no group {name:?}.")))?;
        open.push(name);
        self.expand(items, open, glyphs)?;
        open.pop();
        Ok(())
    }

    /// A map of single substitutions. A group maps to a group of as many
    /// glyphs, in the order of their lists.
    pub(super) fn singles(&self, map: &BTreeMap<String, String>) -> Result<BTreeMap<u16, u16>> {
        let mut rules = BTreeMap::new();
        for (from, to) in map {
            let pairs: Vec<(u16, u16)> = match (from.starts_with('@'), to.starts_with('@')) {
                (true, true) => {
                    let (from_glyphs, to_glyphs) = (
                        self.list(std::slice::from_ref(from))?,
                        self.list(std::slice::from_ref(to))?,
                    );
                    if from_glyphs.len() != to_glyphs.len() {
                        return Err(invalid_manifest(format!(
                            "The groups {from:?} and {to:?} have {} and {} glyphs.",
                            from_glyphs.len(),
                            to_glyphs.len()
                        )));
                    }
                    from_glyphs.into_iter().zip(to_glyphs).collect()
                }
                (false, false) => vec![(self.glyph(from)?, self.glyph(to)?)],
                _ => {
                    return Err(invalid_manifest(format!(
                        "Map a group to a group and a glyph to a glyph, not {from:?} to {to:?}."
                    )));
                }
            };
            for (from_glyph, to_glyph) in pairs {
                if rules.insert(from_glyph, to_glyph).is_some() {
                    return Err(invalid_manifest(format!(
                        "The map of {from:?} maps a glyph that another entry maps."
                    )));
                }
            }
        }
        if rules.is_empty() {
            return Err(empty("map"));
        }
        Ok(rules)
    }
}

fn empty(key: &str) -> Error {
    invalid_manifest(format!("{key} must not be empty."))
}

fn filled<T>(rules: Vec<T>, key: &str) -> Result<Vec<T>> {
    if rules.is_empty() {
        Err(empty(key))
    } else {
        Ok(rules)
    }
}

/// A `GSUB` or a `GPOS`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) lookups: Vec<Lookup>,
    /// The language systems of each script, by language tag.
    pub(super) scripts: Scripts,
    /// The features that change where conditions hold, in the order that a
    /// shaper tries them (ADR 0087).
    pub(super) variations: Vec<FeatureVariation>,
}

/// The other lookups that features have where every condition holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FeatureVariation {
    pub(super) conditions: Vec<Condition>,
    pub(super) features: BTreeMap<Feature, BTreeSet<u16>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LangSys {
    pub(super) required: Option<Feature>,
    pub(super) features: BTreeSet<Feature>,
}

/// A feature record: equal features share one record.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Feature {
    pub(super) tag: Tag,
    pub(super) lookups: BTreeSet<u16>,
    pub(super) params: Option<Params>,
}

/// The parameters of a feature, with the name IDs of their strings.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Params {
    StylisticSet {
        label: u16,
    },
    CharacterVariant {
        label: u16,
        tooltip: u16,
        sample: u16,
        /// The first name ID and the count of the named parameters.
        parameters: (u16, u16),
        characters: Vec<u32>,
    },
    /// The design size, subfamily, name, and the ends of the range in
    /// tenths of a point.
    Size([u16; 5]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Lookup {
    pub(super) flag: u16,
    pub(super) mark_set: Option<u16>,
    pub(super) rules: Rules,
}

/// The ligatures of each first glyph in order: the rest and the ligature.
pub(super) type Ligatures = BTreeMap<u16, Vec<(Vec<u16>, u16)>>;

/// The rules of a lookup. Contexts keep their order; the other rules have
/// disjoint glyphs, so their order does not matter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Rules {
    Single(BTreeMap<u16, u16>),
    Multiple(BTreeMap<u16, Vec<u16>>),
    Alternate(BTreeMap<u16, Vec<u16>>),
    Ligature(Ligatures),
    Context(Vec<Context>),
    Chain(Vec<Context>),
    Reverse(Vec<Reverse>),
    Adjust(BTreeMap<u16, Adjustment>),
    Pair(Pairs),
    Cursive(BTreeMap<u16, (Option<Point>, Option<Point>)>),
    MarkToBase(Attachment<Anchors>),
    MarkToLigature(Attachment<Vec<Anchors>>),
    MarkToMark(Attachment<Anchors>),
    PositionContext(Vec<Context>),
    PositionChain(Vec<Context>),
}

/// The adjustments of the first and the second glyph of a pair.
pub(super) type PairValue = (Adjustment, Adjustment);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Pairs {
    pub(super) glyphs: BTreeMap<(u16, u16), PairValue>,
    pub(super) classes: ClassPairs,
}

/// The class pairs that adjust something: for each first class, the second
/// glyphs of each value. No glyph is in two first classes.
pub(super) type ClassPairs = BTreeMap<BTreeSet<u16>, BTreeMap<PairValue, BTreeSet<u16>>>;

/// The anchor of each mark class.
pub(super) type Anchors = Vec<Option<Point>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Attachment<T> {
    pub(super) classes: u16,
    pub(super) marks: BTreeMap<u16, (u16, Point)>,
    pub(super) targets: BTreeMap<u16, T>,
}

impl<T> Default for Attachment<T> {
    fn default() -> Self {
        Attachment {
            classes: 0,
            marks: BTreeMap::new(),
            targets: BTreeMap::new(),
        }
    }
}

impl Rules {
    /// The longest context in the count of ADR 0051.
    fn max_context(&self) -> usize {
        let longest = |lengths: &mut dyn Iterator<Item = usize>| lengths.max().unwrap_or(0);
        match self {
            Rules::Single(_) | Rules::Multiple(_) | Rules::Alternate(_) | Rules::Adjust(_) => 1,
            Rules::Pair(_) => 2,
            Rules::Ligature(sets) => {
                longest(&mut sets.values().flatten().map(|(rest, _)| rest.len() + 1))
            }
            Rules::Context(rules)
            | Rules::Chain(rules)
            | Rules::PositionContext(rules)
            | Rules::PositionChain(rules) => longest(
                &mut rules
                    .iter()
                    .map(|rule| rule.input.len() + rule.lookahead.len()),
            ),
            Rules::Reverse(rules) => {
                longest(&mut rules.iter().map(|rule| 1 + rule.lookahead.len()))
            }
            Rules::Cursive(_)
            | Rules::MarkToBase(_)
            | Rules::MarkToLigature(_)
            | Rules::MarkToMark(_) => 0,
        }
    }
}

/// The lookups and features of the older tables of a manifest.
#[derive(Default)]
pub(super) struct Older {
    /// The GSUB lookups, each with the feature that registers it.
    pub(super) substitutions: Vec<(Option<[u8; 4]>, compose_emoji::Lookup)>,
    pub(super) kerning: KernPairs,
    /// The deltas of the kern pairs that vary.
    pub(super) kern_variations: KernVariations,
    /// The scripts whose default language systems have the features.
    pub(super) scripts: Vec<[u8; 4]>,
}

/// A `[[substitution]]` with glyph ids and the conditions of the free axes.
pub(super) struct Switch {
    pub(super) feature: Tag,
    pub(super) conditions: Vec<Condition>,
    pub(super) rules: BTreeMap<u16, u16>,
}

/// Where each named lookup is.
#[derive(Default)]
pub(super) struct LookupIndex<'a>(BTreeMap<&'a str, (Table, u16)>);

impl LookupIndex<'_> {
    /// The indices of named lookups in the GSUB and in the GPOS.
    pub(super) fn split(&self, names: &[String]) -> Result<(BTreeSet<u16>, BTreeSet<u16>)> {
        let (mut gsub, mut gpos) = (BTreeSet::new(), BTreeSet::new());
        for name in names {
            match self.get(name)? {
                (Table::Gsub, index) => gsub.insert(index),
                (Table::Gpos, index) => gpos.insert(index),
            };
        }
        Ok((gsub, gpos))
    }

    fn get(&self, name: &str) -> Result<(Table, u16)> {
        self.0
            .get(name)
            .copied()
            .ok_or_else(|| Error::new("unknown_lookup", format!("There is no lookup {name:?}.")))
    }
}

/// Adds the lookups of the substitutions after the others, their features
/// to every language system, and the conditions of the features.
fn add_switches(gsub: &mut Layout, mut switches: Vec<Switch>) -> Result<()> {
    // Nothing after a substitution without conditions can apply.
    if let Some(last) = switches
        .iter()
        .position(|switch| switch.conditions.is_empty())
    {
        switches.truncate(last + 1);
    }
    let mut lookups = Vec::with_capacity(switches.len());
    for switch in &switches {
        lookups.push(if switch.rules.is_empty() {
            None
        } else {
            let index = short(gsub.lookups.len())?;
            gsub.lookups
                .push(plain(Rules::Single(switch.rules.clone())));
            Some(index)
        });
    }
    // The substitution that applies where no condition of the others holds.
    let always = switches
        .iter()
        .zip(&lookups)
        .find(|(switch, _)| switch.conditions.is_empty())
        .and_then(|(switch, lookup)| Some((switch.feature, (*lookup)?)));
    let tags: BTreeSet<Tag> = switches
        .iter()
        .zip(&lookups)
        .filter(|(_, lookup)| lookup.is_some())
        .map(|(switch, _)| switch.feature)
        .collect();

    // A script that the GSUB does not have falls back to one of these.
    let fallbacks = [Tag(*b"DFLT"), Tag(*b"latn")];
    if !fallbacks.iter().any(|tag| gsub.scripts.contains_key(tag)) {
        for script in fallbacks {
            gsub.scripts.insert(script, BTreeMap::new());
        }
    }
    // Languages without an entry of their own use the default one.
    for languages in gsub.scripts.values_mut() {
        languages.entry(DEFAULT_LANGUAGE).or_default();
    }
    let mut features = BTreeSet::new();
    for system in gsub.scripts.values_mut().flat_map(BTreeMap::values_mut) {
        for tag in &tags {
            let required = system.required.take_if(|feature| feature.tag == *tag);
            let is_required = required.is_some();
            let given = required.or_else(|| {
                let given = system.features.iter().find(|feature| feature.tag == *tag);
                given.cloned()
            });
            let mut feature = given.unwrap_or(Feature {
                tag: *tag,
                lookups: BTreeSet::new(),
                params: None,
            });
            system.features.remove(&feature);
            feature.lookups.extend(
                always
                    .filter(|(feature, _)| feature == tag)
                    .map(|(_, lookup)| lookup),
            );
            features.insert(feature.clone());
            if is_required {
                system.required = Some(feature);
            } else {
                system.features.insert(feature);
            }
        }
    }
    gsub.variations = switches
        .into_iter()
        .zip(lookups)
        .filter(|(switch, _)| !switch.conditions.is_empty())
        .map(|(switch, lookup)| {
            let changed = features.iter().filter_map(|feature| {
                let mut lookups = feature.lookups.clone();
                if let Some((_, always)) = always {
                    lookups.remove(&always);
                }
                lookups.extend(lookup.filter(|_| switch.feature == feature.tag));
                (lookups != feature.lookups).then(|| (feature.clone(), lookups))
            });
            FeatureVariation {
                features: changed.collect(),
                conditions: switch.conditions,
            }
        })
        .collect();
    Ok(())
}

/// The resolved `[[lookup]]` and `[[feature]]`.
pub(super) struct Resolved<'a> {
    /// The tables, when there is a `[[lookup]]` or a `[[feature]]`.
    pub(super) gsub: Option<Layout>,
    pub(super) gpos: Option<Layout>,
    pub(super) index: LookupIndex<'a>,
    /// The strings of the features, from [`FIRST_NAME_ID`].
    pub(super) strings: Vec<String>,
    pub(super) max_context: usize,
    /// The marks of `mark_to_*` and the ligatures of `ligature`.
    pub(super) marks: BTreeSet<u16>,
    pub(super) ligatures: BTreeSet<u16>,
}

/// The names of mark classes and mark sets that lookups refer to.
pub(super) struct MarkFilters<'a> {
    pub(super) classes: BTreeMap<&'a str, u16>,
    pub(super) sets: BTreeMap<&'a str, u16>,
}

pub(super) fn resolve<'a>(
    names: &Names<'_>,
    values: &Values<'_>,
    manifest: &'a Manifest,
    switches: Vec<Switch>,
    filters: &MarkFilters<'_>,
    older: Older,
) -> Result<Resolved<'a>> {
    let (lookups, features) = (&manifest.lookups, &manifest.features);
    let empty_scripts = &manifest.cut.scripts;
    if lookups.is_empty()
        && features.is_empty()
        && switches.is_empty()
        && empty_scripts.iter().all(BTreeSet::is_empty)
    {
        return Ok(Resolved {
            gsub: None,
            gpos: None,
            index: LookupIndex::default(),
            strings: Vec::new(),
            max_context: 0,
            marks: BTreeSet::new(),
            ligatures: BTreeSet::new(),
        });
    }
    let (mut gsub, mut gpos) = (Layout::default(), Layout::default());
    let mut registry = Registry::default();
    for (tag, lookup) in older.substitutions {
        if let Some(tag) = tag {
            let index = short(gsub.lookups.len())?;
            registry.older(&older.scripts, tag).gsub(index);
        }
        gsub.lookups.push(plain(older_rules(lookup)));
    }
    if !older.kerning.is_empty() {
        registry.older(&older.scripts, *b"kern").gpos(0);
        gpos.lookups
            .push(plain(older_kerning(&older.kerning, &older.kern_variations)));
    }

    let mut index = LookupIndex::default();
    let mut next = (gsub.lookups.len(), gpos.lookups.len());
    for entry in lookups {
        let (table, count) = match entry.rules.table() {
            Table::Gsub => (Table::Gsub, &mut next.0),
            Table::Gpos => (Table::Gpos, &mut next.1),
        };
        if index
            .0
            .insert(&entry.name, (table, short(*count)?))
            .is_some()
        {
            return Err(Error::new(
                "duplicate_lookup",
                format!("Two lookups are named {:?}.", entry.name),
            ));
        }
        *count += 1;
    }
    let (mut marks, mut ligatures) = (BTreeSet::new(), BTreeSet::new());
    let mut max_context = 0;
    for entry in lookups {
        let lookup = lookup(names, values, entry, filters, &index).map_err(|error| Error {
            message: format!("The lookup {:?}: {}", entry.name, error.message),
            ..error
        })?;
        max_context = max_context.max(lookup.rules.max_context());
        match &lookup.rules {
            Rules::MarkToBase(rules) | Rules::MarkToMark(rules) => marks.extend(rules.marks.keys()),
            Rules::MarkToLigature(rules) => marks.extend(rules.marks.keys()),
            Rules::Ligature(sets) => {
                ligatures.extend(sets.values().flatten().map(|(_, ligature)| *ligature));
            }
            _ => {}
        }
        match entry.rules.table() {
            Table::Gsub => gsub.lookups.push(lookup),
            Table::Gpos => gpos.lookups.push(lookup),
        }
    }

    let mut strings = Vec::new();
    registry.add(features, &index, &mut strings)?;
    let [gsub_scripts, gpos_scripts] = registry.finish()?;
    gsub.scripts = gsub_scripts;
    gpos.scripts = gpos_scripts;
    let switched = switches.iter().any(|switch| !switch.rules.is_empty());
    for (layout, scripts, written) in [
        (&mut gsub, &empty_scripts[0], switched),
        (&mut gpos, &empty_scripts[1], false),
    ] {
        if written || !layout.scripts.is_empty() {
            for script in scripts {
                let default = || BTreeMap::from([(DEFAULT_LANGUAGE, LangSys::default())]);
                layout.scripts.entry(*script).or_insert_with(default);
            }
        }
    }
    if switched {
        max_context = max_context.max(1);
        add_switches(&mut gsub, switches)?;
    }
    let present = |layout: Layout| (layout != Layout::default()).then_some(layout);
    Ok(Resolved {
        gsub: present(gsub),
        gpos: present(gpos),
        index,
        strings,
        max_context,
        marks,
        ligatures,
    })
}

fn short(value: usize) -> Result<u16> {
    u16::try_from(value).map_err(|_| {
        Error::new(
            "layout_overflow",
            "The manifest has more than 65535 lookups or strings.",
        )
    })
}

fn plain(rules: Rules) -> Lookup {
    Lookup {
        flag: 0,
        mark_set: None,
        rules,
    }
}

fn older_rules(lookup: compose_emoji::Lookup) -> Rules {
    use compose_emoji::Lookup;
    match lookup {
        Lookup::Single(rules) => Rules::Single(rules),
        Lookup::Multiple(rules) => Rules::Multiple(rules),
        Lookup::Alternate(rules) => Rules::Alternate(rules),
        Lookup::Ligature(sets) => Rules::Ligature(sets),
        Lookup::Context(rules) => Rules::Chain(rules),
        Lookup::Reverse(rules) => Rules::Reverse(rules),
    }
}

fn older_kerning(kerning: &KernPairs, variations: &KernVariations) -> Rules {
    let glyphs = kerning.iter().flat_map(|(left, rights)| {
        rights.iter().map(|(right, value)| {
            let first = Adjustment {
                x_advance: Value {
                    default: *value,
                    deltas: variations.get(&(*left, *right)).copied(),
                },
                ..Adjustment::default()
            };
            ((*left, *right), (first, Adjustment::default()))
        })
    });
    Rules::Pair(Pairs {
        glyphs: glyphs.collect(),
        classes: ClassPairs::new(),
    })
}

// ---------------------------------------------------------------------------
// Lookups

fn lookup(
    names: &Names<'_>,
    values: &Values<'_>,
    entry: &LookupEntry,
    filters: &MarkFilters<'_>,
    index: &LookupIndex<'_>,
) -> Result<Lookup> {
    let find = |set: &BTreeMap<&str, u16>, name: &str, key: &str| {
        set.get(name)
            .copied()
            .ok_or_else(|| invalid_manifest(format!("[gdef] has no {key} {name:?}.")))
    };
    if entry.mark_class.is_some() && entry.mark_set.is_some() {
        return Err(invalid_manifest(
            "mark_class and mark_set cannot be used together.",
        ));
    }
    let ignored = entry.ignore.iter().fold(0, |flag, ignore| {
        flag | match ignore {
            Ignore::Bases => 0x0002,
            Ignore::Ligatures => 0x0004,
            Ignore::Marks => 0x0008,
        }
    });
    let class = match &entry.mark_class {
        Some(name) => find(&filters.classes, name, "mark_classes")? << 8,
        None => 0,
    };
    let mark_set = entry
        .mark_set
        .as_deref()
        .map(|name| find(&filters.sets, name, "mark_sets"))
        .transpose()?;
    Ok(Lookup {
        flag: u16::from(entry.right_to_left)
            | ignored
            | class
            | if mark_set.is_some() { 0x0010 } else { 0 },
        mark_set,
        rules: rules(names, values, &entry.rules, index)?,
    })
}

fn rules(
    names: &Names<'_>,
    values: &Values<'_>,
    rules: &LookupRules,
    index: &LookupIndex<'_>,
) -> Result<Rules> {
    let table = rules.table();
    Ok(match rules {
        LookupRules::Single { map } => Rules::Single(names.singles(map)?),
        LookupRules::Multiple { map } => Rules::Multiple(sequences(names, map)?),
        LookupRules::Alternate { map } => Rules::Alternate(sequences(names, map)?),
        LookupRules::Ligature { rules } => Rules::Ligature(ligatures(names, rules)?),
        LookupRules::Context { rules } | LookupRules::PositionContext { rules } => {
            let rules = rules
                .iter()
                .map(|rule| context(names, index, table, [&[], &rule.input, &[]], &rule.apply))
                .collect::<Result<_>>()?;
            let rules = filled(rules, "rules")?;
            match table {
                Table::Gsub => Rules::Context(rules),
                Table::Gpos => Rules::PositionContext(rules),
            }
        }
        LookupRules::Chain { rules } | LookupRules::PositionChain { rules } => {
            let rules = rules
                .iter()
                .map(|rule| {
                    let positions = [&rule.before[..], &rule.input, &rule.after];
                    context(names, index, table, positions, &rule.apply)
                })
                .collect::<Result<_>>()?;
            let rules = filled(rules, "rules")?;
            match table {
                Table::Gsub => Rules::Chain(rules),
                Table::Gpos => Rules::PositionChain(rules),
            }
        }
        LookupRules::Reverse { rules } => {
            let rules = rules
                .iter()
                .map(|rule| {
                    Ok(Reverse {
                        backtrack: positions(names, rule.before.iter().rev())?,
                        lookahead: positions(names, rule.after.iter())?,
                        rules: names.singles(&rule.map)?,
                    })
                })
                .collect::<Result<_>>()?;
            Rules::Reverse(filled(rules, "rules")?)
        }
        LookupRules::Adjust { values: entries } => {
            let entries = entries
                .iter()
                .map(|(name, value)| Ok((names.glyph(name)?, values.adjustment(value)?)))
                .collect::<Result<Vec<_>>>()?;
            Rules::Adjust(filled(entries, "values")?.into_iter().collect())
        }
        LookupRules::Pair { pairs } => Rules::Pair(self::pairs(names, values, pairs)?),
        LookupRules::Cursive { anchors } => {
            let anchors = anchors
                .iter()
                .map(|(name, anchors)| {
                    if anchors.entry.is_none() && anchors.exit.is_none() {
                        return Err(invalid_manifest(format!(
                            "The cursive glyph {name:?} needs an entry or an exit."
                        )));
                    }
                    let point = |anchor: &Option<value::Point>| {
                        anchor.as_ref().map(|at| values.point(at)).transpose()
                    };
                    Ok((
                        names.glyph(name)?,
                        (point(&anchors.entry)?, point(&anchors.exit)?),
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            Rules::Cursive(filled(anchors, "anchors")?.into_iter().collect())
        }
        LookupRules::MarkToBase { marks, bases } => Rules::MarkToBase(attachment(
            names,
            values,
            marks,
            bases,
            "bases",
            class_anchors,
        )?),
        LookupRules::MarkToMark { marks, bases } => Rules::MarkToMark(attachment(
            names,
            values,
            marks,
            bases,
            "bases",
            class_anchors,
        )?),
        LookupRules::MarkToLigature { marks, ligatures } => Rules::MarkToLigature(attachment(
            names,
            values,
            marks,
            ligatures,
            "ligatures",
            |values, classes, components: &Vec<BTreeMap<String, value::Point>>| {
                let components = components
                    .iter()
                    .map(|points| class_anchors(values, classes, points))
                    .collect::<Result<_>>()?;
                filled(components, "The components of a ligature")
            },
        )?),
    })
}

fn sequences(
    names: &Names<'_>,
    map: &BTreeMap<String, Vec<String>>,
) -> Result<BTreeMap<u16, Vec<u16>>> {
    let entries = map
        .iter()
        .map(|(from, to)| {
            let to = filled(names.list(to)?, &format!("The glyph list of {from:?}"))?;
            Ok((names.glyph(from)?, to))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(filled(entries, "map")?.into_iter().collect())
}

fn ligatures(names: &Names<'_>, rules: &[LigatureRule]) -> Result<Ligatures> {
    let mut sets = Ligatures::new();
    let mut seen = BTreeSet::new();
    for rule in rules {
        let components = names.list(&rule.components)?;
        let Some((first, rest)) = components.split_first() else {
            return Err(empty("components"));
        };
        if !seen.insert(components.clone()) {
            return Err(invalid_manifest(format!(
                "Two rules have the components {:?}.",
                rule.components
            )));
        }
        sets.entry(*first)
            .or_default()
            .push((rest.to_vec(), names.glyph(&rule.glyph)?));
    }
    if sets.is_empty() {
        return Err(empty("rules"));
    }
    Ok(sets)
}

fn positions<'b>(
    names: &Names<'_>,
    positions: impl Iterator<Item = &'b Vec<String>>,
) -> Result<Vec<BTreeSet<u16>>> {
    positions
        .map(|glyphs| names.set(glyphs, "A position of a context"))
        .collect()
}

/// The rule of a context: the glyphs before, at and after the input in
/// reading order. The resolved backtrack has the closest glyph first.
fn context(
    names: &Names<'_>,
    index: &LookupIndex<'_>,
    table: Table,
    [before, input, after]: [&[Vec<String>]; 3],
    apply: &[ApplyLookup],
) -> Result<Context> {
    if input.is_empty() {
        return Err(empty("input"));
    }
    let records = apply
        .iter()
        .map(|record| {
            if usize::from(record.at) >= input.len() {
                return Err(invalid_manifest(format!(
                    "apply is at the position {}, but the input has {} positions from 0.",
                    record.at,
                    input.len()
                )));
            }
            let (found, lookup) = index.get(&record.lookup)?;
            if found != table {
                return Err(invalid_manifest(format!(
                    "apply refers to {:?}, a lookup of the other table.",
                    record.lookup
                )));
            }
            Ok((record.at, lookup))
        })
        .collect::<Result<_>>()?;
    Ok(Context {
        backtrack: positions(names, before.iter().rev())?,
        input: positions(names, input.iter())?,
        lookahead: positions(names, after.iter())?,
        records,
    })
}

/// The marks and the targets of an attachment. Classes are numbered in the
/// order of their names.
fn attachment<S, T>(
    names: &Names<'_>,
    values: &Values<'_>,
    marks: &BTreeMap<String, Mark>,
    targets: &BTreeMap<String, S>,
    key: &str,
    anchors: impl Fn(&Values<'_>, &BTreeMap<&str, u16>, &S) -> Result<T>,
) -> Result<Attachment<T>> {
    let class_names: BTreeSet<&str> = marks.values().map(|mark| mark.class.as_str()).collect();
    if class_names.len() > 65535 {
        return Err(invalid_manifest("The marks have more than 65535 classes."));
    }
    let classes: BTreeMap<&str, u16> = class_names.into_iter().zip(0..).collect();
    let resolved_marks = marks
        .iter()
        .map(|(name, mark)| {
            Ok((
                names.glyph(name)?,
                (classes[mark.class.as_str()], values.point(&mark.anchor)?),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let resolved_targets = targets
        .iter()
        .map(|(name, target)| Ok((names.glyph(name)?, anchors(values, &classes, target)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(Attachment {
        classes: classes.len() as u16,
        marks: filled(resolved_marks, "marks")?.into_iter().collect(),
        targets: filled(resolved_targets, key)?.into_iter().collect(),
    })
}

fn class_anchors(
    values: &Values<'_>,
    classes: &BTreeMap<&str, u16>,
    points: &BTreeMap<String, value::Point>,
) -> Result<Anchors> {
    let mut anchors = vec![None; classes.len()];
    for (class, point) in points {
        let index = classes.get(class.as_str()).ok_or_else(|| {
            invalid_manifest(format!("No mark has the class {class:?} of an anchor."))
        })?;
        anchors[usize::from(*index)] = Some(values.point(point)?);
    }
    Ok(anchors)
}

/// Makes glyph pairs of the class pairs that move the second glyph when
/// others of the same first class do not. A shaper passes over the second
/// glyph of every pair in a subtable that can move it, and a class subtable
/// ends the search for each of its first glyphs, so one first class cannot
/// be in two of them.
fn split_mixed_classes(pairs: &mut Pairs) {
    let moves = |value: &PairValue| value.1 != Adjustment::default();
    for (lefts, row) in &mut pairs.classes {
        if row.keys().all(moves) || !row.keys().any(moves) {
            continue;
        }
        for (value, rights) in row.extract_if(.., |value, _| moves(value)) {
            for left in lefts {
                for right in &rights {
                    pairs.glyphs.entry((*left, *right)).or_insert(value);
                }
            }
        }
    }
}

/// Splits the pairs into glyph pairs and class pairs. The classes are the
/// glyphs that the same rules name, so rules may share glyphs as long as no
/// two of them adjust one pair of glyphs.
fn pairs(names: &Names<'_>, values: &Values<'_>, rules: &[PairRule]) -> Result<Pairs> {
    let mut pairs = Pairs::default();
    let mut class_rules = Vec::new();
    for rule in rules {
        let left = names.set(&rule.left, "The left of a pair")?;
        let right = names.set(&rule.right, "The right of a pair")?;
        let value = (
            values.adjustment(&rule.first)?,
            values.adjustment(&rule.second)?,
        );
        if left.len() > 1 || right.len() > 1 {
            class_rules.push((left, right, value));
        } else {
            let key = (*left.first().unwrap(), *right.first().unwrap());
            if pairs.glyphs.insert(key, value).is_some() {
                return Err(invalid_manifest(format!(
                    "Two pairs have the left {:?} and the right {:?}.",
                    rule.left, rule.right
                )));
            }
        }
    }
    if rules.is_empty() {
        return Err(empty("pairs"));
    }
    let lefts = classes(class_rules.iter().map(|(left, _, _)| left).enumerate());
    for (users, left) in lefts {
        let rights = classes(users.iter().map(|rule| (*rule, &class_rules[*rule].1)));
        for (users, right) in rights {
            let [rule] = users[..] else {
                return Err(invalid_manifest(
                    "Two pairs of classes adjust the same pair of glyphs.",
                ));
            };
            let value = class_rules[rule].2;
            if value != PairValue::default() {
                pairs
                    .classes
                    .entry(left.clone())
                    .or_default()
                    .entry(value)
                    .or_default()
                    .extend(right);
            }
        }
    }
    split_mixed_classes(&mut pairs);
    if pairs == Pairs::default() {
        if rules
            .iter()
            .all(|rule| rule.first.is_zero() && rule.second.is_zero())
        {
            return Err(invalid_manifest("No pair adjusts anything."));
        }
        // The masters adjust something, but not at the fixed axes. A
        // lookup needs a rule, so one pair keeps its 0.
        let (left, right, value) = &class_rules[0];
        let pair = (*left.first().unwrap(), *right.first().unwrap());
        pairs.glyphs.insert(pair, *value);
    }
    Ok(pairs)
}

/// The glyphs of the sets, grouped by the sets that have them.
fn classes<'b>(
    sets: impl Iterator<Item = (usize, &'b BTreeSet<u16>)>,
) -> BTreeMap<Vec<usize>, BTreeSet<u16>> {
    let mut users: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for (index, set) in sets {
        for glyph in set {
            users.entry(*glyph).or_default().push(index);
        }
    }
    let mut classes: BTreeMap<Vec<usize>, BTreeSet<u16>> = BTreeMap::new();
    for (glyph, users) in users {
        classes.entry(users).or_default().insert(glyph);
    }
    classes
}

// ---------------------------------------------------------------------------
// Features

/// A feature of one language system before it is split into the tables.
#[derive(Clone, Default)]
struct Registered {
    gsub: BTreeSet<u16>,
    gpos: BTreeSet<u16>,
    required: bool,
    params: Option<Params>,
}

/// The language systems of each script, by language tag.
pub(super) type Scripts = BTreeMap<Tag, BTreeMap<Tag, LangSys>>;

/// The features of each script and language.
#[derive(Default)]
struct Registry(BTreeMap<Tag, BTreeMap<Tag, BTreeMap<Tag, Registered>>>);

/// One feature in several language systems.
struct Registration<'r> {
    registry: &'r mut Registry,
    scripts: &'r [[u8; 4]],
    tag: Tag,
}

impl Registration<'_> {
    fn each(self, add: impl Fn(&mut Registered)) {
        for script in self.scripts {
            add(self
                .registry
                .0
                .entry(Tag(*script))
                .or_default()
                .entry(DEFAULT_LANGUAGE)
                .or_default()
                .entry(self.tag)
                .or_default());
        }
    }

    fn gsub(self, index: u16) {
        self.each(|feature| {
            feature.gsub.insert(index);
        });
    }

    fn gpos(self, index: u16) {
        self.each(|feature| {
            feature.gpos.insert(index);
        });
    }
}

impl Registry {
    /// A feature of the older tables, in the default language systems.
    fn older<'r>(&'r mut self, scripts: &'r [[u8; 4]], tag: [u8; 4]) -> Registration<'r> {
        Registration {
            registry: self,
            scripts,
            tag: Tag(tag),
        }
    }

    /// Adds the `[[feature]]` entries. One that shares its tag with an
    /// older table becomes one feature with it.
    fn add(
        &mut self,
        features: &[FeatureEntry],
        index: &LookupIndex<'_>,
        strings: &mut Vec<String>,
    ) -> Result<()> {
        let mut seen = BTreeSet::new();
        for entry in features {
            let (gsub, gpos) = index.split(&entry.lookups)?;
            let params = params(entry, strings)?;
            for (script, language) in entry.scripts.iter().flat_map(|script| {
                entry
                    .languages
                    .iter()
                    .map(move |language| (script, language))
            }) {
                if !seen.insert((*script, *language, entry.tag)) {
                    return Err(Error::new(
                        "duplicate_feature",
                        format!(
                            "Two features have the tag {:?} in the script {:?} and the language {:?}.",
                            entry.tag, script, language
                        ),
                    ));
                }
                let feature = self
                    .0
                    .entry(*script)
                    .or_default()
                    .entry(*language)
                    .or_default()
                    .entry(entry.tag)
                    .or_default();
                feature.gsub.extend(&gsub);
                feature.gpos.extend(&gpos);
                feature.required = entry.required;
                feature.params = params.clone();
            }
        }
        Ok(())
    }

    /// The language systems of the GSUB and of the GPOS. A language system
    /// that is not the default has the default's features too, except the
    /// tags that it has itself.
    fn finish(mut self) -> Result<[Scripts; 2]> {
        for languages in self.0.values_mut() {
            let default = languages
                .get(&DEFAULT_LANGUAGE)
                .cloned()
                .unwrap_or_default();
            for features in languages.values_mut() {
                for (tag, feature) in &default {
                    features.entry(*tag).or_insert_with(|| feature.clone());
                }
            }
        }
        Ok([self.table(Table::Gsub)?, self.table(Table::Gpos)?])
    }

    /// The scripts of a table. A script without a feature in the table is
    /// left out; the languages of the others stay even without features, so
    /// that they do not fall back to the default language.
    fn table(&self, table: Table) -> Result<Scripts> {
        let mut scripts = Scripts::new();
        for (script, languages) in &self.0 {
            let systems = languages
                .iter()
                .map(|(language, features)| {
                    let system = lang_sys(features, table).ok_or_else(|| {
                        invalid_manifest(format!(
                            "The script {script:?} has two required features in the language {language:?}."
                        ))
                    })?;
                    Ok((*language, system))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            if systems.values().any(|system| *system != LangSys::default()) {
                scripts.insert(*script, systems);
            }
        }
        Ok(scripts)
    }
}

/// The features of a language system in one table, or `None` when two are
/// required.
fn lang_sys(features: &BTreeMap<Tag, Registered>, table: Table) -> Option<LangSys> {
    let mut system = LangSys::default();
    for (tag, feature) in features {
        // A feature without lookups goes to the GPOS when it is `size`, and
        // to the GSUB otherwise.
        let size = *tag == Tag(*b"size");
        let no_lookups = feature.gsub.is_empty() && feature.gpos.is_empty();
        let (lookups, alone) = match table {
            Table::Gsub => (&feature.gsub, no_lookups && !size),
            Table::Gpos => (&feature.gpos, size),
        };
        if lookups.is_empty() && !alone {
            continue;
        }
        let record = Feature {
            tag: *tag,
            lookups: lookups.clone(),
            params: feature.params.clone(),
        };
        if !feature.required {
            system.features.insert(record);
        } else if system.required.replace(record).is_some() {
            return None;
        }
    }
    Some(system)
}

/// The parameters of a feature. Their strings get the next name IDs.
fn params(entry: &FeatureEntry, strings: &mut Vec<String>) -> Result<Option<Params>> {
    let numbered = |prefix: &[u8; 2], last: u8| {
        let Tag([a, b, tens, ones]) = entry.tag;
        [a, b] == *prefix
            && tens.is_ascii_digit()
            && ones.is_ascii_digit()
            && (1..=last).contains(&((tens - b'0') * 10 + ones - b'0'))
    };
    let (set, variant) = (numbered(b"ss", 20), numbered(b"cv", 99));
    let refused = [
        ("label", entry.label.is_some() && !set && !variant),
        ("tooltip", entry.tooltip.is_some() && !variant),
        ("sample", entry.sample.is_some() && !variant),
        ("parameters", !entry.parameters.is_empty() && !variant),
        ("characters", !entry.characters.is_empty() && !variant),
        ("size", entry.size.is_some() && entry.tag != Tag(*b"size")),
    ];
    if let Some((key, _)) = refused.iter().find(|(_, refused)| *refused) {
        return Err(invalid_manifest(format!(
            "The feature {:?} cannot have the key {key}.",
            entry.tag
        )));
    }
    let mut name = |text: &Option<String>| -> Result<u16> {
        let Some(text) = text else { return Ok(0) };
        let id = usize::from(FIRST_NAME_ID) + strings.len();
        if id > 32767 {
            return Err(invalid_manifest(
                "The features have more strings than there are name IDs.",
            ));
        }
        super::manifest::utf16_text("feature string", Some(text.clone()), 8191)?;
        strings.push(text.clone());
        Ok(id as u16)
    };
    if set {
        return Ok(match name(&entry.label)? {
            0 => None,
            label => Some(Params::StylisticSet { label }),
        });
    }
    if variant {
        let (label, tooltip, sample) = (
            name(&entry.label)?,
            name(&entry.tooltip)?,
            name(&entry.sample)?,
        );
        let parameters = entry
            .parameters
            .iter()
            .map(|text| name(&Some(text.clone())))
            .collect::<Result<Vec<_>>>()?;
        let characters = entry
            .characters
            .iter()
            .map(|text| super::manifest::codepoint(text))
            .collect::<Result<Vec<_>>>()?;
        short(characters.len())?;
        let params = Params::CharacterVariant {
            label,
            tooltip,
            sample,
            parameters: (
                parameters.first().copied().unwrap_or(0),
                parameters.len() as u16,
            ),
            characters,
        };
        let none = Params::CharacterVariant {
            label: 0,
            tooltip: 0,
            sample: 0,
            parameters: (0, 0),
            characters: Vec::new(),
        };
        return Ok((params != none).then_some(params));
    }
    if entry.tag == Tag(*b"size") {
        let Some(size) = &entry.size else {
            return Err(invalid_manifest("The feature size needs the key size."));
        };
        let tenths = |key: &str, points: f64| -> Result<u16> {
            let value = points * 10.0;
            if (value - value.round()).abs() < 1e-6 && (1.0..=65535.0).contains(&value.round()) {
                Ok(value.round() as u16)
            } else {
                Err(invalid_manifest(format!(
                    "Use a {key} of 0.1 to 6553.5 points in steps of 0.1."
                )))
            }
        };
        let design = tenths("design size", size.design)?;
        let values = match (size.subfamily, &size.name, size.from, size.to) {
            (None, None, None, None) => [design, 0, 0, 0, 0],
            (Some(subfamily @ 1..), Some(text), Some(from), Some(to)) => [
                design,
                subfamily,
                name(&Some(text.clone()))?,
                tenths("from", from)?,
                tenths("to", to)?,
            ],
            _ => {
                return Err(invalid_manifest(
                    "Give size either only design, or subfamily (1 or more), name, from and to too.",
                ));
            }
        };
        return Ok(Some(Params::Size(values)));
    }
    Ok(None)
}
