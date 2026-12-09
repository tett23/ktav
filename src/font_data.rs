//! Font files and tables, read with sofel (ADR 0040).
//!
//! Faces are opened with `sofel_read::sfnt::Sfnt`. Where sofel and the
//! read-fonts crate that ktav used before read a font differently, this
//! module keeps what ktav did: the file forms it accepts, the advances past
//! the last long metric, the cmap subtable it chooses and the pairs it
//! lists, and the decoding of name strings.
//!
//! The WASI CLI does not compose fonts, so it leaves the composing readers
//! unused.
#![cfg_attr(target_os = "wasi", allow(dead_code))]

use sofel::sfnt::Sfnt;
pub(crate) use sofel_font::read as sofel;
use std::fmt;

pub(crate) use sofel::Tag;

/// A tag as ktav has written it in messages: a printable byte as itself and
/// any other byte as `{0xNN}`.
pub(crate) fn tag_text(tag: &[u8; 4]) -> String {
    tag.iter()
        .map(|&byte| {
            if (0x20..=0x7E).contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("{{0x{byte:02X}}}")
            }
        })
        .collect()
}

/// A glyph id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct GlyphId(u32);

impl GlyphId {
    pub(crate) const NOTDEF: Self = Self(0);

    pub(crate) const fn new(id: u32) -> Self {
        Self(id)
    }

    pub(crate) const fn to_u32(self) -> u32 {
        self.0
    }

    fn sofel(self) -> sofel::GlyphId {
        sofel::GlyphId(self.0)
    }
}

impl From<u16> for GlyphId {
    fn from(id: u16) -> Self {
        Self(u32::from(id))
    }
}

/// Why a font or one of its tables could not be read. The text of a read
/// error is sofel's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FontError {
    Read(sofel::ReadError),
    /// The face has no table with this tag.
    Missing(Tag),
    /// The sfnt version is not TrueType, `OTTO` or `true`.
    Version(u32),
    /// The file has no face with this index.
    Index(u32),
}

impl From<sofel::ReadError> for FontError {
    fn from(error: sofel::ReadError) -> Self {
        Self::Read(error)
    }
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => error.fmt(f),
            Self::Missing(tag) => write!(f, "the {tag} table is missing"),
            Self::Version(version) => write!(f, "unknown sfnt version {version:#010x}"),
            Self::Index(index) => write!(f, "no face {index} in the file"),
        }
    }
}

type Result<T> = std::result::Result<T, FontError>;

const SFNT_VERSIONS: [u32; 3] = [0x0001_0000, 0x4F54_544F, 0x7472_7565];

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        data.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        data.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn truncated(needed: usize, available: usize) -> FontError {
    FontError::Read(sofel::ReadError::Truncated { needed, available })
}

/// A font file: one sfnt, or the offsets of the faces of a collection.
pub(crate) enum FontFile<'a> {
    Font(Face<'a>),
    Collection(&'a [u8], Vec<u32>),
}

impl<'a> FontFile<'a> {
    /// A `ttcf` collection of version 1 or 2, with the extended directory
    /// list of version 1.1 and 2.1, or else a single sfnt. A dfont and a
    /// `typ1` sfnt are errors.
    pub(crate) fn new(bytes: &'a [u8]) -> Result<Self> {
        match collection(bytes) {
            Some(offsets) => Ok(Self::Collection(bytes, offsets)),
            None => Face::new(bytes).map(Self::Font),
        }
    }

    pub(crate) fn len(&self) -> u32 {
        match self {
            Self::Font(_) => 1,
            Self::Collection(_, offsets) => offsets.len() as u32,
        }
    }

    pub(crate) fn face(&self, index: u32) -> Result<Face<'a>> {
        match self {
            Self::Font(face) if index == 0 => Ok(*face),
            Self::Font(_) => Err(FontError::Index(index)),
            Self::Collection(bytes, offsets) => {
                let offset = offsets.get(index as usize).ok_or(FontError::Index(index))?;
                Face::at(bytes, *offset as usize)
            }
        }
    }

    pub(crate) fn faces(&self) -> impl Iterator<Item = Result<Face<'a>>> + '_ {
        (0..self.len()).map(|index| self.face(index))
    }
}

/// The face offsets of a collection, or `None` when `bytes` is not one.
fn collection(bytes: &[u8]) -> Option<Vec<u32>> {
    if bytes.get(..4)? != b"ttcf" {
        return None;
    }
    let (major, minor) = (u16_at(bytes, 4)?, u16_at(bytes, 6)?);
    let count = usize::try_from(u32_at(bytes, 8)?).ok()?;
    let legacy_end = count.checked_mul(4)?.checked_add(12)?;
    if major >= 2 && bytes.len() < legacy_end.checked_add(12)? {
        return None;
    }
    let (start, count) = if matches!(major, 1 | 2) && minor >= 1 {
        let at = legacy_end.checked_add(if major == 2 { 12 } else { 0 })?;
        (
            at.checked_add(4)?,
            usize::try_from(u32_at(bytes, at)?).ok()?,
        )
    } else {
        (12, count)
    };
    let end = count.checked_mul(4)?.checked_add(start)?;
    Some(
        bytes
            .get(start..end)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|offset| u32::from_be_bytes(*offset))
            .collect(),
    )
}

/// One table record of the directory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TableRecord {
    pub(crate) tag: Tag,
    pub(crate) length: u32,
}

/// A face: its table directory in the file.
#[derive(Clone, Copy)]
pub(crate) struct Face<'a> {
    sfnt: Sfnt<'a>,
}

impl<'a> Face<'a> {
    /// The single sfnt at the start of `bytes`.
    pub(crate) fn new(bytes: &'a [u8]) -> Result<Self> {
        Self::at(bytes, 0)
    }

    fn at(bytes: &'a [u8], start: usize) -> Result<Self> {
        let sfnt = Sfnt::at(bytes, start)?;
        if !SFNT_VERSIONS.contains(&sfnt.version()) {
            return Err(FontError::Version(sfnt.version()));
        }
        Ok(Self { sfnt })
    }

    /// Face `index` of a single sfnt (index 0) or of a collection.
    pub(crate) fn from_index(bytes: &'a [u8], index: u32) -> Result<Self> {
        FontFile::new(bytes)?.face(index)
    }

    pub(crate) fn sfnt_version(&self) -> u32 {
        self.sfnt.version()
    }

    pub(crate) fn records(&self) -> impl Iterator<Item = TableRecord> + 'a {
        self.sfnt.records().map(|record| TableRecord {
            tag: record.tag,
            length: record.length,
        })
    }

    /// The bytes of the first table with `tag`; `None` when it is missing,
    /// has a null offset or is outside the file.
    pub(crate) fn table_data(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        let record = self.sfnt.record(Tag::new(tag))?;
        (record.offset != 0)
            .then(|| record.data(self.sfnt.file()))
            .flatten()
    }

    pub(crate) fn has(&self, tag: &[u8; 4]) -> bool {
        self.table_data(tag).is_some()
    }

    fn expect(&self, tag: &[u8; 4]) -> Result<&'a [u8]> {
        self.table_data(tag)
            .ok_or(FontError::Missing(Tag::new(tag)))
    }

    pub(crate) fn head(&self) -> Result<sofel::head::Head<'a>> {
        Ok(sofel::head::Head::new(self.expect(b"head")?)?)
    }

    pub(crate) fn num_glyphs(&self) -> Result<u32> {
        Ok(sofel::maxp::Maxp::new(self.expect(b"maxp")?, sofel::CountWidth::U16)?.num_glyphs())
    }

    pub(crate) fn hhea(&self) -> Result<sofel::hhea::Hhea<'a>> {
        Ok(sofel::hhea::Hhea::new(
            self.expect(b"hhea")?,
            sofel::CountWidth::U16,
        )?)
    }

    pub(crate) fn hmtx(&self) -> Result<Metrics<'a>> {
        let count = self.hhea()?.number_of_h_metrics();
        Metrics::new(self.expect(b"hmtx")?, count)
    }

    pub(crate) fn vmtx(&self) -> Result<Metrics<'a>> {
        let count = sofel::hhea::Hhea::new(self.expect(b"vhea")?, sofel::CountWidth::U16)?
            .number_of_h_metrics();
        Metrics::new(self.expect(b"vmtx")?, count)
    }

    pub(crate) fn vorg(&self) -> Result<sofel::vorg::Vorg<'a>> {
        Ok(sofel::vorg::Vorg::new(self.expect(b"VORG")?)?)
    }

    pub(crate) fn os2(&self) -> Result<sofel::os2::Os2<'a>> {
        Ok(sofel::os2::Os2::new(self.expect(b"OS/2")?)?)
    }

    pub(crate) fn post(&self) -> Result<sofel::post::Post<'a>> {
        Ok(sofel::post::Post::new(self.expect(b"post")?)?)
    }

    pub(crate) fn fvar(&self) -> Result<sofel::fvar::Fvar<'a>> {
        Ok(sofel::fvar::Fvar::new(self.expect(b"fvar")?)?)
    }

    pub(crate) fn name(&self) -> Result<Names<'a>> {
        Names::new(self.expect(b"name")?)
    }

    pub(crate) fn cmap(&self) -> Result<Cmap<'a>> {
        Cmap::new(self.expect(b"cmap")?)
    }

    pub(crate) fn gsub(&self) -> Result<sofel::layout::LayoutTable<'a>> {
        Ok(sofel::layout::LayoutTable::new(self.expect(b"GSUB")?)?)
    }

    /// `glyf` with `loca` in the format of `head`.
    pub(crate) fn glyf(&self) -> Result<Glyf<'a>> {
        let glyf = self.expect(b"glyf")?;
        let long = self.head()?.index_to_loc_format() == 1;
        Ok(Glyf {
            glyf,
            loca: self.expect(b"loca")?,
            long,
        })
    }

    /// The `CFF ` table, opened with the units per em of `head` and no
    /// variation axes.
    pub(crate) fn cff(&self, units_per_em: u16) -> std::result::Result<Cff<'a>, String> {
        let data = self.expect(b"CFF ").map_err(|error| error.to_string())?;
        sofel_font::Cff::from_table(data, sofel::cff::Version::Cff, units_per_em, None)
            .map(Cff)
            .map_err(|error| format!("{error:?}"))
    }
}

/// Horizontal or vertical metrics. Glyphs past the long metrics take the
/// advance of the last one, whatever the glyph count.
#[derive(Clone, Copy)]
pub(crate) struct Metrics<'a> {
    long: &'a [[u8; 4]],
    bearings: &'a [[u8; 2]],
}

impl<'a> Metrics<'a> {
    /// The long metrics, which are dropped when they do not fit, and the
    /// side bearings in the rest of the table.
    fn new(data: &'a [u8], count: u32) -> Result<Self> {
        let count = count as usize;
        let (long, rest) = match data.get(..count * 4) {
            Some(long) => (long.as_chunks::<4>().0, &data[count * 4..]),
            None => (&[][..], &[][..]),
        };
        Ok(Self {
            long,
            bearings: rest.as_chunks::<2>().0,
        })
    }

    pub(crate) fn advance(&self, id: GlyphId) -> Option<u16> {
        self.long
            .get(id.0 as usize)
            .or_else(|| self.long.last())
            .map(|metric| u16::from_be_bytes([metric[0], metric[1]]))
    }

    pub(crate) fn side_bearing(&self, id: GlyphId) -> Option<i16> {
        let index = id.0 as usize;
        match self.long.get(index) {
            Some(metric) => Some(i16::from_be_bytes([metric[2], metric[3]])),
            None => self
                .bearings
                .get(index.checked_sub(self.long.len())?)
                .map(|bearing| i16::from_be_bytes(*bearing)),
        }
    }
}

/// The vertical origin of `id`: its VORG record or the default.
pub(crate) fn vertical_origin_y(vorg: &sofel::vorg::Vorg<'_>, id: GlyphId) -> i16 {
    vorg.y_origin(id.sofel())
}

// ---------------------------------------------------------------------------
// name

/// The `name` table and its string storage.
#[derive(Clone, Copy)]
pub(crate) struct Names<'a> {
    table: sofel::name::Name<'a>,
    data: &'a [u8],
}

/// One name record.
pub(crate) type NameRecord = sofel::name::NameRecord;

impl<'a> Names<'a> {
    fn new(data: &'a [u8]) -> Result<Self> {
        Ok(Self {
            table: sofel::name::Name::new(data)?,
            data,
        })
    }

    pub(crate) fn version(&self) -> u16 {
        self.table.format()
    }

    pub(crate) fn records(&self) -> impl Iterator<Item = NameRecord> + 'a {
        self.table.records()
    }

    /// The string storage, from `storageOffset` to the end of the table.
    pub(crate) fn storage(&self) -> &'a [u8] {
        self.data
            .get(usize::from(self.table.storage_offset())..)
            .unwrap_or_default()
    }

    pub(crate) fn lang_tags(&self) -> impl Iterator<Item = sofel::name::LangTagRecord> + 'a {
        let table = self.table;
        (0..usize::from(table.lang_tag_count())).filter_map(move |index| table.lang_tag(index))
    }

    /// The decoded string of `record`; an error when its bytes are not in
    /// the storage.
    pub(crate) fn string(&self, record: &NameRecord) -> Result<String> {
        let bytes = self
            .table
            .string(record)
            .ok_or(FontError::Read(sofel::ReadError::OutOfBounds))?;
        Ok(decode_name(record.platform_id, record.encoding_id, bytes))
    }
}

/// How a name string is encoded.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameEncoding {
    Utf16Be,
    MacRoman,
    Unknown,
}

impl NameEncoding {
    /// Platform 0, and platform 3 with encoding 0, 1 or 10, are UTF-16BE;
    /// platform 1 with encoding 0 is Mac OS Roman.
    pub(crate) fn new(platform: u16, encoding: u16) -> Self {
        match (platform, encoding) {
            (0, _) | (3, 0 | 1 | 10) => Self::Utf16Be,
            (1, 0) => Self::MacRoman,
            _ => Self::Unknown,
        }
    }
}

/// Decodes a name string. UTF-16BE is read two bytes at a time without a
/// last odd byte, and a surrogate without its pair becomes U+FFFD; an
/// unknown encoding gives the empty string.
pub(crate) fn decode_name(platform: u16, encoding: u16, bytes: &[u8]) -> String {
    match NameEncoding::new(platform, encoding) {
        NameEncoding::Utf16Be => char::decode_utf16(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|unit| u16::from_be_bytes(*unit)),
        )
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect(),
        NameEncoding::MacRoman => bytes.iter().map(|byte| mac_roman(*byte)).collect(),
        NameEncoding::Unknown => String::new(),
    }
}

fn mac_roman(byte: u8) -> char {
    match byte {
        0..=127 => char::from(byte),
        _ => MAC_ROMAN[usize::from(byte & 0x7f)],
    }
}

/// Encodes a string in Mac OS Roman, or `None` when a character has no
/// byte there.
#[cfg_attr(
    not(any(target_vendor = "apple", target_os = "linux")),
    allow(dead_code)
)]
pub(crate) fn encode_mac_roman(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|character| match u8::try_from(u32::from(character)) {
            Ok(byte) if byte <= 127 => Some(byte),
            _ => MAC_ROMAN
                .iter()
                .position(|c| *c == character)
                .map(|index| 0x80 + index as u8),
        })
        .collect()
}

// The upper half of Mac OS Roman, in byte order.
// <https://www.unicode.org/Public/MAPPINGS/VENDORS/APPLE/ROMAN.TXT>
const MAC_ROMAN: [char; 128] = [
    '\u{c4}', '\u{c5}', '\u{c7}', '\u{c9}', '\u{d1}', '\u{d6}', '\u{dc}', '\u{e1}', '\u{e0}',
    '\u{e2}', '\u{e4}', '\u{e3}', '\u{e5}', '\u{e7}', '\u{e9}', '\u{e8}', '\u{ea}', '\u{eb}',
    '\u{ed}', '\u{ec}', '\u{ee}', '\u{ef}', '\u{f1}', '\u{f3}', '\u{f2}', '\u{f4}', '\u{f6}',
    '\u{f5}', '\u{fa}', '\u{f9}', '\u{fb}', '\u{fc}', '\u{2020}', '\u{b0}', '\u{a2}', '\u{a3}',
    '\u{a7}', '\u{2022}', '\u{b6}', '\u{df}', '\u{ae}', '\u{a9}', '\u{2122}', '\u{b4}', '\u{a8}',
    '\u{2260}', '\u{c6}', '\u{d8}', '\u{221e}', '\u{b1}', '\u{2264}', '\u{2265}', '\u{a5}',
    '\u{b5}', '\u{2202}', '\u{2211}', '\u{220f}', '\u{3c0}', '\u{222b}', '\u{aa}', '\u{ba}',
    '\u{3a9}', '\u{e6}', '\u{f8}', '\u{bf}', '\u{a1}', '\u{ac}', '\u{221a}', '\u{192}', '\u{2248}',
    '\u{2206}', '\u{ab}', '\u{bb}', '\u{2026}', '\u{a0}', '\u{c0}', '\u{c3}', '\u{d5}', '\u{152}',
    '\u{153}', '\u{2013}', '\u{2014}', '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}', '\u{f7}',
    '\u{25ca}', '\u{ff}', '\u{178}', '\u{2044}', '\u{20ac}', '\u{2039}', '\u{203a}', '\u{fb01}',
    '\u{fb02}', '\u{2021}', '\u{b7}', '\u{201a}', '\u{201e}', '\u{2030}', '\u{c2}', '\u{ca}',
    '\u{c1}', '\u{cb}', '\u{c8}', '\u{cd}', '\u{ce}', '\u{cf}', '\u{cc}', '\u{d3}', '\u{d4}',
    '\u{f8ff}', '\u{d2}', '\u{da}', '\u{db}', '\u{d9}', '\u{131}', '\u{2c6}', '\u{2dc}', '\u{af}',
    '\u{2d8}', '\u{2d9}', '\u{2da}', '\u{b8}', '\u{2dd}', '\u{2db}', '\u{2c7}',
];

// ---------------------------------------------------------------------------
// cmap

/// The `cmap` table with all its encoding records.
#[derive(Clone, Copy)]
pub(crate) struct Cmap<'a> {
    table: sofel::cmap::Cmap<'a>,
    data: &'a [u8],
}

/// One encoding record.
#[derive(Clone, Copy)]
pub(crate) struct EncodingRecord<'a> {
    pub(crate) platform_id: u16,
    pub(crate) encoding_id: u16,
    pub(crate) offset: u32,
    cmap: &'a [u8],
}

impl<'a> EncodingRecord<'a> {
    /// The subtable of formats 0, 2, 4, 6, 8, 10, 12, 13 or 14.
    pub(crate) fn subtable(&self) -> Result<Subtable<'a>> {
        let table = sofel::cmap::Subtable::new(self.cmap, self.offset)?;
        if table.format() == 15 {
            return Err(FontError::Read(sofel::ReadError::UnknownFormat(15)));
        }
        Ok(Subtable {
            table,
            data: &self.cmap[self.offset as usize..],
        })
    }

    pub(crate) fn is_symbol(&self) -> bool {
        self.platform_id == 3 && self.encoding_id == 0
    }

    pub(crate) fn is_mac_roman(&self) -> bool {
        self.platform_id == 1 && self.encoding_id == 0
    }
}

impl<'a> Cmap<'a> {
    /// The header and every encoding record; an error when the records do
    /// not fit.
    fn new(data: &'a [u8]) -> Result<Self> {
        let count = usize::from(u16_at(data, 2).ok_or_else(|| truncated(4, data.len()))?);
        if data.len() < 4 + count * 8 {
            return Err(truncated(4 + count * 8, data.len()));
        }
        Ok(Self {
            table: sofel::cmap::Cmap::new(data)?,
            data,
        })
    }

    pub(crate) fn records(&self) -> impl Iterator<Item = EncodingRecord<'a>> + 'a {
        let cmap = self.data;
        self.table.records().map(move |record| EncodingRecord {
            platform_id: record.platform_id,
            encoding_id: record.encoding_id,
            offset: record.offset,
            cmap,
        })
    }

    /// The glyph of the first subtable, in record order, that has an entry
    /// for `codepoint`; an entry of glyph 0 ends the search.
    pub(crate) fn map_codepoint(&self, codepoint: u32) -> Option<GlyphId> {
        self.records()
            .filter_map(|record| record.subtable().ok())
            .find_map(|subtable| subtable.map_codepoint(codepoint))
    }

    /// The subtable for the widest mapping: the first subtable of formats
    /// 0, 4, 6, 10, 12 or 13 of (3, 0), (3, 10), (0, 6), (0, 4), (3, 1),
    /// (0, 3) and (0, 2), in that order.
    pub(crate) fn best_subtable(&self) -> Option<(EncodingRecord<'a>, Subtable<'a>)> {
        [(3, 0), (3, 10), (0, 6), (0, 4), (3, 1), (0, 3), (0, 2)]
            .into_iter()
            .find_map(|(platform, encoding)| {
                self.records()
                    .filter(|record| {
                        record.platform_id == platform && record.encoding_id == encoding
                    })
                    .find_map(|record| {
                        record
                            .subtable()
                            .ok()
                            .filter(|subtable| {
                                matches!(subtable.format(), 0 | 4 | 6 | 10 | 12 | 13)
                            })
                            .map(|subtable| (record, subtable))
                    })
            })
    }
}

/// A cmap subtable.
#[derive(Clone, Copy)]
pub(crate) struct Subtable<'a> {
    table: sofel::cmap::Subtable<'a>,
    data: &'a [u8],
}

impl<'a> Subtable<'a> {
    pub(crate) fn format(&self) -> u16 {
        self.table.format()
    }

    /// The glyph of `codepoint` followed by `selector` in format 14:
    /// `Some(None)` for a default mapping, `Some(Some(glyph))` for a
    /// non-default one, and `None` when the subtable has no such sequence.
    pub(crate) fn variant(&self, codepoint: u32, selector: u32) -> Option<Option<GlyphId>> {
        self.table
            .variant(codepoint, selector)
            .map(|variant| match variant {
                sofel::cmap::VariantGlyph::Default => None,
                sofel::cmap::VariantGlyph::Glyph(glyph) => Some(GlyphId(glyph.0)),
            })
    }

    /// The glyph of `codepoint` in formats 0, 4, 6, 10, 12 and 13, glyph 0
    /// included where the subtable has an entry for it.
    pub(crate) fn map_codepoint(&self, codepoint: u32) -> Option<GlyphId> {
        if !matches!(self.format(), 0 | 4 | 6 | 10 | 12 | 13) {
            return None;
        }
        match self.table.glyph(codepoint) {
            Some(glyph) => Some(GlyphId(glyph.0)),
            None => self.explicit_zero(codepoint).then_some(GlyphId::NOTDEF),
        }
    }

    /// Whether the subtable has an entry of glyph 0 for `codepoint`.
    fn explicit_zero(&self, codepoint: u32) -> bool {
        let data = self.data;
        match self.format() {
            0 => codepoint < 256,
            6 => u16_at(data, 6)
                .zip(u16_at(data, 8))
                .is_some_and(|(first, count)| {
                    codepoint
                        .checked_sub(u32::from(first))
                        .is_some_and(|index| index < u32::from(count))
                }),
            10 => u32_at(data, 12)
                .zip(u32_at(data, 16))
                .is_some_and(|(first, count)| {
                    codepoint
                        .checked_sub(first)
                        .is_some_and(|index| index < count)
                }),
            12 | 13 => self
                .groups()
                .any(|(start, end, _)| (start..=end).contains(&codepoint)),
            4 => format4_zero(data, codepoint),
            _ => false,
        }
    }

    /// The pairs of formats 0, 4, 6, 10, 12 and 13 without glyph 0, with
    /// codepoints up to `max_char`. Formats 12 and 13 leave out glyphs not
    /// below `glyph_count`; the other formats keep them.
    pub(crate) fn pairs(
        &self,
        max_char: u32,
        glyph_count: u32,
    ) -> Box<dyn Iterator<Item = (u32, GlyphId)> + 'a> {
        let table = self.table;
        match self.format() {
            0 | 4 | 6 | 10 => Box::new(
                table
                    .mappings()
                    .take_while(move |(codepoint, _)| *codepoint <= max_char)
                    .map(|(codepoint, glyph)| (codepoint, GlyphId(glyph.0))),
            ),
            12 | 13 => Box::new(
                table
                    .mappings_in(0, max_char, glyph_count)
                    .map(|(codepoint, glyph)| (codepoint, GlyphId(glyph.0))),
            ),
            _ => Box::new(std::iter::empty()),
        }
    }

    /// The groups of formats 12 and 13: start, end and glyph.
    pub(crate) fn groups(&self) -> impl Iterator<Item = (u32, u32, u32)> + 'a {
        let data = self.data;
        let count = if matches!(self.table.format(), 12 | 13) {
            u32_at(data, 12).unwrap_or(0) as usize
        } else {
            0
        };
        (0..count).filter_map(move |index| {
            let at = 16 + index * 12;
            Some((
                u32_at(data, at)?,
                u32_at(data, at + 4)?,
                u32_at(data, at + 8)?,
            ))
        })
    }

    /// The variation selector records of format 14: the selector, the
    /// default UVS ranges (start, additional count) and the non-default
    /// mappings (codepoint, glyph). A table outside the subtable is an
    /// error.
    pub(crate) fn variation_selectors(&self) -> Result<Vec<VariationSelector>> {
        if self.table.format() != 14 {
            return Ok(Vec::new());
        }
        let data = self.data;
        let count = u32_at(data, 6).unwrap_or(0) as usize;
        (0..count)
            .map(|index| {
                let at = 10 + index * 11;
                let record = data
                    .get(at..at + 11)
                    .ok_or_else(|| truncated(at + 11, data.len()))?;
                let selector = u32::from_be_bytes([0, record[0], record[1], record[2]]);
                let default = u32::from_be_bytes(record[3..7].try_into().unwrap()) as usize;
                let non_default = u32::from_be_bytes(record[7..11].try_into().unwrap()) as usize;
                let table = |offset: usize, size: usize| -> Result<Option<Vec<&[u8]>>> {
                    if offset == 0 {
                        return Ok(None);
                    }
                    let count = u32_at(data, offset)
                        .ok_or_else(|| truncated(offset + 4, data.len()))?
                        as usize;
                    let start = offset + 4;
                    let end = count
                        .checked_mul(size)
                        .and_then(|size| size.checked_add(start))
                        .ok_or_else(|| truncated(start, data.len()))?;
                    let bytes = data
                        .get(start..end)
                        .ok_or_else(|| truncated(end, data.len()))?;
                    Ok(Some(bytes.chunks_exact(size).collect()))
                };
                Ok(VariationSelector {
                    selector,
                    defaults: table(default, 4)?.map(|ranges| {
                        ranges
                            .into_iter()
                            .map(|range| u32::from_be_bytes([0, range[0], range[1], range[2]]))
                            .collect()
                    }),
                    mappings: table(non_default, 5)?.map(|entries| {
                        entries
                            .into_iter()
                            .map(|entry| {
                                (
                                    u32::from_be_bytes([0, entry[0], entry[1], entry[2]]),
                                    u32::from(u16::from_be_bytes([entry[3], entry[4]])),
                                )
                            })
                            .collect()
                    }),
                })
            })
            .collect()
    }
}

/// A variation selector record of a format 14 subtable.
pub(crate) struct VariationSelector {
    pub(crate) selector: u32,
    /// The first codepoint of each default UVS range.
    pub(crate) defaults: Option<Vec<u32>>,
    /// The non-default mappings: codepoint and glyph.
    pub(crate) mappings: Option<Vec<(u32, u32)>>,
}

/// Whether the format 4 segment that a binary search finds for `codepoint`
/// maps it to glyph 0 through its delta.
fn format4_zero(data: &[u8], codepoint: u32) -> bool {
    let Ok(codepoint) = u16::try_from(codepoint) else {
        return false;
    };
    let Some(segments) = u16_at(data, 6).map(|count| usize::from(count / 2)) else {
        return false;
    };
    let end = |index: usize| u16_at(data, 14 + index * 2);
    let start = |index: usize| u16_at(data, 16 + segments * 2 + index * 2);
    let delta = |index: usize| u16_at(data, 16 + segments * 4 + index * 2);
    let range = |index: usize| u16_at(data, 16 + segments * 6 + index * 2);
    let (mut lo, mut hi) = (0, segments);
    while lo < hi {
        let index = (lo + hi) / 2;
        let (Some(first), Some(last)) = (start(index), end(index)) else {
            return false;
        };
        if codepoint < first {
            hi = index;
        } else if codepoint > last {
            lo = index + 1;
        } else {
            return range(index) == Some(0)
                && delta(index).is_some_and(|delta| codepoint.wrapping_add(delta) == 0);
        }
    }
    false
}

// ---------------------------------------------------------------------------
// glyf

/// The `glyf` and `loca` tables.
#[derive(Clone, Copy)]
pub(crate) struct Glyf<'a> {
    glyf: &'a [u8],
    loca: &'a [u8],
    long: bool,
}

/// What `loca` says about a glyph.
pub(crate) enum LocaGlyph<'a> {
    Empty,
    Glyph(sofel::glyf::Glyph<'a>),
}

impl<'a> Glyf<'a> {
    fn offsets(&self) -> Vec<u32> {
        let loca = sofel::loca::Loca::new(self.loca, i16::from(self.long))
            .expect("formats 0 and 1 are known");
        (0..loca.num_locations())
            .filter_map(|index| loca.offset(index))
            .collect()
    }

    /// The number of glyphs that `loca` has locations for.
    pub(crate) fn len(&self) -> usize {
        self.offsets().len().saturating_sub(1)
    }

    pub(crate) fn offset(&self, index: usize) -> Option<u32> {
        sofel::loca::Loca::new(self.loca, i16::from(self.long))
            .ok()?
            .offset(index)
    }

    pub(crate) fn all_offsets_are_ascending(&self) -> bool {
        self.offsets().windows(2).all(|pair| pair[0] <= pair[1])
    }

    /// The glyph's description, `Empty` for equal locations, and `None`
    /// when its locations or header are outside the tables.
    pub(crate) fn get(&self, id: GlyphId) -> Option<LocaGlyph<'a>> {
        let index = id.0 as usize;
        let start = self.offset(index)?;
        let end = self.offset(index + 1)?;
        if start == end {
            return Some(LocaGlyph::Empty);
        }
        let data = self.glyf.get(start as usize..end as usize)?;
        sofel::glyf::Glyph::new(data).ok().map(LocaGlyph::Glyph)
    }
}

// ---------------------------------------------------------------------------
// CFF

/// A `CFF ` table opened by sofel.
#[derive(Clone, Copy)]
pub(crate) struct Cff<'a>(pub(crate) sofel_font::Cff<'a>);

impl Cff<'_> {
    pub(crate) fn num_glyphs(&self) -> u32 {
        self.0.num_glyphs()
    }
}

// ---------------------------------------------------------------------------
// Layout

/// A table that an offset points to; a null offset is an error, as it was
/// for the offsets that read-fonts did not take as nullable.
pub(crate) fn non_null<T>(table: Option<T>) -> std::result::Result<T, sofel::ReadError> {
    table.ok_or(sofel::ReadError::OutOfBounds)
}

/// The glyphs of a Coverage table, in table order.
pub(crate) fn coverage_glyphs(coverage: &sofel::layout::Coverage<'_>) -> Vec<u16> {
    coverage
        .ranges()
        .flat_map(|(first, last)| first.0..=last.0)
        .map(|glyph| glyph as u16)
        .collect()
}
