//! Glyphs of existing fonts edited: `ktav font edit` (ADR 0047).
//!
//! The source is a managed edition with `glyf` or `CFF ` outlines. The edit
//! keeps the glyph ids of the source: it replaces outlines, adds glyphs
//! after the source glyphs, changes metrics, removes cmap mappings and adds
//! the glyph variants of ADR 0046. `glyf` descriptions that the edit does
//! not reach are copied byte for byte; `CFF ` fonts are written again with
//! the composite font writer `cff_table`.

pub(super) mod batch_view;
mod cu2qu;
pub(crate) mod glyf;
mod manifest;
mod names;
pub(crate) mod tables;
#[cfg(test)]
mod tests;

pub use manifest::{AddedGlyph, EditFont, EditManifest, MetricsEdit, Replacement};

use super::batch::{Batch, Plan};
use super::color::{self, ColorGlyphs, Fill};
use super::outline::{self, Contour, Segment};
use super::variants;
use super::{coordinate_out_of_range, invalid_manifest, invalid_output, svg_unreadable};
use crate::compose::{self, PreflightReport, Source};
use crate::compose_cff::{self, CffGlyph};
use crate::compose_emoji::Lookup;
use crate::compose_layout::{self, BuiltLayout, BuiltRules};
use crate::compose_ttf::{self, Sequence, Transform};
use crate::font_data::{Face, GlyphId};
use crate::probe::{Finding, Severity};
use crate::{Error, Result};
use glyf::{Parsed, Point};
use manifest::{Reference, reference};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn unsupported_source(message: impl Into<String>) -> Error {
    Error::new("unsupported_source", message)
}

fn unknown_glyph(text: &str) -> Error {
    Error::new(
        "unknown_glyph",
        format!("The reference {text:?} does not name a glyph of the source or the manifest."),
    )
}

fn duplicate_edit(message: impl Into<String>) -> Error {
    Error::new("duplicate_edit", message)
}

fn destination_exists(destination: &Path) -> Error {
    Error {
        path: Some(destination.to_owned()),
        ..Error::new("destination_exists", "The edit destination already exists.")
    }
}

/// The files of an edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Edit {
    pub font: PathBuf,
    pub record: PathBuf,
}

/// Writes the output `GSUB` of a face with added lookups.
type GsubWriter = fn(&Face<'_>, &BuiltLayout) -> Result<Vec<u8>>;

/// The `GSUB` writer and the validator of the output that tests replace to
/// reach the errors that no input causes (ADR 0047, I10).
struct Seams {
    write_gsub: GsubWriter,
    findings: fn(&[u8]) -> Vec<Finding>,
}

impl Default for Seams {
    fn default() -> Self {
        Seams {
            write_gsub: compose_layout::edited_gsub,
            findings: |bytes| findings(bytes, None),
        }
    }
}

/// The findings of `sofel_validate` (`ktav font validate`) of one face:
/// those of the face and those of no face.
fn findings(bytes: &[u8], face: Option<u32>) -> Vec<Finding> {
    crate::probe::validate(&crate::probe::Target {
        source: "font".to_owned(),
        bytes: bytes.to_vec(),
        face: None,
    })
    .findings
    .into_iter()
    .filter(|finding| finding.font.is_none() || finding.font == face)
    .collect()
}

// ---------------------------------------------------------------------------
// The license (ADR 0047, ライセンスの確かめ)

/// Checks the license of the source font and the output family without
/// writing anything: the checks of a composite font's sources.
pub fn preflight(edit: &EditManifest, source: &Source<'_>) -> Result<PreflightReport> {
    preflight_for(edit, source, true)
}

fn preflight_for(
    edit: &EditManifest,
    source: &Source<'_>,
    require_new_family: bool,
) -> Result<PreflightReport> {
    let mut issues = Vec::new();
    let id = source.font.id.as_str();
    if id.starts_with("system-") {
        issues.push(compose::issue(
            Some(id),
            "font_license_unverified",
            "ktav does not edit system fonts.",
        ));
    }
    let font = compose::inspect_source(source, &edit.font.family, &mut issues);
    if !require_new_family {
        issues.retain(|issue| issue.code != "family_name_conflict");
    }
    let kind = font.license_kind.filter(|kind| {
        crate::license::policy(*kind).is_some_and(|policy| policy.allows_modification)
    });
    let references = kind.map(compose::license_references).unwrap_or_default();
    let allowed = kind.is_some() && issues.is_empty();
    Ok(PreflightReport {
        allowed,
        output_license: kind.filter(|_| allowed),
        fonts: vec![font],
        issues,
        references,
    })
}

fn preflight_failed(report: &PreflightReport) -> Error {
    let issues: Vec<String> = if report.issues.is_empty() {
        vec![
            "license_combination_unverified: Only confirmed OFL 1.1 or MIT fonts are edited."
                .to_owned(),
        ]
    } else {
        report
            .issues
            .iter()
            .map(|issue| format!("{}: {}", issue.code, issue.message))
            .collect()
    };
    Error::new(
        "edit_preflight_failed",
        format!("The edit cannot be exported: {}", issues.join("; ")),
    )
}

// ---------------------------------------------------------------------------
// The source font

/// The tables of the source face that the edit reads.
struct Original<'a> {
    face: Face<'a>,
    count: u16,
    cff: bool,
    units_per_em: u16,
    /// The ascender and descender of the coordinate conversion.
    ascender: i16,
    descender: i16,
    mapping: BTreeMap<u32, u16>,
    sequences: Vec<Sequence>,
    horizontal: Vec<(u16, i16)>,
    vertical: Option<Vec<(u16, i16)>>,
}

fn table<'a>(face: &Face<'a>, tag: &[u8; 4]) -> Result<&'a [u8]> {
    face.table_data(tag)
        .ok_or_else(|| unsupported_source(format!("The font has no {} table.", tag_text(tag))))
}

fn tag_text(tag: &[u8; 4]) -> String {
    String::from_utf8_lossy(tag).trim_end().to_owned()
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    data.get(at..at + 2)
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .ok_or_else(|| unsupported_source("A table of the font is truncated."))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    data.get(at..at + 4)
        .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
        .ok_or_else(|| unsupported_source("A table of the font is truncated."))
}

/// The Unicode subtables of the source cmap, in the order of ADR 0047.
const UNICODE_SUBTABLES: [(u16, u16); 5] = [(3, 10), (0, 4), (0, 6), (3, 1), (0, 3)];

/// `hmtx` or `vmtx`, which holds the metrics of every glyph.
struct LongMetrics<'a> {
    long: usize,
    metrics: &'a [u8],
}

impl<'a> LongMetrics<'a> {
    fn new(header: &[u8], metrics: &'a [u8], count: u16) -> Result<Self> {
        let long = usize::from(u16_at(header, 34)?);
        if long == 0 {
            return Err(unsupported_source("A metrics header has no long metrics."));
        }
        let table = Self { long, metrics };
        // The last glyph is the last one in the table.
        if let Some(last) = count.checked_sub(1) {
            table.get(last)?;
        }
        Ok(table)
    }

    fn get(&self, id: u16) -> Result<(u16, i16)> {
        let id = usize::from(id);
        let bearing = if id < self.long {
            id * 4 + 2
        } else {
            self.long * 4 + (id - self.long) * 2
        };
        Ok((
            u16_at(self.metrics, id.min(self.long - 1) * 4)?,
            u16_at(self.metrics, bearing)? as i16,
        ))
    }
}

/// Long metrics of `hmtx` or `vmtx` for every glyph.
fn long_metrics(header: &[u8], metrics: &[u8], count: u16) -> Result<Vec<(u16, i16)>> {
    let table = LongMetrics::new(header, metrics, count)?;
    (0..count).map(|id| table.get(id)).collect()
}

/// The variation sequences of a format 14 subtable at `data`.
fn read_format14(data: &[u8]) -> Result<Vec<Sequence>> {
    let u24 = |at: usize| -> Result<u32> {
        data.get(at..at + 3)
            .map(|b| u32::from_be_bytes([0, b[0], b[1], b[2]]))
            .ok_or_else(|| unsupported_source("The cmap format 14 is truncated."))
    };
    let mut sequences = Vec::new();
    for index in 0..u32_at(data, 6)? as usize {
        let at = 10 + index * 11;
        let selector = u24(at)?;
        let default = u32_at(data, at + 3)? as usize;
        let mapped = u32_at(data, at + 7)? as usize;
        if default != 0 {
            for range in 0..u32_at(data, default)? as usize {
                let at = default + 4 + range * 4;
                let start = u24(at)?;
                let extra = *data
                    .get(at + 3)
                    .ok_or_else(|| unsupported_source("The cmap format 14 is truncated."))?;
                for base in start..=start + u32::from(extra) {
                    sequences.push((base, selector, None));
                }
            }
        }
        if mapped != 0 {
            for entry in 0..u32_at(data, mapped)? as usize {
                let at = mapped + 4 + entry * 5;
                sequences.push((u24(at)?, selector, Some(u16_at(data, at + 3)?)));
            }
        }
    }
    Ok(sequences)
}

impl<'a> Original<'a> {
    /// Reads the source face and refuses the fonts of ADR 0047's 受ける
    /// フォント that the tables alone decide.
    fn read(face: Face<'a>, font: &EditFont) -> Result<Original<'a>> {
        let read = |error: crate::font_data::FontError| unsupported_source(error.to_string());
        if face.has(b"CFF2") {
            return Err(unsupported_source("ktav does not edit CFF2 outlines."));
        }
        if face.has(b"fvar") {
            return Err(unsupported_source("ktav does not edit variable fonts."));
        }
        let cff = face.has(b"CFF ");
        if !cff && !(face.has(b"glyf") && face.has(b"loca")) {
            return Err(unsupported_source(
                "The font has neither glyf nor CFF outlines.",
            ));
        }
        let os2 = face.table_data(b"OS/2").ok_or_else(|| {
            unsupported_source("The font has no OS/2 table, so its fsType cannot be checked.")
        })?;
        let typo = (u16_at(os2, 68)? as i16, u16_at(os2, 70)? as i16);
        let (ascender, descender) = match (font.ascender, font.descender) {
            (Some(ascender), Some(descender)) => (ascender, descender),
            (ascender, descender) => {
                if typo.0 <= 0 || typo.1 > 0 {
                    return Err(unsupported_source(format!(
                        "sTypoAscender {} or sTypoDescender {} cannot convert SVG coordinates; give [font] ascender and descender.",
                        typo.0, typo.1
                    )));
                }
                (ascender.unwrap_or(typo.0), descender.unwrap_or(typo.1))
            }
        };
        let count = face.num_glyphs().map_err(read)?;
        let count = u16::try_from(count).map_err(|_| unsupported_source("Too many glyphs."))?;
        let units_per_em = face.head().map_err(read)?.units_per_em();
        let cmap = face.cmap().map_err(read)?;
        let records: Vec<_> = cmap.records().collect();
        let subtable = UNICODE_SUBTABLES
            .iter()
            .find_map(|key| {
                records
                    .iter()
                    .filter(|record| (record.platform_id, record.encoding_id) == *key)
                    .find_map(|record| record.subtable().ok())
            })
            .ok_or_else(|| unsupported_source("The cmap has no Unicode subtable."))?;
        let mapping: BTreeMap<u32, u16> = subtable
            .pairs(0x10_FFFF, u32::from(count))
            .filter(|(_, glyph)| glyph.to_u32() != 0)
            .map(|(code, glyph)| (code, glyph.to_u32() as u16))
            .collect();
        let cmap_data = table(&face, b"cmap")?;
        let sequences = match records
            .iter()
            .find(|record| (record.platform_id, record.encoding_id) == (0, 5))
        {
            Some(record) if u16_at(cmap_data, record.offset as usize)? == 14 => {
                read_format14(&cmap_data[record.offset as usize..])?
            }
            _ => Vec::new(),
        };
        let horizontal = long_metrics(table(&face, b"hhea")?, table(&face, b"hmtx")?, count)?;
        let vertical = match (face.table_data(b"vhea"), face.table_data(b"vmtx")) {
            (Some(header), Some(metrics)) => Some(long_metrics(header, metrics, count)?),
            _ => None,
        };
        compose_layout::check_gsub(&face).map_err(|error| {
            unsupported_source(format!("ktav cannot read the GSUB: {}", error.message))
        })?;
        Ok(Original {
            face,
            count,
            cff,
            units_per_em,
            ascender,
            descender,
            mapping,
            sequences,
            horizontal,
            vertical,
        })
    }
}

// ---------------------------------------------------------------------------
// Editing

/// Edits the source font into `destination`, which must not exist.
pub fn edit(edit: &EditManifest, source: &Source<'_>, destination: &Path) -> Result<Edit> {
    edit_with(edit, source, destination, &Seams::default())
}

/// The outline of one replaced, added or layer glyph from an SVG file.
struct Drawn {
    contours: Vec<Contour>,
    layers: Vec<(Vec<Contour>, Fill)>,
    /// The advance that `[[glyph]]` gets without `advance`.
    width: f64,
}

#[derive(Serialize)]
struct SvgRecord {
    path: PathBuf,
    sha256: String,
}

/// An output glyph: its outline data, box and metrics.
pub(crate) struct OutGlyph {
    pub(crate) advance: u16,
    pub(crate) lsb: i16,
    pub(crate) bounds: Option<[i16; 4]>,
    pub(crate) vertical: Option<(u16, i16)>,
}

fn edit_with(
    edit: &EditManifest,
    source: &Source<'_>,
    destination: &Path,
    seams: &Seams,
) -> Result<Edit> {
    edit_with_plan(edit, source, destination, seams, None, None)
}

pub(super) fn apply_batch(
    plan: &Plan<'_>,
    source: &Source<'_>,
    instantiated: Option<crate::var_instance::Instantiated>,
    destination: &Path,
) -> Result<Edit> {
    edit_with_plan(
        &plan.manifest,
        source,
        destination,
        &Seams::default(),
        Some(plan),
        instantiated,
    )
}

fn edit_with_plan(
    edit: &EditManifest,
    source: &Source<'_>,
    destination: &Path,
    seams: &Seams,
    batch: Option<&Plan<'_>>,
    instantiated: Option<crate::var_instance::Instantiated>,
) -> Result<Edit> {
    if destination.symlink_metadata().is_ok() {
        return Err(destination_exists(destination));
    }
    let effective_bytes = instantiated
        .as_ref()
        .map_or(source.bytes, |inst| inst.bytes.as_slice());
    let default_axes = instantiated
        .as_ref()
        .map(|inst| inst.default_axes.clone())
        .unwrap_or_default();
    let face = Face::from_index(effective_bytes, source.font.face)
        .map_err(|error| unsupported_source(error.to_string()))?;
    let original = Original::read(face, &edit.font)?;
    let source_findings = findings(effective_bytes, Some(source.font.face));
    if let Some(finding) = source_findings
        .iter()
        .find(|finding| finding.severity == Severity::Error)
    {
        return Err(unsupported_source(format!(
            "sofel_validate reports an error of the source: {} {}: {}",
            finding.table, finding.kind, finding.message
        )));
    }
    let unchanged = batch.is_some_and(|plan| plan.batch.edits.is_empty()) && instantiated.is_none();
    let report = preflight_for(edit, source, batch.is_none())?;
    if !report.allowed {
        return Err(preflight_failed(&report));
    }
    let edited = Edited::new(edit, &original, batch)?;
    if unchanged {
        let output = Output {
            bytes: effective_bytes.to_vec(),
            advances: Vec::new(),
            total: original.count,
            dropped: Vec::new(),
            layout: None,
        };
        return publish(
            edit,
            source,
            &edited,
            &output,
            report,
            &default_axes,
            destination,
        );
    }
    let output = edited.font(seams, &source.font.path)?;
    edited.check(&output, &report.fonts[0].reserved_font_names)?;
    let known: BTreeSet<(&str, &str)> = source_findings
        .iter()
        .map(|finding| (finding.table.as_str(), finding.kind.as_str()))
        .collect();
    let new: Vec<String> = (seams.findings)(&output.bytes)
        .iter()
        .filter(|finding| {
            finding.severity == Severity::Error
                || !known.contains(&(finding.table.as_str(), finding.kind.as_str()))
        })
        .map(|finding| format!("{} {}: {}", finding.table, finding.kind, finding.message))
        .collect();
    if !new.is_empty() {
        return Err(invalid_output(format!(
            "sofel_validate reports: {}",
            new.join("; ")
        )));
    }
    publish(
        edit,
        source,
        &edited,
        &output,
        report,
        &default_axes,
        destination,
    )
}

/// The resolved edits of a manifest on a source font.
struct Edited<'e, 'a> {
    edit: &'e EditManifest,
    original: &'e Original<'a>,
    batch: Option<&'e Plan<'e>>,
    /// Source glyph id to its `[[replace]]`.
    replaced: BTreeMap<u16, &'e Replacement>,
    /// Output glyph id to its `[[metrics]]`.
    metrics: BTreeMap<u16, &'e MetricsEdit>,
    /// The parsed `glyf` descriptions of the source.
    parsed: Vec<Parsed>,
    descriptions: Vec<&'a [u8]>,
    /// The source composites that use an edited glyph.
    dependents: BTreeSet<u16>,
    /// The source glyphs whose outline changes, and their composites.
    reshaped: BTreeSet<u16>,
    /// The outlines of the SVG files, by path.
    files: BTreeMap<PathBuf, (String, outline::Glyph)>,
    replacements: BTreeMap<u16, Drawn>,
    added: Vec<Drawn>,
    layer_names: Vec<String>,
    post: Option<tables::Post>,
    mapping: BTreeMap<u32, u16>,
    sequences: Vec<Sequence>,
    alternates: variants::Resolved,
}

impl<'e, 'a> Edited<'e, 'a> {
    fn count(&self) -> u16 {
        self.original.count
    }

    fn resolve(&self, text: &str) -> Result<u16> {
        let count = self.count();
        match reference(text)? {
            Reference::Codepoint(code) => self
                .original
                .mapping
                .get(&code)
                .copied()
                .ok_or_else(|| unknown_glyph(text)),
            Reference::Gid(id) => u16::try_from(id)
                .ok()
                .filter(|id| *id < count)
                .ok_or_else(|| unknown_glyph(text)),
            Reference::Name(name) => self
                .edit
                .glyphs
                .iter()
                .position(|glyph| glyph.name == name)
                .map(|index| count + index as u16)
                .ok_or_else(|| unknown_glyph(text)),
        }
    }

    fn new(
        edit: &'e EditManifest,
        original: &'e Original<'a>,
        batch: Option<&'e Plan<'e>>,
    ) -> Result<Self> {
        let face = &original.face;
        let count = original.count;
        let limit: u32 = if original.cff { 32767 } else { 65535 };
        let advances = edit
            .replacements
            .iter()
            .map(|entry| entry.advance)
            .chain(edit.glyphs.iter().map(|glyph| glyph.advance))
            .chain(edit.metrics.iter().map(|entry| entry.advance));
        if let Some(advance) = advances
            .flatten()
            .find(|advance| u32::from(*advance) > limit)
        {
            return Err(invalid_manifest(format!(
                "The advance {advance} is more than {limit}, the most for this font's outlines."
            )));
        }
        let mut edited = Edited {
            edit,
            original,
            batch,
            replaced: BTreeMap::new(),
            metrics: BTreeMap::new(),
            parsed: Vec::new(),
            descriptions: Vec::new(),
            dependents: BTreeSet::new(),
            reshaped: BTreeSet::new(),
            files: BTreeMap::new(),
            replacements: BTreeMap::new(),
            added: Vec::new(),
            layer_names: Vec::new(),
            post: None,
            mapping: BTreeMap::new(),
            sequences: Vec::new(),
            alternates: Vec::new(),
        };
        for entry in &edit.replacements {
            let id = edited.resolve(&entry.target)?;
            if edited.replaced.insert(id, entry).is_some() {
                return Err(duplicate_edit(format!(
                    "Two [[replace]] refer to glyph {id}."
                )));
            }
        }
        for entry in &edit.metrics {
            let id = edited.resolve(&entry.target)?;
            if edited.metrics.insert(id, entry).is_some() {
                return Err(duplicate_edit(format!(
                    "Two [[metrics]] refer to glyph {id}."
                )));
            }
        }
        for code in &edit.unmaps {
            if !original.mapping.contains_key(code) {
                return Err(Error::new(
                    "not_mapped",
                    format!("The source cmap does not map U+{code:04X}."),
                ));
            }
        }
        for glyph in &edit.glyphs {
            if let Some(code) = glyph.codepoint
                && original.mapping.contains_key(&code)
                && !edit.unmaps.contains(&code)
            {
                return Err(Error::new(
                    "duplicate_codepoint",
                    format!(
                        "The source cmap already maps U+{code:04X}; [[unmap]] it to give it to {:?}.",
                        glyph.name
                    ),
                ));
            }
        }
        let total = usize::from(count) + edit.glyphs.len();
        if total > super::GLYPH_LIMIT {
            return Err(super::too_many_glyphs(total));
        }
        if face.has(b"sbix") && !edit.glyphs.is_empty() {
            return Err(unsupported_source(
                "ktav does not add glyphs to a font with sbix.",
            ));
        }

        // Composites (ADR 0047, 複合の字形).
        let changed: BTreeSet<u16> = edited
            .replaced
            .keys()
            .chain(edited.metrics.keys())
            .copied()
            .filter(|id| *id < count)
            .collect();
        let moved: BTreeSet<u16> = edited
            .metrics
            .iter()
            .filter(|(id, entry)| **id < count && entry.left_side_bearing.is_some())
            .map(|(id, _)| *id)
            .collect();
        if !original.cff {
            edited.descriptions = glyf::read(
                table(face, b"head")?,
                table(face, b"loca")?,
                table(face, b"glyf")?,
                count,
            )?;
            edited.parsed = edited
                .descriptions
                .iter()
                .map(|data| glyf::parse(data))
                .collect::<Result<_>>()?;
            let users = |targets: &BTreeSet<u16>| -> BTreeSet<u16> {
                let mut reached = targets.clone();
                loop {
                    let before = reached.len();
                    for (id, parsed) in edited.parsed.iter().enumerate() {
                        if let Parsed::Composite(components) = parsed
                            && components.iter().any(|c| reached.contains(&c.glyph))
                        {
                            reached.insert(id as u16);
                        }
                    }
                    if reached.len() == before {
                        return &reached - targets;
                    }
                }
            };
            edited.dependents = users(&changed);
            let outlines: BTreeSet<u16> = edited.replaced.keys().chain(&moved).copied().collect();
            edited.reshaped = &outlines | &users(&outlines);
            for id in &edited.dependents {
                if let Parsed::Composite(components) = &edited.parsed[usize::from(*id)]
                    && components
                        .iter()
                        .any(|c| c.flags & glyf::ARGS_ARE_XY_VALUES == 0)
                {
                    return Err(unsupported_source(format!(
                        "Composite glyph {id} places a component by point numbers and uses an edited glyph."
                    )));
                }
            }
        }
        let reached: BTreeSet<u16> = &changed | &edited.dependents;
        let colored = crate::compose_color::color_record_glyphs(face)
            .map_err(|error| unsupported_source(error.message))?;
        if let Some(id) = reached.intersection(&colored).next() {
            return Err(unsupported_source(format!(
                "Glyph {id} is a color glyph, whose colors the edit would not change."
            )));
        }
        let bitmaps = crate::compose_color::bitmap_glyphs(face)
            .map_err(|error| unsupported_source(error.message))?;
        if let Some(id) = reached.intersection(&bitmaps).next() {
            return Err(unsupported_source(format!(
                "Glyph {id} has an embedded bitmap, which the edit would not change."
            )));
        }
        for (id, entry) in &edited.metrics {
            if entry.left_side_bearing.is_none() || *id >= count || edited.replaced.contains_key(id)
            {
                continue;
            }
            let empty = if original.cff {
                false
            } else {
                match &edited.parsed[usize::from(*id)] {
                    Parsed::Empty => true,
                    Parsed::Simple { contours, .. } => contours.iter().all(Vec::is_empty),
                    Parsed::Composite(_) => {
                        return Err(invalid_manifest(format!(
                            "Glyph {id} is a composite glyph; its left_side_bearing comes from its components."
                        )));
                    }
                }
            };
            if empty {
                return Err(invalid_manifest(format!(
                    "Glyph {id} has no outline to move by left_side_bearing."
                )));
            }
        }

        if let Some(plan) = batch {
            let drawn = |contours: &Vec<Contour>| Drawn {
                contours: contours.clone(),
                layers: Vec::new(),
                width: f64::from(original.units_per_em),
            };
            edited.added = plan.added.iter().map(drawn).collect();
            edited.replacements = plan
                .replacements
                .iter()
                .map(|(id, contours)| (*id, drawn(contours)))
                .collect();
        } else {
            edited.read_svg()?;
        }
        edited.check_names()?;
        edited.variants()?;
        Ok(edited)
    }

    /// Reads the SVG files of `[[replace]]` and `[[glyph]]`.
    fn read_svg(&mut self) -> Result<()> {
        let edit = self.edit;
        let original = self.original;
        let has_color = crate::compose_color::has_color_tables(&original.face);
        let mut files = std::mem::take(&mut self.files);
        let mut draw = |svg: &Path, name: &str, monochrome: bool| -> Result<Drawn> {
            let path = edit.base.join(svg);
            if !files.contains_key(&path) {
                let data = fs::read(&path)
                    .map_err(|error| svg_unreadable(&path, format!("cannot be read: {error}")))?;
                let glyph = outline::read(&path, &data, original.ascender, original.descender)?;
                files.insert(path.clone(), (crate::sha256(&data), glyph));
            }
            let read = &files[&path].1;
            let mut shapes = Vec::new();
            for drawn in &read.shapes {
                if let Some(fill) = color::fill(&path, &drawn.shape, &read.conversion)? {
                    shapes.push((drawn.contours.clone(), fill));
                }
            }
            let fills: Vec<Fill> = shapes.iter().map(|(_, fill)| fill.clone()).collect();
            let monochrome = monochrome || color::is_monochrome(&fills);
            if !monochrome {
                if has_color {
                    return Err(unsupported_source(format!(
                        "{}: the font already has color glyph tables, so ktav adds glyph {name:?} only with monochrome = true.",
                        path.display()
                    )));
                }
                if shapes.len() > usize::from(u8::MAX) {
                    return Err(Error::new(
                        "too_many_layers",
                        format!(
                            "{}: glyph {name:?} has {} shapes; a color glyph has at most 255 layers.",
                            path.display(),
                            shapes.len()
                        ),
                    ));
                }
            }
            Ok(Drawn {
                contours: shapes
                    .iter()
                    .flat_map(|(contours, _)| contours.clone())
                    .collect(),
                layers: if monochrome { Vec::new() } else { shapes },
                width: read.width,
            })
        };
        let targets: Vec<(u16, &'e Replacement)> = self
            .replaced
            .iter()
            .map(|(id, entry)| (*id, *entry))
            .collect();
        let mut replacements = BTreeMap::new();
        for (id, entry) in targets {
            replacements.insert(
                id,
                draw(&entry.svg, &format!("gid:{id}"), entry.monochrome)?,
            );
        }
        let added = edit
            .glyphs
            .iter()
            .map(|glyph| draw(&glyph.svg, &glyph.name, glyph.monochrome))
            .collect::<Result<Vec<_>>>()?;
        self.files = files;
        self.replacements = replacements;
        self.added = added;
        let count = self.count();
        for (id, entry) in &self.metrics {
            if entry.left_side_bearing.is_none() {
                continue;
            }
            let drawn = if *id >= count {
                Some(&self.added[usize::from(*id - count)])
            } else {
                self.replacements.get(id)
            };
            if drawn.is_some_and(|drawn| drawn.contours.is_empty()) {
                return Err(invalid_manifest(format!(
                    "Glyph {id} has no outline to move by left_side_bearing."
                )));
            }
        }
        let layers: usize = self
            .replacements
            .values()
            .chain(&self.added)
            .map(|drawn| drawn.layers.len())
            .sum();
        let total = usize::from(count) + self.added.len() + layers;
        if total > super::GLYPH_LIMIT {
            return Err(super::too_many_glyphs(total));
        }
        Ok(())
    }

    /// The names of the source glyphs, the added glyphs and their layers in
    /// `post` (ADR 0047, 書き直す表と写す表).
    fn check_names(&mut self) -> Result<()> {
        let face = &self.original.face;
        let post = tables::Post::read(table(face, b"post")?, self.count())?;
        let base_name = |id: u16| -> String {
            post.name(id)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("glyph{id}"))
        };
        let mut layer_names = Vec::new();
        let named: Vec<(String, &Drawn)> = self
            .replacements
            .iter()
            .map(|(id, drawn)| (base_name(*id), drawn))
            .chain(
                self.edit
                    .glyphs
                    .iter()
                    .map(|glyph| glyph.name.clone())
                    .zip(&self.added),
            )
            .collect();
        for (name, drawn) in named {
            for index in 0..drawn.layers.len() {
                let layer = format!("{name}.layer{index}");
                if layer.len() > super::manifest::NAME_LIMIT {
                    return Err(invalid_manifest(format!(
                        "The layer glyph name {layer:?} is longer than 63 characters."
                    )));
                }
                layer_names.push(layer);
            }
        }
        let mut seen: BTreeSet<&str> = self.edit.glyphs.iter().map(|g| g.name.as_str()).collect();
        for name in &layer_names {
            if !seen.insert(name) {
                return Err(Error::new(
                    "duplicate_glyph_name",
                    format!("The layer glyph name {name:?} is also a glyph name."),
                ));
            }
        }
        if post.has_names() {
            let existing = post.reserved_names();
            if let Some(name) = seen.iter().find(|name| existing.contains(**name)) {
                return Err(Error::new(
                    "duplicate_glyph_name",
                    format!("The source font already has a glyph named {name:?}."),
                ));
            }
        }
        self.layer_names = layer_names;
        self.post = Some(post);
        Ok(())
    }

    /// The output cmap, the variation sequences and the alternates.
    fn variants(&mut self) -> Result<()> {
        let count = self.count();
        let mut mapping = self.original.mapping.clone();
        for code in &self.edit.unmaps {
            mapping.remove(code);
        }
        for (index, glyph) in self.edit.glyphs.iter().enumerate() {
            if let Some(code) = glyph.codepoint {
                mapping.insert(code, count + index as u16);
            }
        }
        if let Some(plan) = self.batch {
            mapping.extend(&plan.mapping);
        }
        let mut sequences: BTreeMap<(u32, u32), Option<u16>> = self
            .original
            .sequences
            .iter()
            .filter(|(base, _, _)| !self.edit.unmaps.contains(base))
            .map(|(base, selector, glyph)| ((*base, *selector), *glyph))
            .collect();
        let resolve = |text: &str| self.resolve(text);
        let mapped = |code: u32| mapping.get(&code).copied();
        for (base, selector, glyph) in
            variants::sequences(&self.edit.variation_sequences, &resolve, &mapped)?
        {
            sequences.insert((base, selector), glyph);
        }
        self.alternates = variants::resolve_alternates(&self.edit.alternates, &resolve)?;
        let face = &self.original.face;
        for &(glyph, _, feature) in &self.alternates {
            let covered = compose_layout::covered(face, &[feature.tag(), *b"aalt"])
                .map_err(|error| unsupported_source(error.message))?;
            if covered.contains(&glyph) {
                return Err(Error::new(
                    "alternate_conflict",
                    format!(
                        "The source GSUB already substitutes glyph {glyph} under {} or aalt.",
                        String::from_utf8_lossy(&feature.tag())
                    ),
                ));
            }
        }
        self.sequences = sequences
            .into_iter()
            .map(|((base, selector), glyph)| (base, selector, glyph))
            .collect();
        self.mapping = mapping;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Writing

    fn font(&self, seams: &Seams, source_path: &Path) -> Result<Output> {
        let original = self.original;
        let face = &original.face;
        let count = self.count();
        let added = self.added.len() as u16;
        // Layers: (base glyph, drawn, layer index), after the added glyphs.
        let mut layers: Vec<(u16, &Drawn, usize)> = Vec::new();
        let mut color_glyphs: ColorGlyphs = Vec::new();
        let mut next = count + added;
        let drawn_glyphs: Vec<(u16, &Drawn)> = self
            .replacements
            .iter()
            .map(|(id, drawn)| (*id, drawn))
            .chain(
                self.added
                    .iter()
                    .enumerate()
                    .map(|(i, d)| (count + i as u16, d)),
            )
            .collect();
        for (id, drawn) in &drawn_glyphs {
            if drawn.layers.is_empty() {
                continue;
            }
            let mut paints = Vec::new();
            for (index, (_, fill)) in drawn.layers.iter().enumerate() {
                layers.push((*id, drawn, index));
                paints.push((next, fill.clone()));
                next += 1;
            }
            color_glyphs.push((*id, paints));
        }
        color_glyphs.sort_by_key(|(id, _)| *id);
        let total = next;

        // Advances before USE_MY_METRICS.
        let mut advances: Vec<u16> = (0..total)
            .map(|id| self.advance(id, &layers))
            .collect::<Result<_>>()?;
        let outline = if original.cff {
            self.cff_outlines(&layers)?
        } else {
            self.glyf_outlines(&layers, source_path)?
        };
        if !original.cff {
            self.use_my_metrics(&mut advances);
        }
        // Metrics of every output glyph.
        let height = (i32::from(original.ascender) - i32::from(original.descender)) as u16;
        let mut glyphs = Vec::with_capacity(usize::from(total));
        for id in 0..total {
            let bounds = outline.bounds[usize::from(id)];
            let fresh = id >= count || self.replacements.contains_key(&id);
            let moved = self
                .metrics
                .get(&id)
                .is_some_and(|entry| entry.left_side_bearing.is_some());
            let source_lsb = if id < count {
                original.horizontal[usize::from(id)].1
            } else {
                0
            };
            let lsb = if fresh || moved {
                bounds.map_or(0, |b| b[0])
            } else if self.reshaped.contains(&id) {
                let old = glyf::header_box(self.descriptions[usize::from(id)]).unwrap_or_default();
                let shift = i32::from(source_lsb) - i32::from(old[0]);
                int16(
                    i32::from(bounds.map_or(0, |b| b[0])) + shift,
                    "left side bearing",
                )?
            } else {
                source_lsb
            };
            let vertical = original
                .vertical
                .as_ref()
                .map(|vertical| -> Result<(u16, i16)> {
                    if id >= count || self.replacements.contains_key(&id) {
                        Ok((
                            height,
                            bounds.map_or(Ok(0), |b| {
                                int16(
                                    i32::from(original.ascender) - i32::from(b[3]),
                                    "top side bearing",
                                )
                            })?,
                        ))
                    } else if self.reshaped.contains(&id) && !original.cff && !moved {
                        let (advance, tsb) = vertical[usize::from(id)];
                        let old = glyf::header_box(self.descriptions[usize::from(id)])
                            .unwrap_or_default();
                        let new = bounds.map_or(0, |b| b[3]);
                        Ok((
                            advance,
                            int16(
                                i32::from(tsb) + i32::from(old[3]) - i32::from(new),
                                "top side bearing",
                            )?,
                        ))
                    } else {
                        Ok(vertical[usize::from(id)])
                    }
                })
                .transpose()?
                .map(|(advance, tsb)| {
                    let advance = self
                        .batch
                        .and_then(|batch| batch.vertical_advances.get(&id).map(|(value, _)| *value))
                        .unwrap_or(advance);
                    (advance, tsb)
                });
            glyphs.push(OutGlyph {
                advance: advances[usize::from(id)],
                lsb,
                bounds,
                vertical,
            });
        }

        let mut out: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        let union = glyphs
            .iter()
            .filter_map(|glyph| glyph.bounds)
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
            .unwrap_or_default();
        let (hmtx, hhea) = tables::horizontal(table(face, b"hhea")?, &glyphs)?;
        out.push((*b"hmtx", hmtx));
        out.push((*b"hhea", hhea));
        if let (Some(vhea), true) = (face.table_data(b"vhea"), original.vertical.is_some()) {
            let (vmtx, vhea) = tables::vertical(vhea, &glyphs)?;
            out.push((*b"vmtx", vmtx));
            out.push((*b"vhea", vhea));
        }
        if let Some(vorg) = face.table_data(b"VORG") {
            let fresh: Vec<u16> = (0..total)
                .filter(|id| *id >= count || self.replacements.contains_key(id))
                .collect();
            out.push((
                *b"VORG",
                tables::vorg(vorg, total, &fresh, original.ascender)?,
            ));
        }
        let loca_format = if original.cff {
            let names = names::Names::read(table(face, b"name")?)?;
            let postscript = self.postscript_name(&names.subfamily());
            let cff = compose_cff::cff_table(
                &postscript,
                original.units_per_em,
                union,
                &outline.cff,
                &advances,
            )
            .map_err(|error| invalid_output(error.message))?;
            out.push((*b"CFF ", cff));
            out.push((*b"maxp", tables::maxp_cff(table(face, b"maxp")?, total)));
            None
        } else {
            let (loca, glyf, format) = glyf::write(&outline.glyf);
            out.push((*b"loca", loca));
            out.push((*b"glyf", glyf));
            let stats = self.maxp_stats(&outline.glyf)?;
            out.push((
                *b"maxp",
                tables::maxp_glyf(table(face, b"maxp")?, total, &stats),
            ));
            Some(format)
        };
        out.push((
            *b"head",
            tables::head(
                table(face, b"head")?,
                union,
                loca_format,
                self.edit.font.version.as_deref(),
            ),
        ));
        let codepoints: Vec<u32> = self.mapping.keys().copied().collect();
        let max_context = if self
            .batch
            .is_some_and(|batch| !batch.pairs.is_empty() || !batch.vertical_pairs.is_empty())
        {
            Some(2)
        } else {
            (!self.alternates.is_empty()).then_some(1)
        };
        out.push((
            *b"OS/2",
            tables::os2(
                table(face, b"OS/2")?,
                &codepoints,
                &advances,
                union,
                max_context,
            )?,
        ));
        out.push((*b"name", self.name_table()?));
        out.push((
            *b"post",
            self.post
                .as_ref()
                .unwrap()
                .edited(&self.edit.glyphs, &self.layer_names, total),
        ));
        let mapping: Vec<(u32, u16)> = self.mapping.iter().map(|(c, g)| (*c, *g)).collect();
        out.push((*b"cmap", super::tables::cmap(&mapping, &self.sequences)));

        let mut dropped = Vec::new();
        let mut layout = None;
        if let Some(batch) = self.batch
            && (!batch.pairs.is_empty() || !batch.vertical_pairs.is_empty())
        {
            out.push((
                *b"GPOS",
                compose_layout::batch::edit(face, &batch.pairs, &batch.vertical_pairs)?,
            ));
        }
        if !self.alternates.is_empty() {
            let lookups = variants::alternate_lookups(&self.alternates);
            let mut built: BuiltLayout = Vec::new();
            for (tag, lookup) in &lookups {
                built.push((
                    crate::compose_emoji::lookup_subtables(lookup)
                        .map_err(super::layout_overflow)?,
                    vec![*tag],
                ));
            }
            let gsub = (seams.write_gsub)(face, &built).map_err(super::layout_overflow)?;
            dropped = compose_layout::feature_params(face)
                .map_err(|error| unsupported_source(error.message))?
                .into_iter()
                .map(|tag| tag_text(&tag))
                .collect();
            out.push((*b"GSUB", gsub));
            layout = Some(lookups);
        }
        if !color_glyphs.is_empty() {
            let (colr, cpal) = color::tables(&color_glyphs);
            out.push((*b"COLR", colr));
            out.push((*b"CPAL", cpal));
        }
        let written: BTreeSet<[u8; 4]> = out.iter().map(|(tag, _)| *tag).collect();
        for record in face.records() {
            let tag = record.tag.0;
            if written.contains(&tag)
                || matches!(&tag, b"hdmx" | b"LTSH" | b"VDMX" | b"DSIG")
                || (original.cff && matches!(&tag, b"glyf" | b"loca"))
            {
                continue;
            }
            if let Some(data) = face.table_data(&tag) {
                out.push((tag, data.to_vec()));
            }
        }
        let version = if original.cff {
            *b"OTTO"
        } else {
            face.sfnt_version().to_be_bytes()
        };
        let bytes =
            compose_ttf::sfnt(version, out).map_err(|error| invalid_output(error.message))?;
        Ok(Output {
            bytes,
            advances,
            total,
            dropped,
            layout,
        })
    }

    /// The advance of an output glyph before `USE_MY_METRICS`.
    fn advance(&self, id: u16, layers: &[(u16, &Drawn, usize)]) -> Result<u16> {
        let count = self.count();
        let limit: i64 = if self.original.cff { 32767 } else { 65535 };
        let added = count + self.added.len() as u16;
        if id >= added {
            let (base, _, _) = layers[usize::from(id - added)];
            return self.advance(base, layers);
        }
        if let Some(advance) = self.metrics.get(&id).and_then(|entry| entry.advance) {
            return Ok(advance);
        }
        if id >= count {
            let index = usize::from(id - count);
            return match self.edit.glyphs[index].advance {
                Some(advance) => Ok(advance),
                None => {
                    let width = super::manifest::round(self.added[index].width);
                    u16::try_from(width)
                        .ok()
                        .filter(|width| i64::from(*width) <= limit)
                        .ok_or_else(|| {
                            coordinate_out_of_range(format!(
                                "Glyph {:?} has the advance {width}, more than {limit}.",
                                self.edit.glyphs[index].name
                            ))
                        })
                }
            };
        }
        if let Some(advance) = self.replaced.get(&id).and_then(|entry| entry.advance) {
            return Ok(advance);
        }
        let advance = self.original.horizontal[usize::from(id)].0;
        if self.original.cff && i64::from(advance) > limit {
            return Err(unsupported_source(format!(
                "Glyph {id} has the advance {advance}, which a CFF charstring of cff_table cannot hold."
            )));
        }
        Ok(advance)
    }

    /// `USE_MY_METRICS` (ADR 0047, 複合の字形): a composite whose component
    /// with the flag changes its advance takes the component's advance.
    fn use_my_metrics(&self, advances: &mut [u16]) {
        let source = &self.original.horizontal;
        loop {
            let mut changed = false;
            for id in &self.dependents {
                if self
                    .metrics
                    .get(id)
                    .is_some_and(|entry| entry.advance.is_some())
                {
                    continue;
                }
                let Parsed::Composite(components) = &self.parsed[usize::from(*id)] else {
                    continue;
                };
                if let Some(component) = components
                    .iter()
                    .find(|c| c.flags & glyf::USE_MY_METRICS != 0)
                {
                    let glyph = usize::from(component.glyph);
                    if glyph < source.len()
                        && advances[glyph] != source[glyph].0
                        && advances[usize::from(*id)] != advances[glyph]
                    {
                        advances[usize::from(*id)] = advances[glyph];
                        changed = true;
                    }
                }
            }
            if !changed {
                return;
            }
        }
    }

    /// The contours of a drawn outline moved so that its box starts at the
    /// left side bearing of `[[metrics]]`, if any.
    fn shift_for(
        &self,
        id: u16,
        contours: Vec<Vec<(i16, i16, bool)>>,
    ) -> Result<Vec<Vec<(i16, i16, bool)>>> {
        let Some(lsb) = self
            .metrics
            .get(&id)
            .and_then(|entry| entry.left_side_bearing)
        else {
            return Ok(contours);
        };
        let points: Vec<Vec<Point>> = contours
            .iter()
            .map(|contour| {
                contour
                    .iter()
                    .map(|&(x, y, on)| (f64::from(x), f64::from(y), on))
                    .collect()
            })
            .collect();
        let Some(bounds) = glyf::bounds(&points) else {
            return Ok(contours);
        };
        let dx = i32::from(lsb) - bounds[0] as i32;
        contours
            .into_iter()
            .map(|contour| {
                contour
                    .into_iter()
                    .map(|(x, y, on)| Ok((int16(i32::from(x) + dx, "coordinate")?, y, on)))
                    .collect()
            })
            .collect()
    }

    fn glyf_outlines(
        &self,
        layers: &[(u16, &Drawn, usize)],
        source_path: &Path,
    ) -> Result<Outlines> {
        let count = self.count();
        let tolerance = f64::from(self.original.units_per_em) / 1000.0;
        let points_for = |id: u16, drawn: &Drawn| {
            if self.batch.is_none() {
                return quadratic(&drawn.contours, tolerance);
            }
            super::truetype::checked_points(&drawn.contours).map_err(|mut error| {
                error.message = format!(
                    "{}: glyph ID {id}. {}",
                    source_path.display(),
                    error.message
                );
                error.path = Some(source_path.to_owned());
                error
            })
        };
        let mut descriptions: Vec<Vec<u8>> =
            self.descriptions.iter().map(|data| data.to_vec()).collect();
        let mut parsed_new: BTreeMap<u16, Parsed> = BTreeMap::new();
        let mut encode =
            |id: u16, contours: Vec<Vec<(i16, i16, bool)>>, overlap: bool| -> Result<Vec<u8>> {
                let contours = self.shift_for(id, contours)?;
                let points: Vec<Vec<Point>> = contours
                    .iter()
                    .map(|c| {
                        c.iter()
                            .map(|&(x, y, on)| (f64::from(x), f64::from(y), on))
                            .collect()
                    })
                    .collect();
                let data = match glyf::bounds(&points) {
                    None => Vec::new(),
                    Some(b) => glyf::encode_simple(&contours, overlap, box16(b)?)?,
                };
                parsed_new.insert(
                    id,
                    Parsed::Simple {
                        contours: points,
                        overlap,
                    },
                );
                Ok(data)
            };
        for (id, drawn) in &self.replacements {
            let contours = points_for(*id, drawn)?;
            descriptions[usize::from(*id)] = encode(*id, contours, false)?;
        }
        for (id, entry) in &self.metrics {
            if *id >= count
                || entry.left_side_bearing.is_none()
                || self.replacements.contains_key(id)
            {
                continue;
            }
            if let Parsed::Simple {
                contours, overlap, ..
            } = &self.parsed[usize::from(*id)]
            {
                let contours = contours
                    .iter()
                    .map(|c| {
                        c.iter()
                            .map(|&(x, y, on)| (x as i16, y as i16, on))
                            .collect()
                    })
                    .collect();
                descriptions[usize::from(*id)] = encode(*id, contours, *overlap)?;
            }
        }
        for (index, drawn) in self.added.iter().enumerate() {
            let id = count + index as u16;
            let contours = points_for(id, drawn)?;
            descriptions.push(encode(id, contours, false)?);
        }
        for (_, drawn, index) in layers {
            let contours = quadratic(&drawn.layers[*index].0, tolerance)?;
            let points: Vec<Vec<Point>> = contours
                .iter()
                .map(|c| {
                    c.iter()
                        .map(|&(x, y, on)| (f64::from(x), f64::from(y), on))
                        .collect()
                })
                .collect();
            descriptions.push(match glyf::bounds(&points) {
                None => Vec::new(),
                Some(b) => glyf::encode_simple(&contours, false, box16(b)?)?,
            });
        }
        // Composites of changed outlines: only their boxes change.
        let provider = |glyph: u16| -> Result<Parsed> {
            Ok(match parsed_new.get(&glyph) {
                Some(parsed) => parsed.clone(),
                None => self
                    .parsed
                    .get(usize::from(glyph))
                    .cloned()
                    .ok_or_else(|| {
                        unsupported_source(format!("Component glyph {glyph} is missing."))
                    })?,
            })
        };
        for id in &self.reshaped {
            if !matches!(self.parsed[usize::from(*id)], Parsed::Composite(_)) {
                continue;
            }
            let contours = glyf::expanded(*id, &provider, 0)?;
            if let Some(b) = glyf::bounds(&contours) {
                descriptions[usize::from(*id)] =
                    glyf::with_box(self.descriptions[usize::from(*id)], box16(b)?);
            }
        }
        let bounds = descriptions
            .iter()
            .map(|data| glyf::header_box(data))
            .collect();
        Ok(Outlines {
            glyf: descriptions,
            cff: Vec::new(),
            bounds,
        })
    }

    fn cff_outlines(&self, layers: &[(u16, &Drawn, usize)]) -> Result<Outlines> {
        let count = self.count();
        let face = &self.original.face;
        let identity = Transform {
            x_scale: 1.0,
            y_scale: 1.0,
            x_offset: 0.0,
            y_offset: 0.0,
        };
        let encode = |id: u16, name: &str, contours: &[Contour]| -> Result<CffGlyph> {
            let shifted = match self
                .metrics
                .get(&id)
                .and_then(|entry| entry.left_side_bearing)
            {
                None => contours.to_vec(),
                Some(lsb) => {
                    let first = outline::encode(Path::new(name), name, contours)?;
                    let dx = match first.bounds {
                        Some(b) => f64::from(lsb) - f64::from(b[0]),
                        None => 0.0,
                    };
                    contours
                        .iter()
                        .map(|contour| {
                            outline::cff_segments(contour)
                                .map(|segment| shift(segment, dx))
                                .collect()
                        })
                        .collect()
                }
            };
            outline::encode(Path::new(name), name, &shifted)
        };
        let mut glyphs = Vec::new();
        for id in 0..count {
            if let Some(drawn) = self.replacements.get(&id) {
                glyphs.push(encode(id, &format!("gid:{id}"), &drawn.contours)?);
                continue;
            }
            let read = |transform: Transform| {
                compose_cff::outline(face, GlyphId::new(u32::from(id)), transform).map_err(
                    |error| {
                        unsupported_source(format!("Glyph {id} cannot be read: {}", error.message))
                    },
                )
            };
            let glyph = read(identity)?;
            match (
                self.metrics
                    .get(&id)
                    .and_then(|entry| entry.left_side_bearing),
                glyph.bounds,
            ) {
                (Some(lsb), Some(b)) => glyphs.push(read(Transform {
                    x_offset: f64::from(lsb) - f64::from(b[0]),
                    ..identity
                })?),
                (Some(_), None) => {
                    return Err(invalid_manifest(format!(
                        "Glyph {id} has no outline to move by left_side_bearing."
                    )));
                }
                (None, _) => glyphs.push(glyph),
            }
        }
        for (index, drawn) in self.added.iter().enumerate() {
            let id = count + index as u16;
            glyphs.push(encode(id, &self.edit.glyphs[index].name, &drawn.contours)?);
        }
        for (base, drawn, index) in layers {
            glyphs.push(outline::encode(
                Path::new("layer"),
                &format!("gid:{base}"),
                &drawn.layers[*index].0,
            )?);
        }
        let bounds = glyphs.iter().map(|glyph| glyph.bounds).collect();
        Ok(Outlines {
            glyf: Vec::new(),
            cff: glyphs,
            bounds,
        })
    }

    /// The values of `maxp` 1.0 that ADR 0047 computes again: maxPoints,
    /// maxContours, maxCompositePoints, maxCompositeContours,
    /// maxComponentElements and maxComponentDepth.
    fn maxp_stats(&self, descriptions: &[Vec<u8>]) -> Result<[u16; 6]> {
        let parsed: Vec<Parsed> = descriptions
            .iter()
            .map(|data| glyf::parse(data))
            .collect::<Result<_>>()?;
        let provider = |glyph: u16| -> Result<Parsed> {
            parsed
                .get(usize::from(glyph))
                .cloned()
                .ok_or_else(|| unsupported_source(format!("Component glyph {glyph} is missing.")))
        };
        let mut depths: BTreeMap<u16, u16> = BTreeMap::new();
        fn depth(id: u16, parsed: &[Parsed], memo: &mut BTreeMap<u16, u16>, level: usize) -> u16 {
            if level > 32 {
                return 0;
            }
            if let Some(value) = memo.get(&id) {
                return *value;
            }
            let value = match parsed.get(usize::from(id)) {
                Some(Parsed::Composite(components)) => {
                    1 + components
                        .iter()
                        .map(|c| depth(c.glyph, parsed, memo, level + 1))
                        .max()
                        .unwrap_or(0)
                }
                _ => 0,
            };
            memo.insert(id, value);
            value
        }
        let mut stats = [0u16; 6];
        let clamp = |value: usize| value.min(usize::from(u16::MAX)) as u16;
        for (id, glyph) in parsed.iter().enumerate() {
            match glyph {
                Parsed::Simple { contours, .. } => {
                    stats[0] = stats[0].max(clamp(contours.iter().map(Vec::len).sum()));
                    stats[1] = stats[1].max(clamp(contours.len()));
                }
                Parsed::Composite(components) => {
                    let contours = glyf::expanded(id as u16, &provider, 0)?;
                    stats[2] = stats[2].max(clamp(contours.iter().map(Vec::len).sum()));
                    stats[3] = stats[3].max(clamp(contours.len()));
                    stats[4] = stats[4].max(clamp(components.len()));
                    stats[5] = stats[5].max(depth(id as u16, &parsed, &mut depths, 0));
                }
                Parsed::Empty => {}
            }
        }
        Ok(stats)
    }

    fn postscript_name(&self, subfamily: &str) -> String {
        if let Some(batch) = self.batch {
            if let Some(value) = batch.names.get(&6) {
                return value.clone();
            }
            if !batch.names.contains_key(&1)
                && let Ok(names) = self.original.face.name()
                && let Some(value) = crate::sfnt::name(&names, crate::sfnt::POSTSCRIPT_NAME)
            {
                return value;
            }
        }
        names::postscript_name(&self.edit.font.family, subfamily)
    }

    fn name_table(&self) -> Result<Vec<u8>> {
        let face = &self.original.face;
        let data = table(face, b"name")?;
        if self.batch.is_some_and(|batch| batch.names.is_empty()) {
            return Ok(data.to_vec());
        }
        let names = names::Names::read(data)?;
        if let Some(batch) = self.batch
            && !batch.names.contains_key(&1)
        {
            let values: Vec<_> = batch
                .names
                .iter()
                .map(|(id, name)| (*id, name.clone()))
                .collect();
            return Ok(names.edited(&values, &[]));
        }
        let subfamily = names.subfamily();
        let family = &self.edit.font.family;
        let postscript = self.postscript_name(&subfamily);
        let unique = match &self.edit.font.version {
            Some(version) => version.clone(),
            None => {
                let revision = u32_at(table(face, b"head")?, 4)? as i32;
                format!("{:.3}", f64::from(revision) / 65536.0)
            }
        };
        let (mut values, mut removed) = names::values(
            family,
            &subfamily,
            &unique,
            self.edit.font.version.as_deref(),
            &postscript,
        );
        if let Some(batch) = self.batch {
            values.retain(|(id, _)| !batch.names.contains_key(id));
            removed.retain(|id| !batch.names.contains_key(id));
            values.extend(batch.names.iter().map(|(id, name)| (*id, name.clone())));
        }
        Ok(names.edited(&values, &removed))
    }

    // -----------------------------------------------------------------------
    // The readback (ADR 0047, 出力の検証)

    fn check(&self, output: &Output, reserved: &[String]) -> Result<()> {
        let read = |error: crate::font_data::FontError| invalid_output(error.to_string());
        let face = Face::new(&output.bytes).map_err(read)?;
        if face.num_glyphs().map_err(read)? != u32::from(output.total) {
            return Err(invalid_output("The output has a different glyph count."));
        }
        let cmap = face.cmap().map_err(read)?;
        for (code, glyph) in &self.mapping {
            if cmap.map_codepoint(*code) != Some(GlyphId::new(u32::from(*glyph))) {
                return Err(invalid_output(format!(
                    "The output cmap does not map U+{code:04X} to glyph {glyph}."
                )));
            }
        }
        for code in &self.edit.unmaps {
            if !self.mapping.contains_key(code) && cmap.map_codepoint(*code).is_some() {
                return Err(invalid_output(format!(
                    "The output cmap still maps U+{code:04X}."
                )));
            }
        }
        let format14 = cmap
            .records()
            .filter_map(|record| record.subtable().ok())
            .find(|subtable| subtable.format() == 14);
        if format14.is_some() == self.sequences.is_empty() {
            return Err(invalid_output(
                "The output cmap format 14 does not match the variation sequences.",
            ));
        }
        for (base, selector, glyph) in &self.sequences {
            let expected = glyph.map(|glyph| GlyphId::new(u32::from(glyph)));
            if format14.and_then(|subtable| subtable.variant(*base, *selector)) != Some(expected) {
                return Err(invalid_output(format!(
                    "The output cmap does not map U+{base:04X} U+{selector:04X} as the edit does."
                )));
            }
        }
        let hmtx = face.hmtx().map_err(read)?;
        if let Some(batch) = self.batch {
            for (&id, metric) in &self.metrics {
                if let Some(value) = metric.advance
                    && hmtx.advance(GlyphId::new(u32::from(id))) != Some(value)
                {
                    return Err(super::batch::at_operation(
                        invalid_output(format!(
                            "The requested advance of glyph {id} conflicts with its component metrics."
                        )),
                        batch.advance_operations[&id],
                    ));
                }
            }
            if !batch.vertical_advances.is_empty() {
                let vmtx = face.vmtx().map_err(read)?;
                for (&id, &(value, index)) in &batch.vertical_advances {
                    if vmtx.advance(GlyphId::new(u32::from(id))) != Some(value) {
                        return Err(super::batch::at_operation(
                            invalid_output(format!(
                                "The output vertical advance of glyph {id} is not {value}."
                            )),
                            index,
                        ));
                    }
                }
            }
            for (pairs, vertical) in [(&batch.pairs, false), (&batch.vertical_pairs, true)] {
                for (&(left, right), &(value, index)) in pairs {
                    let effective =
                        compose_layout::batch::effective_pair(&face, left, right, vertical)
                            .map_err(|error| invalid_output(error.message))?;
                    if effective != Some(i32::from(value)) {
                        return Err(super::batch::at_operation(
                            invalid_output(format!(
                                "The output GPOS has no requested pair ({left}, {right})."
                            )),
                            index,
                        ));
                    }
                }
            }
        }
        for (id, advance) in output.advances.iter().enumerate() {
            if hmtx.advance(GlyphId::new(id as u32)) != Some(*advance) {
                return Err(invalid_output(format!(
                    "The output advance of glyph {id} is not {advance}."
                )));
            }
        }
        // The names of the output against the Reserved Font Names, as the
        // output of a composite font (ADR 0047, ライセンスの確かめ).
        let words = |name: &str| -> Vec<String> {
            name.split(|character: char| !character.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect()
        };
        let names = face.name().map_err(read)?;
        for record in names.records() {
            if !matches!(record.name_id, 1 | 3 | 4 | 6 | 16 | 18 | 20 | 21 | 25) {
                continue;
            }
            let name = names.string(&record).map_err(read)?;
            let used = words(&name);
            if let Some(name_reserved) = reserved
                .iter()
                .find(|reserved| words(reserved).iter().any(|word| used.contains(word)))
            {
                return Err(Error::new(
                    "reserved_font_name",
                    format!("The output name {name:?} uses Reserved Font Name {name_reserved:?}."),
                ));
            }
        }
        let original = &self.original.face;
        if !self.original.cff {
            let descriptions = glyf::read(
                table(&face, b"head")?,
                table(&face, b"loca")?,
                table(&face, b"glyf")?,
                self.count(),
            )
            .map_err(|error| invalid_output(error.message))?;
            for (id, data) in descriptions.iter().enumerate() {
                let id = id as u16;
                let edited = self.replacements.contains_key(&id)
                    || self
                        .metrics
                        .get(&id)
                        .is_some_and(|e| e.left_side_bearing.is_some())
                    || self.reshaped.contains(&id);
                if !edited && *data != self.descriptions[usize::from(id)] {
                    return Err(invalid_output(format!(
                        "The output changes the unedited glyph {id}."
                    )));
                }
            }
        }
        for tag in [b"GPOS", b"GDEF"] {
            if tag == b"GPOS"
                && self.batch.is_some_and(|batch| {
                    !batch.pairs.is_empty() || !batch.vertical_pairs.is_empty()
                })
            {
                continue;
            }
            if face.table_data(tag) != original.table_data(tag) {
                return Err(invalid_output(format!(
                    "The output changes {}.",
                    tag_text(tag)
                )));
            }
        }
        match &output.layout {
            None => {
                if face.table_data(b"GSUB") != original.table_data(b"GSUB") {
                    return Err(invalid_output("The output changes GSUB."));
                }
            }
            Some(lookups) => self.check_gsub(&face, lookups)?,
        }
        Ok(())
    }

    /// The output `GSUB` has the source lookups with their numbers and
    /// rules, and the added lookups in every language system.
    fn check_gsub(&self, face: &Face<'_>, lookups: &[([u8; 4], Lookup)]) -> Result<()> {
        let view = |face: &Face<'_>| {
            compose_layout::gsub_view(face).map_err(|error| invalid_output(error.message))
        };
        let actual = view(face)?.ok_or_else(|| invalid_output("The output has no GSUB."))?;
        let source = view(&self.original.face)?;
        let (source_lookups, mut systems) = match source {
            Some(view) => (view.lookups, view.systems),
            None => (Vec::new(), Vec::new()),
        };
        let first = source_lookups.len();
        if actual.lookups.len() != first + lookups.len()
            || actual.lookups[..first] != source_lookups[..]
        {
            return Err(invalid_output(
                "The output GSUB does not keep the source lookups.",
            ));
        }
        let built = compose_layout::read_built_gsub(face)
            .map_err(|error| invalid_output(error.message))?
            .ok_or_else(|| invalid_output("The output has no GSUB."))?;
        let expected: Vec<BuiltRules> = lookups
            .iter()
            .map(|(_, lookup)| super::built_rules(lookup))
            .collect();
        if built.lookups[first..] != expected[..] {
            return Err(invalid_output(
                "The output GSUB does not have the manifest's alternates.",
            ));
        }
        if systems.is_empty() {
            systems = [*b"DFLT", *b"latn"]
                .into_iter()
                .map(|script| (script, None, BTreeMap::new()))
                .collect();
        }
        for (script, _, features) in &mut systems {
            let _ = script;
            for (offset, (tag, _)) in lookups.iter().enumerate() {
                features
                    .entry(*tag)
                    .or_default()
                    .insert((first + offset) as u16);
            }
        }
        let filled = |systems: Vec<compose_layout::SystemFeatures>| {
            systems
                .into_iter()
                .filter(|(_, _, features)| !features.is_empty())
                .collect::<Vec<_>>()
        };
        if filled(actual.systems) != filled(systems) {
            return Err(invalid_output(
                "The output GSUB does not register the alternates in every language system.",
            ));
        }
        Ok(())
    }
}

/// The outlines of the output glyphs.
struct Outlines {
    glyf: Vec<Vec<u8>>,
    cff: Vec<CffGlyph>,
    bounds: Vec<Option<[i16; 4]>>,
}

/// The output font and what the readback compares.
struct Output {
    bytes: Vec<u8>,
    advances: Vec<u16>,
    total: u16,
    dropped: Vec<String>,
    layout: Option<Vec<([u8; 4], Lookup)>>,
}

fn int16(value: i32, what: &str) -> Result<i16> {
    i16::try_from(value).map_err(|_| {
        coordinate_out_of_range(format!("The {what} {value} is outside -32768 to 32767."))
    })
}

fn box16(bounds: [f64; 4]) -> Result<[i16; 4]> {
    let mut out = [0i16; 4];
    for (index, value) in bounds.iter().enumerate() {
        if !(-32768.0..=32767.0).contains(value) {
            return Err(coordinate_out_of_range(format!(
                "The glyph box value {value} is outside -32768 to 32767."
            )));
        }
        out[index] = *value as i16;
    }
    Ok(out)
}

fn shift(segment: compose_cff::Segment, dx: f64) -> Segment {
    let p = |[x, y]: [f64; 2]| [x + dx, y];
    match segment {
        compose_cff::Segment::Move(point) => Segment::Move(p(point)),
        compose_cff::Segment::Line(point) => Segment::Line(p(point)),
        compose_cff::Segment::Cubic(points) => Segment::Cubic(points.map(p)),
    }
}

/// Contours of lines and cubic curves as quadratic `glyf` contours of
/// rounded points (ADR 0047, 輪郭の形).
fn quadratic(contours: &[Contour], tolerance: f64) -> Result<Vec<Vec<(i16, i16, bool)>>> {
    let round = |value: f64| -> Result<i16> {
        let rounded = super::manifest::round(value);
        i16::try_from(rounded).map_err(|_| {
            coordinate_out_of_range(format!(
                "The rounded coordinate {rounded} is outside -32768 to 32767."
            ))
        })
    };
    let point =
        |[x, y]: [f64; 2], on: bool| -> Result<(i16, i16, bool)> { Ok((round(x)?, round(y)?, on)) };
    contours
        .iter()
        .map(|contour| {
            let mut out = Vec::new();
            let mut current = [0.0; 2];
            for segment in outline::cff_segments(contour) {
                match segment {
                    compose_cff::Segment::Move(p) | compose_cff::Segment::Line(p) => {
                        out.push(point(p, true)?);
                        current = p;
                    }
                    compose_cff::Segment::Cubic([c1, c2, p]) => {
                        let controls = cu2qu::quadratic([current, c1, c2, p], tolerance)
                            .ok_or_else(|| {
                                Error::new(
                                    "approximation_failed",
                                    format!(
                                        "A cubic curve needs more than {} quadratic curves within {tolerance} font units.",
                                        cu2qu::MAX_N
                                    ),
                                )
                            })?;
                        for control in controls {
                            out.push(point(control, false)?);
                        }
                        out.push(point(p, true)?);
                        current = p;
                    }
                }
            }
            if out.len() > 1 && out.first() == out.last() {
                out.pop();
            }
            Ok(out)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Publishing (ADR 0047, 書き出しと記録)

#[derive(Serialize)]
struct SourceRecord<'a> {
    id: &'a str,
    sha256: &'a str,
    face: u32,
}

#[derive(Serialize)]
struct Record<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    manifest: Option<&'a EditManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    batch: Option<&'a Batch>,
    source: SourceRecord<'a>,
    svg: Vec<SvgRecord>,
    font_sha256: String,
    preflight: PreflightReport,
    dropped_feature_params: &'a [String],
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    default_axes: &'a BTreeMap<String, f64>,
    notices: BTreeMap<String, PathBuf>,
}

fn publish(
    edit: &EditManifest,
    source: &Source<'_>,
    edited: &Edited<'_, '_>,
    output: &Output,
    mut report: PreflightReport,
    default_axes: &BTreeMap<String, f64>,
    destination: &Path,
) -> Result<Edit> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = crate::tempfile::Builder::new()
        .prefix(".ktav-edit-")
        .tempdir_in(parent)?;
    let folder = staging.path();
    fs::create_dir(folder.join("notices"))?;
    let mut notices = BTreeMap::new();
    for font in &mut report.fonts {
        for document in &mut font.documents {
            let path = PathBuf::from("notices").join(format!("{}.txt", document.sha256));
            if let Some(supplied) = source
                .documents
                .iter()
                .find(|supplied| supplied.path == document.path)
            {
                fs::write(folder.join(&path), supplied.bytes)?;
            }
            document.path = path.clone();
            notices.insert(document.sha256.clone(), path);
        }
    }
    let filename = if edited.original.cff {
        "font.otf"
    } else {
        "font.ttf"
    };
    let svg: Vec<SvgRecord> = if edited.batch.is_none() {
        edit.replacements
            .iter()
            .map(|entry| &entry.svg)
            .chain(edit.glyphs.iter().map(|glyph| &glyph.svg))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|svg| SvgRecord {
                path: svg.clone(),
                sha256: edited.files[&edit.base.join(svg)].0.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let record = Record {
        manifest: edited.batch.is_none().then_some(edit),
        batch: edited.batch.map(|plan| plan.batch),
        source: SourceRecord {
            id: &source.font.id,
            sha256: &source.font.sha256,
            face: source.font.face,
        },
        svg,
        font_sha256: crate::sha256(&output.bytes),
        preflight: report,
        dropped_feature_params: &output.dropped,
        default_axes,
        notices,
    };
    fs::write(folder.join(filename), &output.bytes)?;
    fs::write(
        folder.join("edit.json"),
        serde_json::to_vec_pretty(&record)?,
    )?;
    crate::tempfile::rename_dir_noclobber(folder, destination).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            destination_exists(destination)
        } else {
            Error::from(error)
        }
    })?;
    let _ = staging.keep();
    Ok(Edit {
        font: destination.join(filename),
        record: destination.join("edit.json"),
    })
}

pub(crate) fn fuzz_edit_tables(data: &[u8]) {
    let _ = glyf::parse(data);
    let _ = glyf::expanded(0, &|_| glyf::parse(data), 0);
    let _ = names::Names::read(data);
    let _ = read_format14(data);
    if let Some((count, table)) = data.split_first_chunk::<2>() {
        let _ = tables::Post::read(table, u16::from_be_bytes(*count));
    }
}
