//! ADR 0043 I2 and I3: the `emoji` field of `font inspect` against the check
//! that `compose` runs on an emoji face (`check_emoji_face`). The faces are
//! the fonts that ktav read while `cargo test` ran (ADR 0040) and two faces
//! built here whose `emoji` is `null`.

use super::readback::{face_count, fonts};
use super::*;

fn be(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

/// A face with `head`, `maxp` and the given `cmap`, if any.
fn built(cmap: Option<Vec<u8>>) -> Vec<u8> {
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&[0x5f, 0x0f, 0x3c, 0xf5]);
    head[18..20].copy_from_slice(&be(&[1000]));
    let tables = [(*b"head", head), (*b"maxp", be(&[0, 0x5000, 2]))]
        .into_iter()
        .chain(cmap.map(|cmap| (*b"cmap", cmap)))
        .collect();
    sfnt([0, 1, 0, 0], tables).unwrap()
}

/// A `cmap` with one format 4 subtable of `platform` and `encoding` that maps
/// U+263A to glyph 1.
fn cmap(platform: u16, encoding: u16) -> Vec<u8> {
    let code = 0x263A;
    let mut table = be(&[0, 1, platform, encoding, 0, 12]);
    table.extend(be(&[4, 32, 0, 4, 4, 1, 0]));
    table.extend(be(&[code, 0xFFFF, 0, code, 0xFFFF]));
    table.extend(be(&[1u16.wrapping_sub(code), 1, 0, 0]));
    table
}

/// The reason of the check, `None` when it accepts the face.
fn check_reason(
    bytes: &[u8],
    face: u32,
) -> std::result::Result<Option<&'static str>, &'static str> {
    check_emoji_face(bytes, face)
        .map(|checked| checked.composable.err().map(|issue| issue.reason))
        .map_err(|issue| issue.reason)
}

/// The emoji-class characters of the best Unicode subtable, counted again.
fn recounted(bytes: &[u8], face: u32) -> usize {
    let font = FontRef::from_index(bytes, face).unwrap();
    best_unicode_characters(&font)
        .unwrap()
        .unwrap()
        .keys()
        .filter(|&&character| CharacterClass::in_emoji_class(character))
        .count()
}

/// Checks one face and returns whether its `emoji` is present.
fn agrees(name: &str, bytes: &[u8], face: u32) -> bool {
    let inspected = inspect_emoji(bytes, face);
    match (check_reason(bytes, face), inspected) {
        (Ok(reason), Some(emoji)) => {
            assert_eq!(emoji.composable.reason, reason, "{name} face {face}");
            assert_eq!(emoji.composable.accepted, reason.is_none());
            assert_eq!(emoji.mapped, recounted(bytes, face), "{name} face {face}");
            true
        }
        (Err(reason), None) => {
            assert!(
                matches!(reason, "unreadable" | "unsupported_cmap"),
                "{name} face {face}: {reason}"
            );
            false
        }
        (checked, inspected) => {
            panic!("{name} face {face}: {checked:?} and {inspected:?}")
        }
    }
}

#[test]
fn adr0043_i2_i3_inspect_counts_and_reasons_match_the_compose_check() {
    let present: Vec<bool> = fonts()
        .iter()
        .flat_map(|(name, bytes)| (0..face_count(bytes)).map(move |face| agrees(name, bytes, face)))
        .collect();
    assert!(present.iter().any(|&present| present));
    assert!(present.iter().any(|&present| !present));

    let mapped = built(Some(cmap(3, 1)));
    assert!(agrees("unicode", &mapped, 0));
}

#[test]
fn adr0043_i3_faces_without_emoji_fail_the_check_as_unreadable_or_unsupported_cmap() {
    let without_cmap = built(None);
    assert!(!agrees("no cmap", &without_cmap, 0));
    assert_eq!(check_reason(&without_cmap, 0), Err("unreadable"));

    let symbol = built(Some(cmap(3, 0)));
    assert!(!agrees("symbol", &symbol, 0));
    assert_eq!(check_reason(&symbol, 0), Err("unsupported_cmap"));
}
