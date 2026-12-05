use ktav_fonts::{FontPurpose, Library, Origin, sha256};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const OFL: &str = include_str!("../src/catalog/ofl-1.1.txt");
const URL: &str = "https://example.test/font-license";

#[test]
fn adr0018_i2_i4_a2_collection_license_records_match_the_library_and_cli() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("licenses.ttc");
    let state = temp.path().join("state");
    let data = collection();
    fs::write(&path, &data).unwrap();

    let library = Library::open(&state).unwrap();
    let imported = library.imports().import(&path, &[], &[]).unwrap();
    assert_eq!(imported.len(), 3);

    let cli = ktav_json(&state, &["search", "--source", "import", "--license-text"]);
    let api = library
        .search_details(None, Some(Origin::Import), true)
        .unwrap();
    assert_eq!(cli, serde_json::to_value(&api.fonts).unwrap());

    for (face, font) in imported.iter().enumerate() {
        assert_eq!(font.face as usize, face);
        assert_eq!(font.sha256, sha256(&data));
        let detail = ktav_json(&state, &["show", &font.id]);
        let api_detail = library.font_details(&font.id).unwrap();
        assert_eq!(detail, serde_json::to_value(api_detail).unwrap());
        let mut search_row = cli[face].clone();
        let purpose = search_row.as_object_mut().unwrap().remove("purpose");
        assert_eq!(purpose, Some(json!("project")));
        assert_eq!(detail, search_row);
        assert_eq!(fs::read(&font.path).unwrap(), data);
    }

    let verified = &cli[0]["embedded_license"];
    assert_eq!(verified["status"], "verified");
    assert_eq!(verified["description"].as_array().unwrap().len(), 2);
    for record in verified["description"].as_array().unwrap() {
        assert_eq!(record["language_id"], 0x0409);
        assert_eq!(record["text"], json!({"status": "decoded", "value": OFL}));
    }
    assert_ne!(
        verified["description"][0]["record_index"],
        verified["description"][1]["record_index"]
    );
    assert_eq!(
        verified["copyright"][0]["text"]["value"],
        "Copyright Fixture Author"
    );
    assert_eq!(verified["url"][0]["text"]["value"], URL);
    assert_eq!(verified["fs_type"], json!({"status": "value", "value": 0}));

    let unreadable = &cli[1]["embedded_license"];
    assert_eq!(unreadable["status"], "unreadable");
    assert_eq!(
        unreadable["description"][0]["text"],
        json!({"status": "decoded", "value": "Other terms"})
    );
    assert_eq!(
        unreadable["description"][1]["text"]["status"],
        "invalid_string"
    );
    assert_eq!(
        unreadable["url"][0]["text"]["status"],
        "unsupported_encoding"
    );
    assert_eq!(
        unreadable["fs_type"],
        json!({"status": "value", "value": 2})
    );

    let missing = &cli[2]["embedded_license"];
    assert_eq!(missing["status"], "missing");
    assert_eq!(missing["fs_type"], json!({"status": "missing"}));

    let concise = ktav_json(&state, &["search", "--source", "import"]);
    assert!(concise[0]["embedded_license"].get("description").is_none());
    assert_eq!(concise[0]["embedded_license"]["url"], verified["url"]);
}

#[test]
fn adr0018_i3_a3_cli_checks_embedding_mode_for_each_face() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let path = temp.path().join("purposes.ttc");
    fs::write(&path, purpose_collection()).unwrap();
    let library = Library::open(&state).unwrap();
    let fonts = library.imports().import(&path, &[], &[]).unwrap();
    let evaluate = |purpose: &str, whole: bool| {
        let mut options = vec!["search", "--source", "import", "--for", purpose];
        if whole {
            options.push("--whole-font");
        }
        let cli = ktav_json(&state, &options);
        let requested = match purpose {
            "project" => FontPurpose::Project,
            "pdf-embed" => FontPurpose::PdfEmbed { whole_font: whole },
            "html-bundle" => FontPurpose::HtmlBundle,
            "epub-bundle" => FontPurpose::EpubBundle,
            "compose" => FontPurpose::Compose,
            _ => unreachable!(),
        };
        let api = library
            .search_details_for(None, Some(Origin::Import), false, requested)
            .unwrap();
        assert_eq!(cli, serde_json::to_value(api.fonts).unwrap());
        cli
    };
    let status = |rows: &Value| {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| row["selection"]["status"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        status(&evaluate("project", false)),
        ["enabled", "enabled", "enabled", "disabled"]
    );
    assert_eq!(
        status(&evaluate("pdf-embed", false)),
        ["enabled", "disabled", "disabled", "disabled"]
    );
    assert_eq!(
        status(&evaluate("pdf-embed", true)),
        ["enabled", "enabled", "disabled", "disabled"]
    );
    for purpose in ["html-bundle", "epub-bundle"] {
        let rows = evaluate(purpose, false);
        assert_eq!(
            status(&rows),
            ["disabled", "disabled", "disabled", "disabled"]
        );
        assert_eq!(
            rows[0]["selection"]["reason"],
            "collection_bundling_unverified"
        );
    }
    assert_eq!(
        status(&evaluate("compose", false)),
        ["enabled", "disabled", "disabled", "disabled"]
    );

    let check = |whole: bool| {
        let mut options = vec![
            "license",
            "check",
            "--format",
            "pdf",
            "--font-use",
            "embedded",
        ];
        if whole {
            options.push("--whole-font");
        }
        options.push(&fonts[1].id);
        ktav_json(&state, &options)
    };
    assert_eq!(check(false)["fonts"][0]["selection"]["status"], "disabled");
    let approved = check(true);
    let approved = &approved["fonts"][0];
    assert_eq!(approved["selection"]["status"], "enabled");
    assert_eq!(approved["sha256"], fonts[1].sha256);
    assert_eq!(approved["face"], fonts[1].face);
    assert_eq!(approved["available"], true);
}

#[test]
fn adr0018_i3_a3_cli_compose_rejects_replaced_font_before_creating_output() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let path = temp.path().join("source.ttc");
    let bytes = purpose_collection();
    fs::write(&path, &bytes).unwrap();
    let library = Library::open(&state).unwrap();
    let fonts = library.imports().import(&path, &[], &[]).unwrap();
    let font = &fonts[0];
    let recipe = temp.path().join("recipe.toml");
    let classes = [
        "kanji",
        "kana",
        "fullwidth-punctuation",
        "fullwidth-symbols",
        "halfwidth-latin",
        "halfwidth-digits",
    ];
    let mut settings = "family = \"Fixture Composite\"\n".to_owned();
    for class in classes {
        settings.push_str(&format!("{class} = {{ font = \"{}\" }}\n", font.id));
    }
    fs::write(&recipe, settings).unwrap();
    let replacement = font.path.with_extension("replacement");
    fs::write(&replacement, [&bytes[..], &[0]].concat()).unwrap();
    fs::rename(replacement, &font.path).unwrap();
    let destination = temp.path().join("output");
    let output = Command::new(env!("CARGO_BIN_EXE_ktav"))
        .arg("--state-dir")
        .arg(&state)
        .arg("--json")
        .arg("compose")
        .arg(&recipe)
        .arg("--to")
        .arg(&destination)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["code"], "font_changed");
    assert!(!destination.exists());
}

#[test]
fn adr0018_i3_a3_output_uses_the_selected_bytes_and_refuses_replacements() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("purpose.ttc");
    let bytes = purpose_collection();
    fs::write(&path, &bytes).unwrap();
    let library = Library::open(&temp.path().join("state")).unwrap();
    let fonts = library.imports().import(&path, &[], &[]).unwrap();
    let first = &fonts[0];
    let restricted = &fonts[1];
    let approve = |font: &ktav_fonts::FontInfo, purpose| {
        library.prepare_output_font(&font.id, &font.sha256, font.face, purpose)
    };
    assert_eq!(
        approve(first, FontPurpose::HtmlBundle).unwrap_err().code,
        "collection_bundling_unverified"
    );
    let delivered = approve(first, FontPurpose::PdfEmbed { whole_font: true }).unwrap();
    assert_eq!(delivered.selection_basis(), None);
    assert_eq!(delivered.bytes(), bytes);
    assert_eq!(delivered.font().face, first.face);
    assert_eq!(delivered.font().sha256, first.sha256);
    let standalone = temp.path().join("single.ttf");
    fs::write(&standalone, standalone_purpose_font()).unwrap();
    let standalone = library
        .imports()
        .import(&standalone, &[], &[])
        .unwrap()
        .remove(0);
    let standalone = approve(&standalone, FontPurpose::HtmlBundle).unwrap();
    let notice = standalone.documents().next().unwrap();
    assert!(
        std::str::from_utf8(notice.bytes)
            .unwrap()
            .starts_with("Copyright Fixture Author\n\n")
    );
    assert_eq!(sha256(notice.bytes), standalone.font().licenses[0].sha256);
    assert_eq!(
        approve(restricted, FontPurpose::PdfEmbed { whole_font: false })
            .unwrap_err()
            .code,
        "embedding_no_subsetting"
    );
    assert!(approve(restricted, FontPurpose::PdfEmbed { whole_font: true }).is_ok());
    assert_eq!(
        library
            .prepare_output_font(
                &first.id,
                &first.sha256,
                restricted.face,
                FontPurpose::HtmlBundle
            )
            .unwrap_err()
            .code,
        "font_changed"
    );
    let replacement = first.path.with_extension("replacement");
    fs::write(&replacement, [&bytes[..], &[0]].concat()).unwrap();
    fs::rename(replacement, &first.path).unwrap();
    assert_eq!(
        approve(first, FontPurpose::HtmlBundle).unwrap_err().code,
        "font_changed"
    );
    // The original immutable snapshot remains the bytes cleared for this edition.
    assert_eq!(delivered.bytes(), bytes);
}

fn ktav_json(state: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_ktav"))
        .arg("--state-dir")
        .arg(state)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn collection() -> Vec<u8> {
    let verified = [
        (0, 1, utf16("Copyright Fixture Author")),
        (1, 1, utf16("Fixture Verified")),
        (2, 1, utf16("Regular")),
        (13, 1, utf16(OFL)),
        (13, 1, utf16(OFL)),
        (14, 1, utf16(URL)),
    ];
    let unreadable = [
        (1, 1, utf16("Fixture Unreadable")),
        (2, 1, utf16("Regular")),
        (13, 1, utf16("Other terms")),
        (13, 1, vec![0]),
        (14, 4, URL.as_bytes().to_vec()),
    ];
    let missing = [(1, 1, utf16("Fixture Missing")), (2, 1, utf16("Regular"))];
    build_collection(&[
        (&verified, Some(0)),
        (&unreadable, Some(2)),
        (&missing, None),
    ])
}

fn purpose_collection() -> Vec<u8> {
    let verified = permission_records();
    let missing = [(1, 1, utf16("Fixture Missing")), (2, 1, utf16("Regular"))];
    build_collection(&[
        (&verified, Some(0)),
        (&verified, Some(0x0100)),
        (&verified, Some(0x0002)),
        (&missing, Some(0)),
    ])
}

fn permission_records() -> [NameRecord; 5] {
    [
        (0, 1, utf16("Copyright Fixture Author")),
        (1, 1, utf16("Fixture Permission")),
        (2, 1, utf16("Regular")),
        (5, 1, utf16("Version 1.0")),
        (13, 1, utf16(OFL)),
    ]
}

fn standalone_purpose_font() -> Vec<u8> {
    let collection = build_collection(&[(&permission_records(), Some(0))]);
    let directory = 16;
    let mut single = collection[directory..].to_vec();
    let count = u16::from_be_bytes(single[4..6].try_into().unwrap()) as usize;
    for index in 0..count {
        let field = 12 + index * 16 + 8;
        let offset = u32::from_be_bytes(single[field..field + 4].try_into().unwrap());
        put_u32(&mut single, field, offset as usize - directory);
    }
    single
}

type NameRecord = (u16, u16, Vec<u8>);

fn build_collection(faces: &[(&[NameRecord], Option<u16>)]) -> Vec<u8> {
    let mut bytes = b"ttcf\0\x01\0\0".to_vec();
    bytes.extend((faces.len() as u32).to_be_bytes());
    bytes.resize(12 + faces.len() * 4, 0);
    for (index, &(records, fs_type)) in faces.iter().enumerate() {
        let directory = bytes.len();
        put_u32(&mut bytes, 12 + index * 4, directory);
        let mut tables = Vec::new();
        if let Some(flags) = fs_type {
            let mut os2 = vec![0; 96];
            os2[0..2].copy_from_slice(&3u16.to_be_bytes());
            os2[8..10].copy_from_slice(&u16::to_be_bytes(flags));
            tables.push((b"OS/2", os2));
        }
        tables.push((b"name", name_table(records)));
        let count = tables.len();
        bytes.extend_from_slice(&[
            0,
            1,
            0,
            0,
            0,
            count as u8,
            0,
            (16 * count) as u8,
            0,
            (count - 1) as u8,
            0,
            0,
        ]);
        bytes.resize(directory + 12 + 16 * count, 0);
        for (index, (tag, data)) in tables.into_iter().enumerate() {
            let field = directory + 12 + index * 16;
            bytes[field..field + 4].copy_from_slice(tag);
            let offset = bytes.len();
            put_u32(&mut bytes, field + 8, offset);
            put_u32(&mut bytes, field + 12, data.len());
            bytes.extend(data);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
    }
    bytes
}

fn name_table(records: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut result = Vec::new();
    for field in [0, records.len() as u16, (6 + records.len() * 12) as u16] {
        result.extend(field.to_be_bytes());
    }
    let mut storage = Vec::new();
    for (id, encoding, value) in records {
        for field in [
            3,
            *encoding,
            0x0409,
            *id,
            value.len() as u16,
            storage.len() as u16,
        ] {
            result.extend(field.to_be_bytes());
        }
        storage.extend_from_slice(value);
    }
    result.extend(storage);
    result
}

fn utf16(value: &str) -> Vec<u8> {
    value.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn put_u32(bytes: &mut [u8], offset: usize, value: usize) {
    bytes[offset..offset + 4].copy_from_slice(&(value as u32).to_be_bytes());
}
