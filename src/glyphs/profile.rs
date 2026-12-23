//! `[[profile]]` (ADR 0087): one shape of the font that a manifest builds,
//! with axes fixed and features left out.
//!
//! [`Manifest::profile`] turns a manifest into the narrower manifest of a
//! profile, which `build` takes as it takes any manifest. What the tables
//! of a manifest cannot say stays in its [`Cut`].

mod narrow;

use super::invalid_manifest;
use super::layout::Tag;
use super::manifest::{Manifest, Outline, ranged, utf16_text};
use super::variation::{Location, is_false, is_label};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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
    pub features: Option<Vec<Tag>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop_features: Option<Vec<Tag>>,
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
    /// The scripts that the GSUB and the GPOS had before features were left
    /// out. A script without a feature stays, so that its text does not get
    /// the features of the default script.
    pub(super) scripts: [BTreeSet<Tag>; 2],
}

impl Cut {
    pub(super) fn keeps(&self, feature: [u8; 4]) -> bool {
        !self.dropped.contains(&Tag(feature))
    }

    pub(super) fn drops_table(&self, table: DropTable) -> bool {
        self.profile
            .as_ref()
            .is_some_and(|profile| profile.drop_tables.contains(&table))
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
                Error::new(
                    "unknown_profile",
                    format!("The manifest has no profile named {name:?}."),
                )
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
        manifest.variation.fix_substitutions(&pins)?;
        for table in &profile.drop_tables {
            match table {
                DropTable::Base => manifest.baselines.clear(),
                DropTable::Jstf => manifest.justifications.clear(),
                DropTable::Math => manifest.math = None,
                // The build needs the entries of the other two.
                DropTable::Gdef | DropTable::Stat => {}
            }
        }
        let dropped = self.dropped(profile)?;
        manifest.cut = Cut {
            profile: Some(profile.clone()),
            pins,
            dropped,
            ..Cut::default()
        };
        if !manifest.cut.dropped.is_empty() {
            manifest.drop_features()?;
        }
        Ok(manifest)
    }

    /// The features that a profile leaves out.
    fn dropped(&self, profile: &Profile) -> Result<BTreeSet<Tag>> {
        let all = self.feature_tags();
        let listed = |tags: &[Tag]| match tags.iter().find(|tag| !all.contains(tag)) {
            Some(tag) => Err(invalid_manifest(format!(
                "The profile {:?} refers to the feature {tag:?}, which the manifest does not have.",
                profile.name
            ))),
            None => Ok(tags.iter().copied().collect::<BTreeSet<Tag>>()),
        };
        match (&profile.features, &profile.drop_features) {
            (Some(_), Some(_)) => Err(invalid_manifest(format!(
                "The profile {:?} has both features and drop_features.",
                profile.name
            ))),
            (Some(kept), None) => {
                // The glyphs that the axes switch stay without being listed.
                let mut kept = listed(kept)?;
                kept.extend([Tag(*b"rvrn"), Tag(*b"rclt")]);
                Ok(all.difference(&kept).copied().collect())
            }
            (None, Some(dropped)) => listed(dropped),
            (None, None) => Ok(BTreeSet::new()),
        }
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
