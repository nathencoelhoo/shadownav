// test_pricer.cpp - dependency-free tests for the ShadowNAV pricer.
#include <cmath>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <functional>
#include <sstream>
#include <string>

#include "shadownav/pricer.hpp"

using namespace sn;

static int g_total = 0, g_failed = 0;

static void check(const std::string& name, bool ok) {
    ++g_total;
    if (!ok) ++g_failed;
    std::printf("  %s %s\n", ok ? "ok  " : "FAIL", name.c_str());
}

static bool near(double a, double b, double tol) { return std::fabs(a - b) <= tol; }

static bool throws(const std::function<void()>& f) {
    try {
        f();
    } catch (const std::exception&) {
        return true;
    }
    return false;
}

static std::string read_file(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    if (!in) {
        std::fprintf(stderr, "cannot read %s\n", path.c_str());
        std::exit(2);
    }
    std::ostringstream ss;
    ss << in.rdbuf();
    return ss.str();
}

static Plan fixture_plan(const char* name) {
    return load_plan(parse_json(read_file(std::string(SN_FIXTURE_DIR) + "/" + name)));
}

static Model model_of(const std::string& scenario, const Plan& plan, size_t paths = 0, bool antithetic_override = false,
                      bool antithetic = true) {
    Config c = load_config(parse_json(scenario));
    if (paths) c.paths = paths;
    if (antithetic_override) c.antithetic = antithetic;
    if (c.antithetic && c.paths % 2) ++c.paths;
    return build_model(c, plan);
}

static bool same_bits(const std::vector<double>& a, const std::vector<double>& b) {
    return a.size() == b.size() && std::memcmp(a.data(), b.data(), a.size() * sizeof(double)) == 0;
}

// ------------------------------------------------------------------ scenarios

static const char* kDeterministicEuropean = R"({
  "fund": { "flows": [ { "date": "2021-01-01", "kind": "contribution", "amount": "100" } ], "as_of": "2021-01-01" },
  "pricing": { "seed": 1, "paths": 1000, "discount_rate_pct": "15.0",
    "assets": [ { "name": "D", "ebitda0": "15", "multiple0": "10", "multiple_long_run": "10",
                  "ebitda_vol_pct": "0", "multiple_vol_pct": "0", "exit_date": "2023-01-01" } ] } })";

static const char* kDeterministicAmerican = R"({
  "fund": { "flows": [ { "date": "2021-01-01", "kind": "contribution", "amount": "100", "deal": "A" },
                       { "date": "2021-01-01", "kind": "contribution", "amount": "100", "deal": "B" } ],
            "as_of": "2021-01-01" },
  "pricing": { "seed": 1, "paths": 1000, "discount_rate_pct": "15.0",
    "assets": [ { "name": "A", "ebitda0": "20", "multiple0": "10", "ebitda_vol_pct": "0", "multiple_vol_pct": "0",
                  "exit_date": "2022-01-01" },
                { "name": "B", "ebitda0": "2", "multiple0": "10", "ebitda_vol_pct": "0", "multiple_vol_pct": "0",
                  "exit_date": "2022-01-01" } ] } })";

static const char* kStochasticEuropean = R"({
  "fund": { "flows": [ { "date": "2021-01-01", "kind": "contribution", "amount": "100" } ], "as_of": "2023-01-01" },
  "pricing": { "seed": 7, "paths": 20000, "discount_rate_pct": "15.0",
    "correlation": { "ebitda": "0.3", "multiple": "0.5", "cross": "0.1", "cross_same": "0.3" },
    "assets": [
      { "name": "A", "ebitda0": "8", "ebitda_growth_pct": "6", "ebitda_vol_pct": "25", "multiple0": "9",
        "multiple_long_run": "10", "multiple_vol_pct": "20", "multiple_mean_reversion": "0.6",
        "net_debt0": "40", "net_debt_exit": "35", "exit_date": "2025-01-01" },
      { "name": "B", "ebitda0": "6", "ebitda_growth_pct": "8", "ebitda_vol_pct": "30", "multiple0": "10",
        "multiple_long_run": "10", "multiple_vol_pct": "18", "multiple_mean_reversion": "0.4",
        "net_debt0": "25", "net_debt_exit": "20", "exit_date": "2026-01-01" },
      { "name": "C", "ebitda0": "5", "ebitda_growth_pct": "4", "ebitda_vol_pct": "20", "multiple0": "12",
        "multiple_long_run": "11", "multiple_vol_pct": "15", "multiple_mean_reversion": "0.5",
        "net_debt0": "20", "net_debt_exit": "15", "ownership_pct": "80", "exit_date": "2027-01-01" } ],
    "future_calls": [ { "date": "2024-01-01", "amount": "5" } ],
    "sensitivity": { "discount_rates_pct": [ "10.0", "15.0", "20.0" ], "multiple_shifts": [ "-1.0", "0", "1.0" ] } } })";

static const char* kStochasticAmerican = R"({
  "fund": { "flows": [ { "date": "2021-01-01", "kind": "contribution", "amount": "100", "deal": "A" },
                       { "date": "2021-01-01", "kind": "contribution", "amount": "100", "deal": "B" } ],
            "as_of": "2023-01-01" },
  "pricing": { "seed": 11, "paths": 30000, "discount_rate_pct": "15.0", "var_levels": [ "0.95", "0.99" ],
    "correlation": { "ebitda": "0.2", "multiple": "0.4", "cross": "0.0", "cross_same": "0.3" },
    "assets": [
      { "name": "A", "ebitda0": "20", "ebitda_growth_pct": "5", "ebitda_vol_pct": "15", "multiple0": "10",
        "multiple_vol_pct": "15", "multiple_mean_reversion": "0.5", "net_debt0": "0", "exit_date": "2024-01-01" },
      { "name": "B", "ebitda0": "8", "ebitda_growth_pct": "3", "ebitda_vol_pct": "40", "multiple0": "10",
        "multiple_vol_pct": "25", "multiple_mean_reversion": "0.5", "net_debt0": "40", "net_debt_exit": "40",
        "exit_date": "2026-01-01" } ] } })";

// ------------------------------------------------------------------------ tests

static void test_dates_and_json() {
    std::puts("== dates and JSON ==");
    check("epoch", parse_date("1970-01-01") == 0);
    check("2000-03-01 is day 11017", parse_date("2000-03-01") == 11017);
    check("2021-01-01 is day 18628", parse_date("2021-01-01") == 18628);
    check("format round trip", format_date(18628) == "2021-01-01");
    check("leap day accepted", throws([] { parse_date("2023-02-29"); }) && !throws([] { parse_date("2024-02-29"); }));
    check("malformed dates rejected",
          throws([] { parse_date("2021-1-01"); }) && throws([] { parse_date("2021-13-01"); }) &&
              throws([] { parse_date("garbage!!!"); }));
    check("add_years clamps Feb 29", format_date(add_years(parse_date("2020-02-29"), 1)) == "2021-02-28");
    check("1827 days across two leap years", parse_date("2025-01-01") - parse_date("2020-01-01") == 1827);

    Json j = parse_json(R"({"a": [1, -2, "x\n\u00e9"], "n": "1.25", "i": 7, "t": true})");
    check("json structure", j.at("a").as_array().size() == 3 && j.at("i").as_int() == 7 && j.at("t").as_bool());
    check("numeric strings accepted", near(j.at("n").as_number(), 1.25, 0.0));
    check("json unicode escape", j.at("a").as_array()[2].as_string() == "x\n\xC3\xA9");
    check("json rejects malformed", throws([] { parse_json("{"); }) && throws([] { parse_json("[1,]"); }) &&
                                        throws([] { parse_json("{\"a\":1,\"a\":2}"); }) && throws([] { parse_json("01"); }));
    check("json depth limit", throws([] { parse_json(std::string(200, '[') + std::string(200, ']')); }));
    Json out = Json::obj({{"k", Json::raw("1.500000")}, {"s", Json::str("a\"b")}});
    check("json writer", out.pretty() == "{\n  \"k\": 1.500000,\n  \"s\": \"a\\\"b\"\n}");
}

static void test_rng_and_linalg() {
    std::puts("== random numbers and linear algebra ==");
    check("same key, same draw", std_normal(5, 10, 3) == std_normal(5, 10, 3));
    check("different seed differs", std_normal(5, 10, 3) != std_normal(6, 10, 3));
    check("different unit differs", std_normal(5, 10, 3) != std_normal(5, 11, 3));
    const int n = 400000;
    double s = 0, s2 = 0, sxy = 0, sx = 0, sy = 0, sy2 = 0;
    bool uniform_ok = true;
    for (int i = 0; i < n; ++i) {
        const double u = to_uniform(hash_draw(9, static_cast<uint64_t>(i), 0));
        uniform_ok = uniform_ok && u > 0.0 && u <= 1.0;
        const double x = std_normal(9, static_cast<uint64_t>(i), 0), y = std_normal(9, static_cast<uint64_t>(i), 1);
        s += x;
        s2 += x * x;
        sx += x;
        sy += y;
        sy2 += y * y;
        sxy += x * y;
    }
    const double mean = s / n, var = s2 / n - mean * mean;
    const double cov = sxy / n - (sx / n) * (sy / n);
    const double corr = cov / std::sqrt(var * (sy2 / n - (sy / n) * (sy / n)));
    check("uniforms lie in (0, 1]", uniform_ok);
    check("normal mean ~ 0", std::fabs(mean) < 0.01);
    check("normal variance ~ 1", near(var, 1.0, 0.02));
    check("independent streams uncorrelated", std::fabs(corr) < 0.01);

    const std::vector<double> a{1.0, 0.5, 0.2, 0.5, 1.0, 0.3, 0.2, 0.3, 1.0};
    const auto l = cholesky(a, 3);
    double err = 0;
    for (size_t i = 0; i < 3; ++i)
        for (size_t j = 0; j < 3; ++j) {
            double v = 0;
            for (size_t k = 0; k < 3; ++k) v += l[i * 3 + k] * l[j * 3 + k];
            err = std::max(err, std::fabs(v - a[i * 3 + j]));
        }
    check("Cholesky reconstructs the matrix", err < 1e-12);
    check("non-positive-definite matrix rejected",
          throws([&] { cholesky({1.0, 0.9, -0.9, 0.9, 1.0, 0.9, -0.9, 0.9, 1.0}, 3); }));
    check("asymmetric matrix rejected", throws([&] { cholesky({1.0, 0.5, 0.4, 1.0}, 2); }));
}

static void test_waterfall_kernel() {
    std::puts("== waterfall kernel (mirrors the exact Rust engine) ==");
    const Plan p1 = fixture_plan("fund_i.plan.json");
    const int64_t d0 = parse_date("2021-01-01"), d2 = parse_date("2023-01-01");
    Ledger l;
    contribute(l, p1, d0, 100.0);
    const Alloc a = distribute(l, p1, d2, 150.0);
    check("ROC 100", near(a.roc, 100.0, 1e-9));
    check("pref 16.64 (8% compounded, two years)", near(a.pref, 16.64, 1e-9));
    check("catch-up GP 4.16", near(a.cu_gp, 4.16, 1e-9));
    check("split GP 5.84, LP 23.36", near(a.sp_gp, 5.84, 1e-9) && near(a.sp_lp, 23.36, 1e-9));
    check("escrow 1.50 of 10.00 carry", near(a.escrow, 1.5, 1e-9) && near(a.gp_gross(), 10.0, 1e-9));
    check("distribution fully allocated", near(a.lp_total() + a.gp_gross(), 150.0, 1e-9));

    Ledger l2;
    contribute(l2, p1, d0, 100.0);
    const Alloc b1 = distribute(l2, p1, d2, 118.0);
    check("partial distribution stays inside catch-up", near(b1.cu_gp, 1.36, 1e-9) && near(b1.sp_gp, 0.0, 1e-12));
    const Alloc b2 = distribute(l2, p1, d2, 10.0);
    check("later distribution completes catch-up then splits", near(b2.cu_gp, 2.8, 1e-9) && near(b2.sp_gp, 1.44, 1e-9));

    const Plan p2 = fixture_plan("fund_ii_deal_by_deal.plan.json");
    Ledger l3;
    contribute(l3, p2, d0, 100.0);
    accrue_to(l3, p2, d2);
    check("simple pref never compounds", near(l3.pref_acc, 15.0, 1e-9) && l3.pref_cap == 0.0);
    check("ledger refuses use before first call", throws([&] {
              Ledger fresh;
              distribute(fresh, p1, d2, 1.0);
          }));
    check("ledger refuses time travel", throws([&] { accrue_to(l, p1, d0); }));
}

static void test_deterministic_pricing() {
    std::puts("== deterministic pricing (zero volatility) ==");
    const Plan p1 = fixture_plan("fund_i.plan.json");
    Model m = model_of(kDeterministicEuropean, p1);
    check("NAV = deemed liquidation of 150 mark = 140 LP", near(m.nav_lp, 140.0, 1e-9) && near(m.unrealised_carry, 10.0, 1e-9));
    PricingResult r = price(m, 2);
    check("PV = 140 / 1.15^2", near(r.mean_pv, 140.0 / (1.15 * 1.15), 1e-9));
    check("no sampling error without randomness", r.se_pv < 1e-9);
    check("price % NAV", near(r.price_pct, 100.0 / (1.15 * 1.15), 1e-7));
    check("LP 140 / GP carry 10 / escrow 1.5",
          near(r.mean_lp_dist, 140.0, 1e-9) && near(r.mean_gp_carry, 10.0, 1e-9) && near(r.mean_escrow, 1.5, 1e-9));
    check("European carry never needs a clawback", r.mean_due == 0.0 && r.prob_due == 0.0);

    const Plan p2 = fixture_plan("fund_ii_deal_by_deal.plan.json");
    PricingResult a = price(model_of(kDeterministicAmerican, p2), 2);
    check("American: carry 20, escrow 4", near(a.mean_gp_carry, 20.0, 1e-9) && near(a.mean_escrow, 4.0, 1e-9));
    check("American: clawback due 17.50 (vs 2.50 whole-fund entitlement)", near(a.mean_due, 17.5, 1e-9));
    check("American: escrow covers 4.00, shortfall 13.50", near(a.mean_shortfall, 13.5, 1e-9));
    // LP receives 180 + 20 at t=1 plus 4.00 clawed back from escrow, discounted one year
    check("American: PV includes the escrow recovery", near(a.mean_pv, (200.0 + 4.0) / 1.15, 1e-9));
}

static void test_thread_invariance() {
    std::puts("== thread-count invariance ==");
    const Plan p1 = fixture_plan("fund_i.plan.json");
    const Model m = model_of(kStochasticEuropean, p1);
    const PricingResult base = price(m, 1);
    const std::string base_json = report_json(m, base).pretty();
    for (unsigned t : {2u, 3u, 7u, 16u}) {
        const PricingResult r = price(m, t);
        const std::string label = std::to_string(t) + " threads";
        check(label + ": per-path PV bit-identical", same_bits(base.headline.pv, r.headline.pv));
        check(label + ": all per-path outputs bit-identical",
              same_bits(base.headline.gross, r.headline.gross) && same_bits(base.headline.lp_dist, r.headline.lp_dist) &&
                  same_bits(base.headline.due, r.headline.due));
        check(label + ": mean and std error bit-identical",
              std::memcmp(&base.mean_pv, &r.mean_pv, sizeof(double)) == 0 &&
                  std::memcmp(&base.se_pv, &r.se_pv, sizeof(double)) == 0);
        check(label + ": entire JSON report identical (incl. sensitivity grid)", report_json(m, r).pretty() == base_json);
    }
    const Plan p2 = fixture_plan("fund_ii_deal_by_deal.plan.json");
    const Model ma = model_of(kStochasticAmerican, p2);
    const std::string a1 = report_json(ma, price(ma, 1)).pretty();
    check("American scenario identical on 5 threads", report_json(ma, price(ma, 5)).pretty() == a1);

    Config c2 = m.cfg;
    c2.seed = 8;
    const Model m2 = build_model(c2, p1);
    check("a different seed gives a different estimate", price(m2, 2).mean_pv != base.mean_pv);
    check("same seed reproduces exactly across runs", report_json(m, price(m, 4)).pretty() == base_json);
}

static void test_statistics() {
    std::puts("== statistical validation against closed forms ==");
    // One asset, no debt: E[EBITDA_T * Multiple_T] has a closed form for correlated lognormals.
    for (double rho : {0.0, 0.6, -0.5}) {
        std::ostringstream sc;
        sc << R"({ "fund": { "flows": [ { "date": "2021-01-01", "kind": "contribution", "amount": "100" } ], "as_of": "2021-01-01" },
          "pricing": { "seed": 3, "paths": 200000, "discount_rate_pct": "10.0",
            "correlation": { "cross_same": ")" << rho << R"(" },
            "assets": [ { "name": "X", "ebitda0": "10", "ebitda_growth_pct": "7", "ebitda_vol_pct": "30",
                          "multiple0": "9", "multiple_long_run": "11", "multiple_vol_pct": "20",
                          "multiple_mean_reversion": "0.7", "net_debt0": "0", "exit_date": "2024-01-01" } ] } })";
        const Plan p1 = fixture_plan("fund_i.plan.json");
        const Model m = model_of(sc.str(), p1);
        const PricingResult r = price(m, 4);
        const double Tyears = (parse_date("2024-01-01") - parse_date("2021-01-01")) / 365.0;
        const double a = std::log(10.0) + (0.07 - 0.5 * 0.09) * Tyears, se = 0.30 * std::sqrt(Tyears);
        const double e = std::exp(-0.7 * Tyears);
        const double lr = std::log(11.0);
        const double b = lr + (std::log(9.0) - lr) * e;
        const double sm = 0.20 * std::sqrt((1.0 - e * e) / (2.0 * 0.7));
        const double analytic = std::exp(a + b + 0.5 * (se * se + sm * sm + 2.0 * rho * se * sm));
        // standard error of the sample mean from the raw per-path values
        const double mean = seq_mean(r.headline.gross);
        double ss = 0;
        for (double g : r.headline.gross) ss += (g - mean) * (g - mean);
        const double sem = std::sqrt(ss / (r.headline.gross.size() - 1) / static_cast<double>(r.headline.gross.size()));
        char buf[160];
        std::snprintf(buf, sizeof buf, "E[proceeds] matches closed form, rho=%+.1f (%.3f vs %.3f, SE %.3f)", rho, mean, analytic, sem);
        check(buf, std::fabs(mean - analytic) < 5.0 * sem);
    }

    // antithetic variates reduce variance for a monotone payoff
    const Plan p1 = fixture_plan("fund_i.plan.json");
    const Model on = model_of(kStochasticEuropean, p1, 20000, true, true);
    const Model off = model_of(kStochasticEuropean, p1, 20000, true, false);
    const double se_on = price(on, 2).se_pv, se_off = price(off, 2).se_pv;
    char buf[120];
    std::snprintf(buf, sizeof buf, "antithetic variates cut the standard error (%.4f vs %.4f)", se_on, se_off);
    check(buf, se_on < se_off);
    check("estimates agree within sampling error",
          near(price(on, 2).mean_pv, price(off, 2).mean_pv, 5.0 * (se_on + se_off)));

    // dispersion actually appears when volatility is on
    const PricingResult r = price(model_of(kStochasticEuropean, p1), 2);
    check("percentiles are ordered", r.p05 < r.p50 && r.p50 < r.p95);
    check("confidence interval brackets the mean", r.ci_lo_pct < r.price_pct && r.price_pct < r.ci_hi_pct);
}

static void test_structure_and_invariants() {
    std::puts("== sensitivity grid, conservation and clawback risk ==");
    const Plan p1 = fixture_plan("fund_i.plan.json");
    const Model m = model_of(kStochasticEuropean, p1);
    const PricingResult r = price(m, 3);
    check("grid is shifts x rates", r.grid.size() == 3 && r.grid[0].size() == 3);
    bool down_in_rate = true, up_in_shift = true;
    for (size_t s = 0; s < r.grid.size(); ++s)
        for (size_t j = 0; j + 1 < r.grid[s].size(); ++j) down_in_rate &= r.grid[s][j].price_pct > r.grid[s][j + 1].price_pct;
    for (size_t j = 0; j < r.grid[0].size(); ++j)
        for (size_t s = 0; s + 1 < r.grid.size(); ++s) up_in_shift &= r.grid[s][j].price_pct < r.grid[s + 1][j].price_pct;
    check("price falls as the discount rate rises", down_in_rate);
    check("price rises with the exit multiple", up_in_shift);
    check("zero-shift 15% cell equals the headline price exactly (common random numbers)",
          std::memcmp(&r.grid[1][1].price_pct, &r.price_pct, sizeof(double)) == 0);

    double worst = 0;
    for (size_t i = 0; i < r.headline.gross.size(); ++i)
        worst = std::max(worst, std::fabs(r.headline.lp_dist[i] + r.headline.gp_carry[i] - r.headline.gross[i]));
    check("every path: LP distributions + GP carry = exit proceeds", worst < 1e-9);
    check("calls are always the scheduled 5.0", near(r.mean_calls, 5.0, 1e-12));

    const Plan p2 = fixture_plan("fund_ii_deal_by_deal.plan.json");
    const Model ma = model_of(kStochasticAmerican, p2);
    const PricingResult a = price(ma, 3);
    bool split_ok = true, nonneg = true;
    for (size_t i = 0; i < a.headline.due.size(); ++i) {
        split_ok &= near(a.headline.from_escrow[i] + a.headline.shortfall[i], a.headline.due[i], 1e-9);
        nonneg &= a.headline.due[i] >= 0.0 && a.headline.shortfall[i] >= 0.0 && a.headline.shortfall[i] <= a.headline.due[i] + 1e-12;
    }
    check("clawback = escrow recovery + shortfall on every path", split_ok);
    check("clawback amounts are non-negative and shortfall <= due", nonneg);
    check("deal-by-deal carry creates clawback risk", a.prob_due > 0.01 && a.prob_due < 1.0 && a.mean_due > 0.0);
    check("VaR rows ordered and CVaR >= VaR", a.var_rows.size() == 2 && a.var_rows[0].due_var <= a.var_rows[1].due_var &&
                                               a.var_rows[0].due_cvar >= a.var_rows[0].due_var &&
                                               a.var_rows[1].due_cvar >= a.var_rows[1].due_var);
    check("shortfall VaR never exceeds clawback VaR", a.var_rows[1].shortfall_var <= a.var_rows[1].due_var + 1e-12);
    check("prob_shortfall <= prob_due", a.prob_shortfall <= a.prob_due + 1e-12);

    // unfunded commitments reduce what a buyer will pay
    std::string no_call = kStochasticEuropean;
    const std::string call = R"("future_calls": [ { "date": "2024-01-01", "amount": "5" } ],)";
    const size_t pos = no_call.find(call);
    no_call.erase(pos, call.size());
    check("the scheduled call is present in the base scenario", pos != std::string::npos);
    const PricingResult nc = price(model_of(no_call, p1), 3);
    check("unfunded commitment lowers the PV", nc.mean_pv > r.mean_pv);
}

static void test_histograms() {
    std::puts("== histograms ==");
    const Histogram h = make_histogram({0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, -1, 11}, 0.0, 10.0, 5);
    check("uniform values fill bins evenly; hi edge joins last bin",
          h.counts == std::vector<size_t>({2, 2, 2, 2, 3}) && h.below == 1 && h.above == 1);
    const Histogram flat = make_histogram({3.0, 3.0}, 3.0, 4.0, 4);
    check("degenerate sample lands in the first bin", flat.counts[0] == 2);

    const Plan p1 = fixture_plan("fund_i.plan.json");
    const PricingResult r = price(model_of(kStochasticEuropean, p1), 2);
    size_t total = r.pv_hist.below + r.pv_hist.above;
    for (size_t c : r.pv_hist.counts) total += c;
    check("price histogram accounts for every path", total == r.paths && r.pv_hist.counts.size() == 40);
    check("price histogram trims ~1% in each tail",
          r.pv_hist.below <= r.paths / 50 && r.pv_hist.above <= r.paths / 50 && r.pv_hist.below > 0);
    check("European carry: no clawback histogram", !r.has_due_hist);

    const Plan p2 = fixture_plan("fund_ii_deal_by_deal.plan.json");
    const PricingResult a = price(model_of(kStochasticAmerican, p2), 2);
    size_t pos = 0;
    for (size_t c : a.due_hist.counts) pos += c;
    check("clawback histogram: zero mass + positive mass = every path",
          a.has_due_hist && a.due_zero + pos == a.paths && a.due_hist.below == 0 && a.due_hist.above == 0);
    check("clawback mass matches prob_due", near(static_cast<double>(pos) / static_cast<double>(a.paths), a.prob_due, 1e-12));
    const std::string js = report_json(model_of(kStochasticAmerican, p2), a).pretty();
    check("histograms are present in the JSON report",
          js.find("\"pv_pct_nav_histogram\"") != std::string::npos && js.find("\"due_histogram\"") != std::string::npos);
}

static void test_validation_errors() {
    std::puts("== input validation ==");
    const Plan p1 = fixture_plan("fund_i.plan.json");
    const Plan p2 = fixture_plan("fund_ii_deal_by_deal.plan.json");
    auto replace = [](std::string s, const std::string& a, const std::string& b) {
        const size_t i = s.find(a);
        if (i == std::string::npos) std::exit(3);
        return s.replace(i, a.size(), b);
    };
    const std::string base = kDeterministicEuropean;

    check("non-positive-definite correlation rejected", throws([&] {
              std::string s = replace(kStochasticEuropean, "\"ebitda\": \"0.3\"", "\"ebitda\": \"-0.9\"");
              model_of(s, p1);
          }));
    check("asset exiting before as_of rejected",
          throws([&] { model_of(replace(base, "\"as_of\": \"2021-01-01\"", "\"as_of\": \"2024-01-01\""), p1); }));
    check("fund flow after as_of rejected",
          throws([&] { model_of(replace(base, "\"as_of\": \"2021-01-01\"", "\"as_of\": \"2020-06-01\""), p1); }));
    check("exit before any capital call rejected", throws([&] {
              model_of(R"({ "pricing": { "as_of": "2021-01-01", "discount_rate_pct": "10",
                "assets": [ { "name": "X", "ebitda0": "1", "multiple0": "1", "exit_date": "2022-01-01" } ] } })", p1);
          }));
    check("American flow without a deal id rejected", throws([&] {
              model_of(replace(kDeterministicAmerican, "\"amount\": \"100\", \"deal\": \"A\"", "\"amount\": \"100\""), p2);
          }));
    check("underwater marks => nothing to price against",
          throws([&] { model_of(replace(base, "\"multiple_vol_pct\": \"0\",", "\"multiple_vol_pct\": \"0\", \"net_debt0\": \"1000\","), p1); }));
    check("negative volatility rejected", throws([&] { model_of(replace(base, "\"ebitda_vol_pct\": \"0\"", "\"ebitda_vol_pct\": \"-5\""), p1); }));
    check("missing discount rate rejected", throws([&] { model_of(replace(base, "\"discount_rate_pct\": \"15.0\",", ""), p1); }));
    check("stake above 100% rejected",
          throws([&] { model_of(replace(base, "\"paths\": 1000,", "\"paths\": 1000, \"stake_pct\": \"150\","), p1); }));
    check("a multiple shift that empties the median is reported, not crashed", throws([&] {
              Config c = load_config(parse_json(base));
              c.sens_rates = {0.15};
              c.sens_shifts = {-20.0};
              price(build_model(c, p1), 2);
          }));
    check("invalid plan rejected", throws([&] {
              std::string bad = read_file(std::string(SN_FIXTURE_DIR) + "/fund_i.plan.json");
              bad = replace(bad, "\"lp\": 800000", "\"lp\": 900000");
              load_plan(parse_json(bad));
          }));
}

static void test_scale() {
    std::puts("== half a million paths ==");
    const Plan p1 = fixture_plan("fund_i.plan.json");
    const Model m = model_of(kStochasticEuropean, p1, 500000);
    const PricingResult r = price(m, 4);
    check("500,000 paths priced", r.paths == 500000 && r.headline.pv.size() == 500000);
    check("sampling error shrinks (< 0.1% of NAV)", 100.0 * r.se_pv / m.nav_lp < 0.1);
    std::printf("      price = %.3f%% of NAV (+/- %.3f%%), discount %.3f%%\n", r.price_pct, 196.0 * r.se_pv / m.nav_lp, r.discount_pct);
}

int main() {
    test_dates_and_json();
    test_rng_and_linalg();
    test_waterfall_kernel();
    test_deterministic_pricing();
    test_thread_invariance();
    test_statistics();
    test_structure_and_invariants();
    test_histograms();
    test_validation_errors();
    test_scale();
    std::printf("\n%d checks, %d failed\n", g_total, g_failed);
    return g_failed ? 1 : 0;
}
