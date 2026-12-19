use ktav_fonts::catalog::{
    self, ArchiveFormat, Catalog, InputArchive, InputDocument, InputFile, InputFont, Inputs,
    build_with,
};
use ktav_fonts::compose::Recipe;
use ktav_fonts::zip::{ZipWriter, write::FileOptions};
use ktav_fonts::{DocumentRole, FontPurpose, Library, LicenseKind, Origin, sha256, tempfile};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

const FONT_BYTES: &[u8] = include_bytes!("../fixtures/adr0047/edit.ttf");
const LICENSE_BYTES: &[u8] = b"Copyright Test Authors. MIT License fixture.\n";

fn build_snapshot(out_dir: &Path, version: &str) -> catalog::Snapshot {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("fonts/Alpha.ttf", FONT_BYTES),
        ("legal/LICENSE.txt", LICENSE_BYTES),
    ] {
        zip.start_file(name, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let file = |path: &str| InputFile {
        archive: "fixture".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: version.into(),
        archives: BTreeMap::from([(
            "fixture".into(),
            InputArchive {
                source: "Fixture Press".into(),
                release: format!("v{version}"),
                url: "https://example.invalid/fixture.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![InputFont {
            file: file("fonts/Alpha.ttf"),
            license_kind: LicenseKind::Mit,
            documents: vec![InputDocument {
                file: file("legal/LICENSE.txt"),
                role: DocumentRole::License,
            }],
        }],
    };
    build_with(
        &inputs,
        &out_dir.join(format!("catalog-{version}.zip")),
        |_| Ok(archive.clone()),
    )
    .unwrap()
}

fn recipe_for(font_id: &str) -> Recipe {
    Recipe::parse(&format!(
        r#"
family = "ADR 0082 Composite"
kanji = {{ font = "{font_id}" }}
kana = {{ font = "{font_id}" }}
fullwidth-punctuation = {{ font = "{font_id}" }}
fullwidth-symbols = {{ font = "{font_id}" }}
halfwidth-latin = {{ font = "{font_id}" }}
halfwidth-digits = {{ font = "{font_id}" }}
"#
    ))
    .unwrap()
}

fn search_catalog_ids(library: &Library) -> Vec<String> {
    let mut ids = Vec::new();
    library
        .visit_search_for(
            None,
            Some(Origin::Catalog),
            false,
            FontPurpose::Project,
            0..100,
            |entry| {
                ids.push(entry.font.id);
                Ok(())
            },
        )
        .unwrap();
    ids
}

fn search_catalog_families(library: &Library) -> Vec<String> {
    let mut families = Vec::new();
    library
        .visit_search_for(
            None,
            Some(Origin::Catalog),
            false,
            FontPurpose::Project,
            0..100,
            |entry| {
                families.push(entry.font.family);
                Ok(())
            },
        )
        .unwrap();
    families
}

#[test]
fn adr0082_i1_omitted_catalog_dir_defaults_to_state_catalog() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    let build = root.path().join("build");
    fs::create_dir_all(&build).unwrap();
    let snapshot = build_snapshot(&build, "1");

    catalog::install(&state, "1", &snapshot.path, &snapshot.sha256).unwrap();

    let library = Library::open(&state).unwrap();
    assert_eq!(library.catalog_dir(), state.join("catalog"));
    assert!(state.join("catalog/current.zip").is_file());

    let ids = search_catalog_ids(&library);
    assert_eq!(ids.len(), 1);
    let opened = Catalog::open(&state).unwrap();
    assert_eq!(opened.fonts()[0].id, ids[0]);
}

#[test]
fn adr0082_i2_i3_explicit_catalog_dir_isolates_catalog_and_preserves_state_caches() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    let catalog_dir = root.path().join("shared-catalog");
    let build = root.path().join("build");
    let copy_out = root.path().join("copied");
    let compose_out = root.path().join("composed");
    fs::create_dir_all(&build).unwrap();
    let snapshot = build_snapshot(&build, "1");

    let selected =
        catalog::install_dir(&catalog_dir, "1", &snapshot.path, &snapshot.sha256).unwrap();
    assert_eq!(selected, "1");
    assert!(catalog_dir.join("current.zip").is_file());
    assert!(!state.join("catalog").exists());

    let library = Library::open(&state)
        .unwrap()
        .with_catalog_dir(&catalog_dir);
    assert_eq!(library.catalog_dir(), catalog_dir.as_path());

    // Rebuild search index explicitly in catalog_dir.
    assert_eq!(Catalog::build_search_index_in(&catalog_dir).unwrap(), 1);
    assert!(catalog_dir.join("search-index.v2").is_file());
    assert!(catalog_dir.join("verified-index.v2").is_file());

    // Check search, fetch, copy, license check, compose all use catalog_dir and keep caches in state.
    let ids = search_catalog_ids(&library);
    assert_eq!(ids.len(), 1);
    let font_id = &ids[0];

    let fetched = library.fetch(font_id).unwrap();
    assert_eq!(fetched.id, *font_id);
    assert!(!fetched.reused);
    assert!(state.join("cache/fonts").is_dir());

    let copied = library.copy(font_id, &copy_out).unwrap();
    assert!(!copied.saved.is_empty());
    assert!(copied.saved.iter().all(|path| path.is_file()));

    let report = library
        .check_licenses(
            ktav_fonts::license::Format::Pdf,
            ktav_fonts::license::Use::Embedded,
            std::slice::from_ref(font_id),
        )
        .unwrap();
    assert_eq!(report.fonts.len(), 1);

    let recipe = recipe_for(font_id);
    let composed = library.compose(&recipe, &compose_out).unwrap();
    assert!(composed.font.as_ref().unwrap().is_file());

    // state/catalog must never be created.
    assert!(!state.join("catalog").exists());

    // cache clear removes state cache and does not touch catalog_dir files.
    let before_current = fs::read(catalog_dir.join("current.zip")).unwrap();
    let before_search = fs::read(catalog_dir.join("search-index.v2")).unwrap();
    let before_verified = fs::read(catalog_dir.join("verified-index.v2")).unwrap();

    let removed = library.clear_cache().unwrap();
    assert!(removed >= 1);
    assert_eq!(
        fs::read(catalog_dir.join("current.zip")).unwrap(),
        before_current
    );
    assert_eq!(
        fs::read(catalog_dir.join("search-index.v2")).unwrap(),
        before_search
    );
    assert_eq!(
        fs::read(catalog_dir.join("verified-index.v2")).unwrap(),
        before_verified
    );
    assert!(!state.join("catalog").exists());
}

#[test]
fn adr0082_i4_rejects_empty_and_non_directory_catalog_dir() {
    let root = tempfile::tempdir().unwrap();
    let build = root.path().join("build");
    fs::create_dir_all(&build).unwrap();
    let snapshot = build_snapshot(&build, "1");

    let regular_file = root.path().join("not-a-dir");
    fs::write(&regular_file, b"keep-me-intact").unwrap();

    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut bad_paths: Vec<PathBuf> = vec![PathBuf::from(""), regular_file.clone()];

    #[cfg(unix)]
    {
        let broken_link = root.path().join("broken-link");
        std::os::unix::fs::symlink(root.path().join("does-not-exist"), &broken_link).unwrap();
        bad_paths.push(broken_link);
    }

    for bad in &bad_paths {
        let open_err = Catalog::open_dir(bad).unwrap_err();
        assert_eq!(open_err.code, "invalid_catalog", "open_dir({bad:?})");

        let index_err = Catalog::build_search_index_in(bad).unwrap_err();
        assert_eq!(
            index_err.code, "invalid_catalog",
            "build_search_index_in({bad:?})"
        );

        let install_err =
            catalog::install_dir(bad, "1", &snapshot.path, &snapshot.sha256).unwrap_err();
        assert_eq!(install_err.code, "invalid_catalog", "install_dir({bad:?})");

        let update_err = catalog::update_dir(bad, "1").unwrap_err();
        assert_eq!(update_err.code, "invalid_catalog", "update_dir({bad:?})");
    }

    // Existing file must remain intact.
    assert_eq!(fs::read(&regular_file).unwrap(), b"keep-me-intact");
    // Current directory must not gain current.zip.
    assert!(!Path::new("current.zip").exists());
}

#[test]
fn adr0082_i5_missing_and_readonly_catalog_dir() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    let missing_catalog = root.path().join("missing-catalog");

    // Missing catalog_dir: search returns 0 results and does not create the directory.
    let library = Library::open(&state)
        .unwrap()
        .with_catalog_dir(&missing_catalog);
    assert!(search_catalog_ids(&library).is_empty());
    assert!(!missing_catalog.exists());

    // Read-only catalog_dir containing only current.zip (no sidecar indexes).
    let build = root.path().join("build");
    let readonly_catalog = root.path().join("readonly-catalog");
    let copy_out = root.path().join("copy-out");
    fs::create_dir_all(&build).unwrap();
    let snapshot = build_snapshot(&build, "1");
    catalog::install_dir(&readonly_catalog, "1", &snapshot.path, &snapshot.sha256).unwrap();
    fs::remove_file(readonly_catalog.join("search-index.v2")).unwrap();
    fs::remove_file(readonly_catalog.join("verified-index.v2")).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let orig_perms = fs::metadata(&readonly_catalog).unwrap().permissions();
        let mut ro_perms = orig_perms.clone();
        ro_perms.set_mode(0o555);
        fs::set_permissions(&readonly_catalog, ro_perms).unwrap();

        let ro_lib = Library::open(&state)
            .unwrap()
            .with_catalog_dir(&readonly_catalog);
        let ids = search_catalog_ids(&ro_lib);
        assert_eq!(ids.len(), 1);
        let fetched = ro_lib.fetch(&ids[0]);
        let copied = ro_lib.copy(&ids[0], &copy_out);

        fs::set_permissions(&readonly_catalog, orig_perms).unwrap();

        let fetched = fetched.unwrap();
        assert_eq!(fetched.id, ids[0]);
        assert!(!fetched.reused);
        let copied = copied.unwrap();
        assert!(!copied.saved.is_empty());
        assert!(copied.saved.iter().all(|path| path.is_file()));
        assert!(state.join("cache/fonts").is_dir());
    }

    #[cfg(not(unix))]
    {
        let ro_lib = Library::open(&state)
            .unwrap()
            .with_catalog_dir(&readonly_catalog);
        let ids = search_catalog_ids(&ro_lib);
        assert_eq!(ids.len(), 1);
        let fetched = ro_lib.fetch(&ids[0]).unwrap();
        assert_eq!(fetched.id, ids[0]);
        let copied = ro_lib.copy(&ids[0], &copy_out).unwrap();
        assert!(!copied.saved.is_empty());
        assert!(copied.saved.iter().all(|path| path.is_file()));
    }
}

#[cfg(unix)]
fn replace_same_len(buf: &mut [u8], needle: &[u8], replacement: &[u8]) -> usize {
    assert_eq!(needle.len(), replacement.len());
    let mut count = 0;
    let mut i = 0;
    while i + needle.len() <= buf.len() {
        if &buf[i..i + needle.len()] == needle {
            buf[i..i + needle.len()].copy_from_slice(replacement);
            count += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    count
}

#[cfg(unix)]
fn decode_hex_32(hex: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    out
}

#[test]
fn adr0082_i6_ignores_symlinked_catalog_sidecar_caches() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    let catalog_dir = root.path().join("catalog");
    let outside = root.path().join("outside");
    let build = root.path().join("build");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&build).unwrap();

    let snapshot = build_snapshot(&build, "1");
    catalog::install_dir(&catalog_dir, "1", &snapshot.path, &snapshot.sha256).unwrap();

    let expected_family = Catalog::open_dir(&catalog_dir).unwrap().fonts()[0]
        .family
        .clone();

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        // Craft forged sidecars matching current.zip's fingerprint with a different family name.
        let mut poison_verified = fs::read(catalog_dir.join("verified-index.v2")).unwrap();
        let needle = expected_family.as_bytes();
        let replacement = vec![b'Z'; needle.len()];
        let replaced_v = replace_same_len(&mut poison_verified[92..], needle, &replacement);
        assert!(replaced_v > 0, "expected family name in verified-index.v2");
        let payload_digest = decode_hex_32(&sha256(&poison_verified[92..]));
        poison_verified[52..84].copy_from_slice(&payload_digest);
        let poison_verified_path = outside.join("verified-index.v2");
        fs::write(&poison_verified_path, &poison_verified).unwrap();

        let mut poison_search = fs::read(catalog_dir.join("search-index.v2")).unwrap();
        let needle_lower = expected_family.to_lowercase();
        let replacement_lower = vec![b'z'; needle_lower.len()];
        let replaced_s = replace_same_len(&mut poison_search, needle, &replacement)
            + replace_same_len(
                &mut poison_search,
                needle_lower.as_bytes(),
                &replacement_lower,
            );
        assert!(replaced_s > 0, "expected family name in search-index.v2");
        let poison_search_path = outside.join("search-index.v2");
        fs::write(&poison_search_path, &poison_search).unwrap();

        // Replace both sidecar files with symlinks to the forged files outside catalog_dir.
        fs::remove_file(catalog_dir.join("verified-index.v2")).unwrap();
        fs::remove_file(catalog_dir.join("search-index.v2")).unwrap();
        symlink(&poison_verified_path, catalog_dir.join("verified-index.v2")).unwrap();
        symlink(&poison_search_path, catalog_dir.join("search-index.v2")).unwrap();

        // Catalog::open_dir must ignore the symlinked verified-index.v2.
        let opened = Catalog::open_dir(&catalog_dir).unwrap();
        assert_eq!(opened.fonts()[0].family, expected_family);

        // Re-link search-index.v2 / verified-index.v2 and verify visit_search_for ignores both.
        let _ = fs::remove_file(catalog_dir.join("verified-index.v2"));
        symlink(&poison_verified_path, catalog_dir.join("verified-index.v2")).unwrap();
        let _ = fs::remove_file(catalog_dir.join("search-index.v2"));
        symlink(&poison_search_path, catalog_dir.join("search-index.v2")).unwrap();

        let library = Library::open(&state)
            .unwrap()
            .with_catalog_dir(&catalog_dir);
        let families = search_catalog_families(&library);
        assert_eq!(families, vec![expected_family]);

        // Outside targets must never be overwritten.
        assert_eq!(fs::read(&poison_verified_path).unwrap(), poison_verified);
        assert_eq!(fs::read(&poison_search_path).unwrap(), poison_search);
    }

    #[cfg(not(unix))]
    {
        let library = Library::open(&state)
            .unwrap()
            .with_catalog_dir(&catalog_dir);
        assert_eq!(search_catalog_families(&library), vec![expected_family]);
    }
}
