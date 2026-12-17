use ktav_fonts::compose::{Recipe, Source, SourceDocument};
use ktav_fonts::compose_ttf::{allocate, export};
use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin, catalog, glyphs, read_faces,
    sha256,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const BASE_FONT: &[u8] = include_bytes!("../fixtures/adr0047/edit.ttf");
const LICENSE: &[u8] = b"Copyright 2026 The Edit Fixture Authors.\nMIT License\n";

fn unique_temp_dir(label: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ktav-adr0078-{label}-{id}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn adr0078_i1_wasi_supports_offline_compose_and_font_build() {
    let dir = unique_temp_dir("build-compose");

    let svg_path = dir.join("a.svg");
    fs::write(
        &svg_path,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
  <path d="M100 100 L900 100 L900 900 L100 900 Z"/>
</svg>
"#,
    )
    .expect("write svg");

    let manifest_path = dir.join("font.toml");
    fs::write(
        &manifest_path,
        r#"[font]
family = "ADR0078 Offline"
version = "1.000"

[[glyph]]
name = "a"
svg = "a.svg"
codepoint = "U+0041"
"#,
    )
    .expect("write manifest");

    let manifest = glyphs::Manifest::from_path(&manifest_path).expect("parse manifest");
    let build_out = dir.join("built");
    let built = glyphs::build(&manifest, &build_out).expect("build font");
    assert!(built.font.is_file());
    assert!(built.record.is_file());
    let built_bytes = fs::read(&built.font).expect("read built font");
    let faces = read_faces(&built_bytes).expect("read built faces");
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].family, "ADR0078 Offline");

    let docs = [SourceDocument {
        path: std::path::Path::new("OFL.txt"),
        bytes: LICENSE,
    }];
    let info = FontInfo {
        id: "catalog:adr0078".into(),
        origin: Origin::Catalog,
        family: "Edit Fixture".into(),
        style: "Regular".into(),
        version: Some("1.000".into()),
        source: Some("ADR 0078 fixtures".into()),
        source_url: None,
        path: "edit.ttf".into(),
        face: 0,
        sha256: sha256(BASE_FONT),
        license_kind: Some(LicenseKind::Mit),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "OFL.txt".into(),
            sha256: sha256(LICENSE),
            role: DocumentRole::License,
        }],
    };
    let source = Source {
        font: &info,
        bytes: BASE_FONT,
        documents: &docs,
        reserved_font_names: None,
    };
    let recipe = Recipe::parse(
        r#"family = "ADR0078 Composite"

[kanji]
font = "catalog:adr0078"

[kana]
font = "catalog:adr0078"

[fullwidth-punctuation]
font = "catalog:adr0078"

[fullwidth-symbols]
font = "catalog:adr0078"

[halfwidth-latin]
font = "catalog:adr0078"

[halfwidth-digits]
font = "catalog:adr0078"
"#,
    )
    .expect("parse recipe");
    let allocations = allocate(&recipe, &[source]).expect("allocate recipe");
    let composed = export(&recipe, &[source], &allocations, &dir.join("composed"))
        .expect("export composite font");
    let composed_font = composed.font.as_ref().expect("composed font path");
    assert!(composed_font.is_file());
    assert!(
        !fs::read(composed_font)
            .expect("read composite font")
            .is_empty()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn adr0078_i1_wasi_catalog_list_from_local_zip() {
    let dir = unique_temp_dir("catalog-list-from");
    let zip_path = dir.join("catalog-1.zip");
    let inputs = catalog::Inputs {
        version: "1".to_owned(),
        archives: Default::default(),
        fonts: Vec::new(),
    };
    let snapshot = catalog::build_with(&inputs, &zip_path, |_| {
        unreachable!("empty archives must not fetch")
    })
    .expect("build local catalog snapshot");

    let fonts =
        catalog::list_from(&snapshot.version, &snapshot.path, &snapshot.sha256).expect("list_from");
    assert!(fonts.is_empty());

    let state_dir = dir.join("state");
    let selected = catalog::install(
        &state_dir,
        &snapshot.version,
        &snapshot.path,
        &snapshot.sha256,
    )
    .expect("install local catalog");
    assert_eq!(selected, "1");

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(target_os = "wasi")]
#[test]
fn adr0078_i2_wasi_rejects_remote_catalog_and_system_fonts() {
    let dir = unique_temp_dir("wasi-reject");
    let state_dir = dir.join("state");

    let list_err = catalog::list(&state_dir, "1", true, |_| {}).unwrap_err();
    assert_eq!(list_err.code, "network_unavailable");

    let update_err = catalog::update(&state_dir, "1").unwrap_err();
    assert_eq!(update_err.code, "network_unavailable");

    let library = ktav_fonts::Library::open(&state_dir).expect("open library");
    let system_err = library.search(None, Some(Origin::System)).unwrap_err();
    assert_eq!(system_err.code, "system_fonts_unavailable");

    let _ = fs::remove_dir_all(&dir);
}
