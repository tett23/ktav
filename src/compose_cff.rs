//! Static CFF output for the composite font writer.

use crate::font_data::{
    Face as FontRef, GlyphId, LocaGlyph,
    sofel::{
        self,
        cff::{
            charstring::{Context, PathSink, Work, decode},
            dict::BlendWeights,
        },
        glyf as glyf_flags,
    },
};
use crate::{Error, Result, compose_ttf::Transform};
use sofel_font::var::Instance;

/// Outline coordinates are transformed before conversion to Type 2 fixed point.
pub(crate) struct CffGlyph {
    path_bytes: Vec<u8>,
    pub(crate) bounds: Option<[i16; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Segment {
    Move([f64; 2]),
    Line([f64; 2]),
    Cubic([[f64; 2]; 3]),
}

/// Draw either CFF or TrueType in unhinted font units. The loader resolves
/// TrueType components and implied on-curve points before this conversion.
pub(crate) fn outline(font: &FontRef<'_>, id: GlyphId, transform: Transform) -> Result<CffGlyph> {
    if font.has(b"CFF ") {
        return cff_glyph(cff_path(font, id, transform)?);
    }
    let mut outline = TrueTypeOutline::default();
    // FreeType moves the outline by the first phantom point, so that the
    // left side bearing of hmtx places it.
    let shift = load_truetype(font, id, id, 0, &mut outline)?;
    if shift != 0 {
        for point in &mut outline.points {
            point.0 = point.0.wrapping_sub(shift);
        }
    }
    let path = truetype_path(&outline).ok_or_else(|| draw_error(id, "malformed outline"))?;
    to_cubic_path(path, |x, y| transform.point(x, y).into())
}

/// Reads the original cubic control points without writing a charstring.
pub(crate) fn cff_path(
    font: &FontRef<'_>,
    id: GlyphId,
    transform: Transform,
) -> Result<Vec<Segment>> {
    let reader = CffReader::new(font, id)?;
    reader.path(id, transform, &reader.default_blend())
}

/// A `CFF ` or `CFF2` table from which paths are read.
pub(crate) struct CffReader<'a> {
    cff: sofel_font::Cff<'a>,
    em: u16,
}

impl<'a> CffReader<'a> {
    /// `id` is the glyph that an error names.
    pub(crate) fn new(font: &FontRef<'a>, id: GlyphId) -> Result<Self> {
        let em = font
            .head()
            .map_err(|error| draw_error(id, error))?
            .units_per_em();
        let cff = if font.has(b"CFF ") {
            font.cff(em).map_err(|error| draw_error(id, error))?.0
        } else if let Some(data) = font.table_data(b"CFF2") {
            let axes = font.fvar().ok().map(|fvar| fvar.axes().count() as u16);
            sofel_font::Cff::from_table(data, sofel::cff::Version::Cff2, em, axes)
                .map_err(|error| draw_error(id, format!("{error:?}")))?
        } else {
            return Err(draw_error(id, "missing CFF outlines"));
        };
        Ok(Self { cff, em })
    }

    /// The weights of the default axis values.
    pub(crate) fn default_blend(&self) -> impl BlendWeights + use<'a> {
        self.cff.default_blend()
    }

    /// The weights at the location of `instance` (ADR 0091).
    pub(crate) fn blend_at<'i>(
        &self,
        instance: &'i Instance<'_, 'a, '_, '_>,
    ) -> impl BlendWeights + use<'a, 'i> {
        instance.ft_blend_weights(&self.cff)
    }

    /// The cubic control points of a glyph with the weights of `blend`.
    pub(crate) fn path(
        &self,
        id: GlyphId,
        transform: Transform,
        blend: &dyn BlendWeights,
    ) -> Result<Vec<Segment>> {
        let (cff, em) = (&self.cff, self.em);
        let glyph = sofel::GlyphId(id.to_u32());
        let subfont = cff
            .subfont_with_blend(glyph, blend)
            .ok_or_else(|| draw_error(id, "missing CFF FDSelect entry"))?;
        let [xx, yx, xy, yy, dx, dy, scale] = font_matrix(
            cff,
            subfont.fd,
            (
                subfont.matrix.m,
                subfont.matrix.offset,
                subfont.matrix.units_per_em,
            ),
            em,
        );
        let data = cff
            .char_strings()
            .ft_element(id.to_u32())
            .ok_or_else(|| draw_error(id, "missing CFF charstring"))?;
        let (global_subrs, global_subrs_sorted) = cff.global_subrs();
        let top = cff.top_dict();
        let private = &subfont.private;
        // The fields of sofel-outline's `cff.rs`, with `scale` 0x10000 so that
        // the points are 16.16 font units (ADR 0040).
        let context = Context {
            version: cff.version(),
            char_strings: cff.char_strings(),
            charset: cff.charset(),
            global_subrs,
            global_subrs_sorted,
            local_subrs: subfont.local_subrs,
            local_subrs_sorted: cff.local_subrs_sorted(subfont.fd),
            charstring_type: top.charstring_type,
            default_width_x: private.default_width_x,
            nominal_width_x: private.nominal_width_x,
            max_stack: top.maxstack,
            has_variations: cff
                .variation_store()
                .is_some_and(|store| store.data_count() != 0),
            vsindex: private.vsindex,
            blend,
            random_seed: sofel::cff::ft::low32(private.initial_random_seed.cast_unsigned()),
            scale: 0x10000,
        };
        let mut path = CffPath::default();
        decode(data, &context, &mut Work::default(), &mut path)
            .map_err(|error| draw_error(id, format!("{error:?}")))?;
        let point = |(x, y): (i32, i32)| -> [f64; 2] {
            let (x, y) = (f64::from(x) / 65536.0, f64::from(y) / 65536.0);
            transform
                .point(
                    (xx * x + xy * y + dx) * scale,
                    (yx * x + yy * y + dy) * scale,
                )
                .into()
        };
        Ok(path
            .finish()
            .into_iter()
            .map(|segment| match segment {
                RawSegment::Move(to) => Segment::Move(point(to)),
                RawSegment::Line(to) => Segment::Line(point(to)),
                RawSegment::Cubic(points) => Segment::Cubic(points.map(point)),
            })
            .collect())
    }
}

/// The lower left and upper right ends of the curves of a path, not
/// rounded. `None` for a path without lines and curves.
pub(crate) fn curve_box(path: &[Segment]) -> Option<([f64; 2], [f64; 2])> {
    let mut bounds = Bounds::default();
    let mut current = [0.0; 2];
    for segment in path {
        current = match *segment {
            Segment::Move(to) => to,
            Segment::Line(to) => {
                bounds.include(current);
                bounds.include(to);
                to
            }
            Segment::Cubic([first, second, to]) => {
                bounds.include_cubic([current, first, second, to]);
                to
            }
        };
    }
    bounds.0
}

/// The FontMatrix of the glyph's subfont as factors on 16.16 font units:
/// `xx`, `yx`, `xy`, `yy`, the translation, and the scale that the matrix's
/// units per em give against `head` (FreeType's `cff_slot_load`).
fn font_matrix(
    cff: &sofel_font::Cff<'_>,
    fd: u16,
    (m, offset, units_per_em): ([i64; 4], (i64, i64), u64),
    em: u16,
) -> [f64; 7] {
    let present = cff.top_dict().font_matrix.present
        || cff
            .font_dict(u32::from(fd))
            .is_some_and(|dict| dict.font_matrix.present);
    if !present {
        return [1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
    }
    let [xx, yx, xy, yy] = m.map(|value| value as f64 / 65536.0);
    let scale = if units_per_em == u64::from(em) || units_per_em == 0 {
        1.0
    } else {
        // Fixed::mul_div(64.0, em, units per em), in 26.6 per font unit.
        let bits = ((64u64 << 16) * u64::from(em) + (units_per_em >> 1)) / units_per_em;
        bits as f64 / 65536.0 / 64.0
    };
    [xx, yx, xy, yy, offset.0 as f64, offset.1 as f64, scale]
}

#[derive(Clone, Copy)]
enum RawSegment {
    Move((i32, i32)),
    Line((i32, i32)),
    Cubic([(i32, i32); 3]),
}

/// The segments of a charstring as the decoder sends them. The decoder
/// closes each contour with a line to its start; the writer leaves that
/// line out, as Type 2 closes contours itself.
#[derive(Default)]
struct CffPath {
    segments: Vec<RawSegment>,
    start: Option<(i32, i32)>,
    open: bool,
}

impl CffPath {
    fn begin(&mut self, from: (i32, i32)) {
        if !self.open {
            self.close();
            self.segments.push(RawSegment::Move(from));
            self.start = Some(from);
            self.open = true;
        }
    }

    fn close(&mut self) {
        if let (Some(start), Some(RawSegment::Line(to))) = (self.start, self.segments.last())
            && *to == start
        {
            self.segments.pop();
        }
        self.start = None;
    }

    fn finish(mut self) -> Vec<RawSegment> {
        self.close();
        self.segments
    }
}

impl PathSink for CffPath {
    fn move_to(&mut self) {
        self.open = false;
    }

    fn line_to(&mut self, from: (i32, i32), to: (i32, i32)) {
        self.begin(from);
        self.segments.push(RawSegment::Line(to));
    }

    fn cubic_to(&mut self, from: (i32, i32), c1: (i32, i32), c2: (i32, i32), to: (i32, i32)) {
        self.begin(from);
        self.segments.push(RawSegment::Cubic([c1, c2, to]));
    }
}

/// A TrueType outline in font units, loaded as FreeType loads an unscaled
/// glyph: transformed component points are rounded to font units.
/// `load_truetype` returns the x of the first phantom point: the glyph's
/// xMin less its left side bearing, or that of a component with
/// USE_MY_METRICS.
#[derive(Default)]
struct TrueTypeOutline {
    points: Vec<(i32, i32)>,
    /// 0 on curve, 1 quadratic off-curve, 2 cubic off-curve.
    kinds: Vec<u8>,
    ends: Vec<usize>,
}

fn fixed_mul(a: i32, b: i32) -> i32 {
    let product = i64::from(a) * i64::from(b);
    ((product + 0x8000 - i64::from(product < 0)) >> 16) as i32
}

fn load_truetype(
    font: &FontRef<'_>,
    root: GlyphId,
    id: GlyphId,
    depth: usize,
    outline: &mut TrueTypeOutline,
) -> Result<i32> {
    if depth > 32 {
        return Err(draw_error(root, "component chain too deep"));
    }
    let glyf = font.glyf().map_err(|error| draw_error(root, error))?;
    if id.to_u32() >= font.num_glyphs().map_err(|error| draw_error(root, error))? {
        return Err(cff_error(format!(
            "Cannot read outline for glyph {}.",
            root.to_u32()
        )));
    }
    let side_bearing = font
        .hmtx()
        .ok()
        .and_then(|hmtx| hmtx.side_bearing(id))
        .map_or(0, i32::from);
    let glyph = match glyf
        .get(id)
        .ok_or_else(|| draw_error(root, "malformed glyph"))?
    {
        LocaGlyph::Empty => return Ok(-side_bearing),
        LocaGlyph::Glyph(glyph) => glyph,
    };
    let mut phantom = i32::from(glyph.x_min()) - side_bearing;
    if glyph.number_of_contours() >= 0 {
        let simple = glyph.simple().map_err(|error| draw_error(root, error))?;
        let base = outline.points.len();
        let start = outline.points.len();
        for point in simple.points(true) {
            outline
                .points
                .push((i32::from(point.x as i16), i32::from(point.y as i16)));
            outline.kinds.push(if point.on_curve {
                0
            } else if point.cubic {
                2
            } else {
                1
            });
        }
        if outline.points.len() - start != simple.num_points() as usize {
            return Err(draw_error(root, "malformed glyph"));
        }
        outline
            .ends
            .extend(simple.end_points().map(|end| base + usize::from(end)));
        return Ok(phantom);
    }
    let point_base = outline.points.len();
    for component in glyph.components(true).map_while(|component| component.ok()) {
        let start = outline.points.len();
        let child = load_truetype(
            font,
            root,
            GlyphId::new(component.glyph.0),
            depth + 1,
            outline,
        )?;
        if component.flags & glyf_flags::USE_MY_METRICS != 0 {
            phantom = child;
        }
        let [xx, yx, xy, yy] =
            [component.xx, component.yx, component.xy, component.yy].map(|v| i32::from(v) * 4);
        let have_transform = component.has_scale();
        if have_transform {
            for point in &mut outline.points[start..] {
                let (x, y) = *point;
                *point = (
                    fixed_mul(x, xx).wrapping_add(fixed_mul(y, xy)),
                    fixed_mul(x, yx).wrapping_add(fixed_mul(y, yy)),
                );
            }
        }
        let offset = if component.args_are_xy() {
            let (mut x, mut y) = (component.arg1, component.arg2);
            if have_transform
                && component.flags
                    & (glyf_flags::SCALED_COMPONENT_OFFSET | glyf_flags::UNSCALED_COMPONENT_OFFSET)
                    == glyf_flags::SCALED_COMPONENT_OFFSET
            {
                let hypot = |a: i32, b: i32| {
                    let (a, b) = (a.abs(), b.abs());
                    if a > b {
                        a + ((3 * b) >> 3)
                    } else {
                        b + ((3 * a) >> 3)
                    }
                };
                x = fixed_mul(x, hypot(xx, xy));
                y = fixed_mul(y, hypot(yy, yx));
            }
            (x, y)
        } else {
            let base = outline
                .points
                .get(point_base + component.arg1 as usize)
                .copied()
                .ok_or_else(|| draw_error(root, "invalid anchor point"))?;
            let child = outline
                .points
                .get(start + component.arg2 as usize)
                .copied()
                .ok_or_else(|| draw_error(root, "invalid anchor point"))?;
            (base.0.wrapping_sub(child.0), base.1.wrapping_sub(child.1))
        };
        if offset != (0, 0) {
            for point in &mut outline.points[start..] {
                *point = (
                    point.0.wrapping_add(offset.0),
                    point.1.wrapping_add(offset.1),
                );
            }
        }
    }
    Ok(phantom)
}

/// The path of each contour as FreeType draws it: from the first on-curve
/// point, or from the last point or the midpoint of the last and first ones,
/// with implied on-curve points at the midpoints of off-curve pairs.
fn truetype_path(outline: &TrueTypeOutline) -> Option<Vec<PathElement>> {
    let mut path = Vec::new();
    let mut base = 0;
    for &end in &outline.ends {
        if end < base || end >= outline.points.len() {
            return None;
        }
        let contour: Vec<(f64, f64, u8)> = (base..=end)
            .map(|index| {
                let (x, y) = outline.points[index];
                (f64::from(x), f64::from(y), outline.kinds[index])
            })
            .collect();
        walk_contour(&contour, &mut path)?;
        base = end + 1;
    }
    Some(path)
}

/// A path element in font units.
#[derive(Clone, Copy)]
#[allow(clippy::enum_variant_names)]
enum PathElement {
    MoveTo([f64; 2]),
    LineTo([f64; 2]),
    QuadTo([f64; 2], [f64; 2]),
    CurveTo([f64; 2], [f64; 2], [f64; 2]),
}

fn walk_contour(points: &[(f64, f64, u8)], path: &mut Vec<PathElement>) -> Option<()> {
    let len = points.len();
    if len == 0 {
        return Some(());
    }
    let midpoint =
        |a: (f64, f64, u8), b: (f64, f64, u8)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, b.2);
    let first = points[0];
    let last = points[len - 1];
    let (start, base, count) = match (first.2, last.2) {
        (0, _) => (first, 1, len - 1),
        (_, 0) => (last, 0, len - 1),
        (2, 2) | (1, 1) => (midpoint(last, first), 0, len),
        _ => return None,
    };
    path.push(PathElement::MoveTo([start.0, start.1]));
    let mut pending = Vec::new();
    for index in (base..base + count).map(|index| index % len) {
        emit_point(points[index], &mut pending, path)?;
    }
    if !pending.is_empty() {
        emit_point((start.0, start.1, 0), &mut pending, path)?;
    }
    Some(())
}

/// One point of a contour walk: a line to an on-curve point, or a curve
/// once its off-curve points are known.
fn emit_point(
    point: (f64, f64, u8),
    pending: &mut Vec<(f64, f64, u8)>,
    path: &mut Vec<PathElement>,
) -> Option<()> {
    let xy = |point: (f64, f64, u8)| [point.0, point.1];
    let midpoint = |a: (f64, f64, u8), b: (f64, f64, u8)| [(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0];
    match (pending.as_slice(), point.2) {
        ([], 0) => path.push(PathElement::LineTo(xy(point))),
        ([], _) => pending.push(point),
        ([quad], 1) if quad.2 == 1 => {
            path.push(PathElement::QuadTo(xy(*quad), midpoint(*quad, point)));
            *pending = vec![point];
        }
        ([quad], 0) if quad.2 == 1 => {
            path.push(PathElement::QuadTo(xy(*quad), xy(point)));
            pending.clear();
        }
        ([cubic], 2) if cubic.2 == 2 => pending.push(point),
        ([c0, c1], 2) => {
            path.push(PathElement::CurveTo(xy(*c0), xy(*c1), midpoint(*c1, point)));
            *pending = vec![point];
        }
        ([c0, c1], 0) => {
            path.push(PathElement::CurveTo(xy(*c0), xy(*c1), xy(point)));
            pending.clear();
        }
        _ => return None,
    }
    Some(())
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

fn draw_error(id: GlyphId, error: impl std::fmt::Display) -> Error {
    cff_error(format!("Cannot draw glyph {}: {error}", id.to_u32()))
}

fn to_cubic_path(path: Vec<PathElement>, map: impl Fn(f64, f64) -> [f64; 2]) -> Result<CffGlyph> {
    let point = |[x, y]: [f64; 2]| map(x, y);
    let mut current = [0.0, 0.0];
    let mut segments = Vec::new();
    for element in path {
        let segment = match element {
            PathElement::MoveTo(to) => Segment::Move(point(to)),
            PathElement::LineTo(to) => Segment::Line(point(to)),
            PathElement::QuadTo(control, to) => {
                let control = point(control);
                let end = point(to);
                Segment::Cubic([two_thirds(current, control), two_thirds(end, control), end])
            }
            PathElement::CurveTo(c0, c1, to) => Segment::Cubic([point(c0), point(c1), point(to)]),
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

/// Encodes an outline in font units, for fonts built from SVG (ADR 0045).
pub(crate) fn glyph_from_segments(path: Vec<Segment>) -> Result<CffGlyph> {
    cff_glyph(path)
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
