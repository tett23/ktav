//! `[[substitution]]` (ADR 0087): glyphs that change inside ranges of the
//! axes.

use super::{Axis, Location, Variation};
use crate::Result;
use crate::glyphs::invalid_manifest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One `[[substitution]]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Substitution {
    /// The first and the last value of each axis where it applies.
    pub conditions: BTreeMap<String, [f64; 2]>,
    #[serde(default)]
    pub tag: SubstitutionFeature,
    /// The glyphs to replace. A profile that drops the feature leaves the
    /// map empty, so that no later substitution applies in its place.
    pub map: BTreeMap<String, String>,
}

/// The feature that has the lookup of a substitution.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubstitutionFeature {
    #[default]
    Rvrn,
    Rclt,
}

impl SubstitutionFeature {
    pub(in crate::glyphs) fn tag(self) -> [u8; 4] {
        match self {
            SubstitutionFeature::Rvrn => *b"rvrn",
            SubstitutionFeature::Rclt => *b"rclt",
        }
    }
}

/// A condition of a FeatureVariations: the index of the axis and its first
/// and last normalized coordinate in 2.14.
pub(in crate::glyphs) type Condition = (u16, i16, i16);

impl Substitution {
    pub(super) fn check(&self, variation: &Variation) -> Result<()> {
        for (tag, range) in &self.conditions {
            for value in range {
                let end = Location::from([(tag.clone(), *value)]);
                variation.check_location("A substitution", &end)?;
            }
            if range[0] > range[1] {
                return Err(invalid_manifest(format!(
                    "A substitution has the {tag} range {range:?}, whose ends descend."
                )));
            }
        }
        if self.map.is_empty() {
            return Err(invalid_manifest("The map of a substitution is empty."));
        }
        Ok(())
    }

    /// The conditions over the free `axes` in their order.
    pub(in crate::glyphs) fn conditions(&self, axes: &[Axis]) -> Result<Vec<Condition>> {
        let mut conditions = Vec::new();
        for (axis, index) in axes.iter().zip(0..) {
            if let Some([first, last]) = self.conditions.get(&axis.tag) {
                conditions.push((index, axis.coordinate(*first)?, axis.coordinate(*last)?));
            }
        }
        Ok(conditions)
    }

    /// The substitution where the axes of `pins` are fixed: `None` when it
    /// does not apply there, and otherwise what the free axes still decide.
    /// A font compares normalized coordinates, so this does too.
    fn fixed(&self, variation: &Variation, pins: &Location) -> Result<Option<Substitution>> {
        let mut fixed = self.clone();
        for axis in &variation.axes {
            if let Some(pin) = pins.get(&axis.tag)
                && let Some([first, last]) = fixed.conditions.remove(&axis.tag)
                && !(axis.coordinate(first)?..=axis.coordinate(last)?)
                    .contains(&axis.coordinate(*pin)?)
            {
                return Ok(None);
            }
        }
        Ok(Some(fixed))
    }
}

impl Variation {
    /// Settles the substitutions at the fixed axes. The first one without a
    /// condition always applies, so it is the last one that matters.
    pub(in crate::glyphs) fn fix_substitutions(&mut self, pins: &Location) -> Result<()> {
        let mut fixed = Vec::new();
        for entry in &self.substitutions {
            if let Some(entry) = entry.fixed(self, pins)? {
                let last = entry.conditions.is_empty();
                fixed.push(entry);
                if last {
                    break;
                }
            }
        }
        self.substitutions = fixed;
        Ok(())
    }
}
