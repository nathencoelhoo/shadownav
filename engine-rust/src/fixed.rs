//! 128-bit fixed-point money and rate arithmetic.
//!
//! * [`Amount`] is an `i128` count of micro-units (1.000000 currency unit =
//!   1_000_000). All capital accounts, debt balances and allocations use it.
//! * Rates and ratios are plain `i128` scaled by [`SCALE`] (100% = 1_000_000),
//!   exactly as the OCaml DSL exports them.
//! * Every operation is checked: overflow is an error, never a wrap.
//! * Rounding is half away from zero, applied once per operation.

use crate::error::{EngineError, Result};
use std::fmt;

/// Scale of both money micro-units and plan rates.
pub const SCALE: i128 = 1_000_000;

/// Integer division rounded half away from zero.
pub fn div_round(num: i128, den: i128) -> Result<i128> {
    if den == 0 {
        return Err(EngineError::DivisionByZero);
    }
    if den == -1 {
        return num.checked_neg().ok_or(EngineError::Overflow("div_round"));
    }
    let q = num / den;
    let r = num % den;
    if r == 0 {
        return Ok(q);
    }
    let twice = r.checked_abs().and_then(|x| x.checked_mul(2)).ok_or(EngineError::Overflow("div_round"))?;
    let dabs = den.checked_abs().ok_or(EngineError::Overflow("div_round"))?;
    if twice >= dabs {
        let negative = (num < 0) != (den < 0);
        let adj = if negative { q.checked_sub(1) } else { q.checked_add(1) };
        adj.ok_or(EngineError::Overflow("div_round"))
    } else {
        Ok(q)
    }
}

/// `a * b / c`, rounded half away from zero, with a checked intermediate.
pub fn mul_div(a: i128, b: i128, c: i128) -> Result<i128> {
    let p = a.checked_mul(b).ok_or(EngineError::Overflow("mul_div"))?;
    div_round(p, c)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Amount(pub i128);

// `add`/`sub`/`neg` intentionally shadow the std operator-trait names: they are
// the *checked* forms and return `Result`, so the operator traits (which cannot
// report overflow) are deliberately not implemented.
#[allow(clippy::should_implement_trait)]
impl Amount {
    pub const ZERO: Amount = Amount(0);

    pub fn add(self, o: Amount) -> Result<Amount> {
        self.0.checked_add(o.0).map(Amount).ok_or(EngineError::Overflow("add"))
    }
    pub fn sub(self, o: Amount) -> Result<Amount> {
        self.0.checked_sub(o.0).map(Amount).ok_or(EngineError::Overflow("sub"))
    }
    pub fn neg(self) -> Result<Amount> {
        self.0.checked_neg().map(Amount).ok_or(EngineError::Overflow("neg"))
    }
    pub fn min(self, o: Amount) -> Amount {
        if self <= o {
            self
        } else {
            o
        }
    }
    pub fn max(self, o: Amount) -> Amount {
        if self >= o {
            self
        } else {
            o
        }
    }
    pub fn is_zero(self) -> bool {
        self.0 == 0
    }
    pub fn is_positive(self) -> bool {
        self.0 > 0
    }
    pub fn is_negative(self) -> bool {
        self.0 < 0
    }
    /// Multiply by a [`SCALE`]d rate (e.g. 80_000 = 8%).
    pub fn mul_rate(self, rate: i128) -> Result<Amount> {
        mul_div(self.0, rate, SCALE).map(Amount)
    }

    /// Parse "1234.5", "-0.25", "7": at most 6 decimals, no exponent, no spaces.
    pub fn parse(s: &str) -> Result<Amount> {
        let bad = || EngineError::Parse(format!("invalid amount '{s}'"));
        let (neg, body) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let (ip, fp) = match body.split_once('.') {
            Some((a, b)) => (a, b),
            None => (body, ""),
        };
        if ip.is_empty() || !ip.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        if body.contains('.') && (fp.is_empty() || fp.len() > 6) {
            return Err(bad());
        }
        if !fp.bytes().all(|b| b.is_ascii_digit()) || ip.len() + fp.len() > 30 {
            return Err(bad());
        }
        let mut v: i128 = 0;
        for b in ip.bytes() {
            v = v.checked_mul(10).and_then(|x| x.checked_add((b - b'0') as i128)).ok_or_else(bad)?;
        }
        v = v.checked_mul(SCALE).ok_or_else(bad)?;
        let mut frac: i128 = 0;
        for b in fp.bytes() {
            frac = frac * 10 + (b - b'0') as i128;
        }
        for _ in fp.len()..6 {
            frac *= 10;
        }
        v = v.checked_add(frac).ok_or_else(bad)?;
        Ok(Amount(if neg { -v } else { v }))
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let abs = self.0.unsigned_abs();
        let s = SCALE as u128;
        write!(f, "{}{}.{:06}", if self.0 < 0 { "-" } else { "" }, abs / s, abs % s)
    }
}

/// Parse a percentage such as "8.0" or "93.5" (at most 4 decimals) into a
/// [`SCALE`]d rate: 8.0 -> 80_000.
pub fn parse_percent(s: &str) -> Result<i128> {
    let bad = || EngineError::Parse(format!("invalid percentage '{s}'"));
    let (ip, fp) = match s.split_once('.') {
        Some((a, b)) => (a, b),
        None => (s, ""),
    };
    if ip.is_empty() || !ip.bytes().all(|b| b.is_ascii_digit()) || fp.len() > 4 {
        return Err(bad());
    }
    if s.contains('.') && fp.is_empty() {
        return Err(bad());
    }
    if !fp.bytes().all(|b| b.is_ascii_digit()) || ip.len() > 12 {
        return Err(bad());
    }
    let mut v: i128 = 0;
    for b in ip.bytes() {
        v = v * 10 + (b - b'0') as i128;
    }
    v *= 10_000;
    let mut frac: i128 = 0;
    for b in fp.bytes() {
        frac = frac * 10 + (b - b'0') as i128;
    }
    for _ in fp.len()..4 {
        frac *= 10;
    }
    Ok(v + frac)
}

/// `num / den` as a [`SCALE`]d ratio (e.g. DPI 1.5x = 1_500_000).
/// `None` when the denominator is not strictly positive.
pub fn ratio(num: Amount, den: Amount) -> Result<Option<i128>> {
    if !den.is_positive() {
        return Ok(None);
    }
    mul_div(num.0, SCALE, den.0).map(Some)
}

/// Render a [`SCALE`]d ratio, e.g. 1_500_000 -> "1.500000x".
pub fn fmt_ratio(r: i128) -> String {
    let abs = r.unsigned_abs();
    let s = SCALE as u128;
    format!("{}{}.{:06}x", if r < 0 { "-" } else { "" }, abs / s, abs % s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_is_half_away_from_zero() {
        assert_eq!(div_round(5, 2).unwrap(), 3);
        assert_eq!(div_round(-5, 2).unwrap(), -3);
        assert_eq!(div_round(4, 3).unwrap(), 1);
        assert_eq!(div_round(-4, 3).unwrap(), -1);
        assert_eq!(div_round(1, 2).unwrap(), 1);
        assert_eq!(div_round(-1, 2).unwrap(), -1);
        assert_eq!(div_round(7, -2).unwrap(), -4);
        assert_eq!(div_round(10, 5).unwrap(), 2);
    }

    #[test]
    fn division_by_zero_and_overflow_are_errors() {
        assert_eq!(div_round(1, 0), Err(EngineError::DivisionByZero));
        assert!(mul_div(i128::MAX, 2, 1).is_err());
        assert!(div_round(i128::MIN, -1).is_err());
        assert!(Amount(i128::MAX).add(Amount(1)).is_err());
    }

    #[test]
    fn amount_parse_and_display_round_trip() {
        assert_eq!(Amount::parse("100").unwrap(), Amount(100_000_000));
        assert_eq!(Amount::parse("16.64").unwrap(), Amount(16_640_000));
        assert_eq!(Amount::parse("-0.000001").unwrap(), Amount(-1));
        assert_eq!(Amount(16_640_000).to_string(), "16.640000");
        assert_eq!(Amount(-1).to_string(), "-0.000001");
        assert_eq!(Amount(0).to_string(), "0.000000");
    }

    #[test]
    fn amount_parse_rejects_garbage() {
        for s in ["", "-", ".5", "5.", "1.2345678", "1e5", "1,5", " 1", "1 ", "--1", "1.-2", "abc"] {
            assert!(Amount::parse(s).is_err(), "should reject {s:?}");
        }
    }

    #[test]
    fn percent_parsing_is_exact() {
        assert_eq!(parse_percent("8.0").unwrap(), 80_000);
        assert_eq!(parse_percent("93.5").unwrap(), 935_000);
        assert_eq!(parse_percent("100").unwrap(), 1_000_000);
        assert_eq!(parse_percent("0.0001").unwrap(), 1);
        assert!(parse_percent("8.00001").is_err());
        assert!(parse_percent("-1").is_err());
    }

    #[test]
    fn mul_rate_matches_hand_calculation() {
        assert_eq!(Amount(100_000_000).mul_rate(80_000).unwrap(), Amount(8_000_000));
        assert_eq!(Amount(1).mul_rate(500_000).unwrap(), Amount(1)); // 0.5 rounds away
        assert_eq!(Amount(-1).mul_rate(500_000).unwrap(), Amount(-1));
    }

    #[test]
    fn ratio_formats() {
        assert_eq!(ratio(Amount(3), Amount(2)).unwrap(), Some(1_500_000));
        assert_eq!(ratio(Amount(3), Amount(0)).unwrap(), None);
        assert_eq!(fmt_ratio(1_500_000), "1.500000x");
    }
}
