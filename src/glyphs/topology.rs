//! Compares the contour arrangement before and after TrueType conversion.

mod contact;

use super::outline::{self, Contour, Segment};
use crate::{Error, Result};

type Point = [f64; 2];

// The contour arrangement is compared at a finer resolution than the
// permitted control-point deviation of a cubic approximation.
const MAX_FLATNESS: f64 = 1.0 / 64.0;

pub(super) fn check(before: &[Contour], after: &[Contour]) -> Result<()> {
    if before == after {
        return Ok(());
    }
    let changed = || {
        Error::new(
            "outline_topology_changed",
            "A contour collapsed or changed orientation, containment or crossings after rounding.",
        )
    };
    for (original, rounded) in before.iter().zip(after) {
        let original_area = outline::signed_area(original);
        let rounded_area = outline::signed_area(rounded);
        let sign = |area: f64| (area > 0.0, area < 0.0);
        if sign(original_area) != sign(rounded_area) {
            return Err(changed());
        }
    }
    let before_path: Vec<_> = before.iter().map(|contour| polyline(contour)).collect();
    let after_path: Vec<_> = after.iter().map(|contour| polyline(contour)).collect();
    if containment(&before_path) != containment(&after_path)
        || crossings(&before_path) != crossings(&after_path)
        || contact::gained_line_tangency(before, after)
    {
        return Err(changed());
    }
    Ok(())
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn mix(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn flat_enough(cubic: [Point; 4]) -> bool {
    let [start, b, c, end] = cubic;
    [
        sub(b, mix(start, end, 1.0 / 3.0)),
        sub(c, mix(start, end, 2.0 / 3.0)),
    ]
    .iter()
    .flatten()
    .all(|difference| difference.abs() <= MAX_FLATNESS)
}

fn flatten([a, b, c, d]: [Point; 4], depth: usize, points: &mut Vec<Point>) {
    if depth == 16 || flat_enough([a, b, c, d]) {
        points.push(d);
        return;
    }
    let ab = mix(a, b, 0.5);
    let bc = mix(b, c, 0.5);
    let cd = mix(c, d, 0.5);
    let abc = mix(ab, bc, 0.5);
    let bcd = mix(bc, cd, 0.5);
    let midpoint = mix(abc, bcd, 0.5);
    flatten([a, ab, abc, midpoint], depth + 1, points);
    flatten([midpoint, bcd, cd, d], depth + 1, points);
}

fn polyline(contour: &[Segment]) -> Vec<Point> {
    let mut points = Vec::new();
    let mut current = [0.0; 2];
    for segment in contour {
        match *segment {
            Segment::Move(point) | Segment::Line(point) => points.push(point),
            Segment::Quad([control, end]) => flatten(
                [
                    current,
                    mix(current, control, 2.0 / 3.0),
                    mix(end, control, 2.0 / 3.0),
                    end,
                ],
                0,
                &mut points,
            ),
            Segment::Cubic([b, c, end]) => flatten([current, b, c, end], 0, &mut points),
        }
        current = *points.last().unwrap();
    }
    points.dedup();
    if let Some(start) = points.first().copied()
        && points.last() != Some(&start)
    {
        points.push(start);
    }
    points
}

/// Winding about each contour's origin, excluding its own contour.
fn containment(contours: &[Vec<Point>]) -> Vec<i32> {
    contours
        .iter()
        .enumerate()
        .flat_map(|(index, contour)| {
            let point = contour[0];
            contours
                .iter()
                .enumerate()
                .filter(move |(other, _)| index != *other)
                .map(move |(_, other)| {
                    other.windows(2).fold(0, |winding, edge| {
                        let [a, b] = [edge[0], edge[1]];
                        let side = cross(sub(b, a), sub(point, a));
                        if a[1] <= point[1] && b[1] > point[1] && side > 0.0 {
                            winding + 1
                        } else if b[1] <= point[1] && a[1] > point[1] && side < 0.0 {
                            winding - 1
                        } else {
                            winding
                        }
                    })
                })
        })
        .collect()
}

struct Edge {
    contour: usize,
    ordinal: usize,
    a: Point,
    b: Point,
}

impl Edge {
    fn low(&self, axis: usize) -> f64 {
        self.a[axis].min(self.b[axis])
    }

    fn high(&self, axis: usize) -> f64 {
        self.a[axis].max(self.b[axis])
    }
}

/// The signed intersections in traversal order with paired occurrences
/// labelled by the first time they appear.
fn crossings(contours: &[Vec<Point>]) -> Vec<Vec<(usize, bool)>> {
    let mut edges: Vec<_> = contours
        .iter()
        .enumerate()
        .flat_map(|(contour, points)| {
            points
                .windows(2)
                .enumerate()
                .map(move |(ordinal, endpoints)| Edge {
                    contour,
                    ordinal,
                    a: endpoints[0],
                    b: endpoints[1],
                })
        })
        .collect();
    edges.sort_by(|a, b| a.low(0).total_cmp(&b.low(0)));
    let mut events = vec![Vec::new(); contours.len()];
    let mut next_id = 0;
    for (index, first) in edges.iter().enumerate() {
        let a = sub(first.b, first.a);
        for second in edges[index + 1..]
            .iter()
            .take_while(|edge| edge.low(0) <= first.high(0))
        {
            if first.low(1) > second.high(1) || second.low(1) > first.high(1) {
                continue;
            }
            if first.contour == second.contour {
                let gap = first.ordinal.abs_diff(second.ordinal);
                if gap == 1 || gap == contours[first.contour].len() - 2 {
                    continue;
                }
            }
            let b = sub(second.b, second.a);
            let offset = sub(second.a, first.a);
            let orientation = cross(a, b);
            if orientation == 0.0 {
                continue;
            }
            let t = cross(offset, b) / orientation;
            let u = cross(offset, a) / orientation;
            if (0.0..1.0).contains(&t) && (0.0..1.0).contains(&u) {
                events[first.contour].push((first.ordinal, t, next_id, orientation > 0.0));
                events[second.contour].push((second.ordinal, u, next_id, orientation < 0.0));
                next_id += 1;
            }
        }
    }
    let mut labels = vec![None; next_id];
    let mut next_label = 0;
    events
        .iter_mut()
        .map(|ring| {
            ring.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            ring.iter()
                .map(|&(_, _, id, orientation)| {
                    let label = *labels[id].get_or_insert_with(|| {
                        let label = next_label;
                        next_label += 1;
                        label
                    });
                    (label, orientation)
                })
                .collect()
        })
        .collect()
}
