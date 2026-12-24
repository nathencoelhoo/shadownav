// date.hpp - civil dates as day counts since 1970-01-01 (proleptic Gregorian).
// Day-count convention across ShadowNAV is ACT/365 (Fixed).
#pragma once
#include <cstdint>
#include <cstdio>
#include <stdexcept>
#include <string>
#include <string_view>

namespace sn {

inline bool is_leap(int64_t y) { return (y % 4 == 0 && y % 100 != 0) || y % 400 == 0; }

inline int64_t days_in_month(int64_t y, int64_t m) {
    switch (m) {
        case 1: case 3: case 5: case 7: case 8: case 10: case 12: return 31;
        case 4: case 6: case 9: case 11: return 30;
        default: return is_leap(y) ? 29 : 28;
    }
}

inline int64_t days_from_civil(int64_t y, int64_t m, int64_t d) {
    y -= (m <= 2) ? 1 : 0;
    const int64_t era = (y >= 0 ? y : y - 399) / 400;
    const int64_t yoe = y - era * 400;
    const int64_t mp = (m + 9) % 12;
    const int64_t doy = (153 * mp + 2) / 5 + d - 1;
    const int64_t doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    return era * 146097 + doe - 719468;
}

inline void civil_from_days(int64_t z, int64_t& y, int64_t& m, int64_t& d) {
    z += 719468;
    const int64_t era = (z >= 0 ? z : z - 146096) / 146097;
    const int64_t doe = z - era * 146097;
    const int64_t yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    y = yoe + era * 400;
    const int64_t doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    const int64_t mp = (5 * doy + 2) / 153;
    d = doy - (153 * mp + 2) / 5 + 1;
    m = mp < 10 ? mp + 3 : mp - 9;
    if (m <= 2) ++y;
}

// Strict YYYY-MM-DD.
inline int64_t parse_date(std::string_view s) {
    auto bad = [&]() { return std::runtime_error("invalid date '" + std::string(s) + "' (expected YYYY-MM-DD)"); };
    if (s.size() != 10 || s[4] != '-' || s[7] != '-') throw bad();
    auto num = [&](size_t a, size_t n) {
        int64_t v = 0;
        for (size_t k = a; k < a + n; ++k) {
            if (s[k] < '0' || s[k] > '9') throw bad();
            v = v * 10 + (s[k] - '0');
        }
        return v;
    };
    int64_t y = num(0, 4), m = num(5, 2), d = num(8, 2);
    if (y < 1 || m < 1 || m > 12 || d < 1 || d > days_in_month(y, m)) throw bad();
    return days_from_civil(y, m, d);
}

inline std::string format_date(int64_t z) {
    int64_t y, m, d;
    civil_from_days(z, y, m, d);
    char buf[96];
    std::snprintf(buf, sizeof buf, "%04lld-%02lld-%02lld", static_cast<long long>(y), static_cast<long long>(m),
                  static_cast<long long>(d));
    return buf;
}

// Same month/day n years later (Feb 29 clamps to Feb 28).
inline int64_t add_years(int64_t z, int64_t n) {
    int64_t y, m, d;
    civil_from_days(z, y, m, d);
    y += n;
    if (d > days_in_month(y, m)) d = days_in_month(y, m);
    return days_from_civil(y, m, d);
}

}  // namespace sn
