//! Fills, color glyphs, `COLR` version 1 and `CPAL` (ADR 0045, カラーグリフ
//! and 色の勾配).

use super::outline::{Matrix, apply, compose, determinant};
use super::{coordinate_out_of_range, svg_unsupported};
use crate::Result;
use sofel_svg::file::{self, GradientStop, Paint, Spread, StopColor, Units};
use std::path::Path;

/// A color of a paint: an RGB color with its `CPAL` alpha in 0..=1, or the
/// text color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Color {
    Rgb([u8; 3], f64),
    Current,
}

/// A color stop: its offset, color and `ColorStop` alpha.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stop {
    offset: f64,
    color: Color,
    alpha: f64,
}

/// What one layer is painted with, in font units.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fill {
    /// A color and the `PaintSolid` alpha.
    Solid(Color, f64),
    Linear {
        stops: Vec<Stop>,
        extend: u8,
        points: [[i16; 2]; 3],
    },
    Radial {
        stops: Vec<Stop>,
        extend: u8,
        /// The focus circle and the outer circle: center and radius.
        circles: [([i16; 2], u16); 2],
        /// The `PaintTransform` around the gradient, in 16.16.
        transform: Option<[i32; 6]>,
    },
}

impl Fill {
    /// The effective opacity of a solid fill.
    fn opacity(&self) -> Option<f64> {
        match self {
            Fill::Solid(Color::Rgb(_, cpal), alpha) => Some(cpal * alpha),
            Fill::Solid(Color::Current, alpha) => Some(*alpha),
            _ => None,
        }
    }
}

/// Whether the fills make a glyph without color: all the same solid color,
/// or all `currentColor`, every one opaque.
pub(crate) fn is_monochrome(fills: &[Fill]) -> bool {
    let key = |fill: &Fill| match fill {
        Fill::Solid(Color::Rgb(rgb, _), _) => Some(Some(*rgb)),
        Fill::Solid(Color::Current, _) => Some(None),
        _ => None,
    };
    fills.iter().all(|fill| fill.opacity() == Some(1.0))
        && fills.windows(2).all(|pair| key(&pair[0]) == key(&pair[1]))
}

fn extend(spread: Spread) -> u8 {
    match spread {
        Spread::Pad => 0,
        Spread::Repeat => 1,
        Spread::Reflect => 2,
    }
}

fn round_i16(value: f64, what: &str) -> Result<i16> {
    let rounded = value.round();
    if (-32768.0..=32767.0).contains(&rounded) {
        Ok(rounded as i16)
    } else {
        Err(coordinate_out_of_range(format!(
            "The gradient {what} {value} is outside -32768 to 32767."
        )))
    }
}

fn round_point(p: [f64; 2], what: &str) -> Result<[i16; 2]> {
    Ok([round_i16(p[0], what)?, round_i16(p[1], what)?])
}

fn round_radius(value: f64) -> Result<u16> {
    let rounded = value.round();
    if (0.0..=65535.0).contains(&rounded) {
        Ok(rounded as u16)
    } else {
        Err(coordinate_out_of_range(format!(
            "The gradient radius {value} is outside 0 to 65535."
        )))
    }
}

fn fixed(value: f64) -> Result<i32> {
    let rounded = (value * 65536.0).round();
    if (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&rounded) {
        Ok(rounded as i32)
    } else {
        Err(coordinate_out_of_range(format!(
            "The PaintTransform value {value} does not fit 16.16."
        )))
    }
}

fn stop_color(color: &StopColor, opacity: f64) -> Color {
    match color {
        StopColor::Rgb(rgb) => Color::Rgb(*rgb, opacity),
        StopColor::CurrentColor => Color::Current,
    }
}

/// A gradient stop as a solid fill.
fn stop_solid(stop: &GradientStop, fill_opacity: f64) -> Fill {
    match stop.color {
        StopColor::Rgb(rgb) => Fill::Solid(Color::Rgb(rgb, stop.opacity), fill_opacity),
        StopColor::CurrentColor => Fill::Solid(Color::Current, fill_opacity * stop.opacity),
    }
}

fn stops(stops: &[GradientStop], fill_opacity: f64) -> Vec<Stop> {
    stops
        .iter()
        .map(|stop| Stop {
            offset: stop.offset,
            color: stop_color(&stop.color, stop.opacity),
            alpha: match stop.color {
                StopColor::Rgb(_) => fill_opacity,
                StopColor::CurrentColor => fill_opacity * stop.opacity,
            },
        })
        .collect()
}

/// The fill of a shape, or `None` for a shape painted with a gradient that
/// has no stops, which is dropped.
pub(crate) fn fill(path: &Path, shape: &file::Shape, conversion: &Matrix) -> Result<Option<Fill>> {
    let opacity = shape.fill_opacity;
    let (units, transform, gradient_stops, name) = match &shape.fill {
        Paint::None => return Ok(None),
        Paint::Solid(rgb) => return Ok(Some(Fill::Solid(Color::Rgb(*rgb, 1.0), opacity))),
        Paint::CurrentColor => return Ok(Some(Fill::Solid(Color::Current, opacity))),
        Paint::Linear(g) => (g.units, g.transform, &g.stops, "linearGradient"),
        Paint::Radial(g) => (g.units, g.transform, &g.stops, "radialGradient"),
    };
    let Some(last) = gradient_stops.last() else {
        return Ok(None);
    };
    // M: the gradient coordinates to font units.
    let mut box_square = true;
    let mut m = compose(&compose(conversion, &shape.transform), &transform);
    if units == Units::ObjectBoundingBox {
        let (min, max) = shape.bounds.as_ref().map_or(((0.0, 0.0), (0.0, 0.0)), |b| {
            ((b.min.x, b.min.y), (b.max.x, b.max.y))
        });
        let (width, height) = (max.0 - min.0, max.1 - min.1);
        box_square = width == height;
        m = compose(&m, &[width, 0.0, 0.0, height, min.0, min.1]);
    }
    let det = determinant(&m);
    if det == 0.0 || !det.is_finite() {
        return Err(svg_unsupported(
            path,
            format!("<{name}> maps to font units with a singular matrix"),
        ));
    }
    if gradient_stops.len() == 1 {
        return Ok(Some(stop_solid(last, opacity)));
    }
    match &shape.fill {
        Paint::Linear(g) => {
            if g.x1 == g.x2 && g.y1 == g.y2 {
                return Ok(Some(stop_solid(last, opacity)));
            }
            let (dx, dy) = (g.x2 - g.x1, g.y2 - g.y1);
            Ok(Some(Fill::Linear {
                stops: stops(gradient_stops, opacity),
                extend: extend(g.spread),
                points: [
                    round_point(apply(&m, [g.x1, g.y1]), "point")?,
                    round_point(apply(&m, [g.x2, g.y2]), "point")?,
                    round_point(apply(&m, [g.x1 - dy, g.y1 + dx]), "point")?,
                ],
            }))
        }
        Paint::Radial(g) => {
            if g.r == 0.0 {
                return Ok(Some(stop_solid(last, opacity)));
            }
            // SVG 1.1: a focus outside the circle moves onto it.
            let (mut fx, mut fy) = (g.fx, g.fy);
            let distance = (fx - g.cx).hypot(fy - g.cy);
            if distance > g.r {
                fx = g.cx + (fx - g.cx) * g.r / distance;
                fy = g.cy + (fy - g.cy) * g.r / distance;
            }
            let [a, b, c, d, e, f] = m;
            let tolerance = 1e-9 * (a.abs() + b.abs() + c.abs() + d.abs());
            let near = |x: f64, y: f64| (x - y).abs() <= tolerance;
            let similar = (near(a, d) && near(b, -c)) || (near(a, -d) && near(b, c));
            let stops = stops(gradient_stops, opacity);
            let extend = extend(g.spread);
            if similar && box_square {
                let scale = det.abs().sqrt();
                Ok(Some(Fill::Radial {
                    stops,
                    extend,
                    circles: [
                        (round_point(apply(&m, [fx, fy]), "center")?, 0),
                        (
                            round_point(apply(&m, [g.cx, g.cy]), "center")?,
                            round_radius(g.r * scale)?,
                        ),
                    ],
                    transform: None,
                }))
            } else {
                let k = det.abs().sqrt();
                let transform = [
                    fixed(a / k)?,
                    fixed(b / k)?,
                    fixed(c / k)?,
                    fixed(d / k)?,
                    fixed(e)?,
                    fixed(f)?,
                ];
                Ok(Some(Fill::Radial {
                    stops,
                    extend,
                    circles: [
                        (round_point([fx * k, fy * k], "center")?, 0),
                        (
                            round_point([g.cx * k, g.cy * k], "center")?,
                            round_radius(g.r * k)?,
                        ),
                    ],
                    transform: Some(transform),
                }))
            }
        }
        _ => unreachable!(),
    }
}

/// The color glyphs of a font: each base glyph with the layer glyphs and
/// their fills, in glyph order.
pub(crate) type ColorGlyphs = Vec<(u16, Vec<(u16, Fill)>)>;

/// The colors of palette 0 as RGBA, in the order they first appear.
#[derive(Default)]
struct Palette(Vec<[u8; 4]>);

impl Palette {
    fn index(&mut self, color: Color) -> u16 {
        let Color::Rgb([r, g, b], alpha) = color else {
            return 0xFFFF;
        };
        let rgba = [r, g, b, (alpha * 255.0).round() as u8];
        match self.0.iter().position(|entry| *entry == rgba) {
            Some(index) => index as u16,
            None => {
                self.0.push(rgba);
                (self.0.len() - 1) as u16
            }
        }
    }
}

fn f2dot14(value: f64) -> [u8; 2] {
    ((value * 16384.0).round() as i16).to_be_bytes()
}

fn u24(value: usize) -> [u8; 3] {
    let bytes = (value as u32).to_be_bytes();
    [bytes[1], bytes[2], bytes[3]]
}

fn color_line(palette: &mut Palette, extend: u8, stops: &[Stop]) -> Vec<u8> {
    let mut bytes = vec![extend];
    bytes.extend((stops.len() as u16).to_be_bytes());
    for stop in stops {
        bytes.extend(f2dot14(stop.offset));
        bytes.extend(palette.index(stop.color).to_be_bytes());
        bytes.extend(f2dot14(stop.alpha));
    }
    bytes
}

/// A paint table and the tables it refers to, laid out after it.
fn paint(palette: &mut Palette, fill: &Fill) -> Vec<u8> {
    match fill {
        Fill::Solid(color, alpha) => {
            let mut bytes = vec![2];
            bytes.extend(palette.index(*color).to_be_bytes());
            bytes.extend(f2dot14(*alpha));
            bytes
        }
        Fill::Linear {
            stops,
            extend,
            points,
        } => {
            let mut bytes = vec![4];
            bytes.extend(u24(16));
            for value in points.iter().flatten() {
                bytes.extend(value.to_be_bytes());
            }
            bytes.extend(color_line(palette, *extend, stops));
            bytes
        }
        Fill::Radial {
            stops,
            extend,
            circles,
            transform,
        } => {
            let mut radial = vec![6];
            radial.extend(u24(16));
            for ([x, y], radius) in circles {
                radial.extend(x.to_be_bytes());
                radial.extend(y.to_be_bytes());
                radial.extend(radius.to_be_bytes());
            }
            radial.extend(color_line(palette, *extend, stops));
            match transform {
                None => radial,
                Some(matrix) => {
                    let mut bytes = vec![12];
                    bytes.extend(u24(7 + 24));
                    bytes.extend(u24(7));
                    for value in matrix {
                        bytes.extend(value.to_be_bytes());
                    }
                    bytes.extend(radial);
                    bytes
                }
            }
        }
    }
}

/// `COLR` version 1 with a `PaintColrLayers` for each base glyph, and the
/// `CPAL` of its colors.
pub(crate) fn tables(glyphs: &ColorGlyphs) -> (Vec<u8>, Vec<u8>) {
    let mut palette = Palette::default();
    let mut layers: Vec<Vec<u8>> = Vec::new();
    let mut bases = Vec::new();
    for (base, glyph_layers) in glyphs {
        bases.push((*base, layers.len() as u32, glyph_layers.len() as u8));
        for (layer, fill) in glyph_layers {
            let mut bytes = vec![10];
            bytes.extend(u24(6));
            bytes.extend(layer.to_be_bytes());
            bytes.extend(paint(&mut palette, fill));
            layers.push(bytes);
        }
    }
    let header = 34usize;
    let mut base_list = (bases.len() as u32).to_be_bytes().to_vec();
    let records = 4 + 6 * bases.len();
    for (index, (glyph, _, _)) in bases.iter().enumerate() {
        base_list.extend(glyph.to_be_bytes());
        base_list.extend(((records + 6 * index) as u32).to_be_bytes());
    }
    for (_, first, count) in &bases {
        base_list.push(1);
        base_list.push(*count);
        base_list.extend(first.to_be_bytes());
    }
    let mut layer_list = (layers.len() as u32).to_be_bytes().to_vec();
    let mut offset = 4 + 4 * layers.len();
    for layer in &layers {
        layer_list.extend((offset as u32).to_be_bytes());
        offset += layer.len();
    }
    layer_list.extend(layers.concat());
    let mut colr = vec![0, 1, 0, 0];
    colr.extend([0; 10]);
    colr.extend((header as u32).to_be_bytes());
    colr.extend(((header + base_list.len()) as u32).to_be_bytes());
    colr.extend([0; 12]);
    colr.extend(base_list);
    colr.extend(layer_list);

    if palette.0.is_empty() {
        palette.0.push([0, 0, 0, 255]);
    }
    let count = palette.0.len() as u16;
    let mut cpal = Vec::new();
    for value in [0, count, 1, count] {
        cpal.extend(value.to_be_bytes());
    }
    cpal.extend(14u32.to_be_bytes());
    cpal.extend(0u16.to_be_bytes());
    for [r, g, b, a] in &palette.0 {
        cpal.extend([*b, *g, *r, *a]);
    }
    (colr, cpal)
}
