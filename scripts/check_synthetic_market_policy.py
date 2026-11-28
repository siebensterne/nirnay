#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Structural gate for the D11 retired synthetic boundary.

D11 retired synthetic market generators, fake market sessions and market-shaped
fixtures from the active research-to-paper path. The historical name table in
this gate named generators that no longer exist, so it passed while the current
application still carried synthetic market identities.

This gate inspects structure for the named current identifiers and for the
injected patterns exercised by its self-test: Rust item names containing
``synthetic``, Rust type aliases resolving to a synthetic type, the named
application symbols, evidence-label literals, provider admission in research
admission modules, market-shaped fixture registration outside test targets, and
quarantined names in Cargo dependency entries including single-line aliases and
target-specific dependency tables. Rust comments are excluded before scanning,
so documentation mentioning a quarantined name is not a finding. A multi-line
alias table is outside this single-line regex coverage; the resolved metadata
gate in ``scripts/check_cargo_graph.py`` covers it.

Banned identifiers and literals are permitted only inside the explicit D11
boundary: the top-level ``simulation/`` quarantine prefix, or a ``*/tests/*``
test target. Production source targets may permit a banned shape only through
an exact (path, symbol) ``EXCEPTIONS`` entry. Dependencies on a quarantined
crate are rejected in every Cargo manifest, so no production target can acquire
one through another manifest.

This gate is a FAST SUPPLEMENTARY GUARD, not a semantic analyser and not a
build-graph proof. It matches named identifiers and shapes in text; it cannot
prove that an arbitrary, unrecognised symbol carries no synthetic market
semantics, and it cannot see what Cargo resolves. The resolved-graph control is
``scripts/check_cargo_graph.py``. The self-tests named ``test_*_is_*limited``
and ``test_dependency_rule_ignores_table_form`` state the known coverage limits
explicitly.

The gate is binding through ``make check-static`` and ``make check``. Run
``--self-test`` for the adversarial injection tests and the limit tests.
"""
from __future__ import annotations

import argparse
import re
import sys
import tempfile
import unittest
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]
SELF_REL = Path(__file__).resolve().relative_to(ROOT).as_posix()

EXCLUDED_DIRS = frozenset(
    {".git", ".venv", "venv", "target", "build", "dist", "__pycache__",
     ".pytest_cache", "extras", "evidence"}
)
SCAN_SUFFIXES = frozenset(
    {".py", ".rs", ".q", ".sh", ".bash", ".zsh", ".c", ".cc", ".cpp", ".h",
     ".hpp", ".yml", ".yaml", ".toml", ".ini", ".json", ".proto"}
)
SCAN_NAMES = frozenset({"Makefile", "Dockerfile"})

# The explicit D11 simulation boundary. The top-level ``simulation/`` prefix is
# quarantined by architecture: it carries no production claim, no durable
# authority and no live adapter. Synthetic market shapes are legitimate there
# and in ``*/tests/*`` targets, and nowhere in the production application tree.
SIMULATION_PREFIX = "simulation"

# Structural detectors. Each detector recognises a *shape*, not a historical
# inventory of retired names, so a newly invented application symbol is caught.
RUST_ITEM_RE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"(?:fn|struct|enum|union|const|static|type)\s+([A-Za-z_]\w*)\b",
    re.MULTILINE,
)
# Coverage limit 1: this matches only the identifiers named in
# BANNED_RUST_SYMBOLS below. An arbitrary new symbol with no recognised shape
# is not rejected; see test_symbol_rule_is_name_limited.
RUST_SYMBOL_RE = re.compile(r"\b[A-Z][A-Za-z0-9_]*\b")
RUST_STRING_RE = re.compile(r'"([^"\\]*(?:\\.[^"\\]*)*)"')
RUST_SYNTHETIC_SHAPE_RE = re.compile(r"synthetic", re.IGNORECASE)
PAPER_SYNTHETIC_LABEL_RE = re.compile(r"paper[-_]synthetic[-_][a-z]+", re.IGNORECASE)
BANNED_LITERALS = frozenset({"paper-synthetic-statement", "Synthetic paper index"})
BANNED_RUST_SYMBOLS = frozenset({"SimulatedBroker", "ApprovedForPaper"})
PY_MARKER_RE = re.compile(r"@pytest\.mark\.market_shaped_fixture\b")
PY_PROVIDER_RE = re.compile(r"\b(?:source_)?provider\b")
PY_SYNTHETIC_RE = re.compile(r"\bsynthetic\b")
# Target-specific tables (``[target.'cfg(...)'.dependencies]``) are dependency
# sections too; a quarantined edge hidden behind a cfg is still a finding.
CARGO_SECTION_RE = re.compile(
    r"^\s*\[(?:target\.[^\]]+\.)?(?:dev-|build-)?dependencies(?:\.[^\]]+)?\]\s*$",
    re.MULTILINE,
)
# Coverage limit 3: only inline ``name = ...`` entries are treated as declared
# dependencies. A dependency expressed as a ``[dependencies.<name>]`` table is
# not recognised; see test_dependency_rule_ignores_table_form.
CARGO_ENTRY_RE = re.compile(r"^\s*([A-Za-z0-9_-]+)\s*=", re.MULTILINE)
# An alias hides the real package behind a neutral key:
# ``sim = { package = "paper-runner", path = "..." }``.
CARGO_PACKAGE_ALIAS_RE = re.compile(r"\bpackage\s*=\s*[\"']([^\"']+)[\"']")
RUST_TYPE_ALIAS_RE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?type\s+([A-Za-z_]\w*)\s*=\s*([^;]+);", re.MULTILINE
)
QUARANTINED_DEPENDENCY_RE = re.compile(
    r"synthetic|simulation|market[-_]shaped|paper[-_]runner|(?:^|[-_])sim(?:[-_]|$)",
    re.IGNORECASE,
)

# Exact (path, symbol) inventory of the quarantined simulation harness. The
# simulation/ prefix is itself the explicit D11 boundary, so these entries
# document the inventory rather than widen the permission: a new synthetic name
# in a production source file is still rejected even when that file already has
# an entry here. Each entry names the isolation that makes it legitimate.
EXCEPTIONS: frozenset[tuple[str, str]] = frozenset({
    # simulation/paper-runner is the quarantined ephemeral paper harness. It
    # carries no production claim, no durable authority and no live adapter.
    ("simulation/paper-runner/src/lib.rs", "synthetic_session"),
    (
        "simulation/paper-runner/src/lib.rs",
        "synthetic_control_release_is_not_another_authoritys_authorization",
    ),
    ("simulation/paper-runner/src/lib.rs", "SimulatedBroker"),
    ("simulation/paper-runner/src/lib.rs", "ApprovedForPaper"),
    ("simulation/paper-runner/src/lib.rs", "paper-synthetic-statement"),
    ("simulation/paper-runner/src/lib.rs", "paper-synthetic-operator"),
    ("simulation/paper-runner/src/lib.rs", "paper-synthetic-release"),
    ("simulation/paper-runner/src/lib.rs", "paper-synthetic-resolution"),
    ("simulation/paper-runner/src/lib.rs", "Synthetic paper index"),
    # The in-process broker simulator and its target tests are isolated.
    ("crates/broker-adapter/src/lib.rs", "SimulatedBroker"),
    ("crates/broker-adapter/src/simulator.rs", "SimulatedBroker"),
    ("crates/broker-adapter/tests/contract.rs", "SimulatedBroker"),
    # The static gate test names the simulator only to assert it is gated out
    # of the default standalone production build.
    ("crates/broker-adapter/tests/simulation_gate.rs", "SimulatedBroker"),
    # An abstract artifact status and a negative test that forges it to prove
    # refusal. Neither admits synthetic market data.
    ("crates/strategy-runtime/src/artifact.rs", "ApprovedForPaper"),
    ("crates/strategy-runtime/tests/parity.rs", "ApprovedForPaper"),
})


@dataclass(frozen=True, slots=True)
class Finding:
    """One prohibited structural construct occurrence."""

    path: str
    line: int
    rule: str
    match: str

    def __str__(self) -> str:
        """Render a single actionable finding."""
        return f"{self.path}:{self.line}: {self.rule}: {self.match}"


def _line_of(text: str, offset: int) -> int:
    """Return the one-based line number for a character offset."""
    return text.count("\n", 0, offset) + 1


def _skip_rust_string(text: str, index: int) -> int:
    """Return the index just past a Rust string literal beginning at index."""
    if text[index] == "r":
        cursor = index + 1
        hashes = 0
        while cursor < len(text) and text[cursor] == "#":
            hashes += 1
            cursor += 1
        if cursor >= len(text) or text[cursor] != '"':
            return index + 1
        terminator = '"' + "#" * hashes
        end = text.find(terminator, cursor + 1)
        return len(text) if end < 0 else end + len(terminator)
    cursor = index + 1
    while cursor < len(text):
        if text[cursor] == "\\":
            cursor += 2
            continue
        if text[cursor] == '"':
            return cursor + 1
        cursor += 1
    return len(text)


def _strip_rust_comments(text: str) -> str:
    """Blank Rust comments while preserving offsets, newlines and strings."""
    chars = list(text)
    index = 0
    while index < len(text):
        char = text[index]
        if char == '"' or (
            char == "r" and re.match(r'r#*"', text[index:])
        ):
            index = _skip_rust_string(text, index)
            continue
        if text.startswith("//", index):
            while index < len(text) and text[index] != "\n":
                chars[index] = " "
                index += 1
            continue
        if text.startswith("/*", index):
            depth = 1
            chars[index] = " "
            chars[index + 1] = " "
            index += 2
            while index < len(text) and depth:
                if text.startswith("/*", index):
                    depth += 1
                    chars[index] = " "
                    chars[index + 1] = " "
                    index += 2
                    continue
                if text.startswith("*/", index):
                    depth -= 1
                    chars[index] = " "
                    chars[index + 1] = " "
                    index += 2
                    continue
                if text[index] != "\n":
                    chars[index] = " "
                index += 1
            continue
        index += 1
    return "".join(chars)


def _in_simulation_quarantine(path: str) -> bool:
    """Report whether a path sits under the explicit D11 simulation prefix."""
    parts = PurePosixPath(path).parts
    return bool(parts) and parts[0] == SIMULATION_PREFIX


def _is_test_target(path: str) -> bool:
    """Report whether a path is inside a ``*/tests/*`` target."""
    return "tests" in PurePosixPath(path).parts


def _banned_shape_permitted(path: str, symbol: str) -> bool:
    """Report whether a banned shape is legitimate at this path under D11."""
    return (
        (path, symbol) in EXCEPTIONS
        or _in_simulation_quarantine(path)
        or _is_test_target(path)
    )


def _is_test_path(path: str) -> bool:
    """Report whether a Python path is a test target rather than production."""
    parts = Path(path).parts
    name = parts[-1] if parts else ""
    return _is_test_target(path) or name.startswith("test_") or name.endswith("_test.py")


# Coverage limit 2: provider-admission scanning is restricted to production
# research admission modules. Provenance labels elsewhere are out of scope;
# see test_provider_admission_is_path_limited.
def _is_research_admission(path: str) -> bool:
    """Report whether a Python path is production research admission code."""
    return path.startswith("research/python/src/") and "admission" in path


def _rust_findings(text: str, path: str) -> list[Finding]:
    """Detect banned Rust item shapes, symbols, aliases and evidence labels."""
    findings: list[Finding] = []
    text = _strip_rust_comments(text)
    for match in RUST_TYPE_ALIAS_RE.finditer(text):
        alias = match.group(1)
        right_hand_side = match.group(2)
        banned = [symbol for symbol in BANNED_RUST_SYMBOLS if symbol in right_hand_side]
        if not banned and not RUST_SYNTHETIC_SHAPE_RE.search(right_hand_side):
            continue
        permitted_symbol = banned[0] if banned else alias
        if _banned_shape_permitted(path, permitted_symbol):
            continue
        findings.append(Finding(path, _line_of(text, match.start(1)),
                                "synthetic-type-alias",
                                f"{alias} = {right_hand_side.strip()}"))
    for match in RUST_ITEM_RE.finditer(text):
        symbol = match.group(1)
        if not RUST_SYNTHETIC_SHAPE_RE.search(symbol) and symbol not in BANNED_RUST_SYMBOLS:
            continue
        if _banned_shape_permitted(path, symbol):
            continue
        findings.append(Finding(path, _line_of(text, match.start(1)),
                                "synthetic-application-item", symbol))
    for match in RUST_SYMBOL_RE.finditer(text):
        symbol = match.group(0)
        if symbol not in BANNED_RUST_SYMBOLS or _banned_shape_permitted(path, symbol):
            continue
        findings.append(Finding(path, _line_of(text, match.start()),
                                "banned-application-symbol", symbol))
    for match in RUST_STRING_RE.finditer(text):
        literal = match.group(1)
        banned = literal in BANNED_LITERALS or bool(PAPER_SYNTHETIC_LABEL_RE.fullmatch(literal))
        if not banned or _banned_shape_permitted(path, literal):
            continue
        findings.append(Finding(path, _line_of(text, match.start()),
                                "banned-evidence-label", literal))
    return findings


def _python_findings(text: str, path: str) -> list[Finding]:
    """Detect market-shaped fixture registration and synthetic provider admission."""
    findings: list[Finding] = []
    for match in PY_MARKER_RE.finditer(text):
        if _in_simulation_quarantine(path) or _is_test_path(path):
            continue
        findings.append(Finding(path, _line_of(text, match.start()),
                                "production-market-shaped-fixture", match.group(0)))
    if _is_research_admission(path):
        for line_number, line in enumerate(text.splitlines(), 1):
            if PY_PROVIDER_RE.search(line) and PY_SYNTHETIC_RE.search(line):
                findings.append(Finding(path, line_number,
                                        "production-provider-admission", "provider = synthetic"))
    return findings


def _cargo_findings(text: str, path: str) -> list[Finding]:
    """Detect dependencies on a quarantined simulation crate by declared name."""
    findings: list[Finding] = []
    sections: list[tuple[int, int]] = []
    for match in CARGO_SECTION_RE.finditer(text):
        start = match.end()
        following = CARGO_SECTION_RE.search(text, start)
        sections.append((start, following.start() if following else len(text)))
    for start, end in sections:
        for match in CARGO_ENTRY_RE.finditer(text, start, end):
            name = match.group(1)
            line_end = text.find("\n", match.end(), end)
            if line_end < 0:
                line_end = end
            alias = CARGO_PACKAGE_ALIAS_RE.search(text, match.end(), line_end)
            declared = alias.group(1) if alias else name
            if not QUARANTINED_DEPENDENCY_RE.search(declared):
                continue
            if (path, declared) in EXCEPTIONS:
                continue
            findings.append(Finding(path, _line_of(text, match.start(1)),
                                    "quarantined-simulation-dependency", declared))
    return findings


def scan_text(text: str, *, path: str = "<text>") -> list[Finding]:
    """Return prohibited structural findings in one source text."""
    if path.endswith(".rs"):
        findings = _rust_findings(text, path)
    elif path.endswith(".py"):
        findings = _python_findings(text, path)
    elif Path(path).name == "Cargo.toml":
        findings = _cargo_findings(text, path)
    else:
        findings = []
    unique: dict[tuple[int, str, str], Finding] = {
        (item.line, item.rule, item.match): item for item in findings
    }
    return [unique[key] for key in sorted(unique)]


def is_scan_path(path: Path, root: Path = ROOT) -> bool:
    """Report whether a file is active source scanned by this gate."""
    try:
        relative = path.resolve().relative_to(root.resolve())
    except ValueError:
        return False
    if any(part in EXCLUDED_DIRS for part in relative.parts[:-1]):
        return False
    if relative.as_posix() == SELF_REL:
        return False
    return relative.name in SCAN_NAMES or relative.suffix in SCAN_SUFFIXES


def iter_source_files(root: Path = ROOT) -> list[Path]:
    """Return every active source file under ``root`` in deterministic order."""
    return sorted(path for path in root.rglob("*") if path.is_file() and is_scan_path(path, root))


def check(root: Path = ROOT) -> list[Finding]:
    """Scan the active source tree and return all findings."""
    findings: list[Finding] = []
    for path in iter_source_files(root):
        text = path.read_text(encoding="utf-8", errors="replace")
        findings.extend(scan_text(text, path=path.relative_to(root).as_posix()))
    return findings


class SyntheticMarketPolicyTests(unittest.TestCase):
    """Adversarial tests for the structural source-policy gate."""

    def test_current_synthetic_session_is_detected(self) -> None:
        """Verify a current synthetic session item is detected."""
        text = "fn synthetic_session(input: &PaperInput) -> Result<KernelSession, String> {}\n"
        rules = {finding.rule for finding in scan_text(text, path="apps/prod/src/lib.rs")}
        self.assertEqual(rules, {"synthetic-application-item"})

    def test_current_application_symbols_are_detected(self) -> None:
        """Verify current application broker and approval symbols are detected."""
        text = (
            "use broker_adapter::SimulatedBroker;\n"
            "status: ArtifactStatus::ApprovedForPaper,\n"
        )
        rules = {finding.rule for finding in scan_text(text, path="apps/prod/src/lib.rs")}
        self.assertEqual(rules, {"banned-application-symbol"})

    def test_current_evidence_labels_are_detected(self) -> None:
        """Verify current synthetic evidence labels are detected."""
        text = (
            'name: "Synthetic paper index".to_owned(),\n'
            'statement_ref: "paper-synthetic-statement".to_owned(),\n'
        )
        findings = scan_text(text, path="apps/prod/src/lib.rs")
        self.assertEqual({item.match for item in findings},
                         {"Synthetic paper index", "paper-synthetic-statement"})

    def test_market_shaped_fixture_in_production_is_detected(self) -> None:
        """Verify a market-shaped fixture marker in production is detected."""
        text = "@pytest.mark.market_shaped_fixture\ndef test_x():\n    pass\n"
        findings = scan_text(text, path="research/python/src/quantlab/admission.py")
        self.assertEqual({item.rule for item in findings}, {"production-market-shaped-fixture"})

    def test_synthetic_provider_in_research_admission_is_detected(self) -> None:
        """Verify a synthetic provider in production research admission is detected."""
        text = "provider = \"synthetic\"\nsource_provider = \"synthetic\"\n"
        findings = scan_text(text, path="research/python/src/quantlab/dataset_admission.py")
        self.assertTrue(all(item.rule == "production-provider-admission" for item in findings))
        self.assertEqual(len(findings), 2)

    def test_quarantined_dependency_is_detected(self) -> None:
        """Verify a dependency on a quarantined simulation crate is detected."""
        text = "[dependencies]\nnirnay-simulation = \"0.1\"\n"
        findings = scan_text(text, path="apps/prod/Cargo.toml")
        self.assertEqual({item.match for item in findings}, {"nirnay-simulation"})
        self.assertTrue(all(item.rule == "quarantined-simulation-dependency" for item in findings))

    def test_feature_flag_is_not_a_dependency(self) -> None:
        """Verify a quarantined feature name in the features table is not a dependency."""
        text = "[features]\nmarket-shaped-tests = []\n"
        self.assertEqual(scan_text(text, path="crates/prod/Cargo.toml"), [])

    def test_aliased_cargo_dependency_is_detected(self) -> None:
        """Verify a neutral key aliasing the simulator package fails closed."""
        text = (
            "[dependencies]\n"
            'sim = { package = "paper-runner", path = "../../simulation/paper-runner" }\n'
        )
        findings = scan_text(text, path="apps/prod/Cargo.toml")
        self.assertEqual([item.match for item in findings], ["paper-runner"])
        self.assertTrue(all(item.rule == "quarantined-simulation-dependency"
                            for item in findings))

    def test_multiline_alias_table_is_metadata_gate_scope(self) -> None:
        """Verify the source scanner does not overclaim multi-line alias coverage.

        The alias detector is a single-line regex: a ``package = "paper-runner"``
        key on a different line from the dependency key is not associated with
        it here. That shape is a documented coverage limit of this fast guard;
        the resolved metadata gate in scripts/check_cargo_graph.py detects it.
        """
        text = (
            "[dependencies]\n"
            "renamed = {\n"
            '    package = "paper-runner",\n'
            '    path = "../../simulation/paper-runner",\n'
            "}\n"
        )
        self.assertEqual(scan_text(text, path="apps/prod/Cargo.toml"), [])

    def test_target_specific_cargo_dependency_is_detected(self) -> None:
        """Verify a target-specific dependency table cannot hide the simulator."""
        text = (
            "[target.'cfg(target_os = \"linux\")'.dependencies]\n"
            "nirnay-simulation = { version = \"0.1\" }\n"
        )
        findings = scan_text(text, path="apps/prod/Cargo.toml")
        self.assertEqual([item.match for item in findings], ["nirnay-simulation"])
        self.assertTrue(all(item.rule == "quarantined-simulation-dependency"
                            for item in findings))

    def test_rust_type_alias_to_synthetic_type_is_detected(self) -> None:
        """Verify a type alias whose right side names a synthetic type fails closed."""
        text = "type Handle = SimulatedBroker;\ntype Session = SyntheticMarketSession;\n"
        findings = scan_text(text, path="apps/prod/src/lib.rs")
        self.assertEqual(
            {item.rule for item in findings},
            {"synthetic-type-alias", "banned-application-symbol"},
        )
        self.assertTrue(any(item.match.startswith("Handle = ") for item in findings))

    def test_rust_comments_are_not_findings(self) -> None:
        """Verify documentation naming banned shapes does not create findings."""
        text = (
            "//! `SimulatedBroker` is gated out of the default build.\n"
            "/*\n"
            "fn synthetic_session() {}\n"
            'let label = "paper-synthetic-statement";\n'
            "*/\n"
            'let url = "http://example.test"; // benign trailing comment\n'
        )
        self.assertEqual(scan_text(text, path="apps/prod/src/lib.rs"), [])

    def test_type_alias_inside_simulation_boundary_is_allowed(self) -> None:
        """Verify a type alias naming the simulator stays legal under simulation/."""
        text = "type Handle = SimulatedBroker;\n"
        self.assertEqual(
            scan_text(text, path="simulation/paper-runner/src/lib.rs"), []
        )

    def test_named_exceptions_remain_allowed(self) -> None:
        """Verify the explicitly named isolated uses remain permitted."""
        text = (
            "use broker_adapter::SimulatedBroker;\n"
            "fn synthetic_session(input: &PaperInput) -> Result<KernelSession, String> {}\n"
            'name: "Synthetic paper index".to_owned(),\n'
            'statement_ref: "paper-synthetic-statement".to_owned(),\n'
            "status: ArtifactStatus::ApprovedForPaper,\n"
        )
        self.assertEqual(scan_text(text, path="simulation/paper-runner/src/lib.rs"), [])

    def test_test_only_fake_socket_is_allowed(self) -> None:
        """Verify a test-only fake socket is permitted via a named test target."""
        text = (
            "class FakeSocket:\n"
            "    def send(self, payload):\n"
            "        return len(payload)\n"
        )
        self.assertEqual(scan_text(text, path="apps/fyers-recorder/tests/test_recorder.py"), [])

    def test_abstract_rights_refusal_fixture_is_allowed(self) -> None:
        """Verify an abstract rights-refusal fixture is permitted in test data."""
        text = (
            '{"rights_evidence_ref": "FIXTURE-RIGHTS-EVIDENCE-REF-NOT-A-GRANT", '
            '"expect": [{"rejected_code": "QUARANTINED_NOT_ADMISSIBLE"}]}'
        )
        self.assertEqual(
            scan_text(text, path="crates/release-verifier/tests/contract_fixtures/NEG.json"), []
        )

    def test_pure_math_unit_test_provider_label_is_allowed(self) -> None:
        """Verify a pure mathematical unit test keeps its neutral provider label."""
        text = 'def event(seq, *, provider="synthetic"):\n    return provider\n'
        path = "research/python/tests/test_portfolio_backtest.py"
        self.assertEqual(scan_text(text, path=path), [])

    def test_benign_scalar_source_has_no_findings(self) -> None:
        """Verify benign scalar source has no findings."""
        text = (
            "def percentile(values, fraction):\n"
            "    if not values:\n"
            "        return 0.0\n"
            "    return values[0]\n"
        )
        self.assertEqual(scan_text(text), [])

    def test_symbol_rule_is_name_limited(self) -> None:
        """Verify the symbol rule is name-limited, not a semantic analyser."""
        text = "fn fabricated_market_session() -> KernelSession { unimplemented!() }\n"
        self.assertEqual(scan_text(text, path="apps/prod/src/lib.rs"), [])

    def test_provider_admission_is_path_limited(self) -> None:
        """Verify provider-admission detection is limited to admission modules."""
        text = 'provider = "synthetic"\n'
        self.assertEqual(scan_text(text, path="research/python/src/quantlab/market.py"), [])

    def test_dependency_rule_ignores_table_form(self) -> None:
        """Verify a [dependencies.<name>] table is not parsed as a dependency."""
        text = '[dependencies.quarantined-sim]\nversion = "0.1"\n'
        self.assertEqual(scan_text(text, path="apps/prod/Cargo.toml"), [])

    def test_current_quarantined_findings_are_allowed(self) -> None:
        """Verify every current D11 quarantine finding is covered at its real path."""
        cases = (
            (
                "simulation/paper-runner/src/lib.rs",
                "use broker_adapter::SimulatedBroker;\n"
                'name: "Synthetic paper index".to_owned(),\n'
                "fn synthetic_session(input: &PaperInput) -> Result<KernelSession, String> {}\n"
                "    fn synthetic_control_release_is_not_another_authoritys_authorization() {}\n",
            ),
            (
                "simulation/paper-runner/tests/quarantine.rs",
                'if text.contains("ArtifactStatus::ApprovedForPaper")\n'
                '    || text.contains("paper-synthetic-statement")\n',
            ),
            (
                "crates/broker-adapter/tests/simulation_gate.rs",
                "//! Static proof that `SimulatedBroker` is gated out.\n"
                'if text.contains("SimulatedBroker") {}\n',
            ),
        )
        for path, text in cases:
            with self.subTest(path=path):
                self.assertEqual(scan_text(text, path=path), [])

    def test_production_paths_still_reject_every_current_shape(self) -> None:
        """Verify all banned shapes are still rejected in a production source."""
        text = (
            "use broker_adapter::SimulatedBroker;\n"
            "status: ArtifactStatus::ApprovedForPaper,\n"
            'name: "Synthetic paper index".to_owned(),\n'
            'statement_ref: "paper-synthetic-statement".to_owned(),\n'
            "fn synthetic_session() {}\n"
            "fn synthetic_control_release_is_not_another_authoritys_authorization() {}\n"
        )
        findings = scan_text(text, path="apps/prod/src/lib.rs")
        self.assertEqual(
            {item.match for item in findings},
            {
                "SimulatedBroker",
                "ApprovedForPaper",
                "Synthetic paper index",
                "paper-synthetic-statement",
                "synthetic_session",
                "synthetic_control_release_is_not_another_authoritys_authorization",
            },
        )

    def test_boundary_allowance_is_structural_and_narrow(self) -> None:
        """Verify a new banned shape is allowed only under the D11 boundary."""
        text = "fn synthetic_price_session() -> KernelSession { unimplemented!() }\n"
        self.assertEqual(scan_text(text, path="simulation/other/src/lib.rs"), [])
        self.assertEqual(scan_text(text, path="crates/prod/tests/simulation.rs"), [])
        self.assertTrue(scan_text(text, path="apps/prod/src/lib.rs"))

    def test_injected_new_synthetic_application_is_rejected(self) -> None:
        """Verify a brand-new synthetic application fails closed in production source."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            probe = root / "apps" / "prod" / "src" / "lib.rs"
            probe.parent.mkdir(parents=True)
            probe.write_text(
                "fn synthetic_price_session() -> KernelSession { unimplemented!() }\n",
                encoding="utf-8",
            )
            findings = check(root)
            self.assertTrue(any(item.rule == "synthetic-application-item" for item in findings))
            self.assertTrue(all(item.path == "apps/prod/src/lib.rs" for item in findings))

    def test_injected_new_synthetic_item_in_excepted_source_is_rejected(self) -> None:
        """Verify an exact exception does not allow a new synthetic item in production."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            probe = root / "crates" / "broker-adapter" / "src" / "simulator.rs"
            probe.parent.mkdir(parents=True)
            probe.write_text(
                "fn synthetic_price_session() -> KernelSession { unimplemented!() }\n",
                encoding="utf-8",
            )
            findings = check(root)
            self.assertEqual(
                [(item.path, item.rule) for item in findings],
                [("crates/broker-adapter/src/simulator.rs", "synthetic-application-item")],
            )

    def test_injected_new_dependency_is_rejected(self) -> None:
        """Verify a quarantined dependency fails closed in a production manifest."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            probe = root / "apps" / "prod" / "Cargo.toml"
            probe.parent.mkdir(parents=True)
            probe.write_text(
                "[dependencies]\nquarantined-market-sim-v2 = \"0.1\"\n",
                encoding="utf-8",
            )
            findings = check(root)
            self.assertEqual([item.match for item in findings], ["quarantined-market-sim-v2"])
            self.assertTrue(all(item.path == "apps/prod/Cargo.toml" for item in findings))

    def test_gate_source_and_evidence_are_not_scanned(self) -> None:
        """Verify gate source and evidence are not scanned."""
        self.assertFalse(is_scan_path(ROOT / SELF_REL))
        self.assertFalse(is_scan_path(ROOT / "evidence" / "OLD-RECORD.md"))
        self.assertTrue(
            is_scan_path(ROOT / "research" / "python" / "src" / "quantlab" / "bench.py"),
            "bench.py is scanned",
        )

    def test_finding_carries_line_number(self) -> None:
        """Verify findings carry the source line number."""
        findings = scan_text(
            "// benign\nfn synthetic_events() {}\n", path="apps/prod/src/lib.rs"
        )
        self.assertEqual([item.line for item in findings], [2])


def main() -> int:
    """Report prohibited structural constructs and return a process exit status."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(SyntheticMarketPolicyTests)
        result = unittest.TextTestRunner(verbosity=1).run(suite)
        return 0 if result.wasSuccessful() else 1
    findings = check(ROOT)
    for finding in findings:
        print(f"[FAIL] {finding}")
    if findings:
        print(f"synthetic-market policy: {len(findings)} prohibited construct(s)", file=sys.stderr)
        return 1
    count = len(iter_source_files(ROOT))
    print(f"synthetic-market policy: {count} source file(s) scanned, 0 prohibited construct(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
