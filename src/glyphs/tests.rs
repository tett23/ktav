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

/// ADR 0046 I6: a GSUB of alternates goes through the same writer.
#[test]
fn adr0046_i6_a_gsub_of_alternates_that_does_not_fit_is_layout_overflow() {
    let dir = crate::tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("a.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#,
    )
    .unwrap();
    let manifest = Manifest::parse(
        r#"
[font]
family = "Test"
version = "1.000"

[[glyph]]
name = "a"
svg = "a.svg"
codepoint = "U+0061"

[[glyph]]
name = "a.round"
svg = "a.svg"

[[alternate]]
glyph = "a"
alternate = "a.round"
feature = "ss01"
"#,
        dir.path(),
    )
    .unwrap();
    let seams = Seams {
        write_gsub: |_, _| {
            Err(Error::new(
                "unsupported_composite_font",
                "The output GSUB exceeds its 16-bit offset limits.",
            ))
        },
        ..Seams::default()
    };
    let out = dir.path().join("out");
    let error = build_with(&manifest, &out, &seams).unwrap_err();
    assert_eq!(error.code, "layout_overflow");
    assert!(!out.exists());
    let left: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, [std::ffi::OsString::from("a.svg")]);
}

/// ADR 0049 I9: a manifest with one word ligature, `k a` to `a`.
const WORD_MANIFEST: &str = r#"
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
boundary = "word"
"#;

fn failing_word_build(seams: &Seams) -> Error {
    let dir = crate::tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("a.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#,
    )
    .unwrap();
    let manifest = Manifest::parse(WORD_MANIFEST, dir.path()).unwrap();
    // The manifest builds without the replacements.
    build_with(&manifest, &dir.path().join("built"), &Seams::default()).unwrap();
    let out = dir.path().join("out");
    let error = build_with(&manifest, &out, seams).unwrap_err();
    assert!(!out.exists());
    let left: BTreeSet<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        left,
        BTreeSet::from(["a.svg".into(), "built".into()]),
        "an error left files"
    );
    error
}

#[test]
fn adr0049_i9_word_subtables_that_do_not_fit_are_layout_overflow() {
    let seams = Seams {
        lookup_subtables: |lookup| match lookup {
            Lookup::Context(_) => Err(Error::new(
                "unsupported_composite_font",
                "The output GSUB exceeds its 16-bit offset limits.",
            )),
            other => compose_emoji::lookup_subtables(other),
        },
        ..Seams::default()
    };
    assert_eq!(failing_word_build(&seams).code, "layout_overflow");
}

#[test]
fn adr0049_i9_a_readback_of_other_word_ligatures_is_invalid_output() {
    let seams = Seams {
        word_ligatures: |_| WordLigatures::new(),
        ..Seams::default()
    };
    let error = failing_word_build(&seams);
    assert_eq!(error.code, "invalid_output");
    assert!(error.message.contains("word"), "{}", error.message);
}

/// ADR 0050 I7: a manifest with two kern pairs, `k a` and `a k`. The
/// glyphs are `.notdef` 0, `k` 1 and `a` 2.
const KERN_MANIFEST: &str = r#"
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

[[kerning]]
left = "k"
right = "a"
value = -40

[[kerning]]
left = "a"
right = "k"
value = 20
"#;

fn failing_kern_build(seams: &Seams) -> Error {
    let dir = crate::tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("a.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#,
    )
    .unwrap();
    let manifest = Manifest::parse(KERN_MANIFEST, dir.path()).unwrap();
    // The manifest builds without the replacements.
    build_with(&manifest, &dir.path().join("built"), &Seams::default()).unwrap();
    let out = dir.path().join("out");
    let error = build_with(&manifest, &out, seams).unwrap_err();
    assert!(!out.exists());
    let left: BTreeSet<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        left,
        BTreeSet::from(["a.svg".into(), "built".into()]),
        "an error left files"
    );
    error
}

#[test]
fn adr0050_i7_kern_subtables_that_do_not_fit_are_layout_overflow() {
    let seams = Seams {
        kern_subtables: |_| {
            Err(Error::new(
                "unsupported_composite_font",
                "A GPOS subtable of the output exceeds its 16-bit offset limits.",
            ))
        },
        ..Seams::default()
    };
    assert_eq!(failing_kern_build(&seams).code, "layout_overflow");
}

#[test]
fn adr0050_i7_a_gpos_that_does_not_fit_is_layout_overflow() {
    let seams = Seams {
        write_gpos: |_, _| {
            Err(Error::new(
                "unsupported_composite_font",
                "The output GPOS exceeds its 16-bit offset limits.",
            ))
        },
        ..Seams::default()
    };
    assert_eq!(failing_kern_build(&seams).code, "layout_overflow");
}

#[test]
fn adr0050_i7_a_gpos_without_one_pair_is_invalid_output() {
    let seams = Seams {
        write_gpos: |scripts, _| {
            // Only `k a`; the pair `a k` is dropped.
            let pairs = KernPairs::from([(1, BTreeMap::from([(2, -40)]))]);
            let parts = compose_layout::kern_subtables(&pairs)?;
            compose_layout::write_built_gpos(scripts, &vec![(parts, vec![*b"kern"])])
        },
        ..Seams::default()
    };
    let error = failing_kern_build(&seams);
    assert_eq!(error.code, "invalid_output");
    assert!(error.message.contains("GPOS"), "{}", error.message);
}
