//! ADR 0047: `ktav font edit` edits the glyphs of a managed font. The
//! sources are the TrueType and CFF fixtures in `tests/fixtures/adr0047/`
//! and faces that `support/edit_faces.rs` changes from them. Every output
//! goes through `sofel_validate` (I9), and every error leaves nothing at the
//! destination (I10).
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

#[path = "support/layout_faces.rs"]
mod layout_faces;

#[path = "support/edit_faces.rs"]
mod edit_faces;

#[path = "support/sofel_reader.rs"]
mod sofel_reader;

use edit_faces::*;
use ktav_fonts::compose::{Source, SourceDocument};
use ktav_fonts::glyphs::edit::{self, EditManifest};
use ktav_fonts::probe::{self, Severity, ShapeRequest, Target};
use ktav_fonts::tempfile::{self, TempDir};
use ktav_fonts::{DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin, sha256};
use sofel_reader::sofel::cff::charstring::{Context, PathSink, Work, decode};
use sofel_reader::{FontRef, Glyph, GlyphId, MapVariant, features, language_systems, lookups};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Fixtures

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/adr0047")
        .join(name)
}

/// The committed fixtures are the bytes that `support/edit_faces.rs`
/// assembles. `KTAV_WRITE_ADR0047_FIXTURES=1` writes them again.
#[test]
fn adr0047_fixtures_are_the_assembled_faces() {
    for (name, bytes) in [
        ("edit.ttf", Face::truetype().bytes()),
        ("edit.otf", edit_faces::cff()),
    ] {
        if std::env::var_os("KTAV_WRITE_ADR0047_FIXTURES").is_some() {
            fs::write(fixture(name), &bytes).unwrap();
        }
        assert_eq!(fs::read(fixture(name)).unwrap(), bytes, "{name}");
    }
}

fn ttf() -> Vec<u8> {
    fs::read(fixture("edit.ttf")).unwrap()
}

fn otf() -> Vec<u8> {
    fs::read(fixture("edit.otf")).unwrap()
}

const ID: &str = "catalog:adr0047-edit-fixture";
const LICENSE: &[u8] = b"Copyright 2026 The Edit Fixture Authors.\n\nThis Font Software is licensed under the SIL Open Font License, Version 1.1.\n";

fn info(bytes: &[u8]) -> FontInfo {
    FontInfo {
        id: ID.into(),
        origin: Origin::Catalog,
        family: "Edit Fixture".into(),
        style: "Regular".into(),
        version: Some("1.000".into()),
        source: Some("ADR 0047 fixtures".into()),
        source_url: None,
        path: "edit.ttf".into(),
        face: 0,
        sha256: sha256(bytes),
        license_kind: Some(LicenseKind::Ofl11),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "OFL.txt".into(),
            sha256: sha256(LICENSE),
            role: DocumentRole::License,
        }],
    }
}

fn with_source<T>(bytes: &[u8], reserved: &[&str], apply: impl FnOnce(&Source<'_>) -> T) -> T {
    let info = info(bytes);
    let documents = [SourceDocument {
        path: &info.licenses[0].path,
        bytes: LICENSE,
    }];
    let reserved: Vec<String> = reserved.iter().map(|name| (*name).to_owned()).collect();
    apply(&Source {
        font: &info,
        bytes,
        documents: &documents,
        reserved_font_names: Some(&reserved),
    })
}

const HEAD: &str = "[source]\nfont = \"catalog:adr0047-edit-fixture\"\n";

/// A manifest of `body` after `[source]` and `[font]` with `family`.
fn manifest(family: &str, body: &str) -> String {
    format!("{HEAD}\n[font]\nfamily = \"{family}\"\n{body}")
}

fn svg(view_box: &str, body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}">{body}</svg>"#)
}

/// A square from (100, -100) to (900, 700) in the fixtures' units.
fn square() -> String {
    svg("0 0 1000 1000", r#"<path d="M100 100 H900 V900 H100 Z"/>"#)
}

fn two_colors() -> String {
    svg(
        "0 0 1000 1000",
        r##"<rect x="100" y="100" width="400" height="400" fill="#ff0000"/><rect x="500" y="500" width="400" height="400" fill="#0000ff"/>"##,
    )
}

struct Run {
    dir: TempDir,
    result: ktav_fonts::Result<edit::Edit>,
}

impl Run {
    fn out(&self) -> PathBuf {
        self.dir.path().join("out")
    }
}

fn try_edit_with(source: &[u8], reserved: &[&str], text: &str, files: &[(&str, String)]) -> Run {
    let dir = tempfile::tempdir().unwrap();
    for (name, body) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    fs::write(dir.path().join("edit.toml"), text).unwrap();
    let out = dir.path().join("out");
    let result = EditManifest::from_path(&dir.path().join("edit.toml"))
        .and_then(|manifest| with_source(source, reserved, |s| edit::edit(&manifest, s, &out)));
    if result.is_err() {
        assert!(!out.exists(), "an error left {}", out.display());
        let staged: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".ktav"))
            .collect();
        assert!(staged.is_empty(), "staging left: {staged:?}");
    }
    Run { dir, result }
}

fn try_edit(source: &[u8], text: &str, files: &[(&str, String)]) -> Run {
    try_edit_with(source, &[], text, files)
}

/// The output font of a successful edit, checked against the source (I9).
fn edited(source: &[u8], text: &str, files: &[(&str, String)]) -> Vec<u8> {
    let run = try_edit(source, text, files);
    let edit = match &run.result {
        Ok(edit) => edit.clone(),
        Err(error) => panic!("{}: {}", error.code, error.message),
    };
    let bytes = fs::read(&edit.font).unwrap();
    checked(source, &bytes);
    bytes
}

fn code(source: &[u8], text: &str, files: &[(&str, String)]) -> String {
    match try_edit(source, text, files).result {
        Ok(_) => panic!("the edit succeeded"),
        Err(error) => error.code,
    }
}

/// I9: the output has no error finding, and each warning's table and kind
/// is among the source face's findings.
fn checked(source: &[u8], output: &[u8]) {
    let findings = |bytes: &[u8]| {
        probe::validate(&Target {
            source: "font".into(),
            bytes: bytes.to_vec(),
            face: None,
        })
        .findings
    };
    let original: BTreeSet<(String, String)> = findings(source)
        .into_iter()
        .filter(|finding| finding.font.is_none_or(|face| face == 0))
        .map(|finding| (finding.table, finding.kind))
        .collect();
    for finding in findings(output) {
        assert!(
            finding.severity == Severity::Warning
                && original.contains(&(finding.table.clone(), finding.kind.clone())),
            "new finding: {finding:#?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Reading

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn i16_at(data: &[u8], at: usize) -> i16 {
    u16_at(data, at) as i16
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

fn glyph_count(bytes: &[u8]) -> u16 {
    FontRef::new(bytes).unwrap().num_glyphs().unwrap()
}

/// The `glyf` bytes of a glyph.
fn glyph_data(bytes: &[u8], id: u16) -> Vec<u8> {
    let head = table(bytes, b"head").unwrap();
    let loca = table(bytes, b"loca").unwrap();
    let glyf = table(bytes, b"glyf").unwrap();
    let offset = |index: usize| {
        if i16_at(&head, 50) == 0 {
            usize::from(u16_at(&loca, index * 2)) * 2
        } else {
            u32_at(&loca, index * 4) as usize
        }
    };
    glyf[offset(usize::from(id))..offset(usize::from(id) + 1)].to_vec()
}

/// The `glyf` header box of a glyph.
fn glyph_box(bytes: &[u8], id: u16) -> [i16; 4] {
    let data = glyph_data(bytes, id);
    [2, 4, 6, 8].map(|at| i16_at(&data, at))
}

fn advance(bytes: &[u8], id: u16) -> u16 {
    FontRef::new(bytes)
        .unwrap()
        .hmtx()
        .unwrap()
        .advance(GlyphId::from(id))
        .unwrap()
}

fn lsb(bytes: &[u8], id: u16) -> i16 {
    FontRef::new(bytes)
        .unwrap()
        .hmtx()
        .unwrap()
        .side_bearing(GlyphId::from(id))
        .unwrap()
}

fn vertical(bytes: &[u8], id: u16) -> (u16, i16) {
    let vmtx = FontRef::new(bytes).unwrap().vmtx().unwrap();
    (
        vmtx.advance(GlyphId::from(id)).unwrap(),
        vmtx.side_bearing(GlyphId::from(id)).unwrap(),
    )
}

fn mapped(bytes: &[u8], codepoint: u32) -> Option<u16> {
    FontRef::new(bytes)
        .unwrap()
        .cmap()
        .unwrap()
        .map_codepoint(codepoint)
        .map(|glyph| glyph.to_u32() as u16)
}

fn variant(bytes: &[u8], base: u32, selector: u32) -> Option<MapVariant> {
    FontRef::new(bytes)
        .unwrap()
        .cmap()
        .unwrap()
        .map_variant(base, selector)
}

/// The (platform, encoding) of each `cmap` subtable and its format.
fn cmap_formats(bytes: &[u8]) -> Vec<((u16, u16), u16)> {
    let cmap = table(bytes, b"cmap").unwrap();
    (0..usize::from(u16_at(&cmap, 2)))
        .map(|index| {
            let at = 4 + index * 8;
            let offset = u32_at(&cmap, at + 4) as usize;
            (
                (u16_at(&cmap, at), u16_at(&cmap, at + 2)),
                u16_at(&cmap, offset),
            )
        })
        .collect()
}

/// Every codepoint that the fixture's cmap maps, with its glyph.
fn mapping(bytes: &[u8]) -> BTreeMap<u32, u16> {
    (0..0x11_0000u32)
        .filter(|code| !(0xD800..0xE000).contains(code))
        .filter_map(|code| mapped(bytes, code).map(|glyph| (code, glyph)))
        .collect()
}

fn feature_tags(bytes: &[u8]) -> BTreeSet<[u8; 4]> {
    let font = FontRef::new(bytes).unwrap();
    match font.gsub() {
        Ok(gsub) => features(&gsub).into_iter().map(|(tag, _)| tag).collect(),
        Err(_) => BTreeSet::new(),
    }
}

/// The name records of platform 3 English, by name ID.
fn names(bytes: &[u8]) -> BTreeMap<u16, String> {
    let name = table(bytes, b"name").unwrap();
    let count = usize::from(u16_at(&name, 2));
    let storage = usize::from(u16_at(&name, 4));
    (0..count)
        .filter_map(|index| {
            let at = 6 + index * 12;
            let [platform, encoding, language, id, length, offset] =
                [0, 2, 4, 6, 8, 10].map(|field| u16_at(&name, at + field));
            ((platform, encoding, language) == (3, 1, 0x409)).then(|| {
                let start = storage + usize::from(offset);
                let units: Vec<u16> = name[start..start + usize::from(length)]
                    .chunks(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect();
                (id, String::from_utf16(&units).unwrap())
            })
        })
        .collect()
}

fn shape(bytes: &[u8], text: &str, features: &str, script: Option<&str>) -> Vec<u32> {
    probe::shape(
        &Target {
            source: "font".into(),
            bytes: bytes.to_vec(),
            face: None,
        },
        &ShapeRequest {
            text: text.into(),
            features: Some(features.into()),
            script: script.map(str::to_owned),
            ..ShapeRequest::default()
        },
    )
    .unwrap()
    .glyphs
    .into_iter()
    .map(|glyph| glyph.glyph_id)
    .collect()
}

/// The points of a simple glyph, by contour.
fn contours(bytes: &[u8], id: u16) -> Vec<Vec<(i16, i16, bool)>> {
    let font = FontRef::new(bytes).unwrap();
    let Some(Glyph::Simple(glyph)) = font.glyph(GlyphId::from(id)).unwrap() else {
        panic!("glyph {id} is not simple");
    };
    let points: Vec<_> = glyph.points().map(|p| (p.x, p.y, p.on_curve)).collect();
    let mut start = 0;
    glyph
        .end_pts_of_contours()
        .into_iter()
        .map(|end| {
            let contour = points[start..=usize::from(end)].to_vec();
            start = usize::from(end) + 1;
            contour
        })
        .collect()
}

/// An outline drawn from a CFF charstring, in 16.16 font units.
#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Move((i32, i32)),
    Line((i32, i32)),
    Cubic((i32, i32), (i32, i32), (i32, i32)),
}

#[derive(Default)]
struct Segs(Vec<Seg>);

impl PathSink for Segs {
    fn move_to(&mut self) {}

    fn line_to(&mut self, from: (i32, i32), to: (i32, i32)) {
        self.0.push(Seg::Move(from));
        self.0.push(Seg::Line(to));
    }

    fn cubic_to(&mut self, from: (i32, i32), c1: (i32, i32), c2: (i32, i32), to: (i32, i32)) {
        self.0.push(Seg::Move(from));
        self.0.push(Seg::Cubic(c1, c2, to));
    }
}

/// The segments of a glyph of a `CFF ` table.
fn cff_outline(bytes: &[u8], glyph: u16) -> Vec<Seg> {
    let head = table(bytes, b"head").unwrap();
    let data = table(bytes, b"CFF ").unwrap();
    let cff = sofel_font::Cff::from_table(
        &data,
        sofel_reader::sofel::cff::Version::Cff,
        u16_at(&head, 18),
        None,
    )
    .unwrap();
    let id = sofel_reader::sofel::GlyphId(u32::from(glyph));
    let subfont = cff.subfont(id).unwrap();
    let charstring = cff.char_strings().ft_element(u32::from(glyph)).unwrap();
    let (global_subrs, global_subrs_sorted) = cff.global_subrs();
    let top = cff.top_dict();
    let private = &subfont.private;
    let blend = cff.default_blend();
    let context = Context {
        version: cff.version(),
        char_strings: cff.char_strings(),
        charset: cff.charset(),
        global_subrs,
        global_subrs_sorted,
        local_subrs: subfont.local_subrs,
        local_subrs_sorted: cff.local_subrs_sorted(subfont.fd),
        charstring_type: top.charstring_type,
        default_width_x: private.default_width_x,
        nominal_width_x: private.nominal_width_x,
        max_stack: top.maxstack,
        has_variations: false,
        vsindex: private.vsindex,
        blend: &blend,
        random_seed: sofel_reader::sofel::cff::ft::low32(
            private.initial_random_seed.cast_unsigned(),
        ),
        scale: 0x10000,
    };
    let mut sink = Segs::default();
    decode(charstring, &context, &mut Work::default(), &mut sink).unwrap();
    sink.0
}

// ---------------------------------------------------------------------------
// I1, I2, I3: unedited glyphs, replaced glyphs and added glyphs

#[test]
fn adr0047_i1_i4_i8_i9_a_manifest_without_edits_keeps_glyphs_and_renames() {
    let source = ttf();
    let output = edited(&source, &manifest("Kotoba Gaiji", ""), &[]);
    assert_eq!(glyph_count(&output), GLYPHS);
    for id in 0..GLYPHS {
        assert_eq!(
            glyph_data(&output, id),
            glyph_data(&source, id),
            "glyph {id}"
        );
        assert_eq!(advance(&output, id), advance(&source, id), "glyph {id}");
        assert_eq!(lsb(&output, id), lsb(&source, id), "glyph {id}");
    }
    assert_eq!(mapping(&output), mapping(&source));
    let names = names(&output);
    assert_eq!(names[&1], "Kotoba Gaiji");
    assert_eq!(names[&2], "Regular");
    assert_eq!(names[&4], "Kotoba Gaiji");
    assert_eq!(names[&6], "KotobaGaiji-Regular");
    assert_eq!(names[&3], "1.000;KotobaGaiji-Regular");
    assert_eq!(names[&5], "Version 1.000");
    assert_eq!(names[&0], "Copyright 2026 The Edit Fixture Authors");
    assert!(!names.contains_key(&18));
}

#[test]
fn adr0047_i1_i2_i3_i9_replace_and_add_in_a_truetype_font() {
    let source = ttf();
    let text = manifest(
        "Kotoba Gaiji",
        r#"
[[replace]]
target = "U+0042"
svg = "glyphs/square.svg"

[[glyph]]
name = "gaiji_001"
svg = "glyphs/square.svg"
codepoint = "U+E000"
"#,
    );
    let output = edited(&source, &text, &[("glyphs/square.svg", square())]);
    // I3: the added glyph follows the source glyphs.
    assert_eq!(glyph_count(&output), GLYPHS + 1);
    assert_eq!(mapped(&output, 0xE000), Some(GLYPHS));
    // I2: the replaced glyph keeps its id and takes the SVG's outline.
    assert_eq!(mapped(&output, 0x42), Some(B));
    assert_eq!(glyph_box(&output, B), [100, -100, 900, 700]);
    assert_eq!(advance(&output, B), 600);
    // I1: the composites of B change, and nothing else does.
    for id in 0..GLYPHS {
        if [B, C, D].contains(&id) {
            assert_ne!(
                glyph_data(&output, id),
                glyph_data(&source, id),
                "glyph {id}"
            );
        } else {
            assert_eq!(
                glyph_data(&output, id),
                glyph_data(&source, id),
                "glyph {id}"
            );
            assert_eq!(advance(&output, id), advance(&source, id), "glyph {id}");
        }
    }
    // The composite of B at (0, 100) has B's new box moved up by 100.
    assert_eq!(glyph_box(&output, D), [100, 0, 900, 800]);
    assert_eq!(&glyph_data(&output, D)[10..], &glyph_data(&source, D)[10..]);
}

#[test]
fn adr0047_i1_i2_i3_i9_replace_and_add_in_a_cff_font() {
    let source = otf();
    let text = manifest(
        "Kotoba Gaiji",
        r#"
[[replace]]
target = "U+0042"
svg = "glyphs/square.svg"

[[glyph]]
name = "gaiji_001"
svg = "glyphs/square.svg"
codepoint = "U+E000"
"#,
    );
    let output = edited(&source, &text, &[("glyphs/square.svg", square())]);
    assert!(table(&output, b"CFF ").is_some());
    assert_eq!(glyph_count(&output), CFF_GLYPHS + 1);
    assert_eq!(mapped(&output, 0xE000), Some(CFF_GLYPHS));
    assert_eq!(mapped(&output, 0x42), Some(CFF_B));
    assert_ne!(cff_outline(&output, CFF_B), cff_outline(&source, CFF_B));
    assert_eq!(
        cff_outline(&output, CFF_GLYPHS),
        cff_outline(&output, CFF_B)
    );
    for id in [0, CFF_A, CFF_KUZU, CFF_KUZU_ALT, CFF_A_SS01] {
        assert_eq!(
            cff_outline(&output, id),
            cff_outline(&source, id),
            "glyph {id}"
        );
        assert_eq!(advance(&output, id), advance(&source, id), "glyph {id}");
    }
}

#[test]
fn adr0047_i2_gid_0_replaces_notdef() {
    let source = ttf();
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"gid:0\"\nsvg = \"square.svg\"\n",
    );
    let output = edited(&source, &text, &[("square.svg", square())]);
    assert_eq!(glyph_box(&output, NOTDEF), [100, -100, 900, 700]);
    assert_eq!(glyph_count(&output), GLYPHS);
}

#[test]
fn adr0047_i10_gid_of_the_glyph_count_is_unknown_glyph() {
    let text = manifest(
        "Kotoba Gaiji",
        &format!("[[replace]]\ntarget = \"gid:{GLYPHS}\"\nsvg = \"square.svg\"\n"),
    );
    assert_eq!(
        code(&ttf(), &text, &[("square.svg", square())]),
        "unknown_glyph"
    );
}

#[test]
fn adr0047_i10_a_name_as_the_replace_target_is_invalid_manifest() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"B\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&ttf(), &text, &[("square.svg", square())]),
        "invalid_manifest"
    );
}

#[test]
fn adr0047_i10_a_codepoint_that_the_source_does_not_map_is_unknown_glyph() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0061\"\nadvance = 500\n",
    );
    assert_eq!(code(&ttf(), &text, &[]), "unknown_glyph");
}

#[test]
fn adr0047_i10_two_replaces_of_one_glyph_are_duplicate_edit() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"square.svg\"\n\n[[replace]]\ntarget = \"gid:2\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&ttf(), &text, &[("square.svg", square())]),
        "duplicate_edit"
    );
}

#[test]
fn adr0047_i10_two_unmaps_of_one_codepoint_are_duplicate_edit() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[unmap]]\ncodepoint = \"U+0048\"\n\n[[unmap]]\ncodepoint = \"U+0048\"\n",
    );
    assert_eq!(code(&ttf(), &text, &[]), "duplicate_edit");
}

/// A face with `count` glyphs: the fixture and empty glyphs after it.
fn face_with_glyphs(count: usize) -> Vec<u8> {
    let mut face = Face::truetype();
    face.post_version = 3;
    while face.glyphs.len() < count {
        face.glyphs.push(FaceGlyph {
            name: String::new(),
            outline: Outline::Empty,
            advance: 0,
            codepoint: None,
        });
    }
    face.bytes()
}

#[test]
fn adr0047_i3_a_glyph_after_65534_glyphs_is_accepted() {
    let source = face_with_glyphs(65534);
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"square.svg\"\ncodepoint = \"U+E000\"\n",
    );
    let output = edited(&source, &text, &[("square.svg", square())]);
    assert_eq!(glyph_count(&output), 65535);
    assert_eq!(mapped(&output, 0xE000), Some(65534));
}

#[test]
fn adr0047_i10_a_glyph_after_65535_glyphs_is_too_many_glyphs() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&face_with_glyphs(65535), &text, &[("square.svg", square())]),
        "too_many_glyphs"
    );
}

fn post_names(bytes: &[u8]) -> Vec<String> {
    let post = table(bytes, b"post").unwrap();
    assert_eq!(u32_at(&post, 0), 0x0002_0000);
    let count = usize::from(u16_at(&post, 32));
    let indices: Vec<u16> = (0..count).map(|i| u16_at(&post, 34 + i * 2)).collect();
    let mut strings = Vec::new();
    let mut at = 34 + count * 2;
    while at < post.len() {
        let length = usize::from(post[at]);
        strings.push(String::from_utf8(post[at + 1..at + 1 + length].to_vec()).unwrap());
        at += 1 + length;
    }
    indices
        .iter()
        .map(|&index| match index.checked_sub(258) {
            Some(custom) => strings[usize::from(custom)].clone(),
            None => sofel_font::read::post::MAC_GLYPH_NAMES[usize::from(index)].to_owned(),
        })
        .collect()
}

#[test]
fn adr0047_i10_post_2_an_added_name_of_a_source_glyph_is_duplicate_glyph_name() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"uni845B\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&ttf(), &text, &[("square.svg", square())]),
        "duplicate_glyph_name"
    );
}

#[test]
fn adr0047_i10_post_2_a_layer_name_of_a_source_glyph_is_duplicate_glyph_name() {
    let mut face = Face::truetype();
    face.glyphs[usize::from(H)].name = "gaiji.layer1".into();
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"color.svg\"\n",
    );
    assert_eq!(
        code(&face.bytes(), &text, &[("color.svg", two_colors())]),
        "duplicate_glyph_name"
    );
}

#[test]
fn adr0047_i3_i9_post_1_becomes_post_2_with_the_added_names() {
    let mut face = Face::truetype();
    face.post_version = 1;
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"square.svg\"\n",
    );
    let output = edited(&face.bytes(), &text, &[("square.svg", square())]);
    let names = post_names(&output);
    assert_eq!(names.len(), usize::from(GLYPHS) + 1);
    let standard = sofel_font::read::post::MAC_GLYPH_NAMES;
    assert_eq!(
        &names[..usize::from(GLYPHS)],
        &standard[..usize::from(GLYPHS)]
    );
    assert_eq!(names[usize::from(GLYPHS)], "gaiji");
}

#[test]
fn adr0047_i10_post_1_an_added_standard_name_is_duplicate_glyph_name() {
    let mut face = Face::truetype();
    face.post_version = 1;
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"exclam\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&face.bytes(), &text, &[("square.svg", square())]),
        "duplicate_glyph_name"
    );
}

#[test]
fn adr0047_i3_i9_a_color_glyph_adds_colr_and_layers_after_the_added_glyphs() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"color.svg\"\ncodepoint = \"U+E000\"\n\n[[glyph]]\nname = \"plain\"\nsvg = \"square.svg\"\n",
    );
    let output = edited(
        &ttf(),
        &text,
        &[("color.svg", two_colors()), ("square.svg", square())],
    );
    assert_eq!(glyph_count(&output), GLYPHS + 4);
    assert!(table(&output, b"COLR").is_some());
    assert!(table(&output, b"CPAL").is_some());
    let names = post_names(&output);
    assert_eq!(
        &names[usize::from(GLYPHS)..],
        ["gaiji", "plain", "gaiji.layer0", "gaiji.layer1"]
    );
}

#[test]
fn adr0047_i10_a_color_svg_in_a_font_with_color_tables_is_unsupported_source() {
    let mut face = Face::truetype();
    face.extra = colr(H);
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"color.svg\"\n",
    );
    assert_eq!(
        code(&face.bytes(), &text, &[("color.svg", two_colors())]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_replacing_a_color_glyph_is_unsupported_source() {
    let mut face = Face::truetype();
    face.extra = colr(H);
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0048\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&face.bytes(), &text, &[("square.svg", square())]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_adding_a_glyph_to_a_font_with_sbix_is_unsupported_source() {
    let mut face = Face::truetype();
    face.extra = vec![(*b"sbix", sbix(GLYPHS, &[H]))];
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&face.bytes(), &text, &[("square.svg", square())]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_replacing_a_component_of_an_sbix_composite_is_unsupported_source() {
    let mut face = Face::truetype();
    face.extra = vec![(*b"sbix", sbix(GLYPHS, &[D]))];
    let bytes = face.bytes();
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&bytes, &text, &[("square.svg", square())]),
        "unsupported_source"
    );
    // A glyph that no sbix glyph uses can be replaced.
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0048\"\nsvg = \"square.svg\"\n",
    );
    edited(&bytes, &text, &[("square.svg", square())]);
}

#[test]
fn adr0047_i10_replacing_a_glyph_with_an_embedded_bitmap_is_unsupported_source() {
    let (eblc, ebdt) = embedded_bitmap(B);
    let mut face = Face::truetype();
    face.extra = vec![(*b"EBLC", eblc), (*b"EBDT", ebdt)];
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&face.bytes(), &text, &[("square.svg", square())]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_cff_an_unedited_advance_of_32768_is_unsupported_source() {
    let source = otf();
    let mut hmtx = table(&source, b"hmtx").unwrap();
    let at = usize::from(CFF_B) * 4;
    hmtx[at..at + 2].copy_from_slice(&32768u16.to_be_bytes());
    let source = with_table(&source, b"hmtx", hmtx);
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0041\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&source, &text, &[("square.svg", square())]),
        "unsupported_source"
    );
}

// ---------------------------------------------------------------------------
// I4, I11: cmap and format 14

#[test]
fn adr0047_i4_unmap_removes_the_mapping_and_the_sequences_of_its_base() {
    let source = ttf();
    let text = manifest("Kotoba Gaiji", "[[unmap]]\ncodepoint = \"U+845B\"\n");
    let output = edited(&source, &text, &[]);
    let mut expected = mapping(&source);
    expected.remove(&0x845B);
    assert_eq!(mapping(&output), expected);
    assert_eq!(variant(&output, 0x845B, 0xE0100), None);
    assert_eq!(variant(&output, 0x845B, 0xE0101), None);
    // The glyph stays.
    assert_eq!(glyph_count(&output), GLYPHS);
    assert_eq!(glyph_data(&output, KUZU), glyph_data(&source, KUZU));
}

#[test]
fn adr0047_i3_i4_unmap_and_a_glyph_of_one_codepoint_map_the_new_glyph() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[unmap]]\ncodepoint = \"U+0048\"\n\n[[glyph]]\nname = \"gaiji\"\nsvg = \"square.svg\"\ncodepoint = \"U+0048\"\n",
    );
    let output = edited(&ttf(), &text, &[("square.svg", square())]);
    assert_eq!(mapped(&output, 0x48), Some(GLYPHS));
}

#[test]
fn adr0047_i10_unmap_of_a_codepoint_the_source_does_not_map_is_not_mapped() {
    let text = manifest("Kotoba Gaiji", "[[unmap]]\ncodepoint = \"U+E8FF\"\n");
    assert_eq!(code(&ttf(), &text, &[]), "not_mapped");
}

#[test]
fn adr0047_i10_a_glyph_codepoint_in_the_source_cmap_is_duplicate_codepoint() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \"gaiji\"\nsvg = \"square.svg\"\ncodepoint = \"U+0048\"\n",
    );
    assert_eq!(
        code(&ttf(), &text, &[("square.svg", square())]),
        "duplicate_codepoint"
    );
}

#[test]
fn adr0047_i4_i11_the_source_format_14_stays_without_manifest_sequences() {
    let output = edited(&ttf(), &manifest("Kotoba Gaiji", ""), &[]);
    assert_eq!(
        variant(&output, 0x845B, 0xE0100),
        Some(MapVariant::Variant(GlyphId::from(KUZU_ALT)))
    );
    assert_eq!(
        variant(&output, 0x845B, 0xE0101),
        Some(MapVariant::UseDefault)
    );
    assert!(cmap_formats(&output).contains(&((0, 5), 14)));
    assert!(!feature_tags(&output).contains(b"aalt"));
}

#[test]
fn adr0047_i11_no_format_14_or_aalt_without_sequences_and_alternates() {
    let mut face = Face::truetype();
    face.sequences.clear();
    let output = edited(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]);
    assert!(
        cmap_formats(&output)
            .iter()
            .all(|(_, format)| *format != 14)
    );
    assert!(!feature_tags(&output).contains(b"aalt"));
    // The output cmap has format 4 and format 12 (ADR 0045, cmap).
    assert_eq!(cmap_formats(&output), [((3, 1), 4), ((3, 10), 12)]);
}

#[test]
fn adr0047_i4_a_manifest_sequence_replaces_the_source_one_of_its_base_and_selector() {
    let text = manifest(
        "Kotoba Gaiji",
        r#"
[[glyph]]
name = "kuzu.var2"
svg = "square.svg"

[[variation_sequence]]
base = "U+845B"
selector = "U+E0100"
glyph = "kuzu.var2"

[[variation_sequence]]
base = "U+0041"
selector = "U+FE00"
glyph = "gid:12"
"#,
    );
    let output = edited(&ttf(), &text, &[("square.svg", square())]);
    assert_eq!(
        variant(&output, 0x845B, 0xE0100),
        Some(MapVariant::Variant(GlyphId::from(GLYPHS)))
    );
    assert_eq!(
        variant(&output, 0x845B, 0xE0101),
        Some(MapVariant::UseDefault)
    );
    assert_eq!(
        variant(&output, 0x41, 0xFE00),
        Some(MapVariant::Variant(GlyphId::from(A_SS01)))
    );
}

#[test]
fn adr0047_i10_a_sequence_of_an_unmapped_base_is_base_not_mapped() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[unmap]]\ncodepoint = \"U+0041\"\n\n[[variation_sequence]]\nbase = \"U+0041\"\nselector = \"U+FE00\"\nglyph = \"gid:12\"\n",
    );
    assert_eq!(code(&ttf(), &text, &[]), "base_not_mapped");
}

// ---------------------------------------------------------------------------
// I5: cubic curves in quadratic outlines

/// The points of a cubic curve, finely flattened.
fn flatten(p: [[f64; 2]; 4]) -> Vec<[f64; 2]> {
    (0..=2000)
        .map(|i| {
            let t = f64::from(i) / 2000.0;
            let u = 1.0 - t;
            std::array::from_fn(|axis| {
                u * u * u * p[0][axis]
                    + 3.0 * u * u * t * p[1][axis]
                    + 3.0 * u * t * t * p[2][axis]
                    + t * t * t * p[3][axis]
            })
        })
        .collect()
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length).clamp(0.0, 1.0)
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// The largest distance from 100 samples of each quadratic curve of a
/// contour to the polyline.
fn largest_distance(contour: &[(i16, i16, bool)], polyline: &[[f64; 2]]) -> f64 {
    let n = contour.len();
    let point = |i: usize| {
        let (x, y, _) = contour[i % n];
        [f64::from(x), f64::from(y)]
    };
    let on = |i: usize| contour[i % n].2;
    let mut largest: f64 = 0.0;
    for i in 0..n {
        if on(i) {
            continue;
        }
        let control = point(i);
        let start = if on(i + n - 1) {
            point(i + n - 1)
        } else {
            let p = point(i + n - 1);
            [(p[0] + control[0]) / 2.0, (p[1] + control[1]) / 2.0]
        };
        let end = if on(i + 1) {
            point(i + 1)
        } else {
            let p = point(i + 1);
            [(p[0] + control[0]) / 2.0, (p[1] + control[1]) / 2.0]
        };
        for k in 0..100 {
            let t = f64::from(k) / 99.0;
            let u = 1.0 - t;
            let sample: [f64; 2] = std::array::from_fn(|axis| {
                u * u * start[axis] + 2.0 * u * t * control[axis] + t * t * end[axis]
            });
            let distance = polyline
                .windows(2)
                .map(|pair| segment_distance(sample, pair[0], pair[1]))
                .fold(f64::INFINITY, f64::min);
            largest = largest.max(distance);
        }
    }
    largest
}

#[test]
fn adr0047_i5_i9_a_cubic_curve_is_within_the_tolerance() {
    // In font units: (100, -100), (100, 700), (900, 700), (900, -100).
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"arch.svg\"\n",
    );
    let arch = svg(
        "0 0 1000 1000",
        r#"<path d="M100 900 C100 100 900 100 900 900 Z"/>"#,
    );
    let output = edited(&ttf(), &text, &[("arch.svg", arch)]);
    let polyline = flatten([
        [100.0, -100.0],
        [100.0, 700.0],
        [900.0, 700.0],
        [900.0, -100.0],
    ]);
    let contours = contours(&output, B);
    assert_eq!(contours.len(), 1);
    assert!(contours[0].iter().any(|point| !point.2));
    let largest = largest_distance(&contours[0], &polyline);
    assert!(
        largest <= 1.0 + std::f64::consts::FRAC_1_SQRT_2,
        "{largest}"
    );
}

#[test]
fn adr0047_i5_straight_lines_are_rounded_without_approximation() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"lines.svg\"\n",
    );
    let lines = svg(
        "0 0 1000 1000",
        r#"<path d="M100.4 900.6 L899.5 900.4 L500.2 100.5 Z"/>"#,
    );
    let output = edited(&ttf(), &text, &[("lines.svg", lines)]);
    let points: Vec<(i16, i16, bool)> = contours(&output, B).concat();
    let mut expected = vec![(100, -101, true), (900, -100, true), (500, 700, true)];
    expected.sort();
    let mut actual = points.clone();
    actual.sort();
    assert_eq!(actual, expected);
}

#[test]
fn adr0047_i10_a_rounded_coordinate_of_32768_is_coordinate_out_of_range() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"far.svg\"\n",
    );
    let far = svg(
        "0 0 1000 1000",
        r#"<path d="M100 900 L32767.6 900 L100 100 Z"/>"#,
    );
    assert_eq!(
        code(&ttf(), &text, &[("far.svg", far)]),
        "coordinate_out_of_range"
    );
}

/// A face of 16 units per em, and a manifest that replaces `B` with a
/// curve whose font-unit control points are (-a, -a), (a, a), (-a, -a),
/// (a, a), closed by lines through (a, -a).
fn small_em_curve(a: i32) -> (Vec<u8>, String, String) {
    let mut face = Face::truetype();
    face.units_per_em = 16;
    // y in font units is 800 - y in the SVG.
    let (low, high) = (800 + a, 800 - a);
    let curve = svg(
        "0 0 1000 1000",
        &format!(
            r#"<path d="M{} {low} C{a} {high} {} {low} {a} {high} L{a} {low} Z"/>"#,
            -a, -a
        ),
    );
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"curve.svg\"\n",
    );
    (face.bytes(), text, curve)
}

#[test]
fn adr0047_i5_i9_a_curve_that_needs_94_parts_at_16_units_per_em_is_accepted() {
    let (source, text, curve) = small_em_curve(4000);
    let output = edited(&source, &text, &[("curve.svg", curve)]);
    let a = 4000.0;
    let mut polyline = flatten([[-a, -a], [a, a], [-a, -a], [a, a]]);
    polyline.extend([[a, -a], [-a, -a]]);
    let largest = largest_distance(&contours(&output, B)[0], &polyline);
    assert!(
        largest <= 16.0 / 1000.0 + std::f64::consts::FRAC_1_SQRT_2,
        "{largest}"
    );
}

#[test]
fn adr0047_i10_a_curve_that_needs_190_parts_is_approximation_failed() {
    let (source, text, curve) = small_em_curve(32767);
    assert_eq!(
        code(&source, &text, &[("curve.svg", curve)]),
        "approximation_failed"
    );
}

// ---------------------------------------------------------------------------
// I6: metrics

#[test]
fn adr0047_i10_metrics_without_advance_or_left_side_bearing_is_invalid_manifest() {
    let text = manifest("Kotoba Gaiji", "[[metrics]]\ntarget = \"U+0042\"\n");
    assert_eq!(code(&ttf(), &text, &[]), "invalid_manifest");
}

#[test]
fn adr0047_i10_left_side_bearing_of_an_empty_glyph_is_invalid_manifest() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0020\"\nleft_side_bearing = 10\n",
    );
    assert_eq!(code(&ttf(), &text, &[]), "invalid_manifest");
}

#[test]
fn adr0047_i10_left_side_bearing_of_a_composite_is_invalid_manifest() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0044\"\nleft_side_bearing = 10\n",
    );
    assert_eq!(code(&ttf(), &text, &[]), "invalid_manifest");
}

#[test]
fn adr0047_i6_i9_left_side_bearing_moves_a_simple_glyph_and_drops_its_instructions() {
    let source = ttf();
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0041\"\nleft_side_bearing = 120\n",
    );
    let output = edited(&source, &text, &[]);
    assert_eq!(lsb(&output, A), 120);
    assert_eq!(glyph_box(&output, A)[0], 120);
    assert_eq!(advance(&output, A), 600);
    let moved: Vec<_> = contours(&output, A).concat();
    let original: Vec<_> = contours(&source, A).concat();
    assert_eq!(
        moved,
        original
            .iter()
            .map(|&(x, y, on)| (x + 70, y, on))
            .collect::<Vec<_>>()
    );
    // No instructions: numberOfContours, the box, one end point, then a
    // zero instructionLength.
    assert_eq!(u16_at(&glyph_data(&output, A), 12), 0);
    // C uses A, so it moves with it; its offset from its box stays.
    assert_eq!(glyph_box(&output, C)[0], 120);
    assert_eq!(lsb(&output, C) - glyph_box(&output, C)[0], 0);
}

#[test]
fn adr0047_i2_i6_replace_and_metrics_of_one_glyph_apply_the_metrics_after() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"square.svg\"\n\n[[metrics]]\ntarget = \"gid:2\"\nadvance = 1000\nleft_side_bearing = 50\n",
    );
    let output = edited(&ttf(), &text, &[("square.svg", square())]);
    assert_eq!(mapped(&output, 0x42), Some(B));
    assert_eq!(glyph_box(&output, B), [50, -100, 850, 700]);
    assert_eq!(advance(&output, B), 1000);
    assert_eq!(lsb(&output, B), 50);
}

#[test]
fn adr0047_i6_i9_cff_an_advance_of_32767_is_accepted() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0042\"\nadvance = 32767\n",
    );
    let output = edited(&otf(), &text, &[]);
    assert_eq!(advance(&output, CFF_B), 32767);
}

#[test]
fn adr0047_i10_cff_an_advance_of_32768_is_invalid_manifest() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0042\"\nadvance = 32768\n",
    );
    assert_eq!(code(&otf(), &text, &[]), "invalid_manifest");
}

#[test]
fn adr0047_i6_i9_cff_left_side_bearing_moves_the_outline() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0042\"\nleft_side_bearing = 30\n",
    );
    let output = edited(&otf(), &text, &[]);
    assert_eq!(lsb(&output, CFF_B), 30);
}

#[test]
fn adr0047_i6_i9_glyf_an_advance_of_65535_is_accepted() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0042\"\nadvance = 65535\n",
    );
    let output = edited(&ttf(), &text, &[]);
    assert_eq!(advance(&output, B), 65535);
}

#[test]
fn adr0047_i6_left_side_bearings_at_the_ends_of_int16_are_accepted() {
    let text = manifest(
        "Kotoba Gaiji",
        r#"
[[metrics]]
target = "U+0049"
left_side_bearing = 32767

[[metrics]]
target = "U+0048"
advance = 0
left_side_bearing = -32768
"#,
    );
    let output = edited(&ttf(), &text, &[]);
    assert_eq!(lsb(&output, I), 32767);
    assert_eq!(glyph_box(&output, I)[0], 32767);
    assert_eq!(lsb(&output, H), -32768);
    assert_eq!(glyph_box(&output, H)[0], -32768);
    assert_eq!(advance(&output, H), 0);
}

#[test]
fn adr0047_i10_an_unknown_font_key_is_invalid_manifest() {
    let text = manifest("Kotoba Gaiji", "style = \"Bold\"\n");
    assert_eq!(code(&ttf(), &text, &[]), "invalid_manifest");
}

#[test]
fn adr0047_i10_notdef_as_an_added_name_is_invalid_manifest() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[glyph]]\nname = \".notdef\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&ttf(), &text, &[("square.svg", square())]),
        "invalid_manifest"
    );
}

// ---------------------------------------------------------------------------
// Composite glyphs

#[test]
fn adr0047_i10_replacing_a_component_placed_by_point_numbers_is_unsupported_source() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0047\"\nsvg = \"square.svg\"\n",
    );
    assert_eq!(
        code(&ttf(), &text, &[("square.svg", square())]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i6_i9_use_my_metrics_follows_the_advance_of_the_component() {
    let source = ttf();
    let text = manifest(
        "Kotoba Gaiji",
        "[[metrics]]\ntarget = \"U+0041\"\nadvance = 800\n",
    );
    let output = edited(&source, &text, &[]);
    assert_eq!(advance(&output, A), 800);
    assert_eq!(advance(&output, C), 800);
    assert_eq!(
        lsb(&output, C) - glyph_box(&output, C)[0],
        lsb(&source, C) - glyph_box(&source, C)[0]
    );
    // D does not use A.
    assert_eq!(advance(&output, D), advance(&source, D));
}

#[test]
fn adr0047_i9_vmtx_keeps_the_top_side_bearing_plus_y_max_of_a_composite() {
    let source = ttf();
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"square.svg\"\n",
    );
    let output = edited(&source, &text, &[("square.svg", square())]);
    for id in [C, D] {
        assert_eq!(
            vertical(&output, id).1 + glyph_box(&output, id)[3],
            vertical(&source, id).1 + glyph_box(&source, id)[3],
            "glyph {id}"
        );
    }
    // The replaced glyph: ascender - descender and ascender - yMax.
    assert_eq!(vertical(&output, B), (1000, 100));
}

// ---------------------------------------------------------------------------
// Sources that ADR 0047 refuses

#[test]
fn adr0047_i10_a_cff2_font_is_unsupported_source() {
    let source = with_table(&otf(), b"CFF2", vec![0, 2, 0, 5, 0, 0, 0, 0]);
    assert_eq!(
        code(&source, &manifest("Kotoba Gaiji", ""), &[]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_a_variable_font_is_unsupported_source() {
    let mut fvar = vec![0, 1, 0, 0, 0, 16, 0, 2, 0, 20, 0, 0, 0, 0, 0, 0];
    fvar[12..14].copy_from_slice(&4u16.to_be_bytes());
    let source = with_table(&ttf(), b"fvar", fvar);
    assert_eq!(
        code(&source, &manifest("Kotoba Gaiji", ""), &[]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_a_font_without_a_unicode_cmap_is_unsupported_source() {
    let mut face = Face::truetype();
    face.unicode_cmap = false;
    assert_eq!(
        code(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_a_font_without_os2_is_unsupported_source_even_with_both_metrics() {
    let mut face = Face::truetype();
    face.os2 = false;
    let text = manifest("Kotoba Gaiji", "ascender = 800\ndescender = -200\n");
    assert_eq!(code(&face.bytes(), &text, &[]), "unsupported_source");
}

#[test]
fn adr0047_i9_a_zero_typo_ascender_with_both_metrics_is_accepted() {
    let mut face = Face::truetype();
    face.typo = (0, -200);
    let text = manifest(
        "Kotoba Gaiji",
        "ascender = 800\ndescender = -200\n\n[[replace]]\ntarget = \"U+0042\"\nsvg = \"square.svg\"\n",
    );
    let output = edited(&face.bytes(), &text, &[("square.svg", square())]);
    assert_eq!(glyph_box(&output, B), [100, -100, 900, 700]);
}

#[test]
fn adr0047_i10_a_zero_typo_ascender_is_unsupported_source() {
    let mut face = Face::truetype();
    face.typo = (0, -200);
    assert_eq!(
        code(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_a_gsub_with_feature_variations_is_unsupported_source() {
    let mut face = Face::truetype();
    face.gsub = Some(gsub(&Gsub {
        variations: true,
        ..Gsub::default()
    }));
    assert_eq!(
        code(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i10_a_source_with_an_error_finding_is_unsupported_source() {
    // A format 14 whose selectors descend is an error of sofel_validate.
    let source = ttf();
    let mut cmap = table(&source, b"cmap").unwrap();
    let at = u32_at(&cmap, 8) as usize;
    assert_eq!(u16_at(&cmap, at), 14);
    let (first, second) = (at + 10, at + 21);
    let one = cmap[first..first + 3].to_vec();
    let two = cmap[second..second + 3].to_vec();
    cmap[first..first + 3].copy_from_slice(&two);
    cmap[second..second + 3].copy_from_slice(&one);
    let source = with_table(&source, b"cmap", cmap);
    assert_eq!(
        code(&source, &manifest("Kotoba Gaiji", ""), &[]),
        "unsupported_source"
    );
}

#[test]
fn adr0047_i9_a_warning_of_the_source_may_stay_in_the_output() {
    let mut face = Face::truetype();
    face.weight = 1500;
    let source = face.bytes();
    let warnings = |bytes: &[u8]| {
        probe::validate(&Target {
            source: "font".into(),
            bytes: bytes.to_vec(),
            face: None,
        })
        .warnings
    };
    assert!(warnings(&source) > 0);
    let output = edited(&source, &manifest("Kotoba Gaiji", ""), &[]);
    assert!(warnings(&output) > 0);
}

#[test]
fn adr0047_i10_a_font_id_missing_from_the_management_data_is_missing_font_source() {
    let dir = tempfile::tempdir().unwrap();
    let library = ktav_fonts::Library::open(&dir.path().join("state")).unwrap();
    let text = manifest("Kotoba Gaiji", "");
    let manifest = EditManifest::parse(&text, dir.path()).unwrap();
    let out = dir.path().join("out");
    let error = library.edit_font(&manifest, &out).unwrap_err();
    assert_eq!(error.code, "missing_font_source");
    assert!(!out.exists());
    assert_eq!(
        library.edit_preflight(&manifest).unwrap_err().code,
        "missing_font_source"
    );
}

// ---------------------------------------------------------------------------
// I8: names and the license

#[test]
fn adr0047_i8_i10_a_family_with_a_reserved_font_name_is_edit_preflight_failed() {
    let source = ttf();
    let run = try_edit_with(&source, &["Kotoba"], &manifest("Kotoba Gaiji", ""), &[]);
    assert_eq!(
        run.result.as_ref().unwrap_err().code,
        "edit_preflight_failed"
    );
    assert!(!run.out().exists());
    let manifest = EditManifest::parse(&manifest("Kotoba Gaiji", ""), Path::new(".")).unwrap();
    let report = with_source(&source, &["Kotoba"], |s| edit::preflight(&manifest, s)).unwrap();
    assert!(!report.allowed);
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == "reserved_font_name")
    );
}

#[test]
fn adr0047_i8_names_avoid_the_reserved_font_names() {
    let source = ttf();
    let run = try_edit_with(&source, &["Fixture"], &manifest("Kotoba Gaiji", ""), &[]);
    let output = fs::read(run.result.unwrap().font).unwrap();
    for (id, value) in names(&output) {
        if [1, 3, 4, 6, 16, 18, 20, 21, 25].contains(&id) {
            assert!(!value.contains("Fixture"), "name {id}: {value}");
        }
    }
    let manifest = EditManifest::parse(&manifest("Kotoba Gaiji", ""), Path::new(".")).unwrap();
    let report = with_source(&source, &["Fixture"], |s| edit::preflight(&manifest, s)).unwrap();
    assert!(report.allowed, "{:?}", report.issues);
}

#[test]
fn adr0047_i10_an_unverified_license_is_edit_preflight_failed() {
    let source = ttf();
    let mut info = info(&source);
    info.license_kind = None;
    let documents = [SourceDocument {
        path: &info.licenses[0].path,
        bytes: LICENSE,
    }];
    let dir = tempfile::tempdir().unwrap();
    let manifest = EditManifest::parse(&manifest("Kotoba Gaiji", ""), dir.path()).unwrap();
    let out = dir.path().join("out");
    let error = edit::edit(
        &manifest,
        &Source {
            font: &info,
            bytes: &source,
            documents: &documents,
            reserved_font_names: Some(&[]),
        },
        &out,
    )
    .unwrap_err();
    assert_eq!(error.code, "edit_preflight_failed");
    assert!(!out.exists());
}

#[test]
fn adr0047_i8_i9_a_bold_subfamily_keeps_the_style_names() {
    let mut face = Face::truetype();
    face.subfamily = "Bold".into();
    let output = edited(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]);
    let names = names(&output);
    assert_eq!(names[&1], "Kotoba Gaiji");
    assert_eq!(names[&2], "Bold");
    assert_eq!(names[&4], "Kotoba Gaiji Bold");
    assert_eq!(names[&6], "KotobaGaiji-Bold");
    assert!(!names.contains_key(&16) && !names.contains_key(&17));
}

#[test]
fn adr0047_i8_i9_a_light_subfamily_moves_into_the_family() {
    let mut face = Face::truetype();
    face.typographic_subfamily = Some("Light".into());
    let output = edited(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]);
    let names = names(&output);
    assert_eq!(names[&1], "Kotoba Gaiji Light");
    assert_eq!(names[&2], "Regular");
    assert_eq!(names[&4], "Kotoba Gaiji Light");
    assert_eq!(names[&6], "KotobaGaiji-Light");
    assert_eq!(names[&16], "Kotoba Gaiji");
    assert_eq!(names[&17], "Light");
}

#[test]
fn adr0047_i8_i9_a_light_italic_subfamily_keeps_italic_in_name_2() {
    let mut face = Face::truetype();
    face.subfamily = "Italic".into();
    face.typographic_subfamily = Some("Light Italic".into());
    let output = edited(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]);
    let names = names(&output);
    assert_eq!(names[&1], "Kotoba Gaiji Light");
    assert_eq!(names[&2], "Italic");
    assert_eq!(names[&4], "Kotoba Gaiji Light Italic");
    assert_eq!(names[&6], "KotobaGaiji-LightItalic");
    assert_eq!(names[&16], "Kotoba Gaiji");
    assert_eq!(names[&17], "Light Italic");
}

#[test]
fn adr0047_i8_a_postscript_name_outside_ascii_is_hashed() {
    let output = edited(&ttf(), &manifest("言葉 外字", ""), &[]);
    let names = names(&output);
    assert_eq!(
        names[&6],
        format!("Ktav-{}", &sha256("言葉 外字-Regular".as_bytes())[..24])
    );
}

#[test]
fn adr0047_a_version_rewrites_name_5_and_the_font_revision() {
    let text = format!("{HEAD}\n[font]\nfamily = \"Kotoba Gaiji\"\nversion = \"2.500\"\n");
    let output = edited(&ttf(), &text, &[]);
    let names = names(&output);
    assert_eq!(names[&5], "Version 2.500");
    assert_eq!(names[&3], "2.500;KotobaGaiji-Regular");
    let head = table(&output, b"head").unwrap();
    assert_eq!(u32_at(&head, 4), (2.5f64 * 65536.0) as u32);
}

// ---------------------------------------------------------------------------
// I7: GSUB, GPOS and GDEF

#[test]
fn adr0047_i7_i9_alternates_keep_the_source_lookups_and_reach_every_language_system() {
    let source = ttf();
    let text = manifest(
        "Kotoba Gaiji",
        r#"
[[glyph]]
name = "h.alt"
svg = "square.svg"

[[alternate]]
glyph = "U+0048"
alternate = "h.alt"
feature = "ss01"
"#,
    );
    let output = edited(&source, &text, &[("square.svg", square())]);
    assert_eq!(table(&output, b"GPOS"), table(&source, b"GPOS"));
    assert_eq!(table(&output, b"GDEF"), table(&source, b"GDEF"));
    // The source lookups keep their numbers and rules.
    for (text, features) in [
        ("A", "+ss01"),
        ("FG", "+liga"),
        ("BC", "+calt"),
        ("ABCFG", "-liga,-calt"),
    ] {
        assert_eq!(
            shape(&output, text, features, None),
            shape(&source, text, features, None),
            "{text} {features}"
        );
    }
    let gsub = FontRef::new(&output).unwrap().gsub().unwrap();
    let kinds: Vec<u16> = lookups(&gsub)
        .iter()
        .map(|lookup| sofel_reader::sofel::gsub::effective_type(lookup))
        .collect();
    assert_eq!(kinds, [1, 4, 6, 1, 3, 1]);
    // ss01 adds lookup 5 after lookup 0, and every language system has
    // ss01 and aalt.
    let features = features(&gsub);
    let h = GLYPHS;
    assert_eq!(shape(&output, "H", "+ss01", None), [u32::from(h)]);
    assert_eq!(shape(&output, "A", "+ss01", None), [u32::from(A_SS01)]);
    for (script, language, indices) in language_systems(&gsub) {
        let tags: BTreeMap<[u8; 4], Vec<u16>> = indices
            .iter()
            .map(|&index| features[usize::from(index)].clone())
            .collect();
        let expected_ss01: Vec<u16> = if language.is_some() {
            vec![5]
        } else {
            vec![0, 5]
        };
        assert_eq!(
            tags.get(b"ss01"),
            Some(&expected_ss01),
            "{script:?} {language:?}"
        );
        assert_eq!(tags.get(b"aalt"), Some(&vec![4]), "{script:?} {language:?}");
    }
    assert_eq!(shape(&output, "H", "+ss01", Some("latn")), [u32::from(h)]);
}

fn edit_record(run: &Run) -> serde_json::Value {
    let edit = run.result.as_ref().unwrap();
    serde_json::from_slice(&fs::read(&edit.record).unwrap()).unwrap()
}

#[test]
fn adr0047_i7_i9_alternates_drop_the_ss01_feature_params_and_record_ss01() {
    let mut face = Face::truetype();
    face.gsub = Some(gsub(&Gsub {
        params: true,
        ..Gsub::default()
    }));
    let source = face.bytes();
    let text = manifest(
        "Kotoba Gaiji",
        "[[alternate]]\nglyph = \"U+0048\"\nalternate = \"gid:12\"\nfeature = \"ss02\"\n",
    );
    let run = try_edit(&source, &text, &[]);
    let record = edit_record(&run);
    assert_eq!(
        record["dropped_feature_params"],
        serde_json::json!(["ss01"])
    );
    let output = fs::read(&run.result.as_ref().unwrap().font).unwrap();
    checked(&source, &output);
    let gsub = table(&output, b"GSUB").unwrap();
    let list = usize::from(u16_at(&gsub, 6));
    for index in 0..usize::from(u16_at(&gsub, list)) {
        let record = list + 2 + index * 6;
        let feature = list + usize::from(u16_at(&gsub, record + 4));
        assert_eq!(u16_at(&gsub, feature), 0);
    }
    assert_eq!(shape(&output, "A", "+ss01", None), [u32::from(A_SS01)]);
}

#[test]
fn adr0047_i7_alternates_in_a_font_without_gsub_use_dflt_and_latn() {
    let mut face = Face::truetype();
    face.gsub = None;
    let source = face.bytes();
    let text = manifest(
        "Kotoba Gaiji",
        "[[alternate]]\nglyph = \"U+0048\"\nalternate = \"gid:12\"\nfeature = \"salt\"\n",
    );
    let output = edited(&source, &text, &[]);
    let gsub = FontRef::new(&output).unwrap().gsub().unwrap();
    let scripts: Vec<[u8; 4]> = language_systems(&gsub)
        .into_iter()
        .map(|(script, _, _)| script)
        .collect();
    assert_eq!(scripts, [*b"DFLT", *b"latn"]);
    assert_eq!(shape(&output, "H", "+salt", None), [u32::from(A_SS01)]);
    assert_eq!(
        edit_record(&try_edit(&source, &text, &[]))["dropped_feature_params"],
        serde_json::json!([])
    );
}

#[test]
fn adr0047_i10_an_ss01_single_substitution_of_the_glyph_is_alternate_conflict() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[alternate]]\nglyph = \"U+0041\"\nalternate = \"gid:13\"\nfeature = \"ss01\"\n",
    );
    assert_eq!(code(&ttf(), &text, &[]), "alternate_conflict");
}

#[test]
fn adr0047_i10_an_ss01_chained_context_whose_first_input_covers_the_glyph_is_alternate_conflict() {
    let text = manifest(
        "Kotoba Gaiji",
        "[[alternate]]\nglyph = \"U+0042\"\nalternate = \"gid:13\"\nfeature = \"ss01\"\n",
    );
    // Without the chained context in ss01, B is free.
    edited(&ttf(), &text, &[]);
    let mut face = Face::truetype();
    face.gsub = Some(gsub(&Gsub {
        ss01_chain: true,
        ..Gsub::default()
    }));
    assert_eq!(code(&face.bytes(), &text, &[]), "alternate_conflict");
}

#[test]
fn adr0047_i10_an_aalt_that_covers_the_glyph_is_alternate_conflict() {
    let mut face = Face::truetype();
    face.gsub = Some(gsub(&Gsub {
        aalt: true,
        ..Gsub::default()
    }));
    let text = manifest(
        "Kotoba Gaiji",
        "[[alternate]]\nglyph = \"U+845B\"\nalternate = \"gid:12\"\nfeature = \"ss02\"\n",
    );
    assert_eq!(code(&face.bytes(), &text, &[]), "alternate_conflict");
}

#[test]
fn adr0047_i11_a_source_aalt_stays_without_alternates() {
    let mut face = Face::truetype();
    face.gsub = Some(gsub(&Gsub {
        aalt: true,
        ..Gsub::default()
    }));
    let output = edited(&face.bytes(), &manifest("Kotoba Gaiji", ""), &[]);
    assert!(feature_tags(&output).contains(b"aalt"));
}

// ---------------------------------------------------------------------------
// The record

#[test]
fn adr0047_the_record_has_the_manifest_the_source_and_the_digests() {
    let source = ttf();
    let text = manifest(
        "Kotoba Gaiji",
        "[[replace]]\ntarget = \"U+0042\"\nsvg = \"glyphs/square.svg\"\n",
    );
    let run = try_edit(&source, &text, &[("glyphs/square.svg", square())]);
    let edit = run.result.as_ref().unwrap();
    assert_eq!(edit.font, run.out().join("font.ttf"));
    assert_eq!(edit.record, run.out().join("edit.json"));
    let record = edit_record(&run);
    assert_eq!(record["source"]["id"], ID);
    assert_eq!(record["source"]["sha256"], sha256(&source));
    assert_eq!(record["source"]["face"], 0);
    assert_eq!(record["manifest"]["font"]["family"], "Kotoba Gaiji");
    assert_eq!(record["svg"][0]["path"], "glyphs/square.svg");
    assert_eq!(record["svg"][0]["sha256"], sha256(square().as_bytes()));
    assert_eq!(
        record["font_sha256"],
        sha256(&fs::read(&edit.font).unwrap())
    );
    assert_eq!(record["preflight"]["allowed"], true);
    assert_eq!(
        fs::read(
            run.out()
                .join("notices")
                .join(format!("{}.txt", sha256(LICENSE)))
        )
        .unwrap(),
        LICENSE
    );
}

#[test]
fn adr0047_i8_i10_a_reserved_word_in_the_source_subfamily_is_reserved_font_name() {
    let mut face = Face::truetype();
    face.typographic_subfamily = Some("Light".into());
    let run = try_edit_with(
        &face.bytes(),
        &["Light"],
        &manifest("Kotoba Gaiji", ""),
        &[],
    );
    assert_eq!(run.result.as_ref().unwrap_err().code, "reserved_font_name");
    assert!(!run.out().exists());
}
