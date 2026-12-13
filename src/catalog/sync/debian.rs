//! Debian's font packages in `stable` (ADR 0017).
//!
//! The `Release` and `Packages.xz` indexes are read from `deb.debian.org`. Each package
//! of the `fonts` section is one distribution. Its `.deb` is fetched from the mirror,
//! and from Debian Snapshot when the mirror answers HTTP 404 or 410 or keeps failing
//! through the retries. The fonts are read with the license that the package's
//! machine-readable `copyright` file gives them.

use super::{
    Blob, Decision, Fetcher, FileRecord, FontMember, Member, Outcome, Package, Plan, Planned,
    Publisher, PublisherRecord, Request, font_file, license,
};
use crate::catalog::{AssetResponse, catalog_error, check_member_name};
use crate::{Error, LicenseKind, Result, read_faces, sha256};
use serde_json::{Map, Value, json};
use std::io::{Cursor, Read};

const MIRROR: &str = "https://deb.debian.org/debian";
const SNAPSHOT: &str = "https://snapshot.debian.org/archive/debian";
const TIMESTAMPS: &str = "https://snapshot.debian.org/mr/timestamp/";
const INDEX: &str = "main/binary-all/Packages.xz";
/// The largest decompressed `Packages` index.
const PACKAGES_LIMIT: u64 = 1 << 30;
/// The largest font or copyright file read from a package.
const MEMBER_LIMIT: u64 = 512 << 20;

/// A package to fetch: `url` is the mirror's URL, or for an inventory the recorded URL.
pub(in crate::catalog) struct Deb {
    package: String,
    version: String,
    url: String,
    snapshot: String,
    sha256: String,
}

impl Deb {
    /// The package of an inventory entry, fetched again from `url` only.
    pub(super) fn from_record(metadata: &Value, url: String) -> Result<Self> {
        let field = |key: &str| {
            metadata["package"][key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| catalog_error(format!("debian: The inventory entry has no {key}")))
        };
        Ok(Self {
            package: field("Package")?,
            version: field("Version")?,
            url,
            snapshot: metadata["snapshot"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| catalog_error("debian: The inventory entry has no snapshot"))?,
            sha256: field("SHA256")?,
        })
    }
}

pub(super) fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
) -> Result<(PublisherRecord, Vec<Planned>)> {
    let release_url = format!("{MIRROR}/dists/stable/Release");
    let (release, release_response) = fetcher.list(&release_url)?;
    let release = String::from_utf8(release)
        .map_err(|_| catalog_error(format!("{release_url}: Not UTF-8")))?;
    let fields = paragraphs(&release)
        .into_iter()
        .next()
        .ok_or_else(|| catalog_error(format!("{release_url}: Empty")))?;
    let date = field(&fields, "date")
        .and_then(timestamp)
        .ok_or_else(|| catalog_error(format!("{release_url}: No valid Date")))?;
    let (index_sha256, index_size) = field(&fields, "sha256")
        .and_then(|sums| {
            sums.lines().find_map(|line| {
                let parts: Vec<&str> = line.split_whitespace().collect();
                match parts.as_slice() {
                    [sha, size, path] if *path == INDEX => {
                        Some(((*sha).to_owned(), size.parse::<u64>().ok()?))
                    }
                    _ => None,
                }
            })
        })
        .ok_or_else(|| catalog_error(format!("{release_url}: No SHA256 of {INDEX}")))?;

    let packages_url = format!("{MIRROR}/dists/stable/{INDEX}");
    let (compressed, packages_response) = fetcher.list(&packages_url)?;
    if sha256(&compressed) != index_sha256 || compressed.len() as u64 != index_size {
        return Err(Error::new(
            "hash_mismatch",
            format!("{packages_url}: The SHA-256 or size differs from the Release file"),
        ));
    }
    let mut packages = Vec::new();
    lzma_rust2::XzReader::new(Cursor::new(&compressed), true)
        .take(PACKAGES_LIMIT + 1)
        .read_to_end(&mut packages)
        .map_err(|error| catalog_error(format!("{packages_url}: {error}")))?;
    if packages.len() as u64 > PACKAGES_LIMIT {
        return Err(catalog_error(format!("{packages_url}: Too large")));
    }
    let packages = String::from_utf8(packages)
        .map_err(|_| catalog_error(format!("{packages_url}: Not UTF-8")))?;

    let (timestamps, timestamps_response) = fetcher.json(TIMESTAMPS)?;
    let snapshot = timestamps["result"]["debian"]
        .as_array()
        .ok_or_else(|| catalog_error(format!("{TIMESTAMPS}: No Debian timestamps")))?
        .iter()
        .filter_map(Value::as_str)
        .filter(|value| valid_timestamp(value) && *value >= date.as_str())
        .min()
        .ok_or_else(|| {
            catalog_error(format!(
                "{TIMESTAMPS}: No Debian Snapshot at or after {date}"
            ))
        })?
        .to_owned();

    let planned = paragraphs(&packages)
        .into_iter()
        .filter(|stanza| field(stanza, "section").is_some_and(|section| section.trim() == "fonts"))
        .map(|stanza| plan(stanza, &snapshot))
        .collect::<Result<Vec<_>>>()?;
    Ok((
        PublisherRecord {
            publisher: Publisher::Debian.name(),
            revision: Some(date),
            responses: vec![release_response, packages_response, timestamps_response],
        },
        planned,
    ))
}

fn plan(stanza: Vec<(String, String)>, snapshot: &str) -> Result<Planned> {
    let get = |key: &str| field(&stanza, key).map(str::trim).map(str::to_owned);
    let (Some(package), Some(version)) = (get("package"), get("version")) else {
        return Err(catalog_error("debian: A package has no name or version"));
    };
    let filename = get("filename").filter(|filename| {
        check_member_name(filename).is_ok()
            && filename
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+~/".contains(&byte))
    });
    let sha = get("sha256").filter(|sha| {
        sha.len() == 64
            && sha
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    });
    let snapshot_url = filename
        .as_ref()
        .map(|filename| format!("{SNAPSHOT}/{snapshot}/{filename}"));
    let metadata = json!({
        "package": Value::Object(
            stanza
                .iter()
                .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                .collect::<Map<_, _>>(),
        ),
        "snapshot": snapshot_url,
    });
    let plan = match (filename, sha, snapshot_url) {
        (Some(filename), Some(sha256), Some(snapshot)) => Plan::Deb(Deb {
            package: package.clone(),
            version: version.clone(),
            url: format!("{MIRROR}/{filename}"),
            snapshot,
            sha256,
        }),
        _ => Plan::Excluded("The package has no valid Filename or SHA256".into()),
    };
    Ok(Planned {
        id: format!("{package}_{version}"),
        metadata,
        plan,
    })
}

/// Fetches a package from the mirror, or from Debian Snapshot after HTTP 404 or 410 or
/// retries that ran out. For an inventory, only the recorded URL is fetched.
pub(super) fn run<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    deb: &Deb,
    recheck: bool,
) -> Result<Decision> {
    let (blob, url) = match fetcher.blob(&deb.url)? {
        Outcome::Done(blob) => (blob, &deb.url),
        Outcome::Gone(status) if recheck => {
            return Ok((Vec::new(), Err(format!("HTTP {status}"))));
        }
        Outcome::Exhausted(error) if recheck => return Err(error),
        Outcome::Gone(_) | Outcome::Exhausted(_) => match fetcher.blob(&deb.snapshot)? {
            Outcome::Done(blob) => (blob, &deb.snapshot),
            Outcome::Gone(status) => {
                return Ok((
                    Vec::new(),
                    Err(format!("HTTP {status} from the mirror and Debian Snapshot")),
                ));
            }
            Outcome::Exhausted(error) => return Err(error),
        },
    };
    if blob.sha256 != deb.sha256 {
        return Err(Error::new(
            "hash_mismatch",
            format!("{url}: The SHA-256 differs from the Packages index"),
        ));
    }
    let files = vec![FileRecord::new(url, None, &blob.sha256)];
    Ok((files, package(deb, &blob)))
}

/// Reads the fonts and the copyright file of a `.deb`.
fn package(deb: &Deb, blob: &Blob) -> std::result::Result<Package, String> {
    let copyright = format!("usr/share/doc/{}/copyright", deb.package);
    let mut file = blob.file.as_file();
    let data = data_member(&mut file)?;
    let mut members = crate::tar::Archive::new(data)
        .select(|name| font_file(name) || name == copyright, MEMBER_LIMIT)
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|error| format!("data.tar: {error}"))?;
    members.sort_by(|a, b| a.0.cmp(&b.0));
    let text = members
        .iter()
        .find(|(name, _)| *name == copyright)
        .map(|(_, bytes)| bytes.clone())
        .ok_or_else(|| format!("No {copyright}"))?;
    let kind = copyright_kind(&String::from_utf8_lossy(&text))?;
    let member = |name: String, bytes: Vec<u8>| Member {
        member: name,
        url: deb.snapshot.clone(),
        archive_sha256: blob.sha256.clone(),
        bytes,
    };
    let fonts = members
        .into_iter()
        .filter(|(name, _)| *name != copyright)
        .map(|(name, bytes)| {
            read_faces(&bytes).map_err(|error| format!("{name}: {}", error.message))?;
            Ok(FontMember {
                file: member(name, bytes),
                documents: vec![copyright.clone()],
                license_kind: kind,
            })
        })
        .collect::<std::result::Result<Vec<_>, String>>()?;
    if fonts.is_empty() {
        return Err("No TTF, OTF, TTC or OTC file".into());
    }
    Ok(Package {
        source: Publisher::Debian.name().to_owned(),
        release: deb.version.clone(),
        documents: vec![member(copyright, text)],
        fonts,
    })
}

/// The `data.tar` member of an `ar` archive, decompressed as a stream.
fn data_member<'a>(input: &'a mut impl Read) -> std::result::Result<Box<dyn Read + 'a>, String> {
    let mut magic = [0; 8];
    input
        .read_exact(&mut magic)
        .map_err(|_| "Not a Debian package".to_owned())?;
    if &magic != b"!<arch>\n" {
        return Err("Not a Debian package".into());
    }
    loop {
        let mut header = [0; 60];
        input
            .read_exact(&mut header)
            .map_err(|_| "The package has no data.tar".to_owned())?;
        if &header[58..60] != b"`\n" {
            return Err("An invalid ar header".into());
        }
        let name = String::from_utf8_lossy(&header[..16])
            .trim_end()
            .trim_end_matches('/')
            .to_owned();
        let size: u64 = String::from_utf8_lossy(&header[48..58])
            .trim()
            .parse()
            .map_err(|_| "An invalid ar member size".to_owned())?;
        if let Some(compression) = name.strip_prefix("data.tar") {
            let member = Read::take(&mut *input, size);
            return match compression {
                "" => Ok(Box::new(member)),
                ".xz" => Ok(Box::new(lzma_rust2::XzReader::new(member, true))),
                ".gz" => {
                    let mut compressed = Vec::new();
                    member
                        .take(crate::gzip::LIMIT as u64)
                        .read_to_end(&mut compressed)
                        .map_err(|error| error.to_string())?;
                    let data = crate::gzip::decompress(&compressed).map_err(|e| e.to_string())?;
                    Ok(Box::new(Cursor::new(data)))
                }
                other => Err(format!("Unsupported data.tar compression {other}")),
            };
        }
        let padded = size + size % 2;
        let skipped = std::io::copy(&mut Read::take(&mut *input, padded), &mut std::io::sink())
            .map_err(|error| error.to_string())?;
        if skipped != padded {
            return Err("A truncated ar member".into());
        }
    }
}

/// The license kind that a machine-readable `copyright` file gives the fonts: every
/// `Files` paragraph other than those for `debian/` must have a copyright notice and a
/// full license text of one kind of the table of ADR 0017.
fn copyright_kind(text: &str) -> std::result::Result<LicenseKind, String> {
    let paragraphs = paragraphs(text);
    let header = paragraphs.first().ok_or("The copyright file is empty")?;
    if !field(header, "format").is_some_and(|format| format.contains("copyright-format/1.0")) {
        return Err("The copyright file is not machine-readable".into());
    }
    let split = |license: &str| -> (String, String) {
        let (name, body) = license.split_once('\n').unwrap_or((license, ""));
        (name.trim().to_owned(), body.to_owned())
    };
    let standalone: Vec<(String, String)> = paragraphs[1..]
        .iter()
        .filter(|paragraph| field(paragraph, "files").is_none())
        .filter_map(|paragraph| field(paragraph, "license").map(split))
        .collect();
    let mut kinds = Vec::new();
    for paragraph in paragraphs[1..].iter() {
        let Some(files) = field(paragraph, "files") else {
            continue;
        };
        if files
            .split_whitespace()
            .all(|pattern| pattern.starts_with("debian/"))
        {
            continue;
        }
        let copyright = field(paragraph, "copyright").unwrap_or_default();
        let (name, body) = split(field(paragraph, "license").unwrap_or_default());
        if name.is_empty()
            || [" or ", " and ", ","]
                .iter()
                .any(|word| name.contains(word))
        {
            return Err(format!("The license {name:?} is not one license"));
        }
        let body = if body.trim().is_empty() {
            standalone
                .iter()
                .find(|(standalone, _)| *standalone == name)
                .map(|(_, body)| body.clone())
                .ok_or_else(|| format!("No text of the license {name}"))?
        } else {
            body
        };
        if !license::notice(&format!("Copyright {copyright}")) {
            return Err(format!("No copyright notice for the files {files}"));
        }
        let kind = license::kind(&body)
            .ok_or_else(|| format!("The license {name} is not a full text of a known kind"))?;
        kinds.push(kind);
    }
    match kinds.first() {
        None => Err("No Files paragraph applies to the fonts".into()),
        Some(first) if kinds.iter().all(|kind| kind == first) => Ok(*first),
        Some(_) => Err("Licenses of different kinds apply to the files".into()),
    }
}

/// The paragraphs of a deb822 file, each a list of `(field, value)`. Continuation lines
/// are joined to the value with a line break, without their first space.
fn paragraphs(text: &str) -> Vec<Vec<(String, String)>> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
        } else if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = current.last_mut() {
                value.push('\n');
                value.push_str(&line[1..]);
            }
        } else if let Some((key, value)) = line.split_once(':') {
            current.push((key.trim().to_owned(), value.trim().to_owned()));
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
}

fn field<'a>(paragraph: &'a [(String, String)], key: &str) -> Option<&'a str> {
    paragraph
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

/// The `Date` of a `Release` file (`Sat, 21 Nov 2026 09:15:44 UTC`) as a Debian
/// Snapshot timestamp (`20261121T091544Z`).
fn timestamp(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parts: Vec<&str> = date.split_whitespace().collect();
    let [_, day, month, year, time, zone] = parts.as_slice() else {
        return None;
    };
    if !matches!(*zone, "UTC" | "GMT" | "+0000") {
        return None;
    }
    let month = MONTHS.iter().position(|name| name == month)? + 1;
    let day: u32 = day.parse().ok()?;
    let year: u32 = year.parse().ok()?;
    let time: Vec<u32> = time
        .split(':')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    let [hour, minute, second] = time.as_slice() else {
        return None;
    };
    Some(format!(
        "{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z"
    ))
}

fn valid_timestamp(value: &str) -> bool {
    value.len() == 16
        && value.bytes().enumerate().all(|(at, byte)| match at {
            8 => byte == b'T',
            15 => byte == b'Z',
            _ => byte.is_ascii_digit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adr0017_reads_the_release_date_as_a_snapshot_timestamp() {
        assert_eq!(
            timestamp("Sat, 21 Nov 2026 09:15:44 UTC").as_deref(),
            Some("20261121T091544Z")
        );
        assert_eq!(timestamp("Sat, 21 Nov 2026 09:15:44 +0900"), None);
        assert!(valid_timestamp("20261121T091544Z"));
        assert!(!valid_timestamp("2026-11-21"));
    }
}

pub(crate) fn fuzz_member(mut data: &[u8]) {
    if let Ok(member) = data_member(&mut data) {
        crate::tar::Archive::new(member).files().for_each(drop);
    }
}

pub(crate) fn fuzz_text(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = copyright_kind(&text);
    let _ = timestamp(&text);
    for paragraph in paragraphs(&text) {
        let _ = field(&paragraph, "License");
        if let Some(date) = field(&paragraph, "Date") {
            let _ = timestamp(date);
        }
    }
}
