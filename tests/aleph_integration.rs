use ktav_fonts::tempfile;
use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    matching::{Match, resolve, verified_license},
    sha256,
};
use std::{fs, path::Path};

fn record(id: &str, version: &str, font: &[u8], documents: &[&[u8]]) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin: Origin::Catalog,
        family: "Same Family".into(),
        style: "Regular".into(),
        version: Some(version.into()),
        source: Some("Test source".into()),
        source_url: None,
        path: "catalog/Test.ttf".into(),
        face: 0,
        sha256: sha256(font),
        licenses: documents
            .iter()
            .enumerate()
            .map(|(position, document)| LicenseDocument {
                path: format!("catalog/document-{position}.txt").into(),
                sha256: sha256(document),
                role: if position == 0 {
                    DocumentRole::License
                } else {
                    DocumentRole::Notice
                },
            })
            .collect(),
        license_kind: Some(LicenseKind::Ofl11),
        license_unconfirmed: false,
        available: true,
    }
}

fn example_files(root: &Path) -> (FontInfo, FontInfo) {
    let license = root.join("Local-LICENSE.txt");
    let notice = root.join("Local-NOTICE.txt");
    let font_path = root.join("Local.ttf");
    fs::write(&license, b"Original terms").unwrap();
    fs::write(&notice, b"Copyright notice").unwrap();
    fs::write(&font_path, b"Font bytes").unwrap();
    let catalog = record(
        "catalog-id",
        "4",
        b"Font bytes",
        &[b"Original terms", b"Copyright notice"],
    );
    let mut imported = catalog.clone();
    imported.id = "import-id".into();
    imported.origin = Origin::Import;
    imported.source = Some("Original absolute path".into());
    imported.path = font_path;
    imported.license_kind = None;
    imported.license_unconfirmed = true;
    imported.licenses[0].path = license;
    imported.licenses[0].role = DocumentRole::Private;
    imported.licenses[1].path = notice;
    imported.licenses[1].role = DocumentRole::Notice;
    (catalog, imported)
}

#[test]
fn adr0008_i2_a2_exact_documents_resolve_only_the_matching_edition() {
    let temporary = tempfile::tempdir().unwrap();
    let font = temporary.path().join("Different project basename.ttf");
    fs::write(&font, b"Same bytes").unwrap();
    let document = temporary.path().join("Project license.txt");
    fs::write(&document, b"Edition two terms").unwrap();
    let candidates = [
        record("edition-1", "1", b"Same bytes", &[b"Edition one terms"]),
        record("edition-2", "2", b"Same bytes", &[b"Edition two terms"]),
        record("edition-3", "3", b"Other bytes", &[b"Edition two terms"]),
    ];

    let Match::Ambiguous(matches) = resolve(&font, None, &[], &candidates).unwrap() else {
        panic!("Identical names and font bytes must not identify an edition");
    };
    assert_eq!(matches.len(), 2);
    let Match::Matched(matched) =
        resolve(&font, None, std::slice::from_ref(&document), &candidates).unwrap()
    else {
        panic!("Exact file and document must identify edition 2");
    };
    assert_eq!(matched.id, candidates[1].id);
    assert_eq!(matched.version, candidates[1].version);

    fs::write(&document, b"Unregistered license").unwrap();
    assert_eq!(
        resolve(&font, Some(0), &[document], &candidates).unwrap(),
        Match::Unregistered
    );
    fs::write(&font, b"Not catalogued").unwrap();
    assert_eq!(
        resolve(&font, None, &[], &candidates).unwrap(),
        Match::Unregistered
    );
}

#[test]
fn adr0008_i2_a2_a_collection_requires_a_face_when_it_would_be_ambiguous() {
    let temporary = tempfile::tempdir().unwrap();
    let font = temporary.path().join("Collection.ttc");
    fs::write(&font, b"Same collection").unwrap();
    let first = record("first", "1", b"Same collection", &[b"Terms"]);
    let mut second = first.clone();
    second.id = "second".into();
    second.face = 1;
    let candidates = [first, second];
    assert!(matches!(
        resolve(&font, None, &[], &candidates).unwrap(),
        Match::Ambiguous(_)
    ));
    let Match::Matched(font) = resolve(&font, Some(1), &[], &candidates).unwrap() else {
        panic!("Face one is uniquely registered");
    };
    assert_eq!(font.face, 1);
    assert_eq!(font.id, "second");
}

#[test]
fn adr0008_i2_a2_an_import_can_be_identified_by_its_exact_public_documents() {
    let temporary = tempfile::tempdir().unwrap();
    let (catalog, imported) = example_files(temporary.path());
    let public = imported.licenses[1].path.clone();
    let mut reference_only = imported.clone();
    reference_only.id = "local-id".into();
    reference_only.origin = Origin::Local;
    let Match::Matched(matched) = resolve(
        &imported.path,
        Some(imported.face),
        &[public],
        &[catalog, imported.clone(), reference_only],
    )
    .unwrap() else {
        panic!("The matching public document identifies the imported font");
    };
    assert_eq!(matched.id, imported.id);
}

#[test]
fn adr0008_i2_a2_verified_license_keeps_local_identity_and_actual_paths() {
    let temporary = tempfile::tempdir().unwrap();
    let (catalog, imported) = example_files(temporary.path());
    let verified = verified_license(&imported, std::slice::from_ref(&catalog)).unwrap();
    assert_eq!(verified.id, imported.id);
    assert_eq!(verified.path, imported.path);
    assert_eq!(verified.source, imported.source);
    assert_eq!(verified.license_kind, Some(LicenseKind::Ofl11));
    assert!(!verified.license_unconfirmed);
    assert_eq!(verified.licenses[0].path, imported.licenses[0].path);
    assert_eq!(verified.licenses[0].role, DocumentRole::License);
    assert_eq!(verified.licenses[1].path, imported.licenses[1].path);
    assert_eq!(verified.licenses[1].role, DocumentRole::Notice);

    let mut altered_version = catalog.clone();
    altered_version.id = "other-catalog-id".into();
    altered_version.version = Some("5".into());
    altered_version.license_kind = Some(LicenseKind::Mit);
    assert!(verified_license(&imported, &[catalog.clone(), altered_version]).is_none());

    let mut missing = imported.clone();
    missing.licenses.pop();
    assert!(verified_license(&missing, std::slice::from_ref(&catalog)).is_none());

    fs::write(&imported.licenses[1].path, b"Notice replaced").unwrap();
    assert!(verified_license(&imported, std::slice::from_ref(&catalog)).is_none());
    fs::write(&imported.licenses[1].path, b"Copyright notice").unwrap();
    fs::write(&imported.path, b"Different font").unwrap();
    assert!(verified_license(&imported, &[catalog]).is_none());
}

#[test]
fn adr0008_i2_a2_unreviewed_or_missing_catalog_evidence_cannot_verify_a_license() {
    let temporary = tempfile::tempdir().unwrap();
    let (catalog, imported) = example_files(temporary.path());
    let mut unreviewed = catalog.clone();
    unreviewed.license_unconfirmed = true;
    let mut without_documents = catalog;
    without_documents.licenses.clear();
    assert!(verified_license(&imported, &[unreviewed, without_documents]).is_none());
}
