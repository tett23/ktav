use super::adr0084_ofl_short_and_project_docs::{
    NameRecord, build_collection, check_project_cli, font_records, standalone_font, utf16,
};
use ktav_fonts::tempfile::{self, TempDir};
use ktav_fonts::zip::{ZipWriter, write::FileOptions};
use ktav_fonts::{
    DocumentRole, Error, Library, LicenseKind,
    catalog::{
        self, ArchiveFormat, InputArchive, InputDocument, InputFile, InputFont, Inputs, build_with,
    },
    permissions::{self, Permission, PermissionUse, ProjectFont},
    sha256,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    path::PathBuf,
    process::{Command, Output},
};

const OFL: &str = include_str!("../../src/catalog/ofl-1.1.txt");
const APACHE: &str = include_str!("../../src/catalog/licenses/Apache-2.0.txt");
const GPL: &str = include_str!("../../src/catalog/licenses/GPL-2.0-only.txt");
const PROHIBITED: &str = "Commercial use, redistribution and embedding are prohibited.";
const FREE: &str = "Free for commercial use. Embedding in PDF documents is permitted.";
const COPYRIGHT: Option<&str> = Some("Copyright 2024 Test Foundry");
const APACHE_NOTICE: &str = "Licensed under the Apache License, Version 2.0";
const APACHE_URL: &str = "http://www.apache.org/licenses/LICENSE-2.0";
const FAQ_URLS: [&str; 3] = [
    "http://scripts.sil.org/OFL",
    "https://scripts.sil.org/OFL",
    "https://openfontlicense.org",
];
const PDF: PermissionUse = PermissionUse::PdfSubset;

fn faq_notice(url: &str) -> String {
    format!(
        "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: {url}"
    )
}

fn ofl_document() -> String {
    format!("Copyright 2024 Another Foundry\n\n{OFL}")
}

/// A workspace with fonts and documents in `fonts/`, and an empty ktav library.
struct Workspace {
    temp: TempDir,
}

impl Workspace {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("project/fonts")).unwrap();
        fs::write(temp.path().join("project/manifest.toml"), "").unwrap();
        Self { temp }
    }

    fn root(&self) -> PathBuf {
        self.temp.path().join("project")
    }

    fn state(&self) -> PathBuf {
        self.temp.path().join("state")
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) -> &Self {
        fs::write(self.root().join("fonts").join(name), bytes).unwrap();
        self
    }

    fn remove(&self, name: &str) -> &Self {
        fs::remove_file(self.root().join("fonts").join(name)).unwrap();
        self
    }

    fn font(&self, name: &str) -> ProjectFont {
        ProjectFont {
            path: format!("fonts/{name}").into(),
            face: 0,
            sha256: sha256(&fs::read(self.root().join("fonts").join(name)).unwrap()),
        }
    }

    fn check_for(&self, name: &str, purpose: PermissionUse) -> Value {
        let report = Library::open(&self.state())
            .unwrap()
            .check_project_license(&self.root(), &self.font(name), purpose, None)
            .unwrap();
        serde_json::to_value(report).unwrap()["fonts"][0].clone()
    }

    fn check(&self, name: &str) -> Value {
        self.check_for(name, PDF)
    }

    fn add(&self, name: &str, terms: Option<&str>) -> Result<Permission, Error> {
        self.add_for(name, PDF, terms)
    }

    fn add_for(
        &self,
        name: &str,
        purpose: PermissionUse,
        terms: Option<&str>,
    ) -> Result<Permission, Error> {
        Library::open(&self.state())
            .unwrap()
            .add_project_permission(
                &self.root(),
                &self.font(name),
                purpose,
                "Read the terms on 2026-12-30.",
                &[],
                terms,
            )
    }

    fn saved(&self) -> usize {
        permissions::list(&self.root()).unwrap().len()
    }
}

fn font(family: &str, description: Option<&str>, url: Option<&str>) -> Vec<u8> {
    standalone_font(&font_records(family, COPYRIGHT, description, url), Some(0))
}

fn reason_code(row: &Value) -> &str {
    row["selection"]["reason"].as_str().unwrap_or("")
}

fn enabled(row: &Value) -> bool {
    row["selection"]["status"] == "enabled"
}

fn digest(row: &Value) -> &str {
    row["terms"]["digest"].as_str().expect("terms")
}

fn documents(row: &Value) -> Vec<&Value> {
    row["terms"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["source"] == "document")
        .collect()
}

#[test]
fn adr0090_i1_generic_documents_apply_only_to_identified_fonts_or_one_family() {
    let prose = font("Alpha", Some(PROHIBITED), None);
    let unknown_url = font("Alpha", None, Some("https://example.test/terms"));
    let bare = font("Alpha", None, None);
    let other = font("Beta", None, None);
    let ofl = font("Alpha", Some("SPDX-License-Identifier: OFL-1.1"), None);
    let mut bold = font_records("Alpha", COPYRIGHT, None, None);
    bold[1].2 = utf16("Bold");
    let bold = standalone_font(&bold, Some(0));
    let mixed = build_collection(&[
        (&font_records("Alpha", COPYRIGHT, None, None), Some(0)),
        (&font_records("Beta", COPYRIGHT, None, None), Some(0)),
    ]);

    for document in ["OFL.txt", "LICENSE", "license.md", "COPYING", "UFL.txt"] {
        for (label, target, sibling, expected) in [
            ("own terms", &prose, None, "license_document_not_specific"),
            (
                "unknown URL",
                &unknown_url,
                None,
                "license_document_not_specific",
            ),
            ("single font", &bare, None, ""),
            ("same family", &bare, Some(("b.otf", &bold)), ""),
            (
                "other family",
                &bare,
                Some(("b.otf", &other)),
                "license_document_not_specific",
            ),
            (
                "other face",
                &bare,
                Some(("b.ttc", &mixed)),
                "license_document_not_specific",
            ),
            (
                "unreadable font",
                &bare,
                Some(("b.woff2", &b"not a font".to_vec())),
                "license_document_not_specific",
            ),
            ("identified", &ofl, Some(("b.otf", &other)), ""),
        ] {
            let project = Workspace::new();
            project.put("a.otf", target).put(document, ofl_document());
            if let Some((name, bytes)) = sibling {
                project.put(name, bytes);
            }
            let row = project.check("a.otf");
            assert_eq!(reason_code(&row), expected, "{document}: {label}");
            assert_eq!(enabled(&row), expected.is_empty(), "{document}: {label}");
            if enabled(&row) {
                assert_eq!(row["selection_basis"], "project_document", "{label}");
                assert!(row.get("terms").is_none(), "{label}");
            }
        }
    }

    // Both weights of a family may use one generic document.
    let project = Workspace::new();
    project
        .put("a.otf", &bare)
        .put("b.otf", &bold)
        .put("OFL.txt", ofl_document());
    assert!(enabled(&project.check("a.otf")) && enabled(&project.check("b.otf")));

    // A document that names the font still settles its license, next to a generic one.
    project.put("a.otf", &prose).put("b.otf", &other);
    project.put("LICENSE-Alpha.txt", ofl_document());
    let row = project.check("a.otf");
    assert!(enabled(&row), "{row}");
    assert_eq!(row["evidence_documents"].as_array().unwrap().len(), 1);
}

#[test]
fn adr0090_i1_font_symlink_counts_as_another_family() {
    #[cfg(unix)]
    {
        let project = Workspace::new();
        project
            .put("a.otf", font("Alpha", None, None))
            .put("OFL.txt", ofl_document());
        std::os::unix::fs::symlink("a.otf", project.root().join("fonts/b.otf")).unwrap();
        assert_eq!(
            reason_code(&project.check("a.otf")),
            "license_document_not_specific"
        );
    }
}

#[test]
fn adr0090_i2_a1_short_notices_need_the_exact_text_known_urls_and_copyright() {
    for url in FAQ_URLS {
        for end in ["", "."] {
            for name_url in FAQ_URLS.into_iter().chain(["http://openfontlicense.org"]) {
                let notice = format!("{}{end}", faq_notice(url));
                for with_document in [false, true] {
                    let project = Workspace::new();
                    project.put("a.otf", font("Alpha", Some(&notice), Some(name_url)));
                    if with_document {
                        project.put("OFL.txt", ofl_document());
                    }
                    let row = project.check("a.otf");
                    assert!(enabled(&row), "{notice} {name_url}: {row}");
                    assert_eq!(row["license_kind"], "OFL-1.1");
                }
            }
        }
    }

    let notice = faq_notice(FAQ_URLS[0]);
    for (label, description, urls, copyright) in [
        (
            "added sentence",
            format!("{notice}. Commercial use requires a fee."),
            vec![FAQ_URLS[0]],
            COPYRIGHT,
        ),
        (
            "other FAQ URL",
            faq_notice("https://example.test/OFL"),
            vec![FAQ_URLS[0]],
            COPYRIGHT,
        ),
        ("no URL", notice.clone(), vec![], COPYRIGHT),
        (
            "one unknown URL",
            notice.clone(),
            vec![FAQ_URLS[0], "https://example.test/"],
            COPYRIGHT,
        ),
        ("no copyright", notice.clone(), vec![FAQ_URLS[0]], None),
        (
            "Apache added sentence",
            format!("{APACHE_NOTICE}. No embedding."),
            vec![APACHE_URL],
            COPYRIGHT,
        ),
        ("Apache no URL", APACHE_NOTICE.into(), vec![], COPYRIGHT),
        (
            "Apache no copyright",
            APACHE_NOTICE.into(),
            vec![APACHE_URL],
            None,
        ),
        (
            "Apache with OFL URL",
            APACHE_NOTICE.into(),
            vec![FAQ_URLS[0]],
            COPYRIGHT,
        ),
    ] {
        let mut records = font_records("Alpha", copyright, Some(&description), None);
        records.extend(urls.iter().map(|url| -> NameRecord { (14, 1, utf16(url)) }));
        let project = Workspace::new();
        project.put("a.otf", standalone_font(&records, Some(0)));
        let row = project.check("a.otf");
        assert!(!enabled(&row), "{label}");
        assert!(row["license_kind"].is_null(), "{label}: {row}");
    }
}

#[test]
fn adr0090_i3_permission_needs_the_current_terms_when_added_and_when_used() {
    let project = Workspace::new();
    let license = "Free Font License. Embedding in PDF is permitted.\n";
    project
        .put("a.otf", font("Alpha", Some(FREE), None))
        .put("LICENSE-Alpha.txt", license);
    let row = project.check("a.otf");
    assert_eq!(reason_code(&row), "license_document_unverified");
    assert_eq!(row["manual_confirmation_eligible"], true);
    assert_eq!(documents(&row).len(), 1);
    assert_eq!(documents(&row)[0]["applied"], true);
    assert_eq!(documents(&row)[0]["text"], license);
    let current = digest(&row).to_owned();

    for terms in [None, Some("0".repeat(64)), Some(current.to_uppercase())] {
        let error = project.add("a.otf", terms.as_deref()).unwrap_err();
        assert_eq!(error.code, "terms_not_reviewed");
        for part in [&current, FREE, license.trim()] {
            assert!(error.message.contains(part), "{}", error.message);
        }
        assert_eq!(project.saved(), 0);
    }

    let saved = project.add("a.otf", Some(&current)).unwrap();
    assert_eq!(saved.reviewed_terms.as_deref(), Some(current.as_str()));
    let row = project.check("a.otf");
    assert!(enabled(&row), "{row}");
    assert_eq!(row["manual_permission_id"], saved.id);

    // Changing, adding, or removing a document stops the permission until it is renewed.
    let edits: [(&str, &dyn Fn()); 5] = [
        ("changed", &|| {
            project.put("LICENSE-Alpha.txt", license.replace("Free", "Fred"));
        }),
        ("added", &|| {
            project.put("OFL.txt", ofl_document());
        }),
        ("added without readable text", &|| {
            project.put("COPYING", [0x83, 0x89, 0x83, 0x43]);
        }),
        ("grown over the limit", &|| {
            project.put("COPYING", vec![b'a'; (1 << 20) + 1]);
        }),
        ("removed", &|| {
            project.remove("COPYING");
        }),
    ];
    for (label, edit) in edits {
        edit();
        let row = project.check("a.otf");
        assert_eq!(reason_code(&row), "permission_terms_changed", "{label}");
        assert_eq!(row["status"], "review", "{label}");
        assert_eq!(row["manual_confirmation_eligible"], true, "{label}");
        assert!(row["manual_permission_id"].is_null(), "{label}");
        project.add("a.otf", Some(digest(&row))).unwrap();
        assert_eq!(project.saved(), 1, "{label}");
        assert!(enabled(&project.check("a.otf")), "{label}");
    }
}

#[test]
fn adr0090_i3_documents_that_cannot_be_shown_are_listed_by_digest() {
    let project = Workspace::new();
    let large = vec![b'a'; (1 << 20) + 1];
    let shift_jis = [0x83, 0x89, 0x83, 0x43, 0x83, 0x5a];
    project
        .put("a.otf", font("Alpha", None, None))
        .put("COPYING", &large)
        .put("LICENSE.txt", shift_jis);
    let row = project.check("a.otf");
    assert_eq!(reason_code(&row), "embedded_license_missing");
    assert_eq!(
        documents(&row),
        [
            &json!({"source": "document", "path": "fonts/COPYING", "sha256": sha256(&large), "applied": false, "text": null}),
            &json!({"source": "document", "path": "fonts/LICENSE.txt", "sha256": sha256(&shift_jis), "applied": false, "text": null}),
        ]
    );
    let error = project.add("a.otf", None).unwrap_err();
    assert_eq!(error.code, "terms_not_reviewed");
    assert!(
        error.message.contains("fonts/LICENSE.txt"),
        "{}",
        error.message
    );
    project.add("a.otf", Some(digest(&row))).unwrap();
    assert!(enabled(&project.check("a.otf")));
}

#[test]
fn adr0090_i3_eligible_license_reasons_carry_every_record() {
    let japanese: NameRecord = (13, 1, utf16("商用利用と PDF への埋め込みを許可します。"));
    let mut two_texts = font_records("Alpha", COPYRIGHT, Some(FREE), None);
    two_texts.push(japanese);
    let mut two_urls = font_records("Alpha", COPYRIGHT, None, Some("https://example.test/en"));
    two_urls.push((14, 1, utf16("https://example.test/ja")));
    for (label, records, code) in [
        (
            "text",
            font_records("Alpha", COPYRIGHT, Some(FREE), None),
            "embedded_license_incomplete",
        ),
        ("two texts", two_texts, "embedded_license_unverified"),
        ("two URLs", two_urls, "embedded_license_incomplete"),
        (
            "unknown SPDX",
            font_records(
                "Alpha",
                COPYRIGHT,
                Some("SPDX-License-Identifier: Custom-1.0"),
                None,
            ),
            "embedded_license_unverified",
        ),
    ] {
        let project = Workspace::new();
        project.put("a.otf", standalone_font(&records, Some(0)));
        let row = project.check("a.otf");
        assert_eq!(reason_code(&row), code, "{label}");
        assert_eq!(row["manual_confirmation_eligible"], true, "{label}");
        let expected: Vec<Value> = records
            .iter()
            .filter(|record| matches!(record.0, 0 | 13 | 14))
            .map(|(name_id, _, bytes)| {
                let units: Vec<u16> = bytes.chunks(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
                json!({"source": "embedded", "name_id": name_id, "language_id": 0x0409, "text": String::from_utf16(&units).unwrap()})
            })
            .collect();
        assert_eq!(row["terms"]["items"], json!(expected), "{label}");
        assert_eq!(
            digest(&row),
            sha256(&serde_json::to_vec(&terms_of(&project, "a.otf").items).unwrap())
        );
        project.add("a.otf", Some(digest(&row))).unwrap();
        assert!(enabled(&project.check("a.otf")), "{label}");
    }
}

fn terms_of(project: &Workspace, name: &str) -> ktav_fonts::license::Terms {
    Library::open(&project.state())
        .unwrap()
        .check_project_license(&project.root(), &project.font(name), PDF, None)
        .unwrap()
        .fonts
        .remove(0)
        .terms
        .unwrap()
}

#[test]
fn adr0090_i4_technical_limits_unreadable_names_and_conflicts_refuse_permissions() {
    let spdx = |id: &str| format!("SPDX-License-Identifier: {id}");
    let mut two_licenses = font_records("Alpha", COPYRIGHT, Some(&spdx("MIT")), None);
    two_licenses.push((13, 1, utf16(&spdx("OFL-1.1"))));
    let mut broken = font_records("Alpha", COPYRIGHT, Some(FREE), None);
    broken.push((13, 1, vec![0xd8, 0x00]));
    let apache = font_records("Alpha", COPYRIGHT, Some(APACHE_NOTICE), Some(APACHE_URL));
    let prose = font_records("Alpha", COPYRIGHT, Some(FREE), None);
    let both = format!("{}\n{}", spdx("MIT"), spdx("CC-BY-4.0"));
    let ofl = ofl_document();
    let gpl = format!("Copyright 2024 Test\n\n{GPL}");
    for (label, records, flags, document) in [
        ("fsType forbids", prose.clone(), Some(2), None),
        ("fsType forbids subsets", apache.clone(), Some(0x0100), None),
        ("no fsType", prose.clone(), None, None),
        ("unreadable names", broken, Some(0), None),
        ("two licenses", two_licenses, Some(0), None),
        (
            "license without rules in the font",
            font_records("Alpha", COPYRIGHT, Some(GPL), None),
            Some(0),
            None,
        ),
        (
            "license without rules against a document",
            font_records("Alpha", COPYRIGHT, Some(GPL), None),
            Some(0),
            Some(("LICENSE-Alpha.txt", &ofl)),
        ),
        (
            "two SPDX lines",
            font_records("Alpha", COPYRIGHT, Some(&both), None),
            Some(0),
            None,
        ),
        (
            "notice against URL",
            font_records("Alpha", COPYRIGHT, Some(APACHE_NOTICE), Some(FAQ_URLS[0])),
            Some(0),
            None,
        ),
        (
            "document against names",
            apache.clone(),
            Some(0),
            Some(("LICENSE-Alpha.txt", &ofl)),
        ),
        (
            "generic document against names",
            apache,
            Some(0),
            Some(("OFL.txt", &ofl)),
        ),
        (
            "document without rules",
            prose,
            Some(0),
            Some(("LICENSE-Alpha.txt", &gpl)),
        ),
    ] {
        let project = Workspace::new();
        project.put("a.otf", standalone_font(&records, flags));
        if let Some((name, text)) = document {
            project.put(name, text);
        }
        let row = project.check("a.otf");
        assert!(!enabled(&row), "{label}");
        assert_eq!(row["manual_confirmation_eligible"], false, "{label}");
        assert!(row.get("terms").is_none(), "{label}");
        let error = project.add("a.otf", Some(&"0".repeat(64))).unwrap_err();
        assert_eq!(error.code, reason_code(&row), "{label}");
        assert_eq!(project.saved(), 0, "{label}");
    }
}

#[test]
fn adr0090_i4_a_conflict_that_appears_later_stops_a_saved_permission() {
    let project = Workspace::new();
    project.put(
        "a.otf",
        font("Alpha", Some(APACHE_NOTICE), Some(APACHE_URL)),
    );
    let row = project.check("a.otf");
    project.add("a.otf", Some(digest(&row))).unwrap();
    assert!(enabled(&project.check("a.otf")));
    project.put("OFL.txt", ofl_document());
    let row = project.check("a.otf");
    assert_eq!(reason_code(&row), "license_conflict");
    assert!(
        row["reason"].as_str().unwrap().contains("fonts/OFL.txt"),
        "{row}"
    );
}

#[test]
fn adr0090_i5_a3_apache_and_mit_pdf_embedding_needs_a_permission() {
    let mit = "SPDX-License-Identifier: MIT\nCopyright 2024 Author\n";
    let apache = format!("Copyright 2024 Author\n\n{APACHE}");
    for (label, records, document, kind, full_text) in [
        (
            "Apache name table",
            font_records("Alpha", COPYRIGHT, Some(APACHE_NOTICE), Some(APACHE_URL)),
            None,
            "Apache-2.0",
            APACHE,
        ),
        (
            "MIT name table",
            font_records(
                "Alpha",
                COPYRIGHT,
                Some("SPDX-License-Identifier: MIT"),
                None,
            ),
            None,
            "MIT",
            include_str!("../../src/catalog/licenses/MIT.txt"),
        ),
        (
            "Apache document",
            font_records("Alpha", COPYRIGHT, None, None),
            Some(apache.as_str()),
            "Apache-2.0",
            "",
        ),
        (
            "MIT document",
            font_records("Alpha", COPYRIGHT, None, None),
            Some(mit),
            "MIT",
            "",
        ),
    ] {
        let project = Workspace::new();
        project.put("a.otf", standalone_font(&records, Some(0)));
        if let Some(text) = document {
            project.put("LICENSE.txt", text);
        }
        for (purpose, usage) in [(PDF, "pdf-subset"), (PermissionUse::PdfWhole, "pdf-whole")] {
            let row = project.check_for("a.otf", purpose);
            assert_eq!(reason_code(&row), "license_review_required", "{label}");
            assert_eq!(row["license_kind"], kind, "{label}");
            assert_eq!(row["manual_confirmation_eligible"], true, "{label}");
            assert!(
                row["reason"]
                    .as_str()
                    .unwrap()
                    .contains(kind.split('-').next().unwrap()),
                "{label}: {row}"
            );
            assert_eq!(row["references"].as_array().unwrap().len(), 1, "{label}");
            let items = row["terms"]["items"].as_array().unwrap();
            let last = items.last().unwrap();
            match document {
                None => assert_eq!(
                    last,
                    &json!({"source": "standard", "kind": kind, "sha256": sha256(full_text.as_bytes()), "text": full_text}),
                    "{label}"
                ),
                Some(text) => {
                    // An identifier alone does not show the user the license.
                    let abbreviated = text == mit;
                    assert_eq!(items[1]["text"], text, "{label}");
                    assert_eq!(items[1]["applied"], true, "{label}");
                    assert_eq!(items.len(), 2 + usize::from(abbreviated), "{label}");
                    assert_eq!(last["source"] == "standard", abbreviated, "{label}");
                }
            }
            assert_eq!(
                project.add_for("a.otf", purpose, None).unwrap_err().code,
                "terms_not_reviewed",
                "{label} {usage}"
            );
            project
                .add_for("a.otf", purpose, Some(digest(&row)))
                .unwrap();
            let row = project.check_for("a.otf", purpose);
            assert!(enabled(&row), "{label} {usage}: {row}");
            assert_eq!(row["license_kind"], kind, "{label}");
            assert_eq!(row["selection_basis"], "manual_permission", "{label}");
        }
        for purpose in [PermissionUse::HtmlBundle, PermissionUse::EpubBundle] {
            let row = project.check_for("a.otf", purpose);
            assert_eq!(row["manual_confirmation_eligible"], false, "{label}");
            assert!(row.get("terms").is_none(), "{label}");
        }
    }
}

#[test]
fn adr0090_i6_permissions_without_terms_keep_their_result() {
    for (label, url) in [
        ("no record", None),
        ("one URL", Some("https://example.test/terms")),
    ] {
        let project = Workspace::new();
        project.put("a.otf", font("Alpha", None, url));
        let target = project.font("a.otf");
        // The record as ktav wrote it before `reviewed_terms` existed.
        let basis = "Permission confirmed by the font author";
        let documents: [Value; 0] = [];
        let id = sha256(&serde_json::to_vec(&(&target, PDF, basis, documents)).unwrap());
        let store = json!({"version": 1, "permissions": [{
            "id": id, "path": target.path, "face": 0, "sha256": target.sha256,
            "purpose": "pdf-subset", "basis": basis, "documents": [],
        }]});
        fs::create_dir(project.root().join(".ktav")).unwrap();
        fs::write(
            project.root().join(".ktav/font-permissions.json"),
            store.to_string(),
        )
        .unwrap();
        let row = project.check("a.otf");
        assert!(enabled(&row), "{label}: {row}");
        assert_eq!(row["manual_permission_id"], id, "{label}");
        assert!(row.get("terms").is_none(), "{label}");

        // A new record keeps the same identity and omits the unused field.
        let saved = project.add_for("a.otf", PDF, None).unwrap();
        let value = serde_json::to_value(&saved).unwrap();
        assert!(value.get("reviewed_terms").is_none(), "{label}");

        // The document of another font now leaves terms that nobody has read.
        project
            .put("b.otf", font("Beta", None, None))
            .put("OFL.txt", ofl_document());
        let row = project.check("a.otf");
        assert_eq!(reason_code(&row), "permission_terms_changed", "{label}");
        assert!(
            row["reason"].as_str().unwrap().contains("fonts/OFL.txt"),
            "{label}"
        );
    }
}

#[test]
fn adr0090_i7_nearby_documents_do_not_change_the_decision() {
    let nearby = [
        "README.txt",
        "terms.PDF",
        "利用規約.txt",
        "notes.rtf",
        "a.html",
        "b.htm",
        "c.md",
    ];
    for (label, description, eligible) in [
        ("own terms", Some(FREE), true),
        (
            "conflict",
            Some("SPDX-License-Identifier: MIT\nSPDX-License-Identifier: OFL-1.1"),
            false,
        ),
        ("OFL", Some("SPDX-License-Identifier: OFL-1.1"), false),
    ] {
        let project = Workspace::new();
        project.put("a.otf", font("Alpha", description, None));
        let mut before = project.check("a.otf");
        assert_eq!(before["manual_confirmation_eligible"], eligible, "{label}");
        assert!(before.get("nearby_documents").is_none(), "{label}");
        for name in nearby {
            project.put(name, "terms");
        }
        project
            .put("LICENSE-Other.txt", "terms of another font")
            .put("image.png", "")
            .put(".hidden.txt", "");
        fs::create_dir(project.root().join("fonts/folder.txt")).unwrap();
        let after = project.check("a.otf");
        let mut paths = nearby.map(|name| format!("fonts/{name}"));
        paths.sort();
        before["nearby_documents"] = json!(paths);
        assert_eq!(after, before, "{label}");
    }
}

#[test]
fn adr0090_i8_reasons_name_the_document_and_a_fix_that_works() {
    let project = Workspace::new();
    project
        .put("a.otf", font("Alpha Sans", Some(FREE), None))
        .put("OFL.txt", ofl_document());
    let row = project.check("a.otf");
    let reason = row["reason"].as_str().unwrap();
    for part in ["fonts/OFL.txt", "LICENSE-AlphaSans.txt", "terms"] {
        assert!(reason.contains(part), "{reason}");
    }
    fs::rename(
        project.root().join("fonts/OFL.txt"),
        project.root().join("fonts/LICENSE-AlphaSans.txt"),
    )
    .unwrap();
    assert!(enabled(&project.check("a.otf")));

    let project = Workspace::new();
    project
        .put("a.otf", font("Alpha", None, None))
        .put("b.otf", font("Beta", None, None))
        .put("LICENSE.txt", ofl_document());
    let row = project.check("a.otf");
    let reason = row["reason"].as_str().unwrap();
    assert!(
        reason.contains("fonts/LICENSE.txt") && reason.contains("famil"),
        "{reason}"
    );
    project.add("a.otf", Some(digest(&row))).unwrap();
    project.remove("LICENSE.txt").put("COPYING", ofl_document());
    let row = project.check("a.otf");
    let reason = row["reason"].as_str().unwrap();
    assert_eq!(reason_code(&row), "permission_terms_changed");
    assert!(
        reason.contains("fonts/COPYING") && reason.contains("again"),
        "{reason}"
    );
    project.remove("COPYING");
    let row = project.check("a.otf");
    assert_eq!(reason_code(&row), "permission_terms_changed");
    assert!(row.get("terms").is_none());
    assert_eq!(
        project
            .add("a.otf", Some(&"0".repeat(64)))
            .unwrap_err()
            .code,
        "terms_not_reviewed"
    );
    project.add("a.otf", None).unwrap();
    assert!(enabled(&project.check("a.otf")));
}

fn ktav(project: &Workspace, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ktav"))
        .env("KTAV_STATE_DIR", project.state())
        .current_dir(project.root())
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn adr0090_a2_prohibited_font_stops_next_to_another_license_until_reviewed() {
    let project = Workspace::new();
    project
        .put("Free.otf", font("Free", Some(PROHIBITED), None))
        .put(
            "Other.otf",
            font("Other", Some("SPDX-License-Identifier: OFL-1.1"), None),
        )
        .put("OFL.txt", ofl_document())
        .put("README.txt", "about");
    let sha = project.font("Free.otf").sha256;
    let check = || {
        check_project_cli(
            &project.state(),
            &project.root(),
            "pdf",
            "embedded",
            "fonts/Free.otf",
            0,
            &sha,
        )["fonts"][0]
            .clone()
    };
    let row = check();
    assert_eq!(reason_code(&row), "license_document_not_specific");
    let terms = digest(&row).to_owned();

    let shown = ktav(
        &project,
        &[
            "license",
            "check",
            "--format",
            "pdf",
            "--font-use",
            "embedded",
            "--project",
            ".",
            "--font-path",
            "fonts/Free.otf",
            "--face",
            "0",
            "--sha256",
            &sha,
        ],
    );
    let shown = String::from_utf8(shown.stdout).unwrap();
    for part in [
        PROHIBITED,
        &terms,
        "fonts/OFL.txt",
        "PREAMBLE",
        "fonts/README.txt",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }

    let mut add = vec![
        "license",
        "permission",
        "add",
        "--project",
        ".",
        "--font-path",
        "fonts/Free.otf",
        "--face",
        "0",
        "--sha256",
        &sha,
        "--purpose",
        "pdf-subset",
        "--basis",
        "Written permission from the author",
    ];
    let refused = ktav(&project, &add);
    assert!(!refused.status.success());
    let message = String::from_utf8(refused.stderr).unwrap();
    assert!(
        message.contains("--reviewed-terms") && message.contains(&terms),
        "{message}"
    );
    assert!(message.contains(PROHIBITED), "{message}");
    assert_eq!(project.saved(), 0);

    add.extend(["--reviewed-terms", &terms]);
    assert!(ktav(&project, &add).status.success());
    assert!(enabled(&check()));
}

/// Installs a catalog whose only font is `font`, with the Apache license.
fn install_apache_catalog(project: &Workspace, font: &[u8]) {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let license = format!("Copyright 2024 Author\n\n{APACHE}");
    for (name, bytes) in [("a.otf", font), ("LICENSE", license.as_bytes())] {
        zip.start_file(name, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let file = |path: &str| InputFile {
        archive: "fixture".into(),
        path: path.into(),
    };
    let inputs = Inputs {
        version: "1".into(),
        archives: BTreeMap::from([(
            "fixture".into(),
            InputArchive {
                source: "Fixture Press".into(),
                release: "v1".into(),
                url: "https://example.invalid/fixture.zip".into(),
                sha256: sha256(&archive),
                format: ArchiveFormat::Zip,
            },
        )]),
        fonts: vec![InputFont {
            file: file("a.otf"),
            license_kind: LicenseKind::Apache20,
            documents: vec![InputDocument {
                file: file("LICENSE"),
                role: DocumentRole::License,
            }],
        }],
    };
    let output = project.temp.path().join("catalog-1.zip");
    let snapshot = build_with(&inputs, &output, |_| Ok(archive.clone())).unwrap();
    catalog::install(&project.state(), "1", &output, &snapshot.sha256).unwrap();
}

#[test]
fn adr0090_i4_i5_catalog_fonts_need_a_permission_for_apache_pdf_embedding() {
    let bare = font_records("Alpha", COPYRIGHT, None, None);
    let project = Workspace::new();
    let bytes = standalone_font(&bare, Some(0));
    install_apache_catalog(&project, &bytes);
    project.put("a.otf", &bytes);
    let row = project.check("a.otf");
    assert_eq!(reason_code(&row), "license_review_required", "{row}");
    assert_eq!(row["license_kind"], "Apache-2.0");
    assert_eq!(row["terms"]["items"][1]["source"], "standard");
    assert_eq!(row["terms"]["items"][1]["text"], APACHE);
    assert_eq!(
        project.add("a.otf", None).unwrap_err().code,
        "terms_not_reviewed"
    );
    project.add("a.otf", Some(digest(&row))).unwrap();
    assert!(enabled(&project.check("a.otf")));
    let html = project.check_for("a.otf", PermissionUse::HtmlBundle);
    assert!(enabled(&html), "{html}");
    assert_eq!(html["manual_confirmation_eligible"], false);

    // A document that states another license stops the permission.
    project.put("LICENSE-Alpha.txt", ofl_document());
    let row = project.check("a.otf");
    assert_eq!(reason_code(&row), "license_review_required");
    assert_eq!(row["manual_confirmation_eligible"], false);
    assert!(
        row["reason"]
            .as_str()
            .unwrap()
            .contains("fonts/LICENSE-Alpha.txt")
    );

    for (label, description, flags) in [
        ("fsType", None, Some(2)),
        (
            "other license in the font",
            Some("SPDX-License-Identifier: OFL-1.1"),
            Some(0),
        ),
    ] {
        let records = font_records("Alpha", COPYRIGHT, description, None);
        let bytes = standalone_font(&records, flags);
        let project = Workspace::new();
        install_apache_catalog(&project, &bytes);
        project.put("a.otf", &bytes);
        let row = project.check("a.otf");
        assert!(!enabled(&row), "{label}");
        assert_eq!(row["manual_confirmation_eligible"], false, "{label}");
        assert_eq!(
            project.add("a.otf", None).unwrap_err().code,
            "license_review_required",
            "{label}"
        );
    }
}

#[test]
fn adr0090_i5_an_unknown_document_does_not_hide_the_license_that_the_font_names() {
    let project = Workspace::new();
    project
        .put(
            "a.otf",
            font("Alpha", Some("SPDX-License-Identifier: MIT"), None),
        )
        .put("LICENSE.txt", "Terms of our own.");
    let row = project.check("a.otf");
    assert_eq!(reason_code(&row), "license_document_unverified");
    let items = row["terms"]["items"].as_array().unwrap();
    assert_eq!(items[items.len() - 2]["text"], "Terms of our own.");
    let standard = items.last().unwrap();
    assert_eq!(standard["source"], "standard");
    assert_eq!(standard["kind"], "MIT");
    assert_eq!(row["references"].as_array().unwrap().len(), 1);
}
