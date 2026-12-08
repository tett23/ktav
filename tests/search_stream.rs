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
