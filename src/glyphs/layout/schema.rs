//! The TOML shapes of `[[lookup]]` and `[[feature]]` (ADR 0086).

use crate::compose_layout::Table;
use crate::glyphs::invalid_manifest;
use crate::glyphs::manifest::name_is_valid;
use crate::glyphs::value::{Adjustment, Point};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A tag of four printable ASCII characters. A manifest may leave out the
/// spaces at its end.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tag(pub [u8; 4]);

impl Tag {
    fn parse(text: &str) -> Option<Tag> {
        let bytes = text.as_bytes();
        let printable = bytes.iter().all(|byte| (0x20..=0x7E).contains(byte));
        ((1..=4).contains(&bytes.len()) && printable).then(|| {
            let mut tag = [b' '; 4];
            tag[..bytes.len()].copy_from_slice(bytes);
            Tag(tag)
        })
    }
}

impl std::fmt::Debug for Tag {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?}", String::from_utf8_lossy(&self.0))
    }
}

impl Serialize for Tag {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&String::from_utf8_lossy(&self.0))
    }
}

impl<'de> Deserialize<'de> for Tag {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Tag::parse(&text).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "use a tag of 1 to 4 printable ASCII characters, not {text:?}"
            ))
        })
    }
}

/// One `[[lookup]]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LookupEntry {
    pub name: String,
    #[serde(flatten)]
    pub rules: LookupRules,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<Ignore>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub right_to_left: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark_class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark_set: Option<String>,
}

/// The glyphs that a lookup skips.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ignore {
    Bases,
    Ligatures,
    Marks,
}

/// The `kind` of a lookup and the keys of its rules.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LookupRules {
    Single {
        map: BTreeMap<String, String>,
    },
    Multiple {
        map: BTreeMap<String, Vec<String>>,
    },
    Alternate {
        map: BTreeMap<String, Vec<String>>,
    },
    Ligature {
        rules: Vec<LigatureRule>,
    },
    Context {
        rules: Vec<SequenceRule>,
    },
    Chain {
        rules: Vec<ChainRule>,
    },
    Reverse {
        rules: Vec<ReverseRule>,
    },
    Adjust {
        values: BTreeMap<String, Adjustment>,
    },
    Pair {
        pairs: Vec<PairRule>,
    },
    Cursive {
        anchors: BTreeMap<String, CursiveAnchors>,
    },
    MarkToBase {
        marks: BTreeMap<String, Mark>,
        bases: BTreeMap<String, BTreeMap<String, Point>>,
    },
    MarkToLigature {
        marks: BTreeMap<String, Mark>,
        /// The anchors of each component, in the order of the components.
        ligatures: BTreeMap<String, Vec<BTreeMap<String, Point>>>,
    },
    MarkToMark {
        marks: BTreeMap<String, Mark>,
        bases: BTreeMap<String, BTreeMap<String, Point>>,
    },
    PositionContext {
        rules: Vec<SequenceRule>,
    },
    PositionChain {
        rules: Vec<ChainRule>,
    },
}

impl LookupRules {
    pub(super) fn table(&self) -> Table {
        match self {
            LookupRules::Single { .. }
            | LookupRules::Multiple { .. }
            | LookupRules::Alternate { .. }
            | LookupRules::Ligature { .. }
            | LookupRules::Context { .. }
            | LookupRules::Chain { .. }
            | LookupRules::Reverse { .. } => Table::Gsub,
            _ => Table::Gpos,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LigatureRule {
    pub components: Vec<String>,
    pub glyph: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SequenceRule {
    pub input: Vec<Vec<String>>,
    #[serde(default)]
    pub apply: Vec<ApplyLookup>,
}

/// A rule with glyphs around the input, all in reading order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainRule {
    #[serde(default)]
    pub before: Vec<Vec<String>>,
    pub input: Vec<Vec<String>>,
    #[serde(default)]
    pub after: Vec<Vec<String>>,
    #[serde(default)]
    pub apply: Vec<ApplyLookup>,
}

/// A lookup that a context applies at an input position from 0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyLookup {
    pub at: u16,
    pub lookup: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverseRule {
    #[serde(default)]
    pub before: Vec<Vec<String>>,
    pub map: BTreeMap<String, String>,
    #[serde(default)]
    pub after: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairRule {
    pub left: Vec<String>,
    pub right: Vec<String>,
    #[serde(default)]
    pub first: Adjustment,
    #[serde(default)]
    pub second: Adjustment,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CursiveAnchors {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit: Option<Point>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub class: String,
    pub anchor: Point,
}

impl LookupEntry {
    /// Reads a `[[lookup]]`. The keys of its `kind` are what remains after
    /// the keys that every lookup has.
    pub(in crate::glyphs) fn read(mut table: toml::Table) -> Result<Self> {
        #[derive(Deserialize)]
        struct Common {
            name: String,
            #[serde(default)]
            ignore: Vec<Ignore>,
            #[serde(default)]
            right_to_left: bool,
            mark_class: Option<String>,
            mark_set: Option<String>,
        }
        let common: toml::Table = ["name", "ignore", "right_to_left", "mark_class", "mark_set"]
            .into_iter()
            .filter_map(|key| table.remove_entry(key))
            .collect();
        let Common {
            name,
            ignore,
            right_to_left,
            mark_class,
            mark_set,
        } = common
            .try_into()
            .map_err(|error| invalid_manifest(format!("A [[lookup]]: {error}")))?;
        if !name_is_valid(&name) || name == ".notdef" {
            return Err(invalid_manifest(format!(
                "The lookup name {name:?} must follow the rules of glyph names."
            )));
        }
        let rules = table
            .try_into()
            .map_err(|error| invalid_manifest(format!("The lookup {name:?}: {error}")))?;
        Ok(LookupEntry {
            name,
            rules,
            ignore,
            right_to_left,
            mark_class,
            mark_set,
        })
    }
}

/// One `[[feature]]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureEntry {
    pub tag: Tag,
    #[serde(default)]
    pub lookups: Vec<String>,
    #[serde(default = "default_scripts")]
    pub scripts: Vec<Tag>,
    #[serde(default = "default_languages")]
    pub languages: Vec<Tag>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<SizeFeature>,
}

fn default_scripts() -> Vec<Tag> {
    vec![Tag(*b"DFLT"), Tag(*b"latn")]
}

fn default_languages() -> Vec<Tag> {
    vec![super::DEFAULT_LANGUAGE]
}

/// The parameters of `size`, in points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SizeFeature {
    pub design: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subfamily: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<f64>,
}

impl FeatureEntry {
    /// Refuses a feature that is in no script or no language.
    pub(in crate::glyphs) fn check(&self) -> Result<()> {
        if self.scripts.is_empty() || self.languages.is_empty() {
            return Err(Error::new(
                "invalid_manifest",
                format!("The feature {:?} needs a script and a language.", self.tag),
            ));
        }
        Ok(())
    }
}
