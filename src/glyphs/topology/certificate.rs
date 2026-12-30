//! A certificate for simple, pairwise disjoint Bézier contour boundaries.
//!
//! Each arc has a strictly monotone projection. Its control hull is
//! separated from the other arcs' hulls, with adjacent arcs permitted to
//! meet only at their common endpoint. Its chord stays inside that hull.
//! Interpolating the arc's controls to those of its chord preserves the
//! certificate, so the resulting polygon has the contour's orientation
//! and containment relations.

use std::cmp::Ordering;

use super::Point;
use super::geometry::{BoxPoint, Controls, Curve};

const MAX_PIECES: usize = 512;
const MAX_DEPTH: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Arrangement {
    // The signed orientation of each contour, followed by its winding
    // about each other contour's start point in contour order.
    orientations: Vec<Ordering>,
    contains: Vec<bool>,
}

pub(super) fn find(contours: &[Vec<Curve>]) -> Option<Arrangement> {
    // Keep all projected products and determinant sums in the finite range.
    if contours
        .iter()
        .flatten()
        .flat_map(Curve::points)
        .flatten()
        .any(|value| !(-1e100..=1e100).contains(value))
    {
        return None;
    }
    let mut rings: Vec<Vec<Controls>> = contours
        .iter()
        .map(|contour| contour.iter().map(Controls::new).collect())
        .collect();
    for _ in 0..=MAX_DEPTH {
        let pieces = rings.iter().map(Vec::len).sum::<usize>();
        if pieces > MAX_PIECES {
            return None;
        }
        if let Some(proof) = certify(&rings) {
            return Some(proof);
        }
        rings = rings
            .iter()
            .map(|ring| {
                ring.iter()
                    .flat_map(|part| {
                        let (left, right) = part.split();
                        [left, right]
                    })
                    .collect()
            })
            .collect();
    }
    None
}

fn certify(rings: &[Vec<Controls>]) -> Option<Arrangement> {
    // At least three pieces are required for this polygon certificate.
    if rings
        .iter()
        .any(|ring| ring.len() < 3 || ring.iter().any(|curve| !monotone(curve)))
    {
        return None;
    }
    for (ring_index, ring) in rings.iter().enumerate() {
        for (index, curve) in ring.iter().enumerate() {
            for (other_index, other) in ring.iter().enumerate().skip(index + 1) {
                let separate = if other_index == index + 1 {
                    separate_at_join(curve, other)
                } else if index == 0 && other_index == ring.len() - 1 {
                    separate_at_join(other, curve)
                } else {
                    separate_hulls(curve, other)
                };
                if !separate {
                    return None;
                }
            }
            if rings[ring_index + 1..]
                .iter()
                .flatten()
                .any(|other| !separate_hulls(curve, other))
            {
                return None;
            }
        }
    }

    let polygons: Vec<Vec<BoxPoint>> = rings
        .iter()
        .map(|ring| ring.iter().map(|curve| curve.points()[0]).collect())
        .collect();
    let orientations = polygons
        .iter()
        .map(|polygon| orientation(polygon))
        .collect::<Option<_>>()?;
    let mut contains = Vec::new();
    for (index, inner) in polygons.iter().enumerate() {
        for (other, outer) in polygons.iter().enumerate() {
            if index != other {
                contains.push(inside(inner[0], outer)?);
            }
        }
    }
    Some(Arrangement {
        orientations,
        contains,
    })
}

const AXES: [Point; 2] = [[1.0, 0.0], [0.0, 1.0]];
const RAYS: [Point; 4] = [AXES[0], AXES[1], [1.0, 1.0], [-1.0, 1.0]];

fn monotone(curve: &Controls) -> bool {
    let points = curve.points();
    let chord = difference(points[points.len() - 1], points[0]);
    AXES.into_iter().chain([chord]).any(|direction| {
        let intervals: Vec<_> = points.iter().map(|p| projection(*p, direction)).collect();
        let first = intervals[0];
        let last = intervals[intervals.len() - 1];
        (first.high < last.low && intervals.windows(2).all(|p| p[0].high <= p[1].low))
            || (last.high < first.low && intervals.windows(2).all(|p| p[1].high <= p[0].low))
    })
}

fn difference(a: BoxPoint, b: BoxPoint) -> Point {
    std::array::from_fn(|axis| {
        a.low[axis].midpoint(a.high[axis]) - b.low[axis].midpoint(b.high[axis])
    })
}

fn separate_at_join(before: &Controls, after: &Controls) -> bool {
    let a = before.points();
    let b = after.points();
    let (vertex, first) = a.split_last().unwrap();
    let second = &b[1..];
    let ray = |points: &mut dyn Iterator<Item = &BoxPoint>| {
        points.map(|p| difference(*p, *vertex)).find_map(|[x, y]| {
            let length = x.hypot(y);
            (length > 0.0).then_some([x / length, y / length])
        })
    };
    let separator = match (ray(&mut first.iter().rev()), ray(&mut second.iter())) {
        (Some(a), Some(b)) => [b[0] - a[0], b[1] - a[1]],
        _ => return false,
    };
    RAYS.into_iter()
        .chain([separator])
        .any(|direction| separates_join(direction, *vertex, first, second))
}

fn separates_join(
    direction: Point,
    vertex: BoxPoint,
    before: &[BoxPoint],
    after: &[BoxPoint],
) -> bool {
    let origin = projection(vertex, direction);
    let side = |points: &[BoxPoint], sign: Ordering| {
        points.iter().all(|&p| {
            // Exact repeated endpoint controls have the same position.
            // Every other control must be strictly in the half-plane.
            (p.low == p.high && p.low == vertex.low && p.high == vertex.high)
                || projection(p, direction).compare(origin) == Some(sign)
        })
    };
    (side(before, Ordering::Less) && side(after, Ordering::Greater))
        || (side(before, Ordering::Greater) && side(after, Ordering::Less))
}

fn separate_hulls(first: &Controls, second: &Controls) -> bool {
    if first.bounds().disjoint(second.bounds()) {
        return true;
    }
    let separates = |a: BoxPoint, b: BoxPoint| {
        let [x, y] = difference(a, b);
        let direction = [-y, x];
        let extent = |controls: &Controls| {
            controls
                .points()
                .iter()
                .map(|p| projection(*p, direction))
                .reduce(Interval::hull)
                .unwrap()
        };
        matches!(
            extent(first).compare(extent(second)),
            Some(Ordering::Less | Ordering::Greater)
        )
    };
    // Any axis that proves separation suffices. Try the normals to control
    // polygon sides as well as chords before subdividing the whole ring.
    [first, second].into_iter().any(|curve| {
        let points = curve.points();
        points
            .iter()
            .enumerate()
            .any(|(index, &a)| points[index + 1..].iter().any(|&b| separates(a, b)))
    })
}

fn edges(polygon: &[BoxPoint]) -> impl Iterator<Item = (BoxPoint, BoxPoint)> + '_ {
    polygon
        .iter()
        .copied()
        .zip(polygon.iter().copied().cycle().skip(1))
}

fn orientation(polygon: &[BoxPoint]) -> Option<Ordering> {
    let origin = polygon[0];
    let area = edges(polygon)
        .map(|(a, b)| determinant(origin, a, b))
        .fold(Interval::exact(0.0), Interval::add);
    match area.compare(Interval::exact(0.0)) {
        Some(sign @ (Ordering::Less | Ordering::Greater)) => Some(sign),
        _ => None,
    }
}

pub(super) fn non_collinear(contour: &[Curve]) -> bool {
    let mut points = contour.iter().flat_map(Curve::points).copied();
    let Some(first) = points.next() else {
        return false;
    };
    let Some(second) = points.find(|p| *p != first) else {
        return false;
    };
    points.any(|point| {
        let area = determinant(
            BoxPoint::exact(first),
            BoxPoint::exact(second),
            BoxPoint::exact(point),
        );
        matches!(
            area.compare(Interval::exact(0.0)),
            Some(Ordering::Less | Ordering::Greater)
        )
    })
}

fn inside(point: BoxPoint, polygon: &[BoxPoint]) -> Option<bool> {
    RAYS.into_iter().find_map(|direction| {
        let height = projection(point, direction);
        let winding = edges(polygon).try_fold(0i32, |winding, (a, b)| {
            let side = |p| projection(p, direction).compare(height);
            let (a_below, b_below) = (side(a)? != Ordering::Greater, side(b)? != Ordering::Greater);
            if a_below == b_below {
                return Some(winding);
            }
            let turn = determinant(a, b, point).compare(Interval::exact(0.0))?;
            match (a_below, turn) {
                (true, Ordering::Greater) => Some(winding + 1),
                (false, Ordering::Less) => Some(winding - 1),
                (_, Ordering::Equal) => None,
                _ => Some(winding),
            }
        })?;
        Some(winding != 0)
    })
}

fn determinant(origin: BoxPoint, a: BoxPoint, b: BoxPoint) -> Interval {
    let offset = |p, axis| coordinate(p, axis).subtract(coordinate(origin, axis));
    offset(a, 0)
        .multiply(offset(b, 1))
        .subtract(offset(a, 1).multiply(offset(b, 0)))
}

fn projection(point: BoxPoint, [x, y]: Point) -> Interval {
    coordinate(point, 0)
        .multiply(Interval::exact(x))
        .add(coordinate(point, 1).multiply(Interval::exact(y)))
}

fn coordinate(point: BoxPoint, axis: usize) -> Interval {
    Interval {
        low: point.low[axis],
        high: point.high[axis],
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Interval {
    low: f64,
    high: f64,
}

impl Interval {
    fn exact(value: f64) -> Self {
        Self {
            low: value,
            high: value,
        }
    }

    fn compare(self, other: Self) -> Option<Ordering> {
        if self.high < other.low {
            Some(Ordering::Less)
        } else if other.high < self.low {
            Some(Ordering::Greater)
        } else if self.low == self.high && self == other {
            Some(Ordering::Equal)
        } else {
            None
        }
    }

    fn hull(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }

    fn add(self, other: Self) -> Self {
        if self == Self::exact(0.0) {
            return other;
        }
        if other == Self::exact(0.0) {
            return self;
        }
        Self {
            low: (self.low + other.low).next_down(),
            high: (self.high + other.high).next_up(),
        }
    }

    fn subtract(self, other: Self) -> Self {
        if self.low == self.high && self == other {
            return Self::exact(0.0);
        }
        self.add(Self {
            low: -other.high,
            high: -other.low,
        })
    }

    fn multiply(self, other: Self) -> Self {
        if self == Self::exact(0.0) || other == Self::exact(0.0) {
            return Self::exact(0.0);
        }
        if other == Self::exact(1.0) {
            return self;
        }
        if other == Self::exact(-1.0) {
            return Self {
                low: -self.high,
                high: -self.low,
            };
        }
        let products = [
            self.low * other.low,
            self.low * other.high,
            self.high * other.low,
            self.high * other.high,
        ];
        Self {
            low: products
                .into_iter()
                .fold(f64::INFINITY, f64::min)
                .next_down(),
            high: products
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max)
                .next_up(),
        }
    }
}
