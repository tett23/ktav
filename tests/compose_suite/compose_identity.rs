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
use sofel_reader::{FontRef, GlyphId, MapVariant};
use std::fs;

const LICENSE: &[u8] = b"Copyright Fixture Authors. MIT permission notice.";
const RECIPE: &str = r#"
family = "Derived Family"
kanji = { font = "test" }
kana = { font = "test" }
fullwidth-punctuation = { font = "test" }
fullwidth-symbols = { font = "test" }
halfwidth-latin = { font = "test" }
halfwidth-digits = { font = "test" }
"#;

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|word| word.to_be_bytes()).collect()
}

fn fixture_name() -> Vec<u8> {
    let names = [
        (1, "Source Family"),
        (2, "Regular"),
        (3, "Original identity"),
        (4, "Source Family"),
        (6, "SourceFamily"),
        (300, "Layout label"),
    ];
    let mut result = words(&[1, names.len() as u16, 12 + 12 * names.len() as u16]);
    let mut strings = Vec::new();
    for (id, value) in names {
        let bytes: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        result.extend(words(&[
            3,
            1,
            0x8000,
            id,
            bytes.len() as u16,
            strings.len() as u16,
        ]));
        strings.extend(bytes);
    }
    result.extend(words(&[1, 4, strings.len() as u16]));
    strings.extend(words(&[101, 110]));
    result.extend(strings);
    result
}

fn fixture(extra: Option<[u8; 4]>) -> Vec<u8> {
    let mut os2 = vec![0; 78];
    os2[4..8].copy_from_slice(&words(&[400, 5]));
    os2[62..78].copy_from_slice(&words(&[0x40, 65, 66, 800, 0xFF38, 0, 800, 200]));
    let mut cmap = words(&[0, 2, 0, 5, 0, 60, 3, 10, 0, 20]);
    cmap.extend(words(&[
        12, 0, 0, 40, 0, 0, 0, 2, 0, 65, 0, 65, 0, 2, 0, 66, 0, 66, 0, 1,
    ]));
    // A + U+FE0F maps to glyph 1; glyph 2 is the default for A.
    cmap.extend([
        0, 14, 0, 0, 0, 30, 0, 0, 0, 1, 0, 0xFE, 0x0F, 0, 0, 0, 0, 0, 0, 0, 21, 0, 0, 0, 1, 0, 0,
        65, 0, 1,
    ]);
    let mut tables = vec![
        (*b"DSIG", words(&[0, 1, 0, 0])),
        (*b"GDEF", words(&[1, 0, 0, 0, 0, 0])),
        (*b"GPOS", words(&[1, 0, 10, 10, 10, 0])),
        (*b"GSUB", words(&[1, 0, 10, 10, 10, 0])),
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", Vec::new()),
        (
            *b"head",
            words(&[
                1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 1, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                8, 2, 1, 0,
            ]),
        ),
        (
            *b"hhea",
            words(&[
                1, 0, 800, 0xFF38, 0, 600, 0, 600, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3,
            ]),
        ),
        (*b"hmtx", words(&[400, 0, 500, 0, 600, 0])),
        (*b"loca", vec![0; 16]),
        (
            *b"maxp",
            words(&[1, 0, 3, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
        (*b"name", fixture_name()),
        (
            *b"post",
            words(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
        (
            *b"vhea",
            words(&[
                1, 0, 800, 0xFF38, 0, 1200, 0, 1200, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3,
            ]),
        ),
        (*b"vmtx", words(&[1000, 0, 1100, 0, 1200, 0])),
    ];
    let cff = extra == Some(*b"CFF ");
    if cff {
        tables.retain(|(tag, _)| !matches!(tag, b"glyf" | b"loca" | b"maxp"));
        tables.extend([
            (*b"maxp", words(&[0, 0x5000, 3])),
            (
                *b"CFF ",
                vec![
                    1, 0, 4, 4, // Header.
                    0, 1, 1, 1, 2, b'S', // Name INDEX.
                    0, 1, 1, 1, 6, 141, 12, 6, 163, 17, // Top DICT.
                    0, 0, 0, 0, // String and Global Subr INDEXes.
                    0, 3, 1, 1, 4, 7, 10, // CharStrings INDEX.
                    248, 36, 14, 248, 136, 14, 248, 236, 14, // Three widths.
                ],
            ),
        ]);
    } else if extra == Some(*b"FFTM") {
        let mut table = vec![0; 28];
        table[3] = 1;
        tables.push((*b"FFTM", table));
    } else {
        tables.extend(extra.map(|tag| (tag, Vec::new())));
    }
    tables.sort_unstable_by_key(|(tag, _)| *tag);
    let power = tables.len().next_power_of_two() >> usize::from(!tables.len().is_power_of_two());
    let mut result = words(&[
        1,
        0,
        tables.len() as u16,
        (16 * power) as u16,
        power.ilog2() as u16,
        (16 * (tables.len() - power)) as u16,
    ]);
    if cff {
        result[..4].copy_from_slice(b"OTTO");
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        result.extend(tag);
        result.extend(0u32.to_be_bytes());
        result.extend((offset as u32).to_be_bytes());
        result.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        result.extend(data);
        result.resize(result.len().next_multiple_of(4), 0);
    }
    result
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

fn with_source(extra: Option<[u8; 4]>, test: impl FnOnce(Source<'_>)) {
    with_bytes(fixture(extra), test);
}

fn with_bytes(bytes: Vec<u8>, test: impl FnOnce(Source<'_>)) {
    let font = FontInfo {
        id: "test".into(),
        origin: Origin::Catalog,
        family: "Source Family".into(),
        style: "Regular".into(),
        version: Some("v1".into()),
        source: Some("Fixture Press".into()),
        source_url: None,
        path: "source.ttf".into(),
        face: 0,
        sha256: sha256(&bytes),
        license_kind: Some(LicenseKind::Mit),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "LICENSE.txt".into(),
            sha256: sha256(LICENSE),
            role: DocumentRole::License,
        }],
    };
    let documents = [SourceDocument {
        path: &font.licenses[0].path,
        bytes: LICENSE,
    }];
    test(Source {
        font: &font,
        bytes: &bytes,
        documents: &documents,
        reserved_font_names: None,
    });
}

#[test]
fn adr0011_i4_preserves_full_layout_and_names_referenced_in_the_font() {
    with_source(None, |source| {
        let temp = tempfile::tempdir().unwrap();
        let recipe = Recipe::parse(RECIPE).unwrap();
        let to = temp.path().join("composite");
        let exported = export(&recipe, &[source], &ALLOCATIONS, &to).unwrap();
        let original = FontRef::new(source.bytes).unwrap();
        let bytes = fs::read(exported.font.unwrap()).unwrap();
        let result = FontRef::new(&bytes).unwrap();
        for tag in [
            b"GSUB", b"GPOS", b"GDEF", b"cmap", b"maxp", b"vhea", b"vmtx",
        ] {
            assert_eq!(result.table_data(tag), original.table_data(tag), "{tag:?}");
        }
        assert!(result.table_data(b"DSIG").is_none());
        assert_eq!(
            result.cmap().unwrap().map_codepoint('A'),
            Some(GlyphId::new(2))
        );
        assert_eq!(
            result
                .cmap()
                .unwrap()
                .map_variant(u32::from('A'), 0xFE0Fu32),
            Some(MapVariant::Variant(GlyphId::new(1)))
        );
        let read_name = |id| result.name_string(id).unwrap();
        assert_eq!(read_name(1), "Derived Family");
        assert_ne!(read_name(3), "Original identity");
        assert_ne!(read_name(6), "SourceFamily");
        assert_eq!(read_name(300), "Layout label");
        assert_eq!(result.lang_tag(0).unwrap(), "en");
        assert_eq!(
            bytes.as_chunks::<4>().0.iter().fold(0u32, |sum, word| sum
                .wrapping_add(u32::from_be_bytes(*word))),
            0xB1B0_AFBA
        );
        assert_eq!(
            fs::read(to.join("notices").join(format!("{}.txt", sha256(LICENSE)))).unwrap(),
            LICENSE
        );
    });
}

#[test]
fn adr0058_i2_identity_export_omits_fftm_and_records_the_original_digest() {
    let compose = |extra| {
        let temp = tempfile::tempdir().unwrap();
        let recipe = Recipe::parse(RECIPE).unwrap();
        let mut output = Vec::new();
        with_source(extra, |source| {
            let export = ktav_fonts::compose_ttf::export(
                &recipe,
                &[source],
                &ALLOCATIONS,
                &temp.path().join("out"),
            )
            .unwrap();
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(export.composition).unwrap()).unwrap();
            assert_eq!(
                record["preflight"]["fonts"][0]["sha256"],
                sha256(source.bytes)
            );
            output = fs::read(export.font.unwrap()).unwrap();
        });
        output
    };
    let timestamped = compose(Some(*b"FFTM"));
    let plain = compose(None);
    let timestamped = FontRef::new(&timestamped).unwrap();
    let plain = FontRef::new(&plain).unwrap();
    assert!(timestamped.table_offset(b"FFTM").is_none());
    for tag in [b"cmap", b"glyf", b"hmtx", b"GSUB", b"GPOS", b"GDEF"] {
        assert_eq!(timestamped.table_data(tag), plain.table_data(tag));
    }
}

#[test]
fn adr0058_i3_identity_export_checks_the_fftm_version() {
    let mut bytes = fixture(Some(*b"FFTM"));
    let offset = FontRef::new(&bytes).unwrap().table_offset(b"FFTM").unwrap();
    bytes[offset + 3] = 2;
    with_bytes(bytes, |source| {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("out");
        let recipe = Recipe::parse(RECIPE).unwrap();
        let error =
            ktav_fonts::compose_ttf::export(&recipe, &[source], &ALLOCATIONS, &output).unwrap_err();
        assert_eq!(error.code, "unsupported_composite_font");
        assert!(error.message.contains("FFTM"));
        assert!(!output.exists());
    });
}

#[test]
fn adr0011_i4_identity_export_rejects_partial_variable_and_color_fonts() {
    for (extra, allocation) in [
        (None, &ALLOCATIONS[..1]),
        (Some(*b"fvar"), &ALLOCATIONS[..]),
        (Some(*b"COLR"), &ALLOCATIONS[..]),
    ] {
        with_source(extra, |source| {
            let temp = tempfile::tempdir().unwrap();
            let output = temp.path().join("missing");
            let recipe = Recipe::parse(RECIPE).unwrap();
            let error = export(&recipe, &[source], allocation, &output).unwrap_err();
            assert_eq!(error.code, "unsupported_composite_font");
            assert!(!output.exists());
        });
    }
}

#[test]
fn adr0011_i4_identity_export_rejects_an_out_of_range_glyph_reference() {
    let mut bytes = fixture(None);
    let font = FontRef::new(&bytes).unwrap();
    let cmap_offset = font.table_offset(b"cmap").unwrap();
    // Replace the non-default A + U+FE0F glyph in format 14.
    bytes[cmap_offset + 88..cmap_offset + 90].copy_from_slice(&12u16.to_be_bytes());
    with_bytes(bytes, |source| {
        let temp = tempfile::tempdir().unwrap();
        let to = temp.path().join("composite");
        let recipe = Recipe::parse(RECIPE).unwrap();
        let err = export(&recipe, &[source], &ALLOCATIONS, &to).unwrap_err();
        assert_eq!(err.code, "unsupported_composite_font");
        assert!(err.message.contains("absent glyph"));
        assert!(!to.exists());
    });
}

#[test]
fn adr0011_i4_preserves_static_cff_programs_and_uses_the_derived_open_type_name() {
    with_source(Some(*b"CFF "), |source| {
        let temp = tempfile::tempdir().unwrap();
        let recipe = Recipe::parse(RECIPE).unwrap();
        let to = temp.path().join("composite");
        let exported = export(&recipe, &[source], &ALLOCATIONS, &to).unwrap();
        let exported_font = exported.font.as_ref().unwrap();
        assert_eq!(exported_font.file_name().unwrap(), "font.otf");
        let bytes = fs::read(exported_font).unwrap();
        let original = FontRef::new(source.bytes).unwrap();
        let new = FontRef::new(&bytes).unwrap();
        assert_eq!(
            new.table_data(b"CFF ").unwrap(),
            original.table_data(b"CFF ").unwrap()
        );
        assert!(new.name_string(6).unwrap().starts_with("Derived-Family-"));
    });
}
