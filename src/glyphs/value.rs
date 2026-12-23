//! The position values and coordinates of a manifest (ADR 0086) and how the
//! layout tables hold them.
//!
//! A [`Scalar`] has one value now. A variable font gives a value to each
//! master: its variant would write a VariationIndex through [`device`], and
//! every writer here already leaves the room for that offset.

use super::invalid_output;
use crate::Result;
use crate::compose_layout::Obj;
use crate::font_data::sofel;
use serde::{Deserialize, Serialize};
use sofel::device::Device;

/// A position value or a coordinate in font units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(untagged)]
pub enum Scalar {
    /// The same value in the whole font.
    Fixed(i16),
}

impl Default for Scalar {
    fn default() -> Self {
        Scalar::Fixed(0)
    }
}

impl<'de> Deserialize<'de> for Scalar {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        i16::deserialize(deserializer).map(Scalar::Fixed)
    }
}

impl Scalar {
    /// The value at the default instance, which the tables hold directly.
    pub(super) fn default_value(self) -> i16 {
        match self {
            Scalar::Fixed(value) => value,
        }
    }

    pub(super) fn is_zero(self) -> bool {
        self == Scalar::default()
    }
}

/// `[x, y]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Point(pub Scalar, pub Scalar);

/// The adjustment of one glyph.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(default, deny_unknown_fields)]
pub struct Adjustment {
    pub x: Scalar,
    pub y: Scalar,
    pub x_advance: Scalar,
    pub y_advance: Scalar,
}

impl Adjustment {
    /// The values in the order of the ValueFormat bits.
    fn fields(self) -> [Scalar; 4] {
        [self.x, self.y, self.x_advance, self.y_advance]
    }

    pub(super) fn is_zero(self) -> bool {
        self.fields().into_iter().all(Scalar::is_zero)
    }

    /// The ValueFormat bits that this adjustment needs.
    pub(super) fn format(self) -> u16 {
        let fields = self.fields().into_iter().zip([1u16, 2, 4, 8]);
        fields.fold(0, |format, (value, bit)| {
            let static_bit = if value.is_zero() { 0 } else { bit };
            let device_bit = if device(value).is_some() { bit << 4 } else { 0 };
            format | static_bit | device_bit
        })
    }
}

/// The Device or VariationIndex table of a value; a fixed value has none.
fn device(value: Scalar) -> Option<Obj> {
    match value {
        Scalar::Fixed(_) => None,
    }
}

/// Appends the fields of a ValueRecord. Device offsets are from `obj`.
pub(super) fn value_record(obj: Obj, format: u16, value: Adjustment) -> Obj {
    let fields = || value.fields().into_iter().zip([1u16, 2, 4, 8]);
    let obj = fields()
        .filter(|(_, bit)| format & bit != 0)
        .fold(obj, |obj, (value, _)| obj.i16(value.default_value()));
    fields()
        .filter(|(_, bit)| format & (bit << 4) != 0)
        .fold(obj, |obj, (value, _)| obj.link(device(value)))
}

/// A table of a format, coordinates and their device offsets: the format is
/// 1 without devices and 3 with them (Anchor, CaretValue, BaseCoord).
fn coordinates(values: &[Scalar]) -> Obj {
    let devices: Vec<Option<Obj>> = values.iter().map(|value| device(*value)).collect();
    let varies = devices.iter().any(Option::is_some);
    let obj = values
        .iter()
        .fold(Obj::new().u16(if varies { 3 } else { 1 }), |obj, value| {
            obj.i16(value.default_value())
        });
    if varies {
        devices.into_iter().fold(obj, Obj::link)
    } else {
        obj
    }
}

pub(super) fn anchor(point: &Point) -> Obj {
    coordinates(&[point.0, point.1])
}

/// A CaretValue or a BaseCoord.
pub(super) fn coordinate(value: Scalar) -> Obj {
    coordinates(&[value])
}

/// Appends a MathValueRecord. The device offset is from `obj`.
pub(super) fn math_value(obj: Obj, value: Scalar) -> Obj {
    obj.i16(value.default_value()).link(device(value))
}

/// The value that a table holds. No writer makes a device yet.
pub(super) fn read_scalar(value: i16, device: Option<Device<'_>>) -> Result<Scalar> {
    match device {
        None => Ok(Scalar::Fixed(value)),
        Some(_) => Err(invalid_output(
            "The output has a Device table that the manifest does not have.",
        )),
    }
}

pub(super) fn read_adjustment(value: &sofel::gpos::ValueRecord<'_>) -> Result<Adjustment> {
    Ok(Adjustment {
        x: read_scalar(value.x_placement, value.x_placement_device)?,
        y: read_scalar(value.y_placement, value.y_placement_device)?,
        x_advance: read_scalar(value.x_advance, value.x_advance_device)?,
        y_advance: read_scalar(value.y_advance, value.y_advance_device)?,
    })
}

pub(super) fn read_anchor(anchor: &sofel::gpos::Anchor<'_>) -> Result<Point> {
    use sofel::gpos::Anchor;
    match *anchor {
        Anchor::Format1 { x, y } => Ok(Point(Scalar::Fixed(x), Scalar::Fixed(y))),
        Anchor::Format3 {
            x,
            y,
            x_device,
            y_device,
        } => Ok(Point(read_scalar(x, x_device)?, read_scalar(y, y_device)?)),
        Anchor::Format2 { .. } => Err(invalid_output(
            "The output has an anchor of a contour point.",
        )),
    }
}
