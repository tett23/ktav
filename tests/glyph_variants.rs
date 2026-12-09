//! ADR 0046: glyph variants in the manifest of `ktav font build`.
//! `[[variation_sequence]]` adds cmap format 14 mappings, and
//! `[[alternate]]` adds GSUB single substitutions with an `aalt` list. The
//! tests read the output with sofel and shape it with `ktav font shape`'s
//! shaping.
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::probe::{self, ShapeRequest, Target};
use ktav_fonts::tempfile::{self, TempDir};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[path = "support/sofel_reader.rs"]
mod sofel_reader;
use sofel_reader::sofel::gsub::SubstSubtable;
use sofel_reader::{Cmap, FontRef, GlyphId, MapVariant, covered};

// ---------------------------------------------------------------------------
// Building

const HEAD: &str = "[font]\nfamily = \"Test\"\nversion = \"1.000\"\n";

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M10 10 H90 V90 H10 Z"/></svg>"#;

fn glyph(name: &str, extra: &str) -> String {
    format!("[[glyph]]\nname = \"{name}\"\nsvg = \"g.svg\"\n{extra}\n")
}

fn sequence(base: &str, selector: &str, glyph: &str) -> String {
    format!(
        "[[variation_sequence]]\nbase = \"{base}\"\nselector = \"{selector}\"\nglyph = \"{glyph}\"\n"
    )
}

fn alternate(glyph: &str, alternate: &str, feature: &str) -> String {
    format!(
        "[[alternate]]\nglyph = \"{glyph}\"\nalternate = \"{alternate}\"\nfeature = \"{feature}\"\n"
    )
}

fn ligature(components: &[&str], glyph: &str) -> String {
    let components: Vec<String> = components.iter().map(|c| format!("\"{c}\"")).collect();
    format!(
        "[[ligature]]\ncomponents = [{}]\nglyph = \"{glyph}\"\n",
        components.join(", ")
    )
}

/// Glyphs 1 to 4: `kuzu` (U+845B), `kuzu.var1`, `a` (U+0061), `a.round`,
/// then `a.alt` (5) and `k` (U+006B, 6).
fn glyphs() -> String {
    [
        glyph("kuzu", "codepoint = \"U+845B\""),
        glyph("kuzu.var1", ""),
        glyph("a", "codepoint = \"U+0061\""),
        glyph("a.round", ""),
        glyph("a.alt", ""),
        glyph("k", "codepoint = \"U+006B\""),
    ]
    .concat()
}

const KUZU: u16 = 1;
const KUZU_VAR1: u16 = 2;
const A: u16 = 3;
const A_ROUND: u16 = 4;
const A_ALT: u16 = 5;

/// Writes the manifest and the SVG into a new folder and builds into `out`
/// in it. A built font is checked with `sofel_validate` (ADR 0046, 出力の
/// 検証); after an error, `out` and any staging folder are absent (I6).
fn try_build(manifest: &str) -> (TempDir, ktav_fonts::Result<Vec<u8>>) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("g.svg"), SQUARE).unwrap();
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

fn cmap(bytes: &[u8]) -> Cmap<'_> {
    FontRef::new(bytes).unwrap().cmap().unwrap()
}

/// The format 14 subtable, if any.
fn format14(bytes: &[u8]) -> Option<Vec<sofel_reader::VariationSelector>> {
    cmap(bytes)
        .formats()
        .into_iter()
        .find(|(format, _)| *format == 14)
        .map(|(_, data)| Cmap::variation_selectors(data))
}

/// A feature tag with its lookup indices.
type Feature = ([u8; 4], Vec<u16>);

/// The features of the default language systems of `DFLT` and `latn`:
/// each script's tags with their lookup indices.
fn registered(bytes: &[u8]) -> Vec<([u8; 4], Vec<Feature>)> {
    let font = FontRef::new(bytes).unwrap();
    let gsub = font.gsub().unwrap();
    let features = sofel_reader::features(&gsub);
    sofel_reader::language_systems(&gsub)
        .into_iter()
        .filter(|(_, language, _)| language.is_none())
        .map(|(script, _, indices)| {
            (
                script,
                indices
                    .into_iter()
                    .map(|index| features[usize::from(index)].clone())
                    .collect(),
            )
        })
        .collect()
}

fn has_feature(bytes: &[u8], tag: &[u8; 4]) -> bool {
    FontRef::new(bytes).unwrap().table_data(b"GSUB").is_some()
        && registered(bytes)
            .iter()
            .any(|(_, features)| features.iter().any(|(t, _)| t == tag))
}

/// The lookup indices of a feature in the default language system of
/// `DFLT`, which must equal those of `latn`.
fn feature_lookups(bytes: &[u8], tag: &[u8; 4]) -> Vec<u16> {
    let scripts = registered(bytes);
    let scripts: Vec<_> = scripts
        .iter()
        .map(|(script, features)| {
            (
                *script,
                features
                    .iter()
                    .filter(|(t, _)| t == tag)
                    .flat_map(|(_, lookups)| lookups.clone())
                    .collect::<Vec<u16>>(),
            )
        })
        .collect();
    assert_eq!(
        scripts
            .iter()
            .map(|(script, _)| *script)
            .collect::<Vec<_>>(),
        [*b"DFLT", *b"latn"]
    );
    assert_eq!(scripts[0].1, scripts[1].1, "DFLT and latn differ");
    scripts[0].1.clone()
}

/// The type of each GSUB lookup, through its extensions.
fn lookup_types(bytes: &[u8]) -> Vec<u16> {
    let font = FontRef::new(bytes).unwrap();
    let gsub = font.gsub().unwrap();
    sofel_reader::lookups(&gsub)
        .iter()
        .map(
            |lookup| match sofel_reader::subtables(lookup).first().unwrap() {
                SubstSubtable::SingleDelta { .. } | SubstSubtable::SingleList { .. } => 1,
                SubstSubtable::Multiple { .. } => 2,
                SubstSubtable::Alternate { .. } => 3,
                SubstSubtable::Ligature { .. } => 4,
                _ => 0,
            },
        )
        .collect()
}

/// The candidates of each glyph in the alternate substitutions of lookup
/// `index`.
fn alternate_sets(bytes: &[u8], index: u16) -> Vec<(u16, Vec<u16>)> {
    let font = FontRef::new(bytes).unwrap();
    let gsub = font.gsub().unwrap();
    let lookups = sofel_reader::lookups(&gsub);
    let mut sets = Vec::new();
    for subtable in sofel_reader::subtables(&lookups[usize::from(index)]) {
        let SubstSubtable::Alternate {
            coverage,
            alternate_sets,
        } = subtable
        else {
            panic!("lookup {index} is not an alternate substitution");
        };
        for (position, glyph) in covered(&coverage).into_iter().enumerate() {
            let set = alternate_sets.get(position).unwrap().unwrap();
            sets.push((
                glyph.to_u32() as u16,
                set.iter().map(|g| g as u16).collect(),
            ));
        }
    }
    sets
}

fn us_max_context(bytes: &[u8]) -> u16 {
    let os2 = FontRef::new(bytes).unwrap().table_data(b"OS/2").unwrap();
    u16::from_be_bytes([os2[94], os2[95]])
}

// ---------------------------------------------------------------------------
// Shaping

fn shape(bytes: &[u8], text: &str, features: &str) -> Vec<u32> {
    probe::shape(
        &Target {
            source: "font.otf".into(),
            bytes: bytes.to_vec(),
            face: None,
        },
        &ShapeRequest {
            text: text.into(),
            features: Some(features.into()),
            ..ShapeRequest::default()
        },
    )
    .unwrap()
    .glyphs
    .into_iter()
    .map(|glyph| glyph.glyph_id)
    .collect()
}

// ---------------------------------------------------------------------------
// I1, I2: variation sequences

#[test]
fn adr0046_i1_i2_default_and_non_default_sequences() {
    let manifest = format!(
        "{HEAD}{}{}{}{}",
        glyphs(),
        sequence("U+845B", "U+E0100", "kuzu.var1"),
        sequence("U+845B", "U+E0101", "kuzu"),
        sequence("U+0061", "U+FE00", "a.round"),
    );
    let bytes = build(&manifest);
    let cmap = cmap(&bytes);
    assert_eq!(
        cmap.map_variant(0x845B, 0xE0100),
        Some(MapVariant::Variant(GlyphId::from(KUZU_VAR1)))
    );
    assert_eq!(
        cmap.map_variant(0x845B, 0xE0101),
        Some(MapVariant::UseDefault)
    );
    assert_eq!(cmap.map_codepoint(0x845Bu32), Some(GlyphId::from(KUZU)));
    assert_eq!(
        cmap.map_variant(0x0061, 0xFE00),
        Some(MapVariant::Variant(GlyphId::from(A_ROUND)))
    );
    assert_eq!(cmap.map_variant(0x0061, 0xFE01), None);

    // I2: the default pair is in Default UVS only, the others in
    // Non-Default UVS only.
    let records = format14(&bytes).unwrap();
    let by_selector = |selector: u32| {
        records
            .iter()
            .find(|record| record.selector == selector)
            .unwrap()
    };
    let default = by_selector(0xE0101);
    assert_eq!(default.defaults, Some(vec![(0x845B, 0)]));
    assert_eq!(default.mappings, None);
    let mapped = by_selector(0xE0100);
    assert_eq!(mapped.defaults, None);
    assert_eq!(
        mapped.mappings,
        Some(vec![(0x845B, GlyphId::from(KUZU_VAR1))])
    );
    let latin = by_selector(0xFE00);
    assert_eq!(latin.defaults, None);
    assert_eq!(latin.mappings, Some(vec![(0x0061, GlyphId::from(A_ROUND))]));
    // Platform 0, encoding 5.
    let font = FontRef::new(&bytes).unwrap();
    let data = font.table_data(b"cmap").unwrap();
    let records: Vec<(u16, u16)> = (0..usize::from(u16::from_be_bytes([data[2], data[3]])))
        .map(|i| 4 + 8 * i)
        .map(|at| {
            (
                u16::from_be_bytes([data[at], data[at + 1]]),
                u16::from_be_bytes([data[at + 2], data[at + 3]]),
            )
        })
        .collect();
    assert!(records.contains(&(0, 5)), "{records:?}");
}

#[test]
fn adr0046_i1_selectors_at_the_ends_of_the_ranges_are_accepted() {
    for selector in ["U+FE00", "U+FE0F", "U+E0100", "U+E01EF"] {
        let manifest = format!(
            "{HEAD}{}{}",
            glyphs(),
            sequence("U+845B", selector, "kuzu.var1")
        );
        let bytes = build(&manifest);
        let value = u32::from_str_radix(&selector[2..], 16).unwrap();
        assert_eq!(
            cmap(&bytes).map_variant(0x845B, value),
            Some(MapVariant::Variant(GlyphId::from(KUZU_VAR1))),
            "{selector}"
        );
    }
}

#[test]
fn adr0046_i1_i5_sequences_without_alternates_have_no_aalt() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyphs(),
        sequence("U+845B", "U+E0100", "kuzu.var1")
    );
    let bytes = build(&manifest);
    assert!(format14(&bytes).is_some());
    assert!(!has_feature(&bytes, b"aalt"));
    // Without ligatures and alternates, there is no GSUB at all.
    assert!(FontRef::new(&bytes).unwrap().table_data(b"GSUB").is_none());
}

#[test]
fn adr0046_a2_a_variation_sequence_shapes_to_its_glyph() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyphs(),
        sequence("U+845B", "U+E0100", "kuzu.var1")
    );
    let bytes = build(&manifest);
    assert_eq!(
        shape(&bytes, "\u{845B}\u{E0100}", ""),
        [u32::from(KUZU_VAR1)]
    );
    assert_eq!(shape(&bytes, "\u{845B}", ""), [u32::from(KUZU)]);
}

// ---------------------------------------------------------------------------
// I3, I4: alternates

#[test]
fn adr0046_i3_each_feature_substitutes_its_alternate() {
    for feature in ["salt", "ss01", "ss20", "cv01", "cv99"] {
        let manifest = format!("{HEAD}{}{}", glyphs(), alternate("a", "a.round", feature));
        let bytes = build(&manifest);
        assert_eq!(
            shape(&bytes, "a", &format!("+{feature}")),
            [u32::from(A_ROUND)],
            "{feature}"
        );
        assert_eq!(shape(&bytes, "a", ""), [u32::from(A)], "{feature}");
        assert_eq!(
            feature_lookups(&bytes, feature.as_bytes().try_into().unwrap()).len(),
            1
        );
    }
}

#[test]
fn adr0046_i3_i4_ss01_and_ss02_of_one_glyph() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        alternate("a", "a.round", "ss01"),
        alternate("a", "a.alt", "ss02"),
    );
    let bytes = build(&manifest);
    assert_eq!(shape(&bytes, "a", "+ss01"), [u32::from(A_ROUND)]);
    assert_eq!(shape(&bytes, "a", "+ss02"), [u32::from(A_ALT)]);
    let ss01 = feature_lookups(&bytes, b"ss01");
    let ss02 = feature_lookups(&bytes, b"ss02");
    assert_eq!(ss01.len(), 1);
    assert_eq!(ss02.len(), 1);
    assert_ne!(ss01, ss02);
    let aalt = feature_lookups(&bytes, b"aalt");
    assert_eq!(aalt.len(), 1);
    assert_eq!(alternate_sets(&bytes, aalt[0]), [(A, vec![A_ROUND, A_ALT])]);
}

#[test]
fn adr0046_i4_candidates_follow_the_manifest_order_without_repeats() {
    let manifest = format!(
        "{HEAD}{}{}{}{}{}",
        glyphs(),
        alternate("a", "a.alt", "ss02"),
        alternate("a", "a.round", "salt"),
        alternate("a", "a.round", "ss01"),
        alternate("kuzu", "kuzu.var1", "cv01"),
    );
    let bytes = build(&manifest);
    let aalt = feature_lookups(&bytes, b"aalt");
    assert_eq!(
        alternate_sets(&bytes, aalt[0]),
        [(KUZU, vec![KUZU_VAR1]), (A, vec![A_ALT, A_ROUND])]
    );
}

#[test]
fn adr0046_i4_the_same_alternate_under_two_features_is_one_candidate() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        alternate("a", "a.round", "ss01"),
        alternate("a", "a.round", "salt"),
    );
    let bytes = build(&manifest);
    let aalt = feature_lookups(&bytes, b"aalt");
    assert_eq!(alternate_sets(&bytes, aalt[0]), [(A, vec![A_ROUND])]);
    assert_eq!(shape(&bytes, "a", "+salt"), [u32::from(A_ROUND)]);
    assert_eq!(shape(&bytes, "a", "+ss01"), [u32::from(A_ROUND)]);
}

#[test]
fn adr0046_i3_i4_lookups_follow_the_ligatures_in_feature_order() {
    let manifest = format!(
        "{HEAD}{}{}{}{}{}{}{}",
        glyphs(),
        glyph("ka", ""),
        ligature(&["k", "a"], "ka"),
        alternate("a", "a.alt", "cv01"),
        alternate("kuzu", "kuzu.var1", "ss02"),
        alternate("a", "a.round", "ss01"),
        alternate("k", "a", "salt"),
    );
    let bytes = build(&manifest);
    assert_eq!(lookup_types(&bytes), [4, 3, 1, 1, 1, 1]);
    for (tag, index) in [
        (b"liga", 0),
        (b"aalt", 1),
        (b"salt", 2),
        (b"ss01", 3),
        (b"ss02", 4),
        (b"cv01", 5),
    ] {
        assert_eq!(feature_lookups(&bytes, tag), [index], "{tag:?}");
    }
    assert_eq!(shape(&bytes, "ka", ""), [7]);
    assert_eq!(shape(&bytes, "k", "+salt"), [u32::from(A)]);
    assert_eq!(shape(&bytes, "\u{845B}", "+ss02"), [u32::from(KUZU_VAR1)]);
    assert_eq!(shape(&bytes, "a", "+cv01"), [u32::from(A_ALT)]);
}

#[test]
fn adr0046_i4_i5_alternates_without_sequences_have_no_format_14() {
    let manifest = format!("{HEAD}{}{}", glyphs(), alternate("a", "a.round", "ss01"));
    let bytes = build(&manifest);
    assert!(has_feature(&bytes, b"aalt"));
    assert!(format14(&bytes).is_none());
    // ADR 0045, OS/2 の値: alternates without ligatures give 1.
    assert_eq!(us_max_context(&bytes), 1);
}

#[test]
fn adr0046_i5_without_variants_there_is_no_format_14_and_no_aalt() {
    let bytes = build(&format!("{HEAD}{}", glyphs()));
    assert!(format14(&bytes).is_none());
    assert!(!has_feature(&bytes, b"aalt"));
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        glyph("ka", ""),
        ligature(&["k", "a"], "ka")
    );
    let bytes = build(&manifest);
    assert!(format14(&bytes).is_none());
    assert!(has_feature(&bytes, b"liga"));
    assert!(!has_feature(&bytes, b"aalt"));
}

// ---------------------------------------------------------------------------
// I6: errors

#[test]
fn adr0046_i6_selectors_outside_the_ranges_are_invalid_manifest() {
    for selector in [
        "U+FE10", "U+E01F0", "U+FDFF", "U+E00FF", "U+0041", "FE00", "U+FE0", "U+zzzz",
    ] {
        let manifest = format!(
            "{HEAD}{}{}",
            glyphs(),
            sequence("U+845B", selector, "kuzu.var1")
        );
        assert_eq!(code(&manifest), "invalid_manifest", "{selector}");
    }
}

#[test]
fn adr0046_i6_a_malformed_base_is_invalid_manifest() {
    for base in ["845B", "U+845", "U+D800", "U+110000", "U+0000845B"] {
        let manifest = format!(
            "{HEAD}{}{}",
            glyphs(),
            sequence(base, "U+E0100", "kuzu.var1")
        );
        assert_eq!(code(&manifest), "invalid_manifest", "{base}");
    }
}

#[test]
fn adr0046_i6_features_outside_the_table_are_invalid_manifest() {
    for feature in [
        "ss21", "ss00", "cv00", "cv100", "ss1", "cv1", "SS01", "aalt", "liga", "calt",
    ] {
        let manifest = format!("{HEAD}{}{}", glyphs(), alternate("a", "a.round", feature));
        assert_eq!(code(&manifest), "invalid_manifest", "{feature}");
    }
}

#[test]
fn adr0046_i6_missing_and_unknown_keys_are_invalid_manifest() {
    for entry in [
        "[[variation_sequence]]\nbase = \"U+845B\"\nselector = \"U+E0100\"\n",
        "[[variation_sequence]]\nbase = \"U+845B\"\nglyph = \"kuzu\"\n",
        "[[variation_sequence]]\nselector = \"U+E0100\"\nglyph = \"kuzu\"\n",
        "[[variation_sequence]]\nbase = \"U+845B\"\nselector = \"U+E0100\"\nglyph = \"kuzu\"\nfeature = \"ss01\"\n",
        "[[alternate]]\nglyph = \"a\"\nalternate = \"a.round\"\n",
        "[[alternate]]\nglyph = \"a\"\nfeature = \"ss01\"\n",
        "[[alternate]]\nalternate = \"a.round\"\nfeature = \"ss01\"\n",
        "[[alternate]]\nglyph = \"a\"\nalternate = \"a.round\"\nfeature = \"ss01\"\nbase = \"U+0061\"\n",
    ] {
        let manifest = format!("{HEAD}{}{entry}", glyphs());
        assert_eq!(code(&manifest), "invalid_manifest", "{entry}");
    }
}

#[test]
fn adr0046_i6_the_same_glyph_and_alternate_is_invalid_manifest() {
    let manifest = format!("{HEAD}{}{}", glyphs(), alternate("a", "a", "ss01"));
    assert_eq!(code(&manifest), "invalid_manifest");
}

#[test]
fn adr0046_i6_missing_glyph_names_are_unknown_glyph() {
    for entry in [
        sequence("U+845B", "U+E0100", "kuzu.var2"),
        alternate("b", "a.round", "ss01"),
        alternate("a", "a.square", "ss01"),
    ] {
        let manifest = format!("{HEAD}{}{entry}", glyphs());
        assert_eq!(code(&manifest), "unknown_glyph", "{entry}");
    }
}

#[test]
fn adr0046_i6_a_base_outside_the_cmap_is_base_not_mapped() {
    // U+845C has no glyph; `kuzu.var1` has no codepoint.
    for base in ["U+845C", "U+0062"] {
        let manifest = format!(
            "{HEAD}{}{}",
            glyphs(),
            sequence(base, "U+E0100", "kuzu.var1")
        );
        assert_eq!(code(&manifest), "base_not_mapped", "{base}");
    }
}

#[test]
fn adr0046_i6_two_sequences_of_one_pair_are_duplicate_variation_sequence() {
    for second in ["kuzu.var1", "kuzu"] {
        let manifest = format!(
            "{HEAD}{}{}{}",
            glyphs(),
            sequence("U+845B", "U+E0100", "kuzu.var1"),
            sequence("U+845B", "U+E0100", second),
        );
        assert_eq!(code(&manifest), "duplicate_variation_sequence", "{second}");
    }
    // Another selector or another base is not a duplicate.
    let manifest = format!(
        "{HEAD}{}{}{}{}",
        glyphs(),
        sequence("U+845B", "U+E0100", "kuzu.var1"),
        sequence("U+845B", "U+E0101", "kuzu.var1"),
        sequence("U+0061", "U+E0100", "a.round"),
    );
    build(&manifest);
}

#[test]
fn adr0046_i6_two_alternates_of_one_glyph_and_feature_are_duplicate_alternate() {
    for second in ["a.alt", "a.round"] {
        let manifest = format!(
            "{HEAD}{}{}{}",
            glyphs(),
            alternate("a", "a.round", "ss01"),
            alternate("a", second, "ss01"),
        );
        assert_eq!(code(&manifest), "duplicate_alternate", "{second}");
    }
}

// ---------------------------------------------------------------------------
// A2: the CLI

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/svg-fonts")
        .join(name)
}

fn ktav(arguments: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ktav"))
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn adr0046_a2_ktav_font_shape_picks_the_variation_sequence_glyph() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("gaiji");
    let built = ktav(&[
        "font".as_ref(),
        "build".as_ref(),
        fixture("gaiji").join("font.toml").as_os_str(),
        "--to".as_ref(),
        out.as_os_str(),
    ]);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let shaped = ktav(&[
        "--json".as_ref(),
        "font".as_ref(),
        "shape".as_ref(),
        "--file".as_ref(),
        out.join("font.otf").as_os_str(),
        "--text".as_ref(),
        "\u{845B}\u{E0100}".as_ref(),
    ]);
    assert!(
        shaped.status.success(),
        "{}",
        String::from_utf8_lossy(&shaped.stderr)
    );
    let shaped: serde_json::Value = serde_json::from_slice(&shaped.stdout).unwrap();
    let glyphs = shaped["glyphs"].as_array().unwrap();
    assert_eq!(glyphs.len(), 1, "{shaped}");
    // .notdef, kuzu, kuzu.var1.
    assert_eq!(glyphs[0]["glyph_id"], 2);
}
