// waterfall.hpp - floating-point mirror of the Rust engine's waterfall.
//
// The Rust engine is the system of record (exact i128 ledgers). This kernel is
// the *estimator's* copy, run hundreds of thousands of times per pricing, and
// is validated against the Rust engine's exact output by `make xcheck`.
// Identical conventions: ACT/365 pref accrual, compounding on ledger
// anniversaries, catch-up closed form, escrow holdback on gross carry.
#pragma once
#include <algorithm>
#include <cstdint>
#include <stdexcept>

#include "date.hpp"
#include "plan.hpp"

namespace sn {

struct Ledger {
    bool started = false;
    int64_t inception = 0;
    int64_t last = 0;
    double unreturned = 0.0;
    double pref_cap = 0.0;
    double pref_acc = 0.0;
    double paid_in = 0.0;
    double lp_profit = 0.0;
    double gp_carry = 0.0;
    double escrow = 0.0;
    double lp_distributed = 0.0;
};

struct Alloc {
    double roc = 0, pref = 0, cu_lp = 0, cu_gp = 0, sp_lp = 0, sp_gp = 0, escrow = 0;
    double lp_total() const { return roc + pref + cu_lp + sp_lp; }
    double gp_gross() const { return cu_gp + sp_gp; }
};

inline void accrue_to(Ledger& l, const Plan& p, int64_t date) {
    if (!l.started) throw std::runtime_error("ledger used before the first capital call");
    if (date < l.last) throw std::runtime_error("event precedes ledger date");
    if (p.has_pref) {
        int64_t cursor = l.last;
        while (cursor < date) {
            int64_t anniv = 0;
            for (int64_t k = 1;; ++k) {
                anniv = add_years(l.inception, k);
                if (anniv > cursor) break;
            }
            const int64_t end = anniv < date ? anniv : date;
            const double base = p.pref_compounded ? l.unreturned + l.pref_cap : l.unreturned;
            l.pref_acc += base * p.pref_rate * static_cast<double>(end - cursor) / 365.0;
            cursor = end;
            if (end == anniv && p.pref_compounded) {
                l.pref_cap += l.pref_acc;
                l.pref_acc = 0.0;
            }
        }
    }
    l.last = date;
}

inline void contribute(Ledger& l, const Plan& p, int64_t date, double amount) {
    if (!(amount > 0.0)) throw std::runtime_error("capital call must be positive");
    if (!l.started) {
        l.started = true;
        l.inception = l.last = date;
    } else {
        accrue_to(l, p, date);
    }
    l.unreturned += amount;
    l.paid_in += amount;
}

inline Alloc distribute(Ledger& l, const Plan& p, int64_t date, double amount) {
    if (amount < 0.0) throw std::runtime_error("distribution must not be negative");
    accrue_to(l, p, date);
    Alloc a;
    double rem = amount;

    // return of capital
    a.roc = std::min(rem, l.unreturned);
    l.unreturned -= a.roc;
    rem -= a.roc;

    // preferred return
    if (p.has_pref) {
        const double owed = l.pref_cap + l.pref_acc;
        a.pref = std::min(rem, owed);
        const double from_cap = std::min(a.pref, l.pref_cap);
        l.pref_cap -= from_cap;
        l.pref_acc -= a.pref - from_cap;
        l.lp_profit += a.pref;
        rem -= a.pref;
    }

    // GP catch-up: X = (t*L - (1-t)*G) / (g - t)
    if (p.has_catchup && rem > 0.0 && p.cu_gp_share > p.cu_target) {
        const double num = p.cu_target * l.lp_profit - (1.0 - p.cu_target) * l.gp_carry;
        if (num > 0.0) {
            const double need = num / (p.cu_gp_share - p.cu_target);
            const double x = std::min(rem, need);
            a.cu_gp = x * p.cu_gp_share;
            a.cu_lp = x - a.cu_gp;
            l.gp_carry += a.cu_gp;
            l.lp_profit += a.cu_lp;
            rem -= x;
        }
    }

    // final split
    a.sp_gp = rem * p.split_gp;
    a.sp_lp = rem - a.sp_gp;
    l.gp_carry += a.sp_gp;
    l.lp_profit += a.sp_lp;

    if (p.has_clawback) {
        a.escrow = a.gp_gross() * p.holdback;
        l.escrow += a.escrow;
    }
    l.lp_distributed += a.lp_total();
    return a;
}

}  // namespace sn
