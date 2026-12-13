//! The SIL font collection (`silnrsi/fonts`) and its `families.json` (ADR 0015).

use super::{
    Blob, EntryRecord, Fetched, Fetcher, FileRecord, FontMember, Member, Package, Plan, Planned,
    Publisher, PublisherRecord, Request, changed, commit_id, font_file, github_head,
};
use crate::catalog::{
    AssetResponse, catalog_error, check_member_name, check_url, check_version, member_bytes,
};
use crate::zip::ZipArchive;
use crate::{LicenseKind, Result, read_faces, sha256};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fs::File, path::Path};

const SOURCE: &str = "SIL Global";
const REPOSITORY: &str = "silnrsi/fonts";
const LIST_ROOT: &str = "https://raw.githubusercontent.com/silnrsi/fonts";
const DOWNLOADS: &str = "https://software.sil.org/downloads/r/";
const LICENSE: &str = "OFL.txt";
const OFL: &str = include_str!("../ofl-1.1.txt");

/// A complete commit ID, in the lowercase form Git prints.
pub(super) fn check_revision(revision: &str) -> Result<()> {
    if !commit_id(revision) {
        return Err(catalog_error(format!(
            "The SIL revision must be a complete lowercase Git commit ID: {revision}"
        )));
    }
    Ok(())
}

/// Reads `families.json` at `revision`, or at the head of the default branch for `None`,
/// and plans every entry: a candidate fetches its distribution, others are excluded.
pub(super) fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    revision: Option<&str>,
) -> Result<(PublisherRecord, Vec<Planned>)> {
    let (revision, mut responses) = match revision {
        Some(revision) => (revision.to_owned(), Vec::new()),
        None => github_head(fetcher, REPOSITORY)?,
    };
    check_revision(&revision)?;
    let url = format!("{LIST_ROOT}/{revision}/families.json");
    let (list, response) = fetcher.list(&url)?;
    responses.push(response);
    let list: Map<String, Value> = serde_json::from_slice(&list)
        .map_err(|error| catalog_error(format!("{url}: Invalid families.json: {error}")))?;
    let planned = list
        .into_iter()
        .map(|(id, metadata)| {
            let plan = match candidate(&metadata) {
                Ok(candidate) => Plan::Sil(candidate.url.to_owned()),
                Err(reason) => Plan::Excluded(reason),
            };
            Planned { id, metadata, plan }
        })
        .collect();
    Ok((
        PublisherRecord {
            publisher: Publisher::Sil.name(),
            revision: Some(revision),
            responses,
        },
        planned,
    ))
}

/// Decides every entry. Entries that share a distribution are decided after one fetch
/// of it; each included package is passed to `emit` as soon as it is read.
pub(super) fn process<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    planned: Vec<Planned>,
    emit: &mut impl FnMut(Package) -> Result<()>,
) -> Result<Vec<EntryRecord>> {
    let mut urls: Vec<String> = planned
        .iter()
        .filter_map(|planned| match &planned.plan {
            Plan::Sil(url) => Some(url.clone()),
            _ => None,
        })
        .collect();
    urls.sort_unstable();
    urls.dedup();
    let mut decisions = BTreeMap::<String, Decision>::new();
    for url in &urls {
        let fetched = fetcher.distribution(url)?;
        let mut distribution = Distribution::open(url, fetched);
        for entry in &planned {
            if matches!(&entry.plan, Plan::Sil(entry_url) if entry_url == url)
                && let Ok(candidate) = candidate(&entry.metadata)
            {
                let decision = distribution.decide(&candidate);
                decisions.insert(entry.id.clone(), decision);
            }
        }
    }
    planned
        .into_iter()
        .map(|Planned { id, metadata, plan }| {
            let decision = match plan {
                Plan::Excluded(reason) => Decision {
                    files: Vec::new(),
                    outcome: Err(reason),
                },
                _ => decisions.remove(&id).unwrap_or_else(|| Decision {
                    files: Vec::new(),
                    outcome: Err("The distribution was not fetched".into()),
                }),
            };
            let exclusion = match decision.outcome {
                Ok(package) => {
                    emit(package)?;
                    None
                }
                Err(reason) => Some(reason),
            };
            Ok(EntryRecord {
                publisher: Publisher::Sil.name(),
                id,
                metadata,
                files: decision.files,
                exclusion,
            })
        })
        .collect()
}

/// Fetches the distribution of an included entry of an inventory again, and checks that
/// it is decided the same way with the same files.
pub(super) fn recheck<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    entry: &Value,
) -> Result<Package> {
    let id = entry["id"].as_str().unwrap_or_default();
    let candidate = candidate(&entry["metadata"]).map_err(|reason| changed("sil", id, &reason))?;
    let url = entry["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["path"].is_null()))
        .and_then(|file| file["url"].as_str())
        .ok_or_else(|| catalog_error(format!("sil {id}: Invalid inventory entry")))?;
    let fetched = fetcher.distribution(url)?;
    let mut distribution = Distribution::open(url, fetched);
    let decision = distribution.decide(&candidate);
    if super::to_value(&decision.files)? != entry["files"] {
        return Err(crate::Error::new(
            "hash_mismatch",
            format!("sil {id}: The fetched files differ from the inventory"),
        ));
    }
    decision
        .outcome
        .map_err(|reason| changed("sil", id, &reason))
}

/// An entry whose list record names a redistributable, versioned SIL ZIP.
pub(super) struct Candidate<'a> {
    url: &'a str,
    version: &'a str,
    root: Option<&'a str>,
    fonts: Vec<&'a str>,
}

pub(super) fn candidate(entry: &Value) -> std::result::Result<Candidate<'_>, String> {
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

/// The files fetched for an entry, and its package or the reason it was excluded.
struct Decision {
    files: Vec<FileRecord>,
    outcome: std::result::Result<Package, String>,
}

/// A fetched distribution, or why it cannot be read.
struct Distribution<'a> {
    url: &'a str,
    sha256: Option<String>,
    archive: std::result::Result<(ZipArchive<File>, Blob), String>,
}

impl<'a> Distribution<'a> {
    fn open(url: &'a str, fetched: Fetched) -> Self {
        match fetched {
            Fetched::Gone(status) => Self {
                url,
                sha256: None,
                archive: Err(format!("HTTP {status}")),
            },
            Fetched::Body(blob) => Self {
                url,
                sha256: Some(blob.sha256.clone()),
                archive: blob
                    .file
                    .as_file()
                    .try_clone()
                    .map_err(|error| error.to_string())
                    .and_then(|file| {
                        ZipArchive::new(file).map_err(|error| format!("Invalid ZIP: {error}"))
                    })
                    .map(|archive| (archive, blob)),
            },
        }
    }

    fn decide(&mut self, candidate: &Candidate<'_>) -> Decision {
        let url = self.url;
        let mut files: Vec<FileRecord> = self
            .sha256
            .iter()
            .map(|digest| FileRecord::new(url, None, digest))
            .collect();
        let outcome = match (&mut self.archive, &self.sha256) {
            (Ok((archive, _)), Some(digest)) => {
                package(url, candidate, archive, digest, &mut files)
            }
            (Err(reason), _) => Err(reason.clone()),
            (Ok(_), None) => Err("The distribution was not fetched".into()),
        };
        Decision { files, outcome }
    }
}

/// Reads the license and fonts of a candidate, recording each member read in `files`.
fn package(
    url: &str,
    candidate: &Candidate<'_>,
    archive: &mut ZipArchive<File>,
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
            .inspect(|bytes| files.push(FileRecord::new(url, Some(member), &sha256(bytes))))
            .map_err(|error| error.message)
    };
    let license_bytes = read(&license)?;
    check_ofl(&license_bytes).map_err(|reason| format!("{license}: {reason}"))?;

    let member = |name: String, bytes: Vec<u8>| Member {
        member: name,
        url: url.to_owned(),
        archive_sha256: digest.to_owned(),
        bytes,
    };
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
            Ok(FontMember {
                file: member((*font).to_owned(), bytes),
                documents: vec![license.clone()],
                license_kind: LicenseKind::Ofl11,
            })
        })
        .collect::<std::result::Result<Vec<_>, String>>()?;
    Ok(Package {
        source: SOURCE.to_owned(),
        release: candidate.version.to_owned(),
        documents: vec![member(license, license_bytes)],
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
pub(super) fn check_ofl(bytes: &[u8]) -> std::result::Result<(), &'static str> {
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
