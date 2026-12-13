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

pub(super) fn gained_contact(before: &[Contour], after: &[Contour]) -> bool {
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
            if have_contact(first, second)
                && disjoint_contours(&curves(&before[index]), &curves(&before[other]))
            {
                return true;
            }
        }
    }
    false
}

fn have_contact(first: &[Curve], second: &[Curve]) -> bool {
    first.iter().any(|a| {
        second.iter().any(|b| match (*a, *b) {
            (Curve::Line(line), Curve::Quad(quad)) | (Curve::Quad(quad), Curve::Line(line)) => {
                line_tangent_to_quad(line, quad)
            }
            (Curve::Quad(first), Curve::Quad(second)) => quads_share_a_point(first, second),
            _ => false,
        })
    })
}

type IntegerPoint = [i128; 2];

fn integer(point: Point) -> IntegerPoint {
    point.map(|coordinate| coordinate as i128)
}

#[derive(Clone, Copy)]
struct Polynomial {
    quadratic: i128,
    linear: i128,
    constant: i128,
}

impl Polynomial {
    fn from_controls([start, control, end]: [i128; 3]) -> Self {
        Self {
            quadratic: start - 2 * control + end,
            linear: 2 * (control - start),
            constant: start,
        }
    }

    /// The polynomial at n/d, multiplied by the positive denominator d².
    fn scaled_value(self, n: i128, d: i128) -> i128 {
        self.quadratic * n * n + self.linear * n * d + self.constant * d * d
    }

    /// Substitute (origin + span·t)/denominator and multiply by denominator².
    fn reparameterized(self, origin: i128, span: i128, denominator: i128) -> Self {
        Self {
            quadratic: self.quadratic * span * span,
            linear: (2 * self.quadratic * origin + self.linear * denominator) * span,
            constant: self.scaled_value(origin, denominator),
        }
    }

    fn stationary_parameter(self) -> Option<(i128, i128)> {
        interior_ratio(-self.linear, 2 * self.quadratic)
    }

    fn has_interior_root(self) -> bool {
        let first_sign = |values: [i128; 3]| {
            values
                .into_iter()
                .find(|&value| value != 0)
                .unwrap_or(0)
                .signum()
        };
        // The first nonzero Taylor coefficient gives the sign immediately
        // inside each endpoint. Zeros at the endpoints alone do not count.
        let start_sign = first_sign([self.constant, self.linear, self.quadratic]);
        let end_sign = first_sign([
            self.scaled_value(1, 1),
            -2 * self.quadratic - self.linear,
            self.quadratic,
        ]);
        start_sign == 0
            || start_sign != end_sign
            || self
                .stationary_parameter()
                .is_some_and(|(n, d)| self.scaled_value(n, d).signum() != start_sign)
    }
}

fn interior_ratio(numerator: i128, denominator: i128) -> Option<(i128, i128)> {
    let n = numerator * denominator.signum();
    let d = denominator.abs();
    (1..d).contains(&n).then_some((n, d))
}

fn share_interior_root(first: Polynomial, second: Polynomial) -> bool {
    let against_linear = |slope: i128, constant: i128, other: Polynomial| {
        if slope == 0 {
            return constant == 0 && other.has_interior_root();
        }
        interior_ratio(-constant, slope).is_some_and(|(n, d)| other.scaled_value(n, d) == 0)
    };
    if first.quadratic == 0 {
        return against_linear(first.linear, first.constant, second);
    }
    if second.quadratic == 0 {
        return against_linear(second.linear, second.constant, first);
    }

    // Eliminate the quadratic term before solving. A zero remainder means
    // the polynomials are proportional and have the same real roots.
    against_linear(
        first.quadratic * second.linear - second.quadratic * first.linear,
        first.quadratic * second.constant - second.quadratic * first.constant,
        first,
    )
}

/// Exact contacts found on a common linear projection or at matching
/// parameters in either traversal direction. With i16 coordinates, every
/// elimination and evaluation below fits in i128.
fn quads_share_a_point(first: [Point; 3], second: [Point; 3]) -> bool {
    let first = first.map(integer);
    let second = second.map(integer);
    if let Some(contact) = shared_linear_projection(first, second) {
        return contact;
    }

    let [start, control, end] = second;
    [[start, control, end], [end, control, start]]
        .into_iter()
        .any(|other| {
            let difference = |axis: usize| {
                Polynomial::from_controls(std::array::from_fn(|i| first[i][axis] - other[i][axis]))
            };
            share_interior_root(difference(0), difference(1))
        })
}

/// If both curves are strictly monotone and linear along a coordinate
/// axis, their projections provide a common parameter even when their SVG
/// parameters differ. Compare the other coordinate on the shared interval.
fn shared_linear_projection(first: [IntegerPoint; 3], second: [IntegerPoint; 3]) -> Option<bool> {
    let coordinates = |curve: [IntegerPoint; 3]| -> [Polynomial; 2] {
        std::array::from_fn(|axis| Polynomial::from_controls(curve.map(|point| point[axis])))
    };
    let first = coordinates(first);
    let second = coordinates(second);
    let linear = |value: Polynomial| value.quadratic == 0 && value.linear != 0;
    let axis = (0..2).find(|&axis| linear(first[axis]) && linear(second[axis]))?;
    let domain = |value: Polynomial| {
        let start = value.constant;
        let end = start + value.linear;
        (start.min(end), start.max(end))
    };
    let (first_low, first_high) = domain(first[axis]);
    let (second_low, second_high) = domain(second[axis]);
    let low = first_low.max(second_low);
    let high = first_high.min(second_high);
    if low >= high {
        return Some(false);
    }

    let aligned = |curve: [Polynomial; 2]| {
        let projection = curve[axis];
        (
            curve[1 - axis].reparameterized(
                low - projection.constant,
                high - low,
                projection.linear,
            ),
            projection.linear * projection.linear,
        )
    };
    let (first, first_denominator) = aligned(first);
    let (second, second_denominator) = aligned(second);
    let delta = |coefficient: fn(Polynomial) -> i128| {
        coefficient(first) * second_denominator - coefficient(second) * first_denominator
    };
    Some(
        Polynomial {
            quadratic: delta(|p| p.quadratic),
            linear: delta(|p| p.linear),
            constant: delta(|p| p.constant),
        }
        .has_interior_root(),
    )
}

/// The line's signed distance polynomial has a repeated root where the
/// quadratic is tangent. Both outlines have already been quantized to i16
/// coordinates, so the discriminant and the finite segment test fit in i128.
fn line_tangent_to_quad(line: [Point; 2], quad: [Point; 3]) -> bool {
    let [start, end] = line.map(integer);
    let quad = quad.map(integer);
    let [dx, dy] = [end[0] - start[0], end[1] - start[1]];
    let distance = Polynomial::from_controls(
        quad.map(|point| dx * (point[1] - start[1]) - dy * (point[0] - start[0])),
    );
    let Some((n, d)) = distance.stationary_parameter() else {
        return false;
    };
    if distance.scaled_value(n, d) != 0 {
        return false;
    }

    let axis = usize::from(dx.abs() < dy.abs());
    let value = Polynomial::from_controls(quad.map(|point| point[axis])).scaled_value(n, d);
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
