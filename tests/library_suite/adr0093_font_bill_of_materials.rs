use super::adr0084_ofl_short_and_project_docs::{NameRecord, font_records, standalone_font, utf16};
use super::json_schema::{cyclonedx_errors, is_iri_reference};
use ktav_fonts::tempfile::{self, TempDir};
use ktav_fonts::zip::{ZipArchive, ZipWriter, write::FileOptions};
use ktav_fonts::{
    DocumentRole, Library, LicenseKind, Origin,
    catalog::{
        ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
        install,
    },
    permissions::{PermissionUse, ProjectFont},
    sha256,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const OFL: &str = include_str!("../../src/catalog/ofl-1.1.txt");
const COPYRIGHT: Option<&str> = Some("Copyright 2024 Test Foundry");
const SPDX_OFL: Option<&str> = Some("SPDX-License-Identifier: OFL-1.1");
const NOTICE: &str = "This lists what ktav checked. It is not legal advice and does not guarantee that the use is permitted.";
const SCOPE: &str = "Fonts that Golem embedded or bundled, and fonts inside placed PDF figures. Text drawn as outlines and fonts inside SVG figures are not listed.";

/// Strings that only the user's own environment has. None may reach the output.
const MARK: &str = "zzprivate";

fn font(family: &str, copyright: Option<&str>, description: Option<&str>) -> Vec<u8> {
    let mut records = font_records(family, copyright, description, None);
    records.push((6, 1, utf16(&format!("{family}-Regular").replace(' ', ""))));
    standalone_font(&records, Some(0))
}

fn ofl_document() -> String {
    format!("Copyright 2024 Another Foundry\n\n{OFL}")
}

/// A workspace and a ktav library of its own.
struct Workspace {
    temp: TempDir,
}

impl Workspace {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = Self { temp };
        workspace.put("manifest.toml", "");
        workspace
    }

    fn root(&self) -> PathBuf {
        self.temp.path().join(format!("{MARK}-project"))
    }

    fn state(&self) -> PathBuf {
        self.temp.path().join("state")
    }

    fn library(&self) -> Library {
        Library::open(&self.state()).unwrap()
    }

    fn put(&self, path: &str, bytes: impl AsRef<[u8]>) -> &Self {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        self
    }

    fn permit(&self, path: &str, purpose: PermissionUse, basis: &str, documents: &[&str]) {
        let font = ProjectFont {
            path: path.into(),
            face: 0,
            sha256: sha256(&fs::read(self.root().join(path)).unwrap()),
        };
        let library = self.library();
        let report = library
            .check_project_license(&self.root(), &font, purpose, None)
            .unwrap();
        let terms = report.fonts[0].terms.as_ref();
        library
            .add_project_permission(
                &self.root(),
                &font,
                purpose,
                basis,
                &documents.iter().map(PathBuf::from).collect::<Vec<_>>(),
                terms.map(|terms| terms.digest.as_str()),
            )
            .unwrap();
    }

    /// Imports a copy of `bytes` from outside the workspace and returns its font ID.
    fn import(&self, bytes: &[u8]) -> String {
        let origin = self.temp.path().join(format!("{MARK}-origin"));
        fs::create_dir_all(&origin).unwrap();
        let source = origin.join("Imported.otf");
        let license = origin.join(format!("{MARK}-import-terms.txt"));
        fs::write(&source, bytes).unwrap();
        fs::write(&license, "Terms of the import").unwrap();
        self.library()
            .imports()
            .import(&source, &[license], &[])
            .unwrap()
            .remove(0)
            .id
    }

    fn run(&self, arguments: &[&str], input: &[u8]) -> Output {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("system-font-cache-home");
        let mut child = Command::new(env!("CARGO_BIN_EXE_ktav"))
            .env("HOME", &home)
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .args(["--json", "--state-dir"])
            .arg(self.state())
            .args(arguments)
            .args(["--project"])
            .arg(self.root())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The command may stop before it reads all of the input.
        let _ = child.stdin.take().unwrap().write_all(input);
        child.wait_with_output().unwrap()
    }

    fn bom_output(&self, input: &Value, options: &[&str]) -> Output {
        self.run(
            &[&["license", "bom"], options].concat(),
            input.to_string().as_bytes(),
        )
    }

    /// The bytes of the list, which must follow the CycloneDX schema.
    fn bom_bytes(&self, input: &Value, options: &[&str]) -> Vec<u8> {
        let output = self.bom_output(input, options);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        assert!(errors.is_empty(), "{errors}");
        let document = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(cyclonedx_errors(&document), [""; 0], "{document:#}");
        output.stdout
    }

    fn bom(&self, input: &Value) -> Value {
        serde_json::from_slice(&self.bom_bytes(input, &[])).unwrap()
    }

    /// The code of the error that stopped the command before it wrote anything.
    fn bom_error(&self, input: &Value, options: &[&str]) -> String {
        error_code(&self.bom_output(input, options))
    }

    /// The row of `license check --project` for a font of the input.
    fn check(&self, font: &Value) -> Value {
        let (format, usage) = match font["use"].as_str().unwrap() {
            "html-bundle" => ("html", "bundled"),
            "epub-bundle" => ("epub", "bundled"),
            _ => ("pdf", "embedded"),
        };
        let face = font["face"].to_string();
        let mut arguments = vec!["license", "check", "--format", format, "--font-use", usage];
        arguments.extend(["--font-path", font["path"].as_str().unwrap()]);
        arguments.extend([
            "--face",
            &face,
            "--sha256",
            font["sha256"].as_str().unwrap(),
        ]);
        if font["use"] == "pdf-whole" {
            arguments.push("--whole-font");
        }
        arguments.extend(font["id"].as_str());
        let output = self.run(&arguments, b"");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["fonts"][0].take()
    }

    /// Selects a catalog of `fonts`, each from a publisher of its own.
    fn catalog(&self, fonts: &[CatalogFont<'_>]) -> Vec<String> {
        self.catalog_with_url(fonts, None)
    }

    fn catalog_with_url(&self, fonts: &[CatalogFont<'_>], url: Option<&str>) -> Vec<String> {
        let archives: Vec<_> = fonts
            .iter()
            .map(|font| zip(&[("Font.otf", font.bytes), ("LICENSE.txt", OFL.as_bytes())]))
            .collect();
        let file = |index: usize, path: &str| InputFile {
            archive: format!("archive-{index}"),
            path: path.into(),
        };
        let inputs = Inputs {
            version: "7".into(),
            archives: archives
                .iter()
                .zip(fonts)
                .enumerate()
                .map(|(index, (archive, font))| {
                    let input = InputArchive {
                        source: font.source.into(),
                        release: format!("v{index}"),
                        url: format!("https://example.invalid/{index}.zip"),
                        sha256: sha256(archive),
                        format: ArchiveFormat::Zip,
                    };
                    (format!("archive-{index}"), input)
                })
                .collect(),
            fonts: fonts
                .iter()
                .enumerate()
                .map(|(index, font)| InputFont {
                    file: file(index, "Font.otf"),
                    license_kind: font.kind,
                    documents: vec![InputDocument {
                        file: file(index, "LICENSE.txt"),
                        role: DocumentRole::License,
                    }],
                })
                .collect(),
        };
        let built = self.temp.path().join("built.zip");
        build_with(&inputs, &built, |url| {
            let index = (0..archives.len())
                .find(|index| url == format!("https://example.invalid/{index}.zip"))
                .unwrap();
            Ok(archives[index].clone())
        })
        .unwrap();
        let snapshot = match url {
            Some(url) => with_source_url(&fs::read(&built).unwrap(), url),
            None => fs::read(&built).unwrap(),
        };
        fs::write(&built, &snapshot).unwrap();
        install(&self.state(), "7", &built, &sha256(&snapshot)).unwrap();
        fs::remove_file(&built).unwrap();
        let listed = self.library().search(None, Some(Origin::Catalog)).unwrap();
        fonts
            .iter()
            .map(|font| {
                listed
                    .iter()
                    .find(|entry| entry.source.as_deref() == Some(font.source))
                    .unwrap()
                    .id
                    .clone()
            })
            .collect()
    }
}

struct CatalogFont<'a> {
    source: &'a str,
    bytes: &'a [u8],
    kind: LicenseKind,
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        zip.start_file(*path, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A snapshot whose fonts have a source URL, which today's catalogs leave out.
fn with_source_url(snapshot: &[u8], url: &str) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(snapshot.to_vec())).unwrap();
    let members: Vec<(String, Vec<u8>)> = (0..archive.len())
        .map(|index| {
            let mut file = archive.by_index(index).unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            let name = file.name().to_owned();
            if name == "index.json" {
                let mut index: Value = serde_json::from_slice(&bytes).unwrap();
                for font in index["fonts"].as_array_mut().unwrap() {
                    font["source_url"] = url.into();
                }
                bytes = serde_json::to_vec(&index).unwrap();
            }
            (name, bytes)
        })
        .collect();
    zip(&members
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect::<Vec<_>>())
}

fn error_code(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    error["code"].as_str().unwrap().to_owned()
}

/// The input for one PDF, in the form that Golem writes.
fn pdf(fonts: &[Value], figures: &[Value]) -> Value {
    json!({
        "version": 1,
        "target": "pdf",
        "generator": { "name": "golem", "version": "1.2.3" },
        "artifact": { "name": "book.pdf", "sha256": sha256(b"artifact") },
        "fonts": fonts,
        "figureFonts": figures,
    })
}

fn entry(path: &str, bytes: &[u8], usage: &str) -> Value {
    json!({
        "target": "pdf", "role": "body", "path": path, "face": 0,
        "sha256": sha256(bytes), "use": usage, "documents": [],
    })
}

fn with_id(mut font: Value, id: &str) -> Value {
    font["id"] = id.into();
    font
}

fn figure(path: &str, names: &[&str]) -> Value {
    json!({ "figure": path, "sha256": sha256(b"figure"), "names": names })
}

fn components(bom: &Value) -> &[Value] {
    bom["components"].as_array().unwrap()
}

fn values<'a>(component: &'a Value, name: &str) -> Vec<&'a str> {
    component["properties"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|property| property["name"] == name)
        .map(|property| property["value"].as_str().unwrap())
        .collect()
}

/// The only component of a list.
fn single(bom: &Value) -> &Value {
    let [component] = components(bom) else {
        panic!("expected one component: {bom:#}");
    };
    component
}

fn font_ref(font: &Value) -> String {
    format!(
        "font:{}:{}:{}",
        font["sha256"].as_str().unwrap(),
        font["face"],
        font["use"].as_str().unwrap()
    )
}

/// A list with all four values, which CI also gives to cyclonedx-cli (A1).
#[test]
fn adr0093_i1_i3_a1_one_list_has_all_four_values() {
    let project = Workspace::new();
    let open = font("Open Serif", COPYRIGHT, SPDX_OFL);
    let plain = font("Plain", COPYRIGHT, None);
    let other = font("Other", COPYRIGHT, None);
    project
        .put("fonts/Open.otf", &open)
        .put("fonts/plain/Plain.otf", &plain)
        .put("fonts/other/Other.otf", &other);
    project.permit(
        "fonts/plain/Plain.otf",
        PermissionUse::PdfSubset,
        "Permission from the foundry",
        &[],
    );
    let input = pdf(
        &[
            entry("fonts/Open.otf", &open, "pdf-subset"),
            entry("fonts/plain/Plain.otf", &plain, "pdf-subset"),
            entry("fonts/other/Other.otf", &other, "pdf-subset"),
        ],
        &[figure("figures/chart.pdf", &["ABCDEF+Helvetica"])],
    );
    let bytes = project.bom_bytes(&input, &[]);
    fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("adr0093-four-values.cdx.json"),
        &bytes,
    )
    .unwrap();
    let bom: Value = serde_json::from_slice(&bytes).unwrap();

    assert_eq!(bom["bomFormat"], "CycloneDX");
    assert_eq!(bom["specVersion"], "1.6");
    assert_eq!(bom["version"], 1);
    assert!(bom.get("serialNumber").is_none());
    assert_eq!(
        bom["metadata"],
        json!({
            "tools": { "components": [
                { "type": "application", "name": "golem", "version": "1.2.3" },
                { "type": "application", "name": "ktav", "version": env!("CARGO_PKG_VERSION") },
            ] },
            "component": {
                "type": "file", "bom-ref": "artifact", "name": "book.pdf",
                "mime-type": "application/pdf",
                "hashes": [{ "alg": "SHA-256", "content": sha256(b"artifact") }],
            },
            "properties": [
                { "name": "ktav:target", "value": "pdf" },
                { "name": "ktav:notice", "value": NOTICE },
                { "name": "ktav:scope", "value": SCOPE },
            ],
        })
    );

    let by_name: BTreeMap<_, _> = components(&bom)
        .iter()
        .map(|component| (component["name"].as_str().unwrap(), component))
        .collect();
    let property = |name: &str, value: &str| json!({ "name": name, "value": value });
    let digest = |bytes: &[u8]| json!([{ "alg": "SHA-256", "content": sha256(bytes) }]);
    assert_eq!(
        *by_name["Open Serif Regular"],
        json!({
            "type": "file",
            "bom-ref": format!("font:{}:0:pdf-subset", sha256(&open)),
            "name": "Open Serif Regular",
            "version": "Version 1.0",
            "mime-type": "font/ttf",
            "hashes": digest(&open),
            "licenses": [{ "license": { "id": "OFL-1.1", "acknowledgement": "declared" } }],
            "copyright": "Copyright 2024 Test Foundry",
            "properties": [
                property("ktav:check", "checked"),
                property("ktav:basis", "embedded-license"),
                property("ktav:use", "pdf-subset"),
                property("ktav:file", "Open.otf"),
                property("ktav:face", "0"),
                property("ktav:postscript-name", "OpenSerif-Regular"),
                property("ktav:fs-type", "0"),
                property("ktav:rule", "https://openfontlicense.org/ofl-faq/"),
            ],
        })
    );
    assert_eq!(
        *by_name["Plain Regular"],
        json!({
            "type": "file",
            "bom-ref": format!("font:{}:0:pdf-subset", sha256(&plain)),
            "name": "Plain Regular",
            "version": "Version 1.0",
            "mime-type": "font/ttf",
            "hashes": digest(&plain),
            "properties": [
                property("ktav:check", "user-declared"),
                property("ktav:basis", "user-permission"),
                property("ktav:use", "pdf-subset"),
                property("ktav:file", "Plain.otf"),
                property("ktav:face", "0"),
                property("ktav:postscript-name", "Plain-Regular"),
                property("ktav:fs-type", "0"),
            ],
        })
    );
    assert_eq!(
        *by_name["Other Regular"],
        json!({
            "type": "file",
            "bom-ref": format!("font:{}:0:pdf-subset", sha256(&other)),
            "name": "Other Regular",
            "version": "Version 1.0",
            "mime-type": "font/ttf",
            "hashes": digest(&other),
            "properties": [
                property("ktav:check", "refused"),
                property("ktav:reason", "embedded_license_missing"),
                property("ktav:use", "pdf-subset"),
                property("ktav:file", "Other.otf"),
                property("ktav:face", "0"),
                property("ktav:postscript-name", "Other-Regular"),
                property("ktav:fs-type", "0"),
            ],
        })
    );
    assert_eq!(
        *by_name["ABCDEF+Helvetica"],
        json!({
            "type": "file",
            "bom-ref": format!("figure-font:{}:ABCDEF+Helvetica", sha256(b"figure")),
            "name": "ABCDEF+Helvetica",
            "properties": [
                property("ktav:check", "not-examined"),
                property("ktav:figure", "chart.pdf"),
                property("ktav:figure-sha256", &sha256(b"figure")),
            ],
        })
    );
    assert_eq!(components(&bom).len(), 4);
}

#[test]
fn adr0093_i1_the_schema_checker_finds_broken_documents() {
    let good = json!({
        "bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
        "components": [{
            "type": "file", "bom-ref": "a", "name": "A", "mime-type": "font/otf",
            "hashes": [{ "alg": "SHA-256", "content": sha256(b"a") }],
            "licenses": [{ "license": { "id": "OFL-1.1", "acknowledgement": "declared" } }],
            "externalReferences": [{ "type": "license", "url": "a%20b.txt" }],
            "properties": [{ "name": "ktav:check", "value": "checked" }],
        }],
    });
    assert_eq!(cyclonedx_errors(&good), [""; 0]);
    for (pointer, value) in [
        ("/bomFormat", json!("SPDX")),
        ("/version", json!(0)),
        ("/components/0/type", json!("font")),
        ("/components/0/name", json!(1)),
        ("/components/0/mime-type", json!("font")),
        ("/components/0/hashes/0/content", json!("00")),
        ("/components/0/hashes/0/alg", json!("sha256")),
        ("/components/0/licenses/0/license/id", json!("UFL-1.0")),
        (
            "/components/0/licenses/0/license/acknowledgement",
            json!("verified"),
        ),
        ("/components/0/externalReferences/0/url", json!("a b.txt")),
        ("/components/0/externalReferences/0/url", json!("100%.txt")),
        ("/components/0/properties/0/value", json!(0)),
        ("/components/0/properties/0", json!({ "other": "" })),
    ] {
        let mut broken = good.clone();
        *broken.pointer_mut(pointer).unwrap() = value;
        assert!(!cyclonedx_errors(&broken).is_empty(), "{pointer}");
    }
    let mut twice = good.clone();
    let component = twice["components"][0].clone();
    twice["components"].as_array_mut().unwrap().push(component);
    assert!(!cyclonedx_errors(&twice).is_empty());
    for (text, valid) in [
        ("", true),
        ("LICENSE-%E6%98%8E.txt", true),
        ("LICENSE-明.txt", true),
        ("https://example.test/a?b#c", true),
        ("a#b#c", false),
        ("1a:b", false),
        ("a[1].txt", false),
        ("a\\b", false),
        ("\u{202e}a", false),
    ] {
        assert_eq!(is_iri_reference(text), valid, "{text}");
    }
}

#[test]
fn adr0093_i1_i3_empty_input_writes_an_empty_list() {
    let project = Workspace::new();
    let mut input = pdf(&[], &[]);
    assert_eq!(project.bom(&input)["components"], json!([]));

    input["artifact"] = Value::Null;
    input["target"] = "html".into();
    let bom = project.bom(&input);
    assert!(bom["metadata"].get("component").is_none());
    assert_eq!(bom["metadata"]["properties"][0]["value"], "html");

    input["target"] = "epub".into();
    input["artifact"] = json!({ "name": "out/book.epub", "sha256": sha256(b"artifact") });
    let bom = project.bom(&input);
    assert_eq!(bom["metadata"]["component"]["name"], "book.epub");
    assert_eq!(
        bom["metadata"]["component"]["mime-type"],
        "application/epub+zip"
    );
}

#[test]
fn adr0093_i1_invalid_input_writes_nothing() {
    let project = Workspace::new();
    let bytes = font("Open", COPYRIGHT, SPDX_OFL);
    project.put("a.otf", &bytes);
    let good = pdf(
        &[entry("a.otf", &bytes, "pdf-subset")],
        &[figure("chart.pdf", &["A"])],
    );
    project.bom(&good);
    for (pointer, value) in [
        ("/version", json!(2)),
        ("/version", json!("1")),
        ("/target", json!("docx")),
        ("/target", json!("pdf:")),
        ("/target", json!("html")),
        ("/generator", json!("golem")),
        ("/artifact/sha256", json!("00")),
        ("/artifact/name", json!("")),
        ("/fonts", json!({})),
        ("/fonts/0/target", json!("pdf:other")),
        ("/fonts/0/use", json!("html-bundle")),
        ("/fonts/0/use", json!("print")),
        ("/fonts/0/face", json!(-1)),
        ("/figureFonts/0/sha256", json!("00")),
        ("/figureFonts/0/figure", json!("figures/..")),
        ("/figureFonts/0/names", json!("A")),
        ("/figureFonts", Value::Null),
    ] {
        let mut input = good.clone();
        *input.pointer_mut(pointer).unwrap() = value;
        assert_eq!(
            project.bom_error(&input, &[]),
            "invalid_bom_input",
            "{pointer}"
        );
    }
    for text in [&b""[..], b"{", b"[]", b"\xff"] {
        let output = project.run(&["license", "bom"], text);
        assert_eq!(error_code(&output), "invalid_bom_input");
    }
    // A later font and a target with the wrong use are also checked before any font is.
    let mut second = entry("missing.otf", &bytes, "pdf-subset");
    second["target"] = "pdf-screen".into();
    let input = pdf(&[entry("../a.otf", &bytes, "pdf-subset"), second], &[]);
    assert_eq!(project.bom_error(&input, &[]), "invalid_bom_input");

    // Errors of the decision itself keep their codes.
    let input = pdf(&[entry("../a.otf", &bytes, "pdf-subset")], &[]);
    assert_eq!(project.bom_error(&input, &[]), "invalid_project_path");
    fs::remove_file(project.root().join("manifest.toml")).unwrap();
    assert_eq!(
        project.bom_error(&pdf(&[], &[]), &[]),
        "project_manifest_not_found"
    );
}

#[test]
fn adr0093_i1_every_target_accepts_its_uses() {
    let project = Workspace::new();
    let bytes = font("Open", COPYRIGHT, SPDX_OFL);
    project.put("a.otf", &bytes);
    for (target, usage) in [
        ("pdf", "pdf-whole"),
        ("pdf:print", "pdf-subset"),
        ("pdf-screen", "pdf-subset"),
        ("html", "html-bundle"),
        ("epub", "epub-bundle"),
    ] {
        let mut input = pdf(&[entry("a.otf", &bytes, usage)], &[]);
        input["target"] = target.into();
        input["fonts"][0]["target"] = target.into();
        let bom = project.bom(&input);
        assert_eq!(values(single(&bom), "ktav:check"), ["checked"]);
        assert_eq!(values(single(&bom), "ktav:use"), [usage]);
        assert_eq!(bom["metadata"]["properties"][0]["value"], target);
    }
}

#[test]
fn adr0093_i3_roles_share_a_component_and_uses_do_not() {
    let project = Workspace::new();
    let bytes = font("Open", COPYRIGHT, SPDX_OFL);
    project.put("a.otf", &bytes);
    let body = entry("a.otf", &bytes, "pdf-subset");
    let mut heading = body.clone();
    heading["role"] = "heading".into();
    let bom = project.bom(&pdf(&[body.clone(), heading], &[]));
    assert_eq!(values(single(&bom), "ktav:file"), ["a.otf"]);

    let whole = entry("a.otf", &bytes, "pdf-whole");
    let bom = project.bom(&pdf(&[body, whole], &[]));
    let uses: Vec<_> = components(&bom)
        .iter()
        .flat_map(|component| values(component, "ktav:use"))
        .collect();
    assert_eq!(uses, ["pdf-subset", "pdf-whole"]);
}

#[test]
fn adr0093_i4_i5_a_copy_that_needs_a_permission_decides() {
    let project = Workspace::new();
    let bytes = font("Plain", COPYRIGHT, None);
    project
        .put("with/Plain.otf", &bytes)
        .put("with/LICENSE-Plain.txt", ofl_document())
        .put("without/Copy.otf", &bytes);
    project.permit("without/Copy.otf", PermissionUse::PdfSubset, "Asked", &[]);
    let bom = project.bom(&pdf(
        &[
            entry("with/Plain.otf", &bytes, "pdf-subset"),
            entry("without/Copy.otf", &bytes, "pdf-subset"),
        ],
        &[],
    ));
    let component = single(&bom);
    assert_eq!(values(component, "ktav:check"), ["user-declared"]);
    assert_eq!(values(component, "ktav:basis"), ["user-permission"]);
    assert_eq!(values(component, "ktav:file"), ["Copy.otf", "Plain.otf"]);
    for field in ["licenses", "copyright", "externalReferences"] {
        assert!(component.get(field).is_none(), "{field}");
    }
    assert!(values(component, "ktav:rule").is_empty());
}

#[test]
fn adr0093_i2_i3_copies_with_the_same_result_list_every_basis() {
    let project = Workspace::new();
    let bytes = font("Open", COPYRIGHT, SPDX_OFL);
    project
        .put("plain/Open.otf", &bytes)
        .put("with/Open.otf", &bytes)
        .put("with/LICENSE-Open.txt", ofl_document());
    let fonts = [
        entry("plain/Open.otf", &bytes, "pdf-subset"),
        entry("with/Open.otf", &bytes, "pdf-subset"),
    ];
    let bytes = project.bom_bytes(&pdf(&fonts, &[]), &[]);
    let reversed = [fonts[1].clone(), fonts[0].clone()];
    assert_eq!(project.bom_bytes(&pdf(&reversed, &[]), &[]), bytes);
    let bom = serde_json::from_slice(&bytes).unwrap();
    let component = single(&bom);
    assert_eq!(values(component, "ktav:check"), ["checked"]);
    assert_eq!(
        values(component, "ktav:basis"),
        ["embedded-license", "project-document"]
    );
    assert_eq!(
        component["externalReferences"],
        json!([{
            "type": "license", "url": "LICENSE-Open.txt",
            "comment": "Read by ktav in the project. Not attached to this artifact.",
            "hashes": [{ "alg": "SHA-256", "content": sha256(ofl_document().as_bytes()) }],
        }])
    );
}

#[cfg(target_os = "macos")]
#[test]
fn adr0093_i4_macos_fonts_need_their_id() {
    let project = Workspace::new();
    let path = Path::new("/System/Library/Fonts/Helvetica.ttc");
    let bytes = fs::read(path).unwrap();
    project.put("Helvetica.ttc", &bytes);
    let system = project
        .library()
        .search(Some("Helvetica"), Some(Origin::System))
        .unwrap()
        .into_iter()
        .find(|font| font.path == path && font.face == 0)
        .unwrap();
    let plain = entry("Helvetica.ttc", &bytes, "pdf-subset");
    let selected = with_id(plain.clone(), &system.id);

    let bom = project.bom(&pdf(std::slice::from_ref(&selected), &[]));
    let component = single(&bom);
    assert_eq!(project.check(&selected)["selection"]["status"], "enabled");
    assert_eq!(values(component, "ktav:check"), ["checked"]);
    assert_eq!(values(component, "ktav:basis"), ["macos-license"]);
    assert_eq!(component["mime-type"], "font/collection");
    assert_eq!(
        component["licenses"],
        json!([{ "license": {
            "name": "macOS Software License Agreement", "acknowledgement": "declared",
        } }])
    );
    assert!(component.get("supplier").is_none());
    assert!(!bom.to_string().contains(&system.id));
    assert!(!bom.to_string().contains("/System/"));

    let row = project.check(&plain);
    let bom = project.bom(&pdf(&[plain], &[]));
    assert_ne!(row["selection"]["status"], "enabled");
    assert_eq!(values(single(&bom), "ktav:check"), ["refused"]);
    assert_eq!(
        values(single(&bom), "ktav:reason"),
        [row["selection"]["reason"].as_str().unwrap()]
    );
}

#[test]
fn adr0093_i4_a_font_without_its_id_has_the_result_of_license_check() {
    let project = Workspace::new();
    let bytes = font("Plain", COPYRIGHT, None);
    project.put("a.otf", &bytes);
    let plain = entry("a.otf", &bytes, "pdf-subset");
    let id = project.import(&bytes);
    for font in [plain.clone(), with_id(plain, &id)] {
        let row = project.check(&font);
        let bom = project.bom(&pdf(&[font], &[]));
        assert_eq!(values(single(&bom), "ktav:check"), ["refused"]);
        assert_eq!(
            values(single(&bom), "ktav:reason"),
            [row["selection"]["reason"].as_str().unwrap()]
        );
    }
}

#[test]
fn adr0093_i1_i3_different_catalog_editions_have_no_supplier() {
    let project = Workspace::new();
    let bytes = font("Listed", COPYRIGHT, None);
    let edition = |source| CatalogFont {
        source,
        bytes: &bytes,
        kind: LicenseKind::Ofl11,
    };
    let ids = project.catalog(&[edition("First Press"), edition("Second Press")]);
    project.put("a.otf", &bytes).put("copy/a.otf", &bytes);
    let first = with_id(entry("a.otf", &bytes, "pdf-subset"), &ids[0]);
    let second = with_id(entry("copy/a.otf", &bytes, "pdf-subset"), &ids[1]);

    let bom = project.bom(&pdf(std::slice::from_ref(&first), &[]));
    assert_eq!(single(&bom)["supplier"], json!({ "name": "First Press" }));
    assert_eq!(values(single(&bom), "ktav:basis"), ["catalog"]);
    assert!(single(&bom).get("externalReferences").is_none());
    assert_eq!(
        bom["metadata"]["properties"][1],
        json!({ "name": "ktav:catalog-version", "value": "7" })
    );
    assert!(!bom.to_string().contains(&ids[0]));

    let bom = project.bom(&pdf(&[first, second], &[]));
    assert!(single(&bom).get("supplier").is_none());

    // Without an ID, ktav cannot tell the editions apart.
    let input = pdf(&[entry("a.otf", &bytes, "pdf-subset")], &[]);
    assert_eq!(project.bom_error(&input, &[]), "ambiguous_font");
}

#[test]
fn adr0093_i1_a_catalog_url_replaces_the_supplier() {
    let project = Workspace::new();
    let bytes = font("Listed", COPYRIGHT, None);
    let edition = CatalogFont {
        source: "First Press",
        bytes: &bytes,
        kind: LicenseKind::Ofl11,
    };
    project.catalog_with_url(&[edition], Some("https://example.test/a|b%20c"));
    project.put("a.otf", &bytes);
    let bom = project.bom(&pdf(&[entry("a.otf", &bytes, "pdf-subset")], &[]));
    assert!(single(&bom).get("supplier").is_none());
    assert_eq!(
        single(&bom)["externalReferences"],
        json!([{ "type": "distribution", "url": "https://example.test/a%7Cb%20c" }])
    );
}

#[test]
fn adr0093_i4_a_registered_font_matches_the_catalog_by_its_documents() {
    let project = Workspace::new();
    let bytes = font("Listed", COPYRIGHT, None);
    project.catalog(&[CatalogFont {
        source: "First Press",
        bytes: &bytes,
        kind: LicenseKind::Ofl11,
    }]);
    let registered = project.temp.path().join(format!("{MARK}-registered"));
    fs::create_dir_all(&registered).unwrap();
    fs::write(registered.join("l.otf"), &bytes).unwrap();
    fs::write(registered.join("terms.txt"), OFL).unwrap();
    let library = project.library();
    library.local().register(&registered).unwrap();
    let id = library.search(None, Some(Origin::Local)).unwrap()[0]
        .id
        .clone();
    library
        .set_license(&id, &registered.join("terms.txt"))
        .unwrap();

    project.put("a.otf", &bytes);
    let selected = with_id(entry("a.otf", &bytes, "pdf-subset"), &id);
    assert_eq!(project.check(&selected)["selection"]["status"], "enabled");
    let bom = project.bom(&pdf(&[selected], &[]));
    assert_eq!(values(single(&bom), "ktav:basis"), ["catalog"]);
    assert_eq!(single(&bom)["supplier"], json!({ "name": "First Press" }));
    assert!(!bom.to_string().contains(MARK) && !bom.to_string().contains(&id));
}

#[test]
fn adr0093_i1_a_changed_permission_document_writes_nothing() {
    let project = Workspace::new();
    let bytes = font("Plain", COPYRIGHT, None);
    project
        .put("fonts/a.otf", &bytes)
        .put("contract.txt", "Before");
    project.permit(
        "fonts/a.otf",
        PermissionUse::PdfSubset,
        "Contract",
        &["contract.txt"],
    );
    let input = pdf(&[entry("fonts/a.otf", &bytes, "pdf-subset")], &[]);
    project.bom(&input);
    project.put("contract.txt", "After");
    assert_eq!(project.bom_error(&input, &[]), "license_document_changed");
}

#[test]
fn adr0093_i1_document_names_become_iri_references() {
    let project = Workspace::new();
    let bytes = font("Open", COPYRIGHT, None);
    project.put("a.otf", &bytes);
    // A document names the font when its key starts the name of the font.
    let named = [
        "LICENSE-O p%e#n.txt",
        "LICENSE-Op[en].明朝",
        "LICENSE-Open.txt",
    ];
    for name in named {
        project.put(name, ofl_document());
    }
    let bom = project.bom(&pdf(&[entry("a.otf", &bytes, "pdf-subset")], &[]));
    let urls: BTreeSet<_> = single(&bom)["externalReferences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reference| reference["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        urls,
        BTreeSet::from([
            "LICENSE-O%20p%25e%23n.txt",
            "LICENSE-Op%5Ben%5D.%E6%98%8E%E6%9C%9D",
            "LICENSE-Open.txt",
        ])
    );
}

#[test]
fn adr0093_i3_figure_fonts_are_listed_by_figure_and_name() {
    let project = Workspace::new();
    let mut other = figure("figures/other.pdf", &["A"]);
    other["sha256"] = sha256(b"other").into();
    let bom = project.bom(&pdf(
        &[],
        &[
            figure("figures/b.pdf", &["B", "A", "A"]),
            figure("copies/a.pdf", &["A"]),
            figure("figures/none.pdf", &[]),
            other,
        ],
    ));
    let found: BTreeSet<_> = components(&bom)
        .iter()
        .map(|component| {
            assert_eq!(values(component, "ktav:check"), ["not-examined"]);
            (
                values(component, "ktav:figure-sha256"),
                component["name"].as_str().unwrap(),
                values(component, "ktav:figure"),
            )
        })
        .collect();
    let (shared, different) = (sha256(b"figure"), sha256(b"other"));
    assert_eq!(
        found,
        BTreeSet::from([
            (vec![shared.as_str()], "A", vec!["a.pdf", "b.pdf"]),
            (vec![shared.as_str()], "B", vec!["b.pdf"]),
            (vec![different.as_str()], "A", vec!["other.pdf"]),
        ])
    );
    assert_eq!(components(&bom).len(), 3);
}

#[test]
fn adr0093_i3_unreadable_fonts_have_their_file_name() {
    let project = Workspace::new();
    project.put("fonts/broken.otf", "not a font");
    let changed = font("Changed", COPYRIGHT, SPDX_OFL);
    project.put("fonts/changed.otf", &changed);
    for (path, bytes, reason) in [
        ("fonts/broken.otf", &b"not a font"[..], "invalid_font"),
        ("fonts/missing.otf", b"missing", "font_unavailable"),
        ("fonts/changed.otf", b"before the change", "font_changed"),
    ] {
        let bom = project.bom(&pdf(&[entry(path, bytes, "pdf-subset")], &[]));
        let name = path.strip_prefix("fonts/").unwrap();
        let property = |name: &str, value: &str| json!({ "name": name, "value": value });
        assert_eq!(
            *single(&bom),
            json!({
                "type": "file",
                "bom-ref": format!("font:{}:0:pdf-subset", sha256(bytes)),
                "name": name,
                "hashes": [{ "alg": "SHA-256", "content": sha256(bytes) }],
                "properties": [
                    property("ktav:check", "refused"),
                    property("ktav:reason", reason),
                    property("ktav:use", "pdf-subset"),
                    property("ktav:file", name),
                    property("ktav:face", "0"),
                ],
            })
        );
    }
}

/// Every set of at most three fonts of `pool`.
fn sets(pool: &[Value]) -> Vec<Vec<Value>> {
    (0..1usize << pool.len())
        .filter(|mask| mask.count_ones() <= 3)
        .map(|mask| {
            pool.iter()
                .enumerate()
                .filter(|(index, _)| mask >> index & 1 == 1)
                .map(|(_, font)| font.clone())
                .collect()
        })
        .collect()
}

#[test]
fn adr0093_i3_i4_i5_i6_sets_of_fonts_agree_with_license_check() {
    let project = Workspace::new();
    let plain = font("Plain", COPYRIGHT, None);
    let open = font("Open", COPYRIGHT, SPDX_OFL);
    let listed = font("Listed", COPYRIGHT, None);
    project
        .put("doc/p.otf", &plain)
        .put("doc/LICENSE-Plain.txt", ofl_document())
        .put("permit/p.otf", &plain)
        .put("bare/p.otf", &plain)
        .put("open/o.otf", &open)
        .put("open-doc/o.otf", &open)
        .put("open-doc/LICENSE-Open.txt", ofl_document())
        .put("listed/l.otf", &listed);
    project.permit("permit/p.otf", PermissionUse::PdfSubset, "Asked", &[]);
    project.catalog(&[CatalogFont {
        source: "First Press",
        bytes: &listed,
        kind: LicenseKind::Ofl11,
    }]);
    let import = project.import(&open);
    let pool = [
        entry("doc/p.otf", &plain, "pdf-subset"),
        entry("permit/p.otf", &plain, "pdf-subset"),
        entry("bare/p.otf", &plain, "pdf-subset"),
        entry("missing/p.otf", &plain, "pdf-subset"),
        entry("permit/p.otf", &plain, "pdf-whole"),
        entry("open/o.otf", &open, "pdf-subset"),
        entry("open-doc/o.otf", &open, "pdf-subset"),
        with_id(entry("open/o.otf", &open, "pdf-subset"), &import),
        entry("listed/l.otf", &listed, "pdf-subset"),
    ];
    let rows: BTreeMap<String, Value> = pool
        .iter()
        .map(|font| (font.to_string(), project.check(font)))
        .collect();
    let enabled = |font: &Value| rows[&font.to_string()]["selection"]["status"] == "enabled";
    let permitted =
        |font: &Value| rows[&font.to_string()]["selection_basis"] == "manual_permission";
    assert_eq!(pool.iter().filter(|font| enabled(font)).count(), 6);
    assert_eq!(pool.iter().filter(|font| permitted(font)).count(), 1);

    for fonts in sets(&pool) {
        let input = pdf(&fonts, &[]);
        let bytes = project.bom_bytes(&input, &[]);
        let bom: Value = serde_json::from_slice(&bytes).unwrap();
        let groups = fonts.iter().fold(
            BTreeMap::<String, Vec<&Value>>::new(),
            |mut groups, font| {
                groups.entry(font_ref(font)).or_default().push(font);
                groups
            },
        );
        // I3: one component for each edition and use, in the order of bom-ref.
        let refs: Vec<_> = components(&bom)
            .iter()
            .map(|component| component["bom-ref"].as_str().unwrap())
            .collect();
        assert!(refs.iter().eq(groups.keys()), "{refs:?}");
        for component in components(&bom) {
            let group = &groups[component["bom-ref"].as_str().unwrap()];
            let check = values(component, "ktav:check");
            // I4, I5
            let expected = if !group.iter().all(|font| enabled(font)) {
                "refused"
            } else if group.iter().any(|font| permitted(font)) {
                "user-declared"
            } else {
                "checked"
            };
            assert_eq!(check, [expected], "{group:?}");
            let reasons: BTreeSet<_> = group
                .iter()
                .filter_map(|font| rows[&font.to_string()]["selection"]["reason"].as_str())
                .collect();
            let found = values(component, "ktav:reason");
            assert!(found.iter().eq(reasons.iter()), "{found:?} {reasons:?}");
        }
        // I6
        if fonts.iter().all(enabled) {
            assert_eq!(project.bom_bytes(&input, &["--require-approved"]), bytes);
        } else {
            assert_eq!(
                project.bom_error(&input, &["--require-approved"]),
                "font_not_approved"
            );
        }
    }
}

#[test]
fn adr0093_i2_the_order_of_the_input_does_not_matter() {
    let project = Workspace::new();
    let plain = font("Plain", COPYRIGHT, None);
    let open = font("Open", COPYRIGHT, SPDX_OFL);
    project
        .put("a/p.otf", &plain)
        .put("b/p.otf", &plain)
        .put("o.otf", &open);
    let fonts = [
        entry("a/p.otf", &plain, "pdf-subset"),
        entry("b/p.otf", &plain, "pdf-subset"),
        entry("o.otf", &open, "pdf-subset"),
        entry("o.otf", &open, "pdf-whole"),
    ];
    let figures = [
        figure("b.pdf", &["A", "B"]),
        figure("a.pdf", &["B"]),
        figure("c.pdf", &["C", "A"]),
        figure("b.pdf", &["D"]),
    ];
    let expected = project.bom_bytes(&pdf(&fonts, &figures), &[]);
    assert_eq!(project.bom_bytes(&pdf(&fonts, &figures), &[]), expected);
    for order in permutations(fonts.len()) {
        let fonts: Vec<_> = order.iter().map(|&index| fonts[index].clone()).collect();
        let mut figures: Vec<_> = order.iter().map(|&index| figures[index].clone()).collect();
        for figure in &mut figures {
            figure["names"].as_array_mut().unwrap().reverse();
        }
        assert_eq!(project.bom_bytes(&pdf(&fonts, &figures), &[]), expected);
    }
}

fn permutations(length: usize) -> Vec<Vec<usize>> {
    (0..length).fold(vec![Vec::new()], |orders, next| {
        orders
            .iter()
            .flat_map(|order: &Vec<usize>| {
                (0..=order.len()).map(move |at| {
                    let mut order = order.clone();
                    order.insert(at, next);
                    order
                })
            })
            .collect()
    })
}

#[test]
fn adr0093_i4_i6_require_approved_stops_at_one_refused_font() {
    let project = Workspace::new();
    let open = font("Open", COPYRIGHT, SPDX_OFL);
    let plain = font("Plain", COPYRIGHT, None);
    project.put("o.otf", &open).put("p/p.otf", &plain);
    let fonts = [
        entry("o.otf", &open, "pdf-subset"),
        entry("p/p.otf", &plain, "pdf-subset"),
    ];
    let approved = project.bom_bytes(&pdf(&fonts[..1], &[]), &["--require-approved"]);
    assert_eq!(approved, project.bom_bytes(&pdf(&fonts[..1], &[]), &[]));

    let input = pdf(&fonts, &[]);
    let checks: BTreeSet<_> = components(&project.bom(&input))
        .iter()
        .flat_map(|component| values(component, "ktav:check"))
        .map(str::to_owned)
        .collect();
    assert_eq!(checks, ["checked".into(), "refused".into()].into());
    let output = project.bom_output(&input, &["--require-approved"]);
    let message = String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(error_code(&output), "font_not_approved");
    assert!(
        message.contains("p/p.otf (embedded_license_missing)"),
        "{message}"
    );

    // Figures are not examined, so they do not stop the command.
    let input = pdf(&[], &[figure("a.pdf", &["A"])]);
    project.bom_bytes(&input, &["--require-approved"]);
}

#[test]
fn adr0093_i7_private_values_stay_out_of_the_list() {
    let project = Workspace::new();
    let private = |field: &str| format!("{MARK} {field} No. 12-345, Taro Yamada");
    let secret = |family: &str| {
        let mut records: Vec<NameRecord> = font_records(
            family,
            Some(&private("copyright")),
            Some(&private("terms")),
            None,
        );
        records.push((3, 1, utf16(&private("identifier"))));
        standalone_font(&records, Some(0))
    };
    let declared = secret("Declared");
    let refused = secret("Refused");
    let open = font("Open", COPYRIGHT, SPDX_OFL);
    let (declared_path, refused_path, open_path, contract) = (
        format!("{MARK}-folder/declared/d.otf"),
        format!("{MARK}-folder/refused/r.otf"),
        format!("{MARK}-folder/open/o.otf"),
        format!("{MARK}-contract.txt"),
    );
    project
        .put(&declared_path, &declared)
        .put(&refused_path, &refused)
        .put(&open_path, &open)
        .put(&contract, private("contract"));
    project.permit(
        &declared_path,
        PermissionUse::PdfSubset,
        &private("basis"),
        &[&contract],
    );
    let import = project.import(&open);
    project
        .library()
        .set_source_url(&import, Some(&format!("https://{MARK}.test/")))
        .unwrap();

    let mut input = pdf(
        &[
            entry(&declared_path, &declared, "pdf-subset"),
            entry(&refused_path, &refused, "pdf-subset"),
            with_id(entry(&open_path, &open, "pdf-subset"), &import),
        ],
        &[figure(&format!("{MARK}-folder/chart.pdf"), &["A"])],
    );
    input["artifact"]["name"] = format!("/{MARK}-folder/book.pdf").into();
    let text = String::from_utf8(project.bom_bytes(&input, &[])).unwrap();
    let permission = &ktav_fonts::permissions::list(&project.root()).unwrap()[0];
    let root = project.root().canonicalize().unwrap();
    for hidden in [
        MARK,
        "12-345",
        "Taro",
        &import,
        &permission.id,
        &permission.documents[0].sha256,
        root.to_str().unwrap(),
        "import-",
    ] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    let bom: Value = serde_json::from_str(&text).unwrap();
    let checks: BTreeSet<_> = components(&bom)
        .iter()
        .flat_map(|component| values(component, "ktav:check"))
        .collect();
    assert_eq!(
        checks,
        ["checked", "not-examined", "refused", "user-declared"].into()
    );
}

#[test]
fn adr0093_i8_every_license_is_declared() {
    let project = Workspace::new();
    let kinds = [
        (LicenseKind::Ofl11, Some("OFL-1.1")),
        (LicenseKind::Mit, Some("MIT")),
        (LicenseKind::Apache20, Some("Apache-2.0")),
        (LicenseKind::Ipa10, Some("IPA")),
        (LicenseKind::CcBy40, Some("CC-BY-4.0")),
        (LicenseKind::CcByNd40, Some("CC-BY-ND-4.0")),
        (LicenseKind::Cc010, Some("CC0-1.0")),
        (LicenseKind::Bsd2Clause, Some("BSD-2-Clause")),
        (LicenseKind::Bsd3Clause, Some("BSD-3-Clause")),
        (LicenseKind::Mpl20, Some("MPL-2.0")),
        (LicenseKind::Ufl10, Some("Ubuntu-font-1.0")),
        (LicenseKind::Other, None),
    ];
    let fonts: Vec<_> = kinds
        .iter()
        .map(|(kind, _)| font(&format!("Kind {kind:?}"), COPYRIGHT, None))
        .collect();
    let sources: Vec<_> = kinds
        .iter()
        .map(|(kind, _)| format!("Press {kind:?}"))
        .collect();
    let listed: Vec<_> = kinds
        .iter()
        .zip(&fonts)
        .zip(&sources)
        .map(|(((kind, _), bytes), source)| CatalogFont {
            source,
            bytes,
            kind: *kind,
        })
        .collect();
    project.catalog(&listed);
    let mut input = pdf(&[], &[]);
    input["target"] = "html".into();
    input["fonts"] = fonts
        .iter()
        .enumerate()
        .map(|(index, bytes)| {
            let path = format!("{index}/f.otf");
            project.put(&path, bytes);
            let mut font = entry(&path, bytes, "html-bundle");
            font["target"] = "html".into();
            font
        })
        .collect();
    let bom = project.bom(&input);
    for ((_, id), bytes) in kinds.iter().zip(&fonts) {
        let component = components(&bom)
            .iter()
            .find(|component| component["hashes"][0]["content"] == sha256(bytes))
            .unwrap();
        match id {
            Some(id) => {
                assert_eq!(values(component, "ktav:check"), ["checked"], "{id}");
                assert_eq!(
                    component["licenses"],
                    json!([{ "license": { "id": id, "acknowledgement": "declared" } }])
                );
                assert!(!values(component, "ktav:rule").is_empty(), "{id}");
            }
            None => {
                assert_eq!(values(component, "ktav:check"), ["refused"]);
                assert!(component.get("licenses").is_none());
                assert!(component.get("supplier").is_none());
            }
        }
    }
    assert!(!bom.to_string().contains("concluded"));
}

#[test]
fn adr0093_i5_i8_a_permission_for_a_known_license_is_user_declared() {
    let project = Workspace::new();
    let bytes = font(
        "Permissive",
        COPYRIGHT,
        Some("SPDX-License-Identifier: Apache-2.0"),
    );
    project.put("a.otf", &bytes);
    project.permit("a.otf", PermissionUse::PdfSubset, "Read the terms", &[]);
    let bom = project.bom(&pdf(&[entry("a.otf", &bytes, "pdf-subset")], &[]));
    let component = single(&bom);
    assert_eq!(values(component, "ktav:check"), ["user-declared"]);
    assert_eq!(values(component, "ktav:basis"), ["user-permission"]);
    assert_eq!(
        component["licenses"],
        json!([{ "license": { "id": "Apache-2.0", "acknowledgement": "declared" } }])
    );
    assert!(component.get("copyright").is_none());
    assert!(values(component, "ktav:rule").is_empty());
}

#[test]
fn adr0093_a2_the_catalog_does_not_change_the_name_of_a_font() {
    let project = Workspace::new();
    let bytes = font("Listed", COPYRIGHT, None);
    project
        .put("a.otf", &bytes)
        .put("LICENSE-Listed.txt", ofl_document());
    let input = pdf(&[entry("a.otf", &bytes, "pdf-subset")], &[]);
    let before = project.bom(&input);
    project.catalog(&[CatalogFont {
        source: "First Press",
        bytes: &bytes,
        kind: LicenseKind::Ofl11,
    }]);
    let after = project.bom(&input);
    assert_eq!(values(single(&before), "ktav:basis"), ["project-document"]);
    assert_eq!(values(single(&after), "ktav:basis"), ["catalog"]);
    for bom in [&before, &after] {
        assert_eq!(single(bom)["name"], "Listed Regular");
        assert_eq!(single(bom)["version"], "Version 1.0");
        assert_eq!(
            values(single(bom), "ktav:postscript-name"),
            ["Listed-Regular"]
        );
    }
}

#[test]
fn adr0093_help_describes_the_command() {
    let help = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_ktav"))
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    let text = help(&["license", "bom", "--help"]);
    assert_eq!(help(&["help", "license", "bom"]), text);
    assert!(
        text.starts_with(
            "Write a bill of materials for the fonts in one output\n\n\
             Reads the output's fonts as JSON from standard input and writes CycloneDX 1.6 JSON to standard output.\n\n\
             Usage: ktav license bom [OPTIONS] --project <PROJECT>\n\n\
             Options:\n"
        ),
        "{text}"
    );
    let order = [
        "--project",
        "--require-approved",
        "--state-dir",
        "--catalog-dir",
    ]
    .map(|option| text.find(&format!("      {option}")).unwrap());
    assert!(order.is_sorted(), "{text}");
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for option in [
        "--project <PROJECT> Folder of the Golem workspace, the one that contains manifest.toml",
        "--require-approved Write nothing and fail if any font is not approved for its use",
        "--state-dir <DIR>",
        "--catalog-dir <DIR>",
        "-h, --help Print help",
    ] {
        assert!(words.contains(option), "{option}: {text}");
    }
    let listed = help(&["license", "--help"]);
    assert!(
        listed.contains("Write a bill of materials for the fonts in one output\n"),
        "{listed}"
    );
}
