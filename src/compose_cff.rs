//! Static CFF output for the composite font writer.

use crate::{Error, Result, compose_ttf::Transform};
use read_fonts::{
    FontRef, TableProvider,
    ps::{cff::CffFontRef, charstring::CommandSink},
    types::{Fixed, GlyphId, Tag},
};
use skrifa::{
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlineGlyphCollection, pen::PathElement},
};

/// Outline coordinates are transformed before conversion to Type 2 fixed point.
pub(crate) struct CffGlyph {
    path_bytes: Vec<u8>,
    pub(crate) bounds: Option<[i16; 4]>,
}

#[derive(Clone, Copy)]
enum Segment {
    Move([f64; 2]),
    Line([f64; 2]),
    Cubic([[f64; 2]; 3]),
}

/// Draw either CFF or TrueType in unhinted font units. The loader resolves
/// TrueType components and implied on-curve points before this conversion.
pub(crate) fn outline(font: &FontRef<'_>, id: GlyphId, transform: Transform) -> Result<CffGlyph> {
    if let Some(cff) = font.table_data(Tag::new(b"CFF ")) {
        let em = font
            .head()
            .map_err(|error| draw_error(id, error))?
            .units_per_em();
        let cff = CffFontRef::new_cff(cff.as_bytes(), 0, Some(i32::from(em)))
            .map_err(|error| draw_error(id, error))?;
        let fd = cff
            .subfont_index(id)
            .ok_or_else(|| draw_error(id, "missing CFF FDSelect entry"))?;
        let subfont = cff
            .subfont(fd, &[])
            .map_err(|error| draw_error(id, error))?;
        let matrix = cff.transform(&subfont, None);
        let [xx, yx, xy, yy, dx, dy] = matrix.matrix.elements().map(fixed_value);
        let scale = matrix.scale.map_or(1.0, |value| fixed_value(value) / 64.0);
        let mut path = CffPath {
            segments: Vec::new(),
            point: |x, y| {
                transform
                    .point(
                        (xx * x + xy * y + dx) * scale,
                        (yx * x + yy * y + dy) * scale,
                    )
                    .into()
            },
        };
        cff.evaluate_charstring(&subfont, id, &[], &mut path)
            .map_err(|error| draw_error(id, error))?;
        return cff_glyph(path.segments);
    }
    let outlines = OutlineGlyphCollection::new(font);
    let glyph = outlines
        .get(id)
        .ok_or_else(|| cff_error(format!("Cannot read outline for glyph {}.", id.to_u32())))?;
    let mut path = Vec::new();
    glyph
        .draw(
            DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
            &mut path,
        )
        .map_err(|error| draw_error(id, error))?;
    to_cubic_path(path, |x, y| transform.point(x, y).into())
}

impl CffGlyph {
    /// The Type 2 path operators and operands of the glyph.
    #[cfg(test)]
    pub(crate) fn path_bytes(&self) -> &[u8] {
        &self.path_bytes
    }
}

/// An empty glyph, for a bitmap face without outlines (ADR 0032).
pub(crate) fn empty() -> CffGlyph {
    CffGlyph {
        path_bytes: Vec::new(),
        bounds: None,
    }
}

fn fixed_value(value: Fixed) -> f64 {
    f64::from(value.to_bits()) / 65536.0
}

struct CffPath<F> {
    segments: Vec<Segment>,
    point: F,
}

impl<F: Fn(f64, f64) -> [f64; 2]> CommandSink for CffPath<F> {
    fn move_to(&mut self, x: Fixed, y: Fixed) {
        self.segments
            .push(Segment::Move((self.point)(fixed_value(x), fixed_value(y))));
    }

    fn line_to(&mut self, x: Fixed, y: Fixed) {
        self.segments
            .push(Segment::Line((self.point)(fixed_value(x), fixed_value(y))));
    }

    fn curve_to(&mut self, cx0: Fixed, cy0: Fixed, cx1: Fixed, cy1: Fixed, x: Fixed, y: Fixed) {
        self.segments.push(Segment::Cubic(
            [(cx0, cy0), (cx1, cy1), (x, y)]
                .map(|(x, y)| (self.point)(fixed_value(x), fixed_value(y))),
        ));
    }

    // Type 2 contours close implicitly at the next move or endchar.
    fn close(&mut self) {}
}

fn draw_error(id: GlyphId, error: impl std::fmt::Display) -> Error {
    cff_error(format!("Cannot draw glyph {}: {error}", id.to_u32()))
}

fn to_cubic_path(path: Vec<PathElement>, map: impl Fn(f64, f64) -> [f64; 2]) -> Result<CffGlyph> {
    let point = |x: f32, y: f32| map(f64::from(x), f64::from(y));
    let mut current = [0.0, 0.0];
    let mut segments = Vec::new();
    for element in path {
        let segment = match element {
            PathElement::MoveTo { x, y } => Segment::Move(point(x, y)),
            PathElement::LineTo { x, y } => Segment::Line(point(x, y)),
            PathElement::QuadTo { cx0, cy0, x, y } => {
                let control = point(cx0, cy0);
                let end = point(x, y);
                Segment::Cubic([two_thirds(current, control), two_thirds(end, control), end])
            }
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => Segment::Cubic([point(cx0, cy0), point(cx1, cy1), point(x, y)]),
            // A Type 2 path closes at the next move or endchar. The encoder's
            // relative coordinate origin remains at the last point of the path.
            PathElement::Close => continue,
        };
        current = match segment {
            Segment::Move(to) | Segment::Line(to) | Segment::Cubic([_, _, to]) => to,
        };
        segments.push(segment);
    }
    cff_glyph(segments)
}

fn cff_glyph(path: Vec<Segment>) -> Result<CffGlyph> {
    let mut bounds = Bounds::default();
    let mut current = [0.0; 2];
    let mut previous_fixed = [0i32; 2];
    let mut path_bytes = Vec::new();
    for segment in path {
        let mut write_point = |point: [f64; 2]| -> Result<[f64; 2]> {
            let fixed = [type2_fixed(point[0])?, type2_fixed(point[1])?];
            for (previous, coordinate) in previous_fixed.iter_mut().zip(fixed) {
                let delta = coordinate
                    .checked_sub(*previous)
                    .ok_or_else(|| cff_error("CFF coordinate delta exceeds Type 2 range."))?;
                type2_number(&mut path_bytes, delta);
                *previous = coordinate;
            }
            Ok(fixed.map(|coordinate| f64::from(coordinate) / 65536.0))
        };
        let (to, operator) = match segment {
            Segment::Move(to) => (write_point(to)?, 21),
            Segment::Line(to) => {
                let to = write_point(to)?;
                bounds.include(current);
                bounds.include(to);
                (to, 5)
            }
            Segment::Cubic([c1, c2, to]) => {
                let (c1, c2, to) = (write_point(c1)?, write_point(c2)?, write_point(to)?);
                bounds.include_cubic([current, c1, c2, to]);
                (to, 8)
            }
        };
        current = to;
        path_bytes.push(operator);
    }
    Ok(CffGlyph {
        path_bytes,
        bounds: bounds.font_bounds()?,
    })
}

fn two_thirds(from: [f64; 2], control: [f64; 2]) -> [f64; 2] {
    std::array::from_fn(|axis| from[axis] + (control[axis] - from[axis]) * (2.0 / 3.0))
}

#[derive(Default)]
struct Bounds(Option<([f64; 2], [f64; 2])>);

impl Bounds {
    fn include(&mut self, point: [f64; 2]) {
        let (min, max) = self.0.get_or_insert((point, point));
        for axis in 0..2 {
            min[axis] = min[axis].min(point[axis]);
            max[axis] = max[axis].max(point[axis]);
        }
    }

    fn include_cubic(&mut self, points: [[f64; 2]; 4]) {
        self.include(points[0]);
        self.include(points[3]);
        for axis in 0..2 {
            let [p0, p1, p2, p3] = points.map(|point| point[axis]);
            let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
            let b = 2.0 * (p0 - 2.0 * p1 + p2);
            let c = p1 - p0;
            let roots = if a == 0.0 {
                [-c / b, f64::NAN]
            } else {
                let disc = (b * b - 4.0 * a * c).sqrt();
                let q = -0.5 * (b + disc.copysign(b));
                [q / a, c / q]
            };
            for t in roots.into_iter().filter(|t| *t > 0.0 && *t < 1.0) {
                let one = 1.0 - t;
                let value = p0 * one.powi(3)
                    + 3.0 * p1 * t * one.powi(2)
                    + 3.0 * p2 * t.powi(2) * one
                    + p3 * t.powi(3);
                let (min, max) = self.0.as_mut().expect("endpoints included");
                min[axis] = min[axis].min(value);
                max[axis] = max[axis].max(value);
            }
        }
    }

    fn font_bounds(self) -> Result<Option<[i16; 4]>> {
        let Some(([left, bottom], [right, top])) = self.0 else {
            return Ok(None);
        };
        let bounds = [left.floor(), bottom.floor(), right.ceil(), top.ceil()];
        if bounds
            .iter()
            .any(|v| !v.is_finite() || *v < f64::from(i16::MIN) || *v > f64::from(i16::MAX))
        {
            return Err(cff_error(
                "CFF outline exceeds the OpenType bounding-box range.",
            ));
        }
        Ok(Some(bounds.map(|value| value as i16)))
    }
}

/// Emit one CID-keyed CFF1 font, with CID equal to GID and a single FD.
/// See Adobe Technical Notes #5176 (FontSet layout and DICTs) and #5177 (Type 2).
pub(crate) fn cff_table(
    postscript_name: &str,
    units_per_em: u16,
    font_bbox: [i16; 4],
    glyphs: &[CffGlyph],
    advances: &[u16],
) -> Result<Vec<u8>> {
    if glyphs.is_empty() || glyphs.len() != advances.len() || !(16..=16384).contains(&units_per_em)
    {
        return Err(cff_error(
            "Invalid CFF glyph count, widths or units per em.",
        ));
    }
    let glyph_count = u16::try_from(glyphs.len()).map_err(|_| cff_error("Too many CFF glyphs."))?;
    let charstrings = glyphs
        .iter()
        .zip(advances)
        .map(|(glyph, advance)| charstring(glyph, *advance))
        .collect::<Result<Vec<_>>>()?;
    let charstrings = index(charstrings.iter().map(Vec::as_slice))?;
    let names = index([postscript_name.as_bytes()])?;
    let strings = index([b"Adobe".as_slice(), b"Identity", postscript_name.as_bytes()])?;
    let header = [1, 0, 4, 4];
    let subroutines = [0, 0];

    // Registry, ordering and size for this collection's identity CID mapping.
    let mut top = vec![248, 27, 248, 28, 139, 12, 30];
    top.extend([141, 12, 6]); // CharstringType 2.
    for value in font_bbox {
        dict_integer(&mut top, i32::from(value));
    }
    top.push(5); // FontBBox.
    if units_per_em != 1000 {
        let coeff = 1.0 / f64::from(units_per_em);
        dict_real(&mut top, coeff);
        top.extend([139, 139]);
        dict_real(&mut top, coeff);
        top.extend([139, 139, 12, 7]); // FontMatrix.
    }
    dict_integer(&mut top, i32::from(glyph_count));
    top.extend([12, 34]); // CIDCount.
    let charset_position = dict_offset(&mut top, &[15]);
    let charstrings_position = dict_offset(&mut top, &[17]);
    let fd_array_position = dict_offset(&mut top, &[12, 36]);
    let fd_select_position = dict_offset(&mut top, &[12, 37]);

    let charset = if glyph_count == 1 {
        vec![0]
    } else {
        let mut data = vec![2, 0, 1];
        data.extend((glyph_count - 2).to_be_bytes());
        data
    };
    let mut fd_select = vec![3, 0, 1, 0, 0, 0];
    fd_select.extend(glyph_count.to_be_bytes());
    let private = [139, 20, 139, 21]; // defaultWidthX and nominalWidthX.
    let mut fd_dict = vec![248, 29, 12, 38]; // FontName: custom SID 393.
    dict_integer(&mut fd_dict, private.len() as i32);
    let private_position = dict_offset(&mut fd_dict, &[18]);

    let first_table = header.len()
        + names.len()
        + index([top.as_slice()])?.len()
        + strings.len()
        + subroutines.len();
    let charstrings_offset = first_table + charset.len();
    let fd_select_offset = charstrings_offset + charstrings.len();
    let fd_array_offset = fd_select_offset + fd_select.len();
    let private_offset = fd_array_offset + index([fd_dict.as_slice()])?.len();
    write_offset(&mut top, charset_position, first_table)?;
    write_offset(&mut top, charstrings_position, charstrings_offset)?;
    write_offset(&mut top, fd_array_position, fd_array_offset)?;
    write_offset(&mut top, fd_select_position, fd_select_offset)?;
    write_offset(&mut fd_dict, private_position, private_offset)?;

    let mut table = header.to_vec();
    table.extend(names);
    table.extend(index([top.as_slice()])?);
    table.extend(strings);
    table.extend(subroutines);
    table.extend(charset);
    table.extend(charstrings);
    table.extend(fd_select);
    table.extend(index([fd_dict.as_slice()])?);
    table.extend(private);
    Ok(table)
}

fn charstring(glyph: &CffGlyph, advance: u16) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let width =
        i16::try_from(advance).map_err(|_| cff_error("CFF advance exceeds Type 2 range."))?;
    if width != 0 {
        type2_number(&mut bytes, i32::from(width) << 16);
    }
    bytes.extend_from_slice(&glyph.path_bytes);
    bytes.push(14); // endchar.
    Ok(bytes)
}

fn type2_fixed(value: f64) -> Result<i32> {
    let fixed = (value * 65536.0).round();
    if !fixed.is_finite() || fixed < f64::from(i32::MIN) || fixed > f64::from(i32::MAX) {
        return Err(cff_error("CFF coordinate exceeds Type 2 range."));
    }
    Ok(fixed as i32)
}

fn type2_number(bytes: &mut Vec<u8>, raw: i32) {
    if raw & 0xFFFF == 0 {
        let value = (raw >> 16) as i16;
        if (-107..=107).contains(&value) {
            bytes.push((value + 139) as u8);
        } else {
            bytes.push(28);
            bytes.extend(value.to_be_bytes());
        }
    } else {
        bytes.push(255);
        bytes.extend(raw.to_be_bytes());
    }
}

fn dict_integer(bytes: &mut Vec<u8>, value: i32) {
    bytes.push(29);
    bytes.extend(value.to_be_bytes());
}

fn dict_real(bytes: &mut Vec<u8>, value: f64) {
    let decimal = format!("{value:.14}");
    let mut nibbles: Vec<_> = decimal
        .bytes()
        .map(|byte| if byte == b'.' { 10 } else { byte - b'0' })
        .collect();
    nibbles.push(15);
    nibbles.resize(nibbles.len().next_multiple_of(2), 15);
    bytes.push(30);
    bytes.extend(
        nibbles
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[high, low]| high << 4 | low),
    );
}

fn dict_offset(bytes: &mut Vec<u8>, operator: &[u8]) -> usize {
    let position = bytes.len() + 1;
    dict_integer(bytes, 0);
    bytes.extend(operator);
    position
}

fn write_offset(bytes: &mut [u8], position: usize, value: usize) -> Result<()> {
    let offset = i32::try_from(value).map_err(|_| cff_error("CFF offset exceeds DICT range."))?;
    bytes[position..position + 4].copy_from_slice(&offset.to_be_bytes());
    Ok(())
}

fn index<'a>(
    entries: impl IntoIterator<IntoIter: ExactSizeIterator + Clone, Item = &'a [u8]>,
) -> Result<Vec<u8>> {
    let entries = entries.into_iter();
    let count =
        u16::try_from(entries.len()).map_err(|_| cff_error("Too many CFF INDEX entries."))?;
    let mut bytes = count.to_be_bytes().to_vec();
    if count == 0 {
        return Ok(bytes);
    }
    bytes.push(4); // Four-byte offsets measured from the byte before data.
    let mut offset = 1u32;
    bytes.extend(offset.to_be_bytes());
    for entry in entries.clone() {
        offset = u32::try_from(entry.len())
            .ok()
            .and_then(|size| offset.checked_add(size))
            .ok_or_else(|| cff_error("CFF INDEX exceeds its offset range."))?;
        bytes.extend(offset.to_be_bytes());
    }
    for entry in entries {
        bytes.extend(entry);
    }
    Ok(bytes)
}

fn cff_error(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}
