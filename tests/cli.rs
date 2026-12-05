use ktav_fonts::{
    DocumentRole, Library, LicenseKind, Origin,
    catalog::{
        ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
        install,
    },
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
use zip::{ZipWriter, write::FileOptions};

fn run(state: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ktav"))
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
    let mut name = vec![0, 0, 0, 2, 0, 30];
    let mut storage = Vec::new();
    for (id, value) in [(1u16, family), (2, "Regular")] {
        let offset = storage.len() as u16;
        storage.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
        for field in [3u16, 1, 0x0409, id, storage.len() as u16 - offset, offset] {
            name.extend(field.to_be_bytes());
        }
    }
    name.extend(storage);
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

#[test]
fn adr0003_i5_a4_help_reports_the_same_content_from_both_forms() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("unused");
    let commands: &[(&[&str], &[&str])] = &[
        (&["help"], &["--help"]),
        (&["help", "copy"], &["copy", "--help"]),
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
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in [("Sample.ttf", font), ("LICENSE.txt", license)] {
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
        fonts: vec![InputFont {
            file: input_file("Sample.ttf"),
            license_kind: LicenseKind::Mit,
            documents: vec![InputDocument {
                file: input_file("LICENSE.txt"),
                role: DocumentRole::License,
            }],
        }],
    };
    let snapshot_path = state.join("snapshot.zip");
    let snapshot = build_with(&inputs, &snapshot_path, |_| Ok(archive.clone())).unwrap();
    install(state, "1", &snapshot.path, &snapshot.sha256).unwrap();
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
    let file = write_font(temp.path(), "Sample.ttf", "Licensed Font");
    install_fixture(&state, &fs::read(file).unwrap(), b"MIT fixture terms");
    let fonts = json(&state, &["search"]);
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

    let source = write_font(root, "Sample.ttf", "Same Family");
    let catalog_font = fs::read(&source).unwrap();
    let license = b"Copyright Example Authors.\nMIT fixture.\n";
    install_fixture(&state, &catalog_font, license);
    let mut local_font = catalog_font.clone();
    local_font.push(0);
    fs::write(&source, local_font).unwrap();
    json(&state, &["local", "register", source.to_str().unwrap()]);

    let matching = json(&state, &["search", "same"]);
    let library = Library::open(&state).unwrap();
    assert_eq!(
        matching,
        serde_json::to_value(library.search(Some("same"), None).unwrap()).unwrap()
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
