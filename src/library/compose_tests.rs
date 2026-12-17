use super::*;
use crate::catalog::{
    self, ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs,
};
use crate::zip::{ZipWriter, write::FileOptions};
use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
};

const FONT: &[u8] = include_bytes!("../../tests/fixtures/adr0047/edit.ttf");
const LICENSE: &[u8] = b"Copyright Test Authors. MIT permission notice for this fixture.";

fn catalog_fixture(state: &Path) -> FontInfo {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in [("Font.ttf", FONT), ("LICENSE.txt", LICENSE)] {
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
        fonts: vec![InputFont {
            file: file("Font.ttf"),
            license_kind: LicenseKind::Mit,
            documents: vec![InputDocument {
                file: file("LICENSE.txt"),
                role: DocumentRole::License,
            }],
        }],
    };
    let snapshot =
        catalog::build_with(
            &inputs,
            &state.join("snapshot.zip"),
            |_| Ok(archive.clone()),
        )
        .unwrap();
    catalog::install(state, "1", &snapshot.path, &snapshot.sha256).unwrap();
    Catalog::open(state).unwrap().fonts()[0].clone()
}

fn recipe(font: &FontInfo) -> Recipe {
    let mut text = String::from("family = \"ADR 0065 Fixture\"\n");
    for class in [
        "kanji",
        "kana",
        "fullwidth-punctuation",
        "fullwidth-symbols",
        "halfwidth-latin",
        "halfwidth-digits",
    ] {
        use std::fmt::Write as _;
        writeln!(text, "{class} = {{ font = \"{}\" }}", font.id).unwrap();
    }
    Recipe::parse(&text).unwrap()
}

#[test]
fn adr0065_i1_hashes_managed_input_bytes_once_through_export() {
    let state = crate::tempfile::tempdir().unwrap();
    let font = catalog_fixture(state.path());
    let library = Library::open(state.path()).unwrap();
    let recipe = recipe(&font);
    let (exported, counts) = crate::sha256_test_observer::count(&[FONT, LICENSE], || {
        library.compose(&recipe, &state.path().join("composite"))
    });
    let exported = exported.unwrap();
    assert!(exported.font.as_ref().unwrap().is_file());
    assert_eq!(counts, [1, 1]);
}

#[test]
fn adr0065_i2_public_export_still_checks_raw_document_bytes() {
    let state = crate::tempfile::tempdir().unwrap();
    let font = catalog_fixture(state.path());
    let recipe = recipe(&font);
    let document = SourceDocument {
        path: &font.licenses[0].path,
        bytes: b"changed",
    };
    let sources = [Source {
        font: &font,
        bytes: FONT,
        documents: &[document],
        reserved_font_names: None,
    }];
    let destination = state.path().join("invalid");
    let error = compose_ttf::export(&recipe, &sources, &[], &destination).unwrap_err();
    assert_eq!(error.code, "license_document_changed");
    assert!(!destination.exists());
}

#[test]
fn adr0065_i3_managed_export_matches_the_public_export() {
    let state = crate::tempfile::tempdir().unwrap();
    let font = catalog_fixture(state.path());
    let library = Library::open(state.path()).unwrap();
    let recipe = recipe(&font);
    let destination = state.path().join("managed");
    library.compose(&recipe, &destination).unwrap();

    let mut file_contents = BTreeMap::new();
    for directory in [destination.clone(), destination.join("notices")] {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                file_contents.insert(
                    path.strip_prefix(&destination).unwrap().to_path_buf(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let documents = [SourceDocument {
        path: &font.licenses[0].path,
        bytes: LICENSE,
    }];
    let sources = [Source {
        font: &font,
        bytes: FONT,
        documents: &documents,
        reserved_font_names: None,
    }];
    let allocations = compose_ttf::allocate(&recipe, &sources).unwrap();
    let raw = state.path().join("raw");
    compose_ttf::export(&recipe, &sources, &allocations, &raw).unwrap();
    assert!(!file_contents.is_empty());
    for (name, bytes) in file_contents {
        assert_eq!(
            fs::read(raw.join(&name)).unwrap(),
            bytes,
            "{}",
            name.display()
        );
    }
}

#[test]
fn adr0065_i2_managed_export_rejects_corrupted_catalog_members() {
    let state = crate::tempfile::tempdir().unwrap();
    let font = catalog_fixture(state.path());
    let library = Library::open(state.path()).unwrap();
    let current = state.path().join("catalog/current.zip");
    let pristine = fs::read(&current).unwrap();
    for corrupt in [&font.path, &font.licenses[0].path] {
        let mut archive = crate::zip::ZipArchive::new(Cursor::new(&pristine)).unwrap();
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).unwrap();
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut bytes).unwrap();
            if Path::new(file.name()) == corrupt {
                bytes[0] ^= 1;
            }
            zip.start_file(file.name(), FileOptions::default()).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        fs::write(&current, zip.finish().unwrap().into_inner()).unwrap();
        let destination = state.path().join("corrupted");
        let error = library.compose(&recipe(&font), &destination).unwrap_err();
        assert_eq!(error.code, "hash_mismatch");
        assert_eq!(error.font_id, Some(font.id.clone()));
        assert!(!destination.exists());
    }
}

#[test]
fn adr0065_i2_managed_export_rechecks_local_bytes_before_license_decisions() {
    let state = crate::tempfile::tempdir().unwrap();
    let path = state.path().join("Font.ttf");
    fs::write(&path, FONT).unwrap();
    let library = Library::open(state.path()).unwrap();
    let font = library.imports().import(&path, &[], &[]).unwrap().remove(0);
    let recipe = recipe(&font);
    let destination = state.path().join("refused");

    let error = library.compose(&recipe, &destination).unwrap_err();
    assert_eq!(error.code, "font_license_unverified");
    assert!(
        error
            .message
            .contains("does not have verified embedded terms")
    );
    assert!(!destination.exists());

    let replacement = font.path.with_extension("replacement");
    let mut bytes = FONT.to_vec();
    bytes.push(0);
    fs::write(&replacement, bytes).unwrap();
    fs::rename(replacement, &font.path).unwrap();
    let error = library.compose(&recipe, &destination).unwrap_err();
    assert_eq!(error.code, "font_changed");
    assert!(!destination.exists());
}
