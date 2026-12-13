//! Local catalogs generated from the font lists of upstream publishers (ADRs 0015-0017).
//!
//! Each publisher module enumerates its list into entries and plans what to fetch for
//! each. This module fetches with the retries of ADR 0017, decides what to include,
//! writes each verified package to the snapshot in turn, and records the responses and
//! entries in `upstream.json` in the form ADR 0021 reads.

use super::{
    AssetResponse, CatalogFace, Download, LicenseDocument, LicenseKind, Provenance, Result,
    Snapshot, SnapshotWriter, UPSTREAM, add_faces, catalog_error, check_member_name, check_version,
    https_agent, into_download, member_bytes, sorted_documents,
};
use crate::tempfile::NamedTempFile;
use crate::zip::ZipArchive;
use crate::{DocumentRole, Error, base64::STANDARD, sha256};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};

mod bundle;
pub(crate) mod debian;
mod fixed;
mod fontlibrary;
mod fontsource;
mod github;
mod google;
mod license;
mod sil;

pub(super) use fixed::{Fixed, REGISTERED};

/// The version of the `upstream.json` form.
const FORMAT: u64 = 1;

/// A publisher whose list ktav can synchronize.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Publisher {
    Sil,
    Adobe,
    TheLeague,
    FontLibrary,
    GoogleFonts,
    Debian,
    Fontsource,
}

impl Publisher {
    /// The publishers that `sync_all` reads, in the order of `upstream.json`.
    pub const ALL: [Self; 7] = [
        Self::Sil,
        Self::Adobe,
        Self::TheLeague,
        Self::FontLibrary,
        Self::GoogleFonts,
        Self::Debian,
        Self::Fontsource,
    ];

    /// The name used on the command line and in `upstream.json`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sil => "sil",
            Self::Adobe => "adobe",
            Self::TheLeague => "theleague",
            Self::FontLibrary => "fontlibrary",
            Self::GoogleFonts => "googlefonts",
            Self::Debian => "debian",
            Self::Fontsource => "fontsource",
        }
    }
}

impl FromStr for Publisher {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|publisher| publisher.name() == name)
            .ok_or_else(|| catalog_error(format!("Unknown publisher {name}")))
    }
}

/// Synchronizes one publisher at a pinned list revision (for SIL, a complete commit ID)
/// into a new catalog ZIP at `output`. The selected catalog is not changed.
pub fn sync(
    publisher: Publisher,
    revision: &str,
    version: &str,
    output: &Path,
) -> Result<Snapshot> {
    sync_with(
        Source::Live {
            publishers: &[(publisher, Some(revision))],
            fixed: &[],
        },
        version,
        output,
        &Settings::default(),
        production(),
    )
}

/// Synchronizes every registered publisher at the current state of its list, and the
/// fixed distributions of ADR 0016, into one ZIP.
pub fn sync_all(version: &str, output: &Path) -> Result<Snapshot> {
    let publishers: Vec<_> = Publisher::ALL
        .into_iter()
        .map(|publisher| (publisher, None))
        .collect();
    sync_with(
        Source::Live {
            publishers: &publishers,
            fixed: &REGISTERED,
        },
        version,
        output,
        &Settings::default(),
        production(),
    )
}

/// Synchronizes the entries recorded in the `upstream.json` of a catalog ZIP made by an
/// earlier sync, without reading any list (ADR 0017).
pub fn sync_inventory(inventory: &Path, version: &str, output: &Path) -> Result<Snapshot> {
    sync_with(
        Source::Inventory(inventory),
        version,
        output,
        &Settings::default(),
        production(),
    )
}

/// The requests that ktav sends: HTTPS only, with `GITHUB_TOKEN`, when set, sent to the
/// GitHub API.
fn production() -> impl FnMut(&Request<'_>) -> AssetResponse {
    let agent = https_agent();
    let token = std::env::var("GITHUB_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty());
    move |request| {
        let builder = if request.head {
            agent.head(request.url)
        } else {
            agent.get(request.url)
        };
        let builder = match &token {
            Some(token) if request.url.starts_with("https://api.github.com/") => {
                builder.header("Authorization", format!("Bearer {}", token.trim()))
            }
            _ => builder,
        };
        into_download(builder.call()?)
    }
}

/// What a sync reads: the lists of publishers and the fixed distributions, or the
/// entries recorded in an earlier catalog.
pub(super) enum Source<'a> {
    Live {
        publishers: &'a [(Publisher, Option<&'a str>)],
        fixed: &'a [Fixed<'a>],
    },
    Inventory(&'a Path),
}

/// The waits before each retry, and where distributions are written while they are
/// verified (by default, next to the output).
pub(super) struct Settings {
    pub delays: [Duration; 3],
    pub temp_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            delays: [1, 3, 8].map(Duration::from_secs),
            temp_dir: None,
        }
    }
}

/// One HTTP request: GET, or HEAD when `head` is set.
pub(super) struct Request<'a> {
    pub url: &'a str,
    pub head: bool,
}

/// Synchronizes `source` into a new ZIP at `output`. The output is written only after
/// every list and distribution has been read and verified.
pub(super) fn sync_with(
    source: Source<'_>,
    version: &str,
    output: &Path,
    settings: &Settings,
    retrieve: impl FnMut(&Request<'_>) -> AssetResponse,
) -> Result<Snapshot> {
    check_version(version)?;
    let temp_dir = settings.temp_dir.clone().unwrap_or_else(|| {
        output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    });
    let mut fetcher = Fetcher {
        retrieve,
        delays: settings.delays,
        temp_dir,
    };
    let (publishers, entries, writer) = match source {
        Source::Live { publishers, fixed } => live(&mut fetcher, publishers, fixed, output)?,
        Source::Inventory(path) => inventory(&mut fetcher, path, output)?,
    };
    if writer.fonts.is_empty() {
        return Err(catalog_error("No fonts could be included in the catalog"));
    }
    let upstream = Upstream {
        format: FORMAT,
        report: Report {
            included_fonts: writer.fonts.len(),
            excluded_entries: entries
                .iter()
                .filter(|entry| !entry["exclusion"].is_null())
                .count(),
        },
        publishers,
        entries,
    };
    let upstream =
        serde_json::to_vec(&upstream).map_err(|error| catalog_error(error.to_string()))?;
    writer.finish(version, Some(&upstream), output)
}

type Records = (Vec<Value>, Vec<Value>, SnapshotWriter);

/// Enumerates every list first, then fetches the fixed distributions, then the
/// distributions of each publisher.
fn live<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    publishers: &[(Publisher, Option<&str>)],
    fixed: &[Fixed<'_>],
    output: &Path,
) -> Result<Records> {
    for (publisher, revision) in publishers {
        match (publisher, revision) {
            (Publisher::Sil, Some(revision)) => sil::check_revision(revision)?,
            (_, Some(_)) => {
                return Err(catalog_error(format!(
                    "{} takes no revision",
                    publisher.name()
                )));
            }
            (_, None) => {}
        }
    }
    let listings = publishers
        .iter()
        .map(|(publisher, revision)| {
            let listing = enumerate(fetcher, *publisher, *revision)?;
            let mut ids = BTreeSet::new();
            if let Some(planned) = listing.planned.iter().find(|p| !ids.insert(p.id.as_str())) {
                return Err(catalog_error(format!(
                    "The {} list has the entry {} twice",
                    publisher.name(),
                    planned.id
                )));
            }
            Ok(listing)
        })
        .collect::<Result<Vec<_>>>()?;

    let mut writer = SnapshotWriter::new(output)?;
    let mut duplicates = BTreeMap::new();
    let mut fixed_entries = Vec::new();
    for fixed in fixed {
        let (entry, package, sha256) = fixed::read(fetcher, fixed)?;
        add_package(&mut writer, package)?;
        duplicates.insert(fixed.url.to_owned(), (sha256, fixed.id()));
        fixed_entries.push(to_value(&entry)?);
    }

    let mut records = Vec::new();
    let mut entries = Vec::new();
    for listing in listings {
        records.push(to_value(&listing.record)?);
        let publisher = listing.publisher;
        let mut emit = |package| add_package(&mut writer, package);
        let decided = match publisher {
            Publisher::Sil => sil::process(fetcher, listing.planned, &mut emit)?,
            _ => listing
                .planned
                .into_iter()
                .map(|planned| {
                    let (files, outcome) =
                        run(fetcher, publisher, &planned.plan, &duplicates, false)?;
                    let exclusion = match outcome {
                        Ok(package) => {
                            emit(package)?;
                            None
                        }
                        Err(reason) => Some(reason),
                    };
                    Ok(EntryRecord {
                        publisher: publisher.name(),
                        id: planned.id,
                        metadata: planned.metadata,
                        files,
                        exclusion,
                    })
                })
                .collect::<Result<Vec<_>>>()?,
        };
        for entry in decided {
            entries.push(to_value(&entry)?);
        }
    }
    if !fixed.is_empty() {
        records.push(to_value(&PublisherRecord {
            publisher: fixed::PUBLISHER,
            revision: None,
            responses: Vec::new(),
        })?);
        entries.extend(fixed_entries);
    }
    Ok((records, entries, writer))
}

fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    publisher: Publisher,
    revision: Option<&str>,
) -> Result<Listing> {
    let (record, planned) = match publisher {
        Publisher::Sil => sil::enumerate(fetcher, revision)?,
        Publisher::Adobe | Publisher::TheLeague => github::enumerate(fetcher, publisher)?,
        Publisher::FontLibrary => fontlibrary::enumerate(fetcher)?,
        Publisher::GoogleFonts => google::enumerate(fetcher)?,
        Publisher::Debian => debian::enumerate(fetcher)?,
        Publisher::Fontsource => fontsource::enumerate(fetcher)?,
    };
    Ok(Listing {
        publisher,
        record,
        planned,
    })
}

/// Reads the `upstream.json` of an earlier catalog and fetches each included entry again
/// from its recorded URLs.
fn inventory<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    path: &Path,
    output: &Path,
) -> Result<Records> {
    let invalid = |message: &str| catalog_error(format!("{}: {message}", path.display()));
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file).map_err(|error| invalid(&error.to_string()))?;
    if !archive.file_names().any(|name| name == UPSTREAM) {
        return Err(invalid("The catalog has no upstream.json"));
    }
    let upstream: Value = serde_json::from_slice(&member_bytes(&mut archive, UPSTREAM)?)
        .map_err(|error| invalid(&format!("Invalid upstream.json: {error}")))?;
    if upstream["format"].as_u64() != Some(FORMAT) {
        return Err(invalid("The upstream.json is not of format 1"));
    }
    let (Some(publishers), Some(entries)) = (
        upstream["publishers"].as_array(),
        upstream["entries"].as_array(),
    ) else {
        return Err(invalid("The upstream.json has no publishers or entries"));
    };

    let mut writer = SnapshotWriter::new(output)?;
    for entry in entries.iter().filter(|entry| entry["exclusion"].is_null()) {
        let id = entry["id"].as_str().unwrap_or_default();
        let package = match entry["publisher"].as_str() {
            Some(fixed::PUBLISHER) => fixed::recheck(fetcher, entry)?,
            Some(name) => {
                let publisher: Publisher = name.parse()?;
                if publisher == Publisher::Sil {
                    sil::recheck(fetcher, entry)?
                } else {
                    let plan = plan_from_record(publisher, entry)?;
                    let (files, outcome) = run(fetcher, publisher, &plan, &BTreeMap::new(), true)?;
                    if to_value(&files)? != entry["files"] {
                        return Err(Error::new(
                            "hash_mismatch",
                            format!("{name} {id}: The fetched files differ from the inventory"),
                        ));
                    }
                    outcome.map_err(|reason| changed(name, id, &reason))?
                }
            }
            None => return Err(invalid("An entry has no publisher")),
        };
        add_package(&mut writer, package)?;
    }
    Ok((publishers.clone(), entries.clone(), writer))
}

/// The error for an included entry of an inventory that would now be excluded.
fn changed(publisher: &str, id: &str, reason: &str) -> Error {
    catalog_error(format!(
        "{publisher} {id}: The inventory records the entry as included, but {reason}"
    ))
}

/// How an entry recorded in an inventory is fetched again.
fn plan_from_record(publisher: Publisher, entry: &Value) -> Result<Plan> {
    let id = entry["id"].as_str().unwrap_or_default();
    let invalid = || {
        catalog_error(format!(
            "{} {id}: Invalid inventory entry",
            publisher.name()
        ))
    };
    let files = entry["files"].as_array().ok_or_else(invalid)?;
    let metadata = &entry["metadata"];
    let single = || -> Result<String> {
        match files.as_slice() {
            [file] if file["path"].is_null() => {
                file["url"].as_str().map(str::to_owned).ok_or_else(invalid)
            }
            _ => Err(invalid()),
        }
    };
    let tree = |release: Option<&str>| -> Result<Plan> {
        let files = files
            .iter()
            .map(|file| match (file["path"].as_str(), file["url"].as_str()) {
                (Some(path), Some(url)) => Ok((path.to_owned(), url.to_owned())),
                _ => Err(invalid()),
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Plan::Tree {
            release: release.ok_or_else(invalid)?.to_owned(),
            files,
        })
    };
    match publisher {
        Publisher::Adobe | Publisher::TheLeague if id.starts_with("asset:") => Ok(Plan::Zip {
            url: single()?,
            release: metadata["tag"].as_str().ok_or_else(invalid)?.to_owned(),
            etag: None,
        }),
        Publisher::Adobe | Publisher::TheLeague if id.starts_with("tree:") => {
            tree(metadata["tag"].as_str())
        }
        Publisher::FontLibrary => Ok(Plan::Zip {
            url: single()?,
            release: metadata["commit"]["hash"]
                .as_str()
                .ok_or_else(invalid)?
                .to_owned(),
            etag: None,
        }),
        Publisher::Fontsource => Ok(Plan::Zip {
            url: single()?,
            release: fontsource::release(&metadata["packages"]).ok_or_else(invalid)?,
            etag: None,
        }),
        Publisher::GoogleFonts => tree(metadata["commit"].as_str()),
        Publisher::Debian => Ok(Plan::Deb(debian::Deb::from_record(metadata, single()?)?)),
        _ => Err(invalid()),
    }
}

/// The reason a ZIP is skipped when its response lacks the ETag read with the list.
const ETAG_CHANGED: &str = "The ETag changed after the list was read";

/// The files fetched for a plan, and its package or the reason it was excluded.
pub(super) type Decision = (Vec<FileRecord>, std::result::Result<Package, String>);

/// Fetches and decides one planned entry. `duplicates` maps the URLs of the fixed
/// distributions to their SHA-256 and entry ID.
fn run<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    publisher: Publisher,
    plan: &Plan,
    duplicates: &BTreeMap<String, (String, String)>,
    recheck: bool,
) -> Result<Decision> {
    let source = publisher.name();
    match plan {
        Plan::Excluded(reason) => Ok((Vec::new(), Err(reason.clone()))),
        Plan::Sil(_) => Err(catalog_error("A SIL entry is decided by its list")),
        Plan::Zip { url, release, etag } => {
            let blob = match fetcher.distribution(url)? {
                Fetched::Gone(status) => return Ok((Vec::new(), Err(format!("HTTP {status}")))),
                Fetched::Body(blob) => blob,
            };
            let files = vec![FileRecord::new(url, None, &blob.sha256)];
            if let Some((sha256, id)) = duplicates.get(url) {
                if *sha256 != blob.sha256 {
                    return Err(Error::new(
                        "hash_mismatch",
                        format!("{url}: The fixed distribution {id} has another SHA-256"),
                    ));
                }
                return Ok((files, Err(format!("duplicate of fixed:{id}"))));
            }
            // Only Fontsource plans carry an ETag; a family whose ZIP changed since the
            // list was read is skipped (ADR 0048).
            if let Some(etag) = etag
                && blob.etag.as_deref() != Some(etag.as_str())
            {
                return Ok((files, Err(ETAG_CHANGED.to_owned())));
            }
            let outcome = zip_package(&blob, url, source, release);
            Ok((files, outcome))
        }
        Plan::Tree { release, files } => {
            let mut records = Vec::new();
            let mut fetched = BTreeMap::new();
            for (path, url) in files {
                match fetcher.file(url, FILE_LIMIT)? {
                    Outcome::Done(bytes) => {
                        let digest = sha256(&bytes);
                        records.push(FileRecord::new(url, Some(path), &digest));
                        fetched.insert(path.clone(), (url.clone(), digest, bytes));
                    }
                    Outcome::Gone(status) => {
                        return Ok((records, Err(format!("HTTP {status} for {path}"))));
                    }
                    Outcome::Exhausted(error) => return Err(error),
                }
            }
            let paths: Vec<String> = files.iter().map(|(path, _)| path.clone()).collect();
            let outcome = bundle::decide(&paths, |path| {
                fetched
                    .get(path)
                    .map(|(_, _, bytes)| bytes.clone())
                    .ok_or_else(|| format!("{path} was not fetched"))
            })
            .map(|decided| {
                decided.package(source, release, |path| {
                    let (url, digest, _) = &fetched[path];
                    (url.clone(), digest.clone())
                })
            });
            Ok((records, outcome))
        }
        Plan::Deb(deb) => debian::run(fetcher, deb, recheck),
    }
}

/// Decides the fonts and documents of a fetched ZIP distribution.
fn zip_package(
    blob: &Blob,
    url: &str,
    source: &str,
    release: &str,
) -> std::result::Result<Package, String> {
    let mut archive =
        ZipArchive::new(blob.file.as_file()).map_err(|error| format!("Invalid ZIP: {error}"))?;
    let names: Vec<String> = archive.file_names().map(str::to_owned).collect();
    bundle::decide(&names, |name| {
        member_bytes(&mut archive, name).map_err(|error| error.message)
    })
    .map(|decided| decided.package(source, release, |_| (url.to_owned(), blob.sha256.clone())))
}

/// A publisher's list as read: its record and each entry with what to fetch.
struct Listing {
    publisher: Publisher,
    record: PublisherRecord,
    planned: Vec<Planned>,
}

/// An entry of a list, with what to fetch to decide it.
pub(super) struct Planned {
    pub id: String,
    pub metadata: Value,
    pub plan: Plan,
}

pub(super) enum Plan {
    /// Excluded without fetching anything.
    Excluded(String),
    /// One ZIP; with `etag`, a response without that ETag is skipped.
    Zip {
        url: String,
        release: String,
        etag: Option<String>,
    },
    /// Files fetched one by one, each `(path, url)`.
    Tree {
        release: String,
        files: Vec<(String, String)>,
    },
    Deb(debian::Deb),
    /// A SIL distribution, decided from the entry's metadata.
    Sil(String),
}

/// The fonts and documents of one entry. Each member records the URL and SHA-256 of the
/// file it was read from.
pub(super) struct Package {
    pub source: String,
    pub release: String,
    pub documents: Vec<Member>,
    pub fonts: Vec<FontMember>,
}

pub(super) struct Member {
    pub member: String,
    pub url: String,
    pub archive_sha256: String,
    pub bytes: Vec<u8>,
}

pub(super) struct FontMember {
    pub file: Member,
    /// The members of `documents` that apply to this font.
    pub documents: Vec<String>,
    pub license_kind: LicenseKind,
}

fn add_package(writer: &mut SnapshotWriter, package: Package) -> Result<()> {
    let provenance = |member: &Member| Provenance {
        source: package.source.clone(),
        release: package.release.clone(),
        url: member.url.clone(),
        archive_sha256: member.archive_sha256.clone(),
        member: member.member.clone(),
    };
    let documents = package
        .documents
        .iter()
        .map(|document| {
            let (path, sha256) =
                writer.insert(provenance(document), &document.bytes, "documents")?;
            let document_record = LicenseDocument {
                path,
                sha256,
                role: DocumentRole::License,
            };
            Ok((document.member.clone(), document_record))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    for font in &package.fonts {
        let applied = font
            .documents
            .iter()
            .map(|member| {
                documents
                    .get(member)
                    .cloned()
                    .ok_or_else(|| catalog_error(format!("No document {member}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let applied = sorted_documents(applied);
        let (path, digest) = writer.insert(provenance(&font.file), &font.file.bytes, "fonts")?;
        let face = CatalogFace {
            path: &path,
            sha256: &digest,
            documents: &applied,
            source: &package.source,
            release: &package.release,
            license_kind: font.license_kind,
        };
        add_faces(&mut writer.fonts, &face, &font.file.bytes)?;
    }
    Ok(())
}

fn to_value(value: &impl Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|error| catalog_error(error.to_string()))
}

#[derive(Serialize)]
struct Upstream {
    format: u64,
    publishers: Vec<Value>,
    entries: Vec<Value>,
    report: Report,
}

#[derive(Serialize)]
pub(super) struct PublisherRecord {
    pub publisher: &'static str,
    pub revision: Option<String>,
    pub responses: Vec<ResponseRecord>,
}

/// A response received to read a list, with its body in Base64.
#[derive(Serialize)]
pub(super) struct ResponseRecord {
    url: String,
    sha256: String,
    body: String,
}

impl ResponseRecord {
    fn new(url: &str, body: &[u8]) -> Self {
        Self {
            url: url.to_owned(),
            sha256: sha256(body),
            body: STANDARD.encode(body),
        }
    }
}

#[derive(Serialize)]
pub(super) struct EntryRecord {
    pub publisher: &'static str,
    pub id: String,
    pub metadata: Value,
    pub files: Vec<FileRecord>,
    pub exclusion: Option<String>,
}

/// A fetched file: the distribution itself (`path` is `None`) or a member of it.
#[derive(Serialize)]
pub(super) struct FileRecord {
    path: Option<String>,
    url: String,
    sha256: String,
}

impl FileRecord {
    pub(super) fn new(url: &str, path: Option<&str>, sha256: &str) -> Self {
        Self {
            path: path.map(str::to_owned),
            url: url.to_owned(),
            sha256: sha256.to_owned(),
        }
    }
}

#[derive(Serialize)]
struct Report {
    included_fonts: usize,
    excluded_entries: usize,
}

/// The largest list response read into memory.
const LIST_LIMIT: u64 = 256 << 20;
/// The largest file of a tree distribution read into memory.
const FILE_LIMIT: u64 = 512 << 20;
/// The largest distribution written to a temporary file.
const DISTRIBUTION_LIMIT: u64 = 4 << 30;

/// A distribution written to a temporary file, with its SHA-256 and ETag.
pub(super) struct Blob {
    pub file: NamedTempFile,
    pub sha256: String,
    pub etag: Option<String>,
}

/// A distribution the publisher answered with HTTP 404 or 410, or its bytes.
pub(super) enum Fetched {
    Body(Blob),
    Gone(u16),
}

/// The result of a request after its retries.
pub(super) enum Outcome<T> {
    Done(T),
    /// HTTP 404 or 410.
    Gone(u16),
    /// A transient failure that continued through every retry.
    Exhausted(Error),
}

/// A failure while reading a response body.
enum Failure {
    /// The transfer broke off: the request is tried again from the start.
    Transient(Error),
    /// Not retried: a local write failed, or the response is too large.
    Fatal(Error),
}

pub(super) struct Fetcher<F> {
    retrieve: F,
    delays: [Duration; 3],
    temp_dir: PathBuf,
}

impl<F: FnMut(&Request<'_>) -> AssetResponse> Fetcher<F> {
    /// Sends one request: the first attempt and a retry after each delay, while the
    /// failure is transient (ADR 0017).
    fn attempts<T>(
        &mut self,
        url: &str,
        head: bool,
        mut read: impl FnMut(Download) -> std::result::Result<T, Failure>,
    ) -> Result<Outcome<T>> {
        let mut failure = None;
        for wait in std::iter::once(None).chain(self.delays.map(Some)) {
            if let Some(wait) = wait {
                std::thread::sleep(wait);
            }
            let error = match (self.retrieve)(&Request { url, head }) {
                Ok(download) => match read(download) {
                    Ok(value) => return Ok(Outcome::Done(value)),
                    Err(Failure::Fatal(error)) => return Err(error),
                    Err(Failure::Transient(error)) => error,
                },
                Err(ureq::Error::StatusCode(status @ (404 | 410))) => {
                    return Ok(Outcome::Gone(status));
                }
                Err(error) if transient(&error) => fetch_error(url, error),
                Err(error) => return Err(fetch_error(url, error)),
            };
            failure = Some(error);
        }
        Ok(Outcome::Exhausted(failure.unwrap_or_else(|| {
            Error::new("network", format!("{url}: No attempt was made"))
        })))
    }

    /// Fetches a response needed to read a list; every failure fails the sync.
    pub(super) fn list(&mut self, url: &str) -> Result<(Vec<u8>, ResponseRecord)> {
        let body = match self.attempts(url, false, |input| read_body(input, LIST_LIMIT, url))? {
            Outcome::Done(body) => body,
            Outcome::Gone(status) => {
                return Err(Error::new("network", format!("{url}: HTTP {status}")));
            }
            Outcome::Exhausted(error) => return Err(error),
        };
        let record = ResponseRecord::new(url, &body);
        Ok((body, record))
    }

    /// Fetches and parses a JSON response needed to read a list.
    pub(super) fn json(&mut self, url: &str) -> Result<(Value, ResponseRecord)> {
        let (body, record) = self.list(url)?;
        let value = serde_json::from_slice(&body)
            .map_err(|error| catalog_error(format!("{url}: Invalid JSON: {error}")))?;
        Ok((value, record))
    }

    /// The `ETag` of a HEAD response.
    pub(super) fn etag(&mut self, url: &str) -> Result<Outcome<Option<String>>> {
        self.attempts(url, true, |input| Ok(input.etag))
    }

    /// A small file read into memory.
    pub(super) fn file(&mut self, url: &str, limit: u64) -> Result<Outcome<Vec<u8>>> {
        self.attempts(url, false, |input| read_body(input, limit, url))
    }

    /// A distribution written to a new temporary file. A transfer that breaks off is
    /// discarded and fetched again from the start.
    pub(super) fn blob(&mut self, url: &str) -> Result<Outcome<Blob>> {
        let temp_dir = self.temp_dir.clone();
        self.attempts(url, false, |mut input| {
            let local =
                |error: std::io::Error| Failure::Fatal(Error::new("io", format!("{url}: {error}")));
            let mut file = NamedTempFile::new_in(&temp_dir).map_err(local)?;
            let mut hash = crate::sha256::Sha256::new();
            let mut block = vec![0; 64 * 1024];
            let mut total = 0_u64;
            loop {
                let n = input
                    .body
                    .read(&mut block)
                    .map_err(|error| Failure::Transient(fetch_error(url, error.into())))?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > DISTRIBUTION_LIMIT {
                    return Err(Failure::Fatal(catalog_error(format!(
                        "{url} exceeds {DISTRIBUTION_LIMIT} bytes"
                    ))));
                }
                hash.update(&block[..n]);
                file.write_all(&block[..n]).map_err(local)?;
            }
            file.flush().map_err(local)?;
            file.as_file_mut().rewind().map_err(local)?;
            Ok(Blob {
                file,
                sha256: crate::sha256::hex(hash.finalize()),
                etag: input.etag,
            })
        })
    }

    /// Fetches a distribution. HTTP 404 and 410 are returned as `Gone`; every other
    /// failure, after the retries, fails the sync.
    pub(super) fn distribution(&mut self, url: &str) -> Result<Fetched> {
        match self.blob(url)? {
            Outcome::Done(blob) => Ok(Fetched::Body(blob)),
            Outcome::Gone(status) => Ok(Fetched::Gone(status)),
            Outcome::Exhausted(error) => Err(error),
        }
    }
}

fn read_body(input: Download, limit: u64, url: &str) -> std::result::Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    input
        .body
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| Failure::Transient(fetch_error(url, error.into())))?;
    if bytes.len() as u64 > limit {
        return Err(Failure::Fatal(catalog_error(format!(
            "{url} exceeds {limit} bytes"
        ))));
    }
    Ok(bytes)
}

/// Name resolution and connection failures, timeouts, broken transfers, and HTTP 408,
/// 500, 502, 503 and 504 are retried.
fn transient(error: &ureq::Error) -> bool {
    matches!(
        error,
        ureq::Error::StatusCode(408 | 500 | 502 | 503 | 504)
            | ureq::Error::Io(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::Timeout(_)
            | ureq::Error::BodyStalled
    )
}

/// Enumerates a list twice and keeps the first enumeration only when both agree on
/// `compared` (ADR 0017). Fontsource compares family by family instead (ADR 0048).
pub(super) fn twice<F, T>(
    fetcher: &mut Fetcher<F>,
    publisher: Publisher,
    mut enumerate: impl FnMut(&mut Fetcher<F>) -> Result<(T, Value)>,
) -> Result<T>
where
    F: FnMut(&Request<'_>) -> AssetResponse,
{
    let (first, compared) = enumerate(fetcher)?;
    let (_, again) = enumerate(fetcher)?;
    if compared != again {
        return Err(catalog_error(format!(
            "The {} list differed between two enumerations",
            publisher.name()
        )));
    }
    Ok(first)
}

/// Resolves the head of a GitHub repository's default branch to a complete commit ID.
pub(super) fn github_head<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    repository: &str,
) -> Result<(String, Vec<ResponseRecord>)> {
    let api = format!("https://api.github.com/repos/{repository}");
    let (value, first) = fetcher.json(&api)?;
    let branch = value["default_branch"]
        .as_str()
        .filter(|branch| {
            check_member_name(branch).is_ok()
                && branch
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte))
        })
        .ok_or_else(|| catalog_error(format!("{api}: No valid default branch")))?
        .to_owned();
    let url = format!("{api}/git/ref/heads/{branch}");
    let (reference, second) = fetcher.json(&url)?;
    let object = &reference["object"];
    match (object["type"].as_str(), object["sha"].as_str()) {
        (Some("commit"), Some(sha)) if commit_id(sha) => Ok((sha.to_owned(), vec![first, second])),
        _ => Err(catalog_error(format!("{url}: The branch is not a commit"))),
    }
}

/// A complete commit ID, in the lowercase form Git prints.
pub(super) fn commit_id(revision: &str) -> bool {
    revision.len() == 40
        && revision
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Percent-encodes a path for a URL, keeping `/` and the unreserved characters.
pub(super) fn encode_path(path: &str) -> String {
    path.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// Whether a member is a TTF, OTF, TTC or OTC file by its extension.
pub(super) fn font_file(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        ["ttf", "otf", "ttc", "otc"]
            .iter()
            .any(|format| extension.eq_ignore_ascii_case(format))
    })
}

fn fetch_error(url: &str, error: ureq::Error) -> Error {
    Error::new("network", format!("{url}: {error}"))
}

pub(crate) fn fuzz_upstream_record(data: &[u8]) {
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(data) {
        let _ = fontsource::release(&value);
        let _ = sil::candidate(&value);
        let _ = debian::Deb::from_record(&value, "https://example.invalid/fuzz.deb".into());
    }
}

pub(crate) fn fuzz_license(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = license::kind(&text);
    let _ = license::notice(&text);
    let _ = sil::check_ofl(data);
}
