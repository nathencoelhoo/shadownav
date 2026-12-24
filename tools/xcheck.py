#!/usr/bin/env python3
"""Cross-validate the C++ floating-point pricer kernel against the Rust engine.

The Rust engine is the exact (i128) system of record. For a deterministic
scenario (zero volatility) the pricer's waterfall must reproduce the engine's
exact allocations to within floating-point noise. Run by `make xcheck`.
"""
import json
import subprocess
import sys

TOL = 1e-6  # currency units; engine resolution is 1e-6


def run(cmd):
    p = subprocess.run(cmd, capture_output=True, text=True)
    if p.returncode != 0:
        sys.exit(f"command failed: {' '.join(cmd)}\n{p.stderr}")
    return json.loads(p.stdout)


def check(name, got, want):
    ok = abs(got - want) <= TOL
    print(f"  {'ok  ' if ok else 'FAIL'} {name}: pricer={got:.6f} engine={want:.6f}")
    return ok


def main(engine, pricer, plans, xdir):
    all_ok = True

    print("European (Fund I): pooled waterfall")
    plan = f"{plans}/fund_i.plan.json"
    r = run([engine, "run", "--plan", plan, "--scenario", f"{xdir}/european_rust.json"])
    p = run([pricer, "price", "--plan", plan, "--scenario", f"{xdir}/european_pricer.json", "--threads", "2"])
    t = r["fund"]["totals"]
    all_ok &= check("LP distributions", p["cash"]["expected_lp_distributions"], float(t["lp_distributions"]))
    all_ok &= check("GP carry (gross)", p["cash"]["expected_gp_carry_future"], float(t["gp_carry_gross"]))
    all_ok &= check("escrow held", p["cash"]["expected_escrow_held"], float(t["escrow_held"]))
    all_ok &= check("clawback due", p["clawback"]["expected_due"], float(r["fund"]["clawback_settlement"]["clawback_due"]))

    print("American (Fund II): deal-by-deal waterfall and clawback")
    plan = f"{plans}/fund_ii_deal_by_deal.plan.json"
    r = run([engine, "run", "--plan", plan, "--scenario", f"{xdir}/american_rust.json"])
    p = run([pricer, "price", "--plan", plan, "--scenario", f"{xdir}/american_pricer.json", "--threads", "2"])
    t, s = r["fund"]["totals"], r["fund"]["clawback_settlement"]
    all_ok &= check("LP distributions", p["cash"]["expected_lp_distributions"], float(t["lp_distributions"]))
    all_ok &= check("GP carry (gross)", p["cash"]["expected_gp_carry_future"], float(t["gp_carry_gross"]))
    all_ok &= check("escrow held", p["cash"]["expected_escrow_held"], float(t["escrow_held"]))
    all_ok &= check("clawback due", p["clawback"]["expected_due"], float(s["clawback_due"]))
    all_ok &= check("clawback shortfall", p["clawback"]["expected_shortfall"], float(s["gp_shortfall"]))

    print("cross-check " + ("PASSED" if all_ok else "FAILED"))
    sys.exit(0 if all_ok else 1)


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit("usage: xcheck.py <engine> <pricer> <plans_dir> <xcheck_dir>")
    main(*sys.argv[1:])
