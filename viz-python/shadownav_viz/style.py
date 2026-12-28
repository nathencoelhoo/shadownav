"""Visual identity: one palette, one set of rcParams, applied locally (never globally)."""
from __future__ import annotations

# LP side: blues, darker = further down the waterfall. GP side: oranges.
LP_PALE = "#C9DBEE"
LP_LIGHT = "#8FB3D9"
LP_MID = "#3E6FA3"
LP_DARK = "#1F3A5F"
GP_LIGHT = "#F2A96E"
GP_DARK = "#C2571A"
POS = "#2E7D5B"
NEG = "#B3341F"
POS_FILL = "#9BD3B5"
NEG_FILL = "#F0B7AC"
INK = "#1E2430"
MUTED = "#6B7280"
GRID = "#E3E6EB"
RULE = "#9AA1AD"

STYLE = {
    "font.family": "DejaVu Sans",
    "font.size": 10,
    "axes.edgecolor": RULE,
    "axes.labelcolor": INK,
    "axes.titleweight": "bold",
    "axes.titlesize": 12,
    "axes.titlelocation": "left",
    "axes.spines.top": False,
    "axes.spines.right": False,
    "axes.grid": True,
    "axes.axisbelow": True,
    "grid.color": GRID,
    "grid.linewidth": 0.8,
    "xtick.color": INK,
    "ytick.color": INK,
    "legend.frameon": False,
    "legend.fontsize": 9,
    "figure.facecolor": "white",
    "axes.facecolor": "white",
    "savefig.facecolor": "white",
    "text.color": INK,
}

DPI = 150
