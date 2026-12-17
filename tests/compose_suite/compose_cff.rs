#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use crate::adr0040_export;
use crate::sofel_reader;
use adr0040_export::export;
use ktav_fonts::tempfile;
use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    compose::{CharacterClass, Recipe, Source, SourceDocument},
    compose_ttf::Allocation,
    sha256,
};
use sofel_reader::{
    FontRef, GlyphId,
    sofel::{
        self,
        cff::charstring::{Context, PathSink, Work, decode},
    },
};

const RECIPE: &str = r#"
family = "Mixed Outline Fixture"
kanji = { font = "first" }
kana = { font = "first" }
fullwidth-punctuation = { font = "first" }
fullwidth-symbols = { font = "first" }
halfwidth-latin = { font = "first" }
halfwidth-digits = { font = "first" }
[[special]]
characters = "B"
font = "second"
"#;

fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

const CFF_FIXTURE: &[u8] = &[
    1, 0, 4, 4, // Header.
    0, 1, 1, 1, 2, b'B', // Name INDEX.
    0, 1, 1, 1, 6, 141, 12, 6, 163, 17, // Top DICT: CharstringType 2 and CharStrings at 24.
    0, 0, 0, 0, // Empty String and Global Subr INDEXes.
    0, 2, 1, 1, 2, 23, // CharStrings INDEX with two glyphs.
    14, // .notdef.
    248, 236, 139, 139, 21, // width=600, rmoveto(0, 0).
    // Cubic controls (100, 200.25) and (200, 200.25), end (300, 0).
    239, 255, 0, 200, 64, 0, 239, 139, 239, 255, 255, 55, 192, 0, 8, 14,
];

fn font_fixture(character: char, use_cff: bool) -> Vec<u8> {
    let units_per_em = if use_cff { 1000 } else { 2000 };
    let advance = if use_cff { 600 } else { 400 };
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&[0x5f, 0x0f, 0x3c, 0xf5]);
    head[18..20].copy_from_slice(&words(&[units_per_em]));
    head[50..52].copy_from_slice(&words(&[u16::from(!use_cff)]));
    let mut hhea = vec![0; 36];
    hhea[..6].copy_from_slice(&words(&[1, 0, 800]));
    hhea[34..36].copy_from_slice(&words(&[2]));
    let mut hmtx = words(&[400, 0, advance, 0]);
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 28, 0, 0, 0, 1]);
    cmap.extend((character as u32).to_be_bytes().repeat(2));
    cmap.extend(1u32.to_be_bytes());
    let mut post = vec![0; 32];
    post[1] = 3;
    let mut tables = vec![
        (*b"OS/2", vec![0; 78]),
        (*b"cmap", cmap),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", std::mem::take(&mut hmtx)),
        (*b"name", words(&[0, 0, 6])),
        (*b"post", post),
    ];
    if use_cff {
        tables.extend([
            (*b"CFF ", CFF_FIXTURE.to_vec()),
            (*b"maxp", words(&[0, 0x5000, 2])),
        ]);
    } else {
        let mut glyf = words(&[1, 0, 0, 120, 200, 3, 0]);
        glyf.extend([0x31, 0x20, 0, 1]);
        glyf.extend(words(&[120, (-29i16) as u16, (-91i16) as u16, 121, 79]));
        tables.extend([
            (*b"loca", words(&[0, 0, 0, 0, 0, glyf.len() as u16])),
            (*b"glyf", glyf),
            (
                *b"maxp",
                words(&[1, 0, 2, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
            ),
        ]);
    }
    tables.sort_unstable_by_key(|(tag, _)| *tag);
    let mut bytes = if use_cff { b"OTTO" } else { &[0, 1, 0, 0] }.to_vec();
    let count = tables.len() as u16;
    bytes.extend(words(&[count, 128, 3, count * 16 - 128]));
    let mut offset = 12 + 16 * usize::from(count);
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

fn with_sources(first_is_cff: bool, check: impl FnOnce(&[Source<'_>; 2])) {
    let bytes = [font_fixture('A', first_is_cff), font_fixture('B', true)];
    let legal = include_bytes!("../../LICENSE");
    let documents = [SourceDocument {
        path: "LICENSE".as_ref(),
        bytes: legal,
    }];
    let fonts = ["first", "second"].map(|id| FontInfo {
        id: id.to_owned(),
        origin: Origin::Catalog,
        family: id.to_owned(),
        style: "Regular".into(),
        version: Some("1.0".into()),
        source: Some("Fixture Fonts".into()),
        source_url: None,
        path: format!("{id}.otf").into(),
        face: 0,
        sha256: sha256(&bytes[usize::from(id == "second")]),
        license_kind: Some(LicenseKind::Mit),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "LICENSE".into(),
            sha256: sha256(legal),
            role: DocumentRole::License,
        }],
    });
    let sources = std::array::from_fn(|index| Source {
        font: &fonts[index],
        bytes: &bytes[index],
        documents: &documents,
        reserved_font_names: None,
    });
    check(&sources);
}

/// Opens a `CFF ` table with no variation axes.
fn open_cff(data: &[u8], units_per_em: u16) -> sofel_font::Cff<'_> {
    sofel_font::Cff::from_table(data, sofel::cff::Version::Cff, units_per_em, None).unwrap()
}

/// The cubic curves of a charstring, in font units.
#[derive(Default)]
struct Cubics(Vec<[f32; 6]>);

impl PathSink for Cubics {
    fn move_to(&mut self) {}
    fn line_to(&mut self, _: (i32, i32), _: (i32, i32)) {}

    fn cubic_to(&mut self, _: (i32, i32), c1: (i32, i32), c2: (i32, i32), to: (i32, i32)) {
        self.0
            .push([c1.0, c1.1, c2.0, c2.1, to.0, to.1].map(|value| value as f32 / 65536.0));
    }
}

/// Decodes the charstring of `glyph` with points in 16.16 font units: its
/// width and its curves.
fn draw(cff: &sofel_font::Cff<'_>, glyph: GlyphId) -> (Option<f32>, Vec<[f32; 6]>) {
    let id = glyph.sofel();
    let subfont = cff.subfont(id).unwrap();
    let data = cff.char_strings().ft_element(id.0).unwrap();
    let (global_subrs, global_subrs_sorted) = cff.global_subrs();
    let top = cff.top_dict();
    let private = &subfont.private;
    let blend = cff.default_blend();
    let context = Context {
        version: cff.version(),
        char_strings: cff.char_strings(),
        charset: cff.charset(),
        global_subrs,
        global_subrs_sorted,
        local_subrs: subfont.local_subrs,
        local_subrs_sorted: cff.local_subrs_sorted(subfont.fd),
        charstring_type: top.charstring_type,
        default_width_x: private.default_width_x,
        nominal_width_x: private.nominal_width_x,
        max_stack: top.maxstack,
        has_variations: cff
            .variation_store()
            .is_some_and(|store| store.data_count() != 0),
        vsindex: private.vsindex,
        blend: &blend,
        random_seed: sofel::cff::ft::low32(private.initial_random_seed.cast_unsigned()),
        scale: 0x10000,
    };
    let mut curves = Cubics::default();
    let decoded = decode(data, &context, &mut Work::default(), &mut curves).unwrap();
    (Some(decoded.width as f32 / 65536.0), curves.0)
}

fn curves(cff: &sofel_font::Cff<'_>, glyph: GlyphId) -> Vec<[f32; 6]> {
    draw(cff, glyph).1
}

const ALLOCATIONS: [Allocation; 2] = [
    Allocation {
        character: 'A',
        class: CharacterClass::HalfwidthLatin,
    },
    Allocation {
        character: 'B',
        class: CharacterClass::HalfwidthLatin,
    },
];

#[test]
fn adr0011_i4_i5_a1_exports_cff_and_quadratic_truetype_as_one_otf() {
    let input_cff = open_cff(CFF_FIXTURE, 1000);
    assert_eq!(draw(&input_cff, GlyphId::new(1)).0, Some(600.0));
    with_sources(false, |sources| {
        let folder = tempfile::tempdir().unwrap();
        let recipe = Recipe::parse(RECIPE).unwrap();
        let report = export(&recipe, sources, &ALLOCATIONS, &folder.path().join("mixed")).unwrap();
        let report_font = report.font.as_ref().unwrap();
        assert_eq!(report_font.file_name().unwrap(), "font.otf");
        let output = std::fs::read(report_font).unwrap();
        assert_eq!(&output[..4], b"OTTO");
        let font = FontRef::new(&output).unwrap();
        let units = font.head().unwrap().units_per_em();
        assert_eq!(units, 2000);
        assert_eq!(font.num_glyphs().unwrap(), 3);
        assert!(font.table_data(b"glyf").is_none());
        let data = font.table_data(b"CFF ").unwrap();
        let cff = open_cff(data, units);
        assert_eq!(cff.num_glyphs(), 3);
        let cmap = font.cmap().unwrap();
        let a = cmap.map_codepoint('A' as u32).unwrap();
        let b = cmap.map_codepoint('B' as u32).unwrap();
        let (width, _) = draw(&cff, a);
        assert_eq!(width, Some(400.0));
        let converted = curves(&cff, a);
        assert_eq!(converted.len(), 2);
        for (value, expect) in converted.into_iter().flatten().zip([
            80.0,
            0.0,
            691.0 / 6.0,
            121.0 / 6.0,
            105.5,
            60.5,
            575.0 / 6.0,
            605.0 / 6.0,
            182.0 / 3.0,
            442.0 / 3.0,
            0.0,
            200.0,
        ]) {
            assert!(
                (value - expect).abs() <= 1.0 / 65536.0,
                "{value} != {expect}"
            );
        }
        let (width, _) = draw(&cff, b);
        assert_eq!(width, Some(1200.0));
        assert_eq!(font.hmtx().unwrap().advance(b), Some(1200));
        assert_eq!(curves(&cff, b), [[200.0, 400.5, 400.0, 400.5, 600.0, 0.0]]);
        let second = export(&recipe, sources, &ALLOCATIONS, &folder.path().join("again")).unwrap();
        assert_eq!(output, std::fs::read(second.font.unwrap()).unwrap());
        assert_eq!(
            std::fs::read(report.composition).unwrap(),
            std::fs::read(second.composition).unwrap()
        );
    });
}

#[test]
fn adr0011_a1_exports_two_cff_faces_without_losing_fractional_controls() {
    with_sources(true, |sources| {
        let folder = tempfile::tempdir().unwrap();
        let output = export(
            &Recipe::parse(RECIPE).unwrap(),
            sources,
            &ALLOCATIONS,
            &folder.path().join("cff"),
        )
        .unwrap();
        let contents = std::fs::read(output.font.unwrap()).unwrap();
        let font = FontRef::new(&contents).unwrap();
        let cff_data = font.table_data(b"CFF ").unwrap();
        let cff = open_cff(cff_data, 1000);
        for character in ['A', 'B'] {
            let glyph = font
                .cmap()
                .unwrap()
                .map_codepoint(character as u32)
                .unwrap();
            assert_eq!(draw(&cff, glyph).0, Some(600.0));
            assert_eq!(
                curves(&cff, glyph),
                [[100.0, 200.25, 200.0, 200.25, 300.0, 0.0]]
            );
        }
    });
}
