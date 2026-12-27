//! Scenario file -> engine run -> report. A scenario describes the cash flows
//! and (optionally) a portfolio company and a continuation transaction.
//! Amounts are decimal strings ("1234.50"), percentages decimal strings
//! ("8.0"), dates ISO strings; no JSON float ever appears.

use crate::continuation::{self, Election, LpPosition, Transaction};
use crate::date::Date;
use crate::error::{EngineError, Result};
use crate::fixed::{fmt_ratio, parse_percent, Amount};
use crate::json::{self, Json};
use crate::lbo::{self, Company, Mezz, Period, Senior};
use crate::metrics::{self, Metrics};
use crate::plan::{Plan, Structure};
use crate::waterfall::{run_fund, Flow, FlowKind, Fund, FundInput, FundReport, Residual};
use crate::xirr::Xirr;

pub const REPORT_SCHEMA: &str = "shadownav.report/1";

fn amt(j: &Json, key: &str) -> Result<Amount> {
    Amount::parse(j.req(key)?.as_str()?)
}
fn date(j: &Json, key: &str) -> Result<Date> {
    Date::parse(j.req(key)?.as_str()?)
}
fn pct(j: &Json, key: &str) -> Result<i128> {
    parse_percent(j.req(key)?.as_str()?)
}
fn deal(j: &Json) -> Result<Option<String>> {
    match j.get("deal") {
        None | Some(Json::Null) => Ok(None),
        Some(v) => Ok(Some(v.as_str()?.to_string())),
    }
}

struct FundSection {
    input: FundInput,
    include_company: bool,
    company_deal: Option<String>,
}

fn parse_fund(j: &Json) -> Result<FundSection> {
    let mut flows = Vec::new();
    for f in j.req("flows")?.as_arr()? {
        let kind = match f.req("kind")?.as_str()? {
            "contribution" => FlowKind::Contribution,
            "distribution" => FlowKind::Distribution,
            k => return Err(EngineError::Input(format!("unknown flow kind '{k}'"))),
        };
        flows.push(Flow { date: date(f, "date")?, kind, amount: amt(f, "amount")?, deal: deal(f)? });
    }
    let as_of = match j.get("as_of") {
        None | Some(Json::Null) => None,
        Some(v) => Some(Date::parse(v.as_str()?)?),
    };
    let mut residuals = Vec::new();
    if let Some(r) = j.get("residuals") {
        for x in r.as_arr()? {
            residuals.push(Residual { deal: deal(x)?, nav: amt(x, "nav")? });
        }
    }
    let include_company = match j.get("include_company_distributions") {
        None => false,
        Some(v) => v.as_bool()?,
    };
    let company_deal = match j.get("company_deal") {
        None | Some(Json::Null) => None,
        Some(v) => Some(v.as_str()?.to_string()),
    };
    Ok(FundSection { input: FundInput { flows, as_of, residuals }, include_company, company_deal })
}

fn parse_company(j: &Json) -> Result<Company> {
    let s = j.req("senior")?;
    let m = j.req("mezz")?;
    let mut periods = Vec::new();
    for p in j.req("periods")?.as_arr()? {
        periods.push(Period {
            end: date(p, "end")?,
            ebitda: amt(p, "ebitda")?,
            other_cash_costs: amt(p, "other_cash_costs")?,
        });
    }
    let ppy = j.req("periods_per_year")?.as_int()?;
    Ok(Company {
        name: j.req("name")?.as_str()?.to_string(),
        start: date(j, "start")?,
        periods_per_year: i64::try_from(ppy).map_err(|_| EngineError::Input("periods_per_year out of range".into()))?,
        opening_cash: amt(j, "opening_cash")?,
        senior: Senior {
            principal: amt(s, "principal")?,
            cash_rate: pct(s, "cash_rate_pct")?,
            amort_per_period: pct(s, "amort_pct_per_period")?,
            sweep_pct: pct(s, "sweep_pct")?,
        },
        mezz: Mezz { principal: amt(m, "principal")?, pik_rate: pct(m, "pik_rate_pct")? },
        periods,
        exit_enterprise_value: match j.get("exit_enterprise_value") {
            None | Some(Json::Null) => None,
            Some(v) => Some(Amount::parse(v.as_str()?)?),
        },
    })
}

fn parse_transaction(j: &Json) -> Result<Transaction> {
    let mut lps = Vec::new();
    for l in j.req("lps")?.as_arr()? {
        let election = match l.req("election")?.as_str()? {
            "cash_out" => Election::CashOut,
            "roll_over" => Election::RollOver,
            e => return Err(EngineError::Input(format!("unknown election '{e}'"))),
        };
        lps.push(LpPosition { id: l.req("id")?.as_str()?.to_string(), paid_in: amt(l, "paid_in")?, election });
    }
    Ok(Transaction {
        date: date(j, "date")?,
        asset: match j.get("asset") {
            None | Some(Json::Null) => None,
            Some(v) => Some(v.as_str()?.to_string()),
        },
        nav: amt(j, "nav")?,
        lps,
    })
}

// ------------------------------------------------------------------ report

fn xirr_json(x: Option<Xirr>) -> Json {
    match x {
        Some(v) => Json::obj(vec![("percent", Json::str(v.to_percent_string())), ("rate_q12", Json::Int(v.rate_q12))]),
        None => Json::Null,
    }
}

fn ratio_json(r: Option<i128>) -> Json {
    match r {
        Some(v) => Json::str(fmt_ratio(v)),
        None => Json::Null,
    }
}

fn metrics_json(m: &Metrics) -> Json {
    Json::obj(vec![
        ("paid_in", Json::amount(m.paid_in)),
        ("lp_distributions", Json::amount(m.lp_distributions)),
        ("residual_lp_value", Json::amount(m.residual_lp_value)),
        ("dpi", ratio_json(m.dpi)),
        ("rvpi", ratio_json(m.rvpi)),
        ("tvpi", ratio_json(m.tvpi)),
        ("gross_moic", ratio_json(m.gross_moic)),
        ("net_irr", xirr_json(m.net_irr)),
        ("gross_irr", xirr_json(m.gross_irr)),
    ])
}

fn fund_json(r: &FundReport, m: &Metrics) -> Result<Json> {
    let mut allocs = Vec::new();
    for (deal, a) in &r.allocations {
        allocs.push(Json::obj(vec![
            ("date", Json::str(a.date.to_string())),
            ("deal", deal.clone().map(Json::Str).unwrap_or(Json::Null)),
            ("distribution", Json::amount(a.amount)),
            ("return_of_capital", Json::amount(a.roc)),
            ("preferred_return", Json::amount(a.pref)),
            ("catch_up_lp", Json::amount(a.catchup_lp)),
            ("catch_up_gp", Json::amount(a.catchup_gp)),
            ("split_lp", Json::amount(a.split_lp)),
            ("split_gp", Json::amount(a.split_gp)),
            ("lp_total", Json::amount(a.lp_total()?)),
            ("gp_carry_gross", Json::amount(a.gp_carry_gross()?)),
            ("escrow_withheld", Json::amount(a.escrow)),
            ("gp_paid", Json::amount(a.gp_paid()?)),
        ]));
    }
    // LP net cash flows in chronological order: -capital calls, +LP distributions,
    // +clawback recovered from escrow. This is the series a J-curve is drawn from.
    let lp_flows: Vec<Json> = r
        .lp_flows
        .iter()
        .map(|(d, a)| Json::obj(vec![("date", Json::str(d.to_string())), ("amount", Json::amount(*a))]))
        .collect();
    let s = &r.settlement;
    Ok(Json::obj(vec![
        ("as_of", Json::str(r.as_of.to_string())),
        (
            "totals",
            Json::obj(vec![
                ("paid_in", Json::amount(r.paid_in)),
                ("gross_distributions", Json::amount(r.gross_distributions)),
                ("lp_distributions", Json::amount(r.lp_distributions)),
                ("gp_carry_gross", Json::amount(r.gp_carry_gross)),
                ("escrow_held", Json::amount(r.escrow_held)),
                ("gp_paid_net", Json::amount(r.gp_paid_net)),
                ("unreturned_capital", Json::amount(r.unreturned_capital)),
                ("pref_outstanding", Json::amount(r.pref_outstanding)),
                ("residual_gross", Json::amount(r.residual_gross)),
                ("residual_lp_value", Json::amount(r.residual_lp_value)),
                ("residual_gp_carry", Json::amount(r.residual_gp_carry)),
            ]),
        ),
        (
            "clawback_settlement",
            Json::obj(vec![
                ("date", Json::str(s.date.to_string())),
                ("carry_paid_gross", Json::amount(s.carry_paid_gross)),
                ("carry_entitled", Json::amount(s.carry_entitled)),
                ("clawback_due", Json::amount(s.clawback_due)),
                ("from_escrow", Json::amount(s.from_escrow)),
                ("gp_shortfall", Json::amount(s.gp_shortfall)),
                ("escrow_released_to_gp", Json::amount(s.escrow_released_to_gp)),
            ]),
        ),
        ("metrics", metrics_json(m)),
        ("lp_cash_flows", Json::Arr(lp_flows)),
        ("allocations", Json::Arr(allocs)),
    ]))
}

fn company_json(c: &Company, r: &lbo::CompanyResult) -> Json {
    let rows: Vec<Json> = r
        .rows
        .iter()
        .map(|w| {
            Json::obj(vec![
                ("end", Json::str(w.end.to_string())),
                ("days", Json::Int(w.days as i128)),
                ("ebitda", Json::amount(w.ebitda)),
                ("cash_available", Json::amount(w.cash_available)),
                ("liquidity_shortfall", Json::amount(w.liquidity_shortfall)),
                ("senior_open", Json::amount(w.senior_open)),
                ("senior_interest_due", Json::amount(w.senior_interest_due)),
                ("senior_interest_paid", Json::amount(w.senior_interest_paid)),
                ("senior_interest_capitalised", Json::amount(w.senior_interest_capitalised)),
                ("senior_amort_paid", Json::amount(w.senior_amort_paid)),
                ("sweep_contractual", Json::amount(w.sweep_contractual)),
                ("sweep_covenant_senior", Json::amount(w.sweep_covenant_senior)),
                ("sweep_covenant_mezz", Json::amount(w.sweep_covenant_mezz)),
                ("senior_close", Json::amount(w.senior_close)),
                ("mezz_pik", Json::amount(w.mezz_pik)),
                ("mezz_close", Json::amount(w.mezz_close)),
                ("ltm_ebitda_annualised", Json::amount(w.ltm_ebitda_annualised)),
                ("total_leverage", ratio_json(w.total_leverage)),
                ("senior_leverage", ratio_json(w.senior_leverage)),
                ("interest_coverage", ratio_json(w.interest_coverage)),
                ("fixed_charge_coverage", ratio_json(w.fixed_charge_coverage)),
                ("breaches", Json::Arr(w.breaches.iter().map(|b| Json::str(format!("{b:?}"))).collect())),
                ("lockup", Json::Bool(w.lockup)),
                ("payment_default", Json::Bool(w.payment_default)),
                ("event_of_default", Json::Bool(w.event_of_default)),
                ("distributed", Json::amount(w.distributed)),
                ("cash_close", Json::amount(w.cash_close)),
            ])
        })
        .collect();
    let exit = match &r.exit {
        None => Json::Null,
        Some(e) => Json::obj(vec![
            ("date", Json::str(e.date.to_string())),
            ("enterprise_value", Json::amount(e.enterprise_value)),
            ("debt_outstanding", Json::amount(e.debt_outstanding)),
            ("debt_repaid", Json::amount(e.debt_repaid)),
            ("lender_shortfall", Json::amount(e.lender_shortfall)),
            ("equity_proceeds", Json::amount(e.equity_proceeds)),
        ]),
    };
    Json::obj(vec![
        ("name", Json::str(c.name.clone())),
        ("total_distributed", Json::amount(r.total_distributed)),
        ("ever_defaulted", Json::Bool(r.ever_defaulted)),
        ("exit", exit),
        ("periods", Json::Arr(rows)),
    ])
}

fn continuation_json(r: &continuation::ContinuationResult) -> Json {
    let lps: Vec<Json> = r
        .lps
        .iter()
        .map(|l| {
            Json::obj(vec![
                ("id", Json::str(l.id.clone())),
                (
                    "election",
                    Json::str(match l.election {
                        Election::CashOut => "cash_out",
                        Election::RollOver => "roll_over",
                    }),
                ),
                ("paid_in", Json::amount(l.paid_in)),
                ("net_value_at_nav", Json::amount(l.net_value)),
                ("cash_proceeds", Json::amount(l.cash_proceeds)),
                ("rolled_value", Json::amount(l.rolled_value)),
                ("discount_cost", Json::amount(l.discount_cost)),
            ])
        })
        .collect();
    Json::obj(vec![
        ("price_nav_rate", Json::Int(r.price_nav)),
        ("net_lp_value", Json::amount(r.net_lp_value)),
        ("gp_carry_crystallised", Json::amount(r.gp_carry_crystallised)),
        ("gp_carry_paid", Json::amount(r.gp_carry_paid)),
        ("escrow_withheld", Json::amount(r.escrow_withheld)),
        ("buyer_capital_required", Json::amount(r.buyer_capital_required)),
        ("rolled_value_total", Json::amount(r.rolled_value_total)),
        ("vehicle_size", Json::amount(r.vehicle_size)),
        ("total_discount_cost", Json::amount(r.total_discount_cost)),
        ("roll_ownership_rate", Json::opt_int(r.roll_ownership)),
        ("lps", Json::Arr(lps)),
    ])
}

// ------------------------------------------------------------------ driver

/// Run a scenario against a plan and return the report document.
pub fn run(plan: &Plan, scenario_src: &str) -> Result<Json> {
    let sc = json::parse(scenario_src)?;
    let mut out: Vec<(&str, Json)> = vec![
        ("schema", Json::str(REPORT_SCHEMA)),
        (
            "plan",
            Json::obj(vec![
                ("name", Json::str(plan.name.clone())),
                (
                    "structure",
                    Json::str(match plan.structure {
                        Structure::European => "European",
                        Structure::American => "American",
                    }),
                ),
            ]),
        ),
    ];

    // portfolio company
    let mut company_flows: Vec<Flow> = Vec::new();
    let mut company_section: Option<(Company, lbo::CompanyResult)> = None;
    if let Some(cj) = sc.get("company") {
        let c = parse_company(cj)?;
        let res = lbo::run_company(&c, &plan.covenants)?;
        company_section = Some((c, res));
    }

    // fund
    let fund_sec = match sc.get("fund") {
        Some(fj) => Some(parse_fund(fj)?),
        None => None,
    };
    if let Some(fs) = &fund_sec {
        if fs.include_company {
            let (_, res) = company_section
                .as_ref()
                .ok_or_else(|| EngineError::Input("include_company_distributions requires a company section".into()))?;
            for (d, a) in &res.distributions {
                company_flows.push(Flow {
                    date: *d,
                    kind: FlowKind::Distribution,
                    amount: *a,
                    deal: fs.company_deal.clone(),
                });
            }
        }
    }
    if let Some((c, res)) = &company_section {
        out.push(("company", company_json(c, res)));
    }

    let mut merged_flows: Vec<Flow> = Vec::new();
    if let Some(fs) = fund_sec {
        let mut input = fs.input;
        input.flows.extend(company_flows);
        let report = run_fund(plan, &input)?;
        let m = metrics::compute(&report)?;
        out.push(("fund", fund_json(&report, &m)?));
        merged_flows = input.flows;
    }

    // continuation transaction
    if let Some(tj) = sc.get("continuation") {
        let tx = parse_transaction(tj)?;
        if merged_flows.is_empty() {
            return Err(EngineError::Input("a continuation transaction needs fund cash flows".into()));
        }
        let mut flows: Vec<Flow> = merged_flows.into_iter().filter(|f| f.date <= tx.date).collect();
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
        let res = continuation::run(plan, &fund, &tx)?;
        out.push(("continuation", continuation_json(&res)));
    }

    Ok(Json::obj(out))
}
