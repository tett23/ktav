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

#[test]
fn adr0079_i1_policy_table_determinism() {
    use ktav_fonts::{
        FontPurpose, FontSelection,
        license::{POLICIES, evaluate_policy, policy},
    };

    for (expected, json_name) in [
        (LicenseKind::Ofl11, "\"OFL-1.1\""),
        (LicenseKind::Mit, "\"MIT\""),
        (LicenseKind::Apache20, "\"Apache-2.0\""),
        (LicenseKind::Ipa10, "\"IPA\""),
    ] {
        assert_eq!(serde_json::to_string(&expected).unwrap(), json_name);
        assert_eq!(
            serde_json::from_str::<LicenseKind>(json_name).unwrap(),
            expected
        );
    }

    let purposes = [
        FontPurpose::Project,
        FontPurpose::Print,
        FontPurpose::PdfEmbed { whole_font: false },
        FontPurpose::PdfEmbed { whole_font: true },
        FontPurpose::HtmlBundle,
        FontPurpose::EpubBundle,
        FontPurpose::Compose,
    ];
    let fs_types = [0x0000_u16, 0x0002, 0x0100, 0x0200];

    for &(kind, _) in POLICIES {
        let p = policy(kind).unwrap();
        for &purpose in &purposes {
            for &fs_type in &fs_types {
                let first = evaluate_policy(p, purpose, Some(3), Some(fs_type));
                let second = evaluate_policy(p, purpose, Some(3), Some(fs_type));
                assert_eq!(first, second);
            }
        }
    }

    let cc_by = policy(LicenseKind::CcBy40).unwrap();
    assert!(matches!(
        evaluate_policy(
            cc_by,
            FontPurpose::PdfEmbed { whole_font: false },
            Some(3),
            Some(0x0002)
        ),
        FontSelection::Disabled(ref r) if r == "embedding_restricted"
    ));

    let cc0 = font(LicenseKind::Cc010, "1", vec![]);
    let cc0_bundle = check(Format::Html, Use::Bundled, &[cc0]);
    assert_eq!(cc0_bundle.status, Status::None);
    assert!(cc0_bundle.documents.is_empty());
}

#[test]
fn adr0079_i2_no_derivative_compose_rejected_pdf_allowed() {
    use ktav_fonts::{
        FontPurpose, FontSelection,
        license::{evaluate_policy, policy},
    };

    let cc_by_nd = policy(LicenseKind::CcByNd40).unwrap();
    assert!(!cc_by_nd.allows_modification);
    assert!(cc_by_nd.allows_embedding);
    assert!(matches!(
        evaluate_policy(cc_by_nd, FontPurpose::Compose, Some(3), Some(0)),
        FontSelection::Disabled(ref r) if r == "modification_prohibited"
    ));
    assert_eq!(
        evaluate_policy(
            cc_by_nd,
            FontPurpose::PdfEmbed { whole_font: false },
            Some(3),
            Some(0)
        ),
        FontSelection::Enabled
    );

    let nd_font = font(
        LicenseKind::CcByNd40,
        "1",
        vec![document("LICENSE", b"CC-BY-ND-4.0", DocumentRole::License)],
    );
    let pdf = check(Format::Pdf, Use::Embedded, &[nd_font]);
    assert_eq!(pdf.status, Status::None);
    assert!(pdf.documents.is_empty());
}

#[test]
fn adr0079_a1_spdx_additional_licenses_across_purposes() {
    let cases = [
        (LicenseKind::CcBy40, Status::None, Status::Required),
        (LicenseKind::Cc010, Status::None, Status::None),
        (LicenseKind::Bsd2Clause, Status::None, Status::Required),
        (LicenseKind::Bsd3Clause, Status::None, Status::Required),
        (LicenseKind::Mpl20, Status::None, Status::Required),
        (LicenseKind::Ufl10, Status::None, Status::Required),
    ];

    for (kind, expected_pdf, expected_bundle) in cases {
        let doc = document("LICENSE", b"license text", DocumentRole::License);
        let f = font(kind, "1", vec![doc]);
        let pdf = check(Format::Pdf, Use::Embedded, std::slice::from_ref(&f));
        assert_eq!(pdf.status, expected_pdf, "{kind:?} pdf");
        let html = check(Format::Html, Use::Bundled, std::slice::from_ref(&f));
        assert_eq!(html.status, expected_bundle, "{kind:?} html");
        let epub = check(Format::Epub, Use::Bundled, &[f]);
        assert_eq!(epub.status, expected_bundle, "{kind:?} epub");
    }
}
