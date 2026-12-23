//! Variable axes and masters of a manifest (ADR 0087): `[[axis]]`,
//! `[[master]]`, `[[instance]]` and `[[axis_value]]`, and the values that
//! change between the masters.
//!
//! A master sits at the default or at an end of every axis, so its
//! normalized coordinates are -1, 0 or 1 (its [`Signs`]). [`Space`] turns
//! the values of the masters into a default value and one delta for each
//! variation region, after it applies the axes that a profile fixes.

pub(super) mod tables;

use super::manifest::{Glyph, name_is_valid, ranged, utf16_text};
use super::outline::{Contour, Segment, reversed};
use super::truetype::{self, GlyfPoint};
use super::{coordinate_out_of_range, invalid_manifest};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Values on axes by tag. An absent axis is at its default.
pub type Location = BTreeMap<String, f64>;

/// The name of the values that `[[glyph]]` and `[font]` give.
const DEFAULT_MASTER: &str = "default";

/// The most tuples that `gvar` keeps for a glyph.
const MASTER_LIMIT: usize = 0x0FFF;

/// The variable tables of a manifest.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Variation {
    #[serde(rename = "axis", skip_serializing_if = "Vec::is_empty")]
    pub axes: Vec<Axis>,
    #[serde(rename = "master", skip_serializing_if = "Vec::is_empty")]
    pub masters: Vec<Master>,
    #[serde(rename = "instance", skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<NamedInstance>,
    #[serde(rename = "axis_value", skip_serializing_if = "Vec::is_empty")]
    pub axis_values: Vec<AxisValue>,
}

/// One `[[axis]]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Axis {
    pub tag: String,
    pub name: String,
    pub min: f64,
    pub default: f64,
    pub max: f64,
    /// Pairs of axis values: the first is drawn as the second (`avar`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub map: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
}

/// One `[[master]]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Master {
    pub name: String,
    pub location: Location,
    /// The folder that has the master's SVG of each glyph under the path
    /// of the glyph's own `svg`.
    pub svg: PathBuf,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sparse: bool,
    #[serde(default, skip_serializing_if = "MasterMetrics::is_empty")]
    pub metrics: MasterMetrics,
}

/// The font metrics of a master. An absent metric does not vary.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MasterMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_height: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cap_height: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline_position: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline_thickness: Option<i16>,
}

impl MasterMetrics {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The metrics in the order of [`tables::METRIC_TAGS`].
    fn values(&self) -> [Option<i16>; 4] {
        [
            self.cap_height,
            self.underline_position,
            self.underline_thickness,
            self.x_height,
        ]
    }
}

/// One `[[instance]]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NamedInstance {
    pub name: String,
    #[serde(default)]
    pub location: Location,
}

/// One `[[axis_value]]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AxisValue {
    pub axis: String,
    pub value: f64,
    pub name: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub elidable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked: Option<f64>,
}

pub(super) fn is_false(value: &bool) -> bool {
    !value
}

/// An integer, or one integer for each named master.
#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "expected an integer or a table of an integer for `default` and each master"
)]
pub(super) enum RawValue {
    Same(i64),
    Masters(BTreeMap<String, i64>),
}

impl RawValue {
    /// The default value and the values of the masters that have one.
    pub(super) fn read(
        self,
        key: &str,
        masters: &[Master],
    ) -> Result<(i16, BTreeMap<String, i16>)> {
        let range = i64::from(i16::MIN)..=i64::from(i16::MAX);
        let int16 = |value| ranged(key, value, range.clone()).map(|value| value as i16);
        let mut values = match self {
            RawValue::Same(value) => return Ok((int16(value)?, BTreeMap::new())),
            RawValue::Masters(values) => values,
        };
        let default = values.remove(DEFAULT_MASTER).ok_or_else(|| {
            invalid_manifest(format!("A {key} for masters needs a `default` value."))
        })?;
        let values = values
            .into_iter()
            .map(|(name, value)| {
                if masters.iter().any(|master| master.name == name) {
                    int16(value).map(|value| (name, value))
                } else {
                    Err(invalid_manifest(format!(
                        "A {key} refers to the missing master {name:?}."
                    )))
                }
            })
            .collect::<Result<_>>()?;
        Ok((int16(default)?, values))
    }
}

/// A 16.16 number, as `fvar` and `STAT` keep axis values.
fn fixed(value: f64) -> i32 {
    (value * 65536.0).round() as i32
}

/// Whether a value fits in 16.16.
fn is_axis_value(value: f64) -> bool {
    (-32768.0..32768.0 - 1.0 / 65536.0).contains(&value)
}

/// 1.0 in 2.14.
const ONE: i16 = 0x4000;

impl Axis {
    /// Whether a value is on the axis.
    fn contains(&self, value: f64) -> bool {
        is_axis_value(value) && (fixed(self.min)..=fixed(self.max)).contains(&fixed(value))
    }

    /// The coordinate of a value in the range, before `avar`.
    fn linear(&self, value: f64) -> f64 {
        let [value, min, default, max] =
            [value, self.min, self.default, self.max].map(|value| f64::from(fixed(value)));
        if value < default {
            (value - default) / (default - min)
        } else if value > default {
            (value - default) / (max - default)
        } else {
            0.0
        }
    }

    /// The coordinate of an end or the default of the axis.
    fn sign(&self, value: f64) -> Option<i8> {
        let value = fixed(value);
        if value == fixed(self.default) {
            Some(0)
        } else if value == fixed(self.min) {
            Some(-1)
        } else if value == fixed(self.max) {
            Some(1)
        } else {
            None
        }
    }

    /// The `avar` pairs in 2.14, ascending, with the three required ones.
    fn segments(&self) -> Result<Vec<[i16; 2]>> {
        let invalid = |what: &str| {
            Err(invalid_manifest(format!(
                "The map of the axis {:?} {what}.",
                self.tag
            )))
        };
        if self
            .map
            .iter()
            .flatten()
            .any(|value| !self.contains(*value))
        {
            return invalid("has a value outside the axis");
        }
        let pairs: BTreeSet<[i16; 2]> = self
            .map
            .iter()
            .map(|pair| pair.map(|value| (self.linear(value) * f64::from(ONE)).round() as i16))
            .chain([-ONE, 0, ONE].map(|value| [value; 2]))
            .collect();
        let pairs: Vec<_> = pairs.into_iter().collect();
        if pairs.windows(2).any(|pair| pair[0][0] == pair[1][0]) {
            return invalid("must keep min, default and max, and give each value once");
        }
        if pairs.windows(2).any(|pair| pair[0][1] > pair[1][1]) {
            return invalid("must not descend");
        }
        Ok(pairs)
    }

    /// The normalized coordinate of a value, a multiple of 1/16384, as
    /// `fvar` and `avar` give it.
    fn normalized(&self, value: f64) -> Result<f64> {
        let one = f64::from(ONE);
        let linear = self.linear(value) * one;
        let segments = self.segments()?;
        let mapped = segments
            .windows(2)
            .map(|pair| (pair[0].map(f64::from), pair[1].map(f64::from)))
            .find(|(_, end)| linear <= end[0])
            .map_or(linear, |(start, end)| {
                start[1] + (linear - start[0]) * (end[1] - start[1]) / (end[0] - start[0])
            });
        Ok(mapped.round() / one)
    }

    fn check(&self) -> Result<()> {
        if !(self.tag.len() == 4
            && self.tag.bytes().all(|b| b.is_ascii_alphanumeric())
            && self.tag.starts_with(|c: char| c.is_ascii_alphabetic()))
        {
            return Err(invalid_manifest(format!(
                "Use an axis tag of 4 ASCII letters and digits that starts with a letter, not {:?}.",
                self.tag
            )));
        }
        check_text("axis name", &self.name)?;
        let ordered = [self.min, self.default, self.max]
            .iter()
            .all(|value| is_axis_value(*value))
            && fixed(self.min) <= fixed(self.default)
            && fixed(self.default) <= fixed(self.max)
            && fixed(self.min) < fixed(self.max);
        if !ordered {
            return Err(invalid_manifest(format!(
                "The axis {:?} needs min <= default <= max and min < max, from -32768 to 32767.",
                self.tag
            )));
        }
        self.segments().map(|_| ())
    }
}

fn check_text(key: &str, text: &str) -> Result<()> {
    utf16_text(key, Some(text.to_owned()), 255).map(|_| ())
}

/// Whether a master or profile name follows the glyph name rules, with
/// `-` added.
pub(super) fn is_label(name: &str) -> bool {
    name != ".notdef" && name_is_valid(&name.replace('-', "_"))
}

impl Variation {
    /// Checks that a location names axes of the manifest and stays in them.
    pub(super) fn check_location(&self, what: &str, location: &Location) -> Result<()> {
        for (tag, value) in location {
            let axis = self
                .axes
                .iter()
                .find(|axis| axis.tag == *tag)
                .ok_or_else(|| {
                    invalid_manifest(format!("{what} refers to the missing axis {tag:?}."))
                })?;
            if !axis.contains(*value) {
                return Err(invalid_manifest(format!(
                    "{what} has {tag} = {value}, outside {} to {}.",
                    axis.min, axis.max
                )));
            }
        }
        Ok(())
    }

    /// The signs of a master in axis order.
    fn signs(&self, master: &Master) -> Result<Signs> {
        self.axes
            .iter()
            .map(|axis| match master.location.get(&axis.tag) {
                None => Ok(0),
                Some(value) => axis.sign(*value).ok_or_else(|| {
                    invalid_manifest(format!(
                        "The master {:?} has {} = {value}; use the min, default or max of the axis.",
                        master.name, axis.tag
                    ))
                }),
            })
            .collect()
    }

    pub(super) fn check(&self, glyphs: &[Glyph]) -> Result<()> {
        let mut tags = BTreeSet::new();
        for axis in &self.axes {
            axis.check()?;
            if !tags.insert(&axis.tag) {
                return Err(invalid_manifest(format!(
                    "Two axes have the tag {:?}.",
                    axis.tag
                )));
            }
        }
        if self.masters.len() > MASTER_LIMIT {
            return Err(invalid_manifest(format!(
                "Use at most {MASTER_LIMIT} masters."
            )));
        }
        let mut names = BTreeSet::from([DEFAULT_MASTER]);
        let mut places = BTreeSet::new();
        for master in &self.masters {
            if !is_label(&master.name) || !names.insert(&master.name) {
                return Err(invalid_manifest(format!(
                    "The master name {:?} is invalid, reserved or used twice.",
                    master.name
                )));
            }
            self.check_location(&format!("The master {:?}", master.name), &master.location)?;
            let signs = self.signs(master)?;
            if signs.iter().all(|sign| *sign == 0) {
                return Err(invalid_manifest(format!(
                    "The master {:?} is at the default of every axis, where [[glyph]] gives the SVG.",
                    master.name
                )));
            }
            if !places.insert(signs) {
                return Err(invalid_manifest(format!(
                    "The master {:?} is at the location of another master.",
                    master.name
                )));
            }
        }
        if !self.masters.is_empty()
            && let Some(glyph) = glyphs.iter().find(|glyph| glyph.svg.is_absolute())
        {
            return Err(invalid_manifest(format!(
                "The glyph {:?} needs a relative svg path, which its masters share.",
                glyph.name
            )));
        }
        for instance in &self.instances {
            check_text("instance name", &instance.name)?;
            self.check_location(
                &format!("The instance {:?}", instance.name),
                &instance.location,
            )?;
        }
        let mut values = BTreeSet::new();
        for entry in &self.axis_values {
            check_text("axis value name", &entry.name)?;
            let what = format!("The axis value {:?}", entry.name);
            self.check_location(&what, &Location::from([(entry.axis.clone(), entry.value)]))?;
            if entry.linked.is_some_and(|linked| !is_axis_value(linked)) {
                return Err(invalid_manifest(format!(
                    "{what} needs a linked value from -32768 to 32767."
                )));
            }
            if !values.insert((&entry.axis, fixed(entry.value))) {
                return Err(invalid_manifest(format!(
                    "{what} repeats a value of the axis {:?}.",
                    entry.axis
                )));
            }
        }
        Ok(())
    }
}

/// Normalized coordinates of -1, 0 or 1 in axis order.
type Signs = Vec<i8>;

/// Whether the region that peaks at `region` is 1 at `place`; it is 0 there
/// otherwise.
fn covers(region: &[i8], place: &[i8]) -> bool {
    region
        .iter()
        .zip(place)
        .all(|(region, place)| *region == 0 || region == place)
}

fn weight(signs: &[i8]) -> usize {
    signs.iter().filter(|sign| **sign != 0).count()
}

struct Source {
    /// The place on every axis of the manifest.
    place: Signs,
    /// The scalar of the master's region at the fixed axes.
    scalar: f64,
    /// The place on the free axes.
    free: Signs,
}

/// The design space of a build: the axes that stay variable and the
/// regions of the masters over them.
pub(super) struct Space {
    pub(super) axes: Vec<Axis>,
    /// In manifest order.
    sources: Vec<Source>,
    /// The indices of `sources`, those that move fewer axes first.
    order: Vec<usize>,
    /// The regions over the free axes, those that move fewer axes first.
    regions: Vec<Signs>,
}

/// A value at the default of the free axes, and its delta in each region.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Varying {
    pub(super) default: i32,
    pub(super) deltas: Vec<i32>,
}

impl Space {
    /// The space of a manifest whose axes in `pins` are fixed.
    pub(super) fn new(variation: &Variation, pins: &Location) -> Result<Space> {
        let fixed_at = variation
            .axes
            .iter()
            .map(|axis| {
                pins.get(&axis.tag)
                    .map(|value| axis.normalized(*value))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let sources = variation
            .masters
            .iter()
            .map(|master| {
                let place = variation.signs(master)?;
                let scalar = place
                    .iter()
                    .zip(&fixed_at)
                    .filter(|(sign, _)| **sign != 0)
                    .filter_map(|(sign, at)| at.map(|at| (at * f64::from(*sign)).max(0.0)))
                    .product();
                let free = place
                    .iter()
                    .zip(&fixed_at)
                    .filter(|(_, at)| at.is_none())
                    .map(|(sign, _)| *sign)
                    .collect();
                Ok(Source {
                    place,
                    scalar,
                    free,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut order: Vec<usize> = (0..sources.len()).collect();
        order.sort_by_key(|index| weight(&sources[*index].place));
        let mut regions: Vec<Signs> = sources
            .iter()
            .filter(|source| source.scalar != 0.0 && weight(&source.free) != 0)
            .map(|source| source.free.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        regions.sort_by_key(|region| weight(region));
        Ok(Space {
            axes: variation
                .axes
                .iter()
                .zip(&fixed_at)
                .filter(|(_, at)| at.is_none())
                .map(|(axis, _)| axis.clone())
                .collect(),
            sources,
            order,
            regions,
        })
    }

    pub(super) fn is_variable(&self) -> bool {
        !self.axes.is_empty()
    }

    /// Resolves a value of the default and of each master, in manifest
    /// order. A master without a value adds nothing to the others.
    ///
    /// The deltas of the masters are whole numbers. Fixing axes scales
    /// them, so the value at the default and at the peak of each region is
    /// rounded, and the deltas are taken between the rounded values.
    pub(super) fn resolve(&self, default: i32, masters: &[Option<i32>]) -> Varying {
        let mut deltas = vec![0i32; self.sources.len()];
        for (at, &index) in self.order.iter().enumerate() {
            if let Some(value) = masters[index] {
                let place = &self.sources[index].place;
                let below: i32 = self.order[..at]
                    .iter()
                    .filter(|below| covers(&self.sources[**below].place, place))
                    .map(|below| deltas[*below])
                    .sum();
                deltas[index] = value - default - below;
            }
        }
        let value_at = |place: &[i8]| {
            let moved: f64 = self
                .sources
                .iter()
                .zip(&deltas)
                .filter(|(source, _)| covers(&source.free, place))
                .map(|(source, delta)| source.scalar * f64::from(*delta))
                .sum();
            (f64::from(default) + moved).round() as i32
        };
        let resolved = value_at(&vec![0; self.axes.len()]);
        let mut out: Vec<i32> = Vec::with_capacity(self.regions.len());
        for region in &self.regions {
            let below: i32 = self
                .regions
                .iter()
                .zip(&out)
                .filter(|(below, _)| covers(below, region))
                .map(|(_, delta)| *delta)
                .sum();
            out.push(value_at(region) - resolved - below);
        }
        Varying {
            default: resolved,
            deltas: out,
        }
    }

    /// The value at the peak of each region.
    fn peaks<'a>(&'a self, value: &'a Varying) -> impl Iterator<Item = i32> + 'a {
        self.regions.iter().map(|place| {
            value.default
                + self
                    .regions
                    .iter()
                    .zip(&value.deltas)
                    .filter(|(region, _)| covers(region, place))
                    .map(|(_, delta)| *delta)
                    .sum::<i32>()
        })
    }
}

/// What a glyph draws in one master: its contours in font units and its
/// advance.
pub(super) struct Drawing {
    pub(super) contours: Vec<Contour>,
    pub(super) advance: u16,
}

/// A glyph over the free axes.
pub(super) struct VariedGlyph {
    /// The points at the default.
    pub(super) contours: Vec<Vec<GlyfPoint>>,
    /// The deltas of every point in each region.
    points: Vec<Vec<[i32; 2]>>,
    /// The deltas of the advance in each region.
    advance: Vec<i32>,
}

fn incompatible(path: &Path, message: String) -> Error {
    Error {
        path: Some(path.to_owned()),
        ..Error::new("incompatible_masters", message)
    }
}

/// The unrounded points of each contour in glyf order. A cubic has none:
/// each master would split it into its own number of quadratics.
fn points(
    path: &Path,
    glyph: &str,
    master: &str,
    contours: &[Contour],
) -> Result<Vec<Vec<GlyfPoint>>> {
    if contours
        .iter()
        .flatten()
        .any(|segment| matches!(segment, Segment::Cubic(_)))
    {
        return Err(incompatible(
            path,
            format!(
                "{}: glyph {glyph:?} has a cubic curve or an arc in the master {master:?}; a variable font needs lines and quadratic curves.",
                path.display()
            ),
        ));
    }
    contours
        .iter()
        .map(|contour| truetype::open_points(&reversed(contour)))
        .collect::<Result<_>>()
        .map_err(|error| truetype::in_glyph(error, path, glyph))
}

/// Resolves a glyph of the default and of each master. Gives the drawing at
/// the default of the free axes, and the variation when an axis is free.
/// `masters` has the SVG path and the drawing of each master, `None` where
/// a sparse master has no file.
pub(super) fn glyph(
    space: &Space,
    variation: &Variation,
    name: &str,
    default: (&Path, &Drawing),
    masters: &[Option<(PathBuf, Drawing)>],
) -> Result<(Drawing, Option<VariedGlyph>)> {
    let (path, drawing) = default;
    let base = points(path, name, DEFAULT_MASTER, &drawing.contours)?;
    let shape = |contours: &[Vec<GlyfPoint>]| -> Vec<Vec<bool>> {
        contours
            .iter()
            .map(|contour| contour.iter().map(|(_, _, on)| *on).collect())
            .collect()
    };
    let expected = shape(&base);
    let drawn = variation
        .masters
        .iter()
        .zip(masters)
        .map(|(master, drawn)| {
            let Some((path, drawing)) = drawn else {
                return Ok(None);
            };
            let contours = points(path, name, &master.name, &drawing.contours)?;
            if shape(&contours) != expected {
                return Err(incompatible(
                    path,
                    format!(
                        "{}: glyph {name:?} in the master {:?} does not have the contours and segments of the default.",
                        path.display(),
                        master.name
                    ),
                ));
            }
            Ok(Some(contours.concat()))
        })
        .collect::<Result<Vec<_>>>()?;

    let outside = |what: &str| {
        coordinate_out_of_range(format!(
            "{}: glyph {name:?} has {what} out of range where its masters combine.",
            path.display()
        ))
    };
    let advances: Vec<_> = masters
        .iter()
        .map(|drawn| {
            drawn
                .as_ref()
                .map(|(_, drawing)| i32::from(drawing.advance))
        })
        .collect();
    let advance = space.resolve(i32::from(drawing.advance), &advances);
    let in_range = |value: &i32| (0..=32767).contains(value);
    if !in_range(&advance.default) || !space.peaks(&advance).all(|value| in_range(&value)) {
        return Err(outside("an advance"));
    }

    let mut moved = vec![Vec::new(); space.regions.len()];
    let mut at = 0;
    let mut resolved: Vec<Vec<GlyfPoint>> = Vec::with_capacity(base.len());
    for contour in &base {
        let mut out = Vec::with_capacity(contour.len());
        for &(x, y, on) in contour {
            let axis = |default: i16, pick: fn(&GlyfPoint) -> i16| {
                let values: Vec<_> = drawn
                    .iter()
                    .map(|points| points.as_ref().map(|points| i32::from(pick(&points[at]))))
                    .collect();
                space.resolve(i32::from(default), &values)
            };
            let (x, y) = (axis(x, |point| point.0), axis(y, |point| point.1));
            let int16 = |value: i32| i16::try_from(value).map_err(|_| outside("a coordinate"));
            out.push((int16(x.default)?, int16(y.default)?, on));
            for (region, (x, y)) in moved.iter_mut().zip(x.deltas.iter().zip(&y.deltas)) {
                region.push([*x, *y]);
            }
            at += 1;
        }
        resolved.push(out);
    }
    let drawing = Drawing {
        contours: resolved
            .iter()
            .map(|points| reversed(&truetype::rounded_contour(points)))
            .collect(),
        advance: advance.default as u16,
    };
    let varied = space
        .is_variable()
        .then(|| close(resolved, moved, advance.deltas));
    Ok((drawing, varied))
}

/// Drops the last point of a contour that returns to its first point
/// everywhere, which a glyf contour does by itself.
fn close(
    contours: Vec<Vec<GlyfPoint>>,
    mut deltas: Vec<Vec<[i32; 2]>>,
    advance: Vec<i32>,
) -> VariedGlyph {
    let mut start = 0;
    let mut contours = contours;
    for contour in &mut contours {
        let end = start + contour.len() - 1;
        let returns = end > start
            && contour.first() == contour.last()
            && deltas.iter().all(|region| region[start] == region[end]);
        if returns {
            contour.pop();
            for region in &mut deltas {
                region.remove(end);
            }
        }
        start += contour.len();
    }
    VariedGlyph {
        contours,
        points: deltas,
        advance,
    }
}
