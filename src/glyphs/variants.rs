//! Glyph variants (ADR 0046): `[[variation_sequence]]` for cmap format 14
//! and `[[alternate]]` for GSUB single substitutions with an `aalt` list.
//!
//! The build manifest (ADR 0045) and the edit manifest (ADR 0047) share
//! these tables. Glyph references stay text here: each caller resolves
//! them to glyph ids with its own rules and passes the resolver in, and
//! the checks that need glyph ids run after that resolution.

use super::invalid_manifest;
use super::manifest::codepoint;
use crate::compose_emoji::Lookup;
use crate::compose_ttf::Sequence;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One `[[variation_sequence]]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VariationSequence {
    #[serde(serialize_with = "codepoint_text")]
    pub base: u32,
    #[serde(serialize_with = "codepoint_text")]
    pub selector: u32,
    pub glyph: String,
}

/// One `[[alternate]]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Alternate {
    pub glyph: String,
    pub alternate: String,
    pub feature: AlternateFeature,
}

/// The feature of an alternate. The order is the order of the lookups:
/// `salt`, `ss01` to `ss20`, `cv01` to `cv99`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AlternateFeature {
    Salt,
    /// `ss01` to `ss20`.
    StylisticSet(u8),
    /// `cv01` to `cv99`.
    CharacterVariant(u8),
}

impl AlternateFeature {
    /// The feature of a tag in ADR 0046's table, if it is one.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let number = |prefix: &str, last: u8| {
            tag.strip_prefix(prefix)
                .filter(|digits| digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|digits| digits.parse::<u8>().ok())
                .filter(|number| (1..=last).contains(number))
        };
        if tag == "salt" {
            Some(AlternateFeature::Salt)
        } else if let Some(number) = number("ss", 20) {
            Some(AlternateFeature::StylisticSet(number))
        } else {
            number("cv", 99).map(AlternateFeature::CharacterVariant)
        }
    }

    pub fn tag(self) -> [u8; 4] {
        let numbered = |prefix: &[u8; 2], number: u8| {
            [prefix[0], prefix[1], b'0' + number / 10, b'0' + number % 10]
        };
        match self {
            AlternateFeature::Salt => *b"salt",
            AlternateFeature::StylisticSet(number) => numbered(b"ss", number),
            AlternateFeature::CharacterVariant(number) => numbered(b"cv", number),
        }
    }
}

impl Serialize for AlternateFeature {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(std::str::from_utf8(&self.tag()).unwrap_or_default())
    }
}

fn codepoint_text<S: serde::Serializer>(
    value: &u32,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&format!("U+{value:04X}"))
}

/// `[[variation_sequence]]` as TOML gives it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawVariationSequence {
    base: String,
    selector: String,
    glyph: String,
}

/// `[[alternate]]` as TOML gives it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawAlternate {
    glyph: String,
    alternate: String,
    feature: String,
}

/// Whether a codepoint is a variation selector: U+FE00 to U+FE0F, or
/// U+E0100 to U+E01EF.
fn is_selector(value: u32) -> bool {
    (0xFE00..=0xFE0F).contains(&value) || (0xE0100..=0xE01EF).contains(&value)
}

pub(crate) fn variation_sequence(raw: RawVariationSequence) -> Result<VariationSequence> {
    let base = codepoint(&raw.base)?;
    let selector = codepoint(&raw.selector)
        .ok()
        .filter(|value| is_selector(*value))
        .ok_or_else(|| {
            invalid_manifest(format!(
                "Use a selector from U+FE00 to U+FE0F or from U+E0100 to U+E01EF, not {:?}.",
                raw.selector
            ))
        })?;
    Ok(VariationSequence {
        base,
        selector,
        glyph: raw.glyph,
    })
}

pub(crate) fn alternate(raw: RawAlternate) -> Result<Alternate> {
    let feature = AlternateFeature::from_tag(&raw.feature).ok_or_else(|| {
        invalid_manifest(format!(
            "Use salt, ss01 to ss20 or cv01 to cv99 as the alternate feature, not {:?}.",
            raw.feature
        ))
    })?;
    Ok(Alternate {
        glyph: raw.glyph,
        alternate: raw.alternate,
        feature,
    })
}

/// Refuses two sequences of one base and selector.
pub(crate) fn check_sequences(sequences: &[VariationSequence]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for sequence in sequences {
        if !seen.insert((sequence.base, sequence.selector)) {
            return Err(Error::new(
                "duplicate_variation_sequence",
                format!(
                    "Two variation sequences have U+{:04X} U+{:04X}.",
                    sequence.base, sequence.selector
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn unknown_glyph(name: &str) -> Error {
    Error::new(
        "unknown_glyph",
        format!("A glyph variant refers to the missing glyph {name:?}."),
    )
}

/// The format 14 records of the sequences (ADR 0046, 異体字シーケンス).
/// `resolve` gives the glyph id of a reference, and `mapped` the glyph of
/// a character in the output cmap. A sequence whose glyph is the base's
/// glyph is a default mapping (`None`).
pub(crate) fn sequences(
    sequences: &[VariationSequence],
    resolve: &dyn Fn(&str) -> Result<u16>,
    mapped: &dyn Fn(u32) -> Option<u16>,
) -> Result<Vec<Sequence>> {
    check_sequences(sequences)?;
    sequences
        .iter()
        .map(|sequence| {
            let glyph = resolve(&sequence.glyph)?;
            let default = mapped(sequence.base).ok_or_else(|| {
                Error::new(
                    "base_not_mapped",
                    format!(
                        "The output cmap does not map the variation sequence base U+{:04X}.",
                        sequence.base
                    ),
                )
            })?;
            Ok((
                sequence.base,
                sequence.selector,
                (glyph != default).then_some(glyph),
            ))
        })
        .collect()
}

/// The alternates resolved to glyph ids, in manifest order: the glyph, the
/// alternate and the feature.
pub(crate) type Resolved = Vec<(u16, u16, AlternateFeature)>;

/// Resolves the alternates and refuses an alternate of a glyph to itself
/// and two alternates of one glyph under one feature. The checks compare
/// glyph ids, so two references to one glyph are the same glyph.
pub(crate) fn resolve_alternates(
    alternates: &[Alternate],
    resolve: &dyn Fn(&str) -> Result<u16>,
) -> Result<Resolved> {
    let mut seen = BTreeSet::new();
    alternates
        .iter()
        .map(|entry| {
            let glyph = resolve(&entry.glyph)?;
            let alternate = resolve(&entry.alternate)?;
            if glyph == alternate {
                return Err(invalid_manifest(format!(
                    "The alternate {:?} of {:?} is the same glyph.",
                    entry.alternate, entry.glyph
                )));
            }
            if !seen.insert((entry.feature, glyph)) {
                return Err(Error::new(
                    "duplicate_alternate",
                    format!(
                        "Two {} alternates have the glyph {:?}.",
                        String::from_utf8_lossy(&entry.feature.tag()),
                        entry.glyph
                    ),
                ));
            }
            Ok((glyph, alternate, entry.feature))
        })
        .collect()
}

/// The lookups of resolved alternates in their order (ADR 0046, 用字系と
/// 機能の登録): `aalt`, then one single substitution per feature in
/// `salt`, `ss01`..`ss20`, `cv01`..`cv99` order. Empty without alternates.
pub(crate) fn alternate_lookups(resolved: &Resolved) -> Vec<([u8; 4], Lookup)> {
    if resolved.is_empty() {
        return Vec::new();
    }
    let mut candidates: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
    let mut features: BTreeMap<AlternateFeature, BTreeMap<u16, u16>> = BTreeMap::new();
    for &(glyph, alternate, feature) in resolved {
        let list = candidates.entry(glyph).or_default();
        if !list.contains(&alternate) {
            list.push(alternate);
        }
        features
            .entry(feature)
            .or_default()
            .insert(glyph, alternate);
    }
    std::iter::once((*b"aalt", Lookup::Alternate(candidates)))
        .chain(
            features
                .into_iter()
                .map(|(feature, rules)| (feature.tag(), Lookup::Single(rules))),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adr0046_i3_feature_tags_round_trip_at_the_ends_of_the_table() {
        for tag in ["salt", "ss01", "ss20", "cv01", "cv99"] {
            let feature = AlternateFeature::from_tag(tag).unwrap();
            assert_eq!(&feature.tag(), tag.as_bytes());
        }
        for tag in ["ss00", "ss21", "cv00", "cv100", "ss1", "ss+1", "aalt"] {
            assert_eq!(AlternateFeature::from_tag(tag), None, "{tag}");
        }
        assert!(AlternateFeature::Salt < AlternateFeature::StylisticSet(1));
        assert!(AlternateFeature::StylisticSet(20) < AlternateFeature::CharacterVariant(1));
    }
}
