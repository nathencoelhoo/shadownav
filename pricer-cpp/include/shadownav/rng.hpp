// rng.hpp - counter-based random numbers.
//
// A draw is a pure function of (seed, unit, index): there is no shared or
// per-thread generator state, so the numbers a path sees cannot depend on how
// paths are scheduled across threads. This is what makes results invariant to
// the thread count. Normals use Box-Muller on two hashed uniforms.
#pragma once
#include <cmath>
#include <cstdint>

namespace sn {

inline uint64_t splitmix64(uint64_t x) {
    x += 0x9E3779B97F4A7C15ULL;
    x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9ULL;
    x = (x ^ (x >> 27)) * 0x94D049BB133111EBULL;
    return x ^ (x >> 31);
}

inline uint64_t hash_draw(uint64_t seed, uint64_t unit, uint64_t draw) {
    uint64_t h = splitmix64(seed);
    h = splitmix64(h ^ unit);
    return splitmix64(h ^ (draw * 0xD6E8FEB86659FD93ULL));
}

// Uniform in (0, 1].
inline double to_uniform(uint64_t h) { return static_cast<double>((h >> 11) + 1) * 0x1.0p-53; }

inline double std_normal(uint64_t seed, uint64_t unit, uint64_t j) {
    const double u1 = to_uniform(hash_draw(seed, unit, 2 * j));
    const double u2 = to_uniform(hash_draw(seed, unit, 2 * j + 1));
    return std::sqrt(-2.0 * std::log(u1)) * std::cos(6.283185307179586476925287 * u2);
}

}  // namespace sn
