use ktav_fonts::tempfile;
use ktav_fonts::{
    CopyItem, DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin, copy_files, read_faces,
    search, sha256,
};
use std::{ffi::OsStr, fs, path::PathBuf};

fn fixture(id: &str, family: &str, origin: Origin) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin,
        family: family.into(),
        style: "Regular".into(),
        version: Some("1.0".into()),
        source: Some("Fixture".into()),
        source_url: None,
        path: PathBuf::from("Fixture.ttf"),
        face: 0,
        sha256: sha256(b"font bytes"),
        licenses: vec![LicenseDocument {
            path: PathBuf::from("OFL.txt"),
            sha256: sha256(b"license bytes"),
            role: DocumentRole::License,
        }],
        license_kind: Some(LicenseKind::Ofl11),
        license_unconfirmed: false,
        available: true,
    }
}

#[test]
fn adr0001_i1_public_search_handles_zero_one_and_many_matches() {
    let fonts = [
        fixture("serif", "Example Serif", Origin::Catalog),
        fixture("sans", "Example Sans", Origin::Catalog),
        fixture("local", "Example Mono", Origin::Local),
        fixture("import", "Example Display", Origin::Import),
    ];
    let ids = |query, origin| {
        search(&fonts, query, origin)
            .into_iter()
            .map(|font| font.id.as_str())
            .collect::<Vec<_>>()
    };
    assert!(ids(Some("missing"), None).is_empty());
    assert_eq!(ids(Some("SERIF"), None), ["serif"]);
    assert_eq!(
        ids(Some("example"), Some(Origin::Catalog)),
        ["serif", "sans"]
    );
    assert_eq!(
        ids(Some("example"), Some(Origin::Local)),
        ["local", "import"]
    );
}

#[test]
fn adr0001_i2_a1_public_api_searches_and_copies_without_an_app() {
    let fonts = [fixture("serif", "Example Serif", Origin::Catalog)];
    let font = search(&fonts, Some("serif"), None)[0];
    let project = tempfile::tempdir().unwrap();
    let items = [
        CopyItem {
            name: font.path.file_name().unwrap(),
            bytes: b"font bytes",
        },
        CopyItem {
            name: font.licenses[0].path.file_name().unwrap(),
            bytes: b"license bytes",
        },
    ];
    let copied = copy_files(project.path(), &items).unwrap();
    assert_eq!(copied.saved.len(), 2);
    assert!(copied.reused.is_empty());
    assert_eq!(
        fs::read(project.path().join("Fixture.ttf")).unwrap(),
        b"font bytes"
    );
    assert_eq!(
        fs::read(project.path().join("OFL.txt")).unwrap(),
        b"license bytes"
    );

    let copied = copy_files(project.path(), &items).unwrap();
    assert!(copied.saved.is_empty());
    assert_eq!(copied.reused.len(), 2);
}

#[test]
fn adr0001_a1_structured_conflict_preserves_the_destination() {
    let project = tempfile::tempdir().unwrap();
    let existing_license = project.path().join("LICENSE.txt");
    fs::write(&existing_license, b"original").unwrap();
    let result = copy_files(
        project.path(),
        &[
            CopyItem {
                name: OsStr::new("Fixture.ttf"),
                bytes: b"font",
            },
            CopyItem {
                name: OsStr::new("LICENSE.txt"),
                bytes: b"other license",
            },
        ],
    );
    let error = result.unwrap_err();
    assert_eq!(error.code, "conflict");
    assert!(
        serde_json::to_value(&error)
            .unwrap()
            .get("message")
            .is_some()
    );
    assert!(!project.path().join("Fixture.ttf").exists());
    assert_eq!(fs::read(existing_license).unwrap(), b"original");
}

fn append_face(font: &mut Vec<u8>, family: &str) {
    let mut name_table = vec![0, 0, 0, 3, 0, 42];
    let mut strings = Vec::new();
    for (id, name) in [(1u16, family), (2, "Regular"), (5, "Version 1.0")] {
        let offset = strings.len() as u16;
        strings.extend(name.encode_utf16().flat_map(u16::to_be_bytes));
        let length = strings.len() as u16 - offset;
        for value in [3u16, 1, 0x0409, id, length, offset] {
            name_table.extend(value.to_be_bytes());
        }
    }
    name_table.extend(strings);

    let table_offset = (font.len() as u32) + 28;
    font.extend([0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0]);
    font.extend(b"name");
    font.extend([0; 4]);
    font.extend(table_offset.to_be_bytes());
    font.extend((name_table.len() as u32).to_be_bytes());
    font.extend(name_table);
}

#[test]
fn adr0001_a1_reads_all_faces_from_a_font_collection() {
    let mut collection = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
    collection.extend(20u32.to_be_bytes());
    collection.extend([0; 4]);
    append_face(&mut collection, "First Face");
    let second_offset = collection.len() as u32;
    collection[16..20].copy_from_slice(&second_offset.to_be_bytes());
    append_face(&mut collection, "Second Face");

    let faces = read_faces(&collection).unwrap();
    assert_eq!(faces.len(), 2);
    assert_eq!(faces[0].family, "First Face");
    assert_eq!(faces[1].family, "Second Face");
    assert_eq!(faces[1].face, 1);
    assert_eq!(faces[1].style, "Regular");
    assert_eq!(faces[1].version.as_deref(), Some("Version 1.0"));

    collection.truncate(second_offset as usize);
    assert_eq!(read_faces(&collection).unwrap_err().code, "invalid_font");
}
