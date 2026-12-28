"""Command line: reports in, charts out.

    python -m shadownav_viz --engine-report fund.report.json \
        --pricing-report fund.pricing.json --out docs/img/fund --formats png,pdf
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Sequence

from . import charts as C
from .data import (
    ENGINE_SCHEMA,
    PRICING_SCHEMA,
    ReportError,
    build_heatmap,
    build_jcurve,
    build_risk,
    build_waterfall,
    load_report,
)


def generate(
    engine_path: str | Path | None,
    pricing_path: str | Path | None,
    out_dir: str | Path,
    title: str | None = None,
    formats: Sequence[str] = ("png",),
) -> list[Path]:
    """Render every chart the supplied reports can support; return the files written."""
    if engine_path is None and pricing_path is None:
        raise ReportError("supply --engine-report and/or --pricing-report")
    for f in formats:
        if f not in ("png", "pdf"):
            raise ValueError(f"unsupported format '{f}' (use png and/or pdf)")
    engine = load_report(engine_path, ENGINE_SCHEMA) if engine_path else None
    pricing = load_report(pricing_path, PRICING_SCHEMA) if pricing_path else None
    out = Path(out_dir)
    written: list[Path] = []

    def emit(name: str, fig) -> None:
        for fmt in formats:
            written.append(C.save(fig, out / f"{name}.{fmt}"))

    def skip(what: str, why: Exception) -> None:
        print(f"note: skipping {what}: {why}", file=sys.stderr)

    if title is None:
        src = engine or pricing
        title = str(src["plan"]["name"]) if src and "plan" in src else "ShadowNAV"

    wf = hm = risk = jc = None
    if engine is not None:
        jc = build_jcurve(engine)
        emit("j_curve", C.fig_j_curve(jc))
        try:
            wf = build_waterfall(engine)
            emit("waterfall", C.fig_waterfall(wf))
        except ReportError as e:
            skip("waterfall chart", e)
    if pricing is not None:
        try:
            hm = build_heatmap(pricing)
            emit("nav_heatmap", C.fig_heatmap(hm))
        except ReportError as e:
            skip("NAV heatmap", e)
        risk = build_risk(pricing)
        emit("risk", C.fig_risk(risk))
    if engine is not None and pricing is not None:
        if wf is not None and hm is not None:
            emit("tearsheet", C.fig_tearsheet(engine, pricing, title))
        else:
            skip("combined tear-sheet", ReportError("it needs distributions and a sensitivity grid"))
    return written


def main(argv: Sequence[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        prog="shadownav-viz",
        description="Render ShadowNAV tear-sheet charts from engine and pricer reports.",
    )
    ap.add_argument("--engine-report", help="report from `shadownav-engine run` (shadownav.report/1)")
    ap.add_argument("--pricing-report", help="report from `shadownav-pricer price` (shadownav.pricing/1)")
    ap.add_argument("--out", required=True, help="output directory")
    ap.add_argument("--title", help="tear-sheet title (default: the plan name)")
    ap.add_argument("--formats", default="png", help="comma-separated: png, pdf (default png)")
    args = ap.parse_args(argv)
    try:
        formats = [f.strip() for f in args.formats.split(",") if f.strip()]
        files = generate(args.engine_report, args.pricing_report, args.out, args.title, formats)
    except (ReportError, ValueError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    for f in files:
        print(f)
    return 0
