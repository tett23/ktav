use ktav_fonts::tempfile;
use ktav_fonts::{Origin, local::LocalStore, search, sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn be16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend(value.to_be_bytes());
}

fn be32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend(value.to_be_bytes());
}

// The reference manager reads metadata only. Build an sfnt with just a name table.
fn name_table(family: &str) -> Vec<u8> {
    let mut table = Vec::new();
    let labels = [(1, family), (2, "Regular"), (5, "Version 1.0")];
    be16(&mut table, 0);
    be16(&mut table, labels.len() as u16);
    be16(&mut table, 6 + 12 * labels.len() as u16);
    let mut strings = Vec::new();
    for (id, value) in labels {
        let value: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for field in [3, 1, 0x0409, id, value.len() as u16, strings.len() as u16] {
            be16(&mut table, field);
        }
        strings.extend(value);
    }
    table.extend(strings);
    table
}

fn font_bytes(family: &str, start: u32) -> Vec<u8> {
    let name = name_table(family);
    let mut font = Vec::new();
    be32(&mut font, 0x0001_0000);
    for field in [1, 16, 0, 0] {
        be16(&mut font, field);
    }
    font.extend(b"name");
    for field in [0, start + 28, name.len() as u32] {
        be32(&mut font, field);
    }
    font.extend(name);
    font
}

fn write_font(dir: &Path, file: &str, family: &str) -> PathBuf {
    let path = dir.join(file);
    fs::write(&path, font_bytes(family, 0)).unwrap();
    path
}

fn collection_fixture() -> Vec<u8> {
    let start = 20;
    let first = font_bytes("First", start);
    let second_start = start + first.len() as u32;
    let mut ttc = b"ttcf".to_vec();
    for field in [0x0001_0000, 2, start, second_start] {
        be32(&mut ttc, field);
    }
    ttc.extend(first);
    ttc.extend(font_bytes("Second", second_start));
    ttc
}

#[test]
fn adr0002_i1_a1_register_rescan_and_unregister_preserve_sources() {
    let temporary = tempfile::tempdir().unwrap();
    let state = temporary.path().join("state");
    let library = temporary.path().join("fonts");
    let nested = library.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let first = LocalStore::open(&state).unwrap();
    let second = LocalStore::open(&state).unwrap();
    let registration = first.register(&library).unwrap();
    assert!(second.fonts().unwrap().is_empty());

    let regular = write_font(&nested, "regular.ttf", "Example");
    let unicode = write_font(temporary.path(), "日本語.otf", "外部");
    let collection = nested.join("collection.ttc");
    let collection_bytes = collection_fixture();
    fs::write(&collection, &collection_bytes).unwrap();
    let standalone = second.register(&unicode).unwrap();
    first.rescan(Some(&registration.id)).unwrap();
    assert_eq!(second.registrations().unwrap().len(), 2);

    let fonts = second.fonts().unwrap();
    let matches = search(&fonts, Some("Example"), Some(Origin::Local));
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path, regular.canonicalize().unwrap());
    assert_eq!(matches[0].sha256, sha256(&fs::read(&regular).unwrap()));
    let mut collection_faces: Vec<_> = fonts
        .iter()
        .filter(|font| font.path == collection.canonicalize().unwrap())
        .map(|font| (font.face, font.family.as_str()))
        .collect();
    collection_faces.sort_unstable();
    assert_eq!(collection_faces, [(0, "First"), (1, "Second")]);

    second.unregister(&standalone.id).unwrap();
    assert_eq!(first.fonts().unwrap().len(), 3);
    first.rescan(None).unwrap();
    second.unregister(&registration.id).unwrap();
    assert!(first.fonts().unwrap().is_empty());
    assert_eq!(fs::read(&regular).unwrap(), font_bytes("Example", 0));
    assert_eq!(fs::read(&unicode).unwrap(), font_bytes("外部", 0));
    assert_eq!(fs::read(&collection).unwrap(), collection_bytes);
}

#[test]
fn adr0002_i2_catalog_and_local_search_results_keep_origin() {
    let temporary = tempfile::tempdir().unwrap();
    let store = LocalStore::open(&temporary.path().join("state")).unwrap();
    let font = write_font(temporary.path(), "example.ttf", "Shared name");
    store.register(&font).unwrap();
    let local = store.fonts().unwrap().remove(0);
    let mut catalog = local.clone();
    catalog.origin = Origin::Catalog;
    catalog.id = "test-catalog-id".into();
    let fonts = [local, catalog];
    let matches = search(&fonts, Some("Shared name"), None);
    assert_eq!(matches.len(), 2);
    assert_ne!(matches[0].origin, matches[1].origin);
    assert_ne!(matches[0].id, matches[1].id);
}

#[test]
fn adr0002_i3_i4_modified_or_missing_sources_leave_destination_untouched() {
    let temporary = tempfile::tempdir().unwrap();
    let store = LocalStore::open(&temporary.path().join("state")).unwrap();
    let font_path = write_font(temporary.path(), "example.ttf", "Example");
    let registration = store.register(&font_path).unwrap();
    let id = store.fonts().unwrap()[0].id.clone();
    let license = temporary.path().join("OFL.txt");
    fs::write(&license, b"Original terms").unwrap();
    let destination = temporary.path().join("project");
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("keep"), b"untouched").unwrap();

    assert!(store.font(&id).unwrap().license_unconfirmed);
    assert!(store.copy(&id, &destination).is_err());
    store.set_license(&id, &license).unwrap();
    assert!(!store.font(&id).unwrap().license_unconfirmed);

    fs::write(&license, b"Different terms").unwrap();
    assert!(store.font(&id).unwrap().license_unconfirmed);
    assert!(store.copy(&id, &destination).is_err());
    store.set_license(&id, &license).unwrap();
    fs::write(&font_path, font_bytes("Replacement", 0)).unwrap();
    assert!(store.font(&id).unwrap().license_unconfirmed);
    assert!(store.copy(&id, &destination).is_err());

    fs::remove_file(&font_path).unwrap();
    store.rescan(Some(&registration.id)).unwrap();
    assert!(!store.font(&id).unwrap().available);
    assert!(store.copy(&id, &destination).is_err());
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
    assert_eq!(fs::read(destination.join("keep")).unwrap(), b"untouched");
}

#[test]
fn adr0002_a2_copy_writes_both_files_and_reuses_identical_bytes() {
    let temporary = tempfile::tempdir().unwrap();
    let store = LocalStore::open(&temporary.path().join("state")).unwrap();
    let font_path = write_font(temporary.path(), "example.ttf", "Example");
    let license = temporary.path().join("OFL.txt");
    fs::write(&license, b"Original terms").unwrap();
    store.register(&font_path).unwrap();
    let id = store.fonts().unwrap()[0].id.clone();
    store.set_license(&id, &license).unwrap();

    for kind in ["project", "shared-library"] {
        let destination = temporary.path().join(kind).join("fonts");
        let copied = store.copy(&id, &destination).unwrap();
        assert_eq!(copied.saved.len(), 2);
        assert!(copied.reused.is_empty());
        assert_eq!(
            fs::read(destination.join("example.ttf")).unwrap(),
            fs::read(&font_path).unwrap()
        );
        let notice = copied
            .saved
            .iter()
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("LICENSE")
            })
            .unwrap();
        assert_eq!(fs::read(notice).unwrap(), b"Original terms");

        let copied = store.copy(&id, &destination).unwrap();
        assert_eq!(copied.reused.len(), 2);
        assert!(copied.saved.is_empty());

        fs::remove_file(destination.join("example.ttf")).unwrap();
        fs::write(notice, b"Other license").unwrap();
        assert!(store.copy(&id, &destination).is_err());
        assert!(!destination.join("example.ttf").exists());
        assert_eq!(fs::read(notice).unwrap(), b"Other license");
    }
}
