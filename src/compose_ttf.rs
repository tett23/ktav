//! Static OpenType writer for compositions with explicitly classified characters.

use crate::compose::{Adjustment, CharacterClass, PreflightReport, Recipe, Source, preflight};
use crate::compose_cff::{self, CffGlyph};
use crate::{Error, LicenseKind, Result};
use read_fonts::{
    FontRef, TableProvider,
    tables::{
        cmap::{CmapIterLimits, CmapSubtable},
        glyf::{Anchor, CompositeGlyphFlags, Glyph, SimpleGlyphFlags},
        gsub::{SingleSubst, SubstitutionSubtables},
        loca::LocaGlyph,
    },
    types::{GlyphId, Tag},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Allocation {
    pub character: char,
    pub class: CharacterClass,
}

/// Collects the characters of the recipe faces and the special entries and
/// decides the class of each one.
pub fn allocate(recipe: &Recipe, sources: &[Source<'_>]) -> Result<Vec<Allocation>> {
    let mut characters = BTreeSet::new();
    for source in sources {
        let read_error = |error: read_fonts::ReadError| {
            crate::library::edition_error(
                source.font,
                Error::new("invalid_composition_font", error.to_string()),
            )
        };
        let font = FontRef::from_index(source.bytes, source.font.face).map_err(read_error)?;
        let cmap = font.cmap().map_err(read_error)?;
        let (_, _, table) = cmap
            .best_subtable()
            .filter(|(_, record, _)| !record.is_symbol() && !record.is_mac_roman())
            .ok_or_else(|| {
                crate::library::edition_error(
                    source.font,
                    Error::new(
                        "unsupported_composition_cmap",
                        "The selected face has no supported Unicode cmap.",
                    ),
                )
            })?;
        characters.extend(
            table
                .iter_with_limits(CmapIterLimits::default_for_font(&font))
                .filter(|&(_, id)| id != GlyphId::NOTDEF)
                .filter_map(|(point, _)| char::from_u32(point)),
        );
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
            CharacterClass::from_indesign_2027(character)
                .or_else(|| {
                    (uniform || special.contains(&character)).then_some(CharacterClass::Kanji)
                })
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Export {
    pub font: PathBuf,
    pub composition: PathBuf,
    pub license: LicenseKind,
}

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
) -> Result<Export> {
    let report = preflight(recipe, sources)?;
    let license = report.output_license.ok_or_else(|| {
        let issue = &report.issues[0];
        Error {
            font_id: issue.font_id.clone(),
            ..Error::new(issue.code, &issue.message)
        }
    })?;
    let ordered = order_allocations(allocations)?;
    let identity = match sources {
        [source] => crate::compose_identity::try_build(recipe, source, &ordered)?,
        _ => None,
    };
    let (filename, font) = match identity {
        Some(output) => output,
        None => build_composite(recipe, sources, &ordered)?,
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
    )?;
    Ok(Export {
        font: destination.join(filename),
        composition: destination.join("composition.json"),
        license,
    })
}

fn build_composite(
    recipe: &Recipe,
    sources: &[Source<'_>],
    ordered: &[Allocation],
) -> Result<(&'static str, Vec<u8>)> {
    let faces: BTreeMap<_, _> = recipe
        .font_ids()
        .into_iter()
        .map(|id| {
            let source = sources.iter().find(|source| source.font.id == id).unwrap();
            open_face(source)
                .map(|face| (id, face))
                .map_err(|error| attributed_error(error, id, None))
        })
        .collect::<Result<_>>()?;
    let primary = &faces[recipe.kanji.font.as_str()];
    let units = head_units(primary)?;
    let cff = faces
        .values()
        .any(|font| font.table_data(Tag::new(b"CFF ")).is_some());
    let mut glyphs = vec![copy_glyph(
        primary,
        GlyphId::NOTDEF,
        units,
        None,
        false,
        cff,
    )?];
    let vertical_layout: BTreeMap<_, _> = faces
        .iter()
        .map(|(&id, font)| {
            read_vertical_substitutions(font)
                .map(|layout| (id, layout))
                .map_err(|error| attributed_error(error, id, None))
        })
        .collect::<Result<_>>()?;
    let has_vrt2 = vertical_layout
        .values()
        .any(|layout| layout.0.contains_key(b"vrt2"));
    let mut alternates = Vec::new();
    for allocation in ordered {
        let adjustment = recipe.for_character(allocation.character, allocation.class)?;
        let face = &faces[adjustment.font.as_str()];
        let glyph = face
            .cmap()
            .map_err(read_error)?
            .map_codepoint(allocation.character as u32)
            .filter(|id| *id != GlyphId::NOTDEF)
            .ok_or_else(|| {
                let mut error = Error::new(
                    "composite_glyph_missing",
                    format!(
                        "Face {} has no glyph for U+{:04X}.",
                        adjustment.font, allocation.character as u32
                    ),
                );
                error.font_id = Some(adjustment.font.clone());
                error
            })?;
        let horizontal_id = glyphs.len() as u16;
        let glyph_error =
            |error| attributed_error(error, &adjustment.font, Some(allocation.character));
        glyphs.push(
            copy_glyph(face, glyph, units, Some(adjustment), false, cff).map_err(glyph_error)?,
        );
        let verticals = &vertical_layout[adjustment.font.as_str()];
        let adjustment_needs_variant = adjustment.baseline != 0.0
            || (adjustment.scale_from_center
                && (adjustment.size != 100.0
                    || adjustment.horizontal_scale != 100.0
                    || adjustment.vertical_scale != 100.0));
        let upright = verticals.apply(*b"vert", glyph).map_err(glyph_error)?;
        let mut selected = BTreeMap::<GlyphId, Vec<[u8; 4]>>::new();
        if upright != glyph || adjustment_needs_variant {
            selected.entry(upright).or_default().push(*b"vert");
        }
        if has_vrt2 {
            if !verticals.0.contains_key(b"vrt2") && upright != glyph {
                return Err(glyph_error(unsupported(
                    "This glyph has a vert alternate but no vrt2 counterpart while another source uses vrt2.",
                )));
            }
            let rotated = verticals.apply(*b"vrt2", glyph).map_err(glyph_error)?;
            if rotated != glyph || adjustment_needs_variant {
                selected.entry(rotated).or_default().push(*b"vrt2");
            }
        }
        for (vertical_glyph, features) in selected {
            alternates.push((
                horizontal_id,
                features,
                copy_glyph(face, vertical_glyph, units, Some(adjustment), true, cff)
                    .map_err(glyph_error)?,
            ));
        }
    }

    if glyphs.len() + alternates.len() > usize::from(u16::MAX) {
        return Err(unsupported(
            "Vertical alternates exceed the OpenType glyph count limit.",
        ));
    }
    let mut substitutions = BTreeMap::<[u8; 4], Vec<(u16, u16)>>::new();
    for (normal, features, vertical) in alternates {
        for feature in features {
            substitutions
                .entry(feature)
                .or_default()
                .push((normal, glyphs.len() as u16));
        }
        glyphs.push(vertical);
    }
    let filename = if cff { "font.otf" } else { "font.ttf" };
    let font = build_font(recipe, primary, ordered, glyphs, &substitutions, cff)?;
    Ok((filename, font))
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
    let count = u32::from(font.maxp().map_err(read_error)?.num_glyphs());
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

    let names = font.name().map_err(read_error)?;
    for record in names.name_record() {
        if !matches!(
            record.name_id().to_u16(),
            1 | 3 | 4 | 6 | 16 | 18 | 20 | 21 | 25
        ) {
            continue;
        }
        let name = record
            .string(names.string_data())
            .map_err(read_error)?
            .to_string();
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

fn open_face<'a>(source: &Source<'a>) -> Result<FontRef<'a>> {
    let font = FontRef::from_index(source.bytes, source.font.face).map_err(read_error)?;
    let mut seen = BTreeSet::new();
    for table in font.table_directory().table_records() {
        let tag = table.tag();
        let raw_tag = tag.to_be_bytes();
        let supported = REQUIRED.contains(&raw_tag)
            || matches!(
                &raw_tag,
                b"glyf"
                    | b"loca"
                    | b"CFF "
                    | b"GSUB"
                    | b"vhea"
                    | b"vmtx"
                    | b"VORG"
                    | b"cvt "
                    | b"fpgm"
                    | b"prep"
                    | b"gasp"
                    | b"DSIG"
                    | b"meta"
            );
        if !supported || !seen.insert(raw_tag) {
            return Err(unsupported(format!(
                "Face {} has an unsupported or duplicate {tag} table.",
                source.font.id
            )));
        }
    }
    let true_type = seen.contains(b"glyf") && seen.contains(b"loca");
    if !REQUIRED.iter().all(|tag| seen.contains(tag))
        || true_type == seen.contains(b"CFF ")
        || (seen.contains(b"vhea") != seen.contains(b"vmtx"))
    {
        return Err(unsupported(format!(
            "Face {} has incomplete outline or metric tables.",
            source.font.id
        )));
    }
    let cmap = font.cmap().map_err(read_error)?;
    for encoding in cmap.encoding_records() {
        let subtable = encoding.subtable(cmap.offset_data()).map_err(read_error)?;
        if matches!(subtable, CmapSubtable::Format14(_)) {
            return Err(unsupported(
                "Unicode variation sequence mappings require a different backend.",
            ));
        }
    }
    head_units(&font)?;
    Ok(font)
}

#[derive(Clone, Copy)]
struct Outline {
    bounds: [i16; 4],
    points: u16,
    contours: u16,
}

#[derive(Clone, Copy)]
pub(crate) struct Transform {
    x_scale: f64,
    y_scale: f64,
    x_offset: f64,
    y_offset: f64,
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
    let source_ascender = font.hhea().map_err(read_error)?.ascender().to_i16();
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
    let source_outline = if cff {
        None
    } else {
        Some(expanded_outline(font, id, 0, &mut u32::from(u16::MAX))?)
    };
    let y_max = source_outline.as_ref().map_or_else(
        || -> Result<f64> {
            if font.table_data(Tag::new(b"vmtx")).is_some()
                && font.table_data(Tag::new(b"VORG")).is_none()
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
    let transform = Transform {
        x_scale: em_scale * ratios.0,
        y_scale: em_scale * ratios.1,
        x_offset,
        y_offset,
    };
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

fn source_vertical_metrics(
    font: &FontRef<'_>,
    id: GlyphId,
    source_units: u16,
    source_ascender: i16,
    y_max: f64,
) -> Result<(u16, f64)> {
    let mut advance = source_units;
    let mut origin = f64::from(source_ascender);
    if font.table_data(Tag::new(b"vmtx")).is_some() {
        let vmtx = font.vmtx().map_err(read_error)?;
        advance = vmtx.advance(id).ok_or_else(|| missing_glyph(id))?;
        origin = y_max + f64::from(vmtx.side_bearing(id).ok_or_else(|| missing_glyph(id))?);
    }
    if font.table_data(Tag::new(b"VORG")).is_some() {
        origin = f64::from(font.vorg().map_err(read_error)?.vertical_origin_y(id));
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
    if id.to_u32() >= u32::from(font.maxp().map_err(read_error)?.num_glyphs()) {
        return Err(missing_glyph(id));
    }
    let glyf = font.glyf().map_err(read_error)?;
    let loca = font.loca(None).map_err(read_error)?;
    match loca.get(id, &glyf).ok_or_else(|| missing_glyph(id))? {
        LocaGlyph::Empty => Ok(RawOutline::default()),
        LocaGlyph::Glyph(Glyph::Simple(glyph)) => {
            let ends: Vec<_> = glyph
                .end_pts_of_contours()
                .iter()
                .map(|end| end.get())
                .collect();
            let count = ends.last().map_or(0, |end| usize::from(*end) + 1);
            if ends.windows(2).any(|pair| pair[0] >= pair[1]) {
                return Err(missing_glyph(id));
            }
            let points = glyph
                .points()
                .map(|point| {
                    if point.cubic {
                        return Err(unsupported("This glyph has cubic TrueType points."));
                    }
                    Ok((f64::from(point.x), f64::from(point.y), point.on_curve))
                })
                .collect::<Result<Vec<_>>>()?;
            if points.len() != count {
                return Err(missing_glyph(id));
            }
            let overlap = glyph
                .glyph_data()
                .first()
                .is_some_and(|flags| flags & SimpleGlyphFlags::OVERLAP_SIMPLE.bits() != 0);
            Ok(RawOutline {
                points,
                ends,
                overlap,
            })
        }
        LocaGlyph::Glyph(Glyph::Composite(glyph)) => {
            let mut outline = RawOutline::default();
            let mut complete = false;
            for component in glyph.components() {
                let mut child = expanded_outline(font, component.glyph, depth + 1, remaining)?;
                let t = component.transform;
                let xy = |x, y| {
                    (
                        x * f64::from(t.xx.to_f32()) + y * f64::from(t.xy.to_f32()),
                        x * f64::from(t.yx.to_f32()) + y * f64::from(t.yy.to_f32()),
                    )
                };
                for (x, y, _) in &mut child.points {
                    (*x, *y) = xy(*x, *y);
                }
                let flags = component.flags;
                let (dx, dy) = match component.anchor {
                    Anchor::Offset { x, y } => {
                        let (x, y) = (f64::from(x), f64::from(y));
                        if flags.contains(CompositeGlyphFlags::SCALED_COMPONENT_OFFSET) {
                            xy(x, y)
                        } else {
                            (x, y)
                        }
                    }
                    Anchor::Point { base, component } => {
                        let (x1, y1, _) = *outline
                            .points
                            .get(usize::from(base))
                            .ok_or_else(|| missing_glyph(id))?;
                        let (x2, y2, _) = *child
                            .points
                            .get(usize::from(component))
                            .ok_or_else(|| missing_glyph(id))?;
                        (x1 - x2, y1 - y2)
                    }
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
                outline.overlap |=
                    child.overlap || flags.contains(CompositeGlyphFlags::OVERLAP_COMPOUND);
                complete = !flags.contains(CompositeGlyphFlags::MORE_COMPONENTS);
            }
            if !complete {
                return Err(missing_glyph(id));
            }
            Ok(outline)
        }
    }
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
        flags[0] |= SimpleGlyphFlags::OVERLAP_SIMPLE.bits();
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
    if !(16..=16384).contains(&units) {
        return Err(unsupported("The face has invalid units per em."));
    }
    Ok(units)
}

fn table_bytes<'a>(font: &FontRef<'a>, tag: &[u8; 4]) -> Result<&'a [u8]> {
    let tag = Tag::new(tag);
    font.table_data(tag)
        .map(|data| data.as_bytes())
        .ok_or_else(|| unsupported(format!("Missing or truncated {tag} table.")))
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}

fn read_error(error: read_fonts::ReadError) -> Error {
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

fn read_vertical_substitutions(font: &FontRef<'_>) -> Result<VerticalSubstitutions> {
    let mut sequences = BTreeMap::<[u8; 4], Vec<Vec<Substitution>>>::new();
    if font.table_data(Tag::new(b"GSUB")).is_none() {
        return Ok(VerticalSubstitutions(sequences));
    }
    let bad_gsub = |error| unsupported(format!("Cannot preserve GSUB: {error}"));
    let gsub = font.gsub().map_err(bad_gsub)?;
    if gsub.feature_variations().is_some() {
        return Err(unsupported("Cannot preserve GSUB feature variations."));
    }
    let features = gsub.feature_list().map_err(bad_gsub)?;
    let lookups = gsub.lookup_list().map_err(bad_gsub)?.lookups();
    for record in features.feature_records() {
        let tag = record.feature_tag();
        if !matches!(&tag.to_be_bytes(), b"vert" | b"vrt2") {
            return Err(unsupported(format!("Cannot preserve GSUB feature {tag}.")));
        }
        let feature = record.feature(features.offset_data()).map_err(bad_gsub)?;
        let mut sequence = Vec::new();
        for index in feature.lookup_list_indices() {
            let lookup = lookups.get(usize::from(index.get())).map_err(bad_gsub)?;
            if lookup.lookup_flag().to_bits() != 0 {
                return Err(unsupported("Cannot preserve GSUB lookup flags."));
            }
            let SubstitutionSubtables::Single(tables) = lookup.subtables().map_err(bad_gsub)?
            else {
                return Err(unsupported(
                    "Cannot preserve a non-single vertical GSUB lookup.",
                ));
            };
            let mut rules = BTreeMap::new();
            for table in tables.iter() {
                match table.map_err(bad_gsub)? {
                    SingleSubst::Format1(table) => {
                        for glyph in table.coverage().map_err(bad_gsub)?.iter() {
                            let output = glyph.to_u32() as u16;
                            let output = output.wrapping_add_signed(table.delta_glyph_id());
                            rules
                                .entry(glyph)
                                .or_insert(GlyphId::new(u32::from(output)));
                        }
                    }
                    SingleSubst::Format2(table) => {
                        let coverage = table.coverage().map_err(bad_gsub)?;
                        let outputs = table.substitute_glyph_ids();
                        if coverage.iter().count() != outputs.len() {
                            return Err(unsupported("Invalid GSUB coverage size."));
                        }
                        for (glyph, output) in coverage.iter().zip(outputs) {
                            rules.entry(glyph).or_insert_with(|| output.get().into());
                        }
                    }
                    _ => {
                        return Err(unsupported(
                            "Cannot preserve an extended vertical GSUB format.",
                        ));
                    }
                }
            }
            sequence.push(rules);
        }
        sequences
            .entry(tag.to_be_bytes())
            .or_default()
            .push(sequence);
    }
    Ok(VerticalSubstitutions(sequences))
}

fn vertical_gsub(substitutions: &BTreeMap<[u8; 4], Vec<(u16, u16)>>) -> Result<Vec<u8>> {
    let count = substitutions.len() as u16;
    let mut scripts = words(&[1]);
    scripts.extend(b"DFLT");
    scripts.extend(words(&[8, 4, 0, 0, u16::MAX, count]));
    scripts.extend((0..count).flat_map(u16::to_be_bytes));

    let mut features = words(&[count]);
    for (index, tag) in (0..count).zip(substitutions.keys()) {
        features.extend(tag);
        features.extend((2 + count * 6 + index * 6).to_be_bytes());
    }
    for index in 0..count {
        features.extend(words(&[0, 1, index]));
    }

    let mut lookups = words(&[count]);
    let mut lookup_data = Vec::new();
    for rules in substitutions.values() {
        let offset =
            u16::try_from(2 + usize::from(count) * 2 + lookup_data.len()).map_err(|_| {
                unsupported("The combined vertical GSUB lookups exceed the offset limit.")
            })?;
        lookups.extend(offset.to_be_bytes());
        let size = u16::try_from(rules.len())
            .map_err(|_| unsupported("Too many vertical substitutions."))?;
        let coverage_offset = size
            .checked_mul(2)
            .and_then(|offset| offset.checked_add(6))
            .ok_or_else(|| unsupported("Too many vertical substitutions."))?;
        lookup_data.extend(words(&[1, 0, 1, 8, 2, coverage_offset, size]));
        lookup_data.extend(rules.iter().flat_map(|(_, target)| target.to_be_bytes()));
        lookup_data.extend(words(&[1, size]));
        lookup_data.extend(rules.iter().flat_map(|(source, _)| source.to_be_bytes()));
    }
    lookups.extend(lookup_data);

    let mut table = words(&[
        1,
        0,
        10,
        10 + scripts.len() as u16,
        10 + (scripts.len() + features.len()) as u16,
    ]);
    table.extend(scripts);
    table.extend(features);
    table.extend(lookups);
    Ok(table)
}

fn build_font(
    recipe: &Recipe,
    primary: &FontRef<'_>,
    allocations: &[Allocation],
    glyphs: Vec<CopiedGlyph>,
    substitutions: &BTreeMap<[u8; 4], Vec<(u16, u16)>>,
    cff: bool,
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

    let os2 = os2(primary, allocations, &glyphs, bounds)?;
    let cmap = cmap(allocations);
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
    if !substitutions.is_empty() {
        tables.push((*b"GSUB", vertical_gsub(substitutions)?));
    }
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
    if let Some(input) = primary.table_data(Tag::new(b"vhea")) {
        let source = input
            .as_bytes()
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
    allocations: &[Allocation],
    glyphs: &[CopiedGlyph],
    bounds: [i16; 4],
) -> Result<Vec<u8>> {
    let input = table_bytes(primary, b"OS/2")?;
    let mut result = input
        .get(..78)
        .ok_or_else(|| unsupported("Incomplete OS/2 table."))?
        .to_vec();
    set_word(&mut result, 0, 0);
    let advances: u32 = glyphs
        .iter()
        .skip(1)
        .take(allocations.len())
        .map(|glyph| u32::from(glyph.advance))
        .sum();
    let average = advances / allocations.len() as u32;
    set_word(&mut result, 2, average.min(i16::MAX as u32) as u16);
    set_word(&mut result, 4, 400);
    set_word(&mut result, 6, 5);
    result[30..58].fill(0);
    result[58..62].copy_from_slice(b"KTAV");
    set_word(&mut result, 62, 0x40);
    let first = (allocations[0].character as u32).min(u16::MAX as u32) as u16;
    let last = (allocations[allocations.len() - 1].character as u32).min(u16::MAX as u32) as u16;
    set_word(&mut result, 64, first);
    set_word(&mut result, 66, last);
    let ascent = u16::from_be_bytes([result[74], result[75]]).max(bounds[3].max(0) as u16);
    let descent = u16::from_be_bytes([result[76], result[77]]).max(bounds[1].min(0).unsigned_abs());
    set_word(&mut result, 74, ascent);
    set_word(&mut result, 76, descent);
    Ok(result)
}

fn cmap(allocations: &[Allocation]) -> Vec<u8> {
    // Share a full-Unicode format 12 subtable between Unicode and Windows.
    let mut bytes = words(&[0, 2, 0, 4, 0, 20, 3, 10, 0, 20, 12, 0]);
    bytes.extend((16 + allocations.len() as u32 * 12).to_be_bytes());
    bytes.extend(0u32.to_be_bytes());
    bytes.extend((allocations.len() as u32).to_be_bytes());
    for (i, allocation) in allocations.iter().enumerate() {
        let character = allocation.character as u32;
        bytes.extend(character.to_be_bytes());
        bytes.extend(character.to_be_bytes());
        bytes.extend((i as u32 + 1).to_be_bytes());
    }
    bytes
}

fn postscript_name(family: &str) -> String {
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

fn checksum(data: &[u8]) -> u32 {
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
    recipe: &'a Recipe,
    allocations: &'a [Allocation],
    font_sha256: String,
    preflight: PreflightReport,
    notices: BTreeMap<String, PathBuf>,
}

fn publish(
    destination: &Path,
    filename: &str,
    bytes: &[u8],
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    mut report: PreflightReport,
) -> Result<()> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = tempfile::Builder::new()
        .prefix(".ktav-compose-")
        .tempdir_in(parent)?;
    let folder = staging.path();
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
    let composition = Composition {
        recipe,
        allocations,
        font_sha256: crate::sha256(bytes),
        preflight: report,
        notices,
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
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, staging, CWD, destination, RenameFlags::NOREPLACE).map_err(|error| {
        if error == rustix::io::Errno::EXIST {
            Error {
                path: Some(destination.to_owned()),
                ..Error::new(
                    "destination_exists",
                    "The composite destination already exists.",
                )
            }
        } else {
            Error::from(std::io::Error::from(error))
        }
    })
}
