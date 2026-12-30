use ktav_fonts::tempfile;
use ktav_fonts::{
    FontSelectionBasis, Library, LicenseKind,
    permissions::{PermissionUse, ProjectFont},
    sha256,
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const OFL: &str = include_str!("../../src/catalog/ofl-1.1.txt");
const MIT: &str = include_str!("../../src/catalog/licenses/MIT.txt");
const UBUNTU: &str = include_str!("../../src/catalog/licenses/Ubuntu-font-1.0.txt");

const OFL_SHORT_BASIC: &str = "This Font Software is licensed under the SIL Open Font License, Version 1.1. This Font Software is distributed on an \"AS IS\" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.";
const OFL_SHORT_FAQ_CURLY: &str = "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: http://scripts.sil.org/OFL. This Font Software is distributed on an \u{2018}AS IS\u{2019} BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.";
const OFL_SHORT_FAQ_HTTPS_DOUBLE: &str = "This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: https://scripts.sil.org/OFL. This Font Software is distributed on an \u{201c}AS IS\u{201d} BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.";
const STIX_DESCRIPTION: &str = "This Font Software is licensed under the STIX Fonts License, Version 2.0. The license is based on the SIL Open Font License, Version 1.1, with additional notices for the STI Pub Companies. Please refer to http://www.stixfonts.org/user_license.html for the complete license text and terms governing your use of this Font Software, including restrictions, permissions, and warranty disclaimers.";
const STIX_URL: &str = "http://www.stixfonts.org/user_license.html";
const OFL_URL: &str = "http://scripts.sil.org/OFL";

pub(super) type NameRecord = (u16, u16, Vec<u8>);

pub(super) fn utf16(value: &str) -> Vec<u8> {
    value.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn put_u32(bytes: &mut [u8], offset: usize, value: usize) {
    bytes[offset..offset + 4].copy_from_slice(&(value as u32).to_be_bytes());
}

fn name_table(records: &[NameRecord]) -> Vec<u8> {
    let mut result = Vec::new();
    for field in [0, records.len() as u16, (6 + records.len() * 12) as u16] {
        result.extend(field.to_be_bytes());
    }
    let mut storage = Vec::new();
    for (id, encoding, value) in records {
        for field in [
            3,
            *encoding,
            0x0409,
            *id,
            value.len() as u16,
            storage.len() as u16,
        ] {
            result.extend(field.to_be_bytes());
        }
        storage.extend_from_slice(value);
    }
    result.extend(storage);
    result
}

pub(super) fn build_collection(faces: &[(&[NameRecord], Option<u16>)]) -> Vec<u8> {
    let mut bytes = b"ttcf\0\x01\0\0".to_vec();
    bytes.extend((faces.len() as u32).to_be_bytes());
    bytes.resize(12 + faces.len() * 4, 0);
    for (index, &(records, fs_type)) in faces.iter().enumerate() {
        let directory = bytes.len();
        put_u32(&mut bytes, 12 + index * 4, directory);
        let mut tables = Vec::new();
        if let Some(flags) = fs_type {
            let mut os2 = vec![0; 96];
            os2[0..2].copy_from_slice(&3u16.to_be_bytes());
            os2[8..10].copy_from_slice(&u16::to_be_bytes(flags));
            tables.push((b"OS/2", os2));
        }
        tables.push((b"name", name_table(records)));
        let count = tables.len();
        bytes.extend_from_slice(&[
            0,
            1,
            0,
            0,
            0,
            count as u8,
            0,
            (16 * count) as u8,
            0,
            (count - 1) as u8,
            0,
            0,
        ]);
        bytes.resize(directory + 12 + 16 * count, 0);
        for (index, (tag, data)) in tables.into_iter().enumerate() {
            let field = directory + 12 + index * 16;
            bytes[field..field + 4].copy_from_slice(tag);
            let offset = bytes.len();
            put_u32(&mut bytes, field + 8, offset);
            put_u32(&mut bytes, field + 12, data.len());
            bytes.extend(data);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
    }
    bytes
}

pub(super) fn standalone_font(records: &[NameRecord], flags: Option<u16>) -> Vec<u8> {
    let collection = build_collection(&[(records, flags)]);
    let directory = 16;
    let mut single = collection[directory..].to_vec();
    let count = u16::from_be_bytes(single[4..6].try_into().unwrap()) as usize;
    for index in 0..count {
        let field = 12 + index * 16 + 8;
        let offset = u32::from_be_bytes(single[field..field + 4].try_into().unwrap());
        put_u32(&mut single, field, offset as usize - directory);
    }
    single
}

pub(super) fn font_records(
    family: &str,
    copyright: Option<&str>,
    description: Option<&str>,
    url: Option<&str>,
) -> Vec<NameRecord> {
    let mut records = vec![
        (1, 1, utf16(family)),
        (2, 1, utf16("Regular")),
        (5, 1, utf16("Version 1.0")),
    ];
    if let Some(value) = copyright {
        records.push((0, 1, utf16(value)));
    }
    if let Some(value) = description {
        records.push((13, 1, utf16(value)));
    }
    if let Some(value) = url {
        records.push((14, 1, utf16(value)));
    }
    records
}

pub(super) fn check_project(
    state: &Path,
    project: &Path,
    rel_path: &str,
    face: u32,
    bytes: &[u8],
    purpose: PermissionUse,
) -> Value {
    let library = Library::open(state).unwrap();
    let report = library
        .check_project_license(
            project,
            &ProjectFont {
                path: rel_path.into(),
                face,
                sha256: sha256(bytes),
            },
            purpose,
            None,
        )
        .unwrap();
    serde_json::to_value(report).unwrap()
}

pub(super) fn check_project_cli(
    state: &Path,
    project: &Path,
    format: &str,
    usage: &str,
    rel_path: &str,
    face: u32,
    digest: &str,
) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_ktav"))
        .env("KTAV_STATE_DIR", state)
        .args([
            "license",
            "check",
            "--format",
            format,
            "--font-use",
            usage,
            "--project",
            project.to_str().unwrap(),
            "--font-path",
            rel_path,
            "--face",
            &face.to_string(),
            "--sha256",
            digest,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "ktav failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn adr0084_i1_i2_ofl_short_notice_requires_known_url_notice_and_copyright() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let project = temp.path().join("project");
    fs::create_dir_all(project.join("fonts")).unwrap();
    fs::write(project.join("manifest.toml"), "").unwrap();

    // I1: Basic form and FAQ forms (curly single quotes, double quotes) with OFL URL and copyright.
    for (name, notice, url, copyright) in [
        (
            "basic.otf",
            OFL_SHORT_BASIC,
            OFL_URL,
            "© 2017-2024 Adobe (http://www.adobe.com/).",
        ),
        (
            "faq-curly.otf",
            OFL_SHORT_FAQ_CURLY,
            OFL_URL,
            "© 2023 Adobe (http://www.adobe.com/), with Reserved Font Name ‘Source’",
        ),
        (
            "faq-https.otf",
            OFL_SHORT_FAQ_HTTPS_DOUBLE,
            "https://scripts.sil.org/OFL",
            "Copyright 2024 Test Foundry",
        ),
    ] {
        let records = font_records("Short Test", Some(copyright), Some(notice), Some(url));
        let bytes = standalone_font(&records, Some(0));
        let rel = format!("fonts/{name}");
        fs::write(project.join(&rel), &bytes).unwrap();

        let pdf = check_project(&state, &project, &rel, 0, &bytes, PermissionUse::PdfSubset);
        assert_eq!(pdf["fonts"][0]["selection"]["status"], "enabled", "{name}");
        assert_eq!(pdf["fonts"][0]["license_kind"], "OFL-1.1", "{name}");
        assert_eq!(pdf["fonts"][0]["manual_confirmation_eligible"], false);

        // When no project document exists, virtual OFL-{digest}.txt must contain full OFL text + nameID 0.
        let html = check_project(&state, &project, &rel, 0, &bytes, PermissionUse::HtmlBundle);
        assert_eq!(html["fonts"][0]["selection"]["status"], "enabled", "{name}");
        assert_eq!(html["status"], "required", "{name}");
        let doc_text = html["documents"][0]["text"].as_str().unwrap();
        assert!(doc_text.contains(copyright), "{name}: missing copyright");
        assert!(
            doc_text.contains("PREAMBLE") && doc_text.contains("SIL OPEN FONT LICENSE Version 1.1"),
            "{name}: missing full OFL text"
        );
        assert!(
            html["documents"][0]["path"]
                .as_str()
                .unwrap()
                .starts_with("OFL-"),
            "{name}"
        );
    }

    // I2: Missing URL, non-OFL URL, appended extra terms, missing copyright, and STIX custom prose must NOT become OFL-1.1.
    for (name, notice, url, copyright, expected_reason) in [
        (
            "no-url.otf",
            OFL_SHORT_BASIC,
            None,
            Some("Copyright 2024 Test"),
            "embedded_license_incomplete",
        ),
        (
            "wrong-url.otf",
            OFL_SHORT_BASIC,
            Some("https://example.test/custom-license"),
            Some("Copyright 2024 Test"),
            "embedded_license_incomplete",
        ),
        (
            "extra-terms.otf",
            &format!("{OFL_SHORT_FAQ_CURLY} Commercial use requires a fee."),
            Some(OFL_URL),
            Some("Copyright 2024 Test"),
            "embedded_license_unverified",
        ),
        (
            "no-copyright.otf",
            OFL_SHORT_BASIC,
            Some(OFL_URL),
            None,
            "embedded_license_incomplete",
        ),
        (
            "stix-custom.otf",
            STIX_DESCRIPTION,
            Some(STIX_URL),
            Some("Copyright (c) 2001-2016 by the STI Pub Companies"),
            "embedded_license_unverified",
        ),
    ] {
        let records = font_records("Reject Test", copyright, Some(notice), url);
        let bytes = standalone_font(&records, Some(0));
        let rel = format!("fonts/{name}");
        fs::write(project.join(&rel), &bytes).unwrap();

        let pdf = check_project(&state, &project, &rel, 0, &bytes, PermissionUse::PdfSubset);
        assert_eq!(
            pdf["fonts"][0]["selection"],
            json!({"status": "disabled", "reason": expected_reason}),
            "{name}"
        );
        assert!(pdf["fonts"][0]["license_kind"].is_null(), "{name}");
    }
}

#[test]
fn adr0084_i3_fstype_overrides_project_license_document() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let project = temp.path().join("project");
    fs::create_dir_all(project.join("fonts")).unwrap();
    fs::write(project.join("manifest.toml"), "").unwrap();
    fs::write(
        project.join("fonts/LICENSE.txt"),
        format!("Copyright 2024 Fixture Foundry\n\n{OFL}"),
    )
    .unwrap();

    for (name, flags, purpose, expected_reason) in [
        (
            "restricted.otf",
            Some(0x0002),
            PermissionUse::PdfSubset,
            "embedding_restricted",
        ),
        (
            "no-subset.otf",
            Some(0x0100),
            PermissionUse::PdfSubset,
            "embedding_no_subsetting",
        ),
        (
            "bitmap.otf",
            Some(0x0200),
            PermissionUse::PdfSubset,
            "embedding_bitmaps_only",
        ),
        (
            "missing-os2.otf",
            None,
            PermissionUse::PdfSubset,
            "embedding_unverified",
        ),
    ] {
        let records = font_records(
            "Restricted Face",
            None,
            Some(STIX_DESCRIPTION),
            Some(STIX_URL),
        );
        let bytes = standalone_font(&records, flags);
        let rel = format!("fonts/{name}");
        fs::write(project.join(&rel), &bytes).unwrap();

        let report = check_project(&state, &project, &rel, 0, &bytes, purpose);
        assert_eq!(
            report["fonts"][0]["selection"],
            json!({"status": "disabled", "reason": expected_reason}),
            "{name}"
        );
        assert_eq!(report["fonts"][0]["status"], "review", "{name}");
        assert_eq!(
            report["fonts"][0]["manual_confirmation_eligible"], false,
            "{name}"
        );
    }

    // Multiple-face collection bundling must stay disabled even with valid OFL LICENSE.txt.
    let face_a = font_records("Coll Face A", Some("Copyright 2024 A"), None, None);
    let face_b = font_records("Coll Face B", Some("Copyright 2024 B"), None, None);
    let ttc = build_collection(&[(&face_a, Some(0)), (&face_b, Some(0))]);
    fs::write(project.join("fonts/coll.ttc"), &ttc).unwrap();
    let bundled = check_project(
        &state,
        &project,
        "fonts/coll.ttc",
        0,
        &ttc,
        PermissionUse::HtmlBundle,
    );
    assert_eq!(
        bundled["fonts"][0]["selection"],
        json!({"status": "disabled", "reason": "collection_bundling_unverified"})
    );
    assert_eq!(bundled["fonts"][0]["status"], "review");
}

#[test]
fn adr0084_i4_project_license_discovery_rejects_symlinks_outside_and_oversized() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let outside = temp.path().join("outside");
    let project = temp.path().join("project");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(project.join("fonts/nested")).unwrap();
    fs::write(project.join("manifest.toml"), "").unwrap();

    let records = font_records("Boundary Face", Some("Copyright 2024 Test"), None, None);
    let font_bytes = standalone_font(&records, Some(0));
    fs::write(project.join("fonts/Boundary.otf"), &font_bytes).unwrap();

    // Parent directory generic LICENSE.txt and nested subdirectory LICENSE.txt must NOT be used.
    let valid_ofl = format!("Copyright 2024 Test\n\n{OFL}");
    fs::write(project.join("LICENSE.txt"), &valid_ofl).unwrap();
    fs::write(project.join("fonts/nested/LICENSE.txt"), &valid_ofl).unwrap();
    let report = check_project(
        &state,
        &project,
        "fonts/Boundary.otf",
        0,
        &font_bytes,
        PermissionUse::PdfSubset,
    );
    assert_eq!(report["fonts"][0]["selection"]["status"], "disabled");
    assert!(report["fonts"][0]["selection_basis"].is_null());

    // Symlink pointing outside the project must be rejected.
    #[cfg(unix)]
    {
        let external_license = outside.join("LICENSE.txt");
        fs::write(&external_license, &valid_ofl).unwrap();
        let link = project.join("fonts/LICENSE.txt");
        std::os::unix::fs::symlink(&external_license, &link).unwrap();
        let report = check_project(
            &state,
            &project,
            "fonts/Boundary.otf",
            0,
            &font_bytes,
            PermissionUse::PdfSubset,
        );
        assert_eq!(report["fonts"][0]["selection"]["status"], "disabled");
        assert!(report["fonts"][0]["selection_basis"].is_null());
        fs::remove_file(&link).unwrap();
    }

    // Oversized (> 1 MiB) LICENSE.txt must be rejected.
    let mut oversized = valid_ofl.clone().into_bytes();
    oversized.resize(1_048_576 + 1, b' ');
    fs::write(project.join("fonts/LICENSE.txt"), &oversized).unwrap();
    let report = check_project(
        &state,
        &project,
        "fonts/Boundary.otf",
        0,
        &font_bytes,
        PermissionUse::PdfSubset,
    );
    assert_eq!(report["fonts"][0]["selection"]["status"], "disabled");
    assert!(report["fonts"][0]["selection_basis"].is_null());

    // Non-UTF-8 LICENSE.txt must be rejected.
    let mut non_utf8 = valid_ofl.into_bytes();
    non_utf8.extend_from_slice(&[0xff, 0xfe, 0x80]);
    fs::write(project.join("fonts/LICENSE.txt"), &non_utf8).unwrap();
    let report = check_project(
        &state,
        &project,
        "fonts/Boundary.otf",
        0,
        &font_bytes,
        PermissionUse::PdfSubset,
    );
    assert_eq!(report["fonts"][0]["selection"]["status"], "disabled");
    assert!(report["fonts"][0]["selection_basis"].is_null());
}

#[test]
fn adr0084_i5_a1_a2_mixed_folder_matches_exact_font_license_documents() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let project = temp.path().join("project");
    fs::create_dir_all(project.join("fonts")).unwrap();
    fs::write(project.join("manifest.toml"), "").unwrap();

    // License files reproducing golem/samples/math/types/fonts headers.
    let lic_noto = format!(
        "This Font Software is licensed under the SIL Open Font License, Version 1.1.\n\n{OFL}"
    );
    let lic_scp =
        format!("© 2023 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source'.\n\n{OFL}");
    let lic_ssp = format!(
        "The following license applies to many of the fonts in this folder.\n\nThis Font Software is licensed under the SIL Open Font License, Version 1.1.\n\n{OFL}"
    );
    let lic_stix = format!(
        "Copyright 2001-2021 The STIX Fonts Project Authors, with Reserved Font Name \"TM Math\".\n\n{OFL}"
    );
    fs::write(project.join("fonts/LICENSE-NotoSerifJP.txt"), &lic_noto).unwrap();
    fs::write(project.join("fonts/LICENSE-SourceCodePro.md"), &lic_scp).unwrap();
    fs::write(project.join("fonts/LICENSE-SourceSansPro.txt"), &lic_ssp).unwrap();
    fs::write(project.join("fonts/LICENSE-STIX.txt"), &lic_stix).unwrap();

    let noto = standalone_font(
        &font_records(
            "Noto Serif JP",
            Some("© 2017-2024 Adobe (http://www.adobe.com/)."),
            Some(OFL_SHORT_BASIC),
            Some(OFL_URL),
        ),
        Some(0),
    );
    let scp = standalone_font(
        &font_records(
            "Source Code Pro",
            Some("© 2023 Adobe (http://www.adobe.com/), with Reserved Font Name ‘Source’"),
            Some(OFL_SHORT_FAQ_CURLY),
            Some(OFL_URL),
        ),
        Some(0),
    );
    let ssp = standalone_font(
        &font_records(
            "Source Sans Pro",
            Some(
                "© 2010 - 2014 Adobe Systems Incorporated (http://www.adobe.com/), with Reserved Font Name ‘Source’.",
            ),
            Some(OFL_SHORT_FAQ_CURLY),
            Some(OFL_URL),
        ),
        Some(0),
    );
    let stix = standalone_font(
        &font_records(
            "STIX Two Math",
            Some("Copyright (c) 2001-2016 by the STI Pub Companies"),
            Some(STIX_DESCRIPTION),
            Some(STIX_URL),
        ),
        Some(0),
    );
    let unrelated = standalone_font(
        &font_records(
            "Unrelated Font",
            Some("Copyright 2024 Unrelated"),
            None,
            None,
        ),
        Some(0),
    );

    fs::write(project.join("fonts/NotoSerifJP-Regular.otf"), &noto).unwrap();
    fs::write(project.join("fonts/SourceCodePro-Regular.otf"), &scp).unwrap();
    fs::write(project.join("fonts/SourceSansPro-Regular.otf"), &ssp).unwrap();
    fs::write(project.join("fonts/STIX2Math.otf"), &stix).unwrap();
    fs::write(project.join("fonts/Unrelated-Regular.otf"), &unrelated).unwrap();

    for (rel, bytes, expected_doc, expected_content) in [
        (
            "fonts/NotoSerifJP-Regular.otf",
            &noto,
            "fonts/LICENSE-NotoSerifJP.txt",
            &lic_noto,
        ),
        (
            "fonts/SourceCodePro-Regular.otf",
            &scp,
            "fonts/LICENSE-SourceCodePro.md",
            &lic_scp,
        ),
        (
            "fonts/SourceSansPro-Regular.otf",
            &ssp,
            "fonts/LICENSE-SourceSansPro.txt",
            &lic_ssp,
        ),
        (
            "fonts/STIX2Math.otf",
            &stix,
            "fonts/LICENSE-STIX.txt",
            &lic_stix,
        ),
    ] {
        let digest = sha256(bytes);
        let doc_sha = sha256(expected_content.as_bytes());
        let pdf = check_project_cli(&state, &project, "pdf", "embedded", rel, 0, &digest);
        assert_eq!(pdf["fonts"][0]["selection"]["status"], "enabled", "{rel}");
        assert_eq!(
            pdf["fonts"][0]["selection_basis"], "project_document",
            "{rel}"
        );
        assert_eq!(pdf["fonts"][0]["license_kind"], "OFL-1.1", "{rel}");
        assert_eq!(pdf["fonts"][0]["status"], "none", "{rel}");
        assert_eq!(pdf["documents"], json!([]), "{rel}");
        assert_eq!(
            pdf["fonts"][0]["evidence_documents"],
            json!([{"path": expected_doc, "sha256": doc_sha, "role": "license"}]),
            "{rel}"
        );

        for format in ["html", "epub"] {
            let bundled = check_project_cli(&state, &project, format, "bundled", rel, 0, &digest);
            assert_eq!(
                bundled["fonts"][0]["selection"]["status"], "enabled",
                "{rel} {format}"
            );
            assert_eq!(
                bundled["fonts"][0]["selection_basis"], "project_document",
                "{rel} {format}"
            );
            assert_eq!(bundled["status"], "required", "{rel} {format}");
            assert_eq!(
                bundled["documents"][0]["path"], expected_doc,
                "{rel} {format}"
            );
            assert_eq!(bundled["documents"][0]["sha256"], doc_sha, "{rel} {format}");
            assert_eq!(bundled["documents"][0]["required"], true, "{rel} {format}");
            assert_eq!(
                bundled["documents"][0]["text"],
                expected_content.as_str(),
                "{rel} {format}"
            );
        }
    }

    // Unrelated font must NOT borrow LICENSE-SourceSansPro.txt even though its header says "many of the fonts in this folder".
    let unrelated_report = check_project(
        &state,
        &project,
        "fonts/Unrelated-Regular.otf",
        0,
        &unrelated,
        PermissionUse::PdfSubset,
    );
    assert_eq!(
        unrelated_report["fonts"][0]["selection"]["status"],
        "disabled"
    );
    assert!(unrelated_report["fonts"][0]["selection_basis"].is_null());
    assert_eq!(
        unrelated_report["fonts"][0]["manual_confirmation_eligible"],
        true
    );
}

#[test]
fn adr0084_i6_adr0090_i3_i4_conflicts_unreadable_and_missing_copyright_stay_review() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");

    // Helper to create an isolated project dir for each conflict scenario.
    let make_project = |name: &str| {
        let project = temp.path().join(name);
        fs::create_dir_all(project.join("fonts")).unwrap();
        fs::write(project.join("manifest.toml"), "").unwrap();
        project
    };

    let valid_ofl = format!("Copyright 2024 Foundry\n\n{OFL}");
    let valid_mit = format!("Copyright 2024 Foundry\n\n{MIT}");

    // 1. Embedded Unreadable (invalid UTF-16 string in nameID 13) + valid LICENSE.txt.
    let project_unreadable = make_project("unreadable");
    fs::write(project_unreadable.join("fonts/LICENSE.txt"), &valid_ofl).unwrap();
    let unreadable_font = standalone_font(
        &[
            (1, 1, utf16("Unreadable Face")),
            (2, 1, utf16("Regular")),
            (13, 1, vec![0xd8, 0x00]), // unpaired UTF-16 surrogate
        ],
        Some(0),
    );
    fs::write(project_unreadable.join("fonts/a.otf"), &unreadable_font).unwrap();
    let r = check_project(
        &state,
        &project_unreadable,
        "fonts/a.otf",
        0,
        &unreadable_font,
        PermissionUse::PdfSubset,
    );
    assert_eq!(
        r["fonts"][0]["selection"],
        json!({"status": "disabled", "reason": "embedded_license_unreadable"})
    );
    assert_eq!(r["fonts"][0]["status"], "review");
    assert_eq!(r["fonts"][0]["manual_confirmation_eligible"], false);

    // 2. Embedded unknown SPDX + valid LICENSE.txt. The user may review it (ADR 0090 I3).
    let project_spdx = make_project("unknown-spdx");
    fs::write(project_spdx.join("fonts/LICENSE.txt"), &valid_ofl).unwrap();
    let spdx_font = standalone_font(
        &font_records(
            "Spdx Face",
            Some("Copyright 2024 Test"),
            Some("SPDX-License-Identifier: Custom-1.0"),
            None,
        ),
        Some(0),
    );
    fs::write(project_spdx.join("fonts/a.otf"), &spdx_font).unwrap();
    let r = check_project(
        &state,
        &project_spdx,
        "fonts/a.otf",
        0,
        &spdx_font,
        PermissionUse::PdfSubset,
    );
    assert_eq!(r["fonts"][0]["selection"]["status"], "disabled");
    assert_eq!(r["fonts"][0]["status"], "review");
    assert_eq!(r["fonts"][0]["manual_confirmation_eligible"], true);

    // 3. Embedded MIT vs project LICENSE.txt OFL-1.1.
    let project_conflict = make_project("embed-conflict");
    fs::write(project_conflict.join("fonts/LICENSE.txt"), &valid_ofl).unwrap();
    let mit_font = standalone_font(
        &font_records(
            "Mit Face",
            Some("Copyright 2024 Test"),
            Some("SPDX-License-Identifier: MIT"),
            None,
        ),
        Some(0),
    );
    fs::write(project_conflict.join("fonts/a.otf"), &mit_font).unwrap();
    let r = check_project(
        &state,
        &project_conflict,
        "fonts/a.otf",
        0,
        &mit_font,
        PermissionUse::PdfSubset,
    );
    assert_eq!(r["fonts"][0]["selection"]["status"], "disabled");
    assert_eq!(r["fonts"][0]["status"], "review");
    assert_eq!(r["fonts"][0]["manual_confirmation_eligible"], false);

    // 4. Conflicting candidate documents (generic MIT vs specific OFL-1.1).
    let project_docs = make_project("doc-conflict");
    fs::write(project_docs.join("fonts/LICENSE.txt"), &valid_mit).unwrap();
    fs::write(project_docs.join("fonts/LICENSE-Foo.txt"), &valid_ofl).unwrap();
    let foo_font = standalone_font(
        &font_records("Foo", Some("Copyright 2024 Foo"), None, None),
        Some(0),
    );
    fs::write(project_docs.join("fonts/Foo-Regular.otf"), &foo_font).unwrap();
    let r = check_project(
        &state,
        &project_docs,
        "fonts/Foo-Regular.otf",
        0,
        &foo_font,
        PermissionUse::PdfSubset,
    );
    assert_eq!(r["fonts"][0]["selection"]["status"], "disabled");
    assert_eq!(r["fonts"][0]["status"], "review");
    assert_eq!(r["fonts"][0]["manual_confirmation_eligible"], false);

    // 5. Missing copyright in both LICENSE-Foo.txt and nameID 0. The user may review it (ADR 0090 I3).
    let project_nocopy = make_project("no-copyright");
    fs::write(project_nocopy.join("fonts/LICENSE-Foo.txt"), OFL).unwrap();
    let nocopy_font = standalone_font(&font_records("Foo", None, None, None), Some(0));
    fs::write(project_nocopy.join("fonts/Foo-Regular.otf"), &nocopy_font).unwrap();
    let r = check_project(
        &state,
        &project_nocopy,
        "fonts/Foo-Regular.otf",
        0,
        &nocopy_font,
        PermissionUse::PdfSubset,
    );
    assert_eq!(r["fonts"][0]["selection"]["status"], "disabled");
    assert_eq!(r["fonts"][0]["status"], "review");
    assert_eq!(r["fonts"][0]["manual_confirmation_eligible"], true);
}

#[test]
fn adr0084_i7_project_document_evidence_and_bundle_attachment() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");

    for (name, content, expected_kind, pdf_enabled) in [
        (
            "ccby",
            "SPDX-License-Identifier: CC-BY-4.0\nCopyright 2024 Author\n",
            "CC-BY-4.0",
            true,
        ),
        (
            "mpl",
            "SPDX-License-Identifier: MPL-2.0\nCopyright 2024 Author\n",
            "MPL-2.0",
            true,
        ),
        (
            "mit",
            "SPDX-License-Identifier: MIT\nCopyright 2024 Author\n",
            "MIT",
            false,
        ),
        (
            "ubuntu",
            &format!("Copyright 2024 Author\n\n{UBUNTU}"),
            "UFL-1.0",
            true,
        ),
    ] {
        let project = temp.path().join(name);
        fs::create_dir_all(project.join("fonts")).unwrap();
        fs::write(project.join("manifest.toml"), "").unwrap();
        fs::write(project.join("fonts/LICENSE.txt"), content).unwrap();
        let font_bytes = standalone_font(
            &font_records("Doc Face", Some("Copyright 2024 Author"), None, None),
            Some(0),
        );
        fs::write(project.join("fonts/Doc.otf"), &font_bytes).unwrap();
        let doc_sha = sha256(content.as_bytes());

        let library = Library::open(&state).unwrap();
        let pdf = library
            .check_project_license(
                &project,
                &ProjectFont {
                    path: "fonts/Doc.otf".into(),
                    face: 0,
                    sha256: sha256(&font_bytes),
                },
                PermissionUse::PdfSubset,
                None,
            )
            .unwrap();
        assert_eq!(
            pdf.fonts[0].selection_basis,
            Some(FontSelectionBasis::ProjectDocument),
            "{name}"
        );
        let expected_enum = serde_json::from_value::<LicenseKind>(json!(expected_kind)).unwrap();
        assert_eq!(pdf.fonts[0].license_kind, Some(expected_enum), "{name}");
        assert!(pdf.documents.is_empty(), "{name}");
        assert_eq!(pdf.fonts[0].evidence_documents.len(), 1, "{name}");
        assert_eq!(pdf.fonts[0].evidence_documents[0].sha256, doc_sha, "{name}");
        let pdf_json = serde_json::to_value(&pdf).unwrap();
        assert_eq!(
            pdf_json["fonts"][0]["selection"]["status"],
            if pdf_enabled { "enabled" } else { "disabled" },
            "{name}"
        );

        for purpose in [PermissionUse::HtmlBundle, PermissionUse::EpubBundle] {
            let bundled = library
                .check_project_license(
                    &project,
                    &ProjectFont {
                        path: "fonts/Doc.otf".into(),
                        face: 0,
                        sha256: sha256(&font_bytes),
                    },
                    purpose,
                    None,
                )
                .unwrap();
            let bundled_json = serde_json::to_value(&bundled).unwrap();
            assert_eq!(
                bundled_json["fonts"][0]["selection"]["status"], "enabled",
                "{name}"
            );
            assert_eq!(
                bundled_json["fonts"][0]["selection_basis"], "project_document",
                "{name}"
            );
            assert_eq!(bundled_json["status"], "required", "{name}");
            assert_eq!(bundled_json["documents"][0]["path"], "fonts/LICENSE.txt");
            assert_eq!(bundled_json["documents"][0]["sha256"], doc_sha);
            assert_eq!(bundled_json["documents"][0]["required"], true);
            assert_eq!(bundled_json["documents"][0]["text"], content);
        }
    }
}
