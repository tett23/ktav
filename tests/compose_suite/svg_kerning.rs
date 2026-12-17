//! ADR 0050: kern pairs in fonts built from SVG. A `[[kerning]]` entry
//! becomes a pair of a PairPos format 1 subtable in the one `kern` lookup
//! of the output `GPOS`. The tests shape the output with `ktav font
//! shape`'s shaping, read the OS/2 table, and check the manifest errors.
//! The layout of the `GPOS` itself is checked by the unit tests of
//! `compose_layout` (ADR 0050 I1 to I5).
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::probe::{self, ShapeRequest, Target};
use ktav_fonts::tempfile::{self, TempDir};
use std::fs;

// ---------------------------------------------------------------------------
// Building

const HEAD: &str = "[font]\nfamily = \"Test\"\nversion = \"1.000\"\n";

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M10 10 H90 V90 H10 Z"/></svg>"#;

const COLOR: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect x="10" y="10" width="50" height="50" fill="#ff0000"/><rect x="40" y="40" width="50" height="50" fill="#0000ff"/></svg>"##;

fn glyph(name: &str, codepoint: Option<&str>, advance: u16) -> String {
    let codepoint = codepoint.map_or(String::new(), |code| format!("codepoint = \"{code}\"\n"));
    format!("[[glyph]]\nname = \"{name}\"\nsvg = \"g.svg\"\n{codepoint}advance = {advance}\n")
}

fn kerning(left: &str, right: &str, value: &str) -> String {
    format!("[[kerning]]\nleft = \"{left}\"\nright = \"{right}\"\nvalue = {value}\n")
}

/// `t` (U+0074, 500), `o` (U+006F, 600), `f` (U+0066, 300), `i` (U+0069,
/// 250) and the ligature glyph `f_i` (550), with the ligature `f i`.
fn glyphs() -> String {
    [
        glyph("t", Some("U+0074"), 500),
        glyph("o", Some("U+006F"), 600),
        glyph("f", Some("U+0066"), 300),
        glyph("i", Some("U+0069"), 250),
        glyph("f_i", None, 550),
        "[[ligature]]\ncomponents = [\"f\", \"i\"]\nglyph = \"f_i\"\n".to_owned(),
    ]
    .concat()
}

/// Writes the manifest and the SVGs into a new folder and builds into
/// `out` in it. A built font is checked with `sofel_validate` (I8); after
/// an error, `out` and any staging folder are absent (I7).
fn try_build(manifest: &str) -> (TempDir, ktav_fonts::Result<Vec<u8>>) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("g.svg"), SQUARE).unwrap();
    fs::write(dir.path().join("color.svg"), COLOR).unwrap();
    fs::write(dir.path().join("font.toml"), manifest).unwrap();
    let out = dir.path().join("out");
    let result = Manifest::from_path(&dir.path().join("font.toml"))
        .and_then(|manifest| glyphs::build(&manifest, &out))
        .map(|_| fs::read(out.join("font.otf")).unwrap());
    match &result {
        Ok(bytes) => validated(bytes),
        Err(_) => {
            assert!(!out.exists(), "an error left {}", out.display());
            let staged: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with(".ktav"))
                .collect();
            assert!(staged.is_empty(), "staging left: {staged:?}");
        }
    }
    (dir, result)
}

fn build(manifest: &str) -> Vec<u8> {
    match try_build(manifest).1 {
        Ok(bytes) => bytes,
        Err(error) => panic!("{}: {}", error.code, error.message),
    }
}

fn code(manifest: &str) -> String {
    match try_build(manifest).1 {
        Ok(_) => panic!("the build succeeded:\n{manifest}"),
        Err(error) => error.code,
    }
}

/// I8: `sofel_validate` reports nothing.
fn validated(bytes: &[u8]) {
    let validation = probe::validate(&Target {
        source: "font.otf".into(),
        bytes: bytes.to_vec(),
        face: None,
    });
    assert!(
        validation.findings.is_empty(),
        "findings: {:#?}",
        validation.findings
    );
}

// ---------------------------------------------------------------------------
// Reading

fn table<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let count = u16_at(bytes, 4) as usize;
    (0..count).find_map(|i| {
        let record = 12 + 16 * i;
        (&bytes[record..record + 4] == tag).then(|| {
            let offset = u32_at(bytes, record + 8) as usize;
            let length = u32_at(bytes, record + 12) as usize;
            &bytes[offset..offset + length]
        })
    })
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

/// The `hmtx` advance of a glyph.
fn hmtx_advance(bytes: &[u8], glyph: u32) -> i32 {
    let metrics = usize::from(u16_at(table(bytes, b"hhea").unwrap(), 34));
    let index = (glyph as usize).min(metrics - 1);
    i32::from(u16_at(table(bytes, b"hmtx").unwrap(), index * 4))
}

fn max_context(bytes: &[u8]) -> u16 {
    u16_at(table(bytes, b"OS/2").unwrap(), 94)
}

/// The glyph ids and `x_advance`s of `text`, shaped without `features`
/// (sofel-shape enables `kern` by default).
fn shaped(bytes: &[u8], text: &str) -> Vec<(u32, i32)> {
    probe::shape(
        &Target {
            source: "font.otf".into(),
            bytes: bytes.to_vec(),
            face: None,
        },
        &ShapeRequest {
            text: text.into(),
            ..ShapeRequest::default()
        },
    )
    .unwrap()
    .glyphs
    .into_iter()
    .map(|glyph| (glyph.glyph_id, glyph.x_advance))
    .collect()
}

// Glyph ids with the generated `.notdef`.
const T: u32 = 1;
const O: u32 = 2;
const F_I: u32 = 5;

// ---------------------------------------------------------------------------
// I6: shaping

#[test]
fn adr0050_i6_a_kerned_pair_adds_the_value_to_the_left_advance() {
    let bytes = build(&format!("{HEAD}{}{}", glyphs(), kerning("t", "o", "-40")));
    let glyphs = shaped(&bytes, "to");
    assert_eq!(
        glyphs,
        [
            (T, hmtx_advance(&bytes, T) - 40),
            (O, hmtx_advance(&bytes, O))
        ]
    );
    assert_eq!(glyphs[0].1, 460);
}

#[test]
fn adr0050_i6_a_pair_outside_the_kerning_keeps_the_hmtx_advance() {
    let bytes = build(&format!("{HEAD}{}{}", glyphs(), kerning("t", "o", "-40")));
    assert_eq!(
        shaped(&bytes, "ot"),
        [(O, hmtx_advance(&bytes, O)), (T, hmtx_advance(&bytes, T))]
    );
}

#[test]
fn adr0050_i4_i6_a_pair_of_the_same_glyph_is_kerned() {
    let bytes = build(&format!("{HEAD}{}{}", glyphs(), kerning("o", "o", "-30")));
    assert_eq!(
        shaped(&bytes, "ooo"),
        [(O, 570), (O, 570), (O, hmtx_advance(&bytes, O))]
    );
}

#[test]
fn adr0050_i4_i6_a_ligature_glyph_is_kerned_with_the_glyph_after_it() {
    let bytes = build(&format!("{HEAD}{}{}", glyphs(), kerning("f_i", "t", "25")));
    assert_eq!(
        shaped(&bytes, "fit"),
        [
            (F_I, hmtx_advance(&bytes, F_I) + 25),
            (T, hmtx_advance(&bytes, T))
        ]
    );
    assert_eq!(shaped(&bytes, "fit")[0].1, 575);
}

// ---------------------------------------------------------------------------
// ADR 0051 I1 (formerly ADR 0050 I9): OS/2 usMaxContext

#[test]
fn adr0051_i1_one_kerning_pair_without_ligatures_gives_a_max_context_of_two() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyph("t", Some("U+0074"), 500),
        glyph("o", Some("U+006F"), 600),
        kerning("t", "o", "-40")
    );
    assert_eq!(max_context(&build(&manifest)), 2);
}

#[test]
fn adr0051_i1_a_ligature_of_three_components_keeps_a_max_context_of_three() {
    let manifest = format!(
        "{HEAD}{}{}{}{}{}",
        glyph("t", Some("U+0074"), 500),
        glyph("o", Some("U+006F"), 600),
        glyph("t_o_t", None, 900),
        "[[ligature]]\ncomponents = [\"t\", \"o\", \"t\"]\nglyph = \"t_o_t\"\n",
        kerning("t", "o", "-40")
    );
    assert_eq!(max_context(&build(&manifest)), 3);
}

#[test]
fn adr0051_i1_an_alternate_with_kerning_gives_a_max_context_of_two() {
    let manifest = format!(
        "{HEAD}{}{}{}{}{}",
        glyph("t", Some("U+0074"), 500),
        glyph("o", Some("U+006F"), 600),
        glyph("o.alt", None, 600),
        "[[alternate]]\nglyph = \"o\"\nalternate = \"o.alt\"\nfeature = \"ss01\"\n",
        kerning("t", "o.alt", "-40")
    );
    assert_eq!(max_context(&build(&manifest)), 2);
}

#[test]
fn adr0051_i1_without_kerning_the_max_context_is_unchanged() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyph("t", Some("U+0074"), 500),
        glyph("o", Some("U+006F"), 600)
    );
    assert_eq!(max_context(&build(&manifest)), 0);
}

// ---------------------------------------------------------------------------
// I7: errors

fn kerned(entry: &str) -> String {
    format!("{HEAD}{}{entry}", glyphs())
}

#[test]
fn adr0050_i7_a_zero_value_is_invalid_manifest() {
    assert_eq!(code(&kerned(&kerning("t", "o", "0"))), "invalid_manifest");
}

#[test]
fn adr0050_i7_values_outside_the_range_are_invalid_manifest() {
    for value in ["32768", "-32769", "1.5", "-40.0", "\"-40\""] {
        assert_eq!(
            code(&kerned(&kerning("t", "o", value))),
            "invalid_manifest",
            "value = {value}"
        );
    }
}

#[test]
fn adr0050_i7_a_missing_key_is_invalid_manifest() {
    for entry in [
        "[[kerning]]\nright = \"o\"\nvalue = -40\n",
        "[[kerning]]\nleft = \"t\"\nvalue = -40\n",
        "[[kerning]]\nleft = \"t\"\nright = \"o\"\n",
    ] {
        assert_eq!(code(&kerned(entry)), "invalid_manifest", "{entry}");
    }
}

#[test]
fn adr0050_i7_an_unknown_key_is_invalid_manifest() {
    let entry = format!("{}class = \"round\"\n", kerning("t", "o", "-40"));
    assert_eq!(code(&kerned(&entry)), "invalid_manifest");
}

#[test]
fn adr0050_i7_notdef_is_invalid_manifest_with_or_without_its_glyph() {
    let notdef = glyph(".notdef", None, 500);
    for (glyphs, entry) in [
        (notdef.clone(), kerning(".notdef", "o", "-40")),
        (notdef, kerning("t", ".notdef", "-40")),
        (String::new(), kerning(".notdef", "o", "-40")),
        (String::new(), kerning("t", ".notdef", "-40")),
    ] {
        assert_eq!(
            code(&format!("{HEAD}{glyphs}{}{entry}", self::glyphs())),
            "invalid_manifest",
            "{glyphs}{entry}"
        );
    }
}

#[test]
fn adr0050_i7_a_missing_glyph_is_unknown_glyph() {
    assert_eq!(code(&kerned(&kerning("t", "x", "-40"))), "unknown_glyph");
    assert_eq!(code(&kerned(&kerning("x", "o", "-40"))), "unknown_glyph");
}

#[test]
fn adr0050_i7_a_color_layer_glyph_is_unknown_glyph() {
    let manifest = format!(
        "{HEAD}{}[[glyph]]\nname = \"a\"\nsvg = \"color.svg\"\ncodepoint = \"U+0061\"\n{}",
        glyphs(),
        kerning("a.layer0", "o", "-40")
    );
    // Without the kerning the color glyph builds with its layers.
    build(&format!(
        "{HEAD}{}[[glyph]]\nname = \"a\"\nsvg = \"color.svg\"\ncodepoint = \"U+0061\"\n",
        glyphs()
    ));
    assert_eq!(code(&manifest), "unknown_glyph");
}

#[test]
fn adr0050_i7_a_repeated_pair_is_duplicate_kerning() {
    for second in ["-40", "-20"] {
        let entries = format!("{}{}", kerning("t", "o", "-40"), kerning("t", "o", second));
        assert_eq!(code(&kerned(&entries)), "duplicate_kerning", "{second}");
    }
}

#[test]
fn adr0050_i7_the_reverse_pair_is_not_a_duplicate() {
    let entries = format!("{}{}", kerning("t", "o", "-40"), kerning("o", "t", "-20"));
    let bytes = build(&kerned(&entries));
    assert_eq!(
        shaped(&bytes, "ot"),
        [
            (O, hmtx_advance(&bytes, O) - 20),
            (T, hmtx_advance(&bytes, T))
        ]
    );
}
