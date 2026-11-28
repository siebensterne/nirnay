// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! SIMULATION ONLY: run one bounded synthetic fixture pass from a JSON input
//! and publish its report. This executable is quarantined under `simulation/`;
//! it is not a production paper service and never reaches a venue.
//!
//! STARTUP INTEGRATION BOUNDARY ONLY: the default path is an explicitly labelled
//! EphemeralSimulation. `--persistent` is an explicit opt-in to the recovery
//! transaction and fails closed here because this harness has no owner-provisioned
//! recovery root, real durable adapters or authority locks. It never contacts a
//! provider, collects market data, runs an experiment or holdout, or reaches a
//! live execution adapter. A real, caller-supplied strategy artifact is required;
//! this binary never fabricates approval or validation metadata itself.

use std::{
    fs, //
    io::Write,
    path::PathBuf,
};

use paper_runner_simulation::PaperInput;

const USAGE: &str = "usage: paper-runner-simulation <input.json> <output.json> <oms-dir> <strategy-artifact.json> [--persistent]";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let input = arguments.next().ok_or(USAGE)?;
    let output = arguments.next().ok_or(USAGE)?;
    let oms_dir = arguments.next().ok_or(USAGE)?;
    let artifact = arguments.next().ok_or(USAGE)?;

    let persistent = arguments.any(|argument| argument == "--persistent");
    if persistent {
        // No real durable control/decision adapters or owner-provisioned
        // recovery root exist in this harness. Fail closed rather than fabricate
        // an authority from simulation state.
        return Err(concat!(
            "NOT-READY: persistent startup requires an owner-provisioned recovery ",
            "root and real durable control/decision adapters; none are available in ",
            "this harness"
        )
        .into());
    }
    if !fs::metadata(&artifact).is_ok_and(|metadata| metadata.is_file()) {
        return Err("SIMULATION-ONLY: strategy artifact file is missing".into());
    }

    let bytes = fs::read(&input)?;
    let mut paper_input: PaperInput = serde_json::from_slice(&bytes)?;
    paper_input.strategy_artifact_path = artifact;
    let oms_path = PathBuf::from(&oms_dir).join("oms.journal");
    if let Some(parent) = oms_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let run = paper_runner_simulation::run_paper(&paper_input, &oms_path)
        .map_err(|error| error.to_string())?;
    let report = serde_json::to_vec_pretty(&run.report)?;
    let mut file = fs::File::create(&output)?;
    file.write_all(&report)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    eprintln!("SIMULATION-ONLY: {}", run.identity.label);
    eprintln!("mode={}", run.identity.label);
    eprintln!("digest={}", run.report.run_digest);
    Ok(())
}
