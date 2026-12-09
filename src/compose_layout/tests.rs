//! ADR 0050 I1 to I5: the `GPOS` of fonts built from SVG with
//! `[[kerning]]`, read back with `read_layout`. Every built font is also
//! checked with `sofel_validate` (ADR 0050 I8).

use super::*;
use crate::glyphs::{self, Manifest};
use std::fs;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M10 10 H90 V90 H10 Z"/></svg>"#;

const HEAD: &str = "[font]\nfamily = \"Test\"\nversion = \"1.000\"\n";

fn glyph(name: &str) -> String {
    format!("[[glyph]]\nname = \"{name}\"\nsvg = \"g.svg\"\nadvance = 500\n")
}

fn kerning(left: &str, right: &str, value: i32) -> String {
    format!("[[kerning]]\nleft = \"{left}\"\nright = \"{right}\"\nvalue = {value}\n")
}

/// Builds a manifest and returns the font, checked with `sofel_validate`.
fn build(manifest: &str) -> Vec<u8> {
    let dir = crate::tempfile::tempdir().unwrap();
    fs::write(dir.path().join("g.svg"), SQUARE).unwrap();
    let manifest = Manifest::parse(manifest, dir.path())
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let out = dir.path().join("out");
    glyphs::build(&manifest, &out)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let bytes = fs::read(out.join("font.otf")).unwrap();
    let validation = crate::probe::validate(&crate::probe::Target {
        source: "font.otf".to_owned(),
        bytes: bytes.clone(),
        face: None,
    });
    assert!(
        validation.findings.is_empty(),
        "ADR 0050 I8: {:#?}",
        validation.findings
    );
    bytes
}

fn gpos(bytes: &[u8]) -> Option<SourceLayout> {
    read_gpos(&FontRef::new(bytes).unwrap()).unwrap()
}

/// The lookup types in the output's `GPOS` lookup list, before the
/// extension lookups are followed.
fn outer_lookup_types(bytes: &[u8]) -> Vec<u16> {
    let u16_at = |data: &[u8], at: usize| u16::from_be_bytes([data[at], data[at + 1]]);
    let u32_at = |data: &[u8], at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
    let count = usize::from(u16_at(bytes, 4));
    let gpos = (0..count)
        .find_map(|i| {
            let record = 12 + 16 * i;
            (&bytes[record..record + 4] == b"GPOS").then(|| {
                let offset = u32_at(bytes, record + 8) as usize;
                &bytes[offset..offset + u32_at(bytes, record + 12) as usize]
            })
        })
        .unwrap();
    let list = usize::from(u16_at(gpos, 8));
    (0..usize::from(u16_at(gpos, list)))
        .map(|index| u16_at(gpos, list + usize::from(u16_at(gpos, list + 2 + index * 2))))
        .collect()
}

/// The pairs of a lookup in subtable order: left, right and the values.
fn pairs(lookup: &SourceLookup) -> Vec<(u16, u16, [i16; 4], [i16; 4])> {
    lookup
        .subtables
        .iter()
        .flat_map(|subtable| -> Vec<(u16, u16, [i16; 4], [i16; 4])> {
            match subtable {
                SourceSubtable::PairGlyphs { sets, .. } => sets
                    .iter()
                    .flat_map(|(first, set)| {
                        set.iter()
                            .map(|(second, one, two)| (*first, *second, one.values, two.values))
                    })
                    .collect(),
                other => panic!("not a PairPos format 1 subtable: {other:?}"),
            }
        })
        .collect()
}

/// The XAdvance pairs `(left, right, value)` that I4 expects.
fn advances(pairs: &[(u16, u16, i16)]) -> Vec<(u16, u16, [i16; 4], [i16; 4])> {
    pairs
        .iter()
        .map(|(left, right, value)| (*left, *right, [0, 0, *value, 0], [0; 4]))
        .collect()
}

/// I3: every subtable is format 1 with the ValueFormats 0x0004 and 0.
fn assert_formats(lookup: &SourceLookup) {
    assert!(!lookup.subtables.is_empty());
    for subtable in &lookup.subtables {
        match subtable {
            SourceSubtable::PairGlyphs { formats, .. } => assert_eq!(*formats, (4, 0)),
            other => panic!("not a PairPos format 1 subtable: {other:?}"),
        }
    }
}

/// I5: the first glyphs and the glyphs of each set ascend.
fn assert_ascending(lookup: &SourceLookup) {
    let firsts: Vec<u16> = lookup
        .subtables
        .iter()
        .flat_map(|subtable| match subtable {
            SourceSubtable::PairGlyphs { sets, .. } => {
                sets.iter().map(|(first, _)| *first).collect::<Vec<_>>()
            }
            _ => Vec::new(),
        })
        .collect();
    assert!(
        firsts.windows(2).all(|pair| pair[0] < pair[1]),
        "{firsts:?}"
    );
    for subtable in &lookup.subtables {
        if let SourceSubtable::PairGlyphs { sets, .. } = subtable {
            for (first, set) in sets {
                let seconds: Vec<u16> = set.iter().map(|(second, _, _)| *second).collect();
                assert!(
                    seconds.windows(2).all(|pair| pair[0] < pair[1]),
                    "{first}: {seconds:?}"
                );
            }
        }
    }
}

#[test]
fn adr0050_i1_a_manifest_without_kerning_has_no_gpos() {
    let manifest = format!(
        "{HEAD}{}{}[[ligature]]\ncomponents = [\"t\", \"o\"]\nglyph = \"o\"\n",
        glyph("t"),
        glyph("o")
    );
    let bytes = build(&manifest);
    assert!(gpos(&bytes).is_none());
}

#[test]
fn adr0050_i2_i3_i4_one_pair_is_one_kern_lookup_in_dflt_and_latn() {
    // Glyphs: .notdef 0, t 1, o 2.
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyph("t"),
        glyph("o"),
        kerning("t", "o", -40)
    );
    let bytes = build(&manifest);
    let gpos = gpos(&bytes).expect("a GPOS");
    // I2: one lookup, an extension lookup of type 2 with the flag 0,
    // registered as `kern` in the default language systems of DFLT and
    // latn only.
    assert_eq!(outer_lookup_types(&bytes), [9]);
    assert_eq!(gpos.lookups.len(), 1);
    assert_eq!(gpos.lookups[0].kind, 2);
    assert_eq!(gpos.lookups[0].flag, 0);
    assert_eq!(gpos.features, [(*b"kern", vec![0])]);
    assert_eq!(
        gpos.scripts.keys().copied().collect::<Vec<_>>(),
        [*b"DFLT", *b"latn"]
    );
    for script in gpos.scripts.values() {
        assert!(script.languages.is_empty());
        let default = script.default.as_ref().expect("a default language system");
        assert_eq!(default.required, None);
        assert_eq!(default.features, [0]);
    }
    // I3 and I4.
    assert_formats(&gpos.lookups[0]);
    assert_eq!(pairs(&gpos.lookups[0]), advances(&[(1, 2, -40)]));
}

#[test]
fn adr0050_i4_i5_pairs_ascend_by_glyph_id_whatever_the_manifest_order() {
    // Glyphs: .notdef 0, a 1, b 2, c 3, d 4.
    let manifest = format!(
        "{HEAD}{}{}{}{}{}{}{}{}",
        glyph("a"),
        glyph("b"),
        glyph("c"),
        glyph("d"),
        kerning("c", "d", 10),
        kerning("a", "d", -30),
        kerning("a", "c", -20),
        kerning("a", "b", -10),
    );
    let gpos = gpos(&build(&manifest)).expect("a GPOS");
    assert_formats(&gpos.lookups[0]);
    assert_ascending(&gpos.lookups[0]);
    assert_eq!(
        pairs(&gpos.lookups[0]),
        advances(&[(1, 2, -10), (1, 3, -20), (1, 4, -30), (3, 4, 10)])
    );
}

#[test]
fn adr0050_i4_pairs_of_the_same_glyph_an_alternate_and_the_extreme_values() {
    // Glyphs: .notdef 0, o 1, o.alt 2, t 3.
    let manifest = format!(
        "{HEAD}{}{}{}[[alternate]]\nglyph = \"o\"\nalternate = \"o.alt\"\nfeature = \"ss01\"\n{}{}{}",
        glyph("o").replace("advance", "codepoint = \"U+006F\"\nadvance"),
        glyph("o.alt"),
        glyph("t"),
        kerning("o", "o", -32768),
        kerning("t", "o.alt", 32767),
        kerning("o.alt", "t", -5),
    );
    let gpos = gpos(&build(&manifest)).expect("a GPOS");
    assert_eq!(
        pairs(&gpos.lookups[0]),
        advances(&[(1, 1, -32768), (2, 3, -5), (3, 2, 32767)])
    );
}

#[test]
fn adr0050_i3_i4_i5_many_pairs_split_into_subtables() {
    // 130 glyphs g0 to g129 (ids 1 to 130) and all of their pairs: 16900
    // records of 4 bytes do not fit in one subtable's 16-bit offsets.
    let names: Vec<String> = (0..130).map(|index| format!("g{index}")).collect();
    let mut manifest = HEAD.to_owned();
    for name in &names {
        manifest.push_str(&glyph(name));
    }
    let mut expected = Vec::new();
    // The manifest lists the pairs in descending order.
    for (left, a) in names.iter().enumerate().rev() {
        for (right, b) in names.iter().enumerate().rev() {
            let value = ((left * 7 + right) % 50) as i32 - 60;
            manifest.push_str(&kerning(a, b, value));
            expected.push((left as u16 + 1, right as u16 + 1, value as i16));
        }
    }
    expected.sort_unstable();
    let gpos = gpos(&build(&manifest)).expect("a GPOS");
    assert_eq!(gpos.lookups.len(), 1);
    assert!(
        gpos.lookups[0].subtables.len() >= 2,
        "{} subtables",
        gpos.lookups[0].subtables.len()
    );
    assert_formats(&gpos.lookups[0]);
    assert_ascending(&gpos.lookups[0]);
    assert_eq!(pairs(&gpos.lookups[0]), advances(&expected));
}
