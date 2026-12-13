//! GP-led continuation fund: LP elections (Cash-Out vs Roll-Over) priced off
//! the plan's `continuation` terms.
//!
//! Model
//! 1. The asset (one deal under American carry, the whole fund under European
//!    carry) is deemed sold at reference NAV through the waterfall ledger.
//!    That crystallises GP carry (with the escrow holdback) and fixes the net
//!    value attributable to LPs.
//! 2. Net LP value is split across the participating LPs pro rata to paid-in
//!    capital (largest-remainder, so the split is exact to the micro-unit).
//! 3. A Cash-Out LP receives `price% x its net value`; the difference to net
//!    value is its discount cost. A Roll-Over LP receives units in the
//!    continuation vehicle valued at the same transaction price, so rolling and
//!    selling LPs are priced consistently with the incoming secondary buyers.
//! 4. Secondary buyers must fund exactly the cash-out proceeds.

use crate::date::Date;
use crate::error::{EngineError, Result};
use crate::fixed::{div_round, ratio, Amount};
use crate::plan::Plan;
use crate::waterfall::{Allocation, Fund};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Election {
    CashOut,
    RollOver,
}

#[derive(Clone, Debug)]
pub struct LpPosition {
    pub id: String,
    pub paid_in: Amount,
    pub election: Election,
}

#[derive(Clone, Debug)]
pub struct Transaction {
    pub date: Date,
    /// Deal id under American carry; `None` for the pooled European ledger.
    pub asset: Option<String>,
    /// Reference gross NAV of the asset being moved.
    pub nav: Amount,
    pub lps: Vec<LpPosition>,
}

#[derive(Clone, Debug)]
pub struct LpOutcome {
    pub id: String,
    pub election: Election,
    pub paid_in: Amount,
    pub net_value: Amount,
    pub cash_proceeds: Amount,
    pub rolled_value: Amount,
    pub discount_cost: Amount,
}

#[derive(Clone, Debug)]
pub struct ContinuationResult {
    pub price_nav: i128,
    pub crystallised: Allocation,
    pub net_lp_value: Amount,
    pub gp_carry_crystallised: Amount,
    pub gp_carry_paid: Amount,
    pub escrow_withheld: Amount,
    pub lps: Vec<LpOutcome>,
    pub buyer_capital_required: Amount,
    pub rolled_value_total: Amount,
    pub vehicle_size: Amount,
    pub total_discount_cost: Amount,
    /// Share of the new vehicle held by rolling LPs, as a SCALE'd ratio.
    pub roll_ownership: Option<i128>,
}

/// Split `total` across `weights` exactly (largest remainder, ties to the
/// lowest index). The parts always sum to `total`.
pub fn allocate_pro_rata(total: Amount, weights: &[Amount]) -> Result<Vec<Amount>> {
    let mut denom: i128 = 0;
    for w in weights {
        if w.is_negative() {
            return Err(EngineError::Input("weights must not be negative".into()));
        }
        denom = denom.checked_add(w.0).ok_or(EngineError::Overflow("allocation weights"))?;
    }
    if denom == 0 {
        return Err(EngineError::Input("weights sum to zero".into()));
    }
    let mut parts: Vec<(i128, i128)> = Vec::with_capacity(weights.len()); // (floor, remainder)
    let mut assigned: i128 = 0;
    for w in weights {
        let num = total.0.checked_mul(w.0).ok_or(EngineError::Overflow("allocation"))?;
        let floor = num.div_euclid(denom);
        let rem = num.rem_euclid(denom);
        assigned += floor;
        parts.push((floor, rem));
    }
    let mut leftover = total.0 - assigned;
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|&i, &j| parts[j].1.cmp(&parts[i].1).then(i.cmp(&j)));
    for &i in &order {
        if leftover == 0 {
            break;
        }
        parts[i].0 += 1;
        leftover -= 1;
    }
    Ok(parts.into_iter().map(|p| Amount(p.0)).collect())
}

pub fn run(plan: &Plan, fund: &Fund, tx: &Transaction) -> Result<ContinuationResult> {
    let terms =
        plan.continuation.ok_or_else(|| EngineError::Input("execution plan has no continuation block".into()))?;
    if tx.lps.is_empty() {
        return Err(EngineError::Input("continuation transaction has no LPs".into()));
    }
    if !tx.nav.is_positive() {
        return Err(EngineError::Input("reference NAV must be positive".into()));
    }
    let needs_cash = tx.lps.iter().any(|l| l.election == Election::CashOut);
    let needs_roll = tx.lps.iter().any(|l| l.election == Election::RollOver);
    let price = match terms.cash_out_price_nav {
        Some(p) => p,
        None => {
            if needs_cash {
                return Err(EngineError::Input("plan offers no CashOutDiscount but an LP elected cash-out".into()));
            }
            0
        }
    };
    if needs_roll && !terms.roll_over_option {
        return Err(EngineError::Input("plan offers no RollOverOption but an LP elected roll-over".into()));
    }
    // For roll-only transactions the vehicle is struck at NAV (no price in the plan).
    let strike = if price == 0 { crate::fixed::SCALE } else { price };

    let alloc = fund.deemed_sale(tx.date, tx.asset.as_deref(), tx.nav)?;
    let net_lp = alloc.lp_total()?;
    let carry = alloc.gp_carry_gross()?;

    let weights: Vec<Amount> = tx.lps.iter().map(|l| l.paid_in).collect();
    let shares = allocate_pro_rata(net_lp, &weights)?;

    let mut outcomes = Vec::with_capacity(tx.lps.len());
    let mut buyer = Amount::ZERO;
    let mut rolled = Amount::ZERO;
    let mut cost = Amount::ZERO;
    for (lp, net) in tx.lps.iter().zip(shares) {
        let at_price = net.mul_rate(strike)?;
        let discount = net.sub(at_price)?;
        let (cash, roll) = match lp.election {
            Election::CashOut => (at_price, Amount::ZERO),
            Election::RollOver => (Amount::ZERO, at_price),
        };
        buyer = buyer.add(cash)?;
        rolled = rolled.add(roll)?;
        cost = cost.add(discount)?;
        outcomes.push(LpOutcome {
            id: lp.id.clone(),
            election: lp.election,
            paid_in: lp.paid_in,
            net_value: net,
            cash_proceeds: cash,
            rolled_value: roll,
            discount_cost: discount,
        });
    }
    let vehicle = buyer.add(rolled)?;
    let roll_ownership = if vehicle.is_positive() {
        Some(div_round(
            rolled.0.checked_mul(crate::fixed::SCALE).ok_or(EngineError::Overflow("ownership"))?,
            vehicle.0,
        )?)
    } else {
        ratio(rolled, vehicle)?
    };

    Ok(ContinuationResult {
        price_nav: price,
        gp_carry_crystallised: carry,
        gp_carry_paid: alloc.gp_paid()?,
        escrow_withheld: alloc.escrow,
        crystallised: alloc,
        net_lp_value: net_lp,
        lps: outcomes,
        buyer_capital_required: buyer,
        rolled_value_total: rolled,
        vehicle_size: vehicle,
        total_discount_cost: cost,
        roll_ownership,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::fixtures::FUND_I;

    fn d(s: &str) -> Date {
        Date::parse(s).unwrap()
    }
    fn a(s: &str) -> Amount {
        Amount::parse(s).unwrap()
    }

    fn fund_with_100_called() -> (Plan, Fund) {
        let plan = Plan::from_json_str(FUND_I).unwrap();
        let mut fund = Fund::new(&plan);
        fund.contribute(d("2021-01-01"), a("100"), None).unwrap();
        (plan, fund)
    }

    fn lp(id: &str, paid: &str, e: Election) -> LpPosition {
        LpPosition { id: id.into(), paid_in: a(paid), election: e }
    }

    #[test]
    fn mixed_elections_match_hand_calculation() {
        // NAV 150 at 2023-01-01 -> LP net 140.00, GP carry 10.00 (escrow 1.50).
        // LP-A (60% of capital) sells at 93.5%: 84.00 x 0.935 = 78.54
        // LP-B (40%) rolls: 56.00 x 0.935 = 52.36
        let (plan, fund) = fund_with_100_called();
        let tx = Transaction {
            date: d("2023-01-01"),
            asset: None,
            nav: a("150"),
            lps: vec![lp("LP-A", "60", Election::CashOut), lp("LP-B", "40", Election::RollOver)],
        };
        let r = run(&plan, &fund, &tx).unwrap();
        assert_eq!(r.net_lp_value, a("140"));
        assert_eq!(r.gp_carry_crystallised, a("10"));
        assert_eq!(r.escrow_withheld, a("1.5"));
        assert_eq!(r.gp_carry_paid, a("8.5"));
        assert_eq!(r.lps[0].net_value, a("84"));
        assert_eq!(r.lps[0].cash_proceeds, a("78.54"));
        assert_eq!(r.lps[0].discount_cost, a("5.46"));
        assert_eq!(r.lps[1].net_value, a("56"));
        assert_eq!(r.lps[1].rolled_value, a("52.36"));
        assert_eq!(r.buyer_capital_required, a("78.54"));
        assert_eq!(r.vehicle_size, a("130.9"));
        assert_eq!(r.total_discount_cost, a("9.1"));
        // rolling LPs hold 52.36 / 130.90 = 40% of the new vehicle
        assert_eq!(r.roll_ownership, Some(400_000));
        assert_eq!(r.price_nav, 935_000);
    }

    #[test]
    fn everything_is_conserved() {
        let (plan, fund) = fund_with_100_called();
        let tx = Transaction {
            date: d("2023-01-01"),
            asset: None,
            nav: a("150.000007"),
            lps: vec![
                lp("A", "33.333333", Election::CashOut),
                lp("B", "33.333333", Election::RollOver),
                lp("C", "33.333334", Election::CashOut),
            ],
        };
        let r = run(&plan, &fund, &tx).unwrap();
        let net_sum: i128 = r.lps.iter().map(|l| l.net_value.0).sum();
        assert_eq!(net_sum, r.net_lp_value.0);
        for l in &r.lps {
            assert_eq!(l.net_value.0, l.cash_proceeds.0 + l.rolled_value.0 + l.discount_cost.0);
        }
        // LP value + GP carry = the NAV that was deemed sold
        assert_eq!(r.net_lp_value.0 + r.gp_carry_crystallised.0, a("150.000007").0);
    }

    #[test]
    fn deemed_sale_leaves_the_fund_ledger_untouched() {
        let (plan, fund) = fund_with_100_called();
        let tx = Transaction {
            date: d("2023-01-01"),
            asset: None,
            nav: a("150"),
            lps: vec![lp("A", "100", Election::CashOut)],
        };
        let r1 = run(&plan, &fund, &tx).unwrap();
        let r2 = run(&plan, &fund, &tx).unwrap();
        assert_eq!(r1.net_lp_value, r2.net_lp_value);
    }

    #[test]
    fn elections_must_be_offered_by_the_plan() {
        // plan without a continuation block
        let src = FUND_I.replace(
            "\"continuation\": {\n      \"roll_over_option\": true,\n      \"cash_out_price_nav\": 935000\n    }",
            "\"continuation\": null",
        );
        let plan = Plan::from_json_str(&src).unwrap();
        assert!(plan.continuation.is_none());
        let mut fund = Fund::new(&plan);
        fund.contribute(d("2021-01-01"), a("100"), None).unwrap();
        let tx = Transaction {
            date: d("2023-01-01"),
            asset: None,
            nav: a("150"),
            lps: vec![lp("A", "100", Election::CashOut)],
        };
        assert!(run(&plan, &fund, &tx).is_err());

        // roll disabled
        let src = FUND_I.replace("\"roll_over_option\": true", "\"roll_over_option\": false");
        let plan = Plan::from_json_str(&src).unwrap();
        let mut fund = Fund::new(&plan);
        fund.contribute(d("2021-01-01"), a("100"), None).unwrap();
        let tx = Transaction {
            date: d("2023-01-01"),
            asset: None,
            nav: a("150"),
            lps: vec![lp("A", "100", Election::RollOver)],
        };
        assert!(run(&plan, &fund, &tx).is_err());
    }

    #[test]
    fn pro_rata_allocation_is_exact() {
        let parts = allocate_pro_rata(Amount(100), &[Amount(1), Amount(1), Amount(1)]).unwrap();
        assert_eq!(parts.iter().map(|p| p.0).sum::<i128>(), 100);
        assert_eq!(parts, vec![Amount(34), Amount(33), Amount(33)]); // tie -> lowest index first
        assert!(allocate_pro_rata(Amount(1), &[Amount(0), Amount(0)]).is_err());
        assert!(allocate_pro_rata(Amount(1), &[Amount(-1), Amount(2)]).is_err());
    }

    #[test]
    fn empty_transaction_and_bad_nav_are_rejected() {
        let (plan, fund) = fund_with_100_called();
        let none = Transaction { date: d("2023-01-01"), asset: None, nav: a("150"), lps: vec![] };
        assert!(run(&plan, &fund, &none).is_err());
        let zero =
            Transaction { date: d("2023-01-01"), asset: None, nav: a("0"), lps: vec![lp("A", "1", Election::CashOut)] };
        assert!(run(&plan, &fund, &zero).is_err());
    }
}
