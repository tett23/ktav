use super::binary::{decode_font_info_slice, encode_font_info};
use super::{Catalog, active_path, catalog_error};
use crate::tempfile::NamedTempFile;
use crate::{FontInfo, Origin, Result};
use std::{
    fs::{self, File, Metadata},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
};

const MAGIC: [u8; 8] = *b"KTAVSIDX";
const FORMAT_VERSION: u32 = 2;
pub(super) const FINGERPRINT_BYTES: usize = 40;
const HEADER_PREFIX_BYTES: usize = 8 + 4 + FINGERPRINT_BYTES + 8;
const MIN_ROW_BYTES: usize = 4 + 8 + 4;
const MAX_HEADER_BYTES: usize = 64 * 1024 * 1024;
const MAX_ROW_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Fingerprint {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
}

impl Fingerprint {
    pub(super) fn to_bytes(&self) -> [u8; FINGERPRINT_BYTES] {
        let mut bytes = [0u8; FINGERPRINT_BYTES];
        bytes[0..8].copy_from_slice(&self.device.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.inode.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.size.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.modified.0.to_le_bytes());
        bytes[32..40].copy_from_slice(&self.modified.1.to_le_bytes());
        bytes
    }

    pub(super) fn from_bytes(bytes: &[u8; FINGERPRINT_BYTES]) -> Self {
        Self {
            device: u64::from_le_bytes(bytes[0..8].try_into().unwrap()),
            inode: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            size: u64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            modified: (
                i64::from_le_bytes(bytes[24..32].try_into().unwrap()),
                i64::from_le_bytes(bytes[32..40].try_into().unwrap()),
            ),
        }
    }
}

#[cfg(unix)]
impl From<Metadata> for Fingerprint {
    fn from(metadata: Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        }
    }
}

#[cfg(not(unix))]
impl From<Metadata> for Fingerprint {
    fn from(metadata: Metadata) -> Self {
        Self {
            device: 0,
            inode: 0,
            size: metadata.len(),
            modified: metadata
                .modified()
                .ok()
                .map_or((0, 0), system_time_to_timestamp),
        }
    }
}

#[cfg(any(not(unix), test))]
fn system_time_to_timestamp(time: std::time::SystemTime) -> (i64, i64) {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => (
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
            i64::from(duration.subsec_nanos()),
        ),
        Err(error) => {
            let duration = error.duration();
            (
                -i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
                -i64::from(duration.subsec_nanos()),
            )
        }
    }
}

struct Row {
    name: String,
    offset: u64,
    length: u32,
}

pub(crate) struct SearchIndex {
    index: BufReader<File>,
    rows: Vec<Row>,
    data_offset: u64,
}

fn index_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir.join("search-index.v2")
}

fn read_u32_le(reader: &mut impl Read) -> Option<u32> {
    let mut bytes = [0u8; 4];
    reader.read_exact(&mut bytes).ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64_le(reader: &mut impl Read) -> Option<u64> {
    let mut bytes = [0u8; 8];
    reader.read_exact(&mut bytes).ok()?;
    Some(u64::from_le_bytes(bytes))
}

impl SearchIndex {
    pub(crate) fn open_dir(catalog_dir: &Path) -> Option<Self> {
        if catalog_dir.as_os_str().is_empty() || !fs::metadata(catalog_dir).ok()?.is_dir() {
            return None;
        }
        let fingerprint =
            Fingerprint::from(File::open(active_path(catalog_dir)).ok()?.metadata().ok()?);
        let path = index_path(catalog_dir);
        if !fs::symlink_metadata(&path).ok()?.file_type().is_file() {
            return None;
        }
        let file = File::open(&path).ok()?;
        let file_length = file.metadata().ok()?.len();
        if file_length < HEADER_PREFIX_BYTES as u64 {
            return None;
        }
        let mut index = BufReader::new(file);
        let mut prefix = [0u8; HEADER_PREFIX_BYTES];
        index.read_exact(&mut prefix).ok()?;
        if prefix[0..8] != MAGIC {
            return None;
        }
        let format_version = u32::from_le_bytes(prefix[8..12].try_into().ok()?);
        if format_version != FORMAT_VERSION {
            return None;
        }
        let catalog = Fingerprint::from_bytes(prefix[12..52].try_into().ok()?);
        if catalog != fingerprint {
            return None;
        }
        let row_count = u64::from_le_bytes(prefix[52..60].try_into().ok()?);
        let max_rows = (MAX_HEADER_BYTES - HEADER_PREFIX_BYTES) / MIN_ROW_BYTES;
        if row_count > max_rows as u64 {
            return None;
        }
        let min_total = (HEADER_PREFIX_BYTES as u64)
            .checked_add(row_count.checked_mul(MIN_ROW_BYTES as u64)?)?;
        if min_total > file_length {
            return None;
        }

        let row_count = usize::try_from(row_count).ok()?;
        let mut rows = Vec::with_capacity(row_count);
        let mut header_bytes = HEADER_PREFIX_BYTES;
        let mut expected_offset = 0_u64;
        for _ in 0..row_count {
            let name_len = read_u32_le(&mut index)? as usize;
            header_bytes = header_bytes
                .checked_add(MIN_ROW_BYTES)?
                .checked_add(name_len)?;
            if header_bytes > MAX_HEADER_BYTES || (header_bytes as u64) > file_length {
                return None;
            }
            let mut name_bytes = vec![0u8; name_len];
            index.read_exact(&mut name_bytes).ok()?;
            let name = String::from_utf8(name_bytes).ok()?;
            let offset = read_u64_le(&mut index)?;
            let length = read_u32_le(&mut index)?;
            if offset != expected_offset || length == 0 || length as usize > MAX_ROW_BYTES {
                return None;
            }
            expected_offset = expected_offset.checked_add(u64::from(length))?;
            rows.push(Row {
                name,
                offset,
                length,
            });
        }
        let data_offset = header_bytes as u64;
        if expected_offset != file_length.checked_sub(data_offset)? {
            return None;
        }
        Some(Self {
            index,
            rows,
            data_offset,
        })
    }

    /// Returns how many matches were consumed, including those before the range.
    pub(crate) fn visit(
        &mut self,
        query: Option<&str>,
        range: Range<usize>,
        mut visit: impl FnMut(FontInfo) -> Result<()>,
    ) -> Result<usize> {
        let query = query.unwrap_or("").trim().to_lowercase();
        let mut consumed = 0;
        let mut position = self.index.stream_position()?;
        for row in self
            .rows
            .iter()
            .filter(|row| row.name.contains(&query))
            .take(range.end)
        {
            consumed += 1;
            if consumed <= range.start {
                continue;
            }
            let target = self.data_offset + row.offset;
            if position != target {
                self.index.seek(SeekFrom::Start(target))?;
            }
            let mut bytes = vec![0; row.length as usize];
            self.index.read_exact(&mut bytes)?;
            position = target + u64::from(row.length);
            let font = decode_font_info_slice(&bytes)
                .map_err(|error| catalog_error(format!("Invalid cached catalog row: {error}")))?;
            if font.origin != Origin::Catalog || normalized_name(&font) != row.name {
                return Err(catalog_error(
                    "A cached catalog row does not match its index",
                ));
            }
            visit(font)?;
        }
        Ok(consumed)
    }
}

pub(super) fn build(catalog_dir: &Path) -> Result<usize> {
    let input = File::open(active_path(catalog_dir))?;
    let fingerprint = Fingerprint::from(input.metadata()?);
    let catalog = Catalog::from_file(input.try_clone()?)?;
    if Fingerprint::from(input.metadata()?) != fingerprint {
        return Err(catalog_error(
            "The catalog changed while building its search index",
        ));
    }
    write_index(catalog_dir, fingerprint, catalog.fonts())
}

#[cfg_attr(target_os = "wasi", allow(dead_code))]
pub(super) fn refresh(catalog_dir: &Path, installed: &File, fonts: &[FontInfo]) -> Result<usize> {
    write_index(catalog_dir, installed.metadata()?.into(), fonts)
}

pub(super) fn write_index(
    catalog_dir: &Path,
    fingerprint: Fingerprint,
    fonts: &[FontInfo],
) -> Result<usize> {
    let path = index_path(catalog_dir);
    fs::create_dir_all(catalog_dir)?;
    let mut staged = NamedTempFile::new_in(catalog_dir)?;
    let mut payload = Vec::new();
    let mut header = Vec::with_capacity(HEADER_PREFIX_BYTES + fonts.len() * 32);
    header.extend_from_slice(&MAGIC);
    header.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    header.extend_from_slice(&fingerprint.to_bytes());
    header.extend_from_slice(&(fonts.len() as u64).to_le_bytes());

    for font in fonts {
        let offset = payload.len();
        encode_font_info(&mut payload, font)?;
        let length = payload.len() - offset;
        if length > MAX_ROW_BYTES {
            return Err(catalog_error("A catalog search row is too large"));
        }
        let name = normalized_name(font);
        let name_len = u32::try_from(name.len())
            .map_err(|_| catalog_error("The catalog search index header is too large"))?;
        header.extend_from_slice(&name_len.to_le_bytes());
        header.extend_from_slice(name.as_bytes());
        header.extend_from_slice(&(offset as u64).to_le_bytes());
        header.extend_from_slice(&(length as u32).to_le_bytes());
        if header.len() > MAX_HEADER_BYTES {
            return Err(catalog_error(
                "The catalog search index header is too large",
            ));
        }
    }
    staged.write_all(&header)?;
    staged.write_all(&payload)?;
    staged.as_file().sync_all()?;
    staged.persist(path).map_err(|error| error.error)?;
    Ok(fonts.len())
}

fn normalized_name(font: &FontInfo) -> String {
    format!("{} {}", font.family, font.style).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentRole, LicenseDocument, LicenseKind};
    use std::time::{Duration, SystemTime};

    #[cfg(unix)]
    #[test]
    fn adr0073_i1_fingerprint_ignores_ctime() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.zip");
        fs::write(&path, b"catalog-bytes").unwrap();

        let original_fp = Fingerprint::from(fs::metadata(&path).unwrap());

        // Change permissions to update ctime without changing content or mtime.
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o600);
        fs::set_permissions(&path, perms).unwrap();
        let chmod_fp = Fingerprint::from(fs::metadata(&path).unwrap());
        assert_eq!(chmod_fp, original_fp);

        // Changing modified time changes the fingerprint.
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        drop(file);
        let mtime_fp = Fingerprint::from(fs::metadata(&path).unwrap());
        assert_ne!(mtime_fp, original_fp);

        // Changing size changes the fingerprint.
        fs::write(&path, b"catalog-bytes-extended").unwrap();
        let size_fp = Fingerprint::from(fs::metadata(&path).unwrap());
        assert_ne!(size_fp, mtime_fp);
    }

    #[test]
    fn adr0076_i2_windows_fingerprint_tracks_size_and_mtime() {
        let dir = crate::tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.zip");
        fs::write(&path, b"catalog-bytes").unwrap();

        let snapshot = |meta: &Metadata| Fingerprint {
            device: 0,
            inode: 0,
            size: meta.len(),
            modified: meta
                .modified()
                .ok()
                .map_or((0, 0), system_time_to_timestamp),
        };

        let meta1 = fs::metadata(&path).unwrap();
        let fp1 = snapshot(&meta1);
        assert_eq!(fp1, snapshot(&meta1));
        assert_eq!(Fingerprint::from_bytes(&fp1.to_bytes()), fp1);

        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        drop(file);
        let fp2 = snapshot(&fs::metadata(&path).unwrap());
        assert_ne!(fp2, fp1);

        fs::write(&path, b"catalog-bytes-extended").unwrap();
        let fp3 = snapshot(&fs::metadata(&path).unwrap());
        assert_ne!(fp3, fp2);
    }

    #[test]
    fn adr0074_i3_search_index_rejects_corrupt_binary_headers_and_rows() {
        let dir = crate::tempfile::tempdir().unwrap();
        fs::write(active_path(dir.path()), b"zip-placeholder").unwrap();
        let fp = Fingerprint::from(fs::metadata(active_path(dir.path())).unwrap());
        let font = FontInfo {
            id: "catalog:ex:reg".into(),
            origin: Origin::Catalog,
            family: "Example".into(),
            style: "Regular".into(),
            version: None,
            source: Some("src".into()),
            source_url: None,
            path: PathBuf::from("fonts/example.ttf"),
            face: 0,
            sha256: "abc".into(),
            licenses: vec![LicenseDocument {
                path: PathBuf::from("legal/OFL.txt"),
                sha256: "def".into(),
                role: DocumentRole::License,
            }],
            license_kind: Some(LicenseKind::Ofl11),
            license_unconfirmed: false,
            available: true,
        };
        write_index(dir.path(), fp, &[font]).unwrap();
        let path = index_path(dir.path());
        let valid = fs::read(&path).unwrap();

        // Excessive row_count
        let mut bad_rows = valid.clone();
        bad_rows[52..60].copy_from_slice(&u64::MAX.to_le_bytes());
        fs::write(&path, &bad_rows).unwrap();
        assert!(SearchIndex::open_dir(dir.path()).is_none());

        // Invalid UTF-8 in row name (after 60-byte prefix + 4-byte name_len)
        let mut bad_utf8_name = valid.clone();
        bad_utf8_name[64] = 0xff;
        fs::write(&path, &bad_utf8_name).unwrap();
        assert!(SearchIndex::open_dir(dir.path()).is_none());

        // Trailing extra byte
        let mut trailing = valid.clone();
        trailing.push(0);
        fs::write(&path, &trailing).unwrap();
        assert!(SearchIndex::open_dir(dir.path()).is_none());

        // Corrupt row payload UTF-8 -> open succeeds, visit returns Err without panic
        let mut bad_row_payload = valid.clone();
        let last = bad_row_payload.len() - 1;
        bad_row_payload[last - 3] = 0xff;
        fs::write(&path, &bad_row_payload).unwrap();
        if let Some(mut opened) = SearchIndex::open_dir(dir.path()) {
            assert!(opened.visit(None, 0..10, |_| Ok(())).is_err());
        }
    }
}
