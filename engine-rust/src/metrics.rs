//! LP performance metrics from a fund report: DPI, RVPI, TVPI, gross MOIC,
//! and net / gross XIRR. Ratios are [`SCALE`](crate::fixed::SCALE)d integers.

use crate::date::Date;
use crate::error::Result;
use crate::fixed::{ratio, Amount};
use crate::waterfall::FundReport;
use crate::xirr::{xirr, Xirr};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub paid_in: Amount,
    /// LP cash received: distributions plus any clawback recovered from escrow.
    pub lp_distributions: Amount,
    /// Net LP value of the unrealised portfolio (deemed liquidation after carry).
    pub residual_lp_value: Amount,
    pub dpi: Option<i128>,
    pub rvpi: Option<i128>,
    pub tvpi: Option<i128>,
    /// (gross distributions + gross residual NAV) / paid-in, before any carry.
    pub gross_moic: Option<i128>,
    pub net_irr: Option<Xirr>,
    pub gross_irr: Option<Xirr>,
}

pub fn compute(r: &FundReport) -> Result<Metrics> {
    let lp_dist = r.lp_distributions.add(r.settlement.from_escrow)?;
    let dpi = ratio(lp_dist, r.paid_in)?;
    let rvpi = ratio(r.residual_lp_value, r.paid_in)?;
    let tvpi = ratio(lp_dist.add(r.residual_lp_value)?, r.paid_in)?;
    let gross_moic = ratio(r.gross_distributions.add(r.residual_gross)?, r.paid_in)?;

    let mut net: Vec<(Date, Amount)> = r.lp_flows.clone();
    if r.residual_lp_value.is_positive() {
        net.push((r.as_of, r.residual_lp_value));
    }

    let mut gross: Vec<(Date, Amount)> = r.lp_flows.iter().copied().filter(|(_, a)| a.is_negative()).collect();
    for (_, al) in &r.allocations {
        gross.push((al.date, al.amount));
    }
    if r.residual_gross.is_positive() {
        gross.push((r.as_of, r.residual_gross));
    }

    Ok(Metrics {
        paid_in: r.paid_in,
        lp_distributions: lp_dist,
        residual_lp_value: r.residual_lp_value,
        dpi,
        rvpi,
        tvpi,
        gross_moic,
        net_irr: xirr(&net)?,
        gross_irr: xirr(&gross)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::fmt_ratio;
    use crate::plan::{fixtures::FUND_I, Plan};
    use crate::waterfall::{run_fund, Flow, FlowKind, FundInput, Residual};

    fn d(s: &str) -> Date {
        Date::parse(s).unwrap()
    }
    fn a(s: &str) -> Amount {
        Amount::parse(s).unwrap()
    }

    #[test]
    fn fund_i_metrics_match_hand_calculation() {
        let plan = Plan::from_json_str(FUND_I).unwrap();
        let input = FundInput {
            flows: vec![
                Flow { date: d("2021-01-01"), kind: FlowKind::Contribution, amount: a("100"), deal: None },
                Flow { date: d("2023-01-01"), kind: FlowKind::Distribution, amount: a("150"), deal: None },
            ],
            ..FundInput::default()
        };
        let r = run_fund(&plan, &input).unwrap();
        let m = compute(&r).unwrap();
        assert_eq!(fmt_ratio(m.dpi.unwrap()), "1.400000x"); // 140 / 100
        assert_eq!(fmt_ratio(m.tvpi.unwrap()), "1.400000x");
        assert_eq!(fmt_ratio(m.gross_moic.unwrap()), "1.500000x");
        assert_eq!(m.rvpi, Some(0));
        // net IRR: 1.4^(1/2)-1 over 730 days = 1.4^(365/730... ) = sqrt(1.4)-1 = 18.3216%
        let net = m.net_irr.unwrap();
        assert!((net.rate_q12 - 183_215_956_620).abs() <= 100, "{}", net.rate_q12);
        // gross IRR: sqrt(1.5)-1 = 22.4745%
        let gross = m.gross_irr.unwrap();
        assert!((gross.rate_q12 - 224_744_871_392).abs() <= 100, "{}", gross.rate_q12);
        assert!(gross.rate_q12 > net.rate_q12, "carry must create drag");
    }

    #[test]
    fn tvpi_includes_residual_value_after_carry() {
        let plan = Plan::from_json_str(FUND_I).unwrap();
        let input = FundInput {
            flows: vec![Flow { date: d("2021-01-01"), kind: FlowKind::Contribution, amount: a("100"), deal: None }],
            as_of: Some(d("2023-01-01")),
            residuals: vec![Residual { deal: None, nav: a("150") }],
        };
        let m = compute(&run_fund(&plan, &input).unwrap()).unwrap();
        assert_eq!(m.dpi, Some(0));
        assert_eq!(fmt_ratio(m.rvpi.unwrap()), "1.400000x");
        assert_eq!(fmt_ratio(m.tvpi.unwrap()), "1.400000x");
    }

    #[test]
    fn zero_paid_in_gives_no_ratios() {
        let z = Amount::ZERO;
        assert_eq!(ratio(a("5"), z).unwrap(), None);
    }
}
