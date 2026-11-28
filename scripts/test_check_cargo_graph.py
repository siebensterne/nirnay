# SPDX-License-Identifier: Apache-2.0
"""Binding pytest wrapper for the resolved Cargo build-graph gate.

``scripts/check_cargo_graph.py --self-test`` proves the detector logic; this
test applies the same logic to the live root-workspace metadata so the gate is
part of the ordinary pytest gate as well as the CI shell step.
"""
from __future__ import annotations

import json
import subprocess
from pathlib import Path

from check_cargo_graph import all_findings

ROOT = Path(__file__).resolve().parents[1]


def test_production_build_graph_excludes_the_simulator() -> None:
    """Verify resolved production binaries contain no simulator package or feature."""
    result = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT,
        check=True,
        text=True,
        capture_output=True,
    )
    assert all_findings(json.loads(result.stdout)) == []
