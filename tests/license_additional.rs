use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    license::{Format, Status, Use, check},
    sha256,
};

fn document(path: &str, bytes: &[u8], role: DocumentRole) -> LicenseDocument {
    LicenseDocument {
        path: path.into(),
        sha256: sha256(bytes),
        role,
    }
}

fn font(kind: LicenseKind, version: &str, licenses: Vec<LicenseDocument>) -> FontInfo {
    FontInfo {
        id: format!("{kind:?}-{version}"),
        origin: Origin::Catalog,
        family: "Example Font".into(),
        style: "Regular".into(),
        version: Some(version.into()),
        source: Some("Fixture Press".into()),
        source_url: None,
        path: "Example.ttf".into(),
        face: 0,
        sha256: sha256(b"fixture font"),
        licenses,
        license_kind: Some(kind),
        license_unconfirmed: false,
        available: true,
    }
}

#[test]
fn adr0010_i1_a1_ipa_distinguishes_embedding_and_unmodified_bundling() {
    let license = document(
        "IPA-LICENSE.txt",
        b"IPA Font License Agreement",
        DocumentRole::License,
    );
    let ipa = [font(LicenseKind::Ipa10, "1", vec![license.clone()])];
    let pdf = check(Format::Pdf, Use::Embedded, &ipa);
    assert_eq!(pdf.status, Status::None);
    assert!(pdf.documents.is_empty());
    assert!(pdf.fonts[0].references[0].rule.contains("2(5)"));

    for format in [Format::Html, Format::Epub] {
        let bundle = check(format, Use::Bundled, &ipa);
        assert_eq!(bundle.status, Status::Required);
        assert_eq!(bundle.documents.len(), 1);
        assert_eq!(bundle.documents[0].sha256, license.sha256);
        assert!(bundle.documents[0].required);
        assert!(bundle.fonts[0].references[0].rule.contains("3(2)"));
    }
}

#[test]
fn adr0010_i2_a1_mit_and_apache_preserve_their_proper_notices() {
    let mit = font(
        LicenseKind::Mit,
        "1",
        vec![
            document("LICENSE", b"MIT permission notice", DocumentRole::License),
            document("COPYRIGHT", b"MIT copyright notice", DocumentRole::Notice),
        ],
    );
    let apache_license = document("LICENSE", b"Apache 2.0", DocumentRole::License);
    let apache_notice = document(
        "NOTICE",
        b"Apache attribution notices",
        DocumentRole::Notice,
    );
    let apache = font(
        LicenseKind::Apache20,
        "1",
        vec![apache_license.clone(), apache_notice.clone()],
    );
    let apache_without_notice = font(LicenseKind::Apache20, "2", vec![apache_license]);
    let fonts = &[mit, apache, apache_without_notice];

    for format in [Format::Html, Format::Epub] {
        let report = check(format, Use::Bundled, fonts);
        let mit = &report.fonts[0];
        assert_eq!(mit.documents.len(), 2);
        assert!(mit.documents.iter().all(|document| document.required));
        let apache = &report.fonts[1];
        assert_eq!(
            apache
                .documents
                .iter()
                .filter(|document| document.required)
                .count(),
            1
        );
        assert!(
            apache
                .documents
                .iter()
                .any(|document| { document.sha256 == apache_notice.sha256 && !document.required })
        );
        let apache_without_notice = &report.fonts[2];
        assert_eq!(apache_without_notice.documents.len(), 1);
        assert!(apache_without_notice.documents[0].required);
    }

    let pdf = check(Format::Pdf, Use::Embedded, fonts);
    assert!(pdf.documents.is_empty());
    assert!(pdf.fonts.iter().all(|font| {
        font.status == Status::Review && font.reason.is_some() && !font.references.is_empty()
    }));
}

#[test]
fn adr0010_i3_a1_unverified_license_pair_does_not_inherit_another_version_rule() {
    let license = document(
        "IPA-LICENSE.txt",
        b"IPA Font License Agreement",
        DocumentRole::License,
    );
    let ipa = font(LicenseKind::Ipa10, "1", vec![license.clone()]);
    let mut unknown = font(LicenseKind::Ipa10, "2", vec![license]);
    unknown.license_unconfirmed = true;
    let report = check(Format::Epub, Use::Bundled, &[ipa, unknown]);
    assert_eq!(report.fonts[0].status, Status::Required);
    assert_eq!(report.fonts[1].status, Status::Review);
    assert_eq!(report.documents.len(), 1);
    assert_eq!(report.documents[0].font_ids, ["Ipa10-1"]);
}
