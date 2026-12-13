//! Portfolio-company LBO debt model: Senior Secured (cash interest,
//! scheduled amortisation, excess-cash sweep) and Mezzanine (PIK), tested each
//! period against the covenants from the execution plan.
//!
//! Period waterfall (all amounts exact i128 micro-units)
//!   1. interest accrues ACT/365 on opening balances; mezz interest is PIK
//!   2. cash available = opening cash + EBITDA - other cash costs (floored at 0)
//!   3. pay senior interest, then scheduled amortisation; unpaid interest is
//!      capitalised into senior principal and flags a payment default
//!   4. covenants are tested on balances after step 3 (before discretionary
//!      prepayments) against annualised LTM EBITDA
//!   5. contractual sweep of excess cash to senior; a breached
//!      `CashSweep(p)` covenant adds a further p% sweep (senior, then mezz)
//!   6. remaining cash is distributed, unless a `LockupDistributions` or
//!      `EventOfDefault` covenant is breached, in which case it is retained and
//!      released automatically in the first compliant period

use crate::date::Date;
use crate::error::{EngineError, Result};
use crate::fixed::{div_round, ratio, Amount, SCALE};
use crate::plan::{Covenant, CovenantAction, CovenantMetric};

#[derive(Clone, Debug)]
pub struct Senior {
    pub principal: Amount,
    pub cash_rate: i128,
    /// Scheduled amortisation per period, as a rate of ORIGINAL principal.
    pub amort_per_period: i128,
    /// Contractual sweep: rate of post-debt-service excess cash.
    pub sweep_pct: i128,
}

#[derive(Clone, Debug)]
pub struct Mezz {
    pub principal: Amount,
    pub pik_rate: i128,
}

#[derive(Clone, Debug)]
pub struct Period {
    pub end: Date,
    pub ebitda: Amount,
    pub other_cash_costs: Amount,
}

#[derive(Clone, Debug)]
pub struct Company {
    pub name: String,
    pub start: Date,
    pub periods_per_year: i64,
    pub opening_cash: Amount,
    pub senior: Senior,
    pub mezz: Mezz,
    pub periods: Vec<Period>,
    /// Enterprise value realised at the final period end.
    pub exit_enterprise_value: Option<Amount>,
}

#[derive(Clone, Debug)]
pub struct PeriodRow {
    pub end: Date,
    pub days: i64,
    pub ebitda: Amount,
    pub other_cash_costs: Amount,
    pub cash_available: Amount,
    pub liquidity_shortfall: Amount,
    pub senior_open: Amount,
    pub senior_interest_due: Amount,
    pub senior_interest_paid: Amount,
    pub senior_interest_capitalised: Amount,
    pub senior_amort_due: Amount,
    pub senior_amort_paid: Amount,
    pub sweep_contractual: Amount,
    pub sweep_covenant_senior: Amount,
    pub sweep_covenant_mezz: Amount,
    pub senior_close: Amount,
    pub mezz_open: Amount,
    pub mezz_pik: Amount,
    pub mezz_close: Amount,
    pub ltm_ebitda_annualised: Amount,
    pub total_leverage: Option<i128>,
    pub senior_leverage: Option<i128>,
    pub interest_coverage: Option<i128>,
    pub fixed_charge_coverage: Option<i128>,
    pub breaches: Vec<CovenantMetric>,
    pub lockup: bool,
    pub payment_default: bool,
    pub event_of_default: bool,
    pub distributable: Amount,
    pub distributed: Amount,
    pub cash_close: Amount,
}

#[derive(Clone, Debug)]
pub struct ExitResult {
    pub date: Date,
    pub enterprise_value: Amount,
    pub debt_outstanding: Amount,
    pub debt_repaid: Amount,
    pub lender_shortfall: Amount,
    pub equity_proceeds: Amount,
}

#[derive(Clone, Debug)]
pub struct CompanyResult {
    pub rows: Vec<PeriodRow>,
    /// Equity cash paid up to the fund: periodic distributions plus exit proceeds.
    pub distributions: Vec<(Date, Amount)>,
    pub exit: Option<ExitResult>,
    pub total_distributed: Amount,
    pub ever_defaulted: bool,
}

fn accrue(balance: Amount, rate: i128, days: i64) -> Result<Amount> {
    let num = balance
        .0
        .checked_mul(rate)
        .and_then(|x| x.checked_mul(days as i128))
        .ok_or(EngineError::Overflow("interest accrual"))?;
    Ok(Amount(div_round(num, 365 * SCALE)?))
}

/// `num / den > threshold`, evaluated exactly by cross-multiplication.
/// No debt is never a breach; debt against non-positive EBITDA always is.
fn exceeds_max(num: Amount, den: Amount, threshold: i128) -> Result<bool> {
    if !num.is_positive() {
        return Ok(false);
    }
    if !den.is_positive() {
        return Ok(true);
    }
    let l = num.0.checked_mul(SCALE).ok_or(EngineError::Overflow("covenant test"))?;
    let r = threshold.checked_mul(den.0).ok_or(EngineError::Overflow("covenant test"))?;
    Ok(l > r)
}

/// `num / den < threshold`; with no fixed charges the covenant does not apply.
fn below_min(num: Amount, den: Amount, threshold: i128) -> Result<bool> {
    if !den.is_positive() {
        return Ok(false);
    }
    let l = num.0.checked_mul(SCALE).ok_or(EngineError::Overflow("covenant test"))?;
    let r = threshold.checked_mul(den.0).ok_or(EngineError::Overflow("covenant test"))?;
    Ok(l < r)
}

struct Hist {
    ebitda: Amount,
    other: Amount,
    interest_due: Amount,
    amort_due: Amount,
}

fn validate(c: &Company) -> Result<()> {
    let bad = |m: &str| Err(EngineError::Input(m.to_string()));
    if c.periods.is_empty() {
        return bad("company has no periods");
    }
    if c.periods_per_year < 1 || c.periods_per_year > 365 {
        return bad("periods_per_year must be in 1..=365");
    }
    if c.opening_cash.is_negative() || c.senior.principal.is_negative() || c.mezz.principal.is_negative() {
        return bad("opening cash and principal must not be negative");
    }
    for r in [c.senior.cash_rate, c.mezz.pik_rate, c.senior.amort_per_period, c.senior.sweep_pct] {
        if !(0..=10 * SCALE).contains(&r) {
            return bad("rates must be within 0%..1000%");
        }
    }
    if c.senior.amort_per_period > SCALE || c.senior.sweep_pct > SCALE {
        return bad("amortisation and sweep percentages must not exceed 100%");
    }
    let mut prev = c.start;
    for p in &c.periods {
        if p.end <= prev {
            return bad("period end dates must be strictly increasing and after the start date");
        }
        if p.other_cash_costs.is_negative() {
            return bad("other cash costs must not be negative");
        }
        prev = p.end;
    }
    Ok(())
}

pub fn run_company(c: &Company, covenants: &[Covenant]) -> Result<CompanyResult> {
    validate(c)?;
    let z = Amount::ZERO;
    let mut senior = c.senior.principal;
    let mut mezz = c.mezz.principal;
    let mut cash = c.opening_cash;
    let mut prev_end = c.start;
    let mut hist: Vec<Hist> = Vec::new();
    let mut rows: Vec<PeriodRow> = Vec::new();
    let mut distributions: Vec<(Date, Amount)> = Vec::new();
    let mut total_distributed = z;
    let mut ever_defaulted = false;
    let sched_amort_cap = c.senior.principal.mul_rate(c.senior.amort_per_period)?;

    for p in &c.periods {
        let days = p.end.days_since(prev_end);

        // 1. interest
        let senior_open = senior;
        let mezz_open = mezz;
        let interest_due = accrue(senior_open, c.senior.cash_rate, days)?;
        let pik = accrue(mezz_open, c.mezz.pik_rate, days)?;
        let mezz_after_pik = mezz_open.add(pik)?;
        let amort_due = sched_amort_cap.min(senior_open);

        // 2-3. cash, then senior debt service
        let free_cash = p.ebitda.sub(p.other_cash_costs)?;
        let gross = cash.add(free_cash)?;
        let liquidity_shortfall = if gross.is_negative() { gross.neg()? } else { z };
        let avail = gross.max(z);
        let interest_paid = avail.min(interest_due);
        let interest_cap = interest_due.sub(interest_paid)?;
        let avail1 = avail.sub(interest_paid)?;
        let amort_paid = avail1.min(amort_due);
        let excess0 = avail1.sub(amort_paid)?;
        let payment_default = !interest_cap.is_zero() || amort_paid < amort_due || !liquidity_shortfall.is_zero();
        let senior_after = senior_open.add(interest_cap)?.sub(amort_paid)?;

        // 4. covenant tests
        hist.push(Hist { ebitda: p.ebitda, other: p.other_cash_costs, interest_due, amort_due });
        let window = (c.periods_per_year as usize).min(hist.len());
        let recent = &hist[hist.len() - window..];
        let mut sum_ebitda = z;
        let mut sum_other = z;
        let mut sum_interest = z;
        let mut sum_amort = z;
        for h in recent {
            sum_ebitda = sum_ebitda.add(h.ebitda)?;
            sum_other = sum_other.add(h.other)?;
            sum_interest = sum_interest.add(h.interest_due)?;
            sum_amort = sum_amort.add(h.amort_due)?;
        }
        let ltm_ann = Amount(div_round(
            sum_ebitda.0.checked_mul(c.periods_per_year as i128).ok_or(EngineError::Overflow("ltm"))?,
            window as i128,
        )?);
        let total_debt = senior_after.add(mezz_after_pik)?;
        let ebitda_less_costs = sum_ebitda.sub(sum_other)?;
        let fixed_charges = sum_interest.add(sum_amort)?;

        let mut breaches: Vec<CovenantMetric> = Vec::new();
        let mut lockup = false;
        let mut eod = false;
        let mut cov_sweep: i128 = 0;
        for cv in covenants {
            let breached = match cv.metric {
                CovenantMetric::MaxTotalLeverage => exceeds_max(total_debt, ltm_ann, cv.threshold)?,
                CovenantMetric::MaxSeniorLeverage => exceeds_max(senior_after, ltm_ann, cv.threshold)?,
                CovenantMetric::MinInterestCoverage => below_min(sum_ebitda, sum_interest, cv.threshold)?,
                CovenantMetric::MinFixedChargeCoverage => below_min(ebitda_less_costs, fixed_charges, cv.threshold)?,
            };
            if breached {
                if !breaches.contains(&cv.metric) {
                    breaches.push(cv.metric);
                }
                match cv.action {
                    CovenantAction::LockupDistributions => lockup = true,
                    CovenantAction::EventOfDefault => eod = true,
                    CovenantAction::CashSweep(pct) => cov_sweep = cov_sweep.max(pct),
                }
            }
        }

        // 5. sweeps
        let sweep_c = excess0.mul_rate(c.senior.sweep_pct)?.min(senior_after);
        let excess1 = excess0.sub(sweep_c)?;
        let senior_after_sweep = senior_after.sub(sweep_c)?;
        let (mut cov_senior, mut cov_mezz) = (z, z);
        if cov_sweep > 0 {
            let target = excess1.mul_rate(cov_sweep)?;
            cov_senior = target.min(senior_after_sweep);
            cov_mezz = target.sub(cov_senior)?.min(mezz_after_pik);
        }
        let excess2 = excess1.sub(cov_senior)?.sub(cov_mezz)?;
        let senior_close = senior_after_sweep.sub(cov_senior)?;
        let mezz_close = mezz_after_pik.sub(cov_mezz)?;

        // 6. distribution or lockup
        let defaulted_now = eod || payment_default;
        let blocked = lockup || defaulted_now;
        let (distributed, cash_close) = if blocked { (z, excess2) } else { (excess2, z) };
        if !distributed.is_zero() {
            distributions.push((p.end, distributed));
            total_distributed = total_distributed.add(distributed)?;
        }
        ever_defaulted |= defaulted_now;

        // conservation of cash for the period
        let uses = interest_paid
            .add(amort_paid)?
            .add(sweep_c)?
            .add(cov_senior)?
            .add(cov_mezz)?
            .add(distributed)?
            .add(cash_close)?;
        if uses != avail {
            return Err(EngineError::Invariant(format!("cash does not reconcile in period ending {}", p.end)));
        }

        rows.push(PeriodRow {
            end: p.end,
            days,
            ebitda: p.ebitda,
            other_cash_costs: p.other_cash_costs,
            cash_available: avail,
            liquidity_shortfall,
            senior_open,
            senior_interest_due: interest_due,
            senior_interest_paid: interest_paid,
            senior_interest_capitalised: interest_cap,
            senior_amort_due: amort_due,
            senior_amort_paid: amort_paid,
            sweep_contractual: sweep_c,
            sweep_covenant_senior: cov_senior,
            sweep_covenant_mezz: cov_mezz,
            senior_close,
            mezz_open,
            mezz_pik: pik,
            mezz_close,
            ltm_ebitda_annualised: ltm_ann,
            total_leverage: ratio(total_debt, ltm_ann)?,
            senior_leverage: ratio(senior_after, ltm_ann)?,
            interest_coverage: ratio(sum_ebitda, sum_interest)?,
            fixed_charge_coverage: ratio(ebitda_less_costs, fixed_charges)?,
            breaches,
            lockup,
            payment_default,
            event_of_default: eod,
            distributable: excess2,
            distributed,
            cash_close,
        });

        senior = senior_close;
        mezz = mezz_close;
        cash = cash_close;
        prev_end = p.end;
    }

    // exit: repay lenders (incl. accrued PIK) from EV + retained cash; equity gets the rest
    let exit = match c.exit_enterprise_value {
        None => None,
        Some(ev) => {
            let debt = senior.add(mezz)?;
            let pool = ev.add(cash)?.max(z);
            let repaid = debt.min(pool);
            let equity = pool.sub(repaid)?;
            if !equity.is_zero() {
                distributions.push((prev_end, equity));
                total_distributed = total_distributed.add(equity)?;
            }
            Some(ExitResult {
                date: prev_end,
                enterprise_value: ev,
                debt_outstanding: debt,
                debt_repaid: repaid,
                lender_shortfall: debt.sub(repaid)?,
                equity_proceeds: equity,
            })
        }
    };

    Ok(CompanyResult { rows, distributions, exit, total_distributed, ever_defaulted })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::fmt_ratio;
    use crate::plan::{fixtures::FUND_I, Plan};

    fn d(s: &str) -> Date {
        Date::parse(s).unwrap()
    }
    fn a(s: &str) -> Amount {
        Amount::parse(s).unwrap()
    }

    fn base_company(ebitda: &str, costs: &str) -> Company {
        let ends = ["2021-04-01", "2021-07-01", "2021-10-01", "2022-01-01"];
        Company {
            name: "TargetCo".into(),
            start: d("2021-01-01"),
            periods_per_year: 4,
            opening_cash: a("0"),
            senior: Senior { principal: a("500"), cash_rate: 80_000, amort_per_period: 10_000, sweep_pct: 500_000 },
            mezz: Mezz { principal: a("100"), pik_rate: 120_000 },
            periods: ends.iter().map(|e| Period { end: d(e), ebitda: a(ebitda), other_cash_costs: a(costs) }).collect(),
            exit_enterprise_value: None,
        }
    }

    fn fund_i_covenants() -> Vec<Covenant> {
        Plan::from_json_str(FUND_I).unwrap().covenants
    }

    #[test]
    fn first_period_matches_hand_calculation() {
        let r = run_company(&base_company("40", "10"), &fund_i_covenants()).unwrap();
        let row = &r.rows[0];
        assert_eq!(row.days, 90);
        assert_eq!(row.senior_interest_due, Amount(9_863_014)); // 500 x 8% x 90/365
        assert_eq!(row.mezz_pik, Amount(2_958_904)); // 100 x 12% x 90/365
        assert_eq!(row.senior_amort_paid, a("5"));
        assert_eq!(row.cash_available, a("30"));
        assert_eq!(row.sweep_contractual, Amount(7_568_493)); // 50% of 15.136986
        assert_eq!(row.distributed, Amount(7_568_493));
        assert_eq!(row.senior_close, a("500").sub(a("5")).unwrap().sub(Amount(7_568_493)).unwrap());
        assert_eq!(row.mezz_close, a("100").add(Amount(2_958_904)).unwrap());
        assert_eq!(row.ltm_ebitda_annualised, a("160")); // 1 quarter x 4
        assert_eq!(fmt_ratio(row.total_leverage.unwrap()), "3.737243x");
        assert!(row.breaches.is_empty() && !row.lockup);
        assert_eq!(r.distributions[0], (d("2021-04-01"), Amount(7_568_493)));
    }

    #[test]
    fn mezz_pik_compounds_every_period() {
        let r = run_company(&base_company("40", "10"), &fund_i_covenants()).unwrap();
        for w in r.rows.windows(2) {
            assert_eq!(w[1].mezz_open, w[0].mezz_close);
            assert!(w[1].mezz_close > w[0].mezz_close);
            assert_eq!(w[1].mezz_close, w[1].mezz_open.add(w[1].mezz_pik).unwrap());
        }
    }

    #[test]
    fn cash_reconciles_every_period_and_in_total() {
        let r = run_company(&base_company("40", "10"), &fund_i_covenants()).unwrap();
        let mut cash_in = Amount::ZERO;
        for row in &r.rows {
            cash_in = cash_in.add(row.ebitda.sub(row.other_cash_costs).unwrap()).unwrap();
        }
        let mut uses = Amount::ZERO;
        for row in &r.rows {
            for x in [row.senior_interest_paid, row.senior_amort_paid, row.sweep_contractual, row.distributed] {
                uses = uses.add(x).unwrap();
            }
        }
        let last_cash = r.rows.last().unwrap().cash_close;
        assert_eq!(uses.add(last_cash).unwrap(), cash_in);
    }

    #[test]
    fn leverage_breach_locks_up_then_releases_on_cure() {
        let mut c = base_company("20", "0"); // LTM EBITDA 80 vs ~600 debt = 7.5x
        c.periods[3].ebitda = a("400"); // big recovery => LTM annualised EBITDA jumps
        let r = run_company(&c, &fund_i_covenants()).unwrap();
        let q1 = &r.rows[0];
        assert_eq!(q1.breaches, vec![CovenantMetric::MaxTotalLeverage]);
        assert!(q1.lockup);
        assert_eq!(q1.distributed, Amount::ZERO);
        assert!(q1.cash_close.is_positive(), "locked-up cash is retained");
        assert!(r.rows[1].lockup && r.rows[2].lockup);
        let retained_before_cure = r.rows[2].cash_close;
        let q4 = &r.rows[3];
        assert!(!q4.lockup, "cured in q4: {:?}", q4.total_leverage.map(fmt_ratio));
        assert!(q4.distributed >= retained_before_cure, "retained cash is released on cure");
        assert_eq!(q4.cash_close, Amount::ZERO);
    }

    #[test]
    fn breached_cash_sweep_covenant_diverts_excess_to_lenders() {
        let covs = vec![Covenant {
            metric: CovenantMetric::MaxTotalLeverage,
            threshold: 5_500_000,
            action: CovenantAction::CashSweep(1_000_000),
        }];
        let r = run_company(&base_company("20", "0"), &covs).unwrap();
        let q1 = &r.rows[0];
        assert!(q1.breaches.contains(&CovenantMetric::MaxTotalLeverage));
        assert!(q1.sweep_covenant_senior.is_positive());
        assert_eq!(q1.distributed, Amount::ZERO, "100% sweep leaves nothing to distribute");
        assert!(!q1.lockup);
        // senior is paid down by amort + contractual + covenant sweep
        let paid = q1.senior_amort_paid.add(q1.sweep_contractual).unwrap().add(q1.sweep_covenant_senior).unwrap();
        assert_eq!(q1.senior_close, q1.senior_open.sub(paid).unwrap());
    }

    #[test]
    fn coverage_breach_with_event_of_default_blocks_distributions() {
        let covs = vec![Covenant {
            metric: CovenantMetric::MinInterestCoverage,
            threshold: 5_000_000, // 5.0x: EBITDA 20 vs interest ~9.9 is ~2x
            action: CovenantAction::EventOfDefault,
        }];
        let r = run_company(&base_company("20", "0"), &covs).unwrap();
        assert!(r.rows[0].event_of_default);
        assert_eq!(r.total_distributed, Amount::ZERO);
        assert!(r.ever_defaulted);
        assert_eq!(fmt_ratio(r.rows[0].interest_coverage.unwrap()), "2.027778x");
        // 20 / 9.863014
    }

    #[test]
    fn unpaid_interest_capitalises_and_flags_payment_default() {
        let r = run_company(&base_company("5", "0"), &fund_i_covenants()).unwrap();
        let q1 = &r.rows[0];
        assert!(q1.payment_default);
        assert_eq!(q1.senior_interest_paid, a("5"));
        assert_eq!(q1.senior_interest_capitalised, Amount(9_863_014 - 5_000_000));
        assert_eq!(q1.senior_amort_paid, Amount::ZERO);
        assert_eq!(q1.senior_close, a("500").add(q1.senior_interest_capitalised).unwrap());
        assert_eq!(r.total_distributed, Amount::ZERO);
    }

    #[test]
    fn operating_loss_beyond_cash_is_a_liquidity_shortfall() {
        let r = run_company(&base_company("-3", "2"), &fund_i_covenants()).unwrap();
        assert_eq!(r.rows[0].liquidity_shortfall, a("5"));
        assert!(r.rows[0].payment_default);
    }

    #[test]
    fn exit_repays_lenders_then_pays_equity() {
        let mut c = base_company("40", "10");
        c.exit_enterprise_value = Some(a("900"));
        let r = run_company(&c, &fund_i_covenants()).unwrap();
        let last = r.rows.last().unwrap();
        let debt = last.senior_close.add(last.mezz_close).unwrap();
        let ex = r.exit.as_ref().unwrap();
        assert_eq!(ex.debt_outstanding, debt);
        assert_eq!(ex.debt_repaid, debt);
        assert_eq!(ex.lender_shortfall, Amount::ZERO);
        assert_eq!(ex.equity_proceeds, a("900").sub(debt).unwrap());
        let (date, amt) = *r.distributions.last().unwrap();
        assert_eq!((date, amt), (d("2022-01-01"), ex.equity_proceeds));
    }

    #[test]
    fn underwater_exit_leaves_lenders_short_and_equity_empty() {
        let mut c = base_company("40", "10");
        c.exit_enterprise_value = Some(a("300"));
        let r = run_company(&c, &fund_i_covenants()).unwrap();
        let ex = r.exit.unwrap();
        assert_eq!(ex.equity_proceeds, Amount::ZERO);
        assert_eq!(ex.debt_repaid, a("300"));
        assert_eq!(ex.lender_shortfall, ex.debt_outstanding.sub(a("300")).unwrap());
    }

    #[test]
    fn rejects_bad_inputs() {
        let mut c = base_company("40", "10");
        c.periods.swap(0, 1);
        assert!(run_company(&c, &[]).is_err());
        let mut c = base_company("40", "10");
        c.senior.principal = a("-1");
        assert!(run_company(&c, &[]).is_err());
        let mut c = base_company("40", "10");
        c.periods.clear();
        assert!(run_company(&c, &[]).is_err());
        let mut c = base_company("40", "10");
        c.senior.sweep_pct = 2_000_000;
        assert!(run_company(&c, &[]).is_err());
    }
}
