// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Static proof that `SimulatedBroker` is absent from the production surface.
//!
//! A production application builds broker-adapter with default features. The
//! crate root gates both the module and its re-exports on the explicit
//! `market-shaped-tests` opt-in, so a production binary that imports the
//! simulator cannot compile. Contract tests enable the feature explicitly.

use std::path::PathBuf;

fn source(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(path).expect("read broker-adapter source")
}

const GATE: &str = "#[cfg(any(test, feature = \"market-shaped-tests\"))]";

#[test]
fn simulator_module_is_gated() {
    let lib = source("src/lib.rs");
    assert!(
        lib.contains(&format!("{GATE}\npub mod simulator;")),
        "the simulator module must be directly behind the simulation gate"
    );
    assert!(
        lib.contains(&format!("{GATE}\npub use simulator::{{")),
        "the simulator re-exports must be directly behind the simulation gate"
    );
}

#[test]
fn simulator_is_not_a_default_feature() {
    let manifest = source("Cargo.toml");
    assert!(
        !manifest.contains("default ="),
        "no default feature may expose the simulator to production builds"
    );
    assert!(
        manifest.contains("market-shaped-tests = []"),
        "the opt-in gate feature must be declared"
    );
    assert!(
        manifest.contains("required-features = [\"market-shaped-tests\"]"),
        "simulator contract tests must require the explicit opt-in"
    );
}

#[test]
fn production_source_never_imports_the_simulator() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let mut found = Vec::new();
    for area in ["crates", "apps"] {
        let mut stack = vec![root.join(area)];
        while let Some(directory) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let display = path.display().to_string();
                if display.contains("broker-adapter") || display.contains("target") {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    if text.contains("SimulatedBroker") {
                        found.push(display);
                    }
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "production source must not import the simulator: {found:?}"
    );
}
