use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    compose::{CharacterClass, Recipe, Source, SourceDocument, preflight},
    sha256,
};

const RECIPE: &str = r#"
family = "Example Composite"
kanji = { font = "ja" }
kana = { font = "ja", size = 95, scale-from-center = true }
fullwidth-punctuation = { font = "ja" }
fullwidth-symbols = { font = "ja" }
halfwidth-latin = { font = "en", baseline = 2 }
halfwidth-digits = { font = "en" }

[[special]]
characters = "「」"
font = "en"
horizontal-scale = 95
"#;

fn font_bytes(fs_type: u16) -> Vec<u8> {
    let mut bytes = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    bytes.extend(b"OS/2");
    bytes.extend(0u32.to_be_bytes());
    bytes.extend(28u32.to_be_bytes());
    bytes.extend(78u32.to_be_bytes());
    let mut os2 = [0u8; 78];
    os2[8..10].copy_from_slice(&fs_type.to_be_bytes());
    bytes.extend(os2);
    bytes
}

fn fixture(id: &str, license: LicenseKind, font: &[u8], document: &[u8]) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin: Origin::Catalog,
        family: format!("Fixture {id}"),
        style: "Regular".into(),
        version: Some("1.0".into()),
        source: Some("Fixture Press".into()),
        source_url: None,
        path: "Fixture.ttf".into(),
        face: 0,
        sha256: sha256(font),
        licenses: vec![LicenseDocument {
            path: "LICENSE-fixture.txt".into(),
            sha256: sha256(document),
            role: DocumentRole::License,
        }],
        license_kind: Some(license),
        license_unconfirmed: false,
        available: true,
    }
}

#[test]
fn adr0011_i1_i2_special_characters_override_their_verified_class() {
    let recipe = Recipe::parse(RECIPE).unwrap();
    assert_eq!(recipe.font_ids(), ["ja", "en"]);
    let kana = recipe.for_character('か', CharacterClass::Kana).unwrap();
    assert_eq!(kana.font, "ja");
    assert_eq!(kana.size, 95.0);
    assert!(kana.scale_from_center);
    assert_eq!(kana.baseline, 0.0);
    let special = recipe
        .for_character('」', CharacterClass::FullwidthPunctuation)
        .unwrap();
    assert_eq!(special.font, "en");
    assert_eq!(special.horizontal_scale, 95.0);
    assert_eq!(special.vertical_scale, 100.0);
}

#[test]
fn adr0011_i1_a3_last_special_controls_overlapping_characters() {
    let recipe = format!("{RECIPE}\n[[special]]\ncharacters = \"」\"\nfont = \"ja\"");
    let recipe = Recipe::parse(&recipe).unwrap();
    assert_eq!(
        recipe
            .for_character('「', CharacterClass::FullwidthPunctuation)
            .unwrap()
            .font,
        "en"
    );
    assert_eq!(
        recipe
            .for_character('」', CharacterClass::FullwidthPunctuation)
            .unwrap()
            .font,
        "ja"
    );
}

#[test]
fn adr0011_i1_a3_classifies_measured_indesign_characters() {
    use CharacterClass::*;
    for (group, expected) in [
        ("漢々ｧ\u{ff9e}\u{3099}一", Kanji),
        ("あアー", Kana),
        ("「」、。！—", FullwidthPunctuation),
        ("Ａ０＃＄゛α−", FullwidthSymbols),
        ("A!$%é", HalfwidthLatin),
        ("0", HalfwidthDigits),
    ] {
        for character in group.chars() {
            assert_eq!(
                CharacterClass::from_indesign_2027(character),
                Some(expected)
            );
        }
    }
    assert_eq!(
        CharacterClass::from_indesign_2027('9'),
        Some(HalfwidthDigits)
    );
    assert_eq!(CharacterClass::from_indesign_2027('ｿ'), Some(Kanji));
    assert_eq!(
        CharacterClass::from_indesign_2027('・'),
        Some(FullwidthPunctuation)
    );
    assert_eq!(CharacterClass::from_indesign_2027('字'), Some(Kanji));
    assert_eq!(CharacterClass::from_indesign_2027('𠮟'), Some(Kanji));
    assert_eq!(CharacterClass::from_indesign_2027('\u{10ffff}'), None);
}

#[test]
fn adr0011_i2_rejects_inconsistent_center_scaling() {
    assert_eq!(
        Recipe::parse(&RECIPE.replace("size = 95", "size = 95, baseline = 3"))
            .unwrap_err()
            .code,
        "invalid_recipe"
    );
    assert_eq!(
        Recipe::parse(&RECIPE.replace("horizontal-scale = 95", "horizontal-scale = 0"))
            .unwrap_err()
            .code,
        "invalid_recipe"
    );
    assert!(Recipe::parse(&RECIPE.replace("horizontal-scale = 95", "typo = 95")).is_err());
}

#[test]
fn adr0011_i3_a2_requires_verified_source_bytes_and_complete_mit_notices() {
    let recipe = Recipe::parse(RECIPE).unwrap();
    let font = font_bytes(0);
    let primary_doc = b"Copyright Primary Authors. MIT permission notice.";
    let secondary_doc = b"Copyright Secondary Authors. MIT permission notice.";
    let primary = fixture("ja", LicenseKind::Mit, &font, primary_doc);
    let secondary = fixture("en", LicenseKind::Mit, &font, secondary_doc);
    let documents = [
        SourceDocument {
            path: &primary.licenses[0].path,
            bytes: primary_doc,
        },
        SourceDocument {
            path: &secondary.licenses[0].path,
            bytes: secondary_doc,
        },
    ];
    let sources = [
        Source {
            font: &primary,
            bytes: &font,
            documents: &documents[..1],
            reserved_font_names: None,
        },
        Source {
            font: &secondary,
            bytes: &font,
            documents: &documents[1..],
            reserved_font_names: None,
        },
    ];
    let report = preflight(&recipe, &sources).unwrap();
    assert!(report.allowed);
    assert_eq!(report.output_license, Some(LicenseKind::Mit));
    assert_eq!(report.fonts[1].documents[0].sha256, sha256(secondary_doc));
    assert_eq!(report.fonts[0].version.as_deref(), Some("1.0"));

    let wrong = [SourceDocument {
        path: &secondary.licenses[0].path,
        bytes: primary_doc,
    }];
    let report = preflight(
        &recipe,
        &[
            sources[0],
            Source {
                documents: &wrong,
                ..sources[1]
            },
        ],
    )
    .unwrap();
    assert!(!report.allowed);
    assert_eq!(report.issues[0].code, "license_document_changed");
    assert_eq!(report.issues[0].font_id.as_deref(), Some("en"));
}

#[test]
fn adr0011_i3_a2_requires_rfn_evidence_and_rejects_reused_names_and_restricted_bits() {
    let recipe = Recipe::parse(&RECIPE.replace("Example Composite", "RESERVED Composite")).unwrap();
    let font = font_bytes(0);
    let restricted = font_bytes(2);
    let first = b"Copyright First Authors. With Reserved Font Name Reserved.";
    let second = b"Copyright Other Authors. OFL.";
    let ja = fixture("ja", LicenseKind::Ofl11, &font, first);
    let en = fixture("en", LicenseKind::Ofl11, &restricted, second);
    let first_doc = [SourceDocument {
        path: &ja.licenses[0].path,
        bytes: first,
    }];
    let second_doc = [SourceDocument {
        path: &en.licenses[0].path,
        bytes: second,
    }];
    let names = ["Reserved".into()];
    let sources = [
        Source {
            font: &ja,
            bytes: &font,
            documents: &first_doc,
            reserved_font_names: Some(&names),
        },
        Source {
            font: &en,
            bytes: &restricted,
            documents: &second_doc,
            reserved_font_names: None,
        },
    ];
    let report = preflight(&recipe, &sources).unwrap();
    assert!(!report.allowed);
    assert_eq!(report.output_license, None);
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == "reserved_font_name")
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == "rfn_unverified")
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == "embedding_restriction")
    );
    assert_eq!(report.fonts[1].fs_type, Some(2));
}

#[test]
fn adr0011_i3_a2_mixed_license_compositions_and_missing_sources_need_review() {
    let recipe = Recipe::parse(RECIPE).unwrap();
    let bytes = font_bytes(0);
    let ofl_bytes = b"Copyright OFL Authors. OFL.";
    let mit_bytes = b"Copyright MIT Authors. MIT.";
    let ja = fixture("ja", LicenseKind::Ofl11, &bytes, ofl_bytes);
    let en = fixture("en", LicenseKind::Mit, &bytes, mit_bytes);
    let ja_doc = [SourceDocument {
        path: &ja.licenses[0].path,
        bytes: ofl_bytes,
    }];
    let en_doc = [SourceDocument {
        path: &en.licenses[0].path,
        bytes: mit_bytes,
    }];
    let ja_source = Source {
        font: &ja,
        bytes: &bytes,
        documents: &ja_doc,
        reserved_font_names: Some(&[]),
    };
    let en_source = Source {
        font: &en,
        bytes: &bytes,
        documents: &en_doc,
        reserved_font_names: None,
    };
    let mixed = preflight(&recipe, &[ja_source, en_source]).unwrap();
    assert!(!mixed.allowed);
    assert!(
        mixed
            .issues
            .iter()
            .any(|issue| issue.code == "license_combination_unverified")
    );
    let missing = preflight(&recipe, &[ja_source]).unwrap();
    assert!(!missing.allowed);
    assert!(
        missing
            .issues
            .iter()
            .any(|issue| issue.font_id.as_deref() == Some("en"))
    );
}

#[test]
fn adr0011_i3_keeps_verified_ofl_declarations_in_allowed_report() {
    let recipe = Recipe::parse(&RECIPE.replace("Example Composite", "Distinct Composite")).unwrap();
    let font = font_bytes(0);
    let first = b"Copyright First Authors. With Reserved Font Name Reserved.";
    let second = b"Copyright Other Authors. OFL.";
    let ja = fixture("ja", LicenseKind::Ofl11, &font, first);
    let en = fixture("en", LicenseKind::Ofl11, &font, second);
    let first_doc = [SourceDocument {
        path: &ja.licenses[0].path,
        bytes: first,
    }];
    let second_doc = [SourceDocument {
        path: &en.licenses[0].path,
        bytes: second,
    }];
    let names = ["Reserved".into()];
    let report = preflight(
        &recipe,
        &[
            Source {
                font: &ja,
                bytes: &font,
                documents: &first_doc,
                reserved_font_names: Some(&names),
            },
            Source {
                font: &en,
                bytes: &font,
                documents: &second_doc,
                reserved_font_names: Some(&[]),
            },
        ],
    )
    .unwrap();
    assert!(report.allowed);
    assert_eq!(report.output_license, Some(LicenseKind::Ofl11));
    assert_eq!(report.fonts[0].reserved_font_names, ["Reserved"]);
    assert_eq!(report.fonts[0].documents[0].sha256, sha256(first));
}
