//! Typed view of the `shadownav.execution-plan/1` JSON emitted by the OCaml
//! compiler. The loader re-checks the structural rules the type-checker
//! already enforced (defence in depth): the engine never trusts a plan file.

use crate::error::{EngineError, Result};
use crate::fixed::SCALE;
use crate::json::{self, Json};

pub const SCHEMA: &str = "shadownav.execution-plan/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Structure {
    European,
    American,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compounding {
    Compounded,
    Simple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    ReturnOfCapital,
    PreferredReturn { rate: i128, compounding: Compounding },
    GPCatchUp { gp_share: i128, target_carry: i128 },
    CarriedInterestSplit { lp: i128, gp: i128 },
    ClawbackEscrow { holdback: i128 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CovenantMetric {
    MaxTotalLeverage,
    MaxSeniorLeverage,
    MinInterestCoverage,
    MinFixedChargeCoverage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CovenantAction {
    LockupDistributions,
    CashSweep(i128),
    EventOfDefault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Covenant {
    pub metric: CovenantMetric,
    pub threshold: i128,
    pub action: CovenantAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Continuation {
    pub roll_over_option: bool,
    /// Cash-out price as a [`SCALE`]d fraction of reference NAV (93.5% = 935_000).
    pub cash_out_price_nav: Option<i128>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub name: String,
    pub structure: Structure,
    pub tiers: Vec<Tier>,
    pub covenants: Vec<Covenant>,
    pub continuation: Option<Continuation>,
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::Plan(msg.into())
}

fn rank(t: &Tier) -> u8 {
    match t {
        Tier::ReturnOfCapital => 0,
        Tier::PreferredReturn { .. } => 1,
        Tier::GPCatchUp { .. } => 2,
        Tier::CarriedInterestSplit { .. } => 3,
        Tier::ClawbackEscrow { .. } => 4,
    }
}

impl Plan {
    pub fn from_json_str(src: &str) -> Result<Plan> {
        let j = json::parse(src)?;
        Plan::from_json(&j)
    }

    pub fn from_json(j: &Json) -> Result<Plan> {
        let schema = j.req("schema")?.as_str()?;
        if schema != SCHEMA {
            return Err(bad(format!("unsupported schema '{schema}' (expected '{SCHEMA}')")));
        }
        let scale = j.req("scale")?.as_int()?;
        if scale != SCALE {
            return Err(bad(format!("unsupported scale {scale} (expected {SCALE})")));
        }
        let f = j.req("fund")?;
        let name = f.req("name")?.as_str()?.to_string();
        let structure = match f.req("structure")?.as_str()? {
            "European" => Structure::European,
            "American" => Structure::American,
            s => return Err(bad(format!("unknown structure '{s}'"))),
        };

        let mut tiers = Vec::new();
        for t in f.req("waterfall")?.as_arr()? {
            let op = t.req("op")?.as_str()?;
            let tier = match op {
                "ReturnOfCapital" => Tier::ReturnOfCapital,
                "PreferredReturn" => Tier::PreferredReturn {
                    rate: t.req("rate")?.as_int()?,
                    compounding: match t.req("compounding")?.as_str()? {
                        "Compounded" => Compounding::Compounded,
                        "Simple" => Compounding::Simple,
                        s => return Err(bad(format!("unknown compounding '{s}'"))),
                    },
                },
                "GPCatchUp" => Tier::GPCatchUp {
                    gp_share: t.req("gp_share")?.as_int()?,
                    target_carry: t.req("target_carry")?.as_int()?,
                },
                "CarriedInterestSplit" => {
                    Tier::CarriedInterestSplit { lp: t.req("lp")?.as_int()?, gp: t.req("gp")?.as_int()? }
                }
                "ClawbackEscrow" => Tier::ClawbackEscrow { holdback: t.req("holdback")?.as_int()? },
                other => return Err(bad(format!("unknown waterfall op '{other}'"))),
            };
            tiers.push(tier);
        }

        let mut covenants = Vec::new();
        for c in f.req("covenants")?.as_arr()? {
            let metric = match c.req("metric")?.as_str()? {
                "MaxTotalLeverage" => CovenantMetric::MaxTotalLeverage,
                "MaxSeniorLeverage" => CovenantMetric::MaxSeniorLeverage,
                "MinInterestCoverage" => CovenantMetric::MinInterestCoverage,
                "MinFixedChargeCoverage" => CovenantMetric::MinFixedChargeCoverage,
                s => return Err(bad(format!("unknown covenant metric '{s}'"))),
            };
            let a = c.req("action")?;
            let action = match a.req("type")?.as_str()? {
                "LockupDistributions" => CovenantAction::LockupDistributions,
                "CashSweep" => CovenantAction::CashSweep(a.req("sweep_pct")?.as_int()?),
                "EventOfDefault" => CovenantAction::EventOfDefault,
                s => return Err(bad(format!("unknown covenant action '{s}'"))),
            };
            covenants.push(Covenant { metric, threshold: c.req("threshold")?.as_int()?, action });
        }

        let continuation = match f.req("continuation")? {
            Json::Null => None,
            c => Some(Continuation {
                roll_over_option: c.req("roll_over_option")?.as_bool()?,
                cash_out_price_nav: match c.req("cash_out_price_nav")? {
                    Json::Null => None,
                    v => Some(v.as_int()?),
                },
            }),
        };

        let plan = Plan { name, structure, tiers, covenants, continuation };
        plan.validate()?;
        Ok(plan)
    }

    /// Structural rules; mirrors the OCaml type-checker's error set.
    pub fn validate(&self) -> Result<()> {
        let mut prev: Option<u8> = None;
        for t in &self.tiers {
            let r = rank(t);
            if let Some(p) = prev {
                if r <= p {
                    return Err(bad("waterfall tiers must be strictly ordered: ROC, pref, catch-up, split, clawback"));
                }
            }
            prev = Some(r);
        }
        if !matches!(self.tiers.first(), Some(Tier::ReturnOfCapital)) {
            return Err(bad("waterfall must begin with ReturnOfCapital"));
        }
        let split = self.split().ok_or_else(|| bad("waterfall must contain CarriedInterestSplit"))?;
        let (lp, gp) = split;
        if lp <= 0 || gp <= 0 || lp.checked_add(gp) != Some(SCALE) {
            return Err(bad("CarriedInterestSplit must be positive and sum to 100%"));
        }
        if let Some((gp_share, target)) = self.catchup() {
            if self.pref().is_none() {
                return Err(bad("GPCatchUp requires PreferredReturn"));
            }
            if target != gp {
                return Err(bad("GPCatchUp target must equal the split GP share"));
            }
            if gp_share < target || gp_share > SCALE || target <= 0 {
                return Err(bad("GPCatchUp share must satisfy target <= share <= 100%"));
            }
        }
        if let Some((rate, _)) = self.pref() {
            if rate <= 0 {
                return Err(bad("preferred return must be positive"));
            }
        }
        if let Some(h) = self.clawback() {
            if h <= 0 || h > SCALE {
                return Err(bad("clawback holdback must be in (0, 100%]"));
            }
        }
        if self.structure == Structure::American && self.clawback().is_none() {
            return Err(bad("American structure requires ClawbackEscrow"));
        }
        for c in &self.covenants {
            if c.threshold <= 0 {
                return Err(bad("covenant thresholds must be positive"));
            }
            if let CovenantAction::CashSweep(p) = c.action {
                if p <= 0 || p > SCALE {
                    return Err(bad("CashSweep percentage must be in (0, 100%]"));
                }
            }
        }
        if let Some(c) = &self.continuation {
            if let Some(p) = c.cash_out_price_nav {
                if p <= 0 {
                    return Err(bad("cash-out price must be positive"));
                }
            }
        }
        Ok(())
    }

    pub fn pref(&self) -> Option<(i128, Compounding)> {
        self.tiers.iter().find_map(|t| match t {
            Tier::PreferredReturn { rate, compounding } => Some((*rate, *compounding)),
            _ => None,
        })
    }

    pub fn catchup(&self) -> Option<(i128, i128)> {
        self.tiers.iter().find_map(|t| match t {
            Tier::GPCatchUp { gp_share, target_carry } => Some((*gp_share, *target_carry)),
            _ => None,
        })
    }

    /// `(lp, gp)` shares of the final split.
    pub fn split(&self) -> Option<(i128, i128)> {
        self.tiers.iter().find_map(|t| match t {
            Tier::CarriedInterestSplit { lp, gp } => Some((*lp, *gp)),
            _ => None,
        })
    }

    pub fn clawback(&self) -> Option<i128> {
        self.tiers.iter().find_map(|t| match t {
            Tier::ClawbackEscrow { holdback } => Some(*holdback),
            _ => None,
        })
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    pub const FUND_I: &str = include_str!("../tests/fixtures/fund_i.plan.json");
    pub const FUND_II: &str = include_str!("../tests/fixtures/fund_ii_deal_by_deal.plan.json");
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn loads_the_real_ocaml_output() {
        let p = Plan::from_json_str(FUND_I).unwrap();
        assert_eq!(p.name, "ShadowNAV Fund I");
        assert_eq!(p.structure, Structure::European);
        assert_eq!(p.tiers.len(), 5);
        assert_eq!(p.pref(), Some((80_000, Compounding::Compounded)));
        assert_eq!(p.catchup(), Some((1_000_000, 200_000)));
        assert_eq!(p.split(), Some((800_000, 200_000)));
        assert_eq!(p.clawback(), Some(150_000));
        assert_eq!(p.covenants.len(), 1);
        assert_eq!(p.covenants[0].threshold, 5_500_000);
        assert_eq!(p.covenants[0].action, CovenantAction::LockupDistributions);
        assert_eq!(p.continuation, Some(Continuation { roll_over_option: true, cash_out_price_nav: Some(935_000) }));
    }

    #[test]
    fn loads_the_american_plan() {
        let p = Plan::from_json_str(FUND_II).unwrap();
        assert_eq!(p.structure, Structure::American);
        assert_eq!(p.pref(), Some((75_000, Compounding::Simple)));
        assert_eq!(p.catchup(), Some((500_000, 200_000)));
        assert_eq!(p.covenants.len(), 4);
        assert_eq!(p.covenants[1].action, CovenantAction::CashSweep(500_000));
        assert_eq!(p.covenants[3].action, CovenantAction::EventOfDefault);
    }

    #[test]
    fn rejects_foreign_schema_and_scale() {
        let wrong_schema = FUND_I.replace("execution-plan/1", "execution-plan/2");
        assert!(Plan::from_json_str(&wrong_schema).is_err());
        let wrong_scale = FUND_I.replace("\"scale\": 1000000", "\"scale\": 1000");
        assert!(Plan::from_json_str(&wrong_scale).is_err());
    }

    #[test]
    fn defence_in_depth_catches_a_tampered_plan() {
        let bad_split = FUND_I.replace("\"lp\": 800000", "\"lp\": 900000");
        assert!(Plan::from_json_str(&bad_split).is_err());
        let bad_target = FUND_I.replace("\"target_carry\": 200000", "\"target_carry\": 250000");
        assert!(Plan::from_json_str(&bad_target).is_err());
        let float_rate = FUND_I.replace("\"rate\": 80000", "\"rate\": 0.08");
        let e = Plan::from_json_str(&float_rate).unwrap_err();
        assert!(e.to_string().contains("floating-point"));
    }
}
