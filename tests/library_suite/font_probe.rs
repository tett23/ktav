//! Tests for inspecting, validating, shaping and rendering font files (ADR 0033).

use ktav_fonts::tempfile;
use ktav_fonts::zip::{ZipWriter, write::FileOptions};
use ktav_fonts::{
    DocumentRole, Library, LicenseKind, Origin,
    catalog::{
        ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
        install,
    },
    probe::{self, RenderRequest, ShapeRequest, Subject, Target},
    sha256,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    num::NonZeroU16,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

type Tables = Vec<([u8; 4], Vec<u8>)>;

fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn padded(mut data: Vec<u8>) -> Vec<u8> {
    data.resize(data.len().next_multiple_of(4), 0);
    data
}

fn checksum(data: &[u8]) -> u32 {
    padded(data.to_vec())
        .chunks(4)
        .map(|chunk| u32::from_be_bytes(chunk.try_into().unwrap()))
        .fold(0u32, u32::wrapping_add)
}

fn name_table(records: &[(u16, &str)]) -> Vec<u8> {
    let mut name = words(&[0, records.len() as u16, (6 + records.len() * 12) as u16]);
    let mut storage = Vec::new();
    for &(id, value) in records {
        let offset = storage.len() as u16;
        storage.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
        name.extend(words(&[
            3,
            1,
            0x0409,
            id,
            storage.len() as u16 - offset,
            offset,
        ]));
    }
    name.extend(storage);
    name
}

/// Glyphs of the test font: advance and an optional rectangle.
const GLYPHS: [(u16, Option<[i16; 4]>); 5] = [
    (500, None),
    (600, Some([0, 0, 500, 700])),
    (900, Some([0, 0, 800, 700])),
    (1000, Some([0, 0, 1000, 1000])),
    (250, None),
];

fn rectangle([x0, y0, x1, y1]: [i16; 4]) -> Vec<u8> {
    let values = [1, x0, y0, x1, y1, 3, 0]
        .into_iter()
        .map(|value| value as u16)
        .collect::<Vec<_>>();
    let mut glyph = words(&values);
    glyph.extend([1, 1, 1, 1]);
    let deltas = [x0, 0, x1 - x0, 0, y0, y1 - y0, 0, y0 - y1];
    glyph.extend(words(
        &deltas.iter().map(|value| *value as u16).collect::<Vec<_>>(),
    ));
    padded(glyph)
}

/// A TrueType font mapping `A`, `B` and `C` to rectangles with different
/// advances and the space to an empty glyph. With `color`, `A` is a COLR v0
/// glyph with one red layer.
fn glyph_tables(family: &str, color: bool) -> Tables {
    let glyphs = GLYPHS
        .iter()
        .map(|(_, rect)| rect.map(rectangle).unwrap_or_default())
        .collect::<Vec<_>>();
    let loca = glyphs
        .iter()
        .scan(0u32, |offset, glyph| {
            let start = *offset;
            *offset += glyph.len() as u32;
            Some(start)
        })
        .chain([glyphs.iter().map(|glyph| glyph.len() as u32).sum()])
        .flat_map(u32::to_be_bytes)
        .collect::<Vec<_>>();
    let hmtx = words(
        &GLYPHS
            .iter()
            .flat_map(|(advance, _)| [*advance, 0])
            .collect::<Vec<_>>(),
    );
    let mut os2 = words(&[
        4, 650, 400, 5, 0, 650, 600, 0, 75, 650, 600, 0, 350, 50, 300, 0,
    ]);
    os2.extend([0; 10]);
    os2.extend([0, 0, 0, 1]);
    os2.extend([0; 12]);
    os2.extend(*b"NONE");
    os2.extend(words(&[
        0x40,
        0x20,
        0x43,
        800,
        -200i16 as u16,
        0,
        1000,
        200,
        0,
        1,
        0,
        0,
        500,
        700,
        0,
        0x20,
        0,
    ]));
    let mut cmap = words(&[0, 1, 3, 1, 0, 12]);
    cmap.extend(words(&[
        4,
        40,
        0,
        6,
        4,
        1,
        2,
        0x20,
        0x43,
        0xFFFF,
        0,
        0x20,
        0x41,
        0xFFFF,
        4u16.wrapping_sub(0x20),
        1u16.wrapping_sub(0x41),
        1,
        0,
        0,
        0,
    ]));
    let postscript = format!("{}-Regular", family.replace(' ', ""));
    let full = format!("{family} Regular");
    let mut tables = vec![
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyphs.concat()),
        (
            *b"head",
            words(&[
                1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 3, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1000,
                1000, 0, 8, 2, 1, 0,
            ]),
        ),
        (
            *b"hhea",
            words(&[
                1,
                0,
                800,
                -200i16 as u16,
                0,
                1000,
                0,
                0,
                1000,
                1,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                5,
            ]),
        ),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (
            *b"maxp",
            words(&[1, 0, 5, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
        (
            *b"name",
            name_table(&[
                (1, family),
                (2, "Regular"),
                (3, &postscript),
                (4, &full),
                (5, "Version 1.000"),
                (6, &postscript),
            ]),
        ),
        (
            *b"post",
            words(&[3, 0, 0, 0, -100i16 as u16, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ];
    if color {
        tables.push((*b"COLR", words(&[0, 1, 0, 14, 0, 20, 1, 1, 0, 1, 1, 0])));
        let mut cpal = words(&[0, 1, 1, 1, 0, 14, 0]);
        cpal.extend([0, 0, 255, 255]);
        tables.push((*b"CPAL", cpal));
    }
    tables
}

fn directory(tables: &Tables, mut offset: u32) -> Vec<u8> {
    let count = tables.len() as u16;
    let selector = 15 - count.leading_zeros() as u16;
    let range = (1u16 << selector) * 16;
    let mut out = words(&[1, 0, count, range, selector, count * 16 - range]);
    for (tag, data) in tables {
        out.extend(tag);
        out.extend(checksum(data).to_be_bytes());
        out.extend(offset.to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4) as u32;
    }
    out
}

fn sorted(tables: &Tables) -> Tables {
    let mut tables = tables.clone();
    tables.sort_by_key(|(tag, _)| *tag);
    tables
}

fn sfnt(tables: &Tables) -> Vec<u8> {
    let tables = sorted(tables);
    let mut font = directory(&tables, 12 + 16 * tables.len() as u32);
    let mut head = None;
    for (tag, data) in &tables {
        if tag == b"head" {
            head = Some(font.len());
        }
        font.extend(padded(data.clone()));
    }
    if let Some(head) = head {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&font));
        font[head + 8..head + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    font
}

fn collection(faces: &[Tables]) -> Vec<u8> {
    let faces = faces.iter().map(sorted).collect::<Vec<_>>();
    let header = 12 + 4 * faces.len() as u32;
    let directories = faces
        .iter()
        .map(|tables| 12 + 16 * tables.len() as u32)
        .collect::<Vec<_>>();
    let mut font = b"ttcf".to_vec();
    font.extend(words(&[1, 0]));
    font.extend((faces.len() as u32).to_be_bytes());
    let mut directory_offset = header;
    for size in &directories {
        font.extend(directory_offset.to_be_bytes());
        directory_offset += size;
    }
    let mut data_offset = directory_offset;
    for tables in &faces {
        font.extend(directory(tables, data_offset));
        data_offset += tables
            .iter()
            .map(|(_, data)| data.len().next_multiple_of(4) as u32)
            .sum::<u32>();
    }
    for tables in &faces {
        for (_, data) in tables {
            font.extend(padded(data.clone()));
        }
    }
    font
}

fn woff(tables: &Tables) -> Vec<u8> {
    let tables = sorted(tables);
    let data_start = 44 + 20 * tables.len() as u32;
    let data_size = tables
        .iter()
        .map(|(_, data)| data.len().next_multiple_of(4) as u32)
        .sum::<u32>();
    let sfnt_size = 12 + 16 * tables.len() as u32 + data_size;
    let mut font = b"wOFF".to_vec();
    font.extend(0x0001_0000u32.to_be_bytes());
    font.extend((data_start + data_size).to_be_bytes());
    font.extend(words(&[tables.len() as u16, 0]));
    font.extend(sfnt_size.to_be_bytes());
    font.extend(words(&[1, 0]));
    font.extend([0; 20]);
    let mut offset = data_start;
    for (tag, data) in &tables {
        font.extend(tag);
        font.extend(offset.to_be_bytes());
        font.extend((data.len() as u32).to_be_bytes());
        font.extend((data.len() as u32).to_be_bytes());
        font.extend(checksum(data).to_be_bytes());
        offset += data.len().next_multiple_of(4) as u32;
    }
    for (_, data) in &tables {
        font.extend(padded(data.clone()));
    }
    font
}

fn name_only(records: &[(u16, &str)]) -> Tables {
    vec![(*b"name", name_table(records))]
}

fn glyph_font(family: &str) -> Vec<u8> {
    sfnt(&glyph_tables(family, false))
}

fn color_font(family: &str) -> Vec<u8> {
    sfnt(&glyph_tables(family, true))
}

fn two_face_collection() -> Vec<u8> {
    collection(&[
        name_only(&[(1, "First Face"), (2, "Regular")]),
        name_only(&[(1, "Second Face"), (2, "Regular")]),
    ])
}

fn write(directory: &Path, filename: &str, bytes: &[u8]) -> PathBuf {
    let path = directory.join(filename);
    fs::write(&path, bytes).unwrap();
    path
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn install_catalog(state: &Path, fonts: &[(&str, &[u8])]) {
    let license = b"Copyright Fixture Press. MIT permission notice.";
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in fonts.iter().copied().chain([("LICENSE.txt", &license[..])]) {
        zip.start_file(path, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let input_file = |path: &str| InputFile {
        archive: "example".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: "1".into(),
        archives: BTreeMap::from([(
            "example".into(),
            InputArchive {
                source: "Fixture Press".into(),
                release: "v1".into(),
                url: "https://example.invalid/source.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: fonts
            .iter()
            .map(|&(path, _)| InputFont {
                file: input_file(path),
                license_kind: LicenseKind::Mit,
                documents: vec![InputDocument {
                    file: input_file("LICENSE.txt"),
                    role: DocumentRole::License,
                }],
            })
            .collect(),
    };
    let snapshot_path = state.join("snapshot.zip");
    let snapshot = build_with(&inputs, &snapshot_path, |_| Ok(archive.clone())).unwrap();
    install(state, "1", &snapshot.path, &snapshot.sha256).unwrap();
    fs::remove_file(snapshot_path).unwrap();
}

fn library_font(state: &Path, family: &str, origin: Origin) -> ktav_fonts::FontInfo {
    Library::open(state)
        .unwrap()
        .search(Some(family), Some(origin))
        .unwrap()
        .remove(0)
}

fn ktav(state: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ktav"))
        .arg("--state-dir")
        .arg(state)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn json(state: &Path, arguments: &[&str]) -> Value {
    let output = ktav(state, &[&["--json"], arguments].concat());
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Runs with `--json`, expects exit code 1 and returns the error code.
fn failure(state: &Path, arguments: &[&str]) -> String {
    let output = ktav(state, &[&["--json"], arguments].concat());
    assert_eq!(
        output.status.code(),
        Some(1),
        "{arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty(), "{arguments:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stderr.trim_end().lines().count(), 1, "{stderr}");
    let error: Value = serde_json::from_str(&stderr).unwrap();
    assert!(error["message"].is_string());
    error["code"].as_str().unwrap().to_owned()
}

fn api_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

fn shape_request(text: &str) -> ShapeRequest {
    ShapeRequest {
        text: text.into(),
        ..ShapeRequest::default()
    }
}

fn render_request(ppem: u16, subject: Subject, color: Option<u16>) -> RenderRequest {
    RenderRequest {
        ppem: NonZeroU16::new(ppem).unwrap(),
        subject,
        color,
    }
}

fn file_target(bytes: &[u8], face: Option<u32>) -> Target {
    Target {
        source: "fixture.ttf".into(),
        bytes: bytes.to_vec(),
        face,
    }
}

fn tags(values: &Value) -> Vec<&str> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect()
}

fn assert_listed_tables(face: &Value) {
    let tables = face["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|table| table["tag"].as_str().unwrap())
        .collect::<Vec<_>>();
    for tag in tags(&face["outlines"])
        .into_iter()
        .chain(tags(&face["color"]))
    {
        assert!(tables.contains(&tag), "{tag} is not in {tables:?}");
    }
}

#[test]
fn adr0033_i1_probe_target_matches_the_library_record_for_local_and_catalog_fonts() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    install_catalog(&state, &[("Catalog.ttf", &glyph_font("Probe Catalog"))]);
    let path = write(temp.path(), "local.ttf", &glyph_font("Probe Local"));
    let library = Library::open(&state).unwrap();
    library.local().register(&path).unwrap();

    for (family, origin) in [
        ("Probe Local", Origin::Local),
        ("Probe Catalog", Origin::Catalog),
    ] {
        let font = library_font(&state, family, origin);
        let target = library.probe_target(&font.id).unwrap();
        assert_eq!(target.face, Some(font.face));
        assert_eq!(sha256(&target.bytes), font.sha256);
        assert_eq!(target.source, font.id);
    }
}

#[test]
fn adr0033_i2_i3_inspect_reports_one_entry_per_face_and_only_listed_tables() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let single = write(temp.path(), "single.ttf", &glyph_font("Probe Sans"));
    let color = write(temp.path(), "color.ttf", &color_font("Probe Color"));
    let pair = write(temp.path(), "pair.ttc", &two_face_collection());

    let result = json(&state, &["font", "inspect", "--file", text(&single)]);
    assert_eq!(result["source"], text(&single));
    let faces = result["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 1);
    let face = &faces[0];
    assert_eq!(face["face"], 0);
    assert_eq!(face["family"], "Probe Sans");
    assert_eq!(face["style"], "Regular");
    assert_eq!(face["version"], "Version 1.000");
    assert_eq!(face["postscript_name"], "ProbeSans-Regular");
    assert_eq!(face["units_per_em"], 1000);
    assert_eq!(face["glyph_count"], 5);
    assert_eq!(face["ascender"], 800);
    assert_eq!(face["descender"], -200);
    assert_eq!(face["line_gap"], 0);
    assert_eq!(face["fs_type"], 0);
    assert_eq!(face["character_count"], 4);
    assert_eq!(tags(&face["outlines"]), ["glyf"]);
    assert!(tags(&face["color"]).is_empty());
    assert_eq!(face["axes"], Value::Array(Vec::new()));
    assert_eq!(face["tables"].as_array().unwrap().len(), 10);
    assert_eq!(face["tables"][0]["tag"], "OS/2");
    assert_eq!(face["tables"][0]["length"], 96);
    assert_eq!(face["gsub"]["status"], "missing");
    assert_eq!(face["gpos"]["status"], "missing");
    assert_listed_tables(face);

    let result = json(&state, &["font", "inspect", "--file", text(&color)]);
    assert_eq!(tags(&result["faces"][0]["color"]), ["COLR"]);
    assert_listed_tables(&result["faces"][0]);

    let result = json(&state, &["font", "inspect", "--file", text(&pair)]);
    let faces = result["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 2);
    assert_eq!(faces[0]["family"], "First Face");
    assert_eq!(faces[1]["face"], 1);
    assert_eq!(faces[1]["family"], "Second Face");
    faces.iter().for_each(assert_listed_tables);

    let result = json(
        &state,
        &["font", "inspect", "--file", text(&pair), "--face", "1"],
    );
    let faces = result["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0]["face"], 1);
    assert_eq!(faces[0]["family"], "Second Face");
}

#[test]
fn adr0033_i2_i14_inspect_keeps_going_without_the_source_tables() {
    let only_name = probe::inspect(&file_target(
        &sfnt(&name_only(&[(1, "Name Only"), (2, "Regular")])),
        None,
    ))
    .unwrap();
    let face = api_json(&only_name.faces[0]);
    assert_eq!(only_name.faces.len(), 1);
    assert_eq!(face["family"], "Name Only");
    assert_eq!(face["units_per_em"], Value::Null);
    assert_eq!(face["glyph_count"], Value::Null);
    assert_eq!(face["ascender"], Value::Null);
    assert_eq!(face["fs_type"], Value::Null);
    assert_eq!(face["character_count"], Value::Null);
    assert_eq!(face["postscript_name"], Value::Null);
    assert_eq!(face["axes"], Value::Array(Vec::new()));
    assert_eq!(face["outlines"], Value::Array(Vec::new()));
    assert_eq!(face["color"], Value::Array(Vec::new()));
    assert_eq!(face["tables"][0]["tag"], "name");
    assert_eq!(face["gsub"]["status"], "missing");
    assert_listed_tables(&face);

    let unnamed = probe::inspect(&file_target(&sfnt(&name_only(&[(2, "Regular")])), None)).unwrap();
    assert_eq!(unnamed.faces.len(), 1);
    assert_eq!(unnamed.faces[0].family, None);
    assert_eq!(unnamed.faces[0].style.as_deref(), Some("Regular"));
}

#[test]
fn adr0033_i4_i5_i11_validate_counts_findings_and_exits_three_on_errors() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let broken = write(temp.path(), "broken.ttf", &[0; 10]);
    let clean = write(temp.path(), "clean.ttf", &glyph_font("Probe Sans"));

    let counted = |result: &Value, severity: &str| {
        result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| finding["severity"] == severity)
            .count()
    };

    let output = ktav(
        &state,
        &["--json", "font", "validate", "--file", text(&broken)],
    );
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stderr.is_empty());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["source"], text(&broken));
    assert_eq!(result["valid"], false);
    assert!(result["errors"].as_u64().unwrap() >= 1);
    assert_eq!(result["errors"], counted(&result, "error"));
    assert_eq!(result["warnings"], counted(&result, "warning"));
    let finding = &result["findings"][0];
    assert_eq!(finding["font"], Value::Null);
    assert!(finding["table"].is_string());
    assert!(finding["offset"].is_u64());
    assert!(finding["kind"].is_string());
    assert!(finding["message"].is_string());
    assert!(finding["details"].is_object());

    let output = ktav(&state, &["font", "validate", "--file", text(&broken)]);
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.starts_with(&format!("{}: ", text(&broken))));
    assert!(stdout.contains(": error: "));
    assert_eq!(
        stdout.lines().last().unwrap(),
        format!(
            "{} errors, {} warnings",
            result["errors"], result["warnings"]
        )
    );

    let output = ktav(
        &state,
        &["--json", "font", "validate", "--file", text(&clean)],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(output.stderr.is_empty());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["valid"], true);
    assert_eq!(result["errors"], 0);
    assert_eq!(result["errors"], counted(&result, "error"));
    assert_eq!(result["warnings"], counted(&result, "warning"));

    let output = ktav(&state, &["font", "validate", "--file", text(&clean)]);
    assert_eq!(output.status.code(), Some(0));
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .ends_with(&format!("0 errors, {} warnings\n", result["warnings"]))
    );
}

#[test]
fn adr0033_i6_i7_shape_places_each_glyph_after_the_advances_before_it() {
    let target = file_target(&glyph_font("Probe Sans"), None);
    let shaping = probe::shape(&target, &shape_request("AB")).unwrap();
    assert_eq!(shaping.face, 0);
    assert_eq!(shaping.units_per_em, 1000);
    let ids = shaping
        .glyphs
        .iter()
        .map(|glyph| glyph.glyph_id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [1, 2]);
    assert_eq!(shaping.glyphs[0].x_advance, 600);
    assert_eq!(shaping.glyphs[1].x_advance, 900);
    let (mut x, mut y) = (0i64, 0i64);
    for glyph in &shaping.glyphs {
        assert_eq!(glyph.x, x + i64::from(glyph.x_offset));
        assert_eq!(glyph.y, y + i64::from(glyph.y_offset));
        assert!(glyph.cluster < 2);
        x += i64::from(glyph.x_advance);
        y += i64::from(glyph.y_advance);
    }
    assert_eq!(shaping.glyphs[1].x, 600);
    let extents = shaping.glyphs[0].extents.unwrap();
    assert_eq!(
        (
            extents.x_bearing,
            extents.y_bearing,
            extents.width,
            extents.height
        ),
        (0, 700, 500, -700)
    );

    let empty = probe::shape(&target, &shape_request("")).unwrap();
    assert!(empty.glyphs.is_empty());

    let one = probe::shape(&target, &shape_request("A")).unwrap();
    assert_eq!(one.glyphs.len(), 1);
    assert_eq!(one.glyphs[0].x, i64::from(one.glyphs[0].x_offset));
    assert_eq!(one.glyphs[0].cluster, 0);
}

fn decoded_matches(image: &probe::Image) {
    let png = sofel_png::decode_rgba(&image.png(), 1 << 20).unwrap();
    assert_eq!(png.width, image.width());
    assert_eq!(png.height, image.height());
    let expected = if image.is_color() {
        image.pixels().to_vec()
    } else {
        image
            .pixels()
            .iter()
            .flat_map(|coverage| {
                let value = 255 - coverage;
                [value, value, value, 255]
            })
            .collect()
    };
    assert_eq!(png.rgba, expected);
}

#[test]
fn adr0033_i8_png_reads_back_with_the_same_size_and_pixels() {
    let plain = file_target(&glyph_font("Probe Sans"), None);
    let color = file_target(&color_font("Probe Color"), None);

    let pixel = probe::render(&plain, &render_request(1, Subject::Char('C'), None)).unwrap();
    assert_eq!((pixel.width(), pixel.height()), (1, 1));
    assert!(!pixel.is_color());
    decoded_matches(&pixel);

    let wide = probe::render(&plain, &render_request(10, Subject::Glyph(2), None)).unwrap();
    assert_ne!(wide.width(), wide.height());
    assert!(!wide.is_color());
    decoded_matches(&wide);

    let color_pixel = probe::render(
        &plain,
        &render_request(1, Subject::Text(shape_request("C")), Some(0)),
    )
    .unwrap();
    assert_eq!((color_pixel.width(), color_pixel.height()), (1, 1));
    assert!(color_pixel.is_color());
    decoded_matches(&color_pixel);

    let layered = probe::render(
        &color,
        &render_request(10, Subject::Text(shape_request("AB")), Some(0)),
    )
    .unwrap();
    assert!(layered.is_color());
    assert_ne!(layered.width(), layered.height());
    decoded_matches(&layered);
}

#[test]
fn adr0033_i9_failed_render_leaves_the_output_alone() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write(temp.path(), "font.ttf", &glyph_font("Probe Sans"));
    let existing = write(temp.path(), "existing.png", b"previous");
    let missing = temp.path().join("missing.png");
    let render = |subject: &[&str], output: &Path| {
        failure(
            &state,
            &[
                &[
                    "font",
                    "render",
                    "--file",
                    text(&font),
                    "--ppem",
                    "12",
                    "--output",
                    text(output),
                ],
                subject,
            ]
            .concat(),
        )
    };

    for output in [&existing, &missing] {
        assert_eq!(render(&["--char", "U+0044"], output), "render_failed");
        assert_eq!(render(&["--glyph", "4"], output), "render_failed");
        assert_eq!(render(&["--glyph", "5"], output), "render_failed");
        assert_eq!(render(&["--text", " "], output), "render_failed");
        assert_eq!(render(&["--text", ""], output), "invalid_text");
    }
    assert_eq!(fs::read(&existing).unwrap(), b"previous");
    assert!(!missing.exists());
    let mut names = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        ["existing.png", "font.ttf"],
        "temporary files were left behind"
    );
}

fn snapshot(paths: &[&Path]) -> BTreeMap<PathBuf, String> {
    fn walk(path: &Path, files: &mut BTreeMap<PathBuf, String>) {
        if path.is_dir() {
            files.insert(path.to_path_buf(), "directory".into());
            for entry in fs::read_dir(path).unwrap() {
                walk(&entry.unwrap().path(), files);
            }
        } else {
            files.insert(path.to_path_buf(), sha256(&fs::read(path).unwrap()));
        }
    }
    let mut files = BTreeMap::new();
    for path in paths {
        walk(path, &mut files);
    }
    files
}

#[test]
fn adr0033_i1_i10_commands_leave_fonts_and_state_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    install_catalog(&state, &[("Catalog.ttf", &glyph_font("Probe Catalog"))]);
    let fonts = temp.path().join("fonts");
    fs::create_dir(&fonts).unwrap();
    let path = write(&fonts, "local.ttf", &glyph_font("Probe Local"));
    Library::open(&state)
        .unwrap()
        .local()
        .register(&path)
        .unwrap();
    let output = temp.path().join("out.png");
    // Library lookups create empty lock files; take the snapshot after one.
    let library = Library::open(&state).unwrap();
    for (family, origin) in [
        ("Probe Local", Origin::Local),
        ("Probe Catalog", Origin::Catalog),
    ] {
        library
            .font(&library_font(&state, family, origin).id)
            .unwrap();
    }
    let before = snapshot(&[&state, &fonts]);

    for (family, origin) in [
        ("Probe Local", Origin::Local),
        ("Probe Catalog", Origin::Catalog),
    ] {
        let id = library_font(&state, family, origin).id;
        let inspection = json(&state, &["font", "inspect", &id]);
        assert_eq!(inspection["source"], id);
        assert_eq!(inspection["faces"].as_array().unwrap().len(), 1);
        assert_eq!(inspection["faces"][0]["family"], family);
        assert_eq!(json(&state, &["font", "validate", &id])["valid"], true);
        assert_eq!(
            json(&state, &["font", "shape", &id, "--text", "AB"])["glyphs"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        json(
            &state,
            &[
                "font",
                "render",
                &id,
                "--text",
                "AB",
                "--ppem",
                "12",
                "--output",
                text(&output),
            ],
        );
        assert_eq!(snapshot(&[&state, &fonts]), before);
    }
}

#[test]
fn adr0033_i11_i13_errors_stop_at_the_first_failed_check() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write(temp.path(), "font.ttf", &glyph_font("Probe Sans"));
    let pair = write(temp.path(), "pair.ttc", &two_face_collection());
    let short = write(temp.path(), "short.ttf", &[0; 10]);
    let wrapped = write(
        temp.path(),
        "wrapped.woff",
        &woff(&glyph_tables("Probe Sans", false)),
    );
    let only_name = write(
        temp.path(),
        "name.ttf",
        &sfnt(&name_only(&[(1, "Name Only"), (2, "Regular")])),
    );
    let absent = temp.path().join("absent.ttf");
    let output = temp.path().join("out.png");
    let operations = |path: &Path, face: Option<&str>| {
        let mut target = vec!["--file".to_owned(), text(path).to_owned()];
        if let Some(face) = face {
            target.extend(["--face".to_owned(), face.to_owned()]);
        }
        let with = |command: &[&str], extra: &[&str]| {
            [
                vec!["font".to_owned()],
                command.iter().map(|value| value.to_string()).collect(),
                target.clone(),
                extra.iter().map(|value| value.to_string()).collect(),
            ]
            .concat()
        };
        [
            ("inspect", with(&["inspect"], &[])),
            ("shape", with(&["shape"], &["--text", "AB"])),
            (
                "render",
                with(
                    &["render"],
                    &["--text", "AB", "--ppem", "12", "--output", text(&output)],
                ),
            ),
        ]
    };
    let check = |arguments: &[String], expected: &str| {
        let arguments = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(failure(&state, &arguments), expected, "{arguments:?}");
    };

    for path in [&absent, &temp.path().to_path_buf()] {
        for (_, arguments) in operations(path, None) {
            check(&arguments, "font_file_unreadable");
        }
        check(
            &["font", "validate", "--file", text(path)].map(String::from),
            "font_file_unreadable",
        );
    }
    for (_, arguments) in operations(&pair, Some("2")) {
        check(&arguments, "invalid_font");
    }
    for path in [&short, &wrapped] {
        for (_, arguments) in operations(path, None) {
            check(&arguments, "invalid_font");
        }
    }
    for (operation, arguments) in operations(&only_name, None) {
        if operation != "inspect" {
            check(&arguments, "invalid_font");
        }
    }
    for (_, arguments) in operations(&font, None) {
        if arguments[1] == "inspect" {
            continue;
        }
        for option in [
            ["--script", "toolongscript"],
            ["--script", "La1n"],
            ["--direction", "rabbit"],
            ["--features", "kern,toolong"],
            ["--features", "liga=x"],
            ["--language", ""],
        ] {
            check(
                &[arguments.clone(), option.map(String::from).to_vec()].concat(),
                "invalid_shape_option",
            );
        }
        for value in ["A\nB", "A\rB"] {
            let replaced = arguments
                .iter()
                .map(|argument| {
                    if argument == "AB" {
                        value.to_owned()
                    } else {
                        argument.clone()
                    }
                })
                .collect::<Vec<_>>();
            check(&replaced, "invalid_text");
        }
    }
    for (operation, arguments) in operations(&absent, None) {
        if operation != "inspect" {
            check(
                &[arguments, vec!["--direction".into(), "rabbit".into()]].concat(),
                "invalid_shape_option",
            );
        }
    }
    assert!(!output.exists());

    let target = file_target(&glyph_font("Probe Sans"), None);
    for value in ["A\0B", "A\nB", "A\rB"] {
        assert_eq!(
            probe::shape(&target, &shape_request(value))
                .unwrap_err()
                .code,
            "invalid_text"
        );
        assert_eq!(
            probe::render(
                &target,
                &render_request(12, Subject::Text(shape_request(value)), None)
            )
            .unwrap_err()
            .code,
            "invalid_text"
        );
    }
    assert_eq!(
        probe::render(
            &target,
            &render_request(12, Subject::Text(shape_request("")), None)
        )
        .unwrap_err()
        .code,
        "invalid_text"
    );
    let unreadable = file_target(&[0; 10], None);
    let request = ShapeRequest {
        direction: Some("rabbit".into()),
        ..shape_request("AB")
    };
    assert_eq!(
        probe::shape(&unreadable, &request).unwrap_err().code,
        "invalid_shape_option"
    );
}

#[test]
fn adr0033_i12_the_color_flag_decides_the_image_type() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write(temp.path(), "color.ttf", &color_font("Probe Color"));
    let output = temp.path().join("out.png");
    let render = |subject: &[&str]| {
        json(
            &state,
            &[
                &[
                    "font",
                    "render",
                    "--file",
                    text(&font),
                    "--ppem",
                    "12",
                    "--output",
                    text(&output),
                ],
                subject,
            ]
            .concat(),
        )
    };
    assert_eq!(render(&["--char", "U+0041"])["color"], false);
    assert_eq!(render(&["--text", "A"])["color"], false);
    assert_eq!(render(&["--glyph", "1"])["color"], false);
    assert_eq!(render(&["--text", "A", "--color"])["color"], true);
    assert_eq!(render(&["--text", "B", "--color"])["color"], true);
    assert_eq!(
        render(&["--char", "U+0041", "--color", "--palette", "3"])["color"],
        true
    );
}

#[test]
fn adr0033_i15_usage_errors_exit_two_before_reading_the_target() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let absent = temp.path().join("absent.ttf");
    let absent = text(&absent);
    let output = temp.path().join("out.png");
    let output = text(&output);
    let render = |extra: &[&str]| -> Vec<String> {
        [
            &["font", "render", "--file", absent, "--output", output][..],
            extra,
        ]
        .concat()
        .into_iter()
        .map(String::from)
        .collect()
    };
    let owned = |values: &[&str]| values.iter().map(|value| value.to_string()).collect();
    let cases: Vec<Vec<String>> = vec![
        owned(&["font", "inspect"]),
        owned(&["font", "inspect", "font-id", "--file", absent]),
        owned(&["font", "inspect", "font-id", "--face", "0"]),
        owned(&["font", "inspect", "--file", absent, "--face", "-1"]),
        owned(&["font", "inspect", "--file", absent, "--face", "4294967296"]),
        owned(&["font", "validate"]),
        owned(&["font", "validate", "--file", absent, "--face", "0"]),
        owned(&["font", "shape", "--file", absent]),
        owned(&["font", "shape", "--text", "A"]),
        render(&["--ppem", "0", "--text", "A"]),
        render(&["--ppem", "65536", "--text", "A"]),
        render(&["--ppem", "12", "--char", "41"]),
        render(&["--ppem", "12", "--char", "U+110000"]),
        render(&["--ppem", "12", "--char", "U+D800"]),
        render(&["--ppem", "12", "--char", "U+1234567"]),
        render(&["--ppem", "12", "--glyph", "-1"]),
        render(&["--ppem", "12", "--glyph", "4294967296"]),
        render(&[
            "--ppem",
            "12",
            "--text",
            "A",
            "--color",
            "--palette",
            "65536",
        ]),
        render(&["--ppem", "12", "--text", "A", "--glyph", "1"]),
        render(&["--ppem", "12", "--glyph", "1", "--char", "U+0041"]),
        render(&["--ppem", "12"]),
        render(&["--ppem", "12", "--text", "A", "--palette", "1"]),
        render(&["--ppem", "12", "--glyph", "1", "--direction", "ltr"]),
        render(&["--ppem", "12", "--char", "U+0041", "--features", "kern"]),
        render(&["--text", "A"]),
        owned(&[
            "font", "render", "--file", absent, "--ppem", "12", "--text", "A",
        ]),
    ];
    for arguments in cases {
        let arguments = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        for json in [false, true] {
            let full = if json {
                [&["--json"][..], &arguments].concat()
            } else {
                arguments.clone()
            };
            let result = ktav(&state, &full);
            assert_eq!(result.status.code(), Some(2), "{full:?}");
            assert!(result.stdout.is_empty(), "{full:?}");
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(!stderr.contains("font_file_unreadable"), "{full:?}");
        }
    }
    assert!(!Path::new(output).exists());
}

#[test]
fn adr0033_a1_a2_a3_a5_api_results_match_the_cli_json() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let path = write(temp.path(), "local.ttf", &glyph_font("Probe Local"));
    let library = Library::open(&state).unwrap();
    library.local().register(&path).unwrap();
    let id = library_font(&state, "Probe Local", Origin::Local).id;
    let target = library.probe_target(&id).unwrap();

    assert_eq!(
        json(&state, &["font", "inspect", &id]),
        api_json(&probe::inspect(&target).unwrap())
    );
    let human = String::from_utf8(ktav(&state, &["font", "inspect", &id]).stdout).unwrap();
    let lines = human.lines().collect::<Vec<_>>();
    assert_eq!(lines[0], "Face 0");
    for line in [
        "  family: Probe Local",
        "  postscript_name: ProbeLocal-Regular",
        "  units_per_em: 1000",
        "  glyph_count: 5",
        "  character_count: 4",
        "  outlines: glyf",
        "  gsub: missing",
        "  gpos: missing",
    ] {
        assert!(lines.contains(&line), "{line:?} not in {human}");
    }
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("  tables: OS/2 (96), cmap ("))
    );

    assert_eq!(
        json(&state, &["font", "validate", &id]),
        api_json(&probe::validate(&target))
    );

    let request = ShapeRequest {
        text: "BA C".into(),
        features: Some("kern,-liga".into()),
        direction: Some("rtl".into()),
        script: Some("Latn".into()),
        language: Some("en".into()),
    };
    let cli = json(
        &state,
        &[
            "font",
            "shape",
            &id,
            "--text",
            "BA C",
            "--features",
            "kern,-liga",
            "--direction",
            "rtl",
            "--script",
            "Latn",
            "--language",
            "en",
        ],
    );
    assert_eq!(cli, api_json(&probe::shape(&target, &request).unwrap()));
    assert_eq!(cli["glyphs"].as_array().unwrap().len(), 4);
    assert_eq!(cli["glyphs"][0]["glyph_id"], 3);
    assert_eq!(cli["glyphs"][0]["cluster"], 3);
    assert_eq!(cli["glyphs"][1]["glyph_id"], 4);
    assert_eq!(
        cli["glyphs"][1]["extents"],
        serde_json::json!({"x_bearing": 0, "y_bearing": 0, "width": 0, "height": 0})
    );

    let human =
        String::from_utf8(ktav(&state, &["font", "shape", &id, "--text", "AB"]).stdout).unwrap();
    assert_eq!(
        human,
        "glyph_id\tcluster\tx\ty\tx_advance\ty_advance\tx_offset\ty_offset\n\
         1\t0\t0\t0\t600\t0\t0\t0\n\
         2\t1\t600\t0\t900\t0\t0\t0\n"
    );

    let wrapped = write(
        temp.path(),
        "wrapped.woff",
        &woff(&glyph_tables("Probe Sans", false)),
    );
    let output = ktav(
        &state,
        &["--json", "font", "validate", "--file", text(&wrapped)],
    );
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        result,
        api_json(&probe::validate(
            &Target::from_file(&wrapped, None).unwrap()
        ))
    );
    assert_eq!(output.status.code(), Some(0), "{result}");
}

#[test]
fn adr0033_a4_a5_render_writes_the_png_that_the_api_returns() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let plain = write(temp.path(), "plain.ttf", &glyph_font("Probe Sans"));
    let color = write(temp.path(), "color.ttf", &color_font("Probe Color"));
    let output = temp.path().join("out.png");
    fs::write(&output, b"previous").unwrap();

    let result = json(
        &state,
        &[
            "font",
            "render",
            "--file",
            text(&plain),
            "--glyph",
            "2",
            "--ppem",
            "20",
            "--output",
            text(&output),
        ],
    );
    let image = probe::render(
        &Target::from_file(&plain, None).unwrap(),
        &render_request(20, Subject::Glyph(2), None),
    )
    .unwrap();
    assert_eq!(fs::read(&output).unwrap(), image.png());
    assert_eq!(result["source"], text(&plain));
    assert_eq!(result["output"], text(&output));
    assert_eq!(result["width"], image.width());
    assert_eq!(result["height"], image.height());
    assert_eq!(result["left"], image.left());
    assert_eq!(result["top"], image.top());
    assert_eq!(result["color"], false);

    let human = ktav(
        &state,
        &[
            "font",
            "render",
            "--file",
            text(&plain),
            "--text",
            "AB",
            "--ppem",
            "20",
            "--output",
            text(&output),
        ],
    );
    assert_eq!(human.status.code(), Some(0));
    let image = probe::render(
        &Target::from_file(&plain, None).unwrap(),
        &render_request(20, Subject::Text(shape_request("AB")), None),
    )
    .unwrap();
    assert_eq!(fs::read(&output).unwrap(), image.png());
    assert_eq!(
        String::from_utf8(human.stdout).unwrap(),
        format!(
            "Wrote {} ({}x{})\n",
            text(&output),
            image.width(),
            image.height()
        )
    );

    let result = json(
        &state,
        &[
            "font",
            "render",
            "--file",
            text(&color),
            "--text",
            "A",
            "--color",
            "--palette",
            "0",
            "--ppem",
            "20",
            "--output",
            text(&output),
        ],
    );
    assert_eq!(result["color"], true);
    let png = sofel_png::decode_rgba(&fs::read(&output).unwrap(), 1 << 20).unwrap();
    assert_eq!(result["width"], png.width);
    assert!(
        png.rgba
            .chunks(4)
            .any(|pixel| pixel[0] == 255 && pixel[1] == 0 && pixel[2] == 0 && pixel[3] == 255),
        "no red layer pixel"
    );
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0033_a6_commands_accept_a_composed_font() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    install_catalog(&state, &[("Catalog.ttf", &glyph_font("Probe Catalog"))]);
    let id = library_font(&state, "Probe Catalog", Origin::Catalog).id;
    let recipe = temp.path().join("recipe.toml");
    fs::write(
        &recipe,
        format!(
            "family = \"Probe Composite\"\n\
             kanji = {{ font = \"{id}\" }}\n\
             kana = {{ font = \"{id}\" }}\n\
             fullwidth-punctuation = {{ font = \"{id}\" }}\n\
             fullwidth-symbols = {{ font = \"{id}\" }}\n\
             halfwidth-latin = {{ font = \"{id}\" }}\n\
             halfwidth-digits = {{ font = \"{id}\" }}\n"
        ),
    )
    .unwrap();
    let to = temp.path().join("composite");
    json(&state, &["compose", text(&recipe), "--to", text(&to)]);
    let composed = to.join("font.ttf");
    let file = text(&composed);
    let output = temp.path().join("composed.png");

    let inspection = json(&state, &["font", "inspect", "--file", file]);
    assert_eq!(inspection["faces"][0]["family"], "Probe Composite");
    let validation = ktav(&state, &["--json", "font", "validate", "--file", file]);
    assert!(matches!(validation.status.code(), Some(0 | 3)));
    assert!(serde_json::from_slice::<Value>(&validation.stdout).unwrap()["valid"].is_boolean());
    let shaping = json(&state, &["font", "shape", "--file", file, "--text", "AB"]);
    assert_eq!(shaping["glyphs"].as_array().unwrap().len(), 2);
    let rendered = json(
        &state,
        &[
            "font",
            "render",
            "--file",
            file,
            "--text",
            "AB",
            "--ppem",
            "16",
            "--output",
            text(&output),
        ],
    );
    assert!(rendered["width"].as_u64().unwrap() > 0);
    assert!(output.is_file());
}

// ADR 0037: font probe details.

/// A GSUB table with script `latn` whose default language system has no
/// features and whose `KOR ` language system has only the required feature
/// `liga`.
fn empty_language_gsub() -> Vec<u8> {
    let mut gsub = words(&[1, 0, 10, 40, 52]);
    gsub.extend(words(&[1]));
    gsub.extend(*b"latn");
    gsub.extend(words(&[8]));
    gsub.extend(words(&[10, 1]));
    gsub.extend(*b"KOR ");
    gsub.extend(words(&[16]));
    gsub.extend(words(&[0, 0xFFFF, 0]));
    gsub.extend(words(&[0, 0, 0]));
    gsub.extend(words(&[1]));
    gsub.extend(*b"liga");
    gsub.extend(words(&[8]));
    gsub.extend(words(&[0, 0]));
    gsub.extend(words(&[0]));
    gsub
}

/// The glyph font with a `CFF ` table and [`empty_language_gsub`].
fn cff_layout_font(family: &str) -> Vec<u8> {
    let mut tables = glyph_tables(family, false);
    tables.push((*b"CFF ", vec![1, 0, 4, 1]));
    tables.push((*b"GSUB", empty_language_gsub()));
    sfnt(&tables)
}

/// Runs the human-readable `inspect` and returns its lines.
fn inspect_lines(state: &Path, font: &Path) -> Vec<String> {
    let output = ktav(state, &["font", "inspect", "--file", text(font)]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    for line in stdout.lines() {
        assert_eq!(line, line.trim_end(), "line ends with a space: {line:?}");
    }
    stdout.lines().map(str::to_owned).collect()
}

#[test]
fn adr0037_i1_feature_lists_split_on_commas_and_spaces() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write(temp.path(), "probe.ttf", &glyph_font("Probe Sans"));
    let shape = |features: &[&'static str]| -> Vec<&str> {
        [
            &["font", "shape", "--file", text(&font), "--text", "AB"][..],
            features,
        ]
        .concat()
    };
    for features in [
        &["--features", "!!!"][..],
        &["--features", "kern"],
        &["--features", "-liga"],
        &["--features", "kern,,liga"],
        &["--features", "kern liga"],
    ] {
        let result = json(&state, &shape(features));
        assert_eq!(
            result["glyphs"].as_array().unwrap().len(),
            2,
            "{features:?}"
        );
    }
    for features in ["kern,toolong", "liga=x"] {
        assert_eq!(
            failure(&state, &shape(&["--features", features])),
            "invalid_shape_option",
            "{features}"
        );
    }
}

#[test]
fn adr0037_i1_the_api_reads_the_same_feature_lists() {
    let target = file_target(&glyph_font("Probe Sans"), None);
    let request = |features: &str| ShapeRequest {
        features: Some(features.into()),
        ..shape_request("AB")
    };
    for features in [
        "!!!",
        "kern",
        "-liga",
        "kern,,liga",
        "kern liga",
        " kern , liga ",
        "'kern liga'",
        "\"kern\"",
    ] {
        assert!(request(features).check().is_ok(), "{features}");
        assert!(
            probe::shape(&target, &request(features)).is_ok(),
            "{features}"
        );
    }
    for features in ["kern,toolong", "liga=x", "kern toolong"] {
        assert_eq!(
            request(features).check().unwrap_err().code,
            "invalid_shape_option",
            "{features}"
        );
        assert_eq!(
            probe::shape(&target, &request(features)).unwrap_err().code,
            "invalid_shape_option",
            "{features}"
        );
    }
}

#[test]
fn adr0037_i2_an_empty_glyf_glyph_has_zero_extents() {
    let target = file_target(&glyph_font("Probe Sans"), None);
    let shaping = probe::shape(&target, &shape_request(" ")).unwrap();
    assert_eq!(shaping.glyphs.len(), 1);
    assert_eq!(shaping.glyphs[0].glyph_id, 4);
    let extents = api_json(&shaping.glyphs[0])["extents"].clone();
    assert_eq!(
        extents,
        serde_json::json!({"x_bearing": 0, "y_bearing": 0, "width": 0, "height": 0})
    );

    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let font = write(temp.path(), "probe.ttf", &glyph_font("Probe Sans"));
    let result = json(
        &state,
        &["font", "shape", "--file", text(&font), "--text", " "],
    );
    assert_eq!(result["glyphs"][0]["extents"], extents);
}

#[test]
fn adr0037_i3_check_returns_what_shape_and_render_return_before_reading_the_font() {
    let target = file_target(&glyph_font("Probe Sans"), None);
    let unreadable = file_target(&[0; 10], None);
    for text in ["AB", "A\nB"] {
        let request = shape_request(text);
        let checked = request.check().map_err(|error| error.code);
        let shaped = probe::shape(&target, &request)
            .map(|_| ())
            .map_err(|error| error.code);
        assert_eq!(checked, shaped, "{text:?}");
        let rendering = render_request(12, Subject::Text(request.clone()), None);
        let rendered = probe::render(&target, &rendering)
            .map(|_| ())
            .map_err(|error| error.code);
        assert_eq!(
            rendering.check().map_err(|error| error.code),
            rendered,
            "{text:?}"
        );
        if checked.is_err() {
            assert_eq!(
                probe::shape(&unreadable, &request).unwrap_err().code,
                checked.clone().unwrap_err()
            );
        }
    }
    assert_eq!(
        shape_request("A\nB").check().unwrap_err().code,
        "invalid_text"
    );

    assert_eq!(shape_request("").check(), Ok(()));
    let empty = render_request(12, Subject::Text(shape_request("")), None);
    assert_eq!(empty.check().unwrap_err().code, "invalid_text");
    assert_eq!(
        probe::render(&unreadable, &empty).unwrap_err().code,
        "invalid_text"
    );
}

#[test]
fn adr0037_i4_pixels_hold_one_or_four_bytes_per_pixel() {
    let plain = file_target(&glyph_font("Probe Sans"), None);
    let gray = probe::render(&plain, &render_request(12, Subject::Glyph(1), None)).unwrap();
    assert!(!gray.is_color());
    assert_eq!(gray.pixels().len(), (gray.width() * gray.height()) as usize);

    let color = file_target(&color_font("Probe Color"), None);
    let rgba = probe::render(&color, &render_request(12, Subject::Glyph(1), Some(0))).unwrap();
    assert!(rgba.is_color());
    assert_eq!(
        rgba.pixels().len(),
        (rgba.width() * rgba.height() * 4) as usize
    );
}

#[test]
fn adr0037_i5_human_inspect_writes_none_and_no_trailing_spaces() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");

    let plain = write(temp.path(), "plain.ttf", &glyph_font("Probe Sans"));
    let lines = inspect_lines(&state, &plain);
    assert!(lines.contains(&"  color: none".to_owned()), "{lines:#?}");
    assert!(lines.contains(&"  axes: none".to_owned()), "{lines:#?}");
    assert!(lines.contains(&"  outlines: glyf".to_owned()), "{lines:#?}");

    let cff = write(temp.path(), "cff.ttf", &cff_layout_font("Probe Layout"));
    let lines = inspect_lines(&state, &cff);
    assert!(
        lines.contains(&"  outlines: glyf, CFF".to_owned()),
        "{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("  tables: ") && line.contains("CFF ("))
    );
    assert!(
        lines.contains(&"  gsub latn/dflt: none".to_owned()),
        "{lines:#?}"
    );
    assert!(
        lines.contains(&"  gsub latn/KOR: required liga".to_owned()),
        "{lines:#?}"
    );

    let result = json(&state, &["font", "inspect", "--file", text(&cff)]);
    assert_eq!(tags(&result["faces"][0]["outlines"]), ["glyf", "CFF "]);
    assert_eq!(result["faces"][0]["color"], Value::Array(Vec::new()));
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0043_i1_i2_i5_i7_i10_inspect_emoji_coverage() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let plain = write(temp.path(), "plain.ttf", &glyph_font("Probe Sans"));
    let result = json(&state, &["font", "inspect", "--file", text(&plain)]);
    let face = &result["faces"][0];
    assert_eq!(face["character_count"], 4);
    assert_eq!(face["emoji"]["class_size"], 1521);
    assert_eq!(face["emoji"]["mapped"], 0);
    assert_eq!(face["emoji"]["outline"], 0);
    assert_eq!(face["emoji"]["color"], 0);
    let lines = inspect_lines(&state, &plain);
    let color = lines
        .iter()
        .position(|line| line == "  color: none")
        .unwrap();
    assert_eq!(
        lines[color + 1],
        "  emoji: 0 of 1521 (Unicode 18.0.0), outline 0, color 0, composable"
    );

    let without_cmap =
        probe::inspect(&file_target(&sfnt(&name_only(&[(1, "Name Only")])), None)).unwrap();
    let face = api_json(&without_cmap.faces[0]);
    assert!(face.get("emoji").unwrap().is_null());
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn emoji_probe(tables: &Tables) -> Value {
    let inspected = probe::inspect(&file_target(&sfnt(tables), None)).unwrap();
    api_json(&inspected.faces[0])["emoji"].clone()
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn emoji_format12(scalar: u32, glyph: u16) -> Vec<u8> {
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0]);
    for word in [28, 0, 1, scalar, scalar, u32::from(glyph)] {
        cmap.extend(word.to_be_bytes());
    }
    cmap
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn test_table<'a>(tables: &'a mut Tables, tag: &[u8; 4]) -> &'a mut Vec<u8> {
    &mut tables.iter_mut().find(|entry| &entry.0 == tag).unwrap().1
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0043_i1_i2_emoji_counts_match_cmap_and_glyph_representations() {
    let mut mono = glyph_tables("Emoji coverage", false);
    for (scalar, glyph, mapped, outline) in [
        (0x1F600, 1, 1, 1),
        (0x1F600, 0, 0, 0),
        (0x1F600, 9, 0, 0),
        (0x1F600, 4, 1, 0),
        (0x00A9, 1, 0, 0),
    ] {
        *test_table(&mut mono, b"cmap") = emoji_format12(scalar, glyph);
        let emoji = emoji_probe(&mono);
        assert_eq!(emoji["mapped"], mapped, "U+{scalar:04X} glyph {glyph}");
        assert_eq!(emoji["outline"], outline);
        assert_eq!(emoji["color"], 0);
    }

    *test_table(&mut mono, b"cmap") = words(&[
        0,
        1,
        3,
        1,
        0,
        12,
        4,
        32,
        0,
        4,
        4,
        1,
        0,
        0x2195,
        0xFFFF,
        0,
        0x2195,
        0xFFFF,
        9u16.wrapping_sub(0x2195),
        1,
        0,
        0,
    ]);
    let emoji = emoji_probe(&mono);
    assert_eq!(emoji["mapped"], 1);
    assert_eq!(emoji["outline"], 0);
    assert_eq!(emoji["color"], 0);

    let mut color = glyph_tables("Emoji color", true);
    *test_table(&mut color, b"cmap") = emoji_format12(0x1F600, 1);
    let emoji = emoji_probe(&color);
    assert_eq!(emoji["mapped"], 1);
    assert_eq!(emoji["outline"], 1);
    assert_eq!(emoji["color"], 1);
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0043_i3_i8_emoji_composability_reports_first_failure() {
    let mut color = glyph_tables("Emoji errors", true);
    *test_table(&mut color, b"cmap") = emoji_format12(0x1F600, 1);
    *test_table(&mut color, b"COLR") = vec![0];
    let emoji = emoji_probe(&color);
    assert_eq!(emoji["composable"]["reason"], "unsupported_color");
    assert!(emoji["color"].is_null());
    assert_eq!(emoji["mapped"], 1);
    assert_eq!(emoji["outline"], 1);

    color.push((*b"EBDT", vec![0]));
    let emoji = emoji_probe(&color);
    assert_eq!(emoji["composable"]["reason"], "monochrome_bitmap");
    assert_eq!(
        emoji["composable"]["message"],
        "The face has the monochrome bitmap table EBDT, which composite fonts do not carry."
    );
    assert!(emoji["color"].is_null());

    color.retain(|(tag, _)| !matches!(tag, b"EBDT" | b"CPAL"));
    assert_eq!(
        emoji_probe(&color)["composable"]["reason"],
        "missing_companion_table"
    );

    let mut unreadable = glyph_tables("Emoji unreadable", false);
    *test_table(&mut unreadable, b"cmap") = emoji_format12(0x1F600, 1);
    *test_table(&mut unreadable, b"head") = vec![0];
    let emoji = emoji_probe(&unreadable);
    assert_eq!(emoji["composable"]["reason"], "unreadable");
    assert!(emoji["outline"].is_null());

    unreadable = glyph_tables("Emoji bad CFF", false);
    *test_table(&mut unreadable, b"cmap") = emoji_format12(0x1F600, 1);
    unreadable.push((*b"CFF ", vec![0]));
    assert!(emoji_probe(&unreadable)["outline"].is_null());

    color.retain(|(tag, _)| !matches!(tag, b"COLR" | b"loca"));
    let emoji = emoji_probe(&color);
    assert_eq!(emoji["composable"]["reason"], "incomplete_tables");
    assert!(emoji["outline"].is_null());
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0043_i5_i7_non_composition_cmaps_leave_emoji_absent() {
    let mut tables = glyph_tables("Emoji cmap", false);
    let mut cmap = emoji_format12(0x1F600, 1);
    cmap[4..8].copy_from_slice(&words(&[3, 0]));
    *test_table(&mut tables, b"cmap") = cmap.clone();
    assert!(emoji_probe(&tables).is_null());

    cmap[4..8].copy_from_slice(&words(&[0, 1]));
    *test_table(&mut tables, b"cmap") = cmap;
    let inspected = probe::inspect(&file_target(&sfnt(&tables), None)).unwrap();
    let face = api_json(&inspected.faces[0]);
    assert!(face["emoji"].is_null());
    assert_eq!(face["character_count"], 1);
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0043_i7_a_face_whose_table_directory_cannot_be_opened_has_no_emoji() {
    let mut bytes = collection(&[
        glyph_tables("Readable Face", false),
        glyph_tables("Broken Face", false),
    ]);
    // The second offset of the collection header points past the file.
    bytes[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    let inspected = probe::inspect(&file_target(&bytes, None)).unwrap();
    let faces = api_json(&inspected.faces);
    assert!(faces[0]["emoji"].is_object(), "{faces:#}");
    assert!(faces[1]["emoji"].is_null(), "{faces:#}");
}

/// The line after `  color:` of each face in the human `font inspect` output.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn emoji_lines(state: &Path, font: &Path) -> Vec<String> {
    let lines = inspect_lines(state, font);
    lines
        .iter()
        .zip(lines.iter().skip(1))
        .filter(|(line, _)| line.starts_with("  color:"))
        .map(|(_, next)| next.clone())
        .collect()
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0043_i10_human_emoji_lines_for_a_missing_outline_and_a_missing_emoji() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");

    let mut unreadable = glyph_tables("Emoji no outline", false);
    *test_table(&mut unreadable, b"cmap") = emoji_format12(0x1F600, 1);
    *test_table(&mut unreadable, b"head") = vec![0];
    let font = write(temp.path(), "no-outline.ttf", &sfnt(&unreadable));
    let lines = emoji_lines(&state, &font);
    assert_eq!(lines.len(), 1, "{lines:#?}");
    assert!(lines[0].starts_with("  emoji: "), "{lines:#?}");
    assert!(lines[0].contains("outline none"), "{lines:#?}");

    let font = write(
        temp.path(),
        "no-cmap.ttf",
        &sfnt(&name_only(&[(1, "Name Only")])),
    );
    assert_eq!(emoji_lines(&state, &font), ["  emoji: none"]);
}

const APPLE_COLOR_EMOJI: &str = "/System/Library/Fonts/Apple Color Emoji.ttc";

#[test]
fn adr0057_i1_local_preview_requires_the_system_face() {
    let state = tempfile::tempdir().unwrap();
    let other = state.path().join("Apple Color Emoji.ttf");
    fs::write(&other, glyph_font("Apple Color Emoji")).unwrap();
    let inspect = |path| {
        json(
            state.path(),
            &["font", "inspect", "--file", path, "--face", "0"],
        )
    };
    let result = inspect(other.to_str().unwrap());
    assert_eq!(
        result["faces"][0]["emoji"].get("local_preview_backend"),
        Some(&Value::Null)
    );

    if cfg!(target_os = "macos") {
        let result = inspect(APPLE_COLOR_EMOJI);
        let emoji = &result["faces"][0]["emoji"];
        assert_eq!(emoji["local_preview_backend"], "core-text");
        assert_eq!(emoji["composable"]["accepted"], false);
        let copy = state.path().join("Apple Color Emoji.ttc");
        fs::copy(APPLE_COLOR_EMOJI, &copy).unwrap();
        assert_eq!(
            inspect(copy.to_str().unwrap())["faces"][0]["emoji"]["local_preview_backend"],
            Value::Null
        );
    }
}

#[test]
fn adr0057_i2_core_text_requires_every_run_to_use_the_system_face() {
    let state = tempfile::tempdir().unwrap();
    let output = state.path().join("emoji.png");
    let other = state.path().join("Apple Color Emoji.ttf");
    fs::write(&other, glyph_font("Apple Color Emoji")).unwrap();
    let path = if cfg!(target_os = "macos") {
        APPLE_COLOR_EMOJI
    } else {
        other.to_str().unwrap()
    };
    let render = |text| {
        [
            "font",
            "render",
            "--file",
            path,
            "--face",
            "0",
            "--backend",
            "core-text",
            "--ppem",
            "64",
            "--text",
            text,
            "--output",
            output.to_str().unwrap(),
        ]
    };
    if cfg!(target_os = "macos") {
        for text in ["😀", "👩🏽‍💻", "🇯🇵", "1️⃣"] {
            let result = json(state.path(), &render(text));
            assert_eq!(result["color"], true, "{text}");
            let png = sofel_png::decode_rgba(&fs::read(&output).unwrap(), 1 << 20).unwrap();
            assert!(
                png.rgba.as_chunks::<4>().0.iter().any(|pixel| {
                    pixel[3] != 0 && (pixel[0] != pixel[1] || pixel[1] != pixel[2])
                }),
                "{text}"
            );
        }
        fs::remove_file(&output).unwrap();
    }
    assert_eq!(failure(state.path(), &render("😀A")), "render_failed");
    assert!(!output.exists());
    fs::write(&output, b"existing").unwrap();
    assert_eq!(failure(state.path(), &render("😀A")), "render_failed");
    assert_eq!(fs::read(output).unwrap(), b"existing");
}

#[test]
fn adr0071_i1_non_catalog_probe_skips_catalog_open() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let local_path = write(temp.path(), "LocalProbe.ttf", &glyph_font("Local Probe"));
    let import_path = write(temp.path(), "ImportProbe.ttf", &glyph_font("Import Probe"));
    let license_path = write(temp.path(), "LICENSE.txt", b"MIT fixture license");

    let _ = json(&state, &["local", "register", text(&local_path)]);
    let local_id = library_font(&state, "Local Probe", Origin::Local).id;
    assert!(local_id.starts_with("local-"), "{local_id}");

    let _ = json(
        &state,
        &[
            "import",
            text(&import_path),
            "--license",
            text(&license_path),
        ],
    );
    let import_id = library_font(&state, "Import Probe", Origin::Import).id;
    assert!(import_id.starts_with("import-"), "{import_id}");

    fs::create_dir_all(state.join("catalog")).unwrap();
    fs::write(state.join("catalog/current.zip"), b"corrupt catalog zip").unwrap();

    let library = Library::open(&state).unwrap();
    let mut ids = vec![local_id, import_id];
    if let Ok(system_fonts) = library.search(None, Some(Origin::System))
        && let Some(system_font) = system_fonts.into_iter().next()
    {
        assert!(system_font.id.starts_with("system-"));
        ids.push(system_font.id);
    }

    for id in &ids {
        let (target, path) = library.probe_target_with_path(id).unwrap();
        assert_eq!(target.source, *id);
        assert!(path.is_some(), "{id}");
        let inspected = json(&state, &["font", "inspect", id]);
        assert!(!inspected["faces"].as_array().unwrap().is_empty(), "{id}");
    }
}

#[test]
fn adr0071_i2_unprefixed_local_id_takes_precedence_over_file() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let work = temp.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let local_path = write(&work, "Sample.ttf", &glyph_font("Local Unprefixed"));

    let _ = json(&state, &["local", "register", text(&local_path)]);
    let original_id = library_font(&state, "Local Unprefixed", Origin::Local).id;

    let references_path = state.join("local/references.json");
    let references = fs::read_to_string(&references_path).unwrap();
    assert!(references.contains(&original_id));
    fs::write(
        &references_path,
        references.replace(&original_id, "Sample.ttf"),
    )
    .unwrap();

    fs::create_dir_all(state.join("catalog")).unwrap();
    fs::write(state.join("catalog/current.zip"), b"corrupt catalog zip").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_ktav"))
        .current_dir(&work)
        .arg("--state-dir")
        .arg(&state)
        .args(["--json", "font", "inspect", "Sample.ttf"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let inspected: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(inspected["faces"][0]["family"], "Local Unprefixed");
}

#[test]
fn adr0071_i3_existing_file_positional_arg_fails_without_catalog_open() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let work = temp.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let file_path = write(&work, "Sample.ttf", &glyph_font("File Target"));

    fs::create_dir_all(state.join("catalog")).unwrap();
    fs::write(state.join("catalog/current.zip"), b"corrupt catalog zip").unwrap();

    for subcommand in ["inspect", "validate"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ktav"))
            .current_dir(&work)
            .arg("--state-dir")
            .arg(&state)
            .args(["--json", "font", subcommand, "Sample.ttf"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error: Value =
            serde_json::from_str(String::from_utf8_lossy(&output.stderr).trim()).unwrap();
        assert_eq!(error["code"], "file_target_requires_flag");
        assert!(
            error["message"].as_str().unwrap().contains("--file"),
            "{error}"
        );
    }

    let library = Library::open(&state).unwrap();
    let err = library.font(text(&file_path)).unwrap_err();
    assert_eq!(err.code, "file_target_requires_flag");
}

#[test]
fn adr0071_i4_explicit_file_and_catalog_id_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let catalog_bytes = glyph_font("Catalog Probe");
    install_catalog(&state, &[("CatalogProbe.ttf", &catalog_bytes)]);
    let catalog_font = library_font(&state, "Catalog Probe", Origin::Catalog);
    assert!(catalog_font.id.starts_with("catalog:"));

    let catalog_inspected = json(&state, &["font", "inspect", &catalog_font.id]);
    assert_eq!(catalog_inspected["faces"][0]["family"], "Catalog Probe");

    let file_path = write(temp.path(), "FileProbe.ttf", &glyph_font("File Probe"));
    let file_inspected = json(&state, &["font", "inspect", "--file", text(&file_path)]);
    assert_eq!(file_inspected["faces"][0]["family"], "File Probe");
}
