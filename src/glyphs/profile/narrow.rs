//! The entries and the glyphs that a profile keeps (ADR 0087): the lookups
//! that its features and tables reach, and the glyphs that the `cmap`,
//! those lookups and those tables reach.

use super::super::gdef::GlyphDefinitions;
use super::super::layout::{LookupEntry, Names, Tag};
use super::super::manifest::Manifest;
use super::super::math::MathGlyph;
use super::super::opentype;
use super::{Cut, DropTable};
use crate::Result;
use crate::compose_layout::Table;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// A substitution or an adjustment of an older table by glyph name.
struct Rule {
    tag: [u8; 4],
    /// Every one of these must appear for the rule to apply.
    inputs: Vec<String>,
    output: Option<String>,
}

/// The rules of the tables before ADR 0086.
fn rules(manifest: &Manifest) -> Vec<Rule> {
    let ligatures = manifest.ligatures.iter().map(|entry| Rule {
        tag: entry.feature.tag(),
        inputs: entry.components.clone(),
        output: Some(entry.glyph.clone()),
    });
    let alternates = manifest.alternates.iter().flat_map(|entry| {
        [*b"aalt", entry.feature.tag()].map(|tag| Rule {
            tag,
            inputs: vec![entry.glyph.clone()],
            output: Some(entry.alternate.clone()),
        })
    });
    let contextual = manifest.contextual.iter().map(|entry| Rule {
        tag: *b"calt",
        inputs: [
            &entry.before[..],
            std::slice::from_ref(&entry.input),
            &entry.after,
        ]
        .concat(),
        output: Some(entry.replacement.clone()),
    });
    let kerning = manifest.kerning.iter().map(|entry| Rule {
        tag: *b"kern",
        inputs: vec![entry.left.clone(), entry.right.clone()],
        output: None,
    });
    ligatures
        .chain(alternates)
        .chain(contextual)
        .chain(kerning)
        .collect()
}

/// The glyphs that an expanded lookup needs for any of its rules.
fn inputs(lookup: &LookupEntry) -> BTreeSet<String> {
    let inputs = RefCell::new(BTreeSet::new());
    lookup.narrowed(&|name| {
        inputs.borrow_mut().insert(name.to_owned());
        true
    });
    inputs.into_inner()
}

/// The larger glyphs and the parts of a glyph.
fn stretched(entry: &MathGlyph) -> impl Iterator<Item = &String> {
    [&entry.vertical, &entry.horizontal]
        .into_iter()
        .flatten()
        .flat_map(|stretch| {
            let parts = stretch.assembly.iter().map(|part| &part.glyph);
            stretch.variants.iter().chain(parts)
        })
}

/// The glyphs that a font without the dropped features reaches.
struct Reach<'a> {
    manifest: &'a Manifest,
    rules: Vec<Rule>,
    lookups: BTreeMap<&'a str, &'a LookupEntry>,
    glyphs: BTreeSet<String>,
}

impl Reach<'_> {
    fn has(&self, name: &str) -> bool {
        self.glyphs.contains(name)
    }

    fn applies(&self, rule: &Rule) -> bool {
        rule.inputs.iter().all(|name| self.has(name))
    }

    /// Adds what the rules make of the glyphs, until nothing is new.
    fn grow(&mut self) {
        loop {
            let mut made: Vec<String> = self
                .rules
                .iter()
                .filter(|rule| self.applies(rule))
                .filter_map(|rule| rule.output.clone())
                .collect();
            for lookup in self.lookups.values() {
                if let Some(lookup) = lookup.narrowed(&|name| self.has(name)) {
                    made.extend(lookup.outputs().into_iter().cloned());
                }
            }
            for entry in &self.manifest.variation.substitutions {
                let map = entry.map.iter().filter(|(from, _)| self.has(from));
                made.extend(map.map(|(_, to)| to.clone()));
            }
            for entry in self.manifest.math.iter().flat_map(|math| &math.glyphs) {
                if self.has(&entry.name) {
                    made.extend(stretched(entry).cloned());
                }
            }
            let before = self.glyphs.len();
            self.glyphs.extend(made);
            if self.glyphs.len() == before {
                return;
            }
        }
    }

    /// The glyphs that the features and the lookups of `JSTF` need that no
    /// text would trigger. They stay, so that the output has them.
    fn idle(&self) -> BTreeSet<String> {
        let mut idle = BTreeSet::new();
        let alive: BTreeSet<[u8; 4]> = self
            .rules
            .iter()
            .filter(|rule| self.applies(rule))
            .map(|rule| rule.tag)
            .collect();
        for rule in &self.rules {
            if !alive.contains(&rule.tag) {
                idle.extend(rule.inputs.iter().cloned());
            }
        }
        let mut need = |names: &[&String]| {
            let lookups: Vec<_> = names
                .iter()
                .map(|name| self.lookups[name.as_str()])
                .collect();
            if !lookups
                .iter()
                .any(|lookup| lookup.narrowed(&|name| self.has(name)).is_some())
            {
                idle.extend(lookups.into_iter().flat_map(inputs));
            }
        };
        for feature in &self.manifest.features {
            need(&feature.lookups.iter().collect::<Vec<_>>());
        }
        for name in justified(self.manifest) {
            need(&[name]);
        }
        let substitutions = &self.manifest.variation.substitutions;
        for entry in substitutions {
            let same = substitutions.iter().filter(|other| other.tag == entry.tag);
            if !same
                .flat_map(|other| other.map.keys())
                .any(|name| self.has(name))
            {
                idle.extend(entry.map.keys().cloned());
            }
        }
        idle
    }
}

/// The lookups that `JSTF` turns on and off.
fn justified(manifest: &Manifest) -> impl Iterator<Item = &String> {
    manifest
        .justifications
        .iter()
        .flat_map(|entry| &entry.priorities)
        .flat_map(|priority| {
            [
                &priority.shrink_enable,
                &priority.shrink_disable,
                &priority.extend_enable,
                &priority.extend_disable,
            ]
        })
        .flatten()
}

/// The glyphs that the `cmap` and the kept features and tables reach.
fn reached(manifest: &Manifest, cut: &Cut) -> BTreeSet<String> {
    let mapped = manifest
        .glyphs
        .iter()
        .filter(|glyph| glyph.codepoint.is_some() || glyph.name == ".notdef")
        .map(|glyph| &glyph.name);
    let sequences = manifest
        .variation_sequences
        .iter()
        .map(|entry| &entry.glyph);
    let extenders = manifest
        .justifications
        .iter()
        .flat_map(|entry| &entry.extenders);
    let mut reach = Reach {
        manifest,
        rules: rules(manifest)
            .into_iter()
            .filter(|rule| cut.keeps(rule.tag))
            .collect(),
        lookups: manifest
            .lookups
            .iter()
            .map(|lookup| (lookup.name.as_str(), lookup))
            .collect(),
        glyphs: mapped.chain(sequences).chain(extenders).cloned().collect(),
    };
    loop {
        reach.grow();
        let before = reach.glyphs.len();
        let idle = reach.idle();
        reach.glyphs.extend(idle);
        if reach.glyphs.len() == before {
            return reach.glyphs;
        }
    }
}

/// The glyphs that ADR 0049 leaves out of the word glyphs, by name.
fn not_word(manifest: &Manifest) -> Vec<String> {
    let separators = &manifest.font.word_separators;
    let mut names: BTreeSet<&str> = manifest
        .glyphs
        .iter()
        .filter(|glyph| {
            glyph
                .codepoint
                .is_some_and(|code| separators.contains(&code))
        })
        .map(|glyph| glyph.name.as_str())
        .chain(
            manifest
                .variation_sequences
                .iter()
                .filter(|sequence| separators.contains(&sequence.base))
                .map(|sequence| sequence.glyph.as_str()),
        )
        .chain([".notdef"])
        .collect();
    loop {
        let before = names.len();
        for entry in &manifest.alternates {
            if names.contains(entry.glyph.as_str()) {
                names.insert(&entry.alternate);
            }
        }
        if names.len() == before {
            return names.into_iter().map(str::to_owned).collect();
        }
    }
}

/// The scripts of the GSUB and of the GPOS of a manifest with `[[feature]]`.
fn scripts(manifest: &Manifest) -> [BTreeSet<Tag>; 2] {
    let (mut gsub, mut gpos) = (BTreeSet::new(), BTreeSet::new());
    if manifest.features.is_empty() {
        return [gsub, gpos];
    }
    let tables: BTreeMap<&str, Table> = manifest
        .lookups
        .iter()
        .map(|lookup| (lookup.name.as_str(), lookup.table()))
        .collect();
    for feature in &manifest.features {
        let mut used: Vec<Table> = feature
            .lookups
            .iter()
            .filter_map(|name| tables.get(name.as_str()).copied())
            .collect();
        if feature.tag == Tag(*b"size") {
            used.push(Table::Gpos);
        } else if used.is_empty() {
            used.push(Table::Gsub);
        }
        for table in used {
            match table {
                Table::Gsub => gsub.extend(&feature.scripts),
                Table::Gpos => gpos.extend(&feature.scripts),
            }
        }
    }
    for rule in rules(manifest) {
        let scripts = super::super::SCRIPTS.map(Tag);
        match rule.output {
            Some(_) => gsub.extend(scripts),
            None => gpos.extend(scripts),
        }
    }
    [gsub, gpos]
}

/// The glyph classes that the lookups of a manifest give, written out: the
/// classes must stay when the lookups do not.
fn classified(manifest: &Manifest) -> GlyphDefinitions {
    let mut gdef = manifest.gdef.clone().unwrap_or_default();
    let mut known: BTreeSet<String> = [&gdef.bases, &gdef.ligatures, &gdef.marks, &gdef.components]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    let mut add = |class: &mut Vec<String>, names: Vec<&String>| {
        for name in names {
            if known.insert(name.clone()) {
                class.push(name.clone());
            }
        }
    };
    for lookup in &manifest.lookups {
        add(&mut gdef.marks, lookup.marks());
    }
    for lookup in &manifest.lookups {
        add(&mut gdef.ligatures, lookup.ligatures());
    }
    gdef
}

impl Manifest {
    /// The tags of the features of the font.
    pub(super) fn feature_tags(&self) -> BTreeSet<Tag> {
        let older = rules(self).into_iter().map(|rule| Tag(rule.tag));
        let features = self.features.iter().map(|feature| feature.tag);
        let substitutions = self.variation.substitutions.iter();
        older
            .chain(features)
            .chain(substitutions.map(|entry| Tag(entry.tag.tag())))
            .collect()
    }

    /// Removes the entries of the dropped features, then the lookups and
    /// the glyphs that nothing reaches and the entries that need them.
    pub(super) fn drop_features(&mut self) -> Result<()> {
        let has_gdef = !self.lookups.is_empty() || !self.features.is_empty() || self.gdef.is_some();
        self.cut.not_word = not_word(self);
        self.cut.scripts = scripts(self);
        self.expand_groups()?;
        if has_gdef && !self.cut.drops_table(DropTable::Gdef) {
            self.gdef = Some(classified(self));
        }

        let cut = &self.cut;
        self.ligatures
            .retain(|entry| cut.keeps(entry.feature.tag()));
        self.alternates
            .retain(|entry| cut.keeps(*b"aalt") || cut.keeps(entry.feature.tag()));
        if !cut.keeps(*b"calt") {
            self.contextual.clear();
        }
        if !cut.keeps(*b"kern") {
            self.kerning.clear();
        }
        self.features.retain(|entry| cut.keeps(entry.tag.0));
        let substitutions = &mut self.variation.substitutions;
        for entry in &mut *substitutions {
            if !cut.keeps(entry.tag.tag()) {
                entry.map.clear();
            }
        }
        // An empty one only matters before others.
        while substitutions.pop_if(|entry| entry.map.is_empty()).is_some() {}
        self.drop_lookups();

        let reached = reached(self, &self.cut);
        self.keep_glyphs(&reached);
        self.drop_lookups();
        Ok(())
    }

    /// Writes the glyphs of groups where the groups are used.
    fn expand_groups(&mut self) -> Result<()> {
        let source = self.clone();
        let ids = opentype::glyph_ids(&source);
        let mut order = vec![".notdef"; ids.len() + 1];
        for (name, id) in &ids {
            order[usize::from(*id)] = name;
        }
        let names = Names::new(ids, &source.groups)?;
        for lookup in &mut self.lookups {
            *lookup = lookup.expanded(&names, &order)?;
        }
        let list = |items: &mut Vec<String>| -> Result<()> {
            let glyphs = names.list(items)?.into_iter();
            *items = glyphs
                .map(|glyph| order[usize::from(glyph)].to_owned())
                .collect();
            Ok(())
        };
        if let Some(gdef) = &mut self.gdef {
            [
                &mut gdef.bases,
                &mut gdef.ligatures,
                &mut gdef.marks,
                &mut gdef.components,
            ]
            .into_iter()
            .chain(gdef.mark_classes.values_mut())
            .chain(gdef.mark_sets.values_mut())
            .try_for_each(list)?;
        }
        for entry in &mut self.justifications {
            list(&mut entry.extenders)?;
        }
        for entry in &mut self.variation.substitutions {
            let singles = names.singles(&entry.map)?.into_iter();
            let name = |glyph: u16| order[usize::from(glyph)].to_owned();
            entry.map = singles.map(|(from, to)| (name(from), name(to))).collect();
        }
        for entry in self.math.iter_mut().flat_map(|math| &mut math.glyphs) {
            [&mut entry.vertical, &mut entry.horizontal]
                .into_iter()
                .flatten()
                .try_for_each(|stretch| list(&mut stretch.variants))?;
        }
        self.groups.clear();
        Ok(())
    }

    /// Removes the lookups that no feature, no table and no kept lookup
    /// uses.
    fn drop_lookups(&mut self) {
        let mut used: BTreeSet<String> = self
            .features
            .iter()
            .flat_map(|feature| &feature.lookups)
            .chain(justified(self))
            .cloned()
            .collect();
        loop {
            let before = used.len();
            for lookup in &mut self.lookups {
                if used.contains(&lookup.name) {
                    lookup.retain_calls(|name| {
                        used.insert(name.to_owned());
                        true
                    });
                }
            }
            if used.len() == before {
                break;
            }
        }
        self.lookups.retain(|lookup| used.contains(&lookup.name));
    }

    /// Removes the glyphs outside `reached` and what needs them.
    fn keep_glyphs(&mut self, reached: &BTreeSet<String>) {
        let has = |name: &String| reached.contains(name);
        self.glyphs.retain(|glyph| has(&glyph.name));
        self.ligatures
            .retain(|entry| entry.components.iter().all(has));
        self.alternates.retain(|entry| has(&entry.glyph));
        self.contextual
            .retain(|entry| has(&entry.input) && entry.before.iter().chain(&entry.after).all(has));
        self.kerning
            .retain(|entry| has(&entry.left) && has(&entry.right));
        for entry in &mut self.variation.substitutions {
            entry.map.retain(|from, _| has(from));
        }

        self.lookups = self
            .lookups
            .iter()
            .filter_map(|lookup| lookup.narrowed(&|name| reached.contains(name)))
            .collect();
        let alive: BTreeSet<String> = self
            .lookups
            .iter()
            .map(|lookup| lookup.name.clone())
            .collect();
        for feature in &mut self.features {
            feature.lookups.retain(|name| alive.contains(name));
        }
        for lookup in &mut self.lookups {
            lookup.retain_calls(|name| alive.contains(name));
        }

        if let Some(gdef) = &mut self.gdef {
            for class in [
                &mut gdef.bases,
                &mut gdef.ligatures,
                &mut gdef.marks,
                &mut gdef.components,
            ] {
                class.retain(has);
            }
            let emptied = |sets: &mut BTreeMap<String, Vec<String>>| {
                sets.values_mut().for_each(|glyphs| glyphs.retain(has));
                let empty = sets.extract_if(.., |_, glyphs| glyphs.is_empty());
                empty.map(|(name, _)| name).collect::<BTreeSet<String>>()
            };
            let (classes, sets) = (
                emptied(&mut gdef.mark_classes),
                emptied(&mut gdef.mark_sets),
            );
            for lookup in &mut self.lookups {
                lookup.skip_marks_of(&classes, &sets);
            }
            gdef.carets.retain(|name, _| has(name));
            gdef.attach_points.retain(|name, _| has(name));
        }
        if let Some(math) = &mut self.math {
            math.glyphs.retain(|entry| has(&entry.name));
        }
    }
}
