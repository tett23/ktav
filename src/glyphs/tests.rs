//! ADR 0045 I10: the errors that no input causes, reached by replacing the
//! `GSUB` writer and the output check.

use super::*;
use std::fs;

const MANIFEST: &str = r#"
[font]
family = "Test"
version = "1.000"

[[glyph]]
name = "k"
svg = "a.svg"
codepoint = "U+006B"

[[glyph]]
name = "a"
svg = "a.svg"
codepoint = "U+0061"

[[ligature]]
components = ["k", "a"]
glyph = "a"
"#;

fn failing_build(seams: &Seams) -> (crate::tempfile::TempDir, Error) {
    let dir = crate::tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("a.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#,
    )
    .unwrap();
    let manifest = Manifest::parse(MANIFEST, dir.path()).unwrap();
    let out = dir.path().join("out");
    let error = build_with(&manifest, &out, seams).unwrap_err();
    assert!(!out.exists());
    let left: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, [std::ffi::OsString::from("a.svg")]);
    (dir, error)
}

#[test]
fn adr0045_i10_a_gsub_that_does_not_fit_is_layout_overflow() {
    let seams = Seams {
        write_gsub: |_, _| {
            Err(Error::new(
                "unsupported_composite_font",
                "The output GSUB exceeds its 16-bit offset limits.",
            ))
        },
        ..Seams::default()
    };
    assert_eq!(failing_build(&seams).1.code, "layout_overflow");
}

#[test]
fn adr0045_i10_a_validation_finding_is_invalid_output() {
    let seams = Seams {
        findings: |_| vec!["OS/2 example_kind: an example finding".to_owned()],
        ..Seams::default()
    };
    let (_dir, error) = failing_build(&seams);
    assert_eq!(error.code, "invalid_output");
    assert!(
        error
            .message
            .contains("OS/2 example_kind: an example finding")
    );
}

#[test]
fn adr0045_i10_a_gsub_without_the_ligatures_is_invalid_output() {
    let seams = Seams {
        write_gsub: |scripts, _| (Seams::default().write_gsub)(scripts, &Vec::new()),
        ..Seams::default()
    };
    assert_eq!(failing_build(&seams).1.code, "invalid_output");
}
