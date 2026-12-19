use super::*;
use crate::tempfile;
use serde_json::{Value, json};

const BASE: &str = "https://github.com/tett23/ktav/releases/download/catalog-2/catalog-2.zip";

struct Fixture {
    dir: tempfile::TempDir,
    previous: Vec<u8>,
    next: Vec<u8>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let build = |version: &str| {
            let output = dir.path().join(format!("{version}.zip"));
            let inputs = Inputs {
                version: version.into(),
                archives: BTreeMap::new(),
                fonts: Vec::new(),
            };
            build_with(&inputs, &output, |_| unreachable!()).unwrap();
            output
        };
        let previous_path = build("1");
        let previous = fs::read(&previous_path).unwrap();
        install(dir.path(), "1", &previous_path, &sha256(&previous)).unwrap();
        let next = fs::read(build("2")).unwrap();
        Self {
            dir,
            previous,
            next,
        }
    }

    fn active(&self) -> Vec<u8> {
        fs::read(active_path(&self.dir.path().join("catalog"))).unwrap()
    }

    fn assets(&self) -> Assets {
        let (first, second) = self.next.split_at(self.next.len() / 2);
        BTreeMap::from([
            (
                ".sha256",
                Ok(format!("{} catalog-2.zip\n", sha256(&self.next)).into_bytes()),
            ),
            ("", Err(404)),
            (
                ".parts.json",
                Ok(serde_json::to_vec(&json!({
                    "schema": 1,
                    "version": "2",
                    "parts": [part(first), part(second)],
                }))
                .unwrap()),
            ),
            (".part-0001", Ok(first.to_vec())),
            (".part-0002", Ok(second.to_vec())),
        ])
    }

    fn update(&self, assets: Assets) -> (Result<String>, Vec<String>) {
        let mut requested = Vec::new();
        let catalog_dir = self.dir.path().join("catalog");
        let result = update_from(&catalog_dir, "2", |url| {
            let suffix = url.strip_prefix(BASE).expect("unexpected release URL");
            requested.push(suffix.to_owned());
            match &assets[suffix] {
                Ok(bytes) => Ok(Download {
                    body: Box::new(Cursor::new(bytes.clone())),
                    length: Some(bytes.len() as u64),
                    etag: None,
                }),
                Err(status) => Err(ureq::Error::StatusCode(*status)),
            }
        });
        (result, requested)
    }
}

type Assets = BTreeMap<&'static str, std::result::Result<Vec<u8>, u16>>;

fn part(bytes: &[u8]) -> Value {
    json!({"size": bytes.len(), "sha256": sha256(bytes)})
}

#[test]
fn adr0026_i2_installs_ordered_parts_after_zip_404() {
    let fixture = Fixture::new();
    let (result, requested) = fixture.update(fixture.assets());
    assert_eq!(result.unwrap(), "2");
    assert_eq!(
        requested,
        [".sha256", "", ".parts.json", ".part-0001", ".part-0002"]
    );
    assert_eq!(fixture.active(), fixture.next);
}

#[test]
fn adr0026_i3_installs_single_zip_without_requesting_parts() {
    let fixture = Fixture::new();
    let mut assets = fixture.assets();
    assets.insert("", Ok(fixture.next.clone()));
    let (result, requested) = fixture.update(assets);
    assert_eq!(result.unwrap(), "2");
    assert_eq!(requested, [".sha256", ""]);
    assert_eq!(fixture.active(), fixture.next);
}

#[test]
fn adr0026_i1_i3_only_a_zip_404_allows_fallback() {
    let fixture = Fixture::new();
    for (suffix, status, expected) in [
        (".sha256", 404, &[".sha256"][..]),
        ("", 403, &[".sha256", ""][..]),
        ("", 503, &[".sha256", ""][..]),
    ] {
        let mut assets = fixture.assets();
        assets.insert(suffix, Err(status));
        let (result, requested) = fixture.update(assets);
        assert!(result.is_err(), "{suffix} HTTP {status}");
        assert_eq!(requested, expected);
        assert_eq!(fixture.active(), fixture.previous);
    }
    let mut assets = fixture.assets();
    assets.insert("", Ok(b"corrupt single ZIP".to_vec()));
    let (result, requested) = fixture.update(assets);
    assert!(result.is_err());
    assert_eq!(requested, [".sha256", ""]);
    assert_eq!(fixture.active(), fixture.previous);
}

#[test]
fn adr0026_i1_i2_rejects_missing_short_long_and_corrupt_parts() {
    let fixture = Fixture::new();
    let assets = fixture.assets();
    let second = assets[".part-0002"].as_ref().unwrap();
    let mut corrupt = second.clone();
    corrupt[0] ^= 0xff;
    let mut long = second.clone();
    long.push(0);
    for invalid in [
        Err(404),
        Ok(second[..second.len() - 1].to_vec()),
        Ok(long),
        Ok(corrupt),
    ] {
        let mut attempt = assets.clone();
        attempt.insert(".part-0002", invalid);
        let (result, requested) = fixture.update(attempt);
        assert!(result.is_err());
        assert_eq!(requested.last().unwrap(), ".part-0002");
        assert_eq!(fixture.active(), fixture.previous);
    }
}

#[test]
fn adr0026_i1_i2_checks_joined_digest_and_zip_before_replacing_current() {
    let fixture = Fixture::new();
    let mut assets = fixture.assets();
    assets.insert(".sha256", Ok(sha256(&fixture.previous).into_bytes()));
    let (result, requested) = fixture.update(assets);
    assert!(result.is_err());
    assert_eq!(requested.last().unwrap(), ".part-0002");
    assert_eq!(fixture.active(), fixture.previous);

    for invalid_zip in [b"not a ZIP".as_slice(), &fixture.previous] {
        let mut assets = fixture.assets();
        assets.insert(".sha256", Ok(sha256(invalid_zip).into_bytes()));
        assets.insert(
            ".parts.json",
            Ok(serde_json::to_vec(&json!({
                "schema": 1, "version": "2", "parts": [part(invalid_zip)],
            }))
            .unwrap()),
        );
        assets.insert(".part-0001", Ok(invalid_zip.to_vec()));
        let (result, requested) = fixture.update(assets);
        assert!(result.is_err());
        assert_eq!(requested.last().unwrap(), ".part-0001");
        assert_eq!(fixture.active(), fixture.previous);
    }
}

#[test]
fn adr0026_i1_i2_rejects_invalid_manifest_before_requesting_parts() {
    let fixture = Fixture::new();
    let assets = fixture.assets();
    let valid = assets[".parts.json"].as_ref().unwrap();
    let manifest: Value = serde_json::from_slice(valid).unwrap();
    let mut invalid = Vec::new();
    for (key, value) in [
        ("schema", json!(2)),
        ("version", json!("1")),
        ("parts", json!([])),
        ("parts", json!(vec![part(b"a"); 1025])),
        ("parts", json!([part(b"")])),
        (
            "parts",
            json!([{"size": 2147483648_u64, "sha256": sha256(b"a")}]),
        ),
        (
            "parts",
            json!([{"size": 1, "sha256": sha256(b"a").to_uppercase()}]),
        ),
        (
            "parts",
            json!([{"size": 1, "sha256": sha256(b"a"), "name": "unrelated"}]),
        ),
        (
            "parts",
            json!([{"size": 1, "sha256": sha256(b"a"), "url": "https://example.com/"}]),
        ),
    ] {
        let mut value_to_test = manifest.clone();
        value_to_test[key] = value;
        invalid.push(serde_json::to_vec(&value_to_test).unwrap());
    }
    let mut oversized = valid.clone();
    oversized.resize(256 * 1024 + 1, b' ');
    invalid.push(oversized);
    for manifest in invalid {
        let mut attempt = assets.clone();
        attempt.insert(".parts.json", Ok(manifest));
        let (result, requested) = fixture.update(attempt);
        assert!(result.is_err());
        assert_eq!(requested, [".sha256", "", ".parts.json"]);
        assert_eq!(fixture.active(), fixture.previous);
    }
}
