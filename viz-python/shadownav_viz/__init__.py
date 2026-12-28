"""ShadowNAV tear-sheet generator.

Turns the JSON reports written by the Rust engine (`shadownav.report/1`) and the
C++ pricer (`shadownav.pricing/1`) into J-curves, waterfall charts, NAV
sensitivity heatmaps and risk charts. Amounts stay exact `Decimal`s until the
moment they are drawn.
"""
from .data import (
    ENGINE_SCHEMA,
    PRICING_SCHEMA,
    ReportError,
    build_headline,
    build_heatmap,
    build_jcurve,
    build_risk,
    build_waterfall,
    load_report,
)

__version__ = "0.1.0"

__all__ = [
    "ENGINE_SCHEMA",
    "PRICING_SCHEMA",
    "ReportError",
    "build_headline",
    "build_heatmap",
    "build_jcurve",
    "build_risk",
    "build_waterfall",
    "load_report",
]
