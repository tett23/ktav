//! ADR 0034: BASE, GDEF and GPOS of composite fonts. Every face is
//! assembled in the test.

#[path = "support/layout_faces.rs"]
mod layout_faces;
use ktav_fonts::tempfile;

#[path = "support/adr0040_export.rs"]
mod adr0040_export;
use adr0040_export::export;
use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    compose::{Recipe, Source, SourceDocument},
    compose_ttf::allocate,
    sha256,
};
use layout_faces::{
    Coord, LangSys, LayoutFace, Obj, XA, XAD, base, base_axis, japanese_face, lang, latin_face,
    latin_gdef, layout, lookup, pair1, plain_face, script, single1, single2, single2_with, table,
    words,
};
use read_fonts::{
    FontRef, TableProvider,
    tables::gsub::{SingleSubst, SubstitutionSubtables},
};
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// Sources and recipes

const NOTICE: &[u8] = b"Copyright Fixture Authors. MIT permission notice.";

fn metadata(id: &str, bytes: &[u8]) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin: Origin::Catalog,
        family: id.into(),
        style: "Regular".into(),
        version: Some("1.0".into()),
        source: Some("Test fonts".into()),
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

const LATIN_ADJUSTMENT: &str = "font = \"latin\", size = 90, baseline = -10";

/// The recipe of the test design: kanji and punctuation from `jp` at 90%,
/// kana from `jp` at 95% from the center, latin at 90% a tenth lower.
fn recipe_with(kanji: &str, kana: &str) -> Recipe {
    let text = format!(
        "family = \"Layout Composite\"\n\
         kanji = {{ {kanji} }}\n\
         kana = {{ {kana} }}\n\
         fullwidth-punctuation = {{ {kanji} }}\n\
         fullwidth-symbols = {{ {kanji} }}\n\
         halfwidth-latin = {{ {LATIN_ADJUSTMENT} }}\n\
         halfwidth-digits = {{ {LATIN_ADJUSTMENT} }}\n\
         [[special]]\n\
         characters = \"\u{301}\u{308}\"\n\
         {}\n",
        LATIN_ADJUSTMENT.replace(", ", "\n")
    );
    Recipe::parse(&text).unwrap()
}

const KANJI: &str = "font = \"jp\", size = 90";
const KANA: &str = "font = \"jp\", size = 95, scale-from-center = true";

fn main_recipe() -> Recipe {
    recipe_with(KANJI, KANA)
}

fn main_faces() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("latin", latin_face().bytes()),
        ("jp", japanese_face().bytes()),
    ]
}

fn compose(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> Vec<u8> {
    with_faces(faces, |sources| {
        let allocations = allocate(recipe, sources).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        let report = export(recipe, sources, &allocations, &out).unwrap();
        std::fs::read(report.font).unwrap()
    })
}

fn main_output() -> Vec<u8> {
    compose(&main_recipe(), &main_faces())
}

/// The error of a recipe the composer refuses, after checking that no
/// output appeared.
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

fn word(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn int(data: &[u8], at: usize) -> i16 {
    word(data, at) as i16
}

fn long(data: &[u8], at: usize) -> usize {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

fn glyph_count(font: &[u8]) -> u16 {
    FontRef::new(font).unwrap().maxp().unwrap().num_glyphs()
}

fn cmap_glyph(font: &[u8], character: char) -> u16 {
    FontRef::new(font)
        .unwrap()
        .cmap()
        .unwrap()
        .map_codepoint(character as u32)
        .unwrap()
        .to_u32() as u16
}

/// The `vert` substitutions of the output.
fn vertical(font: &[u8]) -> BTreeMap<u16, u16> {
    let font = FontRef::new(font).unwrap();
    let gsub = font.gsub().unwrap();
    let features = gsub.feature_list().unwrap();
    let lookups = gsub.lookup_list().unwrap().lookups();
    let mut map = BTreeMap::new();
    for record in features.feature_records() {
        if record.feature_tag().to_be_bytes() != *b"vert" {
            continue;
        }
        let feature = record.feature(features.offset_data()).unwrap();
        for index in feature.lookup_list_indices() {
            let lookup = lookups.get(usize::from(index.get())).unwrap();
            let SubstitutionSubtables::Single(tables) = lookup.subtables().unwrap() else {
                panic!("vert is single");
            };
            for table in tables.iter() {
                let SingleSubst::Format2(table) = table.unwrap() else {
                    panic!("format 2");
                };
                for (from, to) in table
                    .coverage()
                    .unwrap()
                    .iter()
                    .zip(table.substitute_glyph_ids())
                {
                    map.insert(from.to_u32() as u16, to.get().to_u16());
                }
            }
        }
    }
    map
}

fn coverage_glyphs(data: &[u8], at: usize) -> Vec<u16> {
    match word(data, at) {
        1 => (0..usize::from(word(data, at + 2)))
            .map(|index| word(data, at + 4 + index * 2))
            .collect(),
        2 => (0..usize::from(word(data, at + 2)))
            .flat_map(|index| {
                let record = at + 4 + index * 6;
                word(data, record)..=word(data, record + 2)
            })
            .collect(),
        format => panic!("coverage format {format}"),
    }
}

fn class_glyphs(data: &[u8], at: usize) -> BTreeMap<u16, u16> {
    match word(data, at) {
        1 => {
            let first = word(data, at + 2);
            (0..word(data, at + 4))
                .map(|index| (first + index, word(data, at + 6 + usize::from(index) * 2)))
                .filter(|(_, class)| *class != 0)
                .collect()
        }
        2 => (0..usize::from(word(data, at + 2)))
            .flat_map(|index| {
                let record = at + 4 + index * 6;
                let class = word(data, record + 4);
                (word(data, record)..=word(data, record + 2)).map(move |glyph| (glyph, class))
            })
            .filter(|(_, class)| *class != 0)
            .collect(),
        format => panic!("class format {format}"),
    }
}

/// One output lookup, flattened from its extension subtables.
#[derive(Debug)]
struct OutLookup {
    kind: u16,
    flag: u16,
    mark_set: Option<u16>,
    glyphs: BTreeSet<u16>,
    anchors: Vec<(u16, i16, i16)>,
    /// (glyph, anchors in order) of base, mark and cursive records.
    anchored: Vec<(u16, Vec<(i16, i16)>)>,
    /// Single adjustments: (glyph, value format, values).
    singles: Vec<(u16, u16, Vec<i16>)>,
    /// Glyph pairs: (first, second, first value format, values).
    pairs: Vec<(u16, u16, u16, Vec<i16>)>,
    calls: Vec<u16>,
}

fn value_size(format: u16) -> usize {
    (format & 0xFF).count_ones() as usize * 2
}

fn values(data: &[u8], at: usize, format: u16) -> Vec<i16> {
    (0..(format & 0x0F).count_ones() as usize)
        .map(|index| int(data, at + index * 2))
        .collect()
}

fn read_anchor(data: &[u8], at: usize, out: &mut OutLookup) -> (i16, i16) {
    let anchor = (word(data, at), int(data, at + 2), int(data, at + 4));
    out.anchors.push(anchor);
    (anchor.1, anchor.2)
}

fn read_subtable(kind: u16, data: &[u8], at: usize, out: &mut OutLookup) {
    let format = word(data, at);
    match (kind, format) {
        (1, _) => {
            let glyphs = coverage_glyphs(data, at + word(data, at + 2) as usize);
            let value_format = word(data, at + 4);
            for (index, glyph) in glyphs.iter().enumerate() {
                let record = if format == 1 {
                    at + 6
                } else {
                    at + 8 + index * value_size(value_format)
                };
                out.singles
                    .push((*glyph, value_format, values(data, record, value_format)));
            }
            out.glyphs.extend(glyphs);
        }
        (2, 1) => {
            let firsts = coverage_glyphs(data, at + word(data, at + 2) as usize);
            let (format1, format2) = (word(data, at + 4), word(data, at + 6));
            let record_size = 2 + value_size(format1) + value_size(format2);
            for (index, first) in firsts.iter().enumerate() {
                let set = at + word(data, at + 10 + index * 2) as usize;
                for pair in 0..usize::from(word(data, set)) {
                    let record = set + 2 + pair * record_size;
                    let second = word(data, record);
                    out.glyphs.insert(second);
                    out.pairs
                        .push((*first, second, format1, values(data, record + 2, format1)));
                }
            }
            out.glyphs.extend(firsts);
        }
        (2, 2) => {
            out.glyphs
                .extend(coverage_glyphs(data, at + word(data, at + 2) as usize));
            out.glyphs
                .extend(class_glyphs(data, at + word(data, at + 8) as usize).keys());
            out.glyphs
                .extend(class_glyphs(data, at + word(data, at + 10) as usize).keys());
        }
        (3, 1) => {
            let glyphs = coverage_glyphs(data, at + word(data, at + 2) as usize);
            for (index, glyph) in glyphs.iter().enumerate() {
                let mut anchors = Vec::new();
                for side in 0..2 {
                    let offset = word(data, at + 6 + index * 4 + side * 2);
                    if offset != 0 {
                        anchors.push(read_anchor(data, at + offset as usize, out));
                    }
                }
                out.anchored.push((*glyph, anchors));
            }
            out.glyphs.extend(glyphs);
        }
        (4..=6, 1) => {
            let marks = coverage_glyphs(data, at + word(data, at + 2) as usize);
            let bases = coverage_glyphs(data, at + word(data, at + 4) as usize);
            let classes = usize::from(word(data, at + 6));
            let mark_array = at + word(data, at + 8) as usize;
            for (index, mark) in marks.iter().enumerate() {
                let record = mark_array + 2 + index * 4;
                let anchor = read_anchor(data, mark_array + word(data, record + 2) as usize, out);
                out.anchored.push((*mark, vec![anchor]));
            }
            let array = at + word(data, at + 10) as usize;
            for (index, base) in bases.iter().enumerate() {
                let mut anchors = Vec::new();
                if kind == 5 {
                    let attach = array + word(data, array + 2 + index * 2) as usize;
                    for component in 0..usize::from(word(data, attach)) {
                        for class in 0..classes {
                            let offset = word(data, attach + 2 + (component * classes + class) * 2);
                            if offset != 0 {
                                anchors.push(read_anchor(data, attach + offset as usize, out));
                            }
                        }
                    }
                } else {
                    for class in 0..classes {
                        let offset = word(data, array + 2 + (index * classes + class) * 2);
                        if offset != 0 {
                            anchors.push(read_anchor(data, array + offset as usize, out));
                        }
                    }
                }
                out.anchored.push((*base, anchors));
            }
            out.glyphs.extend(marks);
            out.glyphs.extend(bases);
        }
        (8, 3) => {
            let mut cursor = at + 2;
            for _ in 0..3 {
                let count = usize::from(word(data, cursor));
                for index in 0..count {
                    let offset = word(data, cursor + 2 + index * 2) as usize;
                    out.glyphs.extend(coverage_glyphs(data, at + offset));
                }
                cursor += 2 + count * 2;
            }
            let records = usize::from(word(data, cursor));
            for index in 0..records {
                out.calls.push(word(data, cursor + 4 + index * 4));
            }
        }
        other => panic!("unexpected output subtable {other:?}"),
    }
}

fn lookups(gpos: &[u8]) -> Vec<OutLookup> {
    let list = word(gpos, 8) as usize;
    (0..usize::from(word(gpos, list)))
        .map(|index| {
            let table = list + word(gpos, list + 2 + index * 2) as usize;
            assert_eq!(word(gpos, table), 9, "every output lookup is an extension");
            let flag = word(gpos, table + 2);
            let count = usize::from(word(gpos, table + 4));
            let mark_set = (flag & 0x10 != 0).then(|| word(gpos, table + 6 + count * 2));
            let mut out = OutLookup {
                kind: 0,
                flag,
                mark_set,
                glyphs: BTreeSet::new(),
                anchors: Vec::new(),
                anchored: Vec::new(),
                singles: Vec::new(),
                pairs: Vec::new(),
                calls: Vec::new(),
            };
            for subtable in 0..count {
                let extension = table + word(gpos, table + 6 + subtable * 2) as usize;
                assert_eq!(word(gpos, extension), 1);
                let kind = word(gpos, extension + 2);
                out.kind = kind;
                read_subtable(kind, gpos, extension + long(gpos, extension + 4), &mut out);
            }
            out
        })
        .collect()
}

/// (script, language or None, features as (tag, lookups), required).
type Selection = BTreeMap<([u8; 4], Option<[u8; 4]>), (Vec<([u8; 4], Vec<u16>)>, Option<u16>)>;

fn selection(gpos: &[u8]) -> Selection {
    let scripts = word(gpos, 4) as usize;
    let features = word(gpos, 6) as usize;
    let feature = |index: u16| -> ([u8; 4], Vec<u16>) {
        let record = features + 2 + usize::from(index) * 6;
        let tag: [u8; 4] = gpos[record..record + 4].try_into().unwrap();
        let table = features + word(gpos, record + 4) as usize;
        let lookups = (0..usize::from(word(gpos, table + 2)))
            .map(|lookup| word(gpos, table + 4 + lookup * 2))
            .collect();
        (tag, lookups)
    };
    let lang_sys = |at: usize| {
        let required = word(gpos, at + 2);
        let indices: Vec<_> = (0..usize::from(word(gpos, at + 4)))
            .map(|index| feature(word(gpos, at + 6 + index * 2)))
            .collect();
        (indices, (required != 0xFFFF).then_some(required))
    };
    let mut result = BTreeMap::new();
    for index in 0..usize::from(word(gpos, scripts)) {
        let record = scripts + 2 + index * 6;
        let tag: [u8; 4] = gpos[record..record + 4].try_into().unwrap();
        let script = scripts + word(gpos, record + 4) as usize;
        if word(gpos, script) != 0 {
            result.insert((tag, None), lang_sys(script + word(gpos, script) as usize));
        }
        for lang in 0..usize::from(word(gpos, script + 2)) {
            let record = script + 4 + lang * 6;
            let lang_tag: [u8; 4] = gpos[record..record + 4].try_into().unwrap();
            result.insert(
                (tag, Some(lang_tag)),
                lang_sys(script + word(gpos, record + 4) as usize),
            );
        }
    }
    result
}

/// The parts of the output `GDEF`.
struct OutGdef {
    classes: BTreeMap<u16, u16>,
    mark_attach: BTreeMap<u16, u16>,
    mark_sets: Vec<Vec<u16>>,
    carets: Vec<(u16, Vec<(u16, i16)>)>,
    attach_list: u16,
}

fn gdef(font: &[u8]) -> OutGdef {
    let data = table(font, b"GDEF").expect("GDEF");
    assert_eq!((word(&data, 0), word(&data, 2)), (1, 2), "GDEF version 1.2");
    let at = |field: usize| word(&data, field) as usize;
    let classes = if at(4) != 0 {
        class_glyphs(&data, at(4))
    } else {
        Default::default()
    };
    let mark_attach = if at(10) != 0 {
        class_glyphs(&data, at(10))
    } else {
        Default::default()
    };
    let mark_sets = if at(12) == 0 {
        Vec::new()
    } else {
        let sets = at(12);
        (0..usize::from(word(&data, sets + 2)))
            .map(|index| coverage_glyphs(&data, sets + long(&data, sets + 4 + index * 4)))
            .collect()
    };
    let carets = if at(8) == 0 {
        Vec::new()
    } else {
        let list = at(8);
        let glyphs = coverage_glyphs(&data, list + word(&data, list) as usize);
        glyphs
            .iter()
            .enumerate()
            .map(|(index, glyph)| {
                let lig = list + word(&data, list + 4 + index * 2) as usize;
                let values = (0..usize::from(word(&data, lig)))
                    .map(|caret| {
                        let value = lig + word(&data, lig + 2 + caret * 2) as usize;
                        (word(&data, value), int(&data, value + 2))
                    })
                    .collect();
                (*glyph, values)
            })
            .collect()
    };
    OutGdef {
        classes,
        mark_attach,
        mark_sets,
        carets,
        attach_list: word(&data, 6),
    }
}

// ---------------------------------------------------------------------------
// Shaping

type Shaped = Vec<(u32, [i32; 4])>;

#[derive(Clone, Copy)]
struct Props<'a> {
    vertical: bool,
    script: Option<&'a [u8; 4]>,
    language: Option<&'a str>,
}

const LATN: Props = Props {
    vertical: false,
    script: Some(b"Latn"),
    language: None,
};

fn shape(bytes: &[u8], text: &str, props: Props<'_>, features: &[(&[u8; 4], u32)]) -> Shaped {
    use sofel_font::{Font, HbScale, read::Tag};
    use sofel_shape::{
        Direction, Feature, Language, Scale, Script, SegmentProperties, ShapePlan, UnicodeBuffer,
        shape as sofel,
    };
    let face = Font::new(bytes, 0).unwrap();
    let mut buffer = UnicodeBuffer::new();
    let codepoints: Vec<u32> = text.chars().map(u32::from).collect();
    buffer.push_codepoints(&codepoints, 0, None);
    let segment = SegmentProperties {
        direction: Some(if props.vertical {
            Direction::Ttb
        } else {
            Direction::Ltr
        }),
        script: props.script.map(|tag| Script::from_iso15924(tag).unwrap()),
        language: props
            .language
            .map(|tag| Language::new(tag.as_bytes()).unwrap()),
    };
    let resolved = segment.guess(&buffer, None);
    let features: Vec<Feature> = features
        .iter()
        .map(|(tag, value)| Feature::new(Tag(**tag), *value))
        .collect();
    let plan = ShapePlan::new(face.default_instance(), resolved, &features);
    let scale = Scale::new(HbScale::unscaled(&face), 0, 0);
    let result = sofel(face.default_instance(), &scale, &plan, buffer);
    result
        .glyph_infos()
        .iter()
        .zip(result.glyph_positions())
        .map(|(info, position)| {
            (
                info.glyph,
                [
                    position.x_advance,
                    position.y_advance,
                    position.x_offset,
                    position.y_offset,
                ],
            )
        })
        .collect()
}

/// Checks that every position of the output is the source's times `scale`,
/// within `tolerance`.
fn assert_scaled(output: &Shaped, source: &Shaped, scale: f64, tolerance: f64, context: &str) {
    assert_eq!(output.len(), source.len(), "{context}");
    for ((_, out), (_, src)) in output.iter().zip(source) {
        for (o, s) in out.iter().zip(src) {
            assert!(
                (f64::from(*o) - f64::from(*s) * scale).abs() <= tolerance,
                "{context}: output {out:?}, source {src:?} x {scale}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// I1, I2, I8

#[test]
fn adr0034_i1_i8_output_layout_refers_to_existing_glyphs_with_format1_anchors() {
    let font = main_output();
    let count = glyph_count(&font);
    let gpos = table(&font, b"GPOS").expect("GPOS");
    let all = lookups(&gpos);
    assert!(!all.is_empty());
    for lookup in &all {
        assert!(
            lookup.glyphs.iter().all(|glyph| *glyph < count),
            "{lookup:?}"
        );
        assert!(lookup.anchors.iter().all(|(format, _, _)| *format == 1));
        assert!(
            lookup
                .calls
                .iter()
                .all(|call| usize::from(*call) < all.len())
        );
    }
    assert!(all.iter().any(|lookup| !lookup.anchors.is_empty()));
    let gdef = gdef(&font);
    assert!(gdef.classes.keys().all(|glyph| *glyph < count));
    assert!(gdef.mark_attach.keys().all(|glyph| *glyph < count));
    assert!(gdef.mark_sets.iter().flatten().all(|glyph| *glyph < count));
    assert!(gdef.carets.iter().all(|(glyph, _)| *glyph < count));
    assert_eq!(gdef.attach_list, 0);
}

/// ADR 0036 I2: a face has GDEF, no face has GPOS, and the output has the
/// GSUB of the Japanese face's single vert.
#[test]
fn adr0036_i2_gdef_without_gpos_comes_with_gsub() {
    let latin = LayoutFace::new(
        2000,
        &[0, 1200, 1200, 1100, 1000, 900, 0, 0],
        &layout_faces::LATIN,
    )
    .family("Fixture Latin")
    .table(b"GDEF", latin_gdef().bytes());
    let japanese = japanese_face()
        .without(b"GPOS")
        .without(b"GDEF")
        .without(b"BASE");
    let font = compose(
        &main_recipe(),
        &[("latin", latin.bytes()), ("jp", japanese.bytes())],
    );
    assert!(table(&font, b"GPOS").is_none());
    assert!(table(&font, b"GSUB").is_some());
    let gdef = table(&font, b"GDEF").expect("GDEF");
    assert_eq!(gdef[..4], [0, 1, 0, 2]);
    assert!(table(&font, b"BASE").is_none());
}

/// The region of each output glyph of the main output: 0 latin, 1 kanji
/// and punctuation, 2 kana.
fn regions(font: &[u8]) -> BTreeMap<u16, usize> {
    let vertical = vertical(font);
    let mut map = BTreeMap::new();
    for (characters, region) in [("AVTox\u{301}\u{308}", 0), ("一、\u{3099}", 1), ("あい", 2)] {
        for character in characters.chars() {
            let glyph = cmap_glyph(font, character);
            map.insert(glyph, region);
            if let Some(alternate) = vertical.get(&glyph) {
                map.insert(*alternate, region);
            }
        }
    }
    map
}

#[test]
fn adr0034_i2_each_lookup_stays_in_one_region() {
    let font = main_output();
    let regions = regions(&font);
    let gpos = table(&font, b"GPOS").unwrap();
    for lookup in lookups(&gpos) {
        let touched: BTreeSet<usize> = lookup
            .glyphs
            .iter()
            .map(|glyph| *regions.get(glyph).expect("a glyph of a region"))
            .collect();
        assert!(touched.len() <= 1, "{lookup:?}");
    }
}

#[test]
fn adr0034_i2_i5_no_adjustment_between_regions_of_one_face() {
    let font = main_output();
    let kana = Props {
        vertical: false,
        script: Some(b"Hani"),
        language: None,
    };
    // The source kerns 一 あ by -50, but they are in different regions.
    let on = shape(&font, "一あ", kana, &[]);
    let off = shape(&font, "一あ", kana, &[(b"kern", 0)]);
    assert_eq!(on, off);
    let source = shape(&japanese_face().bytes(), "一あ", kana, &[]);
    assert_eq!(source[0].1[0], 950);
}

// ---------------------------------------------------------------------------
// I3

#[test]
fn adr0034_i3_adjustments_scale_with_the_region() {
    let font = main_output();
    let source = latin_face().bytes();
    // 1000 / 2000 x 90%; the values of the face are multiples of 20.
    let scale = 0.45;
    for text in [
        "AV",
        "To",
        "Tx",
        "TV",
        "xx",
        "A\u{301}",
        "A\u{301}\u{308}",
        "o\u{301}",
    ] {
        let output = shape(&font, text, LATN, &[]);
        let expected = shape(&source, text, LATN, &[]);
        assert_scaled(&output, &expected, scale, 1.0, text);
    }
    // The kern of A V is -160 x 0.45.
    let pair = shape(&font, "AV", LATN, &[]);
    assert_eq!(pair[0].1[0], 540 - 72);
    // The mark sits on the format 2 anchor (600, 1500) of A.
    let mark = shape(&font, "A\u{301}", LATN, &[]);
    assert_eq!(
        &mark[1].1[2..],
        &[(600 - 60 - 1200) * 45 / 100, (1500 - 300) * 45 / 100]
    );
}

#[test]
fn adr0034_i3_vertical_copies_get_every_pair() {
    let font = main_output();
    let source = latin_face().bytes();
    let ttb = Props {
        vertical: true,
        script: Some(b"Latn"),
        language: None,
    };
    let output = shape(&font, "AV", ttb, &[(b"kern", 1)]);
    let expected = shape(&source, "AV", ttb, &[(b"kern", 1)]);
    assert_scaled(&output, &expected, 0.45, 1.0, "vertical AV");
    let gpos = table(&font, b"GPOS").unwrap();
    let vert = vertical(&font);
    let (a, v) = (cmap_glyph(&font, 'A'), cmap_glyph(&font, 'V'));
    let pairs: BTreeSet<(u16, u16)> = lookups(&gpos)
        .iter()
        .flat_map(|lookup| {
            lookup
                .pairs
                .iter()
                .map(|(first, second, _, _)| (*first, *second))
        })
        .collect();
    for first in [a, vert[&a]] {
        for second in [v, vert[&v]] {
            assert!(pairs.contains(&(first, second)), "{first} {second}");
        }
    }
}

#[test]
fn adr0034_i3_scripts_and_languages_select_like_each_face() {
    let font = main_output();
    let latin = latin_face().bytes();
    let japanese = japanese_face().bytes();
    for (script, language) in [
        (b"Latn", None),
        (b"Kana", None),
        (b"Kana", Some("ja")),
        (b"Hani", Some("ja")),
        (b"Grek", Some("tr")),
    ] {
        let props = Props {
            vertical: false,
            script: Some(script),
            language,
        };
        let context = format!("{script:?} {language:?}");
        let output = shape(&font, "AV", props, &[]);
        let expected = shape(&latin, "AV", props, &[]);
        assert_scaled(&output, &expected, 0.45, 1.0, &context);
        // The kana region scales by 95%; compare the kern adjustments.
        let adjustment = |bytes: &[u8]| -> i32 {
            shape(bytes, "あい", props, &[])[0].1[0]
                - shape(bytes, "あい", props, &[(b"kern", 0)])[0].1[0]
        };
        let source = adjustment(&japanese);
        assert!(
            (f64::from(adjustment(&font)) - f64::from(source) * 0.95).abs() <= 0.5,
            "{context}"
        );
    }
    // The face with JAN under DFLT keeps its JAN kern under kana.
    let japanese_props = Props {
        vertical: false,
        script: Some(b"Kana"),
        language: Some("ja"),
    };
    assert_eq!(shape(&font, "AV", japanese_props, &[])[0].1[0], 540 - 108);
    // The face with only hani and kana kerns under kana.
    let kana = Props {
        vertical: false,
        script: Some(b"Kana"),
        language: None,
    };
    assert_eq!(shape(&font, "あい", kana, &[])[0].1[0], 1000 - 38);
}

#[test]
fn adr0034_i3_i5_merges_same_tag_features_into_one_record() {
    let font = main_output();
    let gpos = table(&font, b"GPOS").unwrap();
    let selection = selection(&gpos);
    let (features, required) = &selection[&(*b"hani", None)];
    assert_eq!(*required, None);
    let kerns: Vec<_> = features.iter().filter(|(tag, _)| tag == b"kern").collect();
    assert_eq!(kerns.len(), 1);
    // The latin kern (lookups 0, 1, 3) and the two Japanese regions' kern.
    assert_eq!(kerns[0].1, vec![0, 1, 3, 8, 13]);
    let (features, _) = &selection[&(*b"hani", Some(*b"JAN "))];
    let kerns: Vec<_> = features.iter().filter(|(tag, _)| tag == b"kern").collect();
    assert_eq!(kerns[0].1, vec![5, 8, 13]);
    let scripts: BTreeSet<[u8; 4]> = selection.keys().map(|(script, _)| *script).collect();
    assert_eq!(
        scripts,
        BTreeSet::from([*b"DFLT", *b"hani", *b"kana", *b"latn"])
    );
}

#[test]
fn adr0034_i3_synthesizes_mark_classes_for_faces_without_gdef() {
    let japanese = japanese_face().without(b"GDEF");
    let font = compose(
        &main_recipe(),
        &[("latin", latin_face().bytes()), ("jp", japanese.bytes())],
    );
    let gdef = gdef(&font);
    assert_eq!(gdef.classes.get(&cmap_glyph(&font, '\u{3099}')), Some(&3));
    assert_eq!(gdef.classes.get(&cmap_glyph(&font, 'あ')), Some(&1));
    assert_eq!(gdef.classes.get(&cmap_glyph(&font, '\u{301}')), Some(&3));
    assert_eq!(gdef.classes.get(&cmap_glyph(&font, 'A')), Some(&1));
    let vertical = vertical(&font);
    assert_eq!(
        gdef.classes.get(&vertical[&cmap_glyph(&font, '、')]),
        Some(&1)
    );
}

// ---------------------------------------------------------------------------
// I4

/// The ends of the advance box of the first glyph in its own coordinates.
fn advance_box(shaped: &Shaped, vertical: bool) -> (f64, f64) {
    let [x_advance, y_advance, x_offset, y_offset] = shaped[0].1;
    if vertical {
        let top = -f64::from(y_offset);
        (top + f64::from(y_advance), top)
    } else {
        let left = -f64::from(x_offset);
        (left, left + f64::from(x_advance))
    }
}

#[test]
fn adr0034_i4_alternate_advances_map_the_advance_box() {
    let font = main_output();
    let source = japanese_face().bytes();
    // (text, vertical, feature, scale, offset of the mapped axis)
    let cases: [(&str, bool, &[u8; 4], f64, f64); 6] = [
        // Kana at 95% from the center: x moves by 500 x 5%.
        ("あ", false, b"palt", 0.95, 25.0),
        ("い", false, b"palt", 0.95, 25.0),
        ("あ", true, b"vpal", 0.95, 0.0),
        // Punctuation at 90%, not from the center.
        ("、", false, b"palt", 0.9, 0.0),
        ("、", false, b"halt", 0.9, 0.0),
        ("、", true, b"vpal", 0.9, 0.0),
    ];
    for (text, vertical, feature, scale, offset) in cases {
        let props = Props {
            vertical,
            script: Some(b"Hani"),
            language: None,
        };
        let output = shape(&font, text, props, &[(feature, 1)]);
        let expected = shape(&source, text, props, &[(feature, 1)]);
        let (low, high) = advance_box(&expected, vertical);
        let (out_low, out_high) = advance_box(&output, vertical);
        let context = format!("{text} {vertical} {}", String::from_utf8_lossy(feature));
        assert!(
            (out_low - (low * scale + offset)).abs() <= 1.0,
            "{context}: {out_low} {low}"
        );
        assert!(
            (out_high - (high * scale + offset)).abs() <= 1.0,
            "{context}: {out_high} {high}"
        );
        // The feature changes the box.
        assert_ne!(expected, shape(&source, text, props, &[]), "{context}");
    }
}

#[test]
fn adr0034_i4_alternate_advances_without_center_scaling_scale_the_values() {
    let font = main_output();
    let gpos = table(&font, b"GPOS").unwrap();
    let comma = cmap_glyph(&font, '、');
    let singles: Vec<_> = lookups(&gpos)
        .into_iter()
        .flat_map(|lookup| lookup.singles)
        .filter(|(glyph, _, _)| *glyph == comma)
        .collect();
    // palt (0, -500) and halt -500, times 90%.
    assert!(
        singles
            .iter()
            .any(|(_, _, values)| values == &vec![0, -450])
    );
    assert!(singles.iter().any(|(_, _, values)| values.contains(&-450)));
}

// ---------------------------------------------------------------------------
// I5

#[test]
fn adr0034_i5_mixed_runs_shape_like_separate_runs() {
    let font = main_output();
    for (props, runs) in [
        (LATN, vec!["AV", "一", "あい", "一", "To", "あ", "xx"]),
        (
            Props {
                vertical: false,
                script: Some(b"Kana"),
                language: Some("ja"),
            },
            vec!["あい", "AV", "一", "い", "A\u{301}"],
        ),
        (
            Props {
                vertical: true,
                script: Some(b"Hani"),
                language: None,
            },
            vec!["一", "あい", "、", "あ"],
        ),
    ] {
        let features: &[(&[u8; 4], u32)] = if props.vertical {
            &[(b"vkrn", 1), (b"vpal", 1)]
        } else {
            &[(b"palt", 1)]
        };
        let whole = shape(&font, &runs.concat(), props, features);
        let parts: Shaped = runs
            .iter()
            .flat_map(|run| shape(&font, run, props, features))
            .collect();
        assert_eq!(whole, parts, "{runs:?}");
    }
}

// ---------------------------------------------------------------------------
// I6

/// One axis of a `BASE`: tags, and per script (tag, default index,
/// (format, value) per coordinate, has MinMax, language count).
type OutAxis = (
    Vec<[u8; 4]>,
    Vec<([u8; 4], u16, Vec<(u16, i16)>, bool, u16)>,
);

fn base_axes(font: &[u8]) -> Option<(Option<OutAxis>, Option<OutAxis>)> {
    let data = table(font, b"BASE")?;
    assert_eq!((word(&data, 0), word(&data, 2)), (1, 0));
    let axis = |at: usize| -> Option<OutAxis> {
        if at == 0 {
            return None;
        }
        let tag_list = at + word(&data, at) as usize;
        let tags = (0..usize::from(word(&data, tag_list)))
            .map(|index| {
                let start = tag_list + 2 + index * 4;
                data[start..start + 4].try_into().unwrap()
            })
            .collect();
        let script_list = at + word(&data, at + 2) as usize;
        let scripts = (0..usize::from(word(&data, script_list)))
            .map(|index| {
                let record = script_list + 2 + index * 6;
                let tag = data[record..record + 4].try_into().unwrap();
                let script = script_list + word(&data, record + 4) as usize;
                let values = script + word(&data, script) as usize;
                let coords = (0..usize::from(word(&data, values + 2)))
                    .map(|coord| {
                        let at = values + word(&data, values + 4 + coord * 2) as usize;
                        (word(&data, at), int(&data, at + 2))
                    })
                    .collect();
                (
                    tag,
                    word(&data, values),
                    coords,
                    word(&data, script + 2) != 0,
                    word(&data, script + 4),
                )
            })
            .collect();
        Some((tags, scripts))
    };
    Some((axis(word(&data, 4) as usize), axis(word(&data, 6) as usize)))
}

#[test]
fn adr0034_i6_base_comes_from_the_kanji_face() {
    let tags = vec![*b"icfb", *b"icft", *b"ideo", *b"romn"];
    // Kanji at 90%: the ideographic face baselines scale, others stay.
    let (horizontal, vertical) = base_axes(&main_output()).unwrap();
    let scaled = vec![(1, -63), (1, 747), (1, -120), (1, 0)];
    assert_eq!(
        horizontal.unwrap(),
        (
            tags.clone(),
            vec![
                (*b"hani", 2, scaled.clone(), false, 0),
                (*b"latn", 3, scaled, false, 0)
            ]
        )
    );
    assert_eq!(
        vertical.unwrap(),
        (
            tags.clone(),
            vec![(
                *b"hani",
                2,
                vec![(1, 45), (1, 855), (1, 0), (1, 120)],
                false,
                0
            )]
        )
    );
    // Kanji with the default adjustment keeps every value.
    let font = compose(&recipe_with("font = \"jp\"", KANA), &main_faces());
    let (horizontal, _) = base_axes(&font).unwrap();
    assert_eq!(
        horizontal.unwrap().1[0],
        (
            *b"hani",
            2,
            vec![(1, -70), (1, 830), (1, -120), (1, 0)],
            false,
            0
        )
    );
    // Kanji 10% higher moves only icfb and icft.
    let font = compose(
        &recipe_with("font = \"jp\", baseline = 10", KANA),
        &main_faces(),
    );
    let (horizontal, vertical) = base_axes(&font).unwrap();
    assert_eq!(
        horizontal.unwrap().1[0].2,
        vec![(1, 30), (1, 930), (1, -120), (1, 0)]
    );
    assert_eq!(
        vertical.unwrap().1[0].2,
        vec![(1, 150), (1, 1050), (1, 0), (1, 120)]
    );
}

#[test]
fn adr0034_i6_no_base_without_one_in_the_kanji_face() {
    let font = compose(
        &main_recipe(),
        &[
            ("latin", latin_face().bytes()),
            ("jp", japanese_face().without(b"BASE").bytes()),
        ],
    );
    assert!(table(&font, b"BASE").is_none());
    assert!(table(&font, b"GPOS").is_some());
}

// ---------------------------------------------------------------------------
// I7

#[test]
fn adr0034_i7_mark_classes_are_distinct_per_region() {
    let font = main_output();
    let gdef = gdef(&font);
    let vertical = vertical(&font);
    // (region, source class) of each mark glyph and its vertical copy.
    let mut expected = BTreeMap::new();
    for (character, key) in [
        ('\u{301}', (0, 1)),
        ('\u{308}', (0, 2)),
        ('\u{3099}', (1, 1)),
    ] {
        let glyph = cmap_glyph(&font, character);
        expected.insert(glyph, key);
        if let Some(alternate) = vertical.get(&glyph) {
            expected.insert(*alternate, key);
        }
    }
    assert_eq!(
        gdef.mark_attach.keys().copied().collect::<BTreeSet<_>>(),
        expected.keys().copied().collect::<BTreeSet<_>>()
    );
    let mut classes: BTreeMap<(usize, u16), u16> = BTreeMap::new();
    for (glyph, key) in &expected {
        let class = gdef.mark_attach[glyph];
        assert_eq!(*classes.entry(*key).or_insert(class), class);
    }
    let distinct: BTreeSet<u16> = classes.values().copied().collect();
    assert_eq!(distinct.len(), classes.len());
    // The mark lookup's flag names the renumbered class of (latin, 1).
    let gpos = table(&font, b"GPOS").unwrap();
    let all = lookups(&gpos);
    assert_eq!(all[2].flag, classes[&(0, 1)] << 8);
    // The mark filtering set of mkmk holds the copies of U+0301 and U+0308.
    assert_eq!(all[6].flag & 0x10, 0x10);
    let set: BTreeSet<u16> = gdef.mark_sets[usize::from(all[6].mark_set.unwrap())]
        .iter()
        .copied()
        .collect();
    assert_eq!(
        set,
        expected
            .iter()
            .filter(|(_, (region, _))| *region == 0)
            .map(|(glyph, _)| *glyph)
            .collect()
    );
}

// ---------------------------------------------------------------------------
// I8 and the conversion of coordinates

#[test]
fn adr0034_i3_i8_anchors_take_the_glyph_transform() {
    let font = main_output();
    let gpos = table(&font, b"GPOS").unwrap();
    let all = lookups(&gpos);
    let vertical = vertical(&font);
    let a = cmap_glyph(&font, 'A');
    let anchors = |glyph: u16| -> Vec<(i16, i16)> {
        all[2]
            .anchored
            .iter()
            .filter(|(id, _)| *id == glyph)
            .flat_map(|(_, anchors)| anchors.clone())
            .collect()
    };
    // (600, 1500) x 0.45, 100 lower horizontally, 100 to the left vertically.
    assert_eq!(anchors(a), vec![(270, 575)]);
    assert_eq!(anchors(vertical[&a]), vec![(170, 675)]);
    // The format 3 anchor (40, 320) of U+0308 loses its device tables.
    let mark = cmap_glyph(&font, '\u{308}');
    assert_eq!(anchors(mark), vec![(18, 44)]);
    assert!(
        all.iter()
            .all(|lookup| lookup.anchors.iter().all(|anchor| anchor.0 == 1))
    );
}

#[test]
fn adr0034_i1_ligature_carets_become_format1() {
    let mut latin_gdef = latin_gdef();
    latin_gdef.carets = vec![(5, vec![Ok(400), Err(1)])];
    let latin = latin_face().table(b"GDEF", latin_gdef.bytes());
    let font = compose(
        &main_recipe(),
        &[("latin", latin.bytes()), ("jp", japanese_face().bytes())],
    );
    let gdef = gdef(&font);
    let x = cmap_glyph(&font, 'x');
    let vertical = vertical(&font);
    // 400 x 0.45, and point 1 of the triangle at x = 100.
    assert!(gdef.carets.contains(&(x, vec![(1, 180), (1, 45)])));
    // The vertical copy is 100 to the left.
    assert!(
        gdef.carets
            .contains(&(vertical[&x], vec![(1, 80), (1, -55)]))
    );
}

// ---------------------------------------------------------------------------
// Refusals

fn assert_refused(recipe: &Recipe, faces: &[(&str, Vec<u8>)], needle: &str) {
    let error = compose_error(recipe, faces);
    assert_eq!(
        error.code, "unsupported_composite_font",
        "{}",
        error.message
    );
    assert!(
        error.message.contains(needle),
        "{needle:?} not in {:?}",
        error.message
    );
}

fn required_face(family: &str, cmap: &[(u32, u16)]) -> LayoutFace {
    let gpos = layout(
        &[script(
            b"DFLT",
            Some(LangSys {
                required: Some(0),
                features: vec![],
            }),
            &[],
        )],
        &[(*b"kern", vec![0])],
        &[lookup(1, vec![single1(&[1], XA, &[10])])],
        false,
    );
    LayoutFace::new(1000, &[0, 1000], cmap)
        .family(family)
        .table(b"GPOS", gpos)
}

fn script_face(family: &str, cmap: &[(u32, u16)], tag: &[u8; 4]) -> LayoutFace {
    let gpos = layout(
        &[script(tag, Some(lang(&[0])), &[])],
        &[(*b"kern", vec![0])],
        &[lookup(1, vec![single1(&[1], XA, &[10])])],
        false,
    );
    LayoutFace::new(1000, &[0, 1000], cmap)
        .family(family)
        .table(b"GPOS", gpos)
}

fn two_face_recipe() -> Recipe {
    recipe_with("font = \"jp\"", "font = \"jp\"")
}

fn two_faces(latin: LayoutFace, japanese: LayoutFace) -> Vec<(&'static str, Vec<u8>)> {
    vec![("latin", latin.bytes()), ("jp", japanese.bytes())]
}

/// A latin face of the six latin characters and the two marks, and a
/// Japanese face of the five characters, each with the given GPOS.
fn latin_with(gpos: Vec<u8>) -> LayoutFace {
    latin_face().without(b"GDEF").table(b"GPOS", gpos)
}

#[test]
fn adr0034_stops_on_two_required_features() {
    let latin = required_face("Fixture Latin", &layout_faces::LATIN);
    let latin = LayoutFace {
        advances: vec![0, 1000, 1000, 1000, 1000, 1000, 0, 0],
        ..latin
    };
    let japanese = required_face("Fixture Japanese", &layout_faces::JAPANESE);
    let japanese = LayoutFace {
        advances: vec![0, 1000, 1000, 1000, 1000, 1000, 0],
        ..japanese
    };
    assert_refused(
        &two_face_recipe(),
        &two_faces(latin, japanese),
        "required feature",
    );
}

#[test]
fn adr0034_stops_on_old_and_new_script_tags() {
    let mut latin = script_face("Fixture Latin", &layout_faces::LATIN, b"deva");
    latin.advances = vec![0, 1000, 1000, 1000, 1000, 1000, 0, 0];
    let mut japanese = script_face("Fixture Japanese", &layout_faces::JAPANESE, b"dev2");
    japanese.advances = vec![0, 1000, 1000, 1000, 1000, 1000, 0];
    assert_refused(&two_face_recipe(), &two_faces(latin, japanese), "dev2");
}

#[test]
fn adr0034_stops_on_variation_data() {
    let variation_value = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"kern", vec![0])],
        &[lookup(1, vec![single2_with(XA | XAD, &[(1, &[10])], true)])],
        false,
    );
    let feature_variations = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"kern", vec![0])],
        &[lookup(1, vec![single1(&[1], XA, &[10])])],
        true,
    );
    let mut stored = latin_gdef();
    stored.store = true;
    for (latin, needle) in [
        (latin_with(variation_value), "VariationIndex"),
        (latin_with(feature_variations), "FeatureVariations"),
        (
            latin_face().table(b"GDEF", stored.bytes()),
            "ItemVariationStore",
        ),
    ] {
        assert_refused(&main_recipe(), &two_faces(latin, japanese_face()), needle);
    }
    let stored_base = base(
        Some(base_axis(
            &[*b"ideo"],
            &[(*b"hani", 0, vec![Coord::F1(-120)], false)],
        )),
        None,
        true,
    );
    assert_refused(
        &main_recipe(),
        &two_faces(latin_face(), japanese_face().table(b"BASE", stored_base)),
        "ItemVariationStore",
    );
}

#[test]
fn adr0034_stops_on_formats_it_cannot_carry() {
    let format3 = Obj::new().u16(3).bytes(&words(&[0, 0, 0]));
    let gpos = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"kern", vec![0])],
        &[lookup(1, vec![format3])],
        false,
    );
    assert_refused(
        &main_recipe(),
        &two_faces(latin_with(gpos), japanese_face()),
        "format",
    );
}

#[test]
fn adr0034_stops_on_alternate_advances_it_cannot_map() {
    // palt calls a pair adjustment.
    let pair = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"palt", vec![0])],
        &[lookup(
            2,
            vec![pair1(XA, 0, &[(1, vec![(2, &[-10][..], &[][..])])])],
        )],
        false,
    );
    // palt shares its lookup with kern.
    let shared = layout(
        &[script(b"DFLT", Some(lang(&[0, 1])), &[])],
        &[(*b"kern", vec![0]), (*b"palt", vec![0])],
        &[lookup(1, vec![single2(XA, &[(1, &[-10])])])],
        false,
    );
    for gpos in [pair, shared] {
        assert_refused(
            &main_recipe(),
            &two_faces(latin_with(gpos), japanese_face()),
            "palt",
        );
    }
}

#[test]
fn adr0034_stops_on_marks_in_a_region_without_gpos() {
    let recipe = Recipe::parse(&format!(
        "{}[[special]]\ncharacters = \"\u{3099}\u{309A}\"\nfont = \"plain\"\n",
        toml_of(&main_recipe())
    ))
    .unwrap();
    let mut faces = main_faces();
    faces.push(("plain", plain_face().without(b"GSUB").bytes()));
    assert_refused(&recipe, &faces, "U+3099");
}

/// Writes a recipe back as TOML.
fn toml_of(recipe: &Recipe) -> String {
    toml::to_string(recipe).unwrap()
}

// ---------------------------------------------------------------------------
// A1

#[test]
fn adr0034_a1_api_writes_base_gdef_and_gpos() {
    let font = main_output();
    for tag in [b"BASE", b"GDEF", b"GPOS"] {
        assert!(table(&font, tag).is_some());
    }
    // read-fonts reads the tables.
    let font = FontRef::new(&font).unwrap();
    assert!(font.gpos().unwrap().lookup_list().is_ok());
    assert!(font.gdef().unwrap().glyph_class_def().is_some());
    assert!(font.base().unwrap().horiz_axis().is_some());
}
