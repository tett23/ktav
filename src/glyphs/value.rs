//! The position values and coordinates of a manifest (ADR 0086), which may
//! change between the masters of a variable font (ADR 0087), and how the
//! layout tables hold them.
//!
//! A manifest gives a [`Scalar`]. [`Values`] turns it into the [`Value`] of
//! a font: the value at the default of the free axes, and the row of the
//! ItemVariationStore that has its deltas.

use super::variation::{Axis, Master, Space, Varying, tables::Store};
use super::{coordinate_out_of_range, invalid_manifest, invalid_output};
use crate::Result;
use crate::compose_layout::Obj;
use crate::font_data::sofel;
use serde::{Deserialize, Serialize};
use sofel::device::Device;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// A position value or a coordinate in font units, as a manifest gives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    untagged,
    expecting = "expected an integer from -32768 to 32767, or a table of such integers for `default` and masters"
)]
pub enum Scalar {
    /// The same value in the whole font.
    Fixed(i16),
    /// The value at the default, and those of the masters that have one.
    Varied {
        default: i16,
        #[serde(flatten)]
        masters: BTreeMap<String, i16>,
    },
}

impl Default for Scalar {
    fn default() -> Self {
        Scalar::Fixed(0)
    }
}

impl Scalar {
    pub(super) fn default_value(&self) -> i16 {
        match self {
            Scalar::Fixed(default) | Scalar::Varied { default, .. } => *default,
        }
    }

    /// Whether the value is 0 in every master.
    pub(super) fn is_zero(&self) -> bool {
        match self {
            Scalar::Fixed(value) => *value == 0,
            Scalar::Varied { default, masters } => {
                *default == 0 && masters.values().all(|value| *value == 0)
            }
        }
    }
}

/// `[x, y]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Point<T = Scalar>(pub T, pub T);

/// The adjustment of one glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Adjustment<T = Scalar> {
    pub x: T,
    pub y: T,
    pub x_advance: T,
    pub y_advance: T,
}

impl Adjustment {
    pub(super) fn is_zero(&self) -> bool {
        [&self.x, &self.y, &self.x_advance, &self.y_advance]
            .into_iter()
            .all(Scalar::is_zero)
    }
}

/// A value of a font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Value {
    /// The value at the default instance, which the tables hold directly.
    pub(super) default: i16,
    /// The outer and the inner index of the deltas, when it varies.
    pub(super) deltas: Option<(u16, u16)>,
}

/// Resolves the values of a manifest over a space and collects their
/// deltas.
pub(super) struct Values<'a> {
    space: &'a Space,
    masters: &'a [Master],
    store: RefCell<Store>,
}

impl<'a> Values<'a> {
    pub(super) fn new(space: &'a Space, masters: &'a [Master]) -> Self {
        Values {
            space,
            masters,
            store: RefCell::default(),
        }
    }

    /// The free axes.
    pub(super) fn axes(&self) -> &'a [Axis] {
        &self.space.axes
    }

    pub(super) fn scalar(&self, scalar: &Scalar) -> Result<Value> {
        let masters = match scalar {
            Scalar::Fixed(default) => {
                return Ok(Value {
                    default: *default,
                    deltas: None,
                });
            }
            Scalar::Varied { masters, .. } => masters,
        };
        let known = |name: &&String| self.masters.iter().any(|master| master.name == **name);
        if let Some(name) = masters.keys().find(|name| !known(name)) {
            return Err(invalid_manifest(format!(
                "A value refers to the missing master {name:?}."
            )));
        }
        let resolved = self.varying(scalar);
        let varies = resolved.deltas.iter().any(|delta| *delta != 0);
        Ok(Value {
            default: i16::try_from(resolved.default).map_err(|_| {
                coordinate_out_of_range(format!(
                    "A value of the masters is {}, outside -32768 to 32767.",
                    resolved.default
                ))
            })?,
            deltas: varies
                .then(|| self.store.borrow_mut().row(&resolved.deltas))
                .transpose()?,
        })
    }

    pub(super) fn point(&self, point: &Point) -> Result<Point<Value>> {
        Ok(Point(self.scalar(&point.0)?, self.scalar(&point.1)?))
    }

    pub(super) fn adjustment(&self, adjustment: &Adjustment) -> Result<Adjustment<Value>> {
        Ok(Adjustment {
            x: self.scalar(&adjustment.x)?,
            y: self.scalar(&adjustment.y)?,
            x_advance: self.scalar(&adjustment.x_advance)?,
            y_advance: self.scalar(&adjustment.y_advance)?,
        })
    }

    /// Checks that values ascend at the default and wherever the regions
    /// peak. A master without a value keeps what the others move there.
    pub(super) fn ascend(&self, scalars: &[Scalar]) -> bool {
        let places: Vec<Vec<i32>> = scalars
            .iter()
            .map(|scalar| {
                let varying = self.varying(scalar);
                std::iter::once(varying.default)
                    .chain(self.space.peaks(&varying))
                    .collect()
            })
            .collect();
        places.is_sorted_by(|a, b| a.iter().zip(b).all(|(a, b)| a < b))
    }

    fn varying(&self, scalar: &Scalar) -> Varying {
        let values: Vec<Option<i32>> = self
            .masters
            .iter()
            .map(|master| match scalar {
                Scalar::Fixed(_) => None,
                Scalar::Varied { masters, .. } => masters.get(&master.name).copied().map(i32::from),
            })
            .collect();
        self.space
            .resolve(i32::from(scalar.default_value()), &values)
    }

    /// The ItemVariationStore of the values so far, or nothing when none of
    /// them varies.
    pub(super) fn store(&self) -> Vec<u8> {
        let store = self.store.borrow();
        if store.is_empty() {
            Vec::new()
        } else {
            store.bytes(self.space)
        }
    }
}

impl Adjustment<Value> {
    /// The values in the order of the ValueFormat bits.
    fn fields(self) -> [Value; 4] {
        [self.x, self.y, self.x_advance, self.y_advance]
    }

    /// The ValueFormat bits that this adjustment needs.
    pub(super) fn format(self) -> u16 {
        let fields = self.fields().into_iter().zip([1u16, 2, 4, 8]);
        fields.fold(0, |format, (value, bit)| {
            let value_bit = if value == Value::default() { 0 } else { bit };
            let device_bit = if value.deltas.is_some() { bit << 4 } else { 0 };
            format | value_bit | device_bit
        })
    }
}

/// The VariationIndex table of a value; a value that does not vary has none.
fn device(value: Value) -> Option<Obj> {
    const VARIATION_INDEX: u16 = 0x8000;
    value
        .deltas
        .map(|(outer, inner)| Obj::new().words(&[outer, inner, VARIATION_INDEX]))
}

/// Appends the fields of a ValueRecord. Device offsets are from `obj`.
pub(super) fn value_record(obj: Obj, format: u16, value: Adjustment<Value>) -> Obj {
    let fields = || value.fields().into_iter().zip([1u16, 2, 4, 8]);
    let obj = fields()
        .filter(|(_, bit)| format & bit != 0)
        .fold(obj, |obj, (value, _)| obj.i16(value.default));
    fields()
        .filter(|(_, bit)| format & (bit << 4) != 0)
        .fold(obj, |obj, (value, _)| obj.link(device(value)))
}

/// A table of a format, coordinates and their device offsets: the format is
/// 1 without devices and 3 with them (Anchor, CaretValue).
fn coordinates(values: &[Value]) -> Obj {
    let varies = values.iter().any(|value| value.deltas.is_some());
    let format = if varies { 3 } else { 1 };
    let obj = values
        .iter()
        .fold(Obj::new().u16(format), |obj, value| obj.i16(value.default));
    if varies {
        values
            .iter()
            .fold(obj, |obj, value| obj.link(device(*value)))
    } else {
        obj
    }
}

pub(super) fn anchor(point: &Point<Value>) -> Obj {
    coordinates(&[point.0, point.1])
}

pub(super) fn caret(value: Value) -> Obj {
    coordinates(&[value])
}

/// A BaseCoord.
pub(super) fn base_coord(value: i16) -> Obj {
    Obj::new().u16(1).i16(value)
}

/// Appends a MathValueRecord without a device.
pub(super) fn math_value(obj: Obj, value: i16) -> Obj {
    obj.i16(value).link(None)
}

/// The value that a table holds.
pub(super) fn read_value(default: i16, device: Option<Device<'_>>) -> Result<Value> {
    let deltas = match device {
        None => None,
        Some(device) => Some(device.variation_index().ok_or_else(|| {
            invalid_output("The output has a Device table that the manifest does not have.")
        })?),
    };
    Ok(Value { default, deltas })
}

/// The value of a `BASE` or a `MATH`, which never varies.
pub(super) fn read_fixed(value: i16, device: Option<Device<'_>>) -> Result<i16> {
    match device {
        None => Ok(value),
        Some(_) => Err(invalid_output(
            "The output has a Device table that the manifest does not have.",
        )),
    }
}

pub(super) fn read_adjustment(value: &sofel::gpos::ValueRecord<'_>) -> Result<Adjustment<Value>> {
    Ok(Adjustment {
        x: read_value(value.x_placement, value.x_placement_device)?,
        y: read_value(value.y_placement, value.y_placement_device)?,
        x_advance: read_value(value.x_advance, value.x_advance_device)?,
        y_advance: read_value(value.y_advance, value.y_advance_device)?,
    })
}

pub(super) fn read_anchor(anchor: &sofel::gpos::Anchor<'_>) -> Result<Point<Value>> {
    use sofel::gpos::Anchor;
    match *anchor {
        Anchor::Format1 { x, y } => Ok(Point(read_value(x, None)?, read_value(y, None)?)),
        Anchor::Format3 {
            x,
            y,
            x_device,
            y_device,
        } => Ok(Point(read_value(x, x_device)?, read_value(y, y_device)?)),
        Anchor::Format2 { .. } => Err(invalid_output(
            "The output has an anchor of a contour point.",
        )),
    }
}
