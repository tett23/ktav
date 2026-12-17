use ktav_fonts::tempfile;
use ktav_fonts::{DocumentRole, Origin, imports::Imports, search, sha256};
use std::{fs, path::Path};

fn write_font(path: &Path) -> Vec<u8> {
    let names = [(1u16, "Example"), (2u16, "Regular")];
    let mut records = Vec::new();
    let mut strings = Vec::new();
    for (id, name) in names {
        let value: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for field in [3, 1, 0x0409, id, value.len() as u16, strings.len() as u16] {
            records.extend(field.to_be_bytes());
        }
        strings.extend(value);
    }

    let mut bytes = Vec::new();
    bytes.extend(0x0001_0000u32.to_be_bytes());
    for field in [1u16, 16, 0, 0] {
        bytes.extend(field.to_be_bytes());
    }
    bytes.extend(b"name");
    let table_length = (6 + records.len() + strings.len()) as u32;
    for field in [0, 28, table_length] {
        bytes.extend(field.to_be_bytes());
    }
    for field in [0, names.len() as u16, (6 + records.len()) as u16] {
        bytes.extend(field.to_be_bytes());
    }
    bytes.extend(records);
    bytes.extend(strings);
    fs::write(path, &bytes).unwrap();
    bytes
}

#[test]
fn adr0007_i1_i2_a1_import_keeps_font_and_documents_after_the_original_moves() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let store = Imports::open(&root.join("state")).unwrap();
    let font = root.join("Example.ttf");
    let bytes = write_font(&font);
    let receipt = root.join("Purchase.pdf");
    fs::write(&receipt, b"%PDF-private").unwrap();
    let notice = root.join("terms.txt");
    fs::write(&notice, b"2000 Copyright").unwrap();

    let imported = store
        .import(
            &font,
            std::slice::from_ref(&receipt),
            std::slice::from_ref(&notice),
        )
        .unwrap();
    let item = &imported[0];
    assert_eq!(item.origin, Origin::Import);
    assert_eq!(item.sha256, sha256(&bytes));
    assert_eq!(
        item.source.as_deref(),
        Some(font.canonicalize().unwrap().to_str().unwrap())
    );
    assert_eq!(fs::read(&item.path).unwrap(), bytes);
    assert!(item.license_unconfirmed);
    let original_digest = |role| {
        item.licenses
            .iter()
            .find(|document| document.role == role)
            .map(|document| (document.sha256.clone(), fs::read(&document.path).unwrap()))
            .unwrap()
    };
    assert_eq!(
        original_digest(DocumentRole::Private),
        (sha256(b"%PDF-private"), b"%PDF-private".to_vec())
    );
    assert_eq!(
        original_digest(DocumentRole::Notice),
        (sha256(b"2000 Copyright"), b"2000 Copyright".to_vec())
    );

    let again = store
        .import(
            &font,
            std::slice::from_ref(&receipt),
            std::slice::from_ref(&notice),
        )
        .unwrap();
    assert_eq!(item.id, again[0].id);
    let different_role = store
        .import(&font, &[receipt.clone(), notice.clone()], &[])
        .unwrap();
    assert_ne!(item.id, different_role[0].id);
    fs::write(&notice, b"Different terms").unwrap();
    let changed = store
        .import(
            &font,
            std::slice::from_ref(&receipt),
            std::slice::from_ref(&notice),
        )
        .unwrap();
    assert_ne!(item.id, changed[0].id);

    let relocated = root.join("moved.ttf");
    fs::rename(&font, &relocated).unwrap();
    fs::remove_file(&receipt).unwrap();
    fs::remove_file(&notice).unwrap();
    let reopened = Imports::open(&root.join("state")).unwrap();
    let items = reopened.fonts().unwrap();
    assert!(
        search(&items, Some("Example"), Some(Origin::Local))
            .into_iter()
            .any(|font| font.id == item.id)
    );
    reopened
        .copy(&item.id, &root.join("project"), true)
        .unwrap();
    assert_eq!(fs::read(root.join("project/Example.ttf")).unwrap(), bytes);
    assert_eq!(fs::read(&relocated).unwrap(), bytes);
}

#[test]
fn adr0007_i3_local_copy_excludes_contracts_and_standard_copy_uses_notices() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let store = Imports::open(&root.join("state")).unwrap();
    let font = root.join("Example.ttf");
    write_font(&font);
    let receipt = root.join("Purchase.pdf");
    fs::write(&receipt, b"private").unwrap();
    let public = root.join("NOTICE.txt");
    fs::write(&public, b"public").unwrap();

    let without = store.import(&font, &[], &[]).unwrap()[0].id.clone();
    let private = store.set_license(&without, &receipt).unwrap();
    assert_ne!(without, private.id);
    assert!(store.font(&without).unwrap().licenses.is_empty());
    fs::remove_file(&receipt).unwrap();
    assert_eq!(fs::read(&private.licenses[0].path).unwrap(), b"private");

    let added = store
        .import(&font, &[private.licenses[0].path.clone()], &[public])
        .unwrap();
    for id in [&without, &private.id, &added[0].id] {
        let destination = root.join("private-copy").join(id.replace(':', "-"));
        assert_eq!(store.copy(id, &destination, true).unwrap().saved.len(), 1);
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
    }

    let published = root.join("public-copy");
    assert!(store.copy(&private.id, &published, false).is_err());
    assert!(!published.exists());
    let result = store.copy(&added[0].id, &published, false).unwrap();
    assert_eq!(result.saved.len(), 2);
    assert_eq!(
        fs::read(published.join("LICENSE-NOTICE.txt")).unwrap(),
        b"public"
    );
    assert!(!published.join("Purchase.pdf").exists());
    assert!(!published.join("LICENSE-Purchase.pdf").exists());
}

#[test]
fn adr0007_a2_missing_document_and_incomplete_group_never_publish() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let state = root.join("state");
    let store = Imports::open(&state).unwrap();
    let font = root.join("Example.ttf");
    write_font(&font);
    let missing = root.join("missing-contract.pdf");
    let error = store.import(&font, &[missing], &[]).unwrap_err();
    assert!(error.message.contains("missing-contract.pdf"));

    // Simulate an interrupted process before the atomic publication step.
    let partial = state.join("local/fonts/.tmp-interrupted");
    fs::create_dir(&partial).unwrap();
    fs::write(partial.join("Example.ttf"), b"incomplete").unwrap();
    assert!(store.fonts().unwrap().is_empty());
}
