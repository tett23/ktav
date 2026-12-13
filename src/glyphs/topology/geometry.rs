use super::{Point, Segment};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Curve {
    Line([Point; 2]),
    Quad([Point; 3]),
    Cubic([Point; 4]),
}

impl Curve {
    pub(super) fn points(&self) -> &[Point] {
        match self {
            Self::Line(points) => points,
            Self::Quad(points) => points,
            Self::Cubic(points) => points,
        }
    }
}

pub(super) fn curves(contour: &[Segment]) -> Vec<Curve> {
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

#[derive(Clone, Copy)]
pub(super) struct BoxPoint {
    pub(super) low: Point,
    pub(super) high: Point,
}

impl BoxPoint {
    pub(super) fn exact(point: Point) -> Self {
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

    pub(super) fn disjoint(self, other: Self) -> bool {
        (0..2).any(|axis| self.high[axis] < other.low[axis] || other.high[axis] < self.low[axis])
    }

    pub(super) fn span(self) -> f64 {
        (self.high[0] - self.low[0]).max(self.high[1] - self.low[1])
    }
}

#[derive(Clone, Copy)]
pub(super) struct Controls {
    points: [BoxPoint; 4],
    len: usize,
}

impl Controls {
    pub(super) fn points(&self) -> &[BoxPoint] {
        &self.points[..self.len]
    }

    pub(super) fn new(curve: &Curve) -> Self {
        let points = curve.points();
        Self {
            points: std::array::from_fn(|index| {
                BoxPoint::exact(points[index.min(points.len() - 1)])
            }),
            len: points.len(),
        }
    }

    pub(super) fn bounds(self) -> BoxPoint {
        self.points[..self.len]
            .iter()
            .copied()
            .reduce(BoxPoint::union)
            .unwrap()
    }

    pub(super) fn split(self) -> (Self, Self) {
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
