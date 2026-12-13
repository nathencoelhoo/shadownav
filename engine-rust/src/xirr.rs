//! Exact, platform-independent XIRR.
//!
//! XIRR is the rate `r` solving  sum_i cf_i * (1 + r)^(-(d_i - d_0) / 365) = 0.
//! The fractional power needs `ln` / `exp`; both are implemented here in pure
//! integer arithmetic on a 10^12 fixed-point grid (range reduction by powers
//! of two, atanh / Taylor series), and the root is located by integer
//! bisection. No float is involved, so results are bit-identical on every
//! platform. Resolution is 1e-12 in rate.
//!
//! Search range is (-99%, +10000%]; the first sign change of NPV from the low
//! end is bisected. For conventional cash-flow patterns (one sign change in
//! the flow sequence) the root is unique.

use crate::date::Date;
use crate::error::{EngineError, Result};
use crate::fixed::{div_round, Amount};

const Q: i128 = 1_000_000_000_000;
const LN2_Q: i128 = 693_147_180_560;
const EXP_CAP: i128 = 1_000_000_000_000_000_000_000_000_000_000_000_000; // 1e36

/// Rate on the 10^12 grid (10% = 100_000_000_000).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xirr {
    pub rate_q12: i128,
}

impl Xirr {
    /// "9.318487%" (six decimals of a percent).
    pub fn to_percent_string(&self) -> String {
        let micro = div_round(self.rate_q12, 10_000).unwrap_or(0);
        let abs = micro.unsigned_abs();
        format!("{}{}.{:06}%", if micro < 0 { "-" } else { "" }, abs / 1_000_000, abs % 1_000_000)
    }
}

fn ln_q(x: i128) -> Result<i128> {
    if x <= 0 {
        return Err(EngineError::Input("logarithm of a non-positive value".into()));
    }
    let mut k: i32 = 0;
    let mut v = x;
    while v >= 2 * Q {
        v >>= 1;
        k += 1;
    }
    while v < Q {
        v <<= 1;
        k -= 1;
    }
    let reduced = if k > 0 { div_round(x, 1i128 << k)? } else { x << (-k) };
    // ln(r) = 2 * atanh((r - 1) / (r + 1)),  z in [0, 1/3]
    let z = div_round((reduced - Q) * Q, reduced + Q)?;
    let z2 = div_round(z * z, Q)?;
    let mut term = z;
    let mut sum = z;
    for n in 1..=24i128 {
        term = div_round(term * z2, Q)?;
        sum += div_round(term, 2 * n + 1)?;
    }
    Ok(2 * sum + (k as i128) * LN2_Q)
}

fn exp_q(y: i128) -> Result<i128> {
    if y > 55 * Q {
        return Ok(EXP_CAP);
    }
    if y < -60 * Q {
        return Ok(0);
    }
    let k = div_round(y, LN2_Q)?;
    let rem = y - k * LN2_Q;
    let mut term = Q;
    let mut sum = Q;
    for n in 1..=24i128 {
        term = div_round(term * rem, Q * n)?;
        sum += term;
    }
    if k >= 0 {
        Ok(sum << (k as u32))
    } else {
        div_round(sum, 1i128 << ((-k) as u32))
    }
}

/// Discount factor (1 + r)^(-days/365) on the 10^12 grid.
fn discount_factor(rate_q: i128, days: i64) -> Result<i128> {
    let l = ln_q(Q + rate_q)?;
    let exponent = -div_round(l * (days as i128), 365)?;
    exp_q(exponent)
}

/// One discounted flow in pico-units (1e-12 of a currency unit): `cf` is in
/// micro-units and `df` on the 10^12 grid, so dividing the product by 10^6
/// keeps six extra digits of NPV resolution, which is what pins the root.
fn term(cf: i128, df: i128) -> i128 {
    match cf.checked_mul(df) {
        Some(p) => div_round(p, 1_000_000).unwrap_or(0),
        None => {
            if cf < 0 {
                i128::MIN / 8
            } else {
                i128::MAX / 8
            }
        }
    }
}

/// Net present value in pico-units (1e-12 currency) at `rate_q12`, discounting
/// to the earliest date.
/// Saturates instead of overflowing; saturation only occurs far from any root.
pub fn npv_at(flows: &[(Date, Amount)], rate_q12: i128) -> Result<i128> {
    let t0 = flows.iter().map(|f| f.0).min().ok_or_else(|| EngineError::Input("no cash flows".into()))?;
    let mut total: i128 = 0;
    for (d, cf) in flows {
        let df = discount_factor(rate_q12, d.days_since(t0))?;
        total = total.saturating_add(term(cf.0, df));
    }
    Ok(total)
}

fn sign(x: i128) -> i128 {
    x.signum()
}

/// `Ok(None)` when the flows have no sign change or no root in the search range.
pub fn xirr(flows: &[(Date, Amount)]) -> Result<Option<Xirr>> {
    let has_neg = flows.iter().any(|f| f.1.is_negative());
    let has_pos = flows.iter().any(|f| f.1.is_positive());
    if !has_neg || !has_pos {
        return Ok(None);
    }
    const GRID_PCT: [i128; 21] =
        [-99, -90, -75, -50, -25, -10, 0, 5, 10, 20, 35, 50, 75, 100, 150, 200, 300, 500, 1000, 2500, 10000];
    let grid: Vec<i128> = GRID_PCT.iter().map(|p| p * (Q / 100)).collect();
    let mut vals = Vec::with_capacity(grid.len());
    for r in &grid {
        vals.push(npv_at(flows, *r)?);
    }
    let mut bracket = None;
    for i in 0..grid.len() {
        if vals[i] == 0 {
            return Ok(Some(Xirr { rate_q12: grid[i] }));
        }
        if i + 1 < grid.len() && sign(vals[i]) != sign(vals[i + 1]) && vals[i + 1] != 0 {
            bracket = Some((grid[i], grid[i + 1], vals[i]));
            break;
        }
    }
    let (mut lo, mut hi, f_lo) = match bracket {
        Some(b) => b,
        None => return Ok(None),
    };
    let s_lo = sign(f_lo);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        let f = npv_at(flows, mid)?;
        if f == 0 {
            return Ok(Some(Xirr { rate_q12: mid }));
        }
        if sign(f) == s_lo {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let f_lo_abs = npv_at(flows, lo)?.unsigned_abs();
    let f_hi_abs = npv_at(flows, hi)?.unsigned_abs();
    Ok(Some(Xirr { rate_q12: if f_lo_abs <= f_hi_abs { lo } else { hi } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        Date::parse(s).unwrap()
    }
    fn a(s: &str) -> Amount {
        Amount::parse(s).unwrap()
    }

    #[test]
    fn ln_and_exp_are_accurate_and_inverse() {
        assert!((ln_q(Q).unwrap()).abs() <= 2);
        assert!((ln_q(2 * Q).unwrap() - LN2_Q).abs() <= 2);
        assert!((ln_q(11 * Q / 10).unwrap() - 95_310_179_804).abs() <= 3); // ln 1.1
        assert!((exp_q(Q).unwrap() - 2_718_281_828_459).abs() <= 5); // e
        assert!((exp_q(0).unwrap() - Q).abs() <= 1);
        for x in [Q / 100, Q / 2, 3 * Q / 2, 7 * Q, 123 * Q / 10, Q / 1000] {
            let back = exp_q(ln_q(x).unwrap()).unwrap();
            assert!((back - x).abs() <= x / 100_000_000_000 + 8, "x={x} back={back}");
        }
    }

    #[test]
    fn ten_percent_over_exactly_365_days() {
        let f = [(d("2021-01-01"), a("-1000")), (d("2022-01-01"), a("1100"))];
        let r = xirr(&f).unwrap().unwrap();
        assert!((r.rate_q12 - 100_000_000_000).abs() <= 20, "{}", r.rate_q12);
        assert_eq!(r.to_percent_string(), "10.000000%");
    }

    #[test]
    fn leap_year_uses_act_365() {
        // reference solved independently with floating point: 0.09971358593414126
        let f = [(d("2020-01-01"), a("-1000")), (d("2021-01-01"), a("1100"))];
        let r = xirr(&f).unwrap().unwrap();
        assert!((r.rate_q12 - 99_713_585_934).abs() <= 50, "{}", r.rate_q12);
    }

    #[test]
    fn multi_flow_matches_independent_reference() {
        // reference: 0.09318486710193719
        let f = [
            (d("2021-01-01"), a("-100")),
            (d("2022-06-30"), a("-50")),
            (d("2023-12-31"), a("80")),
            (d("2025-03-15"), a("120")),
        ];
        let r = xirr(&f).unwrap().unwrap();
        assert!((r.rate_q12 - 93_184_867_102).abs() <= 100, "{}", r.rate_q12);
        // NPV at the solution is ~0 (within one micro-unit per flow).
        assert!(npv_at(&f, r.rate_q12).unwrap().abs() <= 1_000_000, "NPV within one micro-unit");
    }

    #[test]
    fn negative_irr() {
        let f = [(d("2021-01-01"), a("-100")), (d("2022-01-01"), a("50"))];
        let r = xirr(&f).unwrap().unwrap();
        assert!((r.rate_q12 + 500_000_000_000).abs() <= 50, "{}", r.rate_q12);
        assert_eq!(r.to_percent_string(), "-50.000000%");
    }

    #[test]
    fn order_of_input_does_not_matter() {
        let f1 = [(d("2021-01-01"), a("-100")), (d("2023-01-01"), a("150")), (d("2022-01-01"), a("10"))];
        let f2 = [(d("2022-01-01"), a("10")), (d("2021-01-01"), a("-100")), (d("2023-01-01"), a("150"))];
        assert_eq!(xirr(&f1).unwrap(), xirr(&f2).unwrap());
    }

    #[test]
    fn degenerate_inputs() {
        assert_eq!(xirr(&[]).unwrap(), None);
        assert_eq!(xirr(&[(d("2021-01-01"), a("-1"))]).unwrap(), None);
        assert_eq!(xirr(&[(d("2021-01-01"), a("5")), (d("2022-01-01"), a("5"))]).unwrap(), None);
    }

    #[test]
    fn deterministic() {
        let f = [(d("2021-03-01"), a("-250.5")), (d("2024-09-09"), a("611.25"))];
        assert_eq!(xirr(&f).unwrap(), xirr(&f).unwrap());
    }
}
