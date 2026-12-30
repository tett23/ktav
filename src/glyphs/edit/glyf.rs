//! `glyf` glyphs of the source font as bytes (ADR 0047, 複合の字形 and
//! 輪郭の形): reading `loca`, parsing simple and composite glyphs, placing
//! components, encoding simple glyphs, and the boxes of quadratic outlines.

use super::unsupported_source;
use crate::Result;

/// A point of a quadratic outline: x, y and whether it is on the curve.
pub(crate) type Point = (f64, f64, bool);

/// A `glyf` table and its `loca`, from which single glyphs are read.
pub(crate) struct Table<'a> {
    long: bool,
    loca: &'a [u8],
    glyf: &'a [u8],
}

impl<'a> Table<'a> {
    pub(crate) fn new(head: &[u8], loca: &'a [u8], glyf: &'a [u8]) -> Result<Self> {
        Ok(Self {
            long: word(head, 50)? != 0,
            loca,
            glyf,
        })
    }

    /// The description of one glyph.
    pub(crate) fn glyph(&self, id: u16) -> Result<&'a [u8]> {
        let offset = |index: usize| -> Result<usize> {
            if self.long {
                long_at(self.loca, index * 4).map(|value| value as usize)
            } else {
                word(self.loca, index * 2).map(|value| usize::from(value) * 2)
            }
        };
        let index = usize::from(id);
        let (start, end) = (offset(index)?, offset(index + 1)?);
        self.glyf
            .get(start..end)
            .ok_or_else(|| unsupported_source(format!("glyf glyph {index} is out of bounds.")))
    }
}

/// The glyph descriptions of a `glyf` table, by glyph id.
pub(crate) fn read<'a>(
    head: &[u8],
    loca: &'a [u8],
    glyf: &'a [u8],
    count: u16,
) -> Result<Vec<&'a [u8]>> {
    let table = Table::new(head, loca, glyf)?;
    (0..count).map(|id| table.glyph(id)).collect()
}

/// `loca` and `glyf` of glyph descriptions, with the short format when its
/// offsets fit, and `indexToLocFormat`.
pub(crate) fn write(glyphs: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>, u16) {
    let mut glyf = Vec::new();
    let mut offsets = vec![0usize];
    for data in glyphs {
        glyf.extend(data);
        glyf.resize(glyf.len().next_multiple_of(2), 0);
        offsets.push(glyf.len());
    }
    if glyf.len() / 2 <= usize::from(u16::MAX) {
        let loca = offsets
            .iter()
            .flat_map(|offset| ((offset / 2) as u16).to_be_bytes())
            .collect();
        (loca, glyf, 0)
    } else {
        let loca = offsets
            .iter()
            .flat_map(|offset| (*offset as u32).to_be_bytes())
            .collect();
        (loca, glyf, 1)
    }
}

pub(crate) const ARGS_ARE_XY_VALUES: u16 = 0x0002;
pub(crate) const USE_MY_METRICS: u16 = 0x0200;

/// A component record of a composite glyph.
#[derive(Clone, Debug)]
pub(crate) struct Component {
    pub(crate) glyph: u16,
    pub(crate) flags: u16,
    pub(crate) args: (i32, i32),
    /// xx, yx, xy, yy.
    pub(crate) matrix: [f64; 4],
}

/// A parsed glyph description.
#[derive(Clone, Debug)]
pub(crate) enum Parsed {
    Empty,
    Simple {
        contours: Vec<Vec<Point>>,
        overlap: bool,
    },
    Composite(Vec<Component>),
}

fn word(data: &[u8], at: usize) -> Result<u16> {
    data.get(at..at + 2)
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .ok_or_else(|| unsupported_source("A glyf or loca table is truncated."))
}

fn long_at(data: &[u8], at: usize) -> Result<u32> {
    data.get(at..at + 4)
        .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
        .ok_or_else(|| unsupported_source("A glyf or loca table is truncated."))
}

fn byte(data: &[u8], at: usize) -> Result<u8> {
    data.get(at)
        .copied()
        .ok_or_else(|| unsupported_source("A glyf glyph is truncated."))
}

pub(crate) fn parse(data: &[u8]) -> Result<Parsed> {
    if data.is_empty() {
        return Ok(Parsed::Empty);
    }
    let contours = word(data, 0)? as i16;
    if contours >= 0 {
        parse_simple(data, usize::from(contours as u16))
    } else {
        parse_composite(data)
    }
}

fn parse_simple(data: &[u8], count: usize) -> Result<Parsed> {
    let ends = (0..count)
        .map(|index| word(data, 10 + index * 2))
        .collect::<Result<Vec<u16>>>()?;
    if ends.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(unsupported_source("A glyf glyph has unsorted end points."));
    }
    let points = ends.last().map_or(0, |end| usize::from(*end) + 1);
    let instructions = usize::from(word(data, 10 + count * 2)?);
    let mut at = 12 + count * 2 + instructions;
    let mut flags = Vec::with_capacity(points);
    while flags.len() < points {
        let flag = byte(data, at)?;
        at += 1;
        flags.push(flag);
        if flag & 0x08 != 0 {
            let repeat = byte(data, at)?;
            at += 1;
            for _ in 0..repeat {
                flags.push(flag);
            }
        }
    }
    if flags.len() > points {
        return Err(unsupported_source("A glyf glyph repeats a flag too far."));
    }
    let mut read_axis = |short: u8, same: u8| -> Result<Vec<i32>> {
        let mut value = 0i32;
        flags
            .iter()
            .map(|flag| {
                if flag & short != 0 {
                    let delta = i32::from(byte(data, at)?);
                    at += 1;
                    value += if flag & same != 0 { delta } else { -delta };
                } else if flag & same == 0 {
                    value += i32::from(word(data, at)? as i16);
                    at += 2;
                }
                Ok(value)
            })
            .collect()
    };
    let xs = read_axis(0x02, 0x10)?;
    let ys = read_axis(0x04, 0x20)?;
    let mut contours = Vec::with_capacity(count);
    let mut start = 0;
    for end in ends {
        let end = usize::from(end);
        contours.push(
            (start..=end)
                .map(|index| {
                    (
                        f64::from(xs[index] as i16),
                        f64::from(ys[index] as i16),
                        flags[index] & 0x01 != 0,
                    )
                })
                .collect(),
        );
        start = end + 1;
    }
    Ok(Parsed::Simple {
        contours,
        overlap: flags.first().is_some_and(|flag| flag & 0x40 != 0),
    })
}

fn parse_composite(data: &[u8]) -> Result<Parsed> {
    let mut at = 10;
    let mut components = Vec::new();
    loop {
        let flags = word(data, at)?;
        let glyph = word(data, at + 2)?;
        at += 4;
        let xy = flags & ARGS_ARE_XY_VALUES != 0;
        let args = if flags & 0x0001 != 0 {
            let (a, b) = (word(data, at)?, word(data, at + 2)?);
            at += 4;
            if xy {
                (i32::from(a as i16), i32::from(b as i16))
            } else {
                (i32::from(a), i32::from(b))
            }
        } else {
            let (a, b) = (byte(data, at)?, byte(data, at + 1)?);
            at += 2;
            if xy {
                (i32::from(a as i8), i32::from(b as i8))
            } else {
                (i32::from(a), i32::from(b))
            }
        };
        let f2dot14 = |at: usize| word(data, at).map(|value| f64::from(value as i16) / 16384.0);
        let matrix = if flags & 0x0008 != 0 {
            let scale = f2dot14(at)?;
            at += 2;
            [scale, 0.0, 0.0, scale]
        } else if flags & 0x0040 != 0 {
            let (x, y) = (f2dot14(at)?, f2dot14(at + 2)?);
            at += 4;
            [x, 0.0, 0.0, y]
        } else if flags & 0x0080 != 0 {
            let m = [
                f2dot14(at)?,
                f2dot14(at + 2)?,
                f2dot14(at + 4)?,
                f2dot14(at + 6)?,
            ];
            at += 8;
            m
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        components.push(Component {
            glyph,
            flags,
            args,
            matrix,
        });
        if flags & 0x0020 == 0 {
            return Ok(Parsed::Composite(components));
        }
    }
}

/// The contours of a glyph with its components placed. `glyph` gives the
/// parsed description of each glyph id.
pub(crate) fn expanded(
    id: u16,
    glyph: &dyn Fn(u16) -> Result<Parsed>,
    depth: usize,
) -> Result<Vec<Vec<Point>>> {
    if depth > 32 {
        return Err(unsupported_source(
            "A TrueType component chain exceeds 32 levels.",
        ));
    }
    match glyph(id)? {
        Parsed::Empty => Ok(Vec::new()),
        Parsed::Simple { contours, .. } => Ok(contours),
        Parsed::Composite(components) => {
            let mut out: Vec<Vec<Point>> = Vec::new();
            for component in components {
                let [xx, yx, xy, yy] = component.matrix;
                let transform = |x: f64, y: f64| (x * xx + y * xy, x * yx + y * yy);
                let child: Vec<Vec<Point>> = expanded(component.glyph, glyph, depth + 1)?
                    .into_iter()
                    .map(|contour| {
                        contour
                            .into_iter()
                            .map(|(x, y, on)| {
                                let (x, y) = transform(x, y);
                                (x, y, on)
                            })
                            .collect()
                    })
                    .collect();
                let (dx, dy) = if component.flags & ARGS_ARE_XY_VALUES != 0 {
                    let (x, y) = (f64::from(component.args.0), f64::from(component.args.1));
                    if component.flags & 0x0800 != 0 {
                        transform(x, y)
                    } else {
                        (x, y)
                    }
                } else {
                    let parent: Vec<&Point> = out.iter().flatten().collect();
                    let own: Vec<&Point> = child.iter().flatten().collect();
                    let missing =
                        || unsupported_source("A component point number is out of range.");
                    let p = parent.get(component.args.0 as usize).ok_or_else(missing)?;
                    let c = own.get(component.args.1 as usize).ok_or_else(missing)?;
                    (p.0 - c.0, p.1 - c.1)
                };
                out.extend(child.into_iter().map(|contour| {
                    contour
                        .into_iter()
                        .map(|(x, y, on)| (x + dx, y + dy, on))
                        .collect()
                }));
            }
            Ok(out)
        }
    }
}

/// The box of a quadratic outline with the extrema of its curves, the
/// minimum rounded down and the maximum up (ADR 0045, 外接の箱とサイド
/// ベアリング). `None` for an outline without points.
pub(crate) fn bounds(contours: &[Vec<Point>]) -> Option<[f64; 4]> {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    let mut add = |p: [f64; 2]| {
        for axis in 0..2 {
            low[axis] = low[axis].min(p[axis]);
            high[axis] = high[axis].max(p[axis]);
        }
    };
    for contour in contours {
        let n = contour.len();
        for (index, &(x, y, on)) in contour.iter().enumerate() {
            if on {
                add([x, y]);
                continue;
            }
            let neighbor = |other: usize| {
                let (ox, oy, on) = contour[other % n];
                if on {
                    [ox, oy]
                } else {
                    [(ox + x) / 2.0, (oy + y) / 2.0]
                }
            };
            let (start, end) = (neighbor(index + n - 1), neighbor(index + 1));
            add(start);
            add(end);
            let control = [x, y];
            for axis in 0..2 {
                let denominator = start[axis] - 2.0 * control[axis] + end[axis];
                if denominator != 0.0 {
                    let t = (start[axis] - control[axis]) / denominator;
                    if t > 0.0 && t < 1.0 {
                        let u = 1.0 - t;
                        add(std::array::from_fn(|i| {
                            u * u * start[i] + 2.0 * u * t * control[i] + t * t * end[i]
                        }));
                    }
                }
            }
        }
    }
    (low[0] <= high[0]).then(|| {
        [
            low[0].floor(),
            low[1].floor(),
            high[0].ceil(),
            high[1].ceil(),
        ]
    })
}

/// Encodes a simple glyph of integer points without instructions.
pub(crate) fn encode_simple(
    contours: &[Vec<(i16, i16, bool)>],
    overlap: bool,
    bounds: [i16; 4],
) -> Result<Vec<u8>> {
    let count = i16::try_from(contours.len())
        .map_err(|_| super::coordinate_out_of_range("A glyph has more than 32767 contours."))?;
    let mut data = count.to_be_bytes().to_vec();
    for value in bounds {
        data.extend(value.to_be_bytes());
    }
    let mut end: i64 = -1;
    for contour in contours {
        end += contour.len() as i64;
        let end = u16::try_from(end)
            .map_err(|_| super::coordinate_out_of_range("A glyph has more than 65535 points."))?;
        data.extend(end.to_be_bytes());
    }
    data.extend(0u16.to_be_bytes());
    let points: Vec<&(i16, i16, bool)> = contours.iter().flatten().collect();
    let mut flags = Vec::with_capacity(points.len());
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let (mut previous_x, mut previous_y) = (0i32, 0i32);
    for (index, &&(x, y, on)) in points.iter().enumerate() {
        let mut flag = u8::from(on);
        if index == 0 && overlap {
            flag |= 0x40;
        }
        for (value, previous, short, same, out) in [
            (i32::from(x), &mut previous_x, 0x02u8, 0x10u8, &mut xs),
            (i32::from(y), &mut previous_y, 0x04, 0x20, &mut ys),
        ] {
            let delta = value - *previous;
            *previous = value;
            if delta == 0 {
                flag |= same;
            } else if (-255..=255).contains(&delta) {
                flag |= short;
                if delta > 0 {
                    flag |= same;
                }
                out.push(delta.unsigned_abs() as u8);
            } else {
                let delta = i16::try_from(delta).map_err(|_| {
                    super::coordinate_out_of_range(format!(
                        "Two adjacent points are {delta} font units apart, outside -32768 to 32767."
                    ))
                })?;
                out.extend(delta.to_be_bytes());
            }
        }
        flags.push(flag);
    }
    data.extend(flags);
    data.extend(xs);
    data.extend(ys);
    Ok(data)
}

/// A description with its header box replaced.
pub(crate) fn with_box(data: &[u8], bounds: [i16; 4]) -> Vec<u8> {
    let mut out = data.to_vec();
    for (index, value) in bounds.iter().enumerate() {
        out[2 + index * 2..4 + index * 2].copy_from_slice(&value.to_be_bytes());
    }
    out
}

/// The header box of a description.
pub(crate) fn header_box(data: &[u8]) -> Option<[i16; 4]> {
    (data.len() >= 10).then(|| {
        std::array::from_fn(|index| i16::from_be_bytes([data[2 + index * 2], data[3 + index * 2]]))
    })
}
