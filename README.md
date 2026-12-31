![ci](https://github.com/nathencoelhoo/shadownav/actions/workflows/ci.yml/badge.svg)
# ShadowNAV

**A deterministic, polyglot engine for Private Equity continuation funds, LBO covenant mechanics, and secondary-market NAV pricing.**

ShadowNAV turns the legal text of a Limited Partnership Agreement into an executable, verified plan; runs that plan through a zero-float accounting core; and prices the resulting LP stakes under stochastic exit scenarios. Each stage is a separate program in the language best suited to it, joined by a versioned JSON contract.

| Phase | Component | Language | Status |
|---|---|---|---|
| 1 | `lpa-dsl-ocaml/` LPA and covenant DSL compiler | OCaml | **Implemented** |
| 2 | `engine-rust/` fixed-point waterfall and LBO core | Rust | **Implemented** |
| 3 | `pricer-cpp/` parallel secondary NAV Monte Carlo | C++20 | **Implemented** |
| 4 | `viz-python/` institutional tear-sheets | Python | **Implemented** |

---

## 1. Domain primer

### 1.1 GP-led continuation funds

A fund nearing the end of its term may hold assets the GP believes still have substantial upside. A **continuation fund (CV)** lets the GP move one or more of those assets into a new vehicle, typically priced by a third-party secondary buyer and supported by a fairness opinion. Existing LPs get an election:

- **Cash-out.** Sell the interest at a stated price, quoted as a percentage of reference NAV (`CashOutDiscount(93.5% NAV)` means 93.5% of NAV, a 6.5% discount). The seller realizes carry crystallization on that sale.
- **Roll-over.** Exchange the interest into the new vehicle on reset economics (`RollOverOption`). The rolled position keeps exposure to the asset, but under a new fee, carry, and hurdle schedule.

The pricing of the cash-out option is the central economic variable: it determines which LPs sell, how much new capital the buyers must raise, and whether the GP's crystallized carry is fair. ShadowNAV models both elections explicitly (Phase 2).

### 1.2 The distribution waterfall

Distributions are applied in strict order of priority:

1. **Return of capital.** LPs recover contributed capital.
2. **Preferred return.** LPs receive a hurdle (for example 8% a year, compounded) on contributed capital.
3. **GP catch-up.** The GP receives a disproportionate share until it has received its target share of cumulative profit. With `GPCatchUp(100% -> 20%)` the GP takes 100% of distributions until it holds 20% of all profit distributed so far. With an 8% preferred return that means the GP receives 25% of the preferred amount before the split begins.
4. **Carried-interest split.** Remaining proceeds split `80/20` between LPs and GP.
5. **Clawback escrow.** A fraction of GP carry (`ClawbackEscrow(15%)`) is held back to secure the GP's obligation to return carry if later losses mean it was over-distributed.

**European (whole-fund)** carry computes the waterfall on the entire fund: LPs get all contributed capital plus the hurdle back before the GP sees carry. **American (deal-by-deal)** carry computes it per investment, so the GP is paid earlier, and the clawback becomes the main LP protection. The compiler therefore *requires* a clawback tier for American structures.

### 1.3 LBO debt covenants

Portfolio companies are levered. Lenders impose **maintenance covenants** tested against reported EBITDA, for example `MaxTotalLeverage(5.5x)` for total debt to EBITDA. A breach triggers consequences that propagate up to the fund: distributions from that company are locked up, excess cash is swept to lenders, or an event of default begins. Those consequences change when and how much cash reaches the fund waterfall, so covenants belong in the same legal document model as the waterfall. The DSL expresses them as `Metric(threshold) -> Consequence`.

### 1.4 Secondary pricing

A secondary buyer prices an LP stake as a discount or premium to reported NAV. NAV is a stale, model-based mark, so the price should reflect the distribution of outcomes, not the mark alone. The pricer:

- simulate correlated EBITDA growth and exit multiples per portfolio company over 500,000+ paths;
- push each path through the compiled waterfall and covenant logic to get LP cash flows;
- discount at a target return to obtain a price per path, and report price as a percentage of NAV;
- report the distribution of GP clawback liability and its Value-at-Risk, since clawback exposure is the tail event the escrow is sized against.

Reproducibility is a design requirement: counter-based random streams and fixed-order block reduction make results bit-identical regardless of core count (section 5).

---

## 2. Architecture

```
  fund.lpa  (legal text as a declarative DSL)
      |
      v
 +--------------------+   verified JSON plan    +-----------------------+
 | lpa-dsl-ocaml      | ----------------------> | engine-rust           |
 | lex, parse, check  |   shadownav.execution-  | i128 fixed-point      |
 | export             |   plan/1                | waterfall, LBO, XIRR  |
 +--------------------+                         +-----------+-----------+
                                                            | cash-flow ledgers
                                                            v
                                                +-----------------------+
                                                | pricer-cpp (C++20)    |
                                                | correlated Monte Carlo|
                                                | NAV discount, VaR     |
                                                +-----------+-----------+
                                                            v
                                                +-----------------------+
                                                | viz-python            |
                                                | J-curve, waterfall,   |
                                                | sensitivity heatmaps  |
                                                +-----------------------+
```

**Separation of concerns.** Legal semantics are validated once, in OCaml, where algebraic types and exhaustive pattern matching make illegal waterfalls unrepresentable after type-checking. The accounting core only ever sees a plan that has already passed those checks. Floating point is confined to the stochastic estimator, never to ledgers.

### Numeric policy

- **Ledgers and balances (Rust, Phase 2):** `i128` fixed-point only. No `f32`/`f64` in capital accounts, debt balances, or allocations.
- **DSL (OCaml, this phase):** the DSL contains no monetary amounts, only rates and multiples. Each literal is parsed from decimal text straight into an exact integer scaled by 10^6, with no float at any point (`8.0%` becomes `80000`, `5.5x` becomes `5500000`). Literals are capped at 12 significant digits, and percentages at 4 decimal places, so conversion is exact and every type-checker sum fits a native 63-bit int with large headroom. The Rust engine widens these to `i128` on load. If you want the DSL itself to use a 128-bit type, the `Fixed` module in `ast.ml` is the single place to swap in Zarith.
- **Stochastic layer (C++, Phase 3):** doubles are acceptable for sampling, because the output is a statistical estimate, not an accounting record.

---

## 3. The LPA DSL

### 3.1 Example

```
fund "ShadowNAV Fund I" {
  structure European;
  waterfall {
    ReturnOfCapital;
    PreferredReturn(8.0%);
    GPCatchUp(100% -> 20%);
    CarriedInterestSplit(80/20);
    ClawbackEscrow(15%);
  }
  covenants {
    MaxTotalLeverage(5.5x) -> LockupDistributions;
  }
  continuation {
    RollOverOption;
    CashOutDiscount(93.5% NAV);
  }
}
```

### 3.2 Grammar

```
fund          ::= "fund" STRING "{" structure waterfall [covenants] [continuation] "}"
structure     ::= "structure" ("European" | "American") ";"
waterfall     ::= "waterfall" "{" { tier ";" } "}"
tier          ::= "ReturnOfCapital"
                | "PreferredReturn" "(" PCT [ "," ("Compounded" | "Simple") ] ")"
                | "GPCatchUp" "(" PCT "->" PCT ")"
                | "CarriedInterestSplit" "(" NUM "/" NUM ")"
                | "ClawbackEscrow" "(" PCT ")"
covenants     ::= "covenants" "{" { metric "(" MULT ")" "->" action ";" } "}"
metric        ::= "MaxTotalLeverage" | "MaxSeniorLeverage"
                | "MinInterestCoverage" | "MinFixedChargeCoverage"
action        ::= "LockupDistributions" | "CashSweep" "(" PCT ")" | "EventOfDefault"
continuation  ::= "continuation" "{" { ("RollOverOption"
                | "CashOutDiscount" "(" PCT "NAV" ")") ";" } "}"
```

Literals: `PCT` is `8.0%` (up to 4 decimals), `MULT` is `5.5x` (up to 6 decimals), `NUM` is a bare percentage figure used in the split (`80/20`). Comments: `// line` and `/* block */`. Compounding defaults to `Compounded`.

### 3.3 Type-checker diagnostics

Codes are stable. `E` blocks compilation; `W` is reported but does not.

| Code | Meaning |
|---|---|
| E001 / E002 | Lexical / syntax error (with line and column) |
| E100 | Empty waterfall |
| E101 / E104 | Missing `ReturnOfCapital` / missing `CarriedInterestSplit` |
| E102 / E103 | Duplicate tier / tier out of canonical order |
| E111 | Preferred return outside (0%, 50%] |
| E121 | `GPCatchUp` without a `PreferredReturn` |
| E122 / E123 / E125 | Catch-up share or target out of range; share below target |
| E126 | Catch-up target does not equal the split's GP share |
| E132 / E133 | Split does not sum to 100%; non-positive LP or GP share |
| E141 | Clawback holdback outside (0%, 100%] |
| E150 | American (deal-by-deal) structure without `ClawbackEscrow` |
| E200 - E204 | Duplicate covenant; leverage outside (0x, 20x]; coverage outside [1x, 100x]; senior leverage above total leverage; invalid `CashSweep` |
| E300 - E303 | Empty continuation block; duplicate roll or cash-out; cash-out price outside (0%, 150%] of NAV |
| W111, W121, W140, W150, W201, W300-W303 | Unusual hurdle; hard hurdle (pref without catch-up); large holdback; European without clawback; loose leverage; premium or deep-discount price; missing roll or cash-out election |

### 3.4 Output: `shadownav.execution-plan/1`

Deterministic JSON: fixed key order, integers only, a top-level `"scale": 1000000` for every rate field, and the waterfall and covenants as ordered arrays with a `seq` index. A trimmed example:

```json
{
  "schema": "shadownav.execution-plan/1",
  "scale": 1000000,
  "fund": {
    "name": "ShadowNAV Fund I",
    "structure": "European",
    "waterfall": [
      { "seq": 0, "op": "ReturnOfCapital" },
      { "seq": 1, "op": "PreferredReturn", "rate": 80000, "compounding": "Compounded" },
      { "seq": 2, "op": "GPCatchUp", "gp_share": 1000000, "target_carry": 200000 },
      { "seq": 3, "op": "CarriedInterestSplit", "lp": 800000, "gp": 200000 },
      { "seq": 4, "op": "ClawbackEscrow", "holdback": 150000 }
    ],
    "covenants": [
      { "seq": 0, "metric": "MaxTotalLeverage", "threshold": 5500000,
        "action": { "type": "LockupDistributions" } }
    ],
    "continuation": { "roll_over_option": true, "cash_out_price_nav": 935000 }
  },
  "warnings": []
}
```

`continuation` is `null` when the block is absent. The exporter only accepts a `Typechecker.validated` value, which only `Typechecker.check` can construct (private type in the `.mli`), so an unchecked AST cannot reach the engine.

---

## 4. The Rust engine (Phase 2)

`engine-rust/` consumes the validated plan and runs three models, all in exact `i128` arithmetic with **zero crate dependencies**: the fund waterfall, a portfolio-company LBO, and a continuation-fund election.

```sh
make e2e   # compile plans with OCaml, then run the Rust engine on them
# or directly:
shadownav-engine run --plan fund_i.plan.json --scenario scenario.json --out report.json
```

### 4.1 Guarantees, enforced by tests

| Guarantee | How it is enforced |
|---|---|
| No floating point in the engine | `tests/no_float.rs` fails the build if any source file mentions a float type |
| No floats can enter through input | the JSON reader rejects any number with a fraction or exponent; amounts are decimal *strings* |
| No silent overflow | every operation is checked and returns an error; release builds also set `overflow-checks = true` |
| Nothing is created or lost | every distribution is conservation-checked to the micro-unit; period cash is reconciled; pro-rata splits use largest-remainder |
| No third-party code | `tests/no_float.rs` asserts `[dependencies]` is empty |
| Plan and engine cannot drift | `make fixtures-check` fails if the committed test plans differ from what the OCaml compiler emits today |
| Bit-identical results | all maths, including XIRR, is integer arithmetic, so output is identical across platforms (tested) |

### 4.2 Waterfall conventions

- **Units.** Money is an `i128` count of micro-units (1.000000 = 1,000,000). Rates are the plan's 10^6-scaled integers. Rounding is half away from zero, applied once per operation.
- **Preferred return.** Accrues ACT/365 on unreturned capital, plus capitalised pref when `Compounded`. Compounded pref capitalises on each anniversary of the ledger's start; `Simple` never capitalises. Distributions pay return of capital first, then pref, as the plan's tier order dictates.
- **Catch-up.** With target carry `t`, GP share `g`, cumulative LP profit `L` and cumulative GP carry `G`, a distribution of `X` closes the gap when `X = (t*L - (1-t)*G) / (g - t)`. The engine pays exactly that amount into the catch-up, then splits. This stays correct across partial distributions and later capital calls.
- **Escrow.** The holdback percentage of each GP carry payment goes to the escrow balance.
- **European** carry runs one pooled ledger. **American** carry runs one ledger per deal, every flow must name its `deal`, and at the end the GP's total carry is compared with the whole-fund entitlement (a pooled replay of the same flows). Any excess is a clawback, taken from escrow first. What the escrow cannot cover is reported as `gp_shortfall`.
- Same-day events process contributions before distributions.

### 4.3 LBO model

Per period: interest accrues ACT/365; Mezzanine interest is PIK; senior interest and scheduled amortisation are paid from cash, and any unpaid interest is capitalised and flags a payment default. Covenants from the plan are then tested on post-debt-service balances against annualised LTM EBITDA (window = `periods_per_year`, scaled up when fewer periods exist).

| Plan covenant | Breach when |
|---|---|
| `MaxTotalLeverage(x)` | (senior + mezz) / LTM EBITDA > x; any debt against non-positive EBITDA is a breach |
| `MaxSeniorLeverage(x)` | senior / LTM EBITDA > x |
| `MinInterestCoverage(x)` | LTM EBITDA / LTM senior interest accrued < x |
| `MinFixedChargeCoverage(x)` | (LTM EBITDA - LTM other cash costs) / (interest + scheduled amortisation) < x |

Tests are exact integer cross-multiplications, never divisions. Consequences: `LockupDistributions` retains excess cash (released automatically in the first compliant period), `CashSweep(p)` diverts a further p% of remaining excess to senior then mezzanine, and `EventOfDefault` flags default and blocks distributions. Optional exit repays lenders from enterprise value plus retained cash, reports any lender shortfall, and pays the remainder to equity.

### 4.4 Continuation fund

The asset is deemed sold at reference NAV through the waterfall ledger, which crystallises GP carry (with escrow holdback) and fixes net LP value. That value is split across participating LPs pro rata to paid-in capital. A **Cash-Out** LP receives `price% x net value`. A **Roll-Over** LP receives continuation-vehicle units valued at the same transaction price, so rolling and selling LPs are priced consistently with the incoming buyers. The report gives buyer capital required, vehicle size, rolling-LP ownership, GP carry crystallised and paid, and each LP's discount cost. Both elections are validated against what the plan offers.

### 4.5 Metrics

DPI, RVPI and TVPI are net to LPs; residual NAV is valued by deemed liquidation after carry. Gross MOIC and gross IRR are pre-carry. **XIRR** uses ACT/365 (Excel-compatible), solved by integer bisection over fixed-point `ln`/`exp` on a 10^12 grid (resolution 1e-12). It searches (-99%, +10000%] for the first NPV sign change, so for conventional cash flows the root is unique.

The fund report also carries `lp_cash_flows`, the chronological net LP series (capital calls, distributions, and clawback recovered from escrow), which reconciles to the totals and is what the J-curve is drawn from.

### 4.6 Scenario format

```json
{
  "company":      { "name": "...", "start": "2021-01-01", "periods_per_year": 4, "opening_cash": "0",
                    "senior": { "principal": "60", "cash_rate_pct": "8.0",
                                "amort_pct_per_period": "1.0", "sweep_pct": "50.0" },
                    "mezz":   { "principal": "15", "pik_rate_pct": "12.0" },
                    "periods": [ { "end": "2021-04-01", "ebitda": "4.0", "other_cash_costs": "1.0" } ],
                    "exit_enterprise_value": "190" },
  "fund":         { "flows": [ { "date": "2021-01-01", "kind": "contribution", "amount": "100" } ],
                    "include_company_distributions": true, "as_of": "2023-01-01",
                    "residuals": [ { "nav": "150" } ] },
  "continuation": { "date": "2022-01-01", "asset": null, "nav": "130",
                    "lps": [ { "id": "LP-A", "paid_in": "60", "election": "cash_out" },
                             { "id": "LP-B", "paid_in": "40", "election": "roll_over" } ] }
}
```

All three sections are optional. Full examples are in `engine-rust/examples/`.

### 4.7 Modelling limits (Phase 2)

Not modelled: management fees and fund expenses, GP commitment, multiple currencies, non-pari-passu LP terms, revolvers, and tax. Covenants are tested on balances before discretionary prepayments. Clawback is settled on realised flows only; the forward-looking clawback distribution and VaR are estimated by the Phase 3 pricer (section 5).

---

## 5. The C++ pricer (Phase 3)

`pricer-cpp/` is a header-only, dependency-free C++20 Monte Carlo simulator. It prices an LP stake in a fund as a discount or premium to NAV, and quantifies the GP clawback tail risk.

```sh
make cpp-test        # 106 checks, -Werror
make cpp-sanitize    # the same tests under ASan+UBSan and ThreadSanitizer
shadownav-pricer price --plan fund.plan.json --scenario secondary.json --threads 8 --out pricing.json
```

### 5.1 Model

For each remaining portfolio company *i*, exiting at time *T* (ACT/365 years from the as-of date):

| Quantity | Process |
|---|---|
| EBITDA at exit | geometric Brownian motion: `ln E_T = ln E_0 + (mu - sigma_e^2/2) T + sigma_e sqrt(T) X_i` |
| Exit multiple | Ornstein-Uhlenbeck in log space around a long-run level: mean `ln m_lr + (ln m_0 - ln m_lr) e^(-kT)`, variance `sigma_m^2 (1 - e^(-2kT)) / (2k)` |
| Equity to the fund | `ownership * max(0, E_T * M_T - net_debt_exit)` (limited liability) |

The `2K` shocks (K EBITDA, K multiple) are jointly normal with a configured correlation structure (EBITDA-EBITDA, multiple-multiple, cross, and same-asset cross), built by Cholesky factorisation. A matrix that is not positive definite is rejected with a clear error.

Each path then flows through the **real LPA waterfall** from the OCaml plan: scheduled capital calls, deal-by-deal or pooled ledgers, preferred return, catch-up, split, and escrow. For American carry, the GP's carry is compared with the whole-fund entitlement at the end, and any clawback is settled against escrow first. The LP stake's value per path is the discounted sum of LP cash flows at the buyer's target return, including escrow recoveries. Unfunded future capital calls are paid by the buyer and reduce the price.

### 5.2 Outputs

- **Price:** expected PV, standard error, `price_pct_nav` and `discount_pct`, a 95% confidence interval, PV percentiles (p05, p50, p95), and the probability that PV falls below NAV. NAV is the LP-class value after unrealised carry, from a deemed liquidation of the marks through the waterfall (or an explicit `reported_lp_nav`).
- **Clawback risk:** expected clawback, probability of any clawback, VaR and CVaR at configurable levels, and the same for the *shortfall* the escrow cannot cover.
- **Sensitivity grid:** price as % of NAV across discount rates and exit-multiple shifts (turns of multiple on the median), using common random numbers so cells are directly comparable. This is the data behind the heatmap in section 6.
- **Distributions:** histograms of the price (as % of NAV) and of the clawback amount, so risk can be drawn, not just summarised.

Illustrative results from `pricer-cpp/examples/` at 500,000 paths (about 1.5 s on one core for the whole report, grid included):

| Example | Result |
|---|---|
| `secondary_fund_i.json` (European, 3 remaining assets, 15% target return) | 88.7% of NAV (an 11.3% discount), 95% CI 88.68% to 88.80%; 66% of paths are worth less than NAV, but the right-skewed upside lifts the mean |
| `secondary_fund_ii.json` (American, deals B and C underwater) | clawback probability 86%, expected clawback 13.7, VaR(95%) 18.0, which equals all carry already paid on deal A. The 20% escrow covers only 3.6 of it |

These use illustrative inputs; they are not market data. Each example file is a complete story: realised history plus residual marks, so the **same file** is run by the Rust engine (what has happened) and by the pricer (what is left), and the Phase 4 charts join the two.

### 5.3 Determinism and validation

| Claim | How it is established |
|---|---|
| Results do not depend on the thread count | A path's random numbers are a pure function of `(seed, path, draw)` (counter-based, no shared generator). Threads claim fixed-size blocks dynamically, but per-block statistics are merged in block order and all post-processing is single-threaded. Tests compare per-path outputs **bit for bit** across 1, 2, 3, 7 and 16 threads, and the full JSON report including the sensitivity grid |
| The waterfall kernel is correct | `make xcheck` runs the same deterministic scenarios through the exact Rust engine and the C++ kernel and requires agreement to 1e-6, for both European and American clawback cases |
| The stochastic model is correct | `E[EBITDA x multiple]` is checked against the closed form for correlated lognormals at three correlations, within 5 standard errors; the random numbers are tested for moments and independence |
| Variance reduction works | Antithetic pairs cut the standard error on a monotone payoff (tested) |
| Per-path accounting | on every path, LP distributions + GP carry = exit proceeds; clawback = escrow recovery + shortfall; shortfall <= clawback |
| Memory and thread safety | the full suite runs clean under AddressSanitizer, UndefinedBehaviorSanitizer and ThreadSanitizer |
| Portability | built `-Werror` on GCC and Clang in CI; a 500,000-path report was byte-identical between them in testing |

`-ffp-contract=off` is set so results do not depend on fused multiply-add availability, and fast-math is never enabled. **Bit-identical across thread counts is guaranteed by construction. Bit-identical across different compilers, standard libraries or CPUs is not guaranteed**, since `exp`/`log`/`cos` come from the platform's math library.

### 5.4 Scenario `pricing` section

The `fund` section has the same format as the Rust engine's, and gives the history already realised. The `pricing` section adds:

```json
"pricing": {
  "seed": 20261214, "paths": 500000, "antithetic": true,
  "discount_rate_pct": "15.0", "stake_pct": "100",
  "correlation": { "ebitda": "0.35", "multiple": "0.55", "cross": "0.15", "cross_same": "0.25" },
  "assets": [ { "name": "Alpha", "deal": "A", "ebitda0": "12", "ebitda_growth_pct": "3", "ebitda_vol_pct": "22",
                "multiple0": "11", "multiple_long_run": "10.5", "multiple_vol_pct": "18",
                "multiple_mean_reversion": "0.5", "net_debt0": "60", "net_debt_exit": "56",
                "ownership_pct": "100", "exit_date": "2028-06-30" } ],
  "future_calls": [ { "date": "2028-01-01", "amount": "5", "deal": "A" } ],
  "sensitivity": { "discount_rates_pct": ["10", "15", "20"], "multiple_shifts": ["-1", "0", "1"] },
  "var_levels": ["0.95", "0.99"]
}
```

Under American carry every flow, call and asset must name its `deal`. `--paths`, `--seed` and `--threads` override the file.

### 5.5 Modelling limits (Phase 3)

Exit proceeds are modelled directly, with one exit per asset and deterministic net debt at exit, so debt dynamics and covenant lockups from the Rust LBO model do not feed the simulation. The discount rate is the buyer's target return, supplied by the user, and paths are under the real-world measure. Distributions are lognormal. Fees, expenses and the GP's direct credit risk are not modelled: a clawback shortfall the escrow cannot cover is treated as unrecovered by LPs.

---

## 6. The Python tear-sheets (Phase 4)

`viz-python/` turns the engine's and pricer's JSON reports into the charts an investment committee reads. It depends only on `matplotlib`.

```sh
make charts          # run the whole pipeline, then draw docs/img/fund_i and docs/img/fund_ii
make viz-test        # 42 chart and data tests
python -m shadownav_viz --engine-report fund.report.json --pricing-report fund.pricing.json \
    --out charts --title "Fund I" --formats png,pdf
```

Either report can be given alone; each chart is drawn only when its data exists, and anything skipped is reported on stderr.

### 6.1 Fund I (European): realised history and secondary pricing

![One-page tear-sheet for Fund I](docs/img/fund_i/tearsheet.png)

The tear-sheet is also written as a vector `tearsheet.pdf`. Each panel is available as its own file:

| Chart | What it shows | Source |
|---|---|---|
| `j_curve` | Cumulative net cash flow to LPs, with the trough, the breakeven date, and the position including residual NAV after carry | engine `fund.lp_cash_flows` |
| `waterfall` | Each distribution split into return of capital, preferred return, catch-up and split, LP in blues and GP in oranges; plus total dollars per tier | engine `fund.allocations` |
| `nav_heatmap` | Price as % of NAV across buyer target return and exit-multiple shift, centred on par, with the base case outlined | pricer `sensitivity` |
| `risk` | Distribution of the stake's value to a buyer across 500,000 paths, and the clawback distribution with VaR | pricer histograms and VaR |

![J-curve for Fund I](docs/img/fund_i/j_curve.png)

![Waterfall for Fund I](docs/img/fund_i/waterfall.png)

![NAV sensitivity heatmap for Fund I](docs/img/fund_i/nav_heatmap.png)

### 6.2 Fund II (American): where clawback risk shows up

Fund II pays carry deal by deal. Deal A has already paid carry, but deals B and C are underwater, so the GP may have to give carry back.

![Risk chart for Fund II](docs/img/fund_ii/risk.png)

In 14% of simulated paths nothing is owed, and in about two-thirds the GP owes back the **entire** carry paid on deal A (18.0, which is why the 95% and 99% VaR coincide). The escrow averages only 4.7. The full tear-sheet is in `docs/img/fund_ii/`.

### 6.3 Guarantees

| Guarantee | How it is established |
|---|---|
| The numbers on a chart are the numbers in the report | Tests read the *drawn objects*: bar heights per distribution equal LP and GP totals, heatmap cells and labels equal the grid, line data equals the cumulative series, histogram bars plus tails equal 100% of paths |
| Charts reconcile to the ledgers | the J-curve's final point equals LP distributions + clawback recovered - paid-in from the report totals; tier totals equal the report's LP and GP totals |
| No rounding before display | amounts are parsed as exact `Decimal`s (pricer numbers with `parse_float=Decimal`); conversion to float happens only at the point of drawing |
| Reproducible files | output carries no timestamps or tool versions; rendering the same reports twice gives byte-identical PNG and PDF (tested) |
| Bad input fails clearly | wrong schema, missing file, malformed JSON, empty series, or a stale pricer report each give a specific error and a non-zero exit |

Charts are drawn without any global matplotlib state and without a display, so they run in CI and in notebooks alike.

---

## 7. Quickstart

Requires OCaml >= 4.14 with `dune` >= 3.0 and `menhir`, Rust >= 1.75 (CI pins 1.75.0), a C++20 compiler (GCC or Clang) with CMake >= 3.16, and Python >= 3.10 with `matplotlib`.

```sh
opam install dune menhir
make test            # all tests, lints, and the cross-language e2e
make e2e             # DSL -> plan -> engine + pricer -> build/reports/*.json, plus xcheck
make cpp-sanitize    # pricer under ASan+UBSan and TSan
make dsl-test        # OCaml DSL tests only
make rust-test       # Rust engine tests only
make cpp-test        # C++ pricer tests only
make viz-test        # Python chart tests only
make charts          # regenerate docs/img from fresh reports
```

Compile your own agreement:

```sh
cd lpa-dsl-ocaml
dune exec ./bin/lpac.exe -- check   examples/fund_i.lpa
dune exec ./bin/lpac.exe -- compile examples/fund_i.lpa -o plan.json
```

Diagnostics print as `file:line:col: error[E126]: message`, and the process exits 1 on any error.

## 8. Repository layout

```
shadownav/
  LICENSE                       Apache-2.0
  Makefile                      root build (dsl-*, rust-*, cpp-*, fixtures-check, xcheck, e2e)
  .github/workflows/ci.yml      CI: OCaml, Rust (pinned + stable), C++ (GCC + Clang), sanitizers, Python, e2e
  docs/img/                     generated tear-sheets embedded in this README
  tools/xcheck.py               C++ kernel vs exact Rust engine
  tools/xcheck/                 deterministic cross-check scenarios
  lpa-dsl-ocaml/                Phase 1
    dune-project
    src/ ast.ml lexer.mll parser.mly typechecker.ml(i) export.ml compile.ml
    bin/lpac.ml                 CLI
    test/test_dsl.ml            tests
    examples/*.lpa
  engine-rust/                  Phase 2
    Cargo.toml  Cargo.lock      zero dependencies
    src/  fixed date json plan waterfall xirr metrics lbo continuation scenario
    tests/                      end_to_end, no_float, fixtures/ (real OCaml output)
    examples/                   scenario files
  pricer-cpp/                   Phase 3
    CMakeLists.txt
    include/shadownav/          json date plan waterfall rng linalg model pricer (header-only)
    src/main.cpp                CLI
    tests/test_pricer.cpp       106 checks
    examples/                   secondary_fund_i.json, secondary_fund_ii.json
  viz-python/                   Phase 4
    shadownav_viz/              data (validation, exact Decimals) style charts cli
    tests/                      42 tests, fixtures/ (real engine and pricer reports)
```

## 9. Licence and disclaimer

Released under the Apache License 2.0 (see `LICENSE`).

ShadowNAV is research and engineering software. It is not investment, legal, or tax advice, and it does not replace an LPA, a fairness opinion, or counsel review.
