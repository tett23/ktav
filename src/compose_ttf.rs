//! Restricted TrueType backend for compositions with explicitly classified characters.
//! InDesign character classification and general OpenType layout are outside this API.

use crate::compose::{CharacterClass, PreflightReport, Recipe, Source, preflight};
use crate::{Error, LicenseKind, Result};
use read_fonts::{
    FontRef, TableProvider,
    tables::{
        cmap::CmapSubtable,
        glyf::{Glyph, SimpleGlyph, SimpleGlyphFlags},
        loca::LocaGlyph,
    },
    types::{GlyphId, Tag},
};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Allocation {
    pub character: char,
    pub class: CharacterClass,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Export {
    pub font: PathBuf,
    pub composition: PathBuf,
    pub license: LicenseKind,
}

const TAGS: [[u8; 4]; 10] = [
    *b"OS/2", *b"cmap", *b"glyf", *b"head", *b"hhea", *b"hmtx", *b"loca", *b"maxp", *b"name",
    *b"post",
];

/// Exports `font.ttf`, provenance and verified source notices into a new directory.
/// Accepts static, unhinted, simple glyf outlines. Coordinates and horizontal
/// metrics are rescaled to the kanji face's em, with ties rounded away from zero.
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
    let faces: BTreeMap<_, _> = recipe
        .font_ids()
        .into_iter()
        .map(|id| {
            let source = sources.iter().find(|source| source.font.id == id).unwrap();
            open_face(source).map(|face| (id, face))
        })
        .collect::<Result<_>>()?;
    let primary = &faces[recipe.kanji.font.as_str()];
    let units = head_units(primary)?;
    let mut glyphs = vec![copy_glyph(primary, GlyphId::NOTDEF, units)?];
    for allocation in &ordered {
        let adjustment = recipe.for_character(allocation.character, allocation.class)?;
        if adjustment.size != 100.0
            || adjustment.baseline != 0.0
            || adjustment.horizontal_scale != 100.0
            || adjustment.vertical_scale != 100.0
            || adjustment.scale_from_center
        {
            return Err(unsupported(
                "The TrueType backend only supports identity adjustments.",
            ));
        }
        let face = &faces[adjustment.font.as_str()];
        let glyph = face
            .cmap()
            .map_err(read_error)?
            .map_codepoint(allocation.character as u32)
            .filter(|id| *id != GlyphId::NOTDEF)
            .ok_or_else(|| {
                Error::new(
                    "composite_glyph_missing",
                    format!(
                        "Face {} has no glyph for U+{:04X}.",
                        adjustment.font, allocation.character as u32
                    ),
                )
            })?;
        glyphs.push(copy_glyph(face, glyph, units)?);
    }

    let font = build_font(recipe, primary, &ordered, &glyphs)?;
    publish(destination, &font, recipe, sources, &ordered, report)?;
    Ok(Export {
        font: destination.join("font.ttf"),
        composition: destination.join("composition.json"),
        license,
    })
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
        if !TAGS.contains(&raw_tag) || !seen.insert(raw_tag) {
            return Err(unsupported(format!(
                "Face {} has an unsupported or duplicate {tag} table.",
                source.font.id
            )));
        }
    }
    if seen.len() != TAGS.len() {
        return Err(unsupported(format!(
            "Face {} lacks the required TrueType tables.",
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
    let post = table_bytes(&font, b"post")?;
    if !post.starts_with(&[0, 3, 0, 0]) {
        return Err(unsupported(
            "The TrueType backend requires post format 3.0.",
        ));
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

struct CopiedGlyph<'a> {
    data: Cow<'a, [u8]>,
    advance: u16,
    side_bearing: i16,
    outline: Option<Outline>,
}

fn copy_glyph<'a>(font: &FontRef<'a>, id: GlyphId, target_units: u16) -> Result<CopiedGlyph<'a>> {
    let missing = || {
        unsupported(format!(
            "Glyph {} has incomplete TrueType data.",
            id.to_u32()
        ))
    };
    let loca = font.loca(None).map_err(read_error)?;
    if id.to_u32() >= u32::from(font.maxp().map_err(read_error)?.num_glyphs()) {
        return Err(missing());
    }
    let glyf = font.glyf().map_err(read_error)?;
    let hmtx = font.hmtx().map_err(read_error)?;
    let source_units = head_units(font)?;
    let scale = |value: i32| scale_font_units(value, source_units, target_units);
    let advance = u16::try_from(scale(i32::from(hmtx.advance(id).ok_or_else(missing)?)))
        .map_err(|_| unsupported("Normalized advance exceeds the TrueType range."))?;
    let side_bearing = i16::try_from(scale(i32::from(hmtx.side_bearing(id).ok_or_else(missing)?)))
        .map_err(|_| unsupported("Normalized side bearings exceed the TrueType range."))?;
    let glyph_index = id.to_u32() as usize;
    let start = loca.get_raw(glyph_index).ok_or_else(missing)? as usize;
    let end = loca.get_raw(glyph_index + 1).ok_or_else(missing)? as usize;
    let data = table_bytes(font, b"glyf")?
        .get(start..end)
        .ok_or_else(missing)?;
    let mut data = Cow::Borrowed(data);
    let outline = match loca.get(id, &glyf).ok_or_else(missing)? {
        LocaGlyph::Empty => None,
        LocaGlyph::Glyph(Glyph::Composite(_)) => {
            return Err(unsupported(
                "A selected glyph uses composite TrueType outlines.",
            ));
        }
        LocaGlyph::Glyph(Glyph::Simple(glyph)) => {
            if glyph.instruction_length() != 0 {
                return Err(unsupported(
                    "A selected glyph uses TrueType hint instructions.",
                ));
            }
            let count = glyph
                .end_pts_of_contours()
                .last()
                .map_or(0, |end| u32::from(end.get()) + 1);
            if glyph.points().count() != count as usize {
                return Err(missing());
            }
            let mut outline = Outline {
                bounds: [glyph.x_min(), glyph.y_min(), glyph.x_max(), glyph.y_max()],
                points: u16::try_from(count).map_err(|_| missing())?,
                contours: glyph.number_of_contours() as u16,
            };
            if source_units != target_units {
                let (converted, bounds) = normalize_outline(&glyph, scale)?;
                data = Cow::Owned(converted);
                outline.bounds = bounds;
            }
            Some(outline)
        }
    };
    Ok(CopiedGlyph {
        data,
        advance,
        side_bearing,
        outline,
    })
}

fn scale_font_units(value: i32, source_units: u16, target_units: u16) -> i32 {
    let numerator = value.abs() * i32::from(target_units);
    let denominator = i32::from(source_units);
    value.signum() * ((numerator + denominator / 2) / denominator)
}

fn normalize_outline(
    glyph: &SimpleGlyph<'_>,
    scale: impl Fn(i32) -> i32,
) -> Result<(Vec<u8>, [i16; 4])> {
    let ends = glyph.end_pts_of_contours();
    if ends.windows(2).any(|pair| pair[0].get() >= pair[1].get()) {
        return Err(unsupported("Glyph contour endpoints are out of order."));
    }
    let mut flags = Vec::new();
    let mut x_deltas = Vec::new();
    let mut y_deltas = Vec::new();
    let mut bounds = None;
    let mut previous_x = 0i16;
    let mut previous_y = 0i16;
    for point in glyph.points() {
        if point.cubic {
            return Err(unsupported("This glyph has cubic TrueType points."));
        }
        let overflow = |_| unsupported("Normalized coordinates exceed the TrueType range.");
        let x = i16::try_from(scale(i32::from(point.x))).map_err(overflow)?;
        let y = i16::try_from(scale(i32::from(point.y))).map_err(overflow)?;
        let dx = x
            .checked_sub(previous_x)
            .ok_or_else(|| unsupported("Normalized x delta exceeds the TrueType range."))?;
        let dy = y
            .checked_sub(previous_y)
            .ok_or_else(|| unsupported("Normalized y delta exceeds the TrueType range."))?;
        // With only the on-curve bit, x and y are signed 16-bit deltas.
        flags.push(u8::from(point.on_curve));
        x_deltas.extend(dx.to_be_bytes());
        y_deltas.extend(dy.to_be_bytes());
        let [xmin, ymin, xmax, ymax] = bounds.unwrap_or([x, y, x, y]);
        bounds = Some([xmin.min(x), ymin.min(y), xmax.max(x), ymax.max(y)]);
        previous_x = x;
        previous_y = y;
    }
    if let (Some(first), Some(source)) = (flags.first_mut(), glyph.glyph_data().first()) {
        *first |= source & SimpleGlyphFlags::OVERLAP_SIMPLE.bits();
    }
    let bounds = bounds.unwrap_or_default();
    let mut data = glyph.number_of_contours().to_be_bytes().to_vec();
    data.extend(bounds.into_iter().flat_map(i16::to_be_bytes));
    data.extend(ends.iter().flat_map(|end| end.get().to_be_bytes()));
    data.extend(0u16.to_be_bytes()); // No hint instructions.
    data.extend(flags);
    data.extend(x_deltas);
    data.extend(y_deltas);
    Ok((data, bounds))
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

fn build_font(
    recipe: &Recipe,
    primary: &FontRef<'_>,
    allocations: &[Allocation],
    glyphs: &[CopiedGlyph<'_>],
) -> Result<Vec<u8>> {
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();
    let mut bounds = None;
    let mut horizontal = None;
    let mut max_points = 0;
    let mut max_contours = 0;
    for glyph in glyphs {
        loca.extend(safe_offset(glyf.len())?.to_be_bytes());
        glyf.extend_from_slice(&glyph.data);
        glyf.resize(glyf.len().next_multiple_of(2), 0);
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
    set_word(&mut head, 50, 1);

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

    let mut maxp = vec![0; 32];
    set_word(&mut maxp, 0, 1);
    set_word(&mut maxp, 4, glyphs.len() as u16);
    set_word(&mut maxp, 6, max_points);
    set_word(&mut maxp, 8, max_contours);
    set_word(&mut maxp, 14, 1);

    let os2 = os2(primary, allocations, glyphs, bounds)?;
    let cmap = cmap(allocations);
    let name = name(&recipe.family)?;
    let mut post = vec![0; 32];
    set_word(&mut post, 0, 3);
    let primary_post = table_bytes(primary, b"post")?;
    post[8..12].copy_from_slice(
        primary_post
            .get(8..12)
            .ok_or_else(|| unsupported("Incomplete post table."))?,
    );
    sfnt([os2, cmap, glyf, head, hhea, hmtx, loca, maxp, name, post])
}

fn os2(
    primary: &FontRef<'_>,
    allocations: &[Allocation],
    glyphs: &[CopiedGlyph<'_>],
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

fn name(family: &str) -> Result<Vec<u8>> {
    if family.len() > 55
        || !family
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b' '))
        || !family.bytes().any(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(unsupported(
            "Use an ASCII family name of up to 55 letters, digits, spaces or hyphens.",
        ));
    }
    let postscript = format!("{}-Regular", family.replace(' ', "-"));
    let full = format!("{family} Regular");
    let names = [
        (1, family),
        (2, "Regular"),
        (3, postscript.as_str()),
        (4, full.as_str()),
        (5, "Version 1.000"),
        (6, postscript.as_str()),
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

fn sfnt(tables: [Vec<u8>; 10]) -> Result<Vec<u8>> {
    let mut bytes = words(&[1, 0, 10, 128, 3, 32]);
    let mut offset = 12 + TAGS.len() * 16;
    let mut head = 0;
    for (tag, data) in TAGS.iter().zip(&tables) {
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
    for data in tables {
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
    fs::write(folder.join("font.ttf"), bytes)?;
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
