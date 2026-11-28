# SPDX-License-Identifier: Apache-2.0
"""Hard policy assertion for the D11 market-shaped fixture boundary.

The ``market_shaped_fixture`` marker is retained so retired synthetic market
tests stay detectable, but the required pytest command must never execute them.
This test fails if the deselection expression is removed, disabled or replaced
by a quiet narrowing that deletes the retired test.
"""
from __future__ import annotations

import configparser
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PYTEST_INI = ROOT / "pytest.ini"
RETIRED_E2E = ROOT / "research" / "python" / "tests" / "test_quant_pipeline_e2e.py"
REQUIRED_EXPRESSION = '-m "not market_shaped_fixture"'


def _addopts() -> str:
    """Return the default pytest arguments from the repository configuration."""
    parser = configparser.ConfigParser()
    parser.read(PYTEST_INI, encoding="utf-8")
    return parser["pytest"]["addopts"]


def test_required_ci_deselects_retired_market_shaped_fixtures() -> None:
    """Verify default pytest configuration deselects retired market-shaped fixtures."""
    assert REQUIRED_EXPRESSION in _addopts()


def test_retired_e2e_fixture_is_retained_and_marked() -> None:
    """Verify the retired E2E fixture is kept and marked, not quietly narrowed."""
    source = RETIRED_E2E.read_text(encoding="utf-8")
    assert "@pytest.mark.market_shaped_fixture" in source
    assert "def test_synthetic_research_to_paper_pipeline" in source
