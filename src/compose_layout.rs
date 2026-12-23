//! `BASE`, `GDEF`, `GPOS` and `GSUB` of composite fonts (ADR 0034, ADR 0035).
//!
//! The output glyphs of one face and one adjustment form a region. Each
//! region gets the `GPOS` lookups of its face, restricted to its glyphs, so
//! that no rule spans two regions. The `BASE` comes from the kanji face.
//! When the faces carry `GSUB` features (ADR 0035), each region gets the
//! `GSUB` lookups of its face in the same way.

pub(crate) mod batch;
mod edit;
pub(crate) mod gsub;
mod marks;
#[cfg(test)]
mod tests;
mod varied;

pub(crate) use edit::{
    SystemFeatures, check_gsub, covered, edited_gsub, feature_params, gsub_view,
};
pub(crate) use gsub::{Block, BuiltLookups, FaceGsub, GsubPlan, synthesize};
pub(crate) use varied::{KernVariations, varied_kern_subtables};

use crate::compose_ttf::Transform;
use crate::font_data::{Face as FontRef, tag_text};
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// Inputs

/// The output glyphs of one face and one adjustment.
pub(crate) struct Region<'a> {
    pub(crate) font_id: &'a str,
    pub(crate) font: &'a FontRef<'a>,
    pub(crate) x_scale: f64,
    pub(crate) y_scale: f64,
}

/// How an output glyph was reached, for the synthesized glyph classes.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Origin {
    Character(char),
    /// A vertical substitute of the given output glyph.
    Parent(u16),
    /// A glyph that the emoji face's `ccmp` reaches.
    Added,
    /// A glyph that a substitution reaches, with its synthesized class
    /// (ADR 0035).
    Class(u16),
}

/// An output glyph that belongs to a region.
pub(crate) struct LayoutGlyph {
    pub(crate) output: u16,
    pub(crate) region: usize,
    pub(crate) source: u16,
    pub(crate) transform: Transform,
    pub(crate) origin: Origin,
    /// Whether the glyph is the vertical copy of its source glyph.
    pub(crate) vertical: bool,
}

/// The advances and vertical origins of a source glyph and its output glyph.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AdvanceBox {
    pub(crate) advance: f64,
    pub(crate) vertical_advance: f64,
    pub(crate) vertical_origin: f64,
    pub(crate) output_advance: f64,
    pub(crate) output_vertical_advance: f64,
    pub(crate) output_vertical_origin: f64,
}

/// The kanji face, whose `BASE` the output carries, and the glyph
/// transforms of the kanji class.
pub(crate) struct Kanji<'a> {
    pub(crate) font_id: &'a str,
    pub(crate) font: &'a FontRef<'a>,
    pub(crate) horizontal: Transform,
    pub(crate) vertical: Transform,
}

/// Measurements that need the outlines and metrics of the composer.
pub(crate) struct Measure<'m> {
    pub(crate) advance_box: &'m dyn Fn(&LayoutGlyph) -> Result<AdvanceBox>,
    /// The x coordinate of a contour point of the source glyph.
    pub(crate) point_x: &'m dyn Fn(&LayoutGlyph, u16) -> Result<f64>,
}

/// The `BASE`, `GDEF`, `GPOS` and `GSUB` tables of the output, each when it
/// applies. `GSUB` carries the features of the faces by `gsub` (ADR 0035),
/// and the output has it only when it has a lookup (ADR 0036).
pub(crate) fn tables(
    regions: &[Region<'_>],
    glyphs: &[LayoutGlyph],
    kanji: &Kanji<'_>,
    measure: &Measure<'_>,
    gsub: &GsubPlan<'_>,
) -> Result<Vec<([u8; 4], Vec<u8>)>> {
    let mut tables = Vec::new();
    if let Some(base) = base_table(kanji.font, kanji).map_err(|e| in_face(e, kanji.font_id))? {
        tables.push((*b"BASE", base));
    }
    let mut faces: BTreeMap<&str, &FontRef<'_>> = BTreeMap::new();
    for region in regions {
        faces.insert(region.font_id, region.font);
    }
    let positions: BTreeMap<&str, Option<SourceLayout>> = faces
        .iter()
        .map(|(&id, font)| {
            read_gpos(font)
                .map(|gpos| (id, gpos))
                .map_err(|error| in_face(error, id))
        })
        .collect::<Result<_>>()?;
    // The GSUB of each face whose regions project it.
    let substitutions: BTreeMap<&str, Option<SourceLayout>> = faces
        .iter()
        .map(|(&id, font)| {
            let projected = regions
                .iter()
                .zip(&gsub.blocks)
                .any(|(region, block)| region.font_id == id && matches!(block, Block::Face { .. }));
            if projected {
                read_layout(font, Table::Gsub)
                    .map(|layout| (id, layout))
                    .map_err(|error| in_face(error, id))
            } else {
                Ok((id, None))
            }
        })
        .collect::<Result<_>>()?;
    let has_gpos = positions.values().any(Option::is_some);
    let has_gsub = gsub::has_lookups(gsub, regions, &substitutions);
    if !has_gpos && !has_gsub {
        return Ok(tables);
    }
    if has_gpos {
        for glyph in glyphs {
            let region = &regions[glyph.region];
            if let Origin::Character(character) = glyph.origin
                && positions[region.font_id].is_none()
                && marks::is_mark(character)
            {
                return Err(in_face(
                    unsupported(format!(
                        "U+{:04X} is a mark in a face without GPOS while the output has GPOS; assign it to a face with GPOS.",
                        character as u32
                    )),
                    region.font_id,
                ));
            }
        }
    }
    let definitions: BTreeMap<&str, Option<SourceGdef>> = faces
        .iter()
        .map(|(&id, font)| {
            read_gdef(font)
                .map(|gdef| (id, gdef))
                .map_err(|error| in_face(error, id))
        })
        .collect::<Result<_>>()?;
    let with_gdef = definitions.values().any(Option::is_some);
    check_script_tags(&positions, Table::Gpos)?;
    check_script_tags(&substitutions, Table::Gsub)?;
    let layouts = [&positions, &substitutions];

    // Glyphs of each region by source glyph.
    let mut members: Vec<BTreeMap<u16, Vec<usize>>> = vec![BTreeMap::new(); regions.len()];
    for (index, glyph) in glyphs.iter().enumerate() {
        members[glyph.region]
            .entry(glyph.source)
            .or_default()
            .push(index);
    }
    let classes = MarkClasses::new(regions, &layouts, &definitions)?;
    let mut lookups = Vec::new();
    let mut first_lookup = Vec::new();
    let mut first_set = Vec::new();
    let mut sets = 0usize;
    for (index, region) in regions.iter().enumerate() {
        first_lookup.push(lookups.len());
        first_set.push(sets);
        sets += set_count(
            &layouts,
            region.font_id,
            definitions[region.font_id].as_ref(),
        );
        let Some(gpos) = &positions[region.font_id] else {
            continue;
        };
        let alternates = alternate_lookups(gpos).map_err(|e| in_face(e, region.font_id))?;
        let context = Context {
            index,
            region,
            members: &members[index],
            glyphs,
            measure,
            first_lookup: lookups.len(),
            first_set: *first_set.last().unwrap(),
            classes: &classes,
            with_gdef,
        };
        for (number, lookup) in gpos.lookups.iter().enumerate() {
            lookups.push(
                context
                    .project(lookup, alternates.contains(&number))
                    .map_err(|e| in_face(e, region.font_id))?,
            );
        }
    }
    if with_gdef {
        tables.push((
            *b"GDEF",
            gdef_table(
                regions,
                glyphs,
                &members,
                &definitions,
                &layouts,
                &classes,
                measure,
            )?,
        ));
    }
    if has_gpos {
        let selection = select(regions, &positions, &first_lookup, Table::Gpos)?;
        let written = lookups
            .iter()
            .map(|lookup| -> Result<Written> {
                let mut parts = Vec::new();
                for subtable in &lookup.subtables {
                    parts.extend(
                        subtable_bytes(subtable)?
                            .into_iter()
                            .map(|bytes| (lookup.kind, bytes)),
                    );
                }
                Ok(Written {
                    flag: lookup.flag,
                    mark_set: lookup.mark_set,
                    parts,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        tables.push((*b"GPOS", write_layout(&selection, &written, Table::Gpos)?));
    }
    if has_gsub {
        let flags = |region: usize, lookup: &SourceLookup| {
            remap_flag(lookup, region, first_set[region], &classes, with_gdef)
                .map_err(|e| in_face(e, regions[region].font_id))
        };
        tables.push((
            *b"GSUB",
            gsub::gsub_table(gsub, regions, glyphs, &substitutions, &flags)?,
        ));
    }
    Ok(tables)
}

/// The glyph class of a character's glyph in a face without GlyphClassDef
/// (ADR 0034).
pub(crate) fn character_class(character: char) -> u16 {
    if marks::is_mark(character) { 3 } else { 1 }
}

/// Whether the face's `GDEF` has GlyphClassDef.
pub(crate) fn has_glyph_classes(font: &FontRef<'_>) -> Result<bool> {
    Ok(read_gdef(font)?.is_some_and(|gdef| gdef.classes.is_some()))
}

/// The `GSUB` and `GPOS` that the composite writer reads from a face, for
/// the readback of ADR 0040.
#[cfg(test)]
pub(crate) fn readback_layouts(font: &FontRef<'_>) -> [Result<String>; 3] {
    [
        read_layout(font, Table::Gsub).map(|layout| format!("{layout:?}")),
        read_gpos(font).map(|layout| format!("{layout:?}")),
        read_gdef(font).map(|gdef| format!("{gdef:?}")),
    ]
}

fn in_face(mut error: Error, font_id: &str) -> Error {
    if error.font_id.is_none() {
        error.message = format!("Face {font_id}: {}", error.message);
        error.font_id = Some(font_id.to_owned());
    }
    error
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_composite_font", message)
}

// ---------------------------------------------------------------------------
// Reading

#[derive(Clone, Copy)]
struct Reader<'a> {
    data: &'a [u8],
    name: &'static str,
    allow_variations: bool,
}

impl<'a> Reader<'a> {
    fn of(font: &FontRef<'a>, tag: &'static [u8; 4], name: &'static str) -> Option<Self> {
        font.table_data(tag).map(|data| Self {
            data,
            name,
            allow_variations: false,
        })
    }

    fn malformed(&self) -> Error {
        unsupported(format!(
            "The {} table is truncated or malformed.",
            self.name
        ))
    }

    fn u16(&self, at: usize) -> Result<u16> {
        self.data
            .get(at..at + 2)
            .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
            .ok_or_else(|| self.malformed())
    }

    fn i16(&self, at: usize) -> Result<i16> {
        self.u16(at).map(|value| value as i16)
    }

    fn u32(&self, at: usize) -> Result<u32> {
        self.data
            .get(at..at + 4)
            .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
            .ok_or_else(|| self.malformed())
    }

    fn tag(&self, at: usize) -> Result<[u8; 4]> {
        self.data
            .get(at..at + 4)
            .map(|bytes| bytes.try_into().unwrap())
            .ok_or_else(|| self.malformed())
    }

    /// The table a 16-bit offset at `field` points to from `base`.
    fn offset(&self, base: usize, field: usize) -> Result<Option<usize>> {
        Ok(match self.u16(field)? {
            0 => None,
            offset => Some(base + usize::from(offset)),
        })
    }

    fn required(&self, base: usize, field: usize) -> Result<usize> {
        self.offset(base, field)?.ok_or_else(|| self.malformed())
    }

    fn coverage(&self, at: usize) -> Result<Vec<u16>> {
        match self.u16(at)? {
            1 => (0..usize::from(self.u16(at + 2)?))
                .map(|index| self.u16(at + 4 + index * 2))
                .collect(),
            2 => {
                let mut glyphs = Vec::new();
                for index in 0..usize::from(self.u16(at + 2)?) {
                    let record = at + 4 + index * 6;
                    let (first, last) = (self.u16(record)?, self.u16(record + 2)?);
                    if first > last {
                        return Err(self.malformed());
                    }
                    glyphs.extend(first..=last);
                }
                Ok(glyphs)
            }
            format => Err(unsupported(format!(
                "The {} table has coverage format {format}.",
                self.name
            ))),
        }
    }

    /// The glyphs of nonzero classes; an absent table has none.
    fn class_def(&self, at: Option<usize>) -> Result<BTreeMap<u16, u16>> {
        let Some(at) = at else {
            return Ok(BTreeMap::new());
        };
        let mut classes = BTreeMap::new();
        match self.u16(at)? {
            1 => {
                let first = self.u16(at + 2)?;
                for index in 0..self.u16(at + 4)? {
                    let class = self.u16(at + 6 + usize::from(index) * 2)?;
                    let glyph = first.checked_add(index).ok_or_else(|| self.malformed())?;
                    if class != 0 {
                        classes.insert(glyph, class);
                    }
                }
            }
            2 => {
                for index in 0..usize::from(self.u16(at + 2)?) {
                    let record = at + 4 + index * 6;
                    let (first, last) = (self.u16(record)?, self.u16(record + 2)?);
                    let class = self.u16(record + 4)?;
                    if first > last {
                        return Err(self.malformed());
                    }
                    if class != 0 {
                        for glyph in first..=last {
                            classes.entry(glyph).or_insert(class);
                        }
                    }
                }
            }
            format => {
                return Err(unsupported(format!(
                    "The {} table has class definition format {format}.",
                    self.name
                )));
            }
        }
        Ok(classes)
    }

    /// Refuses a VariationIndex in place of a Device table.
    fn device(&self, at: Option<usize>) -> Result<()> {
        match at {
            Some(at) if !self.allow_variations && self.u16(at + 4)? == 0x8000 => {
                Err(unsupported(format!(
                    "The {} table has a VariationIndex; variable fonts are out of scope.",
                    self.name
                )))
            }
            _ => Ok(()),
        }
    }

    fn anchor(&self, at: usize) -> Result<Point> {
        let point = (self.i16(at + 2)?, self.i16(at + 4)?);
        match self.u16(at)? {
            1 | 2 => Ok(point),
            3 => {
                self.device(self.offset(at, at + 6)?)?;
                self.device(self.offset(at, at + 8)?)?;
                Ok(point)
            }
            format => Err(unsupported(format!(
                "The {} table has anchor format {format}.",
                self.name
            ))),
        }
    }

    /// A value record and its size. Device offsets count from `parent`.
    fn value(&self, at: usize, format: u16, parent: usize) -> Result<(Value, usize)> {
        if format & 0xFF00 != 0 {
            return Err(unsupported(format!(
                "The {} table has value format 0x{format:04X}.",
                self.name
            )));
        }
        let mut values = [0; 4];
        let mut cursor = at;
        for (index, bit) in [1u16, 2, 4, 8].into_iter().enumerate() {
            if format & bit != 0 {
                values[index] = self.i16(cursor)?;
                cursor += 2;
            }
        }
        let mut variations = [None; 4];
        for (index, bit) in [0x10u16, 0x20, 0x40, 0x80].into_iter().enumerate() {
            if format & bit != 0 {
                let device = self.offset(parent, cursor)?;
                self.device(device)?;
                if let Some(at) = device
                    && self.allow_variations
                    && self.u16(at + 4)? == 0x8000
                {
                    variations[index] = Some((self.u16(at)?, self.u16(at + 2)?));
                }
                cursor += 2;
            }
        }
        Ok((
            Value {
                format: format & 0x0F,
                values,
                variations,
            },
            cursor - at,
        ))
    }
}

fn value_size(format: u16) -> usize {
    (format & 0xFF).count_ones() as usize * 2
}

type Point = (i16, i16);

#[derive(Clone, Copy, Default)]
struct Value {
    /// The bits of XPlacement, YPlacement, XAdvance and YAdvance.
    format: u16,
    /// XPlacement, YPlacement, XAdvance, YAdvance.
    values: [i16; 4],
    /// Outer and inner VariationIndex of each field, when requested by a reader.
    variations: [Option<(u16, u16)>; 4],
}

impl std::fmt::Debug for Value {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = formatter.debug_struct("Value");
        debug
            .field("format", &self.format)
            .field("values", &self.values);
        // The legacy layout readback compares the fields of a static value.
        if self.variations.iter().any(Option::is_some) {
            debug.field("variations", &self.variations);
        }
        debug.finish()
    }
}

/// Glyphs of one position of a contextual rule.
#[derive(Clone, Debug)]
enum Members {
    Only(BTreeSet<u16>),
    Except(BTreeSet<u16>),
}

#[derive(Clone, Debug)]
struct SourceRule {
    backtrack: Vec<Members>,
    input: Vec<Members>,
    lookahead: Vec<Members>,
    records: Vec<(u16, u16)>,
}

type PairRecord = (u16, Value, Value);

/// The ligatures of one first glyph: the other components and the ligature.
type LigatureSet = Vec<(Vec<u16>, u16)>;

#[derive(Clone, Debug)]
enum SourceSubtable {
    Single(Vec<(u16, Value)>),
    PairGlyphs {
        formats: (u16, u16),
        sets: Vec<(u16, Vec<PairRecord>)>,
    },
    PairClasses {
        formats: (u16, u16),
        coverage: Vec<u16>,
        class1: BTreeMap<u16, u16>,
        class2: BTreeMap<u16, u16>,
        counts: (u16, u16),
        records: Vec<Vec<(Value, Value)>>,
    },
    Cursive(Vec<(u16, Option<Point>, Option<Point>)>),
    /// Mark-to-base and mark-to-mark.
    MarkBase {
        marks: Vec<(u16, u16, Point)>,
        bases: Vec<(u16, Vec<Option<Point>>)>,
        classes: u16,
    },
    MarkLigature {
        marks: Vec<(u16, u16, Point)>,
        ligatures: Vec<(u16, Vec<Vec<Option<Point>>>)>,
        classes: u16,
    },
    Context(Vec<SourceRule>),
    /// GSUB single substitutions, first rule of a glyph first.
    Substitute(Vec<(u16, u16)>),
    /// GSUB multiple or alternate substitutions.
    Sequences(Vec<(u16, Vec<u16>)>),
    /// GSUB ligatures of each first glyph: the other components and the ligature.
    Ligatures(Vec<(u16, LigatureSet)>),
    /// GSUB reverse chained single substitution.
    Reverse {
        backtrack: Vec<BTreeSet<u16>>,
        lookahead: Vec<BTreeSet<u16>>,
        rules: Vec<(u16, u16)>,
    },
}

/// The table a layout comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Table {
    Gpos,
    Gsub,
}

impl Table {
    fn tag(self) -> &'static [u8; 4] {
        match self {
            Table::Gpos => b"GPOS",
            Table::Gsub => b"GSUB",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Table::Gpos => "GPOS",
            Table::Gsub => "GSUB",
        }
    }

    fn extension(self) -> u16 {
        match self {
            Table::Gpos => 9,
            Table::Gsub => 7,
        }
    }

    /// The lookup types of a lookup inside an extension.
    fn carries(self, kind: u16) -> bool {
        match self {
            Table::Gpos => (1..=8).contains(&kind),
            Table::Gsub => matches!(kind, 1..=6 | 8),
        }
    }
}

#[derive(Clone, Debug)]
struct SourceLookup {
    kind: u16,
    flag: u16,
    mark_set: Option<u16>,
    subtables: Vec<SourceSubtable>,
}

#[derive(Clone, Debug, Default)]
struct LangSys {
    required: Option<u16>,
    features: Vec<u16>,
}

#[derive(Clone, Debug, Default)]
struct Script {
    default: Option<LangSys>,
    languages: BTreeMap<[u8; 4], LangSys>,
}

/// The scripts, features and lookups of a face's `GPOS` or `GSUB`.
#[derive(Debug)]
pub(crate) struct SourceLayout {
    scripts: BTreeMap<[u8; 4], Script>,
    features: Vec<([u8; 4], Vec<u16>)>,
    lookups: Vec<SourceLookup>,
}

fn read_gpos(font: &FontRef<'_>) -> Result<Option<SourceLayout>> {
    read_layout(font, Table::Gpos)
}

fn read_layout(font: &FontRef<'_>, table: Table) -> Result<Option<SourceLayout>> {
    read_layout_mode(font, table, false)
}

fn read_layout_mode(
    font: &FontRef<'_>,
    table: Table,
    allow_variations: bool,
) -> Result<Option<SourceLayout>> {
    let Some(data) = font.table_data(table.tag()) else {
        return Ok(None);
    };
    read_layout_bytes(data, table, allow_variations).map(Some)
}

fn read_layout_bytes(data: &[u8], table: Table, allow_variations: bool) -> Result<SourceLayout> {
    let name = table.name();
    let r = Reader {
        data,
        name,
        allow_variations,
    };
    let (major, minor) = (r.u16(0)?, r.u16(2)?);
    if major != 1 || minor > 1 {
        return Err(unsupported(format!(
            "{name} version {major}.{minor} is not supported."
        )));
    }
    if minor == 1 && r.u32(10)? != 0 && !allow_variations {
        return Err(unsupported(format!(
            "{name} has FeatureVariations; variable fonts are out of scope."
        )));
    }
    let scripts = match r.offset(0, 4)? {
        Some(at) => read_scripts(&r, at)?,
        None => BTreeMap::new(),
    };
    let features = match r.offset(0, 6)? {
        Some(at) => (0..usize::from(r.u16(at)?))
            .map(|index| {
                let record = at + 2 + index * 6;
                let table = r.required(at, record + 4)?;
                let indices = (0..usize::from(r.u16(table + 2)?))
                    .map(|lookup| r.u16(table + 4 + lookup * 2))
                    .collect::<Result<Vec<u16>>>()?;
                Ok((r.tag(record)?, indices))
            })
            .collect::<Result<Vec<_>>>()?,
        None => Vec::new(),
    };
    let lookups = match r.offset(0, 8)? {
        Some(at) => (0..usize::from(r.u16(at)?))
            .map(|index| read_lookup(&r, table, r.required(at, at + 2 + index * 2)?, index))
            .collect::<Result<Vec<_>>>()?,
        None => Vec::new(),
    };
    for (tag, indices) in &features {
        if indices
            .iter()
            .any(|index| usize::from(*index) >= lookups.len())
        {
            return Err(unsupported(format!(
                "{name} feature {} refers to a missing lookup.",
                tag_text(tag)
            )));
        }
    }
    let missing_feature = |lang: &LangSys| {
        lang.required
            .iter()
            .chain(&lang.features)
            .any(|index| usize::from(*index) >= features.len())
    };
    if scripts.values().any(|script| {
        script.default.iter().any(missing_feature) || script.languages.values().any(missing_feature)
    }) {
        return Err(unsupported(format!("{name} refers to a missing feature.")));
    }
    for lookup in &lookups {
        for subtable in &lookup.subtables {
            if let SourceSubtable::Context(rules) = subtable
                && rules
                    .iter()
                    .flat_map(|rule| &rule.records)
                    .any(|(_, called)| usize::from(*called) >= lookups.len())
            {
                return Err(unsupported(format!("{name} calls a missing lookup.")));
            }
        }
    }
    Ok(SourceLayout {
        scripts,
        features,
        lookups,
    })
}

fn read_scripts(r: &Reader<'_>, at: usize) -> Result<BTreeMap<[u8; 4], Script>> {
    let lang_sys = |at: usize| -> Result<LangSys> {
        let required = r.u16(at + 2)?;
        Ok(LangSys {
            required: (required != 0xFFFF).then_some(required),
            features: (0..usize::from(r.u16(at + 4)?))
                .map(|index| r.u16(at + 6 + index * 2))
                .collect::<Result<_>>()?,
        })
    };
    let mut scripts = BTreeMap::new();
    for index in 0..usize::from(r.u16(at)?) {
        let record = at + 2 + index * 6;
        let table = r.required(at, record + 4)?;
        let mut script = Script {
            default: r.offset(table, table)?.map(lang_sys).transpose()?,
            languages: BTreeMap::new(),
        };
        for lang in 0..usize::from(r.u16(table + 2)?) {
            let record = table + 4 + lang * 6;
            script
                .languages
                .entry(r.tag(record)?)
                .or_insert(lang_sys(r.required(table, record + 4)?)?);
        }
        scripts.entry(r.tag(record)?).or_insert(script);
    }
    Ok(scripts)
}

fn read_lookup(r: &Reader<'_>, table: Table, at: usize, index: usize) -> Result<SourceLookup> {
    let kind = r.u16(at)?;
    let flag = r.u16(at + 2)?;
    let count = usize::from(r.u16(at + 4)?);
    let mark_set = (flag & 0x10 != 0)
        .then(|| r.u16(at + 6 + count * 2))
        .transpose()?;
    let mut subtables = Vec::new();
    let mut inner_kind = None;
    for subtable in 0..count {
        let start = r.required(at, at + 6 + subtable * 2)?;
        let (kind, start) = if kind == table.extension() {
            if r.u16(start)? != 1 {
                return Err(r.malformed());
            }
            let inner = r.u16(start + 2)?;
            (inner, start + r.u32(start + 4)? as usize)
        } else {
            (kind, start)
        };
        if inner_kind.is_some_and(|previous| previous != kind) || !table.carries(kind) {
            return Err(unsupported(format!(
                "{} lookup {index} has lookup type {kind}, which composite fonts do not carry.",
                table.name()
            )));
        }
        inner_kind = Some(kind);
        subtables.push(match table {
            Table::Gpos => read_subtable(r, kind, start, index)?,
            Table::Gsub => read_substitution(r, kind, start, index)?,
        });
    }
    Ok(SourceLookup {
        kind: inner_kind.unwrap_or(if kind == table.extension() { 1 } else { kind }),
        flag,
        mark_set,
        subtables,
    })
}

fn read_subtable(r: &Reader<'_>, kind: u16, at: usize, index: usize) -> Result<SourceSubtable> {
    let format = r.u16(at)?;
    let coverage = |field: usize| r.coverage(r.required(at, at + field)?);
    Ok(match (kind, format) {
        (1, 1) => {
            let glyphs = coverage(2)?;
            let (value, _) = r.value(at + 6, r.u16(at + 4)?, at)?;
            SourceSubtable::Single(glyphs.into_iter().map(|glyph| (glyph, value)).collect())
        }
        (1, 2) => {
            let glyphs = coverage(2)?;
            let value_format = r.u16(at + 4)?;
            let size = value_size(value_format);
            SourceSubtable::Single(
                glyphs
                    .into_iter()
                    .take(usize::from(r.u16(at + 6)?))
                    .enumerate()
                    .map(|(position, glyph)| {
                        Ok((
                            glyph,
                            r.value(at + 8 + position * size, value_format, at)?.0,
                        ))
                    })
                    .collect::<Result<_>>()?,
            )
        }
        (2, 1) => {
            let firsts = coverage(2)?;
            let formats = (r.u16(at + 4)?, r.u16(at + 6)?);
            let record_size = 2 + value_size(formats.0) + value_size(formats.1);
            let count = usize::from(r.u16(at + 8)?);
            let mut sets = Vec::new();
            for (position, first) in firsts.into_iter().take(count).enumerate() {
                let set = r.required(at, at + 10 + position * 2)?;
                let pairs = (0..usize::from(r.u16(set)?))
                    .map(|pair| {
                        let record = set + 2 + pair * record_size;
                        let (one, size) = r.value(record + 2, formats.0, set)?;
                        let (two, _) = r.value(record + 2 + size, formats.1, set)?;
                        Ok((r.u16(record)?, one, two))
                    })
                    .collect::<Result<_>>()?;
                sets.push((first, pairs));
            }
            SourceSubtable::PairGlyphs { formats, sets }
        }
        (2, 2) => {
            let formats = (r.u16(at + 4)?, r.u16(at + 6)?);
            let counts = (r.u16(at + 12)?, r.u16(at + 14)?);
            let cell = value_size(formats.0) + value_size(formats.1);
            let records = (0..usize::from(counts.0))
                .map(|row| {
                    (0..usize::from(counts.1))
                        .map(|column| {
                            let record = at + 16 + (row * usize::from(counts.1) + column) * cell;
                            let (one, size) = r.value(record, formats.0, at)?;
                            let (two, _) = r.value(record + size, formats.1, at)?;
                            Ok((one, two))
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .collect::<Result<_>>()?;
            SourceSubtable::PairClasses {
                formats,
                coverage: coverage(2)?,
                class1: r.class_def(r.offset(at, at + 8)?)?,
                class2: r.class_def(r.offset(at, at + 10)?)?,
                counts,
                records,
            }
        }
        (3, 1) => {
            let glyphs = coverage(2)?;
            let count = usize::from(r.u16(at + 4)?);
            SourceSubtable::Cursive(
                glyphs
                    .into_iter()
                    .take(count)
                    .enumerate()
                    .map(|(position, glyph)| {
                        let record = at + 6 + position * 4;
                        let entry = r.offset(at, record)?.map(|a| r.anchor(a)).transpose()?;
                        let exit = r.offset(at, record + 2)?.map(|a| r.anchor(a)).transpose()?;
                        Ok((glyph, entry, exit))
                    })
                    .collect::<Result<_>>()?,
            )
        }
        (4..=6, 1) => {
            let mark_glyphs = coverage(2)?;
            let base_glyphs = coverage(4)?;
            let classes = r.u16(at + 6)?;
            let mark_array = r.required(at, at + 8)?;
            let marks = mark_glyphs
                .into_iter()
                .take(usize::from(r.u16(mark_array)?))
                .enumerate()
                .map(|(position, glyph)| {
                    let record = mark_array + 2 + position * 4;
                    let class = r.u16(record)?;
                    if class >= classes {
                        return Err(r.malformed());
                    }
                    Ok((glyph, class, r.anchor(r.required(mark_array, record + 2)?)?))
                })
                .collect::<Result<_>>()?;
            let array = r.required(at, at + 10)?;
            let anchors = |table: usize, row: usize| -> Result<Vec<Option<Point>>> {
                (0..usize::from(classes))
                    .map(|class| {
                        r.offset(table, table + 2 + (row * usize::from(classes) + class) * 2)?
                            .map(|a| r.anchor(a))
                            .transpose()
                    })
                    .collect()
            };
            if kind == 5 {
                let ligatures = base_glyphs
                    .into_iter()
                    .take(usize::from(r.u16(array)?))
                    .enumerate()
                    .map(|(position, glyph)| {
                        let attach = r.required(array, array + 2 + position * 2)?;
                        let components = (0..usize::from(r.u16(attach)?))
                            .map(|component| anchors(attach, component))
                            .collect::<Result<_>>()?;
                        Ok((glyph, components))
                    })
                    .collect::<Result<_>>()?;
                SourceSubtable::MarkLigature {
                    marks,
                    ligatures,
                    classes,
                }
            } else {
                let bases = base_glyphs
                    .into_iter()
                    .take(usize::from(r.u16(array)?))
                    .enumerate()
                    .map(|(row, glyph)| Ok((glyph, anchors(array, row)?)))
                    .collect::<Result<_>>()?;
                SourceSubtable::MarkBase {
                    marks,
                    bases,
                    classes,
                }
            }
        }
        (7, 1..=3) => SourceSubtable::Context(read_context(r, at, format)?),
        (8, 1..=3) => SourceSubtable::Context(read_chain(r, at, format)?),
        _ => {
            return Err(unsupported(format!(
                "GPOS lookup {index} has subtable format {format} of lookup type {kind}, which composite fonts do not carry."
            )));
        }
    })
}

/// The glyphs of each class of a class definition, and of every nonzero
/// class together.
struct Classes {
    members: BTreeMap<u16, BTreeSet<u16>>,
    assigned: BTreeSet<u16>,
}

impl Classes {
    fn new(classes: BTreeMap<u16, u16>) -> Self {
        let mut members: BTreeMap<u16, BTreeSet<u16>> = BTreeMap::new();
        for (glyph, class) in classes {
            members.entry(class).or_default().insert(glyph);
        }
        let assigned = members.values().flatten().copied().collect();
        Self { members, assigned }
    }

    fn of(&self, class: u16) -> Members {
        if class == 0 {
            Members::Except(self.assigned.clone())
        } else {
            Members::Only(self.members.get(&class).cloned().unwrap_or_default())
        }
    }

    fn first(&self, coverage: &BTreeSet<u16>, class: u16) -> Members {
        Members::Only(match self.of(class) {
            Members::Only(glyphs) => glyphs.intersection(coverage).copied().collect(),
            Members::Except(glyphs) => coverage.difference(&glyphs).copied().collect(),
        })
    }
}

fn glyph_list(r: &Reader<'_>, at: usize, count: usize) -> Result<Vec<Members>> {
    (0..count)
        .map(|index| Ok(Members::Only(BTreeSet::from([r.u16(at + index * 2)?]))))
        .collect()
}

fn lookup_records(r: &Reader<'_>, at: usize, count: usize) -> Result<Vec<(u16, u16)>> {
    (0..count)
        .map(|index| Ok((r.u16(at + index * 4)?, r.u16(at + index * 4 + 2)?)))
        .collect()
}

fn read_context(r: &Reader<'_>, at: usize, format: u16) -> Result<Vec<SourceRule>> {
    let mut rules = Vec::new();
    let rule = |backtrack, input, lookahead, records| SourceRule {
        backtrack,
        input,
        lookahead,
        records,
    };
    match format {
        1 => {
            let coverage = r.coverage(r.required(at, at + 2)?)?;
            for (position, first) in coverage
                .into_iter()
                .take(usize::from(r.u16(at + 4)?))
                .enumerate()
            {
                let Some(set) = r.offset(at, at + 6 + position * 2)? else {
                    continue;
                };
                for index in 0..usize::from(r.u16(set)?) {
                    let table = r.required(set, set + 2 + index * 2)?;
                    let glyphs = usize::from(r.u16(table)?).max(1);
                    let lookups = usize::from(r.u16(table + 2)?);
                    let mut input = vec![Members::Only(BTreeSet::from([first]))];
                    input.extend(glyph_list(r, table + 4, glyphs - 1)?);
                    let records = lookup_records(r, table + 4 + (glyphs - 1) * 2, lookups)?;
                    rules.push(rule(Vec::new(), input, Vec::new(), records));
                }
            }
        }
        2 => {
            let coverage: BTreeSet<u16> =
                r.coverage(r.required(at, at + 2)?)?.into_iter().collect();
            let classes = Classes::new(r.class_def(r.offset(at, at + 4)?)?);
            for class in 0..r.u16(at + 6)? {
                let Some(set) = r.offset(at, at + 8 + usize::from(class) * 2)? else {
                    continue;
                };
                for index in 0..usize::from(r.u16(set)?) {
                    let table = r.required(set, set + 2 + index * 2)?;
                    let glyphs = usize::from(r.u16(table)?).max(1);
                    let lookups = usize::from(r.u16(table + 2)?);
                    let mut input = vec![classes.first(&coverage, class)];
                    for position in 0..glyphs - 1 {
                        input.push(classes.of(r.u16(table + 4 + position * 2)?));
                    }
                    let records = lookup_records(r, table + 4 + (glyphs - 1) * 2, lookups)?;
                    rules.push(rule(Vec::new(), input, Vec::new(), records));
                }
            }
        }
        _ => {
            let glyphs = usize::from(r.u16(at + 2)?);
            let lookups = usize::from(r.u16(at + 4)?);
            let input = (0..glyphs)
                .map(|index| {
                    Ok(Members::Only(
                        r.coverage(r.required(at, at + 6 + index * 2)?)?
                            .into_iter()
                            .collect(),
                    ))
                })
                .collect::<Result<_>>()?;
            let records = lookup_records(r, at + 6 + glyphs * 2, lookups)?;
            rules.push(rule(Vec::new(), input, Vec::new(), records));
        }
    }
    Ok(rules)
}

fn read_chain(r: &Reader<'_>, at: usize, format: u16) -> Result<Vec<SourceRule>> {
    let mut rules = Vec::new();
    match format {
        1 | 2 => {
            let coverage = r.coverage(r.required(at, at + 2)?)?;
            let classes = if format == 2 {
                Some([
                    Classes::new(r.class_def(r.offset(at, at + 4)?)?),
                    Classes::new(r.class_def(r.offset(at, at + 6)?)?),
                    Classes::new(r.class_def(r.offset(at, at + 8)?)?),
                ])
            } else {
                None
            };
            let (count_field, sets_field) = if format == 2 { (10, 12) } else { (4, 6) };
            let covered: BTreeSet<u16> = coverage.iter().copied().collect();
            for position in 0..usize::from(r.u16(at + count_field)?) {
                let Some(set) = r.offset(at, at + sets_field + position * 2)? else {
                    continue;
                };
                let first = match &classes {
                    Some([_, input, _]) => input.first(&covered, position as u16),
                    None => match coverage.get(position) {
                        Some(glyph) => Members::Only(BTreeSet::from([*glyph])),
                        None => continue,
                    },
                };
                let read = |cursor: usize, which: usize, count: usize| -> Result<Vec<Members>> {
                    match &classes {
                        Some(classes) => (0..count)
                            .map(|index| Ok(classes[which].of(r.u16(cursor + index * 2)?)))
                            .collect(),
                        None => glyph_list(r, cursor, count),
                    }
                };
                for index in 0..usize::from(r.u16(set)?) {
                    let table = r.required(set, set + 2 + index * 2)?;
                    let backtrack_count = usize::from(r.u16(table)?);
                    let backtrack = read(table + 2, 0, backtrack_count)?;
                    let mut cursor = table + 2 + backtrack_count * 2;
                    let input_count = usize::from(r.u16(cursor)?).max(1);
                    let mut input = vec![first.clone()];
                    input.extend(read(cursor + 2, 1, input_count - 1)?);
                    cursor += 2 + (input_count - 1) * 2;
                    let lookahead_count = usize::from(r.u16(cursor)?);
                    let lookahead = read(cursor + 2, 2, lookahead_count)?;
                    cursor += 2 + lookahead_count * 2;
                    let records = lookup_records(r, cursor + 2, usize::from(r.u16(cursor)?))?;
                    rules.push(SourceRule {
                        backtrack,
                        input,
                        lookahead,
                        records,
                    });
                }
            }
        }
        _ => {
            let mut cursor = at + 2;
            let mut groups = Vec::new();
            for _ in 0..3 {
                let count = usize::from(r.u16(cursor)?);
                groups.push(
                    (0..count)
                        .map(|index| {
                            Ok(Members::Only(
                                r.coverage(r.required(at, cursor + 2 + index * 2)?)?
                                    .into_iter()
                                    .collect(),
                            ))
                        })
                        .collect::<Result<Vec<_>>>()?,
                );
                cursor += 2 + count * 2;
            }
            let records = lookup_records(r, cursor + 2, usize::from(r.u16(cursor)?))?;
            let lookahead = groups.pop().unwrap();
            let input = groups.pop().unwrap();
            let backtrack = groups.pop().unwrap();
            rules.push(SourceRule {
                backtrack,
                input,
                lookahead,
                records,
            });
        }
    }
    Ok(rules)
}

/// Reads a `GSUB` subtable of lookup type 1 to 6 or 8.
fn read_substitution(r: &Reader<'_>, kind: u16, at: usize, index: usize) -> Result<SourceSubtable> {
    let format = r.u16(at)?;
    let coverage = |field: usize| r.coverage(r.required(at, at + field)?);
    let glyphs = |at: usize| -> Result<Vec<u16>> {
        (0..usize::from(r.u16(at)?))
            .map(|position| r.u16(at + 2 + position * 2))
            .collect()
    };
    let sets = |count_field: usize| -> Result<Vec<(u16, Vec<u16>)>> {
        coverage(2)?
            .into_iter()
            .take(usize::from(r.u16(at + count_field)?))
            .enumerate()
            .map(|(position, glyph)| {
                let set = r.required(at, at + count_field + 2 + position * 2)?;
                Ok((glyph, glyphs(set)?))
            })
            .collect()
    };
    Ok(match (kind, format) {
        (1, 1) => {
            let delta = r.i16(at + 4)?;
            SourceSubtable::Substitute(
                coverage(2)?
                    .into_iter()
                    .map(|glyph| (glyph, glyph.wrapping_add_signed(delta)))
                    .collect(),
            )
        }
        (1, 2) => {
            let substitutes = glyphs(at + 4)?;
            let covered = coverage(2)?;
            if covered.len() != substitutes.len() {
                return Err(r.malformed());
            }
            SourceSubtable::Substitute(covered.into_iter().zip(substitutes).collect())
        }
        (2 | 3, 1) => SourceSubtable::Sequences(sets(4)?),
        (4, 1) => SourceSubtable::Ligatures(
            coverage(2)?
                .into_iter()
                .take(usize::from(r.u16(at + 4)?))
                .enumerate()
                .map(|(position, first)| {
                    let set = r.required(at, at + 6 + position * 2)?;
                    let ligatures = (0..usize::from(r.u16(set)?))
                        .map(|entry| {
                            let ligature = r.required(set, set + 2 + entry * 2)?;
                            let components = usize::from(r.u16(ligature + 2)?).max(1);
                            let rest = (1..components)
                                .map(|component| r.u16(ligature + 2 + component * 2))
                                .collect::<Result<Vec<u16>>>()?;
                            Ok((rest, r.u16(ligature)?))
                        })
                        .collect::<Result<_>>()?;
                    Ok((first, ligatures))
                })
                .collect::<Result<_>>()?,
        ),
        (5, 1..=3) => SourceSubtable::Context(read_context(r, at, format)?),
        (6, 1..=3) => SourceSubtable::Context(read_chain(r, at, format)?),
        (8, 1) => {
            let mut cursor = at + 4;
            let mut groups = Vec::new();
            for _ in 0..2 {
                let count = usize::from(r.u16(cursor)?);
                groups.push(
                    (0..count)
                        .map(|position| {
                            Ok(r.coverage(r.required(at, cursor + 2 + position * 2)?)?
                                .into_iter()
                                .collect())
                        })
                        .collect::<Result<Vec<BTreeSet<u16>>>>()?,
                );
                cursor += 2 + count * 2;
            }
            let substitutes = glyphs(cursor)?;
            let covered = coverage(2)?;
            if covered.len() != substitutes.len() {
                return Err(r.malformed());
            }
            let lookahead = groups.pop().unwrap();
            let backtrack = groups.pop().unwrap();
            SourceSubtable::Reverse {
                backtrack,
                lookahead,
                rules: covered.into_iter().zip(substitutes).collect(),
            }
        }
        _ => {
            return Err(unsupported(format!(
                "GSUB lookup {index} has subtable format {format} of lookup type {kind}, which composite fonts do not carry."
            )));
        }
    })
}

#[derive(Clone, Copy, Debug)]
enum Caret {
    Coordinate(i16),
    Point(u16),
}

#[derive(Debug, Default)]
struct SourceGdef {
    classes: Option<BTreeMap<u16, u16>>,
    mark_attach: BTreeMap<u16, u16>,
    mark_sets: Vec<BTreeSet<u16>>,
    carets: BTreeMap<u16, Vec<Caret>>,
}

fn read_gdef(font: &FontRef<'_>) -> Result<Option<SourceGdef>> {
    let Some(r) = Reader::of(font, b"GDEF", "GDEF") else {
        return Ok(None);
    };
    let (major, minor) = (r.u16(0)?, r.u16(2)?);
    if major != 1 || minor > 3 {
        return Err(unsupported(format!(
            "GDEF version {major}.{minor} is not supported."
        )));
    }
    if minor >= 3 && r.u32(14)? != 0 {
        return Err(unsupported(
            "GDEF has an ItemVariationStore; variable fonts are out of scope.",
        ));
    }
    let classes = r
        .offset(0, 4)?
        .map(|at| r.class_def(Some(at)))
        .transpose()?;
    let mark_attach = r.class_def(r.offset(0, 10)?)?;
    let mut mark_sets = Vec::new();
    if minor >= 2
        && let Some(at) = r.offset(0, 12)?
    {
        if r.u16(at)? != 1 {
            return Err(r.malformed());
        }
        for index in 0..usize::from(r.u16(at + 2)?) {
            let offset = r.u32(at + 4 + index * 4)? as usize;
            mark_sets.push(if offset == 0 {
                BTreeSet::new()
            } else {
                r.coverage(at + offset)?.into_iter().collect()
            });
        }
    }
    let mut carets = BTreeMap::new();
    if let Some(at) = r.offset(0, 8)? {
        let glyphs = r.coverage(r.required(at, at)?)?;
        for (position, glyph) in glyphs
            .into_iter()
            .take(usize::from(r.u16(at + 2)?))
            .enumerate()
        {
            let table = r.required(at, at + 4 + position * 2)?;
            let values = (0..usize::from(r.u16(table)?))
                .map(|index| {
                    let caret = r.required(table, table + 2 + index * 2)?;
                    match r.u16(caret)? {
                        1 => Ok(Caret::Coordinate(r.i16(caret + 2)?)),
                        2 => Ok(Caret::Point(r.u16(caret + 2)?)),
                        3 => {
                            r.device(r.offset(caret, caret + 4)?)?;
                            Ok(Caret::Coordinate(r.i16(caret + 2)?))
                        }
                        format => Err(unsupported(format!(
                            "GDEF has caret value format {format}."
                        ))),
                    }
                })
                .collect::<Result<_>>()?;
            carets.entry(glyph).or_insert(values);
        }
    }
    Ok(Some(SourceGdef {
        classes,
        mark_attach,
        mark_sets,
        carets,
    }))
}

// ---------------------------------------------------------------------------
// Checks

const ALTERNATE_ADVANCES: [[u8; 4]; 4] = [*b"palt", *b"vpal", *b"halt", *b"vhal"];

/// The lookups of the alternate advance features. Each must be a single
/// adjustment that no other feature and no contextual rule uses.
fn alternate_lookups(gpos: &SourceLayout) -> Result<BTreeSet<usize>> {
    let mut alternates = BTreeMap::<usize, [u8; 4]>::new();
    let mut others = BTreeSet::new();
    for (tag, indices) in &gpos.features {
        for index in indices {
            if ALTERNATE_ADVANCES.contains(tag) {
                alternates.insert(usize::from(*index), *tag);
            } else {
                others.insert(usize::from(*index));
            }
        }
    }
    for lookup in &gpos.lookups {
        for subtable in &lookup.subtables {
            if let SourceSubtable::Context(rules) = subtable {
                others.extend(
                    rules
                        .iter()
                        .flat_map(|rule| &rule.records)
                        .map(|(_, called)| usize::from(*called)),
                );
            }
        }
    }
    for (&index, tag) in &alternates {
        let tag = tag_text(tag);
        if gpos.lookups[index].kind != 1 {
            return Err(unsupported(format!(
                "GPOS feature {tag} uses lookup {index}, which is not a single adjustment."
            )));
        }
        if others.contains(&index) {
            return Err(unsupported(format!(
                "GPOS feature {tag} uses lookup {index}, which another feature or a contextual rule also uses."
            )));
        }
    }
    Ok(alternates.into_keys().collect())
}

/// Pairs of the old and new tags of one script.
const SCRIPT_PAIRS: [([u8; 4], [u8; 4]); 10] = [
    (*b"beng", *b"bng2"),
    (*b"deva", *b"dev2"),
    (*b"gujr", *b"gjr2"),
    (*b"guru", *b"gur2"),
    (*b"knda", *b"knd2"),
    (*b"mlym", *b"mlm2"),
    (*b"mymr", *b"mym2"),
    (*b"orya", *b"ory2"),
    (*b"taml", *b"tml2"),
    (*b"telu", *b"tel2"),
];

fn check_script_tags(positions: &BTreeMap<&str, Option<SourceLayout>>, table: Table) -> Result<()> {
    let users = |tag: &[u8; 4]| -> BTreeSet<&str> {
        positions
            .iter()
            .filter(|(_, gpos)| gpos.as_ref().is_some_and(|g| g.scripts.contains_key(tag)))
            .map(|(id, _)| *id)
            .collect()
    };
    for (old, new) in SCRIPT_PAIRS {
        let (olds, news) = (users(&old), users(&new));
        if olds.iter().any(|a| news.iter().any(|b| a != b)) {
            return Err(unsupported(format!(
                "Faces {} use the {}script tag {} and faces {} use {}; a composite font cannot select both like each face.",
                olds.into_iter().collect::<Vec<_>>().join(", "),
                match table {
                    Table::Gpos => "",
                    Table::Gsub => "GSUB ",
                },
                tag_text(&old),
                news.into_iter().collect::<Vec<_>>().join(", "),
                tag_text(&new)
            )));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Mark classes and sets

/// The output mark attachment class of each region and source class.
struct MarkClasses(BTreeMap<(usize, u16), u16>);

impl MarkClasses {
    fn new(
        regions: &[Region<'_>],
        layouts: &[&BTreeMap<&str, Option<SourceLayout>>],
        definitions: &BTreeMap<&str, Option<SourceGdef>>,
    ) -> Result<Self> {
        let mut map = BTreeMap::new();
        for (index, region) in regions.iter().enumerate() {
            let mut classes: BTreeSet<u16> = definitions[region.font_id]
                .iter()
                .flat_map(|gdef| gdef.mark_attach.values().copied())
                .collect();
            classes.extend(
                face_lookups(layouts, region.font_id)
                    .map(|lookup| lookup.flag >> 8)
                    .filter(|class| *class != 0),
            );
            for class in classes {
                let next = map.len() + 1;
                if next > 255 {
                    return Err(unsupported(
                        "The output needs more than 255 mark attachment classes.",
                    ));
                }
                map.insert((index, class), next as u16);
            }
        }
        Ok(Self(map))
    }
}

/// The `GPOS` and `GSUB` lookups of a face.
fn face_lookups<'l>(
    layouts: &[&'l BTreeMap<&str, Option<SourceLayout>>],
    font_id: &str,
) -> impl Iterator<Item = &'l SourceLookup> {
    layouts
        .iter()
        .filter_map(move |layouts| layouts.get(font_id).and_then(Option::as_ref))
        .flat_map(|layout| &layout.lookups)
}

/// The number of mark glyph sets a region contributes: those of its face,
/// and empty ones up to the highest set that a lookup uses.
fn set_count(
    layouts: &[&BTreeMap<&str, Option<SourceLayout>>],
    font_id: &str,
    gdef: Option<&SourceGdef>,
) -> usize {
    let defined = gdef.map_or(0, |gdef| gdef.mark_sets.len());
    let used = face_lookups(layouts, font_id)
        .filter_map(|lookup| lookup.mark_set)
        .map(|set| usize::from(set) + 1)
        .max()
        .unwrap_or(0);
    defined.max(used)
}

// ---------------------------------------------------------------------------
// Projection

type Anchor = (i16, i16);

#[derive(Clone, Debug)]
struct OutRule {
    backtrack: Vec<BTreeSet<u16>>,
    input: Vec<BTreeSet<u16>>,
    lookahead: Vec<BTreeSet<u16>>,
    records: Vec<(u16, u16)>,
}

type OutPair = (u16, [i16; 4], [i16; 4]);

#[derive(Clone, Debug)]
enum OutSubtable {
    Single {
        format: u16,
        rules: Vec<(u16, [i16; 4])>,
    },
    PairGlyphs {
        formats: (u16, u16),
        sets: Vec<(u16, Vec<OutPair>)>,
    },
    PairClasses {
        formats: (u16, u16),
        coverage: Vec<u16>,
        class1: BTreeMap<u16, u16>,
        class2: BTreeMap<u16, u16>,
        records: Vec<Vec<([i16; 4], [i16; 4])>>,
    },
    Cursive(Vec<(u16, Option<Anchor>, Option<Anchor>)>),
    MarkBase {
        marks: Vec<(u16, u16, Anchor)>,
        bases: Vec<(u16, Vec<Option<Anchor>>)>,
        classes: u16,
    },
    MarkLigature {
        marks: Vec<(u16, u16, Anchor)>,
        ligatures: Vec<(u16, Vec<Vec<Option<Anchor>>>)>,
        classes: u16,
    },
    Chain(OutRule),
}

#[derive(Clone, Debug)]
struct OutLookup {
    kind: u16,
    flag: u16,
    mark_set: Option<u16>,
    subtables: Vec<OutSubtable>,
}

fn round(value: f64) -> Result<i16> {
    let rounded = value.round();
    if !(f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&rounded) {
        return Err(unsupported(
            "A converted GPOS, GDEF or BASE value exceeds the 16-bit range.",
        ));
    }
    Ok(rounded as i16)
}

/// The lookup flag and mark glyph set of a lookup of a region, with the
/// output mark attachment classes and mark glyph sets.
fn remap_flag(
    lookup: &SourceLookup,
    region: usize,
    first_set: usize,
    classes: &MarkClasses,
    with_gdef: bool,
) -> Result<(u16, Option<u16>)> {
    let mut flag = lookup.flag;
    let mut mark_set = lookup.mark_set;
    if with_gdef {
        let class = flag >> 8;
        flag &= 0x00FF;
        if class != 0 {
            flag |= classes.0[&(region, class)] << 8;
        }
        mark_set = mark_set
            .map(|set| {
                u16::try_from(first_set + usize::from(set))
                    .map_err(|_| unsupported("The output has too many mark glyph sets."))
            })
            .transpose()?;
    }
    Ok((flag, mark_set))
}

struct Context<'c, 'a> {
    index: usize,
    region: &'c Region<'a>,
    members: &'c BTreeMap<u16, Vec<usize>>,
    glyphs: &'c [LayoutGlyph],
    measure: &'c Measure<'c>,
    first_lookup: usize,
    first_set: usize,
    classes: &'c MarkClasses,
    with_gdef: bool,
}

impl Context<'_, '_> {
    /// The output glyphs of the region made from `source`.
    fn copies(&self, source: u16) -> impl Iterator<Item = &LayoutGlyph> + '_ {
        self.members
            .get(&source)
            .into_iter()
            .flatten()
            .map(|index| &self.glyphs[*index])
    }

    fn members(&self, members: &Members) -> BTreeSet<u16> {
        match members {
            Members::Only(sources) => sources
                .iter()
                .flat_map(|source| self.copies(*source))
                .map(|glyph| glyph.output)
                .collect(),
            Members::Except(sources) => self
                .members
                .iter()
                .filter(|(source, _)| !sources.contains(source))
                .flat_map(|(_, indices)| indices.iter().map(|index| self.glyphs[*index].output))
                .collect(),
        }
    }

    fn scaled(&self, value: &Value) -> Result<[i16; 4]> {
        let [xp, yp, xa, ya] = value.values.map(f64::from);
        let (sx, sy) = (self.region.x_scale, self.region.y_scale);
        Ok([
            round(xp * sx)?,
            round(yp * sy)?,
            round(xa * sx)?,
            round(ya * sy)?,
        ])
    }

    /// The values that map the advance box of the source glyph with the
    /// glyph transform (ADR 0034, alternate advances).
    fn boxed(&self, value: &Value, glyph: &LayoutGlyph) -> Result<[i16; 4]> {
        let metrics = (self.measure.advance_box)(glyph)?;
        let [p, q, a, b] = value.values.map(f64::from);
        let t = glyph.transform;
        let x_placement = t.x_scale * p - t.x_offset;
        let x_advance = t.x_scale * (metrics.advance + a) - metrics.output_advance;
        let y_placement =
            metrics.output_vertical_origin - t.y_scale * (metrics.vertical_origin - q) - t.y_offset;
        let y_advance =
            t.y_scale * (metrics.vertical_advance + b) - metrics.output_vertical_advance;
        Ok([
            round(x_placement)?,
            round(y_placement)?,
            round(x_advance)?,
            round(y_advance)?,
        ])
    }

    fn anchor(&self, point: Point, glyph: &LayoutGlyph) -> Result<Anchor> {
        let (x, y) = glyph
            .transform
            .point(f64::from(point.0), f64::from(point.1));
        Ok((round(x)?, round(y)?))
    }

    fn project(&self, lookup: &SourceLookup, alternate: bool) -> Result<OutLookup> {
        let (flag, mark_set) = remap_flag(
            lookup,
            self.index,
            self.first_set,
            self.classes,
            self.with_gdef,
        )?;
        let mut subtables = Vec::new();
        for subtable in &lookup.subtables {
            subtables.extend(self.subtable(subtable, alternate)?);
        }
        Ok(OutLookup {
            kind: if lookup.kind == 7 { 8 } else { lookup.kind },
            flag,
            mark_set,
            subtables,
        })
    }

    fn subtable(&self, subtable: &SourceSubtable, alternate: bool) -> Result<Vec<OutSubtable>> {
        let anchors =
            |points: &[Option<Point>], glyph: &LayoutGlyph| -> Result<Vec<Option<Anchor>>> {
                points
                    .iter()
                    .map(|point| point.map(|p| self.anchor(p, glyph)).transpose())
                    .collect()
            };
        Ok(match subtable {
            SourceSubtable::Single(rules) => {
                let format = rules.first().map_or(0, |(_, value)| value.format);
                let format = if alternate {
                    let mut format = 0;
                    if rules.iter().any(|(_, v)| v.format & 0x5 != 0) {
                        format |= 0x5;
                    }
                    if rules.iter().any(|(_, v)| v.format & 0xA != 0) {
                        format |= 0xA;
                    }
                    format
                } else {
                    format
                };
                let mut out = BTreeMap::new();
                for (source, value) in rules {
                    for glyph in self.copies(*source) {
                        let values = if alternate {
                            self.boxed(value, glyph)?
                        } else {
                            self.scaled(value)?
                        };
                        out.entry(glyph.output).or_insert(values);
                    }
                }
                if out.is_empty() {
                    return Ok(Vec::new());
                }
                vec![OutSubtable::Single {
                    format,
                    rules: out.into_iter().collect(),
                }]
            }
            SourceSubtable::PairGlyphs { formats, sets } => {
                let mut out = BTreeMap::new();
                for (first, pairs) in sets {
                    let mut seconds = BTreeMap::new();
                    for (second, one, two) in pairs {
                        let (one, two) = (self.scaled(one)?, self.scaled(two)?);
                        for glyph in self.copies(*second) {
                            seconds.entry(glyph.output).or_insert((one, two));
                        }
                    }
                    if seconds.is_empty() {
                        continue;
                    }
                    let list: Vec<OutPair> = seconds
                        .into_iter()
                        .map(|(second, (one, two))| (second, one, two))
                        .collect();
                    for glyph in self.copies(*first) {
                        out.entry(glyph.output).or_insert_with(|| list.clone());
                    }
                }
                if out.is_empty() {
                    return Ok(Vec::new());
                }
                vec![OutSubtable::PairGlyphs {
                    formats: (formats.0 & 0x0F, formats.1 & 0x0F),
                    sets: out.into_iter().collect(),
                }]
            }
            SourceSubtable::PairClasses {
                formats,
                coverage,
                class1,
                class2,
                counts,
                records,
            } => {
                // Coverage glyphs whose first class is in range.
                let mut firsts = BTreeMap::new();
                for source in coverage {
                    let class = class1.get(source).copied().unwrap_or(0);
                    if class < counts.0 {
                        for glyph in self.copies(*source) {
                            firsts.entry(glyph.output).or_insert(class);
                        }
                    }
                }
                if firsts.is_empty() {
                    return Ok(Vec::new());
                }
                let used1: BTreeSet<u16> = firsts
                    .values()
                    .copied()
                    .filter(|class| *class != 0)
                    .collect();
                let rows: Vec<u16> = std::iter::once(0).chain(used1.iter().copied()).collect();
                let renumber1: BTreeMap<u16, u16> = used1.iter().copied().zip(1..).collect();
                // Second glyphs; the source class 0 becomes its own class, so
                // that glyphs of other regions get zero values.
                let mut seconds = BTreeMap::new();
                for (source, indices) in self.members {
                    let class = class2.get(source).copied().unwrap_or(0);
                    if class < counts.1 {
                        for index in indices {
                            seconds.insert(self.glyphs[*index].output, class);
                        }
                    }
                }
                let used2: BTreeSet<u16> = seconds.values().copied().collect();
                let renumber2: BTreeMap<u16, u16> = used2.iter().copied().zip(1..).collect();
                let zero = ([0; 4], [0; 4]);
                let records = rows
                    .iter()
                    .map(|row| {
                        std::iter::once(Ok(zero))
                            .chain(used2.iter().map(|column| {
                                let (one, two) = &records[usize::from(*row)][usize::from(*column)];
                                Ok((self.scaled(one)?, self.scaled(two)?))
                            }))
                            .collect::<Result<Vec<_>>>()
                    })
                    .collect::<Result<_>>()?;
                vec![OutSubtable::PairClasses {
                    formats: (formats.0 & 0x0F, formats.1 & 0x0F),
                    coverage: firsts.keys().copied().collect(),
                    class1: firsts
                        .into_iter()
                        .filter(|(_, class)| *class != 0)
                        .map(|(glyph, class)| (glyph, renumber1[&class]))
                        .collect(),
                    class2: seconds
                        .into_iter()
                        .map(|(glyph, class)| (glyph, renumber2[&class]))
                        .collect(),
                    records,
                }]
            }
            SourceSubtable::Cursive(records) => {
                let mut out = BTreeMap::new();
                for (source, entry, exit) in records {
                    for glyph in self.copies(*source) {
                        let entry = entry.map(|p| self.anchor(p, glyph)).transpose()?;
                        let exit = exit.map(|p| self.anchor(p, glyph)).transpose()?;
                        out.entry(glyph.output).or_insert((entry, exit));
                    }
                }
                if out.is_empty() {
                    return Ok(Vec::new());
                }
                vec![OutSubtable::Cursive(
                    out.into_iter()
                        .map(|(glyph, (entry, exit))| (glyph, entry, exit))
                        .collect(),
                )]
            }
            SourceSubtable::MarkBase {
                marks,
                bases,
                classes,
            } => {
                let marks = self.marks(marks)?;
                let mut out = BTreeMap::new();
                for (source, points) in bases {
                    for glyph in self.copies(*source) {
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            out.entry(glyph.output)
                        {
                            entry.insert(anchors(points, glyph)?);
                        }
                    }
                }
                if marks.is_empty() || out.is_empty() {
                    return Ok(Vec::new());
                }
                vec![OutSubtable::MarkBase {
                    marks,
                    bases: out.into_iter().collect(),
                    classes: *classes,
                }]
            }
            SourceSubtable::MarkLigature {
                marks,
                ligatures,
                classes,
            } => {
                let marks = self.marks(marks)?;
                let mut out = BTreeMap::new();
                for (source, components) in ligatures {
                    for glyph in self.copies(*source) {
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            out.entry(glyph.output)
                        {
                            entry.insert(
                                components
                                    .iter()
                                    .map(|points| anchors(points, glyph))
                                    .collect::<Result<_>>()?,
                            );
                        }
                    }
                }
                if marks.is_empty() || out.is_empty() {
                    return Ok(Vec::new());
                }
                vec![OutSubtable::MarkLigature {
                    marks,
                    ligatures: out.into_iter().collect(),
                    classes: *classes,
                }]
            }
            SourceSubtable::Context(rules) => rules
                .iter()
                .filter_map(|rule| {
                    let positions = |members: &[Members]| -> Option<Vec<BTreeSet<u16>>> {
                        members
                            .iter()
                            .map(|members| {
                                let glyphs = self.members(members);
                                (!glyphs.is_empty()).then_some(glyphs)
                            })
                            .collect()
                    };
                    Some((
                        positions(&rule.backtrack)?,
                        positions(&rule.input)?,
                        positions(&rule.lookahead)?,
                        &rule.records,
                    ))
                })
                .map(|(backtrack, input, lookahead, records)| {
                    Ok(OutSubtable::Chain(OutRule {
                        backtrack,
                        input,
                        lookahead,
                        records: records
                            .iter()
                            .map(|(sequence, called)| {
                                u16::try_from(self.first_lookup + usize::from(*called))
                                    .map(|called| (*sequence, called))
                                    .map_err(|_| {
                                        unsupported("The output has too many GPOS lookups.")
                                    })
                            })
                            .collect::<Result<_>>()?,
                    }))
                })
                .collect::<Result<_>>()?,
            // GPOS has no substitutions.
            SourceSubtable::Substitute(_)
            | SourceSubtable::Sequences(_)
            | SourceSubtable::Ligatures(_)
            | SourceSubtable::Reverse { .. } => Vec::new(),
        })
    }

    fn marks(&self, marks: &[(u16, u16, Point)]) -> Result<Vec<(u16, u16, Anchor)>> {
        let mut out = BTreeMap::new();
        for (source, class, point) in marks {
            for glyph in self.copies(*source) {
                if let std::collections::btree_map::Entry::Vacant(entry) = out.entry(glyph.output) {
                    entry.insert((*class, self.anchor(*point, glyph)?));
                }
            }
        }
        Ok(out
            .into_iter()
            .map(|(glyph, (class, anchor))| (glyph, class, anchor))
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Scripts, language systems and features

type FeatureRecord = ([u8; 4], Vec<u16>);

#[derive(Default)]
struct OutLangSys {
    required: Option<FeatureRecord>,
    features: BTreeMap<[u8; 4], BTreeSet<u16>>,
}

/// Each output script: the default language system and the others.
type Selection = BTreeMap<[u8; 4], (OutLangSys, BTreeMap<[u8; 4], OutLangSys>)>;

fn select_script(gpos: &SourceLayout, tag: [u8; 4]) -> Option<&Script> {
    [tag, *b"DFLT", *b"dflt", *b"latn"]
        .iter()
        .find_map(|tag| gpos.scripts.get(tag))
}

fn select_lang(script: &Script, language: Option<[u8; 4]>) -> Option<&LangSys> {
    language
        .and_then(|tag| script.languages.get(&tag))
        .or_else(|| script.languages.get(b"dflt"))
        .or(script.default.as_ref())
}

fn select(
    regions: &[Region<'_>],
    positions: &BTreeMap<&str, Option<SourceLayout>>,
    first_lookup: &[usize],
    table: Table,
) -> Result<Selection> {
    let mut tags: BTreeSet<[u8; 4]> = positions
        .values()
        .flatten()
        .flat_map(|gpos| gpos.scripts.keys().copied())
        .collect();
    tags.insert(*b"DFLT");
    let mut selection = Selection::new();
    for tag in tags {
        let languages: BTreeSet<[u8; 4]> = positions
            .values()
            .flatten()
            .filter_map(|gpos| select_script(gpos, tag))
            .flat_map(|script| script.languages.keys().copied())
            .collect();
        let build = |language: Option<[u8; 4]>| -> Result<OutLangSys> {
            let mut out = OutLangSys::default();
            let mut required_from = None;
            for (index, region) in regions.iter().enumerate() {
                let Some(gpos) = &positions[region.font_id] else {
                    continue;
                };
                let Some(lang) = select_script(gpos, tag).and_then(|s| select_lang(s, language))
                else {
                    continue;
                };
                let lookups = |feature: u16| -> Result<FeatureRecord> {
                    let (tag, indices) = &gpos.features[usize::from(feature)];
                    Ok((
                        *tag,
                        indices
                            .iter()
                            .map(|lookup| {
                                u16::try_from(first_lookup[index] + usize::from(*lookup)).map_err(
                                    |_| {
                                        unsupported(format!(
                                            "The output has too many {} lookups.",
                                            table.name()
                                        ))
                                    },
                                )
                            })
                            .collect::<Result<_>>()?,
                    ))
                };
                if let Some(required) = lang.required {
                    if let Some(previous) = required_from {
                        let previous: &Region<'_> = &regions[previous];
                        return Err(unsupported(format!(
                            "Faces {} and {} both have a required feature in script {} and language {}; a language system has only one required feature.",
                            previous.font_id,
                            region.font_id,
                            tag_text(&tag),
                            language.map_or("default".to_owned(), |l| tag_text(&l))
                        )));
                    }
                    required_from = Some(index);
                    out.required = Some(lookups(required)?);
                }
                // The shaper uses the first feature of each tag.
                let mut seen = BTreeSet::new();
                for feature in &lang.features {
                    let (feature_tag, indices) = lookups(*feature)?;
                    if seen.insert(feature_tag) {
                        out.features.entry(feature_tag).or_default().extend(indices);
                    }
                }
            }
            Ok(out)
        };
        let default = build(None)?;
        let others = languages
            .into_iter()
            .map(|language| Ok((language, build(Some(language))?)))
            .collect::<Result<_>>()?;
        selection.insert(tag, (default, others));
    }
    Ok(selection)
}

// ---------------------------------------------------------------------------
// GDEF

#[allow(clippy::too_many_arguments)]
fn gdef_table(
    regions: &[Region<'_>],
    glyphs: &[LayoutGlyph],
    members: &[BTreeMap<u16, Vec<usize>>],
    definitions: &BTreeMap<&str, Option<SourceGdef>>,
    layouts: &[&BTreeMap<&str, Option<SourceLayout>>],
    classes: &MarkClasses,
    measure: &Measure<'_>,
) -> Result<Vec<u8>> {
    // Glyph classes in output order, so that a vertical substitute follows
    // its horizontal glyph.
    let mut ordered: Vec<&LayoutGlyph> = glyphs.iter().collect();
    ordered.sort_by_key(|glyph| glyph.output);
    let mut glyph_classes = BTreeMap::<u16, u16>::new();
    let mut mark_attach = BTreeMap::<u16, u16>::new();
    let mut carets = BTreeMap::<u16, Vec<i16>>::new();
    for glyph in ordered {
        let region = &regions[glyph.region];
        let gdef = definitions[region.font_id].as_ref();
        let parent = |output: u16| glyph_classes.get(&output).copied().unwrap_or(0);
        let class = match (gdef.and_then(|gdef| gdef.classes.as_ref()), glyph.origin) {
            (Some(defined), origin) => {
                let own = defined.get(&glyph.source).copied().unwrap_or(0);
                match origin {
                    Origin::Parent(output) => {
                        let inherited = parent(output);
                        if own != 0 && inherited != 0 && own != inherited {
                            return Err(in_face(
                                unsupported(format!(
                                    "GDEF gives glyph {} the class {own}, but the glyph it substitutes has the class {inherited}.",
                                    glyph.source
                                )),
                                region.font_id,
                            ));
                        }
                        if inherited != 0 { inherited } else { own }
                    }
                    _ => own,
                }
            }
            (None, Origin::Character(character)) => {
                if marks::is_mark(character) {
                    3
                } else {
                    1
                }
            }
            (None, Origin::Parent(output)) => parent(output),
            (None, Origin::Added) => 1,
            (None, Origin::Class(class)) => class,
        };
        if class != 0 {
            glyph_classes.insert(glyph.output, class);
        }
        if let Some(gdef) = gdef {
            if let Some(class) = gdef.mark_attach.get(&glyph.source) {
                mark_attach.insert(glyph.output, classes.0[&(glyph.region, *class)]);
            }
            if let Some(values) = gdef.carets.get(&glyph.source) {
                let t = glyph.transform;
                let values = values
                    .iter()
                    .map(|caret| {
                        let x = match caret {
                            Caret::Coordinate(x) => f64::from(*x),
                            Caret::Point(point) => (measure.point_x)(glyph, *point)
                                .map_err(|e| in_face(e, region.font_id))?,
                        };
                        round(x * t.x_scale + t.x_offset)
                    })
                    .collect::<Result<_>>()?;
                carets.insert(glyph.output, values);
            }
        }
    }
    let mut sets = Vec::new();
    for (index, region) in regions.iter().enumerate() {
        let count = set_count(
            layouts,
            region.font_id,
            definitions[region.font_id].as_ref(),
        );
        let defined = definitions[region.font_id]
            .as_ref()
            .map_or(&[][..], |gdef| &gdef.mark_sets[..]);
        for set in 0..count {
            let set: BTreeSet<u16> = defined
                .get(set)
                .into_iter()
                .flatten()
                .flat_map(|source| members[index].get(source).into_iter().flatten())
                .map(|glyph| glyphs[*glyph].output)
                .collect();
            sets.push(set);
        }
    }
    let lig_carets = (!carets.is_empty()).then(|| {
        let mut list = Obj::new()
            .link(Some(coverage(carets.keys().copied())))
            .u16(carets.len() as u16);
        for values in carets.values() {
            let mut lig = Obj::new().u16(values.len() as u16);
            for value in values {
                lig = lig.link(Some(Obj::new().u16(1).i16(*value)));
            }
            list = list.link(Some(lig));
        }
        list
    });
    let mark_sets = (!sets.is_empty()).then(|| {
        let mut table = Obj::new().u16(1).u16(sets.len() as u16);
        for set in &sets {
            table = table.link32(coverage(set.iter().copied()));
        }
        table
    });
    Obj::new()
        .u16(1)
        .u16(2)
        .link((!glyph_classes.is_empty()).then(|| class_def(&glyph_classes)))
        .u16(0)
        .link(lig_carets)
        .link((!mark_attach.is_empty()).then(|| class_def(&mark_attach)))
        .link(mark_sets)
        .build()
        .ok_or_else(|| unsupported("The output GDEF exceeds its 16-bit offset limits."))
}

// ---------------------------------------------------------------------------
// BASE

fn base_table(font: &FontRef<'_>, kanji: &Kanji<'_>) -> Result<Option<Vec<u8>>> {
    let Some(r) = Reader::of(font, b"BASE", "BASE") else {
        return Ok(None);
    };
    let (major, minor) = (r.u16(0)?, r.u16(2)?);
    if major != 1 || minor > 1 {
        return Err(unsupported(format!(
            "BASE version {major}.{minor} is not supported."
        )));
    }
    if minor == 1 && r.u32(8)? != 0 {
        return Err(unsupported(
            "BASE has an ItemVariationStore; variable fonts are out of scope.",
        ));
    }
    let horizontal = |value: f64| value * kanji.horizontal.y_scale + kanji.horizontal.y_offset;
    let vertical = |value: f64| value * kanji.vertical.x_scale + kanji.vertical.x_offset;
    let horizontal_axis = r
        .offset(0, 4)?
        .map(|at| base_axis(&r, at, &horizontal))
        .transpose()?;
    let vertical_axis = r
        .offset(0, 6)?
        .map(|at| base_axis(&r, at, &vertical))
        .transpose()?;
    Obj::new()
        .u16(1)
        .u16(0)
        .link(horizontal_axis)
        .link(vertical_axis)
        .build()
        .map(Some)
        .ok_or_else(|| unsupported("The output BASE exceeds its 16-bit offset limits."))
}

fn base_axis(r: &Reader<'_>, at: usize, transform: &dyn Fn(f64) -> f64) -> Result<Obj> {
    let tags = match r.offset(at, at)? {
        Some(list) => (0..usize::from(r.u16(list)?))
            .map(|index| r.tag(list + 2 + index * 4))
            .collect::<Result<Vec<_>>>()?,
        None => Vec::new(),
    };
    let tag_list = (r.offset(at, at)?.is_some()).then(|| {
        tags.iter()
            .fold(Obj::new().u16(tags.len() as u16), |obj, tag| obj.tag(tag))
    });
    let mut script_list = Obj::new();
    let scripts = match r.offset(at, at + 2)? {
        Some(list) => {
            let count = r.u16(list)?;
            script_list = script_list.u16(count);
            (0..usize::from(count))
                .map(|index| {
                    let record = list + 2 + index * 6;
                    Ok((r.tag(record)?, r.required(list, record + 4)?))
                })
                .collect::<Result<Vec<_>>>()?
        }
        None => Vec::new(),
    };
    for (tag, script) in &scripts {
        let values = r
            .offset(*script, *script)?
            .map(|values| -> Result<Obj> {
                let count = r.u16(values + 2)?;
                let mut obj = Obj::new().u16(r.u16(values)?).u16(count);
                for index in 0..usize::from(count) {
                    let coord = r.required(values, values + 4 + index * 2)?;
                    let value = r.i16(coord + 2)?;
                    match r.u16(coord)? {
                        1 | 2 => {}
                        3 => r.device(r.offset(coord, coord + 4)?)?,
                        format => {
                            return Err(unsupported(format!(
                                "BASE has coordinate format {format}."
                            )));
                        }
                    }
                    let value = match tags.get(index) {
                        Some(b"icfb" | b"icft") => round(transform(f64::from(value)))?,
                        _ => value,
                    };
                    obj = obj.link(Some(Obj::new().u16(1).i16(value)));
                }
                Ok(obj)
            })
            .transpose()?;
        let script = Obj::new().link(values).u16(0).u16(0);
        script_list = script_list.tag(tag).link(Some(script));
    }
    let script_list = r.offset(at, at + 2)?.map(|_| script_list);
    Ok(Obj::new().link(tag_list).link(script_list))
}

// ---------------------------------------------------------------------------
// Writing

/// A table with offsets to child tables, laid out depth first.
#[derive(Clone, Default)]
pub(crate) struct Obj {
    data: Vec<u8>,
    links: Vec<(usize, Obj, bool)>,
}

impl Obj {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn u16(mut self, value: u16) -> Self {
        self.data.extend(value.to_be_bytes());
        self
    }

    pub(crate) fn bytes(mut self, bytes: &[u8]) -> Self {
        self.data.extend(bytes);
        self
    }

    pub(crate) fn uint24(mut self, value: u32) -> Self {
        self.data.extend(&value.to_be_bytes()[1..]);
        self
    }

    pub(crate) fn i16(mut self, value: i16) -> Self {
        self.data.extend(value.to_be_bytes());
        self
    }

    pub(crate) fn tag(mut self, tag: &[u8; 4]) -> Self {
        self.data.extend(tag);
        self
    }

    pub(crate) fn words(mut self, values: &[u16]) -> Self {
        self.data
            .extend(values.iter().flat_map(|value| value.to_be_bytes()));
        self
    }

    /// A 16-bit offset to `child`; `None` writes a null offset.
    pub(crate) fn link(mut self, child: Option<Obj>) -> Self {
        if let Some(child) = child {
            self.links.push((self.data.len(), child, false));
        }
        self.data.extend([0, 0]);
        self
    }

    pub(crate) fn link32(mut self, child: Obj) -> Self {
        self.links.push((self.data.len(), child, true));
        self.data.extend([0, 0, 0, 0]);
        self
    }

    /// The bytes, or `None` when a 16-bit offset overflows.
    pub(crate) fn build(&self) -> Option<Vec<u8>> {
        let mut out = self.data.clone();
        for (at, child, wide) in &self.links {
            out.resize(out.len().next_multiple_of(2), 0);
            if *wide {
                let offset = u32::try_from(out.len()).ok()?;
                out[*at..*at + 4].copy_from_slice(&offset.to_be_bytes());
            } else {
                let offset = u16::try_from(out.len()).ok()?;
                out[*at..*at + 2].copy_from_slice(&offset.to_be_bytes());
            }
            out.extend(child.build()?);
        }
        Some(out)
    }
}

fn ranges(glyphs: impl Iterator<Item = u16>) -> Vec<(u16, u16)> {
    glyphs.fold(Vec::new(), |mut ranges: Vec<(u16, u16)>, glyph| {
        match ranges.last_mut() {
            Some((_, last)) if last.checked_add(1) == Some(glyph) => *last = glyph,
            _ => ranges.push((glyph, glyph)),
        }
        ranges
    })
}

/// Coverage format 1 or 2, whichever is smaller. The glyphs ascend.
pub(crate) fn coverage(glyphs: impl Iterator<Item = u16>) -> Obj {
    let list: Vec<u16> = glyphs.collect();
    let ranges = ranges(list.iter().copied());
    if 6 * ranges.len() < 2 * list.len() {
        let mut obj = Obj::new().u16(2).u16(ranges.len() as u16);
        let mut index = 0u16;
        for (first, last) in ranges {
            obj = obj.words(&[first, last, index]);
            index = index.wrapping_add(last - first + 1);
        }
        obj
    } else {
        Obj::new().u16(1).u16(list.len() as u16).words(&list)
    }
}

/// Class definition format 2 with ranges of consecutive glyphs of one class.
pub(crate) fn class_def(classes: &BTreeMap<u16, u16>) -> Obj {
    let ranges = classes.iter().fold(
        Vec::<(u16, u16, u16)>::new(),
        |mut ranges, (&glyph, &class)| {
            match ranges.last_mut() {
                Some((_, last, previous))
                    if *previous == class && last.checked_add(1) == Some(glyph) =>
                {
                    *last = glyph
                }
                _ => ranges.push((glyph, glyph, class)),
            }
            ranges
        },
    );
    ranges.iter().fold(
        Obj::new().u16(2).u16(ranges.len() as u16),
        |obj, (first, last, class)| obj.words(&[*first, *last, *class]),
    )
}

fn value(obj: Obj, format: u16, values: &[i16; 4]) -> Obj {
    [1u16, 2, 4, 8]
        .into_iter()
        .zip(values)
        .filter(|(bit, _)| format & bit != 0)
        .fold(obj, |obj, (_, value)| obj.i16(*value))
}

fn anchor(point: &Anchor) -> Obj {
    Obj::new().u16(1).i16(point.0).i16(point.1)
}

fn mark_array(marks: &[(u16, u16, Anchor)]) -> Obj {
    marks.iter().fold(
        Obj::new().u16(marks.len() as u16),
        |obj, (_, class, point)| obj.u16(*class).link(Some(anchor(point))),
    )
}

fn subtable_obj(subtable: &OutSubtable) -> Obj {
    match subtable {
        OutSubtable::Single { format, rules } => {
            let obj = Obj::new()
                .u16(2)
                .link(Some(coverage(rules.iter().map(|(glyph, _)| *glyph))))
                .u16(*format)
                .u16(rules.len() as u16);
            rules
                .iter()
                .fold(obj, |obj, (_, values)| value(obj, *format, values))
        }
        OutSubtable::PairGlyphs { formats, sets } => {
            let obj = Obj::new()
                .u16(1)
                .link(Some(coverage(sets.iter().map(|(glyph, _)| *glyph))))
                .u16(formats.0)
                .u16(formats.1)
                .u16(sets.len() as u16);
            sets.iter().fold(obj, |obj, (_, pairs)| {
                let set = pairs.iter().fold(
                    Obj::new().u16(pairs.len() as u16),
                    |set, (second, one, two)| {
                        value(value(set.u16(*second), formats.0, one), formats.1, two)
                    },
                );
                obj.link(Some(set))
            })
        }
        OutSubtable::PairClasses {
            formats,
            coverage: covered,
            class1,
            class2,
            records,
        } => {
            let obj = Obj::new()
                .u16(2)
                .link(Some(coverage(covered.iter().copied())))
                .u16(formats.0)
                .u16(formats.1)
                .link(Some(class_def(class1)))
                .link(Some(class_def(class2)))
                .u16(records.len() as u16)
                .u16(records.first().map_or(0, Vec::len) as u16);
            records.iter().flatten().fold(obj, |obj, (one, two)| {
                value(value(obj, formats.0, one), formats.1, two)
            })
        }
        OutSubtable::Cursive(records) => {
            let obj = Obj::new()
                .u16(1)
                .link(Some(coverage(records.iter().map(|(glyph, _, _)| *glyph))))
                .u16(records.len() as u16);
            records.iter().fold(obj, |obj, (_, entry, exit)| {
                obj.link(entry.as_ref().map(anchor))
                    .link(exit.as_ref().map(anchor))
            })
        }
        OutSubtable::MarkBase {
            marks,
            bases,
            classes,
        } => {
            let array = bases
                .iter()
                .flat_map(|(_, points)| points)
                .fold(Obj::new().u16(bases.len() as u16), |obj, point| {
                    obj.link(point.as_ref().map(anchor))
                });
            Obj::new()
                .u16(1)
                .link(Some(coverage(marks.iter().map(|(glyph, _, _)| *glyph))))
                .link(Some(coverage(bases.iter().map(|(glyph, _)| *glyph))))
                .u16(*classes)
                .link(Some(mark_array(marks)))
                .link(Some(array))
        }
        OutSubtable::MarkLigature {
            marks,
            ligatures,
            classes,
        } => {
            let array = ligatures.iter().fold(
                Obj::new().u16(ligatures.len() as u16),
                |obj, (_, components)| {
                    let attach = components
                        .iter()
                        .flatten()
                        .fold(Obj::new().u16(components.len() as u16), |attach, point| {
                            attach.link(point.as_ref().map(anchor))
                        });
                    obj.link(Some(attach))
                },
            );
            Obj::new()
                .u16(1)
                .link(Some(coverage(marks.iter().map(|(glyph, _, _)| *glyph))))
                .link(Some(coverage(ligatures.iter().map(|(glyph, _)| *glyph))))
                .u16(*classes)
                .link(Some(mark_array(marks)))
                .link(Some(array))
        }
        OutSubtable::Chain(rule) => {
            let mut obj = Obj::new().u16(3);
            for group in [&rule.backtrack, &rule.input, &rule.lookahead] {
                obj = group
                    .iter()
                    .fold(obj.u16(group.len() as u16), |obj, glyphs| {
                        obj.link(Some(coverage(glyphs.iter().copied())))
                    });
            }
            rule.records.iter().fold(
                obj.u16(rule.records.len() as u16),
                |obj, (sequence, lookup)| obj.words(&[*sequence, *lookup]),
            )
        }
    }
}

/// Halves a subtable that overflows its offsets into two equivalent ones.
fn split(subtable: &OutSubtable) -> Option<(OutSubtable, OutSubtable)> {
    fn halves<T: Clone>(items: &[T]) -> Option<(Vec<T>, Vec<T>)> {
        (items.len() > 1).then(|| {
            let (a, b) = items.split_at(items.len() / 2);
            (a.to_vec(), b.to_vec())
        })
    }
    Some(match subtable {
        OutSubtable::Single { format, rules } => {
            let (a, b) = halves(rules)?;
            let make = |rules| OutSubtable::Single {
                format: *format,
                rules,
            };
            (make(a), make(b))
        }
        OutSubtable::PairGlyphs { formats, sets } => {
            let (a, b) = halves(sets)?;
            let make = |sets| OutSubtable::PairGlyphs {
                formats: *formats,
                sets,
            };
            (make(a), make(b))
        }
        OutSubtable::PairClasses {
            formats,
            coverage,
            class1,
            class2,
            records,
        } => {
            let (a, b) = halves(coverage)?;
            let make = |coverage: Vec<u16>| OutSubtable::PairClasses {
                formats: *formats,
                class1: class1
                    .iter()
                    .filter(|(glyph, _)| coverage.contains(glyph))
                    .map(|(glyph, class)| (*glyph, *class))
                    .collect(),
                coverage,
                class2: class2.clone(),
                records: records.clone(),
            };
            (make(a), make(b))
        }
        OutSubtable::Cursive(records) => {
            let (a, b) = halves(records)?;
            (OutSubtable::Cursive(a), OutSubtable::Cursive(b))
        }
        OutSubtable::MarkBase {
            marks,
            bases,
            classes,
        } => {
            let (a, b) = halves(bases)?;
            let make = |bases| OutSubtable::MarkBase {
                marks: marks.clone(),
                bases,
                classes: *classes,
            };
            (make(a), make(b))
        }
        OutSubtable::MarkLigature {
            marks,
            ligatures,
            classes,
        } => {
            let (a, b) = halves(ligatures)?;
            let make = |ligatures| OutSubtable::MarkLigature {
                marks: marks.clone(),
                ligatures,
                classes: *classes,
            };
            (make(a), make(b))
        }
        OutSubtable::Chain(_) => return None,
    })
}

fn subtable_bytes(subtable: &OutSubtable) -> Result<Vec<Vec<u8>>> {
    if let Some(bytes) = subtable_obj(subtable).build() {
        return Ok(vec![bytes]);
    }
    let (a, b) = split(subtable).ok_or_else(|| {
        unsupported("A GPOS subtable of the output exceeds its 16-bit offset limits.")
    })?;
    let mut parts = subtable_bytes(&a)?;
    parts.extend(subtable_bytes(&b)?);
    Ok(parts)
}

/// A lookup ready to write: its flag, mark glyph set, and subtables with
/// their lookup types.
pub(crate) struct Written {
    pub(crate) flag: u16,
    pub(crate) mark_set: Option<u16>,
    pub(crate) parts: Vec<(u16, Vec<u8>)>,
}

/// Writes a `GPOS` or `GSUB` whose lookups are all extension lookups.
fn write_layout(selection: &Selection, lookups: &[Written], kind: Table) -> Result<Vec<u8>> {
    // Features: one record per tag and lookups, in tag order.
    let mut records = BTreeSet::<FeatureRecord>::new();
    let record = |tag: &[u8; 4], lookups: &BTreeSet<u16>| (*tag, lookups.iter().copied().collect());
    for (default, others) in selection.values() {
        for lang in std::iter::once(default).chain(others.values()) {
            records.extend(lang.required.clone());
            records.extend(lang.features.iter().map(|(tag, l)| record(tag, l)));
        }
    }
    let records: Vec<FeatureRecord> = records.into_iter().collect();
    let index_of = |feature: &FeatureRecord| records.binary_search(feature).unwrap() as u16;
    let lang_sys = |lang: &OutLangSys| -> Obj {
        let mut indices: Vec<u16> = lang
            .features
            .iter()
            .map(|(tag, l)| index_of(&record(tag, l)))
            .collect();
        indices.sort_unstable();
        Obj::new()
            .u16(0)
            .u16(lang.required.as_ref().map_or(0xFFFF, index_of))
            .u16(indices.len() as u16)
            .words(&indices)
    };
    let script_list = selection.iter().fold(
        Obj::new().u16(selection.len() as u16),
        |obj, (tag, (default, others))| {
            let script = others.iter().fold(
                Obj::new()
                    .link(Some(lang_sys(default)))
                    .u16(others.len() as u16),
                |script, (language, lang)| script.tag(language).link(Some(lang_sys(lang))),
            );
            obj.tag(tag).link(Some(script))
        },
    );
    let feature_list = records.iter().fold(
        Obj::new().u16(records.len() as u16),
        |obj, (tag, indices)| {
            obj.tag(tag).link(Some(
                Obj::new().u16(0).u16(indices.len() as u16).words(indices),
            ))
        },
    );
    assemble(&script_list, &feature_list, lookups, None, kind)
}

/// Joins a script list, a feature list and lookups into a `GPOS` or `GSUB`
/// whose lookups are all extension lookups. `variations` is a
/// FeatureVariations table, which makes the version 1.1.
pub(crate) fn assemble(
    script_list: &Obj,
    feature_list: &Obj,
    lookups: &[Written],
    variations: Option<&Obj>,
    kind: Table,
) -> Result<Vec<u8>> {
    let name = kind.name();
    let short = |value: usize| -> Result<u16> {
        u16::try_from(value).map_err(|_| {
            unsupported(format!(
                "The output {name} exceeds its 16-bit offset limits."
            ))
        })
    };
    let script_bytes = script_list.build().ok_or_else(|| {
        unsupported(format!(
            "The output {name} script list exceeds its offset limits."
        ))
    })?;
    let feature_bytes = feature_list.build().ok_or_else(|| {
        unsupported(format!(
            "The output {name} feature list exceeds its offset limits."
        ))
    })?;

    // Lookups: every lookup is an extension lookup, so that subtables keep
    // 16-bit offsets inside and 32-bit offsets from the lookup list.
    let subtables: Vec<&Vec<(u16, Vec<u8>)>> = lookups.iter().map(|lookup| &lookup.parts).collect();
    let header_size = |lookup: &Written, count: usize| {
        6 + 2 * count + if lookup.mark_set.is_some() { 2 } else { 0 }
    };
    let list_header = 2 + 2 * lookups.len();
    let lookup_area: usize = lookups
        .iter()
        .zip(&subtables)
        .map(|(lookup, parts)| header_size(lookup, parts.len()) + 8 * parts.len())
        .sum();
    let mut list = Obj::new().u16(short(lookups.len())?).data;
    let mut tables = Vec::new();
    let mut payload = Vec::new();
    for (lookup, parts) in lookups.iter().zip(&subtables) {
        let start = list_header + tables.len();
        list.extend(short(start)?.to_be_bytes());
        let header = header_size(lookup, parts.len());
        let mut table = Obj::new()
            .u16(kind.extension())
            .u16(lookup.flag)
            .u16(short(parts.len())?)
            .data;
        for index in 0..parts.len() {
            table.extend(short(header + 8 * index)?.to_be_bytes());
        }
        if let Some(set) = lookup.mark_set {
            table.extend(set.to_be_bytes());
        }
        for (index, (inner, part)) in parts.iter().enumerate() {
            let extension = start + header + 8 * index;
            let target = list_header + lookup_area + payload.len();
            table.extend(1u16.to_be_bytes());
            table.extend(inner.to_be_bytes());
            table.extend(
                u32::try_from(target - extension)
                    .map_err(|_| unsupported(format!("The output {name} exceeds its size limit.")))?
                    .to_be_bytes(),
            );
            payload.extend(part);
            payload.resize(payload.len().next_multiple_of(2), 0);
        }
        tables.extend(table);
    }
    short(list_header + lookup_area)?;
    list.extend(tables);
    list.extend(payload);

    let scripts_at = if variations.is_some() { 14 } else { 10 };
    let features_at = scripts_at + script_bytes.len().next_multiple_of(2);
    let lookups_at = features_at + feature_bytes.len().next_multiple_of(2);
    let mut table = Obj::new()
        .u16(1)
        .u16(u16::from(variations.is_some()))
        .u16(short(scripts_at)?)
        .u16(short(features_at)?)
        .u16(short(lookups_at)?)
        .data;
    table.resize(scripts_at, 0);
    for part in [script_bytes, feature_bytes] {
        table.extend(part);
        table.resize(table.len().next_multiple_of(2), 0);
    }
    table.extend(list);
    if let Some(variations) = variations {
        let too_large = || unsupported(format!("The output {name} exceeds its size limit."));
        let at = u32::try_from(table.len()).map_err(|_| too_large())?;
        table[10..14].copy_from_slice(&at.to_be_bytes());
        table.extend(variations.build().ok_or_else(too_large)?);
    }
    Ok(table)
}

// ---------------------------------------------------------------------------
// Layouts of fonts built from SVG (ADR 0045)

/// Built lookups: each lookup's subtables with their lookup types, and the
/// feature tags that use the lookup.
pub(crate) type BuiltLayout = Vec<(Vec<(u16, Vec<u8>)>, Vec<[u8; 4]>)>;

/// Writes a `GSUB` of built lookups whose features are registered in the
/// default language system of each script (ADR 0045, GSUB の書き出し).
pub(crate) fn write_built_gsub(scripts: &[[u8; 4]], lookups: &BuiltLayout) -> Result<Vec<u8>> {
    write_built(Table::Gsub, scripts, lookups)
}

/// Writes a `GPOS` of built lookups whose features are registered in the
/// default language system of each script (ADR 0050, GPOS).
pub(crate) fn write_built_gpos(scripts: &[[u8; 4]], lookups: &BuiltLayout) -> Result<Vec<u8>> {
    write_built(Table::Gpos, scripts, lookups)
}

/// Kern pairs: for each left glyph, the right glyphs and the values added
/// to the left glyph's advance (ADR 0050).
pub(crate) type KernPairs = BTreeMap<u16, BTreeMap<u16, i16>>;

/// The PairPos format 1 subtables of kern pairs, with the lookup type 2
/// (ADR 0050, GPOS): the first ValueFormat is XAdvance and the second is
/// 0, and the left and right glyphs ascend. A subtable that overflows its
/// offsets is split by `subtable_bytes`.
pub(crate) fn pair_subtables(
    pairs: &KernPairs,
    format_bit: u16,
    value_index: usize,
) -> Result<Vec<(u16, Vec<u8>)>> {
    let subtable = OutSubtable::PairGlyphs {
        formats: (format_bit, 0),
        sets: pairs
            .iter()
            .map(|(left, rights)| {
                let set = rights
                    .iter()
                    .map(|(right, value)| {
                        let mut first = [0i16; 4];
                        first[value_index] = *value;
                        (*right, first, [0; 4])
                    })
                    .collect();
                (*left, set)
            })
            .collect(),
    };
    Ok(subtable_bytes(&subtable)?
        .into_iter()
        .map(|bytes| (2, bytes))
        .collect())
}

pub(crate) fn kern_subtables(pairs: &KernPairs) -> Result<Vec<(u16, Vec<u8>)>> {
    pair_subtables(pairs, KERN_FORMAT, 2)
}

/// The ValueFormat XAdvance.
const KERN_FORMAT: u16 = 0x0004;

/// A `GPOS` as the readback of ADR 0050 compares it: the features of each
/// script's default language system with their lookups, and each lookup.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BuiltGpos {
    pub(crate) scripts: BTreeMap<[u8; 4], BTreeMap<[u8; 4], Vec<u16>>>,
    pub(crate) lookups: Vec<BuiltPositions>,
}

/// A `GPOS` lookup as the readback compares it: its type, its flag, and
/// its pairs `(left, right, value)` in subtable order when every subtable
/// is a PairPos format 1 subtable of XAdvance and 0 ValueFormats.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BuiltPositions {
    pub(crate) kind: u16,
    pub(crate) flag: u16,
    pub(crate) pairs: Option<Vec<(u16, u16, i16)>>,
    /// The delta-set indices of the pairs that vary (ADR 0087).
    pub(crate) variations: KernVariations,
}

impl BuiltGpos {
    /// The `GPOS` of one `kern` lookup of `pairs`, registered in the
    /// default language system of each script.
    pub(crate) fn kern(
        scripts: &[[u8; 4]],
        pairs: &KernPairs,
        variations: KernVariations,
    ) -> BuiltGpos {
        BuiltGpos {
            scripts: scripts
                .iter()
                .map(|script| (*script, BTreeMap::from([(*b"kern", vec![0])])))
                .collect(),
            lookups: vec![BuiltPositions {
                kind: 2,
                flag: 0,
                pairs: Some(
                    pairs
                        .iter()
                        .flat_map(|(left, rights)| {
                            rights.iter().map(|(right, value)| (*left, *right, *value))
                        })
                        .collect(),
                ),
                variations,
            }],
        }
    }
}

/// Reads a face's `GPOS` for the readback of ADR 0050.
pub(crate) fn read_built_gpos(font: &FontRef<'_>) -> Result<Option<BuiltGpos>> {
    let Some(layout) = read_layout_mode(font, Table::Gpos, true)? else {
        return Ok(None);
    };
    let scripts = layout
        .scripts
        .iter()
        .map(|(tag, script)| {
            let features = script
                .default
                .iter()
                .flat_map(|lang| &lang.features)
                .map(|index| layout.features[usize::from(*index)].clone())
                .collect();
            (*tag, features)
        })
        .collect();
    let lookups = layout
        .lookups
        .iter()
        .map(|lookup| BuiltPositions {
            kind: lookup.kind,
            flag: lookup.flag,
            pairs: lookup
                .subtables
                .iter()
                .map(|subtable| match subtable {
                    SourceSubtable::PairGlyphs { formats, sets }
                        if matches!(*formats, (KERN_FORMAT | varied::VARIED_FORMAT, 0)) =>
                    {
                        Some(
                            sets.iter()
                                .flat_map(|(left, set)| {
                                    set.iter()
                                        .map(|(right, one, _)| (*left, *right, one.values[2]))
                                })
                                .collect::<Vec<_>>(),
                        )
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.concat()),
            variations: lookup
                .subtables
                .iter()
                .filter_map(|subtable| match subtable {
                    SourceSubtable::PairGlyphs { sets, .. } => Some(sets),
                    _ => None,
                })
                .flatten()
                .flat_map(|(left, set)| {
                    set.iter().filter_map(|(right, one, _)| {
                        one.variations[2].map(|index| ((*left, *right), index))
                    })
                })
                .collect(),
        })
        .collect();
    Ok(Some(BuiltGpos { scripts, lookups }))
}

fn write_built(table: Table, scripts: &[[u8; 4]], lookups: &BuiltLayout) -> Result<Vec<u8>> {
    let mut default = OutLangSys::default();
    for (index, (_, tags)) in lookups.iter().enumerate() {
        let index = u16::try_from(index).map_err(|_| {
            unsupported(format!("The output has too many {} lookups.", table.name()))
        })?;
        for tag in tags {
            default.features.entry(*tag).or_default().insert(index);
        }
    }
    let selection: Selection = scripts
        .iter()
        .map(|script| {
            (
                *script,
                (
                    OutLangSys {
                        required: None,
                        features: default.features.clone(),
                    },
                    BTreeMap::new(),
                ),
            )
        })
        .collect();
    let written: Vec<Written> = lookups
        .iter()
        .map(|(parts, _)| Written {
            flag: 0,
            mark_set: None,
            parts: parts.clone(),
        })
        .collect();
    write_layout(&selection, &written, table)
}

/// The ligatures of a lookup in subtable order: the first glyph, the other
/// components and the ligature.
pub(crate) type LigatureRules = Vec<(u16, Vec<u16>, u16)>;

/// A chained rule as the readback compares it: the glyphs of each
/// backtrack (closest first), input and lookahead position, and the lookup
/// records (sequence index, lookup index).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BuiltContext {
    pub(crate) backtrack: Vec<BTreeSet<u16>>,
    pub(crate) input: Vec<BTreeSet<u16>>,
    pub(crate) lookahead: Vec<BTreeSet<u16>>,
    pub(crate) records: Vec<(u16, u16)>,
}

/// The rules of a lookup of a font built from SVG, in subtable order, as
/// the readback of ADR 0045, ADR 0046 and ADR 0049 compares them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BuiltRules {
    /// Single substitutions (type 1): the glyph and its substitute.
    Singles(Vec<(u16, u16)>),
    /// Alternate substitutions (type 3): the glyph and its candidates.
    Alternates(Vec<(u16, Vec<u16>)>),
    /// Ligature substitutions (type 4).
    Ligatures(LigatureRules),
    /// Chained context substitutions (type 6) whose positions list their
    /// glyphs (ADR 0049).
    Contexts(Vec<BuiltContext>),
    /// A lookup of another type.
    Other(u16),
}

/// A `GSUB` as the readback of ADR 0045 compares it: the features of each
/// script's default language system with their lookups, and the rules of
/// each lookup.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BuiltGsub {
    pub(crate) scripts: BTreeMap<[u8; 4], BTreeMap<[u8; 4], Vec<u16>>>,
    pub(crate) lookups: Vec<BuiltRules>,
}

pub(crate) fn read_built_gsub(font: &FontRef<'_>) -> Result<Option<BuiltGsub>> {
    let Some(layout) = read_layout(font, Table::Gsub)? else {
        return Ok(None);
    };
    let scripts = layout
        .scripts
        .iter()
        .map(|(tag, script)| {
            let features = script
                .default
                .iter()
                .flat_map(|lang| &lang.features)
                .map(|index| layout.features[usize::from(*index)].clone())
                .collect();
            (*tag, features)
        })
        .collect();
    let lookups = layout
        .lookups
        .iter()
        .map(|lookup| {
            let subtables = lookup.subtables.iter();
            match lookup.kind {
                1 => BuiltRules::Singles(
                    subtables
                        .flat_map(|subtable| match subtable {
                            SourceSubtable::Substitute(rules) => rules.clone(),
                            _ => Vec::new(),
                        })
                        .collect(),
                ),
                3 => BuiltRules::Alternates(
                    subtables
                        .flat_map(|subtable| match subtable {
                            SourceSubtable::Sequences(sets) => sets.clone(),
                            _ => Vec::new(),
                        })
                        .collect(),
                ),
                4 => BuiltRules::Ligatures(
                    subtables
                        .flat_map(|subtable| match subtable {
                            SourceSubtable::Ligatures(sets) => sets
                                .iter()
                                .flat_map(|(first, set)| {
                                    set.iter()
                                        .map(|(rest, ligature)| (*first, rest.clone(), *ligature))
                                })
                                .collect(),
                            _ => Vec::new(),
                        })
                        .collect(),
                ),
                6 => built_contexts(&lookup.subtables)
                    .map_or(BuiltRules::Other(6), BuiltRules::Contexts),
                kind => BuiltRules::Other(kind),
            }
        })
        .collect();
    Ok(Some(BuiltGsub { scripts, lookups }))
}

/// The chained rules of type 6 subtables, or `None` when a position is a
/// complement of glyphs (a class 0 of format 2) rather than a glyph list.
fn built_contexts(subtables: &[SourceSubtable]) -> Option<Vec<BuiltContext>> {
    let glyphs = |positions: &[Members]| -> Option<Vec<BTreeSet<u16>>> {
        positions
            .iter()
            .map(|members| match members {
                Members::Only(glyphs) => Some(glyphs.clone()),
                Members::Except(_) => None,
            })
            .collect()
    };
    let mut contexts = Vec::new();
    for subtable in subtables {
        let SourceSubtable::Context(rules) = subtable else {
            return None;
        };
        for rule in rules {
            contexts.push(BuiltContext {
                backtrack: glyphs(&rule.backtrack)?,
                input: glyphs(&rule.input)?,
                lookahead: glyphs(&rule.lookahead)?,
                records: rule.records.clone(),
            });
        }
    }
    Some(contexts)
}
