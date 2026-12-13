//! Reading and writing the ZIP archives that ktav uses (PKWARE APPNOTE).
//!
//! The reader keeps the central directory in memory and reads one member at
//! a time: the compressed bytes and the decompressed bytes of that member are
//! both held in memory. Only stored and deflated members are supported.
//! The writer holds each member in memory until the member is complete.

use std::{
    collections::BTreeMap,
    fmt,
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
};

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const ZIP64_END: u32 = 0x0606_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
const ZIP64_EXTRA: u16 = 0x0001;
const END_SIZE: u64 = 22;
const LOCATOR_SIZE: u64 = 20;
const MARK32: u32 = 0xFFFF_FFFF;
const MARK16: u16 = 0xFFFF;
const FLAG_ENCRYPTED: u16 = 1;
const FLAG_UTF8: u16 = 1 << 11;
const UNIX: u8 = 3;
const DOS: u8 = 0;
const VERSION_MADE_BY: u16 = (UNIX as u16) << 8 | 45;
const VERSION_DEFLATE: u16 = 20;
const VERSION_ZIP64: u16 = 45;
/// 1980-01-01 in MS-DOS date format.
const DOS_EPOCH_DATE: u16 = 1 << 5 | 1;
const REGULAR_FILE: u32 = 0o100644;

/// An error while reading or writing a ZIP archive.
#[derive(Debug)]
pub enum ZipError {
    Io(io::Error),
    InvalidArchive(&'static str),
    UnsupportedArchive(&'static str),
    FileNotFound,
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::InvalidArchive(reason) => write!(f, "invalid Zip archive: {reason}"),
            Self::UnsupportedArchive(reason) => write!(f, "unsupported Zip archive: {reason}"),
            Self::FileNotFound => f.write_str("specified file not found in archive"),
        }
    }
}

impl std::error::Error for ZipError {}

impl From<io::Error> for ZipError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub type ZipResult<T> = Result<T, ZipError>;

/// How a member's data is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressionMethod {
    Stored,
    Deflated,
}

impl CompressionMethod {
    fn code(self) -> u16 {
        match self {
            Self::Stored => 0,
            Self::Deflated => 8,
        }
    }
}

/// A modification time. The writer always records 1980-01-01 00:00.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DateTime {
    _private: (),
}

pub mod write {
    use super::{CompressionMethod, DateTime, REGULAR_FILE};

    /// Options for one member.
    #[derive(Clone, Copy, Debug)]
    pub struct FileOptions {
        pub(super) method: CompressionMethod,
        pub(super) permissions: u32,
    }

    impl Default for FileOptions {
        fn default() -> Self {
            Self {
                method: CompressionMethod::Deflated,
                permissions: REGULAR_FILE & 0o777,
            }
        }
    }

    impl FileOptions {
        pub fn compression_method(self, method: CompressionMethod) -> Self {
            Self { method, ..self }
        }

        /// Accepted for compatibility; the level does not change the output.
        pub fn compression_level(self, _level: Option<i32>) -> Self {
            self
        }

        /// Accepted for compatibility; the writer records 1980-01-01 00:00.
        pub fn last_modified_time(self, _time: DateTime) -> Self {
            self
        }

        /// Only 0o644 is accepted; `start_file` rejects any other value.
        pub fn unix_permissions(self, permissions: u32) -> Self {
            Self {
                permissions,
                ..self
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    system: u8,
    flags: u16,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    header_start: u64,
    external_attributes: u32,
}

/// A ZIP archive opened for reading.
#[derive(Debug)]
pub struct ZipArchive<R> {
    reader: R,
    entries: Vec<Entry>,
    names: BTreeMap<String, usize>,
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn read_at(reader: &mut (impl Read + Seek), position: u64, length: usize) -> ZipResult<Vec<u8>> {
    let end = reader.seek(SeekFrom::End(0))?;
    if end
        .checked_sub(position)
        .is_none_or(|available| (length as u64) > available)
    {
        return Err(ZipError::InvalidArchive("read exceeds archive length"));
    }
    reader.seek(SeekFrom::Start(position))?;
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

struct Directory {
    entries: u64,
    size: u64,
    offset: u64,
}

impl<R: Read + Seek> ZipArchive<R> {
    pub fn new(mut reader: R) -> ZipResult<Self> {
        let length = reader.seek(SeekFrom::End(0))?;
        if length < END_SIZE {
            return Err(ZipError::InvalidArchive("Invalid zip header"));
        }
        let search = length.min(END_SIZE + u64::from(u16::MAX));
        let tail = read_at(&mut reader, length - search, search as usize)?;
        let end = (0..=tail.len() - END_SIZE as usize)
            .rev()
            .find(|offset| u32_at(&tail, *offset) == END)
            .ok_or(ZipError::InvalidArchive("Invalid zip header"))?;
        let end_position = length - search + end as u64;
        let record = &tail[end..];
        let directory = Directory {
            entries: u64::from(u16_at(record, 10)),
            size: u64::from(u32_at(record, 12)),
            offset: u64::from(u32_at(record, 16)),
        };
        let directory = match zip64_directory(&mut reader, end_position)? {
            Some(zip64) => zip64,
            None => directory,
        };
        let size = usize::try_from(directory.size)
            .map_err(|_| ZipError::InvalidArchive("Central directory is too large"))?;
        let bytes = read_at(&mut reader, directory.offset, size)?;
        let entries = parse_directory(&bytes, directory.entries)?;
        let names = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.name.clone(), index))
            .collect();
        Ok(Self {
            reader,
            entries,
            names,
        })
    }

    /// The number of members, counting members with the same name.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The distinct member names.
    pub fn file_names(&self) -> impl Iterator<Item = &str> {
        self.names.keys().map(String::as_str)
    }

    pub fn by_index(&mut self, index: usize) -> ZipResult<ZipFile> {
        let entry = self
            .entries
            .get(index)
            .cloned()
            .ok_or(ZipError::FileNotFound)?;
        read_member(&mut self.reader, entry)
    }

    /// The last member with `name`.
    pub fn by_name(&mut self, name: &str) -> ZipResult<ZipFile> {
        let index = *self.names.get(name).ok_or(ZipError::FileNotFound)?;
        self.by_index(index)
    }
}

/// Reads the ZIP64 end record when a locator precedes the end record.
fn zip64_directory(
    reader: &mut (impl Read + Seek),
    end_position: u64,
) -> ZipResult<Option<Directory>> {
    if end_position < LOCATOR_SIZE {
        return Ok(None);
    }
    let locator = read_at(reader, end_position - LOCATOR_SIZE, LOCATOR_SIZE as usize)?;
    if u32_at(&locator, 0) != ZIP64_LOCATOR {
        return Ok(None);
    }
    let record = read_at(reader, u64_at(&locator, 8), 56)?;
    if u32_at(&record, 0) != ZIP64_END {
        return Err(ZipError::InvalidArchive("Invalid ZIP64 end record"));
    }
    Ok(Some(Directory {
        entries: u64_at(&record, 32),
        size: u64_at(&record, 40),
        offset: u64_at(&record, 48),
    }))
}

fn parse_directory(bytes: &[u8], count: u64) -> ZipResult<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut offset = 0;
    for _ in 0..count {
        let fixed = bytes.get(offset..offset + 46).ok_or(truncated_error())?;
        if u32_at(fixed, 0) != CENTRAL {
            return Err(ZipError::InvalidArchive("Invalid Central Directory header"));
        }
        let name_length = usize::from(u16_at(fixed, 28));
        let extra_length = usize::from(u16_at(fixed, 30));
        let comment_length = usize::from(u16_at(fixed, 32));
        let variable = bytes
            .get(offset + 46..offset + 46 + name_length + extra_length + comment_length)
            .ok_or(truncated_error())?;
        let flags = u16_at(fixed, 8);
        let raw_name = &variable[..name_length];
        let name = if flags & FLAG_UTF8 != 0 {
            String::from_utf8_lossy(raw_name).into_owned()
        } else {
            cp437(raw_name)
        };
        let entry = Entry {
            name,
            system: (u16_at(fixed, 4) >> 8) as u8,
            flags,
            method: u16_at(fixed, 10),
            crc32: u32_at(fixed, 16),
            compressed_size: u64::from(u32_at(fixed, 20)),
            uncompressed_size: u64::from(u32_at(fixed, 24)),
            header_start: u64::from(u32_at(fixed, 42)),
            external_attributes: u32_at(fixed, 38),
        };
        entries.push(apply_zip64_extra(
            entry,
            &variable[name_length..name_length + extra_length],
        ));
        offset += 46 + name_length + extra_length + comment_length;
    }
    Ok(entries)
}

fn truncated_error() -> ZipError {
    ZipError::InvalidArchive("Truncated central directory")
}

/// Replaces marked 32-bit fields with the values of a ZIP64 extra field.
/// Without the extra field, or with a short one, the 32-bit values remain.
fn apply_zip64_extra(entry: Entry, extra: &[u8]) -> Entry {
    let mut fields = Vec::new();
    let mut offset = 0;
    while offset + 4 <= extra.len() {
        let id = u16_at(extra, offset);
        let size = usize::from(u16_at(extra, offset + 2));
        let end = (offset + 4 + size).min(extra.len());
        if id == ZIP64_EXTRA {
            fields = extra[offset + 4..end]
                .as_chunks::<8>()
                .0
                .iter()
                .map(|chunk| u64::from_le_bytes(*chunk))
                .collect();
        }
        offset += 4 + size;
    }
    let mut values = fields.into_iter();
    let mut take = |value: u64| {
        if value == u64::from(MARK32) {
            values.next().unwrap_or(value)
        } else {
            value
        }
    };
    let uncompressed_size = take(entry.uncompressed_size);
    let compressed_size = take(entry.compressed_size);
    let header_start = take(entry.header_start);
    Entry {
        uncompressed_size,
        compressed_size,
        header_start,
        ..entry
    }
}

fn read_member(reader: &mut (impl Read + Seek), entry: Entry) -> ZipResult<ZipFile> {
    let header = read_at(reader, entry.header_start, 30)?;
    if u32_at(&header, 0) != LOCAL {
        return Err(ZipError::InvalidArchive("Invalid local file header"));
    }
    let data_start =
        entry.header_start + 30 + u64::from(u16_at(&header, 26)) + u64::from(u16_at(&header, 28));
    if entry.flags & FLAG_ENCRYPTED != 0 {
        return Err(ZipError::UnsupportedArchive(
            "Encrypted files are not supported",
        ));
    }
    let too_large = || ZipError::UnsupportedArchive("The member is too large for memory");
    let compressed_size = usize::try_from(entry.compressed_size).map_err(|_| too_large())?;
    let uncompressed_size = usize::try_from(entry.uncompressed_size).map_err(|_| too_large())?;
    let compressed = read_at(reader, data_start, compressed_size)?;
    let data = match entry.method {
        0 => compressed,
        8 => sofel_inflate::deflate(&compressed, uncompressed_size)
            .map_err(|_| ZipError::InvalidArchive("Invalid deflate data"))?,
        _ => {
            return Err(ZipError::UnsupportedArchive(
                "Compression method not supported",
            ));
        }
    };
    if data.len() != uncompressed_size {
        return Err(ZipError::InvalidArchive("Unexpected member size"));
    }
    if sofel_inflate::crc32(&data) != entry.crc32 {
        return Err(ZipError::InvalidArchive("Invalid checksum"));
    }
    Ok(ZipFile {
        data: Cursor::new(data),
        data_start,
        entry,
    })
}

/// One member, read and checked.
#[derive(Debug)]
pub struct ZipFile {
    entry: Entry,
    data_start: u64,
    data: Cursor<Vec<u8>>,
}

impl ZipFile {
    pub fn name(&self) -> &str {
        &self.entry.name
    }

    /// A name ending in `/` or `\` is a directory.
    pub fn is_dir(&self) -> bool {
        self.entry.name.ends_with(['/', '\\'])
    }

    pub fn is_file(&self) -> bool {
        !self.is_dir()
    }

    /// The Unix mode from the external attributes, as zip 0.6.6 reports it.
    pub fn unix_mode(&self) -> Option<u32> {
        let attributes = self.entry.external_attributes;
        match self.entry.system {
            _ if attributes == 0 => None,
            UNIX => Some(attributes >> 16),
            DOS => {
                let mode = if attributes & 0x10 != 0 {
                    0o040775
                } else {
                    0o100664
                };
                Some(if attributes & 0x01 != 0 {
                    mode & 0o170555
                } else {
                    mode
                })
            }
            _ => None,
        }
    }

    pub fn header_start(&self) -> u64 {
        self.entry.header_start
    }

    pub fn data_start(&self) -> u64 {
        self.data_start
    }
}

impl Read for ZipFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.data.read(buf)
    }
}

const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
    'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
    'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕',
    '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐',
    '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±',
    '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

/// Decodes a name without the UTF-8 flag as code page 437.
fn cp437(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| {
            if byte < 0x80 {
                char::from(byte)
            } else {
                CP437_HIGH[usize::from(byte - 0x80)]
            }
        })
        .collect()
}

struct Written {
    name: String,
    method: CompressionMethod,
    crc32: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    header_start: u64,
}

impl Written {
    fn flags(&self) -> u16 {
        if self.name.is_ascii() { 0 } else { FLAG_UTF8 }
    }

    fn zip64(&self) -> bool {
        self.header_start >= u64::from(MARK32)
    }
}

/// Writes a ZIP archive; call `finish` to write the central directory.
pub struct ZipWriter<W: Write + Seek> {
    inner: Option<W>,
    written: Vec<Written>,
    current: Option<(String, write::FileOptions, Vec<u8>)>,
}

impl<W: Write + Seek> ZipWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner: Some(inner),
            written: Vec::new(),
            current: None,
        }
    }

    /// Starts a member, first writing the previous member.
    pub fn start_file(
        &mut self,
        name: impl Into<String>,
        options: write::FileOptions,
    ) -> ZipResult<()> {
        let name = name.into();
        if u16::try_from(name.len()).is_err() {
            return Err(ZipError::UnsupportedArchive("The member name is too long"));
        }
        if options.permissions != REGULAR_FILE & 0o777 {
            return Err(ZipError::UnsupportedArchive(
                "Only 0o644 permissions are supported",
            ));
        }
        self.write_current()?;
        self.current = Some((name, options, Vec::new()));
        Ok(())
    }

    fn inner(&mut self) -> ZipResult<&mut W> {
        self.inner.as_mut().ok_or(ZipError::UnsupportedArchive(
            "The archive is already finished",
        ))
    }

    fn write_current(&mut self) -> ZipResult<()> {
        let Some((name, options, data)) = self.current.take() else {
            return Ok(());
        };
        let too_large = || ZipError::UnsupportedArchive("A member of 4 GiB or more");
        let size = |length: usize| {
            u32::try_from(length)
                .ok()
                .filter(|length| *length != MARK32)
                .ok_or_else(too_large)
        };
        let crc32 = sofel_inflate::crc32(&data);
        let uncompressed_size = size(data.len())?;
        let compressed = match options.method {
            CompressionMethod::Stored => data,
            CompressionMethod::Deflated => crate::deflate::compress(&data),
        };
        let inner = self.inner()?;
        let written = Written {
            crc32,
            compressed_size: size(compressed.len())?,
            uncompressed_size,
            header_start: inner.stream_position()?,
            method: options.method,
            name,
        };
        let header = [
            &LOCAL.to_le_bytes()[..],
            &VERSION_DEFLATE.to_le_bytes(),
            &written.flags().to_le_bytes(),
            &written.method.code().to_le_bytes(),
            &0u16.to_le_bytes(),
            &DOS_EPOCH_DATE.to_le_bytes(),
            &written.crc32.to_le_bytes(),
            &written.compressed_size.to_le_bytes(),
            &written.uncompressed_size.to_le_bytes(),
            &(written.name.len() as u16).to_le_bytes(),
            &0u16.to_le_bytes(),
            written.name.as_bytes(),
        ]
        .concat();
        inner.write_all(&header)?;
        inner.write_all(&compressed)?;
        self.written.push(written);
        Ok(())
    }

    /// Writes the last member, the central directory and the end records.
    pub fn finish(&mut self) -> ZipResult<W> {
        self.write_current()?;
        let mut inner = self.inner.take().ok_or(ZipError::UnsupportedArchive(
            "The archive is already finished",
        ))?;
        let directory_start = inner.stream_position()?;
        let directory = self
            .written
            .iter()
            .flat_map(central_record)
            .collect::<Vec<_>>();
        inner.write_all(&directory)?;
        let directory_end = inner.stream_position()?;
        let directory_size = directory_end - directory_start;
        let count = self.written.len() as u64;
        let zip64 = self.written.iter().any(Written::zip64)
            || directory_start >= u64::from(MARK32)
            || directory_size >= u64::from(MARK32)
            || count >= u64::from(MARK16);
        if zip64 {
            let record = [
                &ZIP64_END.to_le_bytes()[..],
                &44u64.to_le_bytes(),
                &VERSION_MADE_BY.to_le_bytes(),
                &VERSION_ZIP64.to_le_bytes(),
                &0u32.to_le_bytes(),
                &0u32.to_le_bytes(),
                &count.to_le_bytes(),
                &count.to_le_bytes(),
                &directory_size.to_le_bytes(),
                &directory_start.to_le_bytes(),
                &ZIP64_LOCATOR.to_le_bytes(),
                &0u32.to_le_bytes(),
                &directory_end.to_le_bytes(),
                &1u32.to_le_bytes(),
            ]
            .concat();
            inner.write_all(&record)?;
        }
        let clamp16 = |value: u64| value.min(u64::from(MARK16)) as u16;
        let clamp32 = |value: u64| value.min(u64::from(MARK32)) as u32;
        let end = [
            &END.to_le_bytes()[..],
            &0u16.to_le_bytes(),
            &0u16.to_le_bytes(),
            &clamp16(count).to_le_bytes(),
            &clamp16(count).to_le_bytes(),
            &clamp32(directory_size).to_le_bytes(),
            &clamp32(directory_start).to_le_bytes(),
            &0u16.to_le_bytes(),
        ]
        .concat();
        inner.write_all(&end)?;
        inner.flush()?;
        Ok(inner)
    }
}

fn central_record(written: &Written) -> Vec<u8> {
    let zip64 = written.zip64();
    let extra = if zip64 {
        [
            &ZIP64_EXTRA.to_le_bytes()[..],
            &8u16.to_le_bytes(),
            &written.header_start.to_le_bytes(),
        ]
        .concat()
    } else {
        Vec::new()
    };
    let version_needed = if zip64 {
        VERSION_ZIP64
    } else {
        VERSION_DEFLATE
    };
    let header_start = if zip64 {
        MARK32
    } else {
        written.header_start as u32
    };
    [
        &CENTRAL.to_le_bytes()[..],
        &VERSION_MADE_BY.to_le_bytes(),
        &version_needed.to_le_bytes(),
        &written.flags().to_le_bytes(),
        &written.method.code().to_le_bytes(),
        &0u16.to_le_bytes(),
        &DOS_EPOCH_DATE.to_le_bytes(),
        &written.crc32.to_le_bytes(),
        &written.compressed_size.to_le_bytes(),
        &written.uncompressed_size.to_le_bytes(),
        &(written.name.len() as u16).to_le_bytes(),
        &(extra.len() as u16).to_le_bytes(),
        &0u16.to_le_bytes(),
        &0u16.to_le_bytes(),
        &0u16.to_le_bytes(),
        &(REGULAR_FILE << 16).to_le_bytes(),
        &header_start.to_le_bytes(),
        written.name.as_bytes(),
        &extra,
    ]
    .concat()
}

impl<W: Write + Seek> Write for ZipWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &mut self.current {
            Some((_, _, data)) => {
                data.extend_from_slice(buf);
                Ok(buf.len())
            }
            None => Err(io::Error::other("No archive member has been started")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod adr0052 {
    use super::*;

    #[test]
    fn adr0052_i6_read_at_rejects_a_length_one_past_the_available_bytes() {
        let mut input = Cursor::new(b"abc");
        assert_eq!(read_at(&mut input, 1, 2).unwrap(), b"bc");
        assert!(matches!(
            read_at(&mut input, 1, 3),
            Err(ZipError::InvalidArchive(_))
        ));
    }
}
