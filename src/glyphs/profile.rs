//! `[[profile]]` (ADR 0087): one shape of the font that a manifest builds,
//! with axes fixed and features left out.
//!
//! [`Manifest::profile`] turns a manifest into the narrower manifest of a
//! profile, which `build` takes as it takes any manifest. What the tables
//! of a manifest cannot say stays in its [`Cut`].

use super::invalid_manifest;
use super::manifest::{Manifest, Outline, ranged, utf16_text};
use super::variation::{Location, is_false, is_label};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

type Tag = [u8; 4];

/// One `[[profile]]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<Outline>,
    /// The axes to fix. The others stay variable.
    #[serde(default, skip_serializing_if = "Location::is_empty")]
    pub location: Location,
    /// Fixes the axes outside `location` at their defaults.
    #[serde(rename = "static", default, skip_serializing_if = "is_false")]
    pub is_static: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop_features: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop_tables: Vec<DropTable>,
}

/// A table that a profile leaves out.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DropTable {
    Gdef,
    Base,
    Jstf,
    Math,
    Stat,
}

/// What a profile takes from the font of a manifest, besides the entries
/// that [`Manifest::profile`] removed. The default takes nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Cut {
    pub(super) profile: Option<Profile>,
    /// The fixed axes.
    pub(super) pins: Location,
    /// The features left out.
    dropped: BTreeSet<Tag>,
    /// The glyphs that were not word glyphs (ADR 0049) before features
    /// were left out. A dropped alternate must not change where the word
    /// ligatures apply.
    pub(super) not_word: Vec<String>,
}

impl Cut {
    pub(super) fn keeps(&self, feature: Tag) -> bool {
        !self.dropped.contains(&feature)
    }

    pub(super) fn drops_table(&self, table: DropTable) -> bool {
        self.profile
            .as_ref()
            .is_some_and(|profile| profile.drop_tables.contains(&table))
    }
}

/// A substitution or an adjustment of a feature by glyph name.
struct Rule<'a> {
    tag: Tag,
    /// Every one of these must appear for the rule to apply.
    inputs: Vec<&'a str>,
    output: Option<&'a str>,
}

fn rules(manifest: &Manifest) -> Vec<Rule<'_>> {
    let ligatures = manifest.ligatures.iter().map(|entry| Rule {
        tag: entry.feature.tag(),
        inputs: entry.components.iter().map(String::as_str).collect(),
        output: Some(&entry.glyph),
    });
    let alternates = manifest.alternates.iter().flat_map(|entry| {
        [*b"aalt", entry.feature.tag()].map(|tag| Rule {
            tag,
            inputs: vec![entry.glyph.as_str()],
            output: Some(&entry.alternate),
        })
    });
    let contextual = manifest.contextual.iter().map(|entry| Rule {
        tag: *b"calt",
        inputs: entry
            .before
            .iter()
            .chain([&entry.input])
            .chain(&entry.after)
            .map(String::as_str)
            .collect(),
        output: Some(&entry.replacement),
    });
    let kerning = manifest.kerning.iter().map(|entry| Rule {
        tag: *b"kern",
        inputs: vec![&entry.left, &entry.right],
        output: None,
    });
    ligatures
        .chain(alternates)
        .chain(contextual)
        .chain(kerning)
        .collect()
}

/// Adds the glyphs that the rules reach from `reached`.
fn close<'a>(rules: &[Rule<'a>], reached: &mut BTreeSet<&'a str>) {
    loop {
        let before = reached.len();
        for rule in rules {
            if let Some(output) = rule.output
                && rule.inputs.iter().all(|name| reached.contains(name))
            {
                reached.insert(output);
            }
        }
        if reached.len() == before {
            return;
        }
    }
}

/// The glyphs that the `cmap` and the kept features reach. A kept feature
/// that no text would trigger keeps its rules and their glyphs, so that
/// the output still has it.
fn reached(manifest: &Manifest, cut: &Cut) -> BTreeSet<String> {
    let rules: Vec<Rule> = rules(manifest)
        .into_iter()
        .filter(|rule| cut.keeps(rule.tag))
        .collect();
    let mut reached: BTreeSet<&str> = manifest
        .glyphs
        .iter()
        .filter(|glyph| glyph.codepoint.is_some() || glyph.name == ".notdef")
        .map(|glyph| glyph.name.as_str())
        .chain(
            manifest
                .variation_sequences
                .iter()
                .map(|sequence| sequence.glyph.as_str()),
        )
        .collect();
    loop {
        close(&rules, &mut reached);
        let applies = |rule: &Rule| rule.inputs.iter().all(|name| reached.contains(name));
        let alive: BTreeSet<Tag> = rules
            .iter()
            .filter(|rule| applies(rule))
            .map(|rule| rule.tag)
            .collect();
        let idle: Vec<&str> = rules
            .iter()
            .filter(|rule| !alive.contains(&rule.tag))
            .flat_map(|rule| rule.inputs.iter().copied())
            .collect();
        if idle.is_empty() {
            return reached.into_iter().map(str::to_owned).collect();
        }
        reached.extend(idle);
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

impl Manifest {
    /// The manifest of a profile: its face, its axes and the entries that
    /// its features need.
    pub fn profile(&self, name: &str) -> Result<Manifest> {
        let profile = self
            .profiles
            .iter()
            .find(|profile| profile.name == name)
            .ok_or_else(|| {
                invalid_manifest(format!("The manifest has no profile named {name:?}."))
            })?;
        let mut pins = profile.location.clone();
        if profile.is_static {
            for axis in &self.variation.axes {
                pins.entry(axis.tag.clone()).or_insert(axis.default);
            }
        }
        let mut manifest = self.clone();
        manifest.profiles = Vec::new();
        if let Some(family) = &profile.family {
            manifest.font.family.clone_from(family);
        }
        let located = profile.location.get("wght");
        let face = &mut manifest.font.face;
        if profile.family.is_some() || profile.style.is_some() {
            // The typographic names are those of the font of `[font]`.
            (face.typographic_family, face.typographic_style) = (None, None);
        }
        face.style = profile.style.clone().or(face.style.take());
        face.weight = profile
            .weight
            .or(located.map(|value| value.round().clamp(1.0, 1000.0) as u16))
            .or(face.weight);
        face.width = profile.width.or(face.width);
        if let Some(outline) = profile.outline {
            manifest.font.outline = outline;
        }
        let dropped = self.dropped(profile)?;
        manifest.cut = Cut {
            profile: Some(profile.clone()),
            pins,
            dropped,
            not_word: Vec::new(),
        };
        if !manifest.cut.dropped.is_empty() {
            manifest.cut.not_word = not_word(self);
            manifest.drop_features();
        }
        Ok(manifest)
    }

    /// The features that a profile leaves out.
    fn dropped(&self, profile: &Profile) -> Result<BTreeSet<Tag>> {
        let all: BTreeSet<Tag> = rules(self).iter().map(|rule| rule.tag).collect();
        let listed = |tags: &[String]| {
            tags.iter()
                .map(|text| {
                    Tag::try_from(text.as_bytes())
                        .ok()
                        .filter(|tag| all.contains(tag))
                        .ok_or_else(|| {
                            invalid_manifest(format!(
                                "The profile {:?} refers to the feature {text:?}, which the manifest does not have.",
                                profile.name
                            ))
                        })
                })
                .collect::<Result<BTreeSet<Tag>>>()
        };
        match (&profile.features, &profile.drop_features) {
            (Some(_), Some(_)) => Err(invalid_manifest(format!(
                "The profile {:?} has both features and drop_features.",
                profile.name
            ))),
            (Some(kept), None) => Ok(all.difference(&listed(kept)?).copied().collect()),
            (None, Some(dropped)) => listed(dropped),
            (None, None) => Ok(BTreeSet::new()),
        }
    }

    /// Removes the entries of the dropped features, then the glyphs that
    /// nothing reaches and the entries that need them.
    fn drop_features(&mut self) {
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
        let reached = reached(self, &self.cut);
        let has = |name: &String| reached.contains(name);
        self.glyphs.retain(|glyph| has(&glyph.name));
        self.ligatures
            .retain(|entry| entry.components.iter().all(has));
        self.alternates.retain(|entry| has(&entry.glyph));
        self.contextual
            .retain(|entry| has(&entry.input) && entry.before.iter().chain(&entry.after).all(has));
        self.kerning
            .retain(|entry| has(&entry.left) && has(&entry.right));
    }

    /// Checks every profile, so that a wrong name is found when the
    /// manifest is read.
    pub(super) fn check_profiles(&self) -> Result<()> {
        let mut names = BTreeSet::new();
        for profile in &self.profiles {
            let what = format!("The profile {:?}", profile.name);
            if !is_label(&profile.name) || !names.insert(&profile.name) {
                return Err(invalid_manifest(format!(
                    "{what} has an invalid name or the name of another profile."
                )));
            }
            utf16_text("profile family", profile.family.clone(), 255)?;
            utf16_text("profile style", profile.style.clone(), 255)?;
            for (key, value, last) in [
                ("profile weight", profile.weight, 1000),
                ("profile width", profile.width, 9),
            ] {
                if let Some(value) = value {
                    ranged(key, i64::from(value), 1..=last)?;
                }
            }
            self.variation.check_location(&what, &profile.location)?;
            self.dropped(profile)?;
            let fixed = |tag: &String| profile.is_static || profile.location.contains_key(tag);
            if profile.outline.unwrap_or(self.font.outline) == Outline::Cff
                && !self.variation.axes.iter().all(|axis| fixed(&axis.tag))
            {
                return Err(invalid_manifest(format!(
                    "{what} has the outline cff, which needs every axis fixed."
                )));
            }
        }
        Ok(())
    }
}
