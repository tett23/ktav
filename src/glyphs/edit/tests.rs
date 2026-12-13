//! ADR 0047 I10: the errors that no input causes, reached by replacing the
//! `GSUB` writer and the output validator.

use super::*;
use crate::compose::SourceDocument;
use crate::{DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin};
use std::fs;

const FONT: &[u8] = include_bytes!("../../../tests/fixtures/adr0047/edit.ttf");
const LICENSE: &[u8] = b"Copyright 2026 The Edit Fixture Authors.\n";

const MANIFEST: &str = r#"
[source]
font = "catalog:adr0047"

[font]
family = "Kotoba Gaiji"

[[alternate]]
glyph = "U+0048"
alternate = "gid:12"
feature = "ss02"
"#;

fn failing_edit(seams: &Seams) -> Error {
    let dir = crate::tempfile::tempdir().unwrap();
    let info = FontInfo {
        id: "catalog:adr0047".into(),
        origin: Origin::Catalog,
        family: "Edit Fixture".into(),
        style: "Regular".into(),
        version: Some("1.000".into()),
        source: Some("ADR 0047 fixtures".into()),
        source_url: None,
        path: "edit.ttf".into(),
        face: 0,
        sha256: crate::sha256(FONT),
        license_kind: Some(LicenseKind::Ofl11),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "OFL.txt".into(),
            sha256: crate::sha256(LICENSE),
            role: DocumentRole::License,
        }],
    };
    let documents = [SourceDocument {
        path: &info.licenses[0].path,
        bytes: LICENSE,
    }];
    let source = Source {
        font: &info,
        bytes: FONT,
        documents: &documents,
        reserved_font_names: Some(&[]),
    };
    let manifest = EditManifest::parse(MANIFEST, dir.path()).unwrap();
    let out = dir.path().join("out");
    let error = edit_with(&manifest, &source, &out, seams).unwrap_err();
    assert!(!out.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    error
}

#[test]
fn adr0047_i10_a_gsub_that_does_not_fit_is_layout_overflow() {
    let seams = Seams {
        write_gsub: |_, _| {
            Err(Error::new(
                "unsupported_composite_font",
                "The output GSUB exceeds its 16-bit offset limits.",
            ))
        },
        ..Seams::default()
    };
    assert_eq!(failing_edit(&seams).code, "layout_overflow");
}

#[test]
fn adr0047_i10_a_finding_of_the_output_is_invalid_output() {
    let seams = Seams {
        findings: |_| {
            vec![crate::probe::Finding {
                font: None,
                table: "glyf".into(),
                offset: 0,
                severity: crate::probe::Severity::Error,
                kind: "too_many_contours".into(),
                message: "A test finding.".into(),
                details: Default::default(),
            }]
        },
        ..Seams::default()
    };
    let error = failing_edit(&seams);
    assert_eq!(error.code, "invalid_output");
    assert!(
        error.message.contains("too_many_contours"),
        "{}",
        error.message
    );
}

#[test]
fn adr0047_i10_a_new_warning_of_the_output_is_invalid_output() {
    let seams = Seams {
        findings: |_| {
            vec![crate::probe::Finding {
                font: None,
                table: "OS/2".into(),
                offset: 0,
                severity: crate::probe::Severity::Warning,
                kind: "weight_class_out_of_range".into(),
                message: "A test finding.".into(),
                details: Default::default(),
            }]
        },
        ..Seams::default()
    };
    assert_eq!(failing_edit(&seams).code, "invalid_output");
}
