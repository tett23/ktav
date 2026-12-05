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
