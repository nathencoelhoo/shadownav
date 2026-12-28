"""Chart builders.

Every `draw_*` function paints onto axes it is given (so charts compose into the
tear-sheet), and every `fig_*` function returns a finished `Figure`. Figures are
created without pyplot, so there is no global state and no display requirement.
"""
from __future__ import annotations

from datetime import timedelta
from decimal import Decimal
from pathlib import Path
from typing import Any, Mapping

import matplotlib.dates as mdates
import matplotlib.pyplot as plt  # only for rc_context
import numpy as np
from matplotlib.colors import Normalize, TwoSlopeNorm
from matplotlib.figure import Figure
from matplotlib.patches import Rectangle
from matplotlib.ticker import FuncFormatter

from . import style as S
from .data import (
    HeatmapData,
    JCurveData,
    RiskData,
    WaterfallData,
    build_headline,
    build_heatmap,
    build_jcurve,
    build_risk,
    build_waterfall,
    fmt_money,
    fmt_pct,
)


def _f(x: Decimal | int | float) -> float:
    return float(x)


def _money_axis(ax, axis: str = "y") -> None:
    fmt = FuncFormatter(lambda v, _: f"{v:,.0f}")
    (ax.yaxis if axis == "y" else ax.xaxis).set_major_formatter(fmt)


def _subtitle(fig: Figure, title: str, sub: str | None = None) -> None:
    fig.text(0.012, 0.985, title, ha="left", va="top", fontsize=15, fontweight="bold", color=S.INK)
    if sub:
        fig.text(0.012, 0.935, sub, ha="left", va="top", fontsize=10, color=S.MUTED)


# ---------------------------------------------------------------------- J-curve


def draw_j_curve(ax, d: JCurveData) -> None:
    x = list(d.dates)
    y = np.array([_f(v) for v in d.cumulative])
    ax.axhline(0, color=S.RULE, lw=1.0, zorder=1)
    end_x = max(d.as_of, x[-1])
    # extend the last level to the as-of date so both fills cover it
    fx = x + [end_x] if end_x > x[-1] else list(x)
    fy = np.append(y, y[-1]) if end_x > x[-1] else y
    ax.fill_between(fx, fy, 0, where=fy < 0, step="post", color=S.NEG_FILL, alpha=0.45, lw=0, zorder=2)
    ax.fill_between(fx, fy, 0, where=fy >= 0, step="post", color=S.POS_FILL, alpha=0.45, lw=0, zorder=2)
    ax.step(x, y, where="post", color=S.LP_DARK, lw=2.4, zorder=4, label="Cumulative net cash flow")
    if end_x > x[-1]:
        ax.hlines(y[-1], x[-1], end_x, color=S.LP_DARK, lw=2.4, zorder=4)
    ax.plot(x, y, "o", color=S.LP_DARK, ms=6, zorder=5)

    with_nav = _f(d.cumulative_with_nav)
    if d.residual_nav > 0:
        ax.vlines(end_x, y[-1], with_nav, color=S.POS, lw=1.6, linestyles=(0, (3, 2)), zorder=3)
        ax.plot(
            [end_x],
            [with_nav],
            "D",
            mfc="white",
            mec=S.POS,
            mew=2,
            ms=8,
            zorder=6,
            label=f"Incl. residual NAV after carry ({fmt_money(d.residual_nav)})",
        )
        ax.annotate(
            f"{with_nav:+,.2f}\nincl. NAV",
            xy=(end_x, with_nav),
            xytext=(-14, 0),
            textcoords="offset points",
            ha="right",
            va="center",
            fontsize=9,
            color=S.POS,
            bbox=dict(fc="white", ec="none", pad=1.5, alpha=0.9),
            zorder=7,
        )
    ax.axvline(end_x, color=S.RULE, lw=0.9, linestyle=(0, (2, 3)), zorder=1)

    ti = d.trough_index
    ax.annotate(
        f"Trough {fmt_money(d.trough)}\n{x[ti].strftime('%b %Y')}",
        xy=(x[ti], y[ti]),
        xytext=(16, -30),
        textcoords="offset points",
        fontsize=9,
        color=S.NEG,
        va="center",
        arrowprops=dict(arrowstyle="-", color=S.NEG, lw=0.8),
    )
    if d.breakeven is not None:
        ax.axvline(d.breakeven, color=S.POS, lw=1.0, linestyle=(0, (4, 3)), zorder=1)
        ax.text(
            d.breakeven,
            1.0,
            f" Breakeven {d.breakeven.strftime('%b %Y')}",
            transform=ax.get_xaxis_transform(),
            ha="right",
            va="top",
            fontsize=9,
            color=S.POS,
        )

    lo = min(y.min(), 0.0)
    hi = max(y.max(), with_nav, 0.0)
    pad = (hi - lo) * 0.16 or 1.0
    ax.set_ylim(lo - pad, hi + pad)
    span = (end_x - x[0]).days or 1
    ax.set_xlim(x[0] - timedelta(days=int(span * 0.04) + 1), end_x + timedelta(days=int(span * 0.06) + 1))

    loc = mdates.AutoDateLocator(minticks=4, maxticks=8)
    ax.xaxis.set_major_locator(loc)
    ax.xaxis.set_major_formatter(mdates.ConciseDateFormatter(loc))
    _money_axis(ax)
    ax.set_ylabel("Cumulative net cash flow to LPs")
    ax.grid(axis="x", visible=False)
    bits = [f"Paid-in {fmt_money(d.paid_in)}"]
    if d.dpi is not None:
        bits.append(f"DPI {d.dpi:.2f}x")
    if d.tvpi is not None:
        bits.append(f"TVPI {d.tvpi:.2f}x")
    if d.net_irr is not None:
        bits.append(f"Net IRR {d.net_irr:.1f}%")
    ax.set_title("J-curve: net cash flow to LPs", pad=22)
    ax.text(0, 1.02, "   ".join(bits), transform=ax.transAxes, fontsize=9, color=S.MUTED, va="bottom")
    ax.legend(loc="upper left")


# -------------------------------------------------------------------- waterfall

_SERIES = [
    ("Return of capital", "roc", S.LP_PALE),
    ("Preferred return", "pref", S.LP_LIGHT),
    ("Catch-up (LP share)", "catchup_lp", S.LP_MID),
    ("Split (LP)", "split_lp", S.LP_DARK),
    ("Catch-up (GP)", "catchup_gp", S.GP_LIGHT),
    ("Carried interest (GP)", "split_gp", S.GP_DARK),
]


def draw_waterfall_bars(ax, w: WaterfallData) -> None:
    n = len(w.events)
    xs = np.arange(n)
    bottoms = np.zeros(n)
    for name, attr, color in _SERIES:
        vals = np.array([_f(getattr(e, attr)) for e in w.events])
        if not vals.any():
            continue
        ax.bar(xs, vals, 0.62, bottom=bottoms, color=color, label=name, edgecolor="white", lw=0.8, zorder=3)
        bottoms += vals
    top = bottoms.max() if n else 1.0
    for i, e in enumerate(w.events):
        gp = e.gp_gross
        txt = f"{_f(e.total):,.1f}"
        if gp > 0:
            txt += f"\nGP {_f(gp / e.total):.0%}"
        ax.text(i, bottoms[i] + top * 0.015, txt, ha="center", va="bottom", fontsize=8.5, color=S.INK)
    ax.set_ylim(0, top * 1.42)  # headroom for the bar labels and the legend
    ax.set_xticks(xs)
    ax.set_xticklabels([e.label for e in w.events], fontsize=9)
    _money_axis(ax)
    ax.set_ylabel("Distribution")
    ax.grid(axis="x", visible=False)
    unit = "by year" if w.grouped_by == "year" else "by distribution"
    ax.set_title(f"Distributions split LP vs GP ({unit})", pad=22)
    ax.text(
        0,
        1.02,
        f"GP carry {fmt_money(w.gp_gross)}  -  escrow held {fmt_money(w.escrow_held)}  -  paid to GP {fmt_money(w.gp_paid_net)}",
        transform=ax.transAxes,
        fontsize=9,
        color=S.MUTED,
        va="bottom",
    )
    ax.legend(loc="upper left", ncols=2)


def draw_waterfall_tiers(ax, w: WaterfallData) -> None:
    tiers = w.tier_totals()
    ys = np.arange(len(tiers))[::-1]
    grand = sum((lp + gp for _, lp, gp in tiers), Decimal(0))
    top = max((_f(lp + gp) for _, lp, gp in tiers), default=1.0) or 1.0
    # same colours as the stacked bars: LP tiers in blues, GP catch-up light orange, GP split dark orange
    colors_lp = [S.LP_PALE, S.LP_LIGHT, S.LP_MID, S.LP_DARK]
    colors_gp = [S.GP_LIGHT, S.GP_LIGHT, S.GP_LIGHT, S.GP_DARK]
    for y, (name, lp, gp), c, cg in zip(ys, tiers, colors_lp, colors_gp):
        ax.barh(y, _f(lp), 0.55, color=c, edgecolor="white", lw=0.8, zorder=3)
        if gp > 0:
            ax.barh(y, _f(gp), 0.55, left=_f(lp), color=cg, edgecolor="white", lw=0.8, zorder=3)
        total = lp + gp
        share = f"  GP {_f(gp / total):.0%}" if gp > 0 else ""
        ax.text(_f(total) + top * 0.015, y, f"{_f(total):,.2f}{share}", va="center", fontsize=9)
    ax.set_yticks(ys)
    ax.set_yticklabels([t[0] for t in tiers])
    ax.set_xlim(0, top * 1.3)
    _money_axis(ax, "x")
    ax.grid(axis="y", visible=False)
    ax.set_xlabel("Total distributed")
    ax.set_title("Where each dollar went", pad=22)
    lp_total = sum((lp for _, lp, _ in tiers), Decimal(0))
    gp_total = sum((gp for _, _, gp in tiers), Decimal(0))
    share = _f(gp_total / grand) if grand else 0.0
    ax.text(
        0,
        1.02,
        f"LP {fmt_money(lp_total)} ({1 - share:.1%})   -   GP {fmt_money(gp_total)} ({share:.1%})",
        transform=ax.transAxes,
        fontsize=9,
        color=S.MUTED,
        va="bottom",
    )


# ---------------------------------------------------------------------- heatmap


def _luminance(rgba) -> float:
    r, g, b = rgba[:3]
    return 0.299 * r + 0.587 * g + 0.114 * b


def draw_heatmap(ax, h: HeatmapData) -> None:
    z = np.array([[_f(v) for v in row] for row in h.price])
    vmin, vmax = float(z.min()), float(z.max())
    if vmin < 100.0 < vmax:
        norm: Normalize = TwoSlopeNorm(vcenter=100.0, vmin=vmin, vmax=vmax)
    else:
        norm = Normalize(vmin=vmin - 1e-9, vmax=vmax + 1e-9)
    cmap = plt.get_cmap("RdBu")
    im = ax.imshow(z, origin="lower", aspect="auto", cmap=cmap, norm=norm)
    ax.set_xticks(range(len(h.rates_pct)))
    ax.set_xticklabels([f"{_f(r):.1f}%" for r in h.rates_pct])
    ax.set_yticks(range(len(h.shifts)))
    ax.set_yticklabels([f"{_f(s):+.1f}x" if s != 0 else "base" for s in h.shifts])
    ax.set_xlabel("Buyer target return (discount rate)")
    ax.set_ylabel("Exit multiple shift (turns of EBITDA)")
    ax.grid(False)
    for spine in ax.spines.values():
        spine.set_visible(False)
    ax.tick_params(length=0)
    for r in range(z.shape[0]):
        for c in range(z.shape[1]):
            rgba = cmap(norm(z[r, c]))
            ax.text(
                c,
                r,
                f"{z[r, c]:.1f}",
                ha="center",
                va="center",
                fontsize=10,
                fontweight="bold",
                color="white" if _luminance(rgba) < 0.5 else S.INK,
            )
    if h.base_cell is not None:
        r, c = h.base_cell
        ax.add_patch(Rectangle((c - 0.5, r - 0.5), 1, 1, fill=False, ec=S.INK, lw=2.6, zorder=5))
    cb = ax.figure.colorbar(im, ax=ax, shrink=0.85, pad=0.02)
    cb.set_label("Price, % of NAV (100 = par)")
    cb.outline.set_visible(False)
    ax.set_title("Secondary price vs NAV: sensitivity", pad=22)
    lo, hi = h.ci95
    ax.text(
        0,
        1.02,
        f"Base case {_f(h.headline_price_pct):.1f}% of NAV (95% CI {_f(lo):.1f}-{_f(hi):.1f}%), outlined",
        transform=ax.transAxes,
        fontsize=9,
        color=S.MUTED,
        va="bottom",
    )


# ------------------------------------------------------------------------- risk


def draw_price_distribution(ax, r: RiskData) -> None:
    h = r.price_hist
    n = len(h.counts)
    w = _f(h.bin_width)
    lo = _f(h.lo)
    centers = lo + (np.arange(n) + 0.5) * w
    share = np.array(h.counts, dtype=float) / r.paths * 100.0
    colors = [S.NEG if c < 100.0 else S.LP_MID for c in centers]
    ax.bar(centers, share, w * 0.94, color=colors, alpha=0.9, zorder=3)
    ax.axvline(100.0, color=S.INK, lw=1.4, linestyle=(0, (5, 3)), label="NAV (100%)", zorder=4)
    ax.axvline(_f(r.price_pct), color=S.POS, lw=2.0, label=f"Expected price {_f(r.price_pct):.1f}%", zorder=4)
    ax.axvline(_f(r.p05), color=S.MUTED, lw=1.2, linestyle=":", label=f"5th pct {_f(r.p05):.0f}%", zorder=4)
    ax.axvline(_f(r.p95), color=S.MUTED, lw=1.2, linestyle=":", label=f"95th pct {_f(r.p95):.0f}%", zorder=4)
    ax.set_xlabel("Value of the LP stake to a buyer, % of NAV")
    ax.set_ylabel("Share of simulated paths (%)")
    ax.set_ylim(0, share.max() * 1.18)
    ax.grid(axis="x", visible=False)
    ax.set_title("Price distribution across paths", pad=22)
    tails = (h.below + h.above) / r.paths * 100.0
    ax.text(
        0,
        1.02,
        f"{r.paths:,} paths  -  P(value < NAV) = {_f(r.prob_below_nav):.0%}  -  tails beyond the 1st/99th pct ({tails:.1f}%) not shown",
        transform=ax.transAxes,
        fontsize=9,
        color=S.MUTED,
        va="bottom",
    )
    ax.legend(loc="upper right")


def draw_clawback(ax, r: RiskData) -> None:
    ax.set_title("GP clawback exposure", pad=22)
    if not r.has_clawback:
        ax.grid(False)
        for s in ax.spines.values():
            s.set_visible(False)
        ax.set_xticks([])
        ax.set_yticks([])
        msg = "No path owes\na clawback"
        if r.structure == "European":
            msg += "\n\nWhole-fund carry:\nthe GP is never paid\nahead of the fund"
        ax.text(0.5, 0.5, msg, ha="center", va="center", fontsize=11, color=S.MUTED, transform=ax.transAxes)
        return

    h = r.clawback_hist
    assert h is not None and r.clawback_zero_count is not None
    n = len(h.counts)
    w = _f(h.bin_width)
    centers = _f(h.lo) + (np.arange(n) + 0.5) * w
    share = np.array(h.counts, dtype=float) / r.paths * 100.0
    zero_share = r.clawback_zero_count / r.paths * 100.0
    ax.bar([-w], [zero_share], w * 0.9, color=S.RULE, zorder=3)
    ax.text(-w, zero_share, f"none\n{zero_share:.0f}%", ha="center", va="bottom", fontsize=8.5, color=S.MUTED)
    ax.bar(centers, share, w * 0.94, color=S.GP_DARK, alpha=0.9, zorder=3)
    # VaR levels that land on the same amount (common when clawback is capped by the
    # carry already paid) share one line and one label instead of overprinting.
    by_value: dict[Decimal, list[Decimal]] = {}
    for vp in r.var_points:
        by_value.setdefault(vp.clawback_var, []).append(vp.level)
    for value, levels in by_value.items():
        x = _f(value)
        ax.axvline(x, color=S.INK, lw=1.2, linestyle=(0, (4, 3)), zorder=4)
        names = " / ".join(f"{_f(lv):.0%}" for lv in levels)
        ax.text(
            x,
            1.0,
            f"VaR {names}\n{x:,.1f} ",
            transform=ax.get_xaxis_transform(),
            ha="right",
            va="top",
            fontsize=8.5,
            color=S.INK,
        )
    esc = _f(r.expected_escrow)
    ax.axvline(esc, color=S.POS, lw=2.0, zorder=4)
    ax.text(
        esc,
        0.62,
        f" avg. escrow held\n {esc:,.1f}",
        transform=ax.get_xaxis_transform(),
        ha="left",
        va="center",
        fontsize=9,
        color=S.POS,
        bbox=dict(fc="white", ec="none", pad=1.5, alpha=0.9),
    )
    ax.set_xlabel("Clawback owed by the GP at settlement")
    ax.set_ylabel("Share of simulated paths (%)")
    top = max(share.max(), zero_share)
    ax.set_ylim(0, top * 1.35)
    ax.grid(axis="x", visible=False)
    ax.text(
        0,
        1.02,
        f"P(clawback) = {_f(r.prob_clawback):.0%}  -  expected {_f(r.expected_clawback):,.1f}  -  escrow cannot cover it in {_f(r.prob_shortfall):.0%} of paths",
        transform=ax.transAxes,
        fontsize=9,
        color=S.MUTED,
        va="bottom",
    )


def draw_pricing_summary(ax, r: RiskData) -> None:
    """Key price statistics as a ruled list. Used where a European fund has no clawback to chart."""
    ax.set_title("Pricing summary", pad=22)
    ax.grid(False)
    ax.set_xticks([])
    ax.set_yticks([])
    for sp in ax.spines.values():
        sp.set_visible(False)
    rows = [
        ("Expected price", f"{_f(r.price_pct):.1f}% of NAV"),
        (
            ("Discount to NAV", fmt_pct(r.discount_pct, 1))
            if r.discount_pct >= 0
            else ("Premium to NAV", fmt_pct(-r.discount_pct, 1))
        ),
        ("5th / 50th / 95th percentile", f"{_f(r.p05):.0f}% / {_f(r.p50):.0f}% / {_f(r.p95):.0f}%"),
        ("P(value below NAV)", f"{_f(r.prob_below_nav):.0%}"),
        ("Simulated paths", f"{r.paths:,}"),
        ("GP clawback", "none: whole-fund carry" if r.structure == "European" else "none in any path"),
    ]
    n = len(rows)
    for i, (label, value) in enumerate(rows):
        y = 1 - (i + 0.5) / n
        ax.text(0.02, y, label, transform=ax.transAxes, va="center", fontsize=11, color=S.MUTED)
        ax.text(0.98, y, value, transform=ax.transAxes, va="center", ha="right", fontsize=12, fontweight="bold")
        if i:
            ax.plot([0.02, 0.98], [1 - i / n] * 2, transform=ax.transAxes, color=S.GRID, lw=1.0, clip_on=False)


# ------------------------------------------------------------------- full figs


def _new(w: float, h: float) -> Figure:
    return Figure(figsize=(w, h), dpi=S.DPI, layout="constrained")


def fig_j_curve(d: JCurveData, title: str | None = None) -> Figure:
    with plt.rc_context(S.STYLE):
        fig = _new(10, 5.6)
        draw_j_curve(fig.add_subplot(111), d)
        return fig


def fig_waterfall(w: WaterfallData) -> Figure:
    with plt.rc_context(S.STYLE):
        fig = _new(15, 5.6)
        gs = fig.add_gridspec(1, 2, width_ratios=[1.55, 1])
        draw_waterfall_bars(fig.add_subplot(gs[0]), w)
        draw_waterfall_tiers(fig.add_subplot(gs[1]), w)
        return fig


def fig_heatmap(h: HeatmapData) -> Figure:
    with plt.rc_context(S.STYLE):
        fig = _new(9, 5.8)
        draw_heatmap(fig.add_subplot(111), h)
        return fig


def fig_risk(r: RiskData) -> Figure:
    with plt.rc_context(S.STYLE):
        # a fund with nothing to claw back gets a slim second panel instead of dead space
        ratios = [1, 1] if r.has_clawback else [3.2, 1]
        fig = _new(15 if r.has_clawback else 11.5, 5.6)
        gs = fig.add_gridspec(1, 2, width_ratios=ratios)
        draw_price_distribution(fig.add_subplot(gs[0]), r)
        draw_clawback(fig.add_subplot(gs[1]), r)
        return fig


def fig_tearsheet(engine: Mapping[str, Any], pricing: Mapping[str, Any], title: str) -> Figure:
    """One page: headline strip, then J-curve, waterfall, tiers, heatmap, price and clawback risk."""
    with plt.rc_context(S.STYLE):
        fig = Figure(figsize=(16, 19), dpi=S.DPI, layout="constrained")
        head, body = fig.subfigures(2, 1, height_ratios=[0.115, 0.885], hspace=0.0)
        ax = head.add_axes([0, 0, 1, 1])
        ax.axis("off")
        ax.text(0.01, 0.84, title, fontsize=20, fontweight="bold", va="center", color=S.INK)
        ax.text(
            0.01,
            0.60,
            "LP performance and secondary pricing tear-sheet  -  generated by ShadowNAV",
            fontsize=10.5,
            va="center",
            color=S.MUTED,
        )
        items = build_headline(engine, pricing)
        for i, (label, value) in enumerate(items):
            x = 0.01 + i * (0.98 / max(len(items), 1))
            ax.text(x, 0.30, value, fontsize=15, fontweight="bold", va="center", color=S.LP_DARK)
            ax.text(x, 0.08, label, fontsize=9.5, va="center", color=S.MUTED)
        gs = body.add_gridspec(3, 2, height_ratios=[1, 1, 1])
        draw_j_curve(body.add_subplot(gs[0, 0]), build_jcurve(engine))
        wf = build_waterfall(engine)
        draw_waterfall_bars(body.add_subplot(gs[0, 1]), wf)
        draw_waterfall_tiers(body.add_subplot(gs[1, 0]), wf)
        draw_heatmap(body.add_subplot(gs[1, 1]), build_heatmap(pricing))
        risk = build_risk(pricing)
        draw_price_distribution(body.add_subplot(gs[2, 0]), risk)
        last = body.add_subplot(gs[2, 1])
        if risk.has_clawback:
            draw_clawback(last, risk)
        else:
            draw_pricing_summary(last, risk)  # nothing to chart: show the numbers instead
        return fig


# ----------------------------------------------------------------------- saving


def save(fig: Figure, path: str | Path) -> Path:
    """Write PNG or PDF with no timestamps or tool versions, so output is reproducible."""
    p = Path(path)
    p.parent.mkdir(parents=True, exist_ok=True)
    suffix = p.suffix.lower()
    if suffix == ".png":
        fig.savefig(p, format="png", dpi=S.DPI, metadata={"Software": None})
    elif suffix == ".pdf":
        fig.savefig(p, format="pdf", metadata={"Creator": None, "Producer": None, "CreationDate": None})
    else:
        raise ValueError(f"unsupported output format '{suffix}' (use .png or .pdf)")
    return p
