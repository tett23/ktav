#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::compose::{Recipe, Source, SourceDocument};
use ktav_fonts::compose_ttf::{allocate, export};
use ktav_fonts::glyphs::batch::{Batch, OutlineView, PairCondition, edit, inspect};
use ktav_fonts::{DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin, sha256};
use serde_json::{Value, json};
use sofel_font::{HbScale, read::Tag, read::sfnt::Sfnt};
use sofel_shape::{Feature, Scale, SegmentProperties, ShapePlan, UnicodeBuffer, shape as sofel};
use std::collections::BTreeMap;
use std::fs;

const BASE_FONT: &[u8] = include_bytes!("../fixtures/adr0047/edit.ttf");
const LICENSE: &[u8] = b"Copyright 2026 The Edit Fixture Authors.\n";

fn source_for<'a>(bytes: &'a [u8], docs: &'a [SourceDocument<'a>]) -> (FontInfo, Source<'a>) {
    let info = FontInfo {
        id: "catalog:adr0077".into(),
        origin: Origin::Catalog,
        family: "Edit Fixture".into(),
        style: "Regular".into(),
        version: Some("1.000".into()),
        source: Some("ADR 0077 fixtures".into()),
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
    };
    let info_clone = info.clone();
    // Caller holds `info` separately if needed; here we leak nothing, just return both.
    let _ = info_clone;
    (
        info,
        Source {
            font: Box::leak(Box::new(FontInfo {
                id: "catalog:adr0077".into(),
                origin: Origin::Catalog,
                family: "Edit Fixture".into(),
                style: "Regular".into(),
                version: Some("1.000".into()),
                source: Some("ADR 0077 fixtures".into()),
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
            })),
            bytes,
            documents: docs,
            reserved_font_names: Some(&[]),
        },
    )
}

fn with_font_bytes(bytes: &[u8], test: impl FnOnce(&Source<'_>)) {
    let docs = [SourceDocument {
        path: std::path::Path::new("OFL.txt"),
        bytes: LICENSE,
    }];
    let (_, source) = source_for(bytes, &docs);
    test(&source);
}

fn read_tables(bytes: &[u8]) -> BTreeMap<[u8; 4], Vec<u8>> {
    let sfnt = Sfnt::new(bytes).unwrap();
    let mut map = BTreeMap::new();
    for record in sfnt.records() {
        if let Some(data) = sfnt.table(record.tag) {
            map.insert(record.tag.0, data.to_vec());
        }
    }
    map
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in data.chunks(4) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum = sum.wrapping_add(u32::from_be_bytes(word));
    }
    sum
}

fn build_sfnt(tables: BTreeMap<[u8; 4], Vec<u8>>) -> Vec<u8> {
    let count = tables.len() as u16;
    let entry_selector = count.ilog2() as u16;
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = count * 16 - search_range;

    let mut out = Vec::new();
    out.extend([0, 1, 0, 0]);
    out.extend(count.to_be_bytes());
    out.extend(search_range.to_be_bytes());
    out.extend(entry_selector.to_be_bytes());
    out.extend(range_shift.to_be_bytes());

    let dir_end = 12 + usize::from(count) * 16;
    let mut body = Vec::new();
    for (tag, data) in &tables {
        let offset = (dir_end + body.len()) as u32;
        let len = data.len() as u32;
        out.extend(tag);
        out.extend(checksum(data).to_be_bytes());
        out.extend(offset.to_be_bytes());
        out.extend(len.to_be_bytes());
        body.extend(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    out.extend(body);
    out
}

/// Builds a minimal GPOS table with one feature (`kern` or `vkrn`) and one
/// PairPosFormat2 subtable mapping `(left, right) -> value` (in `xAdvance` or `yAdvance`).
fn build_pair_pos_format2_gpos(
    feature_tag: [u8; 4],
    left: u16,
    right: u16,
    value: i16,
    vertical: bool,
) -> Vec<u8> {
    let format_bit: u16 = if vertical { 0x0008 } else { 0x0004 };
    // GPOS header: version 1.0, scriptList=10, featureList=..., lookupList=...
    // ScriptList at 10: 1 script 'DFLT' -> Script at +6 -> defaultLangSys at +4 -> featureIndex 0
    let script_list: Vec<u8> = vec![
        0, 1, // scriptCount = 1
        b'D', b'F', b'L', b'T', 0, 8, // tag + offset 8
        0, 4, // defaultLangSys offset 4
        0, 0, // langSysCount = 0
        0, 0, // lookupOrder
        0xFF, 0xFF, // reqFeatureIndex = None
        0, 1, // featureCount = 1
        0, 0, // featureIndex 0
    ];
    // FeatureList: 1 feature -> Feature at +8 -> lookup 0
    let mut feature_list = Vec::new();
    feature_list.extend(1u16.to_be_bytes());
    feature_list.extend(feature_tag);
    feature_list.extend(8u16.to_be_bytes());
    feature_list.extend(0u16.to_be_bytes()); // featureParams
    feature_list.extend(1u16.to_be_bytes()); // lookupCount
    feature_list.extend(0u16.to_be_bytes()); // lookupListIndex 0

    // PairPosFormat2 subtable:
    // header (16 bytes): format=2, covOff, vf1=format_bit, vf2=0, cd1Off, cd2Off, c1Count=2, c2Count=2
    // Class1=0: default; Class1=1: left. Class2=0: default; Class2=1: right.
    // Records: 2x2x2 bytes = 8 bytes (class1=1, class2=1 -> value)
    let mut subtable = Vec::new();
    let cov_off = 16u16 + 8; // after 4 records of 2 bytes each
    let cd1_off = cov_off + 6; // Coverage format 1 with 1 glyph = 6 bytes
    let cd2_off = cd1_off + 8; // ClassDef format 1 with 1 glyph = 8 bytes
    subtable.extend(2u16.to_be_bytes()); // posFormat = 2
    subtable.extend(cov_off.to_be_bytes());
    subtable.extend(format_bit.to_be_bytes());
    subtable.extend(0u16.to_be_bytes()); // valueFormat2 = 0
    subtable.extend(cd1_off.to_be_bytes());
    subtable.extend(cd2_off.to_be_bytes());
    subtable.extend(2u16.to_be_bytes()); // class1Count = 2
    subtable.extend(2u16.to_be_bytes()); // class2Count = 2
    // 2x2 records: (0,0)=0, (0,1)=0, (1,0)=0, (1,1)=value
    subtable.extend(0i16.to_be_bytes());
    subtable.extend(0i16.to_be_bytes());
    subtable.extend(0i16.to_be_bytes());
    subtable.extend(value.to_be_bytes());
    // Coverage format 1: [left]
    subtable.extend(1u16.to_be_bytes());
    subtable.extend(1u16.to_be_bytes());
    subtable.extend(left.to_be_bytes());
    // ClassDef format 1: start=left, count=1, [1]
    subtable.extend(1u16.to_be_bytes());
    subtable.extend(left.to_be_bytes());
    subtable.extend(1u16.to_be_bytes());
    subtable.extend(1u16.to_be_bytes());
    // ClassDef format 1: start=right, count=1, [1]
    subtable.extend(1u16.to_be_bytes());
    subtable.extend(right.to_be_bytes());
    subtable.extend(1u16.to_be_bytes());
    subtable.extend(1u16.to_be_bytes());

    // LookupList: 1 lookup -> Lookup at +4 -> subtable at +8
    let mut lookup_list = Vec::new();
    lookup_list.extend(1u16.to_be_bytes());
    lookup_list.extend(4u16.to_be_bytes());
    lookup_list.extend(2u16.to_be_bytes()); // lookupType = 2 (PairPos)
    lookup_list.extend(0u16.to_be_bytes()); // lookupFlag = 0
    lookup_list.extend(1u16.to_be_bytes()); // subTableCount = 1
    lookup_list.extend(8u16.to_be_bytes()); // subtable offset from lookup
    lookup_list.extend(subtable);

    let script_off = 10u16;
    let feature_off = script_off + script_list.len() as u16;
    let lookup_off = feature_off + feature_list.len() as u16;
    let mut gpos = Vec::new();
    gpos.extend(1u16.to_be_bytes());
    gpos.extend(0u16.to_be_bytes());
    gpos.extend(script_off.to_be_bytes());
    gpos.extend(feature_off.to_be_bytes());
    gpos.extend(lookup_off.to_be_bytes());
    gpos.extend(script_list);
    gpos.extend(feature_list);
    gpos.extend(lookup_list);
    gpos
}

/// Adds `vhea` and `vmtx` tables to a font (derived from `hhea`/`hmtx` glyph count).
fn add_vertical_tables(tables: &mut BTreeMap<[u8; 4], Vec<u8>>, advance_height: u16) {
    let maxp = &tables[b"maxp"];
    let num_glyphs = u16::from_be_bytes([maxp[4], maxp[5]]);
    let mut vhea = vec![0u8; 36];
    vhea[..4].copy_from_slice(&[0, 1, 0x10, 0]);
    vhea[10..12].copy_from_slice(&advance_height.to_be_bytes());
    vhea[20..22].copy_from_slice(&1u16.to_be_bytes());
    vhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes());
    let mut vmtx = Vec::with_capacity(usize::from(num_glyphs) * 4);
    for _ in 0..num_glyphs {
        vmtx.extend(advance_height.to_be_bytes());
        vmtx.extend(0i16.to_be_bytes());
    }
    tables.insert(*b"vhea", vhea);
    tables.insert(*b"vmtx", vmtx);
}

/// Adds `fvar` + `gvar` + `HVAR` to a font for axis `wght` (400..=900, default 400).
/// At `wght=900` (normalized +1.0), `HVAR` adds `hvar_delta` to every glyph's advance,
/// and `gvar` shifts glyph `target_gid`'s outline X coordinates by `+gvar_dx`.
fn add_variable_tables(
    tables: &mut BTreeMap<[u8; 4], Vec<u8>>,
    target_gid: u16,
    gvar_dx: i16,
    hvar_delta: i16,
) {
    let maxp = &tables[b"maxp"];
    let num_glyphs = u16::from_be_bytes([maxp[4], maxp[5]]);

    // fvar: 1 axis 'wght' (min=400.0, default=400.0, max=900.0)
    let mut fvar = Vec::new();
    fvar.extend(1u16.to_be_bytes()); // majorVersion
    fvar.extend(0u16.to_be_bytes()); // minorVersion
    fvar.extend(16u16.to_be_bytes()); // axesArrayOffset
    fvar.extend(2u16.to_be_bytes()); // reserved
    fvar.extend(1u16.to_be_bytes()); // axisCount
    fvar.extend(20u16.to_be_bytes()); // axisSize
    fvar.extend(0u16.to_be_bytes()); // instanceCount
    fvar.extend(8u16.to_be_bytes()); // instanceSize (4 + 4 * axisCount)
    fvar.extend(b"wght");
    fvar.extend(((400i32) << 16).to_be_bytes());
    fvar.extend(((400i32) << 16).to_be_bytes());
    fvar.extend(((900i32) << 16).to_be_bytes());
    fvar.extend(0u16.to_be_bytes()); // flags
    fvar.extend(256u16.to_be_bytes()); // axisNameID
    tables.insert(*b"fvar", fvar);

    // HVAR: ItemVariationStore with 1 region (axis 0 peak=1.0, start=0.0, end=1.0), 1 item [hvar_delta]
    // Store at offset 20:
    // format=1, regionListOffset=12, itemVariationDataCount=1, itemVariationDataOffset[0]=24
    // RegionList (12 bytes): axisCount=1, regionCount=1, region0=(0, 0x4000, 0x4000)
    // ItemVariationData: itemCount=1, shortDeltaCount=1, regionIndexCount=1, regionIndex[0]=0, deltaSets=[hvar_delta]
    let mut hvar = Vec::new();
    hvar.extend(1u16.to_be_bytes()); // major
    hvar.extend(0u16.to_be_bytes()); // minor
    hvar.extend(20u32.to_be_bytes()); // itemVariationStoreOffset
    hvar.extend(0u32.to_be_bytes()); // advanceWidthMappingOffset = NULL (direct gid -> (0, gid))
    hvar.extend(0u32.to_be_bytes()); // lsbMappingOffset
    hvar.extend(0u32.to_be_bytes()); // rsbMappingOffset
    // Store:
    hvar.extend(1u16.to_be_bytes()); // format
    hvar.extend(12u32.to_be_bytes()); // regionListOffset
    hvar.extend(1u16.to_be_bytes()); // itemVariationDataCount
    hvar.extend(24u32.to_be_bytes()); // itemVariationDataOffsets[0]
    // RegionList (at store + 12, len 10 -> pad or exact):
    hvar.extend(1u16.to_be_bytes()); // axisCount
    hvar.extend(1u16.to_be_bytes()); // regionCount
    hvar.extend(0i16.to_be_bytes()); // startCoord = 0.0
    hvar.extend(0x4000i16.to_be_bytes()); // peakCoord = 1.0
    hvar.extend(0x4000i16.to_be_bytes()); // endCoord = 1.0
    hvar.extend(0u16.to_be_bytes()); // padding to offset 24
    // ItemVariationData (at store + 24):
    hvar.extend(num_glyphs.to_be_bytes()); // itemCount
    hvar.extend(1u16.to_be_bytes()); // wordDeltaCount (actually shortDeltaCount in spec: 16-bit deltas)
    hvar.extend(1u16.to_be_bytes()); // regionIndexCount
    hvar.extend(0u16.to_be_bytes()); // regionIndices[0]
    for _ in 0..num_glyphs {
        hvar.extend(hvar_delta.to_be_bytes());
    }
    tables.insert(*b"HVAR", hvar);

    // gvar: 1 axis, sharedTuplesCount=0, glyphCount=num_glyphs, flags=1 (32-bit offsets)
    // Only `target_gid` has a TupleVariation applying `gvar_dx` to all points!
    let mut glyph_var_data = Vec::new();
    // TupleVariationHeader for target_gid:
    // tupleVariationCount = 1 (0x0001), dataOffset = 4 + 8 = 12 (header 4 + tupleHeader 8)
    // TupleVariationHeader: variationDataSize, tupleIndex=0x8000 (EMBEDDED_PEAK_TUPLE) | 0x0000 (ALL_POINTS), peakTuple=[0x4000]
    let mut delta_data = Vec::new();
    // Packed deltas for X (all points: run of 0 points? No, we need exact point count of target_gid)
    // Let's use SHARED_POINT_NUMBERS=0 (all points) and delta for X = gvar_dx, Y = 0!
    // Wait: in gvar, packed deltas must have `point_count` entries for X and `point_count` for Y.
    // Let's read target_gid's point count from glyf!
    let head = &tables[b"head"];
    let long = u16::from_be_bytes([head[50], head[51]]) != 0;
    let loca = &tables[b"loca"];
    let glyf = &tables[b"glyf"];
    let off = |i: usize| -> usize {
        if long {
            u32::from_be_bytes(loca[i * 4..i * 4 + 4].try_into().unwrap()) as usize
        } else {
            usize::from(u16::from_be_bytes([loca[i * 2], loca[i * 2 + 1]])) * 2
        }
    };
    let g_bytes = &glyf[off(usize::from(target_gid))..off(usize::from(target_gid) + 1)];
    let n_contours = i16::from_be_bytes([g_bytes[0], g_bytes[1]]) as usize;
    let last_end = u16::from_be_bytes([
        g_bytes[10 + (n_contours - 1) * 2],
        g_bytes[10 + (n_contours - 1) * 2 + 1],
    ]);
    let pt_count = usize::from(last_end) + 1 + 4; // outline + 4 phantom points
    // Encode X deltas: first `pt_count - 4` points get `gvar_dx`, last 4 phantom points get 0!
    let outline_pts = pt_count - 4;
    if outline_pts > 0 {
        // 16-bit deltas: control byte = 0x40 | (count - 1)
        delta_data.push(0x40 | ((outline_pts - 1) as u8));
        for _ in 0..outline_pts {
            delta_data.extend(gvar_dx.to_be_bytes());
        }
    }
    // 4 phantom points X = 0 (zero run: 0x80 | 3)
    delta_data.push(0x80 | 3);
    // All Y deltas = 0 (zero run: 0x80 | (pt_count - 1))
    delta_data.push(0x80 | ((pt_count - 1) as u8));

    let tv_header_size = 6usize; // varDataSize(2) + tupleIndex(2) + peakTuple(2)
    let data_offset = (4 + tv_header_size) as u16;
    glyph_var_data.extend(1u16.to_be_bytes()); // tupleVariationCount = 1
    glyph_var_data.extend(data_offset.to_be_bytes());
    glyph_var_data.extend((delta_data.len() as u16).to_be_bytes());
    glyph_var_data.extend(0x8000u16.to_be_bytes()); // EMBEDDED_PEAK_TUPLE, all points
    glyph_var_data.extend(0x4000i16.to_be_bytes()); // peak = 1.0
    glyph_var_data.extend(delta_data);
    while glyph_var_data.len() % 2 != 0 {
        glyph_var_data.push(0);
    }

    let header_size = 20usize;
    let offsets_size = (usize::from(num_glyphs) + 1) * 4;
    let data_array_offset = (header_size + offsets_size) as u32;
    let mut gvar = Vec::new();
    gvar.extend(1u16.to_be_bytes()); // major
    gvar.extend(0u16.to_be_bytes()); // minor
    gvar.extend(1u16.to_be_bytes()); // axisCount
    gvar.extend(0u16.to_be_bytes()); // sharedTupleCount
    gvar.extend(data_array_offset.to_be_bytes()); // sharedTuplesOffset (unused)
    gvar.extend(num_glyphs.to_be_bytes());
    gvar.extend(1u16.to_be_bytes()); // flags = 1 (32-bit offsets)
    gvar.extend(data_array_offset.to_be_bytes()); // glyphVariationDataArrayOffset
    for gid in 0..=num_glyphs {
        let off = if gid <= target_gid {
            0u32
        } else {
            glyph_var_data.len() as u32
        };
        gvar.extend(off.to_be_bytes());
    }
    gvar.extend(glyph_var_data);
    tables.insert(*b"gvar", gvar);
}

fn shape_pair(
    font_bytes: &[u8],
    a: char,
    b: char,
    vertical: bool,
    features: &[(&[u8; 4], u32)],
) -> (i32, i32) {
    let font = sofel_font::Font::new(font_bytes, 0).unwrap();
    let mut buf = UnicodeBuffer::new();
    buf.push_codepoints(&[u32::from(a), u32::from(b)], 0, None);
    let props = SegmentProperties {
        direction: Some(if vertical {
            sofel_shape::Direction::Ttb
        } else {
            sofel_shape::Direction::Ltr
        }),
        script: None,
        language: None,
    };
    let resolved = props.guess(&buf, None);
    let features: Vec<Feature> = features
        .iter()
        .map(|(tag, val)| Feature::new(Tag(**tag), *val))
        .collect();
    let plan = ShapePlan::new(font.default_instance(), resolved, &features);
    let scale = Scale::new(HbScale::unscaled(&font), 0, 0);
    let out = sofel(font.default_instance(), &scale, &plan, buf);
    let pos = out.glyph_positions();
    (pos[0].x_advance, pos[0].y_advance)
}

#[test]
fn adr0077_i1_v1_compat_and_reject_v2_ops() {
    with_font_bytes(BASE_FONT, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let v1_batch: Batch = serde_json::from_value(json!({
            "version": 1,
            "sha256": sha256(BASE_FONT),
            "face": 0,
            "edits": [
                {"op": "setAdvance", "glyph": {"existing": 1}, "value": 600}
            ]
        }))
        .unwrap();
        let ok = edit(&v1_batch, source, &dir.path().join("v1_ok")).unwrap();
        assert!(ok.font.exists());

        // version: 1 with v2 operation -> rejected with operation number, output not created
        let bad_op_out = dir.path().join("v1_bad_op");
        let bad_op: Batch = serde_json::from_value(json!({
            "version": 1,
            "sha256": sha256(BASE_FONT),
            "face": 0,
            "edits": [
                {"op": "setAdvance", "glyph": {"existing": 1}, "value": 600},
                {"op": "setVerticalAdvance", "glyph": {"existing": 1}, "value": 900}
            ]
        }))
        .unwrap();
        let err = edit(&bad_op, source, &bad_op_out).unwrap_err();
        assert!(err.message.contains("Operation 2"), "{}", err.message);
        assert!(!bad_op_out.exists());

        // version: 1 with axes -> rejected, output not created
        let bad_axes_out = dir.path().join("v1_bad_axes");
        let bad_axes: Batch = serde_json::from_value(json!({
            "version": 1,
            "sha256": sha256(BASE_FONT),
            "face": 0,
            "axes": {"wght": 500.0},
            "edits": []
        }))
        .unwrap();
        assert!(edit(&bad_axes, source, &bad_axes_out).is_err());
        assert!(!bad_axes_out.exists());
    });
}

#[test]
fn adr0077_i2_pair_pos_format1_exception_no_double_apply() {
    let mut tables = read_tables(BASE_FONT);
    let view = inspect(BASE_FONT, 0).unwrap();
    let (&cp_a, &gid_a) = view.characters.iter().next().unwrap();
    let (&cp_b, &gid_b) = view.characters.iter().nth(1).unwrap();
    let ch_a = char::from_u32(cp_a).unwrap();
    let ch_b = char::from_u32(cp_b).unwrap();

    let gpos = build_pair_pos_format2_gpos(*b"kern", gid_a, gid_b, -40, false);
    tables.insert(*b"GPOS", gpos);
    let font_bytes = build_sfnt(tables);
    let orig_view = inspect(&font_bytes, 0).unwrap();
    let orig_class = orig_view
        .conditional_pairs
        .iter()
        .find(|c| matches!(c, PairCondition::Class { .. }))
        .unwrap()
        .clone();

    with_font_bytes(&font_bytes, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let batch: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&font_bytes),
            "face": 0,
            "edits": [
                {"op": "setPair", "left": {"existing": gid_a}, "right": {"existing": gid_b}, "value": -10}
            ]
        }))
        .unwrap();
        let edited = edit(&batch, source, &dir.path().join("out")).unwrap();
        let out_bytes = fs::read(&edited.font).unwrap();
        let out_view = inspect(&out_bytes, 0).unwrap();

        // Original PairPosFormat2 class table is preserved unchanged.
        let out_class = out_view
            .conditional_pairs
            .iter()
            .find(|c| matches!(c, PairCondition::Class { .. }))
            .unwrap();
        assert_eq!(out_class, &orig_class);

        // Preceding/exception PairPosFormat1 stores delta = -10 - (-40) = +30.
        let exception = out_view
            .pairs
            .iter()
            .find(|p| p.left == gid_a && p.right == gid_b)
            .unwrap();
        assert_eq!(exception.x_advance, 30);

        // Shaping result equals target -10 (advance + (-10)), not double-applied.
        let (base_adv, _) = shape_pair(BASE_FONT, ch_a, ch_b, false, &[]);
        let (edited_adv, _) = shape_pair(&out_bytes, ch_a, ch_b, false, &[]);
        assert_eq!(edited_adv - base_adv, -10);
    });
}

#[test]
fn adr0077_i3_vertical_advance_and_vkrn_isolation() {
    let mut tables = read_tables(BASE_FONT);
    add_vertical_tables(&mut tables, 1000);
    let view = inspect(BASE_FONT, 0).unwrap();
    let (&_cp_a, &gid_a) = view.characters.iter().next().unwrap();
    let (&_cp_b, &gid_b) = view.characters.iter().nth(1).unwrap();
    let orig_hmtx = tables[b"hmtx"].clone();
    let gpos = build_pair_pos_format2_gpos(*b"kern", gid_a, gid_b, -25, false);
    tables.insert(*b"GPOS", gpos);
    let font_bytes = build_sfnt(tables);

    with_font_bytes(&font_bytes, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let batch: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&font_bytes),
            "face": 0,
            "edits": [
                {"op": "setVerticalAdvance", "glyph": {"existing": gid_a}, "value": 880},
                {"op": "setVerticalPair", "left": {"existing": gid_a}, "right": {"existing": gid_b}, "value": -60}
            ]
        }))
        .unwrap();
        let edited = edit(&batch, source, &dir.path().join("out")).unwrap();
        let out_bytes = fs::read(&edited.font).unwrap();
        let out_tables = read_tables(&out_bytes);

        // hmtx is untouched.
        assert_eq!(out_tables[b"hmtx"], orig_hmtx);

        // vmtx and vkrn are updated; kern is still -25.
        let out_view = inspect(&out_bytes, 0).unwrap();
        assert_eq!(out_view.glyphs[usize::from(gid_a)].vertical.unwrap().0, 880);
        let vpair = out_view
            .pairs
            .iter()
            .find(|p| p.left == gid_a && p.right == gid_b && p.features.iter().any(|f| f == "vkrn"))
            .unwrap();
        assert_eq!(vpair.y_advance, -60);
        let kclass = out_view
            .conditional_pairs
            .iter()
            .find(|c| matches!(c, PairCondition::Class { .. }))
            .unwrap();
        if let PairCondition::Class { values, .. } = kclass {
            assert_eq!(values[1][1][0].values[2], -25);
        }
    });

    // Missing vhea/vmtx rejects SetVerticalAdvance with operation index.
    let mut no_vert_tables = read_tables(BASE_FONT);
    no_vert_tables.remove(b"vhea");
    no_vert_tables.remove(b"vmtx");
    let no_vert_bytes = build_sfnt(no_vert_tables);
    with_font_bytes(&no_vert_bytes, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let out = dir.path().join("no_vert");
        let batch: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&no_vert_bytes),
            "face": 0,
            "edits": [
                {"op": "setVerticalAdvance", "glyph": {"existing": 1}, "value": 900}
            ]
        }))
        .unwrap();
        let err = edit(&batch, source, &out).unwrap_err();
        assert!(err.message.contains("Operation 1"), "{}", err.message);
        assert!(!out.exists());
    });
}

#[test]
fn adr0077_i4_variable_font_static_instantiation_and_invalid_axis() {
    let mut tables = read_tables(BASE_FONT);
    let view = inspect(BASE_FONT, 0).unwrap();
    let gid = view
        .glyphs
        .iter()
        .find(|g| g.id > 0 && matches!(g.outline, OutlineView::Quadratic { .. }))
        .unwrap()
        .id;
    let base_adv = view.glyphs[usize::from(gid)].advance;
    add_variable_tables(&mut tables, gid, 50, 100);
    let var_bytes = build_sfnt(tables);

    with_font_bytes(&var_bytes, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();

        // Valid axis coordinate wght=650 -> normalized 0.5 -> +50 advance, +25 outline X, static tables only.
        let batch: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&var_bytes),
            "face": 0,
            "axes": {"wght": 650.0},
            "edits": []
        }))
        .unwrap();
        let out = edit(&batch, source, &dir.path().join("inst_650")).unwrap();
        let out_bytes = fs::read(&out.font).unwrap();
        let out_tables = read_tables(&out_bytes);
        assert!(!out_tables.contains_key(b"fvar"));
        assert!(!out_tables.contains_key(b"gvar"));
        assert!(!out_tables.contains_key(b"HVAR"));
        let out_view = inspect(&out_bytes, 0).unwrap();
        assert_eq!(out_view.glyphs[usize::from(gid)].advance, base_adv + 50);

        // Omitted axes -> default instance (wght=400), recorded in edit.json.
        let default_batch: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&var_bytes),
            "face": 0,
            "edits": []
        }))
        .unwrap();
        let def_out = edit(&default_batch, source, &dir.path().join("inst_def")).unwrap();
        let def_bytes = fs::read(&def_out.font).unwrap();
        let def_view = inspect(&def_bytes, 0).unwrap();
        assert_eq!(def_view.glyphs[usize::from(gid)].advance, base_adv);
        let record: Value = serde_json::from_slice(&fs::read(&def_out.record).unwrap()).unwrap();
        assert_eq!(record["default_axes"]["wght"], 400.0);

        // Out-of-range axis -> rejected, output not created.
        let oob_out = dir.path().join("oob");
        let oob: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&var_bytes),
            "face": 0,
            "axes": {"wght": 1200.0},
            "edits": []
        }))
        .unwrap();
        let err = edit(&oob, source, &oob_out).unwrap_err();
        assert!(err.message.contains("wght"), "{}", err.message);
        assert!(!oob_out.exists());

        // Unknown axis -> rejected, output not created.
        let unk_out = dir.path().join("unk");
        let unk: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&var_bytes),
            "face": 0,
            "axes": {"abcd": 1.0},
            "edits": []
        }))
        .unwrap();
        let err = edit(&unk, source, &unk_out).unwrap_err();
        assert!(err.message.contains("abcd"), "{}", err.message);
        assert!(!unk_out.exists());
    });

    // Static font with axes specified -> rejected.
    with_font_bytes(BASE_FONT, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let out = dir.path().join("static_axes");
        let batch: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(BASE_FONT),
            "face": 0,
            "axes": {"wght": 500.0},
            "edits": []
        }))
        .unwrap();
        assert!(edit(&batch, source, &out).is_err());
        assert!(!out.exists());
    });
}

#[test]
fn adr0077_a1_class_kern_and_vertical_batch_roundtrip() {
    let mut tables = read_tables(BASE_FONT);
    add_vertical_tables(&mut tables, 1000);
    let view = inspect(BASE_FONT, 0).unwrap();
    let (&cp_a, &gid_a) = view.characters.iter().next().unwrap();
    let (&cp_b, &gid_b) = view.characters.iter().nth(1).unwrap();
    let ch_a = char::from_u32(cp_a).unwrap();
    let ch_b = char::from_u32(cp_b).unwrap();
    let gpos = build_pair_pos_format2_gpos(*b"vkrn", gid_a, gid_b, -40, true);
    tables.insert(*b"GPOS", gpos);
    let font_bytes = build_sfnt(tables);

    with_font_bytes(&font_bytes, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let batch: Batch = serde_json::from_value(json!({
            "version": 2,
            "sha256": sha256(&font_bytes),
            "face": 0,
            "edits": [
                {"op": "setVerticalAdvance", "glyph": {"existing": gid_a}, "value": 920},
                {"op": "setVerticalPair", "left": {"existing": gid_a}, "right": {"existing": gid_b}, "value": -10}
            ]
        }))
        .unwrap();
        let out = edit(&batch, source, &dir.path().join("roundtrip")).unwrap();
        let out_bytes = fs::read(&out.font).unwrap();
        let out_view = inspect(&out_bytes, 0).unwrap();
        assert_eq!(out_view.glyphs[usize::from(gid_a)].vertical.unwrap().0, 920);
        let vpair = out_view
            .pairs
            .iter()
            .find(|p| p.left == gid_a && p.right == gid_b && p.features.iter().any(|f| f == "vkrn"))
            .unwrap();
        assert_eq!(vpair.y_advance, 30);

        let (_, y_adv) = shape_pair(&out_bytes, ch_a, ch_b, true, &[(b"vkrn", 1)]);
        let (_, base_y_adv) = shape_pair(&font_bytes, ch_a, ch_b, true, &[(b"vkrn", 1)]);
        assert_eq!(base_y_adv, -960);
        assert_eq!(y_adv, -910);
    });
}

#[test]
fn adr0077_a2_variable_font_compose_and_batch() {
    let mut tables = read_tables(BASE_FONT);
    let view = inspect(BASE_FONT, 0).unwrap();
    let gid = view
        .glyphs
        .iter()
        .find(|g| g.id > 0 && matches!(g.outline, OutlineView::Quadratic { .. }))
        .unwrap()
        .id;
    let base_adv = view.glyphs[usize::from(gid)].advance;
    add_variable_tables(&mut tables, gid, 40, 100);
    let var_bytes = build_sfnt(tables);

    with_font_bytes(&var_bytes, |source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let recipe_toml = r#"
family = "Var Composed"

[kanji]
font = "catalog:adr0077"
axes = { wght = 900.0 }

[kana]
font = "catalog:adr0077"
axes = { wght = 900.0 }

[fullwidth-punctuation]
font = "catalog:adr0077"
axes = { wght = 900.0 }

[fullwidth-symbols]
font = "catalog:adr0077"
axes = { wght = 900.0 }

[halfwidth-latin]
font = "catalog:adr0077"
axes = { wght = 900.0 }

[halfwidth-digits]
font = "catalog:adr0077"
axes = { wght = 900.0 }
"#;
        let recipe = Recipe::parse(recipe_toml).unwrap();
        let allocations = allocate(&recipe, &[*source]).unwrap();
        let exported = export(
            &recipe,
            &[*source],
            &allocations,
            &dir.path().join("composed"),
        )
        .unwrap();
        let out_bytes = fs::read(exported.font.as_ref().unwrap()).unwrap();
        let out_tables = read_tables(&out_bytes);
        assert!(!out_tables.contains_key(b"fvar"));
        assert!(!out_tables.contains_key(b"gvar"));
        assert!(!out_tables.contains_key(b"HVAR"));
        let out_view = inspect(&out_bytes, 0).unwrap();
        assert_eq!(out_view.glyphs[usize::from(gid)].advance, base_adv + 100);
    });
}
