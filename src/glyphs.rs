//! Fonts built from SVG glyphs and a TOML manifest: `ktav font build`
//! (ADR 0045), with glyph variants (ADR 0046) and kern pairs (ADR 0050).
//!
//! Builds CFF or TrueType outlines and records the inputs in build.json.

mod base_jstf;
pub mod batch;
mod color;
mod dyadic;
pub mod edit;
mod gdef;
mod layout;
mod manifest;
mod math;
mod opentype;
mod outline;
mod profile;
mod tables;
#[cfg(test)]
mod tests;
mod topology;
mod truetype;
mod value;
mod variants;
mod variation;

pub use base_jstf::{Baseline, BaselineAxis, Justification, JustificationPriority};
pub use gdef::GlyphDefinitions;
pub use layout::{
    ApplyLookup, ChainRule, CursiveAnchors, FeatureEntry, Ignore, LigatureRule, LookupEntry,
    LookupRules, Mark, PairRule, ReverseRule, SequenceRule, SizeFeature, Tag,
};
pub use manifest::{
    Boundary, Contextual, FaceDetails, Feature, Font, Glyph, Kerning, Ligature, Manifest, Outline,
};
pub use math::{AssemblyPart, Math, MathGlyph, MathKern, MathKerns, Stretch};
pub use profile::{DropTable, Profile};
pub use value::{Adjustment, Point, Scalar};
pub use variants::{Alternate, AlternateFeature, VariationSequence};
pub use variation::{Axis, AxisValue, Location, Master, MasterMetrics, NamedInstance, Variation};

use crate::compose_cff::{self, CffGlyph};
use crate::compose_emoji::ContextRule;
use crate::compose_emoji::{self, Lookup};
use crate::compose_layout::{
    self, BuiltContext, BuiltGpos, BuiltGsub, BuiltLayout, BuiltRules, KernPairs, KernVariations,
};
use crate::compose_ttf;
use crate::font_data::{Face, GlyphId};
use crate::{Error, Result};
use color::{ColorGlyphs, Fill};
use outline::{Contour, Segment};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use variation::{Drawing, Space, tables::Store};

pub(crate) fn invalid_manifest(message: impl Into<String>) -> Error {
    Error::new("invalid_manifest", message)
}

fn svg_unreadable(path: &Path, message: impl std::fmt::Display) -> Error {
    Error {
        path: Some(path.to_owned()),
        ..Error::new("svg_unreadable", format!("{}: {message}", path.display()))
    }
}

fn svg_unsupported(path: &Path, message: impl std::fmt::Display) -> Error {
    Error {
        path: Some(path.to_owned()),
        ..Error::new("svg_unsupported", format!("{}: {message}", path.display()))
    }
}

fn coordinate_out_of_range(message: impl Into<String>) -> Error {
    Error::new("coordinate_out_of_range", message)
}

fn invalid_output(message: impl Into<String>) -> Error {
    Error::new("invalid_output", message)
}

fn layout_overflow(error: Error) -> Error {
    Error::new("layout_overflow", error.message)
}

fn layout_overflow_of(table: &str) -> Error {
    Error::new(
        "layout_overflow",
        format!("The output {table} exceeds its 16-bit offset limits."),
    )
}

/// The files of a build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Build {
    pub font: PathBuf,
    pub record: PathBuf,
}

/// The writer and the checker that tests replace to reach the errors that
/// no input causes (ADR 0045, I10).
/// Writes a `GSUB` of built lookups for the scripts.
type GsubWriter = fn(&[[u8; 4]], &BuiltLayout) -> Result<Vec<u8>>;

/// Writes the subtables of a lookup (ADR 0049 I9).
type SubtableWriter = fn(&Lookup) -> Result<Vec<(u16, Vec<u8>)>>;

/// Writes a `GPOS` of built lookups for the scripts (ADR 0050 I7).
type GposWriter = fn(&[[u8; 4]], &BuiltLayout) -> Result<Vec<u8>>;

/// Writes the PairPos subtables of the kern pairs (ADR 0050 I7).
type KernWriter = fn(&KernPairs) -> Result<Vec<(u16, Vec<u8>)>>;

struct Seams {
    write_gsub: GsubWriter,
    findings: fn(&[u8]) -> Vec<String>,
    lookup_subtables: SubtableWriter,
    word_ligatures: fn(&BuiltGsub) -> WordLigatures,
    kern_subtables: KernWriter,
    write_gpos: GposWriter,
}

impl Default for Seams {
    fn default() -> Self {
        Seams {
            write_gsub: compose_layout::write_built_gsub,
            findings: validation_findings,
            lookup_subtables: compose_emoji::lookup_subtables,
            word_ligatures: read_word_ligatures,
            kern_subtables: compose_layout::kern_subtables,
            write_gpos: compose_layout::write_built_gpos,
        }
    }
}

/// The word ligatures of a `GSUB` (ADR 0049, 出力の確かめ): for each
/// feature of the default language system of the first script, the rules
/// of its type 6 lookups, each followed by the rules of the lookups that
/// its records call.
pub(crate) type WordLigatures = BTreeMap<[u8; 4], Vec<BuiltRules>>;

/// Reads the word ligatures of a `GSUB`. A called lookup outside the list
/// reads as `BuiltRules::Other(0)`.
fn read_word_ligatures(gsub: &BuiltGsub) -> WordLigatures {
    let Some(features) = gsub.scripts.values().next() else {
        return WordLigatures::new();
    };
    features
        .iter()
        .filter_map(|(tag, indices)| {
            let rules: Vec<BuiltRules> = indices
                .iter()
                .filter_map(|index| match gsub.lookups.get(usize::from(*index)) {
                    Some(BuiltRules::Contexts(contexts)) => Some(contexts),
                    _ => None,
                })
                .flat_map(|contexts| {
                    let called: BTreeSet<u16> = contexts
                        .iter()
                        .flat_map(|context| context.records.iter().map(|(_, lookup)| *lookup))
                        .collect();
                    std::iter::once(BuiltRules::Contexts(contexts.clone())).chain(
                        called.into_iter().map(|index| {
                            gsub.lookups
                                .get(usize::from(index))
                                .cloned()
                                .unwrap_or(BuiltRules::Other(0))
                        }),
                    )
                })
                .collect();
            (!rules.is_empty()).then_some((*tag, rules))
        })
        .collect()
}

/// The findings of `sofel_validate`, the check of `ktav font validate`.
fn validation_findings(bytes: &[u8]) -> Vec<String> {
    let validation = crate::probe::validate(&crate::probe::Target {
        source: "font.otf".to_owned(),
        bytes: bytes.to_vec(),
        face: None,
    });
    validation
        .findings
        .iter()
        .map(|finding| format!("{} {}: {}", finding.table, finding.kind, finding.message))
        .collect()
}

/// The scripts whose default language systems carry the features.
const SCRIPTS: [[u8; 4]; 2] = [*b"DFLT", *b"latn"];

/// The most glyphs a font has.
const GLYPH_LIMIT: usize = 65535;

/// Builds the font of a manifest into `destination`, which must not exist.
pub fn build(manifest: &Manifest, destination: &Path) -> Result<Build> {
    build_with(manifest, destination, &Seams::default())
}

/// One output glyph before encoding.
struct Prepared {
    name: String,
    svg: PathBuf,
    advance: u16,
    contours: Vec<Contour>,
    layers: Vec<(Vec<Contour>, Fill)>,
    /// How the glyph varies over the free axes (ADR 0087).
    varied: Option<variation::VariedGlyph>,
}

/// An SVG file: its bytes' SHA-256 and its shapes.
struct Read {
    sha256: String,
    glyph: outline::Glyph,
}

fn build_with(manifest: &Manifest, destination: &Path, seams: &Seams) -> Result<Build> {
    if destination.symlink_metadata().is_ok() {
        return Err(destination_exists(destination));
    }
    let font = &manifest.font;
    let generated = !manifest.glyphs.iter().any(|glyph| glyph.name == ".notdef");
    if manifest.glyphs.len() + usize::from(generated) > GLYPH_LIMIT {
        return Err(too_many_glyphs(
            manifest.glyphs.len() + usize::from(generated),
        ));
    }
    let cut = &manifest.cut;
    let space = Space::new(&manifest.variation, &cut.pins)?;
    if space.is_variable() && font.outline != Outline::Glyf {
        return Err(invalid_manifest(
            "A variable font needs outline = \"glyf\"; fix every axis with a profile to use cff.",
        ));
    }
    let mut files = Files::default();
    let mut prepared = Vec::new();
    for glyph in &manifest.glyphs {
        let read = files.read(manifest, &glyph.svg)?;
        let default = prepare(glyph, &manifest.base.join(&glyph.svg), &read.glyph)?;
        prepared.push(if manifest.variation.axes.is_empty() {
            default
        } else {
            vary(manifest, glyph, default, &space, &mut files)?
        });
    }
    let notdef = match prepared.iter().position(|glyph| glyph.name == ".notdef") {
        Some(index) => prepared.remove(index),
        None => generated_notdef(font),
    };
    let ordered: Vec<&Prepared> = std::iter::once(&notdef).chain(&prepared).collect();
    let layers: usize = ordered.iter().map(|glyph| glyph.layers.len()).sum();
    if ordered.len() + layers > GLYPH_LIMIT {
        return Err(too_many_glyphs(ordered.len() + layers));
    }
    let mut ids: BTreeMap<&str, u16> = ordered
        .iter()
        .enumerate()
        .map(|(id, glyph)| (glyph.name.as_str(), id as u16))
        .collect();
    // The manifest glyphs, which variants refer to, without the layers.
    let glyph_ids = ids.clone();
    let mut layer_names = Vec::new();
    for glyph in &ordered {
        for index in 0..glyph.layers.len() {
            let name = format!("{}.layer{index}", glyph.name);
            if name.len() > manifest::NAME_LIMIT {
                return Err(invalid_manifest(format!(
                    "The layer glyph name {name:?} is longer than 63 characters."
                )));
            }
            layer_names.push(name);
        }
    }
    for (name, id) in layer_names.iter().zip(ordered.len() as u16..) {
        if ids.insert(name.as_str(), id).is_some() {
            return Err(Error::new(
                "duplicate_glyph_name",
                format!("The layer glyph name {name:?} is also a glyph name."),
            ));
        }
    }

    // Glyphs in output order: the glyphs, then the layers.
    let (outlines, metrics, color_glyphs) = encode_outlines(font, &ordered)?;

    let mut mapping: Vec<(u32, u16)> = manifest
        .glyphs
        .iter()
        .filter_map(|glyph| glyph.codepoint.map(|code| (code, ids[glyph.name.as_str()])))
        .collect();
    mapping.sort_unstable();

    let resolve = |name: &str| {
        glyph_ids
            .get(name)
            .copied()
            .ok_or_else(|| variants::unknown_glyph(name))
    };
    let mapped = |code: u32| {
        mapping
            .binary_search_by_key(&code, |(code, _)| *code)
            .ok()
            .map(|index| mapping[index].1)
    };
    let sequences = variants::sequences(&manifest.variation_sequences, &resolve, &mapped)?;
    let alternates = variants::resolve_alternates(&manifest.alternates, &resolve)?;

    let separators = font
        .word_separators
        .iter()
        .filter_map(|code| mapped(*code))
        .map(Ok)
        .chain(
            manifest
                .variation_sequences
                .iter()
                .filter(|sequence| font.word_separators.contains(&sequence.base))
                .map(|sequence| resolve(&sequence.glyph)),
        )
        .chain(
            cut.not_word
                .iter()
                .filter_map(|name| glyph_ids.get(name.as_str()).copied().map(Ok)),
        )
        .collect::<Result<Vec<u16>>>()?;
    let word = word_glyphs(
        (ordered.len() + layers) as u16,
        ordered.len() as u16,
        &separators,
        &alternates,
    );

    let mut extra = Vec::new();
    let mut lookups = gsub_lookups(
        manifest,
        &ids,
        &word,
        variants::alternate_lookups(&alternates)
            .into_iter()
            .filter(|(tag, _)| cut.keeps(*tag))
            .collect(),
    )?;
    let contextual_length = add_contextual(&mut lookups, &manifest.contextual, &glyph_ids)?;
    let (pairs, kern_deltas) = kern_pairs(manifest, &space, &glyph_ids)?;
    let mut variations = Store::default();
    let indices = kern_deltas
        .iter()
        .map(|(pair, deltas)| Ok((*pair, variations.row(deltas)?)))
        .collect::<Result<KernVariations>>()?;
    if !variations.is_empty() && cut.drops_table(DropTable::Gdef) {
        return Err(invalid_manifest(
            "The profile drops GDEF, which holds the deltas of the variable values.",
        ));
    }
    let store = if variations.is_empty() {
        Vec::new()
    } else {
        variations.bytes(&space)
    };
    let opentype = opentype::resolve(
        manifest,
        layout::Older {
            substitutions: lookups.clone(),
            kerning: pairs.clone(),
            scripts: SCRIPTS.to_vec(),
        },
        store,
        (ordered.len() + layers) as u16,
        &|glyph| metrics[usize::from(glyph)].bounds,
    )?;
    extra.extend(opentype.write()?);
    let expected_layout = if lookups.is_empty() || opentype.has_layout {
        None
    } else {
        let (built, expected) = gsub_layout(&lookups, seams.lookup_subtables)?;
        extra.push((
            *b"GSUB",
            (seams.write_gsub)(&SCRIPTS, &built).map_err(layout_overflow)?,
        ));
        Some(expected)
    };
    let expected_gpos = if pairs.is_empty() || opentype.has_layout {
        None
    } else {
        // ADR 0050, GPOS: one `kern` lookup of PairPos format 1 subtables.
        let parts = if indices.is_empty() {
            (seams.kern_subtables)(&pairs)
        } else {
            compose_layout::varied_kern_subtables(&pairs, &indices)
        }
        .map_err(layout_overflow)?;
        let built: BuiltLayout = vec![(parts, vec![*b"kern"])];
        extra.push((
            *b"GPOS",
            (seams.write_gpos)(&SCRIPTS, &built).map_err(layout_overflow)?,
        ));
        Some(BuiltGpos::kern(&SCRIPTS, &pairs, indices))
    };
    // ADR 0051, usMaxContext の値: a ligature gives its component count, a
    // word ligature one more for its lookahead glyph; alternates without
    // ligatures give 1; kern pairs give at least 2.
    let max_context = manifest
        .ligatures
        .iter()
        .map(|ligature| {
            ligature.components.len() + usize::from(ligature.boundary == Boundary::Word)
        })
        .max()
        .unwrap_or(usize::from(!alternates.is_empty()))
        .max(if pairs.is_empty() { 0 } else { 2 })
        .max(usize::from(contextual_length))
        .max(usize::from(opentype.max_context)) as u16;
    if !color_glyphs.is_empty() {
        let (colr, cpal) = color::tables(&color_glyphs);
        extra.push((*b"COLR", colr));
        extra.push((*b"CPAL", cpal));
    }

    let layout = tables::metrics(font, &metrics)?;
    let advances: Vec<u16> = metrics.iter().map(|glyph| glyph.advance).collect();
    let codepoints: Vec<u32> = mapping.iter().map(|(code, _)| *code).collect();
    let postscript = tables::postscript_name(font);
    let mut head = tables::head(font, layout.bounds);
    let mut os2 = tables::os2(font, &codepoints, &advances, max_context);
    let mut post = tables::post(font);
    let metrics = vary_metrics(manifest, &space, &mut os2, &mut post)?;
    let mut names = opentype.strings.clone();
    if space.is_variable() {
        let varied: Vec<_> = ordered.iter().map(|glyph| glyph.varied.as_ref()).collect();
        let output = variation::tables::build(
            &manifest.variation,
            &cut.pins,
            &space,
            &varied,
            &metrics,
            !cut.drops_table(DropTable::Stat),
            layout::FIRST_NAME_ID + names.len() as u16,
        )?;
        extra.extend(output.tables);
        names.extend(output.names);
    }
    let (sfnt_version, filename) = match outlines {
        EncodedOutlines::Cff(outlines) => {
            let cff = compose_cff::cff_table(
                &postscript,
                font.units_per_em,
                layout.bounds,
                &outlines,
                &advances,
            )
            .map_err(|error| invalid_output(error.message))?;
            extra.extend([
                (*b"CFF ", cff),
                (*b"VORG", tables::vorg(font)),
                (*b"maxp", tables::maxp(advances.len() as u16)),
            ]);
            (*b"OTTO", "font.otf")
        }
        EncodedOutlines::Glyf(outlines) => {
            head[50..52].copy_from_slice(&1u16.to_be_bytes());
            extra.extend(truetype::tables(&outlines)?);
            ([0, 1, 0, 0], "font.ttf")
        }
    };
    extra.extend([
        (*b"OS/2", os2),
        (*b"cmap", tables::cmap(&mapping, &sequences)),
        (*b"head", head),
        (*b"hhea", layout.hhea),
        (*b"hmtx", layout.hmtx),
        (*b"name", tables::name(font, &postscript, &names)?),
        (*b"post", post),
        (*b"vhea", layout.vhea),
        (*b"vmtx", layout.vmtx),
    ]);
    let bytes =
        compose_ttf::sfnt(sfnt_version, extra).map_err(|error| invalid_output(error.message))?;

    check_output(
        &bytes,
        &mapping,
        &sequences,
        &advances,
        (!opentype.has_layout).then_some((expected_layout.as_ref(), expected_gpos.as_ref())),
        seams.word_ligatures,
    )?;
    opentype.check(&bytes, &names)?;
    let findings = (seams.findings)(&bytes);
    if !findings.is_empty() {
        return Err(invalid_output(format!(
            "sofel_validate reports: {}",
            findings.join("; ")
        )));
    }
    let svg: Vec<SvgRecord> = files
        .0
        .into_iter()
        .map(|(path, read)| SvgRecord {
            path,
            sha256: read.sha256,
        })
        .collect();
    publish(manifest, destination, filename, &bytes, svg)
}

/// The SVG files of a build by their path in the manifest.
#[derive(Default)]
struct Files(BTreeMap<PathBuf, Read>);

impl Files {
    fn read(&mut self, manifest: &Manifest, svg: &Path) -> Result<&Read> {
        if !self.0.contains_key(svg) {
            let path = manifest.base.join(svg);
            let data = fs::read(&path)
                .map_err(|error| svg_unreadable(&path, format!("cannot be read: {error}")))?;
            let (ascender, descender) = (manifest.font.ascender, manifest.font.descender);
            let read = Read {
                sha256: crate::sha256(&data),
                glyph: outline::read(&path, &data, ascender, descender)?,
            };
            self.0.insert(svg.to_owned(), read);
        }
        Ok(&self.0[svg])
    }
}

/// Resolves a glyph with the SVG of each master (ADR 0087).
fn vary(
    manifest: &Manifest,
    glyph: &Glyph,
    default: Prepared,
    space: &Space,
    files: &mut Files,
) -> Result<Prepared> {
    if !default.layers.is_empty() {
        return Err(svg_unsupported(
            &default.svg,
            "A font with axes requires monochrome glyphs.",
        ));
    }
    let drawing = |prepared: Prepared| Drawing {
        contours: prepared.contours,
        advance: prepared.advance,
    };
    let mut masters = Vec::with_capacity(manifest.variation.masters.len());
    for master in &manifest.variation.masters {
        let svg = master.svg.join(&glyph.svg);
        let path = manifest.base.join(&svg);
        if master.sparse && !path.try_exists().unwrap_or(true) {
            masters.push(None);
            continue;
        }
        let prepared = prepare(glyph, &path, &files.read(manifest, &svg)?.glyph)?;
        masters.push(Some((path, drawing(prepared))));
    }
    let (name, svg) = (default.name.clone(), default.svg.clone());
    let default = drawing(default);
    let (resolved, varied) = variation::glyph(
        space,
        &manifest.variation,
        &name,
        (&svg, &default),
        &masters,
    )?;
    Ok(Prepared {
        name,
        svg,
        advance: resolved.advance,
        contours: resolved.contours,
        layers: Vec::new(),
        varied,
    })
}

/// Resolves the metrics of the masters and writes their defaults.
fn vary_metrics(
    manifest: &Manifest,
    space: &Space,
    os2: &mut [u8],
    post: &mut [u8],
) -> Result<[variation::Varying; 4]> {
    let int16 = |table: &[u8], at: usize| i16::from_be_bytes([table[at], table[at + 1]]);
    let base = [
        int16(os2, 88),
        int16(post, 8),
        int16(post, 10),
        int16(os2, 86),
    ];
    let metrics = variation::tables::metrics(&manifest.variation, space, base)?;
    let mut set = |post_table: bool, at: usize, index: usize| {
        let table = if post_table { &mut *post } else { &mut *os2 };
        table[at..at + 2].copy_from_slice(&(metrics[index].default as i16).to_be_bytes());
    };
    set(false, 88, 0);
    set(true, 8, 1);
    set(true, 10, 2);
    set(false, 86, 3);
    Ok(metrics)
}

enum EncodedOutlines {
    Cff(Vec<CffGlyph>),
    Glyf(Vec<truetype::Glyph>),
}

fn encode_outlines(
    font: &Font,
    ordered: &[&Prepared],
) -> Result<(EncodedOutlines, Vec<tables::Metrics>, ColorGlyphs)> {
    let mut metrics = Vec::new();
    if font.outline == Outline::Glyf {
        let mut outlines = Vec::new();
        for glyph in ordered {
            if !glyph.layers.is_empty() {
                return Err(svg_unsupported(
                    &glyph.svg,
                    "TrueType builds require monochrome glyphs.",
                ));
            }
            let source = match &glyph.varied {
                Some(varied) => truetype::Source::Points(&varied.contours),
                None if font.overlap => truetype::Source::Overlapping(&glyph.contours),
                None => truetype::Source::Checked(&glyph.contours),
            };
            let encoded = truetype::encode(&glyph.svg, &glyph.name, source)?;
            metrics.push(tables::Metrics {
                advance: glyph.advance,
                bounds: encoded.bounds,
            });
            outlines.push(encoded);
        }
        return Ok((EncodedOutlines::Glyf(outlines), metrics, Vec::new()));
    }

    let mut outlines = Vec::new();
    let mut color_glyphs = Vec::new();
    let mut layer_glyphs = Vec::new();
    let mut layer_id = ordered.len() as u16;
    for (id, glyph) in ordered.iter().enumerate() {
        let encoded = outline::encode(&glyph.svg, &glyph.name, &glyph.contours)?;
        metrics.push(tables::Metrics {
            advance: glyph.advance,
            bounds: encoded.bounds,
        });
        outlines.push(encoded);
        if !glyph.layers.is_empty() {
            let mut paints = Vec::new();
            for (contours, fill) in &glyph.layers {
                let encoded = outline::encode(&glyph.svg, &glyph.name, contours)?;
                layer_glyphs.push((glyph.advance, encoded));
                paints.push((layer_id, fill.clone()));
                layer_id += 1;
            }
            color_glyphs.push((id as u16, paints));
        }
    }
    for (advance, encoded) in layer_glyphs {
        metrics.push(tables::Metrics {
            advance,
            bounds: encoded.bounds,
        });
        outlines.push(encoded);
    }
    Ok((EncodedOutlines::Cff(outlines), metrics, color_glyphs))
}

fn too_many_glyphs(count: usize) -> Error {
    Error::new(
        "too_many_glyphs",
        format!("The font would have {count} glyphs, more than 65535."),
    )
}

fn destination_exists(destination: &Path) -> Error {
    Error {
        path: Some(destination.to_owned()),
        ..Error::new(
            "destination_exists",
            "The build destination already exists.",
        )
    }
}

/// The fills, layers and outline of a manifest glyph.
fn prepare(glyph: &Glyph, path: &Path, read: &outline::Glyph) -> Result<Prepared> {
    let mut shapes = Vec::new();
    for drawn in &read.shapes {
        if let Some(fill) = color::fill(path, &drawn.shape, &read.conversion)? {
            shapes.push((drawn.contours.clone(), fill));
        }
    }
    let fills: Vec<Fill> = shapes.iter().map(|(_, fill)| fill.clone()).collect();
    let monochrome = glyph.monochrome || color::is_monochrome(&fills);
    if !monochrome && shapes.len() > usize::from(u8::MAX) {
        return Err(Error::new(
            "too_many_layers",
            format!(
                "{}: glyph {:?} has {} shapes; a color glyph has at most 255 layers.",
                path.display(),
                glyph.name,
                shapes.len()
            ),
        ));
    }
    let advance = match glyph.advance {
        Some(advance) => advance,
        None => {
            let width = manifest::round(read.width);
            u16::try_from(width)
                .ok()
                .filter(|width| *width <= 32767)
                .ok_or_else(|| {
                    coordinate_out_of_range(format!(
                        "{}: glyph {:?} has the advance {width}, more than 32767.",
                        path.display(),
                        glyph.name
                    ))
                })?
        }
    };
    Ok(Prepared {
        name: glyph.name.clone(),
        svg: path.to_owned(),
        advance,
        contours: shapes
            .iter()
            .flat_map(|(contours, _)| contours.clone())
            .collect(),
        layers: if monochrome { Vec::new() } else { shapes },
        varied: None,
    })
}

/// The frame `.notdef` of ADR 0045 (字形の並び).
fn generated_notdef(font: &Font) -> Prepared {
    let em = i64::from(font.units_per_em);
    let advance = manifest::round(em as f64 / 2.0);
    let t = manifest::round(em as f64 / 20.0).max(1);
    let (bottom, top) = (i64::from(font.descender), i64::from(font.ascender));
    let rect = |left: i64, bottom: i64, right: i64, top: i64, outer: bool| -> Contour {
        let p = |x: i64, y: i64| [x as f64, y as f64];
        let corners = if outer {
            [
                p(left, bottom),
                p(right, bottom),
                p(right, top),
                p(left, top),
            ]
        } else {
            [
                p(left, bottom),
                p(left, top),
                p(right, top),
                p(right, bottom),
            ]
        };
        std::iter::once(Segment::Move(corners[0]))
            .chain(corners[1..].iter().map(|corner| Segment::Line(*corner)))
            .collect()
    };
    let (left, right) = (t, advance - t);
    let mut contours = vec![rect(left, bottom, right, top, true)];
    if right - left > 2 * t && top - bottom > 2 * t {
        contours.push(rect(left + t, bottom + t, right - t, top - t, false));
    }
    Prepared {
        name: ".notdef".to_owned(),
        svg: PathBuf::from(".notdef"),
        advance: advance as u16,
        contours,
        layers: Vec::new(),
        varied: None,
    }
}

/// The word glyphs `W` of ADR 0049 (語の字形): the glyphs below `count`
/// but `.notdef`, the layers from `first_layer`, the `separators` and the
/// alternates of glyphs outside `W`, repeated until nothing changes.
fn word_glyphs(
    count: u16,
    first_layer: u16,
    separators: &[u16],
    alternates: &variants::Resolved,
) -> BTreeSet<u16> {
    let mut outside: BTreeSet<u16> = std::iter::once(0)
        .chain(first_layer..count)
        .chain(separators.iter().copied())
        .collect();
    loop {
        let added: Vec<u16> = alternates
            .iter()
            .filter(|(glyph, alternate, _)| outside.contains(glyph) && !outside.contains(alternate))
            .map(|(_, alternate, _)| *alternate)
            .collect();
        if added.is_empty() {
            break;
        }
        outside.extend(added);
    }
    (0..count)
        .filter(|glyph| !outside.contains(glyph))
        .collect()
}

/// The output `GSUB` lookups in order, each with the feature that
/// registers it; the lookups that word lookups call have none.
type GsubLookups = Vec<(Option<[u8; 4]>, Lookup)>;

/// The lookups of ADR 0049 (lookup の作り方): the type 6 lookups of word
/// ligatures in `rlig`, `liga`, `dlig` order, the type 4 lookups of the
/// other ligatures (ADR 0045, 合字) in the same order, the `alternates`
/// lookups (ADR 0046), and the type 4 lookups that the type 6 lookups call.
fn gsub_lookups(
    manifest: &Manifest,
    ids: &BTreeMap<&str, u16>,
    word: &BTreeSet<u16>,
    alternates: Vec<([u8; 4], Lookup)>,
) -> Result<GsubLookups> {
    let glyphs = |ligature: &Ligature| -> Vec<u16> {
        ligature
            .components
            .iter()
            .map(|name| ids[name.as_str()])
            .collect()
    };
    for ligature in &manifest.ligatures {
        if ligature.boundary == Boundary::Word
            && let Some(name) = ligature
                .components
                .iter()
                .find(|name| !word.contains(&ids[name.as_str()]))
        {
            return Err(invalid_manifest(format!(
                "The word ligature {:?} has the component {name:?}, which is not a word glyph.",
                ligature.components
            )));
        }
    }
    let by_feature = |boundary: Boundary| -> BTreeMap<Feature, Vec<&Ligature>> {
        let mut features: BTreeMap<Feature, Vec<&Ligature>> = BTreeMap::new();
        for ligature in &manifest.ligatures {
            if ligature.boundary == boundary {
                features.entry(ligature.feature).or_default().push(ligature);
            }
        }
        features
    };
    let words = by_feature(Boundary::Word);
    let plain = by_feature(Boundary::None);
    let first_called = words.len() + plain.len() + alternates.len();
    let contexts = words
        .iter()
        .enumerate()
        .map(|(index, (feature, ligatures))| {
            let called = (first_called + index) as u16;
            let mut ordered: Vec<(Vec<u16>, &&Ligature)> = ligatures
                .iter()
                .map(|ligature| (glyphs(ligature), ligature))
                .collect();
            // A stable sort keeps the manifest order of equal keys.
            ordered.sort_by_key(|(glyphs, _)| (glyphs[0], std::cmp::Reverse(glyphs.len())));
            let rules = ordered
                .into_iter()
                .flat_map(|(glyphs, _)| {
                    let input: Vec<BTreeSet<u16>> = glyphs
                        .iter()
                        .map(|glyph| BTreeSet::from([*glyph]))
                        .collect();
                    [
                        ContextRule {
                            backtrack: vec![word.clone()],
                            input: input.clone(),
                            ..ContextRule::default()
                        },
                        ContextRule {
                            input: input.clone(),
                            lookahead: vec![word.clone()],
                            ..ContextRule::default()
                        },
                        ContextRule {
                            input,
                            records: vec![(0, called)],
                            ..ContextRule::default()
                        },
                    ]
                })
                .collect();
            (Some(feature.tag()), Lookup::Context(rules))
        });
    let lookups = contexts
        .collect::<Vec<_>>()
        .into_iter()
        .chain(
            plain
                .iter()
                .map(|(feature, ligatures)| (Some(feature.tag()), ligature_lookup(ligatures, ids))),
        )
        .chain(
            alternates
                .into_iter()
                .map(|(tag, lookup)| (Some(tag), lookup)),
        )
        .chain(
            words
                .values()
                .map(|ligatures| (None, ligature_lookup(ligatures, ids))),
        )
        .collect();
    Ok(lookups)
}

/// Adds one calt lookup and its unregistered single substitutions after the ligatures.
fn add_contextual(
    lookups: &mut GsubLookups,
    entries: &[Contextual],
    ids: &BTreeMap<&str, u16>,
) -> Result<u16> {
    if entries.is_empty() {
        return Ok(0);
    }
    let overflow = || {
        Error::new(
            "layout_overflow",
            "The contextual lookups exceed the GSUB limits.",
        )
    };
    let count = lookups.len() + entries.len() + 1;
    u16::try_from(count).map_err(|_| overflow())?;
    let first_called = lookups.len() + 1;
    let mut entries: Vec<&Contextual> = entries.iter().collect();
    let length = |entry: &Contextual| entry.before.len() + entry.after.len() + 1;
    entries.sort_by_key(|entry| std::cmp::Reverse(length(entry)));
    // ADR 0051 counts the input and lookahead, without the backtrack.
    let max_context = entries
        .iter()
        .map(|entry| entry.after.len() + 1)
        .max()
        .unwrap();
    let max_context = u16::try_from(max_context).map_err(|_| overflow())?;
    let id = |name: &str| {
        ids.get(name)
            .copied()
            .ok_or_else(|| manifest::unknown_contextual_glyph(name))
    };

    let mut rules = Vec::with_capacity(entries.len());
    let mut calls = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        let members = |name: &String| id(name).map(|glyph| BTreeSet::from([glyph]));
        let input = id(&entry.input)?;
        let replacement = id(&entry.replacement)?;
        rules.push(ContextRule {
            backtrack: entry
                .before
                .iter()
                .rev()
                .map(members)
                .collect::<Result<_>>()?,
            input: vec![BTreeSet::from([input])],
            lookahead: entry.after.iter().map(members).collect::<Result<_>>()?,
            records: vec![(0, (first_called + index) as u16)],
        });
        calls.push((None, Lookup::Single(BTreeMap::from([(input, replacement)]))));
    }
    lookups.push((Some(*b"calt"), Lookup::Context(rules)));
    lookups.extend(calls);
    Ok(max_context)
}

/// The type 4 lookup of ligatures in manifest order (ADR 0045, 合字):
/// by first glyph, longer components first, and equal lengths in manifest
/// order.
fn ligature_lookup(ligatures: &[&Ligature], ids: &BTreeMap<&str, u16>) -> Lookup {
    let mut ligatures = ligatures.to_vec();
    // Longer components first; a stable sort keeps the manifest order.
    ligatures.sort_by_key(|ligature| std::cmp::Reverse(ligature.components.len()));
    let mut sets: BTreeMap<u16, Vec<(Vec<u16>, u16)>> = BTreeMap::new();
    for ligature in ligatures {
        let glyphs: Vec<u16> = ligature
            .components
            .iter()
            .map(|name| ids[name.as_str()])
            .collect();
        sets.entry(glyphs[0])
            .or_default()
            .push((glyphs[1..].to_vec(), ids[ligature.glyph.as_str()]));
    }
    Lookup::Ligature(sets)
}

/// The deltas of the kern pairs that vary.
type KernDeltas = BTreeMap<(u16, u16), Vec<i32>>;

/// The kern pairs of the manifest by glyph id (ADR 0050) at the default of
/// the free axes, and their deltas (ADR 0087). The names were checked
/// against the manifest glyphs when it was read.
fn kern_pairs(
    manifest: &Manifest,
    space: &Space,
    ids: &BTreeMap<&str, u16>,
) -> Result<(KernPairs, KernDeltas)> {
    let mut pairs = KernPairs::new();
    let mut deltas = KernDeltas::new();
    for entry in &manifest.kerning {
        let (left, right) = (ids[entry.left.as_str()], ids[entry.right.as_str()]);
        let masters: Vec<_> = manifest
            .variation
            .masters
            .iter()
            .map(|master| entry.masters.get(&master.name).copied().map(i32::from))
            .collect();
        let value = space.resolve(i32::from(entry.value), &masters);
        let default = i16::try_from(value.default).map_err(|_| {
            coordinate_out_of_range(format!(
                "The kerning of {:?} and {:?} is {}, outside -32768 to 32767.",
                entry.left, entry.right, value.default
            ))
        })?;
        pairs.entry(left).or_default().insert(right, default);
        if value.deltas.iter().any(|delta| *delta != 0) {
            deltas.insert((left, right), value.deltas);
        }
    }
    Ok((pairs, deltas))
}

/// The rules that the readback expects of a lookup.
fn built_rules(lookup: &Lookup) -> BuiltRules {
    match lookup {
        Lookup::Single(rules) => {
            BuiltRules::Singles(rules.iter().map(|(from, to)| (*from, *to)).collect())
        }
        Lookup::Alternate(sets) => BuiltRules::Alternates(
            sets.iter()
                .map(|(glyph, candidates)| (*glyph, candidates.clone()))
                .collect(),
        ),
        Lookup::Ligature(sets) => BuiltRules::Ligatures(
            sets.iter()
                .flat_map(|(first, set)| {
                    set.iter()
                        .map(|(rest, glyph)| (*first, rest.clone(), *glyph))
                })
                .collect(),
        ),
        Lookup::Multiple(_) => BuiltRules::Other(2),
        Lookup::Context(rules) => BuiltRules::Contexts(
            rules
                .iter()
                .map(|rule| BuiltContext {
                    backtrack: rule.backtrack.clone(),
                    input: rule.input.clone(),
                    lookahead: rule.lookahead.clone(),
                    records: rule.records.clone(),
                })
                .collect(),
        ),
        Lookup::Reverse(_) => BuiltRules::Other(8),
    }
}

/// The built lookups of a `GSUB`, each registered under its feature in
/// the default language systems of [`SCRIPTS`], and the layout that the
/// readback expects of them (ADR 0045, GSUB の書き出し). A lookup without
/// a feature is not registered (ADR 0049).
fn gsub_layout(
    lookups: &[(Option<[u8; 4]>, Lookup)],
    subtables: SubtableWriter,
) -> Result<(BuiltLayout, BuiltGsub)> {
    let mut built = BuiltLayout::new();
    let mut registered: BTreeMap<[u8; 4], Vec<u16>> = BTreeMap::new();
    for (index, (tag, lookup)) in lookups.iter().enumerate() {
        let parts = subtables(lookup).map_err(layout_overflow)?;
        built.push((parts, tag.iter().copied().collect()));
        if let Some(tag) = tag {
            registered.entry(*tag).or_default().push(index as u16);
        }
    }
    let expected = BuiltGsub {
        scripts: SCRIPTS
            .iter()
            .map(|script| (*script, registered.clone()))
            .collect(),
        lookups: lookups
            .iter()
            .map(|(_, lookup)| built_rules(lookup))
            .collect(),
    };
    Ok((built, expected))
}

/// Reads the output back (ADR 0045, 書き出しと記録): its glyph count,
/// cmap, variation sequences, advances, GSUB lookups and GPOS kern pairs
/// (ADR 0050) must be the manifest's. Without a `layout`, the tables of
/// ADR 0086 hold the lookups, and [`opentype::Tables::check`] reads them.
fn check_output(
    bytes: &[u8],
    mapping: &[(u32, u16)],
    sequences: &[compose_ttf::Sequence],
    advances: &[u16],
    layout: Option<(Option<&BuiltGsub>, Option<&BuiltGpos>)>,
    word_ligatures: fn(&BuiltGsub) -> WordLigatures,
) -> Result<()> {
    let read = |error: crate::font_data::FontError| invalid_output(error.to_string());
    let face = Face::new(bytes).map_err(read)?;
    if face.num_glyphs().map_err(read)? as usize != advances.len() {
        return Err(invalid_output("The output has a different glyph count."));
    }
    let cmap = face.cmap().map_err(read)?;
    for (code, glyph) in mapping {
        if cmap.map_codepoint(*code) != Some(GlyphId::new(u32::from(*glyph))) {
            return Err(invalid_output(format!(
                "The output cmap does not map U+{code:04X} to glyph {glyph}."
            )));
        }
    }
    let format14 = cmap
        .records()
        .filter_map(|record| record.subtable().ok())
        .find(|subtable| subtable.format() == 14);
    if format14.is_some() == sequences.is_empty() {
        return Err(invalid_output(
            "The output cmap format 14 does not match the variation sequences.",
        ));
    }
    for (base, selector, glyph) in sequences {
        let expected = glyph.map(|glyph| GlyphId::new(u32::from(glyph)));
        if format14.and_then(|subtable| subtable.variant(*base, *selector)) != Some(expected) {
            return Err(invalid_output(format!(
                "The output cmap does not map U+{base:04X} U+{selector:04X} as the manifest does."
            )));
        }
    }
    let hmtx = face.hmtx().map_err(read)?;
    for (id, advance) in advances.iter().enumerate() {
        if hmtx.advance(GlyphId::new(id as u32)) != Some(*advance) {
            return Err(invalid_output(format!(
                "The output advance of glyph {id} is not {advance}."
            )));
        }
    }
    let Some((layout, gpos)) = layout else {
        return Ok(());
    };
    let actual =
        compose_layout::read_built_gsub(&face).map_err(|error| invalid_output(error.message))?;
    if actual.as_ref() != layout {
        return Err(invalid_output(
            "The output GSUB does not have the manifest's ligatures, contextual substitutions and alternates.",
        ));
    }
    // ADR 0049, 出力の確かめ: each word ligature's three subtables and the
    // ligatures of the lookup they call.
    if let (Some(actual), Some(expected)) = (actual.as_ref(), layout)
        && word_ligatures(actual) != read_word_ligatures(expected)
    {
        return Err(invalid_output(
            "The output GSUB does not have the manifest's word ligatures.",
        ));
    }
    // ADR 0050, 公開の前の読み直し: the kern pairs.
    let actual =
        compose_layout::read_built_gpos(&face).map_err(|error| invalid_output(error.message))?;
    if actual.as_ref() != gpos {
        return Err(invalid_output(
            "The output GPOS does not have the manifest's kerning pairs.",
        ));
    }
    Ok(())
}

#[derive(Serialize)]
struct SvgRecord {
    path: PathBuf,
    sha256: String,
}

#[derive(Serialize)]
struct Record<'a> {
    manifest: &'a Manifest,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<&'a Profile>,
    svg: Vec<SvgRecord>,
    font_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_name: Option<&'a str>,
}

/// Writes the font and `build.json` into a staging folder beside the
/// destination and renames it without replacing anything.
fn publish(
    manifest: &Manifest,
    destination: &Path,
    filename: &str,
    bytes: &[u8],
    svg: Vec<SvgRecord>,
) -> Result<Build> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = crate::tempfile::Builder::new()
        .prefix(".ktav-build-")
        .tempdir_in(parent)?;
    let record = Record {
        manifest,
        profile: manifest.cut.profile.as_ref(),
        svg,
        font_sha256: crate::sha256(bytes),
        font_name: (manifest.font.outline == Outline::Glyf || !manifest.contextual.is_empty())
            .then_some(filename),
    };
    fs::write(staging.path().join(filename), bytes)?;
    fs::write(
        staging.path().join("build.json"),
        serde_json::to_vec_pretty(&record)?,
    )?;
    crate::tempfile::rename_dir_noclobber(staging.path(), destination).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            destination_exists(destination)
        } else {
            Error::from(error)
        }
    })?;
    let _ = staging.keep();
    Ok(Build {
        font: destination.join(filename),
        record: destination.join("build.json"),
    })
}
