//! ADR 0040: the tests read the fonts that they write with sofel.
//!
//! The views here are thin wrappers over `sofel_font::read` (sofel-read)
//! that the integration tests share: a face and its tables, glyph ids,
//! metrics, `cmap` lookups, `glyf` glyphs, `name` strings and the lists of
//! the layout tables.
#![allow(dead_code)]

use sofel::{
    CountWidth, ReadError,
    cmap::{Subtable, VariantGlyph},
    gsub::SubstSubtable,
    layout::{Coverage, CoverageArray, LayoutTable, Lookup},
    sfnt::Sfnt,
};
pub use sofel_font::read as sofel;

/// A glyph id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GlyphId(u32);

impl GlyphId {
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    pub const fn to_u32(self) -> u32 {
        self.0
    }

    pub fn sofel(self) -> sofel::GlyphId {
        sofel::GlyphId(self.0)
    }
}

impl From<u16> for GlyphId {
    fn from(id: u16) -> Self {
        Self(u32::from(id))
    }
}

impl From<u32> for GlyphId {
    fn from(id: u32) -> Self {
        Self(id)
    }
}

impl From<sofel::GlyphId> for GlyphId {
    fn from(id: sofel::GlyphId) -> Self {
        Self(id.0)
    }
}

/// The glyph of a variation sequence in a format 14 subtable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapVariant {
    /// The glyph of the default mapping of the base character.
    UseDefault,
    Variant(GlyphId),
}

/// A face: its table directory in the file.
#[derive(Clone, Copy)]
pub struct FontRef<'a> {
    sfnt: Sfnt<'a>,
}

impl<'a> FontRef<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, ReadError> {
        Ok(Self {
            sfnt: Sfnt::new(bytes)?,
        })
    }

    /// The bytes of the table with `tag`.
    pub fn table_data(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        self.sfnt.table(sofel::Tag::new(tag))
    }

    fn expect(&self, tag: &[u8; 4]) -> Result<&'a [u8], ReadError> {
        self.table_data(tag).ok_or(ReadError::OutOfBounds)
    }

    /// The offset of the table with `tag` in the file.
    pub fn table_offset(&self, tag: &[u8; 4]) -> Option<usize> {
        self.sfnt
            .record(sofel::Tag::new(tag))
            .map(|record| record.offset as usize)
    }

    /// The tag and bytes of each table, in directory order.
    pub fn tables(&self) -> Vec<([u8; 4], &'a [u8])> {
        let file = self.sfnt.file();
        self.sfnt
            .records()
            .map(|record| (record.tag.0, record.data(file).unwrap()))
            .collect()
    }

    pub fn head(&self) -> Result<sofel::head::Head<'a>, ReadError> {
        sofel::head::Head::new(self.expect(b"head")?)
    }

    pub fn num_glyphs(&self) -> Result<u16, ReadError> {
        let maxp = sofel::maxp::Maxp::new(self.expect(b"maxp")?, CountWidth::U16)?;
        Ok(maxp.num_glyphs() as u16)
    }

    fn metrics(&self, header: &[u8; 4], tag: &[u8; 4]) -> Result<Metrics<'a>, ReadError> {
        let count =
            sofel::hhea::Hhea::new(self.expect(header)?, CountWidth::U16)?.number_of_h_metrics();
        Ok(Metrics(sofel::hmtx::Hmtx::new(
            self.expect(tag)?,
            count,
            u32::from(self.num_glyphs()?),
        )?))
    }

    pub fn hmtx(&self) -> Result<Metrics<'a>, ReadError> {
        self.metrics(b"hhea", b"hmtx")
    }

    pub fn vmtx(&self) -> Result<Metrics<'a>, ReadError> {
        self.metrics(b"vhea", b"vmtx")
    }

    pub fn cmap(&self) -> Result<Cmap<'a>, ReadError> {
        let data = self.expect(b"cmap")?;
        Ok(Cmap {
            table: sofel::cmap::Cmap::new(data)?,
            data,
        })
    }

    pub fn name(&self) -> Result<sofel::name::Name<'a>, ReadError> {
        sofel::name::Name::new(self.expect(b"name")?)
    }

    /// The decoded string of the first name record with `id`.
    pub fn name_string(&self, id: u16) -> Option<String> {
        let name = self.name().ok()?;
        let record = name.records().find(|record| record.name_id == id)?;
        Some(name.decode_record(&record).ok()?.collect())
    }

    /// The decoded language tag `index` of a format 1 `name` table.
    pub fn lang_tag(&self, index: usize) -> Option<String> {
        Some(self.name().ok()?.decode_lang_tag(index).ok()?.collect())
    }

    /// The `glyf` description of `id`: `None` for a glyph without outline
    /// (equal `loca` offsets).
    pub fn glyph(&self, id: GlyphId) -> Result<Option<Glyph<'a>>, ReadError> {
        let format = self.head()?.index_to_loc_format();
        let loca = sofel::loca::Loca::new(self.expect(b"loca")?, format)?;
        let glyf = self.expect(b"glyf")?;
        let index = id.0 as usize;
        let start = loca.offset(index).ok_or(ReadError::OutOfBounds)? as usize;
        let end = loca.offset(index + 1).ok_or(ReadError::OutOfBounds)? as usize;
        if start == end {
            return Ok(None);
        }
        let glyph = sofel::glyf::Glyph::new(glyf.get(start..end).ok_or(ReadError::OutOfBounds)?)?;
        Ok(Some(if glyph.number_of_contours() >= 0 {
            Glyph::Simple(SimpleGlyph::new(glyph)?)
        } else {
            Glyph::Composite(glyph)
        }))
    }

    pub fn gsub(&self) -> Result<LayoutTable<'a>, ReadError> {
        LayoutTable::new(self.expect(b"GSUB")?)
    }

    pub fn gpos(&self) -> Result<LayoutTable<'a>, ReadError> {
        LayoutTable::new(self.expect(b"GPOS")?)
    }

    pub fn gdef(&self) -> Result<sofel::gdef::Gdef<'a>, ReadError> {
        sofel::gdef::Gdef::new(self.expect(b"GDEF")?)
    }

    pub fn base(&self) -> Result<sofel::base::Base<'a>, ReadError> {
        sofel::base::Base::new(self.expect(b"BASE")?)
    }
}

/// Horizontal or vertical metrics.
#[derive(Clone, Copy)]
pub struct Metrics<'a>(sofel::hmtx::Hmtx<'a>);

impl Metrics<'_> {
    pub fn advance(&self, id: GlyphId) -> Option<u16> {
        self.0.advance(id.sofel())
    }

    /// The left side bearing, or the top side bearing in `vmtx`.
    pub fn side_bearing(&self, id: GlyphId) -> Option<i16> {
        self.0.left_side_bearing(id.sofel())
    }
}

/// A `glyf` glyph.
pub enum Glyph<'a> {
    Simple(SimpleGlyph<'a>),
    Composite(sofel::glyf::Glyph<'a>),
}

/// A point of a simple glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i16,
    pub y: i16,
    pub on_curve: bool,
}

/// A simple glyph: its header and description.
pub struct SimpleGlyph<'a> {
    glyph: sofel::glyf::Glyph<'a>,
    simple: sofel::glyf::Simple<'a>,
}

impl<'a> SimpleGlyph<'a> {
    fn new(glyph: sofel::glyf::Glyph<'a>) -> Result<Self, ReadError> {
        Ok(Self {
            glyph,
            simple: glyph.simple()?,
        })
    }

    pub fn x_min(&self) -> i16 {
        self.glyph.x_min()
    }

    pub fn y_min(&self) -> i16 {
        self.glyph.y_min()
    }

    pub fn x_max(&self) -> i16 {
        self.glyph.x_max()
    }

    pub fn y_max(&self) -> i16 {
        self.glyph.y_max()
    }

    pub fn end_pts_of_contours(&self) -> Vec<u16> {
        self.simple.end_points().collect()
    }

    pub fn points(&self) -> impl Iterator<Item = Point> + 'a {
        self.simple.points(false).map(|point| Point {
            x: point.x as i16,
            y: point.y as i16,
            on_curve: point.on_curve,
        })
    }
}

/// The `cmap` table.
#[derive(Clone, Copy)]
pub struct Cmap<'a> {
    table: sofel::cmap::Cmap<'a>,
    data: &'a [u8],
}

/// A variation selector record of a format 14 subtable: the selector, the
/// default UVS ranges (start, additional count) and the non-default
/// mappings (character, glyph).
pub struct VariationSelector {
    pub selector: u32,
    pub defaults: Option<Vec<(u32, u8)>>,
    pub mappings: Option<Vec<(u32, GlyphId)>>,
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

fn u24_at(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([0, data[at], data[at + 1], data[at + 2]])
}

impl<'a> Cmap<'a> {
    /// The subtable of each encoding record, in record order.
    pub fn subtables(&self) -> Vec<Subtable<'a>> {
        self.table
            .records()
            .map(|record| record.subtable().unwrap())
            .collect()
    }

    /// The bytes of the subtable of each encoding record.
    fn subtable_data(&self) -> Vec<&'a [u8]> {
        self.table
            .records()
            .map(|record| &self.data[record.offset as usize..])
            .collect()
    }

    /// The glyph of the first subtable, in record order, that maps
    /// `codepoint`.
    pub fn map_codepoint(&self, codepoint: impl Into<u32>) -> Option<GlyphId> {
        let codepoint = codepoint.into();
        self.table
            .records()
            .filter_map(|record| record.subtable().ok())
            .find_map(|subtable| subtable.glyph(codepoint))
            .map(GlyphId::from)
    }

    /// The glyph of `codepoint` + `selector` in the first format 14
    /// subtable.
    pub fn map_variant(&self, codepoint: u32, selector: u32) -> Option<MapVariant> {
        let subtable = self
            .subtables()
            .into_iter()
            .find(|subtable| subtable.format() == 14)?;
        subtable
            .variant(codepoint, selector)
            .map(|variant| match variant {
                VariantGlyph::Default => MapVariant::UseDefault,
                VariantGlyph::Glyph(glyph) => MapVariant::Variant(glyph.into()),
            })
    }

    /// The groups of each format 12 subtable: start, end and start glyph.
    pub fn groups(subtable: &[u8]) -> Vec<(u32, u32, u32)> {
        (0..u32_at(subtable, 12) as usize)
            .map(|index| 16 + index * 12)
            .map(|at| {
                (
                    u32_at(subtable, at),
                    u32_at(subtable, at + 4),
                    u32_at(subtable, at + 8),
                )
            })
            .collect()
    }

    /// The format and bytes of each subtable, in record order.
    pub fn formats(&self) -> Vec<(u16, &'a [u8])> {
        self.subtables()
            .into_iter()
            .map(|subtable| subtable.format())
            .zip(self.subtable_data())
            .collect()
    }

    /// The variation selector records of a format 14 subtable.
    pub fn variation_selectors(subtable: &[u8]) -> Vec<VariationSelector> {
        let table = |offset: usize, size: usize| {
            (offset != 0).then(|| {
                (0..u32_at(subtable, offset) as usize)
                    .map(|index| offset + 4 + index * size)
                    .collect::<Vec<_>>()
            })
        };
        (0..u32_at(subtable, 6) as usize)
            .map(|index| 10 + index * 11)
            .map(|at| VariationSelector {
                selector: u24_at(subtable, at),
                defaults: table(u32_at(subtable, at + 3) as usize, 4).map(|ranges| {
                    ranges
                        .into_iter()
                        .map(|at| (u24_at(subtable, at), subtable[at + 3]))
                        .collect()
                }),
                mappings: table(u32_at(subtable, at + 7) as usize, 5).map(|entries| {
                    entries
                        .into_iter()
                        .map(|at| {
                            (
                                u24_at(subtable, at),
                                GlyphId::from(u16::from_be_bytes([
                                    subtable[at + 3],
                                    subtable[at + 4],
                                ])),
                            )
                        })
                        .collect()
                }),
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Layout tables

/// The lookups of a `GSUB` or `GPOS` table, in list order.
pub fn lookups<'a>(table: &LayoutTable<'a>) -> Vec<Lookup<'a>> {
    let list = table.lookup_list().unwrap().unwrap();
    (0..list.len())
        .map(|index| list.lookup(index).unwrap().unwrap())
        .collect()
}

/// The `GSUB` subtables of a lookup, through its extensions.
pub fn subtables<'a>(lookup: &Lookup<'a>) -> Vec<SubstSubtable<'a>> {
    (0..lookup.num_subtables())
        .map(|index| sofel::gsub::subtable(lookup, index).unwrap())
        .collect()
}

/// The format of `GSUB` subtable `index` of a lookup, through its
/// extensions.
pub fn subtable_format(lookup: &Lookup<'_>, index: usize) -> u16 {
    let data = lookup.subtable_data(index).unwrap();
    let data = if lookup.lookup_type() == 7 {
        &data[u32_at(data, 4) as usize..]
    } else {
        data
    };
    u16::from_be_bytes([data[0], data[1]])
}

/// The glyphs of a Coverage table, in coverage index order.
pub fn covered(coverage: &Coverage<'_>) -> Vec<GlyphId> {
    coverage
        .ranges()
        .flat_map(|(first, last)| first.0..=last.0)
        .map(GlyphId::new)
        .collect()
}

/// The Coverage tables of an array.
pub fn coverages<'a>(array: &CoverageArray<'a>) -> Vec<Coverage<'a>> {
    (0..array.len())
        .map(|index| array.get(index).unwrap().unwrap())
        .collect()
}

/// The features of a layout table: tag and lookup indices, in list order.
pub fn features(table: &LayoutTable<'_>) -> Vec<([u8; 4], Vec<u16>)> {
    let list = table.feature_list().unwrap().unwrap();
    (0..list.len())
        .map(|index| {
            let feature = list.feature(index).unwrap().unwrap();
            (
                list.tag(index).unwrap().0,
                (0..feature.num_lookups())
                    .map(|i| feature.lookup_index(i).unwrap())
                    .collect(),
            )
        })
        .collect()
}

/// A language system: script tag, language tag (`None` for the default)
/// and feature indices.
pub type LanguageSystem = ([u8; 4], Option<[u8; 4]>, Vec<u16>);

/// The language systems of a layout table, in list order.
pub fn language_systems(table: &LayoutTable<'_>) -> Vec<LanguageSystem> {
    let indices = |sys: sofel::layout::LangSys<'_>| {
        (0..sys.num_features())
            .map(|i| sys.feature_index(i).unwrap())
            .collect::<Vec<_>>()
    };
    let list = table.script_list().unwrap().unwrap();
    (0..list.len())
        .flat_map(|index| {
            let tag = list.tag(index).unwrap().0;
            let script = list.script(index).unwrap().unwrap();
            let default = script
                .default_lang_sys()
                .unwrap()
                .map(|sys| (tag, None, indices(sys)));
            default.into_iter().chain(
                (0..script.num_lang_sys())
                    .map(|i| {
                        (
                            tag,
                            Some(script.lang_sys_tag(i).unwrap().0),
                            indices(script.lang_sys(i).unwrap().unwrap()),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}
