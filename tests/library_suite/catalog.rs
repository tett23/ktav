use ktav_fonts::catalog::{
    ArchiveFormat, Catalog, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
    install,
};
use ktav_fonts::tempfile;
use ktav_fonts::zip::{ZipArchive, ZipWriter, write::FileOptions};
use ktav_fonts::{DocumentRole, Error, LicenseKind, sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
};

const URL: &str = "https://test.invalid/a.zip";
const FONT_NAME: &str = "fonts/Example.ttf";
const LICENSE_NAME: &str = "legal/OFL.txt";
const COPYRIGHT_NAME: &str = "legal/COPYRIGHT.txt";
const LICENSE: &[u8] = b"Fixed license text\r\n";
const COPYRIGHT: &[u8] = b"Copyright Test Authors\n";

fn font_fixture() -> Vec<u8> {
    named_font_fixture("Example", "Regular")
}

fn named_font_fixture(family: &str, style: &str) -> Vec<u8> {
    let mut table = vec![0, 0, 0, 2, 0, 30];
    let mut strings = Vec::new();
    for (id, value) in [(1_u16, family), (2, style)] {
        let value = value
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>();
        for field in [
            3_u16,
            1,
            0x0409,
            id,
            value.len() as u16,
            strings.len() as u16,
        ] {
            table.extend(field.to_be_bytes());
        }
        strings.extend(value);
    }
    table.extend(strings);
    let mut bytes = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    bytes.extend(b"name");
    bytes.extend(0_u32.to_be_bytes());
    bytes.extend(28_u32.to_be_bytes());
    bytes.extend((table.len() as u32).to_be_bytes());
    bytes.extend(table);
    bytes
}

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        archive.start_file(*path, FileOptions::default()).unwrap();
        archive.write_all(bytes).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn distribution(font: &[u8], license: &[u8]) -> Vec<u8> {
    archive(&[
        (FONT_NAME, font),
        (LICENSE_NAME, license),
        (COPYRIGHT_NAME, COPYRIGHT),
    ])
}

fn inputs(version: &str, release: &str, distribution: &[u8]) -> Inputs {
    let asset = |path: &str| InputFile {
        archive: "distribution".into(),
        path: path.into(),
    };
    Inputs {
        version: version.into(),
        archives: BTreeMap::from([(
            "distribution".into(),
            InputArchive {
                source: "fixture".into(),
                release: release.into(),
                url: URL.into(),
                sha256: sha256(distribution),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![InputFont {
            file: asset(FONT_NAME),
            license_kind: LicenseKind::Ofl11,
            documents: vec![
                InputDocument {
                    file: asset(LICENSE_NAME),
                    role: DocumentRole::License,
                },
                InputDocument {
                    file: asset(COPYRIGHT_NAME),
                    role: DocumentRole::Notice,
                },
            ],
        }],
    }
}

#[test]
fn adr0005_i1_a1_catalog_contains_font_and_exact_complete_documents() {
    let tmp = tempfile::tempdir().unwrap();
    let font = font_fixture();
    let distribution = distribution(&font, LICENSE);
    let snapshot = build_with(
        &inputs("1", "upstream-1", &distribution),
        &tmp.path().join("1.zip"),
        |url| {
            assert_eq!(url, URL);
            Ok(distribution.clone())
        },
    )
    .unwrap();
    install(tmp.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();
    let catalog = Catalog::open(tmp.path()).unwrap();
    let entry = &catalog.fonts()[0];
    assert_eq!(entry.source.as_deref(), Some("fixture"));
    assert_eq!(entry.version.as_deref(), Some("upstream-1"));
    assert_eq!(catalog.bytes(&entry.path).unwrap(), font);
    assert_eq!(catalog.bytes(&entry.licenses[0].path).unwrap(), LICENSE);
    assert_eq!(catalog.bytes(&entry.licenses[1].path).unwrap(), COPYRIGHT);
    let original = catalog.provenance(&entry.path).unwrap();
    assert_eq!(original.url, URL);
    assert_eq!(original.member, FONT_NAME);
    assert_eq!(original.archive_sha256, sha256(&distribution));
}

#[test]
fn adr0005_i1_i2_pins_a_license_in_a_separate_upstream_file() {
    let tmp = tempfile::tempdir().unwrap();
    let font = font_fixture();
    let zip = archive(&[(FONT_NAME, &font), (COPYRIGHT_NAME, COPYRIGHT)]);
    let mut inputs = inputs("1", "upstream-1", &zip);
    let license_url = "https://test.invalid/OFL.txt";
    inputs.archives.insert(
        "separate-license".into(),
        InputArchive {
            source: "fixture".into(),
            release: "upstream-1".into(),
            url: license_url.into(),
            sha256: sha256(LICENSE),
            format: ArchiveFormat::Raw,
        },
    );
    inputs.fonts[0].documents[0].file = InputFile {
        archive: "separate-license".into(),
        path: "OFL.txt".into(),
    };

    let snapshot = build_with(&inputs, &tmp.path().join("1.zip"), |url| {
        Ok(if url == license_url {
            LICENSE.to_vec()
        } else {
            zip.clone()
        })
    })
    .unwrap();
    install(tmp.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();
    let catalog = Catalog::open(tmp.path()).unwrap();
    let license = &catalog.fonts()[0].licenses[0];
    assert_eq!(catalog.bytes(&license.path).unwrap(), LICENSE);
    assert_eq!(catalog.provenance(&license.path).unwrap().url, license_url);

    let rejected = tmp.path().join("2.zip");
    assert!(
        build_with(&inputs, &rejected, |url| {
            Ok(if url == license_url {
                b"changed".to_vec()
            } else {
                zip.clone()
            })
        })
        .is_err()
    );
    assert!(!rejected.exists());
}

#[test]
fn adr0005_i2_rejects_missing_empty_or_changed_upstream_files() {
    let tmp = tempfile::tempdir().unwrap();
    let font = font_fixture();
    let original = distribution(&font, LICENSE);
    let no_license = archive(&[(FONT_NAME, &font), (COPYRIGHT_NAME, COPYRIGHT)]);
    let no_font = archive(&[(LICENSE_NAME, LICENSE), (COPYRIGHT_NAME, COPYRIGHT)]);
    let empty_license = distribution(&font, b" \t\r\n");
    for (expected, received) in [
        (&original, &no_license),
        (&no_license, &no_license),
        (&no_font, &no_font),
        (&empty_license, &empty_license),
    ] {
        let path = tmp.path().join("unpublished.zip");
        assert!(
            build_with(&inputs("1", "upstream-1", expected), &path, |_| Ok(
                received.clone()
            ))
            .is_err()
        );
        assert!(!path.exists());
    }
}

#[test]
fn adr0005_i3_i5_reproducible_snapshot_and_version_specific_identity() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let font = font_fixture();
    let original = distribution(&font, LICENSE);
    let unchanged = inputs("1", "upstream-1", &original);
    let snapshot1 = build_with(&unchanged, &first.path().join("1.zip"), |_| {
        Ok(original.clone())
    })
    .unwrap();
    let snapshot2 = build_with(&unchanged, &second.path().join("1.zip"), |_| {
        Ok(original.clone())
    })
    .unwrap();
    assert_eq!(snapshot1.sha256, snapshot2.sha256);
    assert_eq!(
        fs::read(&snapshot1.path).unwrap(),
        fs::read(&snapshot2.path).unwrap()
    );
    install(first.path(), "1", &snapshot1.path, &snapshot1.sha256).unwrap();
    let old_id = Catalog::open(first.path()).unwrap().fonts()[0].id.clone();
    for (n, changed_license) in [(2, LICENSE), (3, b"Different license text\n".as_slice())] {
        let version = n.to_string();
        let changed = distribution(&font, changed_license);
        let mut current = unchanged.clone();
        current.version = version.clone();
        let upstream = current.archives.get("distribution").unwrap().clone();
        current.archives.insert(
            "second".into(),
            InputArchive {
                release: "upstream-2".into(),
                url: "https://test.invalid/b.zip".into(),
                sha256: sha256(&changed),
                ..upstream
            },
        );
        let mut new_font = current.fonts[0].clone();
        new_font.file.archive = "second".into();
        for document in &mut new_font.documents {
            document.file.archive = "second".into();
        }
        current.fonts.push(new_font);
        let snapshot = build_with(&current, &first.path().join(format!("{n}.zip")), |url| {
            Ok(if url == URL {
                original.clone()
            } else {
                changed.clone()
            })
        })
        .unwrap();
        install(first.path(), &version, &snapshot.path, &snapshot.sha256).unwrap();
        let catalog = Catalog::open(first.path()).unwrap();
        assert_eq!(catalog.fonts().len(), 2);
        assert!(catalog.fonts().iter().any(|font| font.id == old_id));
        let newest = catalog
            .fonts()
            .iter()
            .find(|font| font.id != old_id)
            .unwrap();
        assert_eq!(newest.version.as_deref(), Some("upstream-2"));
        assert_eq!(
            catalog.bytes(&newest.licenses[0].path).unwrap(),
            changed_license
        );
    }
}

#[test]
fn adr0005_i4_a2_a3_failed_updates_retain_catalog_and_unrelated_state() {
    let tmp = tempfile::tempdir().unwrap();
    let distribution = distribution(&font_fixture(), LICENSE);
    for area in [
        "cache/fonts",
        "local/fonts",
        "project/fonts",
        "shared/fonts",
    ] {
        fs::create_dir_all(tmp.path().join(area)).unwrap();
        fs::write(tmp.path().join(area).join("retained"), area).unwrap();
    }
    let a = build_with(
        &inputs("1", "upstream-1", &distribution),
        &tmp.path().join("1.zip"),
        |_| Ok(distribution.clone()),
    )
    .unwrap();
    let b = build_with(
        &inputs("2", "upstream-2", &distribution),
        &tmp.path().join("2.zip"),
        |_| Ok(distribution.clone()),
    )
    .unwrap();
    install(tmp.path(), "1", &a.path, &a.sha256).unwrap();
    let before = Catalog::open(tmp.path()).unwrap();
    assert!(install(tmp.path(), "2", &b.path, &a.sha256).is_err());

    let mut good = ZipArchive::new(fs::File::open(&b.path).unwrap()).unwrap();
    let index_missing_files = {
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut good.by_name("index.json").unwrap(), &mut raw).unwrap();
        archive(&[("index.json", &raw)])
    };
    let missing = tmp.path().join("missing.zip");
    fs::write(&missing, &index_missing_files).unwrap();
    assert!(install(tmp.path(), "2", &missing, &sha256(&index_missing_files)).is_err());
    fs::write(&missing, b"truncated").unwrap();
    assert!(install(tmp.path(), "2", &missing, &sha256(b"truncated")).is_err());
    assert_eq!(Catalog::open(tmp.path()).unwrap().version(), Some("1"));

    install(tmp.path(), "2", &b.path, &b.sha256).unwrap();
    let after = Catalog::open(tmp.path()).unwrap();
    assert_eq!(after.version(), Some("2"));
    assert_eq!(before.version(), Some("1"));
    assert_eq!(
        before.bytes(&before.fonts()[0].path).unwrap(),
        font_fixture()
    );
    install(tmp.path(), "1", &a.path, &a.sha256).unwrap();
    assert_eq!(Catalog::open(tmp.path()).unwrap().version(), Some("1"));
    for area in [
        "cache/fonts",
        "local/fonts",
        "project/fonts",
        "shared/fonts",
    ] {
        assert_eq!(
            fs::read_to_string(tmp.path().join(area).join("retained")).unwrap(),
            area
        );
    }
    assert!(
        build_with(
            &inputs("3", "upstream-3", &distribution),
            &tmp.path().join("3.zip"),
            |_| { Err(Error::new("network", "download interrupted")) }
        )
        .is_err()
    );
}

const UPSTREAM_METADATA: &[u8] = br#"{"provider":"fixture"}"#;

struct CatalogWithUpstream {
    index: serde_json::Value,
    members: BTreeMap<String, Vec<u8>>,
    font_id: String,
}

fn catalog_with_upstream(state: &std::path::Path) -> CatalogWithUpstream {
    use std::io::Read;

    let original = distribution(&font_fixture(), LICENSE);
    let snapshot = build_with(
        &inputs("1", "upstream-1", &original),
        &state.join("original.zip"),
        |_| Ok(original.clone()),
    )
    .unwrap();
    let mut zip = ZipArchive::new(fs::File::open(snapshot.path).unwrap()).unwrap();
    let mut index: serde_json::Value =
        serde_json::from_reader(zip.by_name("index.json").unwrap()).unwrap();
    index["upstream_sha256"] = serde_json::Value::from(sha256(UPSTREAM_METADATA));

    let assets = std::mem::take(index["assets"].as_object_mut().unwrap());
    let mut members = BTreeMap::new();
    let mut paths = BTreeMap::new();
    for (old_path, asset) in assets {
        let p = &asset["provenance"];
        let digest = asset["sha256"].as_str().unwrap();
        let upstream_identity = serde_json::to_vec(&(
            (
                p["source"].as_str().unwrap(),
                p["release"].as_str().unwrap(),
                p["member"].as_str().unwrap(),
                digest,
            ),
            p["url"].as_str().unwrap(),
        ))
        .unwrap();
        let (directory, _) = old_path.split_once('/').unwrap();
        let filename = old_path.rsplit('/').next().unwrap();
        let key = sha256(&upstream_identity);
        let new_path = format!("{directory}/{key}/{filename}");
        let mut data = Vec::new();
        zip.by_name(&old_path)
            .unwrap()
            .read_to_end(&mut data)
            .unwrap();
        members.insert(new_path.clone(), data);
        index["assets"][&new_path] = asset;
        paths.insert(old_path, new_path);
    }

    let font = &mut index["fonts"][0];
    font["path"] = serde_json::Value::from(paths[font["path"].as_str().unwrap()].clone());
    let mut documents = Vec::new();
    for entry in font["licenses"].as_array_mut().unwrap() {
        let path = paths[entry["path"].as_str().unwrap()].clone();
        entry["path"] = serde_json::Value::from(path.clone());
        documents.push((
            path,
            entry["sha256"].as_str().unwrap().to_owned(),
            entry["role"].as_str().unwrap().to_owned(),
        ));
    }
    let identity = serde_json::to_vec(&(font["path"].as_str().unwrap(), documents, 0)).unwrap();
    let font_id = format!("catalog:{}", sha256(&identity));
    font["id"] = serde_json::Value::from(font_id.as_str());
    CatalogWithUpstream {
        index,
        members,
        font_id,
    }
}

impl CatalogWithUpstream {
    fn write(&self, state: &std::path::Path, extra: &[(&str, &[u8])]) {
        let json = serde_json::to_vec(&self.index).unwrap();
        let mut entries = vec![("index.json", json.as_slice())];
        entries.extend(
            self.members
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
        );
        entries.extend_from_slice(extra);
        let directory = state.join("catalog");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("current.zip"), archive(&entries)).unwrap();
    }
}

#[test]
fn adr0021_i1_i2_reads_checked_upstream_metadata_and_preserves_font_identity() {
    let state = tempfile::tempdir().unwrap();
    let fixture = catalog_with_upstream(state.path());
    fixture.write(state.path(), &[("upstream.json", UPSTREAM_METADATA)]);

    let catalog = Catalog::open(state.path()).unwrap();
    let font = &catalog.fonts()[0];
    assert_eq!(font.id, fixture.font_id);
    assert_eq!(catalog.bytes(&font.path).unwrap(), font_fixture());
    assert_eq!(catalog.provenance(&font.path).unwrap().url, URL);
    assert_eq!(catalog.bytes(&font.licenses[0].path).unwrap(), LICENSE);
}

#[test]
fn adr0021_i1_i2_rejects_missing_altered_duplicate_and_unregistered_members() {
    let state = tempfile::tempdir().unwrap();
    let fixture = catalog_with_upstream(state.path());
    for (extra, code, message) in [
        (vec![], "invalid_catalog", "missing members"),
        (
            vec![("upstream.json", b"altered".as_slice())],
            "hash_mismatch",
            "upstream.json",
        ),
        (
            vec![
                ("upstream.json", UPSTREAM_METADATA),
                ("upstream.json", UPSTREAM_METADATA),
            ],
            "invalid_catalog",
            "Unexpected catalog member upstream.json",
        ),
        (
            vec![
                ("upstream.json", UPSTREAM_METADATA),
                ("unregistered.json", b"{}".as_slice()),
            ],
            "invalid_catalog",
            "Unexpected catalog member unregistered.json",
        ),
    ] {
        fixture.write(state.path(), &extra);
        let error = Catalog::open(state.path()).unwrap_err();
        assert_eq!(error.code, code);
        assert!(error.message.contains(message), "{error}");
    }
}

#[test]
fn adr0021_i2_rejects_upstream_metadata_not_declared_by_the_index() {
    use std::io::Read;

    let state = tempfile::tempdir().unwrap();
    let original = distribution(&font_fixture(), LICENSE);
    let snapshot = build_with(
        &inputs("1", "upstream-1", &original),
        &state.path().join("original.zip"),
        |_| Ok(original.clone()),
    )
    .unwrap();
    install(state.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();
    assert_eq!(Catalog::open(state.path()).unwrap().fonts().len(), 1);

    let mut zip = ZipArchive::new(fs::File::open(snapshot.path).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        entries.insert(file.name().to_owned(), bytes);
    }
    let mut entries = entries
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect::<Vec<_>>();
    entries.push(("upstream.json", UPSTREAM_METADATA));
    fs::write(state.path().join("catalog/current.zip"), archive(&entries)).unwrap();
    assert!(Catalog::open(state.path()).is_err());
}

#[test]
fn adr0021_i2_rejects_asset_provenance_with_a_changed_url() {
    let state = tempfile::tempdir().unwrap();
    let mut fixture = catalog_with_upstream(state.path());
    let path = fixture.index["fonts"][0]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    fixture.index["assets"][&path]["provenance"]["url"] =
        serde_json::Value::from("https://test.invalid/changed.zip");
    fixture.write(state.path(), &[("upstream.json", UPSTREAM_METADATA)]);

    let error = Catalog::open(state.path()).unwrap_err();
    assert_eq!(error.code, "invalid_catalog");
    assert!(error.message.contains(&path), "{error}");
}

#[test]
fn adr0027_i3_catalog_open_checks_members_without_reading_member_data() {
    let state = tempfile::tempdir().unwrap();
    let upstream = distribution(&font_fixture(), LICENSE);
    let output = state.path().join("fixture.zip");
    let snapshot = build_with(&inputs("1", "upstream-1", &upstream), &output, |_| {
        Ok(upstream.clone())
    })
    .unwrap();
    install(state.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();
    let font_path = Catalog::open(state.path()).unwrap().fonts()[0].path.clone();
    let current = state.path().join("catalog/current.zip");
    let mut bytes = fs::read(&current).unwrap();
    let header = ZipArchive::new(Cursor::new(&bytes))
        .unwrap()
        .by_name(font_path.to_str().unwrap())
        .unwrap()
        .header_start() as usize;
    bytes[header..header + 4].fill(0);
    fs::write(&current, &bytes).unwrap();

    let catalog = Catalog::open(state.path()).unwrap();
    assert_eq!(catalog.fonts().len(), 1);
    assert!(catalog.bytes(&font_path).is_err());
    assert!(install(state.path(), "1", &current, &sha256(&bytes)).is_err());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0028_i1_i2_search_index_matches_catalog_and_rejects_the_old_edition() {
    use ktav_fonts::{FontPurpose, Library, Origin};

    let state = tempfile::tempdir().unwrap();
    let upstream = distribution(&font_fixture(), LICENSE);
    let library = Library::open(state.path()).unwrap();
    let write = |version, release, path| {
        let snapshot = build_with(&inputs(version, release, &upstream), path, |_| {
            Ok(upstream.clone())
        })
        .unwrap();
        install(state.path(), version, &snapshot.path, &snapshot.sha256).unwrap();
    };
    let search = |query, range| {
        let mut fonts = Vec::new();
        library
            .visit_search_for(
                query,
                Some(Origin::Catalog),
                false,
                FontPurpose::Project,
                range,
                |entry| {
                    fonts.push(entry);
                    Ok(())
                },
            )
            .unwrap();
        serde_json::to_value(fonts).unwrap()
    };

    let first_path = state.path().join("one.zip");
    let next_path = state.path().join("two.zip");
    write("1", "upstream-1", &first_path);
    assert_eq!(Catalog::build_search_index(state.path()).unwrap(), 1);
    let index_path = state.path().join("catalog/search-index.v2");
    let first_index = fs::read(&index_path).unwrap();
    let indexed = search(Some("  EXA  "), 0..1);
    assert_eq!(indexed.as_array().unwrap().len(), 1);
    assert!(search(None, 1..2).as_array().unwrap().is_empty());
    fs::write(&index_path, b"invalid cache header").unwrap();
    assert_eq!(search(Some("EXA"), 0..1), indexed);
    fs::remove_file(&index_path).unwrap();
    assert_eq!(search(Some("EXA"), 0..1), indexed);

    write("2", "upstream-2", &next_path);
    assert!(index_path.is_file(), "install should build the index");
    let next = search(None, 0..1);
    assert_ne!(next[0]["id"], indexed[0]["id"]);
    fs::write(&index_path, first_index).unwrap();
    assert_eq!(search(None, 0..1), next);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0028_i3_font_bytes_are_verified_against_the_catalog_with_an_index() {
    let state = tempfile::tempdir().unwrap();
    let upstream = distribution(&font_fixture(), LICENSE);
    let output = state.path().join("fixture.zip");
    let snapshot = build_with(&inputs("1", "upstream-1", &upstream), &output, |_| {
        Ok(upstream.clone())
    })
    .unwrap();
    install(state.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();
    assert_eq!(Catalog::build_search_index(state.path()).unwrap(), 1);
    assert!(state.path().join("catalog/search-index.v2").is_file());
    let font_path = Catalog::open(state.path()).unwrap().fonts()[0].path.clone();
    assert!(
        Catalog::open(state.path())
            .unwrap()
            .bytes(&font_path)
            .is_ok()
    );

    let current = state.path().join("catalog/current.zip");
    let mut bytes = fs::read(&current).unwrap();
    let data = ZipArchive::new(Cursor::new(&bytes))
        .unwrap()
        .by_name(font_path.to_str().unwrap())
        .unwrap()
        .data_start() as usize;
    bytes[data] ^= 0xff;
    fs::write(&current, &bytes).unwrap();

    assert!(
        Catalog::open(state.path())
            .unwrap()
            .bytes(&font_path)
            .is_err()
    );
}

#[test]
fn adr0070_i2_string_key_index_preserves_validation() {
    let state = tempfile::tempdir().unwrap();
    let fixture = catalog_with_upstream(state.path());
    fixture.write(state.path(), &[("upstream.json", UPSTREAM_METADATA)]);
    let catalog = Catalog::open(state.path()).unwrap();
    let font = &catalog.fonts()[0];
    assert_eq!(catalog.bytes(&font.path).unwrap(), font_fixture());
    assert_eq!(catalog.provenance(&font.path).unwrap().url, URL);

    // Invalid member names in index.json or archive.
    for bad_name in [
        "fonts\\bad.ttf",
        "fonts:bad.ttf",
        "fonts//bad.ttf",
        "fonts/./bad.ttf",
        "fonts/../bad.ttf",
    ] {
        let mut bad_entries = vec![
            ("index.json", serde_json::to_vec(&fixture.index).unwrap()),
            ("upstream.json", UPSTREAM_METADATA.to_vec()),
        ];
        bad_entries.extend(fixture.members.iter().map(|(k, v)| (k.as_str(), v.clone())));
        let refs = bad_entries
            .iter()
            .map(|(k, v)| (*k, v.as_slice()))
            .chain(std::iter::once((bad_name, b"extra".as_slice())))
            .collect::<Vec<_>>();
        fs::write(state.path().join("catalog/current.zip"), archive(&refs)).unwrap();
        assert!(Catalog::open(state.path()).is_err(), "{bad_name}");
    }

    // Unreferenced asset in index.json.
    let unref_dir = tempfile::tempdir().unwrap();
    let mut unreferenced = catalog_with_upstream(unref_dir.path());
    let extra_key = format!("fonts/{}/extra.ttf", sha256(b"extra"));
    let first_asset = unreferenced
        .index
        .get("assets")
        .unwrap()
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    unreferenced.index["assets"][&extra_key] = first_asset;
    unreferenced.members.insert(extra_key, b"extra".to_vec());
    unreferenced.write(state.path(), &[("upstream.json", UPSTREAM_METADATA)]);
    let err = Catalog::open(state.path()).unwrap_err();
    assert_eq!(err.code, "invalid_catalog");
    assert!(err.message.contains("unreferenced"), "{err}");

    // Missing member in archive.
    let missing_dir = tempfile::tempdir().unwrap();
    let mut missing = catalog_with_upstream(missing_dir.path());
    missing.members.pop_first();
    missing.write(state.path(), &[("upstream.json", UPSTREAM_METADATA)]);
    let err = Catalog::open(state.path()).unwrap_err();
    assert_eq!(err.code, "invalid_catalog");
    assert!(err.message.contains("missing members"), "{err}");

    // Asset hash mismatch between font entry and asset table.
    let mismatch_dir = tempfile::tempdir().unwrap();
    let mut mismatched = catalog_with_upstream(mismatch_dir.path());
    let font_path = mismatched.index["fonts"][0]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    mismatched.index["assets"][&font_path]["sha256"] = serde_json::Value::from(sha256(b"wrong"));
    mismatched.write(state.path(), &[("upstream.json", UPSTREAM_METADATA)]);
    let err = Catalog::open(state.path()).unwrap_err();
    assert_eq!(err.code, "invalid_catalog");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0070_i3_verified_index_cache_matches_archive_index() {
    let state = tempfile::tempdir().unwrap();
    let fixture = catalog_with_upstream(state.path());
    fixture.write(state.path(), &[("upstream.json", UPSTREAM_METADATA)]);

    let cache_path = state.path().join("catalog/verified-index.v2");
    assert!(!cache_path.exists());

    let miss = Catalog::open(state.path()).unwrap();
    assert!(cache_path.is_file());

    let hit = Catalog::open(state.path()).unwrap();
    assert_eq!(hit.version(), miss.version());
    assert_eq!(hit.fonts(), miss.fonts());
    assert_eq!(hit.upstream_json().unwrap(), miss.upstream_json().unwrap());
    let font_path = &hit.fonts()[0].path;
    assert_eq!(hit.provenance(font_path), miss.provenance(font_path));
    assert_eq!(
        hit.bytes(font_path).unwrap(),
        miss.bytes(font_path).unwrap()
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0070_i4_corrupted_or_stale_cache_falls_back_to_archive() {
    use std::os::unix::fs::PermissionsExt;

    let state = tempfile::tempdir().unwrap();
    let upstream = distribution(&font_fixture(), LICENSE);
    let snapshot1 = build_with(
        &inputs("1", "upstream-1", &upstream),
        &state.path().join("1.zip"),
        |_| Ok(upstream.clone()),
    )
    .unwrap();
    install(state.path(), "1", &snapshot1.path, &snapshot1.sha256).unwrap();

    let cache_path = state.path().join("catalog/verified-index.v2");
    assert!(cache_path.is_file());
    let valid_cache = fs::read(&cache_path).unwrap();

    // Corrupted cache falls back to archive and rewrites valid cache.
    fs::write(&cache_path, b"corrupted verified index").unwrap();
    let recovered = Catalog::open(state.path()).unwrap();
    assert_eq!(recovered.version(), Some("1"));
    assert_ne!(fs::read(&cache_path).unwrap(), b"corrupted verified index");

    // Stale cache (catalog replaced) falls back to new archive.
    let snapshot2 = build_with(
        &inputs("2", "upstream-2", &upstream),
        &state.path().join("2.zip"),
        |_| Ok(upstream.clone()),
    )
    .unwrap();
    install(state.path(), "2", &snapshot2.path, &snapshot2.sha256).unwrap();
    fs::write(&cache_path, &valid_cache).unwrap();
    let updated = Catalog::open(state.path()).unwrap();
    assert_eq!(updated.version(), Some("2"));

    // Tampered current.zip is never accepted even when an old cache exists.
    let current = state.path().join("catalog/current.zip");
    fs::write(&current, b"not a zip archive").unwrap();
    fs::write(&cache_path, &valid_cache).unwrap();
    assert!(Catalog::open(state.path()).is_err());

    // Read-only catalog directory still allows Catalog::open to succeed via fallback.
    install(state.path(), "1", &snapshot1.path, &snapshot1.sha256).unwrap();
    fs::remove_file(&cache_path).unwrap();
    let catalog_dir = state.path().join("catalog");
    let original_perms = fs::metadata(&catalog_dir).unwrap().permissions();
    let mut readonly_perms = original_perms.clone();
    readonly_perms.set_mode(0o555);
    fs::set_permissions(&catalog_dir, readonly_perms).unwrap();
    let opened = Catalog::open(state.path());
    fs::set_permissions(&catalog_dir, original_perms).unwrap();
    assert_eq!(opened.unwrap().version(), Some("1"));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0073_i1_i2_ctime_change_and_legacy_headers_keep_caches_valid() {
    use ktav_fonts::{FontPurpose, Library, Origin};
    use std::os::unix::fs::PermissionsExt;

    let state = tempfile::tempdir().unwrap();
    let upstream = distribution(&font_fixture(), LICENSE);
    let snapshot = build_with(
        &inputs("1", "upstream-1", &upstream),
        &state.path().join("1.zip"),
        |_| Ok(upstream.clone()),
    )
    .unwrap();
    install(state.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();

    let current_zip = state.path().join("catalog/current.zip");
    let search_index_path = state.path().join("catalog/search-index.v2");
    let verified_index_path = state.path().join("catalog/verified-index.v2");
    assert!(search_index_path.is_file());
    assert!(verified_index_path.is_file());

    let original_search = fs::read(&search_index_path).unwrap();
    let original_verified = fs::read(&verified_index_path).unwrap();

    // Update current.zip ctime via chmod without altering content or mtime.
    let mut perms = fs::metadata(&current_zip).unwrap().permissions();
    perms.set_mode(0o600);
    fs::set_permissions(&current_zip, perms).unwrap();

    // Both caches should still hit without being rewritten.
    let opened = Catalog::open(state.path()).unwrap();
    assert_eq!(opened.version(), Some("1"));
    assert_eq!(fs::read(&verified_index_path).unwrap(), original_verified);

    let library = Library::open(state.path()).unwrap();
    let mut found = Vec::new();
    library
        .visit_search_for(
            None,
            Some(Origin::Catalog),
            false,
            FontPurpose::Project,
            0..1,
            |entry| {
                found.push(entry.font.family);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(found, ["Example"]);
    assert_eq!(fs::read(&search_index_path).unwrap(), original_search);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0074_i2_search_index_binary_matches_catalog() {
    use ktav_fonts::{FontPurpose, Library, Origin};

    let state = tempfile::tempdir().unwrap();
    let f1 = named_font_fixture("Alpha Sans", "Regular");
    let f2 = named_font_fixture("Beta かな", "Bold");
    let f3 = named_font_fixture("Gamma Serif", "Italic");
    let upstream = archive(&[
        ("fonts/alpha.ttf", &f1),
        ("fonts/beta.ttf", &f2),
        ("fonts/gamma.ttf", &f3),
        (LICENSE_NAME, LICENSE),
        (COPYRIGHT_NAME, COPYRIGHT),
    ]);
    let asset = |path: &str| InputFile {
        archive: "distribution".into(),
        path: path.into(),
    };
    let docs = vec![
        InputDocument {
            file: asset(LICENSE_NAME),
            role: DocumentRole::License,
        },
        InputDocument {
            file: asset(COPYRIGHT_NAME),
            role: DocumentRole::Notice,
        },
    ];
    let multi = Inputs {
        version: "1".into(),
        archives: BTreeMap::from([(
            "distribution".into(),
            InputArchive {
                source: "Catalog Source".into(),
                release: "1.0".into(),
                url: URL.into(),
                sha256: sha256(&upstream),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![
            InputFont {
                file: asset("fonts/alpha.ttf"),
                license_kind: LicenseKind::Ofl11,
                documents: docs.clone(),
            },
            InputFont {
                file: asset("fonts/beta.ttf"),
                license_kind: LicenseKind::Mit,
                documents: docs.clone(),
            },
            InputFont {
                file: asset("fonts/gamma.ttf"),
                license_kind: LicenseKind::Apache20,
                documents: docs,
            },
        ],
    };
    let snapshot = build_with(&multi, &state.path().join("multi.zip"), |_| {
        Ok(upstream.clone())
    })
    .unwrap();
    install(state.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();

    let search_index_path = state.path().join("catalog/search-index.v2");
    assert!(search_index_path.is_file());
    assert!(!state.path().join("catalog/search-index.v1").exists());

    let catalog = Catalog::open(state.path()).unwrap();
    let direct_fonts = catalog.fonts().to_vec();
    let library = Library::open(state.path()).unwrap();

    let collect_via_index = |query: Option<&str>, range: std::ops::Range<usize>| {
        let mut rows = Vec::new();
        library
            .visit_search_for(
                query,
                Some(Origin::Catalog),
                false,
                FontPurpose::Project,
                range,
                |entry| {
                    rows.push(entry.font);
                    Ok(())
                },
            )
            .unwrap();
        rows
    };

    assert_eq!(collect_via_index(None, 0..10), direct_fonts);
    assert_eq!(collect_via_index(None, 1..3), direct_fonts[1..3].to_vec());
    let beta = direct_fonts
        .iter()
        .find(|font| font.family == "Beta かな")
        .cloned()
        .unwrap();
    let gamma = direct_fonts
        .iter()
        .find(|font| font.family == "Gamma Serif")
        .cloned()
        .unwrap();
    assert_eq!(collect_via_index(Some("  beta かな "), 0..10), vec![beta]);
    assert_eq!(collect_via_index(Some("GAMMA"), 0..10), vec![gamma]);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adr0074_i3_corrupt_or_legacy_binary_cache_falls_back() {
    use ktav_fonts::{FontPurpose, Library, Origin};

    let state = tempfile::tempdir().unwrap();
    let upstream = distribution(&font_fixture(), LICENSE);
    let snapshot = build_with(
        &inputs("1", "upstream-1", &upstream),
        &state.path().join("1.zip"),
        |_| Ok(upstream.clone()),
    )
    .unwrap();
    install(state.path(), "1", &snapshot.path, &snapshot.sha256).unwrap();

    let verified_v2 = state.path().join("catalog/verified-index.v2");
    let search_v2 = state.path().join("catalog/search-index.v2");
    let verified_v1 = state.path().join("catalog/verified-index.v1");
    let search_v1 = state.path().join("catalog/search-index.v1");
    let valid_verified = fs::read(&verified_v2).unwrap();
    let valid_search = fs::read(&search_v2).unwrap();

    // Legacy v1 files are ignored and v2 caches are rebuilt.
    fs::remove_file(&verified_v2).unwrap();
    fs::remove_file(&search_v2).unwrap();
    fs::write(&verified_v1, b"legacy v1 verified").unwrap();
    fs::write(&search_v1, b"legacy v1 search").unwrap();

    let reopened = Catalog::open(state.path()).unwrap();
    assert_eq!(reopened.version(), Some("1"));
    assert!(verified_v2.is_file());

    let library = Library::open(state.path()).unwrap();
    let mut families = Vec::new();
    library
        .visit_search_for(
            None,
            Some(Origin::Catalog),
            false,
            FontPurpose::Project,
            0..10,
            |entry| {
                families.push(entry.font.family);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(families, ["Example"]);
    assert!(search_v2.is_file());

    // Corrupting v2 caches (bad magic, version mismatch, truncation, SHA mismatch)
    // falls back safely and rewrites valid caches.
    for mutate in [
        Box::new(|bytes: &mut Vec<u8>| bytes[0] = b'X') as Box<dyn FnOnce(&mut Vec<u8>)>,
        Box::new(|bytes: &mut Vec<u8>| bytes[8..12].copy_from_slice(&1_u32.to_le_bytes())),
        Box::new(|bytes: &mut Vec<u8>| {
            bytes.pop();
        }),
        Box::new(|bytes: &mut Vec<u8>| bytes[52] ^= 0xff),
    ] {
        let mut bad_verified = valid_verified.clone();
        mutate(&mut bad_verified);
        fs::write(&verified_v2, &bad_verified).unwrap();
        let recovered = Catalog::open(state.path()).unwrap();
        assert_eq!(recovered.version(), Some("1"));
        assert_eq!(fs::read(&verified_v2).unwrap(), valid_verified);
    }

    for mutate in [
        Box::new(|bytes: &mut Vec<u8>| bytes[0] = b'X') as Box<dyn FnOnce(&mut Vec<u8>)>,
        Box::new(|bytes: &mut Vec<u8>| bytes[8..12].copy_from_slice(&1_u32.to_le_bytes())),
        Box::new(|bytes: &mut Vec<u8>| {
            bytes.pop();
        }),
    ] {
        let mut bad_search = valid_search.clone();
        mutate(&mut bad_search);
        fs::write(&search_v2, &bad_search).unwrap();
        let mut found = Vec::new();
        library
            .visit_search_for(
                None,
                Some(Origin::Catalog),
                false,
                FontPurpose::Project,
                0..10,
                |entry| {
                    found.push(entry.font.family);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(found, ["Example"]);
        assert_eq!(fs::read(&search_v2).unwrap(), valid_search);
    }
}
