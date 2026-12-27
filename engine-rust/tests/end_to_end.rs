//! Cross-language contract tests: the plan JSON below was produced by the
//! OCaml compiler (`lpac compile`), and is consumed here by the Rust engine.

use shadownav_engine::json;
use shadownav_engine::plan::Plan;
use shadownav_engine::scenario;
use std::process::Command;

const FUND_I: &str = include_str!("fixtures/fund_i.plan.json");
const FUND_II: &str = include_str!("fixtures/fund_ii_deal_by_deal.plan.json");
const SC_I: &str = include_str!("../examples/scenario_fund_i.json");
const SC_II: &str = include_str!("../examples/scenario_fund_ii_clawback.json");

fn exe() -> &'static str {
    env!("CARGO_BIN_EXE_shadownav-engine")
}

#[test]
fn fund_i_scenario_produces_a_complete_consistent_report() {
    let plan = Plan::from_json_str(FUND_I).unwrap();
    let report = scenario::run(&plan, SC_I).unwrap();
    let text = report.to_pretty();
    // the report is itself float-free JSON that the engine's own parser accepts
    assert_eq!(json::parse(&text).unwrap(), report);

    let fund = report.req("fund").unwrap();
    let totals = fund.req("totals").unwrap();
    let get = |j: &json::Json, k: &str| j.req(k).unwrap().as_str().unwrap().to_string();
    // company cash flows through the waterfall exactly
    let gross = get(totals, "gross_distributions");
    let lp = get(totals, "lp_distributions");
    let gp = get(totals, "gp_carry_gross");
    let micros = |s: &str| s.replace('.', "").parse::<i128>().unwrap();
    assert_eq!(micros(&lp) + micros(&gp), micros(&gross), "LP + GP must equal gross distributions");
    assert_eq!(get(totals, "unreturned_capital"), "0.000000");
    assert_eq!(get(report.req("company").unwrap(), "total_distributed"), gross);

    // the LP cash-flow series reconciles to the totals: sum = LP distributions - paid-in
    let series = fund.req("lp_cash_flows").unwrap().as_arr().unwrap();
    assert!(!series.is_empty());
    let dates: Vec<&str> = series.iter().map(|f| f.req("date").unwrap().as_str().unwrap()).collect();
    assert!(dates.windows(2).all(|w| w[0] <= w[1]), "series must be chronological");
    let net: i128 = series.iter().map(|f| micros(f.req("amount").unwrap().as_str().unwrap())).sum();
    assert_eq!(net, micros(&lp) - micros(&get(totals, "paid_in")));
    assert!(series[0].req("amount").unwrap().as_str().unwrap().starts_with('-'), "first flow is a capital call");

    let metrics = fund.req("metrics").unwrap();
    assert!(get(metrics, "gross_moic").ends_with('x'));
    let cont = report.req("continuation").unwrap();
    assert_eq!(cont.req("price_nav_rate").unwrap().as_int().unwrap(), 935_000);
    let net = micros(&get(cont, "net_lp_value")) + micros(&get(cont, "gp_carry_crystallised"));
    assert_eq!(net, 130_000_000, "deemed sale of NAV 130 must be fully allocated");
}

#[test]
fn american_scenario_reports_the_clawback() {
    let plan = Plan::from_json_str(FUND_II).unwrap();
    let report = scenario::run(&plan, SC_II).unwrap();
    let s = report.req("fund").unwrap().req("clawback_settlement").unwrap();
    assert_eq!(s.req("clawback_due").unwrap().as_str().unwrap(), "17.500000");
    assert_eq!(s.req("from_escrow").unwrap().as_str().unwrap(), "4.000000");
    assert_eq!(s.req("gp_shortfall").unwrap().as_str().unwrap(), "13.500000");
    let m = report.req("fund").unwrap().req("metrics").unwrap();
    assert_eq!(m.req("net_irr").unwrap().req("percent").unwrap().as_str().unwrap(), "2.000000%");
    assert_eq!(m.req("gross_irr").unwrap().req("percent").unwrap().as_str().unwrap(), "10.000000%");
}

#[test]
fn reports_are_bit_for_bit_deterministic() {
    let plan = Plan::from_json_str(FUND_I).unwrap();
    let a = scenario::run(&plan, SC_I).unwrap().to_pretty();
    let b = scenario::run(&plan, SC_I).unwrap().to_pretty();
    assert_eq!(a, b);
}

#[test]
fn float_in_a_scenario_is_rejected() {
    let plan = Plan::from_json_str(FUND_I).unwrap();
    let bad = SC_II.replace("\"amount\": \"100\"", "\"amount\": 100.5");
    let e = scenario::run(&plan, &bad).unwrap_err().to_string();
    assert!(e.contains("floating-point"), "{e}");
}

#[test]
fn scenario_errors_are_reported_not_panicked() {
    let plan = Plan::from_json_str(FUND_I).unwrap();
    for src in [
        "{}".to_string(),
        r#"{"fund": {"flows": [{"date":"2021-02-30","kind":"contribution","amount":"1"}]}}"#.to_string(),
        r#"{"fund": {"flows": [{"date":"2021-01-01","kind":"gift","amount":"1"}]}}"#.to_string(),
        r#"{"fund": {"flows": [{"date":"2021-01-01","kind":"distribution","amount":"1"}]}}"#.to_string(),
        r#"{"fund": {"flows": [{"date":"2021-01-01","kind":"contribution","amount":"1.2345678"}]}}"#.to_string(),
    ] {
        let r = scenario::run(&plan, &src);
        // "{}" is a valid (empty) scenario; everything else must be a clean error
        if src == "{}" {
            assert!(r.is_ok());
        } else {
            assert!(r.is_err(), "should reject {src}");
        }
    }
}

#[test]
fn cli_runs_end_to_end_and_writes_a_report() {
    let dir = std::env::temp_dir().join(format!("shadownav-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.json");
    let sc = dir.join("scenario.json");
    let out = dir.join("report.json");
    std::fs::write(&plan, FUND_I).unwrap();
    std::fs::write(&sc, SC_I).unwrap();
    let status = Command::new(exe())
        .args([
            "run",
            "--plan",
            plan.to_str().unwrap(),
            "--scenario",
            sc.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let report = json::parse(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(report.req("schema").unwrap().as_str().unwrap(), "shadownav.report/1");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cli_fails_cleanly_on_bad_input() {
    let r = Command::new(exe())
        .args(["run", "--plan", "/nonexistent.json", "--scenario", "/nonexistent.json"])
        .output()
        .unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("error:"));
    let r = Command::new(exe()).output().unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("usage:"));
}
