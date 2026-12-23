//! ADR 0088: the bundled Slop fonts match their sources and keep the
//! promises of their documentation.
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use super::variable_font::{feature_tags, i16_at, table, target};
use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::probe::{self, ShapeRequest};
use ktav_fonts::tempfile;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const FAMILIES: [&str; 6] = ["sans", "serif", "mono", "code", "ud", "math"];
const FIXED: [&str; 2] = ["mono", "code"];
/// The bundled files with the profile that each comes from.
const FILES: [(&str, Option<&str>); 2] = [("variable.ttf", None), ("text.otf", Some("text"))];

fn folder(family: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fonts/slop")
        .join(family)
}

fn bundled(family: &str, file: &str) -> Vec<u8> {
    fs::read(folder(family).join("build").join(file)).unwrap()
}

fn every_file() -> impl Iterator<Item = (String, Vec<u8>)> {
    FAMILIES.into_iter().flat_map(|family| {
        FILES.map(|(file, _)| (format!("{family}/{file}"), bundled(family, file)))
    })
}

fn source(family: &str) -> toml::Table {
    fs::read_to_string(folder(family).join("font.toml"))
        .unwrap()
        .parse()
        .unwrap()
}

fn entries<'a>(manifest: &'a toml::Table, key: &str) -> impl Iterator<Item = &'a toml::Value> {
    manifest[key].as_array().unwrap().iter()
}

#[test]
fn adr0088_i1_bundled_fonts_equal_a_build_from_their_sources() {
    let dir = tempfile::tempdir().unwrap();
    for family in FAMILIES {
        let manifest = Manifest::from_path(&folder(family).join("font.toml")).unwrap();
        for (file, profile) in FILES {
            let manifest = match profile {
                Some(name) => manifest.profile(name).unwrap(),
                None => manifest.clone(),
            };
            let built =
                glyphs::build(&manifest, &dir.path().join(format!("{family}-{file}"))).unwrap();
            assert!(
                fs::read(built.font).unwrap() == bundled(family, file),
                "{family}/{file} is stale; run bin/build-slop-fonts"
            );
        }
    }
}

#[test]
fn adr0088_i2_every_font_covers_printable_ascii() {
    for (name, bytes) in every_file() {
        for character in ' '..='~' {
            let request = ShapeRequest {
                text: character.into(),
                ..ShapeRequest::default()
            };
            let glyphs = probe::shape(&target(&bytes), &request).unwrap().glyphs;
            assert_eq!(glyphs.len(), 1, "{name}: {character:?}");
            assert_ne!(glyphs[0].glyph_id, 0, "{name}: {character:?}");
            assert!(glyphs[0].x_advance > 0, "{name}: {character:?}");
        }
    }
}

#[test]
fn adr0088_i3_bundled_fonts_pass_validation() {
    for (name, bytes) in every_file() {
        let findings = probe::validate(&target(&bytes)).findings;
        assert!(findings.is_empty(), "{name}: {findings:#?}");
    }
}

#[test]
fn adr0088_i4_name_tables_hold_no_maker() {
    for (name, bytes) in every_file() {
        let data = table(&bytes, b"name");
        let count = usize::from(i16_at(data, 2) as u16);
        let ids: BTreeSet<i16> = (0..count)
            .map(|index| i16_at(data, 6 + 12 * index + 6))
            .collect();
        assert!(ids.contains(&13) && ids.contains(&14), "{name}: {ids:?}");
        assert!((7..=12).all(|id| !ids.contains(&id)), "{name}: {ids:?}");
    }
}

#[test]
fn adr0088_i5_fixed_pitch_fonts_keep_the_cell_width() {
    for family in FIXED {
        let manifest = source(family);
        let ligatures: Vec<(&str, i16)> = entries(&manifest, "lookup")
            .filter(|lookup| lookup["name"].as_str() == Some("code_ligatures"))
            .flat_map(|lookup| lookup["rules"].as_array().unwrap())
            .map(|rule| {
                let parts = rule["components"].as_array().unwrap().len();
                (rule["glyph"].as_str().unwrap(), 600 * parts as i16)
            })
            .collect();
        assert_eq!(ligatures.is_empty(), family == "mono");

        let bytes = bundled(family, "variable.ttf");
        let metrics = table(&bytes, b"hmtx");
        let long = usize::from(i16_at(table(&bytes, b"hhea"), 34) as u16);
        let advance = |glyph: usize| i16_at(metrics, 4 * glyph.min(long - 1));
        // `.notdef` is the first entry, so an index is a glyph ID.
        assert_eq!(manifest["glyph"][0]["name"].as_str(), Some(".notdef"));
        for (index, glyph) in entries(&manifest, "glyph").enumerate() {
            let name = glyph["name"].as_str().unwrap();
            let expected = if glyph.get("advance").is_some() {
                0
            } else {
                ligatures
                    .iter()
                    .find(|(ligature, _)| *ligature == name)
                    .map_or(600, |(_, width)| *width)
            };
            assert_eq!(advance(index), expected, "{family}: {name}");
        }
    }
}

#[test]
fn adr0088_i6_text_fonts_hold_only_the_features_of_their_profile() {
    for family in FAMILIES {
        let manifest = source(family);
        let expected: BTreeSet<String> = entries(&manifest, "profile")
            .filter(|profile| profile["name"].as_str() == Some("text"))
            .flat_map(|profile| profile["features"].as_array().unwrap())
            .map(|tag| tag.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            feature_tags(&bundled(family, "text.otf")),
            expected,
            "{family}"
        );
    }
}

/// `rand` is on by default, so a repeated character shows whether a feature
/// that is on by default changes its shape.
#[test]
fn adr0088_i7_repeated_characters_keep_one_glyph_by_default() {
    for (name, bytes) in every_file() {
        for character in '!'..='~' {
            let request = ShapeRequest {
                text: format!("{character} ").repeat(32),
                ..ShapeRequest::default()
            };
            let glyphs: BTreeSet<u32> = probe::shape(&target(&bytes), &request)
                .unwrap()
                .glyphs
                .iter()
                .step_by(2)
                .map(|glyph| glyph.glyph_id)
                .collect();
            assert_eq!(glyphs.len(), 1, "{name}: {character:?}");
        }
    }
}
