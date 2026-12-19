//! Reproducible catalog snapshots and atomic selection of an installed version.

use crate::sha256::{self as sha, Sha256};
use crate::tempfile::NamedTempFile;
use crate::zip::{
    CompressionMethod, DateTime, ZipArchive, ZipError, ZipWriter, write::FileOptions,
};
use crate::{
    DocumentRole, Error, FontInfo, LicenseDocument, LicenseKind, Origin, Result, read_faces, sha256,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File},
    io::{self, Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(not(target_os = "wasi"))]
mod multipart;
#[cfg(not(target_os = "wasi"))]
pub(crate) mod sync;
#[cfg(not(target_os = "wasi"))]
pub use sync::{Publisher, sync, sync_all, sync_inventory};
mod binary;
mod search_index;
pub(crate) use search_index::SearchIndex;
mod verified_index;

const SCHEMA: u32 = 1;
const INDEX: &str = "index.json";
const UPSTREAM: &str = "upstream.json";
#[cfg(not(target_os = "wasi"))]
const RELEASES: &str = "https://github.com/tett23/ktav/releases/download";

/// Pinned sources and the per-font document associations reviewed by the maintainer.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    pub version: String,
    pub archives: BTreeMap<String, InputArchive>,
    pub fonts: Vec<InputFont>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputArchive {
    pub source: String,
    pub release: String,
    pub url: String,
    pub sha256: String,
    pub format: ArchiveFormat,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveFormat {
    Zip,
    Raw,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputFile {
    pub archive: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputDocument {
    pub file: InputFile,
    pub role: DocumentRole,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputFont {
    pub file: InputFile,
    pub license_kind: LicenseKind,
    pub documents: Vec<InputDocument>,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub path: PathBuf,
    pub version: String,
    pub sha256: String,
}

/// The exact upstream origin of a member stored in the snapshot.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct Provenance {
    pub source: String,
    pub release: String,
    pub url: String,
    pub archive_sha256: String,
    pub member: String,
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
struct Asset {
    sha256: String,
    provenance: Provenance,
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct Index {
    schema: u32,
    version: String,
    fonts: Vec<FontInfo>,
    assets: BTreeMap<String, Asset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upstream_sha256: Option<String>,
}

/// An open handle retains a coherent snapshot while another process updates it.
#[derive(Debug)]
pub struct Catalog {
    index: Option<Index>,
    archive: Option<Mutex<ZipArchive<File>>>,
    fingerprint: Option<search_index::Fingerprint>,
}

impl Catalog {
    pub fn open(state_dir: &Path) -> Result<Self> {
        Self::open_dir(&state_dir.join("catalog"))
    }

    /// Opens the active catalog stored directly inside `catalog_dir`.
    pub fn open_dir(catalog_dir: &Path) -> Result<Self> {
        validate_catalog_dir(catalog_dir)?;
        let file = match File::open(active_path(catalog_dir)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    index: None,
                    archive: None,
                    fingerprint: None,
                });
            }
            Err(error) => return Err(error.into()),
        };
        let fingerprint = file.metadata().ok().map(search_index::Fingerprint::from);
        if let Some(fingerprint) = fingerprint.as_ref()
            && let Some(index) = verified_index::load(catalog_dir, fingerprint)
        {
            let archive = ZipArchive::new(file).map_err(zip_error)?;
            return Ok(Self {
                index: Some(index),
                archive: Some(Mutex::new(archive)),
                fingerprint: Some(fingerprint.clone()),
            });
        }
        let mut catalog = Self::from_file(file)?;
        if let (Some(fingerprint), Some(index)) = (fingerprint.as_ref(), catalog.index.as_ref()) {
            let _ = verified_index::store(catalog_dir, fingerprint, index);
        }
        catalog.fingerprint = fingerprint;
        Ok(catalog)
    }

    fn from_file(file: File) -> Result<Self> {
        let mut archive = ZipArchive::new(file).map_err(zip_error)?;
        let index = load_index(&mut archive)?;
        Ok(Self {
            index: Some(index),
            archive: Some(Mutex::new(archive)),
            fingerprint: None,
        })
    }

    /// Build an index for searching the currently selected catalog.
    pub fn build_search_index(state_dir: &Path) -> Result<usize> {
        Self::build_search_index_in(&state_dir.join("catalog"))
    }

    /// Builds a search index for the active catalog stored directly inside `catalog_dir`.
    pub fn build_search_index_in(catalog_dir: &Path) -> Result<usize> {
        validate_catalog_dir(catalog_dir)?;
        search_index::build(catalog_dir)
    }

    pub(crate) fn rebuild_search_index(&self, catalog_dir: &Path) -> Result<()> {
        let (Some(index), Some(opened)) = (self.index.as_ref(), self.fingerprint.as_ref()) else {
            return Ok(());
        };
        let current = search_index::Fingerprint::from(fs::metadata(active_path(catalog_dir))?);
        if opened != &current {
            return Ok(());
        }
        search_index::write_index(catalog_dir, current, &index.fonts)?;
        Ok(())
    }

    pub fn fonts(&self) -> &[FontInfo] {
        self.index
            .as_ref()
            .map_or(&[], |index| index.fonts.as_slice())
    }

    pub fn version(&self) -> Option<&str> {
        self.index.as_ref().map(|index| index.version.as_str())
    }

    pub fn provenance(&self, path: &Path) -> Option<&Provenance> {
        let name = archive_name(path).ok()?;
        self.index
            .as_ref()?
            .assets
            .get(&name)
            .map(|asset| &asset.provenance)
    }

    /// The verified bytes of the selected catalog's `upstream.json`, or `None` when the
    /// catalog has none (ADR 0015).
    pub fn upstream_json(&self) -> Result<Option<Vec<u8>>> {
        let Some(digest) = self
            .index
            .as_ref()
            .and_then(|index| index.upstream_sha256.as_deref())
        else {
            return Ok(None);
        };
        let mut archive = self.locked_archive()?;
        let bytes = member_bytes(&mut archive, UPSTREAM)?;
        check_hash(&bytes, digest, UPSTREAM)?;
        Ok(Some(bytes))
    }

    fn locked_archive(&self) -> Result<std::sync::MutexGuard<'_, ZipArchive<File>>> {
        self.archive
            .as_ref()
            .ok_or_else(|| catalog_error("No catalog is installed"))?
            .lock()
            .map_err(|_| catalog_error("The catalog archive is unavailable"))
    }

    pub fn bytes(&self, path: &Path) -> Result<Vec<u8>> {
        let name = archive_name(path)?;
        let asset = self
            .index
            .as_ref()
            .and_then(|index| index.assets.get(&name))
            .ok_or_else(|| catalog_error(format!("No catalog member {}", path.display())))?;
        let mut archive = self.locked_archive()?;
        let data = member_bytes(&mut archive, &name)?;
        check_hash(&data, &asset.sha256, path.display())?;
        Ok(data)
    }
}

pub fn build_from(definition: &Path, output: &Path) -> Result<Snapshot> {
    let inputs = toml::from_str(&fs::read_to_string(definition)?)
        .map_err(|error| catalog_error(error.to_string()))?;
    #[cfg(not(target_os = "wasi"))]
    {
        let agent = https_agent();
        build_with(&inputs, output, |url| {
            let mut response = agent.get(url).call().map_err(network_error)?;
            let mut bytes = Vec::new();
            response.body_mut().as_reader().read_to_end(&mut bytes)?;
            Ok(bytes)
        })
    }
    #[cfg(target_os = "wasi")]
    {
        build_with(&inputs, output, |_| {
            Err(wasi_network_unavailable(
                "Catalog build requires network access to fetch upstream archives on WASI.",
            ))
        })
    }
}

enum Distribution {
    Zip(Box<ZipArchive<Cursor<Vec<u8>>>>),
    Raw(Vec<u8>),
}

impl Distribution {
    fn new(format: ArchiveFormat, bytes: Vec<u8>) -> Result<Self> {
        match format {
            ArchiveFormat::Zip => ZipArchive::new(Cursor::new(bytes))
                .map(|archive| Self::Zip(Box::new(archive)))
                .map_err(zip_error),
            ArchiveFormat::Raw => Ok(Self::Raw(bytes)),
        }
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        match self {
            Self::Zip(archive) => member_bytes(archive, path),
            Self::Raw(data) => {
                if path.contains('/') {
                    return Err(catalog_error(format!(
                        "A raw file requires a filename: {path}"
                    )));
                }
                Ok(data.clone())
            }
        }
    }
}

pub fn build_with(
    inputs: &Inputs,
    output: &Path,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Snapshot> {
    check_version(&inputs.version)?;
    let mut distributions = BTreeMap::new();
    for (key, source) in &inputs.archives {
        if source.source.trim().is_empty() || source.release.trim().is_empty() {
            return Err(catalog_error(format!(
                "Archive {key} needs a source and release"
            )));
        }
        check_url(&source.url)?;
        check_digest(&source.sha256)?;
        let bytes = fetch(&source.url)?;
        check_hash(&bytes, &source.sha256, key)?;
        distributions.insert(key, Distribution::new(source.format, bytes)?);
    }

    let mut files = BTreeMap::new();
    let mut fonts = BTreeMap::new();
    for input in &inputs.fonts {
        let (path, font_hash) = collect_asset(
            &inputs.archives,
            &mut distributions,
            &mut files,
            &input.file,
            "fonts",
        )?;
        let source = &inputs.archives[&input.file.archive];
        let mut documents = Vec::new();
        for document in &input.documents {
            if document.role == DocumentRole::Private {
                return Err(catalog_error(
                    "A public catalog cannot contain a private document",
                ));
            }
            let (path, digest) = collect_asset(
                &inputs.archives,
                &mut distributions,
                &mut files,
                &document.file,
                "documents",
            )?;
            if files[path.to_str().expect("catalog path is UTF-8")]
                .1
                .iter()
                .all(u8::is_ascii_whitespace)
            {
                return Err(catalog_error(format!(
                    "Empty document {}",
                    document.file.path
                )));
            }
            documents.push(LicenseDocument {
                path,
                sha256: digest,
                role: document.role,
            });
        }
        let documents = sorted_documents(documents);
        if !documents
            .iter()
            .any(|document| document.role == DocumentRole::License)
        {
            return Err(catalog_error(format!(
                "Missing license document for {}",
                input.file.path
            )));
        }
        let face = CatalogFace {
            path: &path,
            sha256: &font_hash,
            documents: &documents,
            source: &source.source,
            release: &source.release,
            license_kind: input.license_kind,
        };
        add_faces(
            &mut fonts,
            &face,
            &files[path.to_str().expect("catalog path is UTF-8")].1,
        )?;
    }
    write_snapshot(&inputs.version, files, fonts, None, output)
}

fn sorted_documents(mut documents: Vec<LicenseDocument>) -> Vec<LicenseDocument> {
    documents.sort_by(|a, b| (role_key(a.role), &a.path).cmp(&(role_key(b.role), &b.path)));
    documents.dedup();
    documents
}

/// A font file stored in a snapshot, with the documents that apply to it.
struct CatalogFace<'a> {
    path: &'a Path,
    sha256: &'a str,
    documents: &'a [LicenseDocument],
    source: &'a str,
    release: &'a str,
    license_kind: LicenseKind,
}

/// Adds one index entry per face, rejecting different metadata for the same ID.
fn add_faces(
    fonts: &mut BTreeMap<String, FontInfo>,
    font: &CatalogFace<'_>,
    bytes: &[u8],
) -> Result<()> {
    for face in read_faces(bytes)? {
        let id = font_identity(font.path, font.documents, face.face)?;
        let entry = FontInfo {
            id: id.clone(),
            origin: Origin::Catalog,
            family: face.family,
            style: face.style,
            version: Some(font.release.to_owned()),
            source: Some(font.source.to_owned()),
            source_url: None,
            path: font.path.to_path_buf(),
            face: face.face,
            sha256: font.sha256.to_owned(),
            licenses: font.documents.to_vec(),
            license_kind: Some(font.license_kind),
            license_unconfirmed: false,
            available: true,
        };
        if let Some(previous) = fonts.insert(id, entry.clone())
            && previous != entry
        {
            return Err(catalog_error(
                "Conflicting metadata for the same catalog font",
            ));
        }
    }
    Ok(())
}

/// Writes the members, the index and the optional `upstream.json` to a new `output`.
/// `output` is created only when the whole snapshot has been written.
fn write_snapshot(
    version: &str,
    files: Files,
    fonts: BTreeMap<String, FontInfo>,
    upstream: Option<&[u8]>,
    output: &Path,
) -> Result<Snapshot> {
    let mut writer = SnapshotWriter::new(output)?;
    for (path, (asset, bytes)) in files {
        writer.write_member(path, asset, &bytes)?;
    }
    writer.fonts = fonts;
    writer.finish(version, upstream, output)
}

/// A snapshot written member by member to a temporary file next to its output, so that
/// only one member is held in memory at a time (ADR 0017).
struct SnapshotWriter {
    staging: NamedTempFile,
    writer: ZipWriter<File>,
    assets: BTreeMap<String, Asset>,
    fonts: BTreeMap<String, FontInfo>,
}

impl SnapshotWriter {
    fn new(output: &Path) -> Result<Self> {
        let parent = output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let staging = NamedTempFile::new_in(parent)?;
        let writer = ZipWriter::new(staging.as_file().try_clone()?);
        Ok(Self {
            staging,
            writer,
            assets: BTreeMap::new(),
            fonts: BTreeMap::new(),
        })
    }

    fn options() -> FileOptions {
        FileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(6))
            .last_modified_time(DateTime::default())
            .unix_permissions(0o644)
    }

    fn write_member(&mut self, path: String, asset: Asset, bytes: &[u8]) -> Result<()> {
        check_member_name(&path)?;
        self.writer
            .start_file(&path, Self::options())
            .map_err(zip_error)?;
        self.writer.write_all(bytes)?;
        self.assets.insert(path, asset);
        Ok(())
    }

    /// Stores a member under `directory/IDENTITY/BASENAME`, once, and returns its path
    /// and SHA-256. The identity includes the upstream URL (ADR 0021).
    #[cfg(not(target_os = "wasi"))]
    fn insert(
        &mut self,
        provenance: Provenance,
        bytes: &[u8],
        directory: &str,
    ) -> Result<(PathBuf, String)> {
        let basename = check_member_name(&provenance.member)?;
        let digest = sha256(bytes);
        let identity = asset_identity(&provenance, &digest, true)?;
        let key = format!("{directory}/{identity}/{basename}");
        match self.assets.get(&key) {
            Some(previous) if previous.provenance != provenance => Err(catalog_error(format!(
                "Conflicting upstream source for {key}"
            ))),
            Some(_) => Ok((PathBuf::from(key), digest)),
            None => {
                let asset = Asset {
                    sha256: digest.clone(),
                    provenance,
                };
                self.write_member(key.clone(), asset, bytes)?;
                Ok((PathBuf::from(key), digest))
            }
        }
    }

    fn finish(mut self, version: &str, upstream: Option<&[u8]>, output: &Path) -> Result<Snapshot> {
        let opts = Self::options();
        let index = Index {
            schema: SCHEMA,
            version: version.to_owned(),
            fonts: std::mem::take(&mut self.fonts).into_values().collect(),
            assets: std::mem::take(&mut self.assets),
            upstream_sha256: upstream.map(sha256),
        };
        self.writer.start_file(INDEX, opts).map_err(zip_error)?;
        serde_json::to_writer(&mut self.writer, &index)
            .map_err(|error| catalog_error(error.to_string()))?;
        if let Some(upstream) = upstream {
            self.writer.start_file(UPSTREAM, opts).map_err(zip_error)?;
            self.writer.write_all(upstream)?;
        }
        self.writer.finish().map_err(zip_error)?.sync_all()?;

        let mut staging = self.staging;
        staging.as_file_mut().rewind()?;
        let digest = stream_digest(staging.as_file_mut(), io::sink())?;
        staging
            .persist_noclobber(output)
            .map_err(|error| error.error)?;
        Ok(Snapshot {
            path: output.to_path_buf(),
            version: version.to_owned(),
            sha256: digest,
        })
    }
}

type Files = BTreeMap<String, (Asset, Vec<u8>)>;

fn collect_asset(
    archives: &BTreeMap<String, InputArchive>,
    distributions: &mut BTreeMap<&String, Distribution>,
    files: &mut Files,
    input: &InputFile,
    directory: &str,
) -> Result<(PathBuf, String)> {
    let source = archives
        .get(&input.archive)
        .ok_or_else(|| catalog_error(format!("Unknown archive {}", input.archive)))?;
    check_member_name(&input.path)?;
    let provenance = Provenance {
        source: source.source.clone(),
        release: source.release.clone(),
        url: source.url.clone(),
        archive_sha256: source.sha256.clone(),
        member: input.path.clone(),
    };
    let distribution = distributions
        .get_mut(&input.archive)
        .ok_or_else(|| catalog_error(format!("Missing archive {}", input.archive)))?;
    let bytes = distribution.read(&input.path)?;
    insert_asset(files, provenance, bytes, directory, false)
}

/// Stores a member under `directory/IDENTITY/BASENAME` and returns its path and SHA-256.
/// The identity includes the upstream URL when the snapshot has `upstream.json` (ADR 0021).
fn insert_asset(
    files: &mut Files,
    provenance: Provenance,
    bytes: Vec<u8>,
    directory: &str,
    include_url: bool,
) -> Result<(PathBuf, String)> {
    let basename = check_member_name(&provenance.member)?;
    let digest = sha256(&bytes);
    let identity = asset_identity(&provenance, &digest, include_url)?;
    let key = format!("{directory}/{identity}/{basename}");
    let asset = Asset {
        sha256: digest.clone(),
        provenance,
    };
    match files.entry(key.clone()) {
        std::collections::btree_map::Entry::Occupied(previous) => {
            if previous.get().0.provenance != asset.provenance {
                return Err(catalog_error(format!(
                    "Conflicting upstream source for {key}"
                )));
            }
        }
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert((asset, bytes));
        }
    }
    Ok((PathBuf::from(key), digest))
}

/// Switch to the specified version from the official ktav release assets.
pub fn update(state_dir: &Path, version: &str) -> Result<String> {
    update_dir(&state_dir.join("catalog"), version)
}

/// Switches to the specified release version inside `catalog_dir`.
pub fn update_dir(catalog_dir: &Path, version: &str) -> Result<String> {
    validate_catalog_dir(catalog_dir)?;
    #[cfg(not(target_os = "wasi"))]
    {
        let agent = https_agent();
        update_from(catalog_dir, version, |url| download(&agent, url))
    }
    #[cfg(target_os = "wasi")]
    {
        let _ = (catalog_dir, version);
        Err(wasi_network_unavailable(
            "Remote catalog update is unavailable on WASI; pass --from <FILE> --sha256 <DIGEST>.",
        ))
    }
}

/// A response body with the `Content-Length` the server reported, if any.
#[cfg(not(target_os = "wasi"))]
pub(crate) struct Download {
    body: Box<dyn Read>,
    length: Option<u64>,
    /// The `ETag` header, if any.
    etag: Option<String>,
}

#[cfg(not(target_os = "wasi"))]
type AssetResponse = std::result::Result<Download, ureq::Error>;

#[cfg(not(target_os = "wasi"))]
fn download(agent: &ureq::Agent, url: &str) -> AssetResponse {
    into_download(agent.get(url).call()?)
}

#[cfg(not(target_os = "wasi"))]
fn into_download(response: ureq::http::Response<ureq::Body>) -> AssetResponse {
    let length = response.body().content_length();
    let etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    Ok(Download {
        body: Box::new(response.into_body().into_reader()),
        length,
        etag,
    })
}

#[cfg(not(target_os = "wasi"))]
fn update_from(
    catalog_dir: &Path,
    version: &str,
    mut retrieve: impl FnMut(&str) -> AssetResponse,
) -> Result<String> {
    check_version(version)?;
    validate_catalog_dir(catalog_dir)?;
    let release = Release::locate(version, &mut retrieve)?;
    let digest = release.digest.clone();
    install_with(catalog_dir, version, &digest, |file| {
        release.copy_to(file, retrieve)
    })
}

/// A published catalog ZIP, either single or in parts (ADR 0026), with its expected digest.
#[cfg(not(target_os = "wasi"))]
struct Release {
    url: String,
    digest: String,
    archive: Published,
}

#[cfg(not(target_os = "wasi"))]
enum Published {
    Single(Download),
    Parts(multipart::Manifest),
}

#[cfg(not(target_os = "wasi"))]
impl Release {
    /// Reads the checksum and opens the single ZIP, or reads the parts manifest after a 404.
    /// No ZIP or part body has been read when this returns.
    fn locate(version: &str, mut retrieve: impl FnMut(&str) -> AssetResponse) -> Result<Self> {
        let url = format!("{RELEASES}/catalog-{version}/catalog-{version}.zip");
        let checksum_url = format!("{url}.sha256");
        let digest = read_checksum(
            retrieve(&checksum_url).map_err(network_error)?,
            &checksum_url,
        )?;
        let archive = match retrieve(&url) {
            Ok(input) => Published::Single(input),
            Err(ureq::Error::StatusCode(404)) => {
                Published::Parts(multipart::Manifest::fetch(version, &url, retrieve)?)
            }
            Err(error) => return Err(network_error(error)),
        };
        Ok(Self {
            url,
            digest,
            archive,
        })
    }

    /// The total number of bytes to transfer, when known.
    fn size(&self) -> Option<u64> {
        match &self.archive {
            Published::Single(input) => input.length,
            Published::Parts(manifest) => Some(manifest.size()),
        }
    }

    /// Writes the joined ZIP and returns its SHA-256.
    fn copy_to(
        self,
        output: &mut impl Write,
        retrieve: impl FnMut(&str) -> AssetResponse,
    ) -> Result<String> {
        match self.archive {
            Published::Single(input) => stream_digest(input.body, output),
            Published::Parts(manifest) => manifest.copy_to(&self.url, output, retrieve),
        }
    }
}

#[cfg(not(target_os = "wasi"))]
fn read_checksum(input: Download, url: &str) -> Result<String> {
    let checksum = String::from_utf8(read_bounded(input.body, 4096, url)?)
        .map_err(|error| catalog_error(error.to_string()))?;
    let digest = checksum
        .split_whitespace()
        .next()
        .ok_or_else(|| catalog_error("The catalog checksum is empty"))?;
    check_digest(digest)?;
    Ok(digest.to_owned())
}

#[cfg(not(target_os = "wasi"))]
fn read_bounded(input: impl Read, limit: u64, url: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| network_error(error.into()))?;
    if bytes.len() as u64 > limit {
        return Err(catalog_error(format!("{url} exceeds {limit} bytes")));
    }
    Ok(bytes)
}

/// The largest published index that `list` reads (ADR 0014).
pub const INDEX_LIMIT: u64 = 1 << 30;

/// Lists the fonts of a published catalog version without selecting it.
///
/// Reads a verified cached index unless `use_cache` is false, then the published
/// `catalog-VERSION.index.json`. When either index asset is missing, downloads the
/// catalog ZIP to a temporary file; `on_download` receives its total size, or `None`
/// when unknown, before any ZIP body is read. With `use_cache` false, the cache is
/// neither read nor written.
pub fn list(
    state_dir: &Path,
    version: &str,
    use_cache: bool,
    on_download: impl FnMut(Option<u64>),
) -> Result<Vec<FontInfo>> {
    #[cfg(not(target_os = "wasi"))]
    {
        let agent = https_agent();
        list_with(
            state_dir,
            version,
            use_cache,
            INDEX_LIMIT,
            |url| download(&agent, url),
            on_download,
        )
    }
    #[cfg(target_os = "wasi")]
    {
        let _ = (state_dir, version, use_cache, on_download);
        Err(wasi_network_unavailable(
            "Remote catalog list is unavailable on WASI; pass --from <FILE> --sha256 <DIGEST>.",
        ))
    }
}

#[cfg(not(target_os = "wasi"))]
fn list_with(
    state_dir: &Path,
    version: &str,
    use_cache: bool,
    index_limit: u64,
    mut retrieve: impl FnMut(&str) -> AssetResponse,
    mut on_download: impl FnMut(Option<u64>),
) -> Result<Vec<FontInfo>> {
    check_version(version)?;
    let cache = index_cache_path(state_dir, version);
    if use_cache && let Some(index) = cached_index(&cache, version) {
        return Ok(index.fonts);
    }
    let (bytes, index) = match published_index(version, index_limit, &mut retrieve)? {
        Some(bytes) => {
            let index = parse_index(&bytes, version)?;
            (bytes, index)
        }
        None => {
            let release = Release::locate(version, &mut retrieve)?;
            on_download(release.size());
            let mut staging = NamedTempFile::new_in(std::env::temp_dir())?;
            let digest = release.digest.clone();
            if release.copy_to(staging.as_file_mut(), retrieve)? != digest {
                return Err(archive_mismatch());
            }
            staging.as_file_mut().rewind()?;
            read_archive_index(staging.as_file_mut(), version)?
        }
    };
    if use_cache {
        // The listing is already verified, so a cache that cannot be written is only skipped.
        let _ = store_index(&cache, &bytes);
    }
    Ok(index.fonts)
}

/// Returns the verified published index, or `None` when either asset is HTTP 404.
#[cfg(not(target_os = "wasi"))]
fn published_index(
    version: &str,
    limit: u64,
    mut retrieve: impl FnMut(&str) -> AssetResponse,
) -> Result<Option<Vec<u8>>> {
    let url = format!("{RELEASES}/catalog-{version}/catalog-{version}.index.json");
    let checksum_url = format!("{url}.sha256");
    let digest = match retrieve(&checksum_url) {
        Ok(input) => read_checksum(input, &checksum_url)?,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(error) => return Err(network_error(error)),
    };
    let input = match retrieve(&url) {
        Ok(input) => input,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(error) => return Err(network_error(error)),
    };
    if input.length.is_some_and(|length| length > limit) {
        return Err(catalog_error(format!("{url} exceeds {limit} bytes")));
    }
    let bytes = read_bounded(input.body, limit, &url)?;
    check_hash(&bytes, &digest, &url)?;
    Ok(Some(bytes))
}

/// Lists the fonts of a local catalog ZIP after checking its SHA-256, version and index.
pub fn list_from(version: &str, path: &Path, digest: &str) -> Result<Vec<FontInfo>> {
    check_version(version)?;
    check_digest(digest)?;
    let mut file = File::open(path)?;
    if stream_digest(&mut file, io::sink())? != digest {
        return Err(archive_mismatch());
    }
    file.rewind()?;
    Ok(read_archive_index(file, version)?.1.fonts)
}

fn read_archive_index(input: impl Read + Seek, version: &str) -> Result<(Vec<u8>, Index)> {
    let mut archive = ZipArchive::new(input).map_err(zip_error)?;
    let (bytes, index) = load_archive_index(&mut archive)?;
    check_index_version(&index, version)?;
    Ok((bytes, index))
}

#[cfg(not(target_os = "wasi"))]
fn index_cache_path(state_dir: &Path, version: &str) -> PathBuf {
    index_cache_directory(state_dir).join(format!("{version}.json"))
}

fn index_cache_directory(state_dir: &Path) -> PathBuf {
    state_dir.join("cache").join("catalog-index")
}

#[cfg(not(target_os = "wasi"))]
fn cached_index(path: &Path, version: &str) -> Option<Index> {
    parse_index(&fs::read(path).ok()?, version).ok()
}

#[cfg(not(target_os = "wasi"))]
fn store_index(path: &Path, bytes: &[u8]) -> Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| catalog_error("The index cache needs a directory"))?;
    fs::create_dir_all(directory)?;
    let mut staging = NamedTempFile::new_in(directory)?;
    staging.write_all(bytes)?;
    staging.as_file().sync_all()?;
    staging.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Removes the cached published indexes that `list` keeps.
pub fn clear_index_cache(state_dir: &Path) -> Result<()> {
    match fs::remove_dir_all(index_cache_directory(state_dir)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Select an explicit snapshot from a caller-provided local file and known digest.
pub fn install(state_dir: &Path, version: &str, path: &Path, digest: &str) -> Result<String> {
    install_dir(&state_dir.join("catalog"), version, path, digest)
}

/// Selects an explicit snapshot directly inside `catalog_dir`.
pub fn install_dir(catalog_dir: &Path, version: &str, path: &Path, digest: &str) -> Result<String> {
    validate_catalog_dir(catalog_dir)?;
    install_reader(catalog_dir, version, File::open(path)?, digest)
}

fn install_reader(
    catalog_dir: &Path,
    version: &str,
    input: impl Read,
    digest: &str,
) -> Result<String> {
    install_with(catalog_dir, version, digest, |file| {
        stream_digest(input, file)
    })
}

fn install_with(
    catalog_dir: &Path,
    version: &str,
    digest: &str,
    write: impl FnOnce(&mut File) -> Result<String>,
) -> Result<String> {
    check_version(version)?;
    check_digest(digest)?;
    validate_catalog_dir(catalog_dir)?;
    let target = active_path(catalog_dir);
    fs::create_dir_all(catalog_dir)?;
    let mut staging = NamedTempFile::new_in(catalog_dir)?;
    let actual = write(staging.as_file_mut())?;
    if actual != digest {
        return Err(archive_mismatch());
    }

    let mut archive = ZipArchive::new(staging.as_file_mut()).map_err(zip_error)?;
    let index = load_index(&mut archive)?;
    check_index_version(&index, version)?;
    for (path, asset) in &index.assets {
        check_member_name(path)?;
        let bytes = member_bytes(&mut archive, path)?;
        check_hash(&bytes, &asset.sha256, path)?;
        if path.starts_with("documents/") && bytes.iter().all(u8::is_ascii_whitespace) {
            return Err(catalog_error(format!("Empty document {path}")));
        }
    }
    drop(archive);
    staging.as_file_mut().sync_all()?;
    let _installed = staging.persist(&target).map_err(|error| error.error)?;
    #[cfg(not(target_os = "wasi"))]
    {
        if let Ok(metadata) = _installed.metadata() {
            let _ = verified_index::store(catalog_dir, &metadata.into(), &index);
        }
        let _ = search_index::refresh(catalog_dir, &_installed, &index.fonts);
    }
    Ok(index.version)
}

fn load_index(archive: &mut ZipArchive<impl Read + Seek>) -> Result<Index> {
    Ok(load_archive_index(archive)?.1)
}

/// Reads and checks the index together with the archive members it describes.
fn load_archive_index(archive: &mut ZipArchive<impl Read + Seek>) -> Result<(Vec<u8>, Index)> {
    let bytes = member_bytes(archive, INDEX)?;
    let index = check_index(&bytes)?;
    let upstream = index.upstream_sha256.as_deref();

    let mut names = 0;
    // The name index contains unique central-directory names. Check it without
    // seeking to every member's local header, which is read when using the member.
    for name in archive.file_names() {
        check_member_name(name)?;
        let expected = match name {
            INDEX => true,
            UPSTREAM => upstream.is_some(),
            name => index.assets.contains_key(name),
        };
        if !expected {
            return Err(catalog_error(format!("Unexpected catalog member {name}")));
        }
        names += 1;
    }
    if names != archive.len() {
        let mut seen = BTreeSet::new();
        for index in 0..archive.len() {
            let file = archive.by_index(index).map_err(zip_error)?;
            if !seen.insert(file.name().to_owned()) {
                return Err(catalog_error(format!(
                    "Unexpected catalog member {}",
                    file.name()
                )));
            }
        }
        return Err(catalog_error("The catalog contains duplicate members"));
    }
    if names != index.assets.len() + 1 + usize::from(upstream.is_some()) {
        return Err(catalog_error("The catalog is missing members"));
    }
    if let Some(digest) = upstream {
        check_hash(&member_bytes(archive, UPSTREAM)?, digest, UPSTREAM)?;
    }
    Ok((bytes, index))
}

/// Checks an index without its archive for the expected version (ADR 0014).
pub(crate) fn parse_index(bytes: &[u8], version: &str) -> Result<Index> {
    let index = check_index(bytes)?;
    check_index_version(&index, version)?;
    Ok(index)
}

/// Checks the JSON, schema and version syntax of an index, and that its fonts and
/// documents refer to its assets consistently.
fn check_index(bytes: &[u8]) -> Result<Index> {
    let index: Index =
        serde_json::from_slice(bytes).map_err(|error| catalog_error(error.to_string()))?;
    check_version(&index.version)?;
    if index.schema != SCHEMA {
        return Err(catalog_error(format!(
            "Unknown catalog schema {}",
            index.schema
        )));
    }
    if let Some(digest) = index.upstream_sha256.as_deref() {
        check_digest(digest)?;
    }

    let mut ids = HashSet::with_capacity(index.fonts.len());
    let mut referenced_files = HashSet::with_capacity(index.assets.len());
    for font in &index.fonts {
        let expected_id = font_identity(&font.path, &font.licenses, font.face)?;
        if font.origin != Origin::Catalog
            || font.id != expected_id
            || font.license_kind.is_none()
            || font.license_unconfirmed
            || !font.available
            || !font
                .licenses
                .iter()
                .any(|document| document.role == DocumentRole::License)
            || !ids.insert(font.id.as_str())
        {
            return Err(catalog_error(format!("Invalid catalog entry {}", font.id)));
        }
        let (font_key, asset) = check_asset(&index, &font.path, &font.sha256, "fonts")?;
        if font.source.as_deref() != Some(asset.provenance.source.as_str())
            || font.version.as_deref() != Some(asset.provenance.release.as_str())
        {
            return Err(catalog_error(format!("Invalid provenance for {}", font.id)));
        }
        referenced_files.insert(font_key);
        for document in &font.licenses {
            if document.role == DocumentRole::Private {
                return Err(catalog_error(
                    "A public catalog cannot contain a private document",
                ));
            }
            let (doc_key, _) = check_asset(&index, &document.path, &document.sha256, "documents")?;
            referenced_files.insert(doc_key);
        }
    }
    if referenced_files.len() != index.assets.len() {
        return Err(catalog_error("The catalog contains unreferenced files"));
    }
    Ok(index)
}

fn check_index_version(index: &Index, version: &str) -> Result<()> {
    if index.version != version {
        return Err(catalog_error(format!(
            "Expected catalog {version}, found {}",
            index.version
        )));
    }
    Ok(())
}

fn check_asset<'a>(
    index: &'a Index,
    path: &Path,
    digest: &str,
    directory: &str,
) -> Result<(&'a str, &'a Asset)> {
    check_digest(digest)?;
    let (stored_key, asset) = path
        .to_str()
        .and_then(|key| index.assets.get_key_value(key))
        .ok_or_else(|| catalog_error(format!("Missing catalog member {}", path.display())))?;
    let p = &asset.provenance;
    check_digest(&p.archive_sha256)?;
    check_url(&p.url)?;
    let basename = check_member_name(&p.member)?;
    let key = asset_identity(p, digest, index.upstream_sha256.is_some())?;
    let expected = format!("{directory}/{key}/{basename}");
    if stored_key != &expected
        || asset.sha256 != digest
        || p.source.trim().is_empty()
        || p.release.trim().is_empty()
    {
        return Err(catalog_error(format!(
            "Invalid catalog member {}",
            path.display()
        )));
    }
    Ok((stored_key.as_str(), asset))
}

fn asset_identity(source: &Provenance, digest: &str, include_url: bool) -> Result<String> {
    let base = (
        source.source.as_str(),
        source.release.as_str(),
        source.member.as_str(),
        digest,
    );
    if include_url {
        identity(&(base, &source.url))
    } else {
        identity(&base)
    }
}

fn font_identity(path: &Path, documents: &[LicenseDocument], face: u32) -> Result<String> {
    // Convert separators to archive syntax so that the same definition has the same ID on Windows.
    let documents = documents
        .iter()
        .map(|document| {
            Ok((
                archive_name(&document.path)?,
                &document.sha256,
                document.role,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "catalog:{}",
        identity(&(archive_name(path)?, documents, face))?
    ))
}

fn identity(value: &impl Serialize) -> Result<String> {
    serde_json::to_vec(value)
        .map(|bytes| sha256(&bytes))
        .map_err(|error| catalog_error(error.to_string()))
}

fn archive_name(path: &Path) -> Result<String> {
    let path = path
        .to_str()
        .ok_or_else(|| catalog_error("A catalog member name must be UTF-8"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    check_member_name(&path)?;
    Ok(path)
}

fn check_member_name(path: &str) -> Result<&str> {
    if path.contains(['\\', ':', '\0'])
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(catalog_error(format!(
            "Invalid catalog member path {path:?}"
        )));
    }
    Ok(path.rsplit('/').next().unwrap_or(path))
}

fn member_bytes(
    archive: &mut ZipArchive<impl Read + Seek>,
    name: impl AsRef<str>,
) -> Result<Vec<u8>> {
    let name = name.as_ref();
    let mut entry = archive
        .by_name(name)
        .map_err(|error| catalog_error(format!("{name}: {error}")))?;
    if !entry.is_file()
        || entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
    {
        return Err(catalog_error(format!(
            "{name} is not a regular archive member"
        )));
    }
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn role_key(role: DocumentRole) -> u8 {
    match role {
        DocumentRole::License => 0,
        DocumentRole::Notice => 1,
        DocumentRole::Private => 2,
    }
}

pub(crate) fn validate_catalog_dir(catalog_dir: &Path) -> Result<()> {
    if catalog_dir.as_os_str().is_empty() {
        return Err(catalog_error("Catalog directory must not be empty"));
    }
    match fs::metadata(catalog_dir) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => Err(catalog_error(format!(
            "Catalog path is not a directory: {}",
            catalog_dir.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if fs::symlink_metadata(catalog_dir).is_ok() {
                return Err(catalog_error(format!(
                    "Catalog path is not a directory: {}",
                    catalog_dir.display()
                )));
            }
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn active_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir.join("current.zip")
}

fn check_hash(bytes: &[u8], digest: &str, subject: impl std::fmt::Display) -> Result<()> {
    if sha256(bytes) != digest {
        return Err(Error::new(
            "hash_mismatch",
            format!("{subject}: SHA-256 mismatch"),
        ));
    }
    Ok(())
}

fn stream_digest(mut input: impl Read, mut output: impl Write) -> Result<String> {
    let mut hash = Sha256::new();
    let mut block = [0; 64 * 1024];
    loop {
        let n = input.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
        output.write_all(&block[..n])?;
    }
    Ok(sha::hex(hash.finalize()))
}

fn check_digest(digest: &str) -> Result<()> {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(catalog_error("Expected a lowercase SHA-256 checksum"));
    }
    Ok(())
}

fn check_version(version: &str) -> Result<()> {
    if !version
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(catalog_error("Invalid catalog version"));
    }
    Ok(())
}

/// Accepts only `https://` URLs whose authority is present and has no user information.
fn check_url(url: &str) -> Result<()> {
    let invalid_character = |c: char| c == ' ' || c.is_ascii_control();
    let authority_of = |rest: &str| rest.split(['/', '?', '#']).next().unwrap_or("").to_owned();
    let authority = url.split_once("://").map(|(_, rest)| authority_of(rest));
    let invalid_authority = authority.as_deref().is_some_and(|authority| {
        authority
            .chars()
            .any(|c| !c.is_ascii() || "<>\"{}|\\^`".contains(c))
    });
    if url.chars().any(invalid_character) || invalid_authority {
        return Err(catalog_error("Invalid upstream URL"));
    }
    let https = url
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"));
    let authority = https.then(|| authority_of(&url[8..]));
    if !authority.is_some_and(|authority| !authority.is_empty() && !authority.contains('@')) {
        return Err(catalog_error("An upstream archive requires an HTTPS URL"));
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn https_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .build()
        .into()
}

fn archive_mismatch() -> Error {
    Error::new("hash_mismatch", "Catalog archive SHA-256 mismatch")
}

fn catalog_error(message: impl Into<String>) -> Error {
    Error::new("invalid_catalog", message)
}

fn zip_error(error: ZipError) -> Error {
    catalog_error(error.to_string())
}

#[cfg(not(target_os = "wasi"))]
fn network_error(error: ureq::Error) -> Error {
    Error::new("network", error.to_string())
}

#[cfg(target_os = "wasi")]
fn wasi_network_unavailable(message: &str) -> Error {
    Error::new("network_unavailable", message)
}

#[cfg(all(test, not(target_os = "wasi")))]
mod multipart_tests;

#[cfg(all(test, not(target_os = "wasi")))]
mod list_tests;

#[cfg(all(test, not(target_os = "wasi")))]
mod sync_tests;

#[cfg(all(test, not(target_os = "wasi")))]
mod sync_fixed_tests;

#[cfg(all(test, not(target_os = "wasi")))]
mod sync_inventory_tests;

#[cfg(test)]
mod url_tests {
    use super::check_url;

    const INSECURE: &str = "An upstream archive requires an HTTPS URL";
    const INVALID: &str = "Invalid upstream URL";

    #[test]
    fn adr0039_i12_accepts_https_urls_in_any_scheme_case() {
        for url in [
            "https://example.com/a.zip",
            "HTTPS://example.com/a.zip",
            "https://example.com",
            "https://example.com:443/a.zip?x=1#part",
            "https://example.com/日本語.zip",
        ] {
            assert!(check_url(url).is_ok(), "{url}");
        }
    }

    #[test]
    fn adr0039_i12_rejects_urls_that_are_not_https_with_a_host() {
        for url in [
            "http://example.com/a.zip",
            "https:///a.zip",
            "https://",
            "",
            "https://u@example.com/a.zip",
            "https://@/a.zip",
            "ftp://example.com/a.zip",
            "example.com/a.zip",
        ] {
            assert_eq!(check_url(url).unwrap_err().message, INSECURE, "{url}");
        }
    }

    #[test]
    fn adr0039_i12_rejects_invalid_characters() {
        for url in [
            "https://example.com/a b",
            "https://exémple.com/",
            "https://exa<mple.com/",
            "https://example.com/a\n",
            "https://example.com/a#frag ment",
            "https://exa|mple.com/",
            "https://exa^mple.com/",
            "https://exa`mple.com/",
        ] {
            assert_eq!(check_url(url).unwrap_err().message, INVALID, "{url:?}");
        }
    }
}
