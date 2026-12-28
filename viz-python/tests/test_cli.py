"""The command line, exercised as a real subprocess."""
import hashlib
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FX = ROOT / "tests" / "fixtures"


def run(*args, cwd=ROOT):
    return subprocess.run([sys.executable, "-m", "shadownav_viz", *args], capture_output=True, text=True, cwd=cwd)


def names(out: Path) -> set[str]:
    return {p.name for p in out.iterdir()}


def test_full_run_writes_every_chart(tmp_path):
    r = run("--engine-report", str(FX / "fund_i.engine.json"), "--pricing-report", str(FX / "fund_i.pricing.json"),
            "--out", str(tmp_path))
    assert r.returncode == 0, r.stderr
    assert names(tmp_path) == {"j_curve.png", "waterfall.png", "nav_heatmap.png", "risk.png", "tearsheet.png"}
    assert len(r.stdout.split()) == 5  # each written path is reported


def test_pdf_and_png_formats(tmp_path):
    r = run("--engine-report", str(FX / "fund_ii.engine.json"), "--pricing-report", str(FX / "fund_ii.pricing.json"),
            "--out", str(tmp_path), "--formats", "png,pdf", "--title", "Custom title")
    assert r.returncode == 0, r.stderr
    assert "tearsheet.pdf" in names(tmp_path) and "tearsheet.png" in names(tmp_path)
    assert len(names(tmp_path)) == 10


def test_single_report_runs(tmp_path):
    out1, out2 = tmp_path / "e", tmp_path / "p"
    assert run("--engine-report", str(FX / "fund_i.engine.json"), "--out", str(out1)).returncode == 0
    assert names(out1) == {"j_curve.png", "waterfall.png"}
    assert run("--pricing-report", str(FX / "fund_i.pricing.json"), "--out", str(out2)).returncode == 0
    assert names(out2) == {"nav_heatmap.png", "risk.png"}


def test_missing_grid_skips_the_heatmap_but_not_the_rest(tmp_path):
    doc = json.loads((FX / "fund_i.pricing.json").read_text())
    del doc["sensitivity"]
    src = tmp_path / "nogrid.json"
    src.write_text(json.dumps(doc))
    out = tmp_path / "out"
    r = run("--engine-report", str(FX / "fund_i.engine.json"), "--pricing-report", str(src), "--out", str(out))
    assert r.returncode == 0
    assert "skipping NAV heatmap" in r.stderr and "skipping combined tear-sheet" in r.stderr
    assert names(out) == {"j_curve.png", "waterfall.png", "risk.png"}


def test_errors_exit_nonzero_with_a_message(tmp_path):
    cases = [
        (["--out", str(tmp_path)], "supply"),
        (["--engine-report", str(tmp_path / "missing.json"), "--out", str(tmp_path)], "cannot read"),
        (["--engine-report", str(FX / "fund_i.pricing.json"), "--out", str(tmp_path)], "expected schema"),
        (["--engine-report", str(FX / "fund_i.engine.json"), "--out", str(tmp_path), "--formats", "gif"], "unsupported format"),
    ]
    for args, needle in cases:
        r = run(*args)
        assert r.returncode == 1 and r.stderr.startswith("error:") and needle in r.stderr, (args, r.stderr)


def test_two_cli_runs_produce_identical_files(tmp_path):
    digests = []
    for d in ("a", "b"):
        out = tmp_path / d
        assert run("--engine-report", str(FX / "fund_i.engine.json"), "--pricing-report", str(FX / "fund_i.pricing.json"),
                   "--out", str(out), "--formats", "png,pdf").returncode == 0
        digests.append({p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(out.iterdir())})
    assert digests[0] == digests[1]
