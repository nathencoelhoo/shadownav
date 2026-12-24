# ShadowNAV root build.
#   Phase 1: OCaml LPA/covenant DSL        (dsl-*)
#   Phase 2: Rust fixed-point engine       (rust-*)
#   Phase 3: C++20 Monte Carlo pricer      (cpp-*)
#   Cross-language contracts               (fixtures-check, xcheck, e2e)
# Phase 4 (Python viz) adds its targets here.

DUNE       ?= dune
CARGO      ?= cargo
CMAKE      ?= cmake
PYTHON     ?= python3
DSL_DIR    := lpa-dsl-ocaml
RUST_DIR   := engine-rust
CPP_DIR    := pricer-cpp
CPP_BUILD  := $(CPP_DIR)/build
PLAN_DIR   := $(CURDIR)/build/plans
REPORT_DIR := $(CURDIR)/build/reports
ENGINE     := $(CURDIR)/$(RUST_DIR)/target/release/shadownav-engine
PRICER     := $(CURDIR)/$(CPP_BUILD)/shadownav-pricer
EXAMPLES   := fund_i fund_ii_deal_by_deal
SAN        ?= address,undefined thread

.PHONY: all test help clean \
        dsl-build dsl-test dsl-examples dsl-clean \
        rust-build rust-test rust-lint rust-clean \
        cpp-build cpp-test cpp-sanitize cpp-clean \
        fixtures-check xcheck e2e

all: dsl-build rust-build cpp-build

test: dsl-test rust-lint rust-test cpp-test e2e

help:
	@echo "make dsl-build       build the OCaml DSL compiler (lpac)"
	@echo "make dsl-test        run the DSL unit tests"
	@echo "make dsl-examples    compile examples/*.lpa to build/plans/*.plan.json"
	@echo "make rust-build      build the Rust engine (release, overflow checks on)"
	@echo "make rust-test       run the engine unit + integration tests"
	@echo "make rust-lint       rustfmt --check and clippy -D warnings"
	@echo "make cpp-build       build the C++20 pricer (-Werror)"
	@echo "make cpp-test        run the pricer tests (98 checks)"
	@echo "make cpp-sanitize    pricer tests under ASan+UBSan and TSan (SAN=... to choose)"
	@echo "make fixtures-check  committed engine fixtures == freshly compiled plans"
	@echo "make xcheck          C++ pricer waterfall == exact Rust engine"
	@echo "make e2e             DSL -> plan -> engine + pricer -> reports in build/reports"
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

# ------------------------------------------------------------------ C++ pricer
cpp-build:
	$(CMAKE) -S $(CPP_DIR) -B $(CPP_BUILD) -DCMAKE_BUILD_TYPE=Release -DSN_WERROR=ON
	$(CMAKE) --build $(CPP_BUILD) --parallel

cpp-test: cpp-build
	ctest --test-dir $(CPP_BUILD) --output-on-failure

# Sanitizer builds live beside the normal one; SAN="thread" runs just TSan.
cpp-sanitize:
	for san in $(SAN); do \
	  d=$(CPP_DIR)/build-san-$$(echo $$san | tr ',' '_'); \
	  $(CMAKE) -S $(CPP_DIR) -B $$d -DCMAKE_BUILD_TYPE=RelWithDebInfo -DSN_WERROR=ON -DSN_SANITIZE=$$san && \
	  $(CMAKE) --build $$d --parallel && $$d/test_pricer || exit 1; \
	done

cpp-clean:
	rm -rf $(CPP_DIR)/build $(CPP_DIR)/build-san-*

# ------------------------------------------------------------ cross-language
# The engine's test fixtures are real compiler output; fail if they drift.
fixtures-check: dsl-examples
	for ex in $(EXAMPLES); do \
	  diff -u $(RUST_DIR)/tests/fixtures/$$ex.plan.json $(PLAN_DIR)/$$ex.plan.json || \
	    { echo "fixture $$ex is stale: re-copy build/plans/$$ex.plan.json"; exit 1; }; \
	done
	@echo "fixtures match the OCaml compiler output"

# The C++ floating-point waterfall must reproduce the exact Rust i128 engine.
xcheck: dsl-examples rust-build cpp-build
	$(PYTHON) tools/xcheck.py $(ENGINE) $(PRICER) $(PLAN_DIR) tools/xcheck

e2e: fixtures-check rust-build cpp-build
	mkdir -p $(REPORT_DIR)
	$(ENGINE) run --plan $(PLAN_DIR)/fund_i.plan.json \
	  --scenario $(RUST_DIR)/examples/scenario_fund_i.json --out $(REPORT_DIR)/fund_i.report.json
	$(ENGINE) run --plan $(PLAN_DIR)/fund_ii_deal_by_deal.plan.json \
	  --scenario $(RUST_DIR)/examples/scenario_fund_ii_clawback.json --out $(REPORT_DIR)/fund_ii.report.json
	$(PRICER) price --plan $(PLAN_DIR)/fund_i.plan.json \
	  --scenario $(CPP_DIR)/examples/secondary_fund_i.json --out $(REPORT_DIR)/secondary_fund_i.pricing.json
	$(PRICER) price --plan $(PLAN_DIR)/fund_ii_deal_by_deal.plan.json \
	  --scenario $(CPP_DIR)/examples/secondary_fund_ii.json --out $(REPORT_DIR)/secondary_fund_ii.pricing.json
	$(PYTHON) tools/xcheck.py $(ENGINE) $(PRICER) $(PLAN_DIR) tools/xcheck
	@echo "reports written to build/reports"

clean: dsl-clean rust-clean cpp-clean
	rm -rf build
