use ktav_fonts::fuzzing::{self, TARGETS};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

fn fuzz_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz")
}

fn random_bytes(len: usize, seed: u64) -> Vec<u8> {
    std::iter::successors(Some(seed), |state| {
        let state = state ^ (state << 13);
        let state = state ^ (state >> 7);
        Some(state ^ (state << 17))
    })
    .skip(1)
    .take(len)
    .map(|state| (state >> 24) as u8)
    .collect()
}

#[test]
fn adr0052_i2_roundtrips_at_input_boundaries() {
    fuzzing::roundtrip(b"");
    fuzzing::roundtrip(b"x");
    fuzzing::roundtrip(&random_bytes(20_000, 31));
    fuzzing::roundtrip(&random_bytes(4096, 421));
}

fn paths(root: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read_dir(root) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_str().unwrap().to_owned()
}

#[test]
fn adr0052_i3_seed_and_regression_inputs_match_the_parser_entry_points() {
    for (name, entry) in TARGETS {
        entry(b"");
        entry(b"x");
        for directory in ["seeds", "regressions"] {
            let files = paths(&fuzz_root().join(directory).join(name)).unwrap();
            if directory == "seeds" {
                assert!(!files.is_empty(), "no seed for {name}");
            }
            for file in files {
                let bytes = fs::read(&file).unwrap();
                assert!(
                    bytes.len() <= 20_000,
                    "{} exceeds the input limit",
                    file.display()
                );
                entry(&bytes);
                if let Some((_, prefix)) = bytes.split_last() {
                    entry(prefix);
                }
            }
        }
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn adr0052_i4_registered_targets_match_seed_directories_and_the_workflow() {
    let root = fuzz_root();
    let targets = paths(&root.join("fuzz_targets"))
        .unwrap()
        .into_iter()
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rs"))
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    let seeds = paths(&root.join("seeds"))
        .unwrap()
        .iter()
        .map(|path| file_name(path))
        .collect();
    let regressions = paths(&root.join("regressions"))
        .unwrap()
        .iter()
        .map(|path| file_name(path))
        .collect();
    let registered = TARGETS.iter().map(|(name, _)| (*name).to_owned()).collect();
    let matrix = include_str!("../../.github/workflows/fuzz-scheduled.yml")
        .lines()
        .find_map(|line| line.trim().strip_prefix("target: ["))
        .and_then(|line| line.strip_suffix(']'))
        .unwrap()
        .split(',')
        .map(|name| name.trim().to_owned())
        .collect();
    assert!(fuzzing::target_sets_match(
        &targets,
        &registered,
        &seeds,
        &matrix,
        &regressions
    ));
}

#[test]
fn adr0052_i4_rejects_mismatched_target_names() {
    let expected = BTreeSet::from(["zip".into()]);
    let unexpected = BTreeSet::from(["tar".into()]);
    assert!(!fuzzing::target_sets_match(
        &expected,
        &expected,
        &unexpected,
        &expected,
        &BTreeSet::new()
    ));
    assert!(!fuzzing::target_sets_match(
        &expected,
        &unexpected,
        &expected,
        &expected,
        &BTreeSet::new()
    ));
    assert!(!fuzzing::target_sets_match(
        &expected,
        &expected,
        &expected,
        &expected,
        &unexpected
    ));
}

fn scheduled_triggers_only(workflow: &str) -> bool {
    let keys: BTreeSet<_> = workflow
        .lines()
        .skip_while(|line| line.trim_end() != "on:")
        .skip(1)
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .take_while(|line| line.starts_with(' '))
        .filter_map(|line| {
            let key = line.strip_prefix("  ")?;
            if key.starts_with(' ') {
                return None;
            }
            key.split_once(':').map(|(key, _)| key)
        })
        .collect();
    keys == BTreeSet::from(["schedule", "workflow_dispatch"])
}

#[test]
fn adr0052_i5_only_scheduled_and_manual_events_start_the_workflow() {
    assert!(scheduled_triggers_only(include_str!(
        "../../.github/workflows/fuzz-scheduled.yml"
    )));
    assert!(!scheduled_triggers_only(
        "on:\n  schedule:\n    - cron: '23 3 * * 1,4'\n  workflow_dispatch:\n  push:\n"
    ));
}
