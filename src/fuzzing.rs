//! Local parser entry points shared by the seed tests and cargo-fuzz.

use crate::{base64, deflate, tar as tar_reader, zip as zip_reader};
use std::{
    collections::BTreeSet,
    io::{self, Cursor, Write},
};
use zip_reader::{ZipArchive, ZipWriter, write::FileOptions};

#[cfg(not(target_os = "wasi"))]
pub fn catalog_index(data: &[u8]) {
    let _ = crate::catalog::parse_index(data, "1");
}

#[cfg(not(target_os = "wasi"))]
pub fn deb(data: &[u8]) {
    crate::catalog::sync::debian::fuzz_member(data);
}

#[cfg(not(target_os = "wasi"))]
pub fn debian_text(data: &[u8]) {
    crate::catalog::sync::debian::fuzz_text(data);
}

#[cfg(not(target_os = "wasi"))]
pub fn upstream_record(data: &[u8]) {
    crate::catalog::sync::fuzz_upstream_record(data);
}

#[cfg(not(target_os = "wasi"))]
pub fn license(data: &[u8]) {
    crate::catalog::sync::fuzz_license(data);
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub fn edit_tables(data: &[u8]) {
    crate::glyphs::edit::fuzz_edit_tables(data);
}

pub type Target = (&'static str, fn(&[u8]));

pub const TARGETS: &[Target] = &[
    ("zip", zip),
    ("tar", tar),
    #[cfg(not(target_os = "wasi"))]
    ("deb", deb),
    #[cfg(not(target_os = "wasi"))]
    ("catalog_index", catalog_index),
    #[cfg(not(target_os = "wasi"))]
    ("debian_text", debian_text),
    #[cfg(not(target_os = "wasi"))]
    ("upstream_record", upstream_record),
    #[cfg(not(target_os = "wasi"))]
    ("license", license),
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    ("manifest", manifest),
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    ("edit_tables", edit_tables),
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    ("compose_tables", compose_tables),
    ("roundtrip", roundtrip),
];

pub fn zip(data: &[u8]) {
    let Ok(mut archive) = ZipArchive::new(Cursor::new(data)) else {
        return;
    };
    for index in 0..archive.len() {
        let name = match archive.by_index(index) {
            Ok(mut member) => {
                let _ = io::copy(&mut member, &mut io::sink());
                member.name().to_owned()
            }
            Err(_) => continue,
        };
        let _ = archive.by_name(&name);
    }
}

pub fn tar(data: &[u8]) {
    tar_reader::Archive::new(data).files().for_each(drop);
    tar_reader::Archive::new(data)
        .select(|_| false, u64::MAX)
        .for_each(drop);
    tar_reader::Archive::new(data)
        .select(|_| true, 0)
        .for_each(drop);
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub fn manifest(data: &[u8]) {
    use crate::{
        compose::Recipe,
        glyphs::{Manifest, edit::EditManifest},
    };
    use std::path::Path;

    let text = String::from_utf8_lossy(data);
    let base = Path::new("/nonexistent");
    let _ = Manifest::parse(&text, base);
    let _ = EditManifest::parse(&text, base);
    let _ = Recipe::parse(&text);
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub fn compose_tables(data: &[u8]) {
    use crate::{compose_color, compose_emoji, compose_identity, compose_layout, font_data::Face};

    if let Ok(face) = Face::from_index(data, 0) {
        let _ = compose_color::ColorFace::read(&face);
        let _ = compose_emoji::EmojiLayout::read(&face);
        let _ = compose_layout::gsub::FaceGsub::read(&face);
    }
    let Some((header, table)) = data.split_first_chunk::<4>() else {
        return;
    };
    compose_color::fuzz_read_node(table, u16::from_be_bytes([header[1], header[2]]), header[0]);
    let offset = u16::from_be_bytes([header[0], header[1]]);
    let _ = compose_emoji::check_context_offsets(offset, table);
    let _ = compose_identity::read_string(
        table,
        usize::from(offset),
        u16::from_be_bytes([header[2], header[3]]),
    );
}

pub fn roundtrip(data: &[u8]) {
    let compressed = deflate::compress(data);
    let inflated = sofel_inflate::deflate(&compressed, data.len()).unwrap();
    check_roundtrip(data, &inflated);

    let encoded = base64::STANDARD.encode(data);
    let decoded = base64::STANDARD.decode(encoded).unwrap();
    check_roundtrip(data, &decoded);

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file("member", FileOptions::default()).unwrap();
    writer.write_all(data).unwrap();
    let mut archive = ZipArchive::new(writer.finish().unwrap()).unwrap();
    assert_eq!(archive.len(), 1);
    let member = archive.by_index(0).unwrap();
    assert_eq!(member.name(), "member");
    use std::io::Read;
    let mut restored = Vec::new();
    let mut member = member;
    member.read_to_end(&mut restored).unwrap();
    check_roundtrip(data, &restored);
}

fn check_roundtrip(expected: &[u8], actual: &[u8]) {
    // Do not include the tested input in the diagnostic.
    assert!(expected == actual, "a round trip changed the input");
}

pub fn target_sets_match(
    files: &BTreeSet<String>,
    registered: &BTreeSet<String>,
    seeds: &BTreeSet<String>,
    matrix: &BTreeSet<String>,
    regressions: &BTreeSet<String>,
) -> bool {
    files == registered && files == seeds && files == matrix && regressions.is_subset(files)
}

#[cfg(test)]
mod tests {
    use super::check_roundtrip;

    #[test]
    #[should_panic(expected = "a round trip changed the input")]
    fn adr0052_i2_failed_roundtrip_is_reported() {
        check_roundtrip(b"input", b"output");
    }
}
