//! Verifies the arrangement before rounding a TrueType outline (ADR 0060).

mod certificate;
mod contact;
mod geometry;

use super::outline::{Contour, Segment};
use crate::{Error, Result};
use geometry::{Curve, curves};

type Point = [f64; 2];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TopologyCheck {
    Same,
    Changed,
    Unverified,
}

impl TopologyCheck {
    pub(super) fn require_same(self) -> Result<()> {
        match self {
            Self::Same => Ok(()),
            Self::Changed => Err(Error::new(
                "outline_topology_changed",
                "The contour arrangement changed during conversion to TrueType.",
            )),
            Self::Unverified => Err(Error::new(
                "outline_topology_unverified",
                "The contour arrangement could not be verified after conversion to TrueType.",
            )),
        }
    }
}

pub(super) fn check(before: &[Contour], after: &[Contour]) -> TopologyCheck {
    let before: Vec<_> = before.iter().map(|contour| curves(contour)).collect();
    let after: Vec<_> = after.iter().map(|contour| curves(contour)).collect();
    if before == after {
        return TopologyCheck::Same;
    }
    if before.iter().zip(&after).any(|(original, rounded)| {
        rounded_collinear(rounded) && certificate::non_collinear(original)
    }) {
        return TopologyCheck::Changed;
    }
    if let (Some(first), Some(second)) = (certificate::find(&before), certificate::find(&after)) {
        return if first == second {
            TopologyCheck::Same
        } else {
            TopologyCheck::Changed
        };
    }
    if contact::gained_contact(&before, &after) {
        TopologyCheck::Changed
    } else {
        TopologyCheck::Unverified
    }
}

/// All rounded control coordinates are i16. Collinear controls imply that
/// the Bézier contour lies on a line, including a collapse to one point.
fn rounded_collinear(contour: &[Curve]) -> bool {
    let mut points = contour
        .iter()
        .flat_map(Curve::points)
        .map(|p| p.map(|x| x as i64));
    let Some(first) = points.next() else {
        return true;
    };
    let offset = |[x, y]: [i64; 2]| [x - first[0], y - first[1]];
    let mut offsets = points.map(offset);
    let Some([x, y]) = offsets.find(|offset| *offset != [0, 0]) else {
        return true;
    };
    offsets.all(|[dx, dy]| x * dy == y * dx)
}
