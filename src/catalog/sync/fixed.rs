//! Distributions pinned in ktav by version, URL, SHA-256 and license path (ADR 0016).

use super::{
    Blob, EntryRecord, Fetched, Fetcher, FileRecord, FontMember, Member, Package, Request, changed,
    font_file, license,
};
use crate::catalog::{AssetResponse, catalog_error, member_bytes};
use crate::zip::ZipArchive;
use crate::{Error, LicenseKind, Result, read_faces};
use serde_json::{Value, json};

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

/// Fetches a fixed distribution and checks its SHA-256 before reading it. Every
/// failure, HTTP 404 and 410 included, fails the sync: a pinned ZIP is never excluded.
/// Returns the entry, the package and the SHA-256 of the ZIP.
pub(super) fn read<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    fixed: &Fixed<'_>,
) -> Result<(EntryRecord, Package, String)> {
    let blob = fetch(fetcher, fixed.url)?;
    let files = vec![FileRecord::new(fixed.url, None, &blob.sha256)];
    let package = package(fixed, &blob)?;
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
    Ok((entry, package, blob.sha256))
}

/// Fetches a fixed distribution recorded in an inventory: from its entry, not from the
/// registration in ktav. The license kind is read from the pinned license document.
pub(super) fn recheck<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    entry: &Value,
) -> Result<Package> {
    let id = entry["id"].as_str().unwrap_or_default();
    let metadata = &entry["metadata"];
    let field = |key: &str| {
        metadata[key]
            .as_str()
            .ok_or_else(|| catalog_error(format!("fixed {id}: Invalid inventory entry")))
    };
    let version = field("version")?;
    let name = id.strip_suffix(&format!("-{version}")).unwrap_or(id);
    let url = field("url")?;
    let blob = fetch(fetcher, url)?;
    let recorded = super::to_value(&vec![FileRecord::new(url, None, &blob.sha256)])?;
    if recorded != entry["files"] {
        return Err(Error::new(
            "hash_mismatch",
            format!("fixed {id}: The fetched files differ from the inventory"),
        ));
    }
    let license_path = field("license")?;
    let archive_file = blob.file.as_file().try_clone()?;
    let mut archive = ZipArchive::new(archive_file)
        .map_err(|error| catalog_error(format!("{url}: Invalid ZIP: {error}")))?;
    let text = member_bytes(&mut archive, license_path)?;
    let license_kind = license::kind(&String::from_utf8_lossy(&text)).ok_or_else(|| {
        changed(
            PUBLISHER,
            id,
            "its license is not a full text of a known kind",
        )
    })?;
    let fixed = Fixed {
        publisher: field("publisher")?,
        name,
        version,
        url,
        sha256: field("sha256")?,
        license: license_path,
        license_kind,
    };
    package(&fixed, &blob)
}

fn fetch<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    url: &str,
) -> Result<Blob> {
    match fetcher.distribution(url)? {
        Fetched::Body(blob) => Ok(blob),
        Fetched::Gone(status) => Err(Error::new("network", format!("{url}: HTTP {status}"))),
    }
}

/// Reads every TTF, OTF, TTC and OTC file of a ZIP whose SHA-256 is the pinned one,
/// with the pinned license document.
fn package(fixed: &Fixed<'_>, blob: &Blob) -> Result<Package> {
    if blob.sha256 != fixed.sha256 {
        return Err(Error::new(
            "hash_mismatch",
            format!("{}: SHA-256 mismatch", fixed.url),
        ));
    }
    let invalid = |message: String| catalog_error(format!("{}: {message}", fixed.url));
    let mut archive = ZipArchive::new(blob.file.as_file().try_clone()?)
        .map_err(|error| invalid(format!("Invalid ZIP: {error}")))?;
    let names: Vec<String> = archive
        .file_names()
        .filter(|name| font_file(name))
        .map(str::to_owned)
        .collect();
    let member = |name: String, bytes: Vec<u8>| Member {
        member: name,
        url: fixed.url.to_owned(),
        archive_sha256: fixed.sha256.to_owned(),
        bytes,
    };
    let license = member_bytes(&mut archive, fixed.license)?;
    let fonts = names
        .into_iter()
        .map(|name| {
            let bytes = member_bytes(&mut archive, &name)?;
            read_faces(&bytes).map_err(|error| invalid(format!("{name}: {}", error.message)))?;
            Ok(FontMember {
                file: member(name, bytes),
                documents: vec![fixed.license.to_owned()],
                license_kind: fixed.license_kind,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if fonts.is_empty() {
        return Err(invalid("No TTF, OTF, TTC or OTC file".into()));
    }
    Ok(Package {
        source: fixed.publisher.to_owned(),
        release: fixed.version.to_owned(),
        documents: vec![member(fixed.license.to_owned(), license)],
        fonts,
    })
}
