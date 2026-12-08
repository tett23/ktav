//! Distributions pinned in ktav by version, URL, SHA-256 and license path (ADR 0016).

use super::{
    EntryRecord, Fetched, Fetcher, FileRecord, Listing, Package, PublisherRecord, font_file,
};
use crate::catalog::{AssetResponse, catalog_error, check_hash, member_bytes};
use crate::zip::ZipArchive;
use crate::{DocumentRole, Error, LicenseKind, Result, read_faces, sha256};
use serde_json::json;
use std::io::Cursor;

/// The `publisher` of the fixed distributions in `upstream.json`.
pub(in crate::catalog) const PUBLISHER: &str = "fixed";

/// A distribution whose ZIP is used only when its SHA-256 matches `sha256`.
#[derive(Clone, Copy, Debug)]
pub(in crate::catalog) struct Fixed<'a> {
    /// The publisher of ADR 0017, used as the source of the fonts.
    pub publisher: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    pub url: &'a str,
    pub sha256: &'a str,
    /// The path in the ZIP of the license document that applies to every font.
    pub license: &'a str,
    pub license_kind: LicenseKind,
}

impl Fixed<'_> {
    /// The entry ID: the name and version.
    pub(in crate::catalog) fn id(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }
}

/// The fixed distributions that `sync_all` reads, from the research of 2026-12-05.
pub(in crate::catalog) const REGISTERED: [Fixed<'static>; 3] = [
    Fixed {
        publisher: "adobe",
        name: "source-serif",
        version: "4.005R",
        url: "https://github.com/adobe-fonts/source-serif/releases/download/4.005R/source-serif-4.005_Desktop.zip",
        sha256: "549fdb8f9a682bd06944298621404969f6de77c2e422ff3b8244a1dcd6a0c425",
        license: "source-serif-4.005_Desktop/LICENSE.md",
        license_kind: LicenseKind::Ofl11,
    },
    Fixed {
        publisher: "theleague",
        name: "league-spartan",
        version: "2.220",
        url: "https://github.com/theleagueof/league-spartan/releases/download/2.220/LeagueSpartan-2.220.zip",
        sha256: "7de07d919332c1e7a95744fdff78facf44588f093ce023dc34826bda12bf56d0",
        license: "LeagueSpartan-2.220/OFL.md",
        license_kind: LicenseKind::Ofl11,
    },
    Fixed {
        publisher: "fontlibrary",
        name: "bagnard",
        version: "9747d80ddaf841eb2779ed45ea1d8ac2",
        url: "https://fontlibrary.org/assets/downloads/bagnard/9747d80ddaf841eb2779ed45ea1d8ac2/bagnard.zip",
        sha256: "dfa594015765ca34eb52d3bab074385d3f6101306ffd821038576b4810cedefb",
        license: "Bagnard-master/OFL.txt",
        license_kind: LicenseKind::Ofl11,
    },
];

/// Fetches every fixed distribution and checks its SHA-256 before reading it. Every
/// failure, HTTP 404 and 410 included, fails the sync: a pinned ZIP is never excluded.
pub(super) fn read<F: FnMut(&str) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    fixed: &[Fixed<'_>],
) -> Result<Listing> {
    let entries = fixed
        .iter()
        .map(|fixed| {
            let bytes = match fetcher.distribution(fixed.url)? {
                Fetched::Body(bytes) => bytes,
                Fetched::Gone(status) => {
                    return Err(Error::new(
                        "network",
                        format!("{}: HTTP {status}", fixed.url),
                    ));
                }
            };
            let files = vec![FileRecord {
                path: None,
                url: fixed.url.to_owned(),
                sha256: sha256(&bytes),
            }];
            let package = package(fixed, bytes)?;
            let entry = EntryRecord {
                publisher: PUBLISHER,
                id: fixed.id(),
                metadata: json!({
                    "publisher": fixed.publisher,
                    "version": fixed.version,
                    "url": fixed.url,
                    "sha256": fixed.sha256,
                    "license": fixed.license,
                }),
                files,
                exclusion: None,
            };
            Ok((entry, Some(package)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Listing {
        record: PublisherRecord {
            publisher: PUBLISHER,
            revision: None,
            responses: Vec::new(),
        },
        entries,
    })
}

/// Reads every TTF, OTF, TTC and OTC file of a ZIP whose SHA-256 is the pinned one,
/// with the pinned license document.
fn package(fixed: &Fixed<'_>, bytes: Vec<u8>) -> Result<Package> {
    check_hash(&bytes, fixed.sha256, fixed.url)?;
    let digest = fixed.sha256.to_owned();
    let invalid = |message: String| catalog_error(format!("{}: {message}", fixed.url));
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| invalid(format!("Invalid ZIP: {error}")))?;
    let names: Vec<String> = archive
        .file_names()
        .filter(|name| font_file(name))
        .map(str::to_owned)
        .collect();
    let license = member_bytes(&mut archive, fixed.license)?;
    let fonts = names
        .into_iter()
        .map(|name| {
            let bytes = member_bytes(&mut archive, &name)?;
            read_faces(&bytes).map_err(|error| invalid(format!("{name}: {}", error.message)))?;
            Ok((name, bytes))
        })
        .collect::<Result<Vec<_>>>()?;
    if fonts.is_empty() {
        return Err(invalid("No TTF, OTF, TTC or OTC file".into()));
    }
    Ok(Package {
        source: fixed.publisher.to_owned(),
        release: fixed.version.to_owned(),
        url: fixed.url.to_owned(),
        archive_sha256: digest,
        license_kind: fixed.license_kind,
        documents: vec![(fixed.license.to_owned(), license, DocumentRole::License)],
        fonts,
    })
}
