#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Resolved Cargo build-graph gate for production binaries.

The D11 source-pattern scanner is a fast supplementary guard: it reads text and
cannot see what Cargo actually resolves. This gate closes that gap by reading
``cargo metadata`` and inspecting the *resolved* dependency graph of every
production binary in the root workspace.

It fails closed when the quarantined simulator package ``paper-runner`` (or
its Rust library ``paper_runner_simulation``) appears in any production binary
graph, or when the simulator-enabling feature ``market-shaped-tests`` is active
on ``broker-adapter`` in that graph. Aliases are resolved through the metadata
package id rather than the local dependency name, so
``sim = { package = "paper-runner", ... }`` is detected. Target-specific
dependency tables are inspected with the same rule as ordinary dependencies,
so ``[target.'cfg(...)'.dependencies]`` cannot hide an edge. A Rust type alias
that names a synthetic type is a source-level construct; it is covered by
``scripts/check_synthetic_market_policy.py`` and by the cross-check in the
self-test below.

The gate is binding in CI and can be run directly with no arguments. Use
``--self-test`` for the adversarial injection tests, which need no Cargo.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

SIMULATOR_PACKAGE = "paper-runner"
SIMULATOR_LIB = "paper_runner_simulation"
SIMULATOR_FEATURE = "market-shaped-tests"
SIMULATOR_FEATURE_HOST = "broker-adapter"


def _package_map(metadata: dict) -> dict[str, dict]:
    """Return metadata package descriptors indexed by package id."""
    return {package["id"]: package for package in metadata.get("packages", [])}


def _is_simulator(package: dict) -> bool:
    """Report whether a package descriptor is the quarantined simulator."""
    if package.get("name") == SIMULATOR_PACKAGE:
        return True
    return any(
        target.get("name") == SIMULATOR_LIB for target in package.get("targets", [])
    )


def production_bin_ids(metadata: dict) -> list[str]:
    """Return ids of root-workspace packages that build a production binary."""
    members = set(metadata.get("workspace_members", []))
    return [
        package["id"]
        for package in metadata.get("packages", [])
        if package["id"] in members
        and any("bin" in target.get("kind", []) for target in package.get("targets", []))
    ]


def _reachable(metadata: dict, roots: list[str]) -> set[str]:
    """Return every package reachable from the roots in the resolved graph.

    All dependency kinds and all target cfgs are included. A production
    artifact must be safe for every target, so a target-specific edge or a
    dev-only edge that reaches the simulator is still a finding.
    """
    nodes = {
        node["id"]: node
        for node in (metadata.get("resolve") or {}).get("nodes", [])
    }
    seen: set[str] = set()
    stack = list(roots)
    while stack:
        package_id = stack.pop()
        if package_id in seen:
            continue
        seen.add(package_id)
        node = nodes.get(package_id, {})
        for dep in node.get("deps", []):
            stack.append(dep["pkg"])
    return seen


def graph_findings(metadata: dict) -> list[str]:
    """Return simulator package or feature violations in production graphs."""
    packages = _package_map(metadata)
    roots = production_bin_ids(metadata)
    findings: list[str] = []
    for root in roots:
        label = packages.get(root, {}).get("name", root)
        for package_id in _reachable(metadata, [root]):
            package = packages.get(package_id, {})
            name = package.get("name", package_id)
            if _is_simulator(package):
                findings.append(
                    f"{label}: quarantined simulator package `{name}` in production graph"
                )
            node = next(
                (
                    item
                    for item in (metadata.get("resolve") or {}).get("nodes", [])
                    if item["id"] == package_id
                ),
                {},
            )
            if name == SIMULATOR_FEATURE_HOST and SIMULATOR_FEATURE in node.get(
                "features", []
            ):
                findings.append(
                    f"{label}: simulator feature `{SIMULATOR_FEATURE}` active on `{name}`"
                )
    return findings


def manifest_findings(metadata: dict) -> list[str]:
    """Return forbidden dependencies declared by root-workspace packages.

    Cargo metadata reports the real package id of an aliased dependency in the
    resolved graph and its declared name/target in each package's dependency
    list. Both views are inspected so aliased and target-specific declarations
    get an actionable diagnostic even when no production binary reaches them.
    """
    members = set(metadata.get("workspace_members", []))
    findings: list[str] = []
    for package in metadata.get("packages", []):
        if package["id"] not in members:
            continue
        owner = package.get("name", package["id"])
        for dep in package.get("dependencies", []):
            name = dep.get("name", "")
            rename = dep.get("rename")
            target = dep.get("target")
            path = (dep.get("path") or "").replace("\\", "/")
            if name == SIMULATOR_PACKAGE or path.endswith("simulation/paper-runner"):
                detail = ""
                if rename:
                    detail += f" aliased as `{rename}`"
                if target:
                    detail += f" under target `{target}`"
                findings.append(
                    f"{owner}: dependency on quarantined simulator `{name}`{detail}"
                )
            if name == SIMULATOR_FEATURE_HOST and SIMULATOR_FEATURE in dep.get(
                "features", []
            ):
                findings.append(
                    f"{owner}: dependency activates `{SIMULATOR_FEATURE}` on `{name}`"
                )
    return findings


def all_findings(metadata: dict) -> list[str]:
    """Return the union of manifest-level and resolved-graph findings."""
    return manifest_findings(metadata) + graph_findings(metadata)


class CargoGraphTests(unittest.TestCase):
    """Adversarial tests for the resolved Cargo build-graph gate."""

    @staticmethod
    def _metadata(
        *,
        dep_name: str = "ordinary-crate",
        rename: str | None = None,
        target: str | None = None,
        dep_id: str = "path+file:///repo/crates/ordinary#0.1.0",
        dep_features: list[str] | None = None,
        resolved_features: list[str] | None = None,
    ) -> dict:
        """Build a minimal metadata document with one production binary."""
        root_id = "path+file:///repo/apps/prod#0.1.0"
        dep_features = dep_features or []
        resolved_features = resolved_features or []
        return {
            "workspace_members": [root_id],
            "packages": [
                {
                    "id": root_id,
                    "name": "prod",
                    "targets": [{"kind": ["bin"], "name": "prod"}],
                },
                {
                    "id": dep_id,
                    "name": dep_name,
                    "targets": [{"kind": ["lib"], "name": dep_name.replace("-", "_")}],
                },
            ],
            "resolve": {
                "nodes": [
                    {
                        "id": root_id,
                        "features": [],
                        "deps": [{"pkg": dep_id, "name": rename or dep_name,
                                  "dep_kinds": [{"kind": None, "target": target}]}],
                    },
                    {"id": dep_id, "features": resolved_features, "deps": []},
                ]
            },
            "_declared": [
                {
                    "name": dep_name,
                    "rename": rename,
                    "target": target,
                    "features": dep_features,
                    "path": None,
                }
            ],
        }

    def _with_declared(self, metadata: dict) -> dict:
        """Attach synthetic package dependency declarations used by tests."""
        declared = metadata.pop("_declared")
        metadata["packages"][0]["dependencies"] = declared
        return metadata

    def test_clean_production_graph_passes(self) -> None:
        """Verify an ordinary production binary graph has no findings."""
        metadata = self._with_declared(self._metadata())
        self.assertEqual(all_findings(metadata), [])

    def test_aliased_simulator_dependency_is_detected(self) -> None:
        """Verify an alias with `package = paper-runner` fails closed."""
        sim_id = "path+file:///repo/simulation/paper-runner#0.1.0"
        metadata = self._metadata(dep_name=SIMULATOR_PACKAGE, rename="sim", dep_id=sim_id)
        metadata["packages"][1]["name"] = SIMULATOR_PACKAGE
        metadata = self._with_declared(metadata)
        text = " ".join(all_findings(metadata))
        self.assertIn(SIMULATOR_PACKAGE, text)
        self.assertIn("aliased as `sim`", text)
        self.assertTrue(any("production graph" in item for item in graph_findings(metadata)))

    def test_target_specific_simulator_dependency_is_detected(self) -> None:
        """Verify a target-specific dependency table cannot hide the simulator."""
        sim_id = "path+file:///repo/simulation/paper-runner#0.1.0"
        metadata = self._metadata(
            dep_name=SIMULATOR_PACKAGE,
            target='cfg(target_os = "linux")',
            dep_id=sim_id,
        )
        metadata["packages"][1]["name"] = SIMULATOR_PACKAGE
        metadata = self._with_declared(metadata)
        text = " ".join(all_findings(metadata))
        self.assertIn("under target `cfg(target_os = \"linux\")`", text)
        self.assertTrue(any("production graph" in item for item in graph_findings(metadata)))

    def test_simulator_feature_activation_is_detected(self) -> None:
        """Verify an active broker-adapter simulator feature fails closed."""
        broker_id = "path+file:///repo/crates/broker-adapter#0.1.0"
        metadata = self._metadata(
            dep_name=SIMULATOR_FEATURE_HOST,
            dep_id=broker_id,
            dep_features=[SIMULATOR_FEATURE],
            resolved_features=[SIMULATOR_FEATURE],
        )
        metadata["packages"][1]["name"] = SIMULATOR_FEATURE_HOST
        metadata = self._with_declared(metadata)
        text = " ".join(all_findings(metadata))
        self.assertIn(SIMULATOR_FEATURE, text)
        self.assertTrue(any("simulator feature" in item for item in graph_findings(metadata)))

    def test_rust_type_alias_is_covered_by_source_scanner(self) -> None:
        """Verify a synthetic Rust type alias is a scanner finding, not a graph finding."""
        from check_synthetic_market_policy import scan_text

        source = "type Handle = SimulatedBroker;\n"
        findings = scan_text(source, path="apps/prod/src/lib.rs")
        self.assertTrue(findings)
        self.assertTrue(any(item.rule == "synthetic-type-alias" for item in findings))


def main() -> int:
    """Inspect the resolved production graph and return a process exit status."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(CargoGraphTests)
        result = unittest.TextTestRunner(verbosity=1).run(suite)
        return 0 if result.wasSuccessful() else 1
    result = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT,
        check=True,
        text=True,
        capture_output=True,
    )
    metadata = json.loads(result.stdout)
    findings = all_findings(metadata)
    for finding in findings:
        print(f"[FAIL] {finding}")
    if findings:
        print(f"cargo build graph: {len(findings)} violation(s)", file=sys.stderr)
        return 1
    count = len(production_bin_ids(metadata))
    print(
        f"cargo build graph: {count} production binary target(s), "
        "0 simulator package(s), 0 simulator feature activation(s)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
