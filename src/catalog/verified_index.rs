use super::binary::{
    Decoder, MAX_COLLECTION_ITEMS, MAX_STR_BYTES, decode_font_info, encode_font_info, write_count,
    write_option, write_str, write_u32,
};
use super::search_index::{FINGERPRINT_BYTES, Fingerprint};
use super::{Asset, Index, Provenance, catalog_error};
use crate::Result;
use crate::sha256;
use crate::tempfile::NamedTempFile;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
};

const MAGIC: [u8; 8] = *b"KTAVVIDX";
const FORMAT_VERSION: u32 = 2;
const HEADER_BYTES: usize = 8 + 4 + FINGERPRINT_BYTES + 32 + 8;
const MAX_PAYLOAD_BYTES: usize = 512 * 1024 * 1024;

fn cache_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir.join("verified-index.v2")
}

fn encode_provenance(out: &mut Vec<u8>, provenance: &Provenance) -> Result<()> {
    write_str(out, &provenance.source)?;
    write_str(out, &provenance.release)?;
    write_str(out, &provenance.url)?;
    write_str(out, &provenance.archive_sha256)?;
    write_str(out, &provenance.member)?;
    Ok(())
}

fn decode_provenance(decoder: &mut Decoder<'_>) -> std::result::Result<Provenance, &'static str> {
    Ok(Provenance {
        source: decoder.read_str(MAX_STR_BYTES)?,
        release: decoder.read_str(MAX_STR_BYTES)?,
        url: decoder.read_str(MAX_STR_BYTES)?,
        archive_sha256: decoder.read_str(MAX_STR_BYTES)?,
        member: decoder.read_str(MAX_STR_BYTES)?,
    })
}

fn encode_index(index: &Index) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    write_u32(&mut out, index.schema);
    write_str(&mut out, &index.version)?;
    write_count(&mut out, index.fonts.len())?;
    for font in &index.fonts {
        encode_font_info(&mut out, font)?;
    }
    write_count(&mut out, index.assets.len())?;
    for (key, asset) in &index.assets {
        write_str(&mut out, key)?;
        write_str(&mut out, &asset.sha256)?;
        encode_provenance(&mut out, &asset.provenance)?;
    }
    write_option(&mut out, index.upstream_sha256.as_ref(), |buf, value| {
        write_str(buf, value)
    })?;
    Ok(out)
}

fn decode_index(bytes: &[u8]) -> std::result::Result<Index, &'static str> {
    let mut decoder = Decoder::new(bytes);
    let schema = decoder.read_u32()?;
    let version = decoder.read_str(MAX_STR_BYTES)?;
    let fonts = decoder.read_vec(MAX_COLLECTION_ITEMS, 40, decode_font_info)?;
    let asset_count = decoder.read_u32()? as usize;
    if asset_count > MAX_COLLECTION_ITEMS {
        return Err("asset count exceeds limit in binary cache");
    }
    if asset_count.saturating_mul(28) > decoder.remaining() {
        return Err("truncated asset table in binary cache");
    }
    let mut assets = BTreeMap::new();
    for _ in 0..asset_count {
        let key = decoder.read_str(MAX_STR_BYTES)?;
        let sha256 = decoder.read_str(MAX_STR_BYTES)?;
        let provenance = decode_provenance(&mut decoder)?;
        assets.insert(key, Asset { sha256, provenance });
    }
    let upstream_sha256 = decoder.read_option(|d| d.read_str(MAX_STR_BYTES))?;
    decoder.finish()?;
    Ok(Index {
        schema,
        version,
        fonts,
        assets,
        upstream_sha256,
    })
}

fn encode_header(fingerprint: &Fingerprint, payload: &[u8]) -> [u8; HEADER_BYTES] {
    let mut header = [0u8; HEADER_BYTES];
    header[0..8].copy_from_slice(&MAGIC);
    header[8..12].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    header[12..52].copy_from_slice(&fingerprint.to_bytes());
    header[52..84].copy_from_slice(&sha256::digest(payload));
    header[84..92].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    header
}

/// Loads a cached verified catalog index if its fingerprint and SHA-256 match.
pub(super) fn load(catalog_dir: &Path, fingerprint: &Fingerprint) -> Option<Index> {
    let path = cache_path(catalog_dir);
    if !fs::symlink_metadata(&path).ok()?.file_type().is_file() {
        return None;
    }
    let file = File::open(&path).ok()?;
    let file_length = file.metadata().ok()?.len();
    if file_length < HEADER_BYTES as u64 {
        return None;
    }
    let mut reader = BufReader::new(file);

    let mut header = [0u8; HEADER_BYTES];
    reader.read_exact(&mut header).ok()?;
    if header[0..8] != MAGIC {
        return None;
    }
    let format_version = u32::from_le_bytes(header[8..12].try_into().ok()?);
    if format_version != FORMAT_VERSION {
        return None;
    }
    let catalog = Fingerprint::from_bytes(header[12..52].try_into().ok()?);
    if &catalog != fingerprint {
        return None;
    }
    let payload_sha256: [u8; 32] = header[52..84].try_into().ok()?;
    let payload_len_u64 = u64::from_le_bytes(header[84..92].try_into().ok()?);
    if payload_len_u64 > MAX_PAYLOAD_BYTES as u64 {
        return None;
    }
    if (HEADER_BYTES as u64).checked_add(payload_len_u64)? != file_length {
        return None;
    }

    let payload_len = usize::try_from(payload_len_u64).ok()?;
    let mut payload = vec![0u8; payload_len];
    reader.read_exact(&mut payload).ok()?;
    if sha256::digest(&payload) != payload_sha256 {
        return None;
    }

    decode_index(&payload).ok()
}

/// Atomically writes a verified catalog index cache via a temporary file.
pub(super) fn store(catalog_dir: &Path, fingerprint: &Fingerprint, index: &Index) -> Result<()> {
    let payload = encode_index(index)?;
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(catalog_error("The verified catalog index is too large"));
    }
    let header = encode_header(fingerprint, &payload);

    fs::create_dir_all(catalog_dir)?;
    let mut staged = NamedTempFile::new_in(catalog_dir)?;
    staged.write_all(&header)?;
    staged.write_all(&payload)?;
    staged.as_file().sync_all()?;
    staged
        .persist(cache_path(catalog_dir))
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin};

    fn sample_fingerprint() -> Fingerprint {
        Fingerprint::from_bytes(&[7u8; FINGERPRINT_BYTES])
    }

    fn sample_index(empty: bool) -> Index {
        if empty {
            return Index {
                schema: 1,
                version: "empty".into(),
                fonts: Vec::new(),
                assets: BTreeMap::new(),
                upstream_sha256: None,
            };
        }
        let font = FontInfo {
            id: "catalog:alpha:regular".into(),
            origin: Origin::Catalog,
            family: "Alpha かな".into(),
            style: "Regular".into(),
            version: Some("1.2.3".into()),
            source: Some("Example Source".into()),
            source_url: None,
            path: PathBuf::from("fonts/alpha.ttf"),
            face: 0,
            sha256: "abc123".into(),
            licenses: vec![
                LicenseDocument {
                    path: PathBuf::from("legal/OFL.txt"),
                    sha256: "def456".into(),
                    role: DocumentRole::License,
                },
                LicenseDocument {
                    path: PathBuf::from("legal/NOTICE.txt"),
                    sha256: "7890ab".into(),
                    role: DocumentRole::Notice,
                },
            ],
            license_kind: Some(LicenseKind::Ofl11),
            license_unconfirmed: false,
            available: true,
        };
        let mut assets = BTreeMap::new();
        assets.insert(
            "fonts/alpha.ttf".into(),
            Asset {
                sha256: "abc123".into(),
                provenance: Provenance {
                    source: "Example Source".into(),
                    release: "v1.0".into(),
                    url: "https://example.invalid/alpha.zip".into(),
                    archive_sha256: "deadbeef".into(),
                    member: "alpha.ttf".into(),
                },
            },
        );
        Index {
            schema: 1,
            version: "2026.12".into(),
            fonts: vec![font],
            assets,
            upstream_sha256: Some("cafebabe".into()),
        }
    }

    #[test]
    fn adr0074_i1_verified_index_binary_roundtrip() {
        let dir = crate::tempfile::tempdir().unwrap();
        let fp = sample_fingerprint();

        for empty in [true, false] {
            let index = sample_index(empty);
            store(dir.path(), &fp, &index).unwrap();
            assert!(cache_path(dir.path()).is_file());
            let loaded = load(dir.path(), &fp).unwrap();
            assert_eq!(loaded, index);
        }
    }

    #[test]
    fn adr0074_i3_verified_index_rejects_corrupt_inputs() {
        let dir = crate::tempfile::tempdir().unwrap();
        let fp = sample_fingerprint();
        let index = sample_index(false);
        store(dir.path(), &fp, &index).unwrap();

        let path = cache_path(dir.path());
        let valid = fs::read(&path).unwrap();

        // Trailing extra byte
        let mut trailing = valid.clone();
        trailing.push(0);
        fs::write(&path, &trailing).unwrap();
        assert!(load(dir.path(), &fp).is_none());

        // Oversized payload_len in header
        let mut oversized = valid.clone();
        oversized[84..92].copy_from_slice(&((MAX_PAYLOAD_BYTES as u64) + 1).to_le_bytes());
        fs::write(&path, &oversized).unwrap();
        assert!(load(dir.path(), &fp).is_none());

        // Invalid UTF-8 in payload (with matching SHA-256)
        let mut bad_payload = encode_index(&index).unwrap();
        // Corrupt the first byte of `version` string (after schema:4 + version_len:4).
        bad_payload[8] = 0xff;
        let mut bad_file = Vec::new();
        bad_file.extend_from_slice(&encode_header(&fp, &bad_payload));
        bad_file.extend_from_slice(&bad_payload);
        fs::write(&path, &bad_file).unwrap();
        assert!(load(dir.path(), &fp).is_none());
    }
}
