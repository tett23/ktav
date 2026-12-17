//! Static OpenType writer for compositions with explicitly classified characters.

use crate::compose::{
    Adjustment, CharacterClass, ComposeMode, CompositeKind, ManagedPreflight, PreflightReport,
    Recipe, Source, SourceLicenseRequirement, VirtualCompositeConfig, VirtualLicenseSummary,
    VirtualSourceRef, emoji_18, preflight_with_mode,
};
use crate::compose_cff::{self, CffGlyph};
use crate::compose_color::{self, ColorFace, Placement};
use crate::compose_emoji::{self, ContextRule, EmojiLayout, Lookup};
use crate::compose_layout::{
    self, AdvanceBox, Block, BuiltLookups, FaceGsub, GsubPlan, Kanji, LayoutGlyph, Measure, Origin,
    Region,
};
use crate::font_data::{
    Face as FontRef, FontError, GlyphId, LocaGlyph, coverage_glyphs, non_null,
    sofel::{
        self, ReadError, glyf as glyf_flags,
        gsub::{self, SubstSubtable},
    },
    tag_text,
};
use crate::{Error, LicenseKind, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Allocation {
    pub character: char,
    pub class: CharacterClass,
}

/// Collects the characters of the recipe faces and the special entries and
/// decides the class of each one (ADR 0011, ADR 0031).
///
/// A special entry decides the face first, then the six-class table, the
/// emoji class when the emoji face has the glyph, the InDesign emoji
/// measurements, and the kanji class when the six classes are equal. A
/// dedicated emoji face contributes only characters of the emoji class.
pub fn allocate(recipe: &Recipe, sources: &[Source<'_>]) -> Result<Vec<Allocation>> {
    let axes_by_font = axes_by_font(recipe)?;
    for source in sources {
        let face = crate::font_data::Face::from_index(source.bytes, source.font.face)
            .map_err(|error| attributed_error(read_error(error), &source.font.id, None))?;
        let axes = axes_by_font
            .get(source.font.id.as_str())
            .copied()
            .filter(|map| !map.is_empty());
        crate::var_instance::resolve_axes(&face, axes)
            .map_err(|error| attributed_error(error, &source.font.id, None))?;
    }
    let emoji_font = recipe.emoji.as_ref().map(|emoji| emoji.font.as_str());
    let dedicated = recipe.emoji_face_is_dedicated();
    let mut characters = BTreeSet::new();
    let mut emoji_characters = BTreeSet::new();
    for source in sources {
        let is_emoji = Some(source.font.id.as_str()) == emoji_font;
        let mapped = if is_emoji {
            let face = check_emoji_face(source.bytes, source.font.face)
                .map_err(|issue| issue.for_source(source))?;
            face.composable.map_err(|issue| issue.for_source(source))?;
            face.mapped
        } else {
            open_mapped_face(source.bytes, source.font.face)
                .map_err(|issue| issue.for_source(source))?
                .1
        };
        if is_emoji {
            characters.extend(
                mapped
                    .keys()
                    .copied()
                    .filter(|&character| !dedicated || CharacterClass::in_emoji_class(character)),
            );
            emoji_characters = mapped.into_keys().collect();
        } else {
            characters.extend(mapped.into_keys());
        }
    }
    let uniform = [
        &recipe.kana,
        &recipe.fullwidth_punctuation,
        &recipe.fullwidth_symbols,
        &recipe.halfwidth_latin,
        &recipe.halfwidth_digits,
    ]
    .into_iter()
    .all(|adjustment| *adjustment == recipe.kanji);
    let special: BTreeSet<_> = recipe
        .special
        .iter()
        .filter_map(|adjustment| adjustment.characters.as_deref())
        .flat_map(str::chars)
        .collect();
    characters.extend(special.iter().copied());
    characters
        .into_iter()
        .map(|character| {
            let listed = CharacterClass::from_indesign_2027(character);
            let class = if special.contains(&character) {
                // The special entry selects the face; the class is only recorded.
                listed.or(Some(CharacterClass::Kanji))
            } else {
                listed
                    .or_else(|| {
                        (emoji_font.is_some()
                            && CharacterClass::in_emoji_class(character)
                            && emoji_characters.contains(&character))
                        .then_some(CharacterClass::Emoji)
                    })
                    .or_else(|| CharacterClass::from_indesign_2027_emoji(character))
                    .or_else(|| uniform.then_some(CharacterClass::Kanji))
            };
            class
                .map(|class| Allocation { character, class })
                .ok_or_else(|| {
                    Error::new(
                        "composition_class_unverified",
                        format!(
                            "The InDesign character class for U+{:04X} has not been verified.",
                            character as u32
                        ),
                    )
                })
        })
        .collect()
}

/// The characters that the best Unicode subtable maps to a glyph other than
/// `.notdef`; `None` when the best subtable is missing, a symbol or a
/// Macintosh Roman subtable.
fn best_unicode_characters(
    font: &FontRef<'_>,
) -> std::result::Result<Option<BTreeMap<char, GlyphId>>, FontError> {
    let cmap = font.cmap()?;
    let glyph_count = font.num_glyphs().unwrap_or(u32::from(u16::MAX));
    Ok(cmap
        .best_subtable()
        .filter(|(record, _)| !record.is_symbol() && !record.is_mac_roman())
        .map(|(_, table)| {
            table
                .pairs(u32::from(char::MAX), glyph_count)
                .filter(|&(_, id)| id != GlyphId::NOTDEF)
                .filter_map(|(point, id)| Some((char::from_u32(point)?, id)))
                .collect()
        }))
}

struct FaceIssue {
    reason: &'static str,
    error: Error,
}

impl FaceIssue {
    fn new(reason: &'static str, error: Error) -> Self {
        Self { reason, error }
    }

    fn unsupported(reason: &'static str, message: impl Into<String>) -> Self {
        Self::new(reason, unsupported(message))
    }

    fn for_source(mut self, source: &Source<'_>) -> Error {
        if self.error.code != "unsupported_composite_font" {
            return crate::library::edition_error(source.font, self.error);
        }
        if matches!(
            self.reason,
            "monochrome_bitmap"
                | "unsupported_table"
                | "missing_companion_table"
                | "incomplete_tables"
        ) {
            self.error.message =
                self.error
                    .message
                    .replacen("The face", &format!("Face {}", source.font.id), 1);
        }
        attributed_error(self.error, &source.font.id, None)
    }
}

fn open_mapped_face(
    bytes: &[u8],
    index: u32,
) -> std::result::Result<(FontRef<'_>, BTreeMap<char, GlyphId>), FaceIssue> {
    let unreadable = |error: FontError| {
        FaceIssue::new(
            "unreadable",
            Error::new("invalid_composition_font", error.to_string()),
        )
    };
    let font = FontRef::from_index(bytes, index).map_err(unreadable)?;
    let mapped = best_unicode_characters(&font)
        .map_err(unreadable)?
        .ok_or_else(|| {
            FaceIssue::new(
                "unsupported_cmap",
                Error::new(
                    "unsupported_composition_cmap",
                    "The selected face has no supported Unicode cmap.",
                ),
            )
        })?;
    Ok((font, mapped))
}

struct EmojiFace<'a> {
    font: FontRef<'a>,
    mapped: BTreeMap<char, GlyphId>,
    composable: std::result::Result<Option<ColorFace<'a>>, FaceIssue>,
}

fn check_emoji_face(bytes: &[u8], index: u32) -> std::result::Result<EmojiFace<'_>, FaceIssue> {
    let (font, mapped) = open_mapped_face(bytes, index)?;
    let composable = check_static_face(&font, true).and_then(|()| {
        read_color(&font).map_err(|error| FaceIssue::new("unsupported_color", error))
    });
    Ok(EmojiFace {
        font,
        mapped,
        composable,
    })
}

fn read_color<'a>(font: &FontRef<'a>) -> Result<Option<ColorFace<'a>>> {
    compose_color::has_color_tables(font)
        .then(|| ColorFace::read(font))
        .transpose()
}

pub(crate) fn inspect_emoji(bytes: &[u8], index: u32) -> Option<crate::probe::EmojiInspection> {
    use crate::probe::{EmojiComposability, EmojiInspection};
    let face = check_emoji_face(bytes, index).ok()?;
    let mapped: Vec<_> = face
        .mapped
        .into_iter()
        .filter(|&(character, _)| CharacterClass::in_emoji_class(character))
        .map(|(_, id)| id)
        .collect();
    let count = face.font.num_glyphs().unwrap_or(0);
    let valid = mapped.iter().copied().filter(|id| id.to_u32() < count);
    let outline = outline_count(&face.font, valid.clone());
    let count_color = |color: Option<ColorFace<'_>>| {
        color.map_or(0, |color| {
            valid
                .filter(|&id| color.has_glyph(id.to_u32() as u16))
                .count()
        })
    };
    let (color, reason, message) = match face.composable {
        Ok(color) => (Some(count_color(color)), None, None),
        Err(issue) => {
            let color = if issue.reason == "unsupported_color" {
                None
            } else {
                read_color(&face.font).ok().map(count_color)
            };
            (color, Some(issue.reason), Some(issue.error.message))
        }
    };
    Some(EmojiInspection {
        unicode_version: emoji_18::UNICODE_VERSION,
        class_size: emoji_18::CLASS_SIZE,
        mapped: mapped.len(),
        outline,
        color,
        composable: EmojiComposability {
            accepted: reason.is_none(),
            reason,
            message,
        },
        local_preview_backend: None,
    })
}

fn outline_count(font: &FontRef<'_>, glyphs: impl Iterator<Item = GlyphId>) -> Option<usize> {
    let glyf = font.has(b"glyf").then(|| font.glyf()).transpose().ok()?;
    let axes = font.fvar().ok().map(|fvar| fvar.axis_count() as u16);
    let cff = [
        (b"CFF ", sofel::cff::Version::Cff),
        (b"CFF2", sofel::cff::Version::Cff2),
    ]
    .into_iter()
    .filter(|(tag, _)| font.has(tag))
    .map(|(tag, version)| {
        let em = font.head().map_or(1000, |head| head.units_per_em());
        sofel_font::Cff::from_table(font.table_data(tag)?, version, em, axes).ok()
    })
    .collect::<Option<Vec<_>>>()?;
    let mut scratch = sofel_outline::Scratch::default();
    let mut count = 0;
    for id in glyphs {
        let mut outlined = match glyf.map(|glyf| glyf.get(id)) {
            Some(Some(LocaGlyph::Glyph(glyph))) => glyph.number_of_contours() != 0,
            Some(Some(LocaGlyph::Empty)) | None => false,
            Some(None) => return None,
        };
        for table in &cff {
            let glyph = sofel::GlyphId(id.to_u32());
            let glyph = if table.is_cid_keyed() {
                sofel::GlyphId(table.cid(glyph).ok()?)
            } else {
                glyph
            };
            sofel_outline::load_bare_cff(
                table,
                glyph,
                sofel_outline::Scale::Unscaled,
                &mut scratch,
            )
            .ok()?;
            outlined |= !scratch.contour_ends().is_empty();
        }
        count += usize::from(outlined);
    }
    Some(count)
}

/// The glyph that the cmap gives `codepoint`, `.notdef` included.
fn nominal_glyph(font: &FontRef<'_>, codepoint: u32) -> Result<Option<GlyphId>> {
    Ok(font.cmap().map_err(read_error)?.map_codepoint(codepoint))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComposeResult {
    pub kind: CompositeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_config: Option<PathBuf>,
    pub composition: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<LicenseKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_license: Option<VirtualLicenseSummary>,
}

pub type Export = ComposeResult;

const REQUIRED: [[u8; 4]; 8] = [
    *b"OS/2", *b"cmap", *b"head", *b"hhea", *b"hmtx", *b"maxp", *b"name", *b"post",
];

/// Exports `font.ttf` or `font.otf` with provenance and verified source notices.
/// Exports static outlines with metrics in the kanji face's em. Integer font
/// units are rounded to the nearest value, with ties away from zero.
/// Each listed character must have an outline or empty glyph in its recipe-selected face.
pub fn export(
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    destination: &Path,
) -> Result<ComposeResult> {
    export_with_mode(
        recipe,
        sources,
        allocations,
        destination,
        ComposeMode::Materialized,
    )
}

/// Exports a virtual composite configuration without generating a physical font file.
pub fn export_virtual(
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    destination: &Path,
) -> Result<ComposeResult> {
    export_with_mode(
        recipe,
        sources,
        allocations,
        destination,
        ComposeMode::Virtual,
    )
}

/// Exports either a materialized or virtual composite font according to `mode`.
pub fn export_with_mode(
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    destination: &Path,
    mode: ComposeMode,
) -> Result<ComposeResult> {
    let report = preflight_with_mode(recipe, sources, mode)?;
    export_with_report(recipe, sources, allocations, destination, report, mode)
}

pub(crate) fn export_managed_with_mode(
    checked: ManagedPreflight<'_>,
    allocations: &[Allocation],
    destination: &Path,
    mode: ComposeMode,
) -> Result<ComposeResult> {
    let (recipe, sources, report) = checked.into_parts();
    export_with_report(recipe, sources, allocations, destination, report, mode)
}

fn axes_by_font(recipe: &Recipe) -> Result<BTreeMap<&str, &BTreeMap<String, f64>>> {
    let adjustments = [
        &recipe.kanji,
        &recipe.kana,
        &recipe.fullwidth_punctuation,
        &recipe.fullwidth_symbols,
        &recipe.halfwidth_latin,
        &recipe.halfwidth_digits,
    ]
    .into_iter()
    .chain(recipe.emoji.iter())
    .chain(&recipe.special);
    let mut map: BTreeMap<&str, &BTreeMap<String, f64>> = BTreeMap::new();
    for adjustment in adjustments {
        match map.get(adjustment.font.as_str()) {
            Some(&existing) if existing != &adjustment.axes => {
                if existing.is_empty() {
                    map.insert(adjustment.font.as_str(), &adjustment.axes);
                } else if !adjustment.axes.is_empty() {
                    return Err(Error::new(
                        "invalid_recipe",
                        format!(
                            "Font {:?} is assigned conflicting variation axes.",
                            adjustment.font
                        ),
                    ));
                }
            }
            Some(_) => {}
            None => {
                map.insert(adjustment.font.as_str(), &adjustment.axes);
            }
        }
    }
    Ok(map)
}

fn export_with_report(
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    destination: &Path,
    report: PreflightReport,
    mode: ComposeMode,
) -> Result<ComposeResult> {
    if !report.allowed {
        let issue = &report.issues[0];
        return Err(Error {
            font_id: issue.font_id.clone(),
            ..Error::new(issue.code, &issue.message)
        });
    }
    let ordered = order_allocations(allocations)?;
    if mode == ComposeMode::Virtual {
        let virtual_license = publish_virtual(destination, recipe, sources, &ordered, report)?;
        return Ok(ComposeResult {
            kind: CompositeKind::Virtual,
            font: None,
            virtual_config: Some(destination.join("virtual-composite.toml")),
            composition: destination.join("composition.json"),
            license: None,
            virtual_license: Some(virtual_license),
        });
    }
    let license = report.output_license.ok_or_else(|| {
        let issue = &report.issues[0];
        Error {
            font_id: issue.font_id.clone(),
            ..Error::new(issue.code, &issue.message)
        }
    })?;
    let axes_map = axes_by_font(recipe)?;
    let mut instantiated_bytes: Vec<Option<Vec<u8>>> = Vec::with_capacity(sources.len());
    let mut default_axes: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    for source in sources {
        let axes = axes_map
            .get(source.font.id.as_str())
            .copied()
            .filter(|map| !map.is_empty());
        let inst = crate::var_instance::instantiate(source.bytes, source.font.face, axes)
            .map_err(|error| attributed_error(error, &source.font.id, None))?;
        if let Some(ref inst) = inst
            && !inst.default_axes.is_empty()
        {
            default_axes.insert(source.font.id.clone(), inst.default_axes.clone());
        }
        instantiated_bytes.push(inst.map(|inst| inst.bytes));
    }
    let effective_sources: Vec<Source<'_>> = sources
        .iter()
        .zip(&instantiated_bytes)
        .map(|(source, bytes)| Source {
            bytes: bytes.as_deref().unwrap_or(source.bytes),
            ..*source
        })
        .collect();
    let identity = match effective_sources.as_slice() {
        [source] => crate::compose_identity::try_build(recipe, source, &ordered)?,
        _ => None,
    };
    let (filename, font, color) = match identity {
        Some((filename, font)) => (filename, font, None),
        None => build_composite(recipe, &effective_sources, &ordered)?,
    };
    validate_output(&font, &ordered, &report)?;
    publish(
        destination,
        filename,
        &font,
        recipe,
        sources,
        &ordered,
        report,
        color,
        &default_axes,
    )?;
    Ok(ComposeResult {
        kind: CompositeKind::Materialized,
        font: Some(destination.join(filename)),
        virtual_config: None,
        composition: destination.join("composition.json"),
        license: Some(license),
        virtual_license: None,
    })
}

/// One output glyph copied from a face with the adjustment of its class.
struct Job<'a> {
    font: &'a str,
    glyph: GlyphId,
    adjustment: &'a Adjustment,
    character: Option<char>,
    /// The synthesized glyph class of a glyph that a substitution reaches
    /// (ADR 0035).
    class: Option<u16>,
}

/// A record of the output format 14 for `<character, U+FE0F>`: `None` is
/// the default record, `Some` the emoji glyph of a non-default record.
type VariationRecord = (char, Option<u16>);

fn build_composite(
    recipe: &Recipe,
    sources: &[Source<'_>],
    ordered: &[Allocation],
) -> Result<(&'static str, Vec<u8>, Option<ColorRecord>)> {
    let emoji_font = recipe.emoji.as_ref().map(|emoji| emoji.font.as_str());
    let faces: BTreeMap<_, _> = recipe
        .font_ids()
        .into_iter()
        .map(|id| {
            let source = sources.iter().find(|source| source.font.id == id).unwrap();
            open_face(source, Some(id) == emoji_font)
                .map(|face| (id, face))
                .map_err(|error| attributed_error(error, id, None))
        })
        .collect::<Result<_>>()?;
    let primary = &faces[recipe.kanji.font.as_str()];
    let units = head_units(primary)?;
    // ADR 0032: at most one face of a recipe has color glyph tables.
    let color_ids: Vec<&str> = faces
        .iter()
        .filter(|(_, font)| compose_color::has_color_tables(font))
        .map(|(&id, _)| id)
        .collect();
    if color_ids.len() > 1 {
        return Err(unsupported(format!(
            "Faces {} have color glyph tables; a recipe can use only one color face.",
            color_ids.join(", ")
        )));
    }
    let color_face = color_ids
        .first()
        .map(|&id| {
            ColorFace::read(&faces[id])
                .map(|color| (id, color))
                .map_err(|error| attributed_error(error, id, None))
        })
        .transpose()?;
    let cff = faces
        .values()
        .any(|font| font.table_data(b"CFF ").is_some());
    // ADR 0035, ADR 0036: the GSUB features of the faces other than the
    // emoji face. A face without GSUB has no lookups.
    let carried_faces: BTreeMap<&str, FaceGsub> = faces
        .iter()
        .filter(|(id, _)| Some(**id) != emoji_font)
        .map(|(&id, font)| {
            FaceGsub::read(font)
                .map(|gsub| (id, gsub))
                .map_err(|error| attributed_error(in_face(error, id), id, None))
        })
        .collect::<Result<_>>()?;
    // The vertical substitutions of the emoji face (ADR 0031).
    let vertical_layout: BTreeMap<_, _> = faces
        .iter()
        .filter(|(id, _)| Some(**id) == emoji_font)
        .map(|(&id, font)| {
            read_vertical_substitutions(font)
                .map(|layout| (id, layout))
                .map_err(|error| attributed_error(error, id, None))
        })
        .collect::<Result<_>>()?;
    let emoji = recipe
        .emoji
        .as_ref()
        .map(|adjustment| {
            let face = &faces[adjustment.font.as_str()];
            EmojiLayout::read(face)
                .map(|layout| (adjustment, face, layout))
                .map_err(|error| attributed_error(error, &adjustment.font, None))
        })
        .transpose()?;
    let emoji_glyph = |character: char| -> Result<Option<u16>> {
        let Some((_, face, _)) = &emoji else {
            return Ok(None);
        };
        Ok(nominal_glyph(face, character as u32)?
            .filter(|id| *id != GlyphId::NOTDEF)
            .map(compose_emoji::glyph_u16))
    };

    // Horizontal glyphs: one per character, and one per emoji glyph.
    let mut jobs = Vec::new();
    let mut emoji_jobs = BTreeMap::<u16, u16>::new();
    let mut mapping = Vec::with_capacity(ordered.len());
    let mut emoji_characters = BTreeSet::new();
    let mut copied = BTreeMap::<(RegionKey<'_>, u32), u16>::new();
    for allocation in ordered {
        let character = allocation.character;
        let adjustment = recipe.for_character(character, allocation.class)?;
        // A special entry still wins over an emoji class given by the caller.
        if recipe
            .emoji
            .as_ref()
            .is_some_and(|emoji| std::ptr::eq(emoji, adjustment))
            && allocation.class == CharacterClass::Emoji
        {
            let source = emoji_glyph(character)?
                .ok_or_else(|| missing_character(&adjustment.font, character))?;
            let next = (jobs.len() + 1) as u16;
            let id = *emoji_jobs.entry(source).or_insert_with(|| {
                jobs.push(Job {
                    font: &adjustment.font,
                    glyph: GlyphId::new(u32::from(source)),
                    adjustment,
                    character: Some(character),
                    class: None,
                });
                next
            });
            mapping.push((character, id));
            emoji_characters.insert(character);
            continue;
        }
        let glyph = nominal_glyph(&faces[adjustment.font.as_str()], character as u32)?
            .filter(|id| *id != GlyphId::NOTDEF)
            .ok_or_else(|| missing_character(&adjustment.font, character))?;
        // ADR 0035: one copy of each glyph of a region.
        let key = (region_key(&adjustment.font, adjustment), glyph.to_u32());
        if let Some(&id) = copied.get(&key) {
            mapping.push((character, id));
            continue;
        }
        copied.insert(key, (jobs.len() + 1) as u16);
        jobs.push(Job {
            font: &adjustment.font,
            glyph,
            adjustment,
            character: Some(character),
            class: None,
        });
        mapping.push((character, jobs.len() as u16));
    }

    // Variation sequences, and the emoji glyphs that rules can reach.
    let mut variations = Vec::<(char, Option<u16>)>::new();
    for allocation in ordered {
        let character = allocation.character;
        if !emoji_18::has_emoji_property(character) {
            continue;
        }
        if let Some(source) = emoji_glyph(character)? {
            variations.push((
                character,
                (!emoji_characters.contains(&character)).then_some(source),
            ));
        }
    }
    let mut emoji_glyphs = BTreeMap::<u16, u16>::new();
    let mut lookups = Vec::new();
    let mut emoji_kept = (Vec::new(), Vec::new());
    if let Some((adjustment, _, layout)) = &emoji {
        let initial = emoji_jobs
            .keys()
            .copied()
            .chain(variations.iter().filter_map(|(_, source)| *source))
            .collect();
        let reachable = layout.closure(initial);
        for &source in &reachable {
            let id = match emoji_jobs.get(&source) {
                Some(&id) => id,
                None => {
                    jobs.push(Job {
                        font: &adjustment.font,
                        glyph: GlyphId::new(u32::from(source)),
                        adjustment,
                        character: None,
                        class: None,
                    });
                    jobs.len().min(usize::from(u16::MAX)) as u16
                }
            };
            emoji_glyphs.insert(source, id);
        }
        if jobs.len() + 1 > usize::from(u16::MAX) {
            return Err(glyph_limit(jobs.len() + 1));
        }
        let made = sequence_lookups(
            ordered,
            &mapping,
            &emoji_characters,
            &variations,
            &emoji_glyphs,
        );
        // ADR 0035: the emoji region's lookups count from its block.
        emoji_kept = layout.output(&emoji_glyphs, 0);
        lookups.extend(made);
    }
    if jobs.len() + 1 > usize::from(u16::MAX) {
        return Err(glyph_limit(jobs.len() + 1));
    }
    let records: Vec<VariationRecord> = variations
        .iter()
        .map(|&(character, source)| (character, source.map(|source| emoji_glyphs[&source])))
        .collect();

    let mut glyphs = vec![copy_glyph(
        primary,
        GlyphId::NOTDEF,
        units,
        None,
        false,
        cff,
    )?];
    let classes_needed = faces
        .values()
        .any(|font| font.table_data(b"GDEF").is_some());
    closure_jobs(&mut jobs, &faces, &carried_faces, classes_needed)?;
    if let Some((_, face, layout)) = &emoji
        && classes_needed
    {
        let id = emoji_font.unwrap();
        if !compose_layout::has_glyph_classes(face)
            .map_err(|error| attributed_error(in_face(error, id), id, None))?
        {
            emoji_classes(&mut jobs, id, &variations, layout)?;
        }
    }
    let alternates = carried_copies(
        &jobs,
        &faces,
        &vertical_layout,
        emoji_font,
        units,
        cff,
        &mut glyphs,
    )?;

    if glyphs.len() + alternates.len() > usize::from(u16::MAX) {
        return Err(glyph_limit(glyphs.len() + alternates.len()));
    }
    // The face, source glyph, adjustment and orientation of each output glyph.
    let mut origins: Vec<(&str, GlyphId, &Adjustment, bool)> = jobs
        .iter()
        .map(|job| (job.font, job.glyph, job.adjustment, false))
        .collect();
    // ADR 0034: how each output glyph was reached, for synthesized classes.
    let mut reached: Vec<Origin> = jobs
        .iter()
        .map(|job| match (job.character, job.class) {
            (Some(character), _) => Origin::Character(character),
            (None, Some(class)) => Origin::Class(class),
            (None, None) => Origin::Added,
        })
        .collect();
    // ADR 0035: the vertical substitutions of the emoji face's regions.
    let mut verticals = BTreeMap::<RegionKey<'_>, BTreeMap<[u8; 4], BTreeMap<u16, u16>>>::new();
    for (normal, features, vertical, (font, glyph, adjustment)) in alternates {
        for feature in features {
            verticals
                .entry(region_key(font, adjustment))
                .or_default()
                .entry(feature)
                .or_default()
                .insert(normal, glyphs.len() as u16);
        }
        glyphs.push(vertical);
        origins.push((font, glyph, adjustment, true));
        reached.push(Origin::Parent(normal));
    }
    let color = match &color_face {
        None => None,
        Some((id, color)) => {
            let face = &faces[id];
            let reached: Vec<_> = origins
                .iter()
                .zip(1u16..)
                .filter(|((font, ..), _)| font == id)
                .map(
                    |(&(_, glyph, adjustment, vertical), output)| compose_color::Reached {
                        output,
                        source: compose_emoji::glyph_u16(glyph),
                        placement: Placement::Like(adjustment, vertical),
                    },
                )
                .collect();
            let source_units = head_units(face)?;
            fn target<'p>(
                placement: Placement<'p>,
                units: u16,
                source_units: u16,
            ) -> (u16, Option<&'p Adjustment>, bool) {
                match placement {
                    Placement::Like(adjustment, vertical) => (units, Some(adjustment), vertical),
                    Placement::Source => (source_units, None, false),
                    Placement::Em => (units, None, false),
                }
            }
            let color_error = |error| attributed_error(error, id, None);
            let plan = color
                .plan(&reached, glyphs.len(), units, &|placement| {
                    let (units, adjustment, vertical) = target(placement, units, source_units);
                    Ok(placed(face, units, adjustment, vertical)?.transform)
                })
                .map_err(color_error)?;
            if glyphs.len() + plan.added.len() > usize::from(u16::MAX) {
                return Err(glyph_limit(glyphs.len() + plan.added.len()));
            }
            for &(glyph, placement) in &plan.added {
                let (units, adjustment, vertical) = target(placement, units, source_units);
                glyphs.push(
                    copy_glyph(
                        face,
                        GlyphId::new(u32::from(glyph)),
                        units,
                        adjustment,
                        vertical,
                        cff,
                    )
                    .map_err(color_error)?,
                );
            }
            let tables = color.write(&plan, glyphs.len()).map_err(color_error)?;
            Some((id.to_string(), tables))
        }
    };
    let carried_gsub = {
        let mut built = BTreeMap::<RegionKey<'_>, BuiltLookups>::new();
        if let Some((adjustment, _, _)) = &emoji {
            let (kept, feature) = std::mem::take(&mut emoji_kept);
            built.insert(
                region_key(&adjustment.font, adjustment),
                kept.into_iter()
                    .zip(0u16..)
                    .map(|(lookup, index)| {
                        let tags = if feature.contains(&index) {
                            vec![*b"ccmp"]
                        } else {
                            Vec::new()
                        };
                        (lookup, tags)
                    })
                    .collect(),
            );
        }
        for (key, mut features) in verticals {
            let block = built.entry(key).or_default();
            let vert = features.remove(b"vert").unwrap_or_default();
            let vrt2 = features.remove(b"vrt2").unwrap_or_default();
            if vert == vrt2 {
                block.push((Lookup::Single(vert), vec![*b"vert", *b"vrt2"]));
            } else {
                for (tag, rules) in [(*b"vert", vert), (*b"vrt2", vrt2)] {
                    if !rules.is_empty() {
                        block.push((Lookup::Single(rules), vec![tag]));
                    }
                }
            }
        }
        Carried {
            sequences: lookups,
            built,
            emoji_font,
        }
    };
    let layout_tables = layout_tables(
        recipe,
        &faces,
        primary,
        units,
        cff,
        &origins,
        &reached,
        &glyphs,
        &carried_gsub,
    )?;
    let filename = if cff { "font.otf" } else { "font.ttf" };
    let (record, mut extra_tables) = match color {
        Some((font, tables)) if !tables.is_empty() => (
            Some(ColorRecord {
                font,
                tables: tables
                    .iter()
                    .map(|(tag, _)| String::from_utf8_lossy(tag).into_owned())
                    .collect(),
            }),
            tables,
        ),
        _ => (None, Vec::new()),
    };
    extra_tables.extend(layout_tables);
    let font = build_font(
        recipe,
        primary,
        &mapping,
        &records,
        glyphs,
        cff,
        extra_tables,
    )?;
    Ok((filename, font, record))
}

/// The region of an output glyph: its face and the values of its adjustment.
type RegionKey<'a> = (&'a str, [u64; 4], bool);

fn region_key<'a>(font: &'a str, adjustment: &Adjustment) -> RegionKey<'a> {
    (
        font,
        [
            adjustment.size.to_bits(),
            adjustment.baseline.to_bits(),
            adjustment.vertical_scale.to_bits(),
            adjustment.horizontal_scale.to_bits(),
        ],
        adjustment.scale_from_center,
    )
}

/// The output `GSUB` that carries the features of the faces (ADR 0035):
/// the lookups of ADR 0031 that come first, and the lookups of the emoji
/// face's regions.
struct Carried<'a> {
    sequences: Vec<Lookup>,
    built: BTreeMap<RegionKey<'a>, BuiltLookups>,
    emoji_font: Option<&'a str>,
}

/// `BASE`, `GDEF`, `GPOS` and `GSUB` of the output (ADR 0034, ADR 0035).
#[allow(clippy::too_many_arguments)]
fn layout_tables(
    recipe: &Recipe,
    faces: &BTreeMap<&str, FontRef<'_>>,
    primary: &FontRef<'_>,
    units: u16,
    cff: bool,
    origins: &[(&str, GlyphId, &Adjustment, bool)],
    reached: &[Origin],
    glyphs: &[CopiedGlyph],
    carried: &Carried<'_>,
) -> Result<Vec<([u8; 4], Vec<u8>)>> {
    let mut keys = Vec::new();
    let mut blocks = Vec::new();
    let mut regions = Vec::new();
    let mut layout_glyphs = Vec::new();
    for (index, (&(font, glyph, adjustment, vertical), origin)) in
        origins.iter().zip(reached).enumerate()
    {
        let face = &faces[font];
        let key = region_key(font, adjustment);
        let region = match keys.iter().position(|known| *known == key) {
            Some(region) => region,
            None => {
                let transform = placed(face, units, Some(adjustment), false)?.transform;
                blocks.push(if Some(font) == carried.emoji_font {
                    Block::Built(carried.built.get(&key).cloned().unwrap_or_default())
                } else {
                    Block::Face {
                        vertical: needs_vertical_variant(adjustment),
                    }
                });
                keys.push(key);
                regions.push(Region {
                    font_id: font,
                    font: face,
                    x_scale: transform.x_scale,
                    y_scale: transform.y_scale,
                });
                regions.len() - 1
            }
        };
        layout_glyphs.push(LayoutGlyph {
            output: (index + 1) as u16,
            region,
            source: compose_emoji::glyph_u16(glyph),
            transform: placed(face, units, Some(adjustment), vertical)?.transform,
            origin: *origin,
            vertical,
        });
    }
    let source = |glyph: &LayoutGlyph| {
        let (font, id, _, _) = origins[usize::from(glyph.output) - 1];
        (&faces[font], id)
    };
    let advance_box = |glyph: &LayoutGlyph| -> Result<AdvanceBox> {
        let (font, id) = source(glyph);
        let output = &glyphs[usize::from(glyph.output)];
        let advance = font
            .hmtx()
            .map_err(read_error)?
            .advance(id)
            .ok_or_else(|| missing_glyph(id))?;
        let ascender = font.hhea().map_err(read_error)?.ascender();
        let (vertical_advance, vertical_origin) = source_vertical_metrics(
            font,
            id,
            head_units(font)?,
            ascender,
            source_y_max(font, id, cff)?,
        )?;
        Ok(AdvanceBox {
            advance: f64::from(advance),
            vertical_advance: f64::from(vertical_advance),
            vertical_origin,
            output_advance: f64::from(output.advance),
            output_vertical_advance: f64::from(output.vertical.advance),
            output_vertical_origin: f64::from(output.vertical.origin),
        })
    };
    let point_x = |glyph: &LayoutGlyph, point: u16| -> Result<f64> {
        let (font, id) = source(glyph);
        if cff || font.table_data(b"glyf").is_none() {
            return Err(unsupported(
                "GDEF has a caret at a contour point, which needs TrueType outlines.",
            ));
        }
        expanded_outline(font, id, 0, &mut u32::from(u16::MAX))?
            .points
            .get(usize::from(point))
            .map(|(x, _, _)| *x)
            .ok_or_else(|| unsupported("GDEF has a caret at a missing contour point."))
    };
    let kanji = Kanji {
        font_id: &recipe.kanji.font,
        font: primary,
        horizontal: placed(primary, units, Some(&recipe.kanji), false)?.transform,
        vertical: placed(primary, units, Some(&recipe.kanji), true)?.transform,
    };
    let plan = GsubPlan {
        sequences: &carried.sequences,
        blocks,
    };
    compose_layout::tables(
        &regions,
        &layout_glyphs,
        &kanji,
        &Measure {
            advance_box: &advance_box,
            point_x: &point_x,
        },
        &plan,
    )
}

/// The highest y of a source glyph, as `copy_glyph` measures it for the
/// vertical origin.
fn source_y_max(font: &FontRef<'_>, id: GlyphId, cff: bool) -> Result<f64> {
    let outlines = font.table_data(b"glyf").is_some() || font.table_data(b"CFF ").is_some();
    if !cff && outlines {
        return Ok(expanded_outline(font, id, 0, &mut u32::from(u16::MAX))?
            .points
            .iter()
            .map(|(_, y, _)| *y)
            .reduce(f64::max)
            .unwrap_or(0.0));
    }
    if outlines && font.table_data(b"vmtx").is_some() && font.table_data(b"VORG").is_none() {
        return Ok(compose_cff::outline(font, id, Transform::IDENTITY)?
            .bounds
            .map_or(0.0, |bounds| f64::from(bounds[3])));
    }
    Ok(0.0)
}

/// The color face and the color glyph tables of the output (ADR 0032).
#[derive(Clone, Debug, Serialize)]
struct ColorRecord {
    font: String,
    tables: Vec<String>,
}

/// The lookups that give a six-class or special character the glyph of the
/// emoji face inside an emoji sequence without U+FE0F (ADR 0031): a chained
/// lookup for `ccmp` and the single substitution it calls.
fn sequence_lookups(
    ordered: &[Allocation],
    mapping: &[(char, u16)],
    emoji_characters: &BTreeSet<char>,
    variations: &[(char, Option<u16>)],
    emoji_glyphs: &BTreeMap<u16, u16>,
) -> Vec<Lookup> {
    let output = |character: char| -> Option<u16> {
        ordered
            .binary_search_by_key(&character, |allocation| allocation.character)
            .ok()
            .filter(|_| emoji_characters.contains(&character))
            .map(|index| mapping[index].1)
    };
    let text = |character: char| -> u16 {
        let index = ordered
            .binary_search_by_key(&character, |allocation| allocation.character)
            .unwrap();
        mapping[index].1
    };
    let targets: Vec<(char, u16, u16)> = variations
        .iter()
        .filter_map(|&(character, source)| {
            source.map(|source| (character, text(character), emoji_glyphs[&source]))
        })
        .collect();
    if targets.is_empty() {
        return Vec::new();
    }
    let elements: BTreeSet<u16> = variations
        .iter()
        .filter(|(_, source)| source.is_none())
        .filter_map(|&(character, _)| output(character))
        .chain(targets.iter().flat_map(|&(_, text, emoji)| [text, emoji]))
        .collect();
    let inputs = |condition: &dyn Fn(char) -> bool| -> BTreeSet<u16> {
        targets
            .iter()
            .filter(|(character, _, _)| condition(*character))
            .map(|(_, text, _)| *text)
            .collect()
    };
    let all = inputs(&|_| true);
    let call = vec![(0, 1)];
    let mut rules = Vec::new();
    if let Some(zwj) = output('\u{200D}') {
        rules.push(ContextRule {
            input: vec![all.clone()],
            lookahead: vec![BTreeSet::from([zwj]), elements.clone()],
            records: call.clone(),
            ..ContextRule::default()
        });
        rules.push(ContextRule {
            backtrack: vec![BTreeSet::from([zwj]), elements.clone()],
            input: vec![all],
            records: call.clone(),
            ..ContextRule::default()
        });
    }
    if let Some(keycap) = output('\u{20E3}') {
        let bases = inputs(&|character| matches!(character, '#' | '*' | '0'..='9'));
        if !bases.is_empty() {
            rules.push(ContextRule {
                input: vec![bases],
                lookahead: vec![BTreeSet::from([keycap])],
                records: call.clone(),
                ..ContextRule::default()
            });
        }
    }
    let modifiers: BTreeSet<u16> = ('\u{1F3FB}'..='\u{1F3FF}').filter_map(output).collect();
    let bases = inputs(&emoji_18::is_modifier_base);
    if !modifiers.is_empty() && !bases.is_empty() {
        rules.push(ContextRule {
            input: vec![bases],
            lookahead: vec![modifiers],
            records: call,
            ..ContextRule::default()
        });
    }
    if rules.is_empty() {
        return Vec::new();
    }
    vec![
        Lookup::Context(rules),
        Lookup::Single(
            targets
                .iter()
                .map(|&(_, text, emoji)| (text, emoji))
                .collect(),
        ),
    ]
}

fn missing_character(font: &str, character: char) -> Error {
    let mut error = Error::new(
        "composite_glyph_missing",
        format!("Face {font} has no glyph for U+{:04X}.", character as u32),
    );
    error.font_id = Some(font.to_owned());
    error
}

fn glyph_limit(count: usize) -> Error {
    unsupported(format!(
        "The output needs {count} glyphs, more than the OpenType limit of 65535."
    ))
}

fn in_face(mut error: Error, font_id: &str) -> Error {
    error.message = format!("Face {font_id}: {}", error.message);
    error
}

/// Whether the adjustment needs vertical copies: it moves the baseline, or
/// scales from the center.
fn needs_vertical_variant(adjustment: &Adjustment) -> bool {
    adjustment.baseline != 0.0
        || (adjustment.scale_from_center
            && (adjustment.size != 100.0
                || adjustment.horizontal_scale != 100.0
                || adjustment.vertical_scale != 100.0))
}

/// Adds a job for each glyph of each region's glyph set that no character
/// reaches (ADR 0035, the glyph set of a region), with its synthesized
/// class when the output has `GDEF` and the face has no GlyphClassDef.
fn closure_jobs<'a>(
    jobs: &mut Vec<Job<'a>>,
    faces: &BTreeMap<&str, FontRef<'_>>,
    carried: &BTreeMap<&str, FaceGsub>,
    classes_needed: bool,
) -> Result<()> {
    type Initial<'a> = (
        RegionKey<'a>,
        &'a str,
        &'a Adjustment,
        BTreeMap<u16, Option<char>>,
    );
    let mut regions: Vec<Initial<'a>> = Vec::new();
    for job in jobs.iter() {
        if !carried.contains_key(job.font) {
            continue;
        }
        let key = region_key(job.font, job.adjustment);
        let position = match regions.iter().position(|region| region.0 == key) {
            Some(position) => position,
            None => {
                regions.push((key, job.font, job.adjustment, BTreeMap::new()));
                regions.len() - 1
            }
        };
        regions[position]
            .3
            .entry(compose_emoji::glyph_u16(job.glyph))
            .or_insert(job.character);
    }
    for (_, font, adjustment, initial) in regions {
        let face_error = |error| attributed_error(in_face(error, font), font, None);
        let gsub = &carried[font];
        let start: BTreeSet<u16> = initial.keys().copied().collect();
        let set = gsub.closure(&start);
        let classes = if classes_needed
            && !compose_layout::has_glyph_classes(&faces[font]).map_err(face_error)?
        {
            Some(
                gsub.classes(
                    initial
                        .iter()
                        .map(|(glyph, character)| {
                            (*glyph, character.map_or(1, compose_layout::character_class))
                        })
                        .collect(),
                )
                .map_err(face_error)?,
            )
        } else {
            None
        };
        for glyph in set.difference(&start) {
            jobs.push(Job {
                font,
                glyph: GlyphId::new(u32::from(*glyph)),
                adjustment,
                character: None,
                class: classes
                    .as_ref()
                    .map(|classes| classes.get(glyph).copied().unwrap_or(0)),
            });
        }
    }
    Ok(())
}

/// Gives the glyphs that the emoji face's `ccmp` reaches the classes that
/// the shaper gives them (ADR 0035, GDEF).
fn emoji_classes(
    jobs: &mut [Job<'_>],
    font: &str,
    variations: &[(char, Option<u16>)],
    layout: &EmojiLayout,
) -> Result<()> {
    let mut initial = BTreeMap::new();
    for job in jobs.iter().filter(|job| job.font == font) {
        if let Some(character) = job.character {
            initial
                .entry(compose_emoji::glyph_u16(job.glyph))
                .or_insert(compose_layout::character_class(character));
        }
    }
    for (character, source) in variations {
        if let Some(source) = source {
            initial
                .entry(*source)
                .or_insert(compose_layout::character_class(*character));
        }
    }
    let rules = layout.rules();
    let rules: Vec<(u16, &[u16], &[u16])> = rules
        .iter()
        .map(|(kind, inputs, outputs)| (*kind, &inputs[..], &outputs[..]))
        .collect();
    let classes = compose_layout::synthesize(initial, &rules)
        .map_err(|error| attributed_error(in_face(error, font), font, None))?;
    for job in jobs
        .iter_mut()
        .filter(|job| job.font == font && job.character.is_none())
    {
        job.class = Some(
            classes
                .get(&compose_emoji::glyph_u16(job.glyph))
                .copied()
                .unwrap_or(1),
        );
    }
    Ok(())
}

/// A vertical copy: its horizontal glyph, the features that substitute it,
/// and its face, source glyph and adjustment.
type Alternate<'a> = (
    u16,
    Vec<[u8; 4]>,
    CopiedGlyph,
    (&'a str, GlyphId, &'a Adjustment),
);

/// Copies the glyphs of the jobs and the vertical copies (ADR 0035, the
/// glyph set of a region). A region with vertical copies gets one of every
/// glyph; the emoji face's regions keep the vertical substitutions of
/// ADR 0031, in `vert` and `vrt2`.
#[allow(clippy::too_many_arguments)]
fn carried_copies<'a>(
    jobs: &[Job<'a>],
    faces: &BTreeMap<&str, FontRef<'_>>,
    vertical_layout: &BTreeMap<&str, VerticalSubstitutions>,
    emoji_font: Option<&str>,
    units: u16,
    cff: bool,
    glyphs: &mut Vec<CopiedGlyph>,
) -> Result<Vec<Alternate<'a>>> {
    let mut planned = Vec::new();
    for (index, job) in jobs.iter().enumerate() {
        let needs = needs_vertical_variant(job.adjustment);
        if Some(job.font) == emoji_font {
            let glyph_error = |error| attributed_error(error, job.font, job.character);
            let verticals = &vertical_layout[job.font];
            let upright = verticals.apply(*b"vert", job.glyph).map_err(glyph_error)?;
            let rotated = if verticals.0.contains_key(b"vrt2") {
                verticals.apply(*b"vrt2", job.glyph).map_err(glyph_error)?
            } else {
                upright
            };
            let mut selected = BTreeMap::<GlyphId, Vec<[u8; 4]>>::new();
            if upright != job.glyph || needs {
                selected.entry(upright).or_default().push(*b"vert");
            }
            if rotated != job.glyph || needs {
                selected.entry(rotated).or_default().push(*b"vrt2");
            }
            planned.extend(
                selected.into_iter().map(|(glyph, features)| {
                    (index + 1, features, job.font, glyph, job.adjustment)
                }),
            );
        } else if needs {
            planned.push((index + 1, Vec::new(), job.font, job.glyph, job.adjustment));
        }
    }
    let count = glyphs.len() + jobs.len() + planned.len();
    if count > usize::from(u16::MAX) {
        return Err(glyph_limit(count));
    }
    for job in jobs {
        glyphs.push(
            copy_glyph(
                &faces[job.font],
                job.glyph,
                units,
                Some(job.adjustment),
                false,
                cff,
            )
            .map_err(|error| attributed_error(error, job.font, job.character))?,
        );
    }
    planned
        .into_iter()
        .map(|(horizontal, features, font, glyph, adjustment)| {
            let copied = copy_glyph(&faces[font], glyph, units, Some(adjustment), true, cff)
                .map_err(|error| attributed_error(error, font, None))?;
            Ok((
                horizontal as u16,
                features,
                copied,
                (font, glyph, adjustment),
            ))
        })
        .collect()
}

fn attributed_error(mut error: Error, font_id: &str, character: Option<char>) -> Error {
    error.font_id = Some(font_id.to_owned());
    if let Some(character) = character {
        error.message = format!("U+{:04X}: {}", character as u32, error.message);
    }
    error
}

fn validate_output(
    bytes: &[u8],
    allocations: &[Allocation],
    report: &PreflightReport,
) -> Result<()> {
    let font = FontRef::new(bytes).map_err(read_error)?;
    let count = font.num_glyphs().map_err(read_error)?;
    let cmap = font.cmap().map_err(read_error)?;
    for allocation in allocations {
        if !cmap
            .map_codepoint(allocation.character as u32)
            .is_some_and(|glyph| glyph != GlyphId::NOTDEF && glyph.to_u32() < count)
        {
            return Err(unsupported(format!(
                "The output cmap cannot display U+{:04X}.",
                allocation.character as u32
            )));
        }
    }
    if checksum(bytes) != 0xB1B0_AFBA {
        return Err(unsupported("The output has an invalid sfnt checksum."));
    }
    // ADR 0032: every glyph that a color glyph table refers to exists.
    if compose_color::has_color_tables(&font)
        && let Some(glyph) = ColorFace::read(&font)?
            .references()?
            .into_iter()
            .find(|&glyph| glyph >= count)
    {
        return Err(unsupported(format!(
            "A color glyph table of the output refers to the missing glyph {glyph}."
        )));
    }

    let names = font.name().map_err(read_error)?;
    for record in names.records() {
        if !matches!(record.name_id, 1 | 3 | 4 | 6 | 16 | 18 | 20 | 21 | 25) {
            continue;
        }
        let name = names.string(&record).map_err(read_error)?;
        let words: BTreeSet<_> = name_words(&name).collect();
        for face in &report.fonts {
            if let Some(reserved) = face
                .reserved_font_names
                .iter()
                .find(|reserved| name_words(reserved).any(|word| words.contains(&word)))
            {
                return Err(attributed_error(
                    Error::new(
                        "reserved_font_name",
                        format!("The output name {name:?} uses Reserved Font Name {reserved:?}."),
                    ),
                    &face.id,
                    None,
                ));
            }
        }
    }
    Ok(())
}

fn name_words(name: &str) -> impl Iterator<Item = String> {
    name.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

fn order_allocations(allocations: &[Allocation]) -> Result<Vec<Allocation>> {
    if allocations.is_empty() || allocations.len() >= usize::from(u16::MAX) {
        return Err(unsupported("Allocate between 1 and 65,534 characters."));
    }
    let mut ordered = allocations.to_vec();
    ordered.sort_unstable_by_key(|allocation| allocation.character);
    if ordered
        .windows(2)
        .any(|pair| pair[0].character == pair[1].character)
    {
        return Err(Error::new(
            "duplicate_composite_character",
            "Each character needs exactly one allocation.",
        ));
    }
    Ok(ordered)
}

/// Opens a static face. Only the emoji face may have a format 14 cmap
/// subtable, with default records of U+FE0E and U+FE0F (ADR 0031).
fn open_face<'a>(source: &Source<'a>, emoji: bool) -> Result<FontRef<'a>> {
    let font = FontRef::from_index(source.bytes, source.font.face).map_err(read_error)?;
    check_static_face(&font, emoji).map_err(|issue| issue.for_source(source))?;
    Ok(font)
}

pub(crate) fn validate_fftm(data: Option<&[u8]>) -> Result<()> {
    if data.is_some_and(|data| data.len() == 28 && data.starts_with(&1u32.to_be_bytes())) {
        Ok(())
    } else {
        Err(unsupported("The face has an invalid FFTM table."))
    }
}

fn check_static_face(font: &FontRef<'_>, emoji: bool) -> std::result::Result<(), FaceIssue> {
    let unreadable = |error: FontError| FaceIssue::new("unreadable", read_error(error));
    let mut seen = BTreeSet::new();
    for table in font.records() {
        let raw_tag = table.tag.0;
        let tag = tag_text(&raw_tag);
        if compose_color::MONOCHROME_TABLES.contains(&raw_tag) {
            return Err(FaceIssue::unsupported(
                "monochrome_bitmap",
                format!(
                    "The face has the monochrome bitmap table {tag}, which composite fonts do not carry."
                ),
            ));
        }
        let supported = REQUIRED.contains(&raw_tag)
            || compose_color::COLOR_TABLES.contains(&raw_tag)
            || matches!(
                &raw_tag,
                b"glyf"
                    | b"loca"
                    | b"CFF "
                    | b"GSUB"
                    | b"BASE"
                    | b"GDEF"
                    | b"GPOS"
                    | b"vhea"
                    | b"vmtx"
                    | b"VORG"
                    | b"cvt "
                    | b"fpgm"
                    | b"prep"
                    | b"gasp"
                    | b"DSIG"
                    | b"FFTM"
                    | b"meta"
            );
        if !supported || !seen.insert(raw_tag) {
            return Err(FaceIssue::unsupported(
                "unsupported_table",
                format!("The face has an unsupported or duplicate {tag} table."),
            ));
        }
        if &raw_tag == b"FFTM" {
            validate_fftm(font.table_data(b"FFTM"))
                .map_err(|error| FaceIssue::new("unsupported_table", error))?;
        }
    }
    let true_type = seen.contains(b"glyf") && seen.contains(b"loca");
    // ADR 0032: a face with CBDT or sbix may have no outlines.
    let bitmaps = seen.contains(b"CBDT") || seen.contains(b"sbix");
    let no_outlines =
        !true_type && !seen.contains(b"glyf") && !seen.contains(b"loca") && !seen.contains(b"CFF ");
    for (present, missing) in [(b"COLR", b"CPAL"), (b"CBDT", b"CBLC"), (b"CBLC", b"CBDT")] {
        if seen.contains(present) && !seen.contains(missing) {
            return Err(FaceIssue::unsupported(
                "missing_companion_table",
                format!(
                    "The face has a {} table without a {} table.",
                    tag_text(present),
                    tag_text(missing)
                ),
            ));
        }
    }
    if !REQUIRED.iter().all(|tag| seen.contains(tag))
        || (true_type == seen.contains(b"CFF ") && !(bitmaps && no_outlines))
        || (seen.contains(b"vhea") != seen.contains(b"vmtx"))
    {
        return Err(FaceIssue::unsupported(
            "incomplete_tables",
            "The face has incomplete outline or metric tables.",
        ));
    }
    let cmap = font.cmap().map_err(unreadable)?;
    for encoding in cmap.records() {
        let subtable = encoding.subtable().map_err(unreadable)?;
        if !emoji && subtable.format() == 14 {
            return Err(FaceIssue::unsupported(
                "variation_sequence",
                "Unicode variation sequence mappings require a different backend.",
            ));
        }
    }
    if emoji {
        compose_emoji::validate_variation_sequences(font).map_err(|issue| match issue {
            compose_emoji::VariationIssue::Read(error) => unreadable(error),
            compose_emoji::VariationIssue::Unsupported(message) => {
                FaceIssue::unsupported("variation_sequence", message)
            }
        })?;
    }
    let units = font.head().map_err(unreadable)?.units_per_em();
    check_head_units(units).map_err(|error| FaceIssue::new("invalid_units_per_em", error))?;
    Ok(())
}

#[derive(Clone, Copy)]
struct Outline {
    bounds: [i16; 4],
    points: u16,
    contours: u16,
}

#[derive(Clone, Copy)]
pub(crate) struct Transform {
    pub(crate) x_scale: f64,
    pub(crate) y_scale: f64,
    pub(crate) x_offset: f64,
    pub(crate) y_offset: f64,
}

impl Transform {
    const IDENTITY: Self = Self {
        x_scale: 1.0,
        y_scale: 1.0,
        x_offset: 0.0,
        y_offset: 0.0,
    };

    pub(crate) fn point(self, x: f64, y: f64) -> (f64, f64) {
        (
            x * self.x_scale + self.x_offset,
            y * self.y_scale + self.y_offset,
        )
    }
}

#[derive(Default)]
struct RawOutline {
    points: Vec<(f64, f64, bool)>,
    ends: Vec<u16>,
    overlap: bool,
}

#[derive(Clone, Copy)]
struct VerticalMetrics {
    advance: u16,
    origin: i16,
}

struct CopiedGlyph {
    data: GlyphData,
    advance: u16,
    side_bearing: i16,
    vertical: VerticalMetrics,
    outline: Option<Outline>,
}

enum GlyphData {
    TrueType(Vec<u8>),
    Cff(CffGlyph),
}

fn copy_glyph(
    font: &FontRef<'_>,
    id: GlyphId,
    target_units: u16,
    adjustment: Option<&Adjustment>,
    vertical_orientation: bool,
    cff: bool,
) -> Result<CopiedGlyph> {
    let source_units = head_units(font)?;
    let source_ascender = font.hhea().map_err(read_error)?.ascender();
    let Placed {
        transform,
        ratios,
        centered,
        em_scale,
        center_x,
    } = placed(font, target_units, adjustment, vertical_orientation)?;
    let x_offset = transform.x_offset;
    // A bitmap face of ADR 0032 may have no outlines; its glyphs are empty.
    let outlines = font.table_data(b"glyf").is_some() || font.table_data(b"CFF ").is_some();
    let source_outline = if cff || !outlines {
        None
    } else {
        Some(expanded_outline(font, id, 0, &mut u32::from(u16::MAX))?)
    };
    let y_max = source_outline.as_ref().map_or_else(
        || -> Result<f64> {
            if outlines && font.table_data(b"vmtx").is_some() && font.table_data(b"VORG").is_none()
            {
                Ok(compose_cff::outline(font, id, Transform::IDENTITY)?
                    .bounds
                    .map_or(0.0, |bounds| f64::from(bounds[3])))
            } else {
                Ok(0.0)
            }
        },
        |outline| {
            Ok(outline
                .points
                .iter()
                .map(|(_, y, _)| *y)
                .reduce(f64::max)
                .unwrap_or(0.0))
        },
    )?;
    let hmtx = font.hmtx().map_err(read_error)?;
    let advance = hmtx.advance(id).ok_or_else(|| missing_glyph(id))?;
    let lsb = hmtx.side_bearing(id).ok_or_else(|| missing_glyph(id))?;
    let h_factor = if centered {
        em_scale
    } else {
        transform.x_scale
    };
    let advance = unsigned_units(f64::from(advance) * h_factor, "advance")?;
    let side_bearing = signed_units(
        f64::from(lsb) * transform.x_scale + x_offset,
        "side bearings",
    )?;
    let (data, outline) = if let Some(source) = source_outline {
        let (data, bounds) = encode_outline(source, transform)?;
        (GlyphData::TrueType(data), bounds)
    } else if !outlines {
        let data = if cff {
            GlyphData::Cff(compose_cff::empty())
        } else {
            GlyphData::TrueType(Vec::new())
        };
        (data, None)
    } else {
        let glyph = compose_cff::outline(font, id, transform)?;
        let outline = glyph.bounds.map(|bounds| Outline {
            bounds,
            points: 0,
            contours: 0,
        });
        (GlyphData::Cff(glyph), outline)
    };
    let (source_advance, source_origin) =
        source_vertical_metrics(font, id, source_units, source_ascender, y_max)?;
    let v_factor = if centered {
        em_scale
    } else {
        transform.y_scale
    };
    let centered_offset = if centered && vertical_orientation {
        center_x * (1.0 - ratios.1)
    } else {
        0.0
    };
    let vertical = VerticalMetrics {
        advance: unsigned_units(f64::from(source_advance) * v_factor, "vertical advance")?,
        origin: signed_units(
            source_origin * transform.y_scale + centered_offset,
            "vertical origin",
        )?,
    };
    Ok(CopiedGlyph {
        data,
        advance,
        side_bearing,
        vertical,
        outline,
    })
}

struct Placed {
    transform: Transform,
    ratios: (f64, f64),
    centered: bool,
    em_scale: f64,
    center_x: f64,
}

/// The glyph transform: the conversion to the kanji face's em and the
/// adjustment, in the horizontal or vertical orientation.
fn placed(
    font: &FontRef<'_>,
    target_units: u16,
    adjustment: Option<&Adjustment>,
    vertical_orientation: bool,
) -> Result<Placed> {
    let source_units = head_units(font)?;
    let source_ascender = font.hhea().map_err(read_error)?.ascender();
    let ratios = adjustment
        .map(|value| {
            (
                value.size / 100.0 * (value.horizontal_scale / 100.0),
                value.size / 100.0 * (value.vertical_scale / 100.0),
            )
        })
        .unwrap_or((1.0, 1.0));
    let centered = adjustment.is_some_and(|value| value.scale_from_center);
    let em_scale = f64::from(target_units) / f64::from(source_units);
    let center_x = f64::from(target_units) / 2.0;
    let center_y = f64::from(source_ascender) * em_scale - center_x;
    let (x_offset, y_offset) = if centered {
        (
            center_x * (1.0 - ratios.0),
            if vertical_orientation {
                0.0
            } else {
                center_y * (1.0 - ratios.1)
            },
        )
    } else {
        let shift = adjustment.map_or(0.0, |value| {
            f64::from(target_units) * value.baseline / 100.0
        });
        if vertical_orientation {
            (shift, 0.0)
        } else {
            (0.0, shift)
        }
    };
    Ok(Placed {
        transform: Transform {
            x_scale: em_scale * ratios.0,
            y_scale: em_scale * ratios.1,
            x_offset,
            y_offset,
        },
        ratios,
        centered,
        em_scale,
        center_x,
    })
}

fn source_vertical_metrics(
    font: &FontRef<'_>,
    id: GlyphId,
    source_units: u16,
    source_ascender: i16,
    y_max: f64,
) -> Result<(u16, f64)> {
    let mut advance = source_units;
    let mut origin = f64::from(source_ascender);
    if font.table_data(b"vmtx").is_some() {
        let vmtx = font.vmtx().map_err(read_error)?;
        advance = vmtx.advance(id).ok_or_else(|| missing_glyph(id))?;
        origin = y_max + f64::from(vmtx.side_bearing(id).ok_or_else(|| missing_glyph(id))?);
    }
    if font.table_data(b"VORG").is_some() {
        origin = f64::from(crate::font_data::vertical_origin_y(
            &font.vorg().map_err(read_error)?,
            id,
        ));
    }
    Ok((advance, origin))
}

fn signed_units(value: f64, metric: &str) -> Result<i16> {
    let rounded = value.round();
    if !(f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&rounded) {
        return Err(unsupported(format!(
            "Normalized {metric} exceed the OpenType range."
        )));
    }
    Ok(rounded as i16)
}

fn unsigned_units(value: f64, metric: &str) -> Result<u16> {
    let rounded = value.round();
    if !(0.0..=f64::from(u16::MAX)).contains(&rounded) {
        return Err(unsupported(format!(
            "Normalized {metric} exceeds the OpenType range."
        )));
    }
    Ok(rounded as u16)
}

fn missing_glyph(id: GlyphId) -> Error {
    unsupported(format!(
        "Glyph {} has incomplete outline or metric data.",
        id.to_u32()
    ))
}

fn expanded_outline(
    font: &FontRef<'_>,
    id: GlyphId,
    depth: usize,
    remaining: &mut u32,
) -> Result<RawOutline> {
    if depth > 32 {
        return Err(unsupported("A TrueType component chain exceeds 32 levels."));
    }
    *remaining = remaining
        .checked_sub(1)
        .ok_or_else(|| unsupported("A TrueType glyph exceeds the expanded component limit."))?;
    if id.to_u32() >= font.num_glyphs().map_err(read_error)? {
        return Err(missing_glyph(id));
    }
    let glyf = font.glyf().map_err(read_error)?;
    let glyph = match glyf.get(id).ok_or_else(|| missing_glyph(id))? {
        LocaGlyph::Empty => return Ok(RawOutline::default()),
        LocaGlyph::Glyph(glyph) => glyph,
    };
    if glyph.number_of_contours() >= 0 {
        let glyph = glyph.simple().map_err(|_| missing_glyph(id))?;
        let ends: Vec<u16> = glyph.end_points().collect();
        let count = ends.last().map_or(0, |end| usize::from(*end) + 1);
        if ends.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(missing_glyph(id));
        }
        // The coordinates wrap at 16 bits, as read-fonts read them.
        let points = glyph
            .points(true)
            .map(|point| {
                if point.cubic {
                    return Err(unsupported("This glyph has cubic TrueType points."));
                }
                Ok((
                    f64::from(point.x as i16),
                    f64::from(point.y as i16),
                    point.on_curve,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        if points.len() != count {
            return Err(missing_glyph(id));
        }
        return Ok(RawOutline {
            points,
            ends,
            overlap: glyph.overlap(),
        });
    }
    let mut outline = RawOutline::default();
    let mut complete = false;
    for component in glyph.components(true).map_while(|component| component.ok()) {
        let mut child =
            expanded_outline(font, GlyphId::new(component.glyph.0), depth + 1, remaining)?;
        let f2dot14 = |value: i16| f64::from(value) / 16384.0;
        let (xx, yx, xy, yy) = (
            f2dot14(component.xx),
            f2dot14(component.yx),
            f2dot14(component.xy),
            f2dot14(component.yy),
        );
        let transform = |x: f64, y: f64| (x * xx + y * xy, x * yx + y * yy);
        for (x, y, _) in &mut child.points {
            (*x, *y) = transform(*x, *y);
        }
        let flags = component.flags;
        let (dx, dy) = if component.args_are_xy() {
            let (x, y) = (f64::from(component.arg1), f64::from(component.arg2));
            if flags & glyf_flags::SCALED_COMPONENT_OFFSET != 0 {
                transform(x, y)
            } else {
                (x, y)
            }
        } else {
            let (x1, y1, _) = *outline
                .points
                .get(component.arg1 as usize)
                .ok_or_else(|| missing_glyph(id))?;
            let (x2, y2, _) = *child
                .points
                .get(component.arg2 as usize)
                .ok_or_else(|| missing_glyph(id))?;
            (x1 - x2, y1 - y2)
        };
        if outline.points.len() + child.points.len() > usize::from(u16::MAX) {
            return Err(unsupported(
                "An expanded glyph exceeds the TrueType point limit.",
            ));
        }
        let start = outline.points.len() as u16;
        outline
            .ends
            .extend(child.ends.into_iter().map(|end| end + start));
        outline.points.extend(
            child
                .points
                .into_iter()
                .map(|(x, y, on)| (x + dx, y + dy, on)),
        );
        outline.overlap |= child.overlap || flags & glyf_flags::OVERLAP_COMPOUND != 0;
        complete = flags & glyf_flags::MORE_COMPONENTS == 0;
    }
    if !complete {
        return Err(missing_glyph(id));
    }
    Ok(outline)
}

fn encode_outline(outline: RawOutline, transform: Transform) -> Result<(Vec<u8>, Option<Outline>)> {
    let contours = i16::try_from(outline.ends.len())
        .map_err(|_| unsupported("An expanded glyph exceeds the TrueType contour limit."))?;
    let points = u16::try_from(outline.points.len())
        .map_err(|_| unsupported("A glyph exceeds the TrueType point limit."))?;
    if points == 0 {
        return Ok((Vec::new(), None));
    }
    let mut flags = Vec::new();
    let mut x_deltas = Vec::new();
    let mut y_deltas = Vec::new();
    let mut bounds = None;
    let (mut previous_x, mut previous_y) = (0i16, 0i16);
    for (x, y, on_curve) in outline.points {
        let (x, y) = transform.point(x, y);
        let x = signed_units(x, "coordinates")?;
        let y = signed_units(y, "coordinates")?;
        let dx = x
            .checked_sub(previous_x)
            .ok_or_else(|| unsupported("Normalized x delta exceeds the TrueType range."))?;
        let dy = y
            .checked_sub(previous_y)
            .ok_or_else(|| unsupported("Normalized y delta exceeds the TrueType range."))?;
        // With only the on-curve bit, x and y are signed 16-bit deltas.
        flags.push(u8::from(on_curve));
        x_deltas.extend(dx.to_be_bytes());
        y_deltas.extend(dy.to_be_bytes());
        let [xmin, ymin, xmax, ymax] = bounds.unwrap_or([x, y, x, y]);
        bounds = Some([xmin.min(x), ymin.min(y), xmax.max(x), ymax.max(y)]);
        (previous_x, previous_y) = (x, y);
    }
    if outline.overlap {
        flags[0] |= glyf_flags::OVERLAP_SIMPLE;
    }
    let bounds = bounds.unwrap();
    let mut data = contours.to_be_bytes().to_vec();
    data.extend(bounds.into_iter().flat_map(i16::to_be_bytes));
    data.extend(outline.ends.into_iter().flat_map(u16::to_be_bytes));
    data.extend(0u16.to_be_bytes()); // The rescaled outline is unhinted.
    data.extend(flags);
    data.extend(x_deltas);
    data.extend(y_deltas);
    Ok((
        data,
        Some(Outline {
            bounds,
            points,
            contours: contours as u16,
        }),
    ))
}

fn head_units(font: &FontRef<'_>) -> Result<u16> {
    let units = font.head().map_err(read_error)?.units_per_em();
    check_head_units(units)
}

fn check_head_units(units: u16) -> Result<u16> {
    if !(16..=16384).contains(&units) {
        return Err(unsupported("The face has invalid units per em."));
    }
    Ok(units)
}

fn table_bytes<'a>(font: &FontRef<'a>, tag: &[u8; 4]) -> Result<&'a [u8]> {
    font.table_data(tag)
        .ok_or_else(|| unsupported(format!("Missing or truncated {} table.", tag_text(tag))))
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}

fn read_error(error: FontError) -> Error {
    unsupported(error.to_string())
}

type Substitution = BTreeMap<GlyphId, GlyphId>;

#[derive(Default)]
struct VerticalSubstitutions(BTreeMap<[u8; 4], Vec<Vec<Substitution>>>);

impl VerticalSubstitutions {
    fn apply(&self, feature: [u8; 4], id: GlyphId) -> Result<GlyphId> {
        let Some(sequences) = self.0.get(&feature) else {
            return Ok(id);
        };
        let mut candidates = sequences.iter().map(|sequence| {
            sequence.iter().fold(id, |glyph, rules| {
                rules.get(&glyph).copied().unwrap_or(glyph)
            })
        });
        let first = candidates.next().unwrap_or(id);
        if candidates.any(|candidate| candidate != first) {
            return Err(unsupported(format!(
                "GSUB has conflicting vertical substitutions for glyph {}.",
                id.to_u32()
            )));
        }
        Ok(first)
    }
}

/// Reads `vert` and `vrt2` of the emoji face. The emoji face may also have
/// `ccmp`, which `EmojiLayout` reads.
fn read_vertical_substitutions(font: &FontRef<'_>) -> Result<VerticalSubstitutions> {
    let mut sequences = BTreeMap::<[u8; 4], Vec<Vec<Substitution>>>::new();
    if font.table_data(b"GSUB").is_none() {
        return Ok(VerticalSubstitutions(sequences));
    }
    let bad_gsub = |error| unsupported(format!("Cannot preserve GSUB: {error}"));
    let gsub = font
        .gsub()
        .map_err(|error| unsupported(format!("Cannot preserve GSUB: {error}")))?;
    if gsub
        .feature_variations_offset()
        .is_some_and(|offset| offset != 0)
    {
        return Err(unsupported("Cannot preserve GSUB feature variations."));
    }
    let features = gsub.feature_list().and_then(non_null).map_err(bad_gsub)?;
    let lookups = gsub.lookup_list().and_then(non_null).map_err(bad_gsub)?;
    for index in 0..features.len() {
        let tag = features
            .tag(index)
            .ok_or(ReadError::OutOfBounds)
            .map_err(bad_gsub)?
            .0;
        if tag == *b"ccmp" {
            continue;
        }
        if !matches!(&tag, b"vert" | b"vrt2") {
            return Err(unsupported(format!(
                "Cannot preserve GSUB feature {}.",
                tag_text(&tag)
            )));
        }
        let feature = features
            .feature(index)
            .and_then(non_null)
            .map_err(bad_gsub)?;
        let mut sequence = Vec::new();
        for index in (0..feature.num_lookups()).filter_map(|i| feature.lookup_index(i)) {
            let lookup = lookups
                .lookup(usize::from(index))
                .and_then(non_null)
                .map_err(bad_gsub)?;
            if lookup.flag() != 0 {
                return Err(unsupported("Cannot preserve GSUB lookup flags."));
            }
            let count = lookup.num_subtables();
            let single = match lookup.lookup_type() {
                gsub::EXTENSION => count > 0 && gsub::effective_type(&lookup) == gsub::SINGLE,
                kind => kind == gsub::SINGLE,
            };
            if !single {
                return Err(unsupported(
                    "Cannot preserve a non-single vertical GSUB lookup.",
                ));
            }
            let mut rules = BTreeMap::new();
            for i in 0..count {
                match gsub::subtable(&lookup, i).map_err(bad_gsub)? {
                    SubstSubtable::SingleDelta {
                        coverage,
                        delta,
                        mask: 0xFFFF,
                    } => {
                        for glyph in coverage_glyphs(&coverage) {
                            let output = glyph.wrapping_add(delta as u16);
                            rules
                                .entry(GlyphId::from(glyph))
                                .or_insert(GlyphId::from(output));
                        }
                    }
                    SubstSubtable::SingleList {
                        coverage,
                        substitutes,
                    } if substitutes.width() == 2 => {
                        let coverage = coverage_glyphs(&coverage);
                        if coverage.len() != substitutes.len() {
                            return Err(unsupported("Invalid GSUB coverage size."));
                        }
                        for (glyph, output) in coverage.into_iter().zip(substitutes.iter()) {
                            rules
                                .entry(GlyphId::from(glyph))
                                .or_insert_with(|| GlyphId::new(output));
                        }
                    }
                    SubstSubtable::SingleDelta { .. } | SubstSubtable::SingleList { .. } => {
                        return Err(unsupported(
                            "Cannot preserve an extended vertical GSUB format.",
                        ));
                    }
                    _ => {
                        return Err(unsupported(
                            "Cannot preserve a non-single vertical GSUB lookup.",
                        ));
                    }
                }
            }
            sequence.push(rules);
        }
        sequences.entry(tag).or_default().push(sequence);
    }
    Ok(VerticalSubstitutions(sequences))
}

#[allow(clippy::too_many_arguments)]
fn build_font(
    recipe: &Recipe,
    primary: &FontRef<'_>,
    mapping: &[(char, u16)],
    variations: &[VariationRecord],
    glyphs: Vec<CopiedGlyph>,
    cff: bool,
    extra_tables: Vec<([u8; 4], Vec<u8>)>,
) -> Result<Vec<u8>> {
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();
    let mut bounds = None;
    let mut horizontal = None;
    let mut max_points = 0;
    let mut max_contours = 0;
    for glyph in &glyphs {
        if let GlyphData::TrueType(data) = &glyph.data {
            loca.extend(safe_offset(glyf.len())?.to_be_bytes());
            glyf.extend_from_slice(data);
            glyf.resize(glyf.len().next_multiple_of(2), 0);
        }
        hmtx.extend(glyph.advance.to_be_bytes());
        hmtx.extend(glyph.side_bearing.to_be_bytes());
        if let Some(outline) = glyph.outline {
            let [xmin, ymin, xmax, ymax] = outline.bounds;
            let [left, bottom, right, top] = bounds.unwrap_or(outline.bounds);
            bounds = Some([
                xmin.min(left),
                ymin.min(bottom),
                xmax.max(right),
                ymax.max(top),
            ]);
            let lsb = i32::from(glyph.side_bearing);
            let extent = lsb + i32::from(xmax) - i32::from(xmin);
            let rsb = i32::from(glyph.advance) - extent;
            let [min_lsb, min_rsb, max_extent] = horizontal.unwrap_or([lsb, rsb, extent]);
            horizontal = Some([min_lsb.min(lsb), min_rsb.min(rsb), max_extent.max(extent)]);
            max_points = max_points.max(outline.points);
            max_contours = max_contours.max(outline.contours);
        }
    }
    loca.extend(safe_offset(glyf.len())?.to_be_bytes());

    let bounds = bounds.unwrap_or_default();
    let mut head = vec![0; 54];
    head[..8].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
    head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes());
    set_word(&mut head, 16, 1);
    set_word(&mut head, 18, head_units(primary)?);
    for offset in [20, 28] {
        head[offset..offset + 8].copy_from_slice(&2_084_000_000u64.to_be_bytes());
    }
    for (i, value) in bounds.iter().enumerate() {
        set_word(&mut head, 36 + i * 2, *value as u16);
    }
    set_word(&mut head, 46, 8);
    set_word(&mut head, 48, 2);
    set_word(&mut head, 50, u16::from(!cff));

    let bytes = table_bytes(primary, b"hhea")?;
    let mut hhea = bytes
        .get(..36)
        .ok_or_else(|| unsupported("Incomplete hhea table."))?
        .to_vec();
    set_word(
        &mut hhea,
        10,
        glyphs.iter().map(|glyph| glyph.advance).max().unwrap_or(0),
    );
    for (i, value) in horizontal.unwrap_or_default().into_iter().enumerate() {
        let value = i16::try_from(value)
            .map_err(|_| unsupported("Horizontal metrics exceed the TrueType range."))?;
        set_word(&mut hhea, 12 + i * 2, value as u16);
    }
    set_word(&mut hhea, 34, glyphs.len() as u16);

    let maxp = if cff {
        words(&[0, 0x5000, glyphs.len() as u16])
    } else {
        let mut maxp = vec![0; 32];
        set_word(&mut maxp, 0, 1);
        set_word(&mut maxp, 4, glyphs.len() as u16);
        set_word(&mut maxp, 6, max_points);
        set_word(&mut maxp, 8, max_contours);
        set_word(&mut maxp, 14, 1);
        maxp
    };

    let os2 = os2(primary, mapping, &glyphs, bounds)?;
    let cmap = cmap(mapping, variations);
    let postscript = postscript_name(&recipe.family);
    let name = name(&recipe.family, &postscript)?;
    let mut post = vec![0; 32];
    set_word(&mut post, 0, 3);
    let primary_post = table_bytes(primary, b"post")?;
    post[8..12].copy_from_slice(
        primary_post
            .get(8..12)
            .ok_or_else(|| unsupported("Incomplete post table."))?,
    );
    let (vhea, vmtx) = vertical_tables(primary, &glyphs)?;
    let mut tables = vec![
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"maxp", maxp),
        (*b"name", name),
        (*b"post", post),
        (*b"vhea", vhea),
        (*b"vmtx", vmtx),
    ];
    tables.extend(extra_tables);
    if cff {
        tables.push((*b"VORG", vertical_origins(&glyphs)));
        let advances = glyphs.iter().map(|glyph| glyph.advance).collect::<Vec<_>>();
        let outlines = glyphs
            .into_iter()
            .map(|glyph| match glyph.data {
                GlyphData::Cff(outline) => outline,
                GlyphData::TrueType(_) => unreachable!(),
            })
            .collect::<Vec<_>>();
        tables.push((
            *b"CFF ",
            compose_cff::cff_table(
                &postscript,
                head_units(primary)?,
                bounds,
                &outlines,
                &advances,
            )?,
        ));
        sfnt(*b"OTTO", tables)
    } else {
        tables.push((*b"glyf", glyf));
        tables.push((*b"loca", loca));
        sfnt([0, 1, 0, 0], tables)
    }
}

fn vertical_origins(glyphs: &[CopiedGlyph]) -> Vec<u8> {
    let default = glyphs[0].vertical.origin;
    let origins: Vec<_> = glyphs
        .iter()
        .enumerate()
        .filter(|(_, glyph)| glyph.vertical.origin != default)
        .collect();
    let mut table = words(&[1, 0, default as u16, origins.len() as u16]);
    for (index, glyph) in origins {
        table.extend(words(&[index as u16, glyph.vertical.origin as u16]));
    }
    table
}

fn vertical_tables(primary: &FontRef<'_>, glyphs: &[CopiedGlyph]) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut vmtx = Vec::new();
    let mut extents = None;
    for glyph in glyphs {
        let [_, ymin, _, ymax] = glyph.outline.map_or([0; 4], |outline| outline.bounds);
        let tsb = i32::from(glyph.vertical.origin) - i32::from(ymax);
        let extent = i32::from(glyph.vertical.origin) - i32::from(ymin);
        let bsb = i32::from(glyph.vertical.advance) - extent;
        if glyph.outline.is_some() {
            let [min_tsb, min_bsb, max_extent] = extents.unwrap_or([tsb, bsb, extent]);
            extents = Some([tsb.min(min_tsb), bsb.min(min_bsb), extent.max(max_extent)]);
        }
        vmtx.extend(glyph.vertical.advance.to_be_bytes());
        vmtx.extend(signed_units(f64::from(tsb), "top side bearings")?.to_be_bytes());
    }
    let mut vhea = vec![0; 36];
    vhea[..4].copy_from_slice(&[0, 1, 0x10, 0]);
    if let Some(input) = primary.table_data(b"vhea") {
        let source = input
            .get(4..10)
            .ok_or_else(|| unsupported("Incomplete vhea table."))?;
        vhea[4..10].copy_from_slice(source);
    } else {
        let half = head_units(primary)? / 2;
        set_word(&mut vhea, 4, half);
        set_word(&mut vhea, 6, (-(half as i16)) as u16);
    }
    set_word(
        &mut vhea,
        10,
        glyphs
            .iter()
            .map(|glyph| glyph.vertical.advance)
            .max()
            .unwrap_or(0),
    );
    for (i, value) in extents.unwrap_or_default().into_iter().enumerate() {
        let value = i16::try_from(value)
            .map_err(|_| unsupported("Vertical metrics exceed the OpenType range."))?;
        set_word(&mut vhea, 12 + i * 2, value as u16);
    }
    set_word(&mut vhea, 20, 1);
    set_word(&mut vhea, 34, glyphs.len() as u16);
    Ok((vhea, vmtx))
}

fn os2(
    primary: &FontRef<'_>,
    mapping: &[(char, u16)],
    glyphs: &[CopiedGlyph],
    bounds: [i16; 4],
) -> Result<Vec<u8>> {
    let input = table_bytes(primary, b"OS/2")?;
    let mut result = input
        .get(..78)
        .ok_or_else(|| unsupported("Incomplete OS/2 table."))?
        .to_vec();
    set_word(&mut result, 0, 0);
    let advances: u32 = mapping
        .iter()
        .map(|(_, id)| u32::from(glyphs[usize::from(*id)].advance))
        .sum();
    let average = advances / mapping.len() as u32;
    set_word(&mut result, 2, average.min(i16::MAX as u32) as u16);
    set_word(&mut result, 4, 400);
    set_word(&mut result, 6, 5);
    result[30..58].fill(0);
    result[58..62].copy_from_slice(b"KTAV");
    set_word(&mut result, 62, 0x40);
    let first = (mapping[0].0 as u32).min(u16::MAX as u32) as u16;
    let last = (mapping[mapping.len() - 1].0 as u32).min(u16::MAX as u32) as u16;
    set_word(&mut result, 64, first);
    set_word(&mut result, 66, last);
    let ascent = u16::from_be_bytes([result[74], result[75]]).max(bounds[3].max(0) as u16);
    let descent = u16::from_be_bytes([result[76], result[77]]).max(bounds[1].min(0).unsigned_abs());
    set_word(&mut result, 74, ascent);
    set_word(&mut result, 76, descent);
    Ok(result)
}

fn cmap(mapping: &[(char, u16)], variations: &[VariationRecord]) -> Vec<u8> {
    let mut groups = words(&[12, 0]);
    groups.extend((16 + mapping.len() as u32 * 12).to_be_bytes());
    groups.extend(0u32.to_be_bytes());
    groups.extend((mapping.len() as u32).to_be_bytes());
    for &(character, id) in mapping {
        let character = character as u32;
        groups.extend(character.to_be_bytes());
        groups.extend(character.to_be_bytes());
        groups.extend(u32::from(id).to_be_bytes());
    }
    if variations.is_empty() {
        // Share a full-Unicode format 12 subtable between Unicode and Windows.
        let mut bytes = words(&[0, 2, 0, 4, 0, 20, 3, 10, 0, 20]);
        bytes.extend(groups);
        return bytes;
    }
    // Unicode full repertoire and Windows share format 12; Unicode variation
    // sequences have format 14.
    let sequences_offset = 28 + groups.len() as u32;
    let mut bytes = words(&[0, 3, 0, 4, 0, 28, 0, 5]);
    bytes.extend(sequences_offset.to_be_bytes());
    bytes.extend(words(&[3, 10, 0, 28]));
    bytes.extend(groups);
    let sequences: Vec<Sequence> = variations
        .iter()
        .map(|(character, glyph)| (*character as u32, 0xFE0F, *glyph))
        .collect();
    bytes.extend(format14(&sequences));
    bytes
}

/// A Unicode variation sequence: the base character, the variation
/// selector, and the glyph of a non-default mapping (`None` for the default
/// mapping of the base character).
pub(crate) type Sequence = (u32, u32, Option<u16>);

/// A `cmap` format 14 subtable with every selector's default and
/// non-default mappings (ADR 0045). Selectors and bases ascend.
pub(crate) fn format14(sequences: &[Sequence]) -> Vec<u8> {
    let mut selectors = BTreeMap::<u32, Vec<(u32, Option<u16>)>>::new();
    for &(base, selector, glyph) in sequences {
        selectors.entry(selector).or_default().push((base, glyph));
    }
    let u24 = |value: u32| value.to_be_bytes()[1..].to_vec();
    let header = 10 + 11 * selectors.len() as u32;
    let mut records = Vec::new();
    let mut tables = Vec::new();
    for (selector, mut bases) in selectors {
        bases.sort_by_key(|(base, _)| *base);
        let defaults = bases
            .iter()
            .filter(|(_, glyph)| glyph.is_none())
            .map(|(base, _)| *base)
            .fold(Vec::<(u32, u8)>::new(), |mut ranges, base| {
                match ranges.last_mut() {
                    Some((start, extra))
                        if *start + u32::from(*extra) + 1 == base && *extra < u8::MAX =>
                    {
                        *extra += 1
                    }
                    _ => ranges.push((base, 0)),
                }
                ranges
            });
        let mapped: Vec<(u32, u16)> = bases
            .iter()
            .filter_map(|(base, glyph)| glyph.map(|glyph| (*base, glyph)))
            .collect();
        let default_offset = if defaults.is_empty() {
            0
        } else {
            let offset = header + tables.len() as u32;
            tables.extend((defaults.len() as u32).to_be_bytes());
            for (start, extra) in &defaults {
                tables.extend(u24(*start));
                tables.push(*extra);
            }
            offset
        };
        let mapped_offset = if mapped.is_empty() {
            0
        } else {
            let offset = header + tables.len() as u32;
            tables.extend((mapped.len() as u32).to_be_bytes());
            for (base, glyph) in &mapped {
                tables.extend(u24(*base));
                tables.extend(glyph.to_be_bytes());
            }
            offset
        };
        records.extend(u24(selector));
        records.extend(default_offset.to_be_bytes());
        records.extend(mapped_offset.to_be_bytes());
    }
    let mut bytes = words(&[14]);
    bytes.extend((header + tables.len() as u32).to_be_bytes());
    bytes.extend(((records.len() / 11) as u32).to_be_bytes());
    bytes.extend(records);
    bytes.extend(tables);
    bytes
}

pub(crate) fn postscript_name(family: &str) -> String {
    if family.len() <= 55
        && family
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b' '))
        && family.bytes().any(|byte| byte.is_ascii_alphanumeric())
    {
        format!("{}-Regular", family.replace(' ', "-"))
    } else {
        format!("Ktav-{}-Regular", &crate::sha256(family.as_bytes())[..24])
    }
}

fn name(family: &str, postscript: &str) -> Result<Vec<u8>> {
    if family.encode_utf16().count() > 255 {
        return Err(unsupported(
            "Use a family name of at most 255 UTF-16 code units.",
        ));
    }
    let full = format!("{family} Regular");
    let names = [
        (1, family),
        (2, "Regular"),
        (3, postscript),
        (4, full.as_str()),
        (5, "Version 1.000"),
        (6, postscript),
    ];
    let mut bytes = words(&[0, names.len() as u16, 6 + names.len() as u16 * 12]);
    let mut strings = Vec::new();
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        bytes.extend(words(&[
            3,
            1,
            0x0409,
            id,
            encoded.len() as u16,
            strings.len() as u16,
        ]));
        strings.extend(encoded);
    }
    bytes.extend(strings);
    Ok(bytes)
}

#[cfg(test)]
mod readback;

#[cfg(test)]
mod emoji_inspection;

pub(crate) fn sfnt(version: [u8; 4], mut tables: Vec<([u8; 4], Vec<u8>)>) -> Result<Vec<u8>> {
    tables.sort_unstable_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let selector = count.ilog2();
    let search = (1u16 << selector) * 16;
    let mut bytes = version.to_vec();
    bytes.extend(words(&[
        count,
        search,
        selector as u16,
        count * 16 - search,
    ]));
    let mut offset = 12 + tables.len() * 16;
    let mut head = 0;
    for (tag, data) in &tables {
        if tag == b"head" {
            head = offset;
        }
        bytes.extend(tag);
        bytes.extend(checksum(data).to_be_bytes());
        bytes.extend(safe_offset(offset)?.to_be_bytes());
        bytes.extend(safe_offset(data.len())?.to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    safe_offset(offset)?;
    for (_, data) in tables {
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&bytes));
    bytes[head + 8..head + 12].copy_from_slice(&adjustment.to_be_bytes());
    Ok(bytes)
}

pub(crate) fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum, chunk| {
        let mut padded = [0; 4];
        padded[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(padded))
    })
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|word| word.to_be_bytes()).collect()
}

fn set_word(data: &mut [u8], offset: usize, value: u16) {
    data[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}

fn safe_offset(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| unsupported("The font exceeds the TrueType file size limit."))
}

#[derive(Serialize)]
struct Composition<'a> {
    kind: CompositeKind,
    recipe: &'a Recipe,
    /// The Unicode version of the emoji class table, recorded with an emoji class.
    #[serde(skip_serializing_if = "Option::is_none")]
    emoji_unicode_version: Option<&'static str>,
    /// The color face and the color glyph tables of the output (ADR 0032).
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<ColorRecord>,
    allocations: &'a [Allocation],
    #[serde(skip_serializing_if = "Option::is_none")]
    font_sha256: Option<String>,
    preflight: PreflightReport,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    default_axes: &'a BTreeMap<String, BTreeMap<String, f64>>,
    notices: BTreeMap<String, PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    virtual_license: Option<&'a VirtualLicenseSummary>,
}

fn write_notices(
    folder: &Path,
    sources: &[Source<'_>],
    report: &mut PreflightReport,
) -> Result<BTreeMap<String, PathBuf>> {
    fs::create_dir(folder.join("notices"))?;
    let mut notices = BTreeMap::new();
    for font in &mut report.fonts {
        let source = sources
            .iter()
            .find(|source| source.font.id == font.id)
            .unwrap();
        for document in &mut font.documents {
            let path = PathBuf::from("notices").join(format!("{}.txt", document.sha256));
            let source_document = source
                .documents
                .iter()
                .find(|supplied| supplied.path == document.path)
                .unwrap();
            fs::write(folder.join(&path), source_document.bytes)?;
            document.path = path.clone();
            notices.insert(document.sha256.clone(), path);
        }
    }
    Ok(notices)
}

fn publish_virtual(
    destination: &Path,
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    mut report: PreflightReport,
) -> Result<VirtualLicenseSummary> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = crate::tempfile::Builder::new()
        .prefix(".ktav-compose-")
        .tempdir_in(parent)?;
    let folder = staging.path();
    let notices = write_notices(folder, sources, &mut report)?;

    let mut source_licenses = Vec::with_capacity(report.fonts.len());
    let mut requires_attribution = false;
    let mut requires_notice = !notices.is_empty();
    let mut virtual_sources = Vec::with_capacity(report.fonts.len());
    let mut fallback = Vec::with_capacity(report.fonts.len());

    for font_report in &report.fonts {
        let source = sources
            .iter()
            .find(|source| source.font.id == font_report.id)
            .unwrap();
        if let Some(policy) = font_report.license_kind.and_then(crate::license::policy) {
            requires_attribution |= policy.requires_attribution;
            requires_notice |= policy.requires_notice;
        }
        source_licenses.push(SourceLicenseRequirement {
            font_id: font_report.id.clone(),
            license_kind: font_report.license_kind,
            notice_paths: font_report
                .documents
                .iter()
                .map(|doc| doc.path.clone())
                .collect(),
        });
        fallback.push(source.font.id.clone());
        virtual_sources.push(VirtualSourceRef {
            id: source.font.id.clone(),
            sha256: source.font.sha256.clone(),
            face: source.font.face,
            origin: source.font.origin,
            family: source.font.family.clone(),
            style: source.font.style.clone(),
            license_kind: source.font.license_kind,
        });
    }

    let virtual_license = VirtualLicenseSummary {
        source_licenses,
        requires_attribution,
        requires_notice,
    };

    let config = VirtualCompositeConfig {
        version: 1,
        kind: CompositeKind::Virtual,
        family: recipe.family.clone(),
        fallback,
        sources: virtual_sources,
        recipe: recipe.clone(),
        license_requirements: virtual_license.clone(),
    };
    let config_toml = toml::to_string_pretty(&config)
        .map_err(|error| Error::new("invalid_recipe", error.to_string()))?;
    fs::write(folder.join("virtual-composite.toml"), config_toml)?;

    let empty_axes = BTreeMap::new();
    let composition = Composition {
        kind: CompositeKind::Virtual,
        recipe,
        emoji_unicode_version: recipe.emoji.as_ref().map(|_| emoji_18::UNICODE_VERSION),
        color: None,
        allocations,
        font_sha256: None,
        preflight: report,
        default_axes: &empty_axes,
        notices,
        virtual_license: Some(&virtual_license),
    };
    fs::write(
        folder.join("composition.json"),
        serde_json::to_vec_pretty(&composition)?,
    )?;
    publish_directory(folder, destination)?;
    let _ = staging.keep();
    Ok(virtual_license)
}

#[allow(clippy::too_many_arguments)]
fn publish(
    destination: &Path,
    filename: &str,
    bytes: &[u8],
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    mut report: PreflightReport,
    color: Option<ColorRecord>,
    default_axes: &BTreeMap<String, BTreeMap<String, f64>>,
) -> Result<()> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = crate::tempfile::Builder::new()
        .prefix(".ktav-compose-")
        .tempdir_in(parent)?;
    let folder = staging.path();
    let notices = write_notices(folder, sources, &mut report)?;
    let composition = Composition {
        kind: CompositeKind::Materialized,
        recipe,
        emoji_unicode_version: recipe.emoji.as_ref().map(|_| emoji_18::UNICODE_VERSION),
        color,
        allocations,
        font_sha256: Some(crate::sha256(bytes)),
        preflight: report,
        default_axes,
        notices,
        virtual_license: None,
    };
    fs::write(folder.join(filename), bytes)?;
    fs::write(
        folder.join("composition.json"),
        serde_json::to_vec_pretty(&composition)?,
    )?;
    publish_directory(folder, destination)?;
    let _ = staging.keep();
    Ok(())
}

fn publish_directory(staging: &Path, destination: &Path) -> Result<()> {
    crate::tempfile::rename_dir_noclobber(staging, destination).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            Error {
                path: Some(destination.to_owned()),
                ..Error::new(
                    "destination_exists",
                    "The composite destination already exists.",
                )
            }
        } else {
            Error::from(error)
        }
    })
}
