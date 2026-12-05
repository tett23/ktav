use ktav_fonts::{Library, Origin, sha256};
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
        assert_eq!(detail, cli[face]);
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
    let mut bytes = b"ttcf\0\x01\0\0\0\0\0\x03".to_vec();
    bytes.resize(24, 0);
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
    for (index, (records, fs_type)) in [
        (&verified[..], Some(0)),
        (&unreadable[..], Some(2)),
        (&missing[..], None),
    ]
    .into_iter()
    .enumerate()
    {
        let directory = bytes.len();
        put_u32(&mut bytes, 12 + index * 4, directory);
        let mut tables = Vec::new();
        if let Some(flags) = fs_type {
            let mut os2 = vec![0; 78];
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
