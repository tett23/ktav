//! `fvar`, `avar`, `gvar`, `HVAR`, `MVAR`, `STAT` and the
//! ItemVariationStore of a variable font (ADR 0087, 書く表).

use super::super::{coordinate_out_of_range, invalid_manifest};
use super::{Location, ONE, Signs, Space, Variation, VariedGlyph, Varying, fixed};
use crate::{Error, Result};
use std::collections::BTreeMap;

pub(in crate::glyphs) type Table = ([u8; 4], Vec<u8>);

/// The metrics that vary, in the order of `MVAR` records.
pub(super) const METRIC_TAGS: [[u8; 4]; 4] = [*b"cpht", *b"undo", *b"unds", *b"xhgt"];

fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn delta(value: i32) -> Result<i16> {
    i16::try_from(value).map_err(|_| {
        coordinate_out_of_range(format!(
            "The masters differ by {value}, outside -32768 to 32767."
        ))
    })
}

/// The rows of an ItemVariationStore over the regions of a space.
#[derive(Default)]
pub(in crate::glyphs) struct Store {
    rows: Vec<Vec<i16>>,
    known: BTreeMap<Vec<i16>, usize>,
}

/// The rows that one ItemVariationData holds.
const ROW_LIMIT: usize = 0xFFFF;

impl Store {
    pub(in crate::glyphs) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The outer and inner index of the deltas; equal deltas share a row.
    pub(in crate::glyphs) fn row(&mut self, deltas: &[i32]) -> Result<(u16, u16)> {
        let deltas = deltas
            .iter()
            .map(|value| delta(*value))
            .collect::<Result<Vec<_>>>()?;
        let index = match self.known.get(&deltas) {
            Some(index) => *index,
            None => {
                self.rows.push(deltas.clone());
                self.known.insert(deltas, self.rows.len() - 1);
                self.rows.len() - 1
            }
        };
        let outer = u16::try_from(index / ROW_LIMIT).map_err(|_| {
            Error::new(
                "layout_overflow",
                "An ItemVariationStore has too many rows.",
            )
        })?;
        Ok((outer, (index % ROW_LIMIT) as u16))
    }

    pub(in crate::glyphs) fn bytes(&self, space: &Space) -> Vec<u8> {
        store(&space.regions, space.axes.len(), &self.rows)
    }
}

fn store(regions: &[Signs], axes: usize, rows: &[Vec<i16>]) -> Vec<u8> {
    let parts: Vec<&[Vec<i16>]> = rows.chunks(ROW_LIMIT).collect();
    let mut offset = 8 + 4 * parts.len() as u32;
    let mut out = words(&[1]);
    out.extend(offset.to_be_bytes());
    out.extend(words(&[parts.len() as u16]));
    offset += 4 + 6 * (axes * regions.len()) as u32;
    let columns = regions.len();
    for part in &parts {
        out.extend(offset.to_be_bytes());
        offset += (6 + 2 * columns + 2 * columns * part.len()) as u32;
    }
    out.extend(words(&[axes as u16, columns as u16]));
    for sign in regions.iter().flatten() {
        let peak = i16::from(*sign) * ONE;
        for value in [peak.min(0), peak, peak.max(0)] {
            out.extend(value.to_be_bytes());
        }
    }
    for part in parts {
        let columns = columns as u16;
        out.extend(words(&[part.len() as u16, columns, columns]));
        out.extend((0..columns).flat_map(u16::to_be_bytes));
        out.extend(part.iter().flatten().flat_map(|value| value.to_be_bytes()));
    }
    out
}

/// Names for the `name` table, from the ID `first`.
struct Names {
    first: u16,
    list: Vec<String>,
}

impl Names {
    fn id(&mut self, name: &str) -> Result<u16> {
        let index = match self.list.iter().position(|known| known == name) {
            Some(index) => index,
            None => {
                self.list.push(name.to_owned());
                self.list.len() - 1
            }
        };
        let id = usize::from(self.first) + index;
        if id > 32767 {
            return Err(invalid_manifest("The font has too many names."));
        }
        Ok(id as u16)
    }
}

/// The variable tables of a font and the names that they refer to.
pub(in crate::glyphs) struct Output {
    pub(in crate::glyphs) tables: Vec<Table>,
    pub(in crate::glyphs) names: Vec<String>,
}

/// Writes the tables of a space with a free axis. `glyphs` are the output
/// glyphs in order, `None` for one that does not vary. The names get the
/// IDs from `first_name`.
pub(in crate::glyphs) fn build(
    variation: &Variation,
    pins: &Location,
    space: &Space,
    glyphs: &[Option<&VariedGlyph>],
    metrics: &[Varying; 4],
    with_stat: bool,
    first_name: u16,
) -> Result<Output> {
    let mut names = Names {
        first: first_name,
        list: Vec::new(),
    };
    let mut tables = vec![(*b"fvar", fvar(variation, pins, space, &mut names)?)];
    if space.axes.iter().any(|axis| !axis.map.is_empty()) {
        tables.push((*b"avar", avar(space)?));
    }
    if with_stat {
        tables.push((*b"STAT", stat(variation, space, &mut names)?));
    }
    if !space.regions.is_empty() {
        tables.push((*b"gvar", gvar(space, glyphs)?));
        tables.push((*b"HVAR", hvar(space, glyphs)?));
    }
    if let Some(mvar) = mvar(space, metrics)? {
        tables.push((*b"MVAR", mvar));
    }
    Ok(Output {
        tables,
        names: names.list,
    })
}

fn fvar(
    variation: &Variation,
    pins: &Location,
    space: &Space,
    names: &mut Names,
) -> Result<Vec<u8>> {
    // An instance off the fixed axes is not in the font.
    let instances: Vec<_> = variation
        .instances
        .iter()
        .filter(|instance| {
            variation.axes.iter().all(|axis| {
                let value = instance.location.get(&axis.tag).unwrap_or(&axis.default);
                pins.get(&axis.tag)
                    .is_none_or(|pin| fixed(*pin) == fixed(*value))
            })
        })
        .collect();
    let count = u16::try_from(instances.len())
        .map_err(|_| invalid_manifest("The font has too many instances."))?;
    let axes = space.axes.len() as u16;
    let mut out = words(&[1, 0, 16, 2, axes, 20, count, 4 + 4 * axes]);
    for axis in &space.axes {
        out.extend(axis.tag.bytes());
        for value in [axis.min, axis.default, axis.max] {
            out.extend(fixed(value).to_be_bytes());
        }
        out.extend(words(&[u16::from(axis.hidden), names.id(&axis.name)?]));
    }
    for instance in instances {
        out.extend(words(&[names.id(&instance.name)?, 0]));
        for axis in &space.axes {
            let value = instance.location.get(&axis.tag).unwrap_or(&axis.default);
            out.extend(fixed(*value).to_be_bytes());
        }
    }
    Ok(out)
}

fn avar(space: &Space) -> Result<Vec<u8>> {
    let mut out = words(&[1, 0, 0, space.axes.len() as u16]);
    for axis in &space.axes {
        let segments = axis.segments()?;
        out.extend((segments.len() as u16).to_be_bytes());
        out.extend(segments.iter().flatten().flat_map(|v| v.to_be_bytes()));
    }
    Ok(out)
}

fn stat(variation: &Variation, space: &Space, names: &mut Names) -> Result<Vec<u8>> {
    let mut offsets = Vec::new();
    let mut values = Vec::new();
    let entries: Vec<_> = variation
        .axis_values
        .iter()
        .filter_map(|entry| {
            let axis = space.axes.iter().position(|axis| axis.tag == entry.axis)?;
            Some((axis as u16, entry))
        })
        .collect();
    for (axis, entry) in &entries {
        let at = u16::try_from(2 * entries.len() + values.len())
            .map_err(|_| invalid_manifest("The font has too many axis values."))?;
        offsets.push(at);
        let (format, flags) = (1 + 2 * u16::from(entry.linked.is_some()), entry.elidable);
        values.extend(words(&[
            format,
            *axis,
            u16::from(flags) << 1,
            names.id(&entry.name)?,
        ]));
        for value in [Some(entry.value), entry.linked].into_iter().flatten() {
            values.extend(fixed(value).to_be_bytes());
        }
    }
    let axes_at = 20u32;
    let values_at = if entries.is_empty() {
        0
    } else {
        axes_at + 8 * space.axes.len() as u32
    };
    let mut out = words(&[1, 1, 8, space.axes.len() as u16]);
    out.extend(axes_at.to_be_bytes());
    out.extend((entries.len() as u16).to_be_bytes());
    out.extend(values_at.to_be_bytes());
    // Name 2, the style of the default, stands where every name is elided.
    out.extend(2u16.to_be_bytes());
    for (order, axis) in space.axes.iter().enumerate() {
        out.extend(axis.tag.bytes());
        out.extend(words(&[names.id(&axis.name)?, order as u16]));
    }
    out.extend(words(&offsets));
    out.extend(values);
    Ok(out)
}

fn hvar(space: &Space, glyphs: &[Option<&VariedGlyph>]) -> Result<Vec<u8>> {
    let rows = glyphs
        .iter()
        .map(|glyph| match glyph {
            Some(glyph) => glyph.advance.iter().map(|value| delta(*value)).collect(),
            None => Ok(vec![0; space.regions.len()]),
        })
        .collect::<Result<Vec<_>>>()?;
    let mut out = words(&[1, 0]);
    out.extend(20u32.to_be_bytes());
    // Without a mapping, the glyph ID is the inner index.
    out.extend([0; 12]);
    out.extend(store(&space.regions, space.axes.len(), &rows));
    Ok(out)
}

fn mvar(space: &Space, metrics: &[Varying; 4]) -> Result<Option<Vec<u8>>> {
    let mut rows = Store::default();
    let mut records = Vec::new();
    for (tag, value) in METRIC_TAGS.iter().zip(metrics) {
        if value.deltas.iter().any(|delta| *delta != 0) {
            let (outer, inner) = rows.row(&value.deltas)?;
            records.push((tag, outer, inner));
        }
    }
    if records.is_empty() {
        return Ok(None);
    }
    let count = records.len() as u16;
    let mut out = words(&[1, 0, 0, 8, count, 12 + 8 * count]);
    for (tag, outer, inner) in records {
        out.extend(tag);
        out.extend(words(&[outer, inner]));
    }
    out.extend(rows.bytes(space));
    Ok(Some(out))
}

/// Every glyph's deltas for all of its points (point number data of one
/// zero byte), with the peaks as shared tuples.
fn gvar(space: &Space, glyphs: &[Option<&VariedGlyph>]) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut offsets = vec![0u32];
    for glyph in glyphs {
        if let Some(glyph) = glyph {
            data.extend(glyph_deltas(glyph)?);
            data.resize(data.len().next_multiple_of(4), 0);
        }
        offsets.push(
            u32::try_from(data.len())
                .map_err(|_| coordinate_out_of_range("A gvar offset exceeds 32 bits."))?,
        );
    }
    let (axes, tuples) = (space.axes.len(), space.regions.len());
    let tuples_at = 20 + 4 * offsets.len() as u32;
    let mut out = words(&[1, 0, axes as u16, tuples as u16]);
    out.extend(tuples_at.to_be_bytes());
    out.extend(words(&[glyphs.len() as u16, 1]));
    out.extend((tuples_at + 2 * (axes * tuples) as u32).to_be_bytes());
    out.extend(offsets.iter().flat_map(|offset| offset.to_be_bytes()));
    for sign in space.regions.iter().flatten() {
        out.extend((i16::from(*sign) * ONE).to_be_bytes());
    }
    out.extend(data);
    Ok(out)
}

fn glyph_deltas(glyph: &VariedGlyph) -> Result<Vec<u8>> {
    const SHARED_POINT_NUMBERS: u16 = 0x8000;
    let mut headers = Vec::new();
    let mut serialized = vec![0];
    let mut count = 0u16;
    for (tuple, (points, advance)) in glyph.points.iter().zip(&glyph.advance).enumerate() {
        if *advance == 0 && points.iter().flatten().all(|delta| *delta == 0) {
            continue;
        }
        // The phantom points: the origin, the advance, and the two vertical
        // ones, which the ascender and the descender keep in place.
        let xs = points
            .iter()
            .map(|point| point[0])
            .chain([0, *advance, 0, 0]);
        let ys = points.iter().map(|point| point[1]).chain([0; 4]);
        let mut packed = pack(xs)?;
        packed.extend(pack(ys)?);
        let size = u16::try_from(packed.len())
            .map_err(|_| coordinate_out_of_range("The deltas of a glyph exceed 65535 bytes."))?;
        headers.extend(words(&[size, tuple as u16]));
        serialized.extend(packed);
        count += 1;
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let at = u16::try_from(4 + headers.len())
        .map_err(|_| coordinate_out_of_range("A glyph has too many masters."))?;
    let mut out = words(&[count | SHARED_POINT_NUMBERS, at]);
    out.extend(headers);
    out.extend(serialized);
    Ok(out)
}

/// Packed deltas: runs of zeros, of bytes and of words, up to 64 each.
fn pack(values: impl Iterator<Item = i32>) -> Result<Vec<u8>> {
    let values = values.map(delta).collect::<Result<Vec<_>>>()?;
    let kind = |value: &i16| match value {
        0 => 0x80u8,
        -128..=127 => 0,
        _ => 0x40,
    };
    let mut out = Vec::new();
    for run in values
        .chunk_by(|a, b| kind(a) == kind(b))
        .flat_map(|run| run.chunks(64))
    {
        let control = kind(&run[0]);
        out.push(control | (run.len() - 1) as u8);
        match control {
            0x80 => {}
            0 => out.extend(run.iter().map(|value| *value as u8)),
            _ => out.extend(run.iter().flat_map(|value| value.to_be_bytes())),
        }
    }
    Ok(out)
}

/// The metrics of the masters over the space. `base` and the result have
/// the order of [`METRIC_TAGS`].
pub(in crate::glyphs) fn metrics(
    variation: &Variation,
    space: &Space,
    base: [i16; 4],
) -> Result<[Varying; 4]> {
    let masters: Vec<_> = variation
        .masters
        .iter()
        .map(|master| master.metrics.values())
        .collect();
    let resolved: [Varying; 4] = std::array::from_fn(|index| {
        let values: Vec<_> = masters
            .iter()
            .map(|values| values[index].map(i32::from))
            .collect();
        space.resolve(i32::from(base[index]), &values)
    });
    for value in &resolved {
        delta(value.default)?;
    }
    Ok(resolved)
}
