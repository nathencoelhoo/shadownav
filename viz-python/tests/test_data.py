"""Data layer: exact numbers, validation, and grouping rules."""
import copy
import json
from datetime import date
from decimal import Decimal

import pytest

from shadownav_viz import (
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

from conftest import D


# ------------------------------------------------------------------- loading


def test_amounts_load_as_exact_decimals(eng_i, pri_i):
    assert eng_i["fund"]["totals"]["paid_in"] == "100.000000"
    # pricer numbers are JSON numbers; they must arrive as Decimal, never float
    assert isinstance(pri_i["price"]["price_pct_nav"], Decimal)
    assert pri_i["price"]["price_pct_nav"] == D("88.7417")


def test_wrong_schema_is_rejected(fixtures_dir):
    with pytest.raises(ReportError, match="expected schema"):
        load_report(fixtures_dir / "fund_i.engine.json", PRICING_SCHEMA)


def test_missing_and_malformed_files(tmp_path):
    with pytest.raises(ReportError, match="cannot read"):
        load_report(tmp_path / "nope.json", ENGINE_SCHEMA)
    bad = tmp_path / "bad.json"
    bad.write_text("{not json", encoding="utf-8")
    with pytest.raises(ReportError, match="invalid JSON"):
        load_report(bad, ENGINE_SCHEMA)
    arr = tmp_path / "arr.json"
    arr.write_text("[1,2]", encoding="utf-8")
    with pytest.raises(ReportError, match="JSON object"):
        load_report(arr, ENGINE_SCHEMA)


def test_mapping_input_is_accepted(eng_i):
    assert load_report(eng_i, ENGINE_SCHEMA)["schema"] == ENGINE_SCHEMA


# ------------------------------------------------------------------- J-curve


def test_jcurve_fund_i(eng_i):
    j = build_jcurve(eng_i)
    assert j.dates == (
        date(2021, 3, 31), date(2022, 6, 30), date(2023, 9, 30),
        date(2024, 6, 30), date(2025, 3, 31), date(2026, 3, 31),
    )
    assert [str(int(c)) for c in j.cumulative] == ["-40", "-75", "-100", "-55", "-5", "28"]
    assert j.trough == D("-100") and j.trough_index == 2
    assert j.breakeven == date(2026, 3, 31)
    assert j.paid_in == D("100")
    assert j.residual_nav == D("70.72")
    assert j.cumulative_with_nav == D("98.72")
    assert (j.dpi, j.tvpi) == (D("1.28"), D("1.9872"))
    assert j.net_irr == D("22.306659")
    assert j.as_of == date(2026, 6, 30)


def test_jcurve_reconciles_to_report_totals(eng_i, eng_ii):
    for eng in (eng_i, eng_ii):
        t = eng["fund"]["totals"]
        j = build_jcurve(eng)
        expected = Decimal(t["lp_distributions"]) - Decimal(t["paid_in"])
        expected += Decimal(eng["fund"]["clawback_settlement"]["from_escrow"])
        assert j.cumulative[-1] == expected


def test_jcurve_groups_same_day_flows_and_reports_no_breakeven(eng_ii):
    j = build_jcurve(eng_ii)
    assert j.dates == (date(2020, 6, 30), date(2023, 6, 30))
    # three 2020 capital calls collapse into one point; the 2023 distribution and
    # the clawback recovered from escrow collapse into another
    assert j.net_flows == (D("-200"), D("135.6"))
    assert j.cumulative == (D("-200"), D("-64.4"))
    assert j.breakeven is None
    assert j.cumulative_with_nav == D("1.6")


def test_jcurve_rejects_an_empty_series(eng_i):
    bad = copy.deepcopy(eng_i)
    bad["fund"]["lp_cash_flows"] = []
    with pytest.raises(ReportError, match="empty"):
        build_jcurve(bad)
    del bad["fund"]["lp_cash_flows"]
    with pytest.raises(ReportError, match="lp_cash_flows"):
        build_jcurve(bad)


# ----------------------------------------------------------------- waterfall


def test_waterfall_fund_i(eng_i):
    w = build_waterfall(eng_i)
    assert [e.label for e in w.events] == ["2024-06-30", "2025-03-31", "2026-03-31"]
    assert w.grouped_by == "distribution"
    assert [e.total for e in w.events] == [D("45"), D("50"), D("40")]
    last = w.events[2]
    assert (last.roc, last.pref) == (D("5"), D("25.3432"))
    assert (last.catchup_gp, last.split_lp, last.split_gp) == (D("6.3358"), D("2.6568"), D("0.6642"))
    assert w.gp_gross == D("7") and w.escrow_held == D("1.05") and w.gp_paid_net == D("5.95")


def test_waterfall_tier_totals_reconcile(eng_i, eng_ii):
    for eng in (eng_i, eng_ii):
        w = build_waterfall(eng)
        tiers = w.tier_totals()
        lp = sum(t[1] for t in tiers)
        gp = sum(t[2] for t in tiers)
        totals = eng["fund"]["totals"]
        assert lp == Decimal(totals["lp_distributions"])
        assert gp == Decimal(totals["gp_carry_gross"]) == w.gp_gross
        assert lp + gp == sum(e.total for e in w.events)


def test_waterfall_american_labels_carry_the_deal(eng_ii):
    w = build_waterfall(eng_ii)
    assert [e.label for e in w.events] == ["2023-06-30\n(A)"]
    e = w.events[0]
    assert (e.roc, e.pref, e.catchup_gp, e.split_lp, e.split_gp) == (
        D("60"), D("13.5"), D("4.5"), D("54"), D("13.5"))


def test_waterfall_groups_by_year_when_there_are_many_distributions(eng_i):
    bad = copy.deepcopy(eng_i)
    template = bad["fund"]["allocations"][0]
    rows = []
    for i in range(14):
        r = dict(template)
        r["date"] = f"{2020 + i // 4}-0{1 + i % 4}-15"
        for k in ("return_of_capital", "preferred_return", "catch_up_lp", "catch_up_gp", "split_lp", "split_gp"):
            r[k] = "1.000000"
        rows.append(r)
    bad["fund"]["allocations"] = rows
    w = build_waterfall(bad, max_bars=12)
    assert w.grouped_by == "year"
    assert [e.label for e in w.events] == ["2020", "2021", "2022", "2023"]
    assert sum(e.total for e in w.events) == D("84")  # 14 rows x 6 tiers x 1.00
    assert w.events[0].roc == D("4")  # four 2020 rows
    assert build_waterfall(bad, max_bars=20).grouped_by == "distribution"


def test_waterfall_rejects_no_distributions(eng_i):
    bad = copy.deepcopy(eng_i)
    bad["fund"]["allocations"] = []
    with pytest.raises(ReportError, match="no distributions"):
        build_waterfall(bad)


# ------------------------------------------------------------------- heatmap


def test_heatmap_fund_i(pri_i):
    h = build_heatmap(pri_i)
    assert h.rates_pct == tuple(D(x) for x in ("10", "12.5", "15", "17.5", "20"))
    assert h.shifts == tuple(D(x) for x in ("-2", "-1", "0", "1", "2"))
    assert h.base_cell == (2, 2)
    assert h.price[2][2] == h.headline_price_pct == D("88.7417")
    for row in h.price:  # a higher required return always lowers the price
        assert all(a > b for a, b in zip(row, row[1:]))
    for c in range(len(h.rates_pct)):  # a higher exit multiple always raises it
        col = [h.price[r][c] for r in range(len(h.shifts))]
        assert all(a < b for a, b in zip(col, col[1:]))
    lo, hi = h.ci95
    assert lo < h.headline_price_pct < hi


def test_heatmap_fund_ii_and_validation(pri_ii, pri_i):
    h = build_heatmap(pri_ii)
    assert (len(h.shifts), len(h.rates_pct), h.base_cell) == (3, 3, (1, 1))
    bad = copy.deepcopy(pri_i)
    del bad["sensitivity"]
    with pytest.raises(ReportError, match="sensitivity grid"):
        build_heatmap(bad)
    bad = copy.deepcopy(pri_i)
    bad["sensitivity"]["price_pct_nav"][0].pop()
    with pytest.raises(ReportError, match="shape"):
        build_heatmap(bad)


def test_heatmap_without_a_base_cell(pri_i):
    shifted = copy.deepcopy(pri_i)
    shifted["sensitivity"]["multiple_shifts_turns"] = [Decimal(x) for x in ("-2", "-1", "1", "2", "3")]
    assert build_heatmap(shifted).base_cell is None


# ---------------------------------------------------------------------- risk


def test_risk_european_has_no_clawback(pri_i):
    r = build_risk(pri_i)
    assert r.structure == "European" and not r.has_clawback
    h = r.price_hist
    assert sum(h.counts) + h.below + h.above == r.paths == 500000
    assert len(h.counts) == 40 and h.lo < h.hi
    assert r.p05 < r.p50 < r.p95


def test_risk_american_clawback_mass_adds_up(pri_ii):
    r = build_risk(pri_ii)
    assert r.structure == "American" and r.has_clawback
    assert r.clawback_hist is not None and r.clawback_zero_count is not None
    positive = sum(r.clawback_hist.counts)
    assert r.clawback_zero_count + positive == r.paths
    assert Decimal(positive) / r.paths == pytest.approx(r.prob_clawback, abs=Decimal("1e-9"))
    assert [v.level for v in r.var_points] == [D("0.95"), D("0.99")]
    assert all(v.clawback_cvar >= v.clawback_var >= v.shortfall_var for v in r.var_points)


def test_risk_requires_a_current_pricer_report(pri_i):
    old = copy.deepcopy(pri_i)
    del old["price"]["pv_pct_nav_histogram"]
    with pytest.raises(ReportError, match="re-run the pricer"):
        build_risk(old)


# ------------------------------------------------------------------ headline


def test_headline_strip(eng_i, pri_i, pri_ii):
    both = dict(build_headline(eng_i, pri_i))
    assert both["DPI"] == "1.28x" and both["TVPI"] == "1.99x"
    assert both["Net IRR"] == "22.3%" and both["Gross MOIC"] == "2.23x"
    assert both["Price / NAV"] == "88.7%" and both["Discount"] == "11.3%"
    assert both["P(clawback)"] == "0%"
    assert [k for k, _ in build_headline(None, pri_i)][0] == "Price / NAV"
    assert [k for k, _ in build_headline(eng_i, None)][-1] == "Gross MOIC"
    assert dict(build_headline(None, pri_ii))["P(clawback)"] == "86%"
    # Fund II prices above NAV: the strip says "Premium 2.3%", not "Discount -2.3%"
    ii = dict(build_headline(None, pri_ii))
    assert ii["Premium"] == "2.3%" and "Discount" not in ii
