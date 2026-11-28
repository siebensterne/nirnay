// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Evidence that the dataset execution probe does not overclaim NDC verification.

use std::path::PathBuf;

fn probe_source() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("bin")
        .join("paper_run.rs");
    std::fs::read_to_string(path).expect("read probe source")
}

#[test]
fn probe_records_structural_and_digest_only_caveat() {
    let source = probe_source();
    assert!(
        source.contains("structurally VERIFIED NDC manifest/receipt pair"),
        "the probe must not claim it verified the NDC release itself"
    );
    assert!(
        source.contains("ACCEPTED dataset proof"),
        "the dataset proof must be described as structurally declared"
    );
    assert!(
        source.contains("caller-supplied proof files declare `VERIFIED`,"),
        "the VERIFIED state must be named as caller-declared"
    );
    assert!(
        source.contains("`ADMITTED` and `ACCEPTED` states"),
        "the ADMITTED and ACCEPTED states must be named as caller-declared"
    );
}

#[test]
fn probe_records_no_signature_or_authenticity_claim() {
    let source = probe_source();
    assert!(
        source.contains("does **NOT** verify NDC")
            && source.contains("signatures or release authenticity"),
        "the probe must state that it performs no signature or authenticity check"
    );
    assert!(
        source.contains("grants no rights or dataset")
            && source.contains("acceptance. A positive result"),
        "a positive probe must not be described as an admission decision"
    );
    assert!(
        source.contains("execution-path preflight only"),
        "the probe result must be scoped to the execution path"
    );
}
