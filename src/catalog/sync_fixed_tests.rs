//! ADR 0016: one sync of the SIL list and the fixed distributions, through a local server.

use super::sync::{Fixed, Publisher, REGISTERED};
use super::sync_tests::{Collection, REVISION, Reply, font, member, ofl, zip};
use super::*;
use crate::library::Library;
use crate::tempfile;
use serde_json::{Value, json};

/// A fixed distribution served by the test distributor, with the bytes it is pinned to.
struct Distribution {
    publisher: &'static str,
    name: &'static str,
    version: &'static str,
    url: &'static str,
    license: &'static str,
    archive: Vec<u8>,
    sha256: String,
    license_bytes: Vec<u8>,
    /// Each included font: the member, its bytes and its style.
    fonts: Vec<(&'static str, Vec<u8>, &'static str)>,
}

impl Distribution {
    fn new(
        registered: &Fixed<'static>,
        fonts: Vec<(&'static str, Vec<u8>, &'static str)>,
        others: &[(&str, &[u8])],
    ) -> Self {
        let license_bytes = ofl(&format!("2026 {} test", registered.publisher));
        let mut members: Vec<(&str, &[u8])> = vec![(registered.license, &license_bytes)];
        members.extend(
            fonts
                .iter()
                .map(|(path, bytes, _)| (*path, bytes.as_slice())),
        );
        members.extend(others);
        let archive = zip(&members);
        Self {
            publisher: registered.publisher,
            name: registered.name,
            version: registered.version,
            url: registered.url,
            license: registered.license,
            sha256: sha256(&archive),
            archive,
            license_bytes,
            fonts,
        }
    }

    fn fixed(&self) -> Fixed<'_> {
        Fixed {
            publisher: self.publisher,
            name: self.name,
            version: self.version,
            url: self.url,
            sha256: &self.sha256,
            license: self.license,
            license_kind: LicenseKind::Ofl11,
        }
    }
}

/// The SIL collection of ADR 0015 and test bytes at the URLs of the registered fixed
/// distributions. The Font Library font is `bagnard`, so that it can also be imported.
struct Publishers {
    sil: Collection,
    fixed: Vec<Distribution>,
}

impl Publishers {
    fn new(bagnard: &[u8]) -> Self {
        let [adobe, league, library] = REGISTERED;
        let fixed = vec![
            Distribution::new(
                &adobe,
                vec![
                    (
                        "source-serif-4.005_Desktop/OTF/SourceSerif4-Regular.otf",
                        font("Source Serif 4", "Regular"),
                        "Regular",
                    ),
                    (
                        "source-serif-4.005_Desktop/VAR/SourceSerif4Variable-Roman.TTF",
                        font("Source Serif 4 Variable", "Roman"),
                        "Roman",
                    ),
                ],
                &[
                    (
                        "source-serif-4.005_Desktop/WOFF2/SourceSerif4-Regular.woff2",
                        b"web font",
                    ),
                    ("source-serif-4.005_Desktop/README.md", b"Read me"),
                ],
            ),
            Distribution::new(
                &league,
                vec![(
                    "LeagueSpartan-2.220/variable/TTF/LeagueSpartan-VF.ttf",
                    font("League Spartan", "Thin"),
                    "Thin",
                )],
                &[],
            ),
            Distribution::new(
                &library,
                vec![("Bagnard-master/Bagnard.otf", bagnard.to_vec(), "Regular")],
                &[("Bagnard-master/README.md", b"Read me")],
            ),
        ];
        let sil = Collection::new(REVISION);
        for distribution in &fixed {
            sil.server
                .serve(distribution.url, Reply::Body(distribution.archive.clone()));
        }
        Self { sil, fixed }
    }

    fn sync(&self, version: &str, output: &Path) -> Result<Snapshot> {
        let fixed: Vec<Fixed<'_>> = self.fixed.iter().map(Distribution::fixed).collect();
        self.sil
            .server
            .sync_fixed(&[(Publisher::Sil, Some(REVISION))], &fixed, version, output)
    }
}

#[test]
fn adr0016_registers_the_three_fixed_distributions() {
    let registered: Vec<(String, &str, &str, &str, &str)> = REGISTERED
        .iter()
        .map(|fixed| {
            assert_eq!(fixed.license_kind, LicenseKind::Ofl11);
            (
                fixed.id(),
                fixed.publisher,
                fixed.url,
                fixed.sha256,
                fixed.license,
            )
        })
        .collect();
    assert_eq!(
        registered,
        [
            (
                "source-serif-4.005R".to_owned(),
                "adobe",
                "https://github.com/adobe-fonts/source-serif/releases/download/4.005R/source-serif-4.005_Desktop.zip",
                "549fdb8f9a682bd06944298621404969f6de77c2e422ff3b8244a1dcd6a0c425",
                "source-serif-4.005_Desktop/LICENSE.md",
            ),
            (
                "league-spartan-2.220".to_owned(),
                "theleague",
                "https://github.com/theleagueof/league-spartan/releases/download/2.220/LeagueSpartan-2.220.zip",
                "7de07d919332c1e7a95744fdff78facf44588f093ce023dc34826bda12bf56d0",
                "LeagueSpartan-2.220/OFL.md",
            ),
            (
                "bagnard-9747d80ddaf841eb2779ed45ea1d8ac2".to_owned(),
                "fontlibrary",
                "https://fontlibrary.org/assets/downloads/bagnard/9747d80ddaf841eb2779ed45ea1d8ac2/bagnard.zip",
                "dfa594015765ca34eb52d3bab074385d3f6101306ffd821038576b4810cedefb",
                "Bagnard-master/OFL.txt",
            ),
        ]
    );
    // The Font Library version is the commit.hash in its URL.
    assert!(REGISTERED[2].url.contains(REGISTERED[2].version));
}

#[test]
fn adr0016_i1_a1_one_sync_records_every_publisher_and_searches_each_source() {
    let dir = tempfile::tempdir().unwrap();
    let publishers = Publishers::new(&font("Bagnard", "Regular"));
    let output = dir.path().join("all.zip");
    let snapshot = publishers.sync("all-1", &output).unwrap();
    assert_eq!(snapshot.sha256, sha256(&fs::read(&output).unwrap()));

    // I1: the fixed distributions are one publisher, with one entry each.
    let upstream: Value = serde_json::from_slice(&member(&output, "upstream.json")).unwrap();
    let records = upstream["publishers"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["publisher"], "sil");
    assert_eq!(
        records[1],
        json!({"publisher": "fixed", "revision": null, "responses": []})
    );
    let entries: Vec<&Value> = upstream["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["publisher"] == "fixed")
        .collect();
    assert_eq!(entries.len(), 3);
    for (entry, distribution) in entries.iter().zip(&publishers.fixed) {
        assert_eq!(
            **entry,
            json!({
                "publisher": "fixed",
                "id": distribution.fixed().id(),
                "metadata": {
                    "publisher": distribution.publisher,
                    "version": distribution.version,
                    "url": distribution.url,
                    "sha256": distribution.sha256,
                    "license": distribution.license,
                },
                "files": [{"path": null, "url": distribution.url, "sha256": distribution.sha256}],
                "exclusion": null,
            })
        );
    }
    assert_eq!(
        upstream["report"],
        json!({"included_fonts": 7, "excluded_entries": 9})
    );

    // A1: after selecting the catalog, search finds every source; each fixed font has
    // the pinned license document of its ZIP.
    let state = dir.path().join("state");
    install(&state, "all-1", &output, &snapshot.sha256).unwrap();
    let library = Library::open(&state).unwrap();
    let found = library.search(None, Some(Origin::Catalog)).unwrap();
    assert_eq!(found.len(), 7);
    assert_eq!(
        found
            .iter()
            .filter_map(|font| font.source.as_deref())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["SIL Global", "adobe", "fontlibrary", "theleague"])
    );
    let catalog = Catalog::open(&state).unwrap();
    for distribution in &publishers.fixed {
        let fonts: Vec<&FontInfo> = found
            .iter()
            .filter(|font| font.source.as_deref() == Some(distribution.publisher))
            .collect();
        assert_eq!(
            fonts.len(),
            distribution.fonts.len(),
            "{}",
            distribution.name
        );
        for (path, bytes, style) in &distribution.fonts {
            let font = fonts
                .iter()
                .find(|font| font.style == *style)
                .unwrap_or_else(|| panic!("{path}"));
            assert_eq!(font.version.as_deref(), Some(distribution.version));
            assert_eq!(font.license_kind, Some(LicenseKind::Ofl11));
            assert_eq!(&catalog.bytes(&font.path).unwrap(), bytes);
            assert_eq!(font.licenses.len(), 1);
            assert_eq!(font.licenses[0].role, DocumentRole::License);
            assert_eq!(
                catalog.bytes(&font.licenses[0].path).unwrap(),
                distribution.license_bytes
            );
            let provenance = catalog.provenance(&font.path).unwrap();
            assert_eq!(provenance.source, distribution.publisher);
            assert_eq!(provenance.release, distribution.version);
            assert_eq!(provenance.url, distribution.url);
            assert_eq!(provenance.archive_sha256, distribution.sha256);
            assert_eq!(provenance.member, *path);
            let document = catalog.provenance(&font.licenses[0].path).unwrap();
            assert_eq!(document.member, distribution.license);
            assert_eq!(document.source, distribution.publisher);
        }
    }
}

#[test]
fn adr0016_i2_a_changed_fixed_zip_creates_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let publishers = Publishers::new(&font("Bagnard", "Regular"));
    let changed = &publishers.fixed[1];
    let mut bytes = changed.archive.clone();
    bytes.extend(b"changed");
    publishers.sil.server.serve(changed.url, Reply::Body(bytes));
    let output = dir.path().join("all.zip");
    let error = publishers.sync("all-1", &output).unwrap_err();
    assert_eq!(error.code, "hash_mismatch", "{error:?}");
    assert!(error.message.contains(changed.url), "{error:?}");
    assert!(!output.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn adr0016_i2_a_withdrawn_fixed_zip_creates_no_output() {
    let dir = tempfile::tempdir().unwrap();
    for status in [404, 410] {
        let publishers = Publishers::new(&font("Bagnard", "Regular"));
        let gone = &publishers.fixed[0];
        publishers.sil.server.serve(gone.url, Reply::Status(status));
        let output = dir.path().join("all.zip");
        let error = publishers.sync("all-1", &output).unwrap_err();
        assert_eq!(error.code, "network", "{error:?}");
        assert!(error.message.contains(gone.url), "{error:?}");
        assert!(!output.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

/// Every file under `directory`, by its relative path.
fn tree(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let relative = path.strip_prefix(directory).unwrap().to_path_buf();
                files.insert(relative, fs::read(&path).unwrap());
            }
        }
    }
    files
}

#[test]
fn adr0016_i3_a2_imports_keep_their_ids_and_documents_across_catalog_switches() {
    let dir = tempfile::tempdir().unwrap();
    let bagnard = font("Bagnard", "Regular");
    let publishers = Publishers::new(&bagnard);
    let state = dir.path().join("state");

    // The catalog of ADR 0015 is selected when the font is imported with documents.
    let sil = dir.path().join("sil.zip");
    let snapshot =
        publishers
            .sil
            .server
            .sync_fixed(&[(Publisher::Sil, Some(REVISION))], &[], "sil-1", &sil);
    install(&state, "sil-1", &sil, &snapshot.unwrap().sha256).unwrap();
    let originals = dir.path().join("originals");
    fs::create_dir_all(&originals).unwrap();
    let font_path = originals.join("Bagnard.otf");
    let license = originals.join("LICENSE.txt");
    let notice = originals.join("NOTICE.txt");
    fs::write(&font_path, &bagnard).unwrap();
    fs::write(&license, b"Private terms").unwrap();
    fs::write(&notice, b"Public notice").unwrap();
    let library = Library::open(&state).unwrap();
    let imported = library
        .imports()
        .import(&font_path, &[license], &[notice])
        .unwrap();
    assert_eq!(imported.len(), 1);
    let id = imported[0].id.clone();

    let observe = |library: &Library| {
        let details = serde_json::to_value(library.font_details(&id).unwrap()).unwrap();
        let local = [Origin::Local, Origin::Import].map(|origin| {
            serde_json::to_value(
                library
                    .search_details(None, Some(origin), true)
                    .unwrap()
                    .fonts,
            )
            .unwrap()
        });
        (details, local, tree(&state.join("local")))
    };
    let before = observe(&library);

    // Switch to the catalog of every publisher, which has the same font from Font Library.
    let all = dir.path().join("all.zip");
    let snapshot = publishers.sync("all-1", &all).unwrap();
    install(&state, "all-1", &all, &snapshot.sha256).unwrap();
    assert_eq!(Catalog::open(&state).unwrap().version(), Some("all-1"));
    let library = Library::open(&state).unwrap();
    assert_eq!(observe(&library), before);

    // Both items are found: the import with its ID and the catalog font of Font Library.
    let found = library.search(Some("Bagnard"), None).unwrap();
    let import = found
        .iter()
        .find(|font| font.origin == Origin::Import)
        .unwrap();
    assert_eq!(import.id, id);
    let catalog = found
        .iter()
        .find(|font| font.origin == Origin::Catalog)
        .unwrap();
    assert_eq!(catalog.source.as_deref(), Some("fontlibrary"));
    assert_ne!(catalog.id, id);
    assert_eq!(catalog.sha256, import.sha256);
}
