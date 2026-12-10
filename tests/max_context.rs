//! ADR 0051: the OS/2 `usMaxContext` of a font built from SVG counts the
//! lookahead glyph of a word ligature. I1 checks the value against the
//! table of the ADR; I2 reads the output `GSUB` and `GPOS` bytes in the
//! test and computes the value of fontTools' `maxContextCalc` table.
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::tempfile;
use std::fs;

// ---------------------------------------------------------------------------
// Building

const HEAD: &str = "[font]\nfamily = \"Test\"\nversion = \"1.000\"\n";

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M10 10 H90 V90 H10 Z"/></svg>"#;

fn glyph(name: &str, extra: &str) -> String {
    format!("[[glyph]]\nname = \"{name}\"\nsvg = \"g.svg\"\n{extra}\n")
}

fn ligature(components: &[&str], glyph: &str, extra: &str) -> String {
    let components: Vec<String> = components.iter().map(|c| format!("\"{c}\"")).collect();
    format!(
        "[[ligature]]\ncomponents = [{}]\nglyph = \"{glyph}\"\n{extra}\n",
        components.join(", ")
    )
}

fn word(components: &[&str], glyph: &str) -> String {
    ligature(components, glyph, "boundary = \"word\"")
}

const ALTERNATE: &str = "[[alternate]]\nglyph = \"a\"\nalternate = \"a.alt\"\nfeature = \"ss01\"\n";

const KERNING: &str = "[[kerning]]\nleft = \"a\"\nright = \"n\"\nvalue = -40\n";

/// `space` (U+0020), `a` (U+0061), `n` (U+006E), `x` (U+0078), and the
/// glyphs without codepoints that the entries of the rows use.
fn glyphs() -> String {
    [
        glyph("space", "codepoint = \"U+0020\""),
        glyph("a", "codepoint = \"U+0061\""),
        glyph("n", "codepoint = \"U+006E\""),
        glyph("x", "codepoint = \"U+0078\""),
        glyph("a.alt", ""),
        glyph("an", ""),
        glyph("anx", ""),
        glyph("anxa", ""),
        glyph("w_an", ""),
        glyph("w_anx", ""),
    ]
    .concat()
}

fn build(entries: &[String]) -> Vec<u8> {
    let manifest = format!("{HEAD}{}{}", glyphs(), entries.concat());
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("g.svg"), SQUARE).unwrap();
    fs::write(dir.path().join("font.toml"), &manifest).unwrap();
    let out = dir.path().join("out");
    match Manifest::from_path(&dir.path().join("font.toml"))
        .and_then(|manifest| glyphs::build(&manifest, &out))
    {
        Ok(_) => fs::read(out.join("font.otf")).unwrap(),
        Err(error) => panic!("{}: {}\n{manifest}", error.code, error.message),
    }
}

/// The rows of the ADR's boundary table: a name, the entries, and the
/// expected `usMaxContext`.
fn rows() -> Vec<(&'static str, Vec<String>, u16)> {
    vec![
        ("nothing", vec![], 0),
        ("an alternate only", vec![ALTERNATE.to_owned()], 1),
        (
            "a plain ligature of two without boundary",
            vec![ligature(&["a", "n"], "an", "")],
            2,
        ),
        (
            "a plain ligature of two with boundary none",
            vec![ligature(&["a", "n"], "an", "boundary = \"none\"")],
            2,
        ),
        ("a word ligature of two", vec![word(&["a", "n"], "w_an")], 3),
        (
            "a word ligature of three",
            vec![word(&["a", "n", "x"], "w_anx")],
            4,
        ),
        (
            "a word ligature of two and a plain ligature of three",
            vec![
                word(&["a", "n"], "w_an"),
                ligature(&["a", "n", "x"], "anx", ""),
            ],
            3,
        ),
        (
            "a word ligature of two and a plain ligature of four",
            vec![
                word(&["a", "n"], "w_an"),
                ligature(&["a", "n", "x", "a"], "anxa", ""),
            ],
            4,
        ),
        (
            "a word ligature of two and kerning",
            vec![word(&["a", "n"], "w_an"), KERNING.to_owned()],
            3,
        ),
        ("kerning only", vec![KERNING.to_owned()], 2),
    ]
}

// ---------------------------------------------------------------------------
// Reading

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

fn table<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let count = usize::from(u16_at(bytes, 4));
    (0..count).find_map(|i| {
        let record = 12 + 16 * i;
        (&bytes[record..record + 4] == tag).then(|| {
            let offset = u32_at(bytes, record + 8) as usize;
            let length = u32_at(bytes, record + 12) as usize;
            &bytes[offset..offset + length]
        })
    })
}

/// The OS/2 `usMaxContext` at byte 94.
fn max_context(bytes: &[u8]) -> u16 {
    u16_at(table(bytes, b"OS/2").unwrap(), 94)
}

/// The 16-bit offsets of an array of `count` at `at`, from `base`.
fn offsets(data: &[u8], base: usize, at: usize, count: usize) -> Vec<usize> {
    (0..count)
        .map(|i| base + usize::from(u16_at(data, at + 2 * i)))
        .collect()
}

/// Every subtable of a layout table as (lookup type, subtable offset in the
/// table), with the extension lookups (`extension` is 7 in GSUB and 9 in
/// GPOS) replaced by the lookup they hold.
fn subtables(data: &[u8], extension: u16) -> Vec<(u16, usize)> {
    let list = usize::from(u16_at(data, 8));
    offsets(data, list, list + 2, usize::from(u16_at(data, list)))
        .into_iter()
        .flat_map(|lookup| {
            let kind = u16_at(data, lookup);
            let count = usize::from(u16_at(data, lookup + 4));
            offsets(data, lookup, lookup + 6, count)
                .into_iter()
                .map(move |subtable| {
                    if kind == extension {
                        assert_eq!(u16_at(data, subtable), 1, "extension format");
                        (
                            u16_at(data, subtable + 2),
                            subtable + u32_at(data, subtable + 4) as usize,
                        )
                    } else {
                        (kind, subtable)
                    }
                })
        })
        .collect()
}

/// The largest component count of a ligature substitution subtable.
fn ligature_components(data: &[u8], subtable: usize) -> u16 {
    assert_eq!(u16_at(data, subtable), 1, "ligature format");
    let sets = usize::from(u16_at(data, subtable + 4));
    offsets(data, subtable, subtable + 6, sets)
        .into_iter()
        .flat_map(|set| offsets(data, set, set + 2, usize::from(u16_at(data, set))))
        .map(|ligature| u16_at(data, ligature + 2))
        .max()
        .unwrap_or(0)
}

/// The input and lookahead glyph counts of the rules of a chained context
/// subtable, read for formats 1, 2 and 3.
fn chain_counts(data: &[u8], subtable: usize) -> Vec<(u16, u16)> {
    // A chained rule: backtrack count and glyphs, input count (with the
    // first glyph) and the other glyphs, lookahead count.
    let rule = |at: usize| {
        let backtrack = usize::from(u16_at(data, at));
        let input_at = at + 2 + 2 * backtrack;
        let input = u16_at(data, input_at);
        let lookahead = u16_at(data, input_at + 2 * usize::from(input));
        (input, lookahead)
    };
    match u16_at(data, subtable) {
        1 | 2 => {
            let sets_at = subtable + if u16_at(data, subtable) == 1 { 4 } else { 10 };
            let sets = usize::from(u16_at(data, sets_at));
            (0..sets)
                .map(|i| u16_at(data, sets_at + 2 + 2 * i))
                .filter(|offset| *offset != 0)
                .flat_map(|offset| {
                    let set = subtable + usize::from(offset);
                    offsets(data, set, set + 2, usize::from(u16_at(data, set)))
                })
                .map(rule)
                .collect()
        }
        3 => {
            let backtrack = usize::from(u16_at(data, subtable + 2));
            let input_at = subtable + 4 + 2 * backtrack;
            let input = u16_at(data, input_at);
            let lookahead = u16_at(data, input_at + 2 + 2 * usize::from(input));
            vec![(input, lookahead)]
        }
        format => panic!("chained context format {format}"),
    }
}

/// fontTools' `maxContextCalc` value of one subtable.
fn subtable_context(data: &[u8], gsub: bool, kind: u16, subtable: usize) -> u16 {
    match (gsub, kind) {
        (true, 1..=3) | (false, 1) => 1,
        (false, 2) => 2,
        (true, 4) => ligature_components(data, subtable),
        (true, 6) | (false, 8) => chain_counts(data, subtable)
            .into_iter()
            .map(|(input, lookahead)| input + lookahead)
            .max()
            .unwrap_or(0),
        (true, 5) | (false, 7) => panic!("contextual lookup type {kind} is not written by ktav"),
        (true, 8) => {
            let backtrack = usize::from(u16_at(data, subtable + 4));
            1 + u16_at(data, subtable + 6 + 2 * backtrack)
        }
        _ => 0,
    }
}

/// fontTools' `maxContextCalc` over the `GSUB` and `GPOS` of a font.
fn computed_context(bytes: &[u8]) -> u16 {
    [(b"GSUB", true, 7), (b"GPOS", false, 9)]
        .into_iter()
        .filter_map(|(tag, gsub, extension)| table(bytes, tag).map(|data| (data, gsub, extension)))
        .flat_map(|(data, gsub, extension)| {
            subtables(data, extension)
                .into_iter()
                .map(move |(kind, subtable)| subtable_context(data, gsub, kind, subtable))
        })
        .max()
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// I1, I2

#[test]
fn adr0051_i1_max_context_is_the_largest_value_of_the_matching_rows() {
    let failures: Vec<String> = rows()
        .into_iter()
        .map(|(name, entries, expected)| (name, max_context(&build(&entries)), expected))
        .filter(|(_, actual, expected)| actual != expected)
        .map(|(name, actual, expected)| format!("{name}: {actual}, expected {expected}"))
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn adr0051_i2_max_context_equals_the_max_context_calc_of_the_lookups() {
    let failures: Vec<String> = rows()
        .into_iter()
        .map(|(name, entries, _)| {
            let bytes = build(&entries);
            (name, max_context(&bytes), computed_context(&bytes))
        })
        .filter(|(_, actual, computed)| actual != computed)
        .map(|(name, actual, computed)| format!("{name}: {actual}, computed {computed}"))
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn adr0051_i2_the_word_ligature_lookups_are_read_as_type6_and_type4() {
    // The reader must see the chained and ligature subtables of a word
    // ligature through the extension lookups, so I2 is not vacuous.
    let bytes = build(&[word(&["a", "n", "x"], "w_anx")]);
    let gsub = table(&bytes, b"GSUB").unwrap();
    let kinds: Vec<u16> = subtables(gsub, 7)
        .into_iter()
        .map(|(kind, _)| kind)
        .collect();
    assert!(kinds.contains(&6) && kinds.contains(&4), "{kinds:?}");
    assert_eq!(computed_context(&bytes), 4);
}
