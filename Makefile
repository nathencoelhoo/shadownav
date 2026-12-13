# ShadowNAV root build.
#   Phase 1: OCaml LPA/covenant DSL        (dsl-*)
#   Phase 2: Rust fixed-point engine       (rust-*)
#   Cross-language contract test           (e2e)
# Phases 3 (C++ pricer) and 4 (Python viz) add their targets here.

DUNE      ?= dune
CARGO     ?= cargo
DSL_DIR   := lpa-dsl-ocaml
RUST_DIR  := engine-rust
PLAN_DIR  := $(CURDIR)/build/plans
REPORT_DIR := $(CURDIR)/build/reports
ENGINE    := $(CURDIR)/$(RUST_DIR)/target/release/shadownav-engine
EXAMPLES  := fund_i fund_ii_deal_by_deal

.PHONY: all test help clean \
        dsl-build dsl-test dsl-examples dsl-clean \
        rust-build rust-test rust-lint rust-clean \
        fixtures-check e2e

all: dsl-build rust-build

test: dsl-test rust-lint rust-test e2e

help:
	@echo "make dsl-build       build the OCaml DSL compiler (lpac)"
	@echo "make dsl-test        run the DSL unit tests"
	@echo "make dsl-examples    compile examples/*.lpa to build/plans/*.plan.json"
	@echo "make rust-build      build the Rust engine (release, overflow checks on)"
	@echo "make rust-test       run the engine unit + integration tests"
	@echo "make rust-lint       rustfmt --check and clippy -D warnings"
	@echo "make fixtures-check  committed engine fixtures == freshly compiled plans"
	@echo "make e2e             DSL -> plan -> engine -> reports in build/reports"
	@echo "make clean           remove all build artifacts"

# ------------------------------------------------------------------ OCaml DSL
dsl-build:
	cd $(DSL_DIR) && $(DUNE) build --root .

dsl-test:
	cd $(DSL_DIR) && $(DUNE) runtest --root . --force

dsl-examples: dsl-build
	mkdir -p $(PLAN_DIR)
	for ex in $(EXAMPLES); do \
	  (cd $(DSL_DIR) && $(DUNE) exec --root . ./bin/lpac.exe -- compile examples/$$ex.lpa -o $(PLAN_DIR)/$$ex.plan.json) || exit 1; \
	done

dsl-clean:
	cd $(DSL_DIR) && $(DUNE) clean --root .

# ---------------------------------------------------------------- Rust engine
rust-build:
	cd $(RUST_DIR) && $(CARGO) build --release --locked

rust-test:
	cd $(RUST_DIR) && $(CARGO) test --locked

rust-lint:
	cd $(RUST_DIR) && $(CARGO) fmt --check
	cd $(RUST_DIR) && $(CARGO) clippy --locked --all-targets -- -D warnings

rust-clean:
	cd $(RUST_DIR) && $(CARGO) clean

# ------------------------------------------------------------ cross-language
# The engine's test fixtures are real compiler output; fail if they drift.
fixtures-check: dsl-examples
	for ex in $(EXAMPLES); do \
	  diff -u $(RUST_DIR)/tests/fixtures/$$ex.plan.json $(PLAN_DIR)/$$ex.plan.json || \
	    { echo "fixture $$ex is stale: re-copy build/plans/$$ex.plan.json"; exit 1; }; \
	done
	@echo "fixtures match the OCaml compiler output"

e2e: fixtures-check rust-build
	mkdir -p $(REPORT_DIR)
	$(ENGINE) run --plan $(PLAN_DIR)/fund_i.plan.json \
	  --scenario $(RUST_DIR)/examples/scenario_fund_i.json --out $(REPORT_DIR)/fund_i.report.json
	$(ENGINE) run --plan $(PLAN_DIR)/fund_ii_deal_by_deal.plan.json \
	  --scenario $(RUST_DIR)/examples/scenario_fund_ii_clawback.json --out $(REPORT_DIR)/fund_ii.report.json
	@echo "reports written to build/reports"

clean: dsl-clean rust-clean
	rm -rf build
