use ktav_fonts::tempfile;
use ktav_fonts::zip::{ZipWriter, write::FileOptions};
use ktav_fonts::{
    DocumentRole, Library, LicenseKind, Origin,
    catalog::{
        ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
        install,
    },
    compose::Recipe,
    sha256,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

#[path = "support/color_faces.rs"]
mod color_faces;
#[path = "support/layout_faces.rs"]
mod layout_faces;
#[path = "support/sofel_reader.rs"]
mod sofel_reader;

fn run(state: &Path, arguments: &[&str]) -> Output {
    let cache_home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("system-font-cache-home");
    Command::new(env!("CARGO_BIN_EXE_ktav"))
        .env("HOME", &cache_home)
        .env("XDG_CACHE_HOME", cache_home.join(".cache"))
        .arg("--state-dir")
        .arg(state)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn json(state: &Path, arguments: &[&str]) -> Value {
    let output = run(state, &[&["--json"], arguments].concat());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn write_font(directory: &Path, filename: &str, family: &str) -> PathBuf {
    let name = test_name_table(&[(1, family), (2, "Regular")]);
    let mut font = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    font.extend(b"name");
    for field in [0, 28, name.len() as u32] {
        font.extend(field.to_be_bytes());
    }
    font.extend(name);
    let path = directory.join(filename);
    fs::write(&path, font).unwrap();
    path
}

fn test_name_table(records: &[(u16, &str)]) -> Vec<u8> {
    let mut name = [0, records.len() as u16, (6 + records.len() * 12) as u16]
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect::<Vec<_>>();
    let mut storage = Vec::new();
    for &(id, value) in records {
        let offset = storage.len() as u16;
        storage.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
        for field in [3u16, 1, 0x0409, id, storage.len() as u16 - offset, offset] {
            name.extend(field.to_be_bytes());
        }
    }
    name.extend(storage);
    name
}

#[test]
fn adr0003_i5_a4_help_reports_the_same_content_from_both_forms() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");
    let commands: &[(&[&str], &[&str])] = &[
        (&["help"], &["--help"]),
        (&["help", "copy"], &["copy", "--help"]),
        (&["help", "compose"], &["compose", "--help"]),
        (
            &["help", "local", "register"],
            &["local", "register", "--help"],
        ),
    ];
    for (help, flag) in commands {
        let help = run(&state, help);
        let flag = run(&state, flag);
        assert!(
            help.status.success(),
            "{}",
            String::from_utf8_lossy(&help.stderr)
        );
        assert!(flag.status.success());
        assert_eq!(help.stdout, flag.stdout);
        assert!(help.stderr.is_empty());
    }
    for command in [&["help", "unknown"][..], &["help", "local", "unknown"]] {
        let unknown = run(&state, command);
        assert_eq!(unknown.status.code(), Some(2));
        assert!(unknown.stdout.is_empty());
        assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown"));
    }
    assert!(!state.exists());
}

#[test]
fn adr0003_i2_copy_requires_an_explicit_destination() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");
    let output = run(&state, &["copy", "font-id"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--to"));
    assert!(!state.exists());
}

#[test]
fn adr0003_i3_i4_empty_search_succeeds_and_missing_ids_return_structured_errors() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path();
    assert_eq!(json(state, &["search", "missing"]), serde_json::json!([]));

    let output = run(state, &["--json", "show", "unknown-font-id"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
    assert!(!error.code.is_empty());
    assert!(!error.message.is_empty());
}

#[test]
fn adr0003_a2_a3_register_rescan_and_remove_use_the_same_state_as_the_library() {
    let temp = tempfile::tempdir().unwrap();
    let sources = temp.path().join("sources");
    let folder = sources.join("folder");
    let state = temp.path().join("state");
    fs::create_dir_all(&folder).unwrap();
    let standalone = write_font(&sources, "single.ttf", "Single Face");
    let standalone_path = standalone.to_str().unwrap();
    let first = json(&state, &["local", "register", standalone_path]);
    let first_id = first["id"].as_str().unwrap();
    let second = json(&state, &["local", "register", folder.to_str().unwrap()]);
    let second_id = second["id"].as_str().unwrap();
    let listed = json(&state, &["local", "list"]);
    assert_eq!(listed.as_array().unwrap().len(), 2);

    let library = Library::open(&state).unwrap();
    assert_eq!(library.local().registrations().unwrap().len(), 2);
    let font = library
        .search(Some("single"), Some(Origin::Local))
        .unwrap()
        .remove(0);
    let license = sources.join("legal.txt");
    fs::write(&license, b"Private fixture text").unwrap();
    json(
        &state,
        &["local", "set-license", &font.id, license.to_str().unwrap()],
    );
    let attached = json(&state, &["show", &font.id]);
    assert_eq!(attached["licenses"].as_array().unwrap().len(), 1);

    write_font(&folder, "nested.ttf", "Nested Face");
    json(&state, &["local", "rescan", first_id]);
    assert_eq!(json(&state, &["search", "nested"]), serde_json::json!([]));
    json(&state, &["local", "rescan"]);
    assert_eq!(
        json(&state, &["search", "nested"])[0]["family"],
        "Nested Face"
    );

    json(&state, &["local", "unregister", second_id]);
    assert_eq!(json(&state, &["search", "nested"]), serde_json::json!([]));
    assert_eq!(json(&state, &["search", "single"])[0]["id"], font.id);
    assert!(folder.join("nested.ttf").is_file());
}

fn install_fixture(state: &Path, font: &[u8], license: &[u8]) {
    install_edition(state, font, license, LicenseKind::Mit);
}

fn install_edition(state: &Path, font: &[u8], license: &[u8], license_kind: LicenseKind) {
    install_editions(state, &[("Sample.ttf", font, license_kind)], license);
}

fn install_editions(state: &Path, fonts: &[(&str, &[u8], LicenseKind)], license: &[u8]) {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in fonts
        .iter()
        .map(|&(path, bytes, _)| (path, bytes))
        .chain([("LICENSE.txt", license)])
    {
        zip.start_file(path, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let input_file = |path: &str| InputFile {
        archive: "example".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: "1".into(),
        archives: BTreeMap::from([(
            "example".into(),
            InputArchive {
                source: "Fixture Press".into(),
                release: "v1".into(),
                url: "https://example.invalid/source.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: fonts
            .iter()
            .map(|&(path, _, license_kind)| InputFont {
                file: input_file(path),
                license_kind,
                documents: vec![InputDocument {
                    file: input_file("LICENSE.txt"),
                    role: DocumentRole::License,
                }],
            })
            .collect(),
    };
    let snapshot_path = state.join("snapshot.zip");
    let snapshot = build_with(&inputs, &snapshot_path, |_| Ok(archive.clone())).unwrap();
    install(state, "1", &snapshot.path, &snapshot.sha256).unwrap();
}

fn composition_recipe(font: &str) -> String {
    format!(
        "family = \"Fixture Composite\"\n\
        kanji = {{ font = \"{font}\" }}\n\
        kana = {{ font = \"{font}\" }}\n\
        fullwidth-punctuation = {{ font = \"{font}\" }}\n\
        fullwidth-symbols = {{ font = \"{font}\" }}\n\
        halfwidth-latin = {{ font = \"{font}\" }}\n\
        halfwidth-digits = {{ font = \"{font}\" }}\n"
    )
}

fn composition_fixture(directory: &Path) -> Vec<u8> {
    composition_face(directory, "Compositable", b'A', 400)
}

fn composition_face(
    _directory: &Path,
    family: &str,
    character: impl Into<u32>,
    advance: u16,
) -> Vec<u8> {
    composition_face_with_terms(family, character, advance, None)
}

fn composition_face_with_terms(
    family: &str,
    character: impl Into<u32>,
    advance: u16,
    embedded_terms: Option<&str>,
) -> Vec<u8> {
    fn words(values: &[u16]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }
    let mut names = vec![(1, family), (2, "Regular")];
    if let Some(license) = embedded_terms {
        names.extend([
            (0, "Copyright Fixture Author. All rights reserved."),
            (5, "Version 1.0"),
            (13, license),
        ]);
        names.sort_by_key(|(id, _)| *id);
    }
    let scalar: u32 = character.into();
    let codepoint = scalar.min(0xFFFF) as u16;
    let mut os2 = vec![0; 78];
    os2[4..8].copy_from_slice(&words(&[400, 5]));
    os2[62..78].copy_from_slice(&words(&[
        0x40, codepoint, codepoint, 800, 0xFF38, 0, 800, 200,
    ]));
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 28, 0, 0, 0, 1]);
    cmap.extend(scalar.to_be_bytes());
    cmap.extend(scalar.to_be_bytes());
    cmap.extend(1u32.to_be_bytes());
    let mut glyf = words(&[1, 0, 0, 120, 200, 2, 0]);
    glyf.extend([0x31, 0x21, 1]);
    glyf.extend(words(&[120, -120i16 as u16, 200]));
    let tables = [
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyf.clone()),
        (
            *b"head",
            words(&[
                1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 1, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 120, 200,
                0, 8, 2, 1, 0,
            ]),
        ),
        (
            *b"hhea",
            words(&[
                1,
                0,
                800,
                0xFF38,
                0,
                advance,
                0,
                advance - 120,
                120,
                1,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                2,
            ]),
        ),
        (*b"hmtx", words(&[400, 0, advance, 0])),
        (*b"loca", words(&[0, 0, 0, 0, 0, glyf.len() as u16])),
        (
            *b"maxp",
            words(&[1, 0, 2, 3, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
        (*b"name", test_name_table(&names)),
        (
            *b"post",
            words(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ];
    let mut result = words(&[1, 0, 10, 128, 3, 32]);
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

#[test]
fn adr0011_i1_a1_compose_cli_selects_distinct_faces_by_character_class() {
    use sofel_reader::FontRef;

    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let latin = composition_face(temp.path(), "Fixture Letters", b'A', 400);
    let digits = composition_face(temp.path(), "Fixture Digits", b'0', 700);
    install_editions(
        &state,
        &[
            ("Letters.ttf", &latin, LicenseKind::Mit),
            ("Digits.ttf", &digits, LicenseKind::Mit),
        ],
        b"Copyright Fixture Press. MIT permission notice.",
    );
    let library = Library::open(&state).unwrap();
    let letters = library
        .search(Some("Fixture Letters"), Some(Origin::Catalog))
        .unwrap()
        .remove(0);
    let digits = library
        .search(Some("Fixture Digits"), Some(Origin::Catalog))
        .unwrap()
        .remove(0);
    let recipe = composition_recipe(&letters.id).replace(
        &format!("halfwidth-digits = {{ font = \"{}\" }}", letters.id),
        &format!("halfwidth-digits = {{ font = \"{}\" }}", digits.id),
    );
    let settings = temp.path().join("recipe.toml");
    fs::write(&settings, recipe).unwrap();
    let to = temp.path().join("composite");
    json(
        &state,
        &[
            "compose",
            settings.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
        ],
    );
    let bytes = fs::read(to.join("font.ttf")).unwrap();
    let font = FontRef::new(&bytes).unwrap();
    let cmap = font.cmap().unwrap();
    let metrics = font.hmtx().unwrap();
    assert_eq!(
        metrics.advance(cmap.map_codepoint(u32::from('A')).unwrap()),
        Some(400)
    );
    assert_eq!(
        metrics.advance(cmap.map_codepoint(u32::from('0')).unwrap()),
        Some(700)
    );
}

#[test]
fn adr0031_a1_compose_cli_assigns_emoji_to_the_emoji_face() {
    use sofel_reader::FontRef;

    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let latin = composition_face(temp.path(), "Fixture Letters", b'A', 400);
    let emoji = composition_face(temp.path(), "Fixture Emoji", 0x1F600u32, 900);
    install_editions(
        &state,
        &[
            ("Letters.ttf", &latin, LicenseKind::Mit),
            ("Emoji.ttf", &emoji, LicenseKind::Mit),
        ],
        b"Copyright Fixture Press. MIT permission notice.",
    );
    let library = Library::open(&state).unwrap();
    let find = |family| {
        library
            .search(Some(family), Some(Origin::Catalog))
            .unwrap()
            .remove(0)
            .id
    };
    let (letters, emoji) = (find("Fixture Letters"), find("Fixture Emoji"));
    let recipe = format!(
        "{}emoji = {{ font = \"{emoji}\" }}\n",
        composition_recipe(&letters)
    );
    let settings = temp.path().join("recipe.toml");
    fs::write(&settings, recipe).unwrap();
    let to = temp.path().join("composite");
    json(
        &state,
        &[
            "compose",
            settings.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
        ],
    );
    let bytes = fs::read(to.join("font.ttf")).unwrap();
    let font = FontRef::new(&bytes).unwrap();
    let cmap = font.cmap().unwrap();
    let metrics = font.hmtx().unwrap();
    assert_eq!(
        metrics.advance(cmap.map_codepoint(u32::from('A')).unwrap()),
        Some(400)
    );
    assert_eq!(
        metrics.advance(cmap.map_codepoint(0x1F600u32).unwrap()),
        Some(900)
    );
    let composition: Value =
        serde_json::from_slice(&fs::read(to.join("composition.json")).unwrap()).unwrap();
    assert_eq!(composition["recipe"]["emoji"]["font"], emoji.as_str());
    assert_eq!(composition["emoji_unicode_version"], "18.0.0");
}

#[test]
fn adr0032_a1_compose_cli_writes_each_color_format() {
    use sofel_reader::FontRef;

    for (format, face, expected) in color_faces::each_format() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().join("state");
        let latin = composition_face(temp.path(), "Fixture Letters", b'A', 400);
        install_editions(
            &state,
            &[
                ("Letters.ttf", &latin, LicenseKind::Mit),
                ("Color.ttf", &face, LicenseKind::Mit),
            ],
            b"Copyright Fixture Press. MIT permission notice.",
        );
        let library = Library::open(&state).unwrap();
        let find = |family| {
            library
                .search(Some(family), Some(Origin::Catalog))
                .unwrap()
                .remove(0)
                .id
        };
        let letters = find("Fixture Letters");
        let color = library
            .search(None, Some(Origin::Catalog))
            .unwrap()
            .into_iter()
            .find(|font| font.id != letters)
            .unwrap()
            .id;
        let recipe = format!(
            "{}emoji = {{ font = \"{color}\" }}\n",
            composition_recipe(&letters)
        );
        let settings = temp.path().join("recipe.toml");
        fs::write(&settings, recipe).unwrap();
        let to = temp.path().join("composite");
        json(
            &state,
            &[
                "compose",
                settings.to_str().unwrap(),
                "--to",
                to.to_str().unwrap(),
            ],
        );
        let bytes = fs::read(to.join("font.ttf")).unwrap();
        let font = FontRef::new(&bytes).unwrap();
        for tag in expected {
            assert!(
                font.table_data(tag.as_bytes().try_into().unwrap())
                    .is_some(),
                "{format}: {tag}"
            );
        }
        assert!(font.cmap().unwrap().map_codepoint(0x1F600u32).is_some());
        let composition: Value =
            serde_json::from_slice(&fs::read(to.join("composition.json")).unwrap()).unwrap();
        assert_eq!(composition["color"]["font"], color.as_str(), "{format}");
    }
}

#[test]
fn adr0034_a1_compose_cli_writes_base_gdef_and_gpos() {
    use sofel_reader::FontRef;

    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let latin = layout_faces::latin_face().bytes();
    let japanese = layout_faces::japanese_face().bytes();
    install_editions(
        &state,
        &[
            ("Latin.ttf", &latin, LicenseKind::Mit),
            ("Japanese.ttf", &japanese, LicenseKind::Mit),
        ],
        b"Copyright Fixture Press. MIT permission notice.",
    );
    let library = Library::open(&state).unwrap();
    let find = |family| {
        library
            .search(Some(family), Some(Origin::Catalog))
            .unwrap()
            .remove(0)
            .id
    };
    let (latin, japanese) = (find("Fixture Latin"), find("Fixture Japanese"));
    let recipe = composition_recipe(&japanese)
        .replace(
            &format!("halfwidth-latin = {{ font = \"{japanese}\" }}"),
            &format!("halfwidth-latin = {{ font = \"{latin}\" }}"),
        )
        .replace(
            &format!("halfwidth-digits = {{ font = \"{japanese}\" }}"),
            &format!("halfwidth-digits = {{ font = \"{latin}\" }}"),
        )
        + &format!("[[special]]\ncharacters = \"\u{301}\u{308}\"\nfont = \"{latin}\"\n");
    let settings = temp.path().join("recipe.toml");
    fs::write(&settings, recipe).unwrap();
    let to = temp.path().join("composite");
    json(
        &state,
        &[
            "compose",
            settings.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
        ],
    );
    let bytes = fs::read(to.join("font.ttf")).unwrap();
    let font = FontRef::new(&bytes).unwrap();
    for tag in [b"BASE", b"GDEF", b"GPOS"] {
        assert!(font.table_data(tag).is_some(), "{tag:?}");
    }
}

#[test]
fn adr0018_i2_i3_compose_uses_catalog_and_requires_imported_embedded_terms() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let bytes = composition_fixture(temp.path());
    let license = b"Copyright Fixture Press. MIT permission notice.";
    install_fixture(&state, &bytes, license);
    let font_path = temp.path().join("copied.ttf");
    let public_license = temp.path().join("MIT.txt");
    fs::write(&font_path, &bytes).unwrap();
    fs::write(&public_license, license).unwrap();
    let library = Library::open(&state).unwrap();
    let imported = library
        .imports()
        .import(&font_path, &[], &[public_license])
        .unwrap();
    fs::remove_file(font_path).unwrap();
    let catalog = library.search(None, Some(Origin::Catalog)).unwrap();

    let id = &catalog[0].id;
    let settings = composition_recipe(id);
    let report = library
        .compose_preflight(&Recipe::parse(&settings).unwrap())
        .unwrap();
    assert!(report.allowed);
    assert_eq!(report.fonts[0].sha256, sha256(&bytes));
    let recipe = temp.path().join("composition.toml");
    fs::write(&recipe, settings).unwrap();
    let destination = temp.path().join("output");
    let output = json(
        &state,
        &[
            "compose",
            recipe.to_str().unwrap(),
            "--to",
            destination.to_str().unwrap(),
        ],
    );
    assert_eq!(output["license"], "MIT");
    assert!(destination.join("font.ttf").is_file());
    assert_eq!(
        fs::read(
            destination
                .join("notices")
                .join(format!("{}.txt", sha256(license)))
        )
        .unwrap(),
        license
    );

    let settings = composition_recipe(&imported[0].id);
    let report = library
        .compose_preflight(&Recipe::parse(&settings).unwrap())
        .unwrap();
    assert!(!report.allowed);
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == "font_license_unverified")
    );
    fs::write(&recipe, settings).unwrap();
    let refused = temp.path().join("refused");
    let result = run(
        &state,
        &[
            "--json",
            "compose",
            recipe.to_str().unwrap(),
            "--to",
            refused.to_str().unwrap(),
        ],
    );
    assert_eq!(result.status.code(), Some(1));
    assert!(!refused.exists());
}

#[test]
fn adr0018_i3_a3_compose_with_verified_embedded_terms_checks_for_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let input = temp.path().join("embedded.ttf");
    let bytes = composition_face_with_terms(
        "Original Embedded Font",
        b'A',
        400,
        Some(include_str!("../src/catalog/ofl-1.1.txt")),
    );
    fs::write(&input, &bytes).unwrap();
    let library = Library::open(&state).unwrap();
    let imported = library
        .imports()
        .import(&input, &[], &[])
        .unwrap()
        .remove(0);
    let recipe = temp.path().join("recipe.toml");
    fs::write(&recipe, composition_recipe(&imported.id)).unwrap();

    let destination = temp.path().join("valid-output");
    let output = json(
        &state,
        &[
            "compose",
            recipe.to_str().unwrap(),
            "--to",
            destination.to_str().unwrap(),
        ],
    );
    assert_eq!(output["license"], "OFL-1.1");
    assert!(destination.join("font.ttf").is_file());

    let replacement = imported.path.with_extension("replacement");
    fs::write(&replacement, [&bytes[..], &[0]].concat()).unwrap();
    fs::rename(replacement, &imported.path).unwrap();
    let destination = temp.path().join("refused");
    let output = run(
        &state,
        &[
            "--json",
            "compose",
            recipe.to_str().unwrap(),
            "--to",
            destination.to_str().unwrap(),
        ],
    );
    let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error.code, "font_changed");
    assert!(!output.status.success());
    assert!(!destination.exists());
}

#[test]
fn adr0011_i1_compose_cli_reports_a_missing_special_glyph_without_publishing() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let bytes = composition_fixture(temp.path());
    install_fixture(
        &state,
        &bytes,
        b"Copyright Fixture Press. MIT permission notice.",
    );
    let library = Library::open(&state).unwrap();
    let font = library
        .search(None, Some(Origin::Catalog))
        .unwrap()
        .remove(0);
    let settings = format!(
        "{}\n[[special]]\ncharacters = \"あ\"\nfont = \"{}\"\n",
        composition_recipe(&font.id),
        font.id
    );
    let recipe = temp.path().join("composition.toml");
    fs::write(&recipe, settings).unwrap();
    let to = temp.path().join("composite");
    let output = run(
        &state,
        &[
            "--json",
            "compose",
            recipe.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error.code, "composite_glyph_missing");
    assert_eq!(error.font_id.as_deref(), Some(font.id.as_str()));
    assert!(error.message.contains("U+3042"));
    assert!(!to.exists());
}

#[test]
fn adr0011_i3_a2_compose_reports_the_edition_and_refuses_unverified_rfn_or_private_documents() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let bytes = composition_fixture(temp.path());
    let license = b"Copyright Fixture Press. With Reserved Font Name Fixture.";
    install_edition(&state, &bytes, license, LicenseKind::Ofl11);
    let library = Library::open(&state).unwrap();
    let catalog = library.search(None, Some(Origin::Catalog)).unwrap();
    let saved = temp.path().join("import.ttf");
    let private = temp.path().join("private-agreement.txt");
    fs::write(&saved, &bytes).unwrap();
    fs::write(&private, license).unwrap();
    let imported = library.imports().import(&saved, &[private], &[]).unwrap();
    let recipe_path = temp.path().join("recipe.toml");
    let destination = temp.path().join("output");

    for (font, code, edition) in [
        (&catalog[0], "rfn_unverified", "v1"),
        (
            &imported[0],
            "font_license_unverified",
            "private license terms",
        ),
    ] {
        let recipe = composition_recipe(&font.id);
        let report = library
            .compose_preflight(&Recipe::parse(&recipe).unwrap())
            .unwrap();
        assert!(!report.allowed);
        assert!(report.issues.iter().any(|issue| issue.code == code));
        assert!(
            !serde_json::to_string(&report)
                .unwrap()
                .contains("private-agreement")
        );
        fs::write(&recipe_path, &recipe).unwrap();
        let output = run(
            &state,
            &[
                "--json",
                "compose",
                recipe_path.to_str().unwrap(),
                "--to",
                destination.to_str().unwrap(),
            ],
        );
        assert_eq!(
            output.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error.font_id.as_deref(), Some(font.id.as_str()));
        assert_eq!(error.code, code);
        assert!(error.message.contains(edition), "{}", error.message);
        assert!(!destination.exists());
    }
}

#[test]
fn adr0004_a1_a3_catalog_cli_reuses_and_clears_a_verified_bundle() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let source = write_font(temp.path(), "Sample.ttf", "Cached Font");
    let font_bytes = fs::read(source).unwrap();
    let license = b"Copyright Example Authors.\nMIT fixture.\n";
    install_fixture(&state, &font_bytes, license);

    let matches = json(&state, &["search", "cached"]);
    let id = matches[0]["id"].as_str().unwrap();
    assert_eq!(json(&state, &["fetch", id])["reused"], false);
    assert_eq!(json(&state, &["fetch", id])["reused"], true);
    let project = temp.path().join("fonts");
    let library = Library::open(&state).unwrap();
    let installed = library.copy_to(id, &project, false).unwrap();
    assert_eq!(fs::read(&installed.font).unwrap(), font_bytes);
    assert_eq!(fs::read(&installed.documents[0]).unwrap(), license);
    assert_eq!(json(&state, &["cache", "clear"]), 1);
    assert_eq!(fs::read(&installed.font).unwrap(), font_bytes);
    assert_eq!(json(&state, &["fetch", id])["reused"], false);
}

#[test]
fn adr0007_a1_adr0008_a1_a2_imports_remain_private_and_resolve_after_copy() {
    use ktav_fonts::matching::Match;

    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write_font(temp.path(), "Personal.ttf", "Personal Font");
    let contract = temp.path().join("purchase.pdf");
    let notice = temp.path().join("NOTICE.txt");
    fs::write(&contract, b"private contract").unwrap();
    fs::write(&notice, b"public copyright notice").unwrap();
    let imported = json(
        &state,
        &[
            "import",
            font.to_str().unwrap(),
            "--license",
            contract.to_str().unwrap(),
            "--notice",
            notice.to_str().unwrap(),
        ],
    );
    let id = imported[0]["id"].as_str().unwrap();
    fs::remove_file(&font).unwrap();
    fs::remove_file(&contract).unwrap();
    fs::remove_file(&notice).unwrap();

    let library = Library::open(&state).unwrap();
    assert_eq!(library.search(Some("personal"), None).unwrap()[0].id, id);
    let local = temp.path().join("local");
    let result = json(
        &state,
        &["copy", id, "--local-use", "--to", local.to_str().unwrap()],
    );
    assert!(result["documents"].as_array().unwrap().is_empty());
    let shared = library
        .copy_to(id, &temp.path().join("shared"), false)
        .unwrap();
    assert_eq!(shared.documents.len(), 1);
    assert_eq!(
        fs::read(&shared.documents[0]).unwrap(),
        b"public copyright notice"
    );
    let found = library
        .resolve(&shared.font, Some(0), &shared.documents)
        .unwrap();
    assert!(matches!(found, Match::Matched(font) if font.id == id));
    let conflict_path = shared.font;
    fs::write(&conflict_path, b"different").unwrap();
    let error = library
        .copy_to(id, conflict_path.parent().unwrap(), false)
        .unwrap_err();
    assert_eq!(error.path.as_deref(), Some(conflict_path.as_path()));
    assert_eq!(error.font_id.as_deref(), Some(id));
}

#[test]
fn adr0006_a1_a3_adr0010_a1_license_cli_reports_documents_and_checks() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let licensed = composition_face(temp.path(), "Licensed Font", b'A', 400);
    install_fixture(&state, &licensed, b"MIT fixture terms");
    let fonts = json(&state, &["search", "--source", "catalog"]);
    let id = fonts[0]["id"].as_str().unwrap();
    for format in ["html", "epub"] {
        let report = json(
            &state,
            &[
                "license",
                "check",
                "--format",
                format,
                "--font-use",
                "bundled",
                id,
            ],
        );
        assert_eq!(report["status"], "required");
        assert_eq!(report["documents"][0]["font_ids"][0], id);
    }
    let pdf = json(
        &state,
        &[
            "license",
            "check",
            "--format",
            "pdf",
            "--font-use",
            "embedded",
            id,
        ],
    );
    assert_eq!(pdf["status"], "review");
    let generic = json(
        &state,
        &[
            "license",
            "check",
            "--format",
            "html",
            "--font-use",
            "generic",
        ],
    );
    assert_eq!(generic["status"], "none");
    let missing = run(
        &state,
        &[
            "license",
            "check",
            "--format",
            "pdf",
            "--font-use",
            "embedded",
        ],
    );
    assert_eq!(missing.status.code(), Some(2));
}

#[test]
fn adr0003_i1_i2_i4_a1_copy_uses_the_selected_version_and_destination() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let state = root.join("state");
    fs::create_dir(&state).unwrap();

    let source = write_font(root, "Sample.ttf", "Ktav Fixture Same Family");
    let catalog_font = fs::read(&source).unwrap();
    let license = b"Copyright Example Authors.\nMIT fixture.\n";
    install_fixture(&state, &catalog_font, license);
    let mut local_font = catalog_font.clone();
    local_font.push(0);
    fs::write(&source, local_font).unwrap();
    json(&state, &["local", "register", source.to_str().unwrap()]);

    let matching = json(&state, &["search", "Ktav Fixture Same Family"]);
    let library = Library::open(&state).unwrap();
    assert_eq!(
        matching,
        serde_json::to_value(
            library
                .search_details(Some("Ktav Fixture Same Family"), None, false)
                .unwrap()
                .fonts
        )
        .unwrap()
    );
    assert_eq!(matching.as_array().unwrap().len(), 2);
    let catalog = json(&state, &["search", "--source", "catalog"]);
    let local = json(&state, &["search", "--source", "local"]);
    let catalog_id = catalog[0]["id"].as_str().unwrap();
    let local_id = local[0]["id"].as_str().unwrap();
    assert_ne!(catalog_id, local_id);
    assert_eq!(json(&state, &["show", catalog_id])["version"], "v1");
    assert_eq!(json(&state, &["show", local_id])["origin"], "local");

    let project = root.join("project/fonts");
    let shared = root.join("shared/fonts");
    for destination in [&project, &shared] {
        let result = json(
            &state,
            &["copy", catalog_id, "--to", destination.to_str().unwrap()],
        );
        assert_eq!(result["saved"].as_array().unwrap().len(), 2);
        assert_eq!(
            fs::read(destination.join("Sample.ttf")).unwrap(),
            catalog_font
        );
        let document = fs::read_dir(destination)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("LICENSE")
            })
            .unwrap();
        assert_eq!(fs::read(document).unwrap(), license);
    }

    let copied = project.join("Sample.ttf");
    fs::write(&copied, b"conflicting local file").unwrap();
    let output = run(
        &state,
        &[
            "--json",
            "copy",
            catalog_id,
            "--to",
            project.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error.code, "conflict");
    assert_eq!(fs::read(copied).unwrap(), b"conflicting local file");
}

#[cfg(target_os = "macos")]
#[test]
fn adr0018_a1_system_search_includes_platform_fonts_by_default() {
    let directory = tempfile::tempdir().unwrap();
    let system = json(
        directory.path(),
        &["search", "--source", "system", "Helvetica"],
    );
    let items = system.as_array().unwrap();
    assert!(!items.is_empty());
    assert!(items.iter().all(|item| item["origin"] == "system"));
    assert!(
        items
            .iter()
            .all(|item| item["embedded_license"]["status"].is_string())
    );
    let combined = json(directory.path(), &["search", "Helvetica"]);
    assert_eq!(combined, system);
}

#[test]
fn adr0018_a1_a2_import_filter_retains_existing_local_search_and_embedded_status() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_font(directory.path(), "fixture.ttf", "Ktav Imported Fixture");
    let state = directory.path().join("state");
    let imported = json(&state, &["import", path.to_str().unwrap()]);
    let id = &imported[0]["id"];
    let imports = json(&state, &["search", "--source", "import", "--license-text"]);
    let local = json(&state, &["search", "--source", "local"]);
    assert_eq!(imports, local);
    assert_eq!(imports.as_array().unwrap().len(), 1);
    assert_eq!(&imports[0]["id"], id);
    assert_eq!(imports[0]["embedded_license"]["status"], "missing");
    assert_eq!(imports[0]["selection"]["status"], "disabled");
    assert_eq!(
        imports[0]["selection"]["reason"],
        "embedded_license_missing"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn adr0019_a1_macos_bundled_helvetica_selection_varies_by_purpose() {
    let directory = tempfile::tempdir().unwrap();
    let print = json(
        directory.path(),
        &[
            "search",
            "--source",
            "system",
            "--for",
            "print",
            "Helvetica",
        ],
    );
    let library = Library::open(directory.path()).unwrap();
    let api = library
        .search_details_for(
            Some("Helvetica"),
            Some(Origin::System),
            false,
            ktav_fonts::FontPurpose::Print,
        )
        .unwrap();
    assert_eq!(print, serde_json::to_value(api.fonts).unwrap());
    let item = print
        .as_array()
        .unwrap()
        .iter()
        .find(|font| font["path"] == "/System/Library/Fonts/Helvetica.ttc")
        .unwrap();
    assert_eq!(item["purpose"], "print");
    assert_eq!(item["selection"]["status"], "enabled");
    assert_eq!(item["selection_basis"], "macos_sla");
    assert_eq!(item["embedded_license"]["status"], "missing");
    for (purpose, extra, reason) in [
        ("pdf-embed", None, None),
        (
            "pdf-embed",
            Some("--whole-font"),
            Some("macos_pdf_subset_required"),
        ),
        ("html-bundle", None, Some("macos_font_bundling_restricted")),
        ("epub-bundle", None, Some("macos_font_bundling_restricted")),
    ] {
        let mut args = vec!["search", "--source", "system", "--for", purpose];
        args.extend(extra);
        args.push("Helvetica");
        let rows = json(directory.path(), &args);
        let row = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|font| font["id"] == item["id"])
            .unwrap();
        assert_eq!(row["purpose"], purpose);
        assert_eq!(row["selection_basis"], "macos_sla");
        assert_eq!(row["embedded_license"]["status"], "missing");
        if let Some(reason) = reason {
            assert_eq!(row["selection"]["status"], "disabled");
            assert_eq!(row["selection"]["reason"], reason);
        } else {
            assert_eq!(row["selection"]["status"], "enabled");
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn adr0019_i2_register_and_import_do_not_inherit_the_macos_basis() {
    let directory = tempfile::tempdir().unwrap();
    let state = directory.path();
    let font_path = "/System/Library/Fonts/Helvetica.ttc";
    json(state, &["local", "register", font_path]);
    json(state, &["import", font_path]);
    let local = json(
        state,
        &["search", "--source", "local", "--for", "print", "Helvetica"],
    );
    let local = local.as_array().unwrap();
    for origin in ["local", "import"] {
        let font = local.iter().find(|row| row["origin"] == origin).unwrap();
        assert!(font.get("selection_basis").is_none());
        assert_eq!(font["selection"]["status"], "disabled");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn adr0020_i1_i2_i3_a1_pdf_license_check_uses_macos_system_evidence() {
    use ktav_fonts::license::{Format, Use};

    let directory = tempfile::tempdir().unwrap();
    let state = directory.path();
    let fonts = json(state, &["search", "--source", "system", "Helvetica"]);
    let font = fonts
        .as_array()
        .unwrap()
        .iter()
        .find(|font| font["path"] == "/System/Library/Fonts/Helvetica.ttc")
        .unwrap();
    let id = font["id"].as_str().unwrap();
    let args = [
        "license",
        "check",
        "--format",
        "pdf",
        "--font-use",
        "embedded",
    ];
    let report = json(state, &[args.as_slice(), &[id]].concat());
    assert_eq!(report["status"], "none");
    assert_eq!(report["documents"], serde_json::json!([]));
    assert_eq!(report["fonts"][0]["status"], "none");
    assert_eq!(report["fonts"][0]["selection"]["status"], "enabled");
    assert_eq!(report["fonts"][0]["selection_basis"], "macos_sla");
    assert!(
        report["fonts"][0]["references"][0]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://www.apple.com/legal/sla/")
    );

    let library = Library::open(state).unwrap();
    let whole = library
        .check_licenses_for(Format::Pdf, Use::Embedded, &[id.to_owned()], true)
        .unwrap();
    let whole_json = json(state, &[args.as_slice(), &["--whole-font", id]].concat());
    assert_eq!(whole_json, serde_json::to_value(whole).unwrap());
    assert_eq!(whole_json["status"], "review");
    assert_eq!(
        whole_json["fonts"][0]["selection"]["reason"],
        "macos_pdf_subset_required"
    );

    let imported = json(state, &["import", "/System/Library/Fonts/Helvetica.ttc"]);
    let import_id = imported[0]["id"].as_str().unwrap();
    let mixed = library
        .check_licenses(
            Format::Pdf,
            Use::Embedded,
            &[id.to_owned(), import_id.to_owned()],
        )
        .unwrap();
    let mixed = serde_json::to_value(mixed).unwrap();
    assert_eq!(mixed["status"], "review");
    assert_eq!(mixed["documents"], serde_json::json!([]));
    assert_eq!(mixed["fonts"][0], report["fonts"][0]);
    assert_eq!(
        mixed["fonts"][1]["selection"]["reason"],
        "embedded_license_missing"
    );
    assert!(mixed["fonts"][1].get("selection_basis").is_none());

    let output = run(state, &[args.as_slice(), &[id]].concat());
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Selection basis: macos_sla"));
    assert!(stdout.contains("Section 2E"));
}

#[test]
fn adr0027_i1_i2_search_pages_jsonl_and_human_rows_match() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let first = write_font(temp.path(), "one.ttf", "Page Alpha");
    let second = write_font(temp.path(), "two.ttf", "Page Beta");
    let third = write_font(temp.path(), "three.ttf", "Page Gamma");
    let first = fs::read(first).unwrap();
    let second = fs::read(second).unwrap();
    let third = fs::read(third).unwrap();
    install_editions(
        &state,
        &[
            ("one.ttf", &first, LicenseKind::Mit),
            ("two.ttf", &second, LicenseKind::Mit),
            ("three.ttf", &third, LicenseKind::Mit),
        ],
        b"First line\r\nSecond\tline\\plain\n",
    );
    let search = ["search", "Page", "--source", "catalog", "--license-text"];
    let full = json(&state, &search);
    let full = full.as_array().unwrap();
    assert_eq!(full.len(), 3);
    let mut pages = Vec::new();
    for range in ["0..2", "2..8"] {
        let args = [&search[..], &["--range", range]].concat();
        let output = json(&state, &args);
        pages.extend_from_slice(output.as_array().unwrap());
    }
    assert_eq!(&pages, full);

    let output = run(
        &state,
        &[&search[..], &["--range", "1..3", "--jsonl"]].concat(),
    );
    assert!(output.status.success(), "{output:?}");
    let output = String::from_utf8(output.stdout).unwrap();
    let jsonl: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(jsonl, full[1..3]);

    let output = run(&state, &search);
    assert!(output.status.success(), "{output:?}");
    let output = String::from_utf8(output.stdout).unwrap();
    let rows: Vec<_> = output.lines().collect();
    assert_eq!(rows.len(), full.len());
    for (row, entry) in rows.iter().zip(full) {
        assert_eq!(
            row.split('\t').next().unwrap(),
            entry["id"].as_str().unwrap()
        );
        assert!(row.contains("\tLicense: MIT\t"));
        assert!(row.contains(r"License text: First line\r\nSecond\tline\\plain\n"));
    }

    for range in ["2..2", "7..9"] {
        let args = [&search[..], &["--range", range]].concat();
        assert_eq!(json(&state, &args), serde_json::json!([]));
        assert!(run(&state, &args).stdout.is_empty());
        assert!(
            run(&state, &[&args[..], &["--jsonl"]].concat())
                .stdout
                .is_empty()
        );
    }
}

#[test]
fn adr0027_i1_search_rejects_invalid_ranges_and_conflicting_output_formats() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");
    for range in ["3..1", "1", "..1", "1..", "1..-2", "1..2..3"] {
        let output = run(&state, &["search", "--range", range]);
        assert_eq!(output.status.code(), Some(2), "{range}: {output:?}");
        assert!(output.stdout.is_empty());
        let diagnostic = String::from_utf8(output.stderr).unwrap();
        assert!(diagnostic.contains("START..END"), "{diagnostic}");
    }
    for args in [
        ["--json", "search", "--jsonl"],
        ["search", "--jsonl", "--json"],
    ] {
        let output = run(&state, &args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let diagnostic = String::from_utf8(output.stderr).unwrap();
        assert!(diagnostic.contains("--jsonl") && diagnostic.contains("--json"));
    }
    assert!(!state.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn adr0023_i1_i2_i3_prepare_macos_pdf_uses_the_checked_edition() {
    use ktav_fonts::{
        FontPurpose, FontSelection, FontSelectionBasis,
        license::{Format, Use},
    };

    let directory = tempfile::tempdir().unwrap();
    let library = Library::open(directory.path()).unwrap();
    let subset = FontPurpose::PdfEmbed { whole_font: false };
    let candidates = library
        .search_details_for(Some("Helvetica"), Some(Origin::System), false, subset)
        .unwrap();
    let font = &candidates
        .fonts
        .iter()
        .find(|entry| entry.font.path == Path::new("/System/Library/Fonts/Helvetica.ttc"))
        .unwrap()
        .font;
    let ids = std::slice::from_ref(&font.id);
    let report = library
        .check_licenses(Format::Pdf, Use::Embedded, ids)
        .unwrap();
    assert_eq!(report.fonts[0].selection, Some(FontSelection::Enabled));
    assert_eq!(
        report.fonts[0].selection_basis,
        Some(FontSelectionBasis::MacosSla)
    );
    let prepare = |purpose| library.prepare_output_font(&font.id, &font.sha256, font.face, purpose);
    let prepared = prepare(subset).unwrap();
    assert_eq!(prepared.selection_basis(), report.fonts[0].selection_basis);
    assert_eq!(sha256(prepared.bytes()), font.sha256);
    assert_eq!(prepared.font().face, font.face);
    assert_eq!(prepared.font().id, font.id);
    assert_eq!(prepared.documents().count(), 0);

    let whole = library
        .check_licenses_for(Format::Pdf, Use::Embedded, ids, true)
        .unwrap();
    let whole_error = prepare(FontPurpose::PdfEmbed { whole_font: true }).unwrap_err();
    assert_eq!(whole_error.code, "macos_pdf_subset_required");
    assert_eq!(
        whole.fonts[0].selection,
        Some(FontSelection::Disabled(whole_error.code))
    );

    let wrong_digest = sha256(b"different font edition");
    for (digest, face) in [
        (wrong_digest.as_str(), font.face),
        (font.sha256.as_str(), font.face + 1),
    ] {
        assert_eq!(
            library
                .prepare_output_font(&font.id, digest, face, subset)
                .unwrap_err()
                .code,
            "font_changed"
        );
    }
    for purpose in [
        FontPurpose::HtmlBundle,
        FontPurpose::EpubBundle,
        FontPurpose::Compose,
    ] {
        assert_eq!(
            prepare(purpose).unwrap_err().code,
            "embedded_license_missing"
        );
    }

    let imported = library.imports().import(&font.path, &[], &[]).unwrap();
    let imported = imported
        .iter()
        .find(|import| import.face == font.face)
        .unwrap();
    assert_eq!(imported.sha256, font.sha256);
    assert_eq!(
        library
            .prepare_output_font(&imported.id, &imported.sha256, imported.face, subset)
            .unwrap_err()
            .code,
        "embedded_license_missing"
    );
}

/// Builds a catalog snapshot without selecting it and returns its path and SHA-256.
fn build_snapshot(directory: &Path, version: &str, families: &[&str]) -> (PathBuf, String) {
    let license = b"MIT fixture license.\n";
    let fonts: Vec<(String, Vec<u8>)> = families
        .iter()
        .enumerate()
        .map(|(index, family)| {
            let name = format!("font-{version}-{index}.ttf");
            let bytes = fs::read(write_font(directory, &name, family)).unwrap();
            (name, bytes)
        })
        .collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in fonts
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .chain([("LICENSE.txt", license.as_slice())])
    {
        zip.start_file(path, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let input_file = |path: &str| InputFile {
        archive: "example".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: version.into(),
        archives: BTreeMap::from([(
            "example".into(),
            InputArchive {
                source: "Fixture Press".into(),
                release: "v1".into(),
                url: "https://example.invalid/source.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: fonts
            .iter()
            .map(|(path, _)| InputFont {
                file: input_file(path),
                license_kind: LicenseKind::Mit,
                documents: vec![InputDocument {
                    file: input_file("LICENSE.txt"),
                    role: DocumentRole::License,
                }],
            })
            .collect(),
    };
    let output = directory.join(format!("catalog-{version}.zip"));
    let snapshot = build_with(&inputs, &output, |_| Ok(archive.clone())).unwrap();
    (snapshot.path, snapshot.sha256)
}

fn selected_state(state: &Path) -> Vec<Option<Vec<u8>>> {
    ["catalog/current.zip", "catalog/search-index.v2"]
        .iter()
        .map(|path| fs::read(state.join(path)).ok())
        .collect()
}

fn stdout_of(state: &Path, arguments: &[&str]) -> String {
    let output = run(state, arguments);
    assert!(output.status.success(), "{arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn adr0014_i1_i2_a2_lists_and_selects_a_local_zip_like_search() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let (previous, previous_digest) = build_snapshot(temp.path(), "1", &["Kept Sans"]);
    let previous_path = previous.to_str().unwrap();
    stdout_of(
        &state,
        &[
            "catalog",
            "update",
            "1",
            "--from",
            previous_path,
            "--sha256",
            &previous_digest,
        ],
    );
    let (next, digest) = build_snapshot(temp.path(), "2", &["Local Alpha", "Local\tBeta"]);
    let next = next.to_str().unwrap();
    // A published index of the same version must not be used for a local ZIP.
    let cache = state.join("cache/catalog-index/2.json");
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"{\"published\": true}").unwrap();
    let before = selected_state(&state);
    let search_before = stdout_of(&state, &["search", "--source", "catalog"]);

    let list = ["catalog", "list", "2", "--from", next, "--sha256", &digest];
    let human = stdout_of(&state, &list);
    let jsonl = stdout_of(&state, &[&list[..], &["--jsonl"]].concat());
    let listed = json(&state, &list);
    assert_eq!(listed.as_array().unwrap().len(), 2);
    assert_eq!(selected_state(&state), before);
    assert_eq!(
        stdout_of(&state, &["search", "--source", "catalog"]),
        search_before
    );
    assert_eq!(fs::read(&cache).unwrap(), b"{\"published\": true}");

    let selected = stdout_of(
        &state,
        &[
            "catalog", "update", "2", "--from", next, "--sha256", &digest,
        ],
    );
    assert_eq!(selected, "Catalog 2 selected.\n");
    let search = ["search", "--source", "catalog", "--for", "project"];
    assert_eq!(stdout_of(&state, &search), human);
    assert_eq!(
        stdout_of(&state, &[&search[..], &["--jsonl"]].concat()),
        jsonl
    );
    assert_eq!(json(&state, &search), listed);
    assert!(human.contains("Local\\tBeta"));
}

#[test]
fn adr0014_i4_a2_local_selection_failures_keep_the_selected_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let (previous, previous_digest) = build_snapshot(temp.path(), "1", &["Kept Sans"]);
    stdout_of(
        &state,
        &[
            "catalog",
            "update",
            "1",
            "--from",
            previous.to_str().unwrap(),
            "--sha256",
            &previous_digest,
        ],
    );
    let (next, digest) = build_snapshot(temp.path(), "2", &["Rejected Serif"]);
    let next = next.to_str().unwrap();
    let before = selected_state(&state);
    let search_before = stdout_of(&state, &["search", "--source", "catalog"]);
    assert!(search_before.contains("Kept Sans"));
    for (version, sha) in [("2", previous_digest.as_str()), ("3", digest.as_str())] {
        for command in ["list", "update"] {
            let output = run(
                &state,
                &["catalog", command, version, "--from", next, "--sha256", sha],
            );
            assert_eq!(output.status.code(), Some(1), "{command} {version}");
            assert!(output.stdout.is_empty());
            assert!(!output.stderr.is_empty());
        }
        assert_eq!(selected_state(&state), before);
        assert_eq!(
            stdout_of(&state, &["search", "--source", "catalog"]),
            search_before
        );
    }
}

#[test]
fn adr0014_a2_rejects_incomplete_or_conflicting_local_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");
    let digest = sha256(b"unused");
    for args in [
        &["catalog", "list", "2", "--from", "catalog.zip"][..],
        &["catalog", "list", "2", "--sha256", &digest],
        &[
            "catalog",
            "list",
            "2",
            "--from",
            "catalog.zip",
            "--sha256",
            &digest,
            "--no-cache",
        ],
        &["catalog", "update", "2", "--from", "catalog.zip"],
        &["catalog", "update", "2", "--sha256", &digest],
        &["--json", "catalog", "list", "2", "--jsonl"],
    ] {
        let output = run(&state, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty());
    }
    assert!(!state.exists());
}

#[test]
fn adr0014_cache_clear_removes_cached_indexes_without_counting_them() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let cache = state.join("cache/catalog-index");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("2.json"), b"{}").unwrap();
    assert_eq!(
        stdout_of(&state, &["cache", "clear"]),
        "Removed 0 cached bundles.\n"
    );
    assert!(!cache.exists());
}

#[test]
fn adr0015_a3_sync_rejects_mixed_or_incomplete_publisher_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let to = temp.path().join("sync.zip");
    let to = to.to_str().unwrap();
    let revision = "5a8982dae37a300eef2670b0023e810b0810d317";
    for args in [
        &[
            "catalog",
            "sync",
            "--all",
            "--publisher",
            "sil",
            "--revision",
            revision,
            "--version",
            "1",
            "--to",
            to,
        ][..],
        &[
            "catalog",
            "sync",
            "--all",
            "--publisher",
            "sil",
            "--version",
            "1",
            "--to",
            to,
        ],
        &[
            "catalog",
            "sync",
            "--all",
            "--revision",
            revision,
            "--version",
            "1",
            "--to",
            to,
        ],
        &[
            "catalog",
            "sync",
            "--publisher",
            "sil",
            "--version",
            "1",
            "--to",
            to,
        ],
        &[
            "catalog",
            "sync",
            "--revision",
            revision,
            "--version",
            "1",
            "--to",
            to,
        ],
        &["catalog", "sync", "--version", "1", "--to", to],
        &[
            "catalog",
            "sync",
            "--publisher",
            "sil",
            "--revision",
            revision,
            "--to",
            to,
        ],
        &[
            "catalog",
            "sync",
            "--publisher",
            "sil",
            "--revision",
            revision,
            "--version",
            "1",
        ],
        &[
            "catalog",
            "sync",
            "--publisher",
            "adobe",
            "--revision",
            revision,
            "--version",
            "1",
            "--to",
            to,
        ],
    ] {
        let output = run(&state, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty());
    }
    assert!(!state.exists());
    assert!(!Path::new(to).exists());
}

#[test]
fn adr0015_sync_rejects_an_abbreviated_revision_before_fetching() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let to = temp.path().join("sync.zip");
    let output = run(
        &state,
        &[
            "catalog",
            "sync",
            "--publisher",
            "sil",
            "--revision",
            "5a8982d",
            "--version",
            "1",
            "--to",
            to.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("commit"));
    assert!(!to.exists());
}

#[test]
fn adr0017_i8_inventory_requires_all_without_publisher() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let to = temp.path().join("sync.zip");
    let to = to.to_str().unwrap();
    let inventory = temp.path().join("all-1.zip");
    let inventory = inventory.to_str().unwrap();
    let revision = "5a8982dae37a300eef2670b0023e810b0810d317";
    for args in [
        &[
            "catalog",
            "sync",
            "--inventory",
            inventory,
            "--version",
            "1",
            "--to",
            to,
        ][..],
        &[
            "catalog",
            "sync",
            "--inventory",
            inventory,
            "--publisher",
            "sil",
            "--revision",
            revision,
            "--version",
            "1",
            "--to",
            to,
        ],
        &[
            "catalog",
            "sync",
            "--all",
            "--inventory",
            inventory,
            "--publisher",
            "sil",
            "--revision",
            revision,
            "--version",
            "1",
            "--to",
            to,
        ],
    ] {
        let output = run(&state, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty());
    }
    assert!(!Path::new(to).exists());
}

#[test]
fn adr0017_i8_inventory_without_an_upstream_json_of_format_1_exits_1() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    for (case, members) in [
        ("none", vec![("index.json", b"{}".to_vec())]),
        (
            "version-2",
            vec![(
                "upstream.json",
                br#"{"manifest": {}, "inventories": [], "report": {}}"#.to_vec(),
            )],
        ),
    ] {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in &members {
            writer.start_file(*name, FileOptions::default()).unwrap();
            writer.write_all(bytes).unwrap();
        }
        let inventory = temp.path().join(format!("{case}-inventory.zip"));
        fs::write(&inventory, writer.finish().unwrap().into_inner()).unwrap();
        let to = temp.path().join(format!("{case}.zip"));
        let output = run(
            &state,
            &[
                "catalog",
                "sync",
                "--all",
                "--inventory",
                inventory.to_str().unwrap(),
                "--version",
                "1",
                "--to",
                to.to_str().unwrap(),
            ],
        );
        assert_eq!(output.status.code(), Some(1), "{case}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("upstream.json"),
            "{case}"
        );
        assert!(!to.exists(), "{case}");
    }
}

#[test]
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn adr0047_a3_edit_then_validate_has_no_error() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/adr0047/edit.ttf"))
            .unwrap();
    install_fixture(
        &state,
        &font,
        b"Copyright Fixture Press. MIT permission notice.",
    );
    let library = Library::open(&state).unwrap();
    let id = library.search(None, Some(Origin::Catalog)).unwrap()[0]
        .id
        .clone();
    fs::create_dir(temp.path().join("glyphs")).unwrap();
    fs::write(
        temp.path().join("glyphs/square.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000"><path d="M100 100 H900 V900 H100 Z"/></svg>"#,
    )
    .unwrap();
    let manifest = temp.path().join("edit.toml");
    fs::write(
        &manifest,
        format!(
            "[source]\nfont = \"{id}\"\n\n[font]\nfamily = \"Kotoba Gaiji\"\n\n[[replace]]\ntarget = \"U+0042\"\nsvg = \"glyphs/square.svg\"\n\n[[glyph]]\nname = \"gaiji_001\"\nsvg = \"glyphs/square.svg\"\ncodepoint = \"U+E000\"\n"
        ),
    )
    .unwrap();
    let to = temp.path().join("edited");
    let output = json(
        &state,
        &[
            "font",
            "edit",
            manifest.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
        ],
    );
    assert_eq!(output["font"], to.join("font.ttf").to_str().unwrap());
    let validation = json(
        &state,
        &[
            "font",
            "validate",
            "--file",
            to.join("font.ttf").to_str().unwrap(),
        ],
    );
    assert_eq!(validation["errors"], 0, "{validation:#}");
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn managed_batch_fixture(state: &Path) -> (Library, String, ktav_fonts::glyphs::batch::Batch) {
    use ktav_fonts::glyphs::batch::{Batch, Glyph, Operation};

    let font = include_bytes!("fixtures/adr0047/edit.ttf");
    install_fixture(
        state,
        font,
        b"Copyright Fixture Press. MIT permission notice.",
    );
    let library = Library::open(state).unwrap();
    let id = library.search(None, Some(Origin::Catalog)).unwrap()[0]
        .id
        .clone();
    let original = library.inspect_font_for_batch(&id).unwrap();
    let pair = original
        .pairs
        .iter()
        .find(|pair| pair.features.iter().any(|tag| tag == "kern"))
        .unwrap();
    let batch = Batch {
        version: 1,
        sha256: original.sha256,
        face: original.face,
        axes: None,
        edits: vec![
            Operation::SetAdvance {
                glyph: Glyph::Existing(u32::from(pair.left)),
                value: 650,
            },
            Operation::SetPair {
                left: Glyph::Existing(u32::from(pair.left)),
                right: Glyph::Existing(u32::from(pair.right)),
                value: -111,
            },
        ],
    };
    (library, id, batch)
}

#[test]
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn adr0061_i1_batch_inspect_matches_the_library() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let (library, id, _) = managed_batch_fixture(&state);
    let expected = serde_json::to_value(library.inspect_font_for_batch(&id).unwrap()).unwrap();
    assert_eq!(json(&state, &["font", "batch", "inspect", &id]), expected);
}

#[test]
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn adr0091_i8_batch_inspect_reads_selected_glyphs() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let (library, id, _) = managed_batch_fixture(&state);
    let axes = std::collections::BTreeMap::new();
    let whole = json(&state, &["font", "batch", "inspect", &id]);
    let part = json(
        &state,
        &["font", "batch", "inspect", &id, "--glyphs", "2,1,2"],
    );
    let expected = library
        .inspect_glyphs_for_batch(&id, &[2, 1, 2], &axes)
        .unwrap();
    assert_eq!(part, serde_json::to_value(expected).unwrap());
    let glyphs = part["glyphs"].as_array().unwrap();
    assert!(glyphs.len() >= 2);
    for glyph in glyphs {
        assert_eq!(
            *glyph,
            whole["glyphs"][glyph["id"].as_u64().unwrap() as usize]
        );
    }
    let mut keys: Vec<_> = part.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "axis_values",
            "face",
            "glyphs",
            "metrics",
            "sha256",
            "units_per_em"
        ]
    );
}

#[test]
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn adr0091_i6_i10_batch_inspect_rejects_lists_without_output() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let (_, id, _) = managed_batch_fixture(&state);
    for (option, list, code) in [
        ("--variations", "wght", "invalid_shape_option"),
        ("--variations", "wght=abc", "invalid_shape_option"),
        ("--variations", "wght=500", "invalid_axes"),
        ("--variations", "wght=500,wght=500", "invalid_axes"),
        ("--glyphs", "", "invalid_glyphs"),
        ("--glyphs", "one", "invalid_glyphs"),
        ("--glyphs", "65535", "invalid_glyphs"),
    ] {
        let output = run(
            &state,
            &["--json", "font", "batch", "inspect", &id, option, list],
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error.code, code, "{option} {list}");
    }
}

#[test]
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn adr0061_i2_batch_apply_publishes_the_same_font_and_record_as_the_library() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let (library, id, batch) = managed_batch_fixture(&state);
    let input = temp.path().join("edits.json");
    fs::write(&input, serde_json::to_vec(&batch).unwrap()).unwrap();
    let expected = library
        .edit_font_batch(&id, &batch, &temp.path().join("library"))
        .unwrap();

    let to = temp.path().join("cli");
    let output = json(
        &state,
        &[
            "font",
            "batch",
            "apply",
            &id,
            input.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
        ],
    );
    for (key, expected_file) in [("font", expected.font), ("record", expected.record)] {
        let result = Path::new(output[key].as_str().unwrap());
        assert_eq!(result, to.join(expected_file.file_name().unwrap()));
        assert_eq!(fs::read(result).unwrap(), fs::read(expected_file).unwrap());
    }
}

#[test]
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn adr0061_i3_batch_apply_keeps_source_and_destination_on_failure() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let (library, id, batch) = managed_batch_fixture(&state);
    let original = library.probe_target(&id).unwrap().bytes;
    let input = temp.path().join("edits.json");

    let mut different_sha256 = batch.clone();
    different_sha256.sha256 = "0".repeat(64);
    let mut duplicate = batch.clone();
    duplicate.edits.push(duplicate.edits[0].clone());
    let cases = [
        ("invalid_json", "", b"{".to_vec()),
        (
            "invalid_batch",
            "SHA-256",
            serde_json::to_vec(&different_sha256).unwrap(),
        ),
        (
            "invalid_batch",
            "Operation 3:",
            serde_json::to_vec(&duplicate).unwrap(),
        ),
    ];

    let to = temp.path().join("output");
    for (code, message, bytes) in cases {
        fs::write(&input, bytes).unwrap();
        let output = run(
            &state,
            &[
                "--json",
                "font",
                "batch",
                "apply",
                &id,
                input.to_str().unwrap(),
                "--to",
                to.to_str().unwrap(),
            ],
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error.code, code, "{error}");
        assert!(error.message.contains(message), "{error}");
        assert_eq!(library.probe_target(&id).unwrap().bytes, original);
        assert!(!to.exists());
    }

    let file = temp.path().join("import.ttf");
    fs::write(&file, &original).unwrap();
    let imported = json(&state, &["import", file.to_str().unwrap()]);
    let imported_id = imported[0]["id"].as_str().unwrap();
    let source = library.font(imported_id).unwrap().path;
    let mut replacement = original;
    replacement.push(0);
    fs::write(&source, &replacement).unwrap();
    fs::write(&input, serde_json::to_vec(&batch).unwrap()).unwrap();
    fs::create_dir(&to).unwrap();
    fs::write(to.join("existing"), b"do not change").unwrap();
    let output = run(
        &state,
        &[
            "--json",
            "font",
            "batch",
            "apply",
            imported_id,
            input.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty());
    let error: ktav_fonts::Error = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error.code, "font_changed", "{error}");
    assert_eq!(fs::read(&source).unwrap(), replacement);
    assert_eq!(fs::read(to.join("existing")).unwrap(), b"do not change");
    assert_eq!(fs::read_dir(&to).unwrap().count(), 1);
}

fn import_input(state: &Path, arguments: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ktav"))
        .arg("--state-dir")
        .arg(state)
        .arg("--json")
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Err(error) = child.stdin.take().unwrap().write_all(input) {
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
    }
    child.wait_with_output().unwrap()
}

fn import_success(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn import_error(output: Output, code: &str) {
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stderr)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(error["code"], code);
}

fn import_state_snapshot(path: &Path) -> BTreeMap<PathBuf, Option<String>> {
    fn visit(path: &Path, snapshot: &mut BTreeMap<PathBuf, Option<String>>) {
        if path.is_dir() {
            snapshot.insert(path.to_owned(), None);
            for entry in fs::read_dir(path).unwrap() {
                visit(&entry.unwrap().path(), snapshot);
            }
        } else if path.is_file() {
            snapshot.insert(path.to_owned(), Some(sha256(&fs::read(path).unwrap())));
        }
    }
    let mut snapshot = BTreeMap::new();
    visit(path, &mut snapshot);
    snapshot
}

#[test]
fn adr0042_i1_i2_i3_i4_i9_a1_a2_a3_source_url_updates_in_place() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write_font(temp.path(), "Personal.ttf", "Personal");
    let args = ["import", font.to_str().unwrap(), "--license", "-"];
    let original = import_success(import_input(&state, &args, b"Terms\r\n"));
    let id = original[0]["id"].as_str().unwrap();
    assert_eq!(original[0].get("source_url"), Some(&Value::Null));
    let check = [
        "license",
        "check",
        "--format",
        "epub",
        "--font-use",
        "bundled",
        id,
    ];
    let assessment = json(&state, &check);
    let url = "HTTP://Example.com/origin";
    let updated = import_success(import_input(
        &state,
        &[&args[..], &["--source-url", url]].concat(),
        b"Terms\r\n",
    ));
    assert_eq!(updated[0]["id"], id);
    assert_eq!(updated[0]["source_url"], url);
    assert_eq!(updated[0]["source"], original[0]["source"]);
    assert_eq!(json(&state, &["show", id])["source_url"], url);
    let human = run(&state, &["show", id]);
    assert!(String::from_utf8_lossy(&human.stdout).contains(&format!("Source URL: {url}")));
    assert_eq!(
        json(&state, &["search", "--source", "import"])[0]["source_url"],
        url
    );
    assert_eq!(json(&state, &check), assessment);
    assert_eq!(
        import_success(import_input(&state, &args, b"Terms\r\n"))[0],
        updated[0]
    );

    let prefix = "https://example.com/";
    let long = format!("{prefix}{}", "p".repeat(2048 - prefix.len()));
    let replaced = import_success(import_input(
        &state,
        &[&args[..], &["--source-url", &long]].concat(),
        b"Terms\r\n",
    ));
    assert_eq!(replaced[0]["id"], id);
    assert_eq!(replaced[0]["source_url"], long);
    let set = json(&state, &["local", "set-source-url", id, url]);
    assert_eq!(set["id"], id);
    assert_eq!(set["source_url"], url);
    let appended = import_success(import_input(
        &state,
        &["local", "set-license", id, "-"],
        b"More",
    ));
    assert_ne!(appended["id"], id);
    assert_eq!(appended["source_url"], url);
    let unset = json(&state, &["local", "unset-source-url", id]);
    assert_eq!(unset["id"], id);
    assert_eq!(unset.get("source_url"), Some(&Value::Null));
}

#[test]
fn adr0042_i5_i7_i11_i13_i14_preflight_errors_preserve_state() {
    let temp = tempfile::tempdir().unwrap();
    let empty_state = temp.path().join("empty");
    let populated_state = temp.path().join("populated");
    let font = write_font(temp.path(), "Personal.ttf", "Personal");
    let file = font.to_str().unwrap();
    json(&populated_state, &["import", file]);
    fs::write(temp.path().join("-"), b"Existing file").unwrap();
    let long = format!("https://example.com/{}", "p".repeat(2029));
    for state in [&empty_state, &populated_state] {
        let before = import_state_snapshot(state);
        for url in [
            "ftp://example.com/",
            "https://",
            "https://:80/",
            "https://example.com/a b",
            "https://user@example.com/",
            "https://é.test/",
            "http://host\\part/",
            long.as_str(),
        ] {
            import_error(
                import_input(state, &["import", file, "--source-url", url], b""),
                "invalid_url",
            );
        }
        let bad_inputs: &[(&[&str], &[u8], &str)] = &[
            (
                &["import", file, "--license", "-"],
                b"",
                "invalid_license_text",
            ),
            (
                &["import", file, "--license", "-"],
                &[255],
                "invalid_license_text",
            ),
            (
                &["import", file, "--license", "-", "--license", "-"],
                b"",
                "stdin_used_twice",
            ),
            (&["import", file, "--notice", "-"], b"", "stdin_not_allowed"),
            (
                &["import", file, "--notice", "-", "--source-url", "bad"],
                b"",
                "invalid_url",
            ),
            (
                &["local", "set-license", "local-id", "-"],
                b"",
                "stdin_requires_import",
            ),
            (
                &["local", "set-source-url", "local-id", "bad"],
                b"",
                "not_imported",
            ),
            (
                &["local", "unset-source-url", "catalog-id"],
                b"",
                "not_imported",
            ),
        ];
        for &(args, body, code) in bad_inputs {
            import_error(import_input(state, args, body), code);
        }
        let notice = Command::new(env!("CARGO_BIN_EXE_ktav"))
            .current_dir(temp.path())
            .arg("--state-dir")
            .arg(state)
            .args(["--json", "import", file, "--notice", "-"])
            .output()
            .unwrap();
        import_error(notice, "stdin_not_allowed");
        assert_eq!(import_state_snapshot(state), before);
    }
    let literal = Command::new(env!("CARGO_BIN_EXE_ktav"))
        .current_dir(temp.path())
        .arg("--state-dir")
        .arg(&populated_state)
        .args(["--json", "import", file, "--notice", "./-"])
        .output()
        .unwrap();
    let literal = import_success(literal);
    let notice = literal[0]["licenses"][0]["path"].as_str().unwrap();
    assert_eq!(fs::read(notice).unwrap(), b"Existing file");

    let before = import_state_snapshot(&populated_state);
    let missing = format!("import-{}:0", "0".repeat(64));
    for args in [
        &["local", "set-source-url", &missing, "https://example.com/"][..],
        &["local", "unset-source-url", &missing],
        &["local", "set-license", &missing, "-"],
    ] {
        import_error(
            import_input(&populated_state, args, b"terms"),
            "unknown_font",
        );
    }
    assert_eq!(import_state_snapshot(&populated_state), before);
}

#[test]
fn adr0042_i6_i8_text_and_file_share_identity_and_urls_follow_the_package() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let file_state = temp.path().join("file-state");
    let font = write_font(temp.path(), "Personal.ttf", "Personal");
    let file = font.to_str().unwrap();
    let terms = temp.path().join("Private.txt");
    let terms_path = terms.to_str().unwrap();
    fs::write(&terms, b"x").unwrap();
    let text_package = import_success(import_input(
        &state,
        &["import", file, "--license", "-"],
        b"x",
    ));
    let from_file = json(&file_state, &["import", file, "--license", terms_path]);
    assert_eq!(text_package[0]["id"], from_file[0]["id"]);
    let text_path = Path::new(text_package[0]["licenses"][0]["path"].as_str().unwrap());
    let file_path = from_file[0]["licenses"][0]["path"].as_str().unwrap();
    assert_eq!(text_path.file_name().unwrap(), "license.txt");
    assert_eq!(fs::read(text_path).unwrap(), fs::read(file_path).unwrap());

    let source = "https://example.com/source";
    let own = "https://example.com/own";
    let initial = json(&state, &["import", file, "--source-url", source]);
    let id = initial[0]["id"].as_str().unwrap();
    let inherited = json(&state, &["local", "set-license", id, terms_path]);
    let inherited_id = inherited["id"].as_str().unwrap();
    assert_eq!(inherited_id, text_package[0]["id"]);
    assert_eq!(inherited["source_url"], source);
    json(&state, &["local", "set-source-url", inherited_id, own]);
    assert_eq!(
        json(&state, &["local", "set-license", id, terms_path])["source_url"],
        own
    );
    let fresh = import_success(import_input(
        &state,
        &["local", "set-license", id, "-"],
        b"y",
    ));
    assert_ne!(fresh["id"], inherited_id);
    assert_eq!(fresh["source_url"], source);
}

fn remove_source_url(value: &mut Value) {
    value.as_object_mut().unwrap().remove("source_url");
}

#[test]
fn adr0042_i9_i10_existing_records_and_indexes_load_without_source_url() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write_font(temp.path(), "Personal.ttf", "Personal");
    let file = font.to_str().unwrap();
    let imported = json(&state, &["import", file]);
    let id = imported[0]["id"].as_str().unwrap();
    let group = id.split_once(':').unwrap().0;
    let record = state.join("local/fonts").join(group).join("record.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    remove_source_url(&mut data);
    fs::write(record, serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(
        json(&state, &["show", id]).get("source_url"),
        Some(&Value::Null)
    );

    json(&state, &["local", "register", file]);
    let references = state.join("local/references.json");
    let mut index: Value = serde_json::from_slice(&fs::read(&references).unwrap()).unwrap();
    for file in index["files"].as_object_mut().unwrap().values_mut() {
        for face in file["faces"].as_array_mut().unwrap() {
            remove_source_url(face);
        }
    }
    fs::write(references, serde_json::to_vec(&index).unwrap()).unwrap();
    let local = json(&state, &["search", "--source", "local"]);
    assert_eq!(local.as_array().unwrap().len(), 2);
    for row in local.as_array().unwrap() {
        assert_eq!(row.get("source_url"), Some(&Value::Null));
        let id = row["id"].as_str().unwrap();
        assert_eq!(
            json(&state, &["show", id]).get("source_url"),
            Some(&Value::Null)
        );
    }

    let (zip, digest) = build_snapshot(temp.path(), "1", &["Catalog fixture"]);
    install(&state, "1", &zip, &digest).unwrap();
    json(&state, &["catalog", "index"]);
    let cached = state.join("catalog/search-index.v2");
    assert!(cached.is_file());
    let catalog = json(&state, &["search", "--source", "catalog"]);
    assert_eq!(catalog[0].get("source_url"), Some(&Value::Null));
}

#[cfg(target_os = "macos")]
#[test]
fn adr0042_i9_system_font_json_has_null_source_url() {
    let temp = tempfile::tempdir().unwrap();
    let system = json(
        temp.path(),
        &[
            "search",
            "--source",
            "system",
            "Helvetica",
            "--range",
            "0..1",
        ],
    );
    assert_eq!(system[0].get("source_url"), Some(&Value::Null));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn adr0041_cache_command(state: &Path, cache_home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ktav"))
        .env("HOME", cache_home)
        .env("XDG_CACHE_HOME", cache_home.join(".cache"))
        .arg("--state-dir")
        .arg(state)
        .args(args)
        .output()
        .unwrap()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn adr0041_index_path(cache_home: &Path) -> PathBuf {
    let directory = if cfg!(target_os = "macos") {
        "Library/Caches"
    } else {
        ".cache"
    };
    cache_home.join(directory).join("ktav/system-fonts.json")
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0041_i9_cache_clear_removes_only_the_index_without_counting_it() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let cache_home = temp.path().join("home");
    let index = adr0041_index_path(&cache_home);
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(&index, b"existing index").unwrap();
    for _ in 0..2 {
        let output = adr0041_cache_command(&state, &cache_home, &["--json", "cache", "clear"]);
        assert!(output.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            serde_json::json!(0)
        );
        assert!(!index.exists());
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0041_i10_cache_clear_reports_an_index_it_cannot_remove() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let cache_home = temp.path().join("home");
    let index = adr0041_index_path(&cache_home);
    let directory = index.parent().unwrap();
    fs::create_dir_all(directory).unwrap();
    fs::write(&index, b"existing index").unwrap();
    let permissions = fs::metadata(directory).unwrap().permissions();
    fs::set_permissions(directory, fs::Permissions::from_mode(0o500)).unwrap();
    let result = adr0041_cache_command(&state, &cache_home, &["cache", "clear"]);
    fs::set_permissions(directory, permissions).unwrap();
    if index.exists() {
        assert!(!result.status.success());
        assert_eq!(fs::read(&index).unwrap(), b"existing index");
    } else {
        // Privileged test runners can remove entries in read-only directories.
        fs::create_dir(&index).unwrap();
        let result = adr0041_cache_command(&state, &cache_home, &["cache", "clear"]);
        assert!(!result.status.success());
        assert!(index.is_dir());
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0041_i3_i8_a_failed_cache_write_keeps_the_same_system_rows() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let cache_home = temp.path().join("home");
    let index = adr0041_index_path(&cache_home);
    fs::create_dir_all(index.parent().unwrap().parent().unwrap()).unwrap();
    fs::write(index.parent().unwrap(), b"not a directory").unwrap();
    let args = ["--json", "search", "--source", "system", "--range", "0..1"];
    let output = adr0041_cache_command(&state, &cache_home, &args);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let without_home = adr0041_cache_command(&state, Path::new(""), &args);
    assert_eq!(output.stdout, without_home.stdout);
    let entries = |directory: &Path| {
        fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>()
    };
    assert_eq!(entries(&state), ["local"]);
    assert_eq!(entries(&state.join("local")), ["fonts"]);
    assert!(entries(&state.join("local/fonts")).is_empty());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0062_i3_catalog_only_search_leaves_the_system_index_alone() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let cache_home = temp.path().join("home");
    let index = adr0041_index_path(&cache_home);
    let font = fs::read(write_font(temp.path(), "catalog.ttf", "Catalog Fixture")).unwrap();
    install_fixture(&state, &font, b"test license");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    let sentinel = b"untouched cache";
    fs::write(&index, sentinel).unwrap();
    let args = ["--json", "search", "--source", "catalog"];
    let expected = adr0041_cache_command(&state, &cache_home, &args);
    let actual = adr0041_cache_command(
        &state,
        &cache_home,
        &[args.as_slice(), &["--refresh-system-index"]].concat(),
    );
    assert!(expected.status.success());
    assert!(
        actual.status.success(),
        "{}",
        String::from_utf8_lossy(&actual.stderr)
    );
    assert_eq!(actual.stdout, expected.stdout);
    assert_eq!(actual.stderr, expected.stderr);
    assert_eq!(fs::read(&index).unwrap(), sentinel);
}

#[test]
fn adr0080_a1_a2_a3_cli_virtual_compose_and_inspect_end_to_end() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font_bytes = include_bytes!("fixtures/adr0047/edit.ttf");
    let ofl_doc = b"Copyright Test Authors. SIL Open Font License 1.1 fixture.";
    let nd_doc = b"Copyright Test Authors. CC BY-ND 4.0 fixture.";

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("OflFont.ttf", font_bytes.as_slice()),
        ("NdFont.ttf", font_bytes.as_slice()),
        ("OFL.txt", ofl_doc.as_slice()),
        ("CC-BY-ND.txt", nd_doc.as_slice()),
    ] {
        zip.start_file(name, FileOptions::default()).unwrap();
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
                file: file("OflFont.ttf"),
                license_kind: LicenseKind::Ofl11,
                documents: vec![InputDocument {
                    file: file("OFL.txt"),
                    role: DocumentRole::License,
                }],
            },
            InputFont {
                file: file("NdFont.ttf"),
                license_kind: LicenseKind::CcByNd40,
                documents: vec![InputDocument {
                    file: file("CC-BY-ND.txt"),
                    role: DocumentRole::License,
                }],
            },
        ],
    };
    let snapshot = build_with(&inputs, &temp.path().join("snapshot.zip"), |_| {
        Ok(archive.clone())
    })
    .unwrap();
    install(&state, "1", &snapshot.path, &snapshot.sha256).unwrap();
    let fonts = ktav_fonts::catalog::Catalog::open(&state)
        .unwrap()
        .fonts()
        .to_vec();
    let ofl = fonts
        .iter()
        .find(|f| f.license_kind == Some(LicenseKind::Ofl11))
        .unwrap();
    let nd = fonts
        .iter()
        .find(|f| f.license_kind == Some(LicenseKind::CcByNd40))
        .unwrap();

    let recipe_path = temp.path().join("recipe.toml");
    let recipe_text = format!(
        r#"
family = "ADR 0080 CLI Virtual"
kanji = {{ font = "{ofl_id}" }}
kana = {{ font = "{nd_id}", size = 96.0, scale-from-center = true }}
fullwidth-punctuation = {{ font = "{ofl_id}" }}
fullwidth-symbols = {{ font = "{ofl_id}" }}
halfwidth-latin = {{ font = "{nd_id}" }}
halfwidth-digits = {{ font = "{nd_id}" }}
"#,
        ofl_id = ofl.id,
        nd_id = nd.id,
    );
    fs::write(&recipe_path, recipe_text).unwrap();

    // Materialized compose must reject the ND + mixed recipe.
    let mat_dir = temp.path().join("out-mat");
    let mat_fail = run(
        &state,
        &[
            "compose",
            recipe_path.to_str().unwrap(),
            "--to",
            mat_dir.to_str().unwrap(),
        ],
    );
    assert!(!mat_fail.status.success());
    assert!(!mat_dir.exists());

    // Virtual compose must succeed and produce virtual-composite.toml + composition.json without font.ttf.
    let virt_dir = temp.path().join("out-virt");
    let composed = json(
        &state,
        &[
            "compose",
            recipe_path.to_str().unwrap(),
            "--to",
            virt_dir.to_str().unwrap(),
            "--virtual",
        ],
    );
    assert_eq!(composed["kind"], "virtual");
    assert!(composed.get("font").is_none());
    assert!(virt_dir.join("virtual-composite.toml").is_file());
    assert!(virt_dir.join("composition.json").is_file());
    assert!(!virt_dir.join("font.ttf").exists());
    assert!(!virt_dir.join("font.otf").exists());

    // `ktav font inspect --file <DIR> --json` must identify `virtual`.
    let inspected_json = json(
        &state,
        &["font", "inspect", "--file", virt_dir.to_str().unwrap()],
    );
    assert_eq!(inspected_json["kind"], "virtual");

    // Human-readable `ktav font inspect --file <DIR>` must report `composite_kind: virtual`.
    let inspected_text = run(
        &state,
        &["font", "inspect", "--file", virt_dir.to_str().unwrap()],
    );
    assert!(inspected_text.status.success());
    let stdout = String::from_utf8_lossy(&inspected_text.stdout);
    assert!(stdout.contains("composite_kind: virtual"), "{stdout}");
}

#[test]
fn adr0082_a1_a2_cli_separate_state_and_catalog_dir() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let state_default = temp.path().join("state-default");
    let catalog_dir = temp.path().join("shared-catalog");
    let cache_home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("system-font-cache-home");
    let run_with_catalog = |state_dir: &Path, cat_dir: &Path, arguments: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_ktav"))
            .env("HOME", &cache_home)
            .env("XDG_CACHE_HOME", cache_home.join(".cache"))
            .arg("--state-dir")
            .arg(state_dir)
            .arg("--catalog-dir")
            .arg(cat_dir)
            .args(arguments)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let json_with_catalog = |state_dir: &Path, cat_dir: &Path, arguments: &[&str]| -> Value {
        let output = run_with_catalog(state_dir, cat_dir, &[&["--json"], arguments].concat());
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };

    // Build a snapshot fixture ZIP.
    let font_bytes = include_bytes!("fixtures/adr0047/edit.ttf");
    let license_bytes = b"Copyright Test Authors. MIT License fixture.\n";
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("Alpha.ttf", font_bytes.as_slice()),
        ("LICENSE.txt", license_bytes.as_slice()),
    ] {
        zip.start_file(name, FileOptions::default()).unwrap();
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
                url: "https://example.invalid/fixture.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![InputFont {
            file: file("Alpha.ttf"),
            license_kind: LicenseKind::Mit,
            documents: vec![InputDocument {
                file: file("LICENSE.txt"),
                role: DocumentRole::License,
            }],
        }],
    };
    let snapshot = build_with(&inputs, &temp.path().join("snapshot.zip"), |_| {
        Ok(archive.clone())
    })
    .unwrap();

    // A2: Omitting --catalog-dir still uses <state-dir>/catalog.
    let selected_default = json(
        &state_default,
        &[
            "catalog",
            "update",
            "1",
            "--from",
            snapshot.path.to_str().unwrap(),
            "--sha256",
            &snapshot.sha256,
        ],
    );
    assert_eq!(selected_default, "1");
    assert!(state_default.join("catalog/current.zip").is_file());
    let default_search = json(&state_default, &["search", "--source", "catalog"]);
    assert_eq!(default_search.as_array().unwrap().len(), 1);

    // I4: CLI rejects empty --catalog-dir and regular file --catalog-dir with invalid_catalog.
    let empty_err = run_with_catalog(
        &state,
        Path::new(""),
        &["--json", "search", "--source", "catalog"],
    );
    assert!(!empty_err.status.success());
    let empty_json: Value = serde_json::from_slice(&empty_err.stderr).unwrap();
    assert_eq!(empty_json["code"], "invalid_catalog");
    let regular_file = temp.path().join("regular-file");
    fs::write(&regular_file, b"untouched").unwrap();
    let file_err = run_with_catalog(
        &state,
        &regular_file,
        &["--json", "search", "--source", "catalog"],
    );
    assert!(!file_err.status.success());
    let file_json: Value = serde_json::from_slice(&file_err.stderr).unwrap();
    assert_eq!(file_json["code"], "invalid_catalog");
    assert_eq!(fs::read(&regular_file).unwrap(), b"untouched");

    // I5: Missing catalog_dir returns 0 results without creating the directory.
    let missing_dir = temp.path().join("missing");
    let missing_search =
        json_with_catalog(&state, &missing_dir, &["search", "--source", "catalog"]);
    assert!(missing_search.as_array().unwrap().is_empty());
    assert!(!missing_dir.exists());

    // A1: catalog update --from into separate --catalog-dir does not create <state>/catalog.
    let selected = json_with_catalog(
        &state,
        &catalog_dir,
        &[
            "catalog",
            "update",
            "1",
            "--from",
            snapshot.path.to_str().unwrap(),
            "--sha256",
            &snapshot.sha256,
        ],
    );
    assert_eq!(selected, "1");
    assert!(catalog_dir.join("current.zip").is_file());
    assert!(catalog_dir.join("search-index.v2").is_file());
    assert!(catalog_dir.join("verified-index.v2").is_file());
    assert!(!state.join("catalog").exists());

    // Import a local font into state_dir and confirm search (all sources) merges both.
    let local_font = write_font(temp.path(), "local-extra.ttf", "Local Extra");
    let imported = json_with_catalog(
        &state,
        &catalog_dir,
        &["import", local_font.to_str().unwrap()],
    );
    assert_eq!(imported.as_array().unwrap().len(), 1);
    assert!(state.join("local/fonts").is_dir());

    let all_rows = json_with_catalog(&state, &catalog_dir, &["search"]);
    let rows = all_rows.as_array().unwrap();
    assert!(rows.iter().any(|r| r["origin"] == "catalog"));
    assert!(rows.iter().any(|r| r["origin"] == "import"));
    let font_id = rows.iter().find(|r| r["origin"] == "catalog").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Exercise catalog index, show, fetch, copy, license check, font inspect, compose, cache clear.
    let indexed = json_with_catalog(&state, &catalog_dir, &["catalog", "index"]);
    assert_eq!(indexed, 1);

    let shown = json_with_catalog(&state, &catalog_dir, &["show", &font_id]);
    assert_eq!(shown["id"], font_id);

    let fetched = json_with_catalog(&state, &catalog_dir, &["fetch", &font_id]);
    assert_eq!(fetched["id"], font_id);
    assert_eq!(fetched["reused"], false);
    assert!(state.join("cache/fonts").is_dir());

    let copy_dir = temp.path().join("copy-out");
    let copied = json_with_catalog(
        &state,
        &catalog_dir,
        &["copy", &font_id, "--to", copy_dir.to_str().unwrap()],
    );
    assert!(Path::new(copied["font"].as_str().unwrap()).is_file());

    let checked = json_with_catalog(
        &state,
        &catalog_dir,
        &[
            "license",
            "check",
            "--format",
            "pdf",
            "--font-use",
            "embedded",
            &font_id,
        ],
    );
    assert_eq!(checked["fonts"].as_array().unwrap().len(), 1);

    let inspected = json_with_catalog(&state, &catalog_dir, &["font", "inspect", &font_id]);
    assert_eq!(inspected["source"], font_id);

    let recipe_path = temp.path().join("adr0082-recipe.toml");
    fs::write(
        &recipe_path,
        format!(
            r#"
family = "ADR 0082 CLI Composite"
kanji = {{ font = "{font_id}" }}
kana = {{ font = "{font_id}" }}
fullwidth-punctuation = {{ font = "{font_id}" }}
fullwidth-symbols = {{ font = "{font_id}" }}
halfwidth-latin = {{ font = "{font_id}" }}
halfwidth-digits = {{ font = "{font_id}" }}
"#
        ),
    )
    .unwrap();
    let compose_dir = temp.path().join("compose-out");
    let composed = json_with_catalog(
        &state,
        &catalog_dir,
        &[
            "compose",
            recipe_path.to_str().unwrap(),
            "--to",
            compose_dir.to_str().unwrap(),
        ],
    );
    assert!(Path::new(composed["font"].as_str().unwrap()).is_file());

    let before_current = fs::read(catalog_dir.join("current.zip")).unwrap();
    let before_search = fs::read(catalog_dir.join("search-index.v2")).unwrap();
    let before_verified = fs::read(catalog_dir.join("verified-index.v2")).unwrap();

    let cleared = json_with_catalog(&state, &catalog_dir, &["cache", "clear"]);
    assert!(cleared.as_u64().unwrap() >= 1);
    assert_eq!(
        fs::read(catalog_dir.join("current.zip")).unwrap(),
        before_current
    );
    assert_eq!(
        fs::read(catalog_dir.join("search-index.v2")).unwrap(),
        before_search
    );
    assert_eq!(
        fs::read(catalog_dir.join("verified-index.v2")).unwrap(),
        before_verified
    );
    assert!(!state.join("catalog").exists());
}

#[test]
fn adr0083_i1_help_defaults_to_human_and_rejects_conflicting_flags() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");

    let default_help = run(&state, &["help"]);
    let human_help = run(&state, &["help", "--human"]);
    assert!(default_help.status.success());
    assert!(human_help.status.success());
    assert_eq!(default_help.stdout, human_help.stdout);
    assert!(default_help.stderr.is_empty());
    assert!(human_help.stderr.is_empty());

    let conflict = run(&state, &["help", "--human", "--ai"]);
    assert_eq!(conflict.status.code(), Some(2));
    assert!(conflict.stdout.is_empty());
    assert!(!conflict.stderr.is_empty());
    assert!(!state.exists());
}

#[test]
fn adr0083_i2_help_ai_outputs_valid_json_for_root_and_nested_subcommands() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");

    let root_out = run(&state, &["help", "--ai"]);
    assert!(
        root_out.status.success(),
        "{}",
        String::from_utf8_lossy(&root_out.stderr)
    );
    assert!(root_out.stderr.is_empty());
    let root_doc: Value = serde_json::from_slice(&root_out.stdout).unwrap();
    assert_eq!(root_doc["schema_version"], "1");
    assert_eq!(root_doc["command"], "ktav");
    assert_eq!(root_doc["path"], serde_json::json!(["ktav"]));
    assert!(root_doc["args"].is_array());
    assert!(root_doc["options"].is_array());
    assert!(root_doc["examples"].is_array());
    let root_subs = root_doc["subcommands"].as_array().unwrap();
    assert_eq!(root_subs.len(), 12);
    assert!(root_subs.iter().any(|s| s["name"] == "help"));

    let local_out = run(&state, &["help", "local", "--ai"]);
    assert!(local_out.status.success());
    let local_doc: Value = serde_json::from_slice(&local_out.stdout).unwrap();
    assert_eq!(local_doc["schema_version"], "1");
    assert_eq!(local_doc["path"], serde_json::json!(["ktav", "local"]));
    assert!(
        local_doc["subcommands"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "register")
    );

    let register_out = run(&state, &["help", "local", "register", "--ai"]);
    assert!(register_out.status.success());
    let register_doc: Value = serde_json::from_slice(&register_out.stdout).unwrap();
    assert_eq!(register_doc["schema_version"], "1");
    assert_eq!(register_doc["command"], "register");
    assert_eq!(
        register_doc["path"],
        serde_json::json!(["ktav", "local", "register"])
    );
    assert!(!register_doc["args"].as_array().unwrap().is_empty());
    assert!(!register_doc["examples"].as_array().unwrap().is_empty());

    let batch_inspect_out = run(&state, &["help", "font", "batch", "inspect", "--ai"]);
    assert!(batch_inspect_out.status.success());
    let batch_inspect_doc: Value = serde_json::from_slice(&batch_inspect_out.stdout).unwrap();
    assert_eq!(batch_inspect_doc["schema_version"], "1");
    assert_eq!(batch_inspect_doc["command"], "inspect");
    assert_eq!(
        batch_inspect_doc["path"],
        serde_json::json!(["ktav", "font", "batch", "inspect"])
    );
    assert!(!batch_inspect_doc["args"].as_array().unwrap().is_empty());
    assert!(!state.exists());
}

#[test]
fn adr0083_i3_help_unknown_subcommand_fails_with_nonzero_exit() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");

    for args in [
        &["help", "unknown", "--ai"][..],
        &["help", "local", "unknown", "--ai"][..],
    ] {
        let output = run(&state, args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
    assert!(!state.exists());
}

#[test]
fn adr0083_i4_no_args_prints_human_help_with_ai_guidance() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");

    let no_args_with_state = run(&state, &[]);
    assert!(
        no_args_with_state.status.success(),
        "{}",
        String::from_utf8_lossy(&no_args_with_state.stderr)
    );
    assert!(no_args_with_state.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&no_args_with_state.stdout);
    assert!(stdout.contains("Commands:"), "{stdout}");
    assert!(stdout.contains("help"), "{stdout}");
    assert!(stdout.contains("AI Help:"), "{stdout}");
    assert!(
        stdout.contains("ktav help [<SUBCOMMAND>...] --ai"),
        "{stdout}"
    );
    assert!(!state.exists());

    let cache_home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("system-font-cache-home");
    let bare_no_args = Command::new(env!("CARGO_BIN_EXE_ktav"))
        .env("HOME", &cache_home)
        .env("XDG_CACHE_HOME", cache_home.join(".cache"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(bare_no_args.status.success());
    assert!(bare_no_args.stderr.is_empty());
    assert_eq!(bare_no_args.stdout, no_args_with_state.stdout);
}

const ADR0085_NEXT_STEP: &str =
    "Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.";

fn adr0085_run_in(cwd: &Path, state: &Path, arguments: &[&str]) -> Output {
    let cache_home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("system-font-cache-home");
    Command::new(env!("CARGO_BIN_EXE_ktav"))
        .current_dir(cwd)
        .env("HOME", &cache_home)
        .env("XDG_CACHE_HOME", cache_home.join(".cache"))
        .arg("--state-dir")
        .arg(state)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn adr0085_project_commands(project: &str) -> Vec<Vec<String>> {
    let sha = "0".repeat(64);
    [
        vec!["license", "permission", "list", "--project", project],
        vec![
            "license",
            "permission",
            "revoke",
            "--project",
            project,
            "--id",
            "x",
        ],
        vec![
            "license",
            "permission",
            "add",
            "--project",
            project,
            "--font-path",
            "f.otf",
            "--face",
            "0",
            "--sha256",
            &sha,
            "--purpose",
            "pdf-subset",
            "--basis",
            "b",
        ],
        vec![
            "license",
            "check",
            "--format",
            "pdf",
            "--font-use",
            "embedded",
            "--project",
            project,
            "--font-path",
            "f.otf",
            "--face",
            "0",
            "--sha256",
            &sha,
        ],
    ]
    .into_iter()
    .map(|command| command.into_iter().map(str::to_owned).collect())
    .collect()
}

fn adr0085_json_error(cwd: &Path, state: &Path, arguments: &[&str]) -> Value {
    let output = adr0085_run_in(cwd, state, &[&["--json"], arguments].concat());
    assert_eq!(output.status.code(), Some(1));
    serde_json::from_slice(&output.stderr).unwrap()
}

#[test]
fn adr0085_i1_i3_missing_manifest_names_manifest_and_next_step() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("book");
    fs::create_dir(&project).unwrap();
    let root = project.canonicalize().unwrap();
    let state = temp.path().join("state");
    for command in adr0085_project_commands(".") {
        let arguments = command.iter().map(String::as_str).collect::<Vec<_>>();
        let output = adr0085_run_in(&project, &state, &arguments);
        assert_eq!(output.status.code(), Some(1), "{command:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            stderr.trim_end(),
            format!(
                "error: No manifest.toml in {}. {ADR0085_NEXT_STEP}",
                root.display()
            ),
            "{command:?}"
        );
    }
}

#[test]
fn adr0085_i1_i4_missing_manifest_json_has_code_and_path() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("book");
    fs::create_dir(&project).unwrap();
    let root = project.canonicalize().unwrap();
    let state = temp.path().join("state");
    let error = adr0085_json_error(
        &project,
        &state,
        &["license", "permission", "list", "--project", "."],
    );
    assert_eq!(error["code"], "project_manifest_not_found");
    assert_eq!(
        error["path"],
        root.join("manifest.toml").to_string_lossy().as_ref()
    );
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("manifest.toml"), "{message}");
    assert!(message.contains(&root.display().to_string()), "{message}");
    assert!(message.ends_with(ADR0085_NEXT_STEP), "{message}");
}

#[test]
fn adr0085_i2_i3_i4_missing_or_file_project_is_project_not_found() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    fs::write(temp.path().join("afile"), b"").unwrap();
    for (project, message) in [
        (
            "./nope",
            format!("No project folder at ./nope. {ADR0085_NEXT_STEP}"),
        ),
        (
            "afile",
            format!("afile is not a folder. {ADR0085_NEXT_STEP}"),
        ),
    ] {
        for command in adr0085_project_commands(project) {
            let arguments = command.iter().map(String::as_str).collect::<Vec<_>>();
            let output = adr0085_run_in(temp.path(), &state, &arguments);
            assert_eq!(output.status.code(), Some(1), "{command:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                stderr.trim_end(),
                format!("error: {message}"),
                "{command:?}"
            );
            let error = adr0085_json_error(temp.path(), &state, &arguments);
            assert_eq!(error["code"], "project_not_found", "{command:?}");
            assert_eq!(error["path"], project, "{command:?}");
            assert_eq!(error["message"], message.as_str(), "{command:?}");
        }
    }
}

#[test]
fn adr0085_i5_existing_workspace_is_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("manifest.toml"), b"").unwrap();
    let output = adr0085_run_in(
        &workspace,
        &state,
        &["license", "permission", "list", "--project", "."],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("No project font permissions."), "{stdout}");

    let folder_manifest = temp.path().join("folder-manifest");
    fs::create_dir_all(folder_manifest.join("manifest.toml")).unwrap();
    let error = adr0085_json_error(
        &folder_manifest,
        &state,
        &["license", "permission", "list", "--project", "."],
    );
    assert_eq!(error["code"], "invalid_project_path");
    assert_eq!(
        error["message"],
        "Expected a regular file inside the workspace."
    );
}

#[test]
fn adr0085_a3_project_help_names_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let expected = "Folder of the Golem workspace, the one that contains manifest.toml";
    for command in [
        vec!["license", "permission", "list", "--help"],
        vec!["license", "permission", "add", "--help"],
        vec!["license", "permission", "revoke", "--help"],
        vec!["license", "check", "--help"],
    ] {
        let output = run(&state, &command);
        assert!(output.status.success(), "{command:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let line = stdout
            .lines()
            .find(|line| line.trim_start().starts_with("--project <PROJECT>"))
            .unwrap_or_else(|| panic!("{command:?}: {stdout}"));
        assert!(line.contains(expected), "{command:?}: {line}");
    }
    let output = run(&state, &["help", "license", "permission", "list", "--ai"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains(expected), "{stdout}");
}

/// ADR 0087: `font build --profile` and `--variations` of `font shape` and
/// `font render`.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0087_a1_a2_profiles_and_variations_reach_the_commands() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let square = |width: u32| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} 1000"><path d="M50 100 H{} V800 H50 Z"/></svg>"#,
            width - 50
        )
    };
    std::fs::create_dir(dir.path().join("black")).unwrap();
    std::fs::write(dir.path().join("a.svg"), square(400)).unwrap();
    std::fs::write(dir.path().join("black/a.svg"), square(600)).unwrap();
    let manifest = dir.path().join("font.toml");
    std::fs::write(
        &manifest,
        r#"
[font]
family = "Test"
version = "1.000"
outline = "glyf"

[[glyph]]
name = "a"
svg = "a.svg"
codepoint = "U+0061"

[[axis]]
tag = "wght"
name = "Weight"
min = 400
default = 400
max = 900

[[master]]
name = "black"
location = { wght = 900 }
svg = "black"

[[profile]]
name = "text-bold"
outline = "cff"
location = { wght = 650 }
"#,
    )
    .unwrap();
    let manifest = manifest.to_str().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    let (whole, bold) = (path("whole"), path("bold"));
    json(&state, &["font", "build", manifest, "--to", &whole]);
    json(
        &state,
        &[
            "font",
            "build",
            manifest,
            "--to",
            &bold,
            "--profile",
            "text-bold",
        ],
    );
    let advance = |file: &str, more: &[&str]| {
        let arguments = [&["font", "shape", "--file", file, "--text", "a"], more].concat();
        json(&state, &arguments)["glyphs"][0]["x_advance"].clone()
    };
    let (variable, fixed) = (format!("{whole}/font.ttf"), format!("{bold}/font.otf"));
    assert_eq!(advance(&variable, &[]), 400);
    assert_eq!(advance(&variable, &["--variations", "wght=900"]), 600);
    assert_eq!(advance(&variable, &["--variations", "wght=650"]), 500);
    assert_eq!(advance(&fixed, &[]), 500);
    let width = |more: &[&str]| {
        let png = path("a.png");
        let arguments = [
            &[
                "font", "render", "--file", &variable, "--ppem", "100", "--glyph", "1",
            ],
            &["--output", png.as_str()][..],
            more,
        ]
        .concat();
        json(&state, &arguments)["width"].clone()
    };
    assert_eq!(width(&[]), 30);
    assert_eq!(width(&["--variations", "wght=900"]), 50);
    for (arguments, code) in [
        (
            vec![
                "font",
                "shape",
                "--file",
                &variable,
                "--text",
                "a",
                "--variations",
                "wdth=75",
            ],
            "invalid_shape_option",
        ),
        (
            vec![
                "font",
                "build",
                manifest,
                "--to",
                &bold,
                "--profile",
                "none",
            ],
            "unknown_profile",
        ),
    ] {
        let arguments = [&["--json"][..], &arguments].concat();
        let output = run(&state, &arguments);
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(code), "{error}");
    }
}
