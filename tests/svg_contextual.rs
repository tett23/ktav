#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::probe::{self, ShapeRequest, Target};
use ktav_fonts::tempfile::{self, TempDir};

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/sofel_reader.rs"]
mod sofel_reader;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M10 10H90V90H10Z"/></svg>"#;

fn build(manifest: &str, svg: &str) -> (TempDir, ktav_fonts::Result<glyphs::Build>) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("glyph.svg"), svg).unwrap();
    let result = Manifest::parse(manifest, dir.path())
        .and_then(|manifest| glyphs::build(&manifest, &dir.path().join("out")));
    (dir, result)
}

fn shape(path: &Path, text: &str, features: &str) -> Vec<(u32, i32)> {
    let target = Target {
        source: path.display().to_string(),
        bytes: fs::read(path).unwrap(),
        face: None,
    };
    let request = ShapeRequest {
        text: text.to_string(),
        features: Some(features.to_string()),
        script: Some("latn".to_string()),
        ..ShapeRequest::default()
    };
    probe::shape(&target, &request)
        .unwrap()
        .glyphs
        .into_iter()
        .map(|glyph| (glyph.glyph_id, glyph.x_advance))
        .collect()
}

fn manifest(outline: &str, glyphs: &[(&str, Option<&str>, u16)], layout: &str) -> String {
    let mut source =
        format!("[font]\nfamily = \"Contextual Test\"\nversion = \"1.000\"\n{outline}\n");
    for (name, codepoint, advance) in glyphs {
        source.push_str(&format!(
            "\n[[glyph]]\nname = {name:?}\nsvg = \"glyph.svg\"\nadvance = {advance}\n"
        ));
        if let Some(codepoint) = codepoint {
            source.push_str(&format!("codepoint = {codepoint:?}\n"));
        }
    }
    source.push_str(layout);
    source
}

const GLYPHS: &[(&str, Option<&str>, u16)] = &[
    ("a", Some("U+0061"), 300),
    ("b", Some("U+0062"), 400),
    ("c", Some("U+0063"), 500),
    ("d", Some("U+0064"), 450),
    ("ab", None, 680),
    ("c.med", None, 520),
];

const LAYOUT: &str = r#"
[[ligature]]
components = ["a", "b"]
glyph = "ab"
feature = "liga"

[[contextual]]
before = ["ab"]
input = "c"
after = ["d"]
replacement = "c.med"

[[contextual]]
before = ["b"]
input = "c"
after = ["d"]
replacement = "c.med"

[[contextual]]
before = ["c.med"]
input = "c"
after = ["d"]
replacement = "c.med"

[[contextual]]
before = ["ab"]
input = "c"
after = ["c", "d"]
replacement = "c.med"
"#;

#[test]
fn adr0054_i2_chain_after_a_ligature_and_only_with_lookahead() {
    let (_dir, built) = build(&manifest("", GLYPHS, LAYOUT), SQUARE);
    let font = built.unwrap().font;
    assert_eq!(shape(&font, "abc", "liga,calt"), [(5, 680), (3, 500)]);
    assert_eq!(
        shape(&font, "abccd", "liga,calt"),
        [(5, 680), (6, 520), (6, 520), (4, 450)]
    );
}

#[test]
fn adr0054_a1_adr0060_a2_shape_with_each_feature_combination() {
    let fixture = example("cursive");
    for outline in ["cff", "glyf"] {
        let dir = tempfile::tempdir().unwrap();
        let source = fs::read_to_string(fixture.join("font.toml"))
            .unwrap()
            .replace("outline = \"glyf\"", &format!("outline = {outline:?}"));
        let current = Manifest::parse(&source, &fixture).unwrap();
        let font = glyphs::build(&current, &dir.path().join("out"))
            .unwrap()
            .font;
        assert_eq!(
            font.file_name().unwrap(),
            if outline == "glyf" {
                "font.ttf"
            } else {
                "font.otf"
            }
        );
        for (features, expected) in [
            ("liga,calt", &[(5, 680), (6, 520), (4, 450)][..]),
            ("liga,-calt", &[(5, 680), (3, 500), (4, 450)]),
            ("-liga,calt", &[(1, 300), (2, 400), (6, 520), (4, 450)]),
            ("-liga,-calt", &[(1, 300), (2, 400), (3, 500), (4, 450)]),
        ] {
            assert_eq!(
                shape(&font, "abcd", features),
                expected,
                "{outline} {features}"
            );
        }
    }
}

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/svg-fonts")
        .join(name)
}

#[test]
fn adr0054_a1_published_cff_examples_use_the_documented_advances() {
    for (fixture, text, features, expected) in [
        ("kotoba", "ka", "liga", vec![(3, 1000)]),
        ("kotoba", "ka", "-liga", vec![(1, 600), (2, 600)]),
        ("private-use", "\u{e000}", "", vec![(1, 600)]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let built = Command::new(env!("CARGO_BIN_EXE_ktav"))
            .args(["font", "build"])
            .arg(example(fixture).join("font.toml"))
            .arg("--to")
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{:?}",
            String::from_utf8_lossy(&built.stderr)
        );
        assert_eq!(shape(&out.join("font.otf"), text, features), expected);
    }
}

fn table<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let count = u16::from_be_bytes(bytes[4..6].try_into().unwrap());
    (0..usize::from(count)).find_map(|index| {
        let start = 12 + 16 * index;
        if &bytes[start..start + 4] != tag {
            return None;
        }
        let offset = u32::from_be_bytes(bytes[start + 8..start + 12].try_into().unwrap()) as usize;
        let length = u32::from_be_bytes(bytes[start + 12..start + 16].try_into().unwrap()) as usize;
        Some(&bytes[offset..offset + length])
    })
}

#[test]
fn adr0054_i1_rebuild_is_deterministic_and_has_long_loca() {
    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-20 -20 100 100">
<path d="M-29 10 C-29 -29 60 -29 60 10 L60 60 L-29 60ZM0 12L0 28L12 28L12 12Z"/>
</svg>"#;
    let (_first_dir, first) = build(&source, svg);
    let (_second_dir, second) = build(&source, svg);
    let (first, second) = (first.unwrap(), second.unwrap());
    let bytes = fs::read(first.font).unwrap();
    assert_eq!(&bytes[..4], &[0, 1, 0, 0]);
    assert_eq!(bytes, fs::read(second.font).unwrap());
    assert_eq!(
        fs::read(first.record).unwrap(),
        fs::read(second.record).unwrap()
    );
    let head = table(&bytes, b"head").unwrap();
    assert_eq!(&head[50..52], &[0, 1]);
    let maxp = table(&bytes, b"maxp").unwrap();
    assert_eq!(&maxp[..4], &[0, 1, 0, 0]);
    let loca = table(&bytes, b"loca").unwrap();
    assert_eq!(loca.len(), 12);
    let (offsets, remainder) = loca.as_chunks::<4>();
    assert!(remainder.is_empty());
    for &offset in offsets {
        assert_eq!(u32::from_be_bytes(offset) % 4, 0);
    }
    assert!(table(&bytes, b"CFF ").is_none());
    assert!(table(&bytes, b"VORG").is_none());
}

#[test]
fn adr0054_i1_rebuild_rejects_a_hole_closed_by_rounding() {
    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<path d="M10 10H90V90H10Z M20 20 V20.01 H20.01 V20 Z"/>
</svg>"#;
    let (dir, result) = build(&source, svg);
    assert_eq!(result.unwrap_err().code, "outline_topology_changed");
    assert!(!dir.path().join("out").exists());
}

#[test]
fn adr0054_i1_adr0060_i1_rebuild_rejects_a_hole_tangent_to_the_rounded_outer_line() {
    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    for transform in ["", " transform=\"matrix(1 .5 0 1 0 0)\""] {
        for (offset, valid) in [(0.25, false), (0.0, true), (1.25, true)] {
            // The untransformed quadratic has y = 100 + offset + (3t - 1)^2.
            // At offset 0.25 the rounded hole touches the outer contour at t = 1/3.
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
<path{transform} d="M100 100H900V900H100Z M300 {}V500H600V{}Q450 {} 300 {}Z"/>
</svg>"#,
                101.0 + offset,
                104.0 + offset,
                98.0 + offset,
                101.0 + offset,
            );
            let (dir, result) = build(&source, &svg);
            if valid {
                result.unwrap();
            } else {
                assert_eq!(result.unwrap_err().code, "outline_topology_changed");
                assert!(!dir.path().join("out").exists());
            }
        }
    }
}

#[test]
fn adr0054_i1_rebuild_rejects_paired_quadratics_that_gain_contact() {
    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    // The two x projections both reach 400 at t = 1/3. In the
    // second case the inner x projection is a different polynomial.
    for (x_control, x_end) in [(450, 600), (453, 588)] {
        for (offset, valid) in [(0.25, false), (0.0, true), (1.25, true)] {
            // The outer quadratic is 100 - (3t - 1)^2. The inner one
            // is 100 + offset + (3t - 1)^2, traversed the other way.
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
<path d="M100 110L300 99Q450 102 600 96L900 110V900H100Z M300 {}V500H{x_end}V{}Q{x_control} {} 300 {}Z"/>
</svg>"#,
                101.0 + offset,
                104.0 + offset,
                98.0 + offset,
                101.0 + offset,
            );
            let (dir, result) = build(&source, &svg);
            if valid {
                result.unwrap();
            } else {
                assert_eq!(result.unwrap_err().code, "outline_topology_changed");
                assert!(!dir.path().join("out").exists());
            }
        }
    }
}

#[test]
fn adr0054_i1_rebuild_aligns_linear_projections_for_tangencies() {
    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    for (offset, valid) in [(0.25, false), (0.0, true), (1.25, true)] {
        // The two curves reach x = 400 at t = 1/3 and u = 2/5.
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
<path d="M100 110L300 99Q450 102 600 96L900 110V900H100Z M220 {}V500H670V{}Q445 {} 220 {}Z"/>
</svg>"#,
            104.0 + offset,
            109.0 + offset,
            94.0 + offset,
            104.0 + offset,
        );
        let (dir, result) = build(&source, &svg);
        if valid {
            result.unwrap();
        } else {
            assert_eq!(result.unwrap_err().code, "outline_topology_changed");
            assert!(!dir.path().join("out").exists());
        }
    }
}

const NONLINEAR_CONTACT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
<path d="M100 110L300 99Q451 102 596 96L900 110V900H100Z M220 104.25V500H670V109.25Q445 94.25 220 104.25Z"/>
</svg>"#;

#[test]
fn adr0060_i2_a1_unverified_curves_do_not_publish() {
    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    let (dir, result) = build(&source, NONLINEAR_CONTACT);
    let error = result.unwrap_err();
    assert_eq!(error.code, "outline_topology_unverified");
    assert_eq!(
        error.path.as_deref(),
        Some(dir.path().join("glyph.svg").as_path())
    );
    assert!(error.message.contains("glyph \"a\""));
    assert!(!dir.path().join("out").exists());
}

#[test]
fn adr0060_i2_existing_destination_is_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("keep"), "existing artifact").unwrap();
    fs::write(dir.path().join("glyph.svg"), NONLINEAR_CONTACT).unwrap();
    let source = Manifest::parse(
        &manifest("outline = \"glyf\"", &GLYPHS[..1], ""),
        dir.path(),
    )
    .unwrap();
    let error = glyphs::build(&source, &out).unwrap_err();
    assert_eq!(error.code, "destination_exists");
    assert_eq!(
        fs::read_to_string(out.join("keep")).unwrap(),
        "existing artifact"
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
}

#[test]
fn adr0060_cff_can_still_build_the_unverified_true_type_input() {
    let source = manifest("", &GLYPHS[..1], "");
    let (_dir, output) = build(&source, NONLINEAR_CONTACT);
    assert!(output.unwrap().font.ends_with("font.otf"));
}

#[test]
fn adr0060_i3_readback_retains_winding_and_containment() {
    use sofel_reader::{FontRef, Glyph, GlyphId, Point};

    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
<path d="M100.25 100.25H900.25V900.25H100.25Z M300.25 300.25V600.25H600.25V300.25Z"/>
</svg>"#;
    let (_dir, output) = build(&source, svg);
    let bytes = fs::read(output.unwrap().font).unwrap();
    let face = FontRef::new(&bytes).unwrap();
    let Glyph::Simple(glyph) = face.glyph(GlyphId::new(1)).unwrap().unwrap() else {
        panic!("expected a simple glyph");
    };
    assert_eq!(glyph.end_pts_of_contours(), [3, 7]);
    let points: Vec<_> = glyph.points().collect();
    assert!(points.iter().all(|p| p.on_curve));
    let area = |ring: &[Point]| -> i64 {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(a, b)| i64::from(a.x) * i64::from(b.y) - i64::from(a.y) * i64::from(b.x))
            .sum()
    };
    assert!(area(&points[..4]) < 0);
    assert!(area(&points[4..]) > 0);
    for edge in points[..4].iter().zip(points[..4].iter().cycle().skip(1)) {
        let (a, b) = edge;
        assert!(points[4..].iter().all(|p| {
            let dx = i64::from(b.x) - i64::from(a.x);
            let dy = i64::from(b.y) - i64::from(a.y);
            dx * (i64::from(p.y) - i64::from(a.y)) < dy * (i64::from(p.x) - i64::from(a.x))
        }));
    }
}

#[test]
fn adr0054_i1_rebuild_matches_the_legacy_cff_manifest_record() {
    let plain = manifest("", &GLYPHS[..1], "");
    let explicit = manifest("outline = \"cff\"", &GLYPHS[..1], "");
    let (_plain_dir, first) = build(&plain, SQUARE);
    let (_explicit_dir, second) = build(&explicit, SQUARE);
    let (first, second) = (first.unwrap(), second.unwrap());
    assert_eq!(
        fs::read(first.font).unwrap(),
        fs::read(second.font).unwrap()
    );
    let left = fs::read(first.record).unwrap();
    let right = fs::read(second.record).unwrap();
    assert_eq!(left, right);
    let record: serde_json::Value = serde_json::from_slice(&left).unwrap();
    assert!(record["manifest"]["font"].get("outline").is_none());
    assert!(record["manifest"].get("contextual").is_none());
    assert!(record.get("font_name").is_none());
}

#[test]
fn adr0054_i1_rebuild_accepts_empty_glyphs_and_rejects_coordinate_overflow() {
    let source = manifest("outline = \"glyf\"", &GLYPHS[..1], "");
    let empty = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"/>"#;
    let (_dir, built) = build(&source, empty);
    assert_eq!(shape(&built.unwrap().font, "a", ""), [(1, 300)]);
    let overflow = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<path d="M4000 10H4090V90H4000Z"/>
</svg>"#;
    let (dir, result) = build(&source, overflow);
    assert_eq!(result.unwrap_err().code, "coordinate_out_of_range");
    assert!(!dir.path().join("out").exists());
}

#[test]
fn adr0054_i2_chain_uses_longer_rules_then_declaration_order() {
    let rules = r#"
[[contextual]]
before = ["b"]
input = "c"
after = ["d"]
replacement = "c.med"

[[contextual]]
before = ["a", "b"]
input = "c"
after = ["d"]
replacement = "ab"

[[contextual]]
before = []
input = "c"
after = ["d", "d"]
replacement = "ab"
"#;
    let (_dir, result) = build(&manifest("", GLYPHS, rules), SQUARE);
    let font = result.unwrap().font;
    let bytes = fs::read(&font).unwrap();
    let os2 = table(&bytes, b"OS/2").unwrap();
    assert_eq!(u16::from_be_bytes(os2[94..96].try_into().unwrap()), 3);
    assert_eq!(
        shape(&font, "abcd", "calt"),
        [(1, 300), (2, 400), (5, 680), (4, 450)]
    );
    assert_eq!(
        shape(&font, "bcdd", "calt"),
        [(2, 400), (6, 520), (4, 450), (4, 450)]
    );
}
