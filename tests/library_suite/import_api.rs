use ktav_fonts::{Library, LicenseSource, tempfile};
use std::{fs, path::Path};

fn import_groups(state: &Path) -> Vec<(String, Vec<u8>)> {
    let mut records: Vec<_> = fs::read_dir(state.join("local/fonts"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.path().is_dir())
        .map(|entry| {
            (
                entry.file_name().into_string().unwrap(),
                fs::read(entry.path().join("record.json")).unwrap(),
            )
        })
        .collect();
    records.sort();
    records
}

#[test]
fn adr0042_i12_public_api_validates_metadata_before_mutation() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = temp.path().join("Local.ttf");
    fs::write(&font, include_bytes!("../fixtures/adr0047/edit.ttf")).unwrap();
    let library = Library::open(&state).unwrap();
    let initial = library.imports().import(&font, &[], &[]).unwrap();
    let id = &initial[0].id;
    let groups = import_groups(&state);
    let invalid_url = "ftp://example.com/";
    let import = library.imports().import_with_source(
        &font,
        &[LicenseSource::Text(b"New terms".to_vec())],
        &[],
        Some(invalid_url),
    );
    assert_eq!(import.unwrap_err().code, "invalid_url");
    let long = format!("https://example.com/{}", "z".repeat(2029));
    assert_eq!(
        library.set_source_url(id, Some(&long)).unwrap_err().code,
        "invalid_url"
    );
    assert_eq!(
        library
            .set_source_url("local-id", Some(invalid_url))
            .unwrap_err()
            .code,
        "not_imported",
    );
    assert_eq!(
        library.set_license_text("local-id", &[]).unwrap_err().code,
        "stdin_requires_import",
    );
    for text in [&[][..], &[255][..]] {
        let import = library.imports().import_with_source(
            &font,
            &[LicenseSource::Text(text.to_vec())],
            &[],
            Some("https://example.com/"),
        );
        assert_eq!(import.unwrap_err().code, "invalid_license_text");
        assert_eq!(
            library.set_license_text(id, text).unwrap_err().code,
            "invalid_license_text"
        );
    }
    assert_eq!(import_groups(&state), groups);
}
