//! `[gdef]` and the `GDEF` of a built font (ADR 0086).

use super::layout::{MarkFilters, Names, class_members, present, unexpected, unreadable};
use super::value::{Scalar, Value, Values, caret, read_value};
use super::{invalid_manifest, layout_overflow_of};
use crate::Result;
use crate::compose_layout::{Obj, class_def, coverage};
use crate::font_data::{Face, coverage_glyphs, sofel};
use serde::{Deserialize, Serialize};
use sofel::gdef::CaretValue;
use std::collections::{BTreeMap, BTreeSet};

/// `[gdef]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlyphDefinitions {
    pub bases: Vec<String>,
    pub ligatures: Vec<String>,
    pub marks: Vec<String>,
    pub components: Vec<String>,
    pub mark_classes: BTreeMap<String, Vec<String>>,
    pub mark_sets: BTreeMap<String, Vec<String>>,
    /// The x coordinates of the carets of a ligature.
    pub carets: BTreeMap<String, Vec<Scalar>>,
    /// The contour points that attach to other glyphs.
    pub attach_points: BTreeMap<String, Vec<u16>>,
}

/// A `GDEF` with glyph ids: the members of the glyph classes 1 to 4 and of
/// the mark attachment classes, the other lists, and the bytes of the
/// ItemVariationStore of ADR 0087, which are empty without deltas.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Gdef {
    pub(super) store: Vec<u8>,
    classes: BTreeMap<u16, BTreeSet<u16>>,
    mark_classes: BTreeMap<u16, BTreeSet<u16>>,
    mark_sets: Vec<BTreeSet<u16>>,
    carets: BTreeMap<u16, Vec<Value>>,
    attach_points: BTreeMap<u16, Vec<u16>>,
}

const BASE: u16 = 1;
const LIGATURE: u16 = 2;
const MARK: u16 = 3;
const COMPONENT: u16 = 4;

/// The numbers of the mark classes, from 1, and of the mark sets, from 0,
/// in the order of their names.
pub(super) fn filters(definitions: &GlyphDefinitions) -> Result<MarkFilters<'_>> {
    if definitions.mark_classes.len() > 255 {
        return Err(invalid_manifest("[gdef] has more than 255 mark_classes."));
    }
    if definitions.mark_sets.len() > 65535 {
        return Err(invalid_manifest("[gdef] has more than 65535 mark_sets."));
    }
    Ok(MarkFilters {
        classes: numbered(&definitions.mark_classes, 1),
        sets: numbered(&definitions.mark_sets, 0),
    })
}

fn numbered<T>(map: &BTreeMap<String, T>, first: u16) -> BTreeMap<&str, u16> {
    map.keys().map(String::as_str).zip(first..).collect()
}

/// Resolves the definitions for a font of `count` glyphs. `marks` and
/// `ligatures` are the glyphs that lookups use so.
pub(super) fn resolve(
    names: &Names<'_>,
    values: &Values<'_>,
    definitions: &GlyphDefinitions,
    marks: &BTreeSet<u16>,
    ligatures: &BTreeSet<u16>,
    count: u16,
) -> Result<Gdef> {
    let given = [
        (BASE, &definitions.bases),
        (LIGATURE, &definitions.ligatures),
        (MARK, &definitions.marks),
        (COMPONENT, &definitions.components),
    ]
    .into_iter()
    .map(|(class, glyphs)| Ok((class, names.list(glyphs)?.into_iter().collect())))
    .collect::<Result<Vec<_>>>()?;
    let given = class_of(given, "classes")?;
    let class = |glyph: u16| {
        given.get(&glyph).copied().or({
            if marks.contains(&glyph) {
                Some(MARK)
            } else if ligatures.contains(&glyph) {
                Some(LIGATURE)
            } else {
                (glyph != 0).then_some(BASE)
            }
        })
    };
    let classes = (0..count).filter_map(|glyph| Some((glyph, class(glyph)?)));
    let mark_classes = (1..)
        .zip(&definitions.mark_classes)
        .map(|(class, (name, glyphs))| Ok((class, names.set(glyphs, name)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(Gdef {
        store: Vec::new(),
        classes: members(classes),
        mark_classes: members(class_of(mark_classes, "mark_classes")?.into_iter()),
        mark_sets: definitions
            .mark_sets
            .iter()
            .map(|(name, glyphs)| names.set(glyphs, name))
            .collect::<Result<_>>()?,
        carets: ascending(names, &definitions.carets, "carets", |carets| {
            if !values.ascend(carets) {
                return Ok(None);
            }
            let carets = carets.iter().map(|caret| values.scalar(caret));
            carets.collect::<Result<_>>().map(Some)
        })?,
        attach_points: ascending(
            names,
            &definitions.attach_points,
            "attach_points",
            |points| Ok(points.is_sorted_by(|a, b| a < b).then(|| points.to_vec())),
        )?,
    })
}

/// The class of each glyph; a glyph has one class.
fn class_of(classes: Vec<(u16, BTreeSet<u16>)>, key: &str) -> Result<BTreeMap<u16, u16>> {
    let mut found = BTreeMap::new();
    for (class, glyphs) in classes {
        for glyph in glyphs {
            if found.insert(glyph, class).is_some() {
                return Err(invalid_manifest(format!(
                    "A glyph is in two of the {key} of [gdef]."
                )));
            }
        }
    }
    Ok(found)
}

fn members(classes: impl Iterator<Item = (u16, u16)>) -> BTreeMap<u16, BTreeSet<u16>> {
    let mut members: BTreeMap<u16, BTreeSet<u16>> = BTreeMap::new();
    for (glyph, class) in classes {
        members.entry(class).or_default().insert(glyph);
    }
    members
}

/// Lists of values that OpenType wants in ascending order. `resolve` gives
/// nothing for a list that does not ascend.
fn ascending<S, T>(
    names: &Names<'_>,
    lists: &BTreeMap<String, Vec<S>>,
    key: &str,
    resolve: impl Fn(&[S]) -> Result<Option<Vec<T>>>,
) -> Result<BTreeMap<u16, Vec<T>>> {
    lists
        .iter()
        .map(|(name, values)| {
            let resolved = resolve(values)?.filter(|values| !values.is_empty());
            let resolved = resolved.ok_or_else(|| {
                invalid_manifest(format!(
                    "The {key} of {name:?} must be one or more ascending values."
                ))
            })?;
            Ok((names.glyph(name)?, resolved))
        })
        .collect()
}

pub(super) fn write(gdef: &Gdef) -> Result<Vec<u8>> {
    let classes = |members: &BTreeMap<u16, BTreeSet<u16>>| {
        (!members.is_empty()).then(|| {
            class_def(
                &members
                    .iter()
                    .flat_map(|(class, glyphs)| glyphs.iter().map(|glyph| (*glyph, *class)))
                    .collect(),
            )
        })
    };
    let attach_list = listed(&gdef.attach_points, |points| {
        Obj::new().u16(points.len() as u16).words(points)
    });
    let caret_list = listed(&gdef.carets, |carets| {
        carets
            .iter()
            .fold(Obj::new().u16(carets.len() as u16), |obj, value| {
                obj.link(Some(caret(*value)))
            })
    });
    let varies = !gdef.store.is_empty();
    let sets = !gdef.mark_sets.is_empty();
    let minor = match (varies, sets) {
        (true, _) => 3,
        (false, true) => 2,
        (false, false) => 0,
    };
    let table = Obj::new()
        .words(&[1, minor])
        .link(classes(&gdef.classes))
        .link(attach_list)
        .link(caret_list)
        .link(classes(&gdef.mark_classes));
    let table = if sets {
        let header = Obj::new().words(&[1, gdef.mark_sets.len() as u16]);
        table.link(Some(gdef.mark_sets.iter().fold(header, |obj, glyphs| {
            obj.link32(coverage(glyphs.iter().copied()))
        })))
    } else if varies {
        table.link(None)
    } else {
        table
    };
    let table = if varies {
        table.link32(Obj::new().bytes(&gdef.store))
    } else {
        table
    };
    table.build().ok_or_else(|| layout_overflow_of("GDEF"))
}

/// A coverage of the glyphs of a map and a table for each of them.
fn listed<T>(map: &BTreeMap<u16, T>, table: impl Fn(&T) -> Obj) -> Option<Obj> {
    (!map.is_empty()).then(|| {
        map.values().fold(
            Obj::new()
                .link(Some(coverage(map.keys().copied())))
                .u16(map.len() as u16),
            |obj, value| obj.link(Some(table(value))),
        )
    })
}

pub(super) fn read(face: &Face<'_>) -> Result<Option<Gdef>> {
    let Some(data) = face.table_data(b"GDEF") else {
        return Ok(None);
    };
    let gdef = sofel::gdef::Gdef::new(data).map_err(unreadable)?;
    let classes = |table: std::result::Result<Option<_>, _>| -> Result<_> {
        let table: Option<sofel::layout::ClassDef<'_>> = table.map_err(unreadable)?;
        Ok(table.as_ref().map(class_members).unwrap_or_default())
    };
    let mut read = Gdef {
        // The writer puts the store last.
        store: match gdef.item_var_store_offset() {
            None | Some(0) => Vec::new(),
            Some(offset) => data.get(offset as usize..).ok_or_else(unexpected)?.to_vec(),
        },
        classes: classes(gdef.glyph_class_def())?,
        mark_classes: classes(gdef.mark_attach_class_def())?,
        ..Gdef::default()
    };
    if let Some(sets) = gdef.mark_glyph_sets().map_err(unreadable)? {
        read.mark_sets = (0..sets.len())
            .map(|i| {
                Ok(coverage_glyphs(&present(sets.coverage(i))?)
                    .into_iter()
                    .collect())
            })
            .collect::<Result<_>>()?;
    }
    if let Some(list) = gdef.lig_caret_list().map_err(unreadable)? {
        let glyphs = coverage_glyphs(&present(list.coverage())?);
        for (i, glyph) in glyphs.into_iter().enumerate() {
            let ligature = present(list.lig_glyph(i))?;
            let carets = (0..ligature.len())
                .map(|i| match present(ligature.caret(i))? {
                    CaretValue::Coordinate(value) => read_value(value, None),
                    CaretValue::Device(value, device) => read_value(value, device),
                    CaretValue::Point(_) => Err(unexpected()),
                })
                .collect::<Result<_>>()?;
            read.carets.insert(glyph, carets);
        }
    }
    if let Some(list) = gdef.attach_list().map_err(unreadable)? {
        let glyphs = coverage_glyphs(&present(list.coverage())?);
        for (i, glyph) in glyphs.into_iter().enumerate() {
            let points = present(list.points(i))?;
            let points = (0..points.len())
                .map(|i| points.get(i).ok_or_else(unexpected))
                .collect::<Result<_>>()?;
            read.attach_points.insert(glyph, points);
        }
    }
    Ok(Some(read))
}
