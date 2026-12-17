use ktav_fonts::cache::Cache;
use ktav_fonts::catalog::{
    ArchiveFormat, Catalog, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
    install,
};
use ktav_fonts::tempfile;
use ktav_fonts::{DocumentRole, LicenseKind, sha256};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const LICENSE: &[u8] = b"License for the selected version\n";

fn fixture_font() -> Vec<u8> {
    let mut table = vec![0, 0, 0, 2, 0, 30];
    let mut strings = Vec::new();
    for (id, text) in [(1_u16, "Example"), (2, "Regular")] {
        let text = text
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>();
        for field in [
            3_u16,
            1,
            0x0409,
            id,
            text.len() as u16,
            strings.len() as u16,
        ] {
            table.extend(field.to_be_bytes());
        }
        strings.extend(text);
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

fn install_catalog(state: &Path) -> Catalog {
    install_with_font(state, &fixture_font())
}

fn install_with_font(state: &Path, font: &[u8]) -> Catalog {
    let assets = [
        ("font_old", "1", font.to_vec()),
        ("license_old", "1", LICENSE.to_vec()),
        ("font_new", "2", font.to_vec()),
        (
            "license_new",
            "2",
            b"License for the newer version\n".to_vec(),
        ),
    ];
    let archives = assets
        .iter()
        .map(|(key, release, bytes)| {
            (
                key.to_string(),
                InputArchive {
                    source: "fixture".into(),
                    release: release.to_string(),
                    url: format!("https://test.invalid/{key}"),
                    sha256: sha256(bytes),
                    format: ArchiveFormat::Raw,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    let fonts = ["old", "new"]
        .into_iter()
        .map(|suffix| InputFont {
            file: InputFile {
                archive: format!("font_{suffix}"),
                path: "Example.ttf".into(),
            },
            license_kind: LicenseKind::Ofl11,
            documents: vec![InputDocument {
                file: InputFile {
                    archive: format!("license_{suffix}"),
                    path: "OFL.txt".into(),
                },
                role: DocumentRole::License,
            }],
        })
        .collect();
    let source = build_with(
        &Inputs {
            version: "1".into(),
            archives,
            fonts,
        },
        &state.join("snapshot.zip"),
        |url| {
            Ok(assets
                .iter()
                .find(|(key, _, _)| url.ends_with(key))
                .unwrap()
                .2
                .clone())
        },
    )
    .unwrap();
    install(state, "1", &source.path, &source.sha256).unwrap();
    Catalog::open(state).unwrap()
}

fn cached_files(state: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for bundle in fs::read_dir(state.join("cache/fonts")).unwrap() {
        let path = bundle.unwrap().path();
        if path.is_dir() {
            files.extend(fs::read_dir(path).unwrap().map(|file| file.unwrap().path()));
        }
    }
    files
}

#[test]
fn adr0004_i1_i2_i3_a1_same_bytes_in_two_versions_use_distinct_verified_groups() {
    let state = tempfile::tempdir().unwrap();
    let catalog = install_catalog(state.path());
    let cache = Cache::open(state.path()).unwrap();
    for version in ["1", "2"] {
        let font = catalog
            .fonts()
            .iter()
            .find(|font| font.version.as_deref() == Some(version))
            .unwrap();
        let to = state.path().join(format!("project-{version}/fonts"));
        cache.copy(&catalog, font, &to).unwrap();
        assert!(cache.fetch(&catalog, font).unwrap().reused);
        assert_eq!(fs::read(to.join("Example.ttf")).unwrap(), fixture_font());
        assert_eq!(
            fs::read(to.join("LICENSE-OFL.txt")).unwrap(),
            if version == "1" {
                LICENSE
            } else {
                b"License for the newer version\n"
            },
        );
    }
    assert_eq!(cached_files(state.path()).len(), 4);
}

#[test]
fn adr0004_i1_i2_collection_faces_share_the_same_verified_bundle() {
    let state = tempfile::tempdir().unwrap();
    let font = fixture_font();
    let first = 20_u32;
    let second = (first + font.len() as u32).next_multiple_of(4);
    let mut collection = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
    collection.extend(first.to_be_bytes());
    collection.extend(second.to_be_bytes());
    for offset in [first, second] {
        let mut face = font.clone();
        face[20..24].copy_from_slice(&(offset + 28).to_be_bytes());
        collection.resize(offset as usize, 0);
        collection.extend(face);
    }
    let catalog = install_with_font(state.path(), &collection);
    let cache = Cache::open(state.path()).unwrap();
    let faces = catalog
        .fonts()
        .iter()
        .filter(|font| font.version.as_deref() == Some("1"))
        .collect::<Vec<_>>();
    assert_eq!(faces.len(), 2);
    assert_ne!(faces[0].id, faces[1].id);
    assert!(!cache.fetch(&catalog, faces[0]).unwrap().reused);
    assert!(cache.fetch(&catalog, faces[1]).unwrap().reused);
    assert_eq!(cached_files(state.path()).len(), 2);
}

#[test]
fn adr0004_i1_i3_a2_restores_incomplete_or_modified_cache_and_rejects_broken_catalog() {
    let state = tempfile::tempdir().unwrap();
    let catalog = install_catalog(state.path());
    let font = catalog
        .fonts()
        .iter()
        .find(|font| font.version.as_deref() == Some("1"))
        .unwrap();
    let cache = Cache::open(state.path()).unwrap();
    assert!(!cache.fetch(&catalog, font).unwrap().reused);
    let license = cached_files(state.path())
        .into_iter()
        .find(|path| fs::read(path).unwrap() == LICENSE)
        .unwrap();
    fs::remove_file(&license).unwrap();
    assert!(!cache.fetch(&catalog, font).unwrap().reused);
    fs::write(&license, b"same name but wrong bytes").unwrap();
    let project = state.path().join("project");
    cache.copy(&catalog, font, &project).unwrap();
    assert_eq!(fs::read(project.join("LICENSE-OFL.txt")).unwrap(), LICENSE);
    assert!(cache.fetch(&catalog, font).unwrap().reused);

    // An already open snapshot has metadata and an open read descriptor. Its
    // bytes becoming unreadable after open must still fail a fresh cache fill.
    cache.clear().unwrap();
    OpenOptions::new()
        .write(true)
        .open(state.path().join("catalog/current.zip"))
        .unwrap()
        .set_len(0)
        .unwrap();
    let untouched = state.path().join("untouched");
    fs::create_dir(&untouched).unwrap();
    fs::write(untouched.join("retained"), b"project data").unwrap();
    assert!(cache.copy(&catalog, font, &untouched).is_err());
    assert_eq!(fs::read_dir(&untouched).unwrap().count(), 1);
    assert_eq!(
        fs::read(untouched.join("retained")).unwrap(),
        b"project data"
    );
    assert!(cached_files(state.path()).is_empty());
}

#[test]
fn adr0004_i4_a3_clear_preserves_catalog_registered_files_and_copies() {
    let state = tempfile::tempdir().unwrap();
    let catalog = install_catalog(state.path());
    let font = &catalog.fonts()[0];
    let cache = Cache::open(state.path()).unwrap();
    let project = state.path().join("project/fonts");
    let shared = state.path().join("shared/fonts");
    let registered = state.path().join("local/fonts/Registered.ttf");
    fs::create_dir_all(registered.parent().unwrap()).unwrap();
    fs::write(&registered, b"registered file").unwrap();
    cache.copy(&catalog, font, &project).unwrap();
    cache.copy(&catalog, font, &shared).unwrap();
    fs::write(state.path().join("cache/fonts/unrelated"), b"unrelated").unwrap();
    let abandoned = state.path().join("cache/fonts/.extract-123abc");
    fs::create_dir(&abandoned).unwrap();
    fs::write(abandoned.join("0"), b"only the font").unwrap();
    let catalog_path = state.path().join("catalog/current.zip");
    let before_catalog = sha256(&fs::read(&catalog_path).unwrap());
    assert_eq!(cache.clear().unwrap(), 1);
    assert!(!abandoned.exists());
    assert_eq!(cache.clear().unwrap(), 0);
    assert_eq!(sha256(&fs::read(&catalog_path).unwrap()), before_catalog);
    assert_eq!(fs::read(&registered).unwrap(), b"registered file");
    assert_eq!(
        fs::read(state.path().join("cache/fonts/unrelated")).unwrap(),
        b"unrelated"
    );
    assert_eq!(
        fs::read(project.join("Example.ttf")).unwrap(),
        fixture_font()
    );
    assert_eq!(
        fs::read(shared.join("Example.ttf")).unwrap(),
        fixture_font()
    );
    assert!(!cache.fetch(&catalog, font).unwrap().reused);
}

fn child(state: &Path, operation: &str, stamp: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "cache::adr0004_i2_i4_child_cache_operation",
            "--nocapture",
        ])
        .env("KTAV_CACHE_TEST_STATE", state)
        .env("KTAV_CACHE_TEST_OPERATION", operation)
        .env("KTAV_CACHE_TEST_STAMP", stamp)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

fn wait_for_stamp(state: &Path, stamp: &str) {
    let time = Instant::now();
    while !state.join(stamp).exists() {
        assert!(
            time.elapsed() < Duration::from_secs(5),
            "cache child did not start"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn adr0004_i2_i4_interprocess_fetch_reuses_one_bundle_and_clear_waits() {
    let state = tempfile::tempdir().unwrap();
    let catalog = install_catalog(state.path());
    let path = state.path().join("cache/fonts.lock");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let hold = || {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .unwrap();
        file.lock().unwrap();
        file
    };
    let guard = hold();
    let mut first = child(state.path(), "fetch", "first");
    let mut second = child(state.path(), "fetch", "second");
    wait_for_stamp(state.path(), "first");
    wait_for_stamp(state.path(), "second");
    assert!(first.try_wait().unwrap().is_none() && second.try_wait().unwrap().is_none());
    drop(guard);

    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    assert!(first.status.success() && second.status.success());
    let result = String::from_utf8([first.stdout, second.stdout].concat()).unwrap();
    assert_eq!(result.matches("cache-result:reused=true").count(), 1);
    assert_eq!(result.matches("cache-result:reused=false").count(), 1);

    let guard = hold();
    let mut clear = child(state.path(), "clear", "clear-started");
    wait_for_stamp(state.path(), "clear-started");
    assert!(clear.try_wait().unwrap().is_none());
    assert!(!cached_files(state.path()).is_empty());
    drop(guard);
    let result = clear.wait_with_output().unwrap();
    assert!(result.status.success());
    assert!(
        String::from_utf8(result.stdout)
            .unwrap()
            .contains("cache-result:cleared=1")
    );
    assert!(
        !Cache::open(state.path())
            .unwrap()
            .fetch(&catalog, &catalog.fonts()[0])
            .unwrap()
            .reused
    );
}

#[test]
fn adr0004_i2_i4_child_cache_operation() {
    let Some(state) = std::env::var_os("KTAV_CACHE_TEST_STATE").map(PathBuf::from) else {
        return;
    };
    let catalog = Catalog::open(&state).unwrap();
    let stamp = std::env::var("KTAV_CACHE_TEST_STAMP").unwrap();
    fs::write(state.join(stamp), b"ready").unwrap();
    let cache = Cache::open(&state).unwrap();
    match std::env::var("KTAV_CACHE_TEST_OPERATION").unwrap().as_str() {
        "fetch" => println!(
            "cache-result:reused={}",
            cache.fetch(&catalog, &catalog.fonts()[0]).unwrap().reused
        ),
        "clear" => println!("cache-result:cleared={}", cache.clear().unwrap()),
        other => panic!("unexpected operation {other}"),
    }
}
