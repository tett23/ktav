//! SVG shapes in font units (ADR 0045, SVG の読み方 to 単色の輪郭のまとめ方).

use super::{coordinate_out_of_range, svg_unreadable, svg_unsupported};
use crate::Result;
use crate::compose_cff::{self, CffGlyph};
use sofel_svg::file::{self, ElementKind, FillRule, Paint, Point};
use std::path::Path;

/// An affine map in SVG order: `(x, y)` goes to
/// `(a·x + c·y + e, b·x + d·y + f)`.
pub(crate) type Matrix = [f64; 6];

pub(crate) fn compose(outer: &Matrix, inner: &Matrix) -> Matrix {
    let [a, b, c, d, e, f] = *outer;
    let [g, h, i, j, k, l] = *inner;
    [
        a * g + c * h,
        b * g + d * h,
        a * i + c * j,
        b * i + d * j,
        a * k + c * l + e,
        b * k + d * l + f,
    ]
}

pub(crate) fn apply(m: &Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

pub(crate) fn determinant(m: &Matrix) -> f64 {
    m[0] * m[3] - m[1] * m[2]
}

/// One outline command in font units.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Segment {
    Move([f64; 2]),
    Line([f64; 2]),
    Quad([[f64; 2]; 2]),
    Cubic([[f64; 2]; 3]),
}

/// One contour starts with a move and closes implicitly.
pub(crate) type Contour = Vec<Segment>;

/// A shape that is drawn: its contours, oriented with a positive area, and
/// what fills it.
pub(crate) struct Drawn {
    pub(crate) contours: Vec<Contour>,
    pub(crate) shape: file::Shape,
}

/// A read SVG file: the map from its coordinates to font units and the
/// shapes that are drawn, in document order.
pub(crate) struct Glyph {
    pub(crate) conversion: Matrix,
    pub(crate) width: f64,
    pub(crate) shapes: Vec<Drawn>,
}

/// The conversion of ADR 0045 (座標の換算) for a `viewBox`.
fn conversion(view_box: &file::ViewBox, ascender: i16, descender: i16) -> Matrix {
    let s = f64::from(i32::from(ascender) - i32::from(descender)) / view_box.height;
    [
        s,
        0.0,
        0.0,
        -s,
        -view_box.min_x * s,
        f64::from(descender) + (view_box.min_y + view_box.height) * s,
    ]
}

/// Reads an SVG file (ADR 0045). Gradients with no stops are not resolved
/// here; [`super::color`] drops their shapes.
pub(crate) fn read(path: &Path, data: &[u8], ascender: i16, descender: i16) -> Result<Glyph> {
    let document = file::parse(data).map_err(|error| svg_error(path, &error))?;
    let conversion = conversion(&document.view_box, ascender, descender);
    let mut shapes = Vec::new();
    for shape in document.shapes {
        let name = element_name(shape.element);
        if shape.fill_rule == FillRule::EvenOdd {
            return Err(svg_unsupported(
                path,
                format!("<{name}> has fill-rule=\"evenodd\"; only nonzero is accepted"),
            ));
        }
        if matches!(shape.fill, Paint::None) {
            continue;
        }
        let mut contours = contours(&shape.segments, &conversion);
        if degenerate(&shape, &contours) {
            continue;
        }
        let area: f64 = contours.iter().map(|contour| signed_area(contour)).sum();
        let (low, high) = extent(&contours);
        let scale = (high[0] - low[0]).max(high[1] - low[1]).max(1.0);
        if area.abs() <= 1e-9 * scale * scale {
            return Err(svg_unsupported(
                path,
                format!(
                    "<{name}> has outlines whose signed areas sum to 0, so its direction is undefined"
                ),
            ));
        }
        if area < 0.0 {
            contours = contours.iter().map(|contour| reversed(contour)).collect();
        }
        shapes.push(Drawn { contours, shape });
    }
    Ok(Glyph {
        conversion,
        width: document.view_box.width * conversion[0],
        shapes,
    })
}

pub(crate) fn element_name(kind: ElementKind) -> &'static str {
    match kind {
        ElementKind::Path => "path",
        ElementKind::Rect => "rect",
        ElementKind::Circle => "circle",
        ElementKind::Ellipse => "ellipse",
        ElementKind::Polygon => "polygon",
        ElementKind::Polyline => "polyline",
    }
}

fn svg_error(path: &Path, error: &file::Error) -> crate::Error {
    use file::ErrorKind;
    let what = match &error.attribute {
        Some(attribute) if error.element.is_empty() => format!("the attribute {attribute}"),
        Some(attribute) => format!("<{}> {attribute}", error.element),
        None if error.element.is_empty() => "the document".to_owned(),
        None => format!("<{}>", error.element),
    };
    let reason = match error.kind {
        ErrorKind::Malformed => "is not well-formed XML or not an SVG document",
        ErrorKind::UnsupportedElement => "is an element outside ADR 0045's range",
        ErrorKind::UnsupportedAttribute => "is an attribute outside ADR 0045's range",
        ErrorKind::InvalidValue => "has a value outside ADR 0045's range",
        ErrorKind::MissingAttribute => "lacks a required attribute",
        ErrorKind::MissingReference => "refers to an element that does not exist",
        ErrorKind::CircularReference => "refers back to itself",
        ErrorKind::TooComplex => "exceeds the nesting, element or expansion limits",
    };
    let message = format!("{what} {reason} (byte {})", error.offset);
    let view_box = error.attribute.as_deref() == Some("viewBox");
    match error.kind {
        ErrorKind::Malformed => svg_unreadable(path, message),
        ErrorKind::MissingAttribute | ErrorKind::InvalidValue if view_box => {
            svg_unreadable(path, message)
        }
        _ => svg_unsupported(path, message),
    }
}

fn two_thirds(from: [f64; 2], control: [f64; 2]) -> [f64; 2] {
    std::array::from_fn(|axis| from[axis] + (control[axis] - from[axis]) * (2.0 / 3.0))
}

/// The contours of sofel-svg's segments mapped to font units. A drawing
/// command after `Z` starts at the start of the closed subpath, and
/// subpaths that draw nothing are left out.
fn contours(segments: &[file::Segment], conversion: &Matrix) -> Vec<Contour> {
    let map = |p: Point| apply(conversion, [p.x, p.y]);
    let mut out: Vec<Contour> = Vec::new();
    let mut start = [0.0; 2];
    let mut closed = false;
    for segment in segments {
        if closed && !matches!(segment, file::Segment::Move(_) | file::Segment::Close) {
            out.push(vec![Segment::Move(start)]);
        }
        closed = false;
        match *segment {
            file::Segment::Move(p) => {
                start = map(p);
                out.push(vec![Segment::Move(start)]);
            }
            file::Segment::Line(p) => {
                push(&mut out, start, Segment::Line(map(p)));
            }
            file::Segment::Quad(c, p) => {
                push(&mut out, start, Segment::Quad([map(c), map(p)]));
            }
            file::Segment::Cubic(c1, c2, p) => {
                push(&mut out, start, Segment::Cubic([map(c1), map(c2), map(p)]));
            }
            file::Segment::Close => closed = true,
        }
    }
    out.retain(|contour| contour.len() > 1);
    out
}

fn push(out: &mut Vec<Contour>, start: [f64; 2], segment: Segment) {
    if out.is_empty() {
        out.push(vec![Segment::Move(start)]);
    }
    out.last_mut().unwrap().push(segment);
}

fn end(segment: &Segment) -> [f64; 2] {
    match segment {
        Segment::Move(p) | Segment::Line(p) | Segment::Quad([_, p]) | Segment::Cubic([_, _, p]) => {
            *p
        }
    }
}

/// Cubic commands for the CFF writer and the existing SVG editing rules.
pub(crate) fn cff_segments(contour: &[Segment]) -> impl Iterator<Item = compose_cff::Segment> + '_ {
    contour.iter().scan([0.0; 2], |current, segment| {
        let converted = match *segment {
            Segment::Move(p) => compose_cff::Segment::Move(p),
            Segment::Line(p) => compose_cff::Segment::Line(p),
            Segment::Quad([c, p]) => {
                compose_cff::Segment::Cubic([two_thirds(*current, c), two_thirds(p, c), p])
            }
            Segment::Cubic(points) => compose_cff::Segment::Cubic(points),
        };
        *current = end(segment);
        Some(converted)
    })
}

fn points(
    segments: impl IntoIterator<Item = compose_cff::Segment>,
) -> impl Iterator<Item = [f64; 2]> {
    segments.into_iter().flat_map(|segment| match segment {
        compose_cff::Segment::Move(p) | compose_cff::Segment::Line(p) => vec![p],
        compose_cff::Segment::Cubic(points) => points.to_vec(),
    })
}

fn extent(contours: &[Contour]) -> ([f64; 2], [f64; 2]) {
    points(contours.iter().flat_map(|contour| cff_segments(contour))).fold(
        ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
        |(low, high), p| {
            (
                [low[0].min(p[0]), low[1].min(p[1])],
                [high[0].max(p[0]), high[1].max(p[1])],
            )
        },
    )
}

/// Whether a shape is degenerate in its input form (ADR 0045, 落とす図形).
fn degenerate(shape: &file::Shape, contours: &[Contour]) -> bool {
    match shape.element {
        ElementKind::Rect | ElementKind::Circle | ElementKind::Ellipse => {
            shape.bounds.as_ref().is_none_or(|bounds| {
                bounds.max.x - bounds.min.x == 0.0 || bounds.max.y - bounds.min.y == 0.0
            })
        }
        ElementKind::Path | ElementKind::Polygon | ElementKind::Polyline => {
            // Collinearity is kept by any map that is not singular; a
            // singular transform leaves the shape to the area check.
            determinant(&shape.transform) != 0.0 && collinear(contours)
        }
    }
}

fn collinear(contours: &[Contour]) -> bool {
    let all: Vec<[f64; 2]> =
        points(contours.iter().flat_map(|contour| cff_segments(contour))).collect();
    let Some(&first) = all.first() else {
        return true;
    };
    let distance = |p: [f64; 2]| (p[0] - first[0]).hypot(p[1] - first[1]);
    let Some(&far) = all
        .iter()
        .max_by(|a, b| distance(**a).total_cmp(&distance(**b)))
    else {
        return true;
    };
    let length = distance(far);
    if length == 0.0 {
        return true;
    }
    let direction = [(far[0] - first[0]) / length, (far[1] - first[1]) / length];
    all.iter().all(|p| {
        ((p[0] - first[0]) * direction[1] - (p[1] - first[1]) * direction[0]).abs()
            <= 1e-9 * length.max(1.0)
    })
}

/// The signed area of a contour, closed with a line, counterclockwise
/// positive. A cubic curve's `x·y' − y·x'` has degree 5, so three
/// Gauss–Legendre nodes integrate it exactly.
pub(crate) fn signed_area(contour: &[Segment]) -> f64 {
    let mut current = [0.0; 2];
    let mut start = [0.0; 2];
    let mut twice = 0.0;
    let line = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - b[0] * a[1];
    for segment in cff_segments(contour) {
        match segment {
            compose_cff::Segment::Move(p) => {
                start = p;
                current = p;
            }
            compose_cff::Segment::Line(p) => {
                twice += line(current, p);
                current = p;
            }
            compose_cff::Segment::Cubic([c1, c2, p]) => {
                let nodes = [
                    (0.5 - 0.5 * (0.6f64).sqrt(), 5.0 / 18.0),
                    (0.5, 8.0 / 18.0),
                    (0.5 + 0.5 * (0.6f64).sqrt(), 5.0 / 18.0),
                ];
                let p0 = current;
                for (t, weight) in nodes {
                    let u = 1.0 - t;
                    let at = |axis: usize| {
                        u * u * u * p0[axis]
                            + 3.0 * u * u * t * c1[axis]
                            + 3.0 * u * t * t * c2[axis]
                            + t * t * t * p[axis]
                    };
                    let derivative = |axis: usize| {
                        3.0 * u * u * (c1[axis] - p0[axis])
                            + 6.0 * u * t * (c2[axis] - c1[axis])
                            + 3.0 * t * t * (p[axis] - c2[axis])
                    };
                    twice += weight * (at(0) * derivative(1) - at(1) * derivative(0));
                }
                current = p;
            }
        }
    }
    twice += line(current, start);
    twice / 2.0
}

/// The same contour drawn the other way: it starts at the last point.
pub(crate) fn reversed(contour: &[Segment]) -> Contour {
    let ends: Vec<[f64; 2]> = contour.iter().map(end).collect();
    let mut out = vec![Segment::Move(*ends.last().unwrap())];
    for i in (1..contour.len()).rev() {
        out.push(match contour[i] {
            Segment::Quad([c, _]) => Segment::Quad([c, ends[i - 1]]),
            Segment::Cubic([c1, c2, _]) => Segment::Cubic([c2, c1, ends[i - 1]]),
            _ => Segment::Line(ends[i - 1]),
        });
    }
    out
}

/// Encodes contours as a CFF glyph after checking ADR 0045's coordinate
/// ranges: every point in -32768..=32767, and every difference from the
/// previous point (the origin for the first) in -32768..32768.
pub(crate) fn encode(path: &Path, name: &str, contours: &[Contour]) -> Result<CffGlyph> {
    let segments: Vec<_> = contours
        .iter()
        .flat_map(|contour| cff_segments(contour))
        .collect();
    let mut previous = [0i64; 2];
    for p in points(segments.iter().copied()) {
        for axis in 0..2 {
            let value = p[axis];
            if !(-32768.0..=32767.0).contains(&value) {
                return Err(coordinate_out_of_range(format!(
                    "{}: glyph {name:?} has the coordinate {value} outside -32768 to 32767.",
                    path.display()
                )));
            }
            let fixed = (value * 65536.0).round() as i64;
            if !(i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&(fixed - previous[axis])) {
                return Err(coordinate_out_of_range(format!(
                    "{}: glyph {name:?} has two adjacent points {} font units apart.",
                    path.display(),
                    (fixed - previous[axis]) as f64 / 65536.0
                )));
            }
            previous[axis] = fixed;
        }
    }
    compose_cff::glyph_from_segments(segments)
}
