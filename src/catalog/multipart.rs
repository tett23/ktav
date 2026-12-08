use super::{AssetResponse, catalog_error, check_digest, network_error, read_bounded};
use crate::sha256::{self as sha, Sha256};
use crate::{Error, Result};
use serde::Deserialize;
use std::io::{Read, Write};

const SCHEMA: u32 = 1;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_PARTS: usize = 1024;
const PART_SIZE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    schema: u32,
    version: String,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    size: u64,
    sha256: String,
}

impl Manifest {
    /// Reads and checks `URL.parts.json` without requesting any part.
    pub(super) fn fetch(
        version: &str,
        url: &str,
        mut retrieve: impl FnMut(&str) -> AssetResponse,
    ) -> Result<Self> {
        let manifest_url = format!("{url}.parts.json");
        let bytes = read_bounded(
            retrieve(&manifest_url).map_err(network_error)?.body,
            MAX_MANIFEST_BYTES,
            &manifest_url,
        )?;
        let manifest: Self = serde_json::from_slice(&bytes)
            .map_err(|error| catalog_error(format!("Invalid catalog parts manifest: {error}")))?;
        if manifest.schema != SCHEMA || manifest.version != version {
            return Err(catalog_error("Unexpected catalog parts schema or version"));
        }
        if !(1..=MAX_PARTS).contains(&manifest.parts.len()) {
            return Err(catalog_error("The catalog parts count is outside 1..=1024"));
        }
        for part in &manifest.parts {
            if !(1..PART_SIZE_LIMIT).contains(&part.size) {
                return Err(catalog_error(
                    "A catalog part must be nonempty and smaller than 2 GiB",
                ));
            }
            check_digest(&part.sha256)?;
        }
        Ok(manifest)
    }

    /// The sum of the part sizes.
    pub(super) fn size(&self) -> u64 {
        self.parts.iter().map(|part| part.size).sum()
    }

    /// Writes the parts in order after checking each one, and returns the joined SHA-256.
    pub(super) fn copy_to(
        &self,
        url: &str,
        output: &mut impl Write,
        mut retrieve: impl FnMut(&str) -> AssetResponse,
    ) -> Result<String> {
        let mut joined_hash = Sha256::new();
        let mut block = [0; 64 * 1024];
        for (index, part) in self.parts.iter().enumerate() {
            let name = format!("part-{:04}", index + 1);
            let mut input = retrieve(&format!("{url}.{name}"))
                .map_err(network_error)?
                .body;
            let mut remaining = part.size;
            let mut hash = Sha256::new();
            while remaining != 0 {
                let limit = remaining.min(block.len() as u64) as usize;
                let read = input.read(&mut block[..limit])?;
                if read == 0 {
                    return Err(catalog_error(format!(
                        "Catalog {name} is shorter than {} bytes",
                        part.size
                    )));
                }
                let bytes = &block[..read];
                output.write_all(bytes)?;
                hash.update(bytes);
                joined_hash.update(bytes);
                remaining -= read as u64;
            }
            if input.read(&mut block[..1])? != 0 {
                return Err(catalog_error(format!(
                    "Catalog {name} is longer than {} bytes",
                    part.size
                )));
            }
            if sha::hex(hash.finalize()) != part.sha256 {
                return Err(Error::new(
                    "hash_mismatch",
                    format!("Catalog {name} SHA-256 mismatch"),
                ));
            }
        }
        Ok(sha::hex(joined_hash.finalize()))
    }
}
