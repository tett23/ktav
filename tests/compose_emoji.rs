//! ADR 0031: the emoji class, Unicode variation sequences and sequence
//! substitutions of composite fonts. Every face is assembled in the test.

use ktav_fonts::tempfile;
#[path = "support/adr0040_export.rs"]
mod adr0040_export;
use adr0040_export::export;
#[path = "support/color_faces.rs"]
mod color_faces;
use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    compose::{CharacterClass, Recipe, Source, SourceDocument},
    compose_ttf::{Allocation, allocate},
    sha256,
};
#[path = "support/sofel_reader.rs"]
mod sofel_reader;
use sofel_reader::{
    Cmap, FontRef, Glyph, GlyphId, MapVariant, coverages, covered,
    sofel::{
        self,
        gsub::SubstSubtable,
        layout::{ChainedSequenceContext, Coverage},
    },
    subtable_format, subtables,
};
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// Face assembly

fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn u24(value: u32) -> [u8; 3] {
    let bytes = value.to_be_bytes();
    [bytes[1], bytes[2], bytes[3]]
}

/// A default `FE0F`/`FE0E` record list and the non-default mappings of one selector.
#[derive(Clone)]
struct Uvs {
    selector: u32,
    defaults: Vec<u32>,
    mapped: Vec<(u32, u16)>,
}

#[derive(Clone)]
struct Face {
    /// The x extent of each glyph outline; 0 is an empty glyph. Glyph 0 is `.notdef`.
    widths: Vec<u16>,
    cmap: Vec<(u32, u16)>,
    uvs: Vec<Uvs>,
    gsub: Option<Vec<u8>>,
}

impl Face {
    fn new(widths: Vec<u16>, cmap: &[(u32, u16)]) -> Self {
        Self {
            widths,
            cmap: cmap.to_vec(),
            uvs: Vec::new(),
            gsub: None,
        }
    }

    fn with_gsub(mut self, gsub: Vec<u8>) -> Self {
        self.gsub = Some(gsub);
        self
    }

    fn with_uvs(mut self, uvs: Uvs) -> Self {
        self.uvs.push(uvs);
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let count = self.widths.len() as u16;
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for &width in &self.widths {
            loca.extend((glyf.len() as u32).to_be_bytes());
            if width > 0 {
                glyf.extend(words(&[1, 0, 0, width, 200, 2, 0]));
                glyf.extend([0x31, 0x20, 1]);
                glyf.extend(words(&[width, 0u16.wrapping_sub(width), 200]));
                glyf.resize(glyf.len().next_multiple_of(2), 0);
            }
        }
        loca.extend((glyf.len() as u32).to_be_bytes());
        let mut head = words(&[
            1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 1, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1000, 200, 0,
            8, 2, 1, 0,
        ]);
        head[20..28].copy_from_slice(&2_084_000_000u64.to_be_bytes());
        let hhea = words(&[
            1, 0, 800, 0xFF38, 0, 1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, count,
        ]);
        let hmtx = (0..count).flat_map(|_| words(&[1000, 0])).collect();
        let mut maxp = words(&[1, 0, count, 3, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        maxp.truncate(32);
        let mut os2 = vec![0; 78];
        os2[4..8].copy_from_slice(&words(&[400, 5]));
        os2[62..78].copy_from_slice(&words(&[0x40, 0x20, 0xFFFF, 800, 0xFF38, 0, 800, 200]));
        let mut tables = vec![
            (*b"OS/2", os2),
            (*b"cmap", self.cmap_table()),
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"maxp", maxp),
            (*b"name", words(&[0, 0, 6])),
            (
                *b"post",
                words(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            ),
        ];
        if let Some(gsub) = &self.gsub {
            tables.push((*b"GSUB", gsub.clone()));
        }
        pack(tables)
    }

    fn cmap_table(&self) -> Vec<u8> {
        let mut mapping = self.cmap.clone();
        mapping.sort();
        let mut f12 = words(&[12, 0]);
        f12.extend((16 + 12 * mapping.len() as u32).to_be_bytes());
        f12.extend(0u32.to_be_bytes());
        f12.extend((mapping.len() as u32).to_be_bytes());
        for (character, glyph) in mapping {
            f12.extend(character.to_be_bytes());
            f12.extend(character.to_be_bytes());
            f12.extend(u32::from(glyph).to_be_bytes());
        }
        if self.uvs.is_empty() {
            let mut table = words(&[0, 1, 3, 10, 0, 12]);
            table.extend(f12);
            return table;
        }
        let mut header = Vec::new();
        let mut body = Vec::new();
        let base = 10 + 11 * self.uvs.len();
        for uvs in &self.uvs {
            header.extend(u24(uvs.selector));
            if uvs.defaults.is_empty() {
                header.extend(0u32.to_be_bytes());
            } else {
                header.extend(((base + body.len()) as u32).to_be_bytes());
                body.extend((uvs.defaults.len() as u32).to_be_bytes());
                for &value in &uvs.defaults {
                    body.extend(u24(value));
                    body.push(0);
                }
            }
            if uvs.mapped.is_empty() {
                header.extend(0u32.to_be_bytes());
            } else {
                header.extend(((base + body.len()) as u32).to_be_bytes());
                body.extend((uvs.mapped.len() as u32).to_be_bytes());
                for &(value, glyph) in &uvs.mapped {
                    body.extend(u24(value));
                    body.extend(glyph.to_be_bytes());
                }
            }
        }
        let mut f14 = words(&[14]);
        f14.extend(((base + body.len()) as u32).to_be_bytes());
        f14.extend((self.uvs.len() as u32).to_be_bytes());
        f14.extend(header);
        f14.extend(body);
        let mut table = words(&[0, 2, 0, 5, 0, 20, 3, 10]);
        table.extend((20 + f14.len().next_multiple_of(2) as u32).to_be_bytes());
        table.extend(f14);
        table.resize(table.len().next_multiple_of(2), 0);
        table.extend(f12);
        table
    }
}

fn pack(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let selector = count.ilog2() as u16;
    let search = (1u16 << selector) * 16;
    let mut bytes = words(&[1, 0, count, search, selector, count * 16 - search]);
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        bytes.extend(tag);
        bytes.extend(0u32.to_be_bytes());
        bytes.extend((offset as u32).to_be_bytes());
        bytes.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    bytes
}

// ---------------------------------------------------------------------------
// GSUB assembly

struct Lookup {
    kind: u16,
    flag: u16,
    subtables: Vec<Vec<u8>>,
}

fn lookup(kind: u16, subtables: Vec<Vec<u8>>) -> Lookup {
    Lookup {
        kind,
        flag: 0,
        subtables,
    }
}

fn gsub(features: &[([u8; 4], Vec<u16>)], lookups: &[Lookup], variations: bool) -> Vec<u8> {
    let feature_count = features.len() as u16;
    let mut scripts = words(&[1]);
    scripts.extend(b"DFLT");
    scripts.extend(words(&[8, 4, 0, 0, 0xFFFF, feature_count]));
    scripts.extend(words(&(0..feature_count).collect::<Vec<_>>()));
    let mut feature_list = words(&[feature_count]);
    let mut feature_tables = Vec::new();
    let base = 2 + 6 * features.len();
    for (tag, indices) in features {
        feature_list.extend(tag);
        feature_list.extend(((base + feature_tables.len()) as u16).to_be_bytes());
        feature_tables.extend(words(&[0, indices.len() as u16]));
        feature_tables.extend(words(indices));
    }
    feature_list.extend(feature_tables);
    let mut lookup_list = words(&[lookups.len() as u16]);
    let mut lookup_tables = Vec::new();
    let base = 2 + 2 * lookups.len();
    for lookup in lookups {
        lookup_list.extend(((base + lookup_tables.len()) as u16).to_be_bytes());
        let mut table = words(&[lookup.kind, lookup.flag, lookup.subtables.len() as u16]);
        let mut data = Vec::new();
        let start = 6 + 2 * lookup.subtables.len();
        for subtable in &lookup.subtables {
            table.extend(((start + data.len()) as u16).to_be_bytes());
            data.extend(subtable);
            data.resize(data.len().next_multiple_of(2), 0);
        }
        table.extend(data);
        lookup_tables.extend(table);
    }
    lookup_list.extend(lookup_tables);
    let header_len = if variations { 14 } else { 10 };
    let mut table = words(&[1, u16::from(variations)]);
    table.extend(words(&[
        header_len,
        header_len + scripts.len() as u16,
        header_len + (scripts.len() + feature_list.len()) as u16,
    ]));
    let variation_offset =
        usize::from(header_len) + scripts.len() + feature_list.len() + lookup_list.len();
    if variations {
        table.extend((variation_offset as u32).to_be_bytes());
    }
    table.extend(scripts);
    table.extend(feature_list);
    table.extend(lookup_list);
    if variations {
        table.extend(words(&[1, 0, 0, 0]));
    }
    table
}

fn coverage(glyphs: &[u16]) -> Vec<u8> {
    let mut sorted = glyphs.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut table = words(&[1, sorted.len() as u16]);
    table.extend(words(&sorted));
    table
}

fn single(rules: &[(u16, u16)]) -> Vec<u8> {
    let mut rules = rules.to_vec();
    rules.sort();
    let mut table = words(&[2, 6 + 2 * rules.len() as u16, rules.len() as u16]);
    table.extend(rules.iter().flat_map(|(_, to)| to.to_be_bytes()));
    table.extend(coverage(
        &rules.iter().map(|(from, _)| *from).collect::<Vec<_>>(),
    ));
    table
}

fn multiple(rules: &[(u16, Vec<u16>)]) -> Vec<u8> {
    let mut rules = rules.to_vec();
    rules.sort();
    let cover = coverage(&rules.iter().map(|(from, _)| *from).collect::<Vec<_>>());
    let header = 6 + 2 * rules.len();
    let mut table = words(&[1, header as u16, rules.len() as u16]);
    let mut data = cover;
    for (_, to) in &rules {
        table.extend(((header + data.len()) as u16).to_be_bytes());
        data.extend(words(&[to.len() as u16]));
        data.extend(words(to));
    }
    table.extend(data);
    table
}

/// Ligatures of one first glyph: (first, [(rest, ligature)]).
type LigatureSet = (u16, Vec<(Vec<u16>, u16)>);

/// Rules of one class: (input classes, lookup records).
type ClassRules = Vec<(Vec<u16>, Vec<(u16, u16)>)>;

/// Ligature substitution format 1.
fn ligature(sets: &[LigatureSet]) -> Vec<u8> {
    let mut sets = sets.to_vec();
    sets.sort_by_key(|(first, _)| *first);
    let cover = coverage(&sets.iter().map(|(first, _)| *first).collect::<Vec<_>>());
    let header = 6 + 2 * sets.len();
    let mut table = words(&[1, header as u16, sets.len() as u16]);
    let mut data = cover;
    for (_, ligatures) in &sets {
        table.extend(((header + data.len()) as u16).to_be_bytes());
        let mut set = words(&[ligatures.len() as u16]);
        let mut entries = Vec::new();
        let start = 2 + 2 * ligatures.len();
        for (rest, glyph) in ligatures {
            set.extend(((start + entries.len()) as u16).to_be_bytes());
            entries.extend(words(&[*glyph, rest.len() as u16 + 1]));
            entries.extend(words(rest));
        }
        set.extend(entries);
        data.extend(set);
    }
    table.extend(data);
    table
}

/// Contextual substitution format 2 with a single class definition.
fn context_classes(cover: &[u16], classes: &[(u16, u16)], sets: &[ClassRules]) -> Vec<u8> {
    let header = 8 + 2 * sets.len();
    let mut table = words(&[2]);
    let mut data = coverage(cover);
    let coverage_offset = header;
    let class_offset = header + data.len();
    let mut ranges = classes.to_vec();
    ranges.sort();
    data.extend(words(&[2, ranges.len() as u16]));
    for (glyph, class) in &ranges {
        data.extend(words(&[*glyph, *glyph, *class]));
    }
    table.extend(words(&[
        coverage_offset as u16,
        class_offset as u16,
        sets.len() as u16,
    ]));
    for rules in sets {
        if rules.is_empty() {
            table.extend(words(&[0]));
            continue;
        }
        table.extend(((header + data.len()) as u16).to_be_bytes());
        let mut set = words(&[rules.len() as u16]);
        let mut entries = Vec::new();
        let start = 2 + 2 * rules.len();
        for (input, records) in rules {
            set.extend(((start + entries.len()) as u16).to_be_bytes());
            entries.extend(words(&[input.len() as u16, records.len() as u16]));
            entries.extend(words(&input[1..]));
            for (index, lookup) in records {
                entries.extend(words(&[*index, *lookup]));
            }
        }
        set.extend(entries);
        data.extend(set);
    }
    table.extend(data);
    table
}

/// Chained contextual substitution format 3.
fn chain(
    backtrack: &[&[u16]],
    input: &[&[u16]],
    lookahead: &[&[u16]],
    records: &[(u16, u16)],
) -> Vec<u8> {
    let header = 10 + 2 * (backtrack.len() + input.len() + lookahead.len()) + 4 * records.len();
    let mut table = words(&[3]);
    let mut data = Vec::new();
    for group in [backtrack, input, lookahead] {
        table.extend(words(&[group.len() as u16]));
        for glyphs in group {
            table.extend(((header + data.len()) as u16).to_be_bytes());
            data.extend(coverage(glyphs));
        }
    }
    table.extend(words(&[records.len() as u16]));
    for (index, lookup) in records {
        table.extend(words(&[*index, *lookup]));
    }
    table.extend(data);
    table
}

fn extension(kind: u16, subtable: Vec<u8>) -> Vec<u8> {
    let mut table = words(&[1, kind]);
    table.extend(8u32.to_be_bytes());
    table.extend(subtable);
    table
}

fn alternate(glyph: u16, alternatives: &[u16]) -> Vec<u8> {
    let mut table = words(&[1, 8 + 2 + 2 * alternatives.len() as u16, 1, 8]);
    table.extend(words(&[alternatives.len() as u16]));
    table.extend(words(alternatives));
    table.extend(coverage(&[glyph]));
    table
}

// ---------------------------------------------------------------------------
// Sources and recipes

fn metadata(id: &str, bytes: &[u8]) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin: Origin::Catalog,
        family: id.into(),
        style: "Regular".into(),
        version: Some("1.0".into()),
        source: Some("Test fonts".into()),
        source_url: None,
        path: format!("{id}.ttf").into(),
        face: 0,
        sha256: sha256(bytes),
        license_kind: Some(LicenseKind::Mit),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "LICENSE.txt".into(),
            sha256: sha256(NOTICE),
            role: DocumentRole::License,
        }],
    }
}

const NOTICE: &[u8] = b"Copyright Fixture Authors. MIT permission notice.";

fn with_faces<T>(faces: &[(&str, Vec<u8>)], check: impl FnOnce(&[Source<'_>]) -> T) -> T {
    let fonts: Vec<_> = faces
        .iter()
        .map(|(id, bytes)| metadata(id, bytes))
        .collect();
    let documents: Vec<_> = fonts
        .iter()
        .map(|font| {
            [SourceDocument {
                path: &font.licenses[0].path,
                bytes: NOTICE,
            }]
        })
        .collect();
    let sources: Vec<_> = faces
        .iter()
        .zip(&fonts)
        .zip(&documents)
        .map(|(((_, bytes), font), documents)| Source {
            font,
            bytes,
            documents,
            reserved_font_names: None,
        })
        .collect();
    check(&sources)
}

/// `classes` lists the six faces in recipe order.
fn recipe(classes: [&str; 6], tail: &str) -> Recipe {
    let names = [
        "kanji",
        "kana",
        "fullwidth-punctuation",
        "fullwidth-symbols",
        "halfwidth-latin",
        "halfwidth-digits",
    ];
    let mut text = String::from("family = \"Emoji Composite\"\n");
    for (name, font) in names.into_iter().zip(classes) {
        text.push_str(&format!("{name} = {{ font = \"{font}\" }}\n"));
    }
    text.push_str(tail);
    Recipe::parse(&text).unwrap()
}

const TEXT6: [&str; 6] = ["text", "text", "text", "text", "text", "text"];
const DIGITS6: [&str; 6] = ["text", "text", "text", "text", "text", "digits"];

fn classes(allocations: &[Allocation]) -> BTreeMap<u32, CharacterClass> {
    allocations
        .iter()
        .map(|allocation| (allocation.character as u32, allocation.class))
        .collect()
}

/// Composes into a temporary folder and returns the font bytes and composition.json.
fn compose(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> (Vec<u8>, String) {
    with_faces(faces, |sources| {
        let allocations = allocate(recipe, sources).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        let report = export(recipe, sources, &allocations, &out).unwrap();
        (
            std::fs::read(report.font).unwrap(),
            std::fs::read_to_string(report.composition).unwrap(),
        )
    })
}

fn compose_error(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> ktav_fonts::Error {
    with_faces(faces, |sources| {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        let error = allocate(recipe, sources)
            .and_then(|allocations| export(recipe, sources, &allocations, &out))
            .unwrap_err();
        assert!(!out.exists());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
        error
    })
}

// ---------------------------------------------------------------------------
// Output inspection

/// The x extent of an output or source glyph; 0 for an empty glyph.
fn width(font: &FontRef<'_>, glyph: GlyphId) -> u16 {
    match font.glyph(glyph).unwrap() {
        Some(Glyph::Simple(outline)) => outline.x_max() as u16,
        Some(Glyph::Composite(_)) => panic!("unexpected composite"),
        None => 0,
    }
}

fn glyph_count(font: &FontRef<'_>) -> u32 {
    u32::from(font.num_glyphs().unwrap())
}

fn cmap_glyph(font: &FontRef<'_>, character: u32) -> Option<GlyphId> {
    font.cmap().unwrap().map_codepoint(character)
}

/// The output format 14 records: (character, selector) → None for default, Some(glyph) otherwise.
fn uvs_records(font: &FontRef<'_>) -> BTreeMap<(u32, u32), Option<GlyphId>> {
    let cmap = font.cmap().unwrap();
    let mut records = BTreeMap::new();
    for (format, table) in cmap.formats() {
        if format != 14 {
            continue;
        }
        for selector in Cmap::variation_selectors(table) {
            let value = selector.selector;
            if let Some(defaults) = selector.defaults {
                for (start, additional) in defaults {
                    for character in start..=start + u32::from(additional) {
                        records.insert((character, value), None);
                    }
                }
            }
            if let Some(mapped) = selector.mappings {
                for (character, glyph) in mapped {
                    records.insert((character, value), Some(glyph));
                }
            }
        }
    }
    records
}

/// Maps text to glyphs as a shaper does: a `FE0F` after a character with
/// a format 14 record selects that record and leaves the glyph string.
fn nominal(font: &FontRef<'_>, text: &[u32]) -> Vec<GlyphId> {
    let cmap = font.cmap().unwrap();
    let mut glyphs = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let character = text[index];
        let variant = text
            .get(index + 1)
            .filter(|&&next| next == 0xFE0F)
            .and_then(|_| cmap.map_variant(character, 0xFE0Fu32));
        match variant {
            Some(MapVariant::Variant(glyph)) => {
                glyphs.push(glyph);
                index += 2;
            }
            Some(MapVariant::UseDefault) => {
                glyphs.push(cmap.map_codepoint(character).unwrap_or_default());
                index += 2;
            }
            None => {
                glyphs.push(cmap.map_codepoint(character).unwrap_or_default());
                index += 1;
            }
        }
    }
    glyphs
}

fn lookup_list<'a>(font: &FontRef<'a>) -> Vec<sofel::layout::Lookup<'a>> {
    sofel_reader::lookups(&font.gsub().unwrap())
}

fn feature_lookups(font: &FontRef<'_>, tag: &[u8; 4]) -> Vec<u16> {
    let Ok(gsub) = font.gsub() else {
        return Vec::new();
    };
    let mut indices: Vec<u16> = sofel_reader::features(&gsub)
        .into_iter()
        .filter(|(feature, _)| feature == tag)
        .flat_map(|(_, lookups)| lookups)
        .collect();
    indices.sort();
    indices
}

fn covers(table: &Coverage<'_>, glyph: GlyphId) -> bool {
    table.get(glyph.sofel()).is_some()
}

/// The subtables of a lookup with their formats, through its extensions.
fn formats<'a>(lookup: &sofel::layout::Lookup<'a>) -> Vec<(u16, SubstSubtable<'a>)> {
    subtables(lookup)
        .into_iter()
        .enumerate()
        .map(|(index, table)| (subtable_format(lookup, index), table))
        .collect()
}

/// Applies one lookup at one position. Returns the next position when it applied.
fn apply_at(font: &FontRef<'_>, index: u16, glyphs: &mut Vec<GlyphId>, at: usize) -> Option<usize> {
    let lookups = lookup_list(font);
    let glyph = *glyphs.get(at)?;
    let lookup = &lookups[usize::from(index)];
    match sofel::gsub::effective_type(lookup) {
        1 => {
            for (format, table) in formats(lookup) {
                let replaced = match table {
                    SubstSubtable::SingleDelta {
                        coverage,
                        delta,
                        mask,
                    } if format == 1 => covers(&coverage, glyph)
                        .then(|| GlyphId::new(glyph.to_u32().wrapping_add(delta) & mask)),
                    SubstSubtable::SingleList {
                        coverage,
                        substitutes,
                    } if format == 2 => coverage
                        .get(glyph.sofel())
                        .map(|i| GlyphId::new(substitutes.get(i as usize).unwrap())),
                    _ => panic!("single format 1 or 2 expected"),
                };
                if let Some(replaced) = replaced {
                    glyphs[at] = replaced;
                    return Some(at + 1);
                }
            }
        }
        2 => {
            for (format, table) in formats(lookup) {
                let SubstSubtable::Multiple {
                    coverage,
                    sequences,
                } = table
                else {
                    panic!("multiple format 1 expected");
                };
                assert_eq!(format, 1, "multiple format 1 expected");
                if let Some(i) = coverage.get(glyph.sofel()) {
                    let sequence = sequences.get(i as usize).unwrap().unwrap();
                    let output: Vec<GlyphId> = sequence.iter().map(GlyphId::new).collect();
                    let len = output.len();
                    glyphs.splice(at..=at, output);
                    return Some(at + len);
                }
            }
        }
        4 => {
            for (format, table) in formats(lookup) {
                let SubstSubtable::Ligature {
                    coverage,
                    ligature_sets,
                } = table
                else {
                    panic!("ligature format 1 expected");
                };
                assert_eq!(format, 1, "ligature format 1 expected");
                let Some(i) = coverage.get(glyph.sofel()) else {
                    continue;
                };
                let set = ligature_sets.get(i as usize).unwrap().unwrap();
                for entry in (0..set.len()).map(|k| set.get(k).unwrap().unwrap()) {
                    let rest: Vec<GlyphId> = entry.components.iter().map(GlyphId::new).collect();
                    if glyphs.get(at + 1..at + 1 + rest.len()) == Some(&rest[..]) {
                        glyphs.splice(at..at + 1 + rest.len(), [GlyphId::from(entry.glyph)]);
                        return Some(at + 1);
                    }
                }
            }
        }
        6 => {
            for (_, table) in formats(lookup) {
                let SubstSubtable::ChainContext(ChainedSequenceContext::Coverages {
                    backtrack,
                    input,
                    lookahead,
                    lookups: records,
                }) = table
                else {
                    panic!("the composer writes chained format 3 only");
                };
                let [backtrack, input, lookahead] =
                    [backtrack, input, lookahead].map(|array| coverages(&array));
                let matches = (0..backtrack.len()).all(|k| {
                    at.checked_sub(k + 1)
                        .is_some_and(|p| covers(&backtrack[k], glyphs[p]))
                }) && (0..input.len())
                    .all(|k| glyphs.get(at + k).is_some_and(|g| covers(&input[k], *g)))
                    && (0..lookahead.len()).all(|k| {
                        glyphs
                            .get(at + input.len() + k)
                            .is_some_and(|g| covers(&lookahead[k], *g))
                    });
                if matches {
                    for record in records.iter() {
                        apply_at(
                            font,
                            record.lookup_index,
                            glyphs,
                            at + usize::from(record.sequence_index),
                        );
                    }
                    return Some(at + input.len());
                }
            }
        }
        _ => panic!("the composer writes lookup types 1, 2, 4 and 6 only"),
    }
    None
}

/// Applies the output `ccmp` lookups to the text, in lookup order.
fn shape(font: &FontRef<'_>, text: &[u32]) -> Vec<GlyphId> {
    let mut glyphs = nominal(font, text);
    for index in feature_lookups(font, b"ccmp") {
        let mut at = 0;
        while at < glyphs.len() {
            at = apply_at(font, index, &mut glyphs, at).unwrap_or(at + 1);
        }
    }
    glyphs
}

/// Every glyph reference in the output GSUB and format 14.
fn referenced_glyphs(font: &FontRef<'_>) -> BTreeSet<u32> {
    let mut glyphs: BTreeSet<u32> = uvs_records(font)
        .into_values()
        .flatten()
        .map(GlyphId::to_u32)
        .collect();
    let Ok(_) = font.gsub() else {
        return glyphs;
    };
    let coverage_glyphs = |table: Coverage<'_>| {
        covered(&table)
            .into_iter()
            .map(GlyphId::to_u32)
            .collect::<Vec<_>>()
    };
    for lookup in lookup_list(font) {
        match sofel::gsub::effective_type(&lookup) {
            1 => {
                for (format, table) in formats(&lookup) {
                    let SubstSubtable::SingleList {
                        coverage,
                        substitutes,
                    } = table
                    else {
                        panic!("the composer writes single format 2");
                    };
                    assert_eq!(format, 2, "the composer writes single format 2");
                    glyphs.extend(coverage_glyphs(coverage));
                    glyphs.extend(substitutes.iter().map(|g| u32::from(g as u16)));
                }
            }
            2 => {
                for (format, table) in formats(&lookup) {
                    let SubstSubtable::Multiple {
                        coverage,
                        sequences,
                    } = table
                    else {
                        panic!("multiple format 1 expected");
                    };
                    assert_eq!(format, 1, "multiple format 1 expected");
                    glyphs.extend(coverage_glyphs(coverage));
                    for sequence in (0..sequences.len()).map(|k| sequences.get(k).unwrap().unwrap())
                    {
                        glyphs.extend(sequence.iter().map(|g| u32::from(g as u16)));
                    }
                }
            }
            4 => {
                for (format, table) in formats(&lookup) {
                    let SubstSubtable::Ligature {
                        coverage,
                        ligature_sets,
                    } = table
                    else {
                        panic!("ligature format 1 expected");
                    };
                    assert_eq!(format, 1, "ligature format 1 expected");
                    glyphs.extend(coverage_glyphs(coverage));
                    for set in
                        (0..ligature_sets.len()).map(|k| ligature_sets.get(k).unwrap().unwrap())
                    {
                        for entry in (0..set.len()).map(|k| set.get(k).unwrap().unwrap()) {
                            glyphs.insert(u32::from(entry.glyph.0 as u16));
                            glyphs.extend(entry.components.iter().map(|g| u32::from(g as u16)));
                        }
                    }
                }
            }
            6 => {
                for (_, table) in formats(&lookup) {
                    let SubstSubtable::ChainContext(ChainedSequenceContext::Coverages {
                        backtrack,
                        input,
                        lookahead,
                        ..
                    }) = table
                    else {
                        panic!("the composer writes chained format 3");
                    };
                    for group in [backtrack, input, lookahead] {
                        for cover in coverages(&group) {
                            glyphs.extend(coverage_glyphs(cover));
                        }
                    }
                }
            }
            _ => panic!("unexpected output lookup type"),
        }
    }
    glyphs
}

/// A chained rule in width space: backtrack, input, lookahead coverages and lookup records.
type ChainRule = (
    Vec<BTreeSet<u16>>,
    Vec<BTreeSet<u16>>,
    Vec<BTreeSet<u16>>,
    Vec<(u16, u16)>,
);

/// The rules of one output lookup with every glyph replaced by its width.
#[derive(Debug, PartialEq)]
enum Rules {
    Single(BTreeSet<(u16, u16)>),
    Multiple(BTreeSet<(u16, Vec<u16>)>),
    Ligature(BTreeSet<(Vec<u16>, u16)>),
    Chain(Vec<ChainRule>),
}

fn rules(font: &FontRef<'_>, index: u16) -> Rules {
    let w = |glyph: GlyphId| width(font, glyph);
    let lookup = &lookup_list(font)[usize::from(index)];
    let set = |table: Coverage<'_>| covered(&table).into_iter().map(w).collect::<BTreeSet<_>>();
    match sofel::gsub::effective_type(lookup) {
        1 => Rules::Single(
            formats(lookup)
                .into_iter()
                .flat_map(|(format, table)| {
                    let SubstSubtable::SingleList {
                        coverage,
                        substitutes,
                    } = table
                    else {
                        panic!("single format 2 expected");
                    };
                    assert_eq!(format, 2, "single format 2 expected");
                    covered(&coverage)
                        .into_iter()
                        .zip(substitutes.iter())
                        .map(|(from, to)| (w(from), w(GlyphId::new(to))))
                        .collect::<Vec<_>>()
                })
                .collect(),
        ),
        2 => Rules::Multiple(
            formats(lookup)
                .into_iter()
                .flat_map(|(format, table)| {
                    let SubstSubtable::Multiple {
                        coverage,
                        sequences,
                    } = table
                    else {
                        panic!("multiple format 1 expected");
                    };
                    assert_eq!(format, 1, "multiple format 1 expected");
                    covered(&coverage)
                        .into_iter()
                        .zip((0..sequences.len()).map(|k| sequences.get(k).unwrap().unwrap()))
                        .map(|(from, sequence)| {
                            (
                                w(from),
                                sequence.iter().map(|g| w(GlyphId::new(g))).collect(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .collect(),
        ),
        4 => Rules::Ligature(
            formats(lookup)
                .into_iter()
                .flat_map(|(format, table)| {
                    let SubstSubtable::Ligature {
                        coverage,
                        ligature_sets,
                    } = table
                    else {
                        panic!("ligature format 1 expected");
                    };
                    assert_eq!(format, 1, "ligature format 1 expected");
                    covered(&coverage)
                        .into_iter()
                        .zip(
                            (0..ligature_sets.len())
                                .map(|k| ligature_sets.get(k).unwrap().unwrap()),
                        )
                        .flat_map(|(first, set)| {
                            (0..set.len())
                                .map(|k| set.get(k).unwrap().unwrap())
                                .map(|entry| {
                                    let mut input = vec![w(first)];
                                    input.extend(
                                        entry.components.iter().map(|g| w(GlyphId::new(g))),
                                    );
                                    (input, w(GlyphId::from(entry.glyph)))
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                })
                .collect(),
        ),
        6 => Rules::Chain(
            formats(lookup)
                .into_iter()
                .map(|(_, table)| {
                    let SubstSubtable::ChainContext(ChainedSequenceContext::Coverages {
                        backtrack,
                        input,
                        lookahead,
                        lookups,
                    }) = table
                    else {
                        panic!("chained format 3 expected");
                    };
                    let [backtrack, input, lookahead] = [backtrack, input, lookahead]
                        .map(|array| coverages(&array).into_iter().map(set).collect::<Vec<_>>());
                    (
                        backtrack,
                        input,
                        lookahead,
                        lookups
                            .iter()
                            .map(|r| (r.sequence_index, r.lookup_index))
                            .collect(),
                    )
                })
                .collect(),
        ),
        _ => panic!("unexpected output lookup type"),
    }
}

fn widths(font: &FontRef<'_>, glyphs: &[GlyphId]) -> Vec<u16> {
    glyphs.iter().map(|glyph| width(font, *glyph)).collect()
}

// ---------------------------------------------------------------------------
// Fixtures

/// Text faces: each listed character gets one glyph of width `base + index`.
fn text_face(base: u16, characters: &[u32]) -> Vec<u8> {
    let mut widths = vec![0];
    let mut cmap = Vec::new();
    for (index, &character) in characters.iter().enumerate() {
        widths.push(base + index as u16);
        cmap.push((character, index as u16 + 1));
    }
    Face::new(widths, &cmap).bytes()
}

const KEYCAP: u32 = 0x20E3;
const ZWJ: u32 = 0x200D;

/// The sequence face. Glyph `g` has width `100 + g`.
/// 1 U+1F600, 2 U+1F642, 3 ZWJ, 4 U+20E3, 5 `0`, 6 U+1F3FB, 7 U+261D, 8 U+1F1EF,
/// 9 U+1F1F5, 10 U+2194, 11 U+2196, 12 U+00A9, 13 U+1F44D, 14 U+2764,
/// 15 `0`+U+20E3, 16 U+261D U+1F3FB, 17 U+1F1EF U+1F1F5, 18 U+1F642 ZWJ U+2194,
/// 19 U+2194 ZWJ U+2196, 20 U+1F600 ZWJ U+1F642, 21 U+1F44D U+1F3FB.
const SEQUENCE_CMAP: [(u32, u16); 14] = [
    (0x1F600, 1),
    (0x1F642, 2),
    (ZWJ, 3),
    (KEYCAP, 4),
    (0x30, 5),
    (0x1F3FB, 6),
    (0x261D, 7),
    (0x1F1EF, 8),
    (0x1F1F5, 9),
    (0x2194, 10),
    (0x2196, 11),
    (0xA9, 12),
    (0x1F44D, 13),
    (0x2764, 14),
];

fn sequence_ligatures() -> Vec<LigatureSet> {
    vec![
        (1, vec![(vec![3, 2], 20)]),
        (2, vec![(vec![3, 10], 18)]),
        (5, vec![(vec![4], 15)]),
        (7, vec![(vec![6], 16)]),
        (8, vec![(vec![9], 17)]),
        (10, vec![(vec![3, 11], 19)]),
        (13, vec![(vec![6], 21)]),
    ]
}

fn sequence_face(without: &[u32]) -> Face {
    let cmap: Vec<_> = SEQUENCE_CMAP
        .into_iter()
        .filter(|(character, _)| !without.contains(character))
        .collect();
    Face::new(
        (0..22).map(|g| if g == 0 { 0 } else { 100 + g }).collect(),
        &cmap,
    )
    .with_gsub(gsub(
        &[(*b"ccmp", vec![0])],
        &[lookup(4, vec![ligature(&sequence_ligatures())])],
        false,
    ))
}

/// Text characters of the I9 rows. Widths start at 500.
const TEXT_CHARACTERS: [u32; 6] = [0x41, 0x2194, 0x2196, 0x4E00, 0xA9, 0x261D];

fn sequence_faces(emoji: Face) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("text", text_face(500, &TEXT_CHARACTERS)),
        ("digits", text_face(700, &[0x30])),
        ("emoji", emoji.bytes()),
    ]
}

const SEQUENCE_TAIL: &str =
    "emoji = { font = \"emoji\" }\n[[special]]\ncharacters = \"\u{261D}\"\nfont = \"text\"\n";

fn sequence_output() -> Vec<u8> {
    compose(
        &recipe(DIGITS6, SEQUENCE_TAIL),
        &sequence_faces(sequence_face(&[])),
    )
    .0
}

fn fftm() -> Vec<u8> {
    [
        1u32.to_be_bytes().as_slice(),
        &i64::MIN.to_be_bytes(),
        &0i64.to_be_bytes(),
        &i64::MAX.to_be_bytes(),
    ]
    .concat()
}

fn inspect_emoji(bytes: &[u8]) -> ktav_fonts::probe::EmojiInspection {
    use ktav_fonts::probe::{self, Target};
    probe::inspect(&Target {
        bytes: bytes.to_vec(),
        face: Some(0),
        source: "emoji".into(),
    })
    .unwrap()
    .faces
    .remove(0)
    .emoji
    .unwrap()
}

#[test]
fn adr0058_i1_i2_a2_fftm_preserves_color_and_emoji_sequences() {
    use ktav_fonts::probe::{self, ShapeRequest, Target};
    let mut faces = sequence_faces(sequence_face(&[]));
    let emoji = &mut faces[2].1;
    *emoji = color_faces::with_tables(
        emoji,
        &[
            (
                *b"COLR",
                color_faces::colr_v0(&[(1, &[(1, 0)]), (20, &[(20, 0)])]),
            ),
            (*b"CPAL", color_faces::cpal(1)),
        ],
    );
    let mut timestamped = faces.clone();
    timestamped[2].1 = color_faces::with_tables(&faces[2].1, &[(*b"FFTM", fftm())]);
    let inspection = inspect_emoji(&faces[2].1);
    assert!(inspection.composable.accepted);
    assert_eq!(inspection.color, Some(1));
    assert_eq!(inspect_emoji(&timestamped[2].1), inspection);

    let recipe = recipe(DIGITS6, SEQUENCE_TAIL);
    let compile = |faces: &[(&str, Vec<u8>)]| {
        with_faces(faces, |sources| {
            let allocations = allocate(&recipe, sources).unwrap();
            let temp = tempfile::tempdir().unwrap();
            let out = ktav_fonts::compose_ttf::export(
                &recipe,
                sources,
                &allocations,
                &temp.path().join("out"),
            )
            .unwrap();
            let record: serde_json::Value =
                serde_json::from_slice(&std::fs::read(out.composition).unwrap()).unwrap();
            let emoji = record["preflight"]["fonts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|source| source["id"] == "emoji")
                .unwrap();
            assert_eq!(emoji["sha256"], sha256(&faces[2].1));
            (allocations, std::fs::read(out.font).unwrap())
        })
    };
    let (allocations, font) = compile(&timestamped);
    assert_eq!(compile(&faces), (allocations, font.clone()));
    let font_ref = FontRef::new(&font).unwrap();
    assert!(font_ref.table_offset(b"FFTM").is_none());

    let glyphs = probe::shape(
        &Target {
            bytes: font.clone(),
            face: Some(0),
            source: "composite".into(),
        },
        &ShapeRequest {
            text: "😀\u{200d}🙂".into(),
            ..Default::default()
        },
    )
    .unwrap()
    .glyphs;
    assert_eq!(glyphs.len(), 1);
    assert_eq!(glyphs[0].x_advance, 1000);
    let colr = font_ref.table_data(b"COLR").unwrap();
    let base_count = u16::from_be_bytes(colr[2..4].try_into().unwrap());
    let base_offset = u32::from_be_bytes(colr[4..8].try_into().unwrap()) as usize;
    assert!(
        colr[base_offset..base_offset + usize::from(base_count) * 6]
            .as_chunks::<6>()
            .0
            .iter()
            .any(
                |record| u32::from(u16::from_be_bytes([record[0], record[1]]))
                    == glyphs[0].glyph_id
            )
    );
}

#[test]
fn adr0058_i3_rejects_invalid_fftm_and_other_unknown_tables() {
    let font = sequence_face(&[]).bytes();
    let with = |tag, bytes| color_faces::with_tables(&font, &[(tag, bytes)]);
    let mut outside = with(*b"FFTM", fftm());
    let table_count = u16::from_be_bytes(outside[4..6].try_into().unwrap()) as usize;
    let file_end = outside.len() as u32;
    let record = outside[12..12 + 16 * table_count]
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .find(|record| &record[..4] == b"FFTM")
        .unwrap();
    record[8..12].copy_from_slice(&file_end.to_be_bytes());
    let mut tables = color_faces::unpack(&font);
    tables.extend([(*b"FFTM", fftm()), (*b"FFTM", fftm())]);
    let mut unknown_version = fftm();
    unknown_version[3] = 2;
    let recipe = recipe(DIGITS6, SEQUENCE_TAIL);
    for (case, tag, bytes) in [
        ("short", "FFTM", with(*b"FFTM", fftm()[..27].to_vec())),
        ("long", "FFTM", with(*b"FFTM", [fftm(), vec![0]].concat())),
        ("version", "FFTM", with(*b"FFTM", unknown_version)),
        ("out of bounds", "FFTM", outside),
        ("duplicate", "FFTM", color_faces::pack(tables)),
        (
            "unknown tag",
            "PfEd",
            color_faces::with_tables(&with(*b"FFTM", fftm()), &[(*b"PfEd", vec![0])]),
        ),
    ] {
        let status = inspect_emoji(&bytes).composable;
        assert_eq!(status.reason, Some("unsupported_table"), "{case}");
        assert!(status.message.unwrap().contains(tag), "{case}");
        let mut faces = sequence_faces(sequence_face(&[]));
        faces[2].1 = bytes;
        with_faces(&faces, |sources| {
            let error = allocate(&recipe, sources).unwrap_err();
            assert_eq!(error.code, "unsupported_composite_font", "{case}");
            assert!(error.message.contains(tag), "{case}");
        });
    }
}

#[test]
fn adr0058_i4_fftm_does_not_change_license_preflight() {
    let recipe = recipe(TEXT6, "");
    let plain = text_face(500, &[0x41]);
    let timestamped = color_faces::with_tables(&plain, &[(*b"FFTM", fftm())]);
    let preflight = |bytes: &[u8]| {
        let mut font = metadata("text", bytes);
        font.license_kind = None;
        let report = ktav_fonts::compose::preflight(
            &recipe,
            &[Source {
                bytes,
                font: &font,
                documents: &[SourceDocument {
                    path: &font.licenses[0].path,
                    bytes: NOTICE,
                }],
                reserved_font_names: None,
            }],
        )
        .unwrap();
        assert!(!report.allowed);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "font_license_unverified")
        );
        report.issues
    };
    assert_eq!(preflight(&plain), preflight(&timestamped));
}

// ---------------------------------------------------------------------------
// Recipe and allocation

#[test]
fn adr0031_i2_emoji_class_rejects_characters_and_center_scaling() {
    for extra in ["characters = \"x\"", "scale-from-center = true"] {
        let text = format!(
            "family = \"F\"\nkanji = {{ font = \"a\" }}\nkana = {{ font = \"a\" }}\n\
             fullwidth-punctuation = {{ font = \"a\" }}\nfullwidth-symbols = {{ font = \"a\" }}\n\
             halfwidth-latin = {{ font = \"a\" }}\nhalfwidth-digits = {{ font = \"a\" }}\n\
             emoji = {{ font = \"e\", {extra} }}\n"
        );
        assert_eq!(
            Recipe::parse(&text).unwrap_err().code,
            "invalid_recipe",
            "{extra}"
        );
    }
    let parsed = recipe(TEXT6, "emoji = { font = \"e\", size = 90 }\n");
    assert_eq!(parsed.emoji.as_ref().unwrap().size, 90.0);
    assert_eq!(parsed.font_ids(), ["text", "e"]);
}

#[test]
fn adr0031_i1_unlisted_characters_still_need_a_verified_class() {
    let faces = [
        ("text", text_face(500, &[0x41, 0x10FFFF])),
        ("digits", text_face(700, &[0x30])),
    ];
    with_faces(&faces, |sources| {
        let error = allocate(&recipe(DIGITS6, ""), sources).unwrap_err();
        assert_eq!(error.code, "composition_class_unverified");
        assert!(error.message.contains("U+10FFFF"), "{}", error.message);
    });
}

#[test]
fn adr0031_i2_measured_emoji_use_the_measured_class_without_an_emoji_class() {
    let faces = [
        ("text", text_face(500, &[0x41, 0x1F600])),
        ("digits", text_face(700, &[0x30])),
        ("symbols", text_face(900, &[0x2640])),
    ];
    let six = ["text", "text", "text", "symbols", "text", "digits"];
    with_faces(&faces, |sources| {
        let classes = classes(&allocate(&recipe(six, ""), sources).unwrap());
        assert_eq!(classes[&0x1F600], CharacterClass::Kanji);
        assert_eq!(classes[&0x2640], CharacterClass::FullwidthSymbols);
    });
    let (bytes, _) = compose(&recipe(six, ""), &faces);
    let font = FontRef::new(&bytes).unwrap();
    assert_eq!(width(&font, cmap_glyph(&font, 0x1F600).unwrap()), 501);
    assert_eq!(width(&font, cmap_glyph(&font, 0x2640).unwrap()), 900);
}

#[test]
fn adr0031_i2_measured_emoji_missing_from_the_kanji_face_is_a_missing_glyph() {
    let faces = [
        ("text", text_face(500, &[0x41])),
        ("digits", text_face(700, &[0x30, 0x1F600])),
    ];
    let error = compose_error(&recipe(DIGITS6, ""), &faces);
    assert_eq!(error.code, "composite_glyph_missing");
    assert!(error.message.contains("U+1F600"), "{}", error.message);
}

#[test]
fn adr0031_i2_i3_a1_assigns_characters_in_priority_order() {
    let emoji = Face::new(
        vec![0, 100, 101, 102, 103, 104],
        &[
            (0x1F600, 1),
            (0x2764, 2),
            (0xA9, 3),
            (0xFE4E5, 4),
            (0x1F601, 5),
        ],
    );
    let faces = [
        (
            "text",
            text_face(500, &[0x41, 0xA9, 0x1F600, 0x1F601, 0x1F602]),
        ),
        ("digits", text_face(700, &[0x30])),
        ("emoji", emoji.bytes()),
    ];
    let tail = "emoji = { font = \"emoji\" }\n";
    with_faces(&faces, |sources| {
        let allocations = allocate(&recipe(DIGITS6, tail), sources).unwrap();
        let classes = classes(&allocations);
        // The six-class table wins over the emoji class.
        assert_eq!(classes[&0xA9], CharacterClass::HalfwidthLatin);
        // The emoji face has the glyph.
        assert_eq!(classes[&0x1F600], CharacterClass::Emoji);
        assert_eq!(classes[&0x2764], CharacterClass::Emoji);
        assert_eq!(classes[&0x1F601], CharacterClass::Emoji);
        // Only the text face has the glyph, so the measured table decides.
        assert_eq!(classes[&0x1F602], CharacterClass::Kanji);
        // A private-use character of the emoji face is left out.
        assert!(!classes.contains_key(&0xFE4E5));
    });
    let (bytes, json) = compose(&recipe(DIGITS6, tail), &faces);
    let font = FontRef::new(&bytes).unwrap();
    assert_eq!(width(&font, cmap_glyph(&font, 0x1F600).unwrap()), 100);
    assert_eq!(width(&font, cmap_glyph(&font, 0x2764).unwrap()), 101);
    assert_eq!(width(&font, cmap_glyph(&font, 0xA9).unwrap()), 501);
    assert_eq!(width(&font, cmap_glyph(&font, 0x1F602).unwrap()), 504);
    assert!(cmap_glyph(&font, 0xFE4E5).is_none());
    assert!(json.contains("\"Emoji\""));
    let records = uvs_records(&font);
    assert_eq!(records[&(0x1F600, 0xFE0F)], None);
    assert_eq!(records[&(0x2764, 0xFE0F)], None);
    assert_eq!(width(&font, records[&(0xA9, 0xFE0F)].unwrap()), 102);
}

#[test]
fn adr0031_i2_special_entries_win_over_the_emoji_class() {
    let emoji = Face::new(vec![0, 100], &[(0x1F600, 1)]);
    let faces = [
        ("text", text_face(500, &[0x41, 0x1F600])),
        ("digits", text_face(700, &[0x30])),
        ("emoji", emoji.bytes()),
    ];
    let tail =
        "emoji = { font = \"emoji\" }\n[[special]]\ncharacters = \"\u{1F600}\"\nfont = \"text\"\n";
    let (bytes, _) = compose(&recipe(DIGITS6, tail), &faces);
    let font = FontRef::new(&bytes).unwrap();
    assert_eq!(width(&font, cmap_glyph(&font, 0x1F600).unwrap()), 501);
    // A character of the emoji face that is not an emoji character gets a non-default record.
    assert_eq!(
        width(&font, uvs_records(&font)[&(0x1F600, 0xFE0F)].unwrap()),
        100
    );
}

#[test]
fn adr0031_i3_i4_table_characters_only_in_the_emoji_face_are_left_out() {
    let emoji = Face::new(vec![0, 100, 101], &[(0x1F600, 1), (0xA9, 2)]);
    let faces = [
        ("text", text_face(500, &[0x41])),
        ("digits", text_face(700, &[0x30])),
        ("emoji", emoji.bytes()),
    ];
    let (bytes, _) = compose(&recipe(DIGITS6, "emoji = { font = \"emoji\" }\n"), &faces);
    let font = FontRef::new(&bytes).unwrap();
    assert!(cmap_glyph(&font, 0xA9).is_none());
    assert!(!uvs_records(&font).contains_key(&(0xA9, 0xFE0F)));
}

#[test]
fn adr0031_i2_identity_keeps_one_unadjusted_face_including_the_emoji_class() {
    let face = sequence_face(&[]);
    let source = face.bytes();
    let source_font = FontRef::new(&source).unwrap();
    let faces = [("emoji", source.clone())];
    let all = ["emoji"; 6];
    let (bytes, _) = compose(&recipe(all, "emoji = { font = \"emoji\" }\n"), &faces);
    let font = FontRef::new(&bytes).unwrap();
    assert_eq!(glyph_count(&font), glyph_count(&source_font));
    assert_eq!(
        font.table_data(b"GSUB").unwrap(),
        source_font.table_data(b"GSUB").unwrap()
    );
    let (bytes, _) = compose(
        &recipe(all, "emoji = { font = \"emoji\", size = 90 }\n"),
        &faces,
    );
    let font = FontRef::new(&bytes).unwrap();
    assert_ne!(
        font.table_data(b"GSUB").unwrap(),
        source_font.table_data(b"GSUB").unwrap()
    );
}

// ---------------------------------------------------------------------------
// Unicode variation sequences

#[test]
fn adr0031_i4_i5_writes_fe0f_records_for_emoji_of_the_emoji_face() {
    let with_own_records = sequence_face(&[])
        .with_uvs(Uvs {
            selector: 0xFE0E,
            defaults: vec![0x2764, 0x2194],
            mapped: Vec::new(),
        })
        .with_uvs(Uvs {
            selector: 0xFE0F,
            defaults: vec![0x2764, 0x2194, 0x30],
            mapped: Vec::new(),
        });
    for emoji in [sequence_face(&[]), with_own_records] {
        let (bytes, _) = compose(&recipe(DIGITS6, SEQUENCE_TAIL), &sequence_faces(emoji));
        let font = FontRef::new(&bytes).unwrap();
        let records = uvs_records(&font);
        let defaults: BTreeSet<u32> = records
            .iter()
            .filter(|(_, glyph)| glyph.is_none())
            .map(|((character, selector), _)| {
                assert_eq!(*selector, 0xFE0F);
                *character
            })
            .collect();
        assert_eq!(
            defaults,
            BTreeSet::from([0x1F1EF, 0x1F1F5, 0x1F3FB, 0x1F44D, 0x1F600, 0x1F642, 0x2764])
        );
        let mapped: BTreeMap<u32, u16> = records
            .iter()
            .filter_map(|((character, selector), glyph)| {
                assert_eq!(*selector, 0xFE0F);
                glyph.map(|glyph| (*character, width(&font, glyph)))
            })
            .collect();
        assert_eq!(
            mapped,
            BTreeMap::from([
                (0x30, 105),
                (0xA9, 112),
                (0x2194, 110),
                (0x2196, 111),
                (0x261D, 107)
            ])
        );
        // The text glyphs keep their faces.
        assert_eq!(width(&font, cmap_glyph(&font, 0x30).unwrap()), 700);
        assert_eq!(width(&font, cmap_glyph(&font, 0x261D).unwrap()), 505);
        let count = glyph_count(&font);
        assert!(
            referenced_glyphs(&font)
                .into_iter()
                .all(|glyph| glyph < count)
        );
    }
}

// ---------------------------------------------------------------------------
// Sequence substitutions

/// Glyph `g` has width `100 + g`. See the expectations in the test below.
fn lookup_type_face() -> Face {
    let lookups = [
        lookup(1, vec![single(&[(2, 5), (9, 10)])]),
        lookup(2, vec![multiple(&[(3, vec![6, 7]), (11, vec![12])])]),
        lookup(
            4,
            vec![ligature(&[
                (1, vec![(vec![5], 8), (vec![14], 15)]),
                (8, vec![(vec![1], 13)]),
            ])],
        ),
        lookup(
            5,
            vec![context_classes(
                &[1, 9],
                &[(1, 1), (9, 1), (2, 2), (11, 2)],
                &[vec![], vec![(vec![1, 2], vec![(1, 4)])]],
            )],
        ),
        lookup(1, vec![single(&[(2, 16)])]),
        lookup(
            6,
            vec![
                chain(&[&[1, 9]], &[&[2, 11]], &[&[3]], &[(0, 4)]),
                chain(&[], &[&[2]], &[&[11]], &[(0, 4)]),
            ],
        ),
        lookup(7, vec![extension(4, ligature(&[(3, vec![(vec![1], 17)])]))]),
    ];
    Face::new(
        (0..18).map(|g| if g == 0 { 0 } else { 100 + g }).collect(),
        &[(0x1F600, 1), (0x1F601, 2), (0x1F602, 3), (0x1F603, 1)],
    )
    .with_gsub(gsub(&[(*b"ccmp", vec![0, 1, 2, 3, 5, 6])], &lookups, false))
}

#[test]
fn adr0031_i5_i6_keeps_reachable_rules_of_every_lookup_type() {
    let faces = [
        ("text", text_face(500, &[0x41])),
        ("digits", text_face(700, &[0x30])),
        ("emoji", lookup_type_face().bytes()),
    ];
    let (bytes, _) = compose(&recipe(DIGITS6, "emoji = { font = \"emoji\" }\n"), &faces);
    let font = FontRef::new(&bytes).unwrap();
    // Two characters of one emoji glyph share one output glyph.
    assert_eq!(cmap_glyph(&font, 0x1F600), cmap_glyph(&font, 0x1F603));
    // notdef, A, 0, the three emoji glyphs and 5, 6, 7, 8, 13, 16, 17.
    assert_eq!(glyph_count(&font), 13);
    let count = glyph_count(&font);
    assert!(
        referenced_glyphs(&font)
            .into_iter()
            .all(|glyph| glyph < count)
    );
    assert_eq!(feature_lookups(&font, b"ccmp"), [0, 1, 2, 3, 5, 6]);
    let set = |values: &[u16]| values.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(rules(&font, 0), Rules::Single(BTreeSet::from([(102, 105)])));
    assert_eq!(
        rules(&font, 1),
        Rules::Multiple(BTreeSet::from([(103, vec![106, 107])]))
    );
    assert_eq!(
        rules(&font, 2),
        Rules::Ligature(BTreeSet::from([
            (vec![101, 105], 108),
            (vec![108, 101], 113)
        ]))
    );
    assert_eq!(
        rules(&font, 3),
        Rules::Chain(vec![(
            vec![],
            vec![set(&[101]), set(&[102])],
            vec![],
            vec![(1, 4)]
        )])
    );
    assert_eq!(rules(&font, 4), Rules::Single(BTreeSet::from([(102, 116)])));
    assert_eq!(
        rules(&font, 5),
        Rules::Chain(vec![(
            vec![set(&[101])],
            vec![set(&[102])],
            vec![set(&[103])],
            vec![(0, 4)]
        )])
    );
    assert_eq!(
        rules(&font, 6),
        Rules::Ligature(BTreeSet::from([(vec![103, 101], 117)]))
    );
}

#[test]
fn adr0031_i9_a2_sequences_reach_the_ligature_of_the_emoji_face() {
    let bytes = sequence_output();
    let font = FontRef::new(&bytes).unwrap();
    let count = glyph_count(&font);
    assert!(
        referenced_glyphs(&font)
            .into_iter()
            .all(|glyph| glyph < count)
    );
    let run = |text: &[u32]| widths(&font, &shape(&font, text));
    // Keycaps, with and without FE0F.
    assert_eq!(run(&[0x30, KEYCAP]), [115]);
    assert_eq!(run(&[0x30, 0xFE0F, KEYCAP]), [115]);
    assert_eq!(run(&[0x30]), [700]);
    assert_eq!(run(&[0xA9, KEYCAP]), [504, 104]);
    // ZWJ sequences with a six-class character.
    assert_eq!(run(&[0x1F642, ZWJ, 0x2194]), [118]);
    assert_eq!(run(&[0x1F642, ZWJ, 0x2194, 0xFE0F]), [118]);
    assert_eq!(run(&[0x2194, ZWJ, 0x1F642]), [110, 103, 102]);
    assert_eq!(run(&[0x2194, ZWJ, 0x4E00]), [501, 103, 503]);
    assert_eq!(run(&[0x4E00, ZWJ, 0x2194]), [503, 103, 501]);
    assert_eq!(run(&[0x2194, ZWJ, 0x2196]), [119]);
    assert_eq!(run(&[0x2194, 0xFE0F, ZWJ, 0x2196, 0xFE0F]), [119]);
    assert_eq!(run(&[0x2194]), [501]);
    // A modifier base selected by a special entry.
    assert_eq!(run(&[0x261D, 0x1F3FB]), [116]);
    assert_eq!(run(&[0x261D]), [505]);
    // Sequences of emoji characters only.
    assert_eq!(run(&[0x1F600, ZWJ, 0x1F642]), [120]);
    assert_eq!(run(&[0x1F600, 0xFE0F, ZWJ, 0x1F642, 0xFE0F]), [120]);
    assert_eq!(run(&[0x1F1EF, 0x1F1F5]), [117]);
    assert_eq!(run(&[0x1F44D, 0x1F3FB]), [121]);
    // The four rows of the made chained lookup come first in ccmp.
    let first = feature_lookups(&font, b"ccmp")[0];
    let Rules::Chain(made) = rules(&font, first) else {
        panic!("the made chained lookup comes first");
    };
    assert_eq!(made.len(), 4);
}

#[test]
fn adr0031_i9_emoji_face_for_digits_still_forms_keycaps() {
    let six = ["text", "text", "text", "text", "text", "emoji"];
    let (bytes, _) = compose(
        &recipe(six, SEQUENCE_TAIL),
        &sequence_faces(sequence_face(&[])),
    );
    let font = FontRef::new(&bytes).unwrap();
    assert_eq!(width(&font, cmap_glyph(&font, 0x30).unwrap()), 105);
    assert_eq!(widths(&font, &shape(&font, &[0x30, KEYCAP])), [115]);
    assert_eq!(widths(&font, &shape(&font, &[0x30, 0xFE0F, KEYCAP])), [115]);
}

#[test]
fn adr0031_i5_i9_leaves_out_rows_whose_context_is_not_an_emoji_character() {
    let (bytes, _) = compose(
        &recipe(DIGITS6, SEQUENCE_TAIL),
        &sequence_faces(sequence_face(&[KEYCAP])),
    );
    let font = FontRef::new(&bytes).unwrap();
    let first = feature_lookups(&font, b"ccmp")[0];
    let Rules::Chain(made) = rules(&font, first) else {
        panic!("the made chained lookup comes first");
    };
    assert_eq!(made.len(), 3);
    let count = glyph_count(&font);
    assert!(
        referenced_glyphs(&font)
            .into_iter()
            .all(|glyph| glyph < count)
    );
}

#[test]
fn adr0031_i9_makes_no_lookups_without_non_default_records() {
    let faces = [
        ("text", text_face(500, &TEXT_CHARACTERS)),
        ("digits", text_face(700, &[0x30])),
        ("emoji", Face::new(vec![0, 100], &[(0x1F600, 1)]).bytes()),
    ];
    let (bytes, _) = compose(&recipe(DIGITS6, "emoji = { font = \"emoji\" }\n"), &faces);
    let font = FontRef::new(&bytes).unwrap();
    assert!(font.gsub().is_err());
    assert_eq!(
        uvs_records(&font),
        BTreeMap::from([((0x1F600, 0xFE0F), None)])
    );
}

#[test]
fn adr0031_i9_sofel_shapes_sequences_with_and_without_fe0f_alike() {
    use sofel_font::{Font, HbScale};
    use sofel_shape::{Scale, SegmentProperties, ShapePlan, UnicodeBuffer, shape as sofel};

    let bytes = sequence_output();
    let font = FontRef::new(&bytes).unwrap();
    let shaped = |text: &[u32]| {
        let face = Font::new(&bytes, 0).unwrap();
        let mut buffer = UnicodeBuffer::new();
        buffer.push_codepoints(text, 0, None);
        let props = SegmentProperties::default().guess(&buffer, None);
        let plan = ShapePlan::new(face.default_instance(), props, &[]);
        let scale = Scale::new(HbScale::unscaled(&face), 0, 0);
        sofel(face.default_instance(), &scale, &plan, buffer)
            .glyph_infos()
            .iter()
            .map(|info| GlyphId::new(info.glyph))
            .collect::<Vec<_>>()
    };
    for (plain, selected, expected) in [
        (vec![0x30, KEYCAP], vec![0x30, 0xFE0F, KEYCAP], 115),
        (
            vec![0x1F642, ZWJ, 0x2194],
            vec![0x1F642, 0xFE0F, ZWJ, 0x2194, 0xFE0F],
            118,
        ),
        (
            vec![0x2194, ZWJ, 0x2196],
            vec![0x2194, 0xFE0F, ZWJ, 0x2196, 0xFE0F],
            119,
        ),
        (vec![0x261D, 0x1F3FB], vec![0x261D, 0xFE0F, 0x1F3FB], 116),
    ] {
        let without = shaped(&plain);
        assert_eq!(without, shaped(&selected), "{plain:X?}");
        assert_eq!(widths(&font, &without), [expected], "{plain:X?}");
        assert_eq!(without, shape(&font, &plain), "{plain:X?}");
    }
    assert_eq!(widths(&font, &shaped(&[0x2194])), [501]);
}

#[test]
fn adr0031_i5_ligatures_get_vertical_glyphs_with_a_shifted_baseline() {
    let tail = SEQUENCE_TAIL.replace(
        "emoji = { font = \"emoji\" }",
        "emoji = { font = \"emoji\", baseline = 10 }",
    );
    let (bytes, _) = compose(&recipe(DIGITS6, &tail), &sequence_faces(sequence_face(&[])));
    let font = FontRef::new(&bytes).unwrap();
    let keycap = shape(&font, &[0x30, KEYCAP]);
    assert_eq!(keycap.len(), 1);
    let vertical = feature_lookups(&font, b"vert");
    assert!(!vertical.is_empty());
    let mut glyphs = keycap.clone();
    assert!(
        vertical
            .iter()
            .any(|&index| apply_at(&font, index, &mut glyphs, 0).is_some())
    );
    assert_ne!(glyphs, keycap);
    let count = glyph_count(&font);
    assert!(
        referenced_glyphs(&font)
            .into_iter()
            .all(|glyph| glyph < count)
    );
}

// ---------------------------------------------------------------------------
// Limits and refusals

fn expanding_face(extra: u16) -> Vec<u8> {
    let mut widths = vec![0; usize::from(extra) + 2];
    widths[1] = 100;
    let outputs: Vec<u16> = (2..extra + 2).collect();
    Face::new(widths, &[(0x1F600, 1)])
        .with_gsub(gsub(
            &[(*b"ccmp", vec![0])],
            &[lookup(2, vec![multiple(&[(1, outputs)])])],
            false,
        ))
        .bytes()
}

#[test]
fn adr0031_i7_stops_above_65535_glyphs() {
    let text = text_face(500, &[0x41]);
    let tail = "emoji = { font = \"emoji\" }\n";
    let faces = [("text", text.clone()), ("emoji", expanding_face(65_532))];
    let (bytes, _) = compose(&recipe(TEXT6, tail), &faces);
    assert_eq!(glyph_count(&FontRef::new(&bytes).unwrap()), 65_535);
    let faces = [("text", text), ("emoji", expanding_face(65_533))];
    let error = compose_error(&recipe(TEXT6, tail), &faces);
    assert_eq!(error.code, "unsupported_composite_font");
    assert!(error.message.contains("65536"), "{}", error.message);
}

#[test]
fn adr0031_i8_a4_refuses_emoji_faces_it_cannot_carry() {
    let ligatures = || ligature(&[(1, vec![(vec![1], 2)])]);
    let base = || Face::new(vec![0, 100, 101], &[(0x1F600, 1)]);
    let flagged = Lookup {
        kind: 4,
        flag: 8,
        subtables: vec![ligatures()],
    };
    let cases = [
        (
            base().with_gsub(gsub(
                &[(*b"liga", vec![0])],
                &[lookup(4, vec![ligatures()])],
                false,
            )),
            "liga",
        ),
        (
            base().with_gsub(gsub(&[(*b"ccmp", vec![0])], &[flagged], false)),
            "0x0008",
        ),
        (
            base().with_gsub(gsub(
                &[(*b"ccmp", vec![0])],
                &[lookup(3, vec![alternate(1, &[2])])],
                false,
            )),
            "type 3",
        ),
        (
            base().with_gsub(gsub(
                &[(*b"ccmp", vec![0])],
                &[lookup(4, vec![ligatures()])],
                true,
            )),
            "variations",
        ),
        (
            base().with_uvs(Uvs {
                selector: 0xFE0F,
                defaults: Vec::new(),
                mapped: vec![(0x1F600, 2)],
            }),
            "U+1F600",
        ),
        (
            base().with_uvs(Uvs {
                selector: 0xE0100,
                defaults: vec![0x1F600],
                mapped: Vec::new(),
            }),
            "U+E0100",
        ),
    ];
    for (emoji, expected) in cases {
        let faces = [("text", text_face(500, &[0x41])), ("emoji", emoji.bytes())];
        let error = compose_error(&recipe(TEXT6, "emoji = { font = \"emoji\" }\n"), &faces);
        assert_eq!(error.code, "unsupported_composite_font", "{expected}");
        assert!(
            error.message.contains(expected),
            "{expected}: {}",
            error.message
        );
        assert_eq!(error.font_id.as_deref(), Some("emoji"), "{expected}");
    }
}

#[test]
fn adr0031_records_the_emoji_class_and_its_unicode_version() {
    let (_, json) = compose(
        &recipe(DIGITS6, SEQUENCE_TAIL),
        &sequence_faces(sequence_face(&[])),
    );
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["recipe"]["emoji"]["font"], "emoji");
    assert_eq!(value["emoji_unicode_version"], "18.0.0");
}

#[test]
fn adr0031_tables_have_the_fixed_sizes() {
    let class = (0..=0x10FFFF)
        .filter_map(char::from_u32)
        .filter(|&character| CharacterClass::in_emoji_class(character))
        .collect::<Vec<_>>();
    assert_eq!(class.len(), 1521);
    assert!(
        class
            .iter()
            .all(|&c| CharacterClass::from_indesign_2027(c).is_none())
    );
    let measured = (0..=0x10FFFF)
        .filter_map(char::from_u32)
        .filter_map(CharacterClass::from_indesign_2027_emoji)
        .collect::<Vec<_>>();
    assert_eq!(measured.len(), 1315);
    assert_eq!(
        measured
            .iter()
            .filter(|&&c| c == CharacterClass::Kanji)
            .count(),
        1313
    );
    assert_eq!(CharacterClass::from_indesign_2027_emoji('\u{A0}'), None);
    assert_eq!(CharacterClass::from_indesign_2027_emoji('\u{200D}'), None);
    assert_eq!(
        CharacterClass::from_indesign_2027_emoji('\u{FE82B}'),
        Some(CharacterClass::Kanji)
    );
}

/// ADR 0045 I14: the SHA-256 of composite outputs with format 14 records,
/// recorded with the U+FE0F writer before ADR 0045 replaced it.
#[test]
fn adr0045_i14_general_format_14_writer_keeps_composite_bytes() {
    let faces = [
        ("text", text_face(500, &TEXT_CHARACTERS)),
        ("digits", text_face(700, &[0x30])),
        ("emoji", Face::new(vec![0, 100], &[(0x1F600, 1)]).bytes()),
    ];
    let (defaults_only, _) = compose(&recipe(DIGITS6, "emoji = { font = \"emoji\" }\n"), &faces);
    assert_eq!(
        [sha256(&sequence_output()), sha256(&defaults_only)],
        [
            "ff8fc19855d10a6d4442f17a47cbd7db0b93960af5d623302ebd3c0221229a76",
            "7b09f5a094cc733898a14281bbcf89b0535b0b3c86f5b836edb99b04d6deba16"
        ]
    );
}

#[test]
fn adr0043_i4_i6_emoji_inspection_uses_composition_version_and_rejection() {
    use ktav_fonts::probe::{Target, inspect};
    let faces = sequence_faces(sequence_face(&[]));
    let inspect_emoji = |bytes: &[u8]| {
        inspect(&Target {
            source: "emoji".to_owned(),
            bytes: bytes.to_vec(),
            face: Some(0),
        })
        .unwrap()
        .faces
        .into_iter()
        .next()
        .unwrap()
        .emoji
        .unwrap()
    };
    let emoji = inspect_emoji(&faces.iter().find(|(id, _)| *id == "emoji").unwrap().1);
    assert!(emoji.composable.accepted);
    let value: serde_json::Value = with_faces(&faces, |sources| {
        let recipe = recipe(DIGITS6, SEQUENCE_TAIL);
        let allocations = allocate(&recipe, sources).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let written = ktav_fonts::compose_ttf::export(
            &recipe,
            sources,
            &allocations,
            &temp.path().join("out"),
        )
        .unwrap();
        serde_json::from_slice(&std::fs::read(written.composition).unwrap()).unwrap()
    });
    assert_eq!(value["emoji_unicode_version"], emoji.unicode_version);

    let bytes = Face::new(vec![0, 100, 101], &[(0x1F600, 1)])
        .with_uvs(Uvs {
            selector: 0xFE0F,
            defaults: Vec::new(),
            mapped: vec![(0x1F600, 2)],
        })
        .bytes();
    let reported = inspect_emoji(&bytes).composable;
    assert!(!reported.accepted);
    assert_eq!(reported.reason, Some("variation_sequence"));
    let faces = [("text", text_face(500, &[0x41])), ("emoji", bytes)];
    let error = compose_error(&recipe(TEXT6, "emoji = { font = \"emoji\" }\n"), &faces);
    assert_eq!(error.code, "unsupported_composite_font");
    assert_eq!(error.message, reported.message.unwrap());
}
