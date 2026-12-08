//! Local catalogs generated from the font lists of upstream publishers (ADR 0015).
//!
//! A publisher module reads its list and decides, per entry, what to include. This
//! module fetches, records the responses and entries in `upstream.json`, and writes the
//! snapshot in the form ADR 0021 reads.

use super::{
    AssetResponse, CatalogFace, Files, LicenseDocument, LicenseKind, Provenance, Result, Snapshot,
    add_faces, catalog_error, check_version, download, https_agent, insert_asset, read_bounded,
    sorted_documents, write_snapshot,
};
use crate::{DocumentRole, Error, base64::STANDARD, sha256};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, str::FromStr};

mod fixed;
mod sil;

pub(super) use fixed::{Fixed, REGISTERED};

/// The version of the `upstream.json` form.
const FORMAT: u32 = 1;

/// A publisher whose list ktav can synchronize.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Publisher {
    Sil,
}

impl Publisher {
    /// The publishers that `sync_all` reads.
    pub const ALL: [Self; 1] = [Self::Sil];

    /// The name used on the command line and in `upstream.json`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sil => "sil",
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
    let agent = https_agent();
    sync_with(
        &[(publisher, Some(revision))],
        &[],
        version,
        output,
        |url| download(&agent, url),
    )
}

/// Synchronizes every registered publisher at the current head of its list, and the
/// fixed distributions of ADR 0016, into one ZIP.
pub fn sync_all(version: &str, output: &Path) -> Result<Snapshot> {
    let agent = https_agent();
    let publishers: Vec<_> = Publisher::ALL
        .into_iter()
        .map(|publisher| (publisher, None))
        .collect();
    sync_with(&publishers, &REGISTERED, version, output, |url| {
        download(&agent, url)
    })
}

/// Synchronizes each publisher at its revision, or at the head of its list for `None`,
/// and the `fixed` distributions, recorded as one publisher when there are any. The
/// output is written only after every publisher has been read and verified.
pub(super) fn sync_with(
    publishers: &[(Publisher, Option<&str>)],
    fixed: &[Fixed<'_>],
    version: &str,
    output: &Path,
    retrieve: impl FnMut(&str) -> AssetResponse,
) -> Result<Snapshot> {
    check_version(version)?;
    for (publisher, revision) in publishers {
        if let Some(revision) = revision {
            match publisher {
                Publisher::Sil => sil::check_revision(revision)?,
            }
        }
    }
    let mut fetcher = Fetcher { retrieve };
    let mut listings = publishers
        .iter()
        .map(|(publisher, revision)| match publisher {
            Publisher::Sil => sil::read(&mut fetcher, *revision),
        })
        .collect::<Result<Vec<_>>>()?;
    if !fixed.is_empty() {
        listings.push(fixed::read(&mut fetcher, fixed)?);
    }

    let mut files = Files::new();
    let mut fonts = BTreeMap::new();
    let mut records = Vec::new();
    let mut entries = Vec::new();
    for listing in listings {
        records.push(listing.record);
        for (entry, package) in listing.entries {
            if let Some(package) = package {
                add_package(&mut files, &mut fonts, package)?;
            }
            entries.push(entry);
        }
    }
    if fonts.is_empty() {
        return Err(catalog_error("No fonts could be included in the catalog"));
    }
    let upstream = Upstream {
        format: FORMAT,
        report: Report {
            included_fonts: fonts.len(),
            excluded_entries: entries
                .iter()
                .filter(|entry| entry.exclusion.is_some())
                .count(),
        },
        publishers: records,
        entries,
    };
    let upstream =
        serde_json::to_vec(&upstream).map_err(|error| catalog_error(error.to_string()))?;
    write_snapshot(version, files, fonts, Some(&upstream), output)
}

/// The publisher's list as read, and each entry with the package to include, if any.
struct Listing {
    record: PublisherRecord,
    entries: Vec<(EntryRecord, Option<Package>)>,
}

/// The fonts and documents of one entry, read from one distribution.
struct Package {
    source: String,
    release: String,
    url: String,
    archive_sha256: String,
    license_kind: LicenseKind,
    documents: Vec<(String, Vec<u8>, DocumentRole)>,
    fonts: Vec<(String, Vec<u8>)>,
}

fn add_package(
    files: &mut Files,
    fonts: &mut BTreeMap<String, crate::FontInfo>,
    package: Package,
) -> Result<()> {
    let provenance = |member: String| Provenance {
        source: package.source.clone(),
        release: package.release.clone(),
        url: package.url.clone(),
        archive_sha256: package.archive_sha256.clone(),
        member,
    };
    let documents = package
        .documents
        .into_iter()
        .map(|(member, bytes, role)| {
            let (path, sha256) = insert_asset(files, provenance(member), bytes, "documents", true)?;
            Ok(LicenseDocument { path, sha256, role })
        })
        .collect::<Result<Vec<_>>>()?;
    let documents = sorted_documents(documents);
    for (member, bytes) in package.fonts {
        let (path, digest) = insert_asset(files, provenance(member), bytes, "fonts", true)?;
        let face = CatalogFace {
            path: &path,
            sha256: &digest,
            documents: &documents,
            source: &package.source,
            release: &package.release,
            license_kind: package.license_kind,
        };
        add_faces(fonts, &face, &files[&path].1)?;
    }
    Ok(())
}

#[derive(Serialize)]
struct Upstream {
    format: u32,
    publishers: Vec<PublisherRecord>,
    entries: Vec<EntryRecord>,
    report: Report,
}

#[derive(Serialize)]
struct PublisherRecord {
    publisher: &'static str,
    revision: Option<String>,
    responses: Vec<ResponseRecord>,
}

/// A response received to read a list, with its body in Base64.
#[derive(Serialize)]
struct ResponseRecord {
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
struct EntryRecord {
    publisher: &'static str,
    id: String,
    metadata: Value,
    files: Vec<FileRecord>,
    exclusion: Option<String>,
}

/// A fetched file: the distribution itself (`path` is `None`) or a member of it.
#[derive(Serialize)]
struct FileRecord {
    path: Option<String>,
    url: String,
    sha256: String,
}

#[derive(Serialize)]
struct Report {
    included_fonts: usize,
    excluded_entries: usize,
}

/// The largest list response read into memory.
const LIST_LIMIT: u64 = 64 << 20;
/// The largest distribution read into memory.
const DISTRIBUTION_LIMIT: u64 = 1 << 30;

/// A distribution the publisher answered with HTTP 404 or 410, or its bytes.
enum Fetched {
    Body(Vec<u8>),
    Gone(u16),
}

struct Fetcher<F> {
    retrieve: F,
}

impl<F: FnMut(&str) -> AssetResponse> Fetcher<F> {
    /// Fetches a response needed to read a list; every failure fails the sync.
    fn list(&mut self, url: &str) -> Result<(Vec<u8>, ResponseRecord)> {
        let input = (self.retrieve)(url).map_err(|error| fetch_error(url, error))?;
        let body = read_bounded(input.body, LIST_LIMIT, url)
            .map_err(|error| Error::new(error.code, format!("{url}: {}", error.message)))?;
        let record = ResponseRecord::new(url, &body);
        Ok((body, record))
    }

    /// Fetches a distribution. Only HTTP 404 and 410 are returned as `Gone`; every other
    /// failure fails the sync, since ADR 0017's retries are not implemented yet.
    fn distribution(&mut self, url: &str) -> Result<Fetched> {
        match (self.retrieve)(url) {
            Ok(input) => read_bounded(input.body, DISTRIBUTION_LIMIT, url)
                .map(Fetched::Body)
                .map_err(|error| Error::new(error.code, format!("{url}: {}", error.message))),
            Err(ureq::Error::StatusCode(status @ (404 | 410))) => Ok(Fetched::Gone(status)),
            Err(error) => Err(fetch_error(url, error)),
        }
    }
}

/// Whether a ZIP member is a TTF, OTF, TTC or OTC file by its extension.
fn font_file(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        ["ttf", "otf", "ttc", "otc"]
            .iter()
            .any(|format| extension.eq_ignore_ascii_case(format))
    })
}

fn fetch_error(url: &str, error: ureq::Error) -> Error {
    Error::new("network", format!("{url}: {error}"))
}
