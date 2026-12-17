use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    license::{Format, Status, Use, check},
    sha256,
};
use std::path::PathBuf;

fn document(path: &str, bytes: &[u8], role: DocumentRole) -> LicenseDocument {
    LicenseDocument {
        path: PathBuf::from(path),
        sha256: sha256(bytes),
        role,
    }
}

fn fixture(id: &str, version: &str, licenses: Vec<LicenseDocument>) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin: Origin::Catalog,
        family: "Fixture Serif".into(),
        style: "Regular".into(),
        version: Some(version.into()),
        source: Some("Fixture Press".into()),
        source_url: None,
        path: PathBuf::from("Fixture.ttf"),
        face: 0,
        sha256: sha256(b"fixture font bytes"),
        licenses,
        license_kind: Some(LicenseKind::Ofl11),
        license_unconfirmed: false,
        available: true,
    }
}

#[test]
fn adr0006_i2_a1_ofl_notices_depend_on_the_delivered_font_files() {
    let font = fixture(
        "ofl",
        "1",
        vec![document(
            "OFL.txt",
            b"OFL with copyright",
            DocumentRole::License,
        )],
    );
    let fonts = &[font];
    let pdf = check(Format::Pdf, Use::Embedded, fonts);
    assert_eq!(pdf.status, Status::None);
    assert!(pdf.documents.is_empty());
    assert_eq!(pdf.fonts[0].body_credit_required, Some(false));
    assert!(
        pdf.fonts[0]
            .references
            .iter()
            .any(|source| source.rule.contains("1.12"))
    );

    for format in [Format::Html, Format::Epub] {
        let bundled = check(format, Use::Bundled, fonts);
        assert_eq!(bundled.status, Status::Required);
        assert_eq!(bundled.documents.len(), 1);
        assert!(bundled.documents[0].required);
        assert_eq!(bundled.documents[0].font_ids, ["ofl"]);
        assert_eq!(bundled.fonts[0].body_credit_required, Some(false));
        let generic = check(format, Use::Generic, &[]);
        assert_eq!(generic.status, Status::None);
        assert!(generic.documents.is_empty());
    }
}

#[test]
fn adr0006_i1_a2_groups_identical_documents_without_merging_different_versions() {
    let first = document(
        "OFL.txt",
        b"OFL from the first version",
        DocumentRole::License,
    );
    let second = document(
        "OFL.txt",
        b"OFL from the second version",
        DocumentRole::License,
    );
    let fonts = [
        fixture("old", "1", vec![first.clone()]),
        fixture("other", "1", vec![first.clone()]),
        fixture("new", "2", vec![second.clone()]),
    ];
    let report = check(Format::Html, Use::Bundled, &fonts);
    assert_eq!(report.documents.len(), 2);
    let ofl = report
        .documents
        .iter()
        .find(|doc| doc.sha256 == first.sha256)
        .unwrap();
    assert_eq!(ofl.font_ids, ["old", "other"]);
    assert_eq!(report.fonts[2].version.as_deref(), Some("2"));
    assert_eq!(report.fonts[2].documents[0].sha256, second.sha256);
    assert_eq!(report.fonts[2].documents[0].path, fonts[2].licenses[0].path);
}

#[test]
fn adr0006_i3_i4_a3_keeps_known_requirements_and_unknown_uses_separate() {
    let confirmed = fixture(
        "ok",
        "1",
        vec![document(
            "OFL.txt",
            b"OFL and copyright",
            DocumentRole::License,
        )],
    );
    let mut missing = fixture("missing", "1", vec![]);
    missing.origin = Origin::Local;
    let mut unsupported = confirmed.clone();
    unsupported.id = "unsupported".into();
    unsupported.license_kind = Some(LicenseKind::Other);
    let report = check(
        Format::Epub,
        Use::Bundled,
        &[confirmed.clone(), missing, unsupported],
    );
    assert_eq!(report.status, Status::Review);
    assert_eq!(report.documents.len(), 1);
    assert_eq!(report.fonts[0].status, Status::Required);
    for font in &report.fonts[1..] {
        assert_eq!(font.status, Status::Review);
        assert!(font.reason.is_some());
        assert!(font.documents.is_empty());
    }
    let unsupported_usage = check(Format::Epub, Use::Other, &[confirmed]);
    assert_eq!(unsupported_usage.status, Status::Review);
    assert!(unsupported_usage.fonts[0].reason.is_some());
    let json = serde_json::to_value(report).unwrap();
    assert_eq!(json["status"], "review");
    assert_eq!(json["fonts"][0]["status"], "required");
    assert_eq!(json["documents"][0]["font_ids"][0], "ok");
}
