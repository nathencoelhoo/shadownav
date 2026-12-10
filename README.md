# ShadowNAV

**A deterministic, polyglot engine for Private Equity continuation funds, LBO covenant mechanics, and secondary-market NAV pricing.**

ShadowNAV turns the legal text of a Limited Partnership Agreement into an executable, verified plan; runs that plan through a zero-float accounting core; and prices the resulting LP stakes under stochastic exit scenarios. Each stage is a separate program in the language best suited to it, joined by a versioned JSON contract.

| Phase | Component | Language | Status |
|---|---|---|---|
| 1 | `lpa-dsl-ocaml/` LPA and covenant DSL compiler | OCaml | **Implemented** (this repo state) |
| 2 | `engine-rust/` fixed-point waterfall and LBO core | Rust | Planned |
| 3 | `pricer-cpp/` parallel secondary NAV Monte Carlo | C++20 | Planned |
| 4 | `viz-python/` institutional tear-sheets | Python | Planned |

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

### 1.4 Secondary pricing (Phase 3 design)

A secondary buyer prices an LP stake as a discount or premium to reported NAV. NAV is a stale, model-based mark, so the price should reflect the distribution of outcomes, not the mark alone. The planned pricer will:

- simulate correlated EBITDA growth and exit multiples per portfolio company over 500,000+ paths;
- push each path through the compiled waterfall and covenant logic to get LP cash flows;
- discount at a target return to obtain a price per path, and report price as a percentage of NAV;
- report the distribution of GP clawback liability and its Value-at-Risk, since clawback exposure is the tail event the escrow is sized against.

Reproducibility is a design requirement: counter-based random streams and a fixed path-to-thread partition so results are bit-identical regardless of core count.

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

## 4. Quickstart

Requires OCaml >= 4.14, `dune` >= 3.0, and `menhir`.

```sh
opam install dune menhir
make dsl-test        # unit tests
make dsl-examples    # compile examples/*.lpa to build/plans/*.plan.json
```

Compile your own agreement:

```sh
cd lpa-dsl-ocaml
dune exec ./bin/lpac.exe -- check   examples/fund_i.lpa
dune exec ./bin/lpac.exe -- compile examples/fund_i.lpa -o plan.json
```

Diagnostics print as `file:line:col: error[E126]: message`, and the process exits 1 on any error.

## 5. Repository layout

```
shadownav/
  Makefile                      root build (dsl-build, dsl-test, dsl-examples)
  .github/workflows/ci.yml      CI
  lpa-dsl-ocaml/                Phase 1
    dune-project
    src/ ast.ml lexer.mll parser.mly typechecker.ml(i) export.ml compile.ml
    bin/lpac.ml                 CLI
    test/test_dsl.ml            tests
    examples/*.lpa
  engine-rust/                  Phase 2 (planned)
  pricer-cpp/                   Phase 3 (planned)
  viz-python/                   Phase 4 (planned)
```

## 6. Disclaimer

ShadowNAV is research and engineering software. It is not investment, legal, or tax advice, and it does not replace an LPA, a fairness opinion, or counsel review.
