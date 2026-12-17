#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use ktav_fonts::compose::{Source, SourceDocument};
use ktav_fonts::glyphs::batch::{Batch, edit, inspect};
use ktav_fonts::{DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin, sha256};
use serde_json::{Value, json};
use std::fs;

const FONT: &[u8] = include_bytes!("../fixtures/adr0047/edit.ttf");
const LICENSE: &[u8] = b"Copyright 2026 The Edit Fixture Authors.\n";

fn with_font(test: impl FnOnce(&Source<'_>)) {
    let info = FontInfo {
        id: "catalog:adr0047".into(),
        origin: Origin::Catalog,
        family: "Edit Fixture".into(),
        style: "Regular".into(),
        version: Some("1.000".into()),
        source: Some("ADR 0047 fixtures".into()),
        source_url: None,
        path: "edit.ttf".into(),
        face: 0,
        sha256: sha256(FONT),
        license_kind: Some(LicenseKind::Ofl11),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "OFL.txt".into(),
            sha256: sha256(LICENSE),
            role: DocumentRole::License,
        }],
    };
    let documents = [SourceDocument {
        path: &info.licenses[0].path,
        bytes: LICENSE,
    }];
    test(&Source {
        font: &info,
        bytes: FONT,
        documents: &documents,
        reserved_font_names: Some(&[]),
    });
}

fn batch(edits: Vec<Value>) -> Batch {
    serde_json::from_value(json!({
        "version": 1, "sha256": sha256(FONT), "face": 0, "edits": edits
    }))
    .unwrap()
}

fn operations() -> Vec<Value> {
    vec![
        json!({"op": "setName", "id": 1, "text": "Kotoba Batch"}),
        json!({"op": "addGlyph", "name": "batch.b", "outline": [[
            {"op":"move", "to":[0,0]}, {"op":"line","to":[0,500]},
            {"op":"quad","control":[200,700],"to":[400,500]},
            {"op":"line","to":[400,0]}, {"op":"close"}
        ]]}),
        json!({"op": "setAdvance", "glyph": {"added":"batch.b"}, "value": 562}),
        json!({"op": "mapCharacter", "codepoint": 57344, "glyph": {"added":"batch.b"}}),
    ]
}

#[test]
fn adr0055_i1_batch_is_identical_for_the_same_ordered_operations() {
    with_font(|source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let manual = batch(operations());
        let returned_by_function = || batch(operations());
        let a = edit(&manual, source, &dir.path().join("manual")).unwrap();
        let b = edit(
            &returned_by_function(),
            source,
            &dir.path().join("function"),
        )
        .unwrap();
        assert_eq!(fs::read(a.font).unwrap(), fs::read(b.font).unwrap());
        assert_eq!(fs::read(a.record).unwrap(), fs::read(b.record).unwrap());
    });
}

#[test]
fn adr0055_i2_atomic_rejects_late_errors_and_changed_originals() {
    with_font(|source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let mut edits = operations();
        edits.push(edits[2].clone());
        let error = edit(&batch(edits), source, &out).unwrap_err();
        assert!(error.message.contains("5"), "{}", error.message);
        assert!(!out.exists());
        let mut changed = batch(operations());
        changed.sha256 = "0".repeat(64);
        assert!(edit(&changed, source, &out).is_err());
        assert!(!out.exists());
        for id in [0, 8, 13, 14] {
            let denied = batch(vec![
                json!({"op":"setName","id":id,"text":"Replace provenance"}),
            ]);
            let error = edit(&denied, source, &out).unwrap_err();
            assert!(error.message.contains("Operation 1"));
            assert!(!out.exists());
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    });
}

#[test]
fn adr0055_a1_pair_can_reference_the_just_added_glyph() {
    with_font(|source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let original = inspect(FONT, 0).unwrap();
        let mut edits = operations();
        edits.push(json!({
            "op":"setPair", "left":{"existing":0}, "right":{"added":"batch.b"}, "value":-80
        }));
        let result = edit(&batch(edits), source, &dir.path().join("out")).unwrap();
        let output = inspect(&fs::read(result.font).unwrap(), 0).unwrap();
        let new_id = original.glyphs.len() as u16;
        assert_eq!(output.characters[&57344], new_id);
        assert_eq!(output.glyphs[usize::from(new_id)].advance, 562);
        assert!(
            output
                .pairs
                .iter()
                .any(|pair| { pair.left == 0 && pair.right == new_id && pair.x_advance == -80 })
        );
    });
}

#[test]
fn adr0055_a1_pair_replaces_the_original_record() {
    with_font(|source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let original = inspect(FONT, 0).unwrap();
        let pair = original
            .pairs
            .iter()
            .find(|pair| pair.features.iter().any(|tag| tag == "kern"))
            .unwrap();
        let chosen = batch(vec![json!({
            "op":"setPair", "left":{"existing":pair.left},
            "right":{"existing":pair.right}, "value":-111
        })]);
        let result = edit(&chosen, source, &dir.path().join("out")).unwrap();
        let output = inspect(&fs::read(result.font).unwrap(), 0).unwrap();
        let mut expected = original.pairs.clone();
        for record in &mut expected {
            if record.left == pair.left && record.right == pair.right {
                record.first.values[2] = -111;
                record.x_advance = -111;
            }
        }
        assert_eq!(expected, output.pairs);
        assert_eq!(original.names, output.names);

        let reserved = vec!["Edit".to_owned()];
        let restricted = Source {
            font: source.font,
            bytes: source.bytes,
            documents: source.documents,
            reserved_font_names: Some(&reserved),
        };
        let denied = dir.path().join("reserved");
        let error = edit(&chosen, &restricted, &denied).unwrap_err();
        assert!(
            error.message.contains("reserved_font_name"),
            "{}",
            error.message
        );
        assert!(!denied.exists());
    });
}

#[test]
fn adr0055_i2_an_empty_batch_keeps_the_original_bytes() {
    with_font(|source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let edited = edit(&batch(Vec::new()), source, &dir.path().join("copy")).unwrap();
        assert_eq!(FONT, fs::read(edited.font).unwrap());
    });
}

#[test]
fn adr0060_i2_batch_reuses_the_outline_certificate_and_leaves_no_output() {
    with_font(|source| {
        let dir = ktav_fonts::tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let mut changes = vec![json!({"op": "setName", "id": 1, "text": "Kotoba Batch"})];
        changes.push(json!({"op": "addGlyph", "name": "touch", "outline": [[
            {"op":"move", "to":[100.0,110.0]}, {"op":"line", "to":[300.0,99.0]},
            {"op":"quad", "control":[451.0,102.0], "to":[596.0,96.0]},
            {"op":"line", "to":[900.0,110.0]}, {"op":"line", "to":[900.0,900.0]},
            {"op":"line", "to":[100.0,900.0]}, {"op":"close"}
        ], [
            {"op":"move", "to":[220.0,104.25]}, {"op":"line", "to":[220.0,500.0]},
            {"op":"line", "to":[670.0,500.0]}, {"op":"line", "to":[670.0,109.25]},
            {"op":"quad", "control":[445.0,94.25], "to":[220.0,104.25]}, {"op":"close"}
        ]]}));
        let error = edit(&batch(changes), source, &out).unwrap_err();
        assert_eq!(error.code, "outline_topology_unverified");
        assert_eq!(error.path.as_deref(), Some(source.font.path.as_path()));
        assert!(error.message.contains("glyph ID"));
        assert!(!out.exists());
    });
}
