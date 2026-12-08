//! ADR 0014: listing published catalogs through a local test distributor.

use super::*;
use crate::tempfile;
use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const PREFIX: &str = "/tett23/ktav/releases/download";

#[derive(Clone)]
enum Reply {
    Body { bytes: Vec<u8>, length: bool },
    Status(u16),
}

fn body(bytes: &[u8]) -> Reply {
    Reply::Body {
        bytes: bytes.to_vec(),
        length: true,
    }
}

/// A local HTTP distributor that records each request path and the events of a run.
/// Before sending the body of a ZIP or a part, it waits for the size notice and
/// records whether the notice came first.
struct Server {
    base: String,
    replies: Arc<Mutex<BTreeMap<String, Reply>>>,
    events: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let replies = Arc::new(Mutex::new(BTreeMap::new()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let (shared_replies, shared_events) = (replies.clone(), events.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                respond(stream, &shared_replies, &shared_events);
            }
        });
        Self {
            base,
            replies,
            events,
        }
    }

    fn serve(&self, name: &str, reply: Reply) {
        self.replies
            .lock()
            .unwrap()
            .insert(format!("{PREFIX}/{name}"), reply);
    }

    fn take_events(&self) -> Vec<String> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    fn requests(events: &[String]) -> Vec<String> {
        events
            .iter()
            .filter_map(|event| event.strip_prefix("GET "))
            .map(|path| path.rsplit('/').next().unwrap().to_owned())
            .collect()
    }

    fn list(
        &self,
        state: &Path,
        version: &str,
        use_cache: bool,
        limit: u64,
    ) -> Result<Vec<FontInfo>> {
        let agent = ureq::Agent::new_with_defaults();
        let events = self.events.clone();
        list_with(
            state,
            version,
            use_cache,
            limit,
            |url| {
                let url = url.replacen("https://github.com", &self.base, 1);
                download(&agent, &url)
            },
            |size| {
                events.lock().unwrap().push(match size {
                    Some(bytes) => format!("NOTICE {bytes}"),
                    None => "NOTICE unknown".into(),
                })
            },
        )
    }
}

fn respond(
    stream: TcpStream,
    replies: &Mutex<BTreeMap<String, Reply>>,
    events: &Mutex<Vec<String>>,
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
    let path = request.split(' ').nth(1).unwrap_or("").to_owned();
    events.lock().unwrap().push(format!("GET {path}"));
    let reply = replies
        .lock()
        .unwrap()
        .get(&path)
        .cloned()
        .unwrap_or(Reply::Status(404));
    let mut stream = stream;
    match reply {
        Reply::Status(status) => {
            let _ = write!(
                stream,
                "HTTP/1.1 {status} Status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        Reply::Body { bytes, length } => {
            let header = if length {
                format!("Content-Length: {}", bytes.len())
            } else {
                "Transfer-Encoding: chunked".into()
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\n{header}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.flush();
            let archive = path.ends_with(".zip") || path.contains(".zip.part-");
            if archive {
                let deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < deadline
                    && !events
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|event| event.starts_with("NOTICE"))
                {
                    thread::sleep(Duration::from_millis(5));
                }
                events.lock().unwrap().push(format!("BODY {path}"));
            }
            let _ = if length {
                stream.write_all(&bytes)
            } else {
                write!(stream, "{:x}\r\n", bytes.len())
                    .and_then(|()| stream.write_all(&bytes))
                    .and_then(|()| stream.write_all(b"\r\n0\r\n\r\n"))
            };
        }
    }
    let _ = stream.flush();
}

fn test_font(family: &str) -> Vec<u8> {
    let name = [
        (1_u16, family.encode_utf16().collect::<Vec<_>>()),
        (2, "Regular".encode_utf16().collect()),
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

struct Snapshot {
    zip: Vec<u8>,
    index: Vec<u8>,
    fonts: Vec<FontInfo>,
}

fn snapshot(directory: &Path, version: &str, family: &str) -> Snapshot {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("Sample.ttf", test_font(family)),
        ("LICENSE.txt", b"MIT fixture license.\n".to_vec()),
    ] {
        writer.start_file(name, FileOptions::default()).unwrap();
        writer.write_all(&bytes).unwrap();
    }
    let archive = writer.finish().unwrap().into_inner();
    let file = |path: &str| InputFile {
        archive: "example".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: version.into(),
        archives: BTreeMap::from([(
            "example".into(),
            InputArchive {
                source: "Fixture Press".into(),
                release: "v1".into(),
                url: "https://example.invalid/source.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![InputFont {
            file: file("Sample.ttf"),
            license_kind: LicenseKind::Mit,
            documents: vec![InputDocument {
                file: file("LICENSE.txt"),
                role: DocumentRole::License,
            }],
        }],
    };
    let output = directory.join(format!("{version}-{family}.zip"));
    build_with(&inputs, &output, |_| Ok(archive.clone())).unwrap();
    let zip = fs::read(&output).unwrap();
    let mut opened = ZipArchive::new(Cursor::new(zip.clone())).unwrap();
    let index = member_bytes(&mut opened, INDEX).unwrap();
    let fonts = load_index(&mut opened).unwrap().fonts;
    Snapshot { zip, index, fonts }
}

/// A state with catalog 1 selected, and a distributor serving catalog 2.
struct Fixture {
    dir: tempfile::TempDir,
    state: PathBuf,
    server: Server,
    next: Snapshot,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let previous = snapshot(dir.path(), "1", "Previous Sans");
        let previous_path = dir.path().join("previous.zip");
        fs::write(&previous_path, &previous.zip).unwrap();
        install(&state, "1", &previous_path, &sha256(&previous.zip)).unwrap();
        let next = snapshot(dir.path(), "2", "Next Serif");
        let server = Server::start();
        server.serve("catalog-2/catalog-2.index.json", body(&next.index));
        server.serve(
            "catalog-2/catalog-2.index.json.sha256",
            body(format!("{}  catalog-2.index.json\n", sha256(&next.index)).as_bytes()),
        );
        server.serve("catalog-2/catalog-2.zip", body(&next.zip));
        server.serve(
            "catalog-2/catalog-2.zip.sha256",
            body(format!("{}  catalog-2.zip\n", sha256(&next.zip)).as_bytes()),
        );
        Self {
            dir,
            state,
            server,
            next,
        }
    }

    fn list(&self, use_cache: bool) -> (Result<Vec<FontInfo>>, Vec<String>) {
        let result = self.server.list(&self.state, "2", use_cache, INDEX_LIMIT);
        (result, self.server.take_events())
    }

    fn without_index(&self) {
        self.server
            .serve("catalog-2/catalog-2.index.json.sha256", Reply::Status(404));
        self.server
            .serve("catalog-2/catalog-2.index.json", Reply::Status(404));
    }

    fn cache(&self) -> PathBuf {
        self.state.join("cache/catalog-index/2.json")
    }

    /// The selected catalog, its search index, and the extraction cache.
    fn selected(&self) -> Vec<Option<Vec<u8>>> {
        [
            "catalog/current.zip",
            "catalog/search-index.v1",
            "cache/fonts",
        ]
        .iter()
        .map(|path| {
            let path = self.state.join(path);
            if path.is_dir() {
                Some(
                    fs::read_dir(&path)
                        .unwrap()
                        .map(|entry| entry.unwrap().file_name().into_encoded_bytes())
                        .collect::<Vec<_>>()
                        .concat(),
                )
            } else {
                fs::read(path).ok()
            }
        })
        .collect()
    }
}

const INDEX_FILES: [&str; 2] = ["catalog-2.index.json.sha256", "catalog-2.index.json"];

#[test]
fn adr0014_i1_i2_i5_lists_the_published_index_without_the_zip() {
    let fixture = Fixture::new();
    let before = fixture.selected();
    let (result, events) = fixture.list(true);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert_eq!(Server::requests(&events), INDEX_FILES);
    assert!(!events.iter().any(|event| event.starts_with("NOTICE")));
    assert_eq!(fixture.selected(), before);
    assert_eq!(Catalog::open(&fixture.state).unwrap().version(), Some("1"));
    assert_eq!(fs::read(fixture.cache()).unwrap(), fixture.next.index);
}

#[test]
fn adr0014_i1_i2_rejects_a_mismatched_digest_or_another_version() {
    let fixture = Fixture::new();
    let before = fixture.selected();
    fixture.server.serve(
        "catalog-2/catalog-2.index.json.sha256",
        body(sha256(b"other").as_bytes()),
    );
    let (result, events) = fixture.list(true);
    assert_eq!(result.unwrap_err().code, "hash_mismatch");
    assert_eq!(Server::requests(&events), INDEX_FILES);

    let other = snapshot(fixture.dir.path(), "3", "Other Mono");
    fixture
        .server
        .serve("catalog-2/catalog-2.index.json", body(&other.index));
    fixture.server.serve(
        "catalog-2/catalog-2.index.json.sha256",
        body(sha256(&other.index).as_bytes()),
    );
    let (result, events) = fixture.list(true);
    assert_eq!(result.unwrap_err().message, "Expected catalog 2, found 3");
    assert_eq!(Server::requests(&events), INDEX_FILES);

    let mut broken: serde_json::Value = serde_json::from_slice(&fixture.next.index).unwrap();
    broken["fonts"][0]["licenses"][0]["sha256"] = json!(sha256(b"another document"));
    let broken = serde_json::to_vec(&broken).unwrap();
    fixture
        .server
        .serve("catalog-2/catalog-2.index.json", body(&broken));
    fixture.server.serve(
        "catalog-2/catalog-2.index.json.sha256",
        body(sha256(&broken).as_bytes()),
    );
    let (result, _) = fixture.list(true);
    assert!(result.is_err());
    assert!(!fixture.cache().exists());
    assert_eq!(fixture.selected(), before);
}

#[test]
fn adr0014_i1_i3_reuses_the_cache_and_bypasses_it_on_request() {
    let fixture = Fixture::new();
    let (result, _) = fixture.list(false);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert!(!fixture.cache().exists());

    assert!(fixture.list(true).0.is_ok());
    let cached = fs::read(fixture.cache()).unwrap();
    let (result, events) = fixture.list(true);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert!(Server::requests(&events).is_empty());

    let (result, events) = fixture.list(false);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert_eq!(Server::requests(&events), INDEX_FILES);
    assert_eq!(fs::read(fixture.cache()).unwrap(), cached);
}

#[test]
fn adr0014_i1_refetches_a_corrupt_cache() {
    let fixture = Fixture::new();
    for corrupt in [b"not json".to_vec(), {
        let mut other: serde_json::Value = serde_json::from_slice(&fixture.next.index).unwrap();
        other["version"] = json!("3");
        serde_json::to_vec(&other).unwrap()
    }] {
        fs::create_dir_all(fixture.cache().parent().unwrap()).unwrap();
        fs::write(fixture.cache(), corrupt).unwrap();
        let (result, events) = fixture.list(true);
        assert_eq!(result.unwrap(), fixture.next.fonts);
        assert_eq!(Server::requests(&events), INDEX_FILES);
        assert_eq!(fs::read(fixture.cache()).unwrap(), fixture.next.index);
    }
}

#[test]
fn adr0014_i6_other_errors_fail_without_requesting_the_zip() {
    let fixture = Fixture::new();
    for (name, expected) in [
        ("catalog-2.index.json.sha256", &INDEX_FILES[..1]),
        ("catalog-2.index.json", &INDEX_FILES[..]),
    ] {
        let original =
            fixture.server.replies.lock().unwrap()[&format!("{PREFIX}/catalog-2/{name}")].clone();
        fixture
            .server
            .serve(&format!("catalog-2/{name}"), Reply::Status(500));
        let (result, events) = fixture.list(true);
        assert_eq!(result.unwrap_err().code, "network");
        assert_eq!(Server::requests(&events), expected);
        fixture.server.serve(&format!("catalog-2/{name}"), original);
    }
}

#[test]
fn adr0014_i8_an_index_over_the_limit_fails_without_the_zip() {
    let fixture = Fixture::new();
    let limit = fixture.next.index.len() as u64 - 1;
    for length in [true, false] {
        fixture.server.serve(
            "catalog-2/catalog-2.index.json",
            Reply::Body {
                bytes: fixture.next.index.clone(),
                length,
            },
        );
        let result = fixture.server.list(&fixture.state, "2", true, limit);
        let events = fixture.server.take_events();
        assert!(result.unwrap_err().message.contains("exceeds"));
        assert_eq!(Server::requests(&events), INDEX_FILES);
    }
    assert_eq!(INDEX_LIMIT, 1 << 30);
}

fn assert_notice_before_body(events: &[String], notice: &str) {
    let notice_at = events.iter().position(|event| event == notice);
    let body_at = events.iter().position(|event| event.starts_with("BODY"));
    assert!(
        notice_at.is_some() && body_at.is_some() && notice_at < body_at,
        "{events:?}"
    );
}

#[test]
fn adr0014_i1_i2_i7_reports_the_zip_size_before_reading_it() {
    let fixture = Fixture::new();
    fixture.without_index();
    let before = fixture.selected();
    let (result, events) = fixture.list(true);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert_eq!(
        Server::requests(&events),
        [
            "catalog-2.index.json.sha256",
            "catalog-2.zip.sha256",
            "catalog-2.zip"
        ]
    );
    assert_notice_before_body(&events, &format!("NOTICE {}", fixture.next.zip.len()));
    assert_eq!(fixture.selected(), before);
}

#[test]
fn adr0014_i7_reports_an_unknown_zip_size() {
    let fixture = Fixture::new();
    fixture.without_index();
    fixture.server.serve(
        "catalog-2/catalog-2.zip",
        Reply::Body {
            bytes: fixture.next.zip.clone(),
            length: false,
        },
    );
    let (result, events) = fixture.list(false);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert_notice_before_body(&events, "NOTICE unknown");
}

#[test]
fn adr0014_i7_only_a_missing_index_checksum_takes_the_zip_path() {
    let fixture = Fixture::new();
    fixture
        .server
        .serve("catalog-2/catalog-2.index.json.sha256", Reply::Status(404));
    let (result, events) = fixture.list(false);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert_eq!(
        Server::requests(&events),
        [
            "catalog-2.index.json.sha256",
            "catalog-2.zip.sha256",
            "catalog-2.zip"
        ]
    );
    assert_notice_before_body(&events, &format!("NOTICE {}", fixture.next.zip.len()));
}

#[test]
fn adr0014_i1_i2_i7_joins_parts_after_reporting_their_total_size() {
    let fixture = Fixture::new();
    fixture.without_index();
    fixture
        .server
        .serve("catalog-2/catalog-2.zip", Reply::Status(404));
    let (first, second) = fixture.next.zip.split_at(fixture.next.zip.len() / 2);
    let part = |bytes: &[u8]| json!({"size": bytes.len(), "sha256": sha256(bytes)});
    fixture.server.serve(
        "catalog-2/catalog-2.zip.parts.json",
        body(
            &serde_json::to_vec(&json!({
                "schema": 1, "version": "2", "parts": [part(first), part(second)],
            }))
            .unwrap(),
        ),
    );
    fixture
        .server
        .serve("catalog-2/catalog-2.zip.part-0001", body(first));
    fixture
        .server
        .serve("catalog-2/catalog-2.zip.part-0002", body(second));
    let before = fixture.selected();
    let (result, events) = fixture.list(true);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert_eq!(
        Server::requests(&events),
        [
            "catalog-2.index.json.sha256",
            "catalog-2.zip.sha256",
            "catalog-2.zip",
            "catalog-2.zip.parts.json",
            "catalog-2.zip.part-0001",
            "catalog-2.zip.part-0002",
        ]
    );
    assert_notice_before_body(&events, &format!("NOTICE {}", fixture.next.zip.len()));
    assert_eq!(fixture.selected(), before);
}

#[test]
fn adr0014_i1_rejects_a_zip_with_another_digest() {
    let fixture = Fixture::new();
    fixture.without_index();
    fixture.server.serve(
        "catalog-2/catalog-2.zip.sha256",
        body(sha256(b"other").as_bytes()),
    );
    let (result, _) = fixture.list(true);
    assert_eq!(result.unwrap_err().code, "hash_mismatch");
    assert!(!fixture.cache().exists());
}

#[test]
fn adr0014_a1_lists_into_an_empty_state_directory() {
    let fixture = Fixture::new();
    let empty = fixture.dir.path().join("empty");
    let result = fixture.server.list(&empty, "2", true, INDEX_LIMIT);
    assert_eq!(result.unwrap(), fixture.next.fonts);
    assert!(!empty.join("catalog").exists());
}

#[test]
fn adr0014_cache_clear_removes_the_index_cache_without_counting_it() {
    let fixture = Fixture::new();
    assert!(fixture.list(true).0.is_ok());
    assert!(fixture.cache().is_file());
    assert_eq!(
        crate::Library::open(&fixture.state)
            .unwrap()
            .clear_cache()
            .unwrap(),
        0
    );
    assert!(!fixture.state.join("cache/catalog-index").exists());
    assert_eq!(Catalog::open(&fixture.state).unwrap().version(), Some("1"));
}
