//! Color glyph tables of composite fonts (ADR 0032): `COLR` and `CPAL`,
//! `CBDT` and `CBLC`, `sbix`, and `SVG `.
//!
//! The composer copies the glyphs that characters reach, adds the glyphs
//! their color records refer to, and rewrites each table with the output
//! glyph numbers.

use crate::compose::Adjustment;
use crate::compose_ttf::Transform;
use crate::font_data::{Face as FontRef, FontError};
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};

/// The tables that hold color glyphs.
pub(crate) const COLOR_TABLES: [[u8; 4]; 6] =
    [*b"COLR", *b"CPAL", *b"CBDT", *b"CBLC", *b"sbix", *b"SVG "];

/// Monochrome bitmap tables, which composite fonts do not carry.
pub(crate) const MONOCHROME_TABLES: [[u8; 4]; 5] =
    [*b"EBDT", *b"EBLC", *b"EBSC", *b"bdat", *b"bloc"];

/// The upper bound of a decompressed SVG document.
const SVG_LIMIT: usize = 1 << 26;

pub(crate) fn has_color_tables(font: &FontRef<'_>) -> bool {
    COLOR_TABLES.iter().any(|tag| font.has(tag))
}

/// The glyphs that a color glyph table has a record of (ADR 0047): the base
/// glyphs of `COLR` versions 0 and 1, the glyph ranges of `SVG `, and the
/// glyphs with data in a strike of `sbix` or `CBDT`.
pub(crate) fn color_record_glyphs(font: &FontRef<'_>) -> Result<BTreeSet<u16>> {
    let mut glyphs = BTreeSet::new();
    if let Some(colr) = font.table_data(b"COLR") {
        let version = word(colr, 0)?;
        let base = long(colr, 4)? as usize;
        if base != 0 {
            for index in 0..usize::from(word(colr, 2)?) {
                glyphs.insert(word(colr, base + index * 6)?);
            }
        }
        if version >= 1 {
            let list = long(colr, 14)? as usize;
            if list != 0 {
                for index in 0..long(colr, list)? as usize {
                    glyphs.insert(word(colr, list + 4 + index * 6)?);
                }
            }
        }
    }
    if let Some(svg) = font.table_data(b"SVG ") {
        let list = long(svg, 2)? as usize;
        for index in 0..usize::from(word(svg, list)?) {
            let at = list + 2 + index * 12;
            glyphs.extend(word(svg, at)?..=word(svg, at + 2)?);
        }
    }
    if let Some(sbix) = font.table_data(b"sbix") {
        let count = font.num_glyphs().map_err(read_error)? as usize;
        for index in 0..long(sbix, 4)? as usize {
            let strike = long(sbix, 8 + index * 4)? as usize;
            for glyph in 0..count {
                let at = strike + 4 + glyph * 4;
                if long(sbix, at)? < long(sbix, at + 4)? {
                    glyphs.insert(glyph as u16);
                }
            }
        }
    }
    if let (Some(cblc), Some(cbdt)) = (font.table_data(b"CBLC"), font.table_data(b"CBDT")) {
        for strike in read_cblc(cblc, cbdt)? {
            glyphs.extend(strike.glyphs.keys());
        }
    }
    Ok(glyphs)
}

/// The glyphs with an embedded bitmap of `EBLC` and `EBDT` (ADR 0047).
pub(crate) fn bitmap_glyphs(font: &FontRef<'_>) -> Result<BTreeSet<u16>> {
    let mut glyphs = BTreeSet::new();
    if let (Some(eblc), Some(ebdt)) = (font.table_data(b"EBLC"), font.table_data(b"EBDT")) {
        for strike in read_cblc(eblc, ebdt)? {
            glyphs.extend(strike.glyphs.keys());
        }
    }
    Ok(glyphs)
}

/// How the composer copies an output glyph of the color face.
#[derive(Clone, Copy)]
pub(crate) enum Placement<'a> {
    /// The adjustment of a character, horizontal or vertical.
    Like(&'a Adjustment, bool),
    /// The coordinates of the source face.
    Source,
    /// The em of the kanji face only.
    Em,
}

/// Placements that copy a glyph alike: the kind, the adjustment values and
/// the orientation.
type PlacementKey = (u8, [u64; 4], bool, bool);

impl Placement<'_> {
    fn key(self) -> PlacementKey {
        match self {
            Self::Like(adjustment, vertical) => (
                0,
                [
                    adjustment.size,
                    adjustment.baseline,
                    adjustment.vertical_scale,
                    adjustment.horizontal_scale,
                ]
                .map(f64::to_bits),
                adjustment.scale_from_center,
                vertical,
            ),
            Self::Source => (1, [0; 4], false, false),
            Self::Em => (2, [0; 4], false, false),
        }
    }
}

/// An output glyph that a character reaches.
pub(crate) struct Reached<'a> {
    pub(crate) output: u16,
    pub(crate) source: u16,
    pub(crate) placement: Placement<'a>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    /// Carries the color records of its source glyph.
    Color,
    /// Only lends its outline to a color glyph.
    Outline,
}

struct Output<'a> {
    output: u16,
    source: u16,
    role: Role,
    placement: Placement<'a>,
    reached: bool,
    transform: Transform,
}

/// The output glyphs of the color face and the glyphs that references add.
pub(crate) struct Plan<'a> {
    /// Added glyphs in output order: the source glyph and its placement.
    pub(crate) added: Vec<(u16, Placement<'a>)>,
    outputs: Vec<Output<'a>>,
    index: BTreeMap<(u16, Role, PlacementKey), u16>,
}

/// One glyph of one `CBDT` strike.
#[derive(Clone)]
struct Bitmap<'a> {
    image_format: u16,
    /// The big glyph metrics of index formats 2 and 5.
    metrics: Option<&'a [u8]>,
    data: &'a [u8],
}

struct Strike<'a> {
    record: &'a [u8],
    glyphs: BTreeMap<u16, Bitmap<'a>>,
}

struct SbixStrike<'a> {
    ppem: [u8; 4],
    glyphs: BTreeMap<u16, &'a [u8]>,
}

struct SvgDocument {
    text: Vec<u8>,
    /// The glyph numbers of the `glyph<number>` identifiers in the document.
    glyphs: BTreeSet<u16>,
}

/// The color glyph tables of one face.
pub(crate) struct ColorFace<'a> {
    units: u16,
    glyph_count: u16,
    colr: Option<&'a [u8]>,
    cpal: Option<&'a [u8]>,
    layers0: BTreeMap<u16, Vec<(u16, u16)>>,
    roots: BTreeMap<u16, usize>,
    layer_list: Vec<usize>,
    clips: BTreeMap<u16, [i16; 4]>,
    strikes: Vec<Strike<'a>>,
    sbix_flags: [u8; 2],
    sbix: Vec<SbixStrike<'a>>,
    documents: Vec<SvgDocument>,
    svg: BTreeMap<u16, usize>,
}

impl<'a> ColorFace<'a> {
    /// Reads and checks the color glyph tables of a face.
    pub(crate) fn read(font: &FontRef<'a>) -> Result<Self> {
        let table = |tag: &[u8; 4]| font.table_data(tag);
        let units = font.head().map_err(read_error)?.units_per_em();
        let glyph_count = font.num_glyphs().map_err(read_error)? as u16;
        let mut face = Self {
            units,
            glyph_count,
            colr: table(b"COLR"),
            cpal: table(b"CPAL"),
            layers0: BTreeMap::new(),
            roots: BTreeMap::new(),
            layer_list: Vec::new(),
            clips: BTreeMap::new(),
            strikes: Vec::new(),
            sbix_flags: [0; 2],
            sbix: Vec::new(),
            documents: Vec::new(),
            svg: BTreeMap::new(),
        };
        if let Some(colr) = face.colr {
            face.read_colr(colr)?;
        }
        if let (Some(cblc), Some(cbdt)) = (table(b"CBLC"), table(b"CBDT")) {
            face.strikes = read_cblc(cblc, cbdt)?;
        }
        if let Some(sbix) = table(b"sbix") {
            face.read_sbix(sbix)?;
        }
        if let Some(svg) = table(b"SVG ") {
            face.read_svg(svg)?;
        }
        Ok(face)
    }

    fn read_colr(&mut self, colr: &'a [u8]) -> Result<()> {
        let version = word(colr, 0)?;
        if version > 1 {
            return Err(unsupported(format!("Cannot read COLR version {version}.")));
        }
        let bases = usize::from(word(colr, 2)?);
        let base_offset = long(colr, 4)? as usize;
        let layer_offset = long(colr, 8)? as usize;
        let layers = usize::from(word(colr, 12)?);
        let layer_records = (0..layers)
            .map(|index| {
                let at = layer_offset + index * 4;
                Ok((word(colr, at)?, word(colr, at + 2)?))
            })
            .collect::<Result<Vec<_>>>()?;
        for index in 0..bases {
            let at = base_offset + index * 6;
            let glyph = word(colr, at)?;
            let first = usize::from(word(colr, at + 2)?);
            let count = usize::from(word(colr, at + 4)?);
            let records = layer_records
                .get(first..first + count)
                .ok_or_else(|| malformed("COLR"))?;
            self.layers0.insert(glyph, records.to_vec());
        }
        if version == 0 {
            return Ok(());
        }
        let [base_list, layer_list, clip_list, map, store] =
            [14, 18, 22, 26, 30].map(|at| long(colr, at).map(|value| value as usize));
        if map? != 0 {
            return Err(unsupported("Cannot carry the DeltaSetIndexMap of COLR."));
        }
        if store? != 0 {
            return Err(unsupported("Cannot carry the ItemVariationStore of COLR."));
        }
        let base_list = base_list?;
        if base_list != 0 {
            for index in 0..long(colr, base_list)? as usize {
                let at = base_list + 4 + index * 6;
                self.roots
                    .insert(word(colr, at)?, base_list + long(colr, at + 2)? as usize);
            }
        }
        let layer_list = layer_list?;
        if layer_list != 0 {
            self.layer_list = (0..long(colr, layer_list)? as usize)
                .map(|index| Ok(layer_list + long(colr, layer_list + 4 + index * 4)? as usize))
                .collect::<Result<_>>()?;
        }
        let clip_list = clip_list?;
        if clip_list != 0 {
            if byte(colr, clip_list)? != 1 {
                return Err(unsupported("Cannot read this COLR ClipList format."));
            }
            for index in 0..long(colr, clip_list + 1)? as usize {
                let at = clip_list + 5 + index * 7;
                let (start, end) = (word(colr, at)?, word(colr, at + 2)?);
                let clip = clip_list + offset24(colr, at + 4)?;
                match byte(colr, clip)? {
                    1 => {}
                    2 => {
                        return Err(unsupported(
                            "Cannot carry the variable ClipBox format 2 of COLR.",
                        ));
                    }
                    format => {
                        return Err(unsupported(format!(
                            "Cannot read the COLR ClipBox format {format}."
                        )));
                    }
                }
                let [x_min, y_min, x_max, y_max] =
                    [1, 3, 5, 7].map(|at| word(colr, clip + at).map(|value| value as i16));
                let clip_box = [x_min?, y_min?, x_max?, y_max?];
                for glyph in start..=end {
                    self.clips.insert(glyph, clip_box);
                }
            }
        }
        // Every paint must be one the output can carry.
        let starts: Vec<usize> = self
            .roots
            .values()
            .chain(&self.layer_list)
            .copied()
            .collect();
        self.walk(starts, &mut |_| Ok(()))?;
        Ok(())
    }

    /// Visits each paint, color line and affine reachable from `starts`.
    fn walk(
        &self,
        starts: Vec<usize>,
        visit: &mut dyn FnMut(&Visit) -> Result<()>,
    ) -> Result<BTreeMap<usize, Node>> {
        let colr = self.colr.ok_or_else(|| malformed("COLR"))?;
        let mut nodes = BTreeMap::new();
        let mut pending: Vec<(usize, Kind)> =
            starts.into_iter().map(|at| (at, Kind::Paint)).collect();
        while let Some((at, kind)) = pending.pop() {
            if nodes.contains_key(&at) {
                continue;
            }
            let node = read_node(colr, at, kind)?;
            for &(position, child_kind) in &node.links {
                pending.push((at + offset24(colr, at + position)?, child_kind));
            }
            if let Some((count, first)) = node.layers {
                let range = first as usize..first as usize + usize::from(count);
                let layers = self.layer_list.get(range.clone()).ok_or_else(|| {
                    unsupported("A COLR PaintColrLayers refers past the LayerList.")
                })?;
                pending.extend(layers.iter().map(|&layer| (layer, Kind::Paint)));
                visit(&Visit::Layers(range))?;
            }
            if let Some((position, glyph_kind)) = node.glyph {
                visit(&Visit::Glyph(word(colr, at + position)?, glyph_kind))?;
            }
            nodes.insert(at, node);
        }
        Ok(nodes)
    }

    fn read_sbix(&mut self, sbix: &'a [u8]) -> Result<()> {
        self.sbix_flags = [byte(sbix, 2)?, byte(sbix, 3)?];
        let count = usize::from(self.glyph_count);
        for index in 0..long(sbix, 4)? as usize {
            let strike = long(sbix, 8 + index * 4)? as usize;
            let offsets = (0..=count)
                .map(|glyph| Ok(strike + long(sbix, strike + 4 + glyph * 4)? as usize))
                .collect::<Result<Vec<_>>>()?;
            let glyphs = offsets
                .windows(2)
                .enumerate()
                .filter(|(_, pair)| pair[0] < pair[1])
                .map(|(glyph, pair)| {
                    let data = sbix
                        .get(pair[0]..pair[1])
                        .ok_or_else(|| malformed("sbix"))?;
                    if data.len() < 8 || (&data[4..8] == b"dupe" && data.len() < 10) {
                        return Err(malformed("sbix"));
                    }
                    Ok((glyph as u16, data))
                })
                .collect::<Result<_>>()?;
            let ppem = sbix
                .get(strike..strike + 4)
                .ok_or_else(|| malformed("sbix"))?;
            self.sbix.push(SbixStrike {
                ppem: ppem.try_into().unwrap(),
                glyphs,
            });
        }
        Ok(())
    }

    fn read_svg(&mut self, svg: &'a [u8]) -> Result<()> {
        let list = long(svg, 2)? as usize;
        let mut documents = BTreeMap::<(usize, usize), usize>::new();
        for index in 0..usize::from(word(svg, list)?) {
            let at = list + 2 + index * 12;
            let (start, end) = (word(svg, at)?, word(svg, at + 2)?);
            let offset = list + long(svg, at + 4)? as usize;
            let length = long(svg, at + 8)? as usize;
            let next = documents.len();
            let document = *documents.entry((offset, length)).or_insert(next);
            if document == next {
                let raw = svg
                    .get(offset..offset + length)
                    .ok_or_else(|| malformed("SVG "))?;
                let text = if raw.starts_with(&[0x1F, 0x8B]) {
                    sofel_inflate::gzip(raw, SVG_LIMIT).map_err(|error| {
                        unsupported(format!("Cannot expand an SVG document: {error}."))
                    })?
                } else {
                    raw.to_vec()
                };
                let glyphs = glyph_elements(&text)?
                    .into_iter()
                    .map(|(glyph, _)| glyph)
                    .collect();
                self.documents.push(SvgDocument { text, glyphs });
            }
            for glyph in start..=end {
                self.svg.insert(glyph, document);
            }
        }
        Ok(())
    }

    pub(crate) fn has_glyph(&self, glyph: u16) -> bool {
        self.layers0
            .get(&glyph)
            .is_some_and(|layers| !layers.is_empty())
            || self.roots.contains_key(&glyph)
            || self.has_bitmap(glyph)
            || self.svg.contains_key(&glyph)
    }

    fn has_bitmap(&self, glyph: u16) -> bool {
        self.strikes
            .iter()
            .any(|strike| strike.glyphs.contains_key(&glyph))
            || self
                .sbix
                .iter()
                .any(|strike| strike.glyphs.contains_key(&glyph))
    }

    fn sbix_dupes(&self, glyph: u16) -> Vec<u16> {
        self.sbix
            .iter()
            .filter_map(|strike| strike.glyphs.get(&glyph))
            .filter(|data| &data[4..8] == b"dupe")
            .map(|data| u16::from_be_bytes([data[8], data[9]]))
            .collect()
    }

    /// Adds the glyphs that the color records of reached glyphs refer to,
    /// and checks the settings the output cannot carry. Added glyphs take
    /// the output numbers from `first`.
    pub(crate) fn plan<'p>(
        &self,
        reached: &[Reached<'p>],
        first: usize,
        primary_units: u16,
        transform: &dyn Fn(Placement<'p>) -> Result<Transform>,
    ) -> Result<Plan<'p>> {
        let mut plan = Plan {
            added: Vec::new(),
            outputs: Vec::new(),
            index: BTreeMap::new(),
        };
        let mut pending = Vec::new();
        for glyph in reached {
            if glyph.source >= self.glyph_count {
                return Err(unsupported(format!("Glyph {} is missing.", glyph.source)));
            }
            plan.outputs.push(Output {
                output: glyph.output,
                source: glyph.source,
                role: Role::Color,
                placement: glyph.placement,
                reached: true,
                transform: transform(glyph.placement)?,
            });
            pending.push(plan.outputs.len() - 1);
        }
        let reached_sources: BTreeSet<u16> = reached.iter().map(|glyph| glyph.source).collect();
        let add = |plan: &mut Plan<'p>,
                   pending: &mut Vec<usize>,
                   source: u16,
                   role: Role,
                   placement: Placement<'p>|
         -> Result<()> {
            if source >= self.glyph_count {
                return Err(unsupported(format!(
                    "A color record refers to the missing glyph {source}."
                )));
            }
            let key = (source, role, placement.key());
            if plan.index.contains_key(&key) {
                return Ok(());
            }
            let output = u16::try_from(first + plan.added.len()).unwrap_or(u16::MAX);
            plan.index.insert(key, output);
            plan.added.push((source, placement));
            plan.outputs.push(Output {
                output,
                source,
                role,
                placement,
                reached: false,
                transform: transform(placement)?,
            });
            pending.push(plan.outputs.len() - 1);
            Ok(())
        };
        while let Some(index) = pending.pop() {
            let (source, role, placement) = {
                let output = &plan.outputs[index];
                (output.source, output.role, output.placement)
            };
            if role == Role::Outline {
                continue;
            }
            for &(layer, _) in self.layers0.get(&source).into_iter().flatten() {
                add(&mut plan, &mut pending, layer, Role::Outline, placement)?;
            }
            if let Some(&root) = self.roots.get(&source) {
                let mut glyphs = Vec::new();
                self.walk(vec![root], &mut |visit| {
                    if let Visit::Glyph(glyph, kind) = visit {
                        glyphs.push((*glyph, *kind));
                    }
                    Ok(())
                })?;
                for (glyph, kind) in glyphs {
                    let role = match kind {
                        GlyphKind::Outline => Role::Outline,
                        GlyphKind::Color => {
                            if !self.roots.contains_key(&glyph) {
                                return Err(unsupported(format!(
                                    "A COLR PaintColrGlyph refers to glyph {glyph} without a paint record."
                                )));
                            }
                            Role::Color
                        }
                    };
                    add(&mut plan, &mut pending, glyph, role, Placement::Source)?;
                }
            }
            for target in self.sbix_dupes(source) {
                add(&mut plan, &mut pending, target, Role::Color, Placement::Em)?;
            }
            if let Some(&document) = self.svg.get(&source) {
                for &glyph in &self.documents[document].glyphs {
                    if !reached_sources.contains(&glyph) {
                        add(&mut plan, &mut pending, glyph, Role::Color, Placement::Em)?;
                    }
                }
            }
        }
        plan.outputs.sort_by_key(|output| output.output);
        self.check(&plan, primary_units)?;
        Ok(plan)
    }

    fn check(&self, plan: &Plan<'_>, primary_units: u16) -> Result<()> {
        let colors = || {
            plan.outputs
                .iter()
                .filter(|output| output.role == Role::Color)
        };
        for output in colors() {
            if !self.has_bitmap(output.source) {
                continue;
            }
            if let Placement::Like(adjustment, _) = output.placement
                && (adjustment.size != 100.0
                    || adjustment.vertical_scale != 100.0
                    || adjustment.horizontal_scale != 100.0
                    || adjustment.baseline != 0.0)
            {
                return Err(unsupported(format!(
                    "Glyph {} has a CBDT bitmap or an sbix image, which cannot take size {}%, \
                     vertical scale {}%, horizontal scale {}% or baseline {}%.",
                    output.source,
                    adjustment.size,
                    adjustment.vertical_scale,
                    adjustment.horizontal_scale,
                    adjustment.baseline
                )));
            }
            if self.units != primary_units
                && let Some(data) = self
                    .sbix
                    .iter()
                    .filter_map(|strike| strike.glyphs.get(&output.source))
                    .find(|data| data[..4] != [0; 4])
            {
                return Err(unsupported(format!(
                    "Glyph {} has an sbix origin offset ({}, {}) in a face with {} units per em, \
                     while the kanji face has {primary_units}.",
                    output.source,
                    i16::from_be_bytes([data[0], data[1]]),
                    i16::from_be_bytes([data[2], data[3]]),
                    self.units
                )));
            }
        }
        let mut svg_outputs = BTreeMap::<u16, usize>::new();
        for output in colors().filter(|output| self.svg.contains_key(&output.source)) {
            let count = svg_outputs.entry(output.source).or_default();
            *count += 1;
            if *count > 1 {
                return Err(unsupported(format!(
                    "Glyph {} has an SVG document and would need more than one output glyph.",
                    output.source
                )));
            }
        }
        for output in colors() {
            let Some(&document) = self.svg.get(&output.source) else {
                continue;
            };
            let text = &self.documents[document].text;
            if root_attributes(text)?
                .iter()
                .any(|(name, _)| matches!(name.as_slice(), b"viewBox" | b"width" | b"height"))
            {
                return Err(unsupported(format!(
                    "The SVG document of glyph {} has viewBox, width or height on its svg element.",
                    output.source
                )));
            }
            if text
                .windows(7)
                .any(|window| window.starts_with(b"#glyph") && window[6].is_ascii_digit())
            {
                return Err(unsupported(format!(
                    "The SVG document of glyph {} refers to a glyph element.",
                    output.source
                )));
            }
        }
        Ok(())
    }

    /// Writes the color glyph tables for the output glyphs of `plan`.
    pub(crate) fn write(
        &self,
        plan: &Plan<'_>,
        glyph_count: usize,
    ) -> Result<Vec<([u8; 4], Vec<u8>)>> {
        let mut tables = Vec::new();
        let colors: Vec<&Output<'_>> = plan
            .outputs
            .iter()
            .filter(|output| output.role == Role::Color)
            .collect();
        if let Some(colr) = self.write_colr(plan, &colors)? {
            tables.push((*b"COLR", colr));
            let cpal = self.cpal.ok_or_else(|| malformed("CPAL"))?;
            tables.push((*b"CPAL", cpal.to_vec()));
        }
        if let Some((cblc, cbdt)) = self.write_cbdt(&colors)? {
            tables.push((*b"CBLC", cblc));
            tables.push((*b"CBDT", cbdt));
        }
        if let Some(sbix) = self.write_sbix(plan, &colors, glyph_count)? {
            tables.push((*b"sbix", sbix));
        }
        if let Some(svg) = self.write_svg(&colors)? {
            tables.push((*b"SVG ", svg));
        }
        Ok(tables)
    }

    fn write_colr(&self, plan: &Plan<'_>, colors: &[&Output<'_>]) -> Result<Option<Vec<u8>>> {
        let Some(colr) = self.colr else {
            return Ok(None);
        };
        let layered: Vec<(u16, Vec<(u16, u16)>)> = colors
            .iter()
            .filter_map(|output| {
                let layers = self.layers0.get(&output.source)?;
                Some((
                    output.output,
                    layers
                        .iter()
                        .map(|&(glyph, palette)| {
                            (
                                plan.index[&(glyph, Role::Outline, output.placement.key())],
                                palette,
                            )
                        })
                        .collect(),
                ))
            })
            .collect();
        let painted: Vec<&Output<'_>> = colors
            .iter()
            .copied()
            .filter(|output| self.roots.contains_key(&output.source))
            .collect();
        if layered.is_empty() && painted.is_empty() {
            return Ok(None);
        }
        let header = if painted.is_empty() { 14 } else { 34 };
        let layer_count: usize = layered.iter().map(|(_, layers)| layers.len()).sum();
        let mut v0 = Vec::new();
        let mut layer_records = Vec::new();
        for (glyph, layers) in &layered {
            v0.extend(words(&[
                *glyph,
                short(layer_records.len() / 4)?,
                short(layers.len())?,
            ]));
            for (layer, palette) in layers {
                layer_records.extend(words(&[*layer, *palette]));
            }
        }
        let mut table = words(&[u16::from(!painted.is_empty()), short(layered.len())?]);
        let (base_offset, layer_offset) = if layered.is_empty() {
            (0, 0)
        } else {
            (header, header + v0.len())
        };
        table.extend((base_offset as u32).to_be_bytes());
        table.extend((layer_offset as u32).to_be_bytes());
        table.extend(short(layer_count)?.to_be_bytes());
        if painted.is_empty() {
            table.extend(v0);
            table.extend(layer_records);
            return Ok(Some(table));
        }

        // The paints that the output glyphs reach, and the layers they use.
        let roots: Vec<usize> = painted
            .iter()
            .map(|output| self.roots[&output.source])
            .collect();
        let mut used_layers = BTreeSet::new();
        let nodes = self.walk(roots, &mut |visit| {
            if let Visit::Layers(range) = visit {
                used_layers.extend(range.clone());
            }
            Ok(())
        })?;
        let layer_numbers: BTreeMap<usize, u32> = used_layers
            .iter()
            .zip(0u32..)
            .map(|(&old, new)| (old, new))
            .collect();
        let glyph_number = |glyph: u16, kind: GlyphKind| {
            let role = match kind {
                GlyphKind::Outline => Role::Outline,
                GlyphKind::Color => Role::Color,
            };
            plan.index[&(glyph, role, Placement::Source.key())]
        };

        let base_list = header + v0.len() + layer_records.len();
        let layer_list = base_list + 4 + painted.len() * 6;
        let clipped: Vec<(u16, [i16; 4])> = painted
            .iter()
            .filter_map(|output| {
                let clip = *self.clips.get(&output.source)?;
                Some(if wraps(output) {
                    clip_box(clip, output.transform).map(|clip| (output.output, clip))
                } else {
                    Ok((output.output, clip))
                })
            })
            .collect::<Result<_>>()?;
        let clip_list = layer_list
            + if used_layers.is_empty() {
                0
            } else {
                4 + used_layers.len() * 4
            };
        let wrappers = clip_list
            + if clipped.is_empty() {
                0
            } else {
                5 + clipped.len() * 16
            };
        let wrapped: Vec<&Output<'_>> = painted
            .iter()
            .copied()
            .filter(|output| wraps(output))
            .collect();
        let mut position = wrappers + wrapped.len() * 31;
        let mut placed = BTreeMap::new();
        for (&at, node) in &nodes {
            placed.insert(at, position);
            position += node.size;
        }
        let relative = |from: usize, to: usize| -> Result<[u8; 3]> {
            to.checked_sub(from)
                .filter(|&offset| offset > 0 && offset < 1 << 24)
                .map(|offset| {
                    let bytes = (offset as u32).to_be_bytes();
                    [bytes[1], bytes[2], bytes[3]]
                })
                .ok_or_else(|| unsupported("The output COLR exceeds the Offset24 range."))
        };
        let long_offset = |value: usize| -> Result<[u8; 4]> {
            u32::try_from(value)
                .map(u32::to_be_bytes)
                .map_err(|_| unsupported("The output COLR is too large."))
        };

        table.extend(long_offset(base_list)?);
        table.extend(long_offset(if used_layers.is_empty() {
            0
        } else {
            layer_list
        })?);
        table.extend(long_offset(if clipped.is_empty() { 0 } else { clip_list })?);
        table.extend([0; 8]);
        table.extend(v0);
        table.extend(layer_records);

        table.extend(long_offset(painted.len())?);
        let mut wrapper_at = wrappers;
        for output in &painted {
            table.extend(output.output.to_be_bytes());
            let paint = if wraps(output) {
                let at = wrapper_at;
                wrapper_at += 31;
                at
            } else {
                placed[&self.roots[&output.source]]
            };
            table.extend(long_offset(paint - base_list)?);
        }
        if !used_layers.is_empty() {
            table.extend(long_offset(used_layers.len())?);
            for &layer in &used_layers {
                table.extend(long_offset(placed[&self.layer_list[layer]] - layer_list)?);
            }
        }
        if !clipped.is_empty() {
            table.push(1);
            table.extend(long_offset(clipped.len())?);
            for (index, (glyph, _)) in clipped.iter().enumerate() {
                table.extend(words(&[*glyph, *glyph]));
                table.extend(relative(
                    clip_list,
                    clip_list + 5 + clipped.len() * 7 + index * 9,
                )?);
            }
            for (_, [x_min, y_min, x_max, y_max]) in &clipped {
                table.push(1);
                table.extend(words(&[
                    *x_min as u16,
                    *y_min as u16,
                    *x_max as u16,
                    *y_max as u16,
                ]));
            }
        }
        for (index, output) in wrapped.iter().enumerate() {
            let at = wrappers + index * 31;
            table.push(12);
            table.extend(relative(at, placed[&self.roots[&output.source]])?);
            table.extend(relative(at, at + 7)?);
            let t = output.transform;
            for value in [t.x_scale, 0.0, 0.0, t.y_scale, t.x_offset, t.y_offset] {
                table.extend(fixed(value)?.to_be_bytes());
            }
        }
        for (&at, node) in &nodes {
            let mut bytes = colr[at..at + node.size].to_vec();
            for &(link, _) in &node.links {
                let target = at + offset24(colr, at + link)?;
                bytes[link..link + 3].copy_from_slice(&relative(placed[&at], placed[&target])?);
            }
            if let Some((count, first)) = node.layers {
                let new = if count == 0 {
                    0
                } else {
                    layer_numbers[&(first as usize)]
                };
                bytes[2..6].copy_from_slice(&new.to_be_bytes());
            }
            if let Some((link, kind)) = node.glyph {
                let glyph = glyph_number(word(colr, at + link)?, kind);
                bytes[link..link + 2].copy_from_slice(&glyph.to_be_bytes());
            }
            table.extend(bytes);
        }
        Ok(Some(table))
    }

    fn write_cbdt(&self, colors: &[&Output<'_>]) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        let strikes: Vec<(&Strike<'_>, Vec<(u16, &Bitmap<'_>)>)> = self
            .strikes
            .iter()
            .map(|strike| {
                let glyphs = colors
                    .iter()
                    .filter_map(|output| Some((output.output, strike.glyphs.get(&output.source)?)))
                    .collect::<Vec<_>>();
                (strike, glyphs)
            })
            .filter(|(_, glyphs)| !glyphs.is_empty())
            .collect();
        if strikes.is_empty() {
            return Ok(None);
        }
        let mut cbdt = vec![0, 3, 0, 0];
        let mut cblc = words(&[3, 0]);
        cblc.extend((strikes.len() as u32).to_be_bytes());
        let mut indices = Vec::new();
        let start = 8 + strikes.len() * 48;
        for (strike, glyphs) in &strikes {
            let array = start + indices.len();
            let mut subtables = Vec::new();
            let header = glyphs.len() * 8;
            let mut entries = Vec::new();
            for &(glyph, bitmap) in glyphs {
                entries.extend(words(&[glyph, glyph]));
                entries.extend(long_value(header + subtables.len())?.to_be_bytes());
                let offset = long_value(cbdt.len())?;
                cbdt.extend(bitmap.data);
                match bitmap.metrics {
                    None => {
                        subtables.extend(words(&[1, bitmap.image_format]));
                        subtables.extend(offset.to_be_bytes());
                        subtables.extend(0u32.to_be_bytes());
                        subtables.extend(long_value(bitmap.data.len())?.to_be_bytes());
                    }
                    Some(metrics) => {
                        subtables.extend(words(&[2, bitmap.image_format]));
                        subtables.extend(offset.to_be_bytes());
                        subtables.extend(long_value(bitmap.data.len())?.to_be_bytes());
                        subtables.extend(metrics);
                    }
                }
            }
            let mut record = strike.record.to_vec();
            record[0..4].copy_from_slice(&long_value(array)?.to_be_bytes());
            record[4..8]
                .copy_from_slice(&long_value(entries.len() + subtables.len())?.to_be_bytes());
            record[8..12].copy_from_slice(&long_value(glyphs.len())?.to_be_bytes());
            record[40..42].copy_from_slice(&glyphs[0].0.to_be_bytes());
            record[42..44].copy_from_slice(&glyphs[glyphs.len() - 1].0.to_be_bytes());
            cblc.extend(record);
            indices.extend(entries);
            indices.extend(subtables);
        }
        cblc.extend(indices);
        Ok(Some((cblc, cbdt)))
    }

    fn write_sbix(
        &self,
        plan: &Plan<'_>,
        colors: &[&Output<'_>],
        glyph_count: usize,
    ) -> Result<Option<Vec<u8>>> {
        let images: BTreeMap<u16, u16> = colors
            .iter()
            .filter(|output| {
                self.sbix
                    .iter()
                    .any(|strike| strike.glyphs.contains_key(&output.source))
            })
            .map(|output| (output.output, output.source))
            .collect();
        if images.is_empty() {
            return Ok(None);
        }
        let mut table = words(&[1]);
        table.extend(self.sbix_flags);
        table.extend((self.sbix.len() as u32).to_be_bytes());
        let mut strikes = Vec::new();
        let start = 8 + self.sbix.len() * 4;
        for strike in &self.sbix {
            table.extend(long_value(start + strikes.len())?.to_be_bytes());
            let mut data = Vec::new();
            let mut offsets = Vec::with_capacity(glyph_count + 1);
            let base = 4 + (glyph_count + 1) * 4;
            for glyph in 0..glyph_count {
                offsets.push(long_value(base + data.len())?);
                let Some(image) = images
                    .get(&(glyph as u16))
                    .and_then(|source| strike.glyphs.get(source))
                else {
                    continue;
                };
                data.extend(&image[..8]);
                if &image[4..8] == b"dupe" {
                    let target = u16::from_be_bytes([image[8], image[9]]);
                    data.extend(
                        plan.index[&(target, Role::Color, Placement::Em.key())].to_be_bytes(),
                    );
                } else {
                    data.extend(&image[8..]);
                }
            }
            offsets.push(long_value(base + data.len())?);
            strikes.extend(strike.ppem);
            strikes.extend(offsets.into_iter().flat_map(u32::to_be_bytes));
            strikes.extend(data);
        }
        table.extend(strikes);
        Ok(Some(table))
    }

    fn write_svg(&self, colors: &[&Output<'_>]) -> Result<Option<Vec<u8>>> {
        let mut documents = BTreeMap::<usize, Vec<&Output<'_>>>::new();
        for output in colors {
            if let Some(&document) = self.svg.get(&output.source) {
                documents.entry(document).or_default().push(output);
            }
        }
        // Only documents with a glyph that a character reaches stay.
        documents.retain(|_, outputs| outputs.iter().any(|output| output.reached));
        if documents.is_empty() {
            return Ok(None);
        }
        let mut records = Vec::new();
        let mut bodies = Vec::<u8>::new();
        for (document, outputs) in documents {
            let numbers: BTreeMap<u16, &Output<'_>> = outputs
                .iter()
                .map(|output| (output.source, *output))
                .collect();
            let text = rewrite_document(&self.documents[document].text, &numbers)?;
            let offset = bodies.len();
            bodies.extend(&text);
            records.extend(
                outputs
                    .iter()
                    .map(|output| (output.output, offset, text.len())),
            );
        }
        records.sort_unstable();
        let list = 2 + records.len() * 12;
        let mut table = words(&[0]);
        table.extend(10u32.to_be_bytes());
        table.extend(0u32.to_be_bytes());
        table.extend(short(records.len())?.to_be_bytes());
        for (glyph, offset, length) in records {
            table.extend(words(&[glyph, glyph]));
            table.extend(long_value(list + offset)?.to_be_bytes());
            table.extend(long_value(length)?.to_be_bytes());
        }
        table.extend(bodies);
        Ok(Some(table))
    }

    /// The glyph numbers that the color glyph tables of this face refer to.
    pub(crate) fn references(&self) -> Result<BTreeSet<u32>> {
        let mut glyphs: BTreeSet<u32> = BTreeSet::new();
        for (glyph, layers) in &self.layers0 {
            glyphs.insert(u32::from(*glyph));
            glyphs.extend(layers.iter().map(|(layer, _)| u32::from(*layer)));
        }
        glyphs.extend(self.roots.keys().map(|&glyph| u32::from(glyph)));
        glyphs.extend(self.clips.keys().map(|&glyph| u32::from(glyph)));
        if self.colr.is_some() {
            let starts = self
                .roots
                .values()
                .chain(&self.layer_list)
                .copied()
                .collect();
            self.walk(starts, &mut |visit| {
                if let Visit::Glyph(glyph, _) = visit {
                    glyphs.insert(u32::from(*glyph));
                }
                Ok(())
            })?;
        }
        for strike in &self.strikes {
            glyphs.extend(strike.glyphs.keys().map(|&glyph| u32::from(glyph)));
            glyphs.extend([40, 42].map(|at| {
                u32::from(u16::from_be_bytes([
                    strike.record[at],
                    strike.record[at + 1],
                ]))
            }));
        }
        for strike in &self.sbix {
            for (&glyph, data) in &strike.glyphs {
                glyphs.insert(u32::from(glyph));
                if &data[4..8] == b"dupe" {
                    glyphs.insert(u32::from(u16::from_be_bytes([data[8], data[9]])));
                }
            }
        }
        glyphs.extend(self.svg.keys().map(|&glyph| u32::from(glyph)));
        Ok(glyphs)
    }
}

fn wraps(output: &Output<'_>) -> bool {
    !matches!(output.placement, Placement::Source)
}

fn clip_box([x_min, y_min, x_max, y_max]: [i16; 4], transform: Transform) -> Result<[i16; 4]> {
    let (x0, y0) = transform.point(f64::from(x_min), f64::from(y_min));
    let (x1, y1) = transform.point(f64::from(x_max), f64::from(y_max));
    let edge = |value: f64| -> Result<i16> {
        if (f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&value) {
            Ok(value as i16)
        } else {
            Err(unsupported(
                "A transformed COLR ClipBox exceeds the FWORD range.",
            ))
        }
    };
    Ok([
        edge(x0.min(x1).floor())?,
        edge(y0.min(y1).floor())?,
        edge(x0.max(x1).ceil())?,
        edge(y0.max(y1).ceil())?,
    ])
}

fn fixed(value: f64) -> Result<i32> {
    let scaled = (value * 65536.0).round();
    if (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&scaled) {
        Ok(scaled as i32)
    } else {
        Err(unsupported("A COLR transform exceeds the Fixed range."))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Paint,
    ColorLine,
    Affine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlyphKind {
    /// PaintGlyph: a glyph whose outline is a clip.
    Outline,
    /// PaintColrGlyph: a glyph with a paint record.
    Color,
}

enum Visit {
    Glyph(u16, GlyphKind),
    Layers(std::ops::Range<usize>),
}

/// One paint, color line or affine of `COLR` version 1.
struct Node {
    size: usize,
    /// Offset24 fields: the position in the node and the kind of the target.
    links: Vec<(usize, Kind)>,
    glyph: Option<(usize, GlyphKind)>,
    layers: Option<(u8, u32)>,
}

fn read_node(colr: &[u8], at: usize, kind: Kind) -> Result<Node> {
    let node = |size, links: &[(usize, Kind)]| Node {
        size,
        links: links.to_vec(),
        glyph: None,
        layers: None,
    };
    let paint = Kind::Paint;
    let node = match kind {
        Kind::Affine => node(24, &[]),
        Kind::ColorLine => node(3 + usize::from(word(colr, at + 1)?) * 6, &[]),
        Kind::Paint => match byte(colr, at)? {
            1 => Node {
                layers: Some((byte(colr, at + 1)?, long(colr, at + 2)?)),
                ..node(6, &[])
            },
            2 => node(5, &[]),
            4 | 6 => node(16, &[(1, Kind::ColorLine)]),
            8 => node(12, &[(1, Kind::ColorLine)]),
            10 => Node {
                glyph: Some((4, GlyphKind::Outline)),
                ..node(6, &[(1, paint)])
            },
            11 => Node {
                glyph: Some((1, GlyphKind::Color)),
                ..node(3, &[])
            },
            12 => node(7, &[(1, paint), (4, Kind::Affine)]),
            14 | 16 | 28 => node(8, &[(1, paint)]),
            18 | 30 => node(12, &[(1, paint)]),
            20 | 24 => node(6, &[(1, paint)]),
            22 | 26 => node(10, &[(1, paint)]),
            32 => node(8, &[(1, paint), (5, paint)]),
            format @ 3..=31 if format % 2 == 1 => {
                return Err(unsupported(format!(
                    "Cannot carry the variable paint format {format} of COLR."
                )));
            }
            format => {
                return Err(unsupported(format!(
                    "Cannot read the COLR paint format {format}."
                )));
            }
        },
    };
    if colr.len() < at + node.size {
        return Err(malformed("COLR"));
    }
    Ok(node)
}

fn read_cblc<'a>(cblc: &'a [u8], cbdt: &'a [u8]) -> Result<Vec<Strike<'a>>> {
    (0..long(cblc, 4)? as usize)
        .map(|index| {
            let at = 8 + index * 48;
            let record = cblc.get(at..at + 48).ok_or_else(|| malformed("CBLC"))?;
            let array = long(cblc, at)? as usize;
            let mut glyphs = BTreeMap::new();
            for entry in 0..long(cblc, at + 8)? as usize {
                let entry_at = array + entry * 8;
                let (first, last) = (word(cblc, entry_at)?, word(cblc, entry_at + 2)?);
                let sub = array + long(cblc, entry_at + 4)? as usize;
                let (index_format, image_format) = (word(cblc, sub)?, word(cblc, sub + 2)?);
                let data_at = long(cblc, sub + 4)? as usize;
                let span = |start: usize, end: usize| {
                    cbdt.get(data_at + start..data_at + end)
                        .ok_or_else(|| malformed("CBDT"))
                };
                let count =
                    usize::from(last.checked_sub(first).ok_or_else(|| malformed("CBLC"))?) + 1;
                let mut put = |glyph: u16, data: &'a [u8], metrics: Option<&'a [u8]>| {
                    if !data.is_empty() {
                        glyphs.insert(
                            glyph,
                            Bitmap {
                                image_format,
                                metrics,
                                data,
                            },
                        );
                    }
                };
                match index_format {
                    1 | 3 => {
                        let size = if index_format == 1 { 4 } else { 2 };
                        let offset = |index: usize| -> Result<usize> {
                            let at = sub + 8 + index * size;
                            Ok(if size == 4 {
                                long(cblc, at)? as usize
                            } else {
                                usize::from(word(cblc, at)?)
                            })
                        };
                        for index in 0..count {
                            let (start, end) = (offset(index)?, offset(index + 1)?);
                            if end < start {
                                return Err(malformed("CBLC"));
                            }
                            put(first + index as u16, span(start, end)?, None);
                        }
                    }
                    2 => {
                        let size = long(cblc, sub + 8)? as usize;
                        let metrics = cblc
                            .get(sub + 12..sub + 20)
                            .ok_or_else(|| malformed("CBLC"))?;
                        for index in 0..count {
                            put(
                                first + index as u16,
                                span(index * size, (index + 1) * size)?,
                                Some(metrics),
                            );
                        }
                    }
                    4 => {
                        let glyph_count = long(cblc, sub + 8)? as usize;
                        for index in 0..glyph_count {
                            let entry = sub + 12 + index * 4;
                            let start = usize::from(word(cblc, entry + 2)?);
                            let end = usize::from(word(cblc, entry + 6)?);
                            if end < start {
                                return Err(malformed("CBLC"));
                            }
                            put(word(cblc, entry)?, span(start, end)?, None);
                        }
                    }
                    5 => {
                        let size = long(cblc, sub + 8)? as usize;
                        let metrics = cblc
                            .get(sub + 12..sub + 20)
                            .ok_or_else(|| malformed("CBLC"))?;
                        let glyph_count = long(cblc, sub + 20)? as usize;
                        for index in 0..glyph_count {
                            let glyph = word(cblc, sub + 24 + index * 2)?;
                            put(
                                glyph,
                                span(index * size, (index + 1) * size)?,
                                Some(metrics),
                            );
                        }
                    }
                    format => {
                        return Err(unsupported(format!(
                            "Cannot read the CBLC index format {format}."
                        )));
                    }
                }
            }
            Ok(Strike { record, glyphs })
        })
        .collect()
}

/// One attribute of a start tag: the name and the byte range of the value.
type Attribute = (Vec<u8>, std::ops::Range<usize>);

/// A start tag: the position of its `<`, the end of its name and its
/// attributes.
type StartTag = (usize, usize, Vec<Attribute>);

/// The attributes of the start tag at `start` (the `<`), and the end of the
/// tag name.
fn start_tag(text: &[u8], start: usize) -> Result<(usize, Vec<Attribute>)> {
    let bad = || unsupported("Cannot read a start tag of an SVG document.");
    let mut at = start + 1;
    while at < text.len() && !text[at].is_ascii_whitespace() && !matches!(text[at], b'>' | b'/') {
        at += 1;
    }
    let name_end = at;
    let mut attributes = Vec::new();
    loop {
        while at < text.len() && text[at].is_ascii_whitespace() {
            at += 1;
        }
        match text.get(at) {
            None => return Err(bad()),
            Some(b'>' | b'/') => return Ok((name_end, attributes)),
            Some(_) => {}
        }
        let name_start = at;
        while at < text.len() && !text[at].is_ascii_whitespace() && !matches!(text[at], b'=' | b'>')
        {
            at += 1;
        }
        let name = text[name_start..at].to_vec();
        while at < text.len() && text[at].is_ascii_whitespace() {
            at += 1;
        }
        if text.get(at) != Some(&b'=') {
            return Err(bad());
        }
        at += 1;
        while at < text.len() && text[at].is_ascii_whitespace() {
            at += 1;
        }
        let quote = *text
            .get(at)
            .filter(|quote| matches!(quote, b'"' | b'\''))
            .ok_or_else(bad)?;
        let value_start = at + 1;
        let value_end = value_start
            + text[value_start..]
                .iter()
                .position(|&byte| byte == quote)
                .ok_or_else(bad)?;
        attributes.push((name, value_start..value_end));
        at = value_end + 1;
    }
}

/// The start tags of an SVG document, skipping comments, declarations and
/// processing instructions.
fn start_tags(text: &[u8]) -> Result<Vec<StartTag>> {
    let mut tags = Vec::new();
    let mut at = 0;
    while let Some(offset) = text[at..].iter().position(|&byte| byte == b'<') {
        let start = at + offset;
        let rest = &text[start..];
        if rest.starts_with(b"<!--") {
            at = start
                + rest
                    .windows(3)
                    .position(|window| window == b"-->")
                    .map_or(rest.len(), |end| end + 3);
            continue;
        }
        if rest.starts_with(b"<![CDATA[") {
            at = start
                + rest
                    .windows(3)
                    .position(|window| window == b"]]>")
                    .map_or(rest.len(), |end| end + 3);
            continue;
        }
        if matches!(rest.get(1), Some(b'/' | b'!' | b'?')) {
            at = start + 1;
            continue;
        }
        let (name_end, attributes) = start_tag(text, start)?;
        at = attributes
            .last()
            .map_or(name_end, |(_, value)| value.end + 1);
        tags.push((start, name_end, attributes));
    }
    Ok(tags)
}

fn root_attributes(text: &[u8]) -> Result<Vec<Attribute>> {
    Ok(start_tags(text)?
        .into_iter()
        .find(|(start, name_end, _)| &text[start + 1..*name_end] == b"svg")
        .map(|(_, _, attributes)| attributes)
        .unwrap_or_default())
}

/// The glyph number of an `id` value of the form `glyph<number>`.
fn glyph_number(value: &[u8]) -> Option<u16> {
    let digits = value.strip_prefix(b"glyph")?;
    if digits.is_empty()
        || !digits.iter().all(u8::is_ascii_digit)
        || (digits.len() > 1 && digits[0] == b'0')
    {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// The elements with a `glyph<number>` identifier: the number and the
/// start tag (its start, the end of its name and its attributes).
fn glyph_elements(text: &[u8]) -> Result<Vec<(u16, StartTag)>> {
    Ok(start_tags(text)?
        .into_iter()
        .filter_map(|tag| {
            let glyph = tag
                .2
                .iter()
                .find(|(name, _)| name == b"id")
                .and_then(|(_, value)| glyph_number(&text[value.clone()]))?;
            Some((glyph, tag))
        })
        .collect())
}

fn number(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        format!("{value}")
    }
}

/// Gives each glyph element of the document its output number, and puts the
/// glyph transform, with y pointing down, first in its `transform`.
fn rewrite_document(text: &[u8], outputs: &BTreeMap<u16, &Output<'_>>) -> Result<Vec<u8>> {
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    for (glyph, (_, name_end, attributes)) in glyph_elements(text)? {
        let Some(output) = outputs.get(&glyph) else {
            continue;
        };
        let (_, id) = attributes.iter().find(|(name, _)| name == b"id").unwrap();
        edits.push((
            id.start,
            id.end,
            format!("glyph{}", output.output).into_bytes(),
        ));
        let t = output.transform;
        let matrix = format!(
            "matrix({} 0 0 {} {} {})",
            number(t.x_scale),
            number(t.y_scale),
            number(t.x_offset),
            number(-t.y_offset)
        );
        match attributes.iter().find(|(name, _)| name == b"transform") {
            Some((_, value)) => {
                edits.push((value.start, value.start, format!("{matrix} ").into_bytes()))
            }
            None => edits.push((
                name_end,
                name_end,
                format!(" transform=\"{matrix}\"").into_bytes(),
            )),
        }
    }
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut result = Vec::with_capacity(text.len());
    let mut at = 0;
    for (start, end, replacement) in edits {
        result.extend(&text[at..start]);
        result.extend(replacement);
        at = end;
    }
    result.extend(&text[at..]);
    Ok(result)
}

fn byte(data: &[u8], at: usize) -> Result<u8> {
    data.get(at)
        .copied()
        .ok_or_else(|| unsupported("A color glyph table is truncated."))
}

fn word(data: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_be_bytes([byte(data, at)?, byte(data, at + 1)?]))
}

fn long(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from(word(data, at)?) << 16 | u32::from(word(data, at + 2)?))
}

fn offset24(data: &[u8], at: usize) -> Result<usize> {
    Ok(usize::from(byte(data, at)?) << 16 | usize::from(word(data, at + 1)?))
}

fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn short(value: usize) -> Result<u16> {
    u16::try_from(value).map_err(|_| unsupported("A color glyph table has too many records."))
}

fn long_value(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| unsupported("A color glyph table is too large."))
}

fn malformed(tag: &str) -> Error {
    unsupported(format!("The {tag} table is malformed."))
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}

fn read_error(error: FontError) -> Error {
    unsupported(error.to_string())
}

pub(crate) fn fuzz_read_node(table: &[u8], offset: u16, selector: u8) {
    let kind = match selector % 3 {
        0 => Kind::Paint,
        1 => Kind::ColorLine,
        _ => Kind::Affine,
    };
    let _ = read_node(table, usize::from(offset), kind);
}
