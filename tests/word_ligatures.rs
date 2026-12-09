//! ADR 0049: ligatures that apply only at word boundaries. A ligature with
//! `boundary = "word"` becomes three chained format 3 subtables in a type 6
//! lookup of its feature, which calls an unregistered type 4 lookup. The
//! tests read the output with sofel and shape it with `ktav font shape`'s
//! shaping.
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::probe::{self, ShapeRequest, Target};
use ktav_fonts::tempfile::{self, TempDir};
use std::collections::BTreeSet;
use std::fs;

#[path = "support/sofel_reader.rs"]
mod sofel_reader;
use sofel_reader::sofel::{gsub::SubstSubtable, layout::ChainedSequenceContext};
use sofel_reader::{FontRef, coverages, covered};

// ---------------------------------------------------------------------------
// Building

const HEAD: &str = "[font]\nfamily = \"Test\"\nversion = \"1.000\"\n";

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M10 10 H90 V90 H10 Z"/></svg>"#;

const COLOR: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect x="10" y="10" width="50" height="50" fill="#ff0000"/><rect x="40" y="40" width="50" height="50" fill="#0000ff"/></svg>"##;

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

fn alternate(glyph: &str, alternate: &str, feature: &str) -> String {
    format!(
        "[[alternate]]\nglyph = \"{glyph}\"\nalternate = \"{alternate}\"\nfeature = \"{feature}\"\n"
    )
}

/// Glyphs 1 to 8: `space` (U+0020), `a` (U+0061), `n` (U+006E), `x`
/// (U+0078), then `w_an`, `w_ann`, `w_na` and `w_nx` without codepoints.
fn glyphs() -> String {
    [
        glyph("space", "codepoint = \"U+0020\""),
        glyph("a", "codepoint = \"U+0061\""),
        glyph("n", "codepoint = \"U+006E\""),
        glyph("x", "codepoint = \"U+0078\""),
        glyph("w_an", ""),
        glyph("w_ann", ""),
        glyph("w_na", ""),
        glyph("w_nx", ""),
    ]
    .concat()
}

const SPACE: u16 = 1;
const A: u16 = 2;
const N: u16 = 3;
const X: u16 = 4;
const W_AN: u16 = 5;
const W_ANN: u16 = 6;
const W_NA: u16 = 7;
const W_NX: u16 = 8;
/// The glyph count of [`glyphs`] with the generated `.notdef`.
const COUNT: u16 = 9;

/// Writes the manifest and the SVGs into a new folder and builds into
/// `out` in it. A built font is checked with `sofel_validate` (I8); after
/// an error, `out` and any staging folder are absent (I7, I9).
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

/// A subtable as the tests compare it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Subtable {
    /// A chained format 3 subtable: the glyphs of each backtrack, input and
    /// lookahead Coverage, and the lookup records (sequence index, lookup).
    Chain {
        backtrack: Vec<Vec<u16>>,
        input: Vec<Vec<u16>>,
        lookahead: Vec<Vec<u16>>,
        records: Vec<(u16, u16)>,
    },
    /// The ligatures of a ligature subtable in order: the first glyph, the
    /// other components and the ligature.
    Ligatures(Vec<(u16, Vec<u16>, u16)>),
    /// A subtable of another type, with its lookup type.
    Other(u16),
}

impl Subtable {
    fn kind(&self) -> u16 {
        match self {
            Subtable::Chain { .. } => 6,
            Subtable::Ligatures(_) => 4,
            Subtable::Other(kind) => *kind,
        }
    }
}

/// Every GSUB lookup with its subtables, through the extensions.
fn lookups(bytes: &[u8]) -> Vec<Vec<Subtable>> {
    let font = FontRef::new(bytes).unwrap();
    let gsub = font.gsub().unwrap();
    let glyphs = |coverage| -> Vec<u16> {
        covered(&coverage)
            .into_iter()
            .map(|glyph| glyph.to_u32() as u16)
            .collect()
    };
    sofel_reader::lookups(&gsub)
        .iter()
        .map(|lookup| {
            sofel_reader::subtables(lookup)
                .into_iter()
                .map(|subtable| match subtable {
                    SubstSubtable::ChainContext(ChainedSequenceContext::Coverages {
                        backtrack,
                        input,
                        lookahead,
                        lookups: records,
                    }) => Subtable::Chain {
                        backtrack: coverages(&backtrack).into_iter().map(glyphs).collect(),
                        input: coverages(&input).into_iter().map(glyphs).collect(),
                        lookahead: coverages(&lookahead).into_iter().map(glyphs).collect(),
                        records: records
                            .iter()
                            .map(|record| (record.sequence_index, record.lookup_index))
                            .collect(),
                    },
                    SubstSubtable::ChainContext(_) => Subtable::Other(6),
                    SubstSubtable::Ligature {
                        coverage,
                        ligature_sets,
                    } => {
                        let mut ligatures = Vec::new();
                        for (position, first) in glyphs(coverage).into_iter().enumerate() {
                            let set = ligature_sets.get(position).unwrap().unwrap();
                            for entry in (0..set.len()).map(|k| set.get(k).unwrap().unwrap()) {
                                ligatures.push((
                                    first,
                                    entry.components.iter().map(|g| g as u16).collect(),
                                    sofel_reader::GlyphId::from(entry.glyph).to_u32() as u16,
                                ));
                            }
                        }
                        Subtable::Ligatures(ligatures)
                    }
                    SubstSubtable::SingleDelta { .. } | SubstSubtable::SingleList { .. } => {
                        Subtable::Other(1)
                    }
                    SubstSubtable::Multiple { .. } => Subtable::Other(2),
                    SubstSubtable::Alternate { .. } => Subtable::Other(3),
                    _ => Subtable::Other(0),
                })
                .collect()
        })
        .collect()
}

/// The lookup type of each lookup.
fn lookup_types(bytes: &[u8]) -> Vec<u16> {
    lookups(bytes)
        .iter()
        .map(|subtables| subtables.first().unwrap().kind())
        .collect()
}

/// The features of the default language systems of `DFLT` and `latn`,
/// which must be equal, as tag and lookup indices.
fn features(bytes: &[u8]) -> Vec<([u8; 4], Vec<u16>)> {
    let font = FontRef::new(bytes).unwrap();
    let gsub = font.gsub().unwrap();
    let features = sofel_reader::features(&gsub);
    let systems: Vec<_> = sofel_reader::language_systems(&gsub)
        .into_iter()
        .map(|(script, language, indices)| {
            (
                script,
                language,
                indices
                    .into_iter()
                    .map(|index| features[usize::from(index)].clone())
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        systems
            .iter()
            .map(|(script, language, _)| (*script, *language))
            .collect::<Vec<_>>(),
        [(*b"DFLT", None), (*b"latn", None)]
    );
    assert_eq!(systems[0].2, systems[1].2, "DFLT and latn differ");
    systems[0].2.clone()
}

/// The lookups that no feature registers.
fn unregistered(bytes: &[u8]) -> Vec<u16> {
    let registered: BTreeSet<u16> = features(bytes)
        .into_iter()
        .flat_map(|(_, lookups)| lookups)
        .collect();
    (0..lookups(bytes).len() as u16)
        .filter(|index| !registered.contains(index))
        .collect()
}

/// The three subtables of a word ligature (ADR 0049, lookup の作り方).
fn word_subtables(word: &[u16], components: &[u16], called: u16) -> Vec<Subtable> {
    let input: Vec<Vec<u16>> = components.iter().map(|glyph| vec![*glyph]).collect();
    vec![
        Subtable::Chain {
            backtrack: vec![word.to_vec()],
            input: input.clone(),
            lookahead: Vec::new(),
            records: Vec::new(),
        },
        Subtable::Chain {
            backtrack: Vec::new(),
            input: input.clone(),
            lookahead: vec![word.to_vec()],
            records: Vec::new(),
        },
        Subtable::Chain {
            backtrack: Vec::new(),
            input,
            lookahead: Vec::new(),
            records: vec![(0, called)],
        },
    ]
}

/// The glyphs from 1 to `count - 1` that are not in `except`.
fn all_but(count: u16, except: &[u16]) -> Vec<u16> {
    (1..count).filter(|glyph| !except.contains(glyph)).collect()
}

/// The ligatures of a type 4 lookup in subtable order.
fn ligatures(subtables: &[Subtable]) -> Vec<(u16, Vec<u16>, u16)> {
    subtables
        .iter()
        .flat_map(|subtable| match subtable {
            Subtable::Ligatures(ligatures) => ligatures.clone(),
            other => panic!("{other:?} is not a ligature subtable"),
        })
        .collect()
}

/// The backtrack and lookahead Coverages of every chained subtable.
fn contexts(subtables: &[Subtable]) -> Vec<Vec<u16>> {
    subtables
        .iter()
        .flat_map(|subtable| match subtable {
            Subtable::Chain {
                backtrack,
                lookahead,
                ..
            } => backtrack
                .iter()
                .chain(lookahead)
                .cloned()
                .collect::<Vec<Vec<u16>>>(),
            other => panic!("{other:?} is not a chained subtable"),
        })
        .collect()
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

fn ids(glyphs: &[u16]) -> Vec<u32> {
    glyphs.iter().map(|glyph| u32::from(*glyph)).collect()
}

// ---------------------------------------------------------------------------
// I1: no word ligature

#[test]
fn adr0049_i1_ligatures_without_boundary_keep_the_adr0045_and_adr0046_lookups() {
    let manifest = format!(
        "{HEAD}{}{}{}{}{}",
        glyphs(),
        ligature(&["a", "n"], "w_an", ""),
        ligature(&["a", "n", "n"], "w_ann", "feature = \"rlig\""),
        ligature(&["n", "x"], "w_nx", "boundary = \"none\""),
        alternate("a", "w_na", "ss01"),
    );
    let bytes = build(&manifest);
    // rlig, liga, aalt, ss01.
    assert_eq!(lookup_types(&bytes), [4, 4, 3, 1]);
    assert!(unregistered(&bytes).is_empty());
    let mut registered = features(&bytes);
    registered.sort();
    assert_eq!(
        registered,
        [
            (*b"aalt", vec![2]),
            (*b"liga", vec![1]),
            (*b"rlig", vec![0]),
            (*b"ss01", vec![3]),
        ]
    );
    let lookups = lookups(&bytes);
    assert_eq!(ligatures(&lookups[0]), [(A, vec![N, N], W_ANN)]);
    assert_eq!(
        ligatures(&lookups[1]),
        [(A, vec![N], W_AN), (N, vec![X], W_NX)]
    );
}

// ---------------------------------------------------------------------------
// I2, I3, I5, I8: the lookups of word ligatures

#[test]
fn adr0049_i2_i3_i5_i8_one_word_ligature_makes_a_type6_and_a_called_type4_lookup() {
    let manifest = format!("{HEAD}{}{}", glyphs(), word(&["a", "n"], "w_an"));
    let bytes = build(&manifest);
    assert_eq!(lookup_types(&bytes), [6, 4]);
    assert_eq!(features(&bytes), [(*b"liga", vec![0])]);
    assert_eq!(unregistered(&bytes), [1]);
    let lookups = lookups(&bytes);
    let word = all_but(COUNT, &[SPACE]);
    assert_eq!(lookups[0], word_subtables(&word, &[A, N], 1));
    assert_eq!(ligatures(&lookups[1]), [(A, vec![N], W_AN)]);
}

#[test]
fn adr0049_i3_a_longer_word_ligature_of_the_same_first_glyph_comes_first() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        word(&["a", "n"], "w_an"),
        word(&["a", "n", "n"], "w_ann"),
    );
    let bytes = build(&manifest);
    assert_eq!(lookup_types(&bytes), [6, 4]);
    let lookups = lookups(&bytes);
    let word = all_but(COUNT, &[SPACE]);
    let expected: Vec<Subtable> = word_subtables(&word, &[A, N, N], 1)
        .into_iter()
        .chain(word_subtables(&word, &[A, N], 1))
        .collect();
    assert_eq!(lookups[0], expected);
    assert_eq!(
        ligatures(&lookups[1]),
        [(A, vec![N, N], W_ANN), (A, vec![N], W_AN)]
    );
}

#[test]
fn adr0049_i3_word_ligatures_are_ordered_by_the_first_glyph_id() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        word(&["n", "a"], "w_na"),
        word(&["a", "n"], "w_an"),
    );
    let bytes = build(&manifest);
    let lookups = lookups(&bytes);
    let word = all_but(COUNT, &[SPACE]);
    let expected: Vec<Subtable> = word_subtables(&word, &[A, N], 1)
        .into_iter()
        .chain(word_subtables(&word, &[N, A], 1))
        .collect();
    assert_eq!(lookups[0], expected);
    assert_eq!(
        ligatures(&lookups[1]),
        [(A, vec![N], W_AN), (N, vec![A], W_NA)]
    );
}

#[test]
fn adr0049_i2_i5_word_lookups_of_rlig_and_liga_keep_the_feature_order() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        word(&["n", "a"], "w_na"),
        ligature(
            &["a", "n"],
            "w_an",
            "boundary = \"word\"\nfeature = \"rlig\""
        ),
    );
    let bytes = build(&manifest);
    assert_eq!(lookup_types(&bytes), [6, 6, 4, 4]);
    let mut registered = features(&bytes);
    registered.sort();
    assert_eq!(registered, [(*b"liga", vec![1]), (*b"rlig", vec![0])]);
    assert_eq!(unregistered(&bytes), [2, 3]);
    let lookups = lookups(&bytes);
    let word = all_but(COUNT, &[SPACE]);
    assert_eq!(lookups[0], word_subtables(&word, &[A, N], 2));
    assert_eq!(lookups[1], word_subtables(&word, &[N, A], 3));
    assert_eq!(ligatures(&lookups[2]), [(A, vec![N], W_AN)]);
    assert_eq!(ligatures(&lookups[3]), [(N, vec![A], W_NA)]);
}

#[test]
fn adr0049_i5_word_lookups_come_before_plain_ligatures_and_alternates() {
    let manifest = format!(
        "{HEAD}{}{}{}{}",
        glyphs(),
        word(&["a", "n"], "w_an"),
        ligature(&["n", "x"], "w_nx", ""),
        alternate("a", "w_na", "ss01"),
    );
    let bytes = build(&manifest);
    // Word liga, plain liga, aalt, ss01, called liga.
    assert_eq!(lookup_types(&bytes), [6, 4, 3, 1, 4]);
    let mut registered = features(&bytes);
    registered.sort();
    assert_eq!(
        registered,
        [
            (*b"aalt", vec![2]),
            (*b"liga", vec![0, 1]),
            (*b"ss01", vec![3]),
        ]
    );
    assert_eq!(unregistered(&bytes), [4]);
    let lookups = lookups(&bytes);
    let word = all_but(COUNT, &[SPACE]);
    assert_eq!(lookups[0], word_subtables(&word, &[A, N], 4));
    assert_eq!(ligatures(&lookups[1]), [(N, vec![X], W_NX)]);
    assert_eq!(ligatures(&lookups[4]), [(A, vec![N], W_AN)]);
}

// ---------------------------------------------------------------------------
// I4: the word glyphs

/// The Coverages of the word lookup, which must all be equal.
fn word_coverage(bytes: &[u8]) -> Vec<u16> {
    let lookups = lookups(bytes);
    let contexts = contexts(&lookups[0][..2]);
    assert_eq!(contexts.len(), 2);
    assert_eq!(contexts[0], contexts[1]);
    contexts[0].clone()
}

#[test]
fn adr0049_i4_the_default_separator_is_the_space_and_layers_are_not_word_glyphs() {
    // A color glyph (10) with two layers (11, 12).
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        "[[glyph]]\nname = \"heart\"\nsvg = \"color.svg\"\n",
        word(&["a", "n"], "w_an"),
    );
    let bytes = build(&manifest);
    assert_eq!(word_coverage(&bytes), all_but(COUNT + 1, &[SPACE]));
}

#[test]
fn adr0049_i4_no_separators_make_every_glyph_but_notdef_a_word_glyph() {
    let manifest = format!(
        "{HEAD}word_separators = []\n{}{}",
        glyphs(),
        word(&["a", "n"], "w_an"),
    );
    let bytes = build(&manifest);
    assert_eq!(word_coverage(&bytes), all_but(COUNT, &[]));
}

#[test]
fn adr0049_i4_separators_without_glyphs_and_glyphs_without_codepoints() {
    // U+3000 has no glyph; `x` (U+0078) is a separator; the ligature
    // glyphs, which have no codepoints, are word glyphs.
    let manifest = format!(
        "{HEAD}word_separators = [\"U+0020\", \"U+3000\", \"U+0078\"]\n{}{}",
        glyphs(),
        word(&["a", "n"], "w_an"),
    ) + &ligature(&["n", "a"], "w_na", "");
    let (dir, result) = try_build(&manifest);
    let bytes = result.unwrap();
    let coverage = word_coverage(&bytes);
    assert_eq!(coverage, all_but(COUNT, &[SPACE, X]));
    for glyph in [W_AN, W_ANN, W_NA, W_NX] {
        assert!(coverage.contains(&glyph), "{glyph}");
    }
    // build.json keeps the separators and each ligature's boundary.
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join("out/build.json")).unwrap()).unwrap();
    assert_eq!(
        record["manifest"]["font"]["word_separators"],
        serde_json::json!(["U+0020", "U+3000", "U+0078"])
    );
    assert_eq!(record["manifest"]["ligature"][0]["boundary"], "word");
    assert_eq!(record["manifest"]["ligature"][1]["boundary"], "none");
}

#[test]
fn adr0049_i4_a_variation_sequence_of_a_separator_is_not_a_word_glyph() {
    // 9: space.wide.
    let manifest = format!(
        "{HEAD}{}{}{}{}",
        glyphs(),
        glyph("space.wide", ""),
        "[[variation_sequence]]\nbase = \"U+0020\"\nselector = \"U+FE00\"\nglyph = \"space.wide\"\n",
        word(&["a", "n"], "w_an"),
    );
    let bytes = build(&manifest);
    assert_eq!(word_coverage(&bytes), all_but(COUNT + 1, &[SPACE, 9]));
}

#[test]
fn adr0049_i4_alternates_of_separators_are_not_word_glyphs_to_a_fixed_point() {
    // 9: space.alt1, the alternate of space; 10: space.alt2, the alternate
    // of space.alt1; 11: shared, the alternate of both space and a.
    let manifest = format!(
        "{HEAD}{}{}{}{}{}{}{}{}",
        glyphs(),
        glyph("space.alt1", ""),
        glyph("space.alt2", ""),
        glyph("shared", ""),
        // The alternate of an alternate comes first in the manifest.
        alternate("space.alt1", "space.alt2", "ss02"),
        alternate("space", "space.alt1", "ss01"),
        alternate("a", "shared", "ss03"),
        alternate("space", "shared", "ss03"),
    ) + &word(&["a", "n"], "w_an");
    let bytes = build(&manifest);
    assert_eq!(
        word_coverage(&bytes),
        all_but(COUNT + 3, &[SPACE, 9, 10, 11])
    );
}

#[test]
fn adr0049_i4_a_non_separator_codepoint_glyph_that_is_a_separator_variant() {
    // 9: nbsp (U+00A0), the alternate of space; 10: ideographic (U+3000),
    // the glyph of U+0020 U+FE00. Neither U+00A0 nor U+3000 is a separator.
    let manifest = format!(
        "{HEAD}{}{}{}{}{}{}",
        glyphs(),
        glyph("nbsp", "codepoint = \"U+00A0\""),
        glyph("ideographic", "codepoint = \"U+3000\""),
        alternate("space", "nbsp", "ss01"),
        "[[variation_sequence]]\nbase = \"U+0020\"\nselector = \"U+FE00\"\nglyph = \"ideographic\"\n",
        word(&["a", "n"], "w_an"),
    );
    let bytes = build(&manifest);
    assert_eq!(word_coverage(&bytes), all_but(COUNT + 2, &[SPACE, 9, 10]));
}

// ---------------------------------------------------------------------------
// I6: shaping

/// `a n` to `w_an`, and `a n n` to `w_ann` when `longer` is set.
fn shaping_font(longer: bool) -> Vec<u8> {
    let mut manifest = format!("{HEAD}{}{}", glyphs(), word(&["a", "n"], "w_an"));
    if longer {
        manifest += &word(&["a", "n", "n"], "w_ann");
    }
    build(&manifest)
}

#[test]
fn adr0049_i6_a_word_ligature_applies_only_at_word_boundaries() {
    let bytes = shaping_font(false);
    assert_eq!(shape(&bytes, "an", ""), ids(&[W_AN]));
    assert_eq!(shape(&bytes, "xan", ""), ids(&[X, A, N]));
    assert_eq!(shape(&bytes, "anx", ""), ids(&[A, N, X]));
    assert_eq!(shape(&bytes, "xanx", ""), ids(&[X, A, N, X]));
    assert_eq!(shape(&bytes, "x an", ""), ids(&[X, SPACE, W_AN]));
    assert_eq!(shape(&bytes, "an x", ""), ids(&[W_AN, SPACE, X]));
    assert_eq!(shape(&bytes, "an an", ""), ids(&[W_AN, SPACE, W_AN]));
}

#[test]
fn adr0049_i6_a_word_ligature_and_a_longer_one_of_the_same_start() {
    let bytes = shaping_font(true);
    assert_eq!(shape(&bytes, "ann", ""), ids(&[W_ANN]));
    assert_eq!(shape(&bytes, "an", ""), ids(&[W_AN]));
    assert_eq!(shape(&bytes, "xann", ""), ids(&[X, A, N, N]));
    assert_eq!(shape(&bytes, "annx", ""), ids(&[A, N, N, X]));
    assert_eq!(shape(&bytes, "annn", ""), ids(&[A, N, N, N]));
    assert_eq!(shape(&bytes, "an ann", ""), ids(&[W_AN, SPACE, W_ANN]));
}

#[test]
fn adr0049_i6_a_dlig_word_ligature_applies_with_dlig() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyphs(),
        ligature(
            &["a", "n"],
            "w_an",
            "boundary = \"word\"\nfeature = \"dlig\""
        ),
    );
    let bytes = build(&manifest);
    assert_eq!(features(&bytes), [(*b"dlig", vec![0])]);
    assert_eq!(shape(&bytes, "an", "+dlig"), ids(&[W_AN]));
    assert_eq!(shape(&bytes, "xan", "+dlig"), ids(&[X, A, N]));
    assert_eq!(shape(&bytes, "an", ""), ids(&[A, N]));
}

// ---------------------------------------------------------------------------
// I7: errors

#[test]
fn adr0049_i7_an_unknown_boundary_is_invalid_manifest() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyphs(),
        ligature(&["a", "n"], "w_an", "boundary = \"words\""),
    );
    assert_eq!(code(&manifest), "invalid_manifest");
}

#[test]
fn adr0049_i7_a_repeated_separator_is_invalid_manifest() {
    let manifest = format!(
        "{HEAD}word_separators = [\"U+0020\", \"U+0020\"]\n{}{}",
        glyphs(),
        word(&["a", "n"], "w_an"),
    );
    assert_eq!(code(&manifest), "invalid_manifest");
}

#[test]
fn adr0049_i7_a_separator_out_of_range_is_invalid_manifest() {
    for separator in ["U+D800", "U+110000", "0020", "U+20"] {
        let manifest = format!(
            "{HEAD}word_separators = [\"{separator}\"]\n{}{}",
            glyphs(),
            word(&["a", "n"], "w_an"),
        );
        assert_eq!(code(&manifest), "invalid_manifest", "{separator}");
    }
}

#[test]
fn adr0049_i7_a_word_ligature_over_a_separator_is_invalid_manifest() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyphs(),
        word(&["a", "n", "space", "x"], "w_nx"),
    );
    assert_eq!(code(&manifest), "invalid_manifest");
    // The same components without `boundary` are a plain ligature.
    let manifest = format!(
        "{HEAD}{}{}",
        glyphs(),
        ligature(&["a", "n", "space", "x"], "w_nx", ""),
    );
    build(&manifest);
}

#[test]
fn adr0049_i7_a_word_ligature_with_notdef_is_invalid_manifest() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyph(".notdef", ""),
        glyphs(),
        word(&[".notdef", "a"], "w_an"),
    );
    assert_eq!(code(&manifest), "invalid_manifest");
}

#[test]
fn adr0049_i7_a_word_ligature_with_an_alternate_of_the_space_is_invalid_manifest() {
    let manifest = format!(
        "{HEAD}{}{}{}{}",
        glyphs(),
        glyph("space.alt", ""),
        alternate("space", "space.alt", "ss01"),
        word(&["a", "space.alt"], "w_an"),
    );
    assert_eq!(code(&manifest), "invalid_manifest");
}

#[test]
fn adr0045_i10_two_ligatures_of_the_same_components_differing_in_boundary_are_duplicates() {
    let manifest = format!(
        "{HEAD}{}{}{}",
        glyphs(),
        word(&["a", "n"], "w_an"),
        ligature(&["a", "n"], "w_ann", ""),
    );
    assert_eq!(code(&manifest), "duplicate_ligature");
}
