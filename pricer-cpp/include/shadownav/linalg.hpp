// linalg.hpp - Cholesky factorisation for the correlation matrix.
#pragma once
#include <cmath>
#include <stdexcept>
#include <vector>

namespace sn {

// Row-major n x n lower-triangular L with L * L^T = A. Throws unless A is
// symmetric positive definite.
inline std::vector<double> cholesky(const std::vector<double>& a, size_t n) {
    if (a.size() != n * n) throw std::runtime_error("matrix size mismatch");
    for (size_t i = 0; i < n; ++i)
        for (size_t j = 0; j < i; ++j)
            if (std::fabs(a[i * n + j] - a[j * n + i]) > 1e-12) throw std::runtime_error("matrix is not symmetric");
    std::vector<double> l(n * n, 0.0);
    for (size_t i = 0; i < n; ++i) {
        for (size_t j = 0; j <= i; ++j) {
            double s = a[i * n + j];
            for (size_t k = 0; k < j; ++k) s -= l[i * n + k] * l[j * n + k];
            if (i == j) {
                if (!(s > 1e-12))
                    throw std::runtime_error(
                        "correlation matrix is not positive definite; reduce the correlation parameters");
                l[i * n + i] = std::sqrt(s);
            } else {
                l[i * n + j] = s / l[j * n + j];
            }
        }
    }
    return l;
}

}  // namespace sn
