//! ADR 0040 I1 and I3: the composed fonts and the error codes of
//! `compose_ttf::export` stay as they were before the font reading moved to
//! sofel.
//!
//! The tests call `export` through this module. Each call is named by the
//! test binary, the test and the number of the call in the test, and its
//! result is the SHA-256 of the written font or the error code. The expected
//! results are in `tests/fixtures/adr0040/exports/<binary>.tsv`.
//!
//! To record them again, remove the file of the binary and run its tests
//! with `KTAV_ADR0040_RECORD=1`.

use ktav_fonts::compose::{Recipe, Source};
use ktav_fonts::compose_ttf::{Allocation, Export};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

fn split_thread_name(thread_name: &str) -> (&str, &str) {
    match thread_name.split_once("::") {
        Some((module, test_name)) => (module, test_name),
        None => (env!("CARGO_CRATE_NAME"), thread_name),
    }
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/adr0040/exports")
}

fn golden(binary: &str) -> PathBuf {
    golden_dir().join(format!("{binary}.tsv"))
}

fn expected(binary: &str) -> Option<&'static BTreeMap<String, String>> {
    static EXPECTED: OnceLock<BTreeMap<String, BTreeMap<String, String>>> = OnceLock::new();
    let all = EXPECTED.get_or_init(|| {
        let mut by_binary = BTreeMap::new();
        let Ok(entries) = std::fs::read_dir(golden_dir()) else {
            return by_binary;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("tsv") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let map = std::fs::read_to_string(&path)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect();
            by_binary.insert(stem.to_owned(), map);
        }
        by_binary
    });
    all.get(binary)
}

pub fn export(
    recipe: &Recipe,
    sources: &[Source<'_>],
    allocations: &[Allocation],
    destination: &Path,
) -> ktav_fonts::Result<Export> {
    let result = ktav_fonts::compose_ttf::export(recipe, sources, allocations, destination);
    let value = match &result {
        Ok(export) => ktav_fonts::sha256(&std::fs::read(export.font.as_ref().unwrap()).unwrap()),
        Err(error) => format!("err:{}", error.code),
    };
    let call = CALLS.with(|calls| {
        calls.set(calls.get() + 1);
        calls.get()
    });
    let thread = std::thread::current();
    let (binary, test_name) = split_thread_name(thread.name().unwrap_or("unnamed"));
    let key = format!("{test_name}#{call}");
    if std::env::var_os("KTAV_ADR0040_RECORD").is_some() {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(golden(binary))
            .unwrap();
        file.write_all(format!("{key}\t{value}\n").as_bytes())
            .unwrap();
    } else {
        let recorded = expected(binary).and_then(|map| map.get(&key));
        assert_eq!(
            recorded,
            Some(&value),
            "ADR 0040: the export {binary}::{key} differs from the recorded result"
        );
    }
    result
}
