use ktav_fonts::catalog::{
    self, ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs,
};
use ktav_fonts::compose::{
    CharacterClass, ComposeMode, CompositeKind, Recipe, Source, SourceDocument,
    VirtualCompositeConfig, preflight, preflight_with_mode,
};
use ktav_fonts::compose_ttf::{Allocation, ComposeResult, export, export_virtual};
use ktav_fonts::probe::inspect_composite;
use ktav_fonts::zip::{ZipWriter, write::FileOptions};
use ktav_fonts::{DocumentRole, FontInfo, Library, LicenseDocument, LicenseKind, Origin, sha256};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

const FONT_A: &[u8] = include_bytes!("../fixtures/adr0047/edit.ttf");
const LICENSE_OFL: &[u8] = b"Copyright Test Authors. SIL Open Font License 1.1 fixture.";
const LICENSE_CC_BY_ND: &[u8] = b"Copyright Test Authors. CC BY-ND 4.0 fixture.";

fn install_mixed_catalog(state: &Path) -> (FontInfo, FontInfo) {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in [
        ("FontA.ttf", FONT_A),
        ("FontB.ttf", FONT_A),
        ("OFL.txt", LICENSE_OFL),
        ("CC-BY-ND.txt", LICENSE_CC_BY_ND),
    ] {
        zip.start_file(path, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let file = |path: &str| InputFile {
        archive: "fixture".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: "1".into(),
        archives: BTreeMap::from([(
            "fixture".into(),
            InputArchive {
                source: "Fixture Press".into(),
                release: "v1".into(),
                url: "https://example.invalid/font.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![
            InputFont {
                file: file("FontA.ttf"),
                license_kind: LicenseKind::Mit,
                documents: vec![InputDocument {
                    file: file("OFL.txt"),
                    role: DocumentRole::License,
                }],
            },
            InputFont {
                file: file("FontB.ttf"),
                license_kind: LicenseKind::CcByNd40,
                documents: vec![InputDocument {
                    file: file("CC-BY-ND.txt"),
                    role: DocumentRole::License,
                }],
            },
        ],
    };
    let snapshot =
        catalog::build_with(
            &inputs,
            &state.join("snapshot.zip"),
            |_| Ok(archive.clone()),
        )
        .unwrap();
    catalog::install(state, "1", &snapshot.path, &snapshot.sha256).unwrap();
    let fonts = catalog::Catalog::open(state).unwrap().fonts().to_vec();
    let ofl = fonts
        .iter()
        .find(|f| f.license_kind == Some(LicenseKind::Mit))
        .unwrap()
        .clone();
    let nd = fonts
        .iter()
        .find(|f| f.license_kind == Some(LicenseKind::CcByNd40))
        .unwrap()
        .clone();
    (ofl, nd)
}

fn uniform_recipe(family: &str, font_id: &str) -> Recipe {
    let mut text = format!("family = \"{family}\"\n");
    for class in [
        "kanji",
        "kana",
        "fullwidth-punctuation",
        "fullwidth-symbols",
        "halfwidth-latin",
        "halfwidth-digits",
    ] {
        use std::fmt::Write as _;
        writeln!(text, "{class} = {{ font = \"{font_id}\" }}").unwrap();
    }
    Recipe::parse(&text).unwrap()
}

fn make_font_info(
    id: &str,
    family: &str,
    origin: Origin,
    license_kind: Option<LicenseKind>,
    license_unconfirmed: bool,
    available: bool,
    doc_path: Option<(&str, &[u8])>,
) -> FontInfo {
    let licenses = match doc_path {
        Some((path, bytes)) => vec![LicenseDocument {
            path: PathBuf::from(path),
            sha256: sha256(bytes),
            role: DocumentRole::License,
        }],
        None => Vec::new(),
    };
    FontInfo {
        id: id.to_owned(),
        origin,
        family: family.to_owned(),
        style: "Regular".to_owned(),
        version: Some("1.0".to_owned()),
        source: Some("Test".to_owned()),
        source_url: None,
        path: PathBuf::from(format!("{id}.ttf")),
        face: 0,
        sha256: sha256(FONT_A),
        licenses,
        license_kind,
        license_unconfirmed,
        available,
    }
}

#[test]
fn adr0080_i1_materialized_and_virtual_output_artifacts() {
    let state = ktav_fonts::tempfile::tempdir().unwrap();
    let (ofl, _) = install_mixed_catalog(state.path());
    let library = Library::open(state.path()).unwrap();
    let recipe = uniform_recipe("ADR 0080 I1 Composite", &ofl.id);

    let mat_dir = state.path().join("out-materialized");
    let mat_res: ComposeResult = library
        .compose_with_mode(&recipe, &mat_dir, ComposeMode::Materialized)
        .unwrap();
    assert_eq!(mat_res.kind, CompositeKind::Materialized);
    assert!(mat_res.font.as_ref().is_some_and(|p| p.is_file()));
    assert!(mat_res.virtual_config.is_none());
    assert!(mat_res.composition.is_file());
    assert_eq!(mat_res.license, Some(LicenseKind::Mit));
    assert!(mat_res.virtual_license.is_none());
    assert!(!mat_dir.join("virtual-composite.toml").exists());

    let mat_json: Value = serde_json::from_slice(&fs::read(&mat_res.composition).unwrap()).unwrap();
    assert_eq!(mat_json["kind"], "materialized");
    assert!(mat_json["font_sha256"].is_string());

    let virt_dir = state.path().join("out-virtual");
    let virt_res: ComposeResult = library.compose_virtual(&recipe, &virt_dir).unwrap();
    assert_eq!(virt_res.kind, CompositeKind::Virtual);
    assert!(virt_res.font.is_none());
    assert!(
        virt_res
            .virtual_config
            .as_ref()
            .is_some_and(|p| p.is_file())
    );
    assert!(virt_res.composition.is_file());
    assert!(virt_res.license.is_none());
    assert!(virt_res.virtual_license.is_some());
    assert!(!virt_dir.join("font.ttf").exists());
    assert!(!virt_dir.join("font.otf").exists());

    let virt_json: Value =
        serde_json::from_slice(&fs::read(&virt_res.composition).unwrap()).unwrap();
    assert_eq!(virt_json["kind"], "virtual");
    assert!(virt_json.get("font_sha256").is_none());
}

#[test]
fn adr0080_i2_virtual_allows_non_modifiable_licensed_sources_and_rejects_unavailable() {
    let dir = ktav_fonts::tempfile::tempdir().unwrap();
    let nd_font = make_font_info(
        "nd-font",
        "ND Family",
        Origin::Catalog,
        Some(LicenseKind::CcByNd40),
        false,
        true,
        Some(("CC-BY-ND.txt", LICENSE_CC_BY_ND)),
    );
    let sys_font = make_font_info(
        "system-font",
        "System Family",
        Origin::System,
        Some(LicenseKind::Ipa10),
        false,
        true,
        Some(("IPA.txt", LICENSE_OFL)),
    );

    let nd_docs = [SourceDocument {
        path: Path::new("CC-BY-ND.txt"),
        bytes: LICENSE_CC_BY_ND,
    }];
    let sys_docs = [SourceDocument {
        path: Path::new("IPA.txt"),
        bytes: LICENSE_OFL,
    }];
    let sources = [
        Source {
            font: &nd_font,
            bytes: FONT_A,
            documents: &nd_docs,
            reserved_font_names: None,
        },
        Source {
            font: &sys_font,
            bytes: FONT_A,
            documents: &sys_docs,
            reserved_font_names: None,
        },
    ];

    let recipe_text = r#"
family = "ADR 0080 Mixed Virtual"
kanji = { font = "nd-font" }
kana = { font = "system-font" }
fullwidth-punctuation = { font = "nd-font" }
fullwidth-symbols = { font = "system-font" }
halfwidth-latin = { font = "nd-font" }
halfwidth-digits = { font = "system-font" }
"#;
    let recipe = Recipe::parse(recipe_text).unwrap();

    let allocations = [Allocation {
        character: 'A',
        class: CharacterClass::HalfwidthLatin,
    }];
    // Materialized mode must reject ND / non-modifiable / mixed licenses.
    let mat_report = preflight(&recipe, &sources).unwrap();
    assert!(!mat_report.allowed);
    let mat_dest = dir.path().join("mat-fail");
    assert!(export(&recipe, &sources, &allocations, &mat_dest).is_err());
    assert!(!mat_dest.exists());

    // Virtual mode must allow ND + system/IPA mixed licenses.
    let virt_report = preflight_with_mode(&recipe, &sources, ComposeMode::Virtual).unwrap();
    assert!(virt_report.allowed, "issues: {:?}", virt_report.issues);
    let virt_dest = dir.path().join("virt-ok");
    let virt_res = export_virtual(&recipe, &sources, &allocations, &virt_dest).unwrap();
    assert_eq!(virt_res.kind, CompositeKind::Virtual);
    assert!(virt_dest.join("virtual-composite.toml").is_file());
    assert!(!virt_dest.join("font.ttf").exists());

    // Unavailable font must be rejected without creating destination directory.
    let mut unavail_font = nd_font.clone();
    unavail_font.available = false;
    let unavail_sources = [Source {
        font: &unavail_font,
        bytes: FONT_A,
        documents: &nd_docs,
        reserved_font_names: None,
    }];
    let unavail_recipe = uniform_recipe("ADR 0080 Unavail", "nd-font");
    let unavail_dest = dir.path().join("virt-unavail");
    let err = export_virtual(
        &unavail_recipe,
        &unavail_sources,
        &allocations,
        &unavail_dest,
    )
    .unwrap_err();
    assert_eq!(err.code, "font_unavailable");
    assert!(!unavail_dest.exists());
}

#[test]
fn adr0080_i3_virtual_config_preserves_allocations_adjustments_and_fallbacks() {
    let dir = ktav_fonts::tempfile::tempdir().unwrap();
    let f1 = make_font_info(
        "font-1",
        "Family One",
        Origin::Catalog,
        Some(LicenseKind::Ofl11),
        false,
        true,
        Some(("OFL.txt", LICENSE_OFL)),
    );
    let f2 = make_font_info(
        "font-2",
        "Family Two",
        Origin::Catalog,
        Some(LicenseKind::CcByNd40),
        false,
        true,
        Some(("CC-BY-ND.txt", LICENSE_CC_BY_ND)),
    );
    let d1 = [SourceDocument {
        path: Path::new("OFL.txt"),
        bytes: LICENSE_OFL,
    }];
    let d2 = [SourceDocument {
        path: Path::new("CC-BY-ND.txt"),
        bytes: LICENSE_CC_BY_ND,
    }];
    let sources = [
        Source {
            font: &f1,
            bytes: FONT_A,
            documents: &d1,
            reserved_font_names: None,
        },
        Source {
            font: &f2,
            bytes: FONT_A,
            documents: &d2,
            reserved_font_names: None,
        },
    ];

    let recipe_text = r#"
family = "ADR 0080 Adjustments"
kanji = { font = "font-1", size = 100.0, baseline = 0.0, vertical-scale = 100.0, horizontal-scale = 100.0 }
kana = { font = "font-2", size = 95.0, baseline = 0.0, vertical-scale = 98.0, horizontal-scale = 96.0, scale-from-center = true }
fullwidth-punctuation = { font = "font-1", size = 92.5, baseline = -2.0, vertical-scale = 100.0, horizontal-scale = 95.0 }
fullwidth-symbols = { font = "font-1", size = 100.0, baseline = 1.5, vertical-scale = 102.0, horizontal-scale = 100.0 }
halfwidth-latin = { font = "font-2", size = 105.0, baseline = 2.0, vertical-scale = 100.0, horizontal-scale = 90.0 }
halfwidth-digits = { font = "font-2", size = 105.0, baseline = 2.0, vertical-scale = 100.0, horizontal-scale = 90.0 }

[[special]]
font = "font-1"
characters = "あいう"
size = 110.0
baseline = 0.0
vertical-scale = 105.0
horizontal-scale = 95.0
scale-from-center = true

[[special]]
font = "font-2"
characters = "ABC"
size = 88.0
baseline = -3.0
vertical-scale = 90.0
horizontal-scale = 110.0
"#;
    let recipe = Recipe::parse(recipe_text).unwrap();
    let allocations = [Allocation {
        character: 'A',
        class: CharacterClass::HalfwidthLatin,
    }];
    let dest = dir.path().join("virt-i3");
    let res = export_virtual(&recipe, &sources, &allocations, &dest).unwrap();
    let config_path = res.virtual_config.unwrap();
    let parsed: VirtualCompositeConfig =
        toml::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();

    assert_eq!(parsed.version, 1);
    assert_eq!(parsed.kind, CompositeKind::Virtual);
    assert_eq!(parsed.family, recipe.family);
    assert_eq!(parsed.recipe, recipe);
    assert_eq!(
        parsed.fallback,
        recipe
            .font_ids()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    );
    assert_eq!(parsed.sources.len(), 2);
    assert_eq!(parsed.sources[0].id, f1.id);
    assert_eq!(parsed.sources[0].sha256, f1.sha256);
    assert_eq!(parsed.sources[0].face, f1.face);
    assert_eq!(parsed.sources[1].id, f2.id);
    assert_eq!(parsed.sources[1].sha256, f2.sha256);
    assert_eq!(parsed.sources[1].face, f2.face);
    assert!(parsed.license_requirements.requires_attribution);
    assert!(parsed.license_requirements.requires_notice);
}

#[test]
fn adr0080_i4_inspect_distinguishes_materialized_virtual_and_inconsistent() {
    let state = ktav_fonts::tempfile::tempdir().unwrap();
    let (ofl, _) = install_mixed_catalog(state.path());
    let library = Library::open(state.path()).unwrap();
    let recipe = uniform_recipe("ADR 0080 I4 Inspect", &ofl.id);

    let mat_dir = state.path().join("mat");
    library.compose(&recipe, &mat_dir).unwrap();
    let mat_insp = inspect_composite(&mat_dir).unwrap();
    assert_eq!(mat_insp.kind, CompositeKind::Materialized);
    assert!(mat_insp.font.is_some());
    assert!(mat_insp.virtual_config.is_none());

    let virt_dir = state.path().join("virt");
    library.compose_virtual(&recipe, &virt_dir).unwrap();
    let virt_dir_insp = inspect_composite(&virt_dir).unwrap();
    assert_eq!(virt_dir_insp.kind, CompositeKind::Virtual);
    assert!(virt_dir_insp.font.is_none());
    assert!(virt_dir_insp.virtual_config.is_some());

    let virt_toml_insp = inspect_composite(&virt_dir.join("virtual-composite.toml")).unwrap();
    assert_eq!(virt_toml_insp.kind, CompositeKind::Virtual);

    // Legacy materialized composition.json without `kind` field.
    let legacy_dir = state.path().join("legacy");
    fs::create_dir(&legacy_dir).unwrap();
    fs::copy(mat_dir.join("font.ttf"), legacy_dir.join("font.ttf")).unwrap();
    let mut legacy_json: Value =
        serde_json::from_slice(&fs::read(mat_dir.join("composition.json")).unwrap()).unwrap();
    legacy_json.as_object_mut().unwrap().remove("kind");
    fs::write(
        legacy_dir.join("composition.json"),
        serde_json::to_vec_pretty(&legacy_json).unwrap(),
    )
    .unwrap();
    let legacy_insp = inspect_composite(&legacy_dir).unwrap();
    assert_eq!(legacy_insp.kind, CompositeKind::Materialized);

    // Inconsistent directory: `kind: "virtual"` with `font.ttf` present.
    let bad_dir = state.path().join("bad-inconsistent");
    fs::create_dir(&bad_dir).unwrap();
    fs::copy(
        virt_dir.join("composition.json"),
        bad_dir.join("composition.json"),
    )
    .unwrap();
    fs::copy(
        virt_dir.join("virtual-composite.toml"),
        bad_dir.join("virtual-composite.toml"),
    )
    .unwrap();
    fs::copy(mat_dir.join("font.ttf"), bad_dir.join("font.ttf")).unwrap();
    let err = inspect_composite(&bad_dir).unwrap_err();
    assert_eq!(err.code, "inconsistent_composite_artifact");
}
