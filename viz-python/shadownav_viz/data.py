"""Report loading, validation and chart-ready data preparation.

Every number is parsed as an exact `Decimal`: the engine writes amounts as
decimal strings, and numbers in the pricer report are parsed with
`parse_float=Decimal`, so nothing is rounded on the way in. Conversion to
`float` happens only inside the drawing code.
"""
from __future__ import annotations

import json
from dataclasses import dataclass
from datetime import date
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any, Mapping

ENGINE_SCHEMA = "shadownav.report/1"
PRICING_SCHEMA = "shadownav.pricing/1"
ZERO = Decimal(0)


class ReportError(ValueError):
    """A report is missing, malformed, or of the wrong schema."""


# ------------------------------------------------------------------- loading


def _loads(text: str, source: str) -> dict[str, Any]:
    try:
        doc = json.loads(text, parse_float=Decimal)
    except json.JSONDecodeError as e:
        raise ReportError(f"{source}: invalid JSON ({e})") from e
    if not isinstance(doc, dict):
        raise ReportError(f"{source}: expected a JSON object at the top level")
    return doc


def load_report(source: str | Path | Mapping[str, Any], expected_schema: str) -> dict[str, Any]:
    """Load a report from a path or an already-parsed mapping and check its schema."""
    if isinstance(source, Mapping):
        doc: dict[str, Any] = dict(source)
        name = "<mapping>"
    else:
        path = Path(source)
        name = str(path)
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as e:
            raise ReportError(f"cannot read {name}: {e.strerror or e}") from e
        doc = _loads(text, name)
    schema = doc.get("schema")
    if schema != expected_schema:
        raise ReportError(f"{name}: expected schema '{expected_schema}', found {schema!r}")
    return doc


def _get(node: Any, *path: str) -> Any:
    cur = node
    for i, key in enumerate(path):
        if not isinstance(cur, Mapping) or key not in cur:
            raise ReportError(f"report is missing '{'.'.join(path[: i + 1])}'")
        cur = cur[key]
    return cur


def _dec(x: Any, where: str = "value") -> Decimal:
    if isinstance(x, Decimal):
        return x
    try:
        return Decimal(x if isinstance(x, (str, int)) else str(x))
    except (InvalidOperation, ValueError) as e:
        raise ReportError(f"{where}: '{x}' is not a number") from e


def _date(x: Any, where: str = "date") -> date:
    try:
        return date.fromisoformat(str(x))
    except ValueError as e:
        raise ReportError(f"{where}: '{x}' is not an ISO date") from e


def _ratio(x: Any) -> Decimal | None:
    """'1.280000x' -> Decimal('1.280000'); null -> None."""
    if x is None:
        return None
    return _dec(str(x).rstrip("x"), "ratio")


def _percent(x: Any) -> Decimal | None:
    """{'percent': '22.3%', ...} -> Decimal('22.3'); null -> None."""
    if x is None:
        return None
    return _dec(str(_get(x, "percent")).rstrip("%"), "percent")


# ------------------------------------------------------------------ formatting


def fmt_money(x: Decimal) -> str:
    return f"{x:,.2f}"


def fmt_signed(x: Decimal) -> str:
    return f"{x:+,.2f}"


def fmt_pct(x: Decimal | float, places: int = 1) -> str:
    return f"{x:.{places}f}%"


# --------------------------------------------------------------------- J-curve


@dataclass(frozen=True)
class JCurveData:
    dates: tuple[date, ...]  # one point per distinct cash-flow date
    net_flows: tuple[Decimal, ...]  # net LP flow on that date
    cumulative: tuple[Decimal, ...]
    paid_in: Decimal
    as_of: date
    residual_nav: Decimal  # LP residual value at as_of, after carry
    trough_index: int
    breakeven: date | None  # first date at/after the trough with cumulative >= 0
    dpi: Decimal | None
    tvpi: Decimal | None
    net_irr: Decimal | None  # percent

    @property
    def trough(self) -> Decimal:
        return self.cumulative[self.trough_index]

    @property
    def cumulative_with_nav(self) -> Decimal:
        return self.cumulative[-1] + self.residual_nav


def build_jcurve(report: Mapping[str, Any]) -> JCurveData:
    fund = _get(report, "fund")
    raw = _get(fund, "lp_cash_flows")
    if not raw:
        raise ReportError("fund.lp_cash_flows is empty: nothing to draw")
    by_date: dict[date, Decimal] = {}
    for i, f in enumerate(raw):
        d = _date(_get(f, "date"), f"lp_cash_flows[{i}].date")
        by_date[d] = by_date.get(d, ZERO) + _dec(_get(f, "amount"), f"lp_cash_flows[{i}].amount")
    dates = sorted(by_date)
    flows = [by_date[d] for d in dates]
    cum: list[Decimal] = []
    running = ZERO
    for v in flows:
        running += v
        cum.append(running)
    trough_index = min(range(len(cum)), key=lambda i: (cum[i], i))
    breakeven = next((dates[i] for i in range(trough_index, len(cum)) if cum[i] >= 0), None)
    totals = _get(fund, "totals")
    metrics = _get(fund, "metrics")
    return JCurveData(
        dates=tuple(dates),
        net_flows=tuple(flows),
        cumulative=tuple(cum),
        paid_in=_dec(_get(totals, "paid_in")),
        as_of=_date(_get(fund, "as_of"), "fund.as_of"),
        residual_nav=_dec(_get(totals, "residual_lp_value")),
        trough_index=trough_index,
        breakeven=breakeven,
        dpi=_ratio(metrics.get("dpi")),
        tvpi=_ratio(metrics.get("tvpi")),
        net_irr=_percent(metrics.get("net_irr")),
    )


# ------------------------------------------------------------------- waterfall


@dataclass(frozen=True)
class WaterfallEvent:
    label: str
    roc: Decimal
    pref: Decimal
    catchup_lp: Decimal
    catchup_gp: Decimal
    split_lp: Decimal
    split_gp: Decimal

    @property
    def lp_total(self) -> Decimal:
        return self.roc + self.pref + self.catchup_lp + self.split_lp

    @property
    def gp_gross(self) -> Decimal:
        return self.catchup_gp + self.split_gp

    @property
    def total(self) -> Decimal:
        return self.lp_total + self.gp_gross


@dataclass(frozen=True)
class WaterfallData:
    events: tuple[WaterfallEvent, ...]
    grouped_by: str  # "distribution" or "year"
    gp_gross: Decimal
    escrow_held: Decimal
    gp_paid_net: Decimal

    def tier_totals(self) -> list[tuple[str, Decimal, Decimal]]:
        """(tier, LP amount, GP amount) summed over every event."""
        s = lambda f: sum((f(e) for e in self.events), ZERO)  # noqa: E731
        return [
            ("Return of capital", s(lambda e: e.roc), ZERO),
            ("Preferred return", s(lambda e: e.pref), ZERO),
            ("GP catch-up", s(lambda e: e.catchup_lp), s(lambda e: e.catchup_gp)),
            ("Carried-interest split", s(lambda e: e.split_lp), s(lambda e: e.split_gp)),
        ]


def build_waterfall(report: Mapping[str, Any], max_bars: int = 12) -> WaterfallData:
    fund = _get(report, "fund")
    rows = _get(fund, "allocations")
    if not rows:
        raise ReportError("fund.allocations is empty: no distributions to chart")
    parsed: list[tuple[date, str | None, list[Decimal]]] = []
    for i, a in enumerate(rows):
        d = _date(_get(a, "date"), f"allocations[{i}].date")
        vals = [
            _dec(_get(a, k), f"allocations[{i}].{k}")
            for k in (
                "return_of_capital",
                "preferred_return",
                "catch_up_lp",
                "catch_up_gp",
                "split_lp",
                "split_gp",
            )
        ]
        parsed.append((d, a.get("deal"), vals))

    if len(parsed) <= max_bars:
        events = tuple(
            WaterfallEvent(d.isoformat() + (f"\n({deal})" if deal else ""), *vals) for d, deal, vals in parsed
        )
        grouped = "distribution"
    else:
        years: dict[int, list[Decimal]] = {}
        for d, _deal, vals in parsed:
            acc = years.setdefault(d.year, [ZERO] * 6)
            for j, v in enumerate(vals):
                acc[j] += v
        events = tuple(WaterfallEvent(str(y), *years[y]) for y in sorted(years))
        grouped = "year"

    totals = _get(fund, "totals")
    return WaterfallData(
        events=events,
        grouped_by=grouped,
        gp_gross=_dec(_get(totals, "gp_carry_gross")),
        escrow_held=_dec(_get(totals, "escrow_held")),
        gp_paid_net=_dec(_get(totals, "gp_paid_net")),
    )


# --------------------------------------------------------------------- heatmap


@dataclass(frozen=True)
class HeatmapData:
    rates_pct: tuple[Decimal, ...]  # columns
    shifts: tuple[Decimal, ...]  # rows (turns of exit multiple)
    price: tuple[tuple[Decimal, ...], ...]  # [shift][rate], % of NAV
    std_error: tuple[tuple[Decimal, ...], ...]
    headline_rate_pct: Decimal
    headline_price_pct: Decimal
    ci95: tuple[Decimal, Decimal]
    base_cell: tuple[int, int] | None  # (row, col) of the base case if it is on the grid


def build_heatmap(report: Mapping[str, Any]) -> HeatmapData:
    if "sensitivity" not in report:
        raise ReportError("pricing report has no sensitivity grid; add pricing.sensitivity to the scenario")
    s = _get(report, "sensitivity")
    rates = tuple(_dec(x) for x in _get(s, "discount_rates_pct"))
    shifts = tuple(_dec(x) for x in _get(s, "multiple_shifts_turns"))
    price = tuple(tuple(_dec(x) for x in row) for row in _get(s, "price_pct_nav"))
    se = tuple(tuple(_dec(x) for x in row) for row in _get(s, "std_error_pct"))
    if len(price) != len(shifts) or any(len(r) != len(rates) for r in price):
        raise ReportError("sensitivity grid shape does not match its axes")
    head_rate = _dec(_get(report, "inputs", "discount_rate_pct"))
    base = None
    if head_rate in rates and ZERO in shifts:
        base = (shifts.index(ZERO), rates.index(head_rate))
    lo, hi = _get(report, "price", "ci95_pct_nav")
    return HeatmapData(
        rates_pct=rates,
        shifts=shifts,
        price=price,
        std_error=se,
        headline_rate_pct=head_rate,
        headline_price_pct=_dec(_get(report, "price", "price_pct_nav")),
        ci95=(_dec(lo), _dec(hi)),
        base_cell=base,
    )


# ------------------------------------------------------------------------ risk


@dataclass(frozen=True)
class HistogramData:
    lo: Decimal
    hi: Decimal
    counts: tuple[int, ...]
    below: int
    above: int

    @property
    def bin_width(self) -> Decimal:
        return (self.hi - self.lo) / len(self.counts)


@dataclass(frozen=True)
class VarPoint:
    level: Decimal
    clawback_var: Decimal
    clawback_cvar: Decimal
    shortfall_var: Decimal
    shortfall_cvar: Decimal


@dataclass(frozen=True)
class RiskData:
    structure: str
    paths: int
    price_pct: Decimal
    discount_pct: Decimal
    p05: Decimal
    p50: Decimal
    p95: Decimal
    prob_below_nav: Decimal
    price_hist: HistogramData
    # clawback
    prob_clawback: Decimal
    expected_clawback: Decimal
    prob_shortfall: Decimal
    expected_escrow: Decimal
    clawback_zero_count: int | None  # None when no path owes any clawback
    clawback_hist: HistogramData | None
    var_points: tuple[VarPoint, ...]

    @property
    def has_clawback(self) -> bool:
        return self.clawback_hist is not None


def _hist(h: Mapping[str, Any]) -> HistogramData:
    counts = tuple(int(x) for x in _get(h, "counts"))
    if not counts:
        raise ReportError("histogram has no bins")
    return HistogramData(
        lo=_dec(_get(h, "lo")),
        hi=_dec(_get(h, "hi")),
        counts=counts,
        below=int(_get(h, "below")),
        above=int(_get(h, "above")),
    )


def build_risk(report: Mapping[str, Any]) -> RiskData:
    price = _get(report, "price")
    claw = _get(report, "clawback")
    paths = int(_get(report, "inputs", "paths"))
    dh = claw.get("due_histogram")
    pct = price.get("pv_pct_nav_percentiles") or {}
    if "pv_pct_nav_histogram" not in price:
        raise ReportError("pricing report has no price histogram (re-run the pricer)")
    return RiskData(
        structure=str(_get(report, "plan", "structure")),
        paths=paths,
        price_pct=_dec(_get(price, "price_pct_nav")),
        discount_pct=_dec(_get(price, "discount_pct")),
        p05=_dec(_get(pct, "p05")),
        p50=_dec(_get(pct, "p50")),
        p95=_dec(_get(pct, "p95")),
        prob_below_nav=_dec(_get(price, "prob_pv_below_nav")),
        price_hist=_hist(_get(price, "pv_pct_nav_histogram")),
        prob_clawback=_dec(_get(claw, "prob_due")),
        expected_clawback=_dec(_get(claw, "expected_due")),
        prob_shortfall=_dec(_get(claw, "prob_shortfall")),
        expected_escrow=_dec(_get(report, "cash", "expected_escrow_held")),
        clawback_zero_count=int(_get(dh, "zero_count")) if dh else None,
        clawback_hist=_hist(_get(dh, "positive")) if dh else None,
        var_points=tuple(
            VarPoint(
                _dec(_get(v, "level")),
                _dec(_get(v, "clawback_var")),
                _dec(_get(v, "clawback_cvar")),
                _dec(_get(v, "shortfall_var")),
                _dec(_get(v, "shortfall_cvar")),
            )
            for v in _get(claw, "var")
        ),
    )


# -------------------------------------------------------------------- headline


def build_headline(
    engine: Mapping[str, Any] | None, pricing: Mapping[str, Any] | None
) -> list[tuple[str, str]]:
    """Ordered (label, value) pairs for the tear-sheet header strip."""
    out: list[tuple[str, str]] = []
    if engine is not None:
        m = _get(engine, "fund", "metrics")
        dpi, tvpi, gross = _ratio(m.get("dpi")), _ratio(m.get("tvpi")), _ratio(m.get("gross_moic"))
        irr = _percent(m.get("net_irr"))
        out += [
            ("DPI", f"{dpi:.2f}x" if dpi is not None else "n/a"),
            ("TVPI", f"{tvpi:.2f}x" if tvpi is not None else "n/a"),
            ("Net IRR", fmt_pct(irr, 1) if irr is not None else "n/a"),
            ("Gross MOIC", f"{gross:.2f}x" if gross is not None else "n/a"),
        ]
    if pricing is not None:
        p = _get(pricing, "price")
        lo, hi = _get(p, "ci95_pct_nav")
        discount = _dec(_get(p, "discount_pct"))
        out += [
            ("Price / NAV", fmt_pct(_dec(_get(p, "price_pct_nav")), 1)),
            # a negative discount is a premium: say so instead of printing "-2.3%"
            ("Discount", fmt_pct(discount, 1)) if discount >= 0 else ("Premium", fmt_pct(-discount, 1)),
            ("95% CI", f"{_dec(lo):.1f}-{_dec(hi):.1f}%"),
            ("P(PV < NAV)", fmt_pct(_dec(_get(p, "prob_pv_below_nav")) * 100, 0)),
            ("P(clawback)", fmt_pct(_dec(_get(pricing, "clawback", "prob_due")) * 100, 0)),
        ]
    return out
