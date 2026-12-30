//! ADR 0091: metrics, axis values and selected glyphs, read from small fonts
//! that the tests assemble. The axis is `wght` from 200 to 900 with the
//! default 400; every variation store has one region per end of the axis.

use super::*;
use crate::compose_ttf::sfnt;
use crate::probe::Variations;
use crate::var_instance::instantiate;
use serde_json::Value;
use sofel_font::geom::{Pen, Point};

type Tables = Vec<([u8; 4], Vec<u8>)>;

/// The deltas of a value at 900 and at 200.
type Delta = [i16; 2];

const STILL: Delta = [0, 0];

fn words(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| (*value as u16).to_be_bytes())
        .collect()
}

fn long(value: usize) -> [u8; 4] {
    (value as u32).to_be_bytes()
}

fn at(value: f64) -> BTreeMap<String, f64> {
    BTreeMap::from([("wght".into(), value)])
}

fn replace(tables: &mut Tables, tag: &[u8; 4], data: Vec<u8>) {
    tables.retain(|(known, _)| known != tag);
    tables.push((*tag, data));
}

fn font(tables: &Tables) -> Vec<u8> {
    let cubic = tables.iter().any(|(tag, _)| tag == b"CFF2");
    let version = if cubic { *b"OTTO" } else { [0, 1, 0, 0] };
    sfnt(version, tables.clone()).unwrap()
}

fn without(tables: &Tables, tag: &[u8; 4]) -> Vec<u8> {
    let mut tables = tables.clone();
    tables.retain(|(known, _)| known != tag);
    font(&tables)
}

fn header(ascender: i32, descender: i32, gap: i32, count: usize) -> Vec<u8> {
    let mut data = words(&[1, 0, ascender, descender, gap]);
    data.resize(34, 0);
    data.extend(words(&[count as i32]));
    data
}

/// The tables that every test font has. `metrics` are the advance, the side
/// bearing, the vertical advance and the top side bearing of each glyph.
fn common(metrics: &[[i32; 4]]) -> Tables {
    let count = metrics.len();
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[51] = 1;
    let mut maxp = vec![0; 32];
    maxp[1] = 1;
    maxp[4..6].copy_from_slice(&(count as u16).to_be_bytes());
    vec![
        (*b"head", head),
        (*b"maxp", maxp),
        (*b"name", words(&[0, 0, 6])),
        (*b"cmap", words(&[0, 0])),
        (*b"hhea", header(880, -120, 30, count)),
        (
            *b"hmtx",
            metrics.iter().flat_map(|m| words(&m[..2])).collect(),
        ),
        (*b"vhea", header(500, -500, 10, count)),
        (
            *b"vmtx",
            metrics.iter().flat_map(|m| words(&m[2..])).collect(),
        ),
        (*b"OS/2", os2(4, 500, 700)),
        (*b"BASE", base()),
    ]
}

fn os2(version: u16, x_height: i32, cap_height: i32) -> Vec<u8> {
    let length = match version {
        0 => 78,
        1 => 86,
        _ => 96,
    };
    let mut data = vec![0; 96];
    data[..2].copy_from_slice(&version.to_be_bytes());
    data[68..78].copy_from_slice(&words(&[800, -200, 90, 950, 250]));
    // Bit 17: JIS/Japan.
    data[78..82].copy_from_slice(&(1u32 << 17).to_be_bytes());
    data[86..90].copy_from_slice(&words(&[x_height, cap_height]));
    data.truncate(length);
    data
}

fn fvar() -> Vec<u8> {
    let mut data = words(&[1, 0, 16, 2, 1, 20, 0, 8]);
    data.extend(b"wght");
    for value in [200i32, 400, 900] {
        data.extend((value << 16).to_be_bytes());
    }
    data.extend(words(&[0, 256]));
    data
}

fn store(rows: &[Delta]) -> Vec<u8> {
    let mut data = words(&[1, 0, 12, 1, 0, 28]);
    data.extend(words(&[1, 2, 0, 16384, 16384, -16384, -16384, 0]));
    data.extend(words(&[rows.len() as i32, 2, 2, 0, 1]));
    for row in rows {
        data.extend(words(&row.map(i32::from)));
    }
    data
}

/// `HVAR` or `VVAR`: advances without a map, then one map per side bearing
/// or origin that has deltas.
fn metric_variations(advances: &[Delta], maps: &[Option<&[Delta]>]) -> Vec<u8> {
    let mut rows = advances.to_vec();
    let mut offsets = Vec::new();
    let mut data = Vec::new();
    let start = 12 + 4 * maps.len();
    for map in maps {
        let Some(deltas) = map else {
            offsets.push(0);
            continue;
        };
        offsets.push(start + data.len());
        data.extend([0, 0x1F]);
        data.extend(words(&[deltas.len() as i32]));
        for index in 0..deltas.len() {
            data.extend(words(&[(rows.len() + index) as i32]));
        }
        rows.extend_from_slice(deltas);
    }
    let mut out = words(&[1, 0]);
    out.extend(long(start + data.len()));
    out.extend(long(0));
    out.extend(offsets.into_iter().flat_map(long));
    out.extend(data);
    out.extend(store(&rows));
    out
}

fn hvar(advances: &[Delta], bearings: Option<&[Delta]>) -> Vec<u8> {
    metric_variations(advances, &[bearings, None])
}

fn vvar(advances: &[Delta], bearings: Option<&[Delta]>, origins: Option<&[Delta]>) -> Vec<u8> {
    metric_variations(advances, &[bearings, None, origins])
}

fn mvar(records: &[(&[u8; 4], Delta)]) -> Vec<u8> {
    let mut records = records.to_vec();
    records.sort();
    let count = records.len() as i32;
    let mut data = words(&[1, 0, 0, 8, count, 12 + 8 * count]);
    for (index, (tag, _)) in records.iter().enumerate() {
        data.extend(*tag);
        data.extend(words(&[0, index as i32]));
    }
    data.extend(store(
        &records.iter().map(|(_, delta)| *delta).collect::<Vec<_>>(),
    ));
    data
}

/// A horizontal axis with `icfb`, `icft` and `ideo` of `DFLT` and `hani`,
/// and a vertical axis with `ideo` of `hani`. Each value is 40 greater at
/// 900 and 20 smaller at 200.
fn base() -> Vec<u8> {
    let script = |values: &[i32]| {
        let count = values.len();
        let mut data = words(&[6, 0, 0, 0, count as i32]);
        let first = 4 + 2 * count;
        data.extend(words(
            &(0..count)
                .map(|index| (first + 12 * index) as i32)
                .collect::<Vec<_>>(),
        ));
        for value in values {
            data.extend(words(&[3, *value, 6, 0, 0, 0x8000]));
        }
        data
    };
    let axis = |tags: &[&[u8; 4]], scripts: &[(&[u8; 4], &[i32])]| {
        let mut data = words(&[4, 6 + 4 * tags.len() as i32, tags.len() as i32]);
        data.extend(tags.iter().flat_map(|tag| **tag));
        data.extend(words(&[scripts.len() as i32]));
        let mut offset = 2 + 6 * scripts.len();
        let mut bodies = Vec::new();
        for (tag, values) in scripts {
            data.extend(*tag);
            data.extend(words(&[offset as i32]));
            let body = script(values);
            offset += body.len();
            bodies.extend(body);
        }
        data.extend(bodies);
        data
    };
    let horizontal = axis(
        &[b"icfb", b"icft", b"ideo"],
        &[(b"DFLT", &[-70, 830, -110]), (b"hani", &[-76, 836, -120])],
    );
    let vertical = axis(&[b"ideo"], &[(b"hani", &[7])]);
    let mut data = words(&[1, 1, 12, 12 + horizontal.len() as i32]);
    data.extend(long(12 + horizontal.len() + vertical.len()));
    data.extend(horizontal);
    data.extend(vertical);
    data.extend(store(&[[40, -20]]));
    data
}

fn vorg(origins: &[i32]) -> Vec<u8> {
    let mut data = words(&[1, 0, 880, origins.len() as i32]);
    for (glyph, origin) in origins.iter().enumerate() {
        data.extend(words(&[glyph as i32, *origin]));
    }
    data
}

fn rows(count: usize, first: Delta) -> Vec<Delta> {
    (0..count as i16)
        .map(|id| [first[0] + id, first[1] - id])
        .collect()
}

// ---------------------------------------------------------------------------
// glyf

/// A simple glyph with a curve whose top is between its control points.
fn simple() -> Vec<u8> {
    glyf::encode_simple(
        &[vec![
            (100, 0, true),
            (400, 0, true),
            (430, 333, false),
            (250, 701, false),
            (100, 300, true),
        ]],
        true,
        [100, 0, 430, 701],
    )
    .unwrap()
}

/// A composite of glyphs at offsets, with instructions.
fn composite(parts: &[(u16, i32, i32)]) -> Vec<u8> {
    let mut data = words(&[-1, 100, 0, 430, 701]);
    for (index, (glyph, x, y)) in parts.iter().enumerate() {
        let more = if index + 1 < parts.len() { 0x20 } else { 0x100 };
        data.extend(words(&[0x0003 | more, i32::from(*glyph), *x, *y]));
    }
    data.extend(words(&[2]));
    data.extend([0xB0, 0]);
    data
}

fn glyf_tables(tables: &mut Tables, glyphs: &[Vec<u8>]) {
    let mut data = Vec::new();
    let mut offsets = vec![long(0)];
    for glyph in glyphs {
        data.extend(glyph);
        data.resize(data.len().next_multiple_of(4), 0);
        offsets.push(long(data.len()));
    }
    tables.push((*b"glyf", data));
    tables.push((*b"loca", offsets.concat()));
}

/// `gvar` with the deltas of every point and phantom point, per glyph.
fn gvar(glyphs: &[Vec<[Delta; 2]>]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut offsets = vec![long(0)];
    for points in glyphs {
        if !points.is_empty() {
            let run = |region: usize, axis: usize| {
                let mut out = vec![0x40 | (points.len() - 1) as u8];
                out.extend(
                    points
                        .iter()
                        .flat_map(|point| point[axis][region].to_be_bytes()),
                );
                out
            };
            let tuples = [0, 1].map(|region| [run(region, 0), run(region, 1)].concat());
            data.extend(words(&[2 | 0x8000, 4 + 12]));
            for (tuple, peak) in tuples.iter().zip([16384, -16384]) {
                data.extend(words(&[tuple.len() as i32, 0x8000, peak]));
            }
            data.push(0);
            data.extend(tuples.concat());
            data.resize(data.len().next_multiple_of(4), 0);
        }
        offsets.push(long(data.len()));
    }
    let start = 20 + 4 * offsets.len();
    let mut out = words(&[1, 0, 1, 0]);
    out.extend(long(start));
    out.extend(words(&[glyphs.len() as i32, 1]));
    out.extend(long(start));
    out.extend(offsets.concat());
    out.extend(data);
    out
}

const GLYF_COUNT: usize = 6;

/// The empty glyph 0, the simple glyph 1, composites of 1 (2 and 4), a
/// composite of 2 and 1 (3), and a simple glyph (5).
fn glyf_static() -> Tables {
    let mut tables = common(&[
        [500, 0, 1000, 0],
        [520, 95, 1000, 130],
        [600, 110, 990, 140],
        [700, 120, 980, 150],
        [800, 130, 970, 160],
        [900, 140, 960, 170],
    ]);
    glyf_tables(
        &mut tables,
        &[
            Vec::new(),
            simple(),
            composite(&[(1, 10, 20)]),
            composite(&[(2, 30, 40), (1, 300, 5)]),
            composite(&[(1, -10, -20)]),
            simple(),
        ],
    );
    tables
}

fn glyf_variable() -> Tables {
    let mut tables = glyf_static();
    let points = |count: usize| {
        (0..count as i16)
            .map(|index| {
                [
                    [31 * (index % 3) - 40, 9 - 7 * index],
                    [13 * index + 5, -11 * (index % 2)],
                ]
            })
            .chain([
                [[-12, 4], STILL],
                [[45, -21], STILL],
                [STILL, [17, -8]],
                [STILL, [-6, 3]],
            ])
            .collect::<Vec<_>>()
    };
    tables.push((*b"fvar", fvar()));
    tables.push((
        *b"gvar",
        gvar(&[
            points(0),
            points(5),
            points(1),
            points(2),
            points(1),
            points(5),
        ]),
    ));
    tables
}

/// Glyph 6 has a component that the font does not have, and glyph 7 has
/// itself as a component.
fn glyf_broken(variable: bool) -> Vec<u8> {
    let mut tables = common(&[[500, 0, 1000, 0]; 8]);
    glyf_tables(
        &mut tables,
        &[
            Vec::new(),
            simple(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            composite(&[(99, 0, 0), (1, 0, 0)]),
            composite(&[(7, 0, 0), (1, 0, 0)]),
        ],
    );
    if variable {
        tables.push((*b"fvar", fvar()));
        tables.push((*b"gvar", gvar(&vec![Vec::new(); 8])));
    }
    font(&tables)
}

// ---------------------------------------------------------------------------
// CFF2

fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut data = long(items.len()).to_vec();
    if items.is_empty() {
        return data;
    }
    data.push(4);
    let mut offset = 1;
    data.extend(long(offset));
    for item in items {
        offset += item.len();
        data.extend(long(offset));
    }
    data.extend(items.concat());
    data
}

/// Operands that vary, and the operator that takes them.
fn blended(values: &[(i32, Delta)], operator: u8) -> Vec<u8> {
    let number = |value: i32| [vec![28], words(&[value])].concat();
    let mut data = Vec::new();
    for (value, _) in values {
        data.extend(number(*value));
    }
    for (_, delta) in values {
        data.extend(delta.iter().flat_map(|delta| number(i32::from(*delta))));
    }
    data.extend(number(values.len() as i32));
    data.extend([16, operator]);
    data
}

/// A line and a curve that is wider and higher than its end points.
fn charstring(edge: Delta, top: Delta) -> Vec<u8> {
    [
        blended(&[(100, edge), (50, STILL)], 21),
        blended(&[(300, [61, -21]), (0, STILL)], 5),
        blended(
            &[
                (150, [7, 3]),
                (600, top),
                (-613, [11, -9]),
                (10, STILL),
                (150, STILL),
                (-600, STILL),
            ],
            8,
        ),
    ]
    .concat()
}

fn cff2(charstrings: &[Vec<u8>]) -> Vec<u8> {
    let offset = |value: usize| [vec![29], long(value).to_vec()].concat();
    let top_length = 6 + 6 + 7;
    let charstrings = index(charstrings);
    let variation = store(&[]);
    let start = 5 + top_length + 4;
    let store_at = start + charstrings.len();
    let array_at = store_at + 2 + variation.len();
    let private = [offset(0), offset(array_at + 4 + 1 + 8 + 11), vec![18]].concat();
    let mut top = [offset(start), vec![17]].concat();
    top.extend([offset(store_at), vec![24]].concat());
    top.extend([offset(array_at), vec![12, 36]].concat());
    assert_eq!((top.len(), private.len()), (top_length, 11));
    let mut data = vec![2, 0, 5];
    data.extend(words(&[top.len() as i32]));
    data.extend(top);
    data.extend(index(&[]));
    data.extend(charstrings);
    data.extend(words(&[variation.len() as i32]));
    data.extend(variation);
    data.extend(index(&[private]));
    data
}

const CFF_COUNT: usize = 3;

/// The empty glyph 0 and two glyphs whose stored bearings do not match
/// their outlines. There is no `HVAR`, `VVAR` or `VORG`.
fn cff_tables() -> Tables {
    let mut tables = common(&[
        [500, 33, 1000, 44],
        [520, 95, 1000, 130],
        [600, 110, 990, 140],
    ]);
    tables.push((*b"fvar", fvar()));
    tables.push((
        *b"CFF2",
        cff2(&[
            Vec::new(),
            charstring([-77, 12], [83, -29]),
            charstring([21, -8], [-45, 17]),
        ]),
    ));
    tables
}

/// `cff_tables` with variable advances and origins, without side bearing
/// maps, as in Source Han Sans.
fn cff_variable() -> Tables {
    let mut tables = cff_tables();
    tables.push((*b"VORG", vorg(&[880, 870, 860])));
    tables.push((*b"HVAR", hvar(&rows(CFF_COUNT, [25, -15]), None)));
    tables.push((
        *b"VVAR",
        vvar(
            &rows(CFF_COUNT, [-14, 6]),
            None,
            Some(&rows(CFF_COUNT, [9, -5])),
        ),
    ));
    tables
}

// ---------------------------------------------------------------------------
// Comparisons

fn inspect_with(bytes: &[u8], value: f64) -> FontView {
    inspect_at(bytes, 0, &at(value)).unwrap()
}

/// The left end and the top of the curves, by sampling.
fn edges(outline: &OutlineView) -> [f64; 2] {
    let OutlineView::Cubic { contours } = outline else {
        panic!("{outline:?}");
    };
    let (mut left, mut top) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut from = [0.0; 2];
    for command in contours.iter().flatten() {
        let controls = match command {
            Command::Move { to } => [*to; 4],
            Command::Line { to } => [from, from, *to, *to],
            Command::Cubic { first, second, to } => [from, *first, *second, *to],
            _ => continue,
        };
        for step in 0..=2000 {
            let t = f64::from(step) / 2000.0;
            let u = 1.0 - t;
            let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let [x, y] = [0, 1].map(|axis| {
                controls
                    .iter()
                    .zip(weights)
                    .map(|(point, weight)| point[axis] * weight)
                    .sum::<f64>()
            });
            left = left.min(x);
            top = top.max(y);
        }
        from = controls[3];
    }
    [left, top]
}

/// How far the stored bearings are from the outline: the left bearing less
/// the left end, and the top bearing with the top less the origin.
fn gaps(glyph: &GlyphView) -> [f64; 2] {
    let [left, top] = edges(&glyph.outline);
    [
        f64::from(glyph.left_side_bearing) - left,
        f64::from(glyph.vertical.unwrap().1) + top - f64::from(glyph.vertical_origin.unwrap_or(0)),
    ]
}

fn assert_gap(varied: f64, stored: f64) {
    assert!((varied - stored).abs() <= 1.0, "{varied} {stored}");
}

fn ids(view: &GlyphsView) -> Vec<u16> {
    view.glyphs.iter().map(|glyph| glyph.id).collect()
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> String {
    result.unwrap_err().code
}

/// The JSON that this change left as it was.
fn earlier_json(view: &FontView) -> Value {
    let mut value = serde_json::to_value(view).unwrap();
    let font = value.as_object_mut().unwrap();
    assert!(font.remove("axis_values").is_some());
    assert!(font.remove("metrics").is_some());
    for glyph in font["glyphs"].as_array_mut().unwrap() {
        assert!(
            glyph
                .as_object_mut()
                .unwrap()
                .remove("vertical_origin")
                .is_some()
        );
    }
    value
}

// ---------------------------------------------------------------------------
// Tests

#[test]
fn adr0091_i1_metrics_are_the_stored_values_at_the_default() {
    let mut tables = cff_variable();
    tables.push((*b"MVAR", mvar(&[(b"xhgt", [30, -9]), (b"cpht", [1, 1])])));
    let view = inspect(&font(&tables), 0).unwrap();
    let metrics = &view.metrics;
    assert_eq!(
        (metrics.x_height, metrics.cap_height),
        (Some(500), Some(700))
    );
    assert_eq!(metrics.typo, Some((800, -200, 90)));
    assert_eq!(metrics.win, Some((950, 250)));
    assert_eq!(metrics.hhea, (880, -120, 30));
    assert_eq!(metrics.vhea, Some((500, -500, 10)));
    assert!(metrics.cjk);
    let baselines: Vec<_> = metrics
        .baselines
        .iter()
        .map(|b| (b.axis, b.script.as_str(), b.tag.as_str(), b.value))
        .collect();
    use BaselineAxis::{Horizontal, Vertical};
    assert_eq!(
        baselines,
        [
            (Horizontal, "DFLT", "icfb", -70),
            (Horizontal, "DFLT", "icft", 830),
            (Horizontal, "DFLT", "ideo", -110),
            (Horizontal, "hani", "icfb", -76),
            (Horizontal, "hani", "icft", 836),
            (Horizontal, "hani", "ideo", -120),
            (Vertical, "hani", "ideo", 7),
        ]
    );
    let origins: Vec<_> = view.glyphs.iter().map(|g| g.vertical_origin).collect();
    assert_eq!(origins, [Some(880), Some(870), Some(860)]);
    let json = serde_json::to_value(metrics).unwrap();
    assert_eq!(
        json["baselines"][6],
        serde_json::json!({"axis": "vertical", "script": "hani", "tag": "ideo", "value": 7})
    );
}

#[test]
fn adr0091_i1_metrics_follow_the_axis_values() {
    let mut tables = cff_variable();
    tables.push((
        *b"MVAR",
        mvar(&[
            (b"xhgt", [30, -9]),
            (b"cpht", [1, -2]),
            (b"hasc", [3, 0]),
            (b"hdsc", [-4, 0]),
            (b"hlgp", [5, 0]),
            (b"hcla", [6, 0]),
            (b"hcld", [7, 0]),
            (b"vasc", [8, 0]),
            (b"vdsc", [-9, 0]),
            (b"vlgp", [10, 0]),
        ]),
    ));
    let bytes = font(&tables);
    let metrics = inspect_with(&bytes, 900.0).metrics;
    assert_eq!(
        (metrics.x_height, metrics.cap_height),
        (Some(530), Some(701))
    );
    assert_eq!(metrics.typo, Some((803, -204, 95)));
    assert_eq!(metrics.win, Some((956, 257)));
    assert_eq!(metrics.hhea, (880, -120, 30));
    assert_eq!(metrics.vhea, Some((508, -509, 20)));
    let values: Vec<_> = metrics.baselines.iter().map(|b| b.value).collect();
    assert_eq!(values, [-30, 870, -70, -36, 876, -80, 47]);
    // Halfway to 200: -4.5 is rounded once, to 496.
    let half = inspect_with(&bytes, 300.0).metrics;
    assert_eq!((half.x_height, half.cap_height), (Some(496), Some(699)));
}

#[test]
fn adr0091_i2_a_font_without_os2_has_no_os2_values() {
    let metrics = inspect(&without(&glyf_static(), b"OS/2"), 0)
        .unwrap()
        .metrics;
    assert_eq!((metrics.x_height, metrics.cap_height), (None, None));
    assert_eq!((metrics.typo, metrics.win), (None, None));
    assert!(!metrics.cjk);
}

#[test]
fn adr0091_i2_os2_versions_0_and_1_have_no_heights() {
    for (version, cjk) in [(0, false), (1, true)] {
        let mut tables = glyf_static();
        replace(&mut tables, b"OS/2", os2(version, 500, 700));
        let metrics = inspect(&font(&tables), 0).unwrap().metrics;
        assert_eq!((metrics.x_height, metrics.cap_height), (None, None));
        assert_eq!(metrics.typo, Some((800, -200, 90)));
        assert_eq!(metrics.win, Some((950, 250)));
        assert_eq!(metrics.cjk, cjk, "version {version}");
    }
}

#[test]
fn adr0091_i2_a_stored_height_of_zero_is_absent_despite_mvar() {
    let mut tables = cff_tables();
    replace(&mut tables, b"OS/2", os2(4, 0, 0));
    tables.push((*b"MVAR", mvar(&[(b"xhgt", [30, -9]), (b"cpht", [1, 1])])));
    let bytes = font(&tables);
    for view in [inspect(&bytes, 0).unwrap(), inspect_with(&bytes, 900.0)] {
        let metrics = view.metrics;
        assert_eq!((metrics.x_height, metrics.cap_height), (None, None));
    }
}

#[test]
fn adr0091_i2_a_font_without_base_vhea_and_vorg_has_none_of_their_values() {
    let mut tables = glyf_static();
    tables.retain(|(tag, _)| !matches!(tag, b"BASE" | b"vhea" | b"vmtx"));
    let view = inspect(&font(&tables), 0).unwrap();
    assert_eq!(view.metrics.baselines, []);
    assert_eq!(view.metrics.vhea, None);
    assert!(view.glyphs.iter().all(|g| g.vertical_origin.is_none()));
}

#[test]
fn adr0091_i3_a_static_font_keeps_the_earlier_json() {
    // The SHA-256 of the JSON of ktav 48c7518, before this change.
    let fonts: [(&[u8], &str); 2] = [
        (
            include_bytes!("../../../../tests/fixtures/adr0047/edit.ttf"),
            "e366828974fe9f01040d8bbded2864d30b32d53d16977683ebbb47d445105c8e",
        ),
        (
            include_bytes!("../../../../tests/fixtures/adr0047/edit.otf"),
            "07eeb6e6c92a503c02e5170eb36bbc3fd554d85383ffb3277235814b5613920e",
        ),
    ];
    for (bytes, digest) in fonts {
        let view = inspect(bytes, 0).unwrap();
        assert!(view.axis_values.is_empty());
        let json = earlier_json(&view).to_string();
        assert_eq!(crate::sha256(json.as_bytes()), digest);
    }
}

#[test]
fn adr0091_i4_the_defaults_of_every_axis_read_as_without_axis_values() {
    for tables in [glyf_variable(), cff_variable()] {
        let bytes = font(&tables);
        let plain = inspect(&bytes, 0).unwrap();
        assert_eq!(plain.axis_values, at(400.0));
        assert_eq!(inspect_with(&bytes, 400.0), plain);
        assert_eq!(inspect_at(&bytes, 0, &BTreeMap::new()).unwrap(), plain);
        assert_eq!(
            serde_json::to_string(&inspect_with(&bytes, 400.0)).unwrap(),
            serde_json::to_string(&plain).unwrap()
        );
    }
    // The composite keeps its flag for instructions.
    let plain = inspect(&font(&glyf_variable()), 0).unwrap();
    let OutlineView::Composite { components } = &plain.glyphs[2].outline else {
        panic!("{:?}", plain.glyphs[2]);
    };
    assert_eq!(components[0].flags & 0x0100, 0x0100);
}

#[test]
fn adr0091_i5_glyf_values_match_the_instantiated_font() {
    let mut with_stores = glyf_variable();
    with_stores.push((*b"HVAR", hvar(&rows(GLYF_COUNT, [25, -15]), None)));
    with_stores.push((*b"VVAR", vvar(&rows(GLYF_COUNT, [-14, 6]), None, None)));
    for tables in [glyf_variable(), with_stores] {
        let bytes = font(&tables);
        let plain = inspect(&bytes, 0).unwrap();
        for value in [200.0, 333.0, 900.0] {
            let view = inspect_with(&bytes, value);
            let instance = instantiate(&bytes, 0, Some(&at(value))).unwrap().unwrap();
            let expected = inspect(&instance.bytes, 0).unwrap();
            assert_eq!(view.glyphs, expected.glyphs);
            assert_ne!(view.glyphs, plain.glyphs);
            assert_eq!(view.axis_values, at(value));
            assert_eq!(
                (&view.sha256, &view.names, &view.characters, &view.axes),
                (&plain.sha256, &plain.names, &plain.characters, &plain.axes)
            );
        }
    }
}

#[test]
fn glyf_vertical_advances_follow_vvar() {
    let mut tables = glyf_variable();
    tables.push((*b"VVAR", vvar(&rows(GLYF_COUNT, [-14, 6]), None, None)));
    let bytes = font(&tables);
    let plain = inspect(&bytes, 0).unwrap();
    for (value, region) in [(900.0, 0), (200.0, 1)] {
        for (glyph, default) in inspect_with(&bytes, value).glyphs.iter().zip(&plain.glyphs) {
            assert_eq!(
                i32::from(glyph.vertical.unwrap().0),
                i32::from(default.vertical.unwrap().0)
                    + i32::from(rows(GLYF_COUNT, [-14, 6])[usize::from(glyph.id)][region]),
                "glyph {} at {value}",
                glyph.id
            );
        }
    }
}

#[test]
fn adr0091_i6_components_that_cannot_be_placed_have_the_diagnostic_of_instantiate() {
    let bytes = glyf_broken(true);
    for glyph in [6, 7] {
        let mut tables = common(&[[500, 0, 1000, 0]; 8]);
        let mut glyphs = vec![Vec::new(); 8];
        glyphs[1] = simple();
        glyphs[glyph] = composite(&[(if glyph == 6 { 99 } else { 7 }, 0, 0), (1, 0, 0)]);
        glyf_tables(&mut tables, &glyphs);
        tables.push((*b"fvar", fvar()));
        tables.push((*b"gvar", gvar(&vec![Vec::new(); 8])));
        let expected = instantiate(&font(&tables), 0, Some(&at(900.0)))
            .err()
            .unwrap();
        let error = inspect_glyphs(&bytes, 0, &[glyph as u16], &at(900.0)).unwrap_err();
        assert_eq!(
            (&error.code, &error.message),
            (&expected.code, &expected.message)
        );
        assert_eq!(
            code(inspect_at(&font(&tables), 0, &at(900.0))),
            expected.code
        );
    }
}

#[test]
fn adr0091_i6_malformed_axis_lists_are_invalid_shape_options() {
    for list in [
        "wght",
        "wght=abc",
        "wght=",
        "weight=1",
        "wght=1e99",
        "wght=nan",
    ] {
        assert_eq!(
            code(Variations::axis_values(list)),
            "invalid_shape_option",
            "{list}"
        );
    }
    assert_eq!(
        Variations::axis_values("wght=700.1,wdth=75").unwrap(),
        BTreeMap::from([("wght".into(), 700.1), ("wdth".into(), 75.0)])
    );
}

#[test]
fn adr0091_i6_axis_values_that_the_font_does_not_take_are_invalid_axes() {
    assert_eq!(
        code(Variations::axis_values("wght=500,wght=500")),
        "invalid_axes"
    );
    let variable = font(&cff_variable());
    let width = BTreeMap::from([("wdth".into(), 100.0)]);
    for (bytes, axes) in [
        (&font(&glyf_static()), &at(400.0)),
        (&variable, &width),
        (&variable, &at(199.9)),
        (&variable, &at(900.1)),
    ] {
        assert_eq!(code(inspect_at(bytes, 0, axes)), "invalid_axes");
        assert_eq!(code(inspect_glyphs(bytes, 0, &[1], axes)), "invalid_axes");
    }
}

#[test]
fn adr0091_i7_bearings_without_maps_follow_the_ends_of_the_curves() {
    let bytes = font(&cff_variable());
    let plain = inspect(&bytes, 0).unwrap();
    for value in [200.0, 333.0, 700.0, 900.0] {
        let view = inspect_with(&bytes, value);
        for id in 1..CFF_COUNT {
            let (varied, stored) = (&view.glyphs[id], &plain.glyphs[id]);
            if value == 900.0 {
                assert_ne!(varied.left_side_bearing, stored.left_side_bearing);
                assert_ne!(varied.vertical.unwrap().1, stored.vertical.unwrap().1);
            }
            for (a, b) in gaps(varied).into_iter().zip(gaps(stored)) {
                assert_gap(a, b);
            }
        }
    }
}

#[test]
fn adr0091_i7_without_vorg_the_top_bearing_follows_the_top_alone() {
    let bytes = font(&cff_tables());
    let plain = inspect(&bytes, 0).unwrap();
    let view = inspect_with(&bytes, 900.0);
    for id in 1..CFF_COUNT {
        let (varied, stored) = (&view.glyphs[id], &plain.glyphs[id]);
        assert_eq!(varied.vertical_origin, None);
        assert_eq!(varied.advance, stored.advance);
        let rise = edges(&varied.outline)[1] - edges(&stored.outline)[1];
        assert!(rise.abs() > 10.0);
        let moved = varied.vertical.unwrap().1 - stored.vertical.unwrap().1;
        assert!((f64::from(moved) + rise).abs() <= 0.51, "{moved} {rise}");
    }
}

#[test]
fn adr0091_i7_a_left_map_alone_leaves_the_top_to_the_curves() {
    let mut tables = cff_variable();
    let bearings = rows(CFF_COUNT, [51, -33]);
    replace(
        &mut tables,
        b"HVAR",
        hvar(&rows(CFF_COUNT, [25, -15]), Some(&bearings)),
    );
    let bytes = font(&tables);
    let plain = inspect(&bytes, 0).unwrap();
    let view = inspect_with(&bytes, 900.0);
    for id in 1..CFF_COUNT {
        let (varied, stored) = (&view.glyphs[id], &plain.glyphs[id]);
        assert_eq!(
            varied.left_side_bearing,
            stored.left_side_bearing + bearings[id][0]
        );
        assert_gap(gaps(varied)[1], gaps(stored)[1]);
    }
}

#[test]
fn adr0091_i11_bearings_with_maps_are_the_stored_values_and_the_deltas() {
    let (left, top) = (rows(CFF_COUNT, [51, -33]), rows(CFF_COUNT, [-61, 43]));
    let mut tables = cff_variable();
    replace(
        &mut tables,
        b"HVAR",
        hvar(&rows(CFF_COUNT, [25, -15]), Some(&left)),
    );
    replace(
        &mut tables,
        b"VVAR",
        vvar(
            &rows(CFF_COUNT, [-14, 6]),
            Some(&top),
            Some(&rows(CFF_COUNT, [9, -5])),
        ),
    );
    let bytes = font(&tables);
    let plain = inspect(&bytes, 0).unwrap();
    // 300 is halfway to 200; a half is rounded up once, after the addition.
    for (value, region, scale) in [(900.0, 0, 1.0), (200.0, 1, 1.0), (300.0, 1, 0.5)] {
        let view = inspect_with(&bytes, value);
        for id in 0..CFF_COUNT {
            let (varied, stored) = (&view.glyphs[id], &plain.glyphs[id]);
            let add = |value: i16, delta: Delta| {
                (f64::from(value) + f64::from(delta[region]) * scale + 0.5).floor() as i16
            };
            assert_eq!(
                varied.left_side_bearing,
                add(stored.left_side_bearing, left[id])
            );
            assert_eq!(
                varied.vertical.unwrap().1,
                add(stored.vertical.unwrap().1, top[id])
            );
        }
    }
}

#[test]
fn adr0091_i11_a_glyph_without_outline_and_maps_keeps_its_bearings() {
    let bytes = font(&cff_variable());
    let glyph = &inspect_with(&bytes, 900.0).glyphs[0];
    assert_eq!(glyph.left_side_bearing, 33);
    assert_eq!(glyph.vertical, Some((986, 44)));
    assert_eq!(glyph.advance, 525);
    assert_eq!(glyph.vertical_origin, Some(889));
}

#[test]
fn adr0091_i8_selected_glyphs_match_the_reading_of_the_font() {
    let mut post = words(&[2, 0, 0, 0]);
    post.resize(32, 0);
    post.extend(words(&[6, 0, 36, 258, 259, 37, 260]));
    post.extend(b"\x03one\x03two\x05three");
    let mut glyf = glyf_variable();
    glyf.push((*b"post", post));
    for (tables, glyph) in [(glyf, 3), (cff_variable(), 1)] {
        let bytes = font(&tables);
        for axes in [BTreeMap::new(), at(900.0), at(200.0)] {
            let whole = inspect_at(&bytes, 0, &axes).unwrap();
            let part = inspect_glyphs(&bytes, 0, &[glyph], &axes).unwrap();
            assert_eq!(part.sha256, whole.sha256);
            assert_eq!(part.face, whole.face);
            assert_eq!(part.units_per_em, whole.units_per_em);
            assert_eq!(part.metrics, whole.metrics);
            assert_eq!(part.axis_values, whole.axis_values);
            assert!(part.glyphs.iter().any(|g| g.id == glyph));
            for glyph in &part.glyphs {
                assert_eq!(glyph, &whole.glyphs[usize::from(glyph.id)]);
            }
        }
    }
}

#[test]
fn adr0091_i9_the_glyphs_are_the_selection_and_its_components_once() {
    let bytes = font(&glyf_variable());
    for axes in [BTreeMap::new(), at(900.0)] {
        for (selected, expected) in [
            (&[1][..], &[1][..]),
            (&[2], &[1, 2]),
            (&[3], &[1, 2, 3]),
            (&[4, 2, 4, 2], &[1, 2, 4]),
            (&[5, 0], &[0, 5]),
        ] {
            let view = inspect_glyphs(&bytes, 0, selected, &axes).unwrap();
            assert_eq!(ids(&view), expected);
        }
    }
}

#[test]
fn adr0091_i9_missing_and_cyclic_components_are_read_once_at_the_default() {
    for bytes in [glyf_broken(false), glyf_broken(true)] {
        let view = |glyph| inspect_glyphs(&bytes, 0, &[glyph], &BTreeMap::new()).unwrap();
        assert_eq!(ids(&view(6)), [1, 6]);
        assert_eq!(ids(&view(7)), [1, 7]);
    }
}

#[test]
fn adr0091_i9_other_glyphs_are_not_read() {
    let mut tables = glyf_variable();
    let (_, glyphs) = tables.iter_mut().find(|(tag, _)| tag == b"glyf").unwrap();
    // Glyph 5 is the last one; its end point count becomes unreadable.
    let last = glyphs.len() - simple().len().next_multiple_of(4);
    glyphs[last..last + 2].copy_from_slice(&[0x7F, 0xFF]);
    let bytes = font(&tables);
    for axes in [BTreeMap::new(), at(900.0)] {
        assert_eq!(code(inspect_at(&bytes, 0, &axes)), "unsupported_source");
        assert_eq!(
            ids(&inspect_glyphs(&bytes, 0, &[2], &axes).unwrap()),
            [1, 2]
        );
    }
}

#[test]
fn adr0091_i10_glyph_lists_that_cannot_be_read_are_invalid_glyphs() {
    for list in ["", "x", "1,x", "1,,2", "-1", "+1", "1.5", "65536"] {
        assert_eq!(code(parse_glyphs(list)), "invalid_glyphs", "{list:?}");
    }
    assert_eq!(parse_glyphs("34,3977,34").unwrap(), [34, 3977, 34]);
    let bytes = font(&glyf_static());
    let count = GLYF_COUNT as u16;
    for glyphs in [&[][..], &[count], &[1, count]] {
        assert_eq!(
            code(inspect_glyphs(&bytes, 0, glyphs, &BTreeMap::new())),
            "invalid_glyphs"
        );
    }
}

/// The path that sofel draws, as the commands of a view.
#[derive(Default)]
struct Drawn(Outline);

impl Drawn {
    fn push(&mut self, command: Command) {
        self.0.last_mut().unwrap().push(command);
    }
}

fn drawn(point: Point) -> [f64; 2] {
    [f64::from(point.x), f64::from(point.y)]
}

impl Pen for Drawn {
    fn move_to(&mut self, p: Point) {
        self.0.push(vec![Command::Move { to: drawn(p) }]);
    }

    fn line_to(&mut self, p: Point) {
        self.push(Command::Line { to: drawn(p) });
    }

    fn quad_to(&mut self, _: Point, _: Point) {
        unreachable!("CFF2 has no quadratic curves");
    }

    fn cubic_to(&mut self, first: Point, second: Point, to: Point) {
        self.push(Command::Cubic {
            first: drawn(first),
            second: drawn(second),
            to: drawn(to),
        });
    }

    /// A view leaves out the line that closes a contour.
    fn close(&mut self) {
        let contour = self.0.last_mut().unwrap();
        let Command::Move { to: start } = contour[0] else {
            panic!("{contour:?}");
        };
        if matches!(contour.last(), Some(Command::Line { to }) if *to == start) {
            contour.pop();
        }
        contour.push(Command::Close);
    }
}

#[test]
fn adr0091_a2_cff2_glyphs_match_sofel_at_the_ends_of_the_axis() {
    let bytes = font(&cff_variable());
    let sofel = Font::new(&bytes, 0).unwrap();
    for value in [200.0, 900.0] {
        let variation = sofel_font::var::Variation {
            tag: sofel::Tag::new(b"wght"),
            value: value as f32,
        };
        let location = Location::new(&sofel, None, &[variation]);
        let instance = sofel.instance(&location);
        for glyph in inspect_with(&bytes, value).glyphs {
            let id = sofel::GlyphId(u32::from(glyph.id));
            let mut pen = Drawn::default();
            sofel_outline::draw(
                instance,
                id,
                sofel_outline::Scale::Unscaled,
                &mut sofel_outline::Scratch::default(),
                &mut pen,
            )
            .unwrap();
            assert_eq!(glyph.outline, OutlineView::Cubic { contours: pen.0 });
            assert_eq!(u32::from(glyph.advance), instance.advance(id));
            assert_eq!(
                i32::from(glyph.vertical.unwrap().0),
                -instance.v_advance(id)
            );
            assert_eq!(
                glyph.vertical_origin.unwrap(),
                instance.v_origin(id, |_| None).1
            );
        }
    }
}
