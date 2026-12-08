//! The readback of ADR 0040: the values that ktav reads from the test fonts.
//!
//! The values were recorded from the implementation on read-fonts and skrifa,
//! before the font reading moved to sofel, and are compared with the values
//! of the current implementation. The test fonts are the fonts that ktav read
//! while `cargo test` ran (`tests/fixtures/adr0040/fonts.tar.gz`). Each
//! section of each face is kept as the first 16 hexadecimal digits of the
//! SHA-256 of its text (`tests/fixtures/adr0040/readback.tsv`).
//!
//! `KTAV_ADR0040_RECORD=1` writes the expected values again, and
//! `KTAV_ADR0040_DUMP=<directory>` writes the text of every section.

use super::*;
use crate::{compose_identity, compose_layout::FaceGsub, probe, purpose};
use read_fonts::{FileRef, tables::cmap::CmapIterLimits};
use std::fmt::{Debug, Write as _};

const FONTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/adr0040/fonts.tar.gz"
);
const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/adr0040/readback.tsv"
);

fn code(error: &Error) -> String {
    format!("err:{}", error.code)
}

fn shown<T: Debug>(value: Result<T>) -> String {
    match value {
        Ok(value) => format!("{value:?}"),
        Err(error) => code(&error),
    }
}

fn read<T>(value: std::result::Result<T, read_fonts::ReadError>) -> Result<T> {
    value.map_err(read_error)
}

/// Codepoints that every face is asked for, besides the codepoints of its
/// subtables.
fn probe_codepoints() -> BTreeSet<u32> {
    (0..=0x3100)
        .chain(0xF000..=0xFFFF)
        .chain(0x1_F000..=0x1_F6FF)
        .chain([0x2_0000, 0x2_A6DF, 0x10_FFFF, 0x11_0000])
        .collect()
}

fn face_count(bytes: &[u8]) -> u32 {
    match FileRef::new(bytes) {
        Ok(FileRef::Collection(collection)) => collection.len(),
        Ok(FileRef::Font(_)) => 1,
        Err(_) => 0,
    }
}

/// The sections of one font file, as (name, text).
fn readback(bytes: &[u8]) -> Vec<(String, String)> {
    let mut sections = Vec::new();
    let target = probe::Target {
        source: "font".to_owned(),
        bytes: bytes.to_vec(),
        face: None,
    };
    sections.push((
        "probe".to_owned(),
        match probe::inspect(&target) {
            Ok(inspection) => serde_json::to_string(&inspection).unwrap(),
            Err(error) => code(&error),
        },
    ));
    sections.push(("faces".to_owned(), shown(crate::read_faces(bytes))));
    sections.push((
        "copyright".to_owned(),
        crate::sfnt::has_copyright_notice(bytes).to_string(),
    ));
    let count = face_count(bytes);
    sections.push(("count".to_owned(), count.to_string()));
    for face in 0..count.max(1) {
        sections.extend(
            readback_face(bytes, face)
                .into_iter()
                .map(|(name, text)| (format!("{face}.{name}"), text)),
        );
    }
    sections
}

fn readback_face(bytes: &[u8], face: u32) -> Vec<(&'static str, String)> {
    let font = match FontRef::from_index(bytes, face) {
        Ok(font) => font,
        Err(_) => return vec![("open", "err".to_owned())],
    };
    let mut out = vec![("open", "ok".to_owned())];
    let tag = |tag: &[u8; 4]| font.table_data(Tag::new(tag)).is_some();
    out.push((
        "tables",
        font.table_directory()
            .table_records()
            .iter()
            .map(|record| {
                format!(
                    "{}:{}:{:?}",
                    record.tag(),
                    record.length(),
                    font.table_data(record.tag()).map(|data| data.len())
                )
            })
            .collect::<Vec<_>>()
            .join(" "),
    ));
    out.push((
        "version",
        format!("{:08X}", font.table_directory().sfnt_version()),
    ));
    out.push((
        "head",
        shown(read(font.head()).map(|head| head.units_per_em())),
    ));
    out.push(("head_units", shown(head_units(&font))));
    let glyphs = read(font.maxp()).map(|maxp| u32::from(maxp.num_glyphs()));
    out.push(("maxp", shown(glyphs.clone())));
    out.push((
        "hhea",
        shown(read(font.hhea()).map(|hhea| {
            (
                hhea.ascender().to_i16(),
                hhea.descender().to_i16(),
                hhea.line_gap().to_i16(),
            )
        })),
    ));
    out.push(("os2", format!("{:?}", purpose::metrics(bytes, face))));
    out.push(("os2_read", shown(read(font.os2()).map(|_| ()))));
    out.push(("post", shown(read(font.post()).map(|_| ()))));
    let glyphs = glyphs.unwrap_or(0);
    let ids = || (0..=glyphs + 1).map(GlyphId::new);
    out.push((
        "hmtx",
        shown(read(font.hmtx()).map(|hmtx| {
            ids()
                .map(|id| format!("{:?},{:?}", hmtx.advance(id), hmtx.side_bearing(id)))
                .collect::<Vec<_>>()
                .join(" ")
        })),
    ));
    if tag(b"vmtx") {
        out.push((
            "vmtx",
            shown(read(font.vmtx()).map(|vmtx| {
                ids()
                    .map(|id| format!("{:?},{:?}", vmtx.advance(id), vmtx.side_bearing(id)))
                    .collect::<Vec<_>>()
                    .join(" ")
            })),
        ));
    }
    if tag(b"VORG") {
        out.push((
            "vorg",
            shown(read(font.vorg()).map(|vorg| {
                ids()
                    .map(|id| vorg.vertical_origin_y(id).to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            })),
        ));
    }
    out.extend(readback_cmap(&font));
    out.push(("names", readback_names(&font)));
    out.push((
        "gsub_vertical",
        shown(read_vertical_substitutions(&font).map(|substitutions| {
            substitutions
                .0
                .iter()
                .map(|(feature, sequences)| {
                    let sequences: Vec<Vec<Vec<(u32, u32)>>> = sequences
                        .iter()
                        .map(|sequence| {
                            sequence
                                .iter()
                                .map(|rules| {
                                    rules
                                        .iter()
                                        .map(|(from, to)| (from.to_u32(), to.to_u32()))
                                        .collect()
                                })
                                .collect()
                        })
                        .collect();
                    format!("{}={sequences:?}", String::from_utf8_lossy(feature))
                })
                .collect::<Vec<_>>()
        })),
    ));
    out.push(("gsub_emoji", shown(EmojiLayout::read(&font))));
    out.push(("gsub_face", shown(FaceGsub::read(&font))));
    let [gsub, gpos, gdef] = compose_layout::readback_layouts(&font);
    out.push(("layout_gsub", shown(gsub)));
    out.push(("layout_gpos", shown(gpos)));
    out.push(("layout_gdef", shown(gdef)));
    out.push((
        "glyph_classes",
        shown(compose_layout::has_glyph_classes(&font)),
    ));
    out.push((
        "color",
        format!(
            "{} {}",
            compose_color::has_color_tables(&font),
            shown(ColorFace::read(&font).and_then(|color| color.references()))
        ),
    ));
    if tag(b"glyf") {
        out.push((
            "glyf",
            (0..glyphs)
                .map(|id| {
                    match expanded_outline(&font, GlyphId::new(id), 0, &mut u32::from(u16::MAX)) {
                        Ok(outline) => format!(
                            "{:?}/{:?}/{}",
                            outline.points, outline.ends, outline.overlap
                        ),
                        Err(error) => code(&error),
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    if tag(b"glyf") || tag(b"CFF ") {
        out.push((
            "outline",
            (0..glyphs)
                .map(|id| {
                    match compose_cff::outline(&font, GlyphId::new(id), Transform::IDENTITY) {
                        Ok(glyph) => format!("{:02X?}/{:?}", glyph.path_bytes(), glyph.bounds),
                        Err(error) => code(&error),
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    out
}

fn readback_cmap(font: &FontRef<'_>) -> Vec<(&'static str, String)> {
    let cmap = match read(font.cmap()) {
        Ok(cmap) => cmap,
        Err(error) => return vec![("cmap", code(&error))],
    };
    let mut out = vec![("cmap", "ok".to_owned())];
    let mut codepoints = probe_codepoints();
    let records = cmap
        .encoding_records()
        .iter()
        .map(|record| {
            let subtable = record.subtable(cmap.offset_data());
            if let Ok(subtable) = &subtable {
                codepoints.extend(
                    subtable
                        .iter_with_limits(CmapIterLimits::default())
                        .take(5000)
                        .map(|(codepoint, _)| codepoint),
                );
            }
            format!(
                "{}/{}:{}",
                record.platform_id() as u16,
                record.encoding_id(),
                match subtable {
                    Ok(subtable) => format!("{}", subtable_format(&subtable)),
                    Err(_) => "err".to_owned(),
                }
            )
        })
        .collect::<Vec<_>>();
    out.push(("cmap_records", records.join(" ")));
    out.push((
        "cmap_best",
        shown(read(best_unicode_characters(font)).map(|characters| {
            characters.map(|characters| characters.into_iter().map(u32::from).collect::<Vec<_>>())
        })),
    ));
    out.push((
        "cmap_unicode",
        shown(
            compose_identity::unicode_characters(font).map(|characters| {
                characters
                    .map(|characters| characters.into_iter().map(u32::from).collect::<Vec<_>>())
            }),
        ),
    ));
    out.push((
        "cmap_map",
        codepoints
            .into_iter()
            .filter_map(|codepoint| match nominal_glyph(font, codepoint) {
                Ok(Some(glyph)) => Some(format!("{codepoint:X}:{}", glyph.to_u32())),
                Ok(None) => None,
                Err(error) => Some(format!("{codepoint:X}:{}", code(&error))),
            })
            .collect::<Vec<_>>()
            .join(" "),
    ));
    out.push((
        "cmap_uvs",
        shown(compose_emoji::check_variation_sequences(font)),
    ));
    out
}

fn subtable_format(subtable: &CmapSubtable<'_>) -> u16 {
    match subtable {
        CmapSubtable::Format0(_) => 0,
        CmapSubtable::Format2(_) => 2,
        CmapSubtable::Format4(_) => 4,
        CmapSubtable::Format6(_) => 6,
        CmapSubtable::Format8(_) => 8,
        CmapSubtable::Format10(_) => 10,
        CmapSubtable::Format12(_) => 12,
        CmapSubtable::Format13(_) => 13,
        CmapSubtable::Format14(_) => 14,
        _ => u16::MAX,
    }
}

fn readback_names(font: &FontRef<'_>) -> String {
    let names = match read(font.name()) {
        Ok(names) => names,
        Err(error) => return code(&error),
    };
    let mut text = format!(
        "version {} tags {:?}\n",
        names.version(),
        names.lang_tag_record().map(|tags| tags.len())
    );
    for record in names.name_record() {
        let _ = writeln!(
            text,
            "{}/{}/{}/{}: {}",
            record.platform_id(),
            record.encoding_id(),
            record.language_id(),
            record.name_id().to_u16(),
            match read(record.string(names.string_data())) {
                Ok(string) => format!("{:?}", string.to_string()),
                Err(error) => code(&error),
            }
        );
    }
    let _ = write!(
        text,
        "family {:?} style {:?}",
        crate::sfnt::family_name(&names),
        crate::sfnt::style_name(&names)
    );
    text
}

/// The test fonts, as (name, bytes).
fn fonts() -> Vec<(String, Vec<u8>)> {
    let archive = crate::gzip::decompress(&fs::read(FONTS).unwrap()).unwrap();
    crate::tar::Archive::new(&archive[..])
        .files()
        .collect::<std::io::Result<Vec<_>>>()
        .unwrap()
}

fn digest(text: &str) -> String {
    crate::sha256(text.as_bytes())[..16].to_owned()
}

#[test]
fn adr0040_i1_readback_of_the_test_fonts_is_unchanged() {
    let dump = std::env::var_os("KTAV_ADR0040_DUMP").map(PathBuf::from);
    let actual: Vec<(String, String, String)> = fonts()
        .iter()
        .flat_map(|(name, bytes)| {
            let sections = readback(bytes);
            if let Some(dump) = &dump {
                let text = sections
                    .iter()
                    .map(|(section, text)| format!("== {section}\n{text}\n"))
                    .collect::<String>();
                fs::write(dump.join(format!("{name}.txt")), text).unwrap();
            }
            sections
                .into_iter()
                .map(|(section, text)| (name.clone(), section, digest(&text)))
                .collect::<Vec<_>>()
        })
        .collect();
    let rows = actual
        .iter()
        .map(|(font, section, digest)| format!("{font}\t{section}\t{digest}\n"))
        .collect::<String>();
    if std::env::var_os("KTAV_ADR0040_RECORD").is_some() {
        fs::write(GOLDEN, rows).unwrap();
        return;
    }
    let expected = fs::read_to_string(GOLDEN).unwrap();
    let expected: BTreeSet<&str> = expected.lines().collect();
    let actual: BTreeSet<&str> = rows.lines().collect();
    let missing: Vec<_> = expected.difference(&actual).collect();
    let extra: Vec<_> = actual.difference(&expected).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "expected rows that differ: {missing:#?}\nactual rows that differ: {extra:#?}"
    );
}

/// The inputs of the table of ADR 0040, built in the test.
mod boundary {
    use super::*;

    pub(super) fn be(values: &[u16]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }

    pub(super) fn head_table() -> Vec<u8> {
        let mut head = vec![0; 54];
        head[..4].copy_from_slice(&[0, 1, 0, 0]);
        head[12..16].copy_from_slice(&[0x5f, 0x0f, 0x3c, 0xf5]);
        head[18..20].copy_from_slice(&be(&[1000]));
        head
    }

    pub(super) fn hhea_table() -> Vec<u8> {
        let mut hhea = vec![0; 36];
        hhea[..6].copy_from_slice(&be(&[1, 0, 800]));
        hhea[34..36].copy_from_slice(&be(&[2]));
        hhea
    }

    pub(super) fn name_table(records: &[([u16; 4], &[u8])]) -> Vec<u8> {
        let mut table = be(&[0, records.len() as u16, 6 + 12 * records.len() as u16]);
        let mut strings = Vec::new();
        for (ids, string) in records {
            table.extend(be(ids));
            table.extend(be(&[string.len() as u16, strings.len() as u16]));
            strings.extend_from_slice(string);
        }
        table.extend(strings);
        table
    }

    pub(super) fn cmap_table(subtables: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
        let mut table = be(&[0, subtables.len() as u16]);
        let mut offset = 4 + 8 * subtables.len();
        for (platform, encoding, data) in subtables {
            table.extend(be(&[*platform, *encoding]));
            table.extend((offset as u32).to_be_bytes());
            offset += data.len();
        }
        for (_, _, data) in subtables {
            table.extend(data);
        }
        table
    }

    /// A format 4 subtable with one segment for `code` and the final segment.
    pub(super) fn format4(code: u16, glyph: u16) -> Vec<u8> {
        let mut table = be(&[4, 32, 0, 4, 4, 1, 0]);
        table.extend(be(&[code, 0xFFFF, 0, code, 0xFFFF]));
        table.extend(be(&[glyph.wrapping_sub(code), 1, 0, 0]));
        table
    }

    /// A format 6 subtable from `first` with `glyphs`.
    pub(super) fn format6(first: u16, glyphs: &[u16]) -> Vec<u8> {
        let mut table = be(&[
            6,
            10 + 2 * glyphs.len() as u16,
            0,
            first,
            glyphs.len() as u16,
        ]);
        table.extend(be(glyphs));
        table
    }

    /// A format 2 subtable whose single bytes map `code` to `glyph`.
    pub(super) fn format2(code: u8, glyph: u16) -> Vec<u8> {
        let mut glyphs = [0u16; 256];
        glyphs[usize::from(code)] = glyph;
        let mut table = be(&[2, 6 + 512 + 8 + 512, 0]);
        table.extend(be(&[0; 256]));
        table.extend(be(&[0, 256, 0, 2]));
        table.extend(be(&glyphs));
        table
    }

    /// A `GSUB` whose `ccmp` and `vert` use lookup 0 of `kind`, or a null
    /// LookupList with `kind` 0.
    pub(super) fn gsub(kind: u16) -> Vec<u8> {
        let features = {
            let mut list = be(&[2]);
            list.extend(b"ccmp");
            list.extend(be(&[14]));
            list.extend(b"vert");
            list.extend(be(&[14]));
            list.extend(be(&[0, 1, 0]));
            list
        };
        let lookups = {
            let mut list = be(&[1, 4]);
            list.extend(be(&[kind, 0, 1, 8]));
            list.extend(be(&[1, 6, 0, 1, 0, 0]));
            list
        };
        let mut table = be(&[1, 0, 0, 10]);
        if kind == 0 {
            table.extend(be(&[0]));
            table.extend(features);
        } else {
            table.extend(be(&[10 + features.len() as u16]));
            table.extend(features);
            table.extend(lookups);
        }
        table
    }

    /// The fixture of `tests/compose_cff.rs` with `FontMatrix` in the Top
    /// DICT when `matrix` is given, and a curve with the controls 105.5 and
    /// 400.5.
    pub(super) fn cff(matrix: Option<&[u8]>) -> Vec<u8> {
        let charstrings: [&[u8]; 2] = [
            &[14],
            &[
                139, 139, 21, // rmoveto(0, 0)
                255, 0, 0x69, 0x80, 0, 255, 1, 0x90, 0x80, 0, // 105.5 400.5
                239, 139, 239, 255, 0xFE, 0x6F, 0x80, 0, 8, // rrcurveto
                14,
            ],
        ];
        let mut top = Vec::new();
        if let Some(matrix) = matrix {
            top.extend(matrix);
            top.extend([12, 7]);
        }
        top.extend([141, 12, 6]);
        let at = |top: usize| 4 + 6 + (5 + top + 6) + 4;
        let offset = at(top.len()) as i32;
        top.push(29);
        top.extend(offset.to_be_bytes());
        top.push(17);
        let mut bytes = vec![1, 0, 4, 4];
        bytes.extend([0, 1, 1, 1, 2, b'B']);
        bytes.extend([0, 1, 1, 1, top.len() as u8 + 1]);
        bytes.extend(&top);
        bytes.extend([0, 0, 0, 0]);
        assert_eq!(bytes.len(), offset as usize);
        bytes.extend([0, 2, 1, 1, 2]);
        bytes.push(2 + charstrings[1].len() as u8);
        bytes.extend(charstrings.concat());
        bytes
    }

    /// A face with three glyphs, two long horizontal metrics and the
    /// `tables` that replace or add to the defaults.
    pub(super) fn face(version: [u8; 4], tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
        let mut post = vec![0; 32];
        post[1] = 3;
        let mut all: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::from([
            (*b"OS/2", vec![0; 78]),
            (*b"cmap", cmap_table(&[(3, 1, format4(0x41, 1))])),
            (*b"head", head_table()),
            (*b"hhea", hhea_table()),
            (*b"hmtx", be(&[500, 10, 600, 20, 30])),
            (*b"maxp", be(&[0, 0x5000, 3])),
            (*b"name", name_table(&[([3, 1, 0x409, 1], &be(&[0x41]))])),
            (*b"post", post),
        ]);
        all.extend(tables);
        sfnt(version, all.into_iter().collect()).unwrap()
    }

    pub(super) fn dfont(sfnt: &[u8]) -> Vec<u8> {
        let mut data = (sfnt.len() as u32).to_be_bytes().to_vec();
        data.extend(sfnt);
        let map_offset = 256 + data.len() as u32;
        let header: Vec<u8> = [256, map_offset, data.len() as u32, 50]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        let mut bytes = header.clone();
        bytes.resize(256, 0);
        bytes.extend(&data);
        bytes.extend(&header);
        bytes.extend([0; 8]);
        bytes.extend(be(&[28, 50, 0]));
        bytes.extend(b"sfnt");
        bytes.extend(be(&[0, 10, 128, 0xFFFF]));
        bytes.extend([0; 8]);
        bytes
    }

    pub(super) fn section(bytes: &[u8], name: &str) -> String {
        readback(bytes)
            .into_iter()
            .find(|(section, _)| section == name)
            .map(|(_, text)| text)
            .unwrap_or_else(|| panic!("no section {name}"))
    }
}

use boundary::{
    be, cff, cmap_table, dfont, face, format2, format4, format6, gsub, head_table, hhea_table,
    name_table, section,
};

fn plain(tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    face([0, 1, 0, 0], tables)
}

#[test]
fn adr0040_i1_a_face_without_head_opens_with_its_names() {
    let names = name_table(&[
        ([3, 1, 0x409, 1], &be(&[0x41])),
        ([3, 1, 0x409, 2], &be(&[0x42])),
    ]);
    let bytes = sfnt([0, 1, 0, 0], vec![(*b"name", names)]).unwrap();
    assert_eq!(
        section(&bytes, "faces"),
        r#"[FaceMetadata { face: 0, family: "A", style: "B", version: None }]"#
    );
    assert_eq!(section(&bytes, "0.open"), "ok");
    assert_eq!(section(&bytes, "0.tables"), "name:34:Some(34)");
    assert_eq!(section(&bytes, "0.head"), "err:unsupported_composite_font");
    assert!(section(&bytes, "probe").contains(
        r#""family":"A","style":"B","version":null,"postscript_name":null,"units_per_em":null"#
    ));
}

#[test]
fn adr0040_i1_horizontal_and_vertical_advances_past_the_last_glyph_repeat_the_last_advance() {
    let bytes = plain(vec![
        (*b"vhea", hhea_table()),
        (*b"vmtx", be(&[700, 1, 800, 2, 3])),
    ]);
    // Glyphs 0 to 4 of a face with three glyphs and two long metrics.
    assert_eq!(
        section(&bytes, "0.hmtx"),
        "\"Some(500),Some(10) Some(600),Some(20) Some(600),Some(30) Some(600),None Some(600),None\""
    );
    assert_eq!(
        section(&bytes, "0.vmtx"),
        "\"Some(700),Some(1) Some(800),Some(2) Some(800),Some(3) Some(800),None Some(800),None\""
    );
}

#[test]
fn adr0040_i1_i3_a_truncated_head_reads_as_null_in_probe() {
    let bytes = plain(vec![(*b"head", head_table()[..10].to_vec())]);
    let probe = section(&bytes, "probe");
    assert!(probe.contains(r#""units_per_em":null,"glyph_count":3,"ascender":800"#));
    assert!(probe.contains(r#"{"tag":"head","length":10}"#));
    assert_eq!(section(&bytes, "0.head"), "err:unsupported_composite_font");
}

#[test]
fn adr0040_i1_format4_pairs_past_the_glyph_count_stay() {
    let bytes = plain(vec![(*b"cmap", cmap_table(&[(3, 1, format4(0x41, 5))]))]);
    assert_eq!(section(&bytes, "0.cmap_best"), "Some([65])");
    assert_eq!(section(&bytes, "0.cmap_map"), "41:5 FFFF:0");
    // The identity check refuses the absent glyph.
    assert_eq!(
        section(&bytes, "0.cmap_unicode"),
        "err:unsupported_composite_font"
    );
    assert!(section(&bytes, "probe").contains(r#""character_count":1"#));
}

#[test]
fn adr0040_i1_format2_gives_no_pairs() {
    let bytes = plain(vec![(*b"cmap", cmap_table(&[(3, 1, format2(0x41, 1))]))]);
    assert_eq!(section(&bytes, "0.cmap_records"), "3/1:2");
    assert_eq!(section(&bytes, "0.cmap_best"), "None");
    assert_eq!(section(&bytes, "0.cmap_unicode"), "None");
    assert_eq!(section(&bytes, "0.cmap_map"), "");
    assert!(section(&bytes, "probe").contains(r#""character_count":0"#));
}

#[test]
fn adr0040_i1_an_explicit_zero_of_format6_stops_the_lookup() {
    let bytes = plain(vec![(
        *b"cmap",
        cmap_table(&[(3, 1, format6(0x41, &[0, 2])), (3, 10, format4(0x41, 1))]),
    )]);
    assert_eq!(section(&bytes, "0.cmap_map"), "41:0 42:2 FFFF:0");
}

#[test]
fn adr0040_i1_names_decode_as_before() {
    let bytes = plain(vec![(
        *b"name",
        name_table(&[
            ([1, 1, 0, 1], b"AB"),
            ([3, 1, 0x409, 2], &[0, 0x41, 0]),
            ([3, 1, 0x409, 4], &[0xD8, 0, 0, 0x41]),
        ]),
    )]);
    assert_eq!(
        section(&bytes, "0.names"),
        "version 0 tags None\n1/1/0/1: \"\"\n3/1/1033/2: \"A\"\n3/1/1033/4: \"\u{FFFD}A\"\nfamily None style Some(\"A\")"
    );
}

#[test]
fn adr0040_i1_the_cff_font_matrix_moves_the_points_as_before() {
    // FontMatrix [0.002 0 0.0005 0.002 0 0]: twice the default scale and a
    // skew of half the default scale.
    let matrix = [
        30, 0xa0, 0x02, 0xff, 139, 30, 0xa0, 0x00, 0x5f, 30, 0xa0, 0x02, 0xff, 139, 139,
    ];
    let bytes = face(
        *b"OTTO",
        vec![
            (*b"CFF ", cff(Some(&matrix))),
            (*b"maxp", be(&[0, 0x5000, 2])),
            (*b"hmtx", be(&[500, 10, 600, 20])),
        ],
    );
    // The controls (105.5, 400.5) become (411.25, 801).
    assert_eq!(
        section(&bytes, "0.outline"),
        "[]/None\n[8B, 8B, 15, FF, 01, 9B, 40, 00, 1C, 03, 21, 1C, 00, C8, 8B, FF, FF, FF, C0, 00, 1C, FC, DF, 08]/Some([0, 0, 612, 601])"
    );
}

#[test]
fn adr0040_i2_cff_controls_keep_their_fractions() {
    let bytes = face(
        *b"OTTO",
        vec![
            (*b"CFF ", cff(None)),
            (*b"maxp", be(&[0, 0x5000, 2])),
            (*b"hmtx", be(&[500, 10, 600, 20])),
        ],
    );
    // 105.5 and 400.5 are written as the 16.16 numbers 0x00698000 and
    // 0x01908000.
    assert_eq!(
        section(&bytes, "0.outline"),
        "[]/None\n[8B, 8B, 15, FF, 00, 69, 80, 00, FF, 01, 90, 80, 00, EF, 8B, EF, FF, FE, 6F, 80, 00, 08]/Some([0, 0, 306, 301])"
    );
}

#[test]
fn adr0040_i3_gsub_lookup_type_9_and_a_null_lookup_list_are_errors() {
    for kind in [9, 0] {
        let bytes = plain(vec![(*b"GSUB", gsub(kind))]);
        for name in ["0.gsub_vertical", "0.gsub_emoji", "0.gsub_face"] {
            assert_eq!(
                section(&bytes, name),
                "err:unsupported_composite_font",
                "{kind} {name}"
            );
        }
    }
}

#[test]
fn adr0040_i3_a_dfont_is_an_error() {
    let bytes = dfont(&plain(vec![]));
    assert_eq!(section(&bytes, "probe"), "err:invalid_font");
    assert_eq!(section(&bytes, "faces"), "err:invalid_font");
    assert_eq!(section(&bytes, "count"), "0");
    assert_eq!(section(&bytes, "0.open"), "err");
}
