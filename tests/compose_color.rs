//! ADR 0032: color glyph tables of composite fonts. Every face is assembled
//! in the test.

#[path = "support/color_faces.rs"]
mod color_faces;
use ktav_fonts::tempfile;

use color_faces::{
    ColorFace, Paint, cbdt, cbdt_image, colr_v0, colr_v1, cpal, dupe, each_format, gzip, png, sbix,
    svg, unpack, words,
};
#[path = "support/adr0040_export.rs"]
mod adr0040_export;
use adr0040_export::export;
use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    compose::{Recipe, Source, SourceDocument},
    compose_ttf::allocate,
    sha256,
};
#[path = "support/sofel_reader.rs"]
mod sofel_reader;
use sofel_reader::{
    Cmap, FontRef, Glyph, GlyphId, covered, lookups,
    sofel::{self, gsub::SubstSubtable},
    subtables,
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

/// Six classes from the text face, and the given tail.
fn recipe(tail: &str) -> Recipe {
    let mut text = String::from("family = \"Color Composite\"\n");
    for name in [
        "kanji",
        "kana",
        "fullwidth-punctuation",
        "fullwidth-symbols",
        "halfwidth-latin",
        "halfwidth-digits",
    ] {
        text.push_str(&format!("{name} = {{ font = \"text\" }}\n"));
    }
    text.push_str(tail);
    Recipe::parse(&text).unwrap()
}

fn emoji(extra: &str) -> Recipe {
    recipe(&format!("emoji = {{ font = \"color\"{extra} }}\n"))
}

/// A special entry that takes `character` from the color face.
fn special(character: char, extra: &str) -> String {
    format!("[[special]]\ncharacters = \"{character}\"\nfont = \"color\"\n{extra}")
}

fn text_face() -> Vec<u8> {
    ColorFace::new(1000, &[0, 500], &[(0x41, 1)])
        .family("Fixture Text")
        .bytes()
}

fn faces(color: Vec<u8>) -> Vec<(&'static str, Vec<u8>)> {
    vec![("text", text_face()), ("color", color)]
}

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

/// The error of a recipe the composer refuses, after checking that no
/// output appeared (ADR 0032 I7).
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

fn table(font: &[u8], tag: &[u8; 4]) -> Option<Vec<u8>> {
    unpack(font)
        .into_iter()
        .find(|(name, _)| name == tag)
        .map(|(_, data)| data)
}

fn tags(font: &[u8]) -> BTreeSet<String> {
    unpack(font)
        .into_iter()
        .map(|(tag, _)| String::from_utf8_lossy(&tag).into_owned())
        .collect()
}

fn glyph_count(font: &[u8]) -> u16 {
    FontRef::new(font).unwrap().num_glyphs().unwrap()
}

fn cmap_glyph(font: &[u8], character: u32) -> u16 {
    FontRef::new(font)
        .unwrap()
        .cmap()
        .unwrap()
        .map_codepoint(character)
        .unwrap()
        .to_u32() as u16
}

/// The x extent of a glyph; 0 for an empty glyph.
fn width(font: &[u8], glyph: u16) -> u16 {
    let font = FontRef::new(font).unwrap();
    match font.glyph(GlyphId::new(u32::from(glyph))).unwrap() {
        Some(Glyph::Simple(outline)) => outline.x_max() as u16,
        Some(Glyph::Composite(_)) => panic!("unexpected composite"),
        None => 0,
    }
}

/// The glyphs that `cmap`, format 14 and `GSUB` refer to (ADR 0032 I8).
fn text_glyphs(bytes: &[u8]) -> BTreeSet<u16> {
    let font = FontRef::new(bytes).unwrap();
    let cmap = font.cmap().unwrap();
    let mut glyphs = BTreeSet::new();
    for (format, table) in cmap.formats() {
        match format {
            12 => {
                for (start, end, glyph) in Cmap::groups(table) {
                    for code in start..=end {
                        glyphs.insert((glyph + code - start) as u16);
                    }
                }
            }
            14 => {
                for selector in Cmap::variation_selectors(table) {
                    if let Some(mapped) = selector.mappings {
                        for (_, glyph) in mapped {
                            glyphs.insert(glyph.to_u32() as u16);
                        }
                    }
                }
            }
            other => panic!("unexpected cmap subtable {other}"),
        }
    }
    if font.table_data(b"GSUB").is_some() {
        for lookup in lookups(&font.gsub().unwrap()) {
            assert_eq!(
                sofel::gsub::effective_type(&lookup),
                1,
                "unexpected GSUB lookup"
            );
            for table in subtables(&lookup) {
                let SubstSubtable::SingleList {
                    coverage,
                    substitutes,
                } = table
                else {
                    panic!("unexpected single substitution");
                };
                glyphs.extend(
                    covered(&coverage)
                        .into_iter()
                        .map(|glyph| glyph.to_u32() as u16),
                );
                glyphs.extend(substitutes.iter().map(|glyph| glyph as u16));
            }
        }
    }
    glyphs
}

fn word(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn long(data: &[u8], at: usize) -> usize {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

fn offset24(data: &[u8], at: usize) -> usize {
    usize::from(data[at]) << 16 | usize::from(word(data, at + 1))
}

fn fixed(data: &[u8], at: usize) -> i32 {
    i32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

#[derive(Debug, Default)]
struct Colr {
    v0: BTreeMap<u16, Vec<(u16, u16)>>,
    roots: BTreeMap<u16, Paint>,
    layers: Vec<Paint>,
    clips: BTreeMap<u16, [i16; 4]>,
}

fn decode_paint(colr: &[u8], at: usize) -> Paint {
    let child = |position: usize| Box::new(decode_paint(colr, at + offset24(colr, at + position)));
    match colr[at] {
        1 => Paint::Layers(colr[at + 1], long(colr, at + 2) as u32),
        2 => Paint::Solid(word(colr, at + 1)),
        4 => {
            let line = at + offset24(colr, at + 1);
            assert_eq!(word(colr, line + 1), 2);
            Paint::Linear(
                [word(colr, line + 5), word(colr, line + 11)],
                std::array::from_fn(|index| word(colr, at + 4 + index * 2) as i16),
            )
        }
        10 => Paint::Glyph(word(colr, at + 4), child(1)),
        11 => Paint::ColrGlyph(word(colr, at + 1)),
        12 => {
            let affine = at + offset24(colr, at + 4);
            Paint::Transform(
                std::array::from_fn(|index| fixed(colr, affine + index * 4)),
                child(1),
            )
        }
        14 => Paint::Translate(
            word(colr, at + 4) as i16,
            word(colr, at + 6) as i16,
            child(1),
        ),
        format => panic!("unexpected paint format {format}"),
    }
}

fn read_colr(colr: &[u8]) -> Colr {
    let mut result = Colr::default();
    let base = long(colr, 4);
    let layer = long(colr, 8);
    for index in 0..usize::from(word(colr, 2)) {
        let at = base + index * 6;
        let first = usize::from(word(colr, at + 2));
        let layers = (first..first + usize::from(word(colr, at + 4)))
            .map(|layer_index| {
                let record = layer + layer_index * 4;
                (word(colr, record), word(colr, record + 2))
            })
            .collect();
        result.v0.insert(word(colr, at), layers);
    }
    if word(colr, 0) == 0 {
        return result;
    }
    let list = long(colr, 14);
    for index in 0..long(colr, list) {
        let at = list + 4 + index * 6;
        result.roots.insert(
            word(colr, at),
            decode_paint(colr, list + long(colr, at + 2)),
        );
    }
    let layer_list = long(colr, 18);
    if layer_list != 0 {
        result.layers = (0..long(colr, layer_list))
            .map(|index| decode_paint(colr, layer_list + long(colr, layer_list + 4 + index * 4)))
            .collect();
    }
    let clip_list = long(colr, 22);
    if clip_list != 0 {
        assert_eq!(colr[clip_list], 1);
        for index in 0..long(colr, clip_list + 1) {
            let at = clip_list + 5 + index * 7;
            let clip = clip_list + offset24(colr, at + 4);
            assert_eq!(colr[clip], 1);
            for glyph in word(colr, at)..=word(colr, at + 2) {
                result.clips.insert(
                    glyph,
                    std::array::from_fn(|corner| word(colr, clip + 1 + corner * 2) as i16),
                );
            }
        }
    }
    assert_eq!(long(colr, 26), 0);
    assert_eq!(long(colr, 30), 0);
    result
}

/// The bitmaps of a glyph: the ppem of each strike and the image.
type Bitmaps = Vec<([u8; 2], Vec<u8>)>;

/// The bitmaps of each glyph of `CBLC` and `CBDT`.
fn read_cbdt(cblc: &[u8], cbdt: &[u8]) -> BTreeMap<u16, Bitmaps> {
    let mut glyphs = BTreeMap::<u16, Vec<_>>::new();
    for strike in 0..long(cblc, 4) {
        let record = 8 + strike * 48;
        let ppem = [cblc[record + 44], cblc[record + 45]];
        let array = long(cblc, record);
        for entry in 0..long(cblc, record + 8) {
            let at = array + entry * 8;
            let (first, last) = (word(cblc, at), word(cblc, at + 2));
            assert!(word(cblc, record + 40) <= first && last <= word(cblc, record + 42));
            let sub = array + long(cblc, at + 4);
            let data = long(cblc, sub + 4);
            for (index, glyph) in (first..=last).enumerate() {
                let (start, end) = match word(cblc, sub) {
                    1 => (
                        long(cblc, sub + 8 + index * 4),
                        long(cblc, sub + 12 + index * 4),
                    ),
                    2 => {
                        let size = long(cblc, sub + 8);
                        (index * size, (index + 1) * size)
                    }
                    format => panic!("unexpected index format {format}"),
                };
                if start < end {
                    glyphs
                        .entry(glyph)
                        .or_default()
                        .push((ppem, cbdt[data + start..data + end].to_vec()));
                }
            }
        }
    }
    glyphs
}

/// The glyph data of the first `sbix` strike.
fn read_sbix(sbix: &[u8], count: u16) -> BTreeMap<u16, Vec<u8>> {
    assert_eq!(long(sbix, 4), 1);
    let strike = long(sbix, 8);
    (0..count)
        .filter_map(|glyph| {
            let start = strike + long(sbix, strike + 4 + usize::from(glyph) * 4);
            let end = strike + long(sbix, strike + 8 + usize::from(glyph) * 4);
            (start < end).then(|| (glyph, sbix[start..end].to_vec()))
        })
        .collect()
}

/// The `SVG ` records: (start, end, document).
fn read_svg(table: &[u8]) -> Vec<(u16, u16, String)> {
    let list = long(table, 2);
    (0..usize::from(word(table, list)))
        .map(|index| {
            let at = list + 2 + index * 12;
            let offset = list + long(table, at + 4);
            let length = long(table, at + 8);
            (
                word(table, at),
                word(table, at + 2),
                String::from_utf8(table[offset..offset + length].to_vec()).unwrap(),
            )
        })
        .collect()
}

/// Checks that every glyph a color table refers to is in the output (ADR 0032 I2).
fn assert_references_exist(font: &[u8]) {
    let count = glyph_count(font);
    let mut references = BTreeSet::new();
    if let Some(colr) = table(font, b"COLR") {
        let colr = read_colr(&colr);
        fn paint_glyphs(paint: &Paint, glyphs: &mut BTreeSet<u16>) {
            match paint {
                Paint::Glyph(glyph, child) => {
                    glyphs.insert(*glyph);
                    paint_glyphs(child, glyphs);
                }
                Paint::ColrGlyph(glyph) => {
                    glyphs.insert(*glyph);
                }
                Paint::Transform(_, child) | Paint::Translate(_, _, child) => {
                    paint_glyphs(child, glyphs)
                }
                _ => {}
            }
        }
        for (glyph, layers) in &colr.v0 {
            references.insert(*glyph);
            references.extend(layers.iter().map(|(layer, _)| *layer));
        }
        for (glyph, root) in &colr.roots {
            references.insert(*glyph);
            paint_glyphs(root, &mut references);
        }
        for paint in &colr.layers {
            paint_glyphs(paint, &mut references);
        }
        references.extend(colr.clips.keys());
    }
    if let (Some(cblc), Some(cbdt)) = (table(font, b"CBLC"), table(font, b"CBDT")) {
        references.extend(read_cbdt(&cblc, &cbdt).keys());
    }
    if let Some(sbix) = table(font, b"sbix") {
        for (glyph, data) in read_sbix(&sbix, count) {
            references.insert(glyph);
            if &data[4..8] == b"dupe" {
                references.insert(word(&data, 8));
            }
        }
    }
    if let Some(svg) = table(font, b"SVG ") {
        for (start, end, _) in read_svg(&svg) {
            references.extend(start..=end);
        }
    }
    assert!(
        references.iter().all(|&glyph| glyph < count),
        "{references:?} within {count}"
    );
}

const FE: [i32; 6] = [0x10000, 0, 0, 0x10000, 0, 0];

fn matrix(scale: f64, dx: f64, dy: f64) -> [i32; 6] {
    let fixed = |value: f64| (value * 65536.0).round() as i32;
    [fixed(scale), 0, 0, fixed(scale), fixed(dx), fixed(dy)]
}

// ---------------------------------------------------------------------------
// ADR 0036 I7 (ADR 0032 I1)

/// The allocations of a composition: each character and its class.
fn allocations(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> Vec<String> {
    with_faces(faces, |sources| {
        allocate(recipe, sources)
            .unwrap()
            .iter()
            .map(|allocation| format!("{:?} {:?}", allocation.character, allocation.class))
            .collect()
    })
}

#[test]
fn adr0036_i7_outputs_without_color_tables_have_none() {
    let plain = ColorFace::new(2000, &[0, 900, 600], &[(0x1F600, 1), (0x1F601, 2)]).bytes();
    for extra in ["", ", baseline = 10"] {
        let recipe = emoji(extra);
        let faces = faces(plain.clone());
        // Recorded from the composer before ADR 0036 (commit 029a6de).
        assert_eq!(allocations(&recipe, &faces), ALLOCATIONS, "{extra}");
        let (font, json) = compose(&recipe, &faces);
        for tag in [b"COLR", b"CPAL", b"CBDT", b"CBLC", b"sbix", b"SVG "] {
            assert!(
                table(&font, tag).is_none(),
                "{extra} {}",
                String::from_utf8_lossy(tag)
            );
        }
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value.get("color").is_none(), "{extra}");
    }
}

const ALLOCATIONS: [&str; 3] = ["'A' HalfwidthLatin", "'😀' Emoji", "'😁' Emoji"];

// ---------------------------------------------------------------------------
// COLR version 0

fn colr0_face(bases: &[(u16, &[(u16, u16)])], cmap: &[(u32, u16)]) -> Vec<u8> {
    ColorFace::new(1000, &[0, 900, 800, 300, 200], cmap)
        .table(b"COLR", colr_v0(bases))
        .table(b"CPAL", cpal(3))
        .bytes()
}

#[test]
fn adr0032_i2_i4_colr_v0_glyph_gets_its_layer_glyph() {
    let face = colr0_face(&[(1, &[(3, 2)])], &[(0x1F600, 1)]);
    let (font, json) = compose(&emoji(""), &faces(face));
    let colr = read_colr(&table(&font, b"COLR").unwrap());
    let glyph = cmap_glyph(&font, 0x1F600);
    let layers = &colr.v0[&glyph];
    assert_eq!(layers.len(), 1);
    let (layer, palette) = layers[0];
    assert_eq!(palette, 2);
    assert_ne!(layer, glyph);
    assert_eq!(width(&font, layer), 300);
    assert_eq!(table(&font, b"CPAL").unwrap(), cpal(3));
    assert!(!text_glyphs(&font).contains(&layer));
    assert_references_exist(&font);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["color"]["font"], "color");
    assert_eq!(
        value["color"]["tables"],
        serde_json::json!(["COLR", "CPAL"])
    );
}

#[test]
fn adr0032_i2_i4_colr_v0_glyphs_with_one_adjustment_share_the_layer_glyph() {
    let face = colr0_face(
        &[(1, &[(3, 0), (4, 1)]), (2, &[(3, 2)])],
        &[(0x1F600, 1), (0x1F601, 2)],
    );
    let (font, _) = compose(&emoji(""), &faces(face));
    let colr = read_colr(&table(&font, b"COLR").unwrap());
    let first = &colr.v0[&cmap_glyph(&font, 0x1F600)];
    let second = &colr.v0[&cmap_glyph(&font, 0x1F601)];
    assert_eq!(
        first
            .iter()
            .map(|(_, palette)| *palette)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    assert_eq!(
        first
            .iter()
            .map(|(layer, _)| width(&font, *layer))
            .collect::<Vec<_>>(),
        [300, 200]
    );
    assert_eq!(second, &[(first[0].0, 2)]);
    assert_eq!(glyph_count(&font), 1 + 3 + 2);
    assert_references_exist(&font);
}

#[test]
fn adr0032_i2_i4_colr_v0_glyphs_with_two_adjustments_get_two_layer_glyphs() {
    let face = colr0_face(
        &[(1, &[(3, 0)]), (2, &[(3, 1)])],
        &[(0x1F600, 1), (0x1F601, 2)],
    );
    let recipe = recipe(&format!(
        "emoji = {{ font = \"color\" }}\n{}",
        special('\u{1F601}', "size = 50\n")
    ));
    let (font, _) = compose(&recipe, &faces(face));
    let colr = read_colr(&table(&font, b"COLR").unwrap());
    let (first, _) = colr.v0[&cmap_glyph(&font, 0x1F600)][0];
    let (second, palette) = colr.v0[&cmap_glyph(&font, 0x1F601)][0];
    assert_ne!(first, second);
    assert_eq!(palette, 1);
    assert_eq!(width(&font, first), 300);
    assert_eq!(width(&font, second), 150);
    assert_references_exist(&font);
}

#[test]
fn adr0032_i2_i8_colr_v0_layer_glyph_of_a_character_is_another_glyph() {
    let face = colr0_face(&[(1, &[(3, 0)])], &[(0x1F600, 1), (0x1F602, 3)]);
    let (font, _) = compose(&emoji(""), &faces(face));
    let colr = read_colr(&table(&font, b"COLR").unwrap());
    let (layer, _) = colr.v0[&cmap_glyph(&font, 0x1F600)][0];
    let mapped = cmap_glyph(&font, 0x1F602);
    assert_ne!(layer, mapped);
    assert_eq!(width(&font, layer), width(&font, mapped));
    assert!(!text_glyphs(&font).contains(&layer));
    assert!(!colr.v0.contains_key(&mapped));
    assert_references_exist(&font);
}

// ---------------------------------------------------------------------------
// COLR version 1

#[test]
fn adr0032_i2_i5_colr_v1_wraps_roots_in_the_glyph_transform() {
    let source_root = Paint::Glyph(3, Box::new(Paint::Linear([0, 1], [0, 0, 2000, 0, 0, 2000])));
    let face = ColorFace::new(2000, &[0, 0, 0, 300], &[(0x1F600, 1)])
        .table(
            b"COLR",
            colr_v1(
                &[(1, source_root)],
                &[],
                &[(1, [1, -201, 1999, 1799])],
                false,
            ),
        )
        .table(b"CPAL", cpal(2))
        .bytes();
    for (extra, transform, clip) in [
        ("", matrix(0.5, 0.0, 0.0), [0, -101, 1000, 900]),
        (", size = 50", matrix(0.25, 0.0, 0.0), [0, -51, 500, 450]),
        (
            ", baseline = 10",
            matrix(0.5, 0.0, 100.0),
            [0, -1, 1000, 1000],
        ),
    ] {
        let (font, _) = compose(&emoji(extra), &faces(face.clone()));
        let colr = read_colr(&table(&font, b"COLR").unwrap());
        let glyph = cmap_glyph(&font, 0x1F600);
        let Paint::Transform(actual, child) = &colr.roots[&glyph] else {
            panic!("{extra}: the root is not a PaintTransform");
        };
        assert_eq!(actual, &transform, "{extra}");
        let Paint::Glyph(outline, gradient) = child.as_ref() else {
            panic!("{extra}: the child is not a PaintGlyph");
        };
        assert_eq!(
            gradient.as_ref(),
            &Paint::Linear([0, 1], [0, 0, 2000, 0, 0, 2000])
        );
        // The outline keeps the coordinates of the source face.
        assert_eq!(width(&font, *outline), 300, "{extra}");
        assert!(!text_glyphs(&font).contains(outline));
        assert_eq!(colr.clips[&glyph], clip, "{extra}");
        assert_references_exist(&font);
    }
}

#[test]
fn adr0032_i2_i5_colr_v1_renumbers_layers_and_keeps_the_graph() {
    let layers = [
        Paint::Glyph(4, Box::new(Paint::Solid(0))),
        Paint::Glyph(3, Box::new(Paint::Solid(1))),
        Paint::Glyph(4, Box::new(Paint::Solid(2))),
    ];
    let face = ColorFace::new(1000, &[0, 0, 0, 300, 200], &[(0x1F600, 2)])
        .table(
            b"COLR",
            colr_v1(
                &[
                    (1, Paint::Layers(1, 0)),
                    (2, Paint::Translate(5, -5, Box::new(Paint::Layers(2, 1)))),
                ],
                &layers,
                &[],
                false,
            ),
        )
        .table(b"CPAL", cpal(3))
        .bytes();
    let (font, _) = compose(&emoji(""), &faces(face));
    let colr = read_colr(&table(&font, b"COLR").unwrap());
    let glyph = cmap_glyph(&font, 0x1F600);
    assert_eq!(colr.roots.len(), 1);
    let Paint::Transform(transform, child) = &colr.roots[&glyph] else {
        panic!("the root is not a PaintTransform");
    };
    assert_eq!(transform, &FE);
    assert_eq!(
        child.as_ref(),
        &Paint::Translate(5, -5, Box::new(Paint::Layers(2, 0)))
    );
    let [Paint::Glyph(three, first), Paint::Glyph(four, second)] = &colr.layers[..] else {
        panic!("unexpected layers {:?}", colr.layers);
    };
    assert_eq!(
        (width(&font, *three), first.as_ref()),
        (300, &Paint::Solid(1))
    );
    assert_eq!(
        (width(&font, *four), second.as_ref()),
        (200, &Paint::Solid(2))
    );
    assert_references_exist(&font);
}

#[test]
fn adr0032_i2_i5_i8_colr_v1_paint_colr_glyph_targets_stay_unwrapped() {
    let face = ColorFace::new(2000, &[0, 0, 0, 300], &[(0x1F600, 1), (0x1F601, 2)])
        .table(
            b"COLR",
            colr_v1(
                &[
                    (1, Paint::ColrGlyph(2)),
                    (2, Paint::Glyph(3, Box::new(Paint::Solid(0)))),
                ],
                &[],
                &[(2, [0, 0, 500, 500])],
                false,
            ),
        )
        .table(b"CPAL", cpal(1))
        .bytes();
    let (font, _) = compose(&emoji(""), &faces(face));
    let colr = read_colr(&table(&font, b"COLR").unwrap());
    let (first, second) = (cmap_glyph(&font, 0x1F600), cmap_glyph(&font, 0x1F601));
    let half = matrix(0.5, 0.0, 0.0);
    let Paint::Transform(transform, child) = &colr.roots[&first] else {
        panic!("the root is not a PaintTransform");
    };
    assert_eq!(transform, &half);
    let Paint::ColrGlyph(target) = child.as_ref() else {
        panic!("the child is not a PaintColrGlyph");
    };
    assert_ne!(*target, second);
    let Paint::Glyph(outline, solid) = &colr.roots[target] else {
        panic!("the target root is not the source PaintGlyph");
    };
    assert_eq!(solid.as_ref(), &Paint::Solid(0));
    assert_eq!(
        colr.roots[&second],
        Paint::Transform(
            half,
            Box::new(Paint::Glyph(*outline, Box::new(Paint::Solid(0))))
        )
    );
    assert_eq!(colr.clips[target], [0, 0, 500, 500]);
    assert_eq!(colr.clips[&second], [0, 0, 250, 250]);
    let text = text_glyphs(&font);
    assert!(!text.contains(target) && !text.contains(outline));
    assert_references_exist(&font);
}

// ---------------------------------------------------------------------------
// CBDT

fn cbdt_face(cmap: &[(u32, u16)]) -> Vec<u8> {
    let (cblc, cbdt_table) = cbdt(&[(1, cbdt_image(1)), (2, cbdt_image(2))]);
    ColorFace::new(2048, &[0, 0, 0], cmap)
        .without_outlines()
        .table(b"CBLC", cblc)
        .table(b"CBDT", cbdt_table)
        .bytes()
}

#[test]
fn adr0032_i2_i3_cbdt_glyphs_keep_their_bitmaps_without_outlines() {
    let face = cbdt_face(&[(0x1F600, 1), (0x1F601, 2)]);
    let (font, _) = compose(&emoji(""), &faces(face));
    let bitmaps = read_cbdt(
        &table(&font, b"CBLC").unwrap(),
        &table(&font, b"CBDT").unwrap(),
    );
    for (character, seed) in [(0x1F600, 1), (0x1F601, 2)] {
        let glyph = cmap_glyph(&font, character);
        assert_eq!(width(&font, glyph), 0);
        assert_eq!(bitmaps[&glyph], [([109, 109], cbdt_image(seed))]);
        assert_eq!(
            FontRef::new(&font)
                .unwrap()
                .hmtx()
                .unwrap()
                .advance(GlyphId::new(u32::from(glyph))),
            Some(1000)
        );
    }
    assert_eq!(bitmaps.len(), 2);
    assert_references_exist(&font);
}

#[test]
fn adr0032_i7_a2_cbdt_glyphs_refuse_a_size_of_99() {
    let face = cbdt_face(&[(0x1F600, 1)]);
    let error = compose_error(&emoji(", size = 99"), &faces(face));
    assert_eq!(error.font_id.as_deref(), Some("color"));
    assert!(error.message.contains("size 99%"), "{}", error.message);
}

// ---------------------------------------------------------------------------
// sbix

fn sbix_face(units: u16, cmap: &[(u32, u16)], glyphs: &[(u16, color_faces::SbixGlyph)]) -> Vec<u8> {
    ColorFace::new(units, &[0, 0, 0, 0], cmap)
        .without_outlines()
        .table(b"sbix", sbix(4, glyphs))
        .bytes()
}

#[test]
fn adr0032_i7_sbix_glyphs_without_images_take_a_size_of_99() {
    let face = sbix_face(1000, &[(0x1F600, 2)], &[(1, png((0, 0), 1))]);
    let (font, _) = compose(&emoji(", size = 99"), &faces(face));
    assert!(table(&font, b"sbix").is_none());
}

#[test]
fn adr0032_i7_a2_sbix_images_refuse_a_baseline_of_1() {
    let face = sbix_face(1000, &[(0x1F600, 1)], &[(1, png((0, 0), 1))]);
    let error = compose_error(&emoji(", baseline = 1"), &faces(face));
    assert_eq!(error.font_id.as_deref(), Some("color"));
    assert!(error.message.contains("baseline 1%"), "{}", error.message);
}

#[test]
fn adr0032_i2_i3_i8_sbix_dupe_refers_to_an_added_glyph() {
    let face = sbix_face(
        1000,
        &[(0x1F600, 1), (0x1F601, 2)],
        &[(1, dupe(2)), (2, png((0, 0), 2))],
    );
    let (font, _) = compose(&emoji(""), &faces(face));
    let images = read_sbix(&table(&font, b"sbix").unwrap(), glyph_count(&font));
    let first = cmap_glyph(&font, 0x1F600);
    let second = cmap_glyph(&font, 0x1F601);
    let data = &images[&first];
    assert_eq!(&data[4..8], b"dupe");
    let target = word(data, 8);
    assert_ne!(target, second);
    assert!(!text_glyphs(&font).contains(&target));
    let expected = [&[0, 0, 0, 0][..], b"png ", &[0x89, b'P', b'N', b'G', 2]].concat();
    assert_eq!(images[&target], expected);
    assert_eq!(images[&second], expected);
    assert_eq!(&table(&font, b"sbix").unwrap()[..4], &words(&[1, 1])[..]);
    assert_references_exist(&font);
}

#[test]
fn adr0032_i3_sbix_keeps_origin_offsets_with_the_kanji_face_units() {
    let face = sbix_face(1000, &[(0x1F600, 1)], &[(1, png((20, 0), 1))]);
    let (font, _) = compose(&emoji(""), &faces(face));
    let images = read_sbix(&table(&font, b"sbix").unwrap(), glyph_count(&font));
    assert_eq!(
        images[&cmap_glyph(&font, 0x1F600)],
        [&words(&[20, 0])[..], b"png ", &[0x89, b'P', b'N', b'G', 1]].concat()
    );
}

#[test]
fn adr0032_i7_a2_sbix_refuses_origin_offsets_with_other_units() {
    let face = sbix_face(2048, &[(0x1F600, 1)], &[(1, png((20, 0), 1))]);
    let error = compose_error(&emoji(""), &faces(face));
    assert_eq!(error.font_id.as_deref(), Some("color"));
    assert!(error.message.contains("origin offset"), "{}", error.message);
}

// ---------------------------------------------------------------------------
// SVG

const SVG_HEAD: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\">";

fn svg_face(units: u16, cmap: &[(u32, u16)], document: Vec<u8>, records: &[(u16, u16)]) -> Vec<u8> {
    let records: Vec<_> = records
        .iter()
        .map(|&(start, end)| (start, end, 0))
        .collect();
    ColorFace::new(units, &[0, 900, 800, 700], cmap)
        .table(b"SVG ", svg(&[document], &records))
        .bytes()
}

fn two_glyph_document() -> Vec<u8> {
    format!(
        "{SVG_HEAD}<g id=\"glyph1\"><path d=\"M1\"/></g>\
         <path id=\"glyph2\" transform=\"rotate(5)\" d=\"M2\"/></svg>"
    )
    .into_bytes()
}

/// The identifiers of glyph elements in a document, with the element text.
fn glyph_ids(document: &str) -> Vec<(u16, String)> {
    document
        .match_indices("id=\"glyph")
        .map(|(at, _)| {
            let rest = &document[at + 9..];
            let number = rest[..rest.find('"').unwrap()].parse().unwrap();
            let start = document[..at].rfind('<').unwrap();
            let end = at + document[at..].find('>').unwrap();
            (number, document[start..=end].to_owned())
        })
        .collect()
}

#[test]
fn adr0032_i2_i6_i8_svg_document_brings_its_other_glyphs() {
    let face = svg_face(2000, &[(0x1F600, 1)], two_glyph_document(), &[(1, 2)]);
    let (font, _) = compose(&emoji(""), &faces(face));
    let records = read_svg(&table(&font, b"SVG ").unwrap());
    let glyph = cmap_glyph(&font, 0x1F600);
    assert_eq!(records.len(), 2);
    let ids = glyph_ids(&records[0].2);
    for (start, end, document) in &records {
        assert_eq!(start, end);
        assert_eq!(
            glyph_ids(document)
                .iter()
                .filter(|(number, _)| number == start)
                .count(),
            1
        );
    }
    let added = records
        .iter()
        .map(|(start, _, _)| *start)
        .find(|&start| start != glyph)
        .unwrap();
    assert!(!text_glyphs(&font).contains(&added));
    assert_eq!(width(&font, added), 400);
    let element = |number| &ids.iter().find(|(id, _)| *id == number).unwrap().1;
    assert!(element(glyph).contains("transform=\"matrix(0.5 0 0 0.5 0 0)\""));
    assert!(element(added).contains("transform=\"matrix(0.5 0 0 0.5 0 0) rotate(5)\""));
    assert_references_exist(&font);
}

#[test]
fn adr0032_i6_svg_swaps_identifiers_without_swapping_contents() {
    // 'A' takes output glyph 1, U+1F600 (source glyph 3) output glyph 2, and
    // source glyph 2 of the same document output glyph 3.
    let document =
        format!("{SVG_HEAD}<path id=\"glyph2\" d=\"M2\"/><path id=\"glyph3\" d=\"M3\"/></svg>");
    let face = svg_face(1000, &[(0x1F600, 3)], document.into_bytes(), &[(2, 3)]);
    let (font, _) = compose(&emoji(", size = 50"), &faces(face));
    assert_eq!(cmap_glyph(&font, 0x1F600), 2);
    let records = read_svg(&table(&font, b"SVG ").unwrap());
    let ids = glyph_ids(&records[0].2);
    assert_eq!(ids.len(), 2);
    let element = |number| &ids.iter().find(|(id, _)| *id == number).unwrap().1;
    assert!(element(2).contains("d=\"M3\""));
    assert!(element(2).contains("matrix(0.5 0 0 0.5 0 0)"));
    assert!(element(3).contains("d=\"M2\""));
    assert!(element(3).contains("matrix(1 0 0 1 0 0)"));
}

#[test]
fn adr0032_i6_svg_gzip_documents_become_plain_text() {
    let document = format!("{SVG_HEAD}<path id=\"glyph1\" d=\"M1\"/></svg>");
    let face = svg_face(1000, &[(0x1F600, 1)], gzip(document.as_bytes()), &[(1, 1)]);
    let (font, _) = compose(&emoji(""), &faces(face));
    let records = read_svg(&table(&font, b"SVG ").unwrap());
    let glyph = cmap_glyph(&font, 0x1F600);
    assert_eq!(records.len(), 1);
    assert!(records[0].2.starts_with("<svg"));
    assert_eq!(glyph_ids(&records[0].2)[0].0, glyph);
}

#[test]
fn adr0032_i7_a2_svg_refuses_documents_it_cannot_transform() {
    for (head, body, reason) in [
        (
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 1000\">",
            "",
            "viewBox",
        ),
        (
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1000\">",
            "",
            "width",
        ),
        (
            SVG_HEAD,
            "<use href=\"#glyph3\"/>",
            "refers to a glyph element",
        ),
    ] {
        let document = format!("{head}<path id=\"glyph1\" d=\"M1\"/>{body}</svg>");
        let face = svg_face(1000, &[(0x1F600, 1)], document.into_bytes(), &[(1, 1)]);
        let error = compose_error(&emoji(""), &faces(face));
        assert_eq!(error.font_id.as_deref(), Some("color"));
        assert!(error.message.contains(reason), "{}", error.message);
    }
}

#[test]
fn adr0032_i7_a2_svg_glyphs_refuse_a_second_output_glyph() {
    let document = format!("{SVG_HEAD}<path id=\"glyph1\" d=\"M1\"/></svg>").into_bytes();
    let face = svg_face(
        1000,
        &[(0x1F600, 1), (0x1F601, 1)],
        document.clone(),
        &[(1, 1)],
    );
    let two_adjustments = recipe(&format!(
        "emoji = {{ font = \"color\" }}\n{}",
        special('\u{1F601}', "size = 90\n")
    ));
    let face_once = svg_face(1000, &[(0x1F600, 1)], document, &[(1, 1)]);
    for (recipe, face) in [
        (two_adjustments, face),
        (emoji(", baseline = 1"), face_once),
    ] {
        let error = compose_error(&recipe, &faces(face));
        assert_eq!(error.font_id.as_deref(), Some("color"));
        assert!(
            error.message.contains("Glyph 1 has an SVG document"),
            "{}",
            error.message
        );
    }
}

// ---------------------------------------------------------------------------
// Faces the composer refuses

#[test]
fn adr0032_i7_a2_refuses_a_second_color_face() {
    let colr = colr0_face(&[(1, &[(3, 0)])], &[(0x1F600, 1)]);
    let second = sbix_face(1000, &[(0x1F601, 1)], &[(1, png((0, 0), 1))]);
    let recipe = recipe(
        "emoji = { font = \"color\" }\n[[special]]\ncharacters = \"\u{1F601}\"\nfont = \"second\"\n",
    );
    let faces = [("text", text_face()), ("color", colr), ("second", second)];
    let error = compose_error(&recipe, &faces);
    assert!(error.message.contains("color, second"), "{}", error.message);
}

#[test]
fn adr0032_i7_a2_refuses_tables_it_cannot_carry() {
    let base = || ColorFace::new(1000, &[0, 900, 300], &[(0x1F600, 1)]);
    let variable_paint = colr_v1(
        &[(1, Paint::Glyph(2, Box::new(Paint::VarSolid(0))))],
        &[],
        &[],
        false,
    );
    let store = colr_v1(
        &[(1, Paint::Glyph(2, Box::new(Paint::Solid(0))))],
        &[],
        &[],
        true,
    );
    let (cblc, _) = cbdt(&[(1, cbdt_image(1))]);
    for (face, reason) in [
        (
            base().table(b"COLR", store).table(b"CPAL", cpal(1)),
            "ItemVariationStore",
        ),
        (
            base()
                .table(b"COLR", variable_paint)
                .table(b"CPAL", cpal(1)),
            "variable paint format 3",
        ),
        (
            base().table(b"COLR", colr_v0(&[(1, &[(2, 0)])])),
            "COLR table without a CPAL",
        ),
        (
            base().without_outlines().table(b"CBLC", cblc),
            "CBLC table without a CBDT",
        ),
        (
            base().table(b"CBDT", vec![0, 3, 0, 0]),
            "CBDT table without a CBLC",
        ),
        (base().table(b"EBDT", vec![0, 2, 0, 0]), "EBDT"),
    ] {
        let error = compose_error(&emoji(""), &faces(face.bytes()));
        assert_eq!(error.font_id.as_deref(), Some("color"), "{reason}");
        assert!(error.message.contains(reason), "{}", error.message);
    }
}

// ---------------------------------------------------------------------------
// A1

#[test]
fn adr0032_a1_api_writes_each_color_format() {
    for (format, face, expected) in each_format() {
        let (font, json) = compose(&emoji(""), &faces(face));
        let written = tags(&font);
        for tag in expected {
            assert!(written.contains(*tag), "{format}: {written:?}");
        }
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["color"]["font"], "color", "{format}");
        assert_eq!(
            value["color"]["tables"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tag| tag.as_str().unwrap())
                .collect::<BTreeSet<_>>(),
            expected.iter().copied().collect(),
            "{format}"
        );
        // sofel reads every written table.
        let parsed = FontRef::new(&font).unwrap();
        let table = |tag: &[u8; 4]| parsed.table_data(tag).unwrap();
        if written.contains("COLR") {
            sofel::colr::Colr::new(table(b"COLR")).unwrap();
            sofel::cpal::Cpal::new(table(b"CPAL")).unwrap();
        }
        if written.contains("CBDT") {
            let sizes = sofel::cblc::Cblc::new(table(b"CBLC")).unwrap();
            assert_eq!(sizes.num_sizes(), 1);
            sofel::cbdt::Cbdt::new(table(b"CBDT")).unwrap();
        }
        if written.contains("sbix") {
            let sbix = sofel::sbix::Sbix::new(table(b"sbix")).unwrap();
            assert_eq!(sbix.num_strikes(), 1);
        }
        if written.contains("SVG ") {
            assert_eq!(
                sofel::svg::Svg::new(table(b"SVG "))
                    .unwrap()
                    .num_documents(),
                1
            );
        }
        assert_references_exist(&font);
    }
}

#[test]
fn adr0043_i1_i3_i4_i8_color_composition_and_inspection_agree() {
    use ktav_fonts::probe::{self, Target};
    let inspect = |bytes: &[u8]| {
        probe::inspect(&Target {
            bytes: bytes.to_vec(),
            face: Some(0),
            source: "color".to_owned(),
        })
        .unwrap()
        .faces
        .remove(0)
        .emoji
        .unwrap()
    };
    let cmap = [(0x1F600, 1)];
    let cbdt = inspect(&cbdt_face(&cmap));
    assert!(cbdt.composable.accepted);
    assert_eq!(
        (cbdt.mapped, cbdt.outline, cbdt.color),
        (1, Some(0), Some(1))
    );

    let mut bitmaps = ColorFace::new(1000, &[0, 0, 0, 0], &cmap);
    bitmaps = bitmaps.table(b"sbix", sbix(4, &[(1, png((0, 0), 1))]));
    let sbix = inspect(&bitmaps.bytes());
    assert_eq!(
        (sbix.mapped, sbix.outline, sbix.color),
        (1, Some(0), Some(1))
    );

    let base = || ColorFace::new(1000, &[0, 500, 500], &cmap);
    for (font, reason) in [
        (base().table(b"EBDT", vec![0, 2, 0, 0]), "monochrome_bitmap"),
        (base().table(b"COLR", vec![0]), "missing_companion_table"),
        (
            base().table(b"COLR", vec![0]).table(b"CPAL", cpal(1)),
            "unsupported_color",
        ),
        (
            ColorFace::new(8, &[0, 500, 500], &cmap),
            "invalid_units_per_em",
        ),
    ] {
        let bytes = font.bytes();
        let inspected = inspect(&bytes);
        assert_eq!(inspected.composable.reason, Some(reason));
        let message = inspected.composable.message.unwrap();
        let expected = if matches!(reason, "monochrome_bitmap" | "missing_companion_table") {
            message.replacen("The face", "Face color", 1)
        } else {
            message
        };
        let error = compose_error(&emoji(""), &faces(bytes));
        assert_eq!(error.code, "unsupported_composite_font");
        assert_eq!(error.message, expected);
    }
}
