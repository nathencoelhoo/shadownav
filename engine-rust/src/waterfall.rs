//! LP / GP distribution waterfall: one stateful ledger per waterfall scope
//! (whole fund for European carry, one per deal for American carry), plus the
//! fund runner that settles the GP clawback.
//!
//! Conventions
//! * Preferred return accrues ACT/365 on `unreturned capital (+ capitalised
//!   pref when Compounded)`. Compounded pref capitalises on each anniversary
//!   of the ledger's inception; Simple pref never capitalises.
//! * Same-day events are processed contributions first, then distributions.
//! * Every allocation is conservation-checked to the micro-unit.

use crate::date::Date;
use crate::error::{EngineError, Result};
use crate::fixed::{div_round, Amount, SCALE};
use crate::plan::{Compounding, Plan, Structure, Tier};
use std::collections::BTreeMap;

// ------------------------------------------------------------- allocations

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allocation {
    pub date: Date,
    pub amount: Amount,
    pub roc: Amount,
    pub pref: Amount,
    pub catchup_lp: Amount,
    pub catchup_gp: Amount,
    pub split_lp: Amount,
    pub split_gp: Amount,
    /// Portion of GP carry withheld into the clawback escrow.
    pub escrow: Amount,
}

impl Allocation {
    fn new(date: Date, amount: Amount) -> Allocation {
        let z = Amount::ZERO;
        Allocation { date, amount, roc: z, pref: z, catchup_lp: z, catchup_gp: z, split_lp: z, split_gp: z, escrow: z }
    }

    pub fn lp_total(&self) -> Result<Amount> {
        self.roc.add(self.pref)?.add(self.catchup_lp)?.add(self.split_lp)
    }

    pub fn gp_carry_gross(&self) -> Result<Amount> {
        self.catchup_gp.add(self.split_gp)
    }

    pub fn gp_paid(&self) -> Result<Amount> {
        self.gp_carry_gross()?.sub(self.escrow)
    }

    fn check(&self) -> Result<()> {
        let total = self.lp_total()?.add(self.gp_carry_gross()?)?;
        if total != self.amount {
            return Err(EngineError::Invariant(format!(
                "allocation on {} sums to {} but distribution is {}",
                self.date, total, self.amount
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub paid_in: Amount,
    pub unreturned_capital: Amount,
    pub pref_outstanding: Amount,
    pub lp_distributed: Amount,
    pub gp_carry_gross: Amount,
    pub escrow_balance: Amount,
}

// -------------------------------------------------------------- the ledger

#[derive(Clone, Debug)]
pub struct Waterfall {
    plan: Plan,
    inception: Date,
    last: Date,
    paid_in: Amount,
    unreturned: Amount,
    pref_cap: Amount,
    pref_acc: Amount,
    /// Cumulative profit distributed to LPs (pref + LP share of catch-up and split).
    lp_profit: Amount,
    /// Cumulative gross GP carry.
    gp_carry: Amount,
    escrow: Amount,
    lp_distributed: Amount,
}

fn accrue_interest(base: Amount, rate: i128, days: i64) -> Result<Amount> {
    let num = base
        .0
        .checked_mul(rate)
        .and_then(|x| x.checked_mul(days as i128))
        .ok_or(EngineError::Overflow("pref accrual"))?;
    Ok(Amount(div_round(num, 365 * SCALE)?))
}

impl Waterfall {
    pub fn new(plan: &Plan, inception: Date) -> Waterfall {
        let z = Amount::ZERO;
        Waterfall {
            plan: plan.clone(),
            inception,
            last: inception,
            paid_in: z,
            unreturned: z,
            pref_cap: z,
            pref_acc: z,
            lp_profit: z,
            gp_carry: z,
            escrow: z,
            lp_distributed: z,
        }
    }

    pub fn last_date(&self) -> Date {
        self.last
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        Ok(Snapshot {
            paid_in: self.paid_in,
            unreturned_capital: self.unreturned,
            pref_outstanding: self.pref_cap.add(self.pref_acc)?,
            lp_distributed: self.lp_distributed,
            gp_carry_gross: self.gp_carry,
            escrow_balance: self.escrow,
        })
    }

    fn next_anniversary(&self, after: Date) -> Date {
        let mut k = 1;
        loop {
            let a = self.inception.add_years(k);
            if a > after {
                return a;
            }
            k += 1;
        }
    }

    /// Advance the accrual clock to `date`.
    pub fn accrue_to(&mut self, date: Date) -> Result<()> {
        if date < self.last {
            return Err(EngineError::Input(format!("event dated {} precedes ledger date {}", date, self.last)));
        }
        if let Some((rate, comp)) = self.plan.pref() {
            let mut cursor = self.last;
            while cursor < date {
                let anniv = self.next_anniversary(cursor);
                let end = if anniv < date { anniv } else { date };
                let base = match comp {
                    Compounding::Compounded => self.unreturned.add(self.pref_cap)?,
                    Compounding::Simple => self.unreturned,
                };
                let interest = accrue_interest(base, rate, end.days_since(cursor))?;
                self.pref_acc = self.pref_acc.add(interest)?;
                cursor = end;
                if end == anniv && comp == Compounding::Compounded {
                    self.pref_cap = self.pref_cap.add(self.pref_acc)?;
                    self.pref_acc = Amount::ZERO;
                }
            }
        }
        self.last = date;
        Ok(())
    }

    pub fn contribute(&mut self, date: Date, amount: Amount) -> Result<()> {
        if !amount.is_positive() {
            return Err(EngineError::Input("capital call must be positive".into()));
        }
        self.accrue_to(date)?;
        self.unreturned = self.unreturned.add(amount)?;
        self.paid_in = self.paid_in.add(amount)?;
        Ok(())
    }

    pub fn distribute(&mut self, date: Date, amount: Amount) -> Result<Allocation> {
        if amount.is_negative() {
            return Err(EngineError::Input("distribution must not be negative".into()));
        }
        self.accrue_to(date)?;
        let mut a = Allocation::new(date, amount);
        let mut rem = amount;
        let tiers = self.plan.tiers.clone();
        for tier in tiers {
            match tier {
                Tier::ReturnOfCapital => {
                    let pay = rem.min(self.unreturned);
                    self.unreturned = self.unreturned.sub(pay)?;
                    a.roc = pay;
                    rem = rem.sub(pay)?;
                }
                Tier::PreferredReturn { .. } => {
                    let owed = self.pref_cap.add(self.pref_acc)?;
                    let pay = rem.min(owed);
                    let from_cap = pay.min(self.pref_cap);
                    self.pref_cap = self.pref_cap.sub(from_cap)?;
                    self.pref_acc = self.pref_acc.sub(pay.sub(from_cap)?)?;
                    a.pref = pay;
                    self.lp_profit = self.lp_profit.add(pay)?;
                    rem = rem.sub(pay)?;
                }
                Tier::GPCatchUp { gp_share, target_carry } => {
                    if rem.is_positive() && gp_share > target_carry {
                        // GP is behind target when  t*L - (1-t)*G > 0.
                        // Distribution X that closes the gap solves
                        //   (G + g*X) = t * (L + G + X)  =>  X = (t*L - (1-t)*G) / (g - t)
                        let lhs =
                            target_carry.checked_mul(self.lp_profit.0).ok_or(EngineError::Overflow("catch-up"))?;
                        let rhs = (SCALE - target_carry)
                            .checked_mul(self.gp_carry.0)
                            .ok_or(EngineError::Overflow("catch-up"))?;
                        let num = lhs - rhs;
                        if num > 0 {
                            let need = Amount(div_round(num, gp_share - target_carry)?);
                            let x = rem.min(need);
                            let gp_part = x.mul_rate(gp_share)?;
                            let lp_part = x.sub(gp_part)?;
                            a.catchup_gp = gp_part;
                            a.catchup_lp = lp_part;
                            self.gp_carry = self.gp_carry.add(gp_part)?;
                            self.lp_profit = self.lp_profit.add(lp_part)?;
                            rem = rem.sub(x)?;
                        }
                    }
                }
                Tier::CarriedInterestSplit { gp, .. } => {
                    let g = rem.mul_rate(gp)?;
                    let l = rem.sub(g)?;
                    a.split_gp = g;
                    a.split_lp = l;
                    self.gp_carry = self.gp_carry.add(g)?;
                    self.lp_profit = self.lp_profit.add(l)?;
                    rem = Amount::ZERO;
                }
                Tier::ClawbackEscrow { holdback } => {
                    let held = a.gp_carry_gross()?.mul_rate(holdback)?;
                    a.escrow = held;
                    self.escrow = self.escrow.add(held)?;
                }
            }
        }
        if !rem.is_zero() {
            return Err(EngineError::Invariant("undistributed remainder after final tier".into()));
        }
        a.check()?;
        self.lp_distributed = self.lp_distributed.add(a.lp_total()?)?;
        Ok(a)
    }

    /// What a distribution of `amount` on `date` *would* allocate, without
    /// mutating this ledger. Used for carry crystallisation and residual NAV.
    pub fn deemed_distribution(&self, date: Date, amount: Amount) -> Result<Allocation> {
        self.clone().distribute(date, amount)
    }
}

// --------------------------------------------------------------- fund runner

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowKind {
    Contribution,
    Distribution,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    pub date: Date,
    pub kind: FlowKind,
    pub amount: Amount,
    pub deal: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Residual {
    pub deal: Option<String>,
    /// Gross asset NAV (before carry) at `as_of`.
    pub nav: Amount,
}

#[derive(Clone, Debug, Default)]
pub struct FundInput {
    pub flows: Vec<Flow>,
    pub as_of: Option<Date>,
    pub residuals: Vec<Residual>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settlement {
    pub date: Date,
    pub carry_paid_gross: Amount,
    pub carry_entitled: Amount,
    pub clawback_due: Amount,
    pub from_escrow: Amount,
    /// Part of the clawback the escrow cannot cover (GP direct obligation).
    pub gp_shortfall: Amount,
    pub escrow_released_to_gp: Amount,
}

#[derive(Clone, Debug)]
pub struct FundReport {
    pub allocations: Vec<(Option<String>, Allocation)>,
    pub paid_in: Amount,
    pub gross_distributions: Amount,
    pub lp_distributions: Amount,
    pub gp_carry_gross: Amount,
    pub escrow_held: Amount,
    pub gp_paid_net: Amount,
    pub unreturned_capital: Amount,
    pub pref_outstanding: Amount,
    pub settlement: Settlement,
    pub as_of: Date,
    pub residual_gross: Amount,
    pub residual_lp_value: Amount,
    pub residual_gp_carry: Amount,
    /// LP net cash flows: -contributions, +LP distributions, +clawback from escrow.
    pub lp_flows: Vec<(Date, Amount)>,
}

/// Stateful fund: pooled ledger (European) or one ledger per deal (American).
#[derive(Clone, Debug)]
pub struct Fund {
    plan: Plan,
    pooled: Option<Waterfall>,
    deals: BTreeMap<String, Waterfall>,
    history: Vec<Flow>,
    allocations: Vec<(Option<String>, Allocation)>,
    lp_flows: Vec<(Date, Amount)>,
    gross_distributions: Amount,
}

impl Fund {
    pub fn new(plan: &Plan) -> Fund {
        Fund {
            plan: plan.clone(),
            pooled: None,
            deals: BTreeMap::new(),
            history: Vec::new(),
            allocations: Vec::new(),
            lp_flows: Vec::new(),
            gross_distributions: Amount::ZERO,
        }
    }

    fn ledger_mut(&mut self, deal: Option<&str>, date: Date, create: bool) -> Result<&mut Waterfall> {
        match self.plan.structure {
            Structure::European => {
                if self.pooled.is_none() {
                    if !create {
                        return Err(EngineError::Input("distribution before the first capital call".into()));
                    }
                    self.pooled = Some(Waterfall::new(&self.plan, date));
                }
                Ok(self.pooled.as_mut().expect("pooled ledger exists"))
            }
            Structure::American => {
                let id = deal.ok_or_else(|| {
                    EngineError::Input("American (deal-by-deal) carry requires a 'deal' on every flow".into())
                })?;
                if !self.deals.contains_key(id) {
                    if !create {
                        return Err(EngineError::Input(format!(
                            "distribution for deal '{id}' before its first capital call"
                        )));
                    }
                    self.deals.insert(id.to_string(), Waterfall::new(&self.plan, date));
                }
                Ok(self.deals.get_mut(id).expect("deal ledger exists"))
            }
        }
    }

    fn ledger(&self, deal: Option<&str>) -> Result<&Waterfall> {
        match self.plan.structure {
            Structure::European => {
                self.pooled.as_ref().ok_or_else(|| EngineError::Input("no capital has been called yet".into()))
            }
            Structure::American => {
                let id = deal.ok_or_else(|| EngineError::Input("American carry requires a deal id".into()))?;
                self.deals.get(id).ok_or_else(|| EngineError::Input(format!("unknown deal '{id}'")))
            }
        }
    }

    pub fn contribute(&mut self, date: Date, amount: Amount, deal: Option<&str>) -> Result<()> {
        self.ledger_mut(deal, date, true)?.contribute(date, amount)?;
        self.lp_flows.push((date, amount.neg()?));
        self.history.push(Flow { date, kind: FlowKind::Contribution, amount, deal: deal.map(String::from) });
        Ok(())
    }

    pub fn distribute(&mut self, date: Date, amount: Amount, deal: Option<&str>) -> Result<Allocation> {
        let alloc = self.ledger_mut(deal, date, false)?.distribute(date, amount)?;
        self.gross_distributions = self.gross_distributions.add(amount)?;
        let lp = alloc.lp_total()?;
        if !lp.is_zero() {
            self.lp_flows.push((date, lp));
        }
        self.history.push(Flow { date, kind: FlowKind::Distribution, amount, deal: deal.map(String::from) });
        self.allocations.push((deal.map(String::from), alloc.clone()));
        Ok(alloc)
    }

    /// Hypothetical liquidation of `nav` of one asset (or the whole fund for
    /// European carry) on `date`; the real ledger is untouched.
    pub fn deemed_sale(&self, date: Date, deal: Option<&str>, nav: Amount) -> Result<Allocation> {
        self.ledger(deal)?.deemed_distribution(date, nav)
    }

    fn totals(&self) -> Result<Snapshot> {
        let mut t = Snapshot {
            paid_in: Amount::ZERO,
            unreturned_capital: Amount::ZERO,
            pref_outstanding: Amount::ZERO,
            lp_distributed: Amount::ZERO,
            gp_carry_gross: Amount::ZERO,
            escrow_balance: Amount::ZERO,
        };
        let ledgers: Vec<&Waterfall> = match self.plan.structure {
            Structure::European => self.pooled.iter().collect(),
            Structure::American => self.deals.values().collect(),
        };
        for w in ledgers {
            let s = w.snapshot()?;
            t.paid_in = t.paid_in.add(s.paid_in)?;
            t.unreturned_capital = t.unreturned_capital.add(s.unreturned_capital)?;
            t.pref_outstanding = t.pref_outstanding.add(s.pref_outstanding)?;
            t.lp_distributed = t.lp_distributed.add(s.lp_distributed)?;
            t.gp_carry_gross = t.gp_carry_gross.add(s.gp_carry_gross)?;
            t.escrow_balance = t.escrow_balance.add(s.escrow_balance)?;
        }
        Ok(t)
    }

    /// Whole-fund carry entitlement on the same cash flows (European replay).
    fn entitled_carry(&self, realised: &Snapshot) -> Result<Amount> {
        if self.plan.structure == Structure::European {
            return Ok(realised.gp_carry_gross);
        }
        let first = match self.history.iter().find(|f| f.kind == FlowKind::Contribution) {
            Some(f) => f.date,
            None => return Ok(Amount::ZERO),
        };
        let mut reference = Waterfall::new(&self.plan, first);
        for f in &self.history {
            match f.kind {
                FlowKind::Contribution => reference.contribute(f.date, f.amount)?,
                FlowKind::Distribution => {
                    reference.distribute(f.date, f.amount)?;
                }
            }
        }
        Ok(reference.snapshot()?.gp_carry_gross)
    }

    pub fn finish(mut self, as_of: Option<Date>, residuals: &[Residual]) -> Result<FundReport> {
        let last_flow =
            self.history.last().map(|f| f.date).ok_or_else(|| EngineError::Input("fund has no cash flows".into()))?;
        let as_of = as_of.unwrap_or(last_flow);
        if as_of < last_flow {
            return Err(EngineError::Input(format!("as_of {as_of} precedes the last cash flow {last_flow}")));
        }

        let realised = self.totals()?;
        let entitled = self.entitled_carry(&realised)?;
        let due = realised.gp_carry_gross.sub(entitled)?.max(Amount::ZERO);
        let from_escrow = due.min(realised.escrow_balance);
        let settlement = Settlement {
            date: last_flow,
            carry_paid_gross: realised.gp_carry_gross,
            carry_entitled: entitled,
            clawback_due: due,
            from_escrow,
            gp_shortfall: due.sub(from_escrow)?,
            escrow_released_to_gp: realised.escrow_balance.sub(from_escrow)?,
        };
        if !from_escrow.is_zero() {
            self.lp_flows.push((last_flow, from_escrow));
        }

        // Residual (unrealised) value: deemed liquidation at as_of.
        let mut residual_gross = Amount::ZERO;
        let mut residual_lp = Amount::ZERO;
        let mut residual_gp = Amount::ZERO;
        for r in residuals {
            let alloc = self.deemed_sale(as_of, r.deal.as_deref(), r.nav)?;
            residual_gross = residual_gross.add(r.nav)?;
            residual_lp = residual_lp.add(alloc.lp_total()?)?;
            residual_gp = residual_gp.add(alloc.gp_carry_gross()?)?;
        }

        let gp_paid_net = realised.gp_carry_gross.sub(realised.escrow_balance)?;
        Ok(FundReport {
            allocations: self.allocations,
            paid_in: realised.paid_in,
            gross_distributions: self.gross_distributions,
            lp_distributions: realised.lp_distributed,
            gp_carry_gross: realised.gp_carry_gross,
            escrow_held: realised.escrow_balance,
            gp_paid_net,
            unreturned_capital: realised.unreturned_capital,
            pref_outstanding: realised.pref_outstanding,
            settlement,
            as_of,
            residual_gross,
            residual_lp_value: residual_lp,
            residual_gp_carry: residual_gp,
            lp_flows: self.lp_flows,
        })
    }
}

/// Convenience: run a complete set of cash flows through a fresh fund.
pub fn run_fund(plan: &Plan, input: &FundInput) -> Result<FundReport> {
    let mut flows = input.flows.clone();
    // Stable sort: chronological, contributions before distributions on a tie.
    flows.sort_by_key(|f| (f.date, f.kind == FlowKind::Distribution));
    let mut fund = Fund::new(plan);
    for f in &flows {
        match f.kind {
            FlowKind::Contribution => fund.contribute(f.date, f.amount, f.deal.as_deref())?,
            FlowKind::Distribution => {
                fund.distribute(f.date, f.amount, f.deal.as_deref())?;
            }
        }
    }
    fund.finish(input.as_of, &input.residuals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::fixtures::{FUND_I, FUND_II};

    fn d(s: &str) -> Date {
        Date::parse(s).unwrap()
    }
    fn a(s: &str) -> Amount {
        Amount::parse(s).unwrap()
    }
    fn flow(date: &str, kind: FlowKind, amt: &str, deal: Option<&str>) -> Flow {
        Flow { date: d(date), kind, amount: a(amt), deal: deal.map(String::from) }
    }
    fn plan_i() -> Plan {
        Plan::from_json_str(FUND_I).unwrap()
    }

    #[test]
    fn european_full_waterfall_matches_hand_calculation() {
        // 100 called 2021-01-01; 150 distributed 2023-01-01 (two full, non-leap years).
        // pref: y1 = 8.00, y2 = 108 * 8% = 8.64  => 16.64
        // catch-up: GP takes 25% of pref = 4.16; remaining 29.20 splits 80/20.
        let mut w = Waterfall::new(&plan_i(), d("2021-01-01"));
        w.contribute(d("2021-01-01"), a("100")).unwrap();
        let al = w.distribute(d("2023-01-01"), a("150")).unwrap();
        assert_eq!(al.roc, a("100"));
        assert_eq!(al.pref, a("16.64"));
        assert_eq!(al.catchup_gp, a("4.16"));
        assert_eq!(al.catchup_lp, a("0"));
        assert_eq!(al.split_gp, a("5.84"));
        assert_eq!(al.split_lp, a("23.36"));
        assert_eq!(al.gp_carry_gross().unwrap(), a("10"));
        assert_eq!(al.escrow, a("1.5"));
        assert_eq!(al.gp_paid().unwrap(), a("8.5"));
        assert_eq!(al.lp_total().unwrap(), a("140"));
        // GP carry is exactly 20% of the 50 of profit.
        assert_eq!(al.gp_carry_gross().unwrap().0 * 5, a("50").0);
    }

    #[test]
    fn partial_distribution_stays_inside_the_catch_up() {
        let mut w = Waterfall::new(&plan_i(), d("2021-01-01"));
        w.contribute(d("2021-01-01"), a("100")).unwrap();
        // 118: ROC 100, pref 16.64, only 1.36 left for catch-up (needs 4.16)
        let al = w.distribute(d("2023-01-01"), a("118")).unwrap();
        assert_eq!(al.pref, a("16.64"));
        assert_eq!(al.catchup_gp, a("1.36"));
        assert_eq!(al.split_gp, a("0"));
        // A later distribution finishes the catch-up (needs 2.80 more) then splits.
        let al2 = w.distribute(d("2023-01-01"), a("10")).unwrap();
        assert_eq!(al2.catchup_gp, a("2.8"));
        assert_eq!(al2.split_gp, a("1.44")); // 20% of the remaining 7.20
        assert_eq!(al2.split_lp, a("5.76"));
    }

    #[test]
    fn nothing_but_capital_back_means_no_carry() {
        let mut w = Waterfall::new(&plan_i(), d("2021-01-01"));
        w.contribute(d("2021-01-01"), a("100")).unwrap();
        let al = w.distribute(d("2021-06-01"), a("60")).unwrap();
        assert_eq!(al.roc, a("60"));
        assert_eq!(al.gp_carry_gross().unwrap(), a("0"));
        assert_eq!(al.escrow, a("0"));
    }

    #[test]
    fn compounding_capitalises_on_anniversaries_only() {
        let mut w = Waterfall::new(&plan_i(), d("2021-01-01"));
        w.contribute(d("2021-01-01"), a("100")).unwrap();
        w.accrue_to(d("2022-01-01")).unwrap();
        assert_eq!(w.snapshot().unwrap().pref_outstanding, a("8"));
        w.accrue_to(d("2023-01-01")).unwrap();
        assert_eq!(w.snapshot().unwrap().pref_outstanding, a("16.64"));
    }

    #[test]
    fn simple_pref_never_compounds() {
        let p = Plan::from_json_str(FUND_II).unwrap();
        let mut w = Waterfall::new(&p, d("2021-01-01"));
        w.contribute(d("2021-01-01"), a("100")).unwrap();
        w.accrue_to(d("2023-01-01")).unwrap();
        assert_eq!(w.snapshot().unwrap().pref_outstanding, a("15")); // 7.5% x 2y, no compounding
    }

    #[test]
    fn events_may_not_travel_back_in_time() {
        let mut w = Waterfall::new(&plan_i(), d("2021-01-01"));
        w.contribute(d("2021-06-01"), a("10")).unwrap();
        assert!(w.contribute(d("2021-05-01"), a("1")).is_err());
        assert!(w.distribute(d("2021-05-01"), a("1")).is_err());
    }

    #[test]
    fn deemed_distribution_does_not_mutate() {
        let mut w = Waterfall::new(&plan_i(), d("2021-01-01"));
        w.contribute(d("2021-01-01"), a("100")).unwrap();
        let before = w.snapshot().unwrap();
        let al = w.deemed_distribution(d("2023-01-01"), a("150")).unwrap();
        assert_eq!(al.gp_carry_gross().unwrap(), a("10"));
        assert_eq!(w.snapshot().unwrap(), before);
        assert_eq!(w.last_date(), d("2021-01-01"));
    }

    #[test]
    fn american_clawback_is_settled_against_the_escrow() {
        // Fund II: 7.5% simple pref, 50% -> 20% catch-up, 80/20, 20% escrow.
        // Deal A: 100 -> 200 (carry 20.00, escrow 4.00).  Deal B: 100 -> 20 (loss).
        // Whole-fund entitlement on 200 in / 220 out is only 2.50.
        let p = Plan::from_json_str(FUND_II).unwrap();
        let input = FundInput {
            flows: vec![
                flow("2021-01-01", FlowKind::Contribution, "100", Some("A")),
                flow("2021-01-01", FlowKind::Contribution, "100", Some("B")),
                flow("2022-01-01", FlowKind::Distribution, "200", Some("A")),
                flow("2022-01-01", FlowKind::Distribution, "20", Some("B")),
            ],
            ..FundInput::default()
        };
        let r = run_fund(&p, &input).unwrap();
        assert_eq!(r.gp_carry_gross, a("20"));
        assert_eq!(r.escrow_held, a("4"));
        let s = &r.settlement;
        assert_eq!(s.carry_entitled, a("2.5"));
        assert_eq!(s.clawback_due, a("17.5"));
        assert_eq!(s.from_escrow, a("4"));
        assert_eq!(s.gp_shortfall, a("13.5"));
        assert_eq!(s.escrow_released_to_gp, a("0"));
        // LP flows: -200 in, +180 (A) +20 (B), +4 clawed back from escrow.
        let net: i128 = r.lp_flows.iter().map(|(_, x)| x.0).sum();
        assert_eq!(net, a("4").0 + a("180").0 + a("20").0 - a("200").0);
    }

    #[test]
    fn american_requires_deal_ids_and_european_ignores_them() {
        let p2 = Plan::from_json_str(FUND_II).unwrap();
        let no_deal =
            FundInput { flows: vec![flow("2021-01-01", FlowKind::Contribution, "10", None)], ..FundInput::default() };
        assert!(run_fund(&p2, &no_deal).is_err());
        let tagged = FundInput {
            flows: vec![
                flow("2021-01-01", FlowKind::Contribution, "100", Some("A")),
                flow("2023-01-01", FlowKind::Distribution, "150", Some("A")),
            ],
            ..FundInput::default()
        };
        assert!(run_fund(&plan_i(), &tagged).is_ok());
    }

    #[test]
    fn distribution_before_any_capital_is_rejected() {
        let input =
            FundInput { flows: vec![flow("2021-01-01", FlowKind::Distribution, "10", None)], ..FundInput::default() };
        assert!(run_fund(&plan_i(), &input).is_err());
    }

    #[test]
    fn european_residual_is_valued_by_deemed_liquidation() {
        let input = FundInput {
            flows: vec![flow("2021-01-01", FlowKind::Contribution, "100", None)],
            as_of: Some(d("2023-01-01")),
            residuals: vec![Residual { deal: None, nav: a("150") }],
        };
        let r = run_fund(&plan_i(), &input).unwrap();
        assert_eq!(r.residual_gross, a("150"));
        assert_eq!(r.residual_lp_value, a("140"));
        assert_eq!(r.residual_gp_carry, a("10"));
    }

    /// xorshift64*: deterministic pseudo-randomness without any dependency.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    #[test]
    fn property_conservation_and_carry_cap_over_random_histories() {
        let plan = plan_i();
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _case in 0..300 {
            let mut w = Waterfall::new(&plan, d("2020-01-01"));
            let mut day = d("2020-01-01").0;
            let mut n_dist = 0i128;
            let mut total_in = 0i128;
            let mut total_out = 0i128;
            let mut lp = 0i128;
            let mut gp = 0i128;
            let mut esc = 0i128;
            for step in 0..(3 + rng.below(12)) {
                day += 1 + rng.below(400) as i64;
                let amt = Amount(((1 + rng.below(500)) as i128) * 1_000_000 + rng.below(1_000_000) as i128);
                if step == 0 || rng.below(3) == 0 {
                    w.contribute(Date(day), amt).unwrap();
                    total_in += amt.0;
                } else {
                    let al = w.distribute(Date(day), amt).unwrap(); // conservation checked inside
                    n_dist += 1;
                    total_out += amt.0;
                    lp += al.lp_total().unwrap().0;
                    gp += al.gp_carry_gross().unwrap().0;
                    esc += al.escrow.0;
                    assert!(al.escrow.0 <= al.gp_carry_gross().unwrap().0);
                    for part in [al.roc, al.pref, al.catchup_lp, al.catchup_gp, al.split_lp, al.split_gp, al.escrow] {
                        assert!(part.0 >= 0);
                    }
                }
            }
            let s = w.snapshot().unwrap();
            assert_eq!(lp + gp, total_out);
            assert_eq!(s.lp_distributed.0, lp);
            assert_eq!(s.gp_carry_gross.0, gp);
            assert_eq!(s.escrow_balance.0, esc);
            assert!(s.unreturned_capital.0 >= 0 && s.unreturned_capital.0 <= total_in);
            // Once capital is fully returned, carry never exceeds 20% of profit
            // distributed so far (up to per-distribution rounding).
            if s.unreturned_capital.is_zero() && total_out > total_in {
                let profit = total_out - total_in;
                assert!(gp * 5 <= profit + 5 * (n_dist + 2) * 3, "carry {gp} vs profit {profit}");
            }
        }
    }
}
