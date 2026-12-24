// plan.hpp - loader for the OCaml-compiled `shadownav.execution-plan/1` JSON.
// Mirrors the Rust engine's validation so both consumers reject the same plans.
#pragma once
#include <cstdint>
#include <stdexcept>
#include <string>

#include "json.hpp"

namespace sn {

struct Plan {
    std::string name;
    bool american = false;
    bool has_pref = false;
    double pref_rate = 0.0;
    bool pref_compounded = true;
    bool has_catchup = false;
    double cu_gp_share = 0.0;
    double cu_target = 0.0;
    double split_lp = 0.0;
    double split_gp = 0.0;
    bool has_clawback = false;
    double holdback = 0.0;
};

inline Plan load_plan(const Json& j) {
    constexpr long long kScale = 1000000;
    auto bad = [](const std::string& m) { return std::runtime_error("invalid execution plan: " + m); };
    if (j.at("schema").as_string() != "shadownav.execution-plan/1") throw bad("unsupported schema");
    if (j.at("scale").as_int() != kScale) throw bad("unsupported scale");
    const Json& f = j.at("fund");
    Plan p;
    p.name = f.at("name").as_string();
    const std::string& st = f.at("structure").as_string();
    if (st == "American") p.american = true;
    else if (st != "European") throw bad("unknown structure '" + st + "'");

    long long pref_ppm = 0, cu_g = 0, cu_t = 0, lp = 0, gp = 0, hold = 0;
    int prev_rank = -1;
    bool first = true, has_split = false;
    for (const Json& t : f.at("waterfall").as_array()) {
        const std::string& op = t.at("op").as_string();
        int rank;
        if (op == "ReturnOfCapital") {
            rank = 0;
            if (!first) throw bad("ReturnOfCapital must be first");
        } else if (op == "PreferredReturn") {
            rank = 1;
            p.has_pref = true;
            pref_ppm = t.at("rate").as_int();
            const std::string& c = t.at("compounding").as_string();
            if (c == "Compounded") p.pref_compounded = true;
            else if (c == "Simple") p.pref_compounded = false;
            else throw bad("unknown compounding");
        } else if (op == "GPCatchUp") {
            rank = 2;
            p.has_catchup = true;
            cu_g = t.at("gp_share").as_int();
            cu_t = t.at("target_carry").as_int();
        } else if (op == "CarriedInterestSplit") {
            rank = 3;
            has_split = true;
            lp = t.at("lp").as_int();
            gp = t.at("gp").as_int();
        } else if (op == "ClawbackEscrow") {
            rank = 4;
            p.has_clawback = true;
            hold = t.at("holdback").as_int();
        } else {
            throw bad("unknown waterfall op '" + op + "'");
        }
        if (rank <= prev_rank) throw bad("tiers must be strictly ordered");
        prev_rank = rank;
        first = false;
    }
    if (first || prev_rank < 0) throw bad("empty waterfall");
    if (!has_split) throw bad("missing CarriedInterestSplit");
    if (lp <= 0 || gp <= 0 || lp + gp != kScale) throw bad("split must be positive and sum to 100%");
    if (p.has_catchup) {
        if (!p.has_pref) throw bad("GPCatchUp requires PreferredReturn");
        if (cu_t != gp) throw bad("catch-up target must equal split GP share");
        if (cu_g < cu_t || cu_g > kScale || cu_t <= 0) throw bad("catch-up share out of range");
    }
    if (p.has_pref && pref_ppm <= 0) throw bad("preferred return must be positive");
    if (p.has_clawback && (hold <= 0 || hold > kScale)) throw bad("clawback holdback out of range");
    if (p.american && !p.has_clawback) throw bad("American structure requires ClawbackEscrow");

    const double s = static_cast<double>(kScale);
    p.pref_rate = static_cast<double>(pref_ppm) / s;
    p.cu_gp_share = static_cast<double>(cu_g) / s;
    p.cu_target = static_cast<double>(cu_t) / s;
    p.split_lp = static_cast<double>(lp) / s;
    p.split_gp = static_cast<double>(gp) / s;
    p.holdback = static_cast<double>(hold) / s;
    return p;
}

}  // namespace sn
