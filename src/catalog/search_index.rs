use super::{Catalog, active_path, catalog_error};
use crate::tempfile::NamedTempFile;
use crate::{FontInfo, Origin, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, Metadata},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    ops::Range,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const MAX_HEADER_BYTES: usize = 64 * 1024 * 1024;
const MAX_ROW_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub(super) struct Fingerprint {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
}

impl From<Metadata> for Fingerprint {
    fn from(metadata: Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Row {
    name: String,
    offset: u64,
    length: u32,
}

#[derive(Deserialize, Serialize)]
struct Header {
    catalog: Fingerprint,
    rows: Vec<Row>,
}

pub(crate) struct SearchIndex {
    index: BufReader<File>,
    header: Header,
    data_offset: u64,
}

fn index_path(state: &Path) -> PathBuf {
    state.join("catalog/search-index.v1")
}

impl SearchIndex {
    pub(crate) fn open(state: &Path) -> Option<Self> {
        let fingerprint = Fingerprint::from(File::open(active_path(state)).ok()?.metadata().ok()?);
        let file = File::open(index_path(state)).ok()?;
        let file_length = file.metadata().ok()?.len();
        let mut index = BufReader::new(file);
        let mut length = [0; 8];
        index.read_exact(&mut length).ok()?;
        let length = usize::try_from(u64::from_le_bytes(length)).ok()?;
        if length > MAX_HEADER_BYTES {
            return None;
        }
        let data_offset = length as u64 + 8;
        if data_offset > file_length {
            return None;
        }
        let mut header_bytes = vec![0; length];
        index.read_exact(&mut header_bytes).ok()?;
        let header: Header = serde_json::from_slice(&header_bytes).ok()?;
        if header.catalog != fingerprint {
            return None;
        }
        let mut offset = 0_u64;
        for row in &header.rows {
            if row.offset != offset || row.length == 0 || row.length as usize > MAX_ROW_BYTES {
                return None;
            }
            offset = offset.checked_add(u64::from(row.length))?;
        }
        if offset != file_length - data_offset {
            return None;
        }
        Some(Self {
            index,
            header,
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
            .header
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
            let font: FontInfo = serde_json::from_slice(&bytes)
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

pub(super) fn build(state: &Path) -> Result<usize> {
    let input = File::open(active_path(state))?;
    let fingerprint = Fingerprint::from(input.metadata()?);
    let catalog = Catalog::from_file(input.try_clone()?)?;
    if Fingerprint::from(input.metadata()?) != fingerprint {
        return Err(catalog_error(
            "The catalog changed while building its search index",
        ));
    }
    write_index(state, fingerprint, catalog.fonts())
}

pub(super) fn refresh(state: &Path, installed: &File, fonts: &[FontInfo]) -> Result<usize> {
    write_index(state, installed.metadata()?.into(), fonts)
}

pub(super) fn write_index(
    state: &Path,
    fingerprint: Fingerprint,
    fonts: &[FontInfo],
) -> Result<usize> {
    let path = index_path(state);
    fs::create_dir_all(state.join("catalog"))?;
    let mut staged = NamedTempFile::new_in(state.join("catalog"))?;
    let mut payload = Vec::new();
    let mut rows = Vec::with_capacity(fonts.len());
    for font in fonts {
        let offset = payload.len();
        serde_json::to_writer(&mut payload, font)
            .map_err(|error| catalog_error(error.to_string()))?;
        let length = payload.len() - offset;
        if length > MAX_ROW_BYTES {
            return Err(catalog_error("A catalog search row is too large"));
        }
        rows.push(Row {
            name: normalized_name(font),
            offset: offset as u64,
            length: length as u32,
        });
    }
    let header = serde_json::to_vec(&Header {
        catalog: fingerprint,
        rows,
    })
    .map_err(|error| catalog_error(error.to_string()))?;
    if header.len() > MAX_HEADER_BYTES {
        return Err(catalog_error(
            "The catalog search index header is too large",
        ));
    }
    staged.write_all(&(header.len() as u64).to_le_bytes())?;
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
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, SystemTime};

    #[test]
    fn adr0073_i1_fingerprint_ignores_ctime() {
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
    fn adr0073_i2_legacy_fingerprint_json_deserializes() {
        let legacy_json = r#"{"device":1,"inode":2,"size":3,"modified":[4,5],"changed":[6,7]}"#;
        let parsed: Fingerprint = serde_json::from_str(legacy_json).unwrap();
        let expected = Fingerprint {
            device: 1,
            inode: 2,
            size: 3,
            modified: (4, 5),
        };
        assert_eq!(parsed, expected);
    }
}
