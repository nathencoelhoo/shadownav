// model.hpp - pricing scenario, stochastic model and per-path evaluation.
//
// Per asset i, at exit time T (ACT/365 years from the as-of date):
//   ln EBITDA_T = ln E0 + (mu - sigma_e^2/2) T + sigma_e sqrt(T) X_i           (GBM)
//   ln Multiple_T ~ Ornstein-Uhlenbeck in log space around a long-run level:
//       mean = ln m_lr + (ln m0 - ln m_lr) e^{-kT},
//       var  = sigma_m^2 (1 - e^{-2kT}) / (2k)   (= sigma_m^2 T as k -> 0)
//   Equity = max(0, EBITDA_T * Multiple_T - NetDebt_exit) * ownership
// The 2K shocks (K EBITDA, K multiple) are jointly standard normal with the
// configured correlation matrix, built by Cholesky from independent
// counter-based normals. Proceeds run through the real LPA waterfall.
#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <map>
#include <stdexcept>
#include <string>
#include <vector>

#include "date.hpp"
#include "json.hpp"
#include "linalg.hpp"
#include "plan.hpp"
#include "rng.hpp"
#include "waterfall.hpp"

namespace sn {

struct FlowIn {
    int64_t date = 0;
    bool contribution = true;
    double amount = 0.0;
    std::string deal;
};

struct CallIn {
    int64_t date = 0;
    double amount = 0.0;
    std::string deal;
};

struct AssetIn {
    std::string name;
    std::string deal;
    double ebitda0 = 0, growth = 0, ebitda_vol = 0;
    double mult0 = 0, mult_long_run = 0, mult_vol = 0, kappa = 0;
    double net_debt0 = 0, net_debt_exit = 0, ownership = 1.0;
    int64_t exit_date = 0;
};

struct Config {
    uint64_t seed = 1;
    size_t paths = 500000;
    bool antithetic = true;
    int64_t as_of = 0;
    double discount_rate = 0.15;
    double stake = 1.0;
    double rho_e = 0, rho_m = 0, rho_cross = 0, rho_cross_same = 0;
    std::vector<AssetIn> assets;
    std::vector<CallIn> calls;
    std::vector<FlowIn> history;
    std::vector<double> sens_rates;   // decimals, e.g. 0.12
    std::vector<double> sens_shifts;  // turns of exit multiple
    std::vector<double> var_levels{0.95, 0.99};
    bool nav_override = false;
    double nav_value = 0.0;
};

namespace detail {
inline double num(const Json& j, const char* k) { return j.at(k).as_number(); }
inline double num_or(const Json& j, const char* k, double d) { return j.has(k) ? j.at(k).as_number() : d; }
inline double pct(const Json& j, const char* k) { return num(j, k) / 100.0; }
inline std::string str_or(const Json& j, const char* k, const std::string& d) {
    return j.has(k) ? j.at(k).as_string() : d;
}
}  // namespace detail

inline Config load_config(const Json& sc) {
    using namespace detail;
    Config c;
    const Json& pr = sc.at("pricing");

    if (pr.has("seed")) c.seed = static_cast<uint64_t>(pr.at("seed").as_int());
    if (pr.has("paths")) {
        long long p = pr.at("paths").as_int();
        if (p < 2 || p > 100000000) throw std::runtime_error("paths must be in 2..100000000");
        c.paths = static_cast<size_t>(p);
    }
    if (pr.has("antithetic")) c.antithetic = pr.at("antithetic").as_bool();
    if (c.antithetic && (c.paths % 2 == 1)) ++c.paths;

    int64_t last_hist = INT64_MIN;
    if (sc.has("fund")) {
        const Json& f = sc.at("fund");
        if (f.has("flows")) {
            for (const Json& x : f.at("flows").as_array()) {
                FlowIn fl;
                const std::string& kind = x.at("kind").as_string();
                if (kind == "contribution") fl.contribution = true;
                else if (kind == "distribution") fl.contribution = false;
                else throw std::runtime_error("unknown flow kind '" + kind + "'");
                fl.date = parse_date(x.at("date").as_string());
                fl.amount = num(x, "amount");
                fl.deal = str_or(x, "deal", "");
                if (!(fl.amount >= 0.0)) throw std::runtime_error("flow amounts must not be negative");
                last_hist = std::max(last_hist, fl.date);
                c.history.push_back(fl);
            }
        }
    }

    if (pr.has("as_of")) c.as_of = parse_date(pr.at("as_of").as_string());
    else if (sc.has("fund") && sc.at("fund").has("as_of")) c.as_of = parse_date(sc.at("fund").at("as_of").as_string());
    else if (last_hist != INT64_MIN) c.as_of = last_hist;
    else throw std::runtime_error("pricing needs an as_of date or fund history");
    if (last_hist != INT64_MIN && last_hist > c.as_of)
        throw std::runtime_error("a fund flow is dated after as_of; express future capital calls in pricing.future_calls");

    c.discount_rate = pct(pr, "discount_rate_pct");
    if (!(c.discount_rate > -0.99)) throw std::runtime_error("discount rate must exceed -99%");
    if (pr.has("stake_pct")) c.stake = pct(pr, "stake_pct");
    if (!(c.stake > 0.0 && c.stake <= 1.0)) throw std::runtime_error("stake_pct must be in (0, 100]");

    if (pr.has("correlation")) {
        const Json& r = pr.at("correlation");
        c.rho_e = num_or(r, "ebitda", 0.0);
        c.rho_m = num_or(r, "multiple", 0.0);
        c.rho_cross = num_or(r, "cross", 0.0);
        c.rho_cross_same = num_or(r, "cross_same", 0.0);
    }

    for (const Json& a : pr.at("assets").as_array()) {
        AssetIn s;
        s.name = a.at("name").as_string();
        s.deal = str_or(a, "deal", s.name);
        s.ebitda0 = num(a, "ebitda0");
        s.growth = num_or(a, "ebitda_growth_pct", 0.0) / 100.0;
        s.ebitda_vol = num_or(a, "ebitda_vol_pct", 0.0) / 100.0;
        s.mult0 = num(a, "multiple0");
        s.mult_long_run = num_or(a, "multiple_long_run", s.mult0);
        s.mult_vol = num_or(a, "multiple_vol_pct", 0.0) / 100.0;
        s.kappa = num_or(a, "multiple_mean_reversion", 0.5);
        s.net_debt0 = num_or(a, "net_debt0", 0.0);
        s.net_debt_exit = num_or(a, "net_debt_exit", s.net_debt0);
        s.ownership = num_or(a, "ownership_pct", 100.0) / 100.0;
        s.exit_date = parse_date(a.at("exit_date").as_string());
        if (!(s.ebitda0 > 0.0) || !(s.mult0 > 0.0) || !(s.mult_long_run > 0.0))
            throw std::runtime_error("asset '" + s.name + "': ebitda0 and multiples must be positive");
        if (s.ebitda_vol < 0.0 || s.mult_vol < 0.0 || s.kappa < 0.0)
            throw std::runtime_error("asset '" + s.name + "': volatilities and mean reversion must not be negative");
        if (!(s.ownership > 0.0 && s.ownership <= 1.0))
            throw std::runtime_error("asset '" + s.name + "': ownership_pct must be in (0, 100]");
        if (s.net_debt0 < 0.0 || s.net_debt_exit < 0.0)
            throw std::runtime_error("asset '" + s.name + "': net debt must not be negative");
        if (s.exit_date < c.as_of) throw std::runtime_error("asset '" + s.name + "' exits before as_of");
        c.assets.push_back(s);
    }
    if (c.assets.empty()) throw std::runtime_error("pricing.assets is empty");

    if (pr.has("future_calls")) {
        for (const Json& x : pr.at("future_calls").as_array()) {
            CallIn k;
            k.date = parse_date(x.at("date").as_string());
            k.amount = num(x, "amount");
            k.deal = str_or(x, "deal", "");
            if (!(k.amount > 0.0)) throw std::runtime_error("future call amounts must be positive");
            if (k.date < c.as_of) throw std::runtime_error("a future call is dated before as_of");
            c.calls.push_back(k);
        }
    }

    if (pr.has("sensitivity")) {
        const Json& s = pr.at("sensitivity");
        if (s.has("discount_rates_pct"))
            for (const Json& r : s.at("discount_rates_pct").as_array()) c.sens_rates.push_back(r.as_number() / 100.0);
        if (s.has("multiple_shifts"))
            for (const Json& r : s.at("multiple_shifts").as_array()) c.sens_shifts.push_back(r.as_number());
        if (c.sens_rates.empty() && !c.sens_shifts.empty()) c.sens_rates.push_back(c.discount_rate);
        if (c.sens_shifts.empty() && !c.sens_rates.empty()) c.sens_shifts.push_back(0.0);
        for (double r : c.sens_rates)
            if (!(r > -0.99)) throw std::runtime_error("sensitivity discount rates must exceed -99%");
    }
    if (pr.has("var_levels")) {
        c.var_levels.clear();
        for (const Json& v : pr.at("var_levels").as_array()) {
            double l = v.as_number();
            if (!(l > 0.0 && l < 1.0)) throw std::runtime_error("var_levels must be in (0, 1)");
            c.var_levels.push_back(l);
        }
    }
    if (pr.has("reported_lp_nav")) {
        c.nav_override = true;
        c.nav_value = num(pr, "reported_lp_nav");
    }
    return c;
}

struct Event {
    int64_t date = 0;
    bool is_call = false;
    double amount = 0.0;
    int asset = -1;
    int ledger = 0;  // deal ledger index (American); 0 = pooled
};

struct Model {
    Config cfg;
    Plan plan;
    std::vector<Ledger> base;           // after replaying history; [0] is the pooled ledger
    std::vector<std::string> deals;     // ledger index -> deal name ("" for pooled)
    std::vector<Event> events;          // future events, chronological (calls before exits on a tie)
    std::vector<double> rates;          // [0] = headline, then sensitivity rates
    std::vector<double> df;             // events x rates discount factors
    std::vector<double> chol;           // (2K x 2K) lower Cholesky factor
    size_t k = 0;                       // number of assets
    double nav_lp = 0.0;                // LP-class NAV at as_of (net of unrealised carry)
    double gross_marks = 0.0;
    double unrealised_carry = 0.0;
};

inline Model build_model(const Config& cfg, const Plan& plan) {
    Model m;
    m.cfg = cfg;
    m.plan = plan;
    m.k = cfg.assets.size();

    // ledger indices
    m.deals.push_back("");
    std::map<std::string, int> idx;
    if (plan.american) {
        auto need = [&](const std::string& d, const char* what) {
            if (d.empty()) throw std::runtime_error(std::string("American carry requires a deal id on every ") + what);
            if (!idx.count(d)) idx[d] = 0;
        };
        for (const auto& f : cfg.history) need(f.deal, "fund flow");
        for (const auto& c : cfg.calls) need(c.deal, "future call");
        for (const auto& a : cfg.assets) need(a.deal, "asset");
        int n = 1;
        for (auto& kv : idx) {
            kv.second = n++;
            m.deals.push_back(kv.first);
        }
    }
    m.base.assign(m.deals.size(), Ledger{});
    auto li = [&](const std::string& d) { return plan.american ? idx.at(d) : 0; };

    // replay history
    std::vector<FlowIn> hist = cfg.history;
    std::stable_sort(hist.begin(), hist.end(), [](const FlowIn& a, const FlowIn& b) {
        if (a.date != b.date) return a.date < b.date;
        return a.contribution && !b.contribution;
    });
    for (const auto& f : hist) {
        if (f.contribution) {
            contribute(m.base[0], plan, f.date, f.amount);
            if (plan.american) contribute(m.base[static_cast<size_t>(li(f.deal))], plan, f.date, f.amount);
        } else {
            if (!m.base[0].started) throw std::runtime_error("history: distribution before any capital call");
            distribute(m.base[0], plan, f.date, f.amount);
            if (plan.american) {
                Ledger& dl = m.base[static_cast<size_t>(li(f.deal))];
                if (!dl.started) throw std::runtime_error("history: distribution for deal '" + f.deal + "' before its capital call");
                distribute(dl, plan, f.date, f.amount);
            }
        }
    }

    // future events
    for (const auto& c : cfg.calls) {
        Event e;
        e.date = c.date;
        e.is_call = true;
        e.amount = c.amount;
        e.ledger = li(c.deal);
        m.events.push_back(e);
    }
    for (size_t i = 0; i < cfg.assets.size(); ++i) {
        Event e;
        e.date = cfg.assets[i].exit_date;
        e.asset = static_cast<int>(i);
        e.ledger = li(cfg.assets[i].deal);
        m.events.push_back(e);
    }
    std::stable_sort(m.events.begin(), m.events.end(), [](const Event& a, const Event& b) {
        if (a.date != b.date) return a.date < b.date;
        return a.is_call && !b.is_call;
    });
    {
        std::vector<bool> started(m.base.size());
        for (size_t i = 0; i < m.base.size(); ++i) started[i] = m.base[i].started;
        for (const auto& e : m.events) {
            if (e.is_call) {
                started[0] = true;
                started[static_cast<size_t>(e.ledger)] = true;
            } else if (!started[static_cast<size_t>(e.ledger)]) {
                throw std::runtime_error("asset '" + cfg.assets[static_cast<size_t>(e.asset)].name +
                                         "' exits before any capital has been called for it");
            }
        }
    }

    // discounting
    m.rates.push_back(cfg.discount_rate);
    for (double r : cfg.sens_rates) m.rates.push_back(r);
    m.df.resize(m.events.size() * m.rates.size());
    for (size_t e = 0; e < m.events.size(); ++e) {
        const double t = static_cast<double>(m.events[e].date - cfg.as_of) / 365.0;
        for (size_t r = 0; r < m.rates.size(); ++r) m.df[e * m.rates.size() + r] = std::exp(-t * std::log1p(m.rates[r]));
    }

    // correlation -> Cholesky. Variable order: K EBITDA shocks, then K multiple shocks.
    const size_t K = m.k, n = 2 * K;
    std::vector<double> a(n * n, 0.0);
    for (size_t i = 0; i < K; ++i)
        for (size_t j = 0; j < K; ++j) {
            a[i * n + j] = (i == j) ? 1.0 : cfg.rho_e;
            a[(K + i) * n + (K + j)] = (i == j) ? 1.0 : cfg.rho_m;
            const double x = (i == j) ? cfg.rho_cross_same : cfg.rho_cross;
            a[i * n + (K + j)] = x;
            a[(K + j) * n + i] = x;
        }
    m.chol = cholesky(a, n);

    // reported NAV: deemed liquidation of the marks through the waterfall
    std::map<int, Ledger> tmp;
    double marks = 0.0, lp = 0.0, gp = 0.0;
    double pooled_total = 0.0;
    for (const auto& s : cfg.assets) {
        const double mark = s.ownership * std::max(0.0, s.ebitda0 * s.mult0 - s.net_debt0);
        marks += mark;
        if (plan.american) {
            const int l = li(s.deal);
            auto it = tmp.find(l);
            if (it == tmp.end()) it = tmp.emplace(l, m.base[static_cast<size_t>(l)]).first;
            if (!it->second.started) throw std::runtime_error("asset '" + s.name + "' has no capital called for its deal");
            const Alloc al = distribute(it->second, plan, cfg.as_of, mark);
            lp += al.lp_total();
            gp += al.gp_gross();
        } else {
            pooled_total += mark;
        }
    }
    if (!plan.american) {
        Ledger t = m.base[0];
        if (!t.started) throw std::runtime_error("no capital has been called yet");
        const Alloc al = distribute(t, plan, cfg.as_of, pooled_total);
        lp = al.lp_total();
        gp = al.gp_gross();
    }
    m.gross_marks = marks;
    m.unrealised_carry = gp;
    m.nav_lp = cfg.nav_override ? cfg.nav_value : lp;
    if (!(m.nav_lp > 0.0)) throw std::runtime_error("reported LP NAV is not positive; nothing to price against");
    return m;
}

// ---------------------------------------------------------------- simulation

struct AssetDraw {
    double ln_e_mean, ln_e_sd, ln_m_mean, ln_m_sd;
};

// Distribution parameters per asset for a given exit-multiple shift (in turns,
// applied to the median exit multiple).
inline std::vector<AssetDraw> prepare(const Model& m, double shift) {
    std::vector<AssetDraw> out;
    out.reserve(m.k);
    for (const auto& a : m.cfg.assets) {
        const double T = static_cast<double>(a.exit_date - m.cfg.as_of) / 365.0;
        AssetDraw d;
        d.ln_e_mean = std::log(a.ebitda0) + (a.growth - 0.5 * a.ebitda_vol * a.ebitda_vol) * T;
        d.ln_e_sd = a.ebitda_vol * std::sqrt(T);
        const double e = std::exp(-a.kappa * T);
        const double lr = std::log(a.mult_long_run);
        double mean = lr + (std::log(a.mult0) - lr) * e;
        const double var = a.kappa > 1e-9 ? a.mult_vol * a.mult_vol * (1.0 - e * e) / (2.0 * a.kappa)
                                          : a.mult_vol * a.mult_vol * T;
        if (shift != 0.0) {
            const double median = std::exp(mean) + shift;
            if (!(median > 0.0)) throw std::runtime_error("multiple shift makes the median exit multiple non-positive");
            mean = std::log(median);
        }
        d.ln_m_mean = mean;
        d.ln_m_sd = std::sqrt(var);
        out.push_back(d);
    }
    return out;
}

struct PathOut {
    double gross = 0;        // exit proceeds to the fund
    double lp_dist = 0;      // LP distributions from future events
    double gp_carry = 0;     // gross GP carry from future events
    double calls = 0;        // future capital calls paid
    double due = 0;          // clawback owed at settlement
    double from_escrow = 0;  // clawback covered by escrow
    double shortfall = 0;    // clawback the escrow cannot cover
    double escrow = 0;       // escrow balance at settlement
};

struct Scratch {
    std::vector<Ledger> led;
    std::vector<double> cf, z, x, proceeds;
};

// Evaluate one path. `pv_out` receives the LP-class PV for every rate in m.rates.
inline void eval_path(const Model& m, const std::vector<AssetDraw>& d, uint64_t unit, double sign, Scratch& s,
                      double* pv_out, PathOut& out) {
    const size_t K = m.k, n = 2 * K;
    s.z.resize(n);
    s.x.resize(n);
    s.proceeds.resize(K);
    for (size_t j = 0; j < n; ++j) s.z[j] = sign * std_normal(m.cfg.seed, unit, j);
    for (size_t i = 0; i < n; ++i) {
        double acc = 0.0;
        for (size_t j = 0; j <= i; ++j) acc += m.chol[i * n + j] * s.z[j];
        s.x[i] = acc;
    }
    for (size_t i = 0; i < K; ++i) {
        const AssetIn& a = m.cfg.assets[i];
        const double ln_e = d[i].ln_e_mean + d[i].ln_e_sd * s.x[i];
        const double ln_m = d[i].ln_m_mean + d[i].ln_m_sd * s.x[K + i];
        const double ev = std::exp(ln_e + ln_m);
        s.proceeds[i] = a.ownership * std::max(0.0, ev - a.net_debt_exit);
    }

    s.led = m.base;  // reuses capacity after the first path
    s.cf.assign(m.events.size(), 0.0);
    out = PathOut{};
    const Plan& p = m.plan;
    for (size_t e = 0; e < m.events.size(); ++e) {
        const Event& ev = m.events[e];
        if (ev.is_call) {
            contribute(s.led[0], p, ev.date, ev.amount);
            if (p.american) contribute(s.led[static_cast<size_t>(ev.ledger)], p, ev.date, ev.amount);
            s.cf[e] = -ev.amount;
            out.calls += ev.amount;
        } else {
            const double proceeds = s.proceeds[static_cast<size_t>(ev.asset)];
            out.gross += proceeds;
            if (proceeds > 0.0) {
                Alloc a;
                if (p.american) {
                    a = distribute(s.led[static_cast<size_t>(ev.ledger)], p, ev.date, proceeds);
                    distribute(s.led[0], p, ev.date, proceeds);  // pooled replay -> whole-fund entitlement
                } else {
                    a = distribute(s.led[0], p, ev.date, proceeds);
                }
                s.cf[e] = a.lp_total();
                out.lp_dist += a.lp_total();
                out.gp_carry += a.gp_gross();
            }
        }
    }

    // clawback settlement at the last event
    double paid, entitled, escrow;
    if (p.american) {
        paid = 0.0;
        escrow = 0.0;
        for (size_t i = 1; i < s.led.size(); ++i) {
            paid += s.led[i].gp_carry;
            escrow += s.led[i].escrow;
        }
        entitled = s.led[0].gp_carry;
    } else {
        paid = entitled = s.led[0].gp_carry;
        escrow = s.led[0].escrow;
    }
    double due = paid - entitled;
    if (due < 1e-9) due = 0.0;
    out.due = due;
    out.escrow = escrow;
    out.from_escrow = std::min(due, escrow);
    out.shortfall = due - out.from_escrow;
    if (out.from_escrow > 0.0 && !m.events.empty()) s.cf[m.events.size() - 1] += out.from_escrow;

    const size_t R = m.rates.size();
    for (size_t r = 0; r < R; ++r) {
        double pv = 0.0;
        for (size_t e = 0; e < m.events.size(); ++e) pv += s.cf[e] * m.df[e * R + r];
        pv_out[r] = pv;
    }
}

}  // namespace sn
