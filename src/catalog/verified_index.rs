use super::search_index::Fingerprint;
use super::{Index, catalog_error};
use crate::Result;
use crate::sha256;
use crate::tempfile::NamedTempFile;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
};

const MAGIC: [u8; 8] = *b"KTAVVIDX";
const FORMAT_VERSION: u32 = 1;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_PAYLOAD_BYTES: usize = 512 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct VerifiedIndexHeader {
    magic: [u8; 8],
    format_version: u32,
    catalog: Fingerprint,
    payload_sha256: [u8; 32],
    payload_len: u64,
}

fn cache_path(state_dir: &Path) -> PathBuf {
    state_dir.join("catalog/verified-index.v1")
}

/// Loads a cached verified catalog index if its fingerprint and SHA-256 match.
pub(super) fn load(state_dir: &Path, fingerprint: &Fingerprint) -> Option<Index> {
    let file = File::open(cache_path(state_dir)).ok()?;
    let file_length = file.metadata().ok()?.len();
    let mut reader = BufReader::new(file);

    let mut header_len_bytes = [0u8; 8];
    reader.read_exact(&mut header_len_bytes).ok()?;
    let header_len = usize::try_from(u64::from_le_bytes(header_len_bytes)).ok()?;
    if header_len > MAX_HEADER_BYTES {
        return None;
    }
    let data_offset = (header_len as u64).checked_add(8)?;
    if data_offset > file_length {
        return None;
    }

    let mut header_bytes = vec![0u8; header_len];
    reader.read_exact(&mut header_bytes).ok()?;
    let header: VerifiedIndexHeader = serde_json::from_slice(&header_bytes).ok()?;
    if header.magic != MAGIC
        || header.format_version != FORMAT_VERSION
        || &header.catalog != fingerprint
        || header.payload_len > MAX_PAYLOAD_BYTES as u64
    {
        return None;
    }
    if data_offset.checked_add(header.payload_len)? != file_length {
        return None;
    }

    let payload_len = usize::try_from(header.payload_len).ok()?;
    let mut payload = vec![0u8; payload_len];
    reader.read_exact(&mut payload).ok()?;
    if sha256::digest(&payload) != header.payload_sha256 {
        return None;
    }

    serde_json::from_slice(&payload).ok()
}

/// Atomically writes a verified catalog index cache via a temporary file.
pub(super) fn store(state_dir: &Path, fingerprint: &Fingerprint, index: &Index) -> Result<()> {
    let payload = serde_json::to_vec(index).map_err(|error| catalog_error(error.to_string()))?;
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(catalog_error("The verified catalog index is too large"));
    }
    let header = VerifiedIndexHeader {
        magic: MAGIC,
        format_version: FORMAT_VERSION,
        catalog: fingerprint.clone(),
        payload_sha256: sha256::digest(&payload),
        payload_len: payload.len() as u64,
    };
    let header_bytes =
        serde_json::to_vec(&header).map_err(|error| catalog_error(error.to_string()))?;
    if header_bytes.len() > MAX_HEADER_BYTES {
        return Err(catalog_error(
            "The verified catalog index header is too large",
        ));
    }

    let catalog_dir = state_dir.join("catalog");
    fs::create_dir_all(&catalog_dir)?;
    let mut staged = NamedTempFile::new_in(&catalog_dir)?;
    staged.write_all(&(header_bytes.len() as u64).to_le_bytes())?;
    staged.write_all(&header_bytes)?;
    staged.write_all(&payload)?;
    staged.as_file().sync_all()?;
    staged
        .persist(cache_path(state_dir))
        .map_err(|error| error.error)?;
    Ok(())
}
