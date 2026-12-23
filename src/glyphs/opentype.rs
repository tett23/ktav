//! The OpenType tables of ADR 0086 together: their resolution from a
//! manifest, their bytes, and the readback before a font is published.

use super::layout::{self, Layout, Names, Older, Switch, Tag};
use super::profile::DropTable;
use super::value::Values;
use super::{base_jstf, gdef, invalid_manifest, invalid_output, math};
use crate::Result;
use crate::compose_layout::Table;
use crate::font_data::Face;
use crate::glyphs::Manifest;
use std::collections::{BTreeMap, BTreeSet};

/// The tables that the manifest asks for, with glyph ids and measured
/// sizes. All are `None` without the keys of ADR 0086.
pub(super) struct Tables {
    gsub: Option<Layout>,
    gpos: Option<Layout>,
    gdef: Option<gdef::Gdef>,
    base: Option<base_jstf::Base>,
    jstf: Option<base_jstf::Jstf>,
    math: Option<math::Resolved>,
    /// Whether `gsub` and `gpos` stand for the older tables too.
    pub(super) has_layout: bool,
    /// The strings of the features, from the name ID 256.
    pub(super) strings: Vec<String>,
    /// The longest context of the `[[lookup]]` entries.
    pub(super) max_context: u16,
}

/// Resolves the manifest for a font of `count` glyphs, whose boxes `bounds`
/// gives. `values` has the deltas of the older kerning already. Every error
/// of the manifest is found without the boxes.
pub(super) fn resolve(
    manifest: &Manifest,
    older: Older,
    values: &Values<'_>,
    count: u16,
    bounds: math::Bounds<'_>,
) -> Result<Tables> {
    let names = Names::new(glyph_ids(manifest), &manifest.groups)?;
    let has_rules = !manifest.lookups.is_empty() || !manifest.features.is_empty();
    let substitutions = &manifest.variation.substitutions;
    let has_layout = has_rules
        || !substitutions.is_empty()
        || !manifest.cut.scripts.iter().all(BTreeSet::is_empty);
    let switches = substitutions
        .iter()
        .map(|entry| {
            let rules = if entry.map.is_empty() {
                BTreeMap::new()
            } else {
                names.singles(&entry.map)?
            };
            Ok(Switch {
                feature: Tag(entry.tag.tag()),
                conditions: entry.conditions(values.axes())?,
                rules,
            })
        })
        .collect::<Result<_>>()?;
    let definitions = manifest.gdef.clone().unwrap_or_default();
    let resolved = layout::resolve(
        &names,
        values,
        manifest,
        switches,
        &gdef::filters(&definitions)?,
        older,
    )?;
    let mut gdef = (has_rules || manifest.gdef.is_some())
        .then(|| {
            gdef::resolve(
                &names,
                values,
                &definitions,
                &resolved.marks,
                &resolved.ligatures,
                count,
            )
        })
        .transpose()?
        .filter(|_| !manifest.cut.drops_table(DropTable::Gdef));
    let store = values.store();
    if !store.is_empty() {
        if manifest.cut.drops_table(DropTable::Gdef) {
            return Err(invalid_manifest(
                "The profile drops GDEF, which holds the deltas of the variable values.",
            ));
        }
        gdef.get_or_insert_default().store = store;
    }
    Ok(Tables {
        gdef,
        base: base_jstf::resolve_base(&manifest.baselines)?,
        jstf: base_jstf::resolve_jstf(&names, &resolved.index, &manifest.justifications)?,
        math: manifest
            .math
            .as_ref()
            .map(|math| math::resolve(&names, math, bounds))
            .transpose()?,
        has_layout,
        max_context: u16::try_from(resolved.max_context).unwrap_or(u16::MAX),
        gsub: resolved.gsub,
        gpos: resolved.gpos,
        strings: resolved.strings,
    })
}

/// The output ids of the manifest's glyphs: `.notdef` is 0, and the others
/// follow in order.
pub(super) fn glyph_ids(manifest: &Manifest) -> BTreeMap<&str, u16> {
    let (notdef, others): (Vec<&str>, Vec<&str>) = manifest
        .glyphs
        .iter()
        .map(|glyph| glyph.name.as_str())
        .partition(|name| *name == ".notdef");
    others
        .into_iter()
        .zip(1..=u16::MAX)
        .chain(notdef.into_iter().map(|name| (name, 0)))
        .collect()
}

impl Tables {
    pub(super) fn write(&self) -> Result<Vec<([u8; 4], Vec<u8>)>> {
        let gsub = self.gsub.as_ref();
        let gpos = self.gpos.as_ref();
        let tables = [
            (*b"GSUB", gsub.map(|gsub| layout::write(gsub, Table::Gsub))),
            (*b"GPOS", gpos.map(|gpos| layout::write(gpos, Table::Gpos))),
            (*b"GDEF", self.gdef.as_ref().map(gdef::write)),
            (*b"BASE", self.base.as_ref().map(base_jstf::write_base)),
            (*b"JSTF", self.jstf.as_ref().map(base_jstf::write_jstf)),
            (*b"MATH", self.math.as_ref().map(math::write)),
        ];
        tables
            .into_iter()
            .filter_map(|(tag, table)| Some((tag, table?)))
            .map(|(tag, table)| Ok((tag, table?)))
            .collect()
    }

    /// Reads the tables back and compares them with the manifest's. `names`
    /// has the strings from the name ID 256.
    pub(super) fn check(&self, bytes: &[u8], names: &[String]) -> Result<()> {
        let face = &Face::new(bytes).map_err(|error| invalid_output(error.to_string()))?;
        let same = [
            (
                "GSUB",
                !self.has_layout || layout::read(face, Table::Gsub)? == self.gsub,
            ),
            (
                "GPOS",
                !self.has_layout || layout::read(face, Table::Gpos)? == self.gpos,
            ),
            ("GDEF", gdef::read(face)? == self.gdef),
            ("BASE", base_jstf::read_base(face)? == self.base),
            ("JSTF", base_jstf::read_jstf(face)? == self.jstf),
            ("MATH", math::read(face)? == self.math),
            ("name", names_match(face, names)?),
        ];
        match same.iter().find(|(_, same)| !same) {
            Some((table, _)) => Err(invalid_output(format!(
                "The output {table} does not have the manifest's values."
            ))),
            None => Ok(()),
        }
    }
}

fn names_match(face: &Face<'_>, expected: &[String]) -> Result<bool> {
    let unreadable = |error: crate::font_data::FontError| invalid_output(error.to_string());
    let names = face.name().map_err(unreadable)?;
    let read = names
        .records()
        .filter(|record| record.name_id >= layout::FIRST_NAME_ID)
        .map(|record| Ok((record.name_id, names.string(&record).map_err(unreadable)?)))
        .collect::<Result<BTreeSet<_>>>()?;
    let expected = (layout::FIRST_NAME_ID..).zip(expected.iter().cloned());
    Ok(read == expected.collect())
}
