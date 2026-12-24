// shadownav-pricer: secondary NAV Monte Carlo pricer.
//   shadownav-pricer price --plan <plan.json> --scenario <scenario.json>
//                          [--paths N] [--seed N] [--threads N] [--out report.json]
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <iostream>
#include <sstream>
#include <thread>

#include "shadownav/pricer.hpp"

namespace {

constexpr const char* kUsage =
    "usage: shadownav-pricer price --plan <plan.json> --scenario <scenario.json>\n"
    "                              [--paths N] [--seed N] [--threads N] [--out <report.json>]";

std::string read_file(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    if (!in) throw std::runtime_error("cannot read " + path);
    std::ostringstream ss;
    ss << in.rdbuf();
    return ss.str();
}

unsigned long long parse_u64(const std::string& flag, const std::string& v) {
    if (v.empty() || v.find_first_not_of("0123456789") != std::string::npos)
        throw std::runtime_error(flag + " expects a non-negative integer");
    return std::strtoull(v.c_str(), nullptr, 10);
}

int run(int argc, char** argv) {
    if (argc < 2 || std::string(argv[1]) != "price") throw std::runtime_error(kUsage);
    std::string plan_path, scenario_path, out_path;
    long long paths = -1, seed = -1;
    unsigned threads = std::max(1u, std::thread::hardware_concurrency());
    for (int i = 2; i < argc; i += 2) {
        const std::string flag = argv[i];
        if (i + 1 >= argc) throw std::runtime_error("missing value for " + flag + "\n" + kUsage);
        const std::string val = argv[i + 1];
        if (flag == "--plan") plan_path = val;
        else if (flag == "--scenario") scenario_path = val;
        else if (flag == "--out") out_path = val;
        else if (flag == "--paths") paths = static_cast<long long>(parse_u64(flag, val));
        else if (flag == "--seed") seed = static_cast<long long>(parse_u64(flag, val));
        else if (flag == "--threads") threads = std::max(1u, static_cast<unsigned>(parse_u64(flag, val)));
        else throw std::runtime_error("unknown option " + flag + "\n" + kUsage);
    }
    if (plan_path.empty() || scenario_path.empty()) throw std::runtime_error(std::string("--plan and --scenario are required\n") + kUsage);

    const sn::Plan plan = sn::load_plan(sn::parse_json(read_file(plan_path)));
    sn::Config cfg = sn::load_config(sn::parse_json(read_file(scenario_path)));
    if (paths >= 0) {
        if (paths < 2) throw std::runtime_error("--paths must be at least 2");
        cfg.paths = static_cast<size_t>(paths);
        if (cfg.antithetic && cfg.paths % 2 == 1) ++cfg.paths;
    }
    if (seed >= 0) cfg.seed = static_cast<uint64_t>(seed);

    const sn::Model model = sn::build_model(cfg, plan);
    const auto t0 = std::chrono::steady_clock::now();
    const sn::PricingResult result = sn::price(model, threads);
    const double secs = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();

    const std::string text = sn::report_json(model, result).pretty();
    if (out_path.empty()) {
        std::cout << text << "\n";
    } else {
        std::ofstream out(out_path, std::ios::binary);
        if (!out) throw std::runtime_error("cannot write " + out_path);
        out << text << "\n";
    }
    std::fprintf(stderr, "priced %zu paths on %u thread(s) in %.2fs\n", result.paths, threads, secs);
    return 0;
}

}  // namespace

int main(int argc, char** argv) {
    try {
        return run(argc, argv);
    } catch (const std::exception& e) {
        std::fprintf(stderr, "error: %s\n", e.what());
        return 1;
    }
}
