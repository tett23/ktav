//! ADR 0017: enumerating every publisher's list, retries, and `--inventory`, through a
//! local test distributor.

use super::sync::{Fixed, Publisher, Settings, Source};
use super::sync_tests::{Collection, REVISION, Reply, Server, font, member, ofl, zip};
use super::*;
use crate::base64::STANDARD;
use crate::library::Library;
use crate::tempfile;
use serde_json::{Value, json};

const LEAGUE: &str = "https://api.github.com/orgs/theleagueof/repos?type=public&per_page=100";
const COMMIT: &str = "1111111111111111111111111111111111111111";
const TAG_OBJECT: &str = "2222222222222222222222222222222222222222";
const BLOB: &str = "3333333333333333333333333333333333333333";
const GOOGLE_COMMIT: &str = "4444444444444444444444444444444444444444";
const FONT_LIBRARY: &str = "https://fontlibrary.org";
const FONTSOURCE: &str = "https://api.fontsource.org/v1";
const MIRROR: &str = "https://deb.debian.org/debian";
const SNAPSHOT: &str = "https://snapshot.debian.org/archive/debian/20261121T120000Z";

fn page(base: &str, number: usize) -> String {
    format!("{base}&page={number}")
}

fn releases(repository: &str) -> String {
    format!("https://api.github.com/repos/theleagueof/{repository}/releases?per_page=100&page=1")
}

fn download(repository: &str, tag: &str, name: &str) -> String {
    format!("https://github.com/theleagueof/{repository}/releases/download/{tag}/{name}")
}

fn asset(id: u64, name: &str, bytes: &[u8], url: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "size": bytes.len(),
        "browser_download_url": url,
        "download_count": 7,
    })
}

fn release(tag: &str, draft: bool, assets: Vec<Value>) -> Value {
    json!({"tag_name": tag, "draft": draft, "prerelease": false, "assets": assets})
}

fn body(value: &Value) -> Reply {
    Reply::Body(serde_json::to_vec(value).unwrap())
}

fn upstream(output: &Path) -> Value {
    serde_json::from_slice(&member(output, "upstream.json")).unwrap()
}

fn entries<'a>(upstream: &'a Value, publisher: &str) -> BTreeMap<String, &'a Value> {
    upstream["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["publisher"] == publisher)
        .map(|entry| (entry["id"].as_str().unwrap().to_owned(), entry))
        .collect()
}

fn files(entry: &Value) -> Vec<(Option<String>, String, String)> {
    entry["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["path"].as_str().map(str::to_owned),
                file["url"].as_str().unwrap().to_owned(),
                file["sha256"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn decoded_responses(upstream: &Value, publisher: &str) -> Vec<(String, Vec<u8>)> {
    upstream["publishers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["publisher"] == publisher)
        .unwrap()["responses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|response| {
            let body = STANDARD.decode(response["body"].as_str().unwrap()).unwrap();
            assert_eq!(response["sha256"], sha256(&body));
            (response["url"].as_str().unwrap().to_owned(), body)
        })
        .collect()
}

/// The League of Moveable Type with 101 public repositories over two pages.
struct League {
    v1: Vec<u8>,
    v2: Vec<u8>,
    v1_license: Vec<u8>,
    v2_license: Vec<u8>,
    tree_font: Vec<u8>,
    tree_license: Vec<u8>,
    shared: Vec<u8>,
}

const TYPE_V1: &str = "https://github.com/theleagueof/type/releases/download/1.0/Type-1.0.zip";
const TYPE_V2: &str = "https://github.com/theleagueof/type/releases/download/2.0/Type-2.0.zip";
const NO_FONT: &str = "https://github.com/theleagueof/nofont/releases/download/1/Docs.zip";

impl League {
    fn serve(server: &Server) -> Self {
        let regular = font("Type", "Regular");
        let v1_license = ofl("2024 The League, with Reserved Font Name \"Type\".");
        let v2_license = ofl("2026 The League, with Reserved Font Name \"Type\".");
        let shared = font("Shared", "Regular");
        let v1 = zip(&[
            ("Type-1.0/OFL.md", &v1_license),
            ("Type-1.0/Type-Regular.otf", &regular),
            ("Type-1.0/Shared-Regular.ttf", &shared),
        ]);
        let v2 = zip(&[
            ("Type-2.0/OFL.txt", &v2_license),
            ("Type-2.0/fonts/Type-Regular.otf", &font("Type", "Bold")),
        ]);
        let docs = zip(&[("README.md", b"No fonts here")]);
        let tree_font = font("Tree", "Regular");
        let tree_license = ofl("2025 The League");

        let mut repositories: Vec<Value> = ["type", "tree", "bare", "nofont", "drafts"]
            .iter()
            .map(|name| json!({"name": name, "full_name": format!("theleagueof/{name}")}))
            .collect();
        repositories.extend((0..96).map(|n| json!({"name": format!("filler-{n:02}")})));
        server.serve(&page(LEAGUE, 1), body(&json!(repositories[..100])));
        server.serve(&page(LEAGUE, 2), body(&json!(repositories[100..])));
        for repository in &repositories {
            server.serve(
                &releases(repository["name"].as_str().unwrap()),
                body(&json!([])),
            );
        }
        server.serve(
            &releases("type"),
            body(&json!([
                release("2.0", false, vec![asset(20, "Type-2.0.zip", &v2, TYPE_V2)]),
                release(
                    "1.0",
                    false,
                    vec![
                        asset(10, "Type-1.0.zip", &v1, TYPE_V1),
                        asset(
                            11,
                            "Type-1.0.tar.gz",
                            b"tarball",
                            &download("type", "1.0", "Type-1.0.tar.gz")
                        ),
                    ]
                ),
                release("3.0-draft", true, vec![]),
            ])),
        );
        server.serve(TYPE_V1, Reply::Body(v1.clone()));
        server.serve(TYPE_V2, Reply::Body(v2.clone()));
        server.serve(
            &releases("nofont"),
            body(&json!([release(
                "1",
                false,
                vec![asset(30, "Docs.zip", &docs, NO_FONT)]
            )])),
        );
        server.serve(NO_FONT, Reply::Body(docs));
        server.serve(
            &releases("drafts"),
            body(&json!([release("0.1", true, vec![])])),
        );

        // A release without a .zip asset: its tag is annotated.
        server.serve(
            &releases("tree"),
            body(&json!([release("v1", false, vec![])])),
        );
        let api = "https://api.github.com/repos/theleagueof";
        server.serve(
            &format!("{api}/tree/git/ref/tags/v1"),
            body(&json!({"object": {"type": "tag", "sha": TAG_OBJECT}})),
        );
        server.serve(
            &format!("{api}/tree/git/tags/{TAG_OBJECT}"),
            body(&json!({"object": {"type": "commit", "sha": COMMIT}})),
        );
        let blob = |path: &str| json!({"path": path, "mode": "100644", "type": "blob", "sha": BLOB, "size": 1});
        server.serve(
            &format!("{api}/tree/git/trees/{COMMIT}?recursive=1"),
            body(&json!({"sha": COMMIT, "truncated": false, "tree": [
                blob("OFL.txt"),
                blob("README.md"),
                {"path": "fonts", "mode": "040000", "type": "tree", "sha": BLOB},
                blob("fonts/ttf/Tree Regular.ttf"),
                blob("sources/Tree.glyphs"),
            ]})),
        );
        let raw = format!("https://raw.githubusercontent.com/theleagueof/tree/{COMMIT}");
        server.serve(&format!("{raw}/OFL.txt"), Reply::Body(tree_license.clone()));
        server.serve(
            &format!("{raw}/fonts/ttf/Tree%20Regular.ttf"),
            Reply::Body(tree_font.clone()),
        );
        // A release without a .zip asset whose tree has no font.
        server.serve(
            &releases("bare"),
            body(&json!([release("v0", false, vec![])])),
        );
        server.serve(
            &format!("{api}/bare/git/ref/tags/v0"),
            body(&json!({"object": {"type": "commit", "sha": COMMIT}})),
        );
        server.serve(
            &format!("{api}/bare/git/trees/{COMMIT}?recursive=1"),
            body(&json!({"sha": COMMIT, "truncated": false, "tree": [blob("README.md")]})),
        );
        Self {
            v1,
            v2,
            v1_license,
            v2_license,
            tree_font,
            tree_license,
            shared,
        }
    }
}

/// Font Library with three projects over two pages.
struct Library3 {
    alpha: Vec<u8>,
    alpha_url: String,
}

const ALPHA_HASH: &str = "a1b2c3";

fn project(name: &str, hash: Option<&str>) -> Value {
    json!({
        "family": {"project_name": name, "license": "OFL (SIL Open Font License)", "changed_at": "2026-12-05T00:00:00.000Z"},
        "commit": hash.map(|hash| json!({"hash": hash, "download": format!("{name}.zip")})),
        "download_url": hash.map(|hash| format!("/assets/downloads/{name}/{hash}/{name}.zip")),
    })
}

fn catalogue(page: u64, total: u64, names: &[&str]) -> Reply {
    let families: Vec<Value> = names
        .iter()
        .map(|name| json!({"project_name": name}))
        .collect();
    body(&json!({"page": page, "limit": 2, "total": total, "order": "new", "families": families}))
}

fn catalogue_url(page: u64) -> String {
    format!("{FONT_LIBRARY}/api/catalogue?limit=100&order=new&page={page}")
}

impl Library3 {
    fn serve(server: &Server, shared: &[u8]) -> Self {
        server.serve(&catalogue_url(1), catalogue(1, 3, &["alpha", "freeware"]));
        server.serve(&catalogue_url(2), catalogue(2, 3, &["nodist"]));
        let alpha = zip(&[
            ("Alpha/OFL.txt", &ofl("2026 Alpha Foundry")),
            ("Alpha/Alpha.otf", &font("Alpha", "Regular")),
            ("Alpha/Shared-Regular.ttf", shared),
        ]);
        let freeware = zip(&[
            (
                "LICENSE.txt",
                b"Copyright 2026 Free. Freeware, do not sell.",
            ),
            ("Free.ttf", &font("Free", "Regular")),
        ]);
        for (name, hash, bytes) in [
            ("alpha", ALPHA_HASH, &alpha),
            ("freeware", "f00", &freeware),
        ] {
            server.serve(
                &format!("{FONT_LIBRARY}/api/catalogue/{name}"),
                body(&project(name, Some(hash))),
            );
            server.serve(
                &format!("{FONT_LIBRARY}/assets/downloads/{name}/{hash}/{name}.zip"),
                Reply::Body(bytes.clone()),
            );
        }
        server.serve(
            &format!("{FONT_LIBRARY}/api/catalogue/nodist"),
            body(&project("nodist", None)),
        );
        Self {
            alpha_url: format!("{FONT_LIBRARY}/assets/downloads/alpha/{ALPHA_HASH}/alpha.zip"),
            alpha,
        }
    }
}

fn serve_fontsource(server: &Server) -> Vec<u8> {
    let content = zip(&[
        ("content/OFL.txt", &ofl("2026 Content Authors")),
        ("content/Content-Regular.ttf", &font("Content", "Regular")),
    ]);
    server.serve(
        &format!("{FONTSOURCE}/fonts"),
        body(&json!([{"id": "content", "family": "Content", "lastModified": "2026-12-01"}, {"id": "weak", "family": "Weak"}])),
    );
    server.serve(
        &format!("{FONTSOURCE}/packages"),
        body(&json!({"content": {"static": "5.2.1"}, "weak": {"static": "5.0.0", "variable": "5.0.1"}})),
    );
    server.serve(
        &format!("{FONTSOURCE}/download/content"),
        Reply::Tagged(content.clone(), "\"etag-content\"".into()),
    );
    server.serve(
        &format!("{FONTSOURCE}/download/weak"),
        Reply::Tagged(content.clone(), "W/\"etag-weak\"".into()),
    );
    content
}

fn serve_google(server: &Server) {
    server.serve(
        "https://api.github.com/repos/google/fonts",
        body(&json!({"default_branch": "main"})),
    );
    server.serve(
        "https://api.github.com/repos/google/fonts/git/ref/heads/main",
        body(&json!({"object": {"type": "commit", "sha": GOOGLE_COMMIT}})),
    );
    let files: [(&str, Vec<u8>); 7] = [
        (
            "ofl/abeezee/ABeeZee-Regular.ttf",
            font("ABeeZee", "Regular"),
        ),
        ("ofl/abeezee/OFL.txt", ofl("2011 Anja Meiners")),
        ("ofl/abeezee/METADATA.pb", b"name: \"ABeeZee\"".to_vec()),
        (
            "apache/roboto/Roboto[wdth,wght].ttf",
            font("Roboto", "Regular"),
        ),
        (
            "apache/roboto/LICENSE.txt",
            format!(
                "Copyright 2011 Google Inc.\n\n{}",
                include_str!("licenses/Apache-2.0.txt")
            )
            .into_bytes(),
        ),
        ("ufl/ubuntu/Ubuntu-R.ttf", font("Ubuntu", "Regular")),
        (
            "ufl/ubuntu/UFL.txt",
            format!(
                "Copyright 2010 Canonical Ltd.\n\n{}",
                include_str!("licenses/Ubuntu-font-1.0.txt")
            )
            .into_bytes(),
        ),
    ];
    let mut tree: Vec<Value> = files
        .iter()
        .map(|(path, _)| json!({"path": path, "mode": "100644", "type": "blob", "sha": BLOB}))
        .collect();
    tree.push(
        json!({"path": "ofl/empty/METADATA.pb", "mode": "100644", "type": "blob", "sha": BLOB}),
    );
    tree.push(json!({"path": "README.md", "mode": "100644", "type": "blob", "sha": BLOB}));
    server.serve(
        &format!("https://api.github.com/repos/google/fonts/git/trees/{GOOGLE_COMMIT}?recursive=1"),
        body(&json!({"sha": "5555555555555555555555555555555555555555", "truncated": false, "tree": tree})),
    );
    for (path, bytes) in files {
        let path = path
            .replace('[', "%5B")
            .replace(']', "%5D")
            .replace(',', "%2C");
        server.serve(
            &format!("https://raw.githubusercontent.com/google/fonts/{GOOGLE_COMMIT}/{path}"),
            Reply::Body(bytes),
        );
    }
}

/// A ustar archive of regular files.
fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    for (name, bytes) in files {
        let mut header = [0_u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..107].copy_from_slice(b"0000644");
        header[124..135].copy_from_slice(format!("{:011o}", bytes.len()).as_bytes());
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        archive.extend(header);
        archive.extend(*bytes);
        archive.resize(archive.len().div_ceil(512) * 512, 0);
    }
    archive.extend([0; 1024]);
    archive
}

fn xz(bytes: &[u8]) -> Vec<u8> {
    let mut writer =
        lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::default()).unwrap();
    writer.write_all(bytes).unwrap();
    writer.finish().unwrap()
}

fn ar(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = b"!<arch>\n".to_vec();
    for (name, bytes) in members {
        archive.extend(
            format!(
                "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                format!("{name}/"),
                0,
                0,
                0,
                100644,
                bytes.len()
            )
            .as_bytes(),
        );
        archive.extend(*bytes);
        if bytes.len() % 2 == 1 {
            archive.push(b'\n');
        }
    }
    archive
}

fn deb(package: &str, fonts: &[(&str, &[u8])], copyright: &str) -> Vec<u8> {
    let copyright_path = format!("./usr/share/doc/{package}/copyright");
    let mut files: Vec<(&str, &[u8])> = vec![("./usr/share/doc/README", b"read me")];
    files.extend(fonts);
    files.push((&copyright_path, copyright.as_bytes()));
    let data = xz(&tar(&files));
    ar(&[
        ("debian-binary", b"2.0\n"),
        (
            "control.tar.xz",
            &xz(&tar(&[("./control", b"Package: x\n")])),
        ),
        ("data.tar.xz", &data),
    ])
}

/// A machine-readable copyright file whose fonts have the full OFL in a standalone
/// paragraph, and whose packaging is under GPL-2+.
fn dep5(notice: &str) -> String {
    let ofl: String = include_str!("ofl-1.1.txt")
        .lines()
        .map(|line| {
            if line.is_empty() {
                " .\n".to_owned()
            } else {
                format!(" {line}\n")
            }
        })
        .collect();
    format!(
        "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n\
         Upstream-Name: test\n\n\
         Files: *\nCopyright: {notice}\nLicense: OFL-1.1\n\n\
         Files: debian/*\nCopyright: 2026 Maintainer\nLicense: GPL-2+\n\n\
         License: OFL-1.1\n{ofl}"
    )
}

struct DebianPackages {
    packages_xz: Vec<u8>,
    fonts: BTreeMap<&'static str, Vec<u8>>,
}

fn stanza(package: &str, section: &str, bytes: &[u8]) -> String {
    let first = package.chars().next().unwrap();
    format!(
        "Package: {package}\nVersion: 1.0-1\nSection: {section}\nDescription: test\n multi-line\n\
         Filename: pool/main/{first}/{package}/{package}_1.0-1_all.deb\nSize: {}\nSHA256: {}\n",
        bytes.len(),
        sha256(bytes)
    )
}

fn pool(package: &str) -> String {
    let first = package.chars().next().unwrap();
    format!("pool/main/{first}/{package}/{package}_1.0-1_all.deb")
}

/// Debian `stable` with font packages served by the mirror, by Snapshot only, by
/// Snapshot after the mirror keeps answering 503, by neither, and one under GPL.
fn serve_debian(server: &Server) -> DebianPackages {
    let names = [
        "fonts-ok",
        "fonts-moved",
        "fonts-busy",
        "fonts-gone",
        "fonts-gpl",
    ];
    let fonts: BTreeMap<&str, Vec<u8>> = names
        .iter()
        .map(|name| (*name, font(name, "Regular")))
        .collect();
    let debs: BTreeMap<&str, Vec<u8>> = names
        .iter()
        .map(|name| {
            let path = format!("./usr/share/fonts/truetype/{name}/{name}.ttf");
            let copyright = if *name == "fonts-gpl" {
                "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n\n\
                 Files: *\nCopyright: 2026 GPL Foundry\nLicense: GPL-2+\n On Debian systems, see /usr/share/common-licenses/GPL-2.\n"
                    .to_owned()
            } else {
                dep5(&format!("2026 {name} authors"))
            };
            (*name, deb(name, &[(&path, &fonts[name])], &copyright))
        })
        .collect();
    let mut packages: String = names
        .iter()
        .map(|name| stanza(name, "fonts", &debs[name]) + "\n")
        .collect();
    packages.push_str(&stanza("libfoo", "libs", b"not fetched"));
    let packages_xz = xz(packages.as_bytes());
    let release = format!(
        "Origin: Debian\nSuite: stable\nDate: Sat, 21 Nov 2026 09:15:44 UTC\nSHA256:\n \
         {} {} main/binary-all/Packages.xz\n 0000000000000000000000000000000000000000000000000000000000000000 1 main/binary-all/Packages\n",
        sha256(&packages_xz),
        packages_xz.len()
    );
    server.serve(
        &format!("{MIRROR}/dists/stable/Release"),
        Reply::Body(release.into_bytes()),
    );
    server.serve(
        &format!("{MIRROR}/dists/stable/main/binary-all/Packages.xz"),
        Reply::Body(packages_xz.clone()),
    );
    server.serve(
        "https://snapshot.debian.org/mr/timestamp/",
        body(&json!({"result": {"debian": ["20261120T000000Z", "20261122T000000Z", "20261121T120000Z"], "debian-ports": ["20261121T100000Z"]}})),
    );
    for name in ["fonts-ok", "fonts-gpl"] {
        server.serve(
            &format!("{MIRROR}/{}", pool(name)),
            Reply::Body(debs[name].clone()),
        );
    }
    server.serve(
        &format!("{MIRROR}/{}", pool("fonts-busy")),
        Reply::Status(503),
    );
    for name in ["fonts-moved", "fonts-busy"] {
        server.serve(
            &format!("{SNAPSHOT}/{}", pool(name)),
            Reply::Body(debs[name].clone()),
        );
    }
    DebianPackages { packages_xz, fonts }
}

fn live(
    server: &Server,
    publishers: &[Publisher],
    fixed: &[Fixed<'_>],
    output: &Path,
) -> Result<Snapshot> {
    let publishers: Vec<(Publisher, Option<&str>)> =
        publishers.iter().map(|p| (*p, None)).collect();
    server.sync_source(
        Source::Live {
            publishers: &publishers,
            fixed,
        },
        "all-1",
        output,
    )
}

#[test]
fn adr0017_i1_i2_a1_a2_reads_every_page_release_asset_and_tree() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let league = League::serve(&server);
    let output = dir.path().join("league.zip");
    let snapshot = live(&server, &[Publisher::TheLeague], &[], &output).unwrap();

    // I1: both pages are read, twice, and each entry is recorded once.
    assert_eq!(server.requested(&page(LEAGUE, 1)), 2);
    assert_eq!(server.requested(&page(LEAGUE, 2)), 2);
    assert_eq!(server.requested(TYPE_V1), 1);
    let upstream = upstream(&output);
    let records = upstream["publishers"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["publisher"], "theleague");
    assert_eq!(records[0]["revision"], Value::Null);
    let responses = decoded_responses(&upstream, "theleague");
    assert_eq!(responses[0].0, page(LEAGUE, 1));
    assert_eq!(responses[1].0, page(LEAGUE, 2));
    // Two repository pages, 101 release lists, and the ref, tag and tree of two trees.
    assert_eq!(responses.len(), 2 + 101 + 3 + 2);
    let entries = entries(&upstream, "theleague");
    let mut expected: BTreeSet<String> = (0..96)
        .map(|n| format!("repo:theleagueof/filler-{n:02}"))
        .collect();
    expected.extend(
        [
            "asset:10",
            "asset:20",
            "asset:30",
            "tree:theleagueof/tree@v1",
            "release:theleagueof/bare@v0",
            "repo:theleagueof/drafts",
        ]
        .map(str::to_owned),
    );
    assert_eq!(entries.keys().cloned().collect::<BTreeSet<_>>(), expected);
    for id in ["asset:10", "asset:20", "tree:theleagueof/tree@v1"] {
        assert_eq!(entries[id]["exclusion"], Value::Null, "{id}");
    }
    assert_eq!(
        entries["asset:10"]["metadata"]["asset"]["download_count"],
        7
    );
    assert_eq!(
        files(entries["asset:10"]),
        [(None, TYPE_V1.to_owned(), sha256(&league.v1))]
    );
    // A ZIP without fonts is recorded and excluded; so are entries fetched for nothing.
    assert_eq!(files(entries["asset:30"]).len(), 1);
    assert!(
        entries["asset:30"]["exclusion"]
            .as_str()
            .unwrap()
            .contains("No TTF")
    );
    for id in ["release:theleagueof/bare@v0", "repo:theleagueof/drafts"] {
        assert_eq!(entries[id]["files"], json!([]), "{id}");
        assert!(entries[id]["exclusion"].is_string(), "{id}");
    }
    let raw = format!("https://raw.githubusercontent.com/theleagueof/tree/{COMMIT}");
    let tree = entries["tree:theleagueof/tree@v1"];
    assert_eq!(tree["metadata"]["commit"], COMMIT);
    assert_eq!(
        files(tree),
        [
            (
                Some("OFL.txt".to_owned()),
                format!("{raw}/OFL.txt"),
                sha256(&league.tree_license)
            ),
            (
                Some("fonts/ttf/Tree Regular.ttf".to_owned()),
                format!("{raw}/fonts/ttf/Tree%20Regular.ttf"),
                sha256(&league.tree_font)
            ),
        ]
    );
    assert_eq!(
        upstream["report"],
        json!({"included_fonts": 4, "excluded_entries": 99})
    );

    // I2, A2: each version keeps its own license document, and is used offline.
    let fonts = list_from("all-1", &output, &snapshot.sha256).unwrap();
    assert_eq!(fonts.len(), 4);
    let state = dir.path().join("state");
    install(&state, "all-1", &output, &snapshot.sha256).unwrap();
    let library = Library::open(&state).unwrap();
    let catalog = Catalog::open(&state).unwrap();
    for font in library.search(Some("Type"), Some(Origin::Catalog)).unwrap() {
        let (license, url, archive) = match font.version.as_deref() {
            Some("1.0") => (&league.v1_license, TYPE_V1, &league.v1),
            Some("2.0") => (&league.v2_license, TYPE_V2, &league.v2),
            other => panic!("{other:?}"),
        };
        assert_eq!(font.source.as_deref(), Some("theleague"));
        assert_eq!(font.license_kind, Some(LicenseKind::Ofl11));
        assert_eq!(&catalog.bytes(&font.licenses[0].path).unwrap(), license);
        let provenance = catalog.provenance(&font.path).unwrap();
        assert_eq!(provenance.url, url);
        assert_eq!(provenance.archive_sha256, sha256(archive));
        assert_eq!(library.fetch(&font.id).unwrap().id, font.id);
    }
    let tree_font = library.search(Some("Tree"), Some(Origin::Catalog)).unwrap();
    assert_eq!(tree_font.len(), 1);
    assert_eq!(catalog.bytes(&tree_font[0].path).unwrap(), league.tree_font);
    assert_eq!(
        catalog.bytes(&tree_font[0].licenses[0].path).unwrap(),
        league.tree_license
    );
    assert_eq!(
        catalog.provenance(&tree_font[0].path).unwrap().release,
        "v1"
    );
}

#[test]
fn adr0017_i3_a_list_that_differs_between_enumerations_creates_no_output() {
    let dir = tempfile::tempdir().unwrap();
    // The same count, but an asset of another size on the second read.
    let server = Server::start();
    let league = League::serve(&server);
    let first = json!([release(
        "1.0",
        false,
        vec![asset(10, "Type-1.0.zip", &league.v1, TYPE_V1)]
    )]);
    let second = json!([release(
        "1.0",
        false,
        vec![asset(10, "Type-1.0.zip", b"other", TYPE_V1)]
    )]);
    server.serve(
        &releases("type"),
        Reply::Sequence(vec![body(&first), body(&second)]),
    );
    let output = dir.path().join("changed.zip");
    let error = live(&server, &[Publisher::TheLeague], &[], &output).unwrap_err();
    assert!(error.message.contains("differed"), "{error:?}");
    assert!(!output.exists());
    assert_eq!(server.requested(TYPE_V1), 0);

    // A repository listed on both pages.
    let server = Server::start();
    League::serve(&server);
    server.serve(&page(LEAGUE, 2), body(&json!([{"name": "type"}])));
    let error = live(&server, &[Publisher::TheLeague], &[], &output).unwrap_err();
    assert!(error.message.contains("twice"), "{error:?}");
    assert!(!output.exists());

    // The next page cannot be fetched.
    let server = Server::start();
    League::serve(&server);
    server.serve(&page(LEAGUE, 2), Reply::Status(403));
    assert!(live(&server, &[Publisher::TheLeague], &[], &output).is_err());
    assert!(!output.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn adr0017_i1_i3_i4_reads_the_font_library_catalogue_before_any_zip() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let shared = font("Shared", "Regular");
    let library = Library3::serve(&server, &shared);
    let output = dir.path().join("library.zip");
    live(&server, &[Publisher::FontLibrary], &[], &output).unwrap();
    let upstream = upstream(&output);
    let entries = entries(&upstream, "fontlibrary");
    assert_eq!(
        entries.keys().map(String::as_str).collect::<Vec<_>>(),
        ["alpha@a1b2c3", "freeware@f00", "nodist@"]
    );
    assert_eq!(entries["alpha@a1b2c3"]["exclusion"], Value::Null);
    assert_eq!(
        files(entries["alpha@a1b2c3"]),
        [(None, library.alpha_url.clone(), sha256(&library.alpha))]
    );
    // I4: a license that is none of the table excludes the whole distribution.
    let freeware = entries["freeware@f00"]["exclusion"].as_str().unwrap();
    assert!(freeware.contains("LICENSE.txt"), "{freeware}");
    assert_eq!(files(entries["freeware@f00"]).len(), 1);
    assert_eq!(entries["nodist@"]["files"], json!([]));
    assert_eq!(
        upstream["report"],
        json!({"included_fonts": 2, "excluded_entries": 2})
    );
    let responses = decoded_responses(&upstream, "fontlibrary");
    assert_eq!(
        responses
            .iter()
            .map(|(url, _)| url.as_str())
            .collect::<Vec<_>>(),
        [
            catalogue_url(1),
            catalogue_url(2),
            format!("{FONT_LIBRARY}/api/catalogue/alpha"),
            format!("{FONT_LIBRARY}/api/catalogue/freeware"),
            format!("{FONT_LIBRARY}/api/catalogue/nodist"),
        ]
    );

    // I3: the total changes between pages, a project is missing, or a page is listed
    // twice; each fails before any ZIP is fetched.
    let cases: [(&str, Reply, Reply); 3] = [
        (
            "total",
            catalogue(1, 3, &["alpha", "freeware"]),
            catalogue(2, 4, &["nodist"]),
        ),
        (
            "missing",
            catalogue(1, 3, &["alpha", "freeware"]),
            catalogue(2, 3, &[]),
        ),
        (
            "duplicate",
            catalogue(1, 3, &["alpha", "freeware"]),
            catalogue(2, 3, &["alpha"]),
        ),
    ];
    for (case, first, second) in cases {
        let server = Server::start();
        Library3::serve(&server, &shared);
        server.serve(&catalogue_url(1), first);
        server.serve(&catalogue_url(2), second);
        let output = dir.path().join(format!("{case}.zip"));
        assert!(
            live(&server, &[Publisher::FontLibrary], &[], &output).is_err(),
            "{case}"
        );
        assert!(!output.exists(), "{case}");
        assert_eq!(server.requested(&library.alpha_url), 0, "{case}");
    }

    // I3: a commit hash differs between the two enumerations.
    let server = Server::start();
    Library3::serve(&server, &shared);
    server.serve(
        &format!("{FONT_LIBRARY}/api/catalogue/alpha"),
        Reply::Sequence(vec![
            body(&project("alpha", Some(ALPHA_HASH))),
            body(&project("alpha", Some("ffff"))),
        ]),
    );
    let output = dir.path().join("hash.zip");
    let error = live(&server, &[Publisher::FontLibrary], &[], &output).unwrap_err();
    assert!(error.message.contains("differed"), "{error:?}");
    assert!(!output.exists());
}

#[test]
fn adr0017_i1_i3_reads_fontsource_families_packages_and_strong_etags() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let content = serve_fontsource(&server);
    let output = dir.path().join("fontsource.zip");
    live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
    let upstream = upstream(&output);
    let entries = entries(&upstream, "fontsource");
    assert_eq!(entries["content"]["exclusion"], Value::Null);
    assert_eq!(entries["content"]["metadata"]["etag"], "\"etag-content\"");
    assert_eq!(
        entries["content"]["metadata"]["packages"],
        json!({"static": "5.2.1"})
    );
    assert_eq!(
        files(entries["content"]),
        [(
            None,
            format!("{FONTSOURCE}/download/content"),
            sha256(&content)
        )]
    );
    assert!(
        entries["weak"]["exclusion"]
            .as_str()
            .unwrap()
            .contains("ETag")
    );
    assert_eq!(entries["weak"]["files"], json!([]));
    assert_eq!(server.requested(&format!("{FONTSOURCE}/download/weak")), 2);
    let state = dir.path().join("state");
    let snapshot_sha = sha256(&fs::read(&output).unwrap());
    install(&state, "all-1", &output, &snapshot_sha).unwrap();
    let fonts = Catalog::open(&state).unwrap().fonts().to_vec();
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0].version.as_deref(), Some("5.2.1"));
    assert_eq!(fonts[0].source.as_deref(), Some("fontsource"));
}

/// The families of `serve_fontsource` and three families listed in only one list:
/// `trickster` only in `/v1/fonts`, `alpha` (without a valid version) and `dune` only
/// in `/v1/packages`.
const ONE_SIDED: [&str; 3] = ["alpha", "dune", "trickster"];

fn content_row() -> Value {
    json!({"id": "content", "family": "Content", "lastModified": "2026-12-01"})
}

fn weak_row() -> Value {
    json!({"id": "weak", "family": "Weak"})
}

fn trickster_row() -> Value {
    json!({"id": "trickster", "family": "Trickster"})
}

fn both_packages() -> serde_json::Map<String, Value> {
    serde_json::Map::from_iter([
        ("content".to_owned(), json!({"static": "5.2.1"})),
        (
            "weak".to_owned(),
            json!({"static": "5.0.0", "variable": "5.0.1"}),
        ),
    ])
}

fn packages_with(extra: &[(&str, Value)]) -> Value {
    let mut packages = both_packages();
    packages.extend(
        extra
            .iter()
            .map(|(id, value)| ((*id).to_owned(), value.clone())),
    );
    Value::Object(packages)
}

fn serve_one_sided_fontsource(server: &Server) {
    serve_fontsource(server);
    server.serve(
        &format!("{FONTSOURCE}/fonts"),
        body(&json!([trickster_row(), content_row(), weak_row()])),
    );
    server.serve(
        &format!("{FONTSOURCE}/packages"),
        body(&packages_with(&[
            ("dune", json!({"static": "1.0.0"})),
            ("alpha", json!({"static": ""})),
        ])),
    );
}

fn fontsource_ids(upstream: &Value) -> Vec<&str> {
    upstream["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["publisher"] == "fontsource")
        .map(|entry| entry["id"].as_str().unwrap())
        .collect()
}

#[test]
fn adr0044_i1_i2_i3_i4_i7_skips_families_listed_in_only_one_list() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    serve_fontsource(&server);
    let equal = dir.path().join("equal.zip");
    live(&server, &[Publisher::Fontsource], &[], &equal).unwrap();
    let baseline = upstream(&equal);
    let baseline = entries(&baseline, "fontsource");

    // I1: the lists differ, and the sync succeeds.
    let server = Server::start();
    serve_one_sided_fontsource(&server);
    let output = dir.path().join("one-sided.zip");
    live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
    assert_eq!(server.requested(&format!("{FONTSOURCE}/fonts")), 2);
    assert_eq!(server.requested(&format!("{FONTSOURCE}/packages")), 2);
    let recorded = upstream(&output);
    // I7: the entries follow the union of the IDs in ascending order.
    assert_eq!(
        fontsource_ids(&recorded),
        ["alpha", "content", "dune", "trickster", "weak"]
    );
    let found = entries(&recorded, "fontsource");
    // I2: one entry per one-sided ID, as the table of ADR 0044 says.
    assert_eq!(
        *found["trickster"],
        json!({
            "publisher": "fontsource",
            "id": "trickster",
            "metadata": {"font": trickster_row(), "packages": null, "etag": null},
            "files": [],
            "exclusion": "not listed in /v1/packages",
        })
    );
    for (id, packages) in [
        ("alpha", json!({"static": ""})),
        ("dune", json!({"static": "1.0.0"})),
    ] {
        assert_eq!(
            *found[id],
            json!({
                "publisher": "fontsource",
                "id": id,
                "metadata": {"font": null, "packages": packages, "etag": null},
                "files": [],
                "exclusion": "not listed in /v1/fonts",
            }),
            "{id}"
        );
    }
    // I3: no download request for a one-sided ID.
    for id in ONE_SIDED {
        assert_eq!(
            server.requested(&format!("{FONTSOURCE}/download/{id}")),
            0,
            "{id}"
        );
    }
    // I4: the entries of the IDs in both lists equal those of equal lists.
    for id in ["content", "weak"] {
        assert_eq!(found[id], baseline[id], "{id}");
    }

    // Another publisher includes fonts while /v1/fonts is empty.
    let server = Server::start();
    Library3::serve(&server, &font("Shared", "Regular"));
    server.serve(&format!("{FONTSOURCE}/fonts"), body(&json!([])));
    server.serve(
        &format!("{FONTSOURCE}/packages"),
        body(&json!({"dune": {"static": "1.0.0"}})),
    );
    let output = dir.path().join("other.zip");
    live(
        &server,
        &[Publisher::FontLibrary, Publisher::Fontsource],
        &[],
        &output,
    )
    .unwrap();
    let recorded = upstream(&output);
    assert_eq!(fontsource_ids(&recorded), ["dune"]);
    let found = entries(&recorded, "fontsource");
    assert_eq!(found["dune"]["exclusion"], "not listed in /v1/fonts");
    assert_eq!(found["dune"]["files"], json!([]));
    assert_eq!(server.requested(&format!("{FONTSOURCE}/download/dune")), 0);
    assert!(recorded["report"]["included_fonts"].as_u64().unwrap() > 0);
}

#[test]
fn adr0044_i3_i8_one_sided_families_alone_include_no_fonts() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        (
            "fonts-empty",
            json!([]),
            json!({"dune": {"static": "1.0.0"}}),
        ),
        ("packages-empty", json!([trickster_row()]), json!({})),
        ("both-empty", json!([]), json!({})),
    ];
    for (case, fonts, packages) in cases {
        let server = Server::start();
        server.serve(&format!("{FONTSOURCE}/fonts"), body(&fonts));
        server.serve(&format!("{FONTSOURCE}/packages"), body(&packages));
        let output = dir.path().join(format!("{case}.zip"));
        let error = live(&server, &[Publisher::Fontsource], &[], &output).unwrap_err();
        assert!(
            error
                .message
                .contains("No fonts could be included in the catalog"),
            "{case}: {error:?}"
        );
        assert!(!output.exists(), "{case}");
        for id in ONE_SIDED {
            assert_eq!(
                server.requested(&format!("{FONTSOURCE}/download/{id}")),
                0,
                "{case}: {id}"
            );
        }
    }
}

#[test]
fn adr0044_i6_an_id_only_in_the_package_list_must_be_valid() {
    let dir = tempfile::tempdir().unwrap();
    for (case, id) in [("space", "Bad ID"), ("lead", "-dune")] {
        let server = Server::start();
        serve_fontsource(&server);
        server.serve(
            &format!("{FONTSOURCE}/packages"),
            body(&packages_with(&[(id, json!({"static": "1.0.0"}))])),
        );
        let output = dir.path().join(format!("{case}.zip"));
        let error = live(&server, &[Publisher::Fontsource], &[], &output).unwrap_err();
        assert!(
            error.message.contains("no valid family ID"),
            "{case}: {error:?}"
        );
        assert!(!output.exists(), "{case}");
    }
}

const CHANGED: &str = "changed between two enumerations";
const ETAG_CHANGED: &str = "The ETag changed after the list was read";

fn fontsource_download(id: &str) -> String {
    format!("{FONTSOURCE}/download/{id}")
}

fn extra_row(id: &str) -> Value {
    json!({"id": id, "family": id})
}

/// `serve_fontsource` and, for each of `ids`, a family in both lists, with the version
/// `1.0.0` and a ZIP of one font under the strong ETag `"etag-<id>"`. Returns the ZIPs.
fn serve_fontsource_with(server: &Server, ids: &[&str]) -> BTreeMap<String, Vec<u8>> {
    serve_fontsource(server);
    let rows: Vec<Value> = [content_row(), weak_row()]
        .into_iter()
        .chain(ids.iter().map(|id| extra_row(id)))
        .collect();
    server.serve(&format!("{FONTSOURCE}/fonts"), body(&json!(rows)));
    let packages: Vec<(&str, Value)> = ids
        .iter()
        .map(|id| (*id, json!({"static": "1.0.0"})))
        .collect();
    server.serve(
        &format!("{FONTSOURCE}/packages"),
        body(&packages_with(&packages)),
    );
    ids.iter()
        .map(|id| {
            let bytes = zip(&[
                (
                    &format!("{id}/OFL.txt"),
                    &ofl(&format!("2026 {id} Authors")),
                ),
                (&format!("{id}/{id}-Regular.ttf"), &font(id, "Regular")),
            ]);
            server.serve(
                &fontsource_download(id),
                Reply::Tagged(bytes.clone(), format!("\"etag-{id}\"")),
            );
            ((*id).to_owned(), bytes)
        })
        .collect()
}

/// The entry of a family skipped because its value changed between two enumerations.
fn changed_entry(id: &str, metadata: Value) -> Value {
    json!({
        "publisher": "fontsource",
        "id": id,
        "metadata": metadata,
        "files": [],
        "exclusion": CHANGED,
    })
}

#[test]
fn adr0048_i1_i2_i3_i4_skips_only_the_family_that_changes_between_two_enumerations() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    serve_fontsource_with(&server, &["extra"]);
    let equal = dir.path().join("equal.zip");
    live(&server, &[Publisher::Fontsource], &[], &equal).unwrap();
    let baseline = upstream(&equal);
    let baseline = entries(&baseline, "fontsource");
    assert_eq!(baseline["content"]["exclusion"], Value::Null);
    assert_eq!(baseline["extra"]["exclusion"], Value::Null);

    let content = serve_fontsource(&Server::start());
    let packages = |version: &str| {
        let mut packages = both_packages();
        packages.insert("content".into(), json!({"static": version}));
        packages.insert("extra".into(), json!({"static": "1.0.0"}));
        body(&Value::Object(packages))
    };
    let cases: [(&str, &str, Reply, Option<Reply>); 3] = [
        (
            "etag",
            "\"one\"",
            Reply::Sequence(vec![
                Reply::Tagged(content.clone(), "\"one\"".into()),
                Reply::Tagged(content.clone(), "\"two\"".into()),
            ]),
            None,
        ),
        (
            "version",
            "\"etag-content\"",
            Reply::Tagged(content.clone(), "\"etag-content\"".into()),
            Some(Reply::Sequence(vec![packages("5.2.1"), packages("5.2.2")])),
        ),
        (
            "404",
            "\"etag-content\"",
            Reply::Sequence(vec![
                Reply::Tagged(content.clone(), "\"etag-content\"".into()),
                Reply::Status(404),
            ]),
            None,
        ),
    ];
    for (case, etag, download, packages) in cases {
        let server = Server::start();
        serve_fontsource_with(&server, &["extra"]);
        server.serve(&fontsource_download("content"), download);
        if let Some(packages) = packages {
            server.serve(&format!("{FONTSOURCE}/packages"), packages);
        }
        let output = dir.path().join(format!("{case}.zip"));
        // I1: the sync succeeds.
        live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
        let recorded = upstream(&output);
        let found = entries(&recorded, "fontsource");
        // I3: the family is skipped with the metadata of the first enumeration.
        assert_eq!(
            *found["content"],
            changed_entry(
                "content",
                json!({"font": content_row(), "packages": {"static": "5.2.1"}, "etag": etag}),
            ),
            "{case}"
        );
        // I4: the two HEAD requests only; no GET.
        assert_eq!(
            server.requested(&fontsource_download("content")),
            2,
            "{case}"
        );
        // I2: the other entries equal those of equal enumerations.
        for id in ["extra", "weak"] {
            assert_eq!(found[id], baseline[id], "{case}: {id}");
        }
    }
}

#[test]
fn adr0048_i1_i3_i4_a_family_skipped_for_another_reason_that_changes_is_skipped_as_changed() {
    let dir = tempfile::tempdir().unwrap();
    let content = serve_fontsource(&Server::start());
    // The HEAD of `weak` answers HTTP 404 or a weak ETag, then a strong ETag.
    for (case, first) in [
        ("404", Reply::Status(404)),
        (
            "weak",
            Reply::Tagged(content.clone(), "W/\"etag-weak\"".into()),
        ),
    ] {
        let server = Server::start();
        serve_fontsource(&server);
        server.serve(
            &fontsource_download("weak"),
            Reply::Sequence(vec![
                first,
                Reply::Tagged(content.clone(), "\"etag-weak\"".into()),
            ]),
        );
        let output = dir.path().join(format!("{case}.zip"));
        live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
        let recorded = upstream(&output);
        let found = entries(&recorded, "fontsource");
        assert_eq!(
            *found["weak"],
            changed_entry(
                "weak",
                json!({
                    "font": weak_row(),
                    "packages": {"static": "5.0.0", "variable": "5.0.1"},
                    "etag": null,
                }),
            ),
            "{case}"
        );
        assert_eq!(found["content"]["exclusion"], Value::Null, "{case}");
        assert_eq!(server.requested(&fontsource_download("weak")), 2, "{case}");
    }
}

#[test]
fn adr0048_i1_i3_one_sided_families_that_change_between_two_reads_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let with_trickster = json!([content_row(), trickster_row(), weak_row()]);
    let without = json!([content_row(), weak_row()]);
    let packages = Value::Object(both_packages());
    let trickster_package = packages_with(&[("trickster", json!({"static": "1.0.0"}))]);
    let trickster = json!({"font": trickster_row(), "packages": null, "etag": null});
    let cases = [
        // Only in /v1/fonts, then in both lists: one HEAD on the second read.
        (
            "both",
            [with_trickster.clone(), with_trickster.clone()],
            [packages.clone(), trickster_package.clone()],
            "trickster",
            trickster.clone(),
            1,
        ),
        // Only in /v1/fonts, then only in /v1/packages.
        (
            "direction",
            [with_trickster.clone(), without.clone()],
            [packages.clone(), trickster_package.clone()],
            "trickster",
            trickster,
            0,
        ),
        // Only in /v1/packages, with another value on the second read.
        (
            "value",
            [without.clone(), without.clone()],
            [
                packages_with(&[("dune", json!({"static": "1.0.0"}))]),
                packages_with(&[("dune", json!({"static": "1.0.1"}))]),
            ],
            "dune",
            json!({"font": null, "packages": {"static": "1.0.0"}, "etag": null}),
            0,
        ),
    ];
    for (case, fonts, packages, id, metadata, heads) in cases {
        let server = Server::start();
        let content = serve_fontsource(&server);
        server.serve(
            &fontsource_download("trickster"),
            Reply::Tagged(content, "\"etag-trickster\"".into()),
        );
        server.serve(
            &format!("{FONTSOURCE}/fonts"),
            Reply::Sequence(fonts.iter().map(body).collect()),
        );
        server.serve(
            &format!("{FONTSOURCE}/packages"),
            Reply::Sequence(packages.iter().map(body).collect()),
        );
        let output = dir.path().join(format!("{case}.zip"));
        live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
        let recorded = upstream(&output);
        let found = entries(&recorded, "fontsource");
        assert_eq!(*found[id], changed_entry(id, metadata), "{case}");
        assert_eq!(found["content"]["exclusion"], Value::Null, "{case}");
        assert_eq!(server.requested(&fontsource_download(id)), heads, "{case}");
    }
}

#[test]
fn adr0048_i3_i5_families_in_only_one_enumeration() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    serve_fontsource_with(&server, &["gone", "fresh"]);
    let rows = |extra: &str| json!([content_row(), extra_row(extra), weak_row()]);
    let packages = |extra: &str| packages_with(&[(extra, json!({"static": "1.0.0"}))]);
    server.serve(
        &format!("{FONTSOURCE}/fonts"),
        Reply::Sequence(vec![body(&rows("gone")), body(&rows("fresh"))]),
    );
    server.serve(
        &format!("{FONTSOURCE}/packages"),
        Reply::Sequence(vec![body(&packages("gone")), body(&packages("fresh"))]),
    );
    let output = dir.path().join("one-read.zip");
    live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
    let recorded = upstream(&output);
    // I5: no entry for an ID of the second enumeration only.
    assert_eq!(fontsource_ids(&recorded), ["content", "gone", "weak"]);
    // I3: an ID of the first enumeration only is skipped as changed.
    let found = entries(&recorded, "fontsource");
    assert_eq!(
        *found["gone"],
        changed_entry(
            "gone",
            json!({"font": extra_row("gone"), "packages": {"static": "1.0.0"}, "etag": "\"etag-gone\""}),
        )
    );
    assert_eq!(server.requested(&fontsource_download("gone")), 1);
    assert_eq!(server.requested(&fontsource_download("fresh")), 1);
}

#[test]
fn adr0048_i6_responses_are_those_of_the_first_enumeration() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    serve_fontsource(&server);
    let first = json!([content_row(), weak_row()]);
    // The family row is not compared, so the second body differs without a skip.
    let second = json!([content_row(), {"id": "weak", "family": "Weak 2"}]);
    let packages = Value::Object(both_packages());
    server.serve(
        &format!("{FONTSOURCE}/fonts"),
        Reply::Sequence(vec![body(&first), body(&second)]),
    );
    server.serve(&format!("{FONTSOURCE}/packages"), body(&packages));
    let output = dir.path().join("responses.zip");
    live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
    let recorded = upstream(&output);
    assert_eq!(
        decoded_responses(&recorded, "fontsource"),
        [
            (
                format!("{FONTSOURCE}/fonts"),
                serde_json::to_vec(&first).unwrap()
            ),
            (
                format!("{FONTSOURCE}/packages"),
                serde_json::to_vec(&packages).unwrap()
            ),
        ]
    );
}

#[test]
fn adr0048_i7_skips_a_family_whose_zip_etag_changed_after_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let content = serve_fontsource(&Server::start());
    let listed = || Reply::Tagged(content.clone(), "\"etag-content\"".into());
    for (case, fetched) in [
        ("other", Reply::Tagged(content.clone(), "\"later\"".into())),
        ("none", Reply::Body(content.clone())),
    ] {
        let server = Server::start();
        serve_fontsource_with(&server, &["extra"]);
        // Two HEAD requests, then the GET.
        server.serve(
            &fontsource_download("content"),
            Reply::Sequence(vec![listed(), listed(), fetched]),
        );
        let output = dir.path().join(format!("{case}.zip"));
        live(&server, &[Publisher::Fontsource], &[], &output).unwrap();
        let recorded = upstream(&output);
        let found = entries(&recorded, "fontsource");
        assert_eq!(
            *found["content"],
            json!({
                "publisher": "fontsource",
                "id": "content",
                "metadata": {
                    "font": content_row(),
                    "packages": {"static": "5.2.1"},
                    "etag": "\"etag-content\"",
                },
                "files": [{
                    "path": null,
                    "url": fontsource_download("content"),
                    "sha256": sha256(&content),
                }],
                "exclusion": ETAG_CHANGED,
            }),
            "{case}"
        );
        assert_eq!(found["extra"]["exclusion"], Value::Null, "{case}");
    }
}

#[test]
fn adr0048_i8_errors_in_the_second_enumeration_still_fail() {
    let dir = tempfile::tempdir().unwrap();
    let content = serve_fontsource(&Server::start());
    let fonts = json!([content_row(), weak_row()]);
    let invalid = json!([content_row(), weak_row(), {"id": "Bad ID"}]);
    let packages = Value::Object(both_packages());
    let unversioned = packages_with(&[("content", json!({"static": ""}))]);
    let cases: [(&str, &str, Reply); 3] = [
        (
            "id",
            "/fonts",
            Reply::Sequence(vec![body(&fonts), body(&invalid)]),
        ),
        (
            "version",
            "/packages",
            Reply::Sequence(vec![body(&packages), body(&unversioned)]),
        ),
        (
            "exhausted",
            "/download/content",
            Reply::Sequence(vec![
                Reply::Tagged(content.clone(), "\"etag-content\"".into()),
                Reply::Status(503),
            ]),
        ),
    ];
    for (case, path, reply) in cases {
        let server = Server::start();
        serve_fontsource(&server);
        server.serve(&format!("{FONTSOURCE}{path}"), reply);
        let output = dir.path().join(format!("{case}.zip"));
        assert!(
            live(&server, &[Publisher::Fontsource], &[], &output).is_err(),
            "{case}"
        );
        assert!(!output.exists(), "{case}");
    }
}

#[test]
fn adr0048_i3_i9_changed_families_alone_include_no_fonts() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let content = serve_fontsource(&server);
    server.serve(
        &fontsource_download("content"),
        Reply::Sequence(vec![
            Reply::Tagged(content.clone(), "\"one\"".into()),
            Reply::Tagged(content, "\"two\"".into()),
        ]),
    );
    let output = dir.path().join("none.zip");
    let error = live(&server, &[Publisher::Fontsource], &[], &output).unwrap_err();
    assert!(
        error
            .message
            .contains("No fonts could be included in the catalog"),
        "{error:?}"
    );
    assert!(!output.exists());
    assert_eq!(server.requested(&fontsource_download("content")), 2);
}

#[test]
fn adr0048_i10_adr0017_i7_an_inventory_copies_changed_skips_without_downloading() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let zips = serve_fontsource_with(&server, &["extra", "late"]);
    let content = serve_fontsource(&Server::start());
    // `content` changes between the enumerations; `late` changes its ETag afterwards.
    server.serve(
        &fontsource_download("content"),
        Reply::Sequence(vec![
            Reply::Tagged(content.clone(), "\"one\"".into()),
            Reply::Tagged(content, "\"two\"".into()),
        ]),
    );
    let late = || Reply::Tagged(zips["late"].clone(), "\"etag-late\"".into());
    server.serve(
        &fontsource_download("late"),
        Reply::Sequence(vec![
            late(),
            late(),
            Reply::Tagged(zips["late"].clone(), "\"later\"".into()),
        ]),
    );
    let first = dir.path().join("all-1.zip");
    live(&server, &[Publisher::Fontsource], &[], &first).unwrap();
    let old = upstream(&first);
    let found = entries(&old, "fontsource");
    assert_eq!(found["content"]["exclusion"], CHANGED);
    assert_eq!(found["late"]["exclusion"], ETAG_CHANGED);
    assert_eq!(files(found["late"]).len(), 1);
    assert_eq!(found["extra"]["exclusion"], Value::Null);
    let before = ["content", "late"].map(|id| server.requested(&fontsource_download(id)));

    let second = dir.path().join("all-2.zip");
    server
        .sync_source(Source::Inventory(&first), "all-2", &second)
        .unwrap();
    assert_eq!(old["entries"], upstream(&second)["entries"]);
    assert_eq!(
        ["content", "late"].map(|id| server.requested(&fontsource_download(id))),
        before
    );
}

#[test]
fn adr0048_i11_font_library_lists_that_differ_still_fail() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    Library3::serve(&server, &font("Shared", "Regular"));
    server.serve(
        &format!("{FONT_LIBRARY}/api/catalogue/alpha"),
        Reply::Sequence(vec![
            body(&project("alpha", Some(ALPHA_HASH))),
            body(&project("alpha", Some("ffff"))),
        ]),
    );
    let output = dir.path().join("library.zip");
    let error = live(&server, &[Publisher::FontLibrary], &[], &output).unwrap_err();
    assert!(error.message.contains("differed"), "{error:?}");
    assert!(!output.exists());
}

#[test]
fn adr0044_i3_adr0017_i7_an_inventory_copies_one_sided_skips_without_downloading() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    serve_one_sided_fontsource(&server);
    let first = dir.path().join("all-1.zip");
    live(&server, &[Publisher::Fontsource], &[], &first).unwrap();
    let second = dir.path().join("all-2.zip");
    server
        .sync_source(Source::Inventory(&first), "all-2", &second)
        .unwrap();
    let (old, new) = (upstream(&first), upstream(&second));
    assert_eq!(old["entries"], new["entries"]);
    assert!(fontsource_ids(&new).contains(&"trickster"));
    for id in ONE_SIDED {
        assert_eq!(
            server.requested(&format!("{FONTSOURCE}/download/{id}")),
            0,
            "{id}"
        );
    }
}

#[test]
fn adr0017_i1_i4_reads_google_fonts_families_by_license_directory() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    serve_google(&server);
    let output = dir.path().join("google.zip");
    live(&server, &[Publisher::GoogleFonts], &[], &output).unwrap();
    let upstream = upstream(&output);
    let record = &upstream["publishers"][0];
    assert_eq!(record["revision"], GOOGLE_COMMIT);
    let entries = entries(&upstream, "googlefonts");
    assert_eq!(
        entries.keys().map(String::as_str).collect::<Vec<_>>(),
        ["apache/roboto", "ofl/abeezee", "ofl/empty", "ufl/ubuntu"]
    );
    assert_eq!(entries["ofl/empty"]["files"], json!([]));
    assert!(entries["ofl/empty"]["exclusion"].is_string());
    let paths: Vec<Option<String>> = files(entries["ofl/abeezee"])
        .into_iter()
        .map(|f| f.0)
        .collect();
    assert_eq!(
        paths,
        [
            Some("ofl/abeezee/ABeeZee-Regular.ttf".into()),
            Some("ofl/abeezee/OFL.txt".into())
        ]
    );
    let snapshot_sha = sha256(&fs::read(&output).unwrap());
    let fonts = list_from("all-1", &output, &snapshot_sha).unwrap();
    let kinds: BTreeMap<&str, LicenseKind> = fonts
        .iter()
        .map(|font| (font.family.as_str(), font.license_kind.unwrap()))
        .collect();
    assert_eq!(
        kinds,
        BTreeMap::from([
            ("ABeeZee", LicenseKind::Ofl11),
            ("Roboto", LicenseKind::Apache20),
            ("Ubuntu", LicenseKind::Other),
        ])
    );
}

#[test]
fn adr0017_i1_i6_fetches_debian_packages_from_the_mirror_or_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let debian = serve_debian(&server);
    let output = dir.path().join("debian.zip");
    let snapshot = live(&server, &[Publisher::Debian], &[], &output).unwrap();
    let upstream = upstream(&output);
    assert_eq!(upstream["publishers"][0]["revision"], "20261121T091544Z");
    // I1: the binary Packages.xz response decodes to the bytes received.
    let responses = decoded_responses(&upstream, "debian");
    assert_eq!(
        responses[1].0,
        format!("{MIRROR}/dists/stable/main/binary-all/Packages.xz")
    );
    assert_eq!(responses[1].1, debian.packages_xz);
    assert_eq!(responses.len(), 3);

    let entries = entries(&upstream, "debian");
    assert_eq!(
        entries.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "fonts-busy_1.0-1",
            "fonts-gone_1.0-1",
            "fonts-gpl_1.0-1",
            "fonts-moved_1.0-1",
            "fonts-ok_1.0-1"
        ]
    );
    let url = |entry: &str| files(entries[entry])[0].1.clone();
    assert_eq!(
        url("fonts-ok_1.0-1"),
        format!("{MIRROR}/{}", pool("fonts-ok"))
    );
    assert_eq!(
        url("fonts-moved_1.0-1"),
        format!("{SNAPSHOT}/{}", pool("fonts-moved"))
    );
    assert_eq!(
        url("fonts-busy_1.0-1"),
        format!("{SNAPSHOT}/{}", pool("fonts-busy"))
    );
    // I6: the mirror is tried four times before Snapshot.
    assert_eq!(
        server.requested(&format!("{MIRROR}/{}", pool("fonts-busy"))),
        4
    );
    assert_eq!(entries["fonts-gone_1.0-1"]["files"], json!([]));
    assert!(
        entries["fonts-gone_1.0-1"]["exclusion"]
            .as_str()
            .unwrap()
            .contains("404")
    );
    assert!(
        entries["fonts-gpl_1.0-1"]["exclusion"]
            .as_str()
            .unwrap()
            .contains("GPL-2+")
    );
    assert_eq!(
        entries["fonts-ok_1.0-1"]["metadata"]["package"]["Description"],
        "test\nmulti-line"
    );
    assert_eq!(
        entries["fonts-ok_1.0-1"]["metadata"]["snapshot"],
        format!("{SNAPSHOT}/{}", pool("fonts-ok"))
    );

    // The public provenance is the Snapshot URL, wherever the package was fetched.
    let state = dir.path().join("state");
    install(&state, "all-1", &output, &snapshot.sha256).unwrap();
    let catalog = Catalog::open(&state).unwrap();
    assert_eq!(catalog.fonts().len(), 3);
    for font in catalog.fonts() {
        let name = font.family.as_str();
        assert_eq!(catalog.bytes(&font.path).unwrap(), debian.fonts[name]);
        let provenance = catalog.provenance(&font.path).unwrap();
        assert_eq!(provenance.url, format!("{SNAPSHOT}/{}", pool(name)));
        assert_eq!(
            provenance.member,
            format!("usr/share/fonts/truetype/{name}/{name}.ttf")
        );
        assert_eq!(font.license_kind, Some(LicenseKind::Ofl11));
        let document = catalog.provenance(&font.licenses[0].path).unwrap();
        assert_eq!(document.member, format!("usr/share/doc/{name}/copyright"));
    }

    // A package whose bytes differ from the Packages index fails the sync.
    let server = Server::start();
    serve_debian(&server);
    server.serve(
        &format!("{MIRROR}/{}", pool("fonts-ok")),
        Reply::Body(b"other".to_vec()),
    );
    let output = dir.path().join("mismatch.zip");
    let error = live(&server, &[Publisher::Debian], &[], &output).unwrap_err();
    assert_eq!(error.code, "hash_mismatch");
    assert!(!output.exists());
    // Snapshot fails otherwise than with 404 or 410.
    let server = Server::start();
    serve_debian(&server);
    server.serve(
        &format!("{SNAPSHOT}/{}", pool("fonts-moved")),
        Reply::Status(403),
    );
    let output = dir.path().join("snapshot.zip");
    assert!(live(&server, &[Publisher::Debian], &[], &output).is_err());
    assert!(!output.exists());
}

#[test]
fn adr0017_i1_same_font_from_two_publishers_is_two_assets() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let league = League::serve(&server);
    Library3::serve(&server, &league.shared);
    let output = dir.path().join("both.zip");
    let snapshot = live(
        &server,
        &[Publisher::TheLeague, Publisher::FontLibrary],
        &[],
        &output,
    )
    .unwrap();
    let fonts = list_from("all-1", &output, &snapshot.sha256).unwrap();
    let shared: Vec<&FontInfo> = fonts
        .iter()
        .filter(|font| font.family == "Shared")
        .collect();
    assert_eq!(shared.len(), 2);
    assert_ne!(shared[0].path, shared[1].path);
    assert_eq!(shared[0].sha256, shared[1].sha256);
    assert_eq!(
        shared
            .iter()
            .filter_map(|font| font.source.as_deref())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["fontlibrary", "theleague"])
    );
}

#[test]
fn adr0017_i1_i3_a_fixed_distribution_is_included_once() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let league = League::serve(&server);
    let digest = sha256(&league.v1);
    let pinned = Fixed {
        publisher: "theleague",
        name: "type",
        version: "1.0",
        url: TYPE_V1,
        sha256: &digest,
        license: "Type-1.0/OFL.md",
        license_kind: LicenseKind::Ofl11,
    };
    let output = dir.path().join("fixed.zip");
    let snapshot = live(&server, &[Publisher::TheLeague], &[pinned], &output).unwrap();
    let upstream = upstream(&output);
    let enumerated = entries(&upstream, "theleague");
    assert_eq!(
        enumerated["asset:10"]["exclusion"],
        "duplicate of fixed:type-1.0"
    );
    assert_eq!(
        files(enumerated["asset:10"]),
        [(None, TYPE_V1.to_owned(), digest.clone())]
    );
    assert_eq!(
        entries(&upstream, "fixed")["type-1.0"]["exclusion"],
        Value::Null
    );
    let fonts = list_from("all-1", &output, &snapshot.sha256).unwrap();
    let from_v1: Vec<&FontInfo> = fonts
        .iter()
        .filter(|font| font.version.as_deref() == Some("1.0"))
        .collect();
    assert_eq!(from_v1.len(), 2);

    // The same URL with another SHA-256 fails the sync.
    let server = Server::start();
    let league = League::serve(&server);
    server.serve(
        TYPE_V1,
        Reply::Sequence(vec![
            Reply::Body(league.v1.clone()),
            Reply::Body(league.v2.clone()),
        ]),
    );
    let output = dir.path().join("conflict.zip");
    let error = live(&server, &[Publisher::TheLeague], &[pinned], &output).unwrap_err();
    assert_eq!(error.code, "hash_mismatch", "{error:?}");
    assert!(!output.exists());
}

#[test]
fn adr0017_i6_retries_four_times_only_transient_failures() {
    let dir = tempfile::tempdir().unwrap();
    const ONE: &str = "https://software.sil.org/downloads/r/one/One-2.000.zip";
    let sil = [(Publisher::Sil, Some(REVISION))];
    let sync = |collection: &Collection, output: &Path| {
        collection.server.sync_source(
            Source::Live {
                publishers: &sil,
                fixed: &[],
            },
            "sil-1",
            output,
        )
    };
    // HTTP 503 every time: four attempts, then the sync fails.
    let collection = Collection::new(REVISION);
    collection.server.serve(ONE, Reply::Status(503));
    let output = dir.path().join("503.zip");
    assert!(sync(&collection, &output).is_err());
    assert_eq!(collection.server.requested(ONE), 4);
    assert!(!output.exists());
    // HTTP 403: one attempt.
    let collection = Collection::new(REVISION);
    collection.server.serve(ONE, Reply::Status(403));
    assert!(sync(&collection, &output).is_err());
    assert_eq!(collection.server.requested(ONE), 1);
    // A transfer cut off is fetched again from the start.
    let collection = Collection::new(REVISION);
    let whole = collection.one().to_vec();
    collection.server.serve(
        ONE,
        Reply::Sequence(vec![
            Reply::Cut(whole[..64].to_vec()),
            Reply::Status(502),
            Reply::Body(whole.clone()),
        ]),
    );
    let output = dir.path().join("cut.zip");
    sync(&collection, &output).unwrap();
    assert_eq!(collection.server.requested(ONE), 3);
    let recorded = upstream(&output);
    let recorded = entries(&recorded, "sil");
    assert_eq!(
        files(recorded["one"])[0],
        (None, ONE.to_owned(), sha256(&whole))
    );
    // A local write that fails is not retried.
    let collection = Collection::new(REVISION);
    let settings = Settings {
        delays: [std::time::Duration::ZERO; 3],
        temp_dir: Some(dir.path().join("missing")),
    };
    let output = dir.path().join("write.zip");
    let error = collection
        .server
        .sync_settings(
            Source::Live {
                publishers: &sil,
                fixed: &[],
            },
            "sil-1",
            &output,
            &settings,
        )
        .unwrap_err();
    assert_eq!(error.code, "io", "{error:?}");
    // The first distribution in URL order is requested once, and no other.
    let first = "https://software.sil.org/downloads/r/absent/Absent-1.000.zip";
    assert_eq!(collection.server.requested(first), 1);
    assert_eq!(collection.server.requested(ONE), 0);
    assert!(!output.exists());
}

/// Every publisher of ADR 0017, SIL and one fixed distribution, served together.
struct Everything {
    collection: Collection,
    league: League,
}

impl Everything {
    fn serve() -> Self {
        let collection = Collection::new(REVISION);
        let server = &collection.server;
        let league = League::serve(server);
        Library3::serve(server, &league.shared);
        serve_fontsource(server);
        serve_google(server);
        serve_debian(server);
        Self { collection, league }
    }

    fn server(&self) -> &Server {
        &self.collection.server
    }

    fn sync(&self, output: &Path) -> Result<Snapshot> {
        let digest = sha256(&self.league.v2);
        let pinned = [Fixed {
            publisher: "theleague",
            name: "type",
            version: "2.0",
            url: TYPE_V2,
            sha256: &digest,
            license: "Type-2.0/OFL.txt",
            license_kind: LicenseKind::Ofl11,
        }];
        let publishers: Vec<(Publisher, Option<&str>)> = Publisher::ALL
            .iter()
            .map(|publisher| {
                (
                    *publisher,
                    (*publisher == Publisher::Sil).then_some(REVISION),
                )
            })
            .filter(|(publisher, _)| *publisher != Publisher::Adobe)
            .collect();
        self.server().sync_source(
            Source::Live {
                publishers: &publishers,
                fixed: &pinned,
            },
            "all-1",
            output,
        )
    }

    fn inventory(&self, inventory: &Path, output: &Path) -> Result<Snapshot> {
        self.server()
            .sync_source(Source::Inventory(inventory), "all-2", output)
    }
}

fn list_urls() -> Vec<String> {
    let mut urls = vec![
        page(LEAGUE, 1),
        page(LEAGUE, 2),
        catalogue_url(1),
        format!("{FONT_LIBRARY}/api/catalogue/alpha"),
        format!("{FONTSOURCE}/fonts"),
        format!("{FONTSOURCE}/packages"),
        "https://api.github.com/repos/google/fonts".into(),
        format!("{MIRROR}/dists/stable/Release"),
        "https://snapshot.debian.org/mr/timestamp/".into(),
        super::sync_tests::list_url(REVISION),
    ];
    urls.push(releases("type"));
    urls
}

#[test]
fn adr0017_i5_i7_an_inventory_reproduces_publishers_and_entries_without_lists() {
    let dir = tempfile::tempdir().unwrap();
    let everything = Everything::serve();
    let first = dir.path().join("all-1.zip");
    everything.sync(&first).unwrap();
    let before: Vec<usize> = list_urls()
        .iter()
        .map(|url| everything.server().requested(url))
        .collect();
    assert!(before.iter().all(|count| *count > 0), "{before:?}");

    let second = dir.path().join("all-2.zip");
    let snapshot = everything.inventory(&first, &second).unwrap();
    // I5: no list is read again.
    let after: Vec<usize> = list_urls()
        .iter()
        .map(|url| everything.server().requested(url))
        .collect();
    assert_eq!(before, after);
    // I7: the publishers and entries are equal as JSON values.
    let (old, new) = (upstream(&first), upstream(&second));
    assert_eq!(old["publishers"], new["publishers"]);
    assert_eq!(old["entries"], new["entries"]);
    assert_eq!(old["report"], new["report"]);
    // Debian packages are fetched again from the recorded URL, without the mirror.
    assert_eq!(
        everything
            .server()
            .requested(&format!("{MIRROR}/{}", pool("fonts-busy"))),
        4
    );
    let fonts = list_from("all-2", &second, &snapshot.sha256).unwrap();
    assert_eq!(
        fonts.len() as u64,
        new["report"]["included_fonts"].as_u64().unwrap()
    );
}

#[test]
fn adr0017_i7_an_inventory_that_cannot_be_reproduced_creates_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let everything = Everything::serve();
    let first = dir.path().join("all-1.zip");
    everything.sync(&first).unwrap();

    // Another SHA-256, then HTTP 404, at a recorded URL.
    for (case, reply) in [
        ("sha256", Reply::Body(everything.league.v2.clone())),
        ("404", Reply::Status(404)),
    ] {
        everything.server().serve(TYPE_V1, reply);
        let output = dir.path().join(format!("{case}.zip"));
        assert!(everything.inventory(&first, &output).is_err(), "{case}");
        assert!(!output.exists(), "{case}");
    }
    everything
        .server()
        .serve(TYPE_V1, Reply::Body(everything.league.v1.clone()));

    // An included entry whose distribution, fetched again, has no known license.
    let url = "https://fontlibrary.org/assets/downloads/changed/c0/changed.zip";
    let changed = zip(&[
        (
            "LICENSE.txt",
            b"Copyright 2026 Changed. All rights reserved.",
        ),
        ("Changed.ttf", &font("Changed", "Regular")),
    ]);
    everything.server().serve(url, Reply::Body(changed.clone()));
    let inventory = dir.path().join("crafted.zip");
    fs::write(
        &inventory,
        zip(&[(
            "upstream.json",
            &serde_json::to_vec(&json!({
                "format": 1,
                "publishers": [{"publisher": "fontlibrary", "revision": null, "responses": []}],
                "entries": [{
                    "publisher": "fontlibrary",
                    "id": "changed@c0",
                    "metadata": {"commit": {"hash": "c0"}},
                    "files": [{"path": null, "url": url, "sha256": sha256(&changed)}],
                    "exclusion": null,
                }],
                "report": {"included_fonts": 1, "excluded_entries": 0},
            }))
            .unwrap(),
        )]),
    )
    .unwrap();
    let output = dir.path().join("license.zip");
    let error = everything.inventory(&inventory, &output).unwrap_err();
    assert!(error.message.contains("included"), "{error:?}");
    assert!(!output.exists());
}

#[test]
fn adr0017_i8_an_inventory_needs_an_upstream_json_of_format_1() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let cases = [
        ("none", zip(&[("index.json", b"{}")])),
        (
            "unformatted",
            zip(&[(
                "upstream.json",
                br#"{"manifest": {}, "inventories": [], "report": {}}"#,
            )]),
        ),
        (
            "format-2",
            zip(&[(
                "upstream.json",
                br#"{"format": 2, "publishers": [], "entries": []}"#,
            )]),
        ),
        ("not-a-zip", b"not a zip".to_vec()),
    ];
    for (case, bytes) in cases {
        let inventory = dir.path().join(format!("{case}.inventory"));
        fs::write(&inventory, bytes).unwrap();
        let output = dir.path().join(format!("{case}.zip"));
        assert!(
            server
                .sync_source(Source::Inventory(&inventory), "1", &output)
                .is_err(),
            "{case}"
        );
        assert!(!output.exists(), "{case}");
    }
}
