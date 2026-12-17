use ktav_fonts::tempfile;
use ktav_fonts::{
    DocumentRole, Error, FontPurpose, Library, LicenseKind, Origin,
    catalog::{
        ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
        install,
    },
    sha256,
};
use std::{collections::BTreeMap, ops::Range, path::Path};

fn font_bytes(family: &str) -> Vec<u8> {
    let name: Vec<_> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let style: Vec<_> = "Regular"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let mut font = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    font.extend(b"name");
    for word in [0, 28, (30 + name.len() + style.len()) as u32] {
        font.extend(word.to_be_bytes());
    }
    for word in [
        0u16,
        2,
        30,
        3,
        1,
        0x0409,
        1,
        name.len() as u16,
        0,
        3,
        1,
        0x0409,
        2,
        style.len() as u16,
        name.len() as u16,
    ] {
        font.extend(word.to_be_bytes());
    }
    font.extend(name);
    font.extend(style);
    font
}

fn make_catalog(root: &Path, bad_text: bool) -> Library {
    let license = if bad_text {
        vec![0xff]
    } else {
        b"Terms\nCopyright".to_vec()
    };
    let mut archives = BTreeMap::new();
    let files = [
        ("first", font_bytes("Paging First")),
        ("second", font_bytes("Unrelated Other")),
        ("third", font_bytes("Paging Third")),
        ("license", license),
    ];
    for (key, bytes) in &files {
        archives.insert(
            (*key).into(),
            InputArchive {
                source: "fixture".into(),
                release: "1".into(),
                url: format!("https://test.invalid/{key}"),
                sha256: sha256(bytes),
                format: ArchiveFormat::Raw,
            },
        );
    }
    let fonts = ["first", "second", "third"]
        .into_iter()
        .map(|key| InputFont {
            file: InputFile {
                archive: key.into(),
                path: format!("{key}.ttf"),
            },
            license_kind: LicenseKind::Ofl11,
            documents: vec![InputDocument {
                file: InputFile {
                    archive: "license".into(),
                    path: "OFL.txt".into(),
                },
                role: DocumentRole::License,
            }],
        })
        .collect();
    let archive = root.join("catalog.zip");
    let snapshot = build_with(
        &Inputs {
            version: "1".into(),
            archives,
            fonts,
        },
        &archive,
        |url| {
            Ok(files
                .iter()
                .find(|(key, _)| url.ends_with(key))
                .unwrap()
                .1
                .clone())
        },
    )
    .unwrap();
    let state = root.join("state");
    install(&state, "1", &archive, &snapshot.sha256).unwrap();
    Library::open(&state).unwrap()
}

#[test]
fn adr0027_i1_a1_pages_preserve_filtered_catalog_order() {
    let root = tempfile::tempdir().unwrap();
    let library = make_catalog(root.path(), false);
    let origin = Some(Origin::Catalog);
    let purpose = FontPurpose::Print;
    let full = library
        .search_details_for(Some(" PaGING "), origin, true, purpose)
        .unwrap();
    let page = |range: Range<usize>| {
        let mut rows = Vec::new();
        let diagnostics = library
            .visit_search_for(Some(" PaGING "), origin, true, purpose, range, |row| {
                rows.push(serde_json::to_value(row)?);
                Ok(())
            })
            .unwrap();
        assert!(diagnostics.is_empty());
        rows
    };
    assert_eq!(full.fonts.len(), 2);
    assert_eq!(
        [page(0..1), page(1..9)].concat(),
        serde_json::to_value(&full.fonts)
            .unwrap()
            .as_array()
            .unwrap()
            .as_slice()
    );
    assert!(page(1..1).is_empty());
    assert!(page(20..22).is_empty());
    let reversed = Range { start: 5, end: 2 };
    let error = library
        .visit_search_for(None, origin, false, purpose, reversed, |_| unreachable!())
        .unwrap_err();
    assert_eq!(error.code, "invalid_search_range");

    let local = root.path().join("local.ttf");
    let imported = root.path().join("imported.ttf");
    std::fs::write(&local, font_bytes("Paging Local")).unwrap();
    std::fs::write(&imported, font_bytes("Paging Import")).unwrap();
    library.local().register(&local).unwrap();
    library.imports().import(&imported, &[], &[]).unwrap();
    let mut origins = Vec::new();
    library
        .visit_search_for(Some("Paging"), None, false, purpose, 1..4, |row| {
            origins.push(row.font.origin);
            Ok(())
        })
        .unwrap();
    assert_eq!(origins, [Origin::Catalog, Origin::Local, Origin::Import]);
}

#[test]
fn adr0027_i2_selected_rows_precede_later_sources_and_unused_licenses() {
    let root = tempfile::tempdir().unwrap();
    let library = make_catalog(root.path(), true);
    let imports = root.path().join("state/local/fonts");
    std::fs::create_dir(imports.join(format!("import-{}", "0".repeat(64)))).unwrap();
    let purpose = FontPurpose::Project;
    let mut seen = Vec::new();
    let diagnostics = library
        .visit_search_for(None, None, false, purpose, 0..1, |row| {
            seen.push(row.font.origin);
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, [Origin::Catalog]);
    assert!(diagnostics.is_empty());
    assert!(
        library
            .visit_search_for(None, None, false, purpose, 3..4, |_| unreachable!())
            .is_err()
    );
    let error = library
        .visit_search_for(None, None, false, purpose, 0..1, |_| {
            Err(Error::new("stop", "visitor stopped"))
        })
        .unwrap_err();
    assert_eq!(error.code, "stop");
    library
        .visit_search_for(
            None,
            Some(Origin::Catalog),
            true,
            purpose,
            3..4,
            |_| unreachable!(),
        )
        .unwrap();
    let error = library
        .visit_search_for(
            None,
            Some(Origin::Catalog),
            true,
            purpose,
            0..1,
            |_| unreachable!(),
        )
        .unwrap_err();
    assert_eq!(error.code, "license_text_unreadable");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0073_i3_visit_search_for_rebuilds_missing_search_index() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let library = make_catalog(root.path(), false);
    let state_dir = root.path().join("state");
    let catalog_dir = state_dir.join("catalog");
    let index_path = catalog_dir.join("search-index.v2");

    // Remove search-index.v2 and verify fallback rebuilds it.
    fs::remove_file(&index_path).unwrap();
    assert!(!index_path.exists());

    let mut first_families = Vec::new();
    library
        .visit_search_for(
            Some("Paging"),
            Some(Origin::Catalog),
            false,
            FontPurpose::Project,
            0..2,
            |row| {
                first_families.push(row.font.family);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(first_families.len(), 2);
    assert!(
        index_path.is_file(),
        "visit_search_for fallback should rebuild search-index.v2"
    );

    // Subsequent search uses the rebuilt index and returns identical results.
    let mut second_families = Vec::new();
    library
        .visit_search_for(
            Some("Paging"),
            Some(Origin::Catalog),
            false,
            FontPurpose::Project,
            0..2,
            |row| {
                second_families.push(row.font.family);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(second_families, first_families);

    // When catalog dir is read-only, missing search-index.v2 does not fail search.
    fs::remove_file(&index_path).unwrap();
    let original_perms = fs::metadata(&catalog_dir).unwrap().permissions();
    let mut readonly_perms = original_perms.clone();
    readonly_perms.set_mode(0o555);
    fs::set_permissions(&catalog_dir, readonly_perms).unwrap();

    let mut readonly_families = Vec::new();
    let result = library.visit_search_for(
        Some("Paging"),
        Some(Origin::Catalog),
        false,
        FontPurpose::Project,
        0..2,
        |row| {
            readonly_families.push(row.font.family);
            Ok(())
        },
    );
    fs::set_permissions(&catalog_dir, original_perms).unwrap();

    result.unwrap();
    assert_eq!(readonly_families, first_families);
    assert!(!index_path.exists());

    // Empty state_dir without current.zip succeeds without creating search-index.v2.
    let empty_root = tempfile::tempdir().unwrap();
    let empty_lib = Library::open(empty_root.path()).unwrap();
    empty_lib
        .visit_search_for(
            None,
            Some(Origin::Catalog),
            false,
            FontPurpose::Project,
            0..10,
            |_| unreachable!(),
        )
        .unwrap();
    assert!(!empty_root.path().join("catalog/search-index.v2").exists());
}
