import json
from decimal import Decimal
from pathlib import Path

import pytest

from shadownav_viz import ENGINE_SCHEMA, PRICING_SCHEMA, load_report

FIXTURES = Path(__file__).parent / "fixtures"


def _load(name: str, schema: str) -> dict:
    return load_report(FIXTURES / name, schema)


@pytest.fixture(scope="session")
def eng_i():
    return _load("fund_i.engine.json", ENGINE_SCHEMA)


@pytest.fixture(scope="session")
def pri_i():
    return _load("fund_i.pricing.json", PRICING_SCHEMA)


@pytest.fixture(scope="session")
def eng_ii():
    return _load("fund_ii.engine.json", ENGINE_SCHEMA)


@pytest.fixture(scope="session")
def pri_ii():
    return _load("fund_ii.pricing.json", PRICING_SCHEMA)


@pytest.fixture
def fixtures_dir() -> Path:
    return FIXTURES


def D(s: str) -> Decimal:
    return Decimal(s)
