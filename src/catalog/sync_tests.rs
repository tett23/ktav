//! ADR 0015: synchronizing the SIL font collection through a local test distributor.

use super::sync::{Fixed, Publisher, Settings, Source, sync_with};
use super::*;
use crate::base64::STANDARD;
use crate::library::Library;
use crate::tempfile;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread,
};

pub(super) const REVISION: &str = "5a8982dae37a300eef2670b0023e810b0810d317";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const LIST: &str = "raw.githubusercontent.com/silnrsi/fonts";
const DOWNLOADS: &str = "https://software.sil.org/downloads/r";

#[derive(Clone)]
pub(super) enum Reply {
    Body(Vec<u8>),
    Status(u16),
    /// Promise a longer body than is sent, then close the connection.
    Cut(Vec<u8>),
    /// A body with an `ETag` header.
    Tagged(Vec<u8>, String),
    /// One reply per request in turn; the last one answers every later request.
    Sequence(Vec<Reply>),
}

/// A local HTTP distributor. A request for `https://HOST/PATH` arrives as `/HOST/PATH`.
pub(super) struct Server {
    base: String,
    replies: Arc<Mutex<BTreeMap<String, Reply>>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub(super) fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let replies = Arc::new(Mutex::new(BTreeMap::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (shared_replies, shared_requests) = (replies.clone(), requests.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                respond(stream, &shared_replies, &shared_requests);
            }
        });
        Self {
            base,
            replies,
            requests,
        }
    }

    /// Serves `url`, an `https://` URL that the sync requests.
    pub(super) fn serve(&self, url: &str, reply: Reply) {
        let path = url.strip_prefix("https:/").unwrap().to_owned();
        self.replies.lock().unwrap().insert(path, reply);
    }

    pub(super) fn requested(&self, url: &str) -> usize {
        let path = url.strip_prefix("https:/").unwrap();
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| *request == path)
            .count()
    }

    fn sync(
        &self,
        publishers: &[(Publisher, Option<&str>)],
        version: &str,
        output: &Path,
    ) -> Result<Snapshot> {
        self.sync_fixed(publishers, &[], version, output)
    }

    /// Synchronizes the publishers and the fixed distributions through this server.
    pub(super) fn sync_fixed(
        &self,
        publishers: &[(Publisher, Option<&str>)],
        fixed: &[Fixed<'_>],
        version: &str,
        output: &Path,
    ) -> Result<Snapshot> {
        self.sync_source(Source::Live { publishers, fixed }, version, output)
    }

    /// Synchronizes `source` through this server, without waiting between retries.
    pub(super) fn sync_source(
        &self,
        source: Source<'_>,
        version: &str,
        output: &Path,
    ) -> Result<Snapshot> {
        let settings = Settings {
            delays: [std::time::Duration::ZERO; 3],
            temp_dir: None,
        };
        self.sync_settings(source, version, output, &settings)
    }

    pub(super) fn sync_settings(
        &self,
        source: Source<'_>,
        version: &str,
        output: &Path,
        settings: &Settings,
    ) -> Result<Snapshot> {
        let agent = ureq::Agent::new_with_defaults();
        sync_with(source, version, output, settings, |request| {
            let url = request
                .url
                .replacen("https://", &format!("{}/", self.base), 1);
            let builder = if request.head {
                agent.head(&url)
            } else {
                agent.get(&url)
            };
            into_download(builder.call()?)
        })
    }
}

fn respond(
    stream: TcpStream,
    replies: &Mutex<BTreeMap<String, Reply>>,
    requests: &Mutex<Vec<String>>,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
    }
    let head = request.starts_with("HEAD ");
    let path = request.split(' ').nth(1).unwrap_or("").to_owned();
    requests.lock().unwrap().push(path.clone());
    let reply = {
        let mut replies = replies.lock().unwrap();
        match replies.get_mut(&path) {
            Some(Reply::Sequence(sequence)) if sequence.len() > 1 => sequence.remove(0),
            Some(Reply::Sequence(sequence)) => sequence[0].clone(),
            Some(reply) => reply.clone(),
            None => Reply::Status(404),
        }
    };
    let mut stream = stream;
    let body = |bytes: &[u8]| if head { Vec::new() } else { bytes.to_vec() };
    let _ = match reply {
        Reply::Tagged(bytes, etag) => write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: {etag}\r\nConnection: close\r\n\r\n",
            bytes.len()
        )
        .and_then(|()| stream.write_all(&body(&bytes))),
        Reply::Sequence(_) => Ok(()),
        Reply::Status(status) => write!(
            stream,
            "HTTP/1.1 {status} Status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
        Reply::Body(bytes) => write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        )
        .and_then(|()| stream.write_all(&body(&bytes))),
        Reply::Cut(bytes) => write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len() * 2 + 1
        )
        .and_then(|()| stream.write_all(&bytes)),
    };
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

pub(super) fn font(family: &str, style: &str) -> Vec<u8> {
    let name = [
        (1_u16, family.encode_utf16().collect::<Vec<_>>()),
        (2, style.encode_utf16().collect()),
    ];
    let strings: Vec<u8> = name
        .iter()
        .flat_map(|(_, text)| text.iter().flat_map(|unit| unit.to_be_bytes()))
        .collect();
    let mut table = Vec::new();
    for value in [0_u16, name.len() as u16, (6 + name.len() * 12) as u16] {
        table.extend(value.to_be_bytes());
    }
    let mut offset = 0_u16;
    for (id, text) in &name {
        let length = (text.len() * 2) as u16;
        for value in [3_u16, 1, 0x409, *id, length, offset] {
            table.extend(value.to_be_bytes());
        }
        offset += length;
    }
    table.extend(strings);
    let mut font = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    font.extend(b"name");
    for field in [0, 28, table.len() as u32] {
        font.extend(field.to_be_bytes());
    }
    font.extend(table);
    font
}

pub(super) fn zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in members {
        writer.start_file(*name, FileOptions::default()).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// An OFL.txt in the form SIL distributes: the notice, a preamble, then the full license.
pub(super) fn ofl(notice: &str) -> Vec<u8> {
    format!(
        "Copyright (c) {notice}\r\n\r\nThis Font Software is licensed under the SIL Open Font License, Version 1.1.\r\n\
         This license is copied below, and is also available with a FAQ at:\r\nhttps://openfontlicense.org\r\n\r\n\r\n\
         -----------------------------------------------------------\r\n{}",
        include_str!("ofl-1.1.txt").replace('\n', "\r\n")
    )
    .into_bytes()
}

/// A `families.json` entry with the keys of the SIL collection.
fn entry(family: &str, version: &str, url: &str, root: Option<&str>, files: &[&str]) -> Value {
    let files: serde_json::Map<String, Value> = files
        .iter()
        .map(|path| {
            let name = path.rsplit('/').next().unwrap().to_owned();
            (
                name,
                json!({"axes": {"ital": 0, "wght": 400.0}, "zippath": path}),
            )
        })
        .collect();
    json!({
        "distributable": true,
        "family": family,
        "license": "OFL",
        "packageurl": url,
        "source": "SIL",
        "status": "current",
        "version": version,
        "ziproot": root,
        "files": files,
    })
}

pub(super) fn list_url(revision: &str) -> String {
    format!("https://{LIST}/{revision}/families.json")
}

pub(super) fn member(path: &Path, name: &str) -> Vec<u8> {
    let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
    member_bytes(&mut archive, name).unwrap()
}

/// A distributor whose list has one included two-face entry, an older version of the
/// same family, and entries excluded for each reason the sync records.
pub(super) struct Collection {
    pub(super) server: Server,
    list: Vec<u8>,
    one: Vec<u8>,
    old: Vec<u8>,
    regular: Vec<u8>,
    bold: Vec<u8>,
    old_regular: Vec<u8>,
    one_license: Vec<u8>,
    old_license: Vec<u8>,
}

const ONE: &str = "https://software.sil.org/downloads/r/one/One-2.000.zip";
const OLD: &str = "https://software.sil.org/downloads/r/one/One-1.000.zip";

impl Collection {
    /// The bytes of the two-face distribution `one`.
    pub(super) fn one(&self) -> &[u8] {
        &self.one
    }

    pub(super) fn new(revision: &str) -> Self {
        let server = Server::start();
        let regular = font("One", "Regular");
        let bold = font("One", "Bold");
        let old_regular = font("One", "Regular Old");
        let one_license = ofl("2026 SIL Global, with Reserved Font Name \"One\".");
        let old_license = ofl("2024 SIL International");
        let one = zip(&[
            ("One-2.000/One-Regular.ttf", &regular),
            ("One-2.000/One-Bold.otf", &bold),
            ("One-2.000/web/One-Regular.woff2", b"web font"),
            ("One-2.000/OFL.txt", &one_license),
            ("One-2.000/README.txt", b"Read me"),
        ]);
        let old = zip(&[("One-Regular.ttf", &old_regular), ("OFL.txt", &old_license)]);
        let partial = zip(&[
            ("Partial.ttf", &regular),
            (
                "OFL.txt",
                b"Copyright (c) 2026 Test\nSIL OPEN FONT LICENSE Version 1.1 - 26 February 2007\n",
            ),
        ]);
        let anonymous = zip(&[
            ("OFL.txt", include_str!("ofl-1.1.txt").as_bytes()),
            ("Anonymous.ttf", &regular),
        ]);
        let absent = zip(&[("OFL.txt", &ofl("2026 Absent"))]);
        let nested = zip(&[
            ("OFL.txt", &ofl("2026 Nested")),
            ("vendor/Nested.ttf", &regular),
            ("vendor/LICENSE.txt", b"A separate license"),
        ]);
        let list = serde_json::to_vec_pretty(&json!({
            "one": entry("One", "2.000", ONE, Some("One-2.000"), &[
                "One-2.000/One-Regular.ttf",
                "One-2.000/One-Bold.otf",
                "One-2.000/web/One-Regular.woff2",
            ]),
            "one-old": entry("One", "1.000", OLD, None, &["One-Regular.ttf"]),
            "partial": entry("Partial", "1.000", &format!("{DOWNLOADS}/partial/Partial-1.000.zip"), None, &["Partial.ttf"]),
            "anonymous": entry("Anonymous", "1.000", &format!("{DOWNLOADS}/anonymous/Anonymous-1.000.zip"), None, &["Anonymous.ttf"]),
            "gone": entry("Gone", "1.000", &format!("{DOWNLOADS}/gone/Gone-1.000.zip"), None, &["Gone.ttf"]),
            "withdrawn": entry("Withdrawn", "1.000", &format!("{DOWNLOADS}/withdrawn/Withdrawn-1.000.zip"), None, &["Withdrawn.ttf"]),
            "absent": entry("Absent", "1.000", &format!("{DOWNLOADS}/absent/Absent-1.000.zip"), None, &["Absent.ttf"]),
            "nested": entry("Nested", "1.000", &format!("{DOWNLOADS}/nested/Nested-1.000.zip"), None, &["vendor/Nested.ttf"]),
            "restricted": {"distributable": false, "family": "Restricted", "license": "proprietary"},
            "elsewhere": entry("Elsewhere", "1.000", "https://example.com/Elsewhere-1.000.zip", None, &["Elsewhere.ttf"]),
            "unversioned": entry("Unversioned", "1.000", &format!("{DOWNLOADS}/unversioned/Unversioned.zip"), None, &["Unversioned.ttf"]),
        }))
        .unwrap();
        server.serve(&list_url(revision), Reply::Body(list.clone()));
        server.serve(ONE, Reply::Body(one.clone()));
        server.serve(OLD, Reply::Body(old.clone()));
        for (name, bytes) in [
            ("partial/Partial", partial),
            ("anonymous/Anonymous", anonymous),
            ("absent/Absent", absent),
            ("nested/Nested", nested),
        ] {
            server.serve(&format!("{DOWNLOADS}/{name}-1.000.zip"), Reply::Body(bytes));
        }
        server.serve(
            &format!("{DOWNLOADS}/withdrawn/Withdrawn-1.000.zip"),
            Reply::Status(410),
        );
        Self {
            server,
            list,
            one,
            old,
            regular,
            bold,
            old_regular,
            one_license,
            old_license,
        }
    }
}

#[test]
fn adr0015_i1_i2_i4_a1_records_the_list_fonts_documents_and_exclusions() {
    let dir = tempfile::tempdir().unwrap();
    let collection = Collection::new(REVISION);
    let output = dir.path().join("sil.zip");
    let snapshot = collection
        .server
        .sync(&[(Publisher::Sil, Some(REVISION))], "sil-1", &output)
        .unwrap();
    assert_eq!(snapshot.sha256, sha256(&fs::read(&output).unwrap()));
    assert_eq!(snapshot.version, "sil-1");
    // Entries that share a distribution and the 404 are each requested once.
    assert_eq!(collection.server.requested(ONE), 1);
    assert_eq!(
        collection
            .server
            .requested("https://example.com/Elsewhere-1.000.zip"),
        0
    );

    let upstream_bytes = member(&output, "upstream.json");
    let upstream: Value = serde_json::from_slice(&upstream_bytes).unwrap();
    let list: Value = serde_json::from_slice(&collection.list).unwrap();
    assert_eq!(
        upstream
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["entries", "format", "publishers", "report"])
    );
    assert_eq!(upstream["format"], 1);

    // I1: the response body is the list as fetched, and each metadata is its entry.
    let publishers = upstream["publishers"].as_array().unwrap();
    assert_eq!(publishers.len(), 1);
    assert_eq!(publishers[0]["publisher"], "sil");
    assert_eq!(publishers[0]["revision"], REVISION);
    let responses = publishers[0]["responses"].as_array().unwrap();
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["url"], list_url(REVISION));
    assert_eq!(responses[0]["sha256"], sha256(&collection.list));
    assert_eq!(
        STANDARD
            .decode(responses[0]["body"].as_str().unwrap())
            .unwrap(),
        collection.list
    );

    // I4: every entry once, with a null exclusion only when included.
    let entries = upstream["entries"].as_array().unwrap();
    let by_id: BTreeMap<&str, &Value> = entries
        .iter()
        .map(|entry| (entry["id"].as_str().unwrap(), entry))
        .collect();
    assert_eq!(by_id.len(), entries.len());
    assert_eq!(
        by_id.keys().copied().collect::<BTreeSet<_>>(),
        list.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    );
    for (id, entry) in &by_id {
        assert_eq!(entry["publisher"], "sil");
        assert_eq!(entry["metadata"], list[*id], "{id}");
    }
    for id in ["one", "one-old"] {
        assert_eq!(by_id[id]["exclusion"], Value::Null, "{id}");
    }
    for (id, hint) in [
        ("partial", "OFL"),
        ("anonymous", "copyright"),
        ("gone", "404"),
        ("withdrawn", "410"),
        ("absent", "Absent.ttf"),
        ("nested", "vendor/LICENSE.txt"),
        ("restricted", "OFL"),
        ("elsewhere", "software.sil.org"),
        ("unversioned", "version"),
    ] {
        let reason = by_id[id]["exclusion"]
            .as_str()
            .unwrap_or_else(|| panic!("{id}"));
        assert!(reason.contains(hint), "{id}: {reason}");
    }
    // Entries whose distribution was not fetched have no files.
    for id in [
        "gone",
        "withdrawn",
        "restricted",
        "elsewhere",
        "unversioned",
    ] {
        assert_eq!(by_id[id]["files"], json!([]), "{id}");
    }
    let files = |id: &str| -> BTreeMap<Option<String>, (String, String)> {
        by_id[id]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| {
                (
                    file["path"].as_str().map(str::to_owned),
                    (
                        file["url"].as_str().unwrap().to_owned(),
                        file["sha256"].as_str().unwrap().to_owned(),
                    ),
                )
            })
            .collect()
    };
    let one = |digest: String| (ONE.to_owned(), digest);
    assert_eq!(
        files("one"),
        BTreeMap::from([
            (None, one(sha256(&collection.one))),
            (
                Some("One-2.000/One-Regular.ttf".into()),
                one(sha256(&collection.regular))
            ),
            (
                Some("One-2.000/One-Bold.otf".into()),
                one(sha256(&collection.bold))
            ),
            (
                Some("One-2.000/OFL.txt".into()),
                one(sha256(&collection.one_license))
            ),
        ])
    );
    assert_eq!(
        files("one-old")[&None],
        (OLD.to_owned(), sha256(&collection.old))
    );
    assert!(files("partial").contains_key(&None));
    assert_eq!(
        upstream["report"],
        json!({"included_fonts": 3, "excluded_entries": 9})
    );

    // A1, I2: the fonts of both versions are separate items with their own documents.
    let fonts = list_from("sil-1", &output, &snapshot.sha256).unwrap();
    assert_eq!(fonts.len(), 3);
    let state = dir.path().join("state");
    install(&state, "sil-1", &output, &snapshot.sha256).unwrap();
    let catalog = Catalog::open(&state).unwrap();
    let mut seen = BTreeSet::new();
    for font in catalog.fonts() {
        let (bytes, license, url) = match (font.version.as_deref(), font.style.as_str()) {
            (Some("2.000"), "Regular") => (&collection.regular, &collection.one_license, ONE),
            (Some("2.000"), "Bold") => (&collection.bold, &collection.one_license, ONE),
            (Some("1.000"), "Regular Old") => {
                (&collection.old_regular, &collection.old_license, OLD)
            }
            other => panic!("unexpected font {other:?}"),
        };
        assert_eq!(font.family, "One");
        assert_eq!(font.source.as_deref(), Some("SIL Global"));
        assert_eq!(font.license_kind, Some(LicenseKind::Ofl11));
        assert_eq!(&catalog.bytes(&font.path).unwrap(), bytes);
        assert_eq!(font.licenses.len(), 1);
        assert_eq!(font.licenses[0].role, DocumentRole::License);
        assert_eq!(&catalog.bytes(&font.licenses[0].path).unwrap(), license);
        let provenance = catalog.provenance(&font.path).unwrap();
        assert_eq!(provenance.url, url);
        assert_eq!(
            provenance.archive_sha256,
            sha256(if url == ONE {
                &collection.one
            } else {
                &collection.old
            })
        );
        seen.insert(font.style.clone());
    }
    assert_eq!(seen.len(), 3);
}

#[test]
fn adr0015_i3_a2_selected_sync_serves_fonts_and_upstream_json_and_failures_keep_it() {
    let dir = tempfile::tempdir().unwrap();
    let collection = Collection::new(REVISION);
    let output = dir.path().join("sil.zip");
    let snapshot = collection
        .server
        .sync(&[(Publisher::Sil, Some(REVISION))], "sil-1", &output)
        .unwrap();
    let state = dir.path().join("state");
    install(&state, "sil-1", &output, &snapshot.sha256).unwrap();

    // A2: the library that the CLI and Aleph share searches and fetches the fonts.
    let library = Library::open(&state).unwrap();
    let found = library.search(Some("One"), Some(Origin::Catalog)).unwrap();
    assert_eq!(found.len(), 3);
    for font in &found {
        assert_eq!(library.fetch(&font.id).unwrap().id, font.id);
    }
    let catalog = Catalog::open(&state).unwrap();
    assert_eq!(
        catalog.upstream_json().unwrap(),
        Some(member(&output, "upstream.json"))
    );
    let selected = fs::read(state.join("catalog/current.zip")).unwrap();

    // I3: the connection drops while a distribution is fetched.
    collection
        .server
        .serve(ONE, Reply::Cut(collection.one[..100].to_vec()));
    let failed = dir.path().join("failed.zip");
    let error = collection
        .server
        .sync(&[(Publisher::Sil, Some(REVISION))], "sil-2", &failed)
        .unwrap_err();
    assert_eq!(error.code, "network", "{error:?}");
    assert!(!failed.exists());
    assert_eq!(
        fs::read(state.join("catalog/current.zip")).unwrap(),
        selected
    );
    assert_eq!(Catalog::open(&state).unwrap().version(), Some("sil-1"));
    assert!(fs::read_dir(dir.path()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with('.')
    }));
}

#[test]
fn adr0015_i3_fails_without_output_on_errors_and_no_fonts() {
    let dir = tempfile::tempdir().unwrap();
    type Setup = Box<dyn Fn(&Collection)>;
    let cases: [(&str, Setup); 7] = [
        (
            "HTTP 403",
            Box::new(|c| c.server.serve(ONE, Reply::Status(403))),
        ),
        (
            "HTTP 408",
            Box::new(|c| c.server.serve(ONE, Reply::Status(408))),
        ),
        (
            "HTTP 500",
            Box::new(|c| c.server.serve(ONE, Reply::Status(500))),
        ),
        (
            "HTTP 501",
            Box::new(|c| c.server.serve(ONE, Reply::Status(501))),
        ),
        (
            "HTTP 503",
            Box::new(|c| c.server.serve(OLD, Reply::Status(503))),
        ),
        (
            "list",
            Box::new(|c| c.server.serve(&list_url(REVISION), Reply::Status(404))),
        ),
        (
            "invalid list",
            Box::new(|c| {
                c.server
                    .serve(&list_url(REVISION), Reply::Body(b"[1, 2]".to_vec()))
            }),
        ),
    ];
    for (case, setup) in cases {
        let collection = Collection::new(REVISION);
        setup(&collection);
        let output = dir.path().join(format!("{case}.zip"));
        let result = collection
            .server
            .sync(&[(Publisher::Sil, Some(REVISION))], "sil-1", &output);
        assert!(result.is_err(), "{case}");
        assert!(!output.exists(), "{case}");
    }

    // No included fonts: every distribution is gone.
    let collection = Collection::new(REVISION);
    collection.server.serve(ONE, Reply::Status(404));
    collection.server.serve(OLD, Reply::Status(410));
    let output = dir.path().join("empty.zip");
    let error = collection
        .server
        .sync(&[(Publisher::Sil, Some(REVISION))], "sil-1", &output)
        .unwrap_err();
    assert!(error.message.contains("No fonts"), "{error:?}");
    assert!(!output.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn adr0015_a3_all_resolves_the_default_branch_head() {
    let dir = tempfile::tempdir().unwrap();
    let collection = Collection::new(HEAD);
    let repository = b"{\"name\":\"fonts\",\"default_branch\":\"trunk\"}".to_vec();
    let reference = format!(
        "{{\"ref\":\"refs/heads/trunk\",\"object\":{{\"sha\":\"{HEAD}\",\"type\":\"commit\"}}}}"
    )
    .into_bytes();
    collection.server.serve(
        "https://api.github.com/repos/silnrsi/fonts",
        Reply::Body(repository.clone()),
    );
    collection.server.serve(
        "https://api.github.com/repos/silnrsi/fonts/git/ref/heads/trunk",
        Reply::Body(reference.clone()),
    );
    let output = dir.path().join("all.zip");
    let snapshot = collection
        .server
        .sync(&[(Publisher::Sil, None)], "all-1", &output)
        .unwrap();
    let upstream: Value = serde_json::from_slice(&member(&output, "upstream.json")).unwrap();
    let publishers = upstream["publishers"].as_array().unwrap();
    assert_eq!(publishers.len(), 1);
    assert_eq!(publishers[0]["publisher"], "sil");
    assert_eq!(publishers[0]["revision"], HEAD);
    let responses: Vec<(String, Vec<u8>)> = publishers[0]["responses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|response| {
            let body = STANDARD.decode(response["body"].as_str().unwrap()).unwrap();
            assert_eq!(response["sha256"], sha256(&body));
            (response["url"].as_str().unwrap().to_owned(), body)
        })
        .collect();
    assert_eq!(
        responses,
        [
            (
                "https://api.github.com/repos/silnrsi/fonts".to_owned(),
                repository
            ),
            (
                "https://api.github.com/repos/silnrsi/fonts/git/ref/heads/trunk".to_owned(),
                reference
            ),
            (list_url(HEAD), collection.list.clone()),
        ]
    );
    assert_eq!(
        list_from("all-1", &output, &snapshot.sha256).unwrap().len(),
        3
    );
}

#[test]
fn adr0015_a2_upstream_json_is_none_without_upstream_metadata() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        Catalog::open(dir.path()).unwrap().upstream_json().unwrap(),
        None
    );
    let archive = zip(&[("A.ttf", &font("A", "Regular")), ("LICENSE", b"MIT\n")]);
    let file = |path: &str| InputFile {
        archive: "a".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: "1".into(),
        archives: BTreeMap::from([(
            "a".into(),
            InputArchive {
                source: "Fixture".into(),
                release: "1".into(),
                url: "https://example.invalid/a.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![InputFont {
            file: file("A.ttf"),
            license_kind: LicenseKind::Mit,
            documents: vec![InputDocument {
                file: file("LICENSE"),
                role: DocumentRole::License,
            }],
        }],
    };
    let output = dir.path().join("plain.zip");
    let snapshot = build_with(&inputs, &output, |_| Ok(archive.clone())).unwrap();
    install(dir.path(), "1", &output, &snapshot.sha256).unwrap();
    assert_eq!(
        Catalog::open(dir.path()).unwrap().upstream_json().unwrap(),
        None
    );
}

#[test]
fn adr0015_rejects_a_revision_that_is_not_a_complete_commit_id() {
    let dir = tempfile::tempdir().unwrap();
    let collection = Collection::new(REVISION);
    for revision in [
        "5a8982d",
        "main",
        &REVISION.to_uppercase(),
        &format!("{REVISION}0"),
    ] {
        let output = dir.path().join("x.zip");
        let error = collection
            .server
            .sync(&[(Publisher::Sil, Some(revision))], "1", &output)
            .unwrap_err();
        assert!(error.message.contains("commit"), "{revision}: {error:?}");
        assert!(!output.exists());
    }
    assert_eq!(collection.server.requested(&list_url(REVISION)), 0);
}
