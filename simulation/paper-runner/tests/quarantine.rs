// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Quarantine boundary checks for the simulation-only paper runner.

use std::path::{
    Path, //
    PathBuf,
};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn workspace_dir() -> PathBuf {
    crate_dir().join("..").join("..")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("read quarantine source")
}

#[test]
fn crate_lives_outside_the_production_application_surface() {
    let display = crate_dir().display().to_string();
    assert!(
        display.contains("simulation/paper-runner"),
        "the crate must be quarantined under simulation/: {display}"
    );
    let workspace = read(&workspace_dir().join("Cargo.toml"));
    assert!(
        workspace.contains("\"simulation/paper-runner\""),
        "the workspace must name the quarantined member path"
    );
    assert!(
        !workspace.contains("\"apps/paper-runner\""),
        "the workspace must not list this crate as a production app"
    );
}

#[test]
fn quarantined_crate_is_not_a_production_binary() {
    let manifest = read(&crate_dir().join("Cargo.toml"));
    assert!(
        manifest.contains("name = \"paper_runner_simulation\""),
        "the Rust library crate must be renamed for simulation"
    );
    assert!(
        manifest.contains("name = \"paper-runner-simulation\""),
        "the executable must be renamed for simulation"
    );
    assert!(
        manifest.contains("SIMULATION ONLY"),
        "the package description must state the simulation-only boundary"
    );
    assert!(
        !manifest.contains("name = \"paper_run\""),
        "no production-named paper_run binary may remain"
    );
}

#[test]
fn no_approval_literal_is_constructed_in_production_sources() {
    let root = workspace_dir();
    let mut found = Vec::new();
    for area in ["crates", "apps"] {
        collect_sources(&root.join(area), &mut found);
    }
    let mut offenders = Vec::new();
    for path in found {
        let text = read(&path);
        if text.contains("ArtifactStatus::ApprovedForPaper")
            || text.contains("paper-synthetic-statement")
        {
            offenders.push(path.display().to_string());
        }
    }
    assert!(
        offenders.is_empty(),
        "production sources must not build approval or synthetic statement evidence: {offenders:?}"
    );
}

fn collect_sources(directory: &Path, output: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if name == "tests" || name == "target" {
            continue;
        }
        if path.is_dir() {
            collect_sources(&path, output);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            output.push(path);
        }
    }
}
