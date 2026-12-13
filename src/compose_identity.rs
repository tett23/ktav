//! Keeps the glyph graph of a complete, unadjusted static face.

use crate::compose::{Recipe, Source};
use crate::compose_ttf::{Allocation, sfnt, validate_fftm};
use crate::font_data::{
    Face as FontRef, FontError, GlyphId, NameEncoding, Names, Subtable, tag_text,
};
use crate::{Error, Result, sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn try_build(
    recipe: &Recipe,
    source: &Source<'_>,
    allocations: &[Allocation],
) -> Result<Option<(&'static str, Vec<u8>)>> {
    if ![
        &recipe.kanji,
        &recipe.kana,
        &recipe.fullwidth_punctuation,
        &recipe.fullwidth_symbols,
        &recipe.halfwidth_latin,
        &recipe.halfwidth_digits,
    ]
    .into_iter()
    .chain(&recipe.emoji)
    .chain(&recipe.special)
    .all(|entry| {
        entry.font == source.font.id
            && entry.size == 100.0
            && entry.baseline == 0.0
            && entry.horizontal_scale == 100.0
            && entry.vertical_scale == 100.0
            && !entry.scale_from_center
    }) {
        return Ok(None);
    }

    let font = FontRef::from_index(source.bytes, source.font.face).map_err(read_error)?;
    let mut tables = BTreeMap::new();
    for record in font.records() {
        let tag = tag_text(&record.tag.0);
        let Some(data) = font.table_data(&record.tag.0) else {
            return Err(unsupported(format!("The {tag} table is truncated.")));
        };
        if tables.insert(record.tag.0, data).is_some() {
            return Err(unsupported(format!(
                "The {tag} table occurs more than once."
            )));
        }
    }
    if [
        b"fvar", b"gvar", b"avar", b"cvar", b"HVAR", b"VVAR", b"MVAR", b"CFF2", b"VARC", b"COLR",
        b"CPAL", b"SVG ", b"sbix", b"CBDT", b"CBLC", b"EBDT", b"EBLC", b"EBSC", b"bdat", b"bloc",
    ]
    .into_iter()
    .any(|tag| tables.contains_key(tag))
    {
        return Ok(None);
    }
    let head = font.head().map_err(read_error)?;
    if !(16..=16_384).contains(&head.units_per_em()) {
        return Err(unsupported("The face has invalid units per em."));
    }
    font.os2().map_err(read_error)?;
    font.post().map_err(read_error)?;
    let glyph_count = font.num_glyphs().map_err(read_error)? as usize;
    font.hmtx().map_err(read_error)?;
    if tables.contains_key(b"vhea") || tables.contains_key(b"vmtx") {
        font.vmtx().map_err(read_error)?;
    }
    let version = font.sfnt_version().to_be_bytes();
    let filename =
        if version == *b"OTTO" && !tables.contains_key(b"glyf") && !tables.contains_key(b"loca") {
            // Displayed CFF names come from the OpenType name table. Keep out
            // reserved-name cases where an embedded CFF name also needs review.
            if source
                .reserved_font_names
                .is_some_and(|names| !names.is_empty())
            {
                return Ok(None);
            }
            let cff = font.cff(head.units_per_em()).map_err(unsupported)?;
            if cff.num_glyphs() != glyph_count as u32 {
                return Err(unsupported("The CFF glyph count differs from maxp."));
            }
            "font.otf"
        } else if version == [0, 1, 0, 0]
            && tables.contains_key(b"glyf")
            && tables.contains_key(b"loca")
            && !tables.contains_key(b"CFF ")
        {
            let loca = font.glyf().map_err(read_error)?;
            if loca.len() != glyph_count
                || !loca.all_offsets_are_ascending()
                || loca
                    .offset(glyph_count)
                    .is_none_or(|offset| offset as usize > tables[b"glyf"].len())
            {
                return Err(unsupported("The TrueType glyph locations are invalid."));
            }
            "font.ttf"
        } else {
            return Ok(None);
        };
    if !covers_full_unicode(&font, allocations)? {
        return Ok(None);
    }

    let names = rename(&font.name().map_err(read_error)?, recipe, source)?;
    let adjustment = 8..12;
    tables.remove(b"DSIG");
    if let Some(data) = tables.remove(b"FFTM") {
        validate_fftm(Some(data))?;
    }
    let mut output = Vec::with_capacity(tables.len());
    for (tag, data) in tables {
        let data = match &tag {
            b"name" => continue,
            b"head" => {
                let mut data = data.to_vec();
                data.get_mut(adjustment.clone())
                    .ok_or_else(|| unsupported("Incomplete head table."))?
                    .fill(0);
                data
            }
            _ => data.to_vec(),
        };
        output.push((tag, data));
    }
    output.push((*b"name", names));
    let output = sfnt(version, output)?;
    Ok(Some((filename, output)))
}

fn covers_full_unicode(font: &FontRef<'_>, allocations: &[Allocation]) -> Result<bool> {
    Ok(unicode_characters(font)?.is_some_and(|mapped| {
        !mapped.is_empty()
            && mapped.len() == allocations.len()
            && mapped
                .into_iter()
                .eq(allocations.iter().map(|item| item.character))
    }))
}

pub(crate) fn unicode_characters(font: &FontRef<'_>) -> Result<Option<BTreeSet<char>>> {
    let cmap = font.cmap().map_err(read_error)?;
    let glyph_count = font.num_glyphs().map_err(read_error)?;
    let max_char = u32::from(char::MAX);
    let mut mapped = BTreeSet::new();
    let mut seen_subtables = BTreeSet::new();
    for record in cmap.records() {
        let unicode = record.platform_id == 0
            || (record.platform_id == 3 && matches!(record.encoding_id, 1 | 10));
        if !seen_subtables.insert((unicode, (record.offset != 0).then_some(record.offset))) {
            continue;
        }
        let subtable = record.subtable().map_err(read_error)?;
        if !valid_cmap_references(&subtable, glyph_count, max_char)? {
            return Ok(None);
        }
        if unicode {
            mapped.extend(
                subtable
                    .pairs(max_char, u32::MAX)
                    .filter(|&(_, id)| id != GlyphId::NOTDEF)
                    .filter_map(|(codepoint, _)| char::from_u32(codepoint)),
            );
        }
    }
    Ok(Some(mapped))
}

fn valid_cmap_references(table: &Subtable<'_>, glyph_count: u32, max_char: u32) -> Result<bool> {
    let valid_range = |first, last| first <= last && last <= max_char;
    let valid = match table.format() {
        12 => table.groups().all(|(begin, end, glyph)| {
            valid_range(begin, end)
                && glyph
                    .checked_add(end.wrapping_sub(begin))
                    .is_some_and(|id| id < glyph_count)
        }),
        13 => table
            .groups()
            .all(|(begin, end, glyph)| valid_range(begin, end) && glyph < glyph_count),
        14 => {
            if table
                .variation_selectors()
                .map_err(read_error)?
                .iter()
                .flat_map(|selector| selector.mappings.iter().flatten())
                .any(|&(_, glyph)| glyph >= glyph_count)
            {
                return Err(unsupported(
                    "A Unicode variation sequence refers to an absent glyph.",
                ));
            }
            true
        }
        0 | 4 | 6 | 10 => table
            .pairs(max_char, u32::MAX)
            .all(|(character, id)| character <= max_char && id.to_u32() < glyph_count),
        _ => return Ok(false),
    };
    if !valid {
        return Err(unsupported(
            "The cmap refers to an absent glyph or an out-of-range code point.",
        ));
    }
    Ok(true)
}

fn rename(input: &Names<'_>, recipe: &Recipe, source: &Source<'_>) -> Result<Vec<u8>> {
    if !matches!(input.version(), 0 | 1) {
        return Err(unsupported("Unknown name table version."));
    }
    let family = &recipe.family;
    let style = source.font.style.trim();
    let full = if style.is_empty() || style.eq_ignore_ascii_case("regular") {
        family.to_owned()
    } else {
        format!("{family} {style}")
    };
    let stem: String = full
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == ' ' || *ch == '-')
        .map(|ch| if ch == ' ' { '-' } else { ch })
        .take(48)
        .collect();
    let hash = sha256(full.as_bytes());
    let stem = stem.trim_matches('-');
    let postscript = if stem.is_empty() {
        format!("Ktav-{}", &hash[..12])
    } else {
        format!("{stem}-{}", &hash[..12])
    };
    let unique = format!("{};{postscript}", &source.font.sha256[..12]);
    let replacements: BTreeMap<_, &str> = BTreeMap::from([
        (1, family.as_str()),
        (3, &unique),
        (4, &full),
        (6, &postscript),
        (16, family),
        (18, &full),
        (20, &postscript),
        (21, family),
        (25, &postscript),
    ]);
    validate_names(&replacements, source)?;

    let raw = input.storage();
    let mut rows = BTreeMap::new();
    for record in input.records() {
        let platform = record.platform_id;
        let encoding = record.encoding_id;
        let language = record.language_id;
        let id = record.name_id;
        let bytes = if let Some(value) = replacements.get(&id) {
            match NameEncoding::new(platform, encoding) {
                NameEncoding::Utf16Be => utf16(value),
                NameEncoding::MacRoman if value.is_ascii() => value.as_bytes().to_vec(),
                _ => continue,
            }
        } else {
            read_string(raw, usize::from(record.offset), record.length)?.to_vec()
        };
        if rows
            .insert([platform, encoding, language, id], bytes)
            .is_some()
        {
            return Err(unsupported("Duplicate name record."));
        }
    }
    for id in [1, 3, 4, 6] {
        rows.entry([3, 1, 0x0409, id])
            .or_insert_with(|| utf16(replacements[&id]));
    }
    rows.entry([3, 1, 0x0409, 2])
        .or_insert_with(|| utf16(if style.is_empty() { "Regular" } else { style }));

    let lang_tags: Vec<_> = input.lang_tags().collect();
    let language_bytes = if input.version() == 1 {
        2 + lang_tags.len() * 4
    } else {
        0
    };
    let rows_len = short(rows.len())?;
    let mut output = words(&[
        input.version(),
        rows_len,
        short(6 + rows.len() * 12 + language_bytes)?,
    ]);
    let mut strings = Vec::new();
    let mut offsets = BTreeMap::new();
    for (key, bytes) in rows {
        output.extend(words(&key));
        store_string(&mut output, &mut strings, &mut offsets, &bytes)?;
    }
    if input.version() == 1 {
        output.extend(short(lang_tags.len())?.to_be_bytes());
        for record in lang_tags {
            let bytes = read_string(raw, usize::from(record.offset), record.length)?;
            store_string(&mut output, &mut strings, &mut offsets, bytes)?;
        }
    }
    output.extend(strings);
    Ok(output)
}

fn validate_names(replacements: &BTreeMap<u16, &str>, source: &Source<'_>) -> Result<()> {
    let names = source.reserved_font_names.unwrap_or_default();
    for value in replacements.values() {
        if value.chars().any(|ch| ch.is_control()) {
            return Err(unsupported(
                "A derived font name contains a control character.",
            ));
        }
        let folded = value.to_lowercase();
        if names.iter().any(|reserved| {
            let reserved = reserved.to_lowercase();
            reserved
                .split(|ch: char| !ch.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .any(|word| {
                    folded
                        .split(|ch: char| !ch.is_alphanumeric())
                        .any(|part| part == word)
                })
        }) {
            return Err(Error::new(
                "reserved_font_name",
                "A derived OpenType name uses a Reserved Font Name.",
            ));
        }
    }
    Ok(())
}

pub(crate) fn read_string(data: &[u8], offset: usize, len: u16) -> Result<&[u8]> {
    data.get(offset..offset + usize::from(len))
        .ok_or_else(|| unsupported("A name string is truncated."))
}

fn store_string(
    records: &mut Vec<u8>,
    storage: &mut Vec<u8>,
    offsets: &mut BTreeMap<Vec<u8>, u16>,
    string: &[u8],
) -> Result<()> {
    let offset = if let Some(&offset) = offsets.get(string) {
        offset
    } else {
        let offset = short(storage.len())?;
        storage.extend_from_slice(string);
        offsets.insert(string.to_vec(), offset);
        offset
    };
    records.extend(words(&[short(string.len())?, offset]));
    Ok(())
}

fn short(value: usize) -> Result<u16> {
    u16::try_from(value).map_err(|_| unsupported("Derived name table exceeds its 16-bit limits."))
}

fn utf16(value: &str) -> Vec<u8> {
    value.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|word| word.to_be_bytes()).collect()
}

fn read_error(error: FontError) -> Error {
    unsupported(error.to_string())
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}
