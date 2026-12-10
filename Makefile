# ShadowNAV root build. Phase 1: OCaml LPA/covenant DSL.
# Later phases add engine-*, pricer-*, viz-* targets and wire them into `all`/`test`.

DUNE      ?= dune
DSL_DIR   := lpa-dsl-ocaml
PLAN_DIR  := $(CURDIR)/build/plans
EXAMPLES  := fund_i fund_ii_deal_by_deal

.PHONY: all test help dsl-build dsl-test dsl-examples dsl-clean clean

all: dsl-build

test: dsl-test dsl-examples

help:
	@echo "make dsl-build     build the OCaml DSL compiler (lpac)"
	@echo "make dsl-test      run the DSL unit tests"
	@echo "make dsl-examples  compile examples/*.lpa to build/plans/*.plan.json"
	@echo "make clean         remove all build artifacts"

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

clean: dsl-clean
	rm -rf build
