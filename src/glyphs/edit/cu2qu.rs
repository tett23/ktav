//! Cubic curves as quadratic splines (ADR 0047, 輪郭の形): a port of the
//! steps of fontTools `cu2qu` (Lib/fontTools/cu2qu/cu2qu.py), rewritten in
//! Rust.
//!
//! Copyright 2015 Google Inc. All Rights Reserved. Licensed under the Apache
//! License, Version 2.0: see `licenses/fonttools/` (ADR 0092).
//!
//! The curve is split into n equal parts by its parameter, each part gets
//! one quadratic control point, and the on-curve points between the parts
//! are the midpoints of the neighboring control points. n grows from 1 to
//! [`MAX_N`] until the difference between each part and its quadratic,
//! raised to a cubic, stays within the tolerance.

type P = [f64; 2];

/// The largest number of parts (`MAX_N` of `cu2qu`).
pub(crate) const MAX_N: usize = 100;

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

fn length(a: P) -> f64 {
    a[0].hypot(a[1])
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// The quadratic control points of `cubic` within `tolerance`, between its
/// end points: one per part. `None` when [`MAX_N`] parts are not enough.
pub(crate) fn quadratic(cubic: [P; 4], tolerance: f64) -> Option<Vec<P>> {
    (1..=MAX_N).find_map(|n| spline(cubic, n, tolerance))
}

/// `cubic_approx_spline` with `all_quadratic`: the control points of n
/// parts, or `None` when a part is out of the tolerance.
fn spline(cubic: [P; 4], n: usize, tolerance: f64) -> Option<Vec<P>> {
    if n == 1 {
        return approximate_one(cubic, tolerance).map(|control| vec![control]);
    }
    let parts = split(cubic, n);
    let mut controls = vec![control(0.0, parts[0])];
    let mut q2 = cubic[0];
    let mut d1 = [0.0; 2];
    for i in 1..=n {
        let [_, c1, c2, c3] = parts[i - 1];
        let q0 = q2;
        let q1 = controls[i - 1];
        if i < n {
            let next = control(i as f64 / (n - 1) as f64, parts[i]);
            controls.push(next);
            q2 = mul(add(q1, next), 0.5);
        } else {
            q2 = c3;
        }
        let d0 = d1;
        d1 = sub(q2, c3);
        if length(d1) > tolerance
            || !fits(
                d0,
                sub(add(q0, mul(sub(q1, q0), 2.0 / 3.0)), c1),
                sub(add(q2, mul(sub(q1, q2), 2.0 / 3.0)), c2),
                d1,
                tolerance,
            )
        {
            return None;
        }
    }
    Some(controls)
}

/// `cubic_approx_control`.
fn control(t: f64, [p0, p1, p2, p3]: [P; 4]) -> P {
    let a = add(p0, mul(sub(p1, p0), 1.5));
    let b = add(p3, mul(sub(p2, p3), 1.5));
    add(a, mul(sub(b, a), t))
}

/// `cubic_approx_quadratic`: one control point at the intersection of the
/// end tangents.
fn approximate_one(cubic: [P; 4], tolerance: f64) -> Option<P> {
    let q1 = intersect(cubic)?;
    let c1 = add(cubic[0], mul(sub(q1, cubic[0]), 2.0 / 3.0));
    let c2 = add(cubic[3], mul(sub(q1, cubic[3]), 2.0 / 3.0));
    fits(
        [0.0; 2],
        sub(c1, cubic[1]),
        sub(c2, cubic[2]),
        [0.0; 2],
        tolerance,
    )
    .then_some(q1)
}

/// `calc_intersect`: the intersection of the lines a–b and c–d.
fn intersect([a, b, c, d]: [P; 4]) -> Option<P> {
    let ab = sub(b, a);
    let cd = sub(d, c);
    let p = [-ab[1], ab[0]];
    let denominator = dot(p, cd);
    if denominator == 0.0 {
        return None;
    }
    let h = dot(p, sub(a, c)) / denominator;
    let q = add(c, mul(cd, h));
    (q[0].is_finite() && q[1].is_finite()).then_some(q)
}

/// `cubic_farthest_fit_inside`: whether the cubic of the differences stays
/// within `tolerance` of the origin.
fn fits(p0: P, p1: P, p2: P, p3: P, tolerance: f64) -> bool {
    if length(p2) <= tolerance && length(p1) <= tolerance {
        return true;
    }
    let mid = mul(add(add(p0, mul(add(p1, p2), 3.0)), p3), 0.125);
    if length(mid) > tolerance {
        return false;
    }
    let deriv3 = mul(sub(sub(add(p3, p2), p1), p0), 0.125);
    fits(p0, mul(add(p0, p1), 0.5), sub(mid, deriv3), mid, tolerance)
        && fits(mid, add(mid, deriv3), mul(add(p2, p3), 0.5), p3, tolerance)
}

/// `split_cubic_into_n_iter`: the n parts of equal parameter length.
fn split([p0, p1, p2, p3]: [P; 4], n: usize) -> Vec<[P; 4]> {
    // The polynomial a·t³ + b·t² + c·t + d.
    let c = mul(sub(p1, p0), 3.0);
    let b = sub(mul(sub(p2, p1), 3.0), c);
    let d = p0;
    let a = sub(sub(sub(p3, d), c), b);
    let dt = 1.0 / n as f64;
    let (delta2, delta3) = (dt * dt, dt * dt * dt);
    (0..n)
        .map(|i| {
            let t1 = i as f64 * dt;
            let t1_2 = t1 * t1;
            let a1 = mul(a, delta3);
            let b1 = mul(add(mul(a, 3.0 * t1), b), delta2);
            let c1 = mul(add(add(mul(b, 2.0 * t1), c), mul(a, 3.0 * t1_2)), dt);
            let d1 = add(add(add(mul(a, t1 * t1_2), mul(b, t1_2)), mul(c, t1)), d);
            // calc_cubic_points of the part's polynomial.
            let q0 = d1;
            let q1 = add(mul(c1, 1.0 / 3.0), d1);
            let q2 = add(mul(add(b1, c1), 1.0 / 3.0), q1);
            let q3 = add(add(add(a1, d1), c1), b1);
            [q0, q1, q2, q3]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(a: f64, tolerance: f64) -> Option<usize> {
        let cubic = [[-a, -a], [a, a], [-a, -a], [a, a]];
        quadratic(cubic, tolerance).map(|controls| controls.len())
    }

    #[test]
    fn adr0047_i5_the_boundary_curves_at_16_units_per_em() {
        // The part counts of the ADR's calculation: 94, 100, more than 100.
        assert_eq!(parts(4000.0, 0.016), Some(94));
        assert_eq!(parts(4800.0, 0.016), Some(100));
        assert_eq!(parts(5000.0, 0.016), None);
        assert_eq!(parts(32767.0, 0.016), None);
    }

    #[test]
    fn adr0047_i5_a_quadratic_curve_raised_to_a_cubic_needs_one_part() {
        let (start, control, end) = ([0.0, 0.0], [50.0, 100.0], [100.0, 0.0]);
        let c1 = add(start, mul(sub(control, start), 2.0 / 3.0));
        let c2 = add(end, mul(sub(control, end), 2.0 / 3.0));
        let controls = quadratic([start, c1, c2, end], 1.0).unwrap();
        assert_eq!(controls.len(), 1);
        assert!(length(sub(controls[0], control)) < 1e-9);
    }
}
