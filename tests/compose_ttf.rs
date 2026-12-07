use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    compose::{CharacterClass, Recipe, Source, SourceDocument},
    compose_ttf::{Allocation, export},
    sha256,
};
use read_fonts::{FontRef, TableProvider, tables::glyf::Glyph};

const RECIPE: &str = r#"
family = "Fixture Composite"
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

fn fixture(character: char, advance: u16, width: u16, extra: Option<[u8; 4]>) -> Vec<u8> {
    build_fixture(character, advance, width, 1000, 0, extra)
}

fn build_fixture(
    character: char,
    advance: u16,
    width: u16,
    units_per_em: u16,
    side_bearing: i16,
    extra: Option<[u8; 4]>,
) -> Vec<u8> {
    let mut head = words(&[
        1,
        0,
        1,
        0,
        0,
        0,
        0x5F0F,
        0x3CF5,
        1,
        units_per_em,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        width,
        200,
        0,
        8,
        2,
        1,
        0,
    ]);
    head[20..28].copy_from_slice(&2_084_000_000u64.to_be_bytes());
    let hhea = words(&[
        1,
        0,
        800,
        0xFF38,
        0,
        advance,
        0,
        advance.wrapping_sub(width),
        width,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        2,
    ]);
    let mut glyph = words(&[1, 0, 0, width, 200, 2, 0]);
    glyph.extend([0x31, 0x20, 1]);
    glyph.extend(words(&[width, 0u16.wrapping_sub(width), 200]));
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 28, 0, 0, 0, 1]);
    cmap.extend((character as u32).to_be_bytes().repeat(2));
    cmap.extend(1u32.to_be_bytes());
    let mut os2 = vec![0; 78];
    os2[4..8].copy_from_slice(&words(&[400, 5]));
    os2[58..78].copy_from_slice(
        &words(&[
            0x40,
            character as u16,
            character as u16,
            800,
            0xFF38,
            0,
            800,
            200,
            0,
            0,
        ])[..20],
    );
    let mut tables = vec![
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyph.clone()),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", words(&[400, 0, advance, side_bearing as u16])),
        (*b"loca", words(&[0, 0, 0, 0, 0, glyph.len() as u16])),
        (
            *b"maxp",
            words(&[1, 0, 2, 3, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
        (*b"name", words(&[0, 0, 6])),
        (
            *b"post",
            words(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ];
    tables.extend(extra.map(|tag| (tag, vec![0; 4])));
    pack_fixture(tables)
}

fn pack_fixture(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let mut bytes = words(&[
        1,
        0,
        tables.len() as u16,
        128,
        3,
        tables.len() as u16 * 16 - 128,
    ]);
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

fn fixture_tables(bytes: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let font = FontRef::new(bytes).unwrap();
    font.table_directory()
        .table_records()
        .iter()
        .map(|record| {
            let tag = record.tag();
            (
                tag.to_be_bytes(),
                font.table_data(tag).unwrap().as_bytes().to_vec(),
            )
        })
        .collect()
}

fn set_fixture_table(tables: &mut Vec<([u8; 4], Vec<u8>)>, tag: [u8; 4], data: Vec<u8>) {
    if let Some(existing) = tables.iter_mut().find(|(other, _)| *other == tag) {
        existing.1 = data;
    } else {
        tables.push((tag, data));
    }
}
fn metadata(id: &str, bytes: &[u8], license: &[u8]) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin: Origin::Catalog,
        family: id.into(),
        style: "Regular".into(),
        version: Some("1.0".into()),
        source: Some("Test fonts".into()),
        path: "font.ttf".into(),
        face: 0,
        sha256: sha256(bytes),
        license_kind: Some(LicenseKind::Mit),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "LICENSE.txt".into(),
            sha256: sha256(license),
            role: DocumentRole::License,
        }],
    }
}

fn with_sources(second_table: Option<[u8; 4]>, check: impl FnOnce(&[Source<'_>; 2], &[&[u8]; 2])) {
    with_font_bytes(
        [
            fixture('A', 400, 120, None),
            fixture('B', 600, 240, second_table),
        ],
        check,
    );
}

fn with_font_bytes(bytes: [Vec<u8>; 2], check: impl FnOnce(&[Source<'_>; 2], &[&[u8]; 2])) {
    let notices: [&[u8]; 2] = [
        b"Copyright First Authors. MIT permission notice.",
        b"Copyright Second Authors. MIT permission notice.",
    ];
    let metadata = [
        metadata("first", &bytes[0], notices[0]),
        metadata("second", &bytes[1], notices[1]),
    ];
    let documents: [[SourceDocument<'_>; 1]; 2] = std::array::from_fn(|i| {
        [SourceDocument {
            path: &metadata[i].licenses[0].path,
            bytes: notices[i],
        }]
    });
    let sources = std::array::from_fn(|i| Source {
        font: &metadata[i],
        bytes: &bytes[i],
        documents: &documents[i],
        reserved_font_names: None,
    });
    check(&sources, &notices);
}

#[test]
fn adr0011_i4_normalizes_outline_and_metrics_to_the_kanji_face_em() {
    with_font_bytes(
        [
            fixture('A', 400, 120, None),
            build_fixture('B', 601, 241, 2000, -3, None),
        ],
        |sources, _| {
            let temp = tempfile::tempdir().unwrap();
            let output = temp.path().join("font");
            export(
                &Recipe::parse(RECIPE).unwrap(),
                sources,
                ALLOCATIONS,
                &output,
            )
            .unwrap();
            let bytes = std::fs::read(output.join("font.ttf")).unwrap();
            let font = FontRef::new(&bytes).unwrap();
            assert_eq!(font.head().unwrap().units_per_em(), 1000);
            let id = font.cmap().unwrap().map_codepoint(u32::from('B')).unwrap();
            let glyf = font.glyf().unwrap();
            let loca = font.loca(None).unwrap();
            let Some(Glyph::Simple(glyph)) = loca.get_glyf(id, &glyf).unwrap() else {
                panic!("expected a simple glyph");
            };
            assert_eq!(
                glyph
                    .end_pts_of_contours()
                    .iter()
                    .map(|end| end.get())
                    .collect::<Vec<_>>(),
                [2]
            );
            assert_eq!(
                glyph
                    .points()
                    .map(|point| (point.x, point.y, point.on_curve))
                    .collect::<Vec<_>>(),
                [(0, 0, true), (121, 0, false), (0, 100, true)]
            );
            assert_eq!(glyph.x_max(), 121);
            let metrics = font.hmtx().unwrap();
            assert_eq!(metrics.advance(id), Some(301));
            assert_eq!(metrics.side_bearing(id), Some(-2));
        },
    );
}

#[test]
fn adr0011_i4_refuses_em_conversion_overflow_without_creating_output() {
    for (advance, width, side_bearing, expected) in [
        (2000, 240, 0, "advance"),
        (400, 600, 0, "coordinates"),
        (400, 240, -600, "side bearings"),
    ] {
        with_font_bytes(
            [
                fixture('A', 400, 120, None),
                build_fixture('B', advance, width, 16, side_bearing, None),
            ],
            |sources, _| {
                let temp = tempfile::tempdir().unwrap();
                let output = temp.path().join("font");
                let err = export(
                    &Recipe::parse(RECIPE).unwrap(),
                    sources,
                    ALLOCATIONS,
                    &output,
                )
                .unwrap_err();
                assert_eq!(err.code, "unsupported_composite_font");
                assert!(err.message.contains(expected), "{}", err.message);
                assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
            },
        );
    }
}

const ALLOCATIONS: &[Allocation] = &[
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
fn adr0011_i2_centered_scale_preserves_advance_and_uses_the_em_body() {
    with_sources(None, |sources, _| {
        let recipe = Recipe::parse(&RECIPE.replace(
            "font = \"second\"",
            "font = \"second\"\nsize = 50\nscale-from-center = true",
        ))
        .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        export(&recipe, sources, ALLOCATIONS, &out).unwrap();
        let bytes = std::fs::read(out.join("font.ttf")).unwrap();
        let font = FontRef::new(&bytes).unwrap();
        let id = font.cmap().unwrap().map_codepoint('B' as u32).unwrap();
        let Some(Glyph::Simple(glyph)) = font
            .loca(None)
            .unwrap()
            .get_glyf(id, &font.glyf().unwrap())
            .unwrap()
        else {
            panic!("missing transformed outline");
        };
        assert_eq!(font.hmtx().unwrap().advance(id), Some(600));
        assert_eq!(font.hmtx().unwrap().side_bearing(id), Some(250));
        assert_eq!((glyph.x_min(), glyph.x_max()), (250, 370));
        assert_eq!((glyph.y_min(), glyph.y_max()), (150, 250));
    });
}

#[test]
fn adr0011_i4_expands_component_references_into_the_output_outline() {
    let original = fixture('B', 600, 240, None);
    let mut tables = fixture_tables(&original);
    let component = words(&[0xffff, 40, 20, 280, 220, 3, 2, 40, 20]);
    let simple = tables
        .iter()
        .find(|(tag, _)| tag == b"glyf")
        .unwrap()
        .1
        .clone();
    set_fixture_table(&mut tables, *b"glyf", [&component[..], &simple].concat());
    set_fixture_table(
        &mut tables,
        *b"loca",
        words(&[
            0,
            0,
            0,
            0,
            0,
            component.len() as u16,
            0,
            (component.len() + simple.len()) as u16,
        ]),
    );
    set_fixture_table(
        &mut tables,
        *b"maxp",
        words(&[1, 0, 3, 3, 1, 3, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1]),
    );
    set_fixture_table(&mut tables, *b"hmtx", words(&[400, 0, 600, 40, 0]));
    with_font_bytes(
        [fixture('A', 400, 120, None), pack_fixture(tables)],
        |sources, _| {
            let temp = tempfile::tempdir().unwrap();
            let out = temp.path().join("out");
            export(&Recipe::parse(RECIPE).unwrap(), sources, ALLOCATIONS, &out).unwrap();
            let bytes = std::fs::read(out.join("font.ttf")).unwrap();
            let font = FontRef::new(&bytes).unwrap();
            let id = font.cmap().unwrap().map_codepoint('B' as u32).unwrap();
            let Some(Glyph::Simple(glyph)) = font
                .loca(None)
                .unwrap()
                .get_glyf(id, &font.glyf().unwrap())
                .unwrap()
            else {
                panic!("missing expanded outline");
            };
            assert_eq!(
                glyph
                    .points()
                    .map(|point| (point.x, point.y, point.on_curve))
                    .collect::<Vec<_>>(),
                [(40, 20, true), (280, 20, false), (40, 220, true)]
            );
            assert_eq!(font.maxp().unwrap().num_glyphs(), 3);
        },
    );
}

#[test]
fn adr0011_i4_carries_vertical_metrics_with_the_remapped_glyph() {
    let mut tables = fixture_tables(&fixture('B', 600, 240, None));
    set_fixture_table(
        &mut tables,
        *b"vhea",
        words(&[
            1,
            0,
            500,
            (-500i16) as u16,
            0,
            1200,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            2,
        ]),
    );
    set_fixture_table(&mut tables, *b"vmtx", words(&[1000, 0, 1200, 321]));
    with_font_bytes(
        [fixture('A', 400, 120, None), pack_fixture(tables)],
        |sources, _| {
            let temp = tempfile::tempdir().unwrap();
            let out = temp.path().join("out");
            export(&Recipe::parse(RECIPE).unwrap(), sources, ALLOCATIONS, &out).unwrap();
            let bytes = std::fs::read(out.join("font.ttf")).unwrap();
            let font = FontRef::new(&bytes).unwrap();
            let id = font.cmap().unwrap().map_codepoint('B' as u32).unwrap();
            assert_eq!(font.vmtx().unwrap().advance(id), Some(1200));
            assert_eq!(font.vmtx().unwrap().side_bearing(id), Some(321));
        },
    );
}

#[test]
fn adr0011_i4_a3_applies_baseline_on_the_correct_axis_in_each_direction() {
    with_font_bytes(
        [fixture('A', 1000, 120, None), metrics_fixture()],
        |sources, _| {
            let recipe = Recipe::parse(&RECIPE.replace(
            "font = \"second\"",
            "font = \"second\"\nsize = 80\nhorizontal-scale = 90\nvertical-scale = 70\nbaseline = 10",
        ))
        .unwrap();
            let temp = tempfile::tempdir().unwrap();
            let out = temp.path().join("out");
            export(&recipe, sources, ALLOCATIONS, &out).unwrap();
            let bytes = std::fs::read(out.join("font.ttf")).unwrap();
            let font = FontRef::new(&bytes).unwrap();
            let h = font.cmap().unwrap().map_codepoint('B' as u32).unwrap();
            let gsub = font.gsub().unwrap();
            let features = gsub.feature_list().unwrap();
            let record = &features.feature_records()[0];
            assert_eq!(record.feature_tag().to_be_bytes(), *b"vert");
            let v = read_fonts::types::GlyphId::new(3);
            let glyphs = font.glyf().unwrap();
            let loca = font.loca(None).unwrap();
            let Some(Glyph::Simple(horizontal)) = loca.get_glyf(h, &glyphs).unwrap() else {
                panic!("missing horizontal glyph");
            };
            let Some(Glyph::Simple(vertical)) = loca.get_glyf(v, &glyphs).unwrap() else {
                panic!("missing vertical glyph");
            };
            assert_eq!((horizontal.x_min(), horizontal.y_min()), (0, 100));
            assert_eq!((vertical.x_min(), vertical.y_min()), (100, 0));
            // InDesign 22.0.0.104 at 48 pt reported 34.56 pt horizontally, 26.88
            // pt vertically and a 4.8 pt baseline shift in either writing direction.
            assert_eq!(font.hmtx().unwrap().advance(h), Some(720));
            assert_eq!(font.vmtx().unwrap().advance(v), Some(560));
        },
    );
}

fn metrics_fixture() -> Vec<u8> {
    let mut tables = fixture_tables(&fixture('B', 1000, 240, None));
    let hhea = &mut tables.iter_mut().find(|(tag, _)| tag == b"hhea").unwrap().1;
    hhea[4..6].copy_from_slice(&880i16.to_be_bytes());
    pack_fixture(tables)
}

#[test]
fn adr0011_a3_matches_the_indesign_centered_scale_metrics() {
    with_font_bytes(
        [fixture('A', 1000, 120, None), metrics_fixture()],
        |sources, _| {
            let temp = tempfile::tempdir().unwrap();
            let recipe = RECIPE.replace(
                "font = \"second\"",
                "font = \"second\"\nsize = 80\nhorizontal-scale = 90\nvertical-scale = 70",
            );
            let scaled = Recipe::parse(&recipe).unwrap();
            let centered = Recipe::parse(&format!("{recipe}\nscale-from-center = true")).unwrap();
            let bytes = [("scaled", scaled), ("centered", centered)].map(|(name, recipe)| {
                let out = temp.path().join(name);
                export(&recipe, sources, ALLOCATIONS, &out).unwrap();
                std::fs::read(out.join("font.ttf")).unwrap()
            });
            let fonts = bytes.each_ref().map(|bytes| FontRef::new(bytes).unwrap());
            let inspect = |font: &FontRef<'_>, id| {
                let glyf = font.glyf().unwrap();
                let loca = font.loca(None).unwrap();
                let Some(Glyph::Simple(outline)) = loca.get_glyf(id, &glyf).unwrap() else {
                    panic!("missing transformed glyph");
                };
                let h = font.hmtx().unwrap();
                let v = font.vmtx().unwrap();
                let v_origin = v.side_bearing(id).unwrap() + outline.y_max();
                (
                    [outline.x_min(), outline.y_min(), v_origin],
                    [h.advance(id).unwrap(), v.advance(id).unwrap()],
                )
            };
            let h = read_fonts::types::GlyphId::new(2);
            let v = read_fonts::types::GlyphId::new(3);
            // InDesign 22.0.0.104, Hiragino Sans W3, 48 pt: the normal scale
            // advances were 34.56/26.88 pt. Centering restored 48/48 pt and
            // changed the H origin by (+6.72, +8.03) pt and V by -10.56 pt.
            assert_eq!(inspect(&fonts[0], h), ([0, 0, 493], [720, 560]));
            assert_eq!(inspect(&fonts[1], h), ([140, 167, 493], [1000, 1000]));
            assert_eq!(inspect(&fonts[1], v), ([140, 0, 713], [1000, 1000]));
        },
    );
}

#[test]
fn adr0011_i4_remaps_a_source_vertical_substitution_to_an_existing_output_glyph() {
    let original = fixture('B', 600, 240, None);
    let mut tables = fixture_tables(&original);
    let simple = tables
        .iter()
        .find(|(tag, _)| tag == b"glyf")
        .unwrap()
        .1
        .clone();
    let alternate = fixture('B', 600, 340, None);
    let alternate = FontRef::new(&alternate).unwrap().glyf().unwrap();
    let alternate = alternate.offset_data().as_bytes();
    set_fixture_table(&mut tables, *b"glyf", [&simple[..], alternate].concat());
    set_fixture_table(
        &mut tables,
        *b"loca",
        words(&[
            0,
            0,
            0,
            0,
            0,
            simple.len() as u16,
            0,
            (simple.len() + alternate.len()) as u16,
        ]),
    );
    set_fixture_table(
        &mut tables,
        *b"maxp",
        words(&[1, 0, 3, 3, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
    );
    set_fixture_table(&mut tables, *b"hmtx", words(&[400, 0, 600, 0, 0]));
    for feature in [b"vert", b"vrt2"] {
        let mut gsub = words(&[1, 0, 10, 30, 44, 1]);
        gsub.extend(b"DFLT");
        gsub.extend(words(&[8, 4, 0, 0, u16::MAX, 1, 0, 1]));
        gsub.extend(feature);
        gsub.extend(words(&[8, 0, 1, 0, 1, 4, 1, 0, 1, 8, 2, 8, 1, 2, 1, 1, 1]));
        set_fixture_table(&mut tables, *b"GSUB", gsub);
        with_font_bytes(
            [fixture('A', 400, 120, None), pack_fixture(tables.clone())],
            |sources, _| {
                let temp = tempfile::tempdir().unwrap();
                let out = temp.path().join("out");
                export(&Recipe::parse(RECIPE).unwrap(), sources, ALLOCATIONS, &out).unwrap();
                let bytes = std::fs::read(out.join("font.ttf")).unwrap();
                let font = FontRef::new(&bytes).unwrap();
                let id = font.cmap().unwrap().map_codepoint('B' as u32).unwrap();
                let gsub = font.gsub().unwrap();
                assert_eq!(
                    &gsub.feature_list().unwrap().feature_records()[0]
                        .feature_tag()
                        .to_be_bytes(),
                    feature
                );
                let lookup = gsub.lookup_list().unwrap().lookups().get(0).unwrap();
                use read_fonts::tables::gsub::{SingleSubst, SubstitutionSubtables};
                let SubstitutionSubtables::Single(subtables) = lookup.subtables().unwrap() else {
                    panic!("missing vertical lookup");
                };
                let SingleSubst::Format2(subtable) = subtables.iter().next().unwrap().unwrap()
                else {
                    panic!("missing vertical subtable");
                };
                let index = subtable.coverage().unwrap().get(id).unwrap() as usize;
                let alternate = subtable.substitute_glyph_ids()[index].get().into();
                let glyf = font.glyf().unwrap();
                let Some(Glyph::Simple(outline)) =
                    font.loca(None).unwrap().get_glyf(alternate, &glyf).unwrap()
                else {
                    panic!("missing remapped vertical glyph");
                };
                assert_eq!(outline.x_max(), 340);
                assert_eq!(font.maxp().unwrap().num_glyphs(), 4);
            },
        );
    }
}

#[test]
fn adr0011_a1_exports_both_outlines_metrics_and_source_notices() {
    with_sources(None, |sources, notices| {
        let temp = tempfile::tempdir().unwrap();
        let recipe = Recipe::parse(RECIPE).unwrap();
        let output = temp.path().join("font");
        export(&recipe, sources, ALLOCATIONS, &output).unwrap();
        let font_bytes = std::fs::read(output.join("font.ttf")).unwrap();
        let font = FontRef::new(&font_bytes).unwrap();
        let glyphs = font.glyf().unwrap();
        let loca = font.loca(None).unwrap();
        for (character, advance, width) in [('A', 400, 120), ('B', 600, 240)] {
            let id = font
                .cmap()
                .unwrap()
                .map_codepoint(character as u32)
                .unwrap();
            let Some(Glyph::Simple(glyph)) = loca.get_glyf(id, &glyphs).unwrap() else {
                panic!("missing simple glyph for {character}");
            };
            assert_eq!(glyph.x_max(), width);
            assert_eq!(font.hmtx().unwrap().advance(id), Some(advance));
            let point_coordinates: Vec<_> =
                glyph.points().map(|point| (point.x, point.y)).collect();
            assert_eq!(point_coordinates, [(0, 0), (width, 0), (0, 200)]);
        }
        for notice in notices {
            assert_eq!(
                std::fs::read(
                    output
                        .join("notices")
                        .join(format!("{}.txt", sha256(notice)))
                )
                .unwrap(),
                *notice
            );
        }
        assert!(output.join("composition.json").is_file());
        let again = temp.path().join("again");
        export(
            &recipe,
            sources,
            &ALLOCATIONS.iter().copied().rev().collect::<Vec<_>>(),
            &again,
        )
        .unwrap();
        assert_eq!(std::fs::read(again.join("font.ttf")).unwrap(), font_bytes);
        assert_eq!(
            export(&recipe, sources, ALLOCATIONS, &output)
                .unwrap_err()
                .code,
            "destination_exists"
        );
        assert_eq!(std::fs::read(output.join("font.ttf")).unwrap(), font_bytes);
    });
}

#[test]
fn adr0011_i3_a1_refuses_layout_loss_or_changed_license_before_creating_files() {
    with_sources(Some(*b"GSUB"), |sources, _| {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("font");
        let recipe = Recipe::parse(RECIPE).unwrap();
        let err = export(&recipe, sources, ALLOCATIONS, &output).unwrap_err();
        assert_eq!(err.code, "unsupported_composite_font");
        assert!(err.message.contains("GSUB"));
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);

        let wrong = [SourceDocument {
            path: sources[1].documents[0].path,
            bytes: b"changed",
        }];
        let sources = [
            sources[0],
            Source {
                documents: &wrong,
                ..sources[1]
            },
        ];
        assert_eq!(
            export(&recipe, &sources, ALLOCATIONS, &output)
                .unwrap_err()
                .code,
            "license_document_changed"
        );
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    });
}

#[test]
fn adr0011_i3_checks_reserved_names_in_the_generated_full_and_postscript_names() {
    with_sources(None, |sources, _| {
        let metadata = sources.each_ref().map(|source| {
            let mut font = source.font.clone();
            font.license_kind = Some(LicenseKind::Ofl11);
            font
        });
        let reserved = ["Regular".to_owned()];
        let sources = [
            Source {
                font: &metadata[0],
                reserved_font_names: Some(&reserved),
                ..sources[0]
            },
            Source {
                font: &metadata[1],
                reserved_font_names: Some(&[]),
                ..sources[1]
            },
        ];
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        let error =
            export(&Recipe::parse(RECIPE).unwrap(), &sources, ALLOCATIONS, &out).unwrap_err();
        assert_eq!(error.code, "reserved_font_name");
        assert_eq!(error.font_id.as_deref(), Some("first"));
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    });
}

#[test]
fn adr0011_i5_all_output_bytes_are_independent_of_source_location() {
    with_sources(None, |sources, notices| {
        let temp = tempfile::tempdir().unwrap();
        let recipe = Recipe::parse(RECIPE).unwrap();
        let baseline = temp.path().join("baseline");
        export(&recipe, sources, ALLOCATIONS, &baseline).unwrap();
        let relocated = temp.path().join("relocated");
        std::fs::create_dir(&relocated).unwrap();
        let metadata: [FontInfo; 2] = std::array::from_fn(|index| {
            let mut font = sources[index].font.clone();
            font.path = relocated.join(format!("{index}.ttf"));
            font.licenses[0].path = relocated.join(format!("{index}.txt"));
            std::fs::write(&font.path, sources[index].bytes).unwrap();
            std::fs::write(&font.licenses[0].path, notices[index]).unwrap();
            font
        });
        let bytes = metadata
            .each_ref()
            .map(|font| std::fs::read(&font.path).unwrap());
        let docs = metadata
            .each_ref()
            .map(|font| std::fs::read(&font.licenses[0].path).unwrap());
        let documents: [[SourceDocument<'_>; 1]; 2] = std::array::from_fn(|index| {
            [SourceDocument {
                path: &metadata[index].licenses[0].path,
                bytes: &docs[index],
            }]
        });
        let changed: [Source<'_>; 2] = std::array::from_fn(|index| Source {
            font: &metadata[index],
            bytes: &bytes[index],
            documents: &documents[index],
            ..sources[index]
        });
        let moved = temp.path().join("moved");
        export(&recipe, &changed, ALLOCATIONS, &moved).unwrap();

        let mut paths = vec!["font.ttf".into(), "composition.json".into()];
        paths.extend(notices.map(|notice| format!("notices/{}.txt", sha256(notice))));
        for path in paths {
            assert_eq!(
                sha256(&std::fs::read(baseline.join(&path)).unwrap()),
                sha256(&std::fs::read(moved.join(&path)).unwrap()),
                "{path}"
            );
        }
    });
}

#[test]
fn adr0031_i1_a3_outputs_without_emoji_keep_their_bytes() {
    let vertical = RECIPE.replace("font = \"second\"", "font = \"second\"\nbaseline = 10");
    // Recorded from the composer before ADR 0031 (commits 33c396f and 4c5d3a0).
    let plain = [
        "245770544351de78927a03e9de34f7db153a922e1840053e1c3ce0941679126f",
        "a1428802ce25a861263486cbdd2e8ad3a29a884b81bbf2f05aebbef0353a0bec",
    ];
    let shifted = [
        "6afda5074e34ffbcac468a98d7505b970a62a07dee0bd856800ae60c0beb0050",
        "b7af98fd56eacc300652df5aabb47e8a473d4c3e6ab1a46cf54feb9815b9f81d",
    ];
    for (recipe, expected) in [(RECIPE.to_owned(), plain), (vertical, shifted)] {
        with_sources(None, |sources, _| {
            let temp = tempfile::tempdir().unwrap();
            let out = temp.path().join("out");
            export(&Recipe::parse(&recipe).unwrap(), sources, ALLOCATIONS, &out).unwrap();
            let actual = ["font.ttf", "composition.json"]
                .map(|path| sha256(&std::fs::read(out.join(path)).unwrap()));
            assert_eq!(actual, expected);
        });
    }
}
