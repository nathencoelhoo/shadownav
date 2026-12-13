use shadownav_engine::plan::Plan;
use shadownav_engine::scenario;
use std::process::ExitCode;

const USAGE: &str = "usage: shadownav-engine run --plan <plan.json> --scenario <scenario.json> [--out <report.json>]";

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))
}

fn run(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) != Some("run") {
        return Err(USAGE.to_string());
    }
    let (mut plan, mut scenario_path, mut out) = (None, None, None);
    let mut it = args[1..].iter();
    while let Some(flag) = it.next() {
        let val = it.next().ok_or_else(|| format!("missing value for {flag}\n{USAGE}"))?;
        match flag.as_str() {
            "--plan" => plan = Some(val.clone()),
            "--scenario" => scenario_path = Some(val.clone()),
            "--out" => out = Some(val.clone()),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    let plan_path = plan.ok_or_else(|| format!("--plan is required\n{USAGE}"))?;
    let scenario_path = scenario_path.ok_or_else(|| format!("--scenario is required\n{USAGE}"))?;
    let plan = Plan::from_json_str(&read(&plan_path)?).map_err(|e| format!("{plan_path}: {e}"))?;
    let report = scenario::run(&plan, &read(&scenario_path)?).map_err(|e| format!("{scenario_path}: {e}"))?;
    let text = report.to_pretty();
    match out {
        Some(p) => std::fs::write(&p, format!("{text}\n")).map_err(|e| format!("cannot write {p}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
