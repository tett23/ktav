//! ADR 0045: `ktav font build` builds a CFF OpenType font from SVG glyphs
//! and a TOML manifest. The tests read the output with sofel and with the
//! small table readers below.
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::glyphs::{self, Manifest};
use ktav_fonts::probe::{self, ShapeRequest, Target};
use ktav_fonts::tempfile::{self, TempDir};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[path = "support/sofel_reader.rs"]
mod sofel_reader;
use sofel_reader::sofel::{
    self,
    cff::charstring::{Context, PathSink, Work, decode},
};

// ---------------------------------------------------------------------------
// Building

const HEAD: &str = "[font]\nfamily = \"Test\"\nversion = \"1.000\"\n";

fn svg(view_box: &str, body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}">{body}</svg>"#)
}

/// A 100 by 100 view box: with the default metrics one SVG unit is 10 font
/// units, and the bottom edge is the descender -120.
fn svg100(body: &str) -> String {
    svg("0 0 100 100", body)
}

const SQUARE: &str = r#"<path d="M10 10 H90 V90 H10 Z"/>"#;

fn glyph(name: &str, file: &str, extra: &str) -> String {
    format!("[[glyph]]\nname = \"{name}\"\nsvg = \"{file}\"\n{extra}\n")
}

/// Writes the manifest and the SVG files into a new folder and builds into
/// `out` in it. A built font is checked with `sofel_validate` (I12); after an
/// error, `out` and any staging folder are absent (I10).
fn try_build(manifest: &str, files: &[(&str, String)]) -> (TempDir, ktav_fonts::Result<Vec<u8>>) {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::write(dir.path().join("font.toml"), manifest).unwrap();
    let out = dir.path().join("out");
    let result = Manifest::from_path(&dir.path().join("font.toml"))
        .and_then(|manifest| glyphs::build(&manifest, &out))
        .map(|_| fs::read(out.join("font.otf")).unwrap());
    match &result {
        Ok(bytes) => validated(bytes),
        Err(_) => {
            assert!(!out.exists(), "an error left {}", out.display());
            assert_no_staging(dir.path());
        }
    }
    (dir, result)
}

fn assert_no_staging(dir: &Path) {
    let staged: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".ktav"))
        .collect();
    assert!(staged.is_empty(), "staging left: {staged:?}");
}

fn build(manifest: &str, files: &[(&str, String)]) -> Vec<u8> {
    match try_build(manifest, files).1 {
        Ok(bytes) => bytes,
        Err(error) => panic!("{}: {}", error.code, error.message),
    }
}

fn error(manifest: &str, files: &[(&str, String)]) -> ktav_fonts::Error {
    match try_build(manifest, files).1 {
        Ok(_) => panic!("the build succeeded"),
        Err(error) => error,
    }
}

fn code(manifest: &str, files: &[(&str, String)]) -> String {
    error(manifest, files).code
}

/// I12: `sofel_validate` has no finding for a built font.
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
// Reading tables

fn table<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let count = u16_at(bytes, 4) as usize;
    (0..count).find_map(|i| {
        let record = 12 + 16 * i;
        (&bytes[record..record + 4] == tag).then(|| {
            let offset = u32_at(bytes, record + 8) as usize;
            let length = u32_at(bytes, record + 12) as usize;
            &bytes[offset..offset + length]
        })
    })
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn i16_at(data: &[u8], at: usize) -> i16 {
    u16_at(data, at) as i16
}

fn u24_at(data: &[u8], at: usize) -> usize {
    (usize::from(data[at]) << 16) | (usize::from(data[at + 1]) << 8) | usize::from(data[at + 2])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

fn glyph_count(bytes: &[u8]) -> u16 {
    u16_at(table(bytes, b"maxp").unwrap(), 4)
}

/// The advance and the left side bearing of each glyph.
fn hmtx(bytes: &[u8]) -> Vec<(u16, i16)> {
    let data = table(bytes, b"hmtx").unwrap();
    (0..usize::from(glyph_count(bytes)))
        .map(|i| (u16_at(data, 4 * i), i16_at(data, 4 * i + 2)))
        .collect()
}

fn advances(bytes: &[u8]) -> Vec<u16> {
    hmtx(bytes)
        .into_iter()
        .map(|(advance, _)| advance)
        .collect()
}

/// The subtables of `cmap` by (platform, encoding).
fn cmap_subtables(bytes: &[u8]) -> BTreeMap<(u16, u16), &[u8]> {
    let cmap = table(bytes, b"cmap").unwrap();
    (0..usize::from(u16_at(cmap, 2)))
        .map(|i| {
            let record = 4 + 8 * i;
            (
                (u16_at(cmap, record), u16_at(cmap, record + 2)),
                &cmap[u32_at(cmap, record + 4) as usize..],
            )
        })
        .collect()
}

fn format4(data: &[u8]) -> BTreeMap<u32, u16> {
    assert_eq!(u16_at(data, 0), 4);
    let segments = usize::from(u16_at(data, 6) / 2);
    let ends = 14;
    let starts = ends + 2 * segments + 2;
    let deltas = starts + 2 * segments;
    let offsets = deltas + 2 * segments;
    let mut map = BTreeMap::new();
    for segment in 0..segments {
        let end = u16_at(data, ends + 2 * segment);
        let start = u16_at(data, starts + 2 * segment);
        let delta = u16_at(data, deltas + 2 * segment);
        let range = u16_at(data, offsets + 2 * segment);
        for code in start..=end {
            let glyph = if range == 0 {
                code.wrapping_add(delta)
            } else {
                let at = offsets + 2 * segment + usize::from(range) + 2 * usize::from(code - start);
                match u16_at(data, at) {
                    0 => 0,
                    glyph => glyph.wrapping_add(delta),
                }
            };
            if glyph != 0 {
                map.insert(u32::from(code), glyph);
            }
        }
    }
    map
}

fn format12(data: &[u8]) -> BTreeMap<u32, u16> {
    assert_eq!(u16_at(data, 0), 12);
    let groups = u32_at(data, 12) as usize;
    let mut map = BTreeMap::new();
    for group in 0..groups {
        let at = 16 + 12 * group;
        let (start, end, glyph) = (u32_at(data, at), u32_at(data, at + 4), u32_at(data, at + 8));
        for code in start..=end {
            map.insert(code, (glyph + code - start) as u16);
        }
    }
    map
}

/// The format 4 and the format 12 mappings of the output.
fn cmap_maps(bytes: &[u8]) -> (BTreeMap<u32, u16>, BTreeMap<u32, u16>) {
    let subtables = cmap_subtables(bytes);
    (format4(subtables[&(3, 1)]), format12(subtables[&(3, 10)]))
}

fn os2_char_range(bytes: &[u8]) -> (u16, u16) {
    let os2 = table(bytes, b"OS/2").unwrap();
    (u16_at(os2, 64), u16_at(os2, 66))
}

fn head_bounds(bytes: &[u8]) -> [i16; 4] {
    let head = table(bytes, b"head").unwrap();
    std::array::from_fn(|i| i16_at(head, 36 + 2 * i))
}

// ---------------------------------------------------------------------------
// CFF outlines

/// An outline drawn from a charstring, in 16.16 font units.
#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Move((i32, i32)),
    Line((i32, i32)),
    Cubic((i32, i32), (i32, i32), (i32, i32)),
}

#[derive(Default)]
struct Contours {
    contours: Vec<Vec<Seg>>,
    fresh: bool,
}

impl Contours {
    fn begin(&mut self, from: (i32, i32)) {
        if self.fresh {
            self.contours.push(vec![Seg::Move(from)]);
            self.fresh = false;
        }
    }
}

impl PathSink for Contours {
    fn move_to(&mut self) {
        self.fresh = true;
    }

    fn line_to(&mut self, from: (i32, i32), to: (i32, i32)) {
        self.begin(from);
        self.contours.last_mut().unwrap().push(Seg::Line(to));
    }

    fn cubic_to(&mut self, from: (i32, i32), c1: (i32, i32), c2: (i32, i32), to: (i32, i32)) {
        self.begin(from);
        self.contours
            .last_mut()
            .unwrap()
            .push(Seg::Cubic(c1, c2, to));
    }
}

/// The contours of a glyph of the output's `CFF `.
fn contours(bytes: &[u8], glyph: u32) -> Vec<Vec<Seg>> {
    let head = table(bytes, b"head").unwrap();
    let cff = sofel_font::Cff::from_table(
        table(bytes, b"CFF ").unwrap(),
        sofel::cff::Version::Cff,
        u16_at(head, 18),
        None,
    )
    .unwrap();
    let id = sofel::GlyphId(glyph);
    let subfont = cff.subfont(id).unwrap();
    let data = cff.char_strings().ft_element(glyph).unwrap();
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
        random_seed: sofel::cff::ft::low32(private.initial_random_seed.cast_unsigned()),
        scale: 0x10000,
    };
    let mut sink = Contours::default();
    decode(data, &context, &mut Work::default(), &mut sink).unwrap();
    sink.contours
}

fn fixed(value: f64) -> i32 {
    (value * 65536.0).round() as i32
}

fn point(x: f64, y: f64) -> (i32, i32) {
    (fixed(x), fixed(y))
}

/// A rectangle's corners in the order of a closed polygon.
fn rect_contour(points: [(f64, f64); 4]) -> Vec<Seg> {
    let [first, rest @ ..] = points.map(|(x, y)| point(x, y));
    std::iter::once(Seg::Move(first))
        .chain(rest.into_iter().map(Seg::Line))
        .collect()
}

/// The same contour drawn the other way.
fn reversed(contour: &[Seg]) -> Vec<Seg> {
    let ends: Vec<(i32, i32)> = contour
        .iter()
        .map(|seg| match seg {
            Seg::Move(p) | Seg::Line(p) | Seg::Cubic(_, _, p) => *p,
        })
        .collect();
    let mut out = vec![Seg::Move(*ends.last().unwrap())];
    for i in (1..contour.len()).rev() {
        out.push(match &contour[i] {
            Seg::Line(_) => Seg::Line(ends[i - 1]),
            Seg::Cubic(c1, c2, _) => Seg::Cubic(*c2, *c1, ends[i - 1]),
            Seg::Move(_) => unreachable!(),
        });
    }
    out
}

fn close(a: &[Seg], b: &[Seg]) -> bool {
    let near = |p: &(i32, i32), q: &(i32, i32)| (p.0 - q.0).abs() <= 1 && (p.1 - q.1).abs() <= 1;
    a.len() == b.len()
        && a.iter().zip(b).all(|pair| match pair {
            (Seg::Move(p), Seg::Move(q)) | (Seg::Line(p), Seg::Line(q)) => near(p, q),
            (Seg::Cubic(a1, a2, a3), Seg::Cubic(b1, b2, b3)) => {
                near(a1, b1) && near(a2, b2) && near(a3, b3)
            }
            _ => false,
        })
}

/// A contour without a last line back to its start: the decoder draws the
/// line that closes a contour, which the charstring leaves implicit.
fn trimmed(contour: &[Seg]) -> Vec<Seg> {
    let mut out = contour.to_vec();
    if let (Some(Seg::Move(start)), Some(Seg::Line(end))) = (out.first(), out.last())
        && out.len() > 2
        && (start.0 - end.0).abs() <= 1
        && (start.1 - end.1).abs() <= 1
    {
        out.pop();
    }
    out
}

/// Whether each contour equals the expected one, up to its direction.
fn same_contours(actual: &[Vec<Seg>], expected: &[Vec<Seg>]) -> bool {
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(a, e)| {
            let (a, e) = (trimmed(a), trimmed(e));
            close(&a, &e) || close(&reversed(&a), &e)
        })
}

// ---------------------------------------------------------------------------
// COLR and CPAL

#[derive(Debug, PartialEq)]
enum Paint {
    Solid {
        palette: u16,
        alpha: i16,
    },
    Linear {
        stops: Vec<(i16, u16, i16)>,
        points: [i16; 6],
    },
    Radial {
        stops: Vec<(i16, u16, i16)>,
        circles: [i16; 6],
    },
    Transform {
        matrix: [i32; 6],
        paint: Box<Paint>,
    },
}

fn color_line(data: &[u8], at: usize) -> Vec<(i16, u16, i16)> {
    (0..usize::from(u16_at(data, at + 1)))
        .map(|i| {
            let stop = at + 3 + 6 * i;
            (
                i16_at(data, stop),
                u16_at(data, stop + 2),
                i16_at(data, stop + 4),
            )
        })
        .collect()
}

fn paint(data: &[u8], at: usize) -> Paint {
    match data[at] {
        2 => Paint::Solid {
            palette: u16_at(data, at + 1),
            alpha: i16_at(data, at + 3),
        },
        4 => Paint::Linear {
            stops: color_line(data, at + u24_at(data, at + 1)),
            points: std::array::from_fn(|i| i16_at(data, at + 4 + 2 * i)),
        },
        6 => Paint::Radial {
            stops: color_line(data, at + u24_at(data, at + 1)),
            circles: std::array::from_fn(|i| i16_at(data, at + 4 + 2 * i)),
        },
        12 => {
            let affine = at + u24_at(data, at + 4);
            Paint::Transform {
                matrix: std::array::from_fn(|i| u32_at(data, affine + 4 * i) as i32),
                paint: Box::new(paint(data, at + u24_at(data, at + 1))),
            }
        }
        format => panic!("paint format {format}"),
    }
}

/// The layers of each base glyph: the layer glyph and its paint.
fn colr(bytes: &[u8]) -> Option<BTreeMap<u16, Vec<(u16, Paint)>>> {
    let data = table(bytes, b"COLR")?;
    assert_eq!(u16_at(data, 0), 1);
    let bases = u32_at(data, 14) as usize;
    let layers = u32_at(data, 18) as usize;
    let layer_paint = |index: usize| {
        let at = layers + u32_at(data, layers + 4 + 4 * index) as usize;
        assert_eq!(data[at], 10, "a layer is a PaintGlyph");
        (u16_at(data, at + 4), paint(data, at + u24_at(data, at + 1)))
    };
    Some(
        (0..u32_at(data, bases) as usize)
            .map(|i| {
                let record = bases + 4 + 6 * i;
                let at = bases + u32_at(data, record + 2) as usize;
                assert_eq!(data[at], 1, "a base glyph paint is PaintColrLayers");
                let first = u32_at(data, at + 2) as usize;
                (
                    u16_at(data, record),
                    (first..first + usize::from(data[at + 1]))
                        .map(layer_paint)
                        .collect(),
                )
            })
            .collect(),
    )
}

/// The colors of palette 0 as RGBA.
fn cpal(bytes: &[u8]) -> Vec<[u8; 4]> {
    let data = table(bytes, b"CPAL").unwrap();
    let entries = usize::from(u16_at(data, 2));
    let records = u32_at(data, 8) as usize + 4 * usize::from(u16_at(data, 12));
    (0..entries)
        .map(|i| {
            let [b, g, r, a] = data[records + 4 * i..records + 4 * i + 4]
                .try_into()
                .unwrap();
            [r, g, b, a]
        })
        .collect()
}

fn layer_count(bytes: &[u8], glyph: u16) -> usize {
    colr(bytes).map_or(0, |colr| colr.get(&glyph).map_or(0, Vec::len))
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

/// The feature list that enables only `tag` of the three ligature features.
fn only(tag: &str) -> String {
    ["rlig", "liga", "dlig"]
        .map(|t| {
            if t == tag {
                format!("+{t}")
            } else {
                format!("-{t}")
            }
        })
        .join(",")
}

// ---------------------------------------------------------------------------
// I1, I2: cmap and glyph order

#[test]
fn adr0045_i1_i2_one_glyph_with_a_codepoint() {
    let bytes = build(
        &format!("{HEAD}{}", glyph("A", "a.svg", "codepoint = \"U+0041\"")),
        &[("a.svg", svg100(SQUARE))],
    );
    let (four, twelve) = cmap_maps(&bytes);
    assert_eq!(twelve, BTreeMap::from([(0x41, 1)]));
    assert_eq!(four, twelve);
    assert_eq!(glyph_count(&bytes), 2);
    // The generated .notdef is glyph 0 with advance 500.
    assert_eq!(advances(&bytes)[0], 500);
}

#[test]
fn adr0045_i1_glyphs_without_codepoints_leave_the_cmap_empty() {
    let bytes = build(
        &format!("{HEAD}{}", glyph("ka", "a.svg", "")),
        &[("a.svg", svg100(SQUARE))],
    );
    let (four, twelve) = cmap_maps(&bytes);
    assert!(four.is_empty() && twelve.is_empty());
    assert_eq!(os2_char_range(&bytes), (0xFFFF, 0xFFFF));
}

#[test]
fn adr0045_i1_u_ffff_is_in_format_4_and_u_10000_only_in_format_12() {
    let bytes = build(
        &format!(
            "{HEAD}{}{}{}",
            glyph("a", "a.svg", "codepoint = \"U+FFFF\""),
            glyph("b", "a.svg", "codepoint = \"U+10000\""),
            glyph("c", "a.svg", "codepoint = \"U+10FFFF\""),
        ),
        &[("a.svg", svg100(SQUARE))],
    );
    let (four, twelve) = cmap_maps(&bytes);
    assert_eq!(four, BTreeMap::from([(0xFFFF, 1)]));
    assert_eq!(
        twelve,
        BTreeMap::from([(0xFFFF, 1), (0x1_0000, 2), (0x10_FFFF, 3)])
    );
    assert_eq!(os2_char_range(&bytes), (0xFFFF, 0xFFFF));
}

#[test]
fn adr0045_i1_i12_format_4_keeps_the_smallest_codepoints_that_fit() {
    let manifest: String = std::iter::once(HEAD.to_owned())
        .chain((0..8200u32).map(|i| {
            glyph(
                &format!("g{i}"),
                "empty.svg",
                &format!("codepoint = \"U+{:04X}\"", 0x20 + 2 * i),
            )
        }))
        .collect();
    let bytes = build(&manifest, &[("empty.svg", svg100(""))]);
    let (four, twelve) = cmap_maps(&bytes);
    assert_eq!(twelve.len(), 8200);
    for (i, code) in (0..8200u32).map(|i| (i, 0x20 + 2 * i)) {
        assert_eq!(twelve[&code], i as u16 + 1);
    }
    assert!(!four.is_empty() && four.len() < 8200);
    // Format 4 is a prefix of the codepoints, and agrees with format 12.
    let prefix: BTreeMap<u32, u16> = twelve
        .iter()
        .take(four.len())
        .map(|(code, glyph)| (*code, *glyph))
        .collect();
    assert_eq!(four, prefix);
    // One more codepoint would not fit: each takes one 8-byte segment.
    let subtables = cmap_subtables(&bytes);
    let length = usize::from(u16_at(subtables[&(3, 1)], 2));
    assert!(length + 8 > 65535, "format 4 is {length} bytes");
}

#[test]
fn adr0045_i2_notdef_from_the_manifest_is_glyph_0_and_the_others_follow() {
    let bytes = build(
        &format!(
            "{HEAD}{}{}{}{}",
            glyph("a", "a.svg", "advance = 101"),
            glyph("b", "a.svg", "advance = 102"),
            glyph(".notdef", "a.svg", "advance = 100"),
            glyph("c", "a.svg", "advance = 103"),
        ),
        &[("a.svg", svg100(SQUARE))],
    );
    assert_eq!(advances(&bytes), [100, 101, 102, 103]);
}

#[test]
fn adr0045_i2_i12_only_notdef_without_glyphs() {
    let bytes = build(HEAD, &[]);
    assert_eq!(glyph_count(&bytes), 1);
    assert!(table(&bytes, b"GSUB").is_none());
    assert!(table(&bytes, b"COLR").is_none());
}

#[test]
fn adr0045_i2_i12_generated_notdef_at_1000_units() {
    let bytes = build(HEAD, &[]);
    assert_eq!(hmtx(&bytes)[0], (500, 50));
    let expected = [
        rect_contour([(50., -120.), (450., -120.), (450., 880.), (50., 880.)]),
        rect_contour([(100., -70.), (100., 830.), (400., 830.), (400., -70.)]),
    ];
    let actual = contours(&bytes, 0);
    assert!(same_contours(&actual, &expected), "{actual:?}");
    assert_eq!(head_bounds(&bytes), [50, -120, 450, 880]);
}

#[test]
fn adr0045_i2_i12_generated_notdef_at_16_units() {
    let bytes = build(
        "[font]\nfamily = \"Test\"\nversion = \"1.000\"\nunits_per_em = 16\n",
        &[],
    );
    assert_eq!(hmtx(&bytes)[0], (8, 1));
    let expected = [
        rect_contour([(1., -2.), (7., -2.), (7., 14.), (1., 14.)]),
        rect_contour([(2., -1.), (2., 13.), (6., 13.), (6., -1.)]),
    ];
    let actual = contours(&bytes, 0);
    assert!(same_contours(&actual, &expected), "{actual:?}");
}

#[test]
fn adr0045_i2_i12_generated_notdef_without_room_for_the_inner_contour() {
    let bytes = build(
        "[font]\nfamily = \"Test\"\nversion = \"1.000\"\nascender = 60\ndescender = 0\n",
        &[],
    );
    let expected = [rect_contour([
        (50., 0.),
        (450., 0.),
        (450., 60.),
        (50., 60.),
    ])];
    let actual = contours(&bytes, 0);
    assert!(same_contours(&actual, &expected), "{actual:?}");
}

#[test]
fn adr0045_i2_63_character_names_are_accepted() {
    let name = "a".repeat(63);
    let bytes = build(
        &format!("{HEAD}{}", glyph(&name, "a.svg", "")),
        &[("a.svg", svg100(SQUARE))],
    );
    assert_eq!(glyph_count(&bytes), 2);
}

#[test]
fn adr0045_i2_65535_glyphs_with_layers_are_accepted() {
    // .notdef, 65531 empty glyphs, and glyph 65532 with two layers.
    let manifest: String = std::iter::once(HEAD.to_owned())
        .chain((0..65531u32).map(|i| glyph(&format!("g{i}"), "empty.svg", "")))
        .chain(std::iter::once(glyph("c", "two.svg", "")))
        .collect();
    let bytes = build(
        &manifest,
        &[
            ("empty.svg", svg100("")),
            ("two.svg", svg100(&two_colors("red", "blue"))),
        ],
    );
    assert_eq!(glyph_count(&bytes), 65535);
    assert_eq!(layer_count(&bytes, 65532), 2);
}

#[test]
fn adr0045_i10_65536_glyphs_are_too_many() {
    let manifest: String = std::iter::once(HEAD.to_owned())
        .chain((0..65535u32).map(|i| glyph(&format!("g{i}"), "empty.svg", "")))
        .collect();
    assert_eq!(
        code(&manifest, &[("empty.svg", svg100(""))]),
        "too_many_glyphs"
    );
}

// ---------------------------------------------------------------------------
// I3: outlines

/// Maps the segments of every shape that sofel-svg returns with the
/// conversion of the 100 by 100 view box, quadratic curves as cubic ones.
fn expected_contours(document: &str) -> Vec<Vec<Seg>> {
    use sofel_svg::file::{self, Segment};
    let parsed = file::parse(document.as_bytes()).unwrap();
    let map = |p: file::Point| point(p.x * 10.0, -120.0 + (100.0 - p.y) * 10.0);
    let unmapped = |p: file::Point| (p.x * 10.0, -120.0 + (100.0 - p.y) * 10.0);
    let mut out: Vec<Vec<Seg>> = Vec::new();
    for shape in &parsed.shapes {
        let mut start: Option<(f64, f64)> = None;
        let mut current = (0.0, 0.0);
        let mut closed = false;
        for segment in &shape.segments {
            if closed && !matches!(segment, Segment::Move(_) | Segment::Close) {
                out.push(vec![Seg::Move(point(start.unwrap().0, start.unwrap().1))]);
                current = start.unwrap();
            }
            closed = false;
            match *segment {
                Segment::Move(p) => {
                    start = Some(unmapped(p));
                    current = unmapped(p);
                    out.push(vec![Seg::Move(map(p))]);
                }
                Segment::Line(p) => {
                    current = unmapped(p);
                    out.last_mut().unwrap().push(Seg::Line(map(p)));
                }
                Segment::Quad(c, p) => {
                    let (c, end) = (unmapped(c), unmapped(p));
                    let third = |from: (f64, f64)| {
                        point(
                            from.0 + (c.0 - from.0) * (2.0 / 3.0),
                            from.1 + (c.1 - from.1) * (2.0 / 3.0),
                        )
                    };
                    out.last_mut()
                        .unwrap()
                        .push(Seg::Cubic(third(current), third(end), map(p)));
                    current = end;
                }
                Segment::Cubic(c1, c2, p) => {
                    current = unmapped(p);
                    out.last_mut()
                        .unwrap()
                        .push(Seg::Cubic(map(c1), map(c2), map(p)));
                }
                Segment::Close => closed = true,
            }
        }
    }
    out.retain(|contour| contour.len() > 1);
    out
}

#[test]
fn adr0045_i3_outline_points_follow_the_conversion() {
    let body = r##"
        <defs><path id="tri" d="M0 0 L10 0 L5 8 Z"/></defs>
        <path d="M10 90 L40 90 Q45 70 40 50 C30 40 20 40 10 50 Z"/>
        <path d="M60 90 A15 15 0 0 0 90 90 Z"/>
        <g transform="translate(5 5)"><g transform="rotate(10) scale(0.5)">
            <rect x="20" y="20" width="30" height="20"/></g></g>
        <use href="#tri" x="50" y="10"/>
        <ellipse cx="25" cy="20" rx="8" ry="5"/>
        <polygon points="70,30 90,30 80,45"/>
    "##;
    let document = svg100(body);
    let bytes = build(
        &format!("{HEAD}{}", glyph("g", "g.svg", "")),
        &[("g.svg", document.clone())],
    );
    let actual = contours(&bytes, 1);
    let expected = expected_contours(&document);
    assert!(
        same_contours(&actual, &expected),
        "actual {actual:#?}\nexpected {expected:#?}"
    );
}

#[test]
fn adr0045_i3_accepts_ignored_attributes_and_converts_by_the_view_box() {
    let document = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="300" height="20" preserveAspectRatio="none" viewBox="0 0 100 100"><sodipodi:namedview id="n"/><g inkscape:label="Layer"><path stroke="none" stroke-width="3" d="M10 10 H90 V90 H10 Z"/><rect display="none" x="0" y="0" width="5" height="5"/></g></svg>"#,
    );
    let bytes = build(
        &format!("{HEAD}{}", glyph("g", "g.svg", "")),
        &[("g.svg", document)],
    );
    let expected = [rect_contour([
        (100., -20.),
        (900., -20.),
        (900., 780.),
        (100., 780.),
    ])];
    let actual = contours(&bytes, 1);
    assert!(same_contours(&actual, &expected), "{actual:?}");
    assert_eq!(advances(&bytes)[1], 1000);
}

/// A 1000 by 1000 view box: one SVG unit is one font unit, and y 1000 is
/// the descender -120.
fn svg1000(body: &str) -> String {
    svg("0 0 1000 1000", body)
}

#[test]
fn adr0045_i3_i12_points_at_the_ends_of_the_range() {
    let bytes = build(
        &format!(
            "{HEAD}{}{}",
            glyph("low", "low.svg", ""),
            glyph("high", "high.svg", ""),
        ),
        &[
            (
                "low.svg",
                svg1000(r#"<path d="M-32768 500 L-32768 490 L-1 490 Z"/>"#),
            ),
            (
                "high.svg",
                svg1000(r#"<path d="M0 500 L32767 500 L32767 490 Z"/>"#),
            ),
        ],
    );
    assert_eq!(hmtx(&bytes)[1].1, -32768);
    assert_eq!(head_bounds(&bytes)[2], 32767);
}

#[test]
fn adr0045_i10_points_and_deltas_out_of_range() {
    for body in [
        r#"<path d="M0 500 L32768 500 L32768 490 Z"/>"#,
        r#"<path d="M-1 500 L32767 500 L32767 490 Z"/>"#,
    ] {
        assert_eq!(
            code(
                &format!("{HEAD}{}", glyph("g", "g.svg", "")),
                &[("g.svg", svg1000(body))]
            ),
            "coordinate_out_of_range",
            "{body}"
        );
    }
}

// ---------------------------------------------------------------------------
// I4: advances

#[test]
fn adr0045_i4_advances_from_the_manifest_and_from_the_view_box() {
    let bytes = build(
        &format!(
            "{HEAD}{}{}{}",
            glyph("given", "a.svg", "advance = 321"),
            glyph("half", "half.svg", ""),
            glyph("max", "a.svg", "advance = 32767"),
        ),
        &[
            ("a.svg", svg100(SQUARE)),
            (
                "half.svg",
                svg(
                    "0 0 50 100",
                    r#"<rect x="10" y="10" width="20" height="20"/>"#,
                ),
            ),
        ],
    );
    assert_eq!(&advances(&bytes)[1..], [321, 500, 32767]);
}

#[test]
fn adr0045_i4_i12_the_rounded_box_gives_the_side_bearing() {
    let bytes = build(
        &format!("{HEAD}{}", glyph("g", "g.svg", "")),
        &[(
            "g.svg",
            svg1000(r#"<path d="M0.2 500.5 L9.8 500.5 L9.8 490.5 L0.2 490.5 Z"/>"#),
        )],
    );
    assert_eq!(hmtx(&bytes)[1], (1000, 0));
}

#[test]
fn adr0045_i12_right_side_bearing_at_the_end_of_the_range() {
    let bytes = build(
        &format!("{HEAD}{}", glyph("g", "g.svg", "advance = 32767")),
        &[("g.svg", svg1000(r#"<path d="M-10 500 L0 500 L0 490 Z"/>"#))],
    );
    // The box is -10 to 0, so the right side bearing is 32767 - 0.
    assert_eq!(hmtx(&bytes)[1], (32767, -10));
    let x_max = contours(&bytes, 1)
        .iter()
        .flatten()
        .map(|seg| match seg {
            Seg::Move(p) | Seg::Line(p) | Seg::Cubic(_, _, p) => p.0,
        })
        .max();
    assert_eq!(x_max, Some(0));
}

#[test]
fn adr0045_i10_right_side_bearing_out_of_range() {
    assert_eq!(
        code(
            &format!("{HEAD}{}", glyph("g", "g.svg", "advance = 32767")),
            &[(
                "g.svg",
                svg1000(r#"<path d="M-10 500 L-2 500 L-2 490 Z"/>"#)
            )],
        ),
        "coordinate_out_of_range"
    );
}

// ---------------------------------------------------------------------------
// I5: reproducible output

#[test]
fn adr0045_i5_the_same_input_builds_the_same_bytes() {
    let manifest = format!(
        "{HEAD}{}{}{}[[ligature]]\ncomponents = [\"k\", \"a\"]\nglyph = \"ka\"\n",
        glyph("k", "a.svg", "codepoint = \"U+006B\""),
        glyph("a", "c.svg", "codepoint = \"U+0061\""),
        glyph("ka", "a.svg", ""),
    );
    let files = [
        ("a.svg", svg100(SQUARE)),
        ("c.svg", svg100(&two_colors("red", "#00f"))),
    ];
    assert_eq!(build(&manifest, &files), build(&manifest, &files));
}

// ---------------------------------------------------------------------------
// I6, I7: ligatures

fn ligature(components: &[&str], glyph: &str, feature: &str) -> String {
    let components: Vec<String> = components.iter().map(|c| format!("\"{c}\"")).collect();
    format!(
        "[[ligature]]\ncomponents = [{}]\nglyph = \"{glyph}\"\nfeature = \"{feature}\"\n",
        components.join(", ")
    )
}

fn ligature_font() -> Vec<u8> {
    let manifest = format!(
        "{HEAD}{}{}{}{}{}{}{}{}{}{}",
        glyph("k", "a.svg", "codepoint = \"U+006B\""),
        glyph("y", "a.svg", "codepoint = \"U+0079\""),
        glyph("a", "a.svg", "codepoint = \"U+0061\""),
        glyph("ky", "a.svg", ""),
        glyph("kya", "a.svg", ""),
        glyph("ka", "a.svg", ""),
        ligature(&["k", "y"], "ky", "liga"),
        ligature(&["k", "y", "a"], "kya", "liga"),
        ligature(&["k", "a"], "ka", "dlig"),
        ligature(&["y", "a"], "ka", "rlig"),
    );
    build(&manifest, &[("a.svg", svg100(SQUARE))])
}

#[test]
fn adr0045_i6_each_ligature_applies_with_only_its_feature() {
    let bytes = ligature_font();
    let (k, y, a, ky, kya, ka) = (1, 2, 3, 4, 5, 6);
    assert_eq!(shape(&bytes, "ky", &only("liga")), [ky]);
    assert_eq!(shape(&bytes, "kya", &only("liga")), [kya]);
    assert_eq!(shape(&bytes, "ka", &only("dlig")), [ka]);
    assert_eq!(shape(&bytes, "ya", &only("rlig")), [ka]);
    // Only liga: the dlig and rlig ligatures do not apply.
    assert_eq!(shape(&bytes, "ka", &only("liga")), [k, a]);
    assert_eq!(shape(&bytes, "ya", &only("liga")), [y, a]);
    assert_eq!(shape(&bytes, "ky", &only("dlig")), [k, y]);
}

#[test]
fn adr0045_i6_i7_the_longer_ligature_is_tried_first() {
    let bytes = ligature_font();
    let (k, kya, ky) = (1, 5, 4);
    assert_eq!(shape(&bytes, "kya", &only("liga")), [kya]);
    assert_eq!(shape(&bytes, "ky", &only("liga")), [ky]);
    assert_eq!(shape(&bytes, "k", &only("liga")), [k]);
}

#[test]
fn adr0045_i12_no_gsub_without_ligatures() {
    let bytes = build(
        &format!("{HEAD}{}", glyph("k", "a.svg", "codepoint = \"U+006B\"")),
        &[("a.svg", svg100(SQUARE))],
    );
    assert!(table(&bytes, b"GSUB").is_none());
}

// ---------------------------------------------------------------------------
// I8, I9: color glyphs

fn two_colors(first: &str, second: &str) -> String {
    format!(
        r#"<rect x="10" y="10" width="50" height="50" fill="{first}"/><rect x="40" y="40" width="50" height="50" fill="{second}"/>"#
    )
}

fn one_glyph(body: &str, extra: &str) -> Vec<u8> {
    build(
        &format!("{HEAD}{}", glyph("g", "g.svg", extra)),
        &[("g.svg", svg100(body))],
    )
}

#[test]
fn adr0045_i8_one_color_and_current_color_glyphs_are_not_in_colr() {
    for body in [
        two_colors("red", "#f00"),
        two_colors("currentColor", "currentColor"),
        r#"<rect x="10" y="10" width="0" height="50" fill="red"/><rect x="10" y="10" width="50" height="50"/>"#.to_owned(),
        r#"<linearGradient id="g"><stop offset="0" stop-color="red"/></linearGradient><rect x="10" y="10" width="50" height="50" fill="url(#g)"/>"#.to_owned(),
    ] {
        let bytes = one_glyph(&body, "");
        assert!(table(&bytes, b"COLR").is_none(), "{body}");
        assert!(table(&bytes, b"CPAL").is_none(), "{body}");
    }
    let bytes = one_glyph(&two_colors("red", "blue"), "monochrome = true");
    assert!(table(&bytes, b"COLR").is_none());
}

#[test]
fn adr0045_i8_i12_shapes_with_no_fill_leave_an_empty_glyph() {
    let bytes = one_glyph(
        r#"<rect x="10" y="10" width="50" height="50" fill="none"/>"#,
        "",
    );
    assert!(table(&bytes, b"COLR").is_none());
    assert!(contours(&bytes, 1).is_empty());
    assert_eq!(hmtx(&bytes)[1], (1000, 0));
    // An SVG without shapes is an empty glyph too.
    let bytes = one_glyph("", "");
    assert!(contours(&bytes, 1).is_empty());
    let vmtx = table(&bytes, b"vmtx").unwrap();
    assert_eq!(i16_at(vmtx, 6), 0);
}

#[test]
fn adr0045_i12_only_empty_outlines_give_a_zero_box() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyph(".notdef", "empty.svg", ""),
        glyph("space", "empty.svg", "codepoint = \"U+0020\"")
    );
    let bytes = build(&manifest, &[("empty.svg", svg100(""))]);
    assert_eq!(head_bounds(&bytes), [0; 4]);
}

#[test]
fn adr0045_i9_i12_two_colors_make_two_layers_in_document_order() {
    let bytes = one_glyph(&two_colors("red", "blue"), "");
    let colr = colr(&bytes).unwrap();
    let palette = cpal(&bytes);
    let layers = &colr[&1];
    assert_eq!(layers.len(), 2);
    let colors: Vec<[u8; 4]> = layers
        .iter()
        .map(|(_, paint)| match paint {
            Paint::Solid {
                palette: index,
                alpha,
            } => {
                assert_eq!(*alpha, 0x4000);
                palette[usize::from(*index)]
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(colors, [[255, 0, 0, 255], [0, 0, 255, 255]]);
    // The layer glyphs follow the manifest glyphs, with the base advance.
    assert_eq!(layers[0].0, 2);
    assert_eq!(layers[1].0, 3);
    assert_eq!(advances(&bytes), [500, 1000, 1000, 1000]);
}

#[test]
fn adr0045_i2_i9_layer_glyphs_follow_in_manifest_order() {
    let manifest = format!(
        "{HEAD}{}{}",
        glyph("b", "b.svg", "advance = 600"),
        glyph("a", "a.svg", "advance = 700")
    );
    let bytes = build(
        &manifest,
        &[
            ("b.svg", svg100(&two_colors("red", "blue"))),
            (
                "a.svg",
                svg100(
                    r#"<rect x="10" y="10" width="50" height="50" fill="red" fill-opacity="0.5"/>"#,
                ),
            ),
        ],
    );
    let colr = colr(&bytes).unwrap();
    assert_eq!(colr[&1].iter().map(|(g, _)| *g).collect::<Vec<_>>(), [3, 4]);
    assert_eq!(colr[&2].iter().map(|(g, _)| *g).collect::<Vec<_>>(), [5]);
    assert_eq!(advances(&bytes), [500, 600, 700, 600, 600, 700]);
}

#[test]
fn adr0045_i8_i9_i12_a_translucent_color_is_a_one_layer_color_glyph() {
    let bytes = one_glyph(
        r#"<rect x="10" y="10" width="50" height="50" fill="red" fill-opacity="0.5"/>"#,
        "",
    );
    assert_eq!(
        colr(&bytes).unwrap()[&1][0].1,
        Paint::Solid {
            palette: 0,
            alpha: 0x2000
        }
    );
}

#[test]
fn adr0045_i9_degenerate_and_hidden_shapes_are_dropped() {
    let bytes = one_glyph(
        &format!(
            r#"{}<ellipse cx="50" cy="50" rx="0" ry="10" fill="green"/><polygon points="0,0 10,10 20,20" fill="green"/><rect display="none" x="0" y="0" width="9" height="9" fill="green"/><linearGradient id="e"/><rect x="0" y="0" width="9" height="9" fill="url(#e)"/>"#,
            two_colors("red", "blue")
        ),
        "",
    );
    assert_eq!(layer_count(&bytes, 1), 2);
}

#[test]
fn adr0045_i9_i12_layer_limits() {
    let shapes = |count: usize| -> String {
        (0..count)
            .map(|i| {
                format!(
                    r#"<rect x="{}" y="10" width="1" height="1" fill="rgb({},{},0)"/>"#,
                    i % 90,
                    i % 256,
                    i / 256
                )
            })
            .collect()
    };
    let bytes = one_glyph(&shapes(255), "");
    assert_eq!(layer_count(&bytes, 1), 255);
    assert_eq!(
        code(
            &format!("{HEAD}{}", glyph("g", "g.svg", "")),
            &[("g.svg", svg100(&shapes(256)))]
        ),
        "too_many_layers"
    );
    // Layer names fit 63 characters.
    for (length, layers, expected) in [
        (56, 10, None),
        (57, 2, Some("invalid_manifest")),
        (55, 11, None),
        (56, 11, Some("invalid_manifest")),
    ] {
        let (_, result) = try_build(
            &format!("{HEAD}{}", glyph(&"n".repeat(length), "g.svg", "")),
            &[("g.svg", svg100(&shapes(layers)))],
        );
        assert_eq!(
            result.as_ref().err().map(|error| error.code.as_str()),
            expected,
            "{length} {layers}"
        );
        if let Ok(bytes) = result {
            assert_eq!(layer_count(&bytes, 1), layers);
        }
    }
}

fn gradient_paint(body: &str) -> (Vec<u8>, Paint) {
    let bytes = one_glyph(body, "");
    let mut colr = colr(&bytes).unwrap();
    let (_, paint) = colr.remove(&1).unwrap().remove(0);
    (bytes, paint)
}

#[test]
fn adr0045_i9_i12_current_color_stops_carry_both_opacities() {
    let (bytes, paint) = gradient_paint(
        r#"<linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="currentColor" stop-opacity="0.5"/><stop offset="1" stop-color="currentColor"/></linearGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)" fill-opacity="0.5"/>"#,
    );
    let Paint::Linear { stops, .. } = paint else {
        panic!("{paint:?}")
    };
    assert_eq!(stops, [(0, 0xFFFF, 0x1000), (0x4000, 0xFFFF, 0x2000)]);
    // Only currentColor: one opaque black.
    assert_eq!(cpal(&bytes), [[0, 0, 0, 255]]);
}

#[test]
fn adr0045_i9_i12_linear_gradient_points_and_stop_colors() {
    let (bytes, paint) = gradient_paint(
        r#"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="10" y1="50" x2="90" y2="50" spreadMethod="reflect"><stop offset="0.5" stop-color="red" stop-opacity="0.5"/><stop offset="0.2" stop-color="blue"/></linearGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"#,
    );
    let Paint::Linear { stops, points } = paint else {
        panic!("{paint:?}")
    };
    // p0 (10, 50), p1 (90, 50), p2 (10, 50) + (0, 80) in SVG units.
    assert_eq!(points, [100, 380, 900, 380, 100, -420]);
    assert_eq!(stops, [(0x2000, 0, 0x4000), (0x2000, 1, 0x4000)]);
    assert_eq!(cpal(&bytes), [[255, 0, 0, 128], [0, 0, 255, 255]]);
}

#[test]
fn adr0045_i9_i12_radial_gradient_focus_moves_onto_the_circle() {
    let (_, paint) = gradient_paint(
        r#"<radialGradient id="g" gradientUnits="userSpaceOnUse" cx="50" cy="50" r="10" fx="80" fy="50"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"#,
    );
    let Paint::Radial { circles, .. } = paint else {
        panic!("{paint:?}")
    };
    assert_eq!(circles, [600, 380, 0, 500, 380, 100]);
}

#[test]
fn adr0045_i9_i12_a_stretched_radial_gradient_is_wrapped_in_a_transform() {
    let (_, paint) = gradient_paint(
        r#"<radialGradient id="g" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="10" gradientTransform="translate(50 50) scale(4 1)"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient><rect x="10" y="10" width="80" height="80" fill="url(#g)"/>"#,
    );
    let Paint::Transform { matrix, paint } = paint else {
        panic!("{paint:?}")
    };
    // M's linear part is diag(40, -10): k = 20.
    assert_eq!(matrix, [0x2_0000, 0, 0, -0x8000, 500 << 16, 380 << 16]);
    let Paint::Radial { circles, .. } = *paint else {
        panic!()
    };
    assert_eq!(circles, [0, 0, 0, 0, 0, 200]);
}

// ---------------------------------------------------------------------------
// I10, I11: errors

#[test]
fn adr0045_i10_manifest_errors() {
    let square = || vec![("a.svg", svg100(SQUARE))];
    let cases: Vec<(String, &str)> = vec![
        ("[font\n".into(), "invalid_manifest"),
        (format!("{HEAD}colour = 1\n"), "invalid_manifest"),
        ("[font]\nversion = \"1.000\"\n".into(), "invalid_manifest"),
        (
            format!("{HEAD}{}", glyph("a", "a.svg", "unknown = 1")),
            "invalid_manifest",
        ),
        (
            "[font]\nfamily = \"\"\nversion = \"1.000\"\n".into(),
            "invalid_manifest",
        ),
        (
            format!(
                "[font]\nfamily = \"{}\"\nversion = \"1.000\"\n",
                "f".repeat(256)
            ),
            "invalid_manifest",
        ),
        (format!("{HEAD}copyright = \"\"\n"), "invalid_manifest"),
        (
            format!("{HEAD}copyright = \"{}\"\n", "c".repeat(8192)),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}license_url = \"ftp://x\"\n"),
            "invalid_manifest",
        ),
        (
            "[font]\nfamily = \"T\"\nversion = \"32768.0\"\n".into(),
            "invalid_manifest",
        ),
        (
            "[font]\nfamily = \"T\"\nversion = \"1.000000\"\n".into(),
            "invalid_manifest",
        ),
        (format!("{HEAD}units_per_em = 15\n"), "invalid_manifest"),
        (format!("{HEAD}units_per_em = 16385\n"), "invalid_manifest"),
        (
            format!("{HEAD}units_per_em = 1000\nascender = 2000\n"),
            "invalid_manifest",
        ),
        (
            format!(
                "{HEAD}{}",
                glyph(".notdef", "a.svg", "codepoint = \"U+0041\"")
            ),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph("a", "a.svg", "codepoint = \"U+110000\"")),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph("a", "a.svg", "codepoint = \"U+D800\"")),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph("a", "a.svg", "codepoint = \"U+041\"")),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph("a", "a.svg", "codepoint = \"U+0000041\"")),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph("a", "a.svg", "advance = 32768")),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph(&"a".repeat(64), "a.svg", "")),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph("1a", "a.svg", "")),
            "invalid_manifest",
        ),
        (
            format!("{HEAD}{}", glyph("a-b", "a.svg", "")),
            "invalid_manifest",
        ),
        (
            format!(
                "{HEAD}{}{}",
                glyph("a", "a.svg", ""),
                glyph("a", "a.svg", "")
            ),
            "duplicate_glyph_name",
        ),
        (
            format!(
                "{HEAD}{}{}",
                glyph("a", "a.svg", "codepoint = \"U+0041\""),
                glyph("b", "a.svg", "codepoint = \"U+0041\"")
            ),
            "duplicate_codepoint",
        ),
        (
            format!(
                "{HEAD}{}{}",
                glyph("a", "a.svg", ""),
                ligature(&["a"], "a", "liga")
            ),
            "invalid_manifest",
        ),
        (
            format!(
                "{HEAD}{}{}",
                glyph("a", "a.svg", ""),
                ligature(&["a", "b"], "a", "liga")
            ),
            "unknown_glyph",
        ),
        (
            format!(
                "{HEAD}{}{}{}",
                glyph("a", "a.svg", ""),
                ligature(&["a", "a"], "a", "liga"),
                ligature(&["a", "a"], "a", "liga")
            ),
            "duplicate_ligature",
        ),
        (
            format!(
                "{HEAD}{}{}{}",
                glyph("a", "a.svg", ""),
                ligature(&["a", "a"], "a", "liga"),
                ligature(&["a", "a"], "a", "dlig")
            ),
            "duplicate_ligature",
        ),
        (
            format!(
                "{HEAD}{}{}",
                glyph("a", "a.svg", ""),
                ligature(&["a", "a"], "a", "calt")
            ),
            "invalid_manifest",
        ),
    ];
    for (manifest, expected) in cases {
        assert_eq!(code(&manifest, &square()), expected, "{manifest}");
    }
}

#[test]
fn adr0045_i12_boundary_manifests_are_accepted() {
    for head in [
        format!(
            "[font]\nfamily = \"{}\"\nversion = \"1.000\"\n",
            "f".repeat(255)
        ),
        format!("{HEAD}copyright = \"{}\"\n", "c".repeat(8191)),
        "[font]\nfamily = \"T\"\nversion = \"32767.0\"\n".to_owned(),
        format!("{HEAD}units_per_em = 16\n"),
        format!("{HEAD}units_per_em = 16384\n"),
        format!(
            "{HEAD}copyright = \"C\"\nlicense = \"L\"\nlicense_url = \"https://example.com\"\n"
        ),
    ] {
        build(
            &format!("{head}{}", glyph("a", "a.svg", "codepoint = \"U+0041\"")),
            &[("a.svg", svg100(SQUARE))],
        );
    }
}

#[test]
fn adr0045_i10_svg_errors() {
    let manifest = format!("{HEAD}{}", glyph("g", "g.svg", ""));
    assert_eq!(code(&manifest, &[]), "svg_unreadable");
    assert_eq!(
        code(&manifest, &[("g.svg", "<svg".into())]),
        "svg_unreadable"
    );
    assert_eq!(
        code(&manifest, &[("g.svg", svg("0 0 0 100", SQUARE))]),
        "svg_unreadable"
    );
    assert_eq!(
        code(
            &manifest,
            &[(
                "g.svg",
                r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.into()
            )]
        ),
        "svg_unreadable"
    );
}

#[test]
fn adr0045_i10_destination_exists() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.svg"), svg100(SQUARE)).unwrap();
    fs::write(
        dir.path().join("font.toml"),
        format!("{HEAD}{}", glyph("a", "a.svg", "")),
    )
    .unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let manifest = Manifest::from_path(&dir.path().join("font.toml")).unwrap();
    let error = glyphs::build(&manifest, &out).unwrap_err();
    assert_eq!(error.code, "destination_exists");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    assert_no_staging(dir.path());
}

#[test]
fn adr0045_i10_i11_unsupported_svg_names_the_file_and_the_name() {
    let manifest = format!("{HEAD}{}", glyph("g", "g.svg", ""));
    let gradient = |attributes: &str| {
        format!(
            r##"<linearGradient id="a"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><radialGradient id="g" {attributes}><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient><rect x="10" y="10" width="50" height="50" fill="url(#g)"/>"##
        )
    };
    let cases = [
        ("<text>a</text>".to_owned(), "text"),
        ("<clipPath/>".to_owned(), "clipPath"),
        ("<style>path{}</style>".to_owned(), "style"),
        (r#"<svg viewBox="0 0 1 1"/>"#.to_owned(), "svg"),
        ("<a/>".to_owned(), "a"),
        (r#"<path fill-rule="evenodd" d="M10 10 H90 V90 H10 Z"/>"#.to_owned(), "fill-rule"),
        (r##"<path stroke="#000" d="M10 10 H90 V90 H10 Z"/>"##.to_owned(), "stroke"),
        (r#"<path opacity="0.5" d="M10 10 H90 V90 H10 Z"/>"#.to_owned(), "opacity"),
        (r#"<path fill-opacity="1.5" d="M10 10 H90 V90 H10 Z"/>"#.to_owned(), "fill-opacity"),
        (r#"<path xlink:title="t" xmlns:xlink="http://www.w3.org/1999/xlink" d="M10 10 H90 V90 H10 Z"/>"#.to_owned(), "title"),
        (gradient(r##"href="#a""##), "href"),
        (gradient(r#"fr="1""#), "fr"),
        (gradient(r#"gradientTransform="scale(0)""#), "radialGradient"),
        (
            r#"<path d="M10 10 H90 V90 H10 Z M10 10 V90 H90 V10 Z"/>"#.to_owned(),
            "path",
        ),
    ];
    for (body, name) in cases {
        let error = error(&manifest, &[("g.svg", svg100(&body))]);
        assert_eq!(error.code, "svg_unsupported", "{body}");
        assert!(
            error.message.contains("g.svg") && error.message.contains(name),
            "{body}: {}",
            error.message
        );
    }
}

// ---------------------------------------------------------------------------
// I13: the merged outline covers the union of the shapes

/// Flattens contours to closed polygons in font units.
fn polygons(contours: &[Vec<Seg>]) -> Vec<Vec<(f64, f64)>> {
    let f = |p: (i32, i32)| (f64::from(p.0) / 65536.0, f64::from(p.1) / 65536.0);
    contours
        .iter()
        .map(|contour| {
            let mut points = Vec::new();
            let mut current = (0.0, 0.0);
            for seg in contour {
                match *seg {
                    Seg::Move(p) | Seg::Line(p) => {
                        current = f(p);
                        points.push(current);
                    }
                    Seg::Cubic(c1, c2, p) => {
                        let (p0, p1, p2, p3) = (current, f(c1), f(c2), f(p));
                        for i in 1..=64 {
                            let t = f64::from(i) / 64.0;
                            let u = 1.0 - t;
                            let b = |a: f64, b: f64, c: f64, d: f64| {
                                u * u * u * a
                                    + 3.0 * u * u * t * b
                                    + 3.0 * u * t * t * c
                                    + t * t * t * d
                            };
                            points.push((b(p0.0, p1.0, p2.0, p3.0), b(p0.1, p1.1, p2.1, p3.1)));
                        }
                        current = p3;
                    }
                }
            }
            points
        })
        .collect()
}

fn winding(polygons: &[Vec<(f64, f64)>], (x, y): (f64, f64)) -> i32 {
    let mut winding = 0;
    for polygon in polygons {
        for i in 0..polygon.len() {
            let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
            if (a.1 <= y) != (b.1 <= y) {
                let cross = a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                if cross > x {
                    winding += if b.1 > a.1 { 1 } else { -1 };
                }
            }
        }
    }
    winding
}

/// Pixel-center samples of one em at 256 pixels.
fn samples() -> impl Iterator<Item = (f64, f64)> {
    let size = 1000.0 / 256.0;
    (0..256).flat_map(move |j| {
        (0..256).map(move |i| {
            (
                (f64::from(i) + 0.5) * size,
                -120.0 + (f64::from(j) + 0.5) * size,
            )
        })
    })
}

#[test]
fn adr0045_i3_i13_the_merged_outline_fills_the_union_of_the_shapes() {
    let bodies = [
        // Two overlapping squares drawn in opposite directions.
        r#"<path d="M10 10 H60 V60 H10 Z"/><path d="M40 40 V90 H90 V40 Z"/>"#,
        // Two overlapping squares drawn in the same direction.
        r#"<path d="M10 10 H60 V60 H10 Z"/><path d="M40 40 H90 V90 H40 Z"/>"#,
        // A ring with a hole, under a square drawn the other way.
        r#"<path d="M10 10 H90 V90 H10 Z M30 30 V70 H70 V30 Z"/><path d="M45 45 V55 H55 V45 Z"/><circle cx="50" cy="15" r="10"/>"#,
    ];
    for body in bodies {
        let document = svg100(body);
        let bytes = build(
            &format!("{HEAD}{}", glyph("g", "g.svg", "")),
            &[("g.svg", document.clone())],
        );
        let merged = polygons(&contours(&bytes, 1));
        let parsed = sofel_svg::file::parse(document.as_bytes()).unwrap();
        let shapes: Vec<Vec<Vec<(f64, f64)>>> = parsed
            .shapes
            .iter()
            .map(|shape| polygons(&expected_contours(&svg100(&shape_svg(shape)))))
            .collect();
        for sample in samples() {
            let union = shapes.iter().any(|shape| winding(shape, sample) != 0);
            assert_eq!(winding(&merged, sample) != 0, union, "{body} at {sample:?}");
        }
    }
}

/// An SVG path of one shape's segments.
fn shape_svg(shape: &sofel_svg::file::Shape) -> String {
    use sofel_svg::file::Segment;
    let d: String = shape
        .segments
        .iter()
        .map(|segment| match segment {
            Segment::Move(p) => format!("M{} {} ", p.x, p.y),
            Segment::Line(p) => format!("L{} {} ", p.x, p.y),
            Segment::Quad(c, p) => format!("Q{} {} {} {} ", c.x, c.y, p.x, p.y),
            Segment::Cubic(a, b, p) => format!("C{} {} {} {} {} {} ", a.x, a.y, b.x, b.y, p.x, p.y),
            Segment::Close => "Z ".to_owned(),
        })
        .collect();
    format!(r#"<path d="{d}"/>"#)
}

// ---------------------------------------------------------------------------
// I12: every built font validates

#[test]
fn adr0045_i12_built_fonts_have_no_findings() {
    // Every successful build of this file goes through `validated`; this
    // test builds a font with every table.
    let manifest = format!(
        "{HEAD}copyright = \"C\"\nlicense = \"L\"\nlicense_url = \"https://example.com\"\n{}{}{}{}",
        glyph("k", "k.svg", "codepoint = \"U+006B\""),
        glyph("a", "a.svg", "codepoint = \"U+0061\""),
        glyph("ka", "k.svg", ""),
        ligature(&["k", "a"], "ka", "liga"),
    );
    let bytes = build(
        &manifest,
        &[
            ("k.svg", svg100(SQUARE)),
            ("a.svg", svg100(&two_colors("red", "currentColor"))),
        ],
    );
    for tag in [
        b"CFF ", b"COLR", b"CPAL", b"GSUB", b"OS/2", b"VORG", b"cmap", b"head", b"hhea", b"hmtx",
        b"maxp", b"name", b"post", b"vhea", b"vmtx",
    ] {
        assert!(
            table(&bytes, tag).is_some(),
            "{}",
            String::from_utf8_lossy(tag)
        );
    }
}

// ---------------------------------------------------------------------------
// A2, A3: the CLI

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

fn cli_build(name: &str, out: &Path) {
    let output = ktav(&[
        "font".as_ref(),
        "build".as_ref(),
        fixture(name).join("font.toml").as_os_str(),
        "--to".as_ref(),
        out.as_os_str(),
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn adr0045_a2_a3_the_syllable_ligature_shapes_and_validates() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("kotoba");
    cli_build("kotoba", &out);
    let font = out.join("font.otf");
    let shaped = ktav(&[
        "--json".as_ref(),
        "font".as_ref(),
        "shape".as_ref(),
        "--file".as_ref(),
        font.as_os_str(),
        "--text".as_ref(),
        "ka".as_ref(),
    ]);
    assert!(shaped.status.success());
    let shaped: serde_json::Value = serde_json::from_slice(&shaped.stdout).unwrap();
    let glyphs = shaped["glyphs"].as_array().unwrap();
    assert_eq!(glyphs.len(), 1);
    // .notdef, k, a, ka.
    assert_eq!(glyphs[0]["glyph_id"], 3);

    let color = dir.path().join("color");
    cli_build("color", &color);
    for font in [font, color.join("font.otf")] {
        let validated = ktav(&[
            "--json".as_ref(),
            "font".as_ref(),
            "validate".as_ref(),
            "--file".as_ref(),
            font.as_os_str(),
        ]);
        assert!(validated.status.success());
        let validated: serde_json::Value = serde_json::from_slice(&validated.stdout).unwrap();
        assert_eq!(validated["errors"], 0, "{validated}");
        assert_eq!(validated["warnings"], 0, "{validated}");
    }
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("build.json")).unwrap()).unwrap();
    assert_eq!(
        record["font_sha256"],
        ktav_fonts::sha256(&fs::read(out.join("font.otf")).unwrap())
    );
    assert_eq!(record["svg"].as_array().unwrap().len(), 3);
}
