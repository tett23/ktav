//! TrueType outlines made from SVG glyphs (ADR 0054).

use super::dyadic::Dyadic;
use super::outline::{self, Contour, Segment};
use super::{coordinate_out_of_range, edit::glyf};
use crate::{Error, Result};
use std::path::Path;

pub(super) const MAX_SPLIT_DEPTH: usize = 16;
type Point = [f64; 2];
type ExactPoint = [Dyadic; 2];
pub(super) type GlyfPoint = (i16, i16, bool);

pub(super) struct Glyph {
    bytes: Vec<u8>,
    pub(super) bounds: Option<[i16; 4]>,
    points: u16,
    contours: u16,
}

/// All points use the same precision, including the midpoints of split cubics.
fn exact(point: Point) -> Result<ExactPoint> {
    if point.iter().any(|value| !value.is_finite()) {
        return Err(coordinate_out_of_range(
            "An outline coordinate is not finite.",
        ));
    }
    Ok(point.map(Dyadic::from_finite))
}

fn rounded([x, y]: ExactPoint, on_curve: bool) -> Result<GlyfPoint> {
    let outside = || coordinate_out_of_range("A rounded outline coordinate is out of range.");
    Ok((
        x.round_i16().ok_or_else(outside)?,
        y.round_i16().ok_or_else(outside)?,
        on_curve,
    ))
}

fn middle(a: ExactPoint, b: ExactPoint) -> ExactPoint {
    std::array::from_fn(|axis| (a[axis] + b[axis]).half())
}

fn split([p0, p1, p2, p3]: [ExactPoint; 4]) -> ([ExactPoint; 4], [ExactPoint; 4]) {
    let p01 = middle(p0, p1);
    let p12 = middle(p1, p2);
    let p23 = middle(p2, p3);
    let p012 = middle(p01, p12);
    let p123 = middle(p12, p23);
    let midpoint = middle(p012, p123);
    ([p0, p01, p012, midpoint], [midpoint, p123, p23, p3])
}

fn triples(value: Dyadic) -> Dyadic {
    value + value + value
}

/// The deviation of either re-elevated cubic control point is
/// |3·p1 − 3·p2 − p0 + p3| / 6 on each axis.
fn matches_quadratic([p0, p1, p2, p3]: [ExactPoint; 4]) -> bool {
    let threshold = Dyadic::from_finite(1.5);
    (0..2).all(|axis| {
        let difference = triples(p1[axis] - p2[axis]) - p0[axis] + p3[axis];
        !difference.magnitude_exceeds(threshold)
    })
}

fn approximate(cubic: [ExactPoint; 4], depth: usize, points: &mut Vec<GlyfPoint>) -> Result<()> {
    if matches_quadratic(cubic) {
        let [p0, p1, p2, p3] = cubic;
        let control = std::array::from_fn(|axis| {
            (triples(p1[axis] + p2[axis]) - p0[axis] - p3[axis])
                .half()
                .half()
        });
        if points.len() + 2 > usize::from(u16::MAX) {
            return Err(coordinate_out_of_range(
                "A glyph has more than 65535 points.",
            ));
        }
        points.push(rounded(control, false)?);
        points.push(rounded(p3, true)?);
        return Ok(());
    }
    if depth == MAX_SPLIT_DEPTH {
        return Err(Error::new(
            "curve_too_complex",
            "A cubic cannot be approximated in sixteen subdivisions.",
        ));
    }
    let (left, right) = split(cubic);
    approximate(left, depth + 1, points)?;
    approximate(right, depth + 1, points)
}

/// The points of a contour, with its last one even if that is the first.
pub(super) fn open_points(contour: &[Segment]) -> Result<Vec<GlyfPoint>> {
    let mut current = exact([0.0, 0.0])?;
    let mut points = Vec::new();
    for segment in contour {
        match *segment {
            Segment::Move(point) | Segment::Line(point) => {
                current = exact(point)?;
                points.push(rounded(current, true)?);
            }
            Segment::Quad([control, point]) => {
                current = exact(point)?;
                points.push(rounded(exact(control)?, false)?);
                points.push(rounded(current, true)?);
            }
            Segment::Cubic([c1, c2, point]) => {
                let endpoint = exact(point)?;
                approximate([current, exact(c1)?, exact(c2)?, endpoint], 0, &mut points)?;
                current = endpoint;
            }
        }
    }
    Ok(points)
}

fn contour_points(contour: &[Segment]) -> Result<Vec<GlyfPoint>> {
    let mut points = open_points(contour)?;
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    Ok(points)
}

pub(super) fn rounded_contour(points: &[GlyfPoint]) -> Contour {
    let mut segments = Vec::new();
    let mut points = points
        .iter()
        .map(|&(x, y, on)| ([f64::from(x), f64::from(y)], on));
    let Some((start, _)) = points.next() else {
        return segments;
    };
    segments.push(Segment::Move(start));
    while let Some((point, on)) = points.next() {
        if on {
            segments.push(Segment::Line(point));
        } else {
            let end = points.next().map_or(start, |(end, _)| end);
            segments.push(Segment::Quad([point, end]));
        }
    }
    segments
}

pub(super) fn checked_points(contours: &[Contour]) -> Result<Vec<Vec<GlyfPoint>>> {
    let before: Vec<_> = contours
        .iter()
        .map(|contour| outline::reversed(contour))
        .collect();
    let contours: Vec<_> = before
        .iter()
        .map(|contour| contour_points(contour))
        .collect::<Result<_>>()?;
    let after: Vec<_> = contours
        .iter()
        .map(|contour| rounded_contour(contour))
        .collect();
    super::topology::check(&before, &after).require_same()?;
    Ok(contours)
}

/// The rounded points of contours whose arrangement is not checked, for a
/// font that allows overlaps (ADR 0087).
fn unchecked_points(contours: &[Contour]) -> Result<Vec<Vec<GlyfPoint>>> {
    contours
        .iter()
        .map(|contour| contour_points(&outline::reversed(contour)))
        .collect()
}

fn encode_points(contours: &[Vec<GlyfPoint>]) -> Result<Glyph> {
    let mut all_points = contours.iter().flatten();
    let bounds = all_points.next().map(|&(x, y, _)| {
        all_points.fold([x, y, x, y], |[min_x, min_y, max_x, max_y], &(x, y, _)| {
            [min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y)]
        })
    });
    let points = u16::try_from(contours.iter().map(Vec::len).sum::<usize>())
        .map_err(|_| coordinate_out_of_range("A glyph has more than 65535 points."))?;
    let contour_count = u16::try_from(contours.len())
        .map_err(|_| coordinate_out_of_range("A glyph has more than 65535 contours."))?;
    let bytes = if let Some(bounds) = bounds {
        glyf::encode_simple(contours, true, bounds)?
    } else {
        Vec::new()
    };
    Ok(Glyph {
        bytes,
        bounds,
        points,
        contours: contour_count,
    })
}

pub(super) fn in_glyph(mut error: Error, path: &Path, name: &str) -> Error {
    error.message = format!("{}: glyph {name:?}. {}", path.display(), error.message);
    error.path = Some(path.to_owned());
    error
}

/// Where the points of a glyph come from.
pub(super) enum Source<'a> {
    /// Contours whose arrangement must stay the same (ADR 0060).
    Checked(&'a [Contour]),
    /// Contours that may overlap.
    Overlapping(&'a [Contour]),
    /// Points of a variable glyph.
    Points(&'a [Vec<GlyfPoint>]),
}

pub(super) fn encode(path: &Path, name: &str, source: Source<'_>) -> Result<Glyph> {
    match source {
        Source::Checked(contours) => {
            checked_points(contours).and_then(|points| encode_points(&points))
        }
        Source::Overlapping(contours) => {
            unchecked_points(contours).and_then(|points| encode_points(&points))
        }
        Source::Points(points) => encode_points(points),
    }
    .map_err(|error| in_glyph(error, path, name))
}

/// The generated TrueType tables use long loca and four-byte glyph alignment.
pub(super) fn tables(glyphs: &[Glyph]) -> Result<[([u8; 4], Vec<u8>); 3]> {
    let mut glyf = Vec::new();
    let mut loca = vec![0; 4];
    let mut max_points = 0;
    let mut max_contours = 0;
    for glyph in glyphs {
        let offset = glyf.len() + glyph.bytes.len().next_multiple_of(4);
        let encoded = u32::try_from(offset)
            .map_err(|_| coordinate_out_of_range("A loca offset exceeds 32 bits."))?;
        glyf.extend_from_slice(&glyph.bytes);
        glyf.resize(offset, 0);
        loca.extend_from_slice(&encoded.to_be_bytes());
        max_points = max_points.max(glyph.points);
        max_contours = max_contours.max(glyph.contours);
    }
    let mut maxp = vec![0; 32];
    maxp[..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&(glyphs.len() as u16).to_be_bytes());
    maxp[6..8].copy_from_slice(&max_points.to_be_bytes());
    maxp[8..10].copy_from_slice(&max_contours.to_be_bytes());
    maxp[14..16].copy_from_slice(&1u16.to_be_bytes());
    Ok([(*b"glyf", glyf), (*b"loca", loca), (*b"maxp", maxp)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adr0054_i1_cubic_subdivision_compares_the_exact_quarter_unit_threshold() {
        let threshold = 0.5f64;
        for (height, expected_points) in
            [(threshold, 2), (f64::from_bits(threshold.to_bits() + 1), 4)]
        {
            let cubic = [[0.0, 0.0], [32.0, height], [64.0, 0.0], [96.0, 0.0]]
                .map(|point| exact(point).unwrap());
            let mut points = Vec::new();
            approximate(cubic, 0, &mut points).unwrap();
            assert_eq!(points.len(), expected_points);
        }
    }
}
