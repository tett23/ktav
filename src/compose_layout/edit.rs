//! The `GSUB` of fonts whose glyphs ADR 0047 edits: the coverage that
//! `alternate_conflict` compares, the features whose `FeatureParams` the
//! rewrite drops, the rewrite that registers added lookups in every
//! language system, and the view of a `GSUB` that the readback compares.

use super::gsub::{Copies, project, written};
use super::{
    BuiltLayout, FeatureRecord, LangSys, OutLangSys, Reader, Result, Selection, SourceLayout,
    Table, Written, read_layout, unsupported, write_layout,
};
use crate::compose_emoji;
use crate::font_data::Face as FontRef;
use std::collections::{BTreeMap, BTreeSet};

/// The scripts of a `GSUB` that the source font does not have.
const SCRIPTS: [[u8; 4]; 2] = [*b"DFLT", *b"latn"];

/// Reads the face's `GSUB` as composite fonts read it.
pub(crate) fn check_gsub(font: &FontRef<'_>) -> Result<()> {
    read_layout(font, Table::Gsub).map(|_| ())
}

/// The glyphs that the features with `tags` cover: the first input
/// Coverage of every subtable of every lookup that the features use,
/// inside extension lookups too (ADR 0047, 既存の GSUB への異体字の登録).
pub(crate) fn covered(font: &FontRef<'_>, tags: &[[u8; 4]]) -> Result<BTreeSet<u16>> {
    let Some(r) = Reader::of(font, b"GSUB", "GSUB") else {
        return Ok(BTreeSet::new());
    };
    let mut lookups = BTreeSet::new();
    if let Some(list) = r.offset(0, 6)? {
        for index in 0..usize::from(r.u16(list)?) {
            let record = list + 2 + index * 6;
            if !tags.contains(&r.tag(record)?) {
                continue;
            }
            let feature = r.required(list, record + 4)?;
            for lookup in 0..usize::from(r.u16(feature + 2)?) {
                lookups.insert(usize::from(r.u16(feature + 4 + lookup * 2)?));
            }
        }
    }
    let mut glyphs = BTreeSet::new();
    let Some(list) = r.offset(0, 8)? else {
        return Ok(glyphs);
    };
    for index in lookups {
        if index >= usize::from(r.u16(list)?) {
            return Err(unsupported("GSUB feature refers to a missing lookup."));
        }
        let lookup = r.required(list, list + 2 + index * 2)?;
        let kind = r.u16(lookup)?;
        for subtable in 0..usize::from(r.u16(lookup + 4)?) {
            let mut at = r.required(lookup, lookup + 6 + subtable * 2)?;
            let mut inner = kind;
            if kind == 7 {
                inner = r.u16(at + 2)?;
                at += r.u32(at + 4)? as usize;
            }
            let field = match (inner, r.u16(at)?) {
                (5, 3) => at + 6,
                (6, 3) => at + 6 + 2 * usize::from(r.u16(at + 2)?),
                _ => at + 2,
            };
            glyphs.extend(r.coverage(r.required(at, field)?)?);
        }
    }
    Ok(glyphs)
}

/// The tags of the features whose tables have `FeatureParams`, in tag
/// order without repeats.
pub(crate) fn feature_params(font: &FontRef<'_>) -> Result<Vec<[u8; 4]>> {
    let Some(r) = Reader::of(font, b"GSUB", "GSUB") else {
        return Ok(Vec::new());
    };
    let mut tags = BTreeSet::new();
    if let Some(list) = r.offset(0, 6)? {
        for index in 0..usize::from(r.u16(list)?) {
            let record = list + 2 + index * 6;
            let feature = r.required(list, record + 4)?;
            if r.u16(feature)? != 0 {
                tags.insert(r.tag(record)?);
            }
        }
    }
    Ok(tags.into_iter().collect())
}

/// Every glyph of a face mapped to itself.
fn identity(glyphs: u16) -> Copies {
    Copies {
        map: (0..glyphs).map(|glyph| ((false, glyph), glyph)).collect(),
    }
}

/// The lookups of a layout written again with their flags.
fn rewritten(layout: &SourceLayout, glyphs: u16) -> Result<Vec<Written>> {
    let copies = identity(glyphs);
    layout
        .lookups
        .iter()
        .map(|lookup| {
            written(
                &project(lookup, &copies, &[false], 0)?,
                lookup.flag,
                lookup.mark_set,
            )
        })
        .collect()
}

pub(super) fn out_lang(layout: &SourceLayout, lang: &LangSys) -> OutLangSys {
    let record = |index: u16| -> FeatureRecord { layout.features[usize::from(index)].clone() };
    let mut features: BTreeMap<[u8; 4], BTreeSet<u16>> = BTreeMap::new();
    for index in &lang.features {
        let (tag, lookups) = record(*index);
        features.entry(tag).or_default().extend(lookups);
    }
    OutLangSys {
        required: lang.required.map(record),
        features,
    }
}

/// The output `GSUB` of an edit (ADR 0047): the source lookups with their
/// numbers, then the added lookups, each registered under its tags in every
/// language system of the source, default ones included. A language system
/// that has a feature of the tag gets the lookup after the feature's own.
/// Without a source `GSUB`, or with one without scripts, the added features
/// go to the default language systems of `DFLT` and `latn` (ADR 0046).
pub(crate) fn edited_gsub(font: &FontRef<'_>, added: &BuiltLayout) -> Result<Vec<u8>> {
    let glyphs = font
        .num_glyphs()
        .map_err(|error| unsupported(error.to_string()))? as u16;
    let layout = read_layout(font, Table::Gsub)?;
    let mut lookups = match &layout {
        Some(layout) => rewritten(layout, glyphs)?,
        None => Vec::new(),
    };
    let first = lookups.len();
    lookups.extend(added.iter().map(|(parts, _)| Written {
        flag: 0,
        mark_set: None,
        parts: parts.clone(),
    }));
    // The language systems that get the added features: (script, language).
    let mut selection: Selection = BTreeMap::new();
    let mut targets: Vec<([u8; 4], Option<[u8; 4]>)> = Vec::new();
    if let Some(layout) = &layout {
        for (tag, script) in &layout.scripts {
            let default = script
                .default
                .as_ref()
                .map(|lang| out_lang(layout, lang))
                .unwrap_or_default();
            if script.default.is_some() {
                targets.push((*tag, None));
            }
            let languages = script
                .languages
                .iter()
                .map(|(language, lang)| {
                    targets.push((*tag, Some(*language)));
                    (*language, out_lang(layout, lang))
                })
                .collect();
            selection.insert(*tag, (default, languages));
        }
    }
    if selection.is_empty() {
        for script in SCRIPTS {
            selection.insert(script, (OutLangSys::default(), BTreeMap::new()));
            targets.push((script, None));
        }
    }
    for (script, language) in targets {
        let (default, languages) = selection.get_mut(&script).unwrap();
        let lang = match language {
            None => default,
            Some(language) => languages.get_mut(&language).unwrap(),
        };
        for (offset, (_, tags)) in added.iter().enumerate() {
            let index = u16::try_from(first + offset)
                .map_err(|_| unsupported("The output has too many GSUB lookups."))?;
            for tag in tags {
                match &mut lang.required {
                    Some((required, lookups)) if required == tag => {
                        lookups.push(index);
                        lookups.sort_unstable();
                        lookups.dedup();
                    }
                    _ => {
                        lang.features.entry(*tag).or_default().insert(index);
                    }
                }
            }
        }
    }
    write_layout(&selection, &lookups, Table::Gsub)
}

/// A language system of a `GSUB`: script, language (`None` for the
/// default) and the lookups of each feature tag, the required one too.
pub(crate) type SystemFeatures = ([u8; 4], Option<[u8; 4]>, BTreeMap<[u8; 4], BTreeSet<u16>>);

/// A lookup as the readback compares it: its type, flag, mark set and
/// subtables.
pub(crate) type LookupView = (u16, u16, Option<u16>, Vec<(u16, Vec<u8>)>);

/// A `GSUB` as the readback of ADR 0047 compares it: each lookup's type,
/// flag, mark set and subtables written again from the rules that
/// `read_layout` reads, and the features of each language system.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GsubView {
    pub(crate) lookups: Vec<LookupView>,
    pub(crate) systems: Vec<SystemFeatures>,
}

pub(crate) fn gsub_view(font: &FontRef<'_>) -> Result<Option<GsubView>> {
    let Some(layout) = read_layout(font, Table::Gsub)? else {
        return Ok(None);
    };
    let glyphs = font
        .num_glyphs()
        .map_err(|error| unsupported(error.to_string()))? as u16;
    let copies = identity(glyphs);
    let lookups = layout
        .lookups
        .iter()
        .map(|lookup| {
            let projected = project(lookup, &copies, &[false], 0)?;
            Ok((
                lookup.kind,
                lookup.flag,
                lookup.mark_set,
                compose_emoji::lookup_subtables(&projected)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let features = |lang: &LangSys| {
        let mut map: BTreeMap<[u8; 4], BTreeSet<u16>> = BTreeMap::new();
        for index in lang.required.iter().chain(&lang.features) {
            let (tag, lookups) = &layout.features[usize::from(*index)];
            map.entry(*tag).or_default().extend(lookups);
        }
        map
    };
    let mut systems = Vec::new();
    for (tag, script) in &layout.scripts {
        if let Some(lang) = &script.default {
            systems.push((*tag, None, features(lang)));
        }
        for (language, lang) in &script.languages {
            systems.push((*tag, Some(*language), features(lang)));
        }
    }
    Ok(Some(GsubView { lookups, systems }))
}
