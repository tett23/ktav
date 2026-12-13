//! Checks contacts a flattened contour can miss between samples.

use super::{Contour, Point, Segment};

#[derive(Clone, Copy)]
enum Curve {
    Line([Point; 2]),
    Quad([Point; 3]),
    Cubic([Point; 4]),
}

impl Curve {
    fn points(&self) -> &[Point] {
        match self {
            Self::Line(points) => points,
            Self::Quad(points) => points,
            Self::Cubic(points) => points,
        }
    }
}

fn curves(contour: &[Segment]) -> Vec<Curve> {
    let mut start = [0.0; 2];
    let mut current = start;
    let mut curves = Vec::new();
    for segment in contour {
        match *segment {
            Segment::Move(point) => {
                start = point;
                current = point;
            }
            Segment::Line(end) => {
                if end != current {
                    curves.push(Curve::Line([current, end]));
                }
                current = end;
            }
            Segment::Quad([control, end]) => {
                curves.push(Curve::Quad([current, control, end]));
                current = end;
            }
            Segment::Cubic([first, second, end]) => {
                curves.push(Curve::Cubic([current, first, second, end]));
                current = end;
            }
        }
    }
    if current != start {
        curves.push(Curve::Line([current, start]));
    }
    curves
}

pub(super) fn gained_line_tangency(before: &[Contour], after: &[Contour]) -> bool {
    if !after
        .iter()
        .flatten()
        .any(|part| matches!(part, Segment::Quad(_)))
    {
        return false;
    }

    let rounded: Vec<_> = after.iter().map(|contour| curves(contour)).collect();
    for (index, first) in rounded.iter().enumerate() {
        for (other, second) in rounded.iter().enumerate().skip(index + 1) {
            if have_line_tangency(first, second)
                && disjoint_contours(&curves(&before[index]), &curves(&before[other]))
            {
                return true;
            }
        }
    }
    false
}

fn have_line_tangency(first: &[Curve], second: &[Curve]) -> bool {
    first.iter().any(|a| {
        second.iter().any(|b| match (*a, *b) {
            (Curve::Line(line), Curve::Quad(quad)) | (Curve::Quad(quad), Curve::Line(line)) => {
                line_tangent_to_quad(line, quad)
            }
            _ => false,
        })
    })
}

/// The line's signed distance polynomial has a repeated root where the
/// quadratic is tangent. Both outlines have already been quantized to i16
/// coordinates, so the discriminant and the finite segment test fit in i128.
fn line_tangent_to_quad(line: [Point; 2], quad: [Point; 3]) -> bool {
    let integer = |point: Point| point.map(|coordinate| coordinate as i128);
    let [start, end] = line.map(integer);
    let quad = quad.map(integer);
    let [dx, dy] = [end[0] - start[0], end[1] - start[1]];
    let [c0, c1, c2] = quad.map(|point| dx * (point[1] - start[1]) - dy * (point[0] - start[0]));
    let a = c0 - 2 * c1 + c2;
    let b = 2 * (c1 - c0);
    if a == 0 || b * b != 4 * a * c0 {
        return false;
    }

    // The reduced or unreduced parameter n/d is positive and less than one
    // for a contact in the interior of the quadratic.
    let n = -b * a.signum();
    let d = 2 * a.abs();
    if !(1..d).contains(&n) {
        return false;
    }
    let remaining = d - n;
    let axis = usize::from(dx.abs() < dy.abs());
    let value = quad[0][axis] * remaining * remaining
        + 2 * quad[1][axis] * remaining * n
        + quad[2][axis] * n * n;
    let low = start[axis].min(end[axis]) * d * d;
    let high = start[axis].max(end[axis]) * d * d;
    (low..=high).contains(&value)
}

#[derive(Clone, Copy)]
struct BoxPoint {
    low: Point,
    high: Point,
}

impl BoxPoint {
    fn exact(point: Point) -> Self {
        Self {
            low: point,
            high: point,
        }
    }

    fn middle(self, other: Self) -> Self {
        Self {
            low: std::array::from_fn(|axis| {
                let a = (self.low[axis] * 0.5).next_down();
                let b = (other.low[axis] * 0.5).next_down();
                (a + b).next_down()
            }),
            high: std::array::from_fn(|axis| {
                let a = (self.high[axis] * 0.5).next_up();
                let b = (other.high[axis] * 0.5).next_up();
                (a + b).next_up()
            }),
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            low: std::array::from_fn(|axis| self.low[axis].min(other.low[axis])),
            high: std::array::from_fn(|axis| self.high[axis].max(other.high[axis])),
        }
    }

    fn disjoint(self, other: Self) -> bool {
        (0..2).any(|axis| self.high[axis] < other.low[axis] || other.high[axis] < self.low[axis])
    }

    fn span(self) -> f64 {
        (self.high[0] - self.low[0]).max(self.high[1] - self.low[1])
    }
}

#[derive(Clone, Copy)]
struct Controls {
    points: [BoxPoint; 4],
    len: usize,
}

impl Controls {
    fn new(curve: &Curve) -> Self {
        let points = curve.points();
        Self {
            points: std::array::from_fn(|index| {
                BoxPoint::exact(points[index.min(points.len() - 1)])
            }),
            len: points.len(),
        }
    }

    fn bounds(self) -> BoxPoint {
        self.points[..self.len]
            .iter()
            .copied()
            .reduce(BoxPoint::union)
            .unwrap()
    }

    fn split(self) -> (Self, Self) {
        let mut row = self.points;
        let mut left = self;
        let mut right = self;
        for count in (1..self.len).rev() {
            for index in 0..count {
                row[index] = row[index].middle(row[index + 1]);
            }
            left.points[self.len - count] = row[0];
            right.points[count - 1] = row[count - 1];
        }
        (left, right)
    }
}

/// Certifies a gap between two original contours. If the boxes cannot be
/// separated within the budget, this check cannot establish a new contact.
fn disjoint_contours(first: &[Curve], second: &[Curve]) -> bool {
    let first: Vec<_> = first.iter().map(Controls::new).collect();
    let second: Vec<_> = second.iter().map(Controls::new).collect();
    let mut budget = 4096;
    first.iter().all(|&a| {
        second
            .iter()
            .all(|&b| disjoint_curves(a, b, 32, &mut budget))
    })
}

fn disjoint_curves(first: Controls, second: Controls, depth: u8, budget: &mut usize) -> bool {
    let a = first.bounds();
    let b = second.bounds();
    if a.disjoint(b) {
        return true;
    }
    if depth == 0 || *budget == 0 {
        return false;
    }
    *budget -= 1;
    let (split, other) = if a.span() >= b.span() {
        (first, second)
    } else {
        (second, first)
    };
    let (left, right) = split.split();
    disjoint_curves(left, other, depth - 1, budget)
        && disjoint_curves(right, other, depth - 1, budget)
}
