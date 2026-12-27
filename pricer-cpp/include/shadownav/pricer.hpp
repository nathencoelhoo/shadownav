// pricer.hpp - parallel Monte Carlo runner, statistics and report.
//
// Thread-count invariance
//   * a path's random numbers depend only on (seed, unit, index)  -> rng.hpp
//   * paths are grouped into fixed blocks of kBlock units; threads claim blocks
//     dynamically but each block writes ONLY its own slots
//   * per-block statistics are merged sequentially in block order
//   * post-processing (means, sorts, quantiles) is single-threaded in path order
// Hence every output is bit-identical for 1, 2, ... N threads (tested).
#pragma once
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdio>
#include <exception>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include "model.hpp"

namespace sn {

struct Acc {
    size_t n = 0;
    double mean = 0.0, m2 = 0.0;
    void add(double x) {
        ++n;
        const double d = x - mean;
        mean += d / static_cast<double>(n);
        m2 += d * (x - mean);
    }
    static Acc merge(const Acc& a, const Acc& b) {
        if (a.n == 0) return b;
        if (b.n == 0) return a;
        Acc r;
        r.n = a.n + b.n;
        const double na = static_cast<double>(a.n), nb = static_cast<double>(b.n), nr = static_cast<double>(r.n);
        const double d = b.mean - a.mean;
        r.mean = a.mean + d * nb / nr;
        r.m2 = a.m2 + b.m2 + d * d * na * nb / nr;
        return r;
    }
    double variance() const { return n > 1 ? m2 / static_cast<double>(n - 1) : 0.0; }
    double std_error() const { return n > 1 ? std::sqrt(variance() / static_cast<double>(n)) : 0.0; }
};

struct PassResult {
    std::vector<Acc> acc;  // per rate, over simulation units (antithetic pair means)
    // per-path values; filled only when requested. pv is for rate index 0.
    std::vector<double> pv, gross, lp_dist, gp_carry, calls, due, from_escrow, shortfall, escrow;
};

inline PassResult run_pass(const Model& m, double shift, unsigned threads, bool store) {
    const std::vector<AssetDraw> draws = prepare(m, shift);
    const size_t g = m.cfg.antithetic ? 2 : 1;
    const size_t units = m.cfg.paths / g;
    constexpr size_t kBlock = 1024;
    const size_t blocks = (units + kBlock - 1) / kBlock;
    const size_t R = m.rates.size();

    PassResult res;
    if (store) {
        const size_t n = m.cfg.paths;
        for (auto* v : {&res.pv, &res.gross, &res.lp_dist, &res.gp_carry, &res.calls, &res.due, &res.from_escrow,
                        &res.shortfall, &res.escrow})
            v->assign(n, 0.0);
    }
    std::vector<Acc> block_acc(blocks * R);
    std::atomic<size_t> next{0};
    std::exception_ptr error;
    std::mutex mu;

    auto worker = [&]() {
        try {
            Scratch s;
            s.led = m.base;
            std::vector<double> pv(R), pv_sum(R);
            PathOut o;
            for (;;) {
                const size_t b = next.fetch_add(1);
                if (b >= blocks) break;
                const size_t u0 = b * kBlock, u1 = std::min(units, u0 + kBlock);
                for (size_t u = u0; u < u1; ++u) {
                    std::fill(pv_sum.begin(), pv_sum.end(), 0.0);
                    for (size_t a = 0; a < g; ++a) {
                        const size_t path = u * g + a;
                        eval_path(m, draws, static_cast<uint64_t>(u), a == 0 ? 1.0 : -1.0, s, pv.data(), o);
                        for (size_t r = 0; r < R; ++r) pv_sum[r] += pv[r];
                        if (store) {
                            res.pv[path] = pv[0];
                            res.gross[path] = o.gross;
                            res.lp_dist[path] = o.lp_dist;
                            res.gp_carry[path] = o.gp_carry;
                            res.calls[path] = o.calls;
                            res.due[path] = o.due;
                            res.from_escrow[path] = o.from_escrow;
                            res.shortfall[path] = o.shortfall;
                            res.escrow[path] = o.escrow;
                        }
                    }
                    for (size_t r = 0; r < R; ++r) block_acc[b * R + r].add(pv_sum[r] / static_cast<double>(g));
                }
            }
        } catch (...) {
            std::lock_guard<std::mutex> lock(mu);
            if (!error) error = std::current_exception();
            next.store(blocks);
        }
    };

    const unsigned nt = std::max(1u, std::min<unsigned>(threads, static_cast<unsigned>(blocks)));
    if (nt == 1) {
        worker();
    } else {
        std::vector<std::thread> pool;
        pool.reserve(nt);
        for (unsigned t = 0; t < nt; ++t) pool.emplace_back(worker);
        for (auto& t : pool) t.join();
    }
    if (error) std::rethrow_exception(error);

    res.acc.assign(R, Acc{});
    for (size_t b = 0; b < blocks; ++b)
        for (size_t r = 0; r < R; ++r) res.acc[r] = Acc::merge(res.acc[r], block_acc[b * R + r]);
    return res;
}

// ------------------------------------------------------------------ statistics

inline double seq_mean(const std::vector<double>& v) {
    double s = 0.0;
    for (double x : v) s += x;
    return v.empty() ? 0.0 : s / static_cast<double>(v.size());
}

// Nearest-rank quantile of an ascending-sorted sample.
inline double quantile_sorted(const std::vector<double>& sorted, double alpha) {
    const size_t n = sorted.size();
    if (n == 0) return 0.0;
    double r = std::ceil(alpha * static_cast<double>(n));
    size_t k = r < 1.0 ? 0 : static_cast<size_t>(r) - 1;
    return sorted[std::min(k, n - 1)];
}

// Mean of the tail at or beyond the nearest-rank quantile (expected shortfall).
inline double tail_mean_sorted(const std::vector<double>& sorted, double alpha) {
    const size_t n = sorted.size();
    if (n == 0) return 0.0;
    double r = std::ceil(alpha * static_cast<double>(n));
    size_t k = std::min(n - 1, r < 1.0 ? size_t{0} : static_cast<size_t>(r) - 1);
    double s = 0.0;
    for (size_t i = k; i < n; ++i) s += sorted[i];
    return s / static_cast<double>(n - k);
}

inline double fraction_if(const std::vector<double>& v, double threshold, bool greater) {
    size_t c = 0;
    for (double x : v) c += greater ? (x > threshold) : (x < threshold);
    return v.empty() ? 0.0 : static_cast<double>(c) / static_cast<double>(v.size());
}

// Fixed-width histogram. Values outside [lo, hi] are counted in below/above so
// that below + sum(counts) + above equals the sample size exactly.
struct Histogram {
    double lo = 0.0, hi = 0.0;
    std::vector<size_t> counts;
    size_t below = 0, above = 0;
};

inline Histogram make_histogram(const std::vector<double>& v, double lo, double hi, size_t bins) {
    Histogram h;
    h.lo = lo;
    h.hi = hi;
    h.counts.assign(bins, 0);
    const double w = hi - lo;
    for (double x : v) {
        if (x < lo) {
            ++h.below;
        } else if (x > hi) {
            ++h.above;
        } else {
            size_t i = w > 0.0 ? static_cast<size_t>((x - lo) / w * static_cast<double>(bins)) : 0;
            if (i >= bins) i = bins - 1;
            ++h.counts[i];
        }
    }
    return h;
}

struct VarRow {
    double level = 0, due_var = 0, due_cvar = 0, shortfall_var = 0, shortfall_cvar = 0;
};

struct GridCell {
    double price_pct = 0, se_pct = 0;
};

struct PricingResult {
    size_t paths = 0;
    double mean_pv = 0, se_pv = 0;  // LP-class PV (100% of LP interests)
    double price_pct = 0, discount_pct = 0, ci_lo_pct = 0, ci_hi_pct = 0;
    double p05 = 0, p50 = 0, p95 = 0, prob_below_nav = 0;
    double mean_gross = 0, mean_lp_dist = 0, mean_gp_carry = 0, mean_calls = 0, mean_escrow = 0;
    double mean_due = 0, prob_due = 0, mean_shortfall = 0, prob_shortfall = 0;
    std::vector<VarRow> var_rows;
    Histogram pv_hist;            // PV as % of NAV, range [p01, p99]
    bool has_due_hist = false;    // false when no path owes any clawback
    size_t due_zero = 0;          // paths with no clawback
    Histogram due_hist;           // positive clawback amounts, range (0, max]
    std::vector<std::vector<GridCell>> grid;  // [shift][rate]
    PassResult headline;                      // raw per-path arrays (tests, diagnostics)
};

inline PricingResult price(const Model& m, unsigned threads) {
    PricingResult out;
    out.paths = m.cfg.paths;
    out.headline = run_pass(m, 0.0, threads, true);
    const PassResult& h = out.headline;

    out.mean_pv = h.acc[0].mean;
    out.se_pv = h.acc[0].std_error();
    out.price_pct = 100.0 * out.mean_pv / m.nav_lp;
    out.discount_pct = 100.0 - out.price_pct;
    out.ci_lo_pct = 100.0 * (out.mean_pv - 1.96 * out.se_pv) / m.nav_lp;
    out.ci_hi_pct = 100.0 * (out.mean_pv + 1.96 * out.se_pv) / m.nav_lp;

    std::vector<double> sorted = h.pv;
    std::sort(sorted.begin(), sorted.end());
    out.p05 = 100.0 * quantile_sorted(sorted, 0.05) / m.nav_lp;
    out.p50 = 100.0 * quantile_sorted(sorted, 0.50) / m.nav_lp;
    out.p95 = 100.0 * quantile_sorted(sorted, 0.95) / m.nav_lp;
    out.prob_below_nav = fraction_if(h.pv, m.nav_lp, false);

    {
        std::vector<double> pct(h.pv.size());
        for (size_t i = 0; i < pct.size(); ++i) pct[i] = 100.0 * h.pv[i] / m.nav_lp;
        double lo = 100.0 * quantile_sorted(sorted, 0.01) / m.nav_lp;
        double hi = 100.0 * quantile_sorted(sorted, 0.99) / m.nav_lp;
        if (!(hi > lo)) hi = lo + 1.0;
        out.pv_hist = make_histogram(pct, lo, hi, 40);
    }

    out.mean_gross = seq_mean(h.gross);
    out.mean_lp_dist = seq_mean(h.lp_dist);
    out.mean_gp_carry = seq_mean(h.gp_carry);
    out.mean_calls = seq_mean(h.calls);
    out.mean_escrow = seq_mean(h.escrow);
    out.mean_due = seq_mean(h.due);
    out.prob_due = fraction_if(h.due, 0.0, true);
    out.mean_shortfall = seq_mean(h.shortfall);
    out.prob_shortfall = fraction_if(h.shortfall, 0.0, true);

    std::vector<double> due = h.due, sf = h.shortfall;
    std::sort(due.begin(), due.end());
    std::sort(sf.begin(), sf.end());
    if (!due.empty() && due.back() > 0.0) {
        std::vector<double> positive;
        for (double x : due)
            if (x > 0.0) positive.push_back(x);
        out.has_due_hist = true;
        out.due_zero = due.size() - positive.size();
        out.due_hist = make_histogram(positive, 0.0, due.back(), 20);
    }
    for (double lvl : m.cfg.var_levels) {
        VarRow r;
        r.level = lvl;
        r.due_var = quantile_sorted(due, lvl);
        r.due_cvar = tail_mean_sorted(due, lvl);
        r.shortfall_var = quantile_sorted(sf, lvl);
        r.shortfall_cvar = tail_mean_sorted(sf, lvl);
        out.var_rows.push_back(r);
    }

    // sensitivity grid: common random numbers across cells (same seed, same units)
    for (double shift : m.cfg.sens_shifts) {
        PassResult tmp;
        const PassResult* pr = &h;
        if (shift != 0.0) {
            tmp = run_pass(m, shift, threads, false);
            pr = &tmp;
        }
        std::vector<GridCell> row;
        for (size_t j = 0; j < m.cfg.sens_rates.size(); ++j) {
            GridCell c;
            c.price_pct = 100.0 * pr->acc[1 + j].mean / m.nav_lp;
            c.se_pct = 100.0 * pr->acc[1 + j].std_error() / m.nav_lp;
            row.push_back(c);
        }
        out.grid.push_back(std::move(row));
    }
    return out;
}

// ---------------------------------------------------------------------- report

inline Json fnum(double v, int decimals = 6) {
    if (!std::isfinite(v)) return Json::null();
    char buf[64];
    std::snprintf(buf, sizeof buf, "%.*f", decimals, v == 0.0 ? 0.0 : v);  // normalise -0
    return Json::raw(buf);
}

inline Json hist_json(const Histogram& h, int decimals) {
    std::vector<Json> counts;
    for (size_t c : h.counts) counts.push_back(Json::raw(std::to_string(c)));
    return Json::obj({{"lo", fnum(h.lo, decimals)},
                      {"hi", fnum(h.hi, decimals)},
                      {"bins", Json::raw(std::to_string(h.counts.size()))},
                      {"counts", Json::arr(std::move(counts))},
                      {"below", Json::raw(std::to_string(h.below))},
                      {"above", Json::raw(std::to_string(h.above))}});
}

inline Json report_json(const Model& m, const PricingResult& r) {
    const Config& c = m.cfg;
    const double stake = c.stake;
    std::vector<std::pair<std::string, Json>> top;
    top.emplace_back("schema", Json::str("shadownav.pricing/1"));
    top.emplace_back("plan", Json::obj({{"name", Json::str(m.plan.name)},
                                        {"structure", Json::str(m.plan.american ? "American" : "European")}}));
    top.emplace_back("inputs", Json::obj({{"paths", Json::raw(std::to_string(r.paths))},
                                          {"seed", Json::raw(std::to_string(c.seed))},
                                          {"antithetic", Json::boolean_of(c.antithetic)},
                                          {"as_of", Json::str(format_date(c.as_of))},
                                          {"discount_rate_pct", fnum(100.0 * c.discount_rate, 4)},
                                          {"stake_pct", fnum(100.0 * stake, 4)},
                                          {"assets", Json::raw(std::to_string(m.k))}}));
    top.emplace_back("nav", Json::obj({{"lp_nav", fnum(m.nav_lp)},
                                       {"gross_marks", fnum(m.gross_marks)},
                                       {"unrealised_gp_carry", fnum(m.unrealised_carry)},
                                       {"source", Json::str(c.nav_override ? "override" : "waterfall_deemed_liquidation")}}));
    top.emplace_back(
        "price",
        Json::obj({{"expected_pv_lp_class", fnum(r.mean_pv)},
                   {"expected_pv_stake", fnum(stake * r.mean_pv)},
                   {"lp_nav_stake", fnum(stake * m.nav_lp)},
                   {"std_error_lp_class", fnum(r.se_pv)},
                   {"price_pct_nav", fnum(r.price_pct, 4)},
                   {"discount_pct", fnum(r.discount_pct, 4)},
                   {"ci95_pct_nav", Json::arr({fnum(r.ci_lo_pct, 4), fnum(r.ci_hi_pct, 4)})},
                   {"pv_pct_nav_percentiles",
                    Json::obj({{"p05", fnum(r.p05, 4)}, {"p50", fnum(r.p50, 4)}, {"p95", fnum(r.p95, 4)}})},
                   {"prob_pv_below_nav", fnum(r.prob_below_nav, 6)},
                   {"pv_pct_nav_histogram", hist_json(r.pv_hist, 4)}}));
    top.emplace_back("cash", Json::obj({{"expected_gross_exit_proceeds", fnum(r.mean_gross)},
                                        {"expected_lp_distributions", fnum(r.mean_lp_dist)},
                                        {"expected_future_calls", fnum(r.mean_calls)},
                                        {"expected_gp_carry_future", fnum(r.mean_gp_carry)},
                                        {"expected_escrow_held", fnum(r.mean_escrow)}}));
    std::vector<Json> vars;
    for (const auto& v : r.var_rows)
        vars.push_back(Json::obj({{"level", fnum(v.level, 4)},
                                  {"clawback_var", fnum(v.due_var)},
                                  {"clawback_cvar", fnum(v.due_cvar)},
                                  {"shortfall_var", fnum(v.shortfall_var)},
                                  {"shortfall_cvar", fnum(v.shortfall_cvar)}}));
    top.emplace_back("clawback", Json::obj({{"expected_due", fnum(r.mean_due)},
                                            {"prob_due", fnum(r.prob_due, 6)},
                                            {"expected_shortfall", fnum(r.mean_shortfall)},
                                            {"prob_shortfall", fnum(r.prob_shortfall, 6)},
                                            {"due_histogram",
                                             r.has_due_hist
                                                 ? Json::obj({{"zero_count", Json::raw(std::to_string(r.due_zero))},
                                                              {"positive", hist_json(r.due_hist, 6)}})
                                                 : Json::null()},
                                            {"var", Json::arr(std::move(vars))}}));
    if (!r.grid.empty()) {
        std::vector<Json> rates, shifts, price_rows, se_rows;
        for (double x : c.sens_rates) rates.push_back(fnum(100.0 * x, 4));
        for (double x : c.sens_shifts) shifts.push_back(fnum(x, 4));
        for (const auto& row : r.grid) {
            std::vector<Json> p, s;
            for (const auto& cell : row) {
                p.push_back(fnum(cell.price_pct, 4));
                s.push_back(fnum(cell.se_pct, 4));
            }
            price_rows.push_back(Json::arr(std::move(p)));
            se_rows.push_back(Json::arr(std::move(s)));
        }
        top.emplace_back("sensitivity",
                         Json::obj({{"discount_rates_pct", Json::arr(std::move(rates))},
                                    {"multiple_shifts_turns", Json::arr(std::move(shifts))},
                                    {"price_pct_nav", Json::arr(std::move(price_rows))},
                                    {"std_error_pct", Json::arr(std::move(se_rows))}}));
    }
    return Json::obj(std::move(top));
}

}  // namespace sn
