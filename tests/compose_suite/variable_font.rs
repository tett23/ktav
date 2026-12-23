//! ADR 0087: variable fonts and profiles from one manifest. The tests
//! build a small font with two axes, read it back with sofel, and compare
//! each master with a static font built from the master's own SVG files.
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::probe::{self, RenderRequest, ShapeRequest, Subject, Target, Variations};
use ktav_fonts::tempfile::{self, TempDir};
use ktav_fonts::{Error, Result};
use sofel_font::Font;
use sofel_font::read::GlyphId;
use sofel_font::var::{Location, Variation};
use sofel_outline::{Outlines, Scale, Scratch};
use std::collections::BTreeSet;
use std::fs;
use std::num::NonZeroU16;
use std::path::Path;

// ---------------------------------------------------------------------------
// The sample

/// The glyphs in manifest order, so glyph `i` of a whole font is
/// `GLYPHS[i - 1]`.
const GLYPHS: [(&str, Option<&str>); 7] = [
    ("space", Some("U+0020")),
    ("A", Some("U+0041")),
    ("V", Some("U+0056")),
    ("i", Some("U+0069")),
    ("A_V", None),
    ("A.alt", None),
    ("space.alt", Some("U+00A0")),
];

/// The folder of each master with its weight and width.
const MASTERS: [(&str, f64, f64); 5] = [
    (".", 0.0, 0.0),
    ("light", -1.0, 0.0),
    ("black", 1.0, 0.0),
    ("narrow", 0.0, -1.0),
    ("black-narrow", 1.0, -1.0),
];

fn svg(width: f64, path: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} 1000"><path d="{path}"/></svg>"#
    )
}

/// The drawings change by fractions, so that every master is rounded.
fn drawing(name: &str, weight: f64, width: f64) -> String {
    let stem = 80.3 + 50.7 * weight;
    let wide = 600.4 + 90.2 * width + 31.3 * weight + 7.7 * weight * width;
    let right = wide - 40.0;
    match name {
        "space" | "space.alt" => format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} 1000"/>"#,
            wide / 2.0
        ),
        // Two overlapping bars.
        "A" | "A.alt" => svg(
            wide,
            &format!(
                "M40 100 H{} V880 H40 Z M40 400 H{right} V{} H40 Z",
                40.0 + stem,
                400.0 + stem
            ),
        ),
        // Quadratic curves that return to the start.
        "V" => svg(
            wide,
            &format!(
                "M40 500 Q40 100 {m} 100 Q{right} 100 {right} 500 Q{right} 880 {m} 880 Q40 880 40 500 Z",
                m = wide / 2.0 + stem / 7.0
            ),
        ),
        _ => svg(
            wide / 2.0,
            &format!("M50 100 L{0} 100 L{0} 880 L50 880 Z", 50.0 + stem),
        ),
    }
}

fn head(extra: &str) -> String {
    format!("[font]\nfamily = \"Test Sans\"\nversion = \"1.000\"\noutline = \"glyf\"\n{extra}\n")
}

fn glyph_tables() -> String {
    GLYPHS
        .iter()
        .map(|(name, codepoint)| {
            let codepoint =
                codepoint.map_or(String::new(), |code| format!("codepoint = \"{code}\"\n"));
            format!("[[glyph]]\nname = \"{name}\"\nsvg = \"glyphs/{name}.svg\"\n{codepoint}")
        })
        .collect()
}

const FEATURES: &str = r#"
[[ligature]]
components = ["A", "V"]
glyph = "A_V"
boundary = "word"

[[alternate]]
glyph = "A"
alternate = "A.alt"
feature = "ss01"

[[alternate]]
glyph = "space"
alternate = "space.alt"
feature = "salt"

[[kerning]]
left = "V"
right = "A"
value = { default = -60, black = -91, narrow = -40 }

[[kerning]]
left = "V"
right = "i"
value = -20
"#;

const AXES: &str = r#"
[[axis]]
tag = "wght"
name = "Weight"
min = 100
default = 400
max = 900
map = [[650, 600]]

[[axis]]
tag = "wdth"
name = "Width"
min = 75
default = 100
max = 100
hidden = true

[[master]]
name = "light"
location = { wght = 100 }
svg = "light"

[[master]]
name = "black"
location = { wght = 900 }
svg = "black"
metrics = { x_height = 520, underline_thickness = 80 }

[[master]]
name = "narrow"
location = { wdth = 75 }
svg = "narrow"

[[master]]
name = "black-narrow"
location = { wght = 900, wdth = 75 }
svg = "black-narrow"

[[instance]]
name = "Regular"

[[instance]]
name = "Black"
location = { wght = 900 }

[[instance]]
name = "Narrow"
location = { wdth = 75 }

[[axis_value]]
axis = "wght"
value = 400
name = "Regular"
elidable = true
linked = 700

[[axis_value]]
axis = "wdth"
value = 75
name = "Narrow"
"#;

/// The whole sample with `profiles` after it.
pub(super) fn sample(profiles: &str) -> String {
    [&head(""), &glyph_tables(), FEATURES, AXES, profiles].concat()
}

/// Writes the drawings of every master.
pub(super) fn folder() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (master, weight, width) in MASTERS {
        let glyphs = dir.path().join(master).join("glyphs");
        fs::create_dir_all(&glyphs).unwrap();
        for (name, _) in GLYPHS {
            fs::write(
                glyphs.join(format!("{name}.svg")),
                drawing(name, weight, width),
            )
            .unwrap();
        }
    }
    dir
}

/// Builds in `dir`. A built font has no finding (I6); after an error no
/// output is left (I7).
pub(super) fn try_build(dir: &Path, manifest: &str, profile: Option<&str>) -> Result<Vec<u8>> {
    let out = tempfile::tempdir_in(dir).unwrap();
    let to = out.path().join("out");
    let result = Manifest::parse(manifest, dir)
        .and_then(|manifest| match profile {
            Some(name) => manifest.profile(name),
            None => Ok(manifest),
        })
        .and_then(|manifest| glyphs::build(&manifest, &to))
        .map(|build| fs::read(build.font).unwrap());
    match &result {
        Ok(bytes) => {
            let findings = probe::validate(&target(bytes)).findings;
            assert!(findings.is_empty(), "{findings:#?}");
        }
        Err(_) => assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0),
    }
    result
}

pub(super) fn build(dir: &Path, manifest: &str, profile: Option<&str>) -> Vec<u8> {
    try_build(dir, manifest, profile).unwrap_or_else(|Error { code, message, .. }| {
        panic!("{code}: {message}");
    })
}

pub(super) fn code(dir: &Path, manifest: &str, profile: Option<&str>) -> String {
    try_build(dir, manifest, profile)
        .expect_err("the build succeeded")
        .code
}

// ---------------------------------------------------------------------------
// Reading

pub(super) fn target(bytes: &[u8]) -> Target {
    Target {
        source: "font".into(),
        bytes: bytes.to_vec(),
        face: None,
    }
}

pub(super) fn tags(bytes: &[u8]) -> BTreeSet<String> {
    let inspection = probe::inspect(&target(bytes)).unwrap();
    inspection.faces[0]
        .tables
        .iter()
        .map(|table| table.tag.clone())
        .collect()
}

pub(super) fn table<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> &'a [u8] {
    Font::new(bytes, 0)
        .unwrap()
        .table(sofel_font::read::Tag::new(tag))
        .unwrap()
}

pub(super) fn i16_at(data: &[u8], at: usize) -> i16 {
    i16::from_be_bytes([data[at], data[at + 1]])
}

pub(super) fn feature_tags(bytes: &[u8]) -> BTreeSet<String> {
    let inspection = probe::inspect(&target(bytes)).unwrap();
    [&inspection.faces[0].gsub, &inspection.faces[0].gpos]
        .into_iter()
        .flatten()
        .flat_map(|layout| &layout.scripts)
        .flat_map(|script| &script.languages)
        .flat_map(|language| &language.features)
        .filter_map(|feature| feature.tag.clone())
        .collect()
}

/// The points of a glyph in 1/64 units at a location.
fn points(bytes: &[u8], glyph: u32, at: &[(&[u8; 4], f32)]) -> Vec<[i32; 2]> {
    let font = Font::new(bytes, 0).unwrap();
    let variations: Vec<_> = at
        .iter()
        .map(|(tag, value)| Variation {
            tag: sofel_font::read::Tag::new(tag),
            value: *value,
        })
        .collect();
    let location = Location::new(&font, None, &variations);
    let outlines = Outlines::new(font.instance(&location));
    let scale = sofel_font::geom::Fixed(64 << 16);
    let mut scratch = Scratch::default();
    outlines
        .load(
            GlyphId(glyph),
            Scale::Scaled { x: scale, y: scale },
            &mut scratch,
        )
        .unwrap();
    scratch
        .points()
        .iter()
        .map(|point| [point.x, point.y])
        .collect()
}

/// The glyph IDs and advances of a text with `features`.
fn shaped(bytes: &[u8], text: &str, features: &str, at: &str) -> Vec<(u32, i32)> {
    let request = ShapeRequest {
        text: text.into(),
        features: Some(features.into()),
        ..ShapeRequest::default()
    };
    probe::shape_at(&target(bytes), &request, &Variations::parse(at).unwrap())
        .unwrap()
        .glyphs
        .iter()
        .map(|glyph| (glyph.glyph_id, glyph.x_advance))
        .collect()
}

// ---------------------------------------------------------------------------
// Variable fonts

#[test]
fn adr0087_i1_a_manifest_without_the_new_keys_builds_the_same_bytes() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/svg-fonts");
    for (name, sha256) in [
        (
            "color",
            "d77f3035af45746acb60baa1190decdbb0207d21ff2518b68899d7a26440026c",
        ),
        (
            "cursive",
            "91bd266290918ac9b3c8732a7e8f6e0e6bc27631ee10d5301e47f4913e73dc73",
        ),
        (
            "gaiji",
            "daa27f78040ef0aa125709f56d9c54d2b439c1308be2fb2295a25837f60c81ae",
        ),
        (
            "kotoba",
            "8f8cf2576d64878dfc4a05a4934a2b9ff298472a6db414137f5e8de787742a00",
        ),
        (
            "private-use",
            "c1cc83c970adb859bf3ef75a13f8823566da967f4d4aaec7c6d840f52c573fea",
        ),
    ] {
        let manifest = fs::read_to_string(fixtures.join(name).join("font.toml")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("out");
        let manifest = Manifest::parse(&manifest, &fixtures.join(name)).unwrap();
        glyphs::build(&manifest, &to).unwrap();
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(to.join("build.json")).unwrap()).unwrap();
        assert_eq!(record["font_sha256"], sha256, "{name}");
        for key in ["axis", "master", "instance", "axis_value", "profile"] {
            assert!(record["manifest"].get(key).is_none(), "{name} {key}");
        }
    }
}

#[test]
fn adr0087_i2_each_master_has_the_points_and_advances_of_its_svg() {
    let dir = folder();
    let variable = build(dir.path(), &sample(""), None);
    let present = tags(&variable);
    for tag in ["fvar", "avar", "gvar", "HVAR", "MVAR", "STAT", "GDEF"] {
        assert!(present.contains(tag), "{tag}");
    }
    let still = [&head("overlap = true"), &glyph_tables()[..]].concat();
    for (master, weight, width) in MASTERS {
        let fixed = build(&dir.path().join(master), &still, None);
        let wght = [100.0, 400.0, 900.0][(weight + 1.0) as usize];
        let wdth = [75.0, 100.0][(width + 1.0) as usize];
        let at = [(b"wght", wght), (b"wdth", wdth)];
        for glyph in 0..=GLYPHS.len() as u32 {
            assert_eq!(
                points(&variable, glyph, &at),
                points(&fixed, glyph, &[]),
                "{master} {glyph}"
            );
        }
        let at = format!("wght={wght},wdth={wdth}");
        for text in [" ", "A", "V", "i"] {
            assert_eq!(
                shaped(&variable, text, "", &at),
                shaped(&fixed, text, "", ""),
                "{master} {text}"
            );
        }
    }
}

#[test]
fn adr0087_i2_kerning_and_metrics_take_the_values_of_the_masters() {
    let dir = folder();
    let variable = build(dir.path(), &sample(""), None);
    let kern = |at: &str, right: &str| {
        shaped(&variable, &format!("V{right}"), "", at)[0].1 - shaped(&variable, "V", "", at)[0].1
    };
    // A master without its own value adds nothing: at the corner the deltas
    // of black (-31) and narrow (+20) add up.
    for (at, value) in [
        ("wght=400", -60),
        ("wght=100", -60),
        ("wght=900", -91),
        ("wdth=75", -40),
        ("wght=900,wdth=75", -71),
    ] {
        assert_eq!(kern(at, "A"), value, "{at}");
        assert_eq!(kern(at, "i"), -20, "{at}");
    }
    let font = Font::new(&variable, 0).unwrap();
    let black = Location::new(&font, None, &[Variation::parse("wght=900").unwrap()]);
    let instance = font.instance(&black);
    let changed = |tag: &[u8; 4]| instance.metrics_variation(sofel_font::read::Tag::new(tag));
    assert_eq!(changed(b"xhgt"), 520.0);
    assert_eq!(changed(b"unds"), 30.0);
    assert_eq!(changed(b"cpht"), 0.0);
}

#[test]
fn adr0087_i2_a_sparse_master_leaves_absent_glyphs_unchanged() {
    let dir = folder();
    let manifest = sample("").replace("svg = \"black\"\n", "svg = \"black\"\nsparse = true\n");
    fs::remove_file(dir.path().join("black/glyphs/i.svg")).unwrap();
    assert_eq!(code(dir.path(), &sample(""), None), "svg_unreadable");
    let font = build(dir.path(), &manifest, None);
    let at = |value| [(b"wght", value)];
    assert_eq!(points(&font, 4, &at(900.0)), points(&font, 4, &at(400.0)));
    assert_ne!(points(&font, 2, &at(900.0)), points(&font, 2, &at(400.0)));
}

#[test]
fn adr0087_i2_a_glyph_with_an_advance_keeps_it_in_every_master() {
    let dir = folder();
    let manifest = sample("").replace("name = \"A\"\n", "name = \"A\"\nadvance = 700\n");
    let font = build(dir.path(), &manifest, None);
    for at in ["wght=100", "wght=700", "wght=900,wdth=75"] {
        assert_eq!(shaped(&font, "A", "", at), [(2, 700)], "{at}");
    }
}

#[test]
fn adr0087_i6_an_axis_without_masters_moves_nothing() {
    let dir = folder();
    let axis = "[[axis]]\ntag = \"wght\"\nname = \"Weight\"\nmin = 100\ndefault = 400\nmax = 900\n";
    let still = build(
        dir.path(),
        &[&head("overlap = true"), &glyph_tables()[..]].concat(),
        None,
    );
    let font = build(
        dir.path(),
        &[&head(""), &glyph_tables()[..], axis].concat(),
        None,
    );
    let added: Vec<_> = tags(&font).difference(&tags(&still)).cloned().collect();
    assert_eq!(added, ["STAT", "fvar"]);
    assert_eq!(table(&font, b"glyf"), table(&still, b"glyf"));
    assert_eq!(
        points(&font, 3, &[(b"wght", 900.0)]),
        points(&still, 3, &[])
    );
}

#[test]
fn adr0087_i6_overlap_allows_contours_that_the_topology_check_refuses() {
    let dir = folder();
    let glyphs = glyph_tables();
    assert_eq!(
        code(dir.path(), &[&head(""), &glyphs[..]].concat(), None),
        "outline_topology_unverified"
    );
    let font = build(
        dir.path(),
        &[&head("overlap = true"), &glyphs[..]].concat(),
        None,
    );
    // The first flag of glyph 2 follows its two contour ends and the
    // length of its instructions.
    let start = u32::from_be_bytes(table(&font, b"loca")[8..12].try_into().unwrap()) as usize;
    assert_eq!(table(&font, b"glyf")[start + 10 + 2 * 2 + 2] & 0x40, 0x40);
}

#[test]
fn adr0087_i7_masters_that_do_not_match_are_refused() {
    let shapes = [
        // Another number of segments.
        "M50 100 L150 100 L150 880 L100 890 L50 880 Z",
        // Another kind of segment.
        "M50 100 Q100 90 150 100 L150 880 L50 880 Z",
        // Another number of contours.
        "M50 100 L150 100 L150 880 L50 880 Z M200 100 L250 100 L250 880 Z",
        // A cubic curve and an arc.
        "M50 100 C80 90 120 90 150 100 L150 880 L50 880 Z",
        "M50 100 A60 60 0 0 1 150 100 L150 880 L50 880 Z",
    ];
    for shape in shapes {
        let dir = folder();
        fs::write(dir.path().join("black/glyphs/i.svg"), svg(300.0, shape)).unwrap();
        let error = try_build(dir.path(), &sample(""), None).unwrap_err();
        assert_eq!(error.code, "incompatible_masters", "{shape}");
        assert!(
            error.message.contains("\"i\"") && error.message.contains("\"black\""),
            "{}",
            error.message
        );
    }
    let dir = folder();
    let cubic = svg(300.0, shapes[3]);
    for (master, ..) in MASTERS {
        fs::write(dir.path().join(master).join("glyphs/i.svg"), &cubic).unwrap();
    }
    assert_eq!(code(dir.path(), &sample(""), None), "incompatible_masters");

    // A master in colors.
    let dir = folder();
    let path = dir.path().join("black/glyphs/i.svg");
    let colors = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 1000"><path fill="#f00" d="M50 100 L150 100 L150 880 L50 880 Z"/><path fill="#00f" d="M200 100 L250 100 L250 880 L200 880 Z"/></svg>"##;
    fs::write(&path, colors).unwrap();
    let error = try_build(dir.path(), &sample(""), None).unwrap_err();
    assert_eq!(error.code, "svg_unsupported");
    assert!(error.path.unwrap().ends_with("black/glyphs/i.svg"));
}

#[test]
fn adr0087_i7_invalid_axes_masters_and_profiles_are_refused() {
    let dir = folder();
    let replaced = |from: &str, to: &str| {
        let text = sample("[[profile]]\nname = \"p\"\n");
        assert!(text.contains(from), "{from}");
        text.replacen(from, to, 1)
    };
    let profile = |text: &str| sample(&format!("[[profile]]\nname = \"p\"\n{text}\n"));
    let cases = [
        // A master between the default and an end, at the default, at the
        // place of another master, off the axes, or with a reserved name.
        replaced(
            "location = { wght = 900 }\nsvg",
            "location = { wght = 700 }\nsvg",
        ),
        replaced(
            "location = { wght = 900 }\nsvg",
            "location = { wght = 400 }\nsvg",
        ),
        replaced(
            "location = { wght = 900 }\nsvg",
            "location = { wght = 100 }\nsvg",
        ),
        replaced(
            "location = { wght = 900 }\nsvg",
            "location = { slnt = 1 }\nsvg",
        ),
        replaced("name = \"light\"", "name = \"default\""),
        replaced("name = \"light\"", "name = \"black\""),
        // Axes.
        replaced("tag = \"wdth\"", "tag = \"wght\""),
        replaced("tag = \"wdth\"", "tag = \"wd\""),
        replaced("min = 100", "min = 500"),
        replaced("map = [[650, 600]]", "map = [[650, 600], [700, 500]]"),
        replaced("map = [[650, 600]]", "map = [[400, 500]]"),
        replaced("map = [[650, 600]]", "map = [[1000, 900]]"),
        // Instances, axis values and kerning.
        replaced(
            "location = { wght = 900 }\n\n[[instance]]",
            "location = { wght = 901 }\n\n[[instance]]",
        ),
        replaced("axis = \"wdth\"", "axis = \"opsz\""),
        replaced("black = -91", "bold = -91"),
        replaced("default = -60, ", ""),
        // The outline of a variable font.
        replaced("outline = \"glyf\"", "outline = \"cff\""),
        // Profiles.
        profile("location = { wght = 950 }"),
        profile("location = { opsz = 9 }"),
        profile("outline = \"cff\"\nlocation = { wght = 700 }"),
        profile("features = [\"kern\"]\ndrop_features = [\"liga\"]"),
        profile("features = [\"smcp\"]"),
        profile("drop_tables = [\"GSUB\"]"),
        profile("weight = 0"),
        profile("[[profile]]\nname = \"p\""),
        replaced("name = \"p\"", "name = \"p q\""),
    ];
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(
            code(dir.path(), case, None),
            "invalid_manifest",
            "case {index}"
        );
    }
    assert_eq!(
        code(dir.path(), &sample(""), Some("none")),
        "unknown_profile"
    );
    let drop = profile("drop_tables = [\"GDEF\"]");
    assert_eq!(code(dir.path(), &drop, Some("p")), "invalid_manifest");
}

// ---------------------------------------------------------------------------
// Profiles

const VARIABLE_TABLES: [&str; 7] = ["fvar", "avar", "gvar", "HVAR", "MVAR", "STAT", "GDEF"];

#[test]
fn adr0087_i3_a_fixed_profile_is_the_rounded_variable_font() {
    let dir = folder();
    let manifest = sample(
        r#"
[[profile]]
name = "glyf"
location = { wght = 700, wdth = 85 }

[[profile]]
name = "cff"
outline = "cff"
location = { wght = 700, wdth = 85 }

[[profile]]
name = "wide"
location = { wdth = 85 }
"#,
    );
    let variable = build(dir.path(), &manifest, None);
    let near = |a: &[[i32; 2]], b: &[[i32; 2]], what: &str| {
        assert_eq!(a.len(), b.len(), "{what}");
        for (a, b) in a.iter().flatten().zip(b.iter().flatten()) {
            // 0.5 in 1/64 units, and one for the reader's own rounding.
            assert!((a - b).abs() <= 33, "{what}: {a} {b}");
        }
    };
    let at = [(b"wght", 700.0), (b"wdth", 85.0)];
    let place = "wght=700,wdth=85";
    let fixed = build(dir.path(), &manifest, Some("glyf"));
    // A2
    for tag in VARIABLE_TABLES {
        assert!(!tags(&fixed).contains(tag), "{tag}");
    }
    let wide = build(dir.path(), &manifest, Some("wide"));
    assert!(tags(&wide).contains("fvar"));
    for glyph in 0..=GLYPHS.len() as u32 {
        let expected = points(&variable, glyph, &at);
        near(&points(&fixed, glyph, &[]), &expected, "glyf");
        near(&points(&wide, glyph, &at[..1]), &expected, "wide");
    }
    let cff = build(dir.path(), &manifest, Some("cff"));
    assert!(tags(&cff).contains("CFF "));
    for bytes in [&fixed, &cff] {
        for text in ["V", "i", "VA", "Vi"] {
            for (own, varied) in shaped(bytes, text, "", "")
                .iter()
                .zip(shaped(&variable, text, "", place))
            {
                assert_eq!(own.0, varied.0, "{text}");
                assert!((own.1 - varied.1).abs() <= 1, "{text}: {own:?} {varied:?}");
            }
        }
    }
    let os2 = table(&fixed, b"OS/2");
    assert_eq!(i16_at(os2, 4), 700);
    let font = Font::new(&variable, 0).unwrap();
    let location = Location::new(&font, None, &[Variation::parse("wght=700").unwrap()]);
    let height = font
        .instance(&location)
        .metrics_variation(sofel_font::read::Tag::new(b"xhgt"));
    assert_eq!(i16_at(os2, 86), height.round() as i16);
}

#[test]
fn adr0087_i3_static_fixes_the_other_axes_at_their_defaults() {
    let dir = folder();
    let manifest = sample(
        "[[profile]]\nname = \"plain\"\nstatic = true\nfamily = \"Test Text\"\nstyle = \"Bold\"\nweight = 650\nwidth = 4\n",
    );
    let variable = build(dir.path(), &manifest, None);
    let font = build(dir.path(), &manifest, Some("plain"));
    for tag in VARIABLE_TABLES {
        assert!(!tags(&font).contains(tag), "{tag}");
    }
    for glyph in 0..=GLYPHS.len() as u32 {
        assert_eq!(points(&font, glyph, &[]), points(&variable, glyph, &[]));
    }
    let face = &probe::inspect(&target(&font)).unwrap().faces[0];
    assert_eq!(face.family.as_deref(), Some("Test Text"));
    assert_eq!(face.style.as_deref(), Some("Bold"));
    assert_eq!(face.postscript_name.as_deref(), Some("Test-Text-Bold"));
    let os2 = table(&font, b"OS/2");
    assert_eq!([i16_at(os2, 4), i16_at(os2, 6)], [650, 4]);
    assert_eq!(i16_at(os2, 62), 0xA0);
    assert_eq!(i16_at(table(&font, b"head"), 44), 1);
}

/// The glyph names of a text, from the glyph order of the profile.
fn names(font: &[u8], glyphs: &[&str], text: &str, features: &str) -> Vec<String> {
    shaped(font, text, features, "")
        .iter()
        .map(|(glyph, _)| glyphs[*glyph as usize].to_owned())
        .collect()
}

#[test]
fn adr0087_i4_i5_a_profile_keeps_its_features_and_what_they_reach() {
    let dir = folder();
    let whole: Vec<&str> = std::iter::once(".notdef")
        .chain(GLYPHS.iter().map(|(name, _)| *name))
        .collect();
    let without = |names: &[&str]| -> Vec<&str> {
        whole
            .iter()
            .copied()
            .filter(|name| !names.contains(name))
            .collect()
    };
    let cases: [(&str, &[&str], Vec<&str>); 5] = [
        ("features = []", &[], without(&["A_V", "A.alt"])),
        (
            "features = [\"liga\", \"kern\"]",
            &["kern", "liga"],
            without(&["A.alt"]),
        ),
        // `aalt` still offers the alternate of the dropped ss01.
        ("features = [\"aalt\"]", &["aalt"], without(&["A_V"])),
        ("features = [\"ss01\"]", &["ss01"], without(&["A_V"])),
        (
            "drop_features = [\"liga\"]",
            &["aalt", "kern", "salt", "ss01"],
            without(&["A_V"]),
        ),
    ];
    let texts = ["AV", " AV ", "\u{A0}AV\u{A0}", "VA", "AVA", "A i"];
    for (features, kept, order) in cases {
        let manifest = sample(&format!("[[profile]]\nname = \"p\"\n{features}\n"));
        let variable = build(dir.path(), &manifest, None);
        let font = build(dir.path(), &manifest, Some("p"));
        let expected: BTreeSet<String> = kept.iter().map(|tag| (*tag).to_owned()).collect();
        assert_eq!(feature_tags(&font), expected, "{features}");
        let tables = tags(&font);
        assert_eq!(tables.contains("GPOS"), kept.contains(&"kern"));
        assert_eq!(
            tables.contains("GSUB"),
            kept.iter().any(|tag| *tag != "kern")
        );
        let face = &probe::inspect(&target(&font)).unwrap().faces[0];
        assert_eq!(face.glyph_count, Some(order.len() as u16), "{features}");
        for text in texts {
            // The kept features on, and every other one off.
            let request: Vec<String> = ["liga", "kern", "aalt", "ss01", "salt"]
                .iter()
                .map(|tag| format!("{}{tag}", if kept.contains(tag) { "+" } else { "-" }))
                .collect();
            let request = request.join(",");
            assert_eq!(
                names(&font, &order, text, &request),
                names(&variable, &whole, text, &request),
                "{features} {text:?}"
            );
            let advances = |font: &[u8]| -> Vec<i32> {
                shaped(font, text, &request, "wght=900")
                    .iter()
                    .map(|glyph| glyph.1)
                    .collect()
            };
            assert_eq!(advances(&font), advances(&variable), "{features} {text:?}");
        }
    }
}

#[test]
fn adr0087_i4_a_kept_feature_stays_when_only_a_dropped_one_reaches_it() {
    let dir = folder();
    let manifest = sample(
        "[[alternate]]\nglyph = \"A.alt\"\nalternate = \"A_V\"\nfeature = \"ss02\"\n\n[[profile]]\nname = \"p\"\nfeatures = [\"ss02\"]\n",
    );
    let font = build(dir.path(), &manifest, Some("p"));
    assert_eq!(feature_tags(&font), BTreeSet::from(["ss02".to_owned()]));
}

// ---------------------------------------------------------------------------
// shape and render

fn rendered(bytes: &[u8], at: &str) -> Vec<u8> {
    let request = RenderRequest {
        ppem: NonZeroU16::new(48).unwrap(),
        subject: Subject::Text(ShapeRequest {
            text: "AVi".into(),
            ..ShapeRequest::default()
        }),
        color: None,
    };
    probe::render_at(&target(bytes), &request, &Variations::parse(at).unwrap())
        .unwrap()
        .png()
}

#[test]
fn adr0087_a1_the_rendered_image_changes_with_the_axis_values() {
    let dir = folder();
    let font = build(dir.path(), &sample(""), None);
    let images: BTreeSet<_> = ["", "wght=700", "wght=900", "wdth=75", "wght=900,wdth=75"]
        .iter()
        .map(|at| rendered(&font, at))
        .collect();
    assert_eq!(images.len(), 5);
    // A value outside the axis is at its end.
    assert_eq!(rendered(&font, "wght=2000"), rendered(&font, "wght=900"));
    assert_eq!(
        rendered(&font, "wdth=1 wght=0"),
        rendered(&font, "wdth=75,wght=100")
    );
}

#[test]
fn adr0087_wrong_axis_values_are_invalid_shape_options() {
    for list in ["wght", "wght=", "wght=bold", "wght=nan", "weight=700"] {
        assert_eq!(
            Variations::parse(list).unwrap_err().code,
            "invalid_shape_option",
            "{list}"
        );
    }
    let dir = folder();
    let request = ShapeRequest {
        text: "A".into(),
        ..ShapeRequest::default()
    };
    for (manifest, list) in [
        (sample(""), "slnt=1"),
        (
            head("")
                + &glyph_tables()
                    .replace("glyphs/A.svg", "glyphs/i.svg")
                    .replace("glyphs/A.alt.svg", "glyphs/i.svg"),
            "wght=700",
        ),
    ] {
        let font = build(dir.path(), &manifest, None);
        let error = probe::shape_at(&target(&font), &request, &Variations::parse(list).unwrap())
            .unwrap_err();
        assert_eq!(error.code, "invalid_shape_option");
    }
}
