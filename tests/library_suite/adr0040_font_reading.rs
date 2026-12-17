//! ADR 0040 I3: the inputs that were errors before the font reading moved to
//! sofel stay errors with the same exit code, and the readable ones stay
//! readable. The fixtures were built by the boundary tests of
//! `src/compose_ttf/readback.rs`.

use std::path::Path;
use std::process::{Command, Output, Stdio};

fn inspect(file: &str) -> Output {
    let state = ktav_fonts::tempfile::tempdir().unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/adr0040")
        .join(file);
    Command::new(env!("CARGO_BIN_EXE_ktav"))
        .arg("--state-dir")
        .arg(state.path())
        .args(["--json", "font", "inspect", "--file"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn adr0040_i3_inspecting_a_dfont_fails_with_exit_code_1() {
    let output = inspect("dfont.dfont");
    assert_eq!(output.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["code"], "invalid_font");
}

#[test]
fn adr0040_i1_i3_inspecting_a_truncated_head_succeeds_with_a_null_unit() {
    let output = inspect("truncated-head.ttf");
    assert_eq!(output.status.code(), Some(0));
    let inspection: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        inspection["faces"][0]["units_per_em"],
        serde_json::Value::Null
    );
    assert_eq!(inspection["faces"][0]["glyph_count"], 3);
}
