//! `[[baseline]]` and `[[justification]]`: the `BASE` and the `JSTF` of a
//! built font (ADR 0086).

use super::layout::{DEFAULT_LANGUAGE, LookupIndex, Names, Tag, present, unexpected, unreadable};
use super::value::{Scalar, coordinate, read_scalar};
use super::{invalid_manifest, layout_overflow_of};
use crate::Result;
use crate::compose_layout::Obj;
use crate::font_data::{Face, sofel};
use serde::{Deserialize, Serialize};
use sofel::base::BaseCoord;
use sofel::jstf::{JstfLangSys, JstfModKind, JstfSide};
use std::collections::{BTreeMap, BTreeSet};

/// One `[[baseline]]`: the baselines of a script on an axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    pub axis: BaselineAxis,
    pub script: Tag,
    /// The tag of the baseline that the script uses.
    pub default: Tag,
    pub values: BTreeMap<Tag, Scalar>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<Scalar>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<Scalar>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BaselineAxis {
    Horizontal,
    Vertical,
}

/// The baselines of one script.
#[derive(Debug, PartialEq, Eq)]
struct BaseScript {
    default: Tag,
    values: BTreeMap<Tag, Scalar>,
    min: Option<Scalar>,
    max: Option<Scalar>,
}

/// A `BASE`: the scripts of each axis.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Base(BTreeMap<BaselineAxis, BTreeMap<Tag, BaseScript>>);

pub(super) fn resolve_base(entries: &[Baseline]) -> Result<Option<Base>> {
    let mut axes: BTreeMap<BaselineAxis, BTreeMap<Tag, BaseScript>> = BTreeMap::new();
    for entry in entries {
        if !entry.values.contains_key(&entry.default) {
            return Err(invalid_manifest(format!(
                "The baseline of {:?} has no value for its default {:?}.",
                entry.script, entry.default
            )));
        }
        let script = BaseScript {
            default: entry.default,
            values: entry.values.clone(),
            min: entry.min,
            max: entry.max,
        };
        let scripts = axes.entry(entry.axis).or_default();
        if scripts.insert(entry.script, script).is_some() {
            return Err(invalid_manifest(format!(
                "Two baselines have the script {:?} on one axis.",
                entry.script
            )));
        }
    }
    Ok((!axes.is_empty()).then_some(Base(axes)))
}

pub(super) fn write_base(base: &Base) -> Result<Vec<u8>> {
    Obj::new()
        .words(&[1, 0])
        .link(base.0.get(&BaselineAxis::Horizontal).map(axis))
        .link(base.0.get(&BaselineAxis::Vertical).map(axis))
        .build()
        .ok_or_else(|| layout_overflow_of("BASE"))
}

/// An axis lists every tag that one of its scripts has. A script has a null
/// offset for the tags that it does not have.
fn axis(scripts: &BTreeMap<Tag, BaseScript>) -> Obj {
    let tags: BTreeSet<Tag> = scripts
        .values()
        .flat_map(|script| script.values.keys().copied())
        .collect();
    let tag_list = tags
        .iter()
        .fold(Obj::new().u16(tags.len() as u16), |obj, tag| {
            obj.tag(&tag.0)
        });
    let script_list = scripts.iter().fold(
        Obj::new().u16(scripts.len() as u16),
        |obj, (tag, script)| {
            let default = tags.iter().position(|tag| *tag == script.default);
            let header = [default.unwrap_or_default() as u16, tags.len() as u16];
            let values = tags.iter().fold(Obj::new().words(&header), |obj, tag| {
                obj.link(script.values.get(tag).map(|value| coordinate(*value)))
            });
            let extent = (script.min.is_some() || script.max.is_some()).then(|| {
                Obj::new()
                    .link(script.min.map(coordinate))
                    .link(script.max.map(coordinate))
                    .u16(0)
            });
            let table = Obj::new().link(Some(values)).link(extent).u16(0);
            obj.tag(&tag.0).link(Some(table))
        },
    );
    Obj::new().link(Some(tag_list)).link(Some(script_list))
}

pub(super) fn read_base(face: &Face<'_>) -> Result<Option<Base>> {
    let Some(data) = face.table_data(b"BASE") else {
        return Ok(None);
    };
    let base = sofel::base::Base::new(data).map_err(unreadable)?;
    let mut axes = BTreeMap::new();
    for (key, vertical) in [
        (BaselineAxis::Horizontal, false),
        (BaselineAxis::Vertical, true),
    ] {
        let Some(axis) = base.axis(vertical).map_err(unreadable)? else {
            continue;
        };
        let tags = present(axis.base_tag_list())?;
        let tag = |index: usize| tags.tag(index).map(|tag| Tag(tag.0)).ok_or_else(unexpected);
        let list = present(axis.base_script_list())?;
        let mut scripts = BTreeMap::new();
        for index in 0..list.len() {
            let script = present(list.script(index))?;
            let values = present(script.base_values())?;
            let mut read = BaseScript {
                default: tag(usize::from(values.default_baseline_index()))?,
                values: BTreeMap::new(),
                min: None,
                max: None,
            };
            for index in 0..values.len() {
                if let Some(value) = base_coord(values.coord(index))? {
                    read.values.insert(tag(index)?, value);
                }
            }
            if let Some(extent) = script.default_min_max().map_err(unreadable)? {
                read.min = base_coord(extent.min_coord())?;
                read.max = base_coord(extent.max_coord())?;
            }
            let (name, _) = list.record(index).ok_or_else(unexpected)?;
            scripts.insert(Tag(name.0), read);
        }
        axes.insert(key, scripts);
    }
    Ok(Some(Base(axes)))
}

fn base_coord(
    coord: std::result::Result<Option<BaseCoord<'_>>, sofel::ReadError>,
) -> Result<Option<Scalar>> {
    coord
        .map_err(unreadable)?
        .map(|coord| read_scalar(coord.coordinate(), coord.device().map_err(unreadable)?))
        .transpose()
}

/// One `[[justification]]`: the glyphs that extend a script and the
/// lookups that a language turns on and off, in the order of priority.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Justification {
    pub script: Tag,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Tag>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extenders: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub priorities: Vec<JustificationPriority>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JustificationPriority {
    pub shrink_enable: Vec<String>,
    pub shrink_disable: Vec<String>,
    pub extend_enable: Vec<String>,
    pub extend_disable: Vec<String>,
}

/// The lookups of a priority in the order of its offsets: for shrinking and
/// then for extending, those that the GSUB enables and disables and those
/// that the GPOS enables and disables.
type Priority = [BTreeSet<u16>; 8];

/// A `JSTF`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Jstf(BTreeMap<Tag, JstfScript>);

#[derive(Debug, Default, PartialEq, Eq)]
struct JstfScript {
    extenders: BTreeSet<u16>,
    languages: BTreeMap<Tag, Vec<Priority>>,
}

pub(super) fn resolve_jstf(
    names: &Names<'_>,
    index: &LookupIndex<'_>,
    entries: &[Justification],
) -> Result<Option<Jstf>> {
    let mut scripts: BTreeMap<Tag, JstfScript> = BTreeMap::new();
    for entry in entries {
        let extenders: BTreeSet<u16> = names.list(&entry.extenders)?.into_iter().collect();
        let priorities = entry
            .priorities
            .iter()
            .map(|priority| {
                let (a, c) = index.split(&priority.shrink_enable)?;
                let (b, d) = index.split(&priority.shrink_disable)?;
                let (e, g) = index.split(&priority.extend_enable)?;
                let (f, h) = index.split(&priority.extend_disable)?;
                Ok([a, b, c, d, e, f, g, h])
            })
            .collect::<Result<_>>()?;
        let script = scripts.entry(entry.script).or_default();
        // The extenders belong to the script, not to a language.
        if script.extenders.is_empty() {
            script.extenders = extenders;
        } else if !extenders.is_empty() && script.extenders != extenders {
            return Err(invalid_manifest(format!(
                "Two justifications give the script {:?} different extenders.",
                entry.script
            )));
        }
        let language = entry.language.unwrap_or(DEFAULT_LANGUAGE);
        if script.languages.insert(language, priorities).is_some() {
            return Err(invalid_manifest(format!(
                "Two justifications have the script {:?} and the language {language:?}.",
                entry.script
            )));
        }
    }
    Ok((!scripts.is_empty()).then_some(Jstf(scripts)))
}

pub(super) fn write_jstf(jstf: &Jstf) -> Result<Vec<u8>> {
    let list = |glyphs: &BTreeSet<u16>| {
        (!glyphs.is_empty()).then(|| {
            let glyphs: Vec<u16> = glyphs.iter().copied().collect();
            Obj::new().u16(glyphs.len() as u16).words(&glyphs)
        })
    };
    let lang_sys = |priorities: &Vec<Priority>| {
        priorities
            .iter()
            .fold(Obj::new().u16(priorities.len() as u16), |obj, priority| {
                // Four lists and no JstfMax for each side.
                obj.link(Some(priority.chunks(4).fold(Obj::new(), |obj, side| {
                    side.iter()
                        .fold(obj, |obj, lookups| obj.link(list(lookups)))
                        .link(None)
                })))
            })
    };
    let header = Obj::new().words(&[1, 0, jstf.0.len() as u16]);
    jstf.0
        .iter()
        .fold(header, |obj, (tag, script)| {
            let others = || {
                let languages = script.languages.iter();
                languages.filter(|(tag, _)| **tag != DEFAULT_LANGUAGE)
            };
            let table = Obj::new()
                .link(list(&script.extenders))
                .link(script.languages.get(&DEFAULT_LANGUAGE).map(lang_sys))
                .u16(others().count() as u16);
            let table = others().fold(table, |obj, (tag, priorities)| {
                obj.tag(&tag.0).link(Some(lang_sys(priorities)))
            });
            obj.tag(&tag.0).link(Some(table))
        })
        .build()
        .ok_or_else(|| layout_overflow_of("JSTF"))
}

pub(super) fn read_jstf(face: &Face<'_>) -> Result<Option<Jstf>> {
    let Some(data) = face.table_data(b"JSTF") else {
        return Ok(None);
    };
    let jstf = sofel::jstf::Jstf::new(data).map_err(unreadable)?;
    let mut scripts = BTreeMap::new();
    for index in 0..jstf.len() {
        let script = present(jstf.script(index))?;
        let mut read = JstfScript::default();
        if let Some(glyphs) = script.extender_glyphs().map_err(unreadable)? {
            read.extenders = (0..glyphs.len())
                .map(|i| {
                    glyphs
                        .get(i)
                        .map(|glyph| glyph.0 as u16)
                        .ok_or_else(unexpected)
                })
                .collect::<Result<_>>()?;
        }
        if let Some(system) = script.default_lang_sys().map_err(unreadable)? {
            read.languages
                .insert(DEFAULT_LANGUAGE, priorities(&system)?);
        }
        for index in 0..script.len() {
            let tag = script.lang_sys_tag(index).ok_or_else(unexpected)?;
            let system = present(script.lang_sys(index))?;
            read.languages.insert(Tag(tag.0), priorities(&system)?);
        }
        let tag = jstf.tag(index).ok_or_else(unexpected)?;
        scripts.insert(Tag(tag.0), read);
    }
    Ok(Some(Jstf(scripts)))
}

fn priorities(system: &JstfLangSys<'_>) -> Result<Vec<Priority>> {
    const LISTS: [(JstfSide, JstfModKind); 8] = [
        (JstfSide::Shrinkage, JstfModKind::EnableGsub),
        (JstfSide::Shrinkage, JstfModKind::DisableGsub),
        (JstfSide::Shrinkage, JstfModKind::EnableGpos),
        (JstfSide::Shrinkage, JstfModKind::DisableGpos),
        (JstfSide::Extension, JstfModKind::EnableGsub),
        (JstfSide::Extension, JstfModKind::DisableGsub),
        (JstfSide::Extension, JstfModKind::EnableGpos),
        (JstfSide::Extension, JstfModKind::DisableGpos),
    ];
    (0..system.len())
        .map(|index| {
            let priority = present(system.priority(index))?;
            let mut lists = Priority::default();
            for (lookups, (side, kind)) in lists.iter_mut().zip(LISTS) {
                if let Some(list) = priority.mod_list(side, kind).map_err(unreadable)? {
                    *lookups = (0..list.len())
                        .map(|i| list.get(i).ok_or_else(unexpected))
                        .collect::<Result<_>>()?;
                }
            }
            Ok(lists)
        })
        .collect()
}
