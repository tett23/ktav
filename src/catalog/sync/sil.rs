//! The SIL font collection (`silnrsi/fonts`) and its `families.json` (ADR 0015).

use super::{
    EntryRecord, Fetched, Fetcher, FileRecord, Listing, Package, Publisher, PublisherRecord,
};
use crate::catalog::{
    AssetResponse, catalog_error, check_member_name, check_url, check_version, member_bytes,
};
use crate::zip::ZipArchive;
use crate::{DocumentRole, LicenseKind, Result, read_faces, sha256};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, io::Cursor, path::Path};

const SOURCE: &str = "SIL Global";
const REPOSITORY: &str = "https://api.github.com/repos/silnrsi/fonts";
const LIST_ROOT: &str = "https://raw.githubusercontent.com/silnrsi/fonts";
const DOWNLOADS: &str = "https://software.sil.org/downloads/r/";
const LICENSE: &str = "OFL.txt";
const OFL: &str = include_str!("../ofl-1.1.txt");

/// A complete commit ID, in the lowercase form Git prints.
pub(super) fn check_revision(revision: &str) -> Result<()> {
    if revision.len() != 40
        || !revision
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(catalog_error(format!(
            "The SIL revision must be a complete lowercase Git commit ID: {revision}"
        )));
    }
    Ok(())
}

/// Reads `families.json` at `revision`, or at the head of the default branch for `None`,
/// and decides every entry.
pub(super) fn read<F: FnMut(&str) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    revision: Option<&str>,
) -> Result<Listing> {
    let (revision, mut responses) = match revision {
        Some(revision) => (revision.to_owned(), Vec::new()),
        None => head(fetcher)?,
    };
    check_revision(&revision)?;
    let url = format!("{LIST_ROOT}/{revision}/families.json");
    let (list, response) = fetcher.list(&url)?;
    responses.push(response);
    let list: Map<String, Value> = serde_json::from_slice(&list)
        .map_err(|error| catalog_error(format!("{url}: Invalid families.json: {error}")))?;

    // Entries that share a distribution are decided after one fetch of it.
    let candidates: Vec<(&String, &Value, std::result::Result<Candidate<'_>, String>)> = list
        .iter()
        .map(|(id, metadata)| (id, metadata, candidate(metadata)))
        .collect();
    let mut decisions = BTreeMap::<&str, Decision>::new();
    let mut urls: Vec<&str> = candidates
        .iter()
        .filter_map(|(_, _, candidate)| candidate.as_ref().ok().map(|c| c.url))
        .collect();
    urls.sort_unstable();
    urls.dedup();
    for url in urls {
        let fetched = fetcher.distribution(url)?;
        let mut distribution = Distribution::open(url, fetched);
        for (id, _, candidate) in &candidates {
            if let Ok(candidate) = candidate
                && candidate.url == url
            {
                decisions.insert(id.as_str(), distribution.decide(candidate));
            }
        }
    }

    let entries = candidates
        .into_iter()
        .map(|(id, metadata, candidate)| {
            let decision = match candidate {
                Ok(_) => decisions.remove(id.as_str()).unwrap_or_else(|| Decision {
                    files: Vec::new(),
                    outcome: Err("The distribution was not fetched".into()),
                }),
                Err(reason) => Decision {
                    files: Vec::new(),
                    outcome: Err(reason),
                },
            };
            let (exclusion, package) = match decision.outcome {
                Ok(package) => (None, Some(package)),
                Err(reason) => (Some(reason), None),
            };
            let entry = EntryRecord {
                publisher: Publisher::Sil.name(),
                id: id.clone(),
                metadata: metadata.clone(),
                files: decision.files,
                exclusion,
            };
            (entry, package)
        })
        .collect();
    Ok(Listing {
        record: PublisherRecord {
            publisher: Publisher::Sil.name(),
            revision: Some(revision),
            responses,
        },
        entries,
    })
}

/// Resolves the head of the repository's default branch to a complete commit ID.
fn head<F: FnMut(&str) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
) -> Result<(String, Vec<super::ResponseRecord>)> {
    let (repository, first) = fetcher.list(REPOSITORY)?;
    let branch = serde_json::from_slice::<Value>(&repository)
        .ok()
        .and_then(|value| value["default_branch"].as_str().map(str::to_owned))
        .filter(|branch| {
            check_member_name(branch).is_ok()
                && branch
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte))
        })
        .ok_or_else(|| catalog_error(format!("{REPOSITORY}: No valid default branch")))?;
    let url = format!("{REPOSITORY}/git/ref/heads/{branch}");
    let (reference, second) = fetcher.list(&url)?;
    let reference: Value = serde_json::from_slice(&reference)
        .map_err(|error| catalog_error(format!("{url}: {error}")))?;
    let object = &reference["object"];
    match (object["type"].as_str(), object["sha"].as_str()) {
        (Some("commit"), Some(sha)) => Ok((sha.to_owned(), vec![first, second])),
        _ => Err(catalog_error(format!("{url}: The branch is not a commit"))),
    }
}

/// An entry whose list record names a redistributable, versioned SIL ZIP.
struct Candidate<'a> {
    url: &'a str,
    version: &'a str,
    root: Option<&'a str>,
    fonts: Vec<&'a str>,
}

fn candidate(entry: &Value) -> std::result::Result<Candidate<'_>, String> {
    if entry["distributable"].as_bool() != Some(true) || entry["license"].as_str() != Some("OFL") {
        return Err("Not marked redistributable under the OFL".into());
    }
    let version = entry["version"]
        .as_str()
        .filter(|version| check_version(version).is_ok())
        .ok_or("No valid version")?;
    let url = entry["packageurl"].as_str().ok_or("No package URL")?;
    let relative = url
        .strip_prefix(DOWNLOADS)
        .filter(|relative| {
            check_url(url).is_ok()
                && check_member_name(relative).is_ok()
                && relative
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte))
        })
        .ok_or_else(|| format!("The package URL is not under {DOWNLOADS}"))?;
    if !versioned(relative, version) {
        return Err(format!("The package URL is not a ZIP of version {version}"));
    }
    let root = match &entry["ziproot"] {
        Value::Null => None,
        Value::String(root) if root.is_empty() => None,
        Value::String(root) if check_member_name(root).is_ok() => Some(root.as_str()),
        _ => return Err("Invalid ziproot".into()),
    };
    let mut fonts: Vec<&str> = entry["files"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, file)| file["zippath"].as_str())
        .filter(|path| font_file(path))
        .collect();
    fonts.sort_unstable();
    fonts.dedup();
    if fonts.is_empty() {
        return Err("No TTF, OTF, TTC or OTC file has a zippath".into());
    }
    if let Some(path) = fonts.iter().find(|path| check_member_name(path).is_err()) {
        return Err(format!("Invalid zippath {path}"));
    }
    Ok(Candidate {
        url,
        version,
        root,
        fonts,
    })
}

/// Whether the ZIP's file name carries `-VERSION` before `.zip` or a further `-` part.
fn versioned(relative: &str, version: &str) -> bool {
    let Some(stem) = relative
        .rsplit('/')
        .next()
        .and_then(|name| name.strip_suffix(".zip"))
    else {
        return false;
    };
    let marker = format!("-{version}");
    stem.match_indices(&marker).any(|(at, _)| {
        at > 0
            && stem[at + marker.len()..]
                .chars()
                .next()
                .is_none_or(|next| next == '-')
    })
}

fn font_file(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        ["ttf", "otf", "ttc", "otc"]
            .iter()
            .any(|format| extension.eq_ignore_ascii_case(format))
    })
}

/// The files fetched for an entry, and its package or the reason it was excluded.
struct Decision {
    files: Vec<FileRecord>,
    outcome: std::result::Result<Package, String>,
}

/// A fetched distribution, or why it cannot be read.
struct Distribution<'a> {
    url: &'a str,
    sha256: Option<String>,
    archive: std::result::Result<ZipArchive<Cursor<Vec<u8>>>, String>,
}

impl<'a> Distribution<'a> {
    fn open(url: &'a str, fetched: Fetched) -> Self {
        match fetched {
            Fetched::Gone(status) => Self {
                url,
                sha256: None,
                archive: Err(format!("HTTP {status}")),
            },
            Fetched::Body(bytes) => Self {
                url,
                sha256: Some(sha256(&bytes)),
                archive: ZipArchive::new(Cursor::new(bytes))
                    .map_err(|error| format!("Invalid ZIP: {error}")),
            },
        }
    }

    fn decide(&mut self, candidate: &Candidate<'_>) -> Decision {
        let url = self.url;
        let mut files: Vec<FileRecord> = self
            .sha256
            .iter()
            .map(|digest| file_record(url, None, digest.clone()))
            .collect();
        let outcome = match (&mut self.archive, &self.sha256) {
            (Ok(archive), Some(digest)) => package(url, candidate, archive, digest, &mut files),
            (Err(reason), _) => Err(reason.clone()),
            (Ok(_), None) => Err("The distribution was not fetched".into()),
        };
        Decision { files, outcome }
    }
}

fn file_record(url: &str, path: Option<&str>, sha256: String) -> FileRecord {
    FileRecord {
        path: path.map(str::to_owned),
        url: url.to_owned(),
        sha256,
    }
}

/// Reads the license and fonts of a candidate, recording each member read in `files`.
fn package(
    url: &str,
    candidate: &Candidate<'_>,
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    digest: &str,
    files: &mut Vec<FileRecord>,
) -> std::result::Result<Package, String> {
    let names: Vec<String> = archive.file_names().map(str::to_owned).collect();
    let scoped = candidate.root.map(|root| format!("{root}/{LICENSE}"));
    let license = scoped
        .filter(|name| names.contains(name))
        .or_else(|| {
            names
                .iter()
                .any(|name| name == LICENSE)
                .then(|| LICENSE.to_owned())
        })
        .ok_or_else(|| match candidate.root {
            Some(root) => format!("No {LICENSE} at the ZIP root or under {root}"),
            None => format!("No {LICENSE} at the ZIP root"),
        })?;
    let mut read = |member: &str| {
        member_bytes(archive, member)
            .inspect(|bytes| files.push(file_record(url, Some(member), sha256(bytes))))
            .map_err(|error| error.message)
    };
    let license_bytes = read(&license)?;
    check_ofl(&license_bytes).map_err(|reason| format!("{license}: {reason}"))?;

    let fonts = candidate
        .fonts
        .iter()
        .map(|font| {
            if !names.iter().any(|name| name == font) {
                return Err(format!("The ZIP has no {font}"));
            }
            if let Some(other) = other_license(&names, &license, font) {
                return Err(format!(
                    "Another license document {other} applies to {font}"
                ));
            }
            let bytes = read(font)?;
            read_faces(&bytes).map_err(|error| format!("{font}: {}", error.message))?;
            Ok(((*font).to_owned(), bytes))
        })
        .collect::<std::result::Result<Vec<_>, String>>()?;
    Ok(Package {
        source: SOURCE,
        release: candidate.version.to_owned(),
        url: url.to_owned(),
        archive_sha256: digest.to_owned(),
        license_kind: LicenseKind::Ofl11,
        documents: vec![(license, license_bytes, DocumentRole::License)],
        fonts,
    })
}

/// A license document, other than `license`, in a directory from the ZIP root to `font`.
fn other_license<'a>(names: &'a [String], license: &str, font: &str) -> Option<&'a str> {
    let directories: Vec<&Path> = Path::new(font).ancestors().skip(1).collect();
    names
        .iter()
        .map(String::as_str)
        .filter(|name| *name != license)
        .find(|name| {
            let path = Path::new(name);
            path.parent()
                .is_some_and(|parent| directories.contains(&parent))
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| {
                        ["ofl", "license", "licence", "copying"]
                            .iter()
                            .any(|word| stem.eq_ignore_ascii_case(word))
                    })
        })
}

/// Checks that an `OFL.txt` has a copyright notice before the full OFL 1.1 text.
fn check_ofl(bytes: &[u8]) -> std::result::Result<(), &'static str> {
    const HEADER: &str = "SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007";
    let text = std::str::from_utf8(bytes).map_err(|_| "Not UTF-8 text")?;
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
    let start = lines
        .iter()
        .position(|line| line.split_whitespace().eq(HEADER.split_whitespace()))
        .ok_or("No complete OFL 1.1 text")?;
    if !words(lines[start + 1..].iter().copied()).eq(words(OFL.lines().skip(1))) {
        return Err("No complete OFL 1.1 text");
    }
    let notice = lines[..start].iter().any(|line| {
        let line = line.trim().to_ascii_lowercase();
        line.strip_prefix("copyright")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace) && !rest.trim().is_empty())
    });
    if !notice {
        return Err("No copyright notice before the OFL 1.1 text");
    }
    Ok(())
}

fn words<'a>(lines: impl Iterator<Item = &'a str>) -> impl Iterator<Item = &'a str> {
    lines
        .filter(|line| !line.trim().chars().all(|character| character == '-'))
        .flat_map(str::split_whitespace)
}
