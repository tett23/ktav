//! Static instantiation of variable fonts (`fvar` / `avar` / `gvar` / `HVAR` / `VVAR`).

use crate::compose_ttf::sfnt;
use crate::font_data::{Face, GlyphId};
use crate::glyphs::edit::{OutGlyph, glyf, tables};
use crate::{Error, Result};
use sofel_font::Font;
use sofel_font::read::{GlyphId as SofelGlyphId, Tag};
use sofel_font::var::gvar::{HbScratch, Point};
use sofel_font::var::{Location, Variation};
use std::collections::BTreeMap;

/// A statically instantiated variable font.
pub(crate) struct Instantiated {
    pub(crate) bytes: Vec<u8>,
    /// Default axis coordinates used when no axis coordinates were supplied.
    pub(crate) default_axes: BTreeMap<String, f64>,
}

fn invalid_axes(message: impl Into<String>) -> Error {
    Error::new("invalid_axes", message)
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_source", message)
}

fn fixed_to_f64(bits: i32) -> f64 {
    f64::from(bits) / 65536.0
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    data.get(at..at + 2)
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .ok_or_else(|| unsupported("A font table is truncated."))
}

fn i16_at(data: &[u8], at: usize) -> Result<i16> {
    u16_at(data, at).map(|value| value as i16)
}

fn clamp_u16(value: f32) -> u16 {
    value.round().clamp(0.0, f64::from(u16::MAX) as f32) as u16
}

fn clamp_i16(value: f32) -> i16 {
    value
        .round()
        .clamp(f64::from(i16::MIN) as f32, f64::from(i16::MAX) as f32) as i16
}

/// Resolved variation coordinates for a variable font.
pub(crate) struct ResolvedAxes {
    pub(crate) variations: Vec<Variation>,
    pub(crate) default_axes: BTreeMap<String, f64>,
}

/// Validates variation axis coordinates against `face` and returns the
/// resolved axes if `face` is a variable font (`fvar`).
/// Returns `Ok(None)` for static fonts when no axis coordinates are given.
pub(crate) fn resolve_axes(
    face: &Face<'_>,
    axes: Option<&BTreeMap<String, f64>>,
) -> Result<Option<ResolvedAxes>> {
    let Ok(fvar) = face.fvar() else {
        if axes.is_some_and(|map| !map.is_empty()) {
            return Err(invalid_axes(
                "Axis coordinates cannot be specified for a static font.",
            ));
        }
        return Ok(None);
    };

    let fvar_axes: Vec<(String, Tag, f64, f64, f64)> = fvar
        .axes()
        .map(|axis| {
            (
                axis.tag.to_string(),
                Tag(axis.tag.0),
                fixed_to_f64(axis.min.0),
                fixed_to_f64(axis.default.0),
                fixed_to_f64(axis.max.0),
            )
        })
        .collect();

    if let Some(requested) = axes {
        let available: Vec<&str> = fvar_axes.iter().map(|(tag, ..)| tag.as_str()).collect();
        for (key, &value) in requested {
            let Some((_, _, min, _, max)) = fvar_axes.iter().find(|(tag, ..)| tag == key) else {
                return Err(invalid_axes(format!(
                    "Unknown variation axis {key:?}; available axes: {}.",
                    available.join(", ")
                )));
            };
            if !value.is_finite() || value < *min || value > *max {
                return Err(invalid_axes(format!(
                    "Axis {key:?} value {value} is outside the allowed range {min}..={max}."
                )));
            }
        }
    }

    let used_default = axes.is_none_or(|map| map.is_empty());
    let mut variations = Vec::with_capacity(fvar_axes.len());
    let mut default_axes = BTreeMap::new();
    for (tag_str, tag, _, default, _) in fvar_axes {
        let value = axes
            .and_then(|map| map.get(&tag_str).copied())
            .unwrap_or(default);
        variations.push(Variation {
            tag,
            value: value as f32,
        });
        if used_default {
            default_axes.insert(tag_str, default);
        }
    }

    Ok(Some(ResolvedAxes {
        variations,
        default_axes,
    }))
}

fn encode_composite(components: &[glyf::Component], bounds: [i16; 4]) -> Result<Vec<u8>> {
    const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
    const WE_HAVE_A_SCALE: u16 = 0x0008;
    const MORE_COMPONENTS: u16 = 0x0020;
    const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
    const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;
    const WE_HAVE_INSTRUCTIONS: u16 = 0x0100;

    let mut out = Vec::new();
    out.extend((-1i16).to_be_bytes());
    for coordinate in bounds {
        out.extend(coordinate.to_be_bytes());
    }
    let last = components.len().saturating_sub(1);
    for (index, component) in components.iter().enumerate() {
        let mut flags = component.flags
            & !(ARG_1_AND_2_ARE_WORDS
                | WE_HAVE_A_SCALE
                | MORE_COMPONENTS
                | WE_HAVE_AN_X_AND_Y_SCALE
                | WE_HAVE_A_TWO_BY_TWO
                | WE_HAVE_INSTRUCTIONS);
        if index < last {
            flags |= MORE_COMPONENTS;
        }
        let words =
            i8::try_from(component.args.0).is_err() || i8::try_from(component.args.1).is_err();
        if words {
            flags |= ARG_1_AND_2_ARE_WORDS;
        }
        let [xx, yx, xy, yy] = component.matrix;
        let is_identity = (xx - 1.0).abs() < 1e-6
            && yx.abs() < 1e-6
            && xy.abs() < 1e-6
            && (yy - 1.0).abs() < 1e-6;
        let is_uniform =
            !is_identity && yx.abs() < 1e-6 && xy.abs() < 1e-6 && (xx - yy).abs() < 1e-6;
        let is_xy_scale = !is_identity && !is_uniform && yx.abs() < 1e-6 && xy.abs() < 1e-6;
        if is_uniform {
            flags |= WE_HAVE_A_SCALE;
        } else if is_xy_scale {
            flags |= WE_HAVE_AN_X_AND_Y_SCALE;
        } else if !is_identity {
            flags |= WE_HAVE_A_TWO_BY_TWO;
        }
        out.extend(flags.to_be_bytes());
        out.extend(component.glyph.to_be_bytes());
        if words {
            let a0 = i16::try_from(component.args.0)
                .map_err(|_| unsupported("Composite glyph offset exceeds i16."))?;
            let a1 = i16::try_from(component.args.1)
                .map_err(|_| unsupported("Composite glyph offset exceeds i16."))?;
            out.extend(a0.to_be_bytes());
            out.extend(a1.to_be_bytes());
        } else {
            out.push(component.args.0 as i8 as u8);
            out.push(component.args.1 as i8 as u8);
        }
        let f2dot14 = |value: f64| -> [u8; 2] {
            ((value * 16384.0).round().clamp(-32768.0, 32767.0) as i16).to_be_bytes()
        };
        if is_uniform {
            out.extend(f2dot14(xx));
        } else if is_xy_scale {
            out.extend(f2dot14(xx));
            out.extend(f2dot14(yy));
        } else if !is_identity {
            out.extend(f2dot14(xx));
            out.extend(f2dot14(yx));
            out.extend(f2dot14(xy));
            out.extend(f2dot14(yy));
        }
    }
    Ok(out)
}

/// Instantiates a variable font at `axes` (or its default coordinates when
/// `axes` is `None` or empty) and returns a static SFNT font without
/// `fvar` / `avar` / `gvar` / `HVAR` / `VVAR` / `MVAR` / `cvar`.
///
/// Returns `Ok(None)` when the font is already static and `axes` is empty.
pub(crate) fn instantiate(
    bytes: &[u8],
    face_index: u32,
    axes: Option<&BTreeMap<String, f64>>,
) -> Result<Option<Instantiated>> {
    let read = |error: crate::font_data::FontError| unsupported(error.to_string());
    let face = Face::from_index(bytes, face_index).map_err(read)?;
    let Some(ResolvedAxes {
        variations,
        default_axes,
    }) = resolve_axes(&face, axes)?
    else {
        return Ok(None);
    };

    if face.has(b"CFF2") || !face.has(b"glyf") || !face.has(b"loca") {
        return Err(unsupported(
            "Variable font static instantiation requires glyf/loca outlines.",
        ));
    }

    let sf_font = Font::new(bytes, face_index)
        .map_err(|error| unsupported(format!("Unable to open variable font: {error:?}")))?;
    let location = Location::new(&sf_font, None, &variations);
    let instance = sf_font.instance(&location);

    let count = u16::try_from(face.num_glyphs().map_err(read)?)
        .map_err(|_| unsupported("Too many glyphs."))?;
    let head = face
        .table_data(b"head")
        .ok_or_else(|| unsupported("The font has no head table."))?;
    let hhea = face
        .table_data(b"hhea")
        .ok_or_else(|| unsupported("The font has no hhea table."))?;
    let hmtx = face.hmtx().map_err(read)?;
    let vmtx = match (face.table_data(b"vhea"), face.table_data(b"vmtx")) {
        (Some(_), Some(_)) => Some(face.vmtx().map_err(read)?),
        _ => None,
    };
    let loca = face
        .table_data(b"loca")
        .ok_or_else(|| unsupported("The font has no loca table."))?;
    let glyf_table = face
        .table_data(b"glyf")
        .ok_or_else(|| unsupported("The font has no glyf table."))?;
    let raw_glyphs = glyf::read(head, loca, glyf_table, count)?;
    let has_hvar = face.has(b"HVAR");
    let has_vvar = face.has(b"VVAR");
    let default_v_advance = i16_at(hhea, 4)?.saturating_sub(i16_at(hhea, 6)?).max(0) as u16;

    let mut scratch = HbScratch::default();
    let mut budget = i64::MAX / 4;
    let mut parsed_glyphs = Vec::with_capacity(usize::from(count));
    let mut glyf_bytes = Vec::with_capacity(usize::from(count));
    let mut advances = Vec::with_capacity(usize::from(count));
    let mut lsbs = Vec::with_capacity(usize::from(count));
    let mut verticals = Vec::with_capacity(usize::from(count));

    for (index, raw) in raw_glyphs.iter().enumerate() {
        let gid = index as u16;
        let glyph_id = GlyphId::from(gid);
        let sofel_gid = SofelGlyphId(u32::from(gid));
        let old_adv = hmtx.advance(glyph_id).unwrap_or(0);
        let old_lsb = hmtx.side_bearing(glyph_id).unwrap_or(0);
        let (old_v_adv, old_tsb) = vmtx
            .as_ref()
            .map(|m| {
                (
                    m.advance(glyph_id).unwrap_or(default_v_advance),
                    m.side_bearing(glyph_id).unwrap_or(0),
                )
            })
            .unwrap_or((default_v_advance, 0));
        let old_box = glyf::header_box(raw).unwrap_or([0; 4]);
        let pp_left = f32::from(old_box[0]) - f32::from(old_lsb);
        let pp_right = pp_left + f32::from(old_adv);
        let pp_top = f32::from(old_box[3]) + f32::from(old_tsb);
        let pp_bottom = pp_top - f32::from(old_v_adv);
        let phantoms = [
            Point {
                x: pp_left,
                y: 0.0,
                end: false,
            },
            Point {
                x: pp_right,
                y: 0.0,
                end: false,
            },
            Point {
                x: 0.0,
                y: pp_top,
                end: false,
            },
            Point {
                x: 0.0,
                y: pp_bottom,
                end: false,
            },
        ];

        let parsed = glyf::parse(raw)?;
        let mut points = Vec::new();
        let phantom_only = match &parsed {
            glyf::Parsed::Empty => true,
            glyf::Parsed::Simple { contours, .. } => {
                for contour in contours {
                    let last = contour.len().saturating_sub(1);
                    for (pt_idx, &(x, y, _)) in contour.iter().enumerate() {
                        points.push(Point {
                            x: x as f32,
                            y: y as f32,
                            end: pt_idx == last,
                        });
                    }
                }
                false
            }
            glyf::Parsed::Composite(components) => {
                for component in components {
                    let (x, y) = if component.flags & glyf::ARGS_ARE_XY_VALUES != 0 {
                        (component.args.0 as f32, component.args.1 as f32)
                    } else {
                        (0.0, 0.0)
                    };
                    points.push(Point { x, y, end: false });
                }
                false
            }
        };
        let point_count = points.len();
        points.extend_from_slice(&phantoms);
        let _ = instance
            .apply_gvar_hb(
                u32::from(gid),
                &mut points,
                &mut scratch,
                phantom_only,
                &mut budget,
            )
            .map_err(|error| {
                unsupported(format!("gvar evaluation failed for glyph {gid}: {error:?}"))
            })?;
        let out_phantoms = &points[point_count..point_count + 4];

        let (updated_parsed, encoded) = match parsed {
            glyf::Parsed::Empty => (glyf::Parsed::Empty, Vec::new()),
            glyf::Parsed::Simple { contours, overlap } => {
                let mut cursor = 0;
                let mut new_contours = Vec::with_capacity(contours.len());
                let mut i16_contours = Vec::with_capacity(contours.len());
                let mut bounds: Option<[i16; 4]> = None;
                for contour in contours {
                    let mut new_contour = Vec::with_capacity(contour.len());
                    let mut i16_contour = Vec::with_capacity(contour.len());
                    for &(_, _, on_curve) in &contour {
                        let p = points[cursor];
                        cursor += 1;
                        let ix = clamp_i16(p.x);
                        let iy = clamp_i16(p.y);
                        bounds = Some(match bounds {
                            Some([x0, y0, x1, y1]) => {
                                [x0.min(ix), y0.min(iy), x1.max(ix), y1.max(iy)]
                            }
                            None => [ix, iy, ix, iy],
                        });
                        new_contour.push((f64::from(ix), f64::from(iy), on_curve));
                        i16_contour.push((ix, iy, on_curve));
                    }
                    new_contours.push(new_contour);
                    i16_contours.push(i16_contour);
                }
                let encoded =
                    glyf::encode_simple(&i16_contours, overlap, bounds.unwrap_or([0; 4]))?;
                (
                    glyf::Parsed::Simple {
                        contours: new_contours,
                        overlap,
                    },
                    encoded,
                )
            }
            glyf::Parsed::Composite(mut components) => {
                for (i, component) in components.iter_mut().enumerate() {
                    if component.flags & glyf::ARGS_ARE_XY_VALUES != 0 {
                        component.args = (points[i].x.round() as i32, points[i].y.round() as i32);
                    }
                }
                (glyf::Parsed::Composite(components), Vec::new())
            }
        };

        let h_adv = if has_hvar {
            instance.advance(sofel_gid).min(u32::from(u16::MAX)) as u16
        } else {
            clamp_u16(out_phantoms[1].x - out_phantoms[0].x)
        };
        let v_adv = if has_vvar {
            instance.v_advance(sofel_gid).clamp(0, i32::from(u16::MAX)) as u16
        } else {
            clamp_u16(out_phantoms[2].y - out_phantoms[3].y)
        };

        parsed_glyphs.push((updated_parsed, out_phantoms[0].x, out_phantoms[2].y));
        glyf_bytes.push(encoded);
        advances.push(h_adv);
        lsbs.push(old_lsb);
        verticals.push((v_adv, old_tsb));
    }

    // Resolve composite glyph bounding boxes and encode composites now that all
    // simple glyphs are instantiated.
    let parsed_only: Vec<glyf::Parsed> = parsed_glyphs.iter().map(|(p, _, _)| p.clone()).collect();
    let mut out_glyphs = Vec::with_capacity(usize::from(count));
    for (index, (parsed, pp0_x, pp2_y)) in parsed_glyphs.iter().enumerate() {
        let bounds = match parsed {
            glyf::Parsed::Empty => None,
            glyf::Parsed::Simple { .. } => glyf::header_box(&glyf_bytes[index]),
            glyf::Parsed::Composite(components) => {
                let lookup = |id: u16| {
                    parsed_only
                        .get(usize::from(id))
                        .cloned()
                        .ok_or_else(|| unsupported("Missing composite component glyph."))
                };
                let expanded = glyf::expanded(index as u16, &lookup, 0)?;
                let b = glyf::bounds(&expanded).map(|[x0, y0, x1, y1]| {
                    [
                        clamp_i16(x0 as f32),
                        clamp_i16(y0 as f32),
                        clamp_i16(x1 as f32),
                        clamp_i16(y1 as f32),
                    ]
                });
                glyf_bytes[index] = encode_composite(components, b.unwrap_or([0; 4]))?;
                b
            }
        };
        let lsb = match bounds {
            Some(b) => clamp_i16(f32::from(b[0]) - pp0_x),
            None => lsbs[index],
        };
        let vertical = vmtx.as_ref().map(|_| {
            let (v_adv, old_tsb) = verticals[index];
            let tsb = match bounds {
                Some(b) => clamp_i16(pp2_y - f32::from(b[3])),
                None => old_tsb,
            };
            (v_adv, tsb)
        });
        out_glyphs.push(OutGlyph {
            advance: advances[index],
            lsb,
            bounds,
            vertical,
        });
    }

    let union = out_glyphs
        .iter()
        .filter_map(|glyph| glyph.bounds)
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })
        .unwrap_or_default();
    let (loca_out, glyf_out, loca_format) = glyf::write(&glyf_bytes);
    let (hmtx_out, hhea_out) = tables::horizontal(hhea, &out_glyphs)?;
    let head_out = tables::head(head, union, Some(loca_format), None);

    let mut out_tables: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    for record in face.records() {
        let tag = record.tag.0;
        if matches!(
            &tag,
            b"fvar"
                | b"avar"
                | b"gvar"
                | b"HVAR"
                | b"VVAR"
                | b"MVAR"
                | b"cvar"
                | b"DSIG"
                | b"glyf"
                | b"loca"
                | b"head"
                | b"hmtx"
                | b"hhea"
                | b"vmtx"
                | b"vhea"
        ) {
            continue;
        }
        if let Some(data) = face.table_data(&tag) {
            out_tables.push((tag, data.to_vec()));
        }
    }
    out_tables.push((*b"head", head_out));
    out_tables.push((*b"hhea", hhea_out));
    out_tables.push((*b"hmtx", hmtx_out));
    out_tables.push((*b"loca", loca_out));
    out_tables.push((*b"glyf", glyf_out));
    if let Some(vhea) = face.table_data(b"vhea")
        && vmtx.is_some()
    {
        let (vmtx_out, vhea_out) = tables::vertical(vhea, &out_glyphs)?;
        out_tables.push((*b"vhea", vhea_out));
        out_tables.push((*b"vmtx", vmtx_out));
    }

    let version = face.sfnt_version().to_be_bytes();
    let bytes = sfnt(version, out_tables)?;
    Ok(Some(Instantiated {
        bytes,
        default_axes,
    }))
}
