use crate::embedded_license::EmbeddedLicense;
use crate::{Error, FontInfo, Origin, Result, search, sha256};
use sofel_font::{
    inspect::FontInspection,
    read::{
        name::{Name, TAG},
        sfnt::{FontFile, Sfnt},
    },
};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn fonts(
    query: Option<&str>,
    include_text: bool,
) -> Result<Vec<(FontInfo, EmbeddedLicense)>> {
    Ok(scan(platform_paths()?, query, include_text))
}

fn scan(
    paths: Vec<PathBuf>,
    query: Option<&str>,
    include_text: bool,
) -> Vec<(FontInfo, EmbeddedLicense)> {
    let paths: BTreeSet<_> = paths
        .into_iter()
        .map(|path| fs::canonicalize(&path).unwrap_or(path))
        .collect();
    #[cfg(unix)]
    let mut files = BTreeSet::new();
    let mut results = Vec::new();
    for path in paths {
        let Ok(metadata) = fs::metadata(&path) else {
            add_unavailable(&mut results, &path, query);
            continue;
        };
        if !metadata.is_file() {
            add_unavailable(&mut results, &path, query);
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if !files.insert((metadata.dev(), metadata.ino())) {
                continue;
            }
        }
        let Ok(bytes) = fs::read(&path) else {
            add_unavailable(&mut results, &path, query);
            continue;
        };
        let (Ok(inspection), Ok(file)) = (FontInspection::new(&bytes), FontFile::new(&bytes))
        else {
            add_unavailable(&mut results, &path, query);
            continue;
        };
        let mut digest = None;
        for face in 0..inspection.face_count() {
            let sfnt = match file {
                FontFile::Sfnt(sfnt) => Some(sfnt),
                FontFile::Collection(collection) => collection.font(face).ok(),
                FontFile::Dfont(_) => None,
            };
            let label = names(sfnt);
            let mut font = row(&path, face, label, sfnt.is_some());
            if search([&font], query, Some(Origin::System)).is_empty() {
                continue;
            }
            font.sha256 = digest.get_or_insert_with(|| sha256(&bytes)).clone();
            font.id = identity(&path, &font.sha256, face);
            let license = EmbeddedLicense::inspect(&inspection, face, include_text);
            font.license_kind = license.kind;
            font.license_unconfirmed = license.kind.is_none();
            results.push((font, license));
        }
    }
    results
}

fn add_unavailable(
    results: &mut Vec<(FontInfo, EmbeddedLicense)>,
    path: &Path,
    query: Option<&str>,
) {
    let mut item = row(path, 0, [None, None, None], false);
    if !search([&item], query, Some(Origin::System)).is_empty() {
        item.id = identity(path, "", 0);
        results.push((item, EmbeddedLicense::unreadable()));
    }
}

fn identity(path: &Path, file_digest: &str, face: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(path.as_os_str().as_encoded_bytes());
    digest.update(b"\0");
    digest.update(file_digest.as_bytes());
    digest.update(face.to_be_bytes());
    format!("system-{:x}", digest.finalize())
}

fn names(sfnt: Option<Sfnt<'_>>) -> [Option<String>; 3] {
    let Some(table) = sfnt
        .and_then(|sfnt| sfnt.table(TAG))
        .and_then(|table| Name::new(table).ok())
    else {
        return [None, None, None];
    };
    let select = |ids: &[u16]| {
        ids.iter().find_map(|id| {
            table
                .records()
                .filter(|record| record.name_id == *id)
                .filter_map(|record| {
                    let text: String = table.decode_record(&record).ok()?.collect();
                    (!text.trim().is_empty()).then_some((record.language_id == 0x0409, text))
                })
                .max_by_key(|(english, _)| *english)
                .map(|(_, text)| text)
        })
    };
    [select(&[16, 1, 4]), select(&[17, 2]), select(&[5])]
}

fn row(path: &Path, face: u32, labels: [Option<String>; 3], available: bool) -> FontInfo {
    let [family, style, version] = labels;
    FontInfo {
        id: String::new(),
        origin: Origin::System,
        family: family.unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        }),
        style: style.unwrap_or_default(),
        version,
        source: Some("system".into()),
        path: path.into(),
        face,
        sha256: String::new(),
        licenses: Vec::new(),
        license_kind: None,
        license_unconfirmed: true,
        available,
    }
}

fn unavailable(message: impl Into<String>) -> Error {
    Error::new("system_fonts_unavailable", message)
}

#[cfg(target_os = "macos")]
fn platform_paths() -> Result<Vec<PathBuf>> {
    use core_foundation::{
        array::{CFArray, CFArrayRef},
        base::TCFType,
        url::CFURL,
    };

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        fn CTFontManagerCopyAvailableFontURLs() -> CFArrayRef;
    }

    // Core Text returns an owned CFArray containing CFURLs. Balance its retain
    // count through CFArray and keep the URL references inside the array's life.
    let urls = unsafe { CTFontManagerCopyAvailableFontURLs() };
    if urls.is_null() {
        return Err(unavailable("Core Text could not list available fonts."));
    }
    let urls: CFArray<CFURL> = unsafe { CFArray::wrap_under_create_rule(urls) };
    Ok(urls.iter().filter_map(|url| url.to_path()).collect())
}

#[cfg(target_os = "linux")]
fn platform_paths() -> Result<Vec<PathBuf>> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt, process::Command};
    let output = Command::new("fc-list")
        .args(["--format", r"%{file}\n"])
        .output()
        .map_err(|error| {
            unavailable(format!(
                "Fontconfig could not list available fonts: {error}"
            ))
        })?;
    if !output.status.success() {
        return Err(unavailable(format!(
            "Fontconfig could not list available fonts: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(OsString::from_vec(path.to_vec())))
        .filter(|path| path.is_absolute())
        .collect())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_paths() -> Result<Vec<PathBuf>> {
    Err(unavailable(
        "System font enumeration is unavailable on this platform.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LicenseKind, LicenseStatus};

    fn font_bytes(records: &[(u16, &str)]) -> Vec<u8> {
        let mut names = Vec::new();
        let mut strings = Vec::new();
        for word in [0u16, records.len() as u16, 6 + 12 * records.len() as u16] {
            names.extend(word.to_be_bytes());
        }
        for &(id, name) in records {
            let offset = strings.len() as u16;
            strings.extend(name.encode_utf16().flat_map(u16::to_be_bytes));
            let length = strings.len() as u16 - offset;
            for word in [3u16, 1, 0x0409, id, length, offset] {
                names.extend(word.to_be_bytes());
            }
        }
        names.extend(strings);
        let mut font = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
        font.extend(b"name");
        for value in [0, 28, names.len() as u32] {
            font.extend(value.to_be_bytes());
        }
        font.extend(names);
        font
    }

    #[test]
    fn adr0018_i1_duplicate_paths_and_invalid_files_keep_distinct_rows() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("example.ttf");
        let other = directory.path().join("other.ttf");
        let invalid = directory.path().join("unreadable.ttf");
        fs::write(&source, font_bytes(&[(1, "Example"), (2, "Regular")])).unwrap();
        fs::write(&other, font_bytes(&[(1, "Example"), (2, "Bold")])).unwrap();
        fs::write(&invalid, b"not a font").unwrap();
        let results = scan(vec![source.clone(), other, source, invalid], None, false);

        assert_eq!(results.len(), 3);
        assert_eq!(
            results
                .iter()
                .filter(|(font, _)| font.family == "Example")
                .count(),
            2
        );
        assert_eq!(
            results.iter().filter(|(font, _)| !font.available).count(),
            1
        );
        assert!(results.iter().all(|(font, license)| {
            if font.available {
                license.status == LicenseStatus::Missing
            } else {
                license.status == LicenseStatus::Unreadable
            }
        }));
    }

    #[test]
    fn adr0018_i2_refuses_extra_terms_before_the_canonical_license() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("restricted.ttf");
        let extra = "Copyright Example Author. Redistribution requires permission.";
        let description = format!("{extra}\n{}", include_str!("catalog/ofl-1.1.txt"));
        fs::write(
            &source,
            font_bytes(&[(1, "Example"), (0, extra), (13, &description)]),
        )
        .unwrap();
        let result = scan(vec![source], None, true).remove(0).1;
        assert_eq!(result.status, LicenseStatus::Unverified);
        assert_eq!(result.kind, None);
    }

    #[test]
    fn adr0018_i2_uses_exact_embedded_terms_and_preserves_a_url_only_record() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("verified.ttf");
        let ofl = include_str!("catalog/ofl-1.1.txt");
        fs::write(
            &source,
            font_bytes(&[(1, "Example"), (0, "Copyright Example Author"), (13, ofl)]),
        )
        .unwrap();
        let urls = directory.path().join("url.ttf");
        fs::write(
            &urls,
            font_bytes(&[(1, "Example"), (14, "https://example.test/terms")]),
        )
        .unwrap();
        let hidden = scan(vec![source.clone()], None, false).remove(0).1;
        assert_eq!(hidden.kind, Some(LicenseKind::Ofl11));
        assert!(hidden.description.is_empty());
        let shown = scan(vec![source], None, true).remove(0).1;
        assert_eq!(shown.status, LicenseStatus::Verified);
        assert_eq!(shown.description.len(), 1);
        assert_eq!(shown.copyright.len(), 1);
        let with_url = scan(vec![urls], None, false).remove(0).1;
        assert_eq!(with_url.status, LicenseStatus::Incomplete);
        assert_eq!(with_url.url.len(), 1);
    }
}
