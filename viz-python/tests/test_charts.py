"""Charts: the numbers drawn are the numbers in the reports, and output is reproducible."""
import hashlib
from decimal import Decimal

import matplotlib.image as mpimg
import numpy as np
import pytest
from matplotlib.colors import to_rgba
from matplotlib.patches import Rectangle
from matplotlib.text import Text

from shadownav_viz import build_heatmap, build_jcurve, build_risk, build_waterfall
from shadownav_viz import charts as C
from shadownav_viz import style as S

LP_COLORS = [to_rgba(c) for c in (S.LP_PALE, S.LP_LIGHT, S.LP_MID, S.LP_DARK)]
GP_COLORS = [to_rgba(c) for c in (S.GP_LIGHT, S.GP_DARK)]


def texts(fig) -> list[str]:
    return [t.get_text() for t in fig.findobj(Text) if t.get_text()]


# ---------------------------------------------------------------------- J-curve


def test_j_curve_draws_the_cumulative_series(eng_i):
    d = build_jcurve(eng_i)
    fig = C.fig_j_curve(d)
    ax = fig.axes[0]
    line = next(l for l in ax.lines if l.get_label() == "Cumulative net cash flow")
    assert np.allclose(line.get_ydata(), [float(c) for c in d.cumulative])
    assert list(line.get_xdata(orig=True)) == list(d.dates)
    labels = texts(fig)
    assert any("Trough -100.00" in t for t in labels)
    assert any("Breakeven Mar 2026" in t for t in labels)
    assert any("+98.72" in t for t in labels)  # cumulative incl. residual NAV
    assert any("DPI 1.28x" in t and "TVPI 1.99x" in t for t in labels)


def test_j_curve_underwater_fund_claims_no_breakeven(eng_ii):
    fig = C.fig_j_curve(build_jcurve(eng_ii))
    assert not any("Breakeven" in t for t in texts(fig))
    assert any("Trough -200.00" in t for t in texts(fig))


# -------------------------------------------------------------------- waterfall


def _stacks(ax):
    out: dict[int, dict[str, float]] = {}
    for p in ax.patches:
        if not isinstance(p, Rectangle):
            continue
        i = int(round(p.get_x() + p.get_width() / 2))
        col = tuple(p.get_facecolor())
        side = "lp" if col in LP_COLORS else "gp" if col in GP_COLORS else "?"
        out.setdefault(i, {"lp": 0.0, "gp": 0.0, "?": 0.0})[side] += p.get_height()
    return out


def test_waterfall_bars_match_every_allocation(eng_i, eng_ii):
    for eng in (eng_i, eng_ii):
        w = build_waterfall(eng)
        stacks = _stacks(C.fig_waterfall(w).axes[0])
        assert len(stacks) == len(w.events)
        for i, e in enumerate(w.events):
            assert stacks[i]["?"] == 0.0, "every bar segment is an LP or GP colour"
            assert stacks[i]["lp"] == pytest.approx(float(e.lp_total), abs=1e-9)
            assert stacks[i]["gp"] == pytest.approx(float(e.gp_gross), abs=1e-9)


def test_waterfall_tier_bars_match_tier_totals(eng_i):
    w = build_waterfall(eng_i)
    ax = C.fig_waterfall(w).axes[1]
    by_row: dict[int, float] = {}
    for p in ax.patches:
        if isinstance(p, Rectangle):
            row = int(round(p.get_y() + p.get_height() / 2))
            by_row[row] = by_row.get(row, 0.0) + p.get_width()
    tiers = w.tier_totals()
    for i, (_, lp, gp) in enumerate(tiers):
        assert by_row[len(tiers) - 1 - i] == pytest.approx(float(lp + gp), abs=1e-9)
    assert any("LP 128.00 (94.8%)" in t for t in texts(C.fig_waterfall(w)))


# ---------------------------------------------------------------------- heatmap


def test_heatmap_cells_and_labels_are_the_grid(pri_i):
    h = build_heatmap(pri_i)
    fig = C.fig_heatmap(h)
    ax = fig.axes[0]
    z = np.asarray(ax.images[0].get_array())
    expected = np.array([[float(v) for v in row] for row in h.price])
    assert z.shape == expected.shape and np.allclose(z, expected)
    n = expected.size
    cell_texts = [t.get_text() for t in ax.texts[:n]]
    assert cell_texts == [f"{v:.1f}" for v in expected.flatten()]
    outline = [p for p in ax.patches if isinstance(p, Rectangle) and not p.get_fill()]
    assert len(outline) == 1 and outline[0].get_xy() == (1.5, 1.5)  # base case (row 2, col 2)
    assert any("88.7% of NAV" in t for t in texts(fig))


def test_heatmap_colour_scale_is_centred_on_par(pri_i):
    h = build_heatmap(pri_i)
    norm = C.draw_heatmap.__globals__["TwoSlopeNorm"]
    ax = C.fig_heatmap(h).axes[0]
    assert isinstance(ax.images[0].norm, norm) and ax.images[0].norm.vcenter == 100.0


# ------------------------------------------------------------------------- risk


def test_price_distribution_bars_cover_every_path(pri_i, pri_ii):
    for pri in (pri_i, pri_ii):
        r = build_risk(pri)
        ax = C.fig_risk(r).axes[0]
        shown = sum(p.get_height() for p in ax.patches if isinstance(p, Rectangle))
        tails = (r.price_hist.below + r.price_hist.above) / r.paths * 100
        assert shown + tails == pytest.approx(100.0, abs=1e-9)
        xs = {round(l.get_xdata()[0], 6) for l in ax.lines}
        assert 100.0 in xs and round(float(r.price_pct), 6) in xs


def test_clawback_chart_for_the_american_fund(pri_ii):
    r = build_risk(pri_ii)
    fig = C.fig_risk(r)
    ax = fig.axes[1]
    assert sum(p.get_height() for p in ax.patches if isinstance(p, Rectangle)) == pytest.approx(100.0, abs=1e-9)
    xs = {round(l.get_xdata()[0], 6) for l in ax.lines}
    assert {round(float(v.clawback_var), 6) for v in r.var_points} <= xs
    labels = texts(fig)
    assert any("VaR 95% / 99%" in t for t in labels), "coincident VaR levels share one label"
    assert any("P(clawback) = 86%" in t for t in labels)
    assert any(t.startswith("none") for t in labels)


def test_pricing_summary_labels_a_premium_correctly(pri_ii):
    fig = C.fig_tearsheet.__globals__["Figure"](figsize=(6, 4), layout="constrained")
    r = build_risk(pri_ii)
    assert r.discount_pct < 0
    ax = fig.add_subplot(111)
    C.draw_pricing_summary(ax, r)
    labels = [t.get_text() for t in ax.texts]
    assert "Premium to NAV" in labels and "Discount to NAV" not in labels
    assert "2.3%" in labels


def test_clawback_chart_for_the_european_fund(pri_i):
    fig = C.fig_risk(build_risk(pri_i))
    assert any("No path owes" in t for t in texts(fig))
    w, h = fig.get_size_inches()
    assert w < 13, "empty clawback panel is slim, not half the figure"


# ------------------------------------------------------------------- tear-sheet


def test_tearsheet_composes_every_panel(eng_i, pri_i):
    fig = C.fig_tearsheet(eng_i, pri_i, "ShadowNAV Fund I")
    labels = texts(fig)
    for needle in ("ShadowNAV Fund I", "1.28x", "1.99x", "88.7%", "J-curve: net cash flow to LPs",
                   "Distributions split LP vs GP", "Where each dollar went",
                   "Secondary price vs NAV: sensitivity", "Price distribution across paths", "Pricing summary",
                   "none: whole-fund carry"):
        assert any(needle in t for t in labels), needle
    assert not any("GP clawback exposure" in t for t in labels), "European: summary replaces the empty clawback panel"
    assert len(fig.axes) >= 8  # header, 6 panels, colour bar


def test_tearsheet_for_an_american_fund_charts_the_clawback(eng_ii, pri_ii):
    labels = texts(C.fig_tearsheet(eng_ii, pri_ii, "ShadowNAV Fund II"))
    assert any("GP clawback exposure" in t for t in labels)
    assert any("P(clawback) = 86%" in t for t in labels)
    assert not any("Pricing summary" in t for t in labels)


# ----------------------------------------------------------- files and repeatability


def _digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def test_png_output_is_valid_sized_and_not_blank(tmp_path, eng_i):
    fig = C.fig_j_curve(build_jcurve(eng_i))
    p = C.save(fig, tmp_path / "j.png")
    assert p.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n" and p.stat().st_size > 20_000
    img = mpimg.imread(p)
    w, h = fig.get_size_inches()
    assert img.shape[:2] == (round(h * S.DPI), round(w * S.DPI))
    assert img[..., :3].std() > 0.05  # something was drawn


def test_every_chart_renders_byte_identically_twice(tmp_path, eng_i, pri_ii):
    makers = [
        lambda: C.fig_j_curve(build_jcurve(eng_i)),
        lambda: C.fig_waterfall(build_waterfall(eng_i)),
        lambda: C.fig_risk(build_risk(pri_ii)),
        lambda: C.fig_heatmap(build_heatmap(pri_ii)),
    ]
    for i, make in enumerate(makers):
        a = C.save(make(), tmp_path / f"a{i}.png")
        b = C.save(make(), tmp_path / f"b{i}.png")
        assert _digest(a) == _digest(b)
        assert b"Software" not in a.read_bytes(), "no tool-version metadata in PNGs"


def test_pdf_is_reproducible_and_carries_no_timestamp(tmp_path, eng_i, pri_i):
    make = lambda: C.fig_tearsheet(eng_i, pri_i, "ShadowNAV Fund I")  # noqa: E731
    a = C.save(make(), tmp_path / "a.pdf")
    b = C.save(make(), tmp_path / "b.pdf")
    assert a.read_bytes()[:5] == b"%PDF-"
    assert b"CreationDate" not in a.read_bytes()
    assert _digest(a) == _digest(b)


def test_unsupported_format_is_refused(tmp_path, eng_i):
    with pytest.raises(ValueError, match="unsupported"):
        C.save(C.fig_j_curve(build_jcurve(eng_i)), tmp_path / "x.jpg")
