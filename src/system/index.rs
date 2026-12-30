use crate::embedded_license::{EmbeddedLicense, EmbeddedName, EmbeddingFlags, LicenseStatus};
use crate::{LicenseKind, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufReader, BufWriter, Write},
    path::Path,
};

const FORMAT_VERSION: u32 = 1;
pub(super) type Entries = BTreeMap<String, Entry>;

#[derive(Deserialize, Serialize)]
struct Index {
    format_version: u32,
    ktav_version: String,
    files: Entries,
}

// JSON object keys must be strings. Hex encoding preserves non-UTF-8 paths.
pub(super) fn path_key(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    path.as_os_str()
        .as_encoded_bytes()
        .iter()
        .flat_map(|byte| [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]])
        .map(char::from)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Stamp {
    dev: u64,
    inode: u64,
    size: u64,
    mtime: i64,
    mtime_nanos: i64,
    ctime: i64,
    ctime_nanos: i64,
}

impl Stamp {
    pub(super) fn of(metadata: &fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            metadata.is_file().then(|| Self {
                dev: metadata.dev(),
                inode: metadata.ino(),
                size: metadata.size(),
                mtime: metadata.mtime(),
                mtime_nanos: metadata.mtime_nsec(),
                ctime: metadata.ctime(),
                ctime_nanos: metadata.ctime_nsec(),
            })
        }
        #[cfg(not(unix))]
        {
            let _ = metadata;
            None
        }
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Entry {
    pub(super) stamp: Stamp,
    pub(super) sha256: String,
    pub(super) faces: Vec<Face>,
}

impl Entry {
    pub(super) fn matches(&self, stamp: &Stamp) -> bool {
        &self.stamp == stamp
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Face {
    pub(super) labels: [Option<String>; 3],
    pub(super) available: bool,
    pub(super) license: License,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct License {
    status: LicenseStatus,
    kind: Option<LicenseKind>,
    url: Vec<EmbeddedName>,
    fs_type: EmbeddingFlags,
    os2_version: Option<u16>,
    reserved_names_known: bool,
    multiple_faces: bool,
}

impl From<EmbeddedLicense> for License {
    fn from(license: EmbeddedLicense) -> Self {
        Self {
            status: license.status,
            kind: license.kind,
            url: license.url,
            fs_type: license.fs_type,
            os2_version: license.os2_version,
            reserved_names_known: license.reserved_names_known,
            multiple_faces: license.multiple_faces,
        }
    }
}

impl From<&License> for EmbeddedLicense {
    fn from(license: &License) -> Self {
        Self {
            status: license.status,
            kind: license.kind,
            description: Vec::new(),
            url: license.url.clone(),
            copyright: Vec::new(),
            fs_type: license.fs_type,
            os2_version: license.os2_version,
            reserved_names_known: license.reserved_names_known,
            multiple_faces: license.multiple_faces,
            internal_conflict: false,
            invalid_spdx: false,
            known_conflict: false,
        }
    }
}

pub(super) fn read(path: &Path) -> Entries {
    let read_index = || {
        let file = fs::File::open(path).ok()?;
        let index: Index = serde_json::from_reader(BufReader::new(file)).ok()?;
        (index.format_version == FORMAT_VERSION && index.ktav_version == env!("CARGO_PKG_VERSION"))
            .then_some(index.files)
    };
    read_index().unwrap_or_default()
}

pub(super) fn write(path: &Path, files: Entries) -> Result<()> {
    let directory = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(directory)?;
    let mut temp = crate::tempfile::NamedTempFile::new_in(directory)?;
    let index = Index {
        format_version: FORMAT_VERSION,
        ktav_version: env!("CARGO_PKG_VERSION").into(),
        files,
    };
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        serde_json::to_writer(&mut writer, &index)?;
        writer.flush()?;
    }
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adr0041_i2_the_path_and_every_stamp_field_must_match() {
        let stamp = Stamp {
            dev: 0,
            inode: 0,
            size: 0,
            mtime: 0,
            mtime_nanos: 0,
            ctime: 0,
            ctime_nanos: 0,
        };
        let file = Entry {
            stamp: stamp.clone(),
            sha256: String::new(),
            faces: Vec::new(),
        };
        let path = Path::new("/fonts/a");
        let entries = Entries::from([(path_key(path), file)]);
        let matches = |path: &Path, stamp: &Stamp| {
            entries
                .get(&path_key(path))
                .is_some_and(|file| file.matches(stamp))
        };
        assert!(matches(path, &stamp));
        assert!(!matches(Path::new("/fonts/b"), &stamp));
        for changed in [
            Stamp {
                dev: 1,
                ..stamp.clone()
            },
            Stamp {
                inode: 1,
                ..stamp.clone()
            },
            Stamp {
                size: 1,
                ..stamp.clone()
            },
            Stamp {
                mtime: 1,
                ..stamp.clone()
            },
            Stamp {
                mtime_nanos: 1,
                ..stamp.clone()
            },
            Stamp {
                ctime: 1,
                ..stamp.clone()
            },
            Stamp {
                ctime_nanos: 1,
                ..stamp
            },
        ] {
            assert!(!matches(path, &changed));
        }
    }
}
