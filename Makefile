.PHONY: help all clean fetch test test-doc test-loom test-scripts \
	msrv build release \
	release-archive lint lint-clippy lint-whitaker fmt \
	check-fmt markdownlint nixie spelling typecheck test-workflow-contracts \
	package-crates install-lading publish-check publish-crates \
	test-release-scripts test-stale-cache stale-cache-seed

APP ?= pgtestkit
CARGO ?= cargo
BUILD_JOBS ?=
DIST_DIR ?= dist
RELEASE_BINARIES ?= pgtestkit pg_worker
TARGET ?=
UV ?= uv
UV_ENV = UV_CACHE_DIR=.uv-cache UV_TOOL_DIR=.uv-tools
LOOM_PROFILE ?= pr
LOOM_MANIFEST ?= .config/loom-models.toml
LOOM_OUTPUT_DIR ?= target/loom-report
# lading is pinned once, in `tools/lading`, whose lock hashes it and everything
# it imports. `--locked` refuses a lock that no longer matches the project.
LADING ?= $(UV_ENV) $(UV) run --python 3.14 --project tools/lading --locked lading
LADING_INSTALLED ?= $(UV_ENV) $(UV) run --python 3.14 --project tools/lading --no-sync lading
# A `sha256sum`-format list of the archives a release may upload, written by
# `release_workspace_cli.py digests` for lading's staged archive checks.
EXPECTED_DIGESTS ?=

# The CV-005 CodeScene contracts live in shared-actions and run from a full
# commit, so a fix is a pin bump. `.github/cv005.toml` holds this repository's
# only parameters.
CV005_CONTRACTS_REF ?= 88977798a5c3bae1549afb99642529488c665276
CV005_CONTRACTS = $(UV_ENV) $(UV) tool run --python 3.13 \
	--from 'git+https://github.com/leynos/shared-actions@$(CV005_CONTRACTS_REF)\#subdirectory=packages/cv005-contracts' \
	cv005-contracts

CUPRUM_VERSION ?= 0.1.0
CYCLOPTS_VERSION ?= 4.19.0
TYPOS_CONFIG_BUILDER_VERSION ?= v0.1.3
TYPOS_CONFIG_BUILDER = $(UV_ENV) $(UV) tool run --python 3.14 --from \
	"git+https://github.com/leynos/typos-config-builder.git@$(TYPOS_CONFIG_BUILDER_VERSION)" \
	typos-config-builder
CMD_MOX_VERSION ?= 0.2.0
HYPOTHESIS_VERSION ?= 6.167.1
PYTEST_VERSION ?= 9.0.2
PYTEST_XDIST_VERSION ?= 3.8.0
PYYAML_VERSION ?= 6.0.3
SCRIPT_PY_TESTS := scripts/tests/test_cluster_sources_loader_contract.py \
	scripts/tests/test_cluster_sources_properties.py \
	scripts/tests/test_cluster_tier_coverage_contract.py \
	scripts/tests/test_github_release_script.py \
	scripts/tests/test_lading_config_contract.py \
	scripts/tests/test_lint_gate_union_contract.py \
	scripts/tests/test_loom_cli.py \
	scripts/tests/test_loom_contracts.py \
	scripts/tests/test_loom_discovery.py \
	scripts/tests/test_loom_manifest.py \
	scripts/tests/test_loom_process.py \
	scripts/tests/test_loom_properties.py \
	scripts/tests/test_loom_runner.py \
	scripts/tests/test_loom_runner_report.py \
	scripts/tests/test_loom_schedule_contract.py \
	scripts/tests/test_loom_schedule_e2e.py \
	scripts/tests/test_loom_schedule_gate.py \
	scripts/tests/test_loom_schedule_properties.py \
	scripts/tests/test_loom_schedule_publish.py \
	scripts/tests/test_loom_schedule_reading.py \
	scripts/tests/test_loom_workflow_contract.py \
	scripts/tests/test_markdown_gate_contract.py \
	scripts/tests/test_markdown_gate_e2e.py \
	scripts/tests/test_msrv_check.py \
	scripts/tests/test_nextest_filters_contract.py \
	scripts/tests/test_nextest_filters_properties.py \
	scripts/tests/test_nextest_tier_contract.py \
	scripts/tests/test_release_archive.py \
	scripts/tests/test_release_archive_failures.py \
	scripts/tests/test_release_publishing_contract.py \
	scripts/tests/test_release_scripts_lane_contract.py \
	scripts/tests/test_release_steps.py \
	scripts/tests/test_release_workflow_contract.py \
	scripts/tests/test_runner_placement.py \
	scripts/tests/test_root_archive_execution.py \
	scripts/tests/test_rustc_wrapper_contract.py \
	scripts/tests/test_serial_group_contract.py \
	scripts/tests/test_serial_group_faults_contract.py \
	scripts/tests/test_serial_inventory_properties.py \
	scripts/tests/test_workflow_reader.py \
	scripts/tests/test_timeout_exactness_contract.py \
	scripts/tests/test_timeout_ordering_contract.py \
	scripts/tests/test_timeout_reading_contract.py \
	scripts/tests/test_timeout_reading_properties.py
# Modules whose examples are collected as doctests alongside the suites.
SCRIPT_PY_DOCTESTS := scripts/loom_discovery.py \
	scripts/loom_execution.py \
	scripts/loom_manifest.py \
	scripts/loom_run.py \
	scripts/loom_process.py \
	scripts/loom_report.py \
	scripts/loom_runner.py \
	scripts/loom_fetch.py \
	scripts/loom_history.py \
	scripts/loom_listing.py \
	scripts/loom_schedule_gate.py \
	scripts/msrv_check.py \
	scripts/tests/loom_history_fakes.py \
	scripts/tests/loom_runner_fakes.py \
	scripts/tests/nextest_filters.py \
	scripts/tests/release_stand_ins.py \
	scripts/tests/release_workflows.py \
	scripts/tests/serial_inventory.py \
	scripts/tests/runner_placement.py \
	scripts/tests/rustc_wrapper.py \
	scripts/tests/workflow_reader.py
SCRIPT_PYTEST = $(UV_ENV) $(UV) run --no-project --python 3.13 \
	--with cmd-mox==$(CMD_MOX_VERSION) \
	--with cuprum==$(CUPRUM_VERSION) \
	--with cyclopts==$(CYCLOPTS_VERSION) \
	--with hypothesis==$(HYPOTHESIS_VERSION) \
	--with pytest==$(PYTEST_VERSION) \
	--with pytest-xdist==$(PYTEST_XDIST_VERSION) \
	--with pyyaml==$(PYYAML_VERSION) python -m pytest
MANIFEST_VERSION := $(strip $(shell awk '\
	/^\[package\]$$/ { in_package = 1; next } \
	/^\[/ { if (in_package) exit; next } \
	in_package && /^version[[:space:]]*=/ { \
		if (match($$0, /"([^"]+)"/)) { \
			print substr($$0, RSTART + 1, RLENGTH - 2); \
			exit; \
		} \
	}' Cargo.toml))
VERSION ?= $(MANIFEST_VERSION)
ifeq ($(strip $(VERSION)),)
# Immediate assignment keeps the read-time fatal error while remaining a
# plain variable statement that static Makefile parsers can represent.
VERSION_GUARD := $(error VERSION is empty; set [package].version in Cargo.toml or pass VERSION explicitly)
endif
CLIPPY_FLAGS ?= --all-targets --all-features -- -D warnings
RUSTDOC_FLAGS ?= --cfg docsrs -D warnings
# The local CLI must stay on the version bundled by the pinned
# DavidAnson/markdownlint-cli2-action commit in `.github/workflows/ci.yml`.
# `scripts/tests/test_markdown_gate_contract.py` holds the pairing.
MARKDOWNLINT_CLI2_VERSION ?= 0.23.2
MDLINT ?= npx --yes markdownlint-cli2@$(MARKDOWNLINT_CLI2_VERSION)
# `make fmt` and `make check-fmt` call mdtablefix directly. `--git` selects the
# Markdown files Git tracks and `--include-untracked` adds the untracked files
# Git does not ignore, so a new document is formatted before it is staged.
# Both modes need mdtablefix 0.6.0 or later; CI pins the version at the
# install-mdtablefix step.
MDTABLEFIX ?= mdtablefix
MDTABLEFIX_SELECT = --git --include-untracked
MDTABLEFIX_RULES = --wrap --renumber --breaks --ellipsis --fences
WHITAKER ?= whitaker
NIXIE ?= nixie
INTERROGATE ?= interrogate
# Cargo target directories hold build output the repository does not own, and
# this gate scans the whole tree. Interrogate 1.7.0 resolves each `--exclude` to
# an absolute path and skips a file when its path matches "<exclude>*" under
# fnmatch, where `*` also crosses `/`, so a pattern must end in `/*` (a bare
# `target` would also skip `target_utils.py`). `target/*` prunes the root
# directory and `*/target/*` a nested crate's. `CARGO_TARGET_DIR` and
# `CARGO_BUILD_TARGET_DIR` are excluded too, with fnmatch metacharacters in
# their values escaped. Owned Python under a directory literally named `target`
# would be skipped, so the lint recipe fails if Git tracks any. `uv` creates
# lading's environment in `tools/lading/.venv` on the first `make
# publish-check`, and that is third-party Python too.
fnmatch_escape = $(subst ?,[?],$(subst *,[*],$(subst [,[[],$(1))))
INTERROGATE_EXCLUDES := --exclude .uv-cache --exclude .uv-tools \
	--exclude tools/lading/.venv \
	--exclude 'target/*' --exclude '*/target/*' \
	$(if $(CARGO_TARGET_DIR),--exclude '$(call fnmatch_escape,$(CARGO_TARGET_DIR))/*') \
	$(if $(CARGO_BUILD_TARGET_DIR),--exclude '$(call fnmatch_escape,$(CARGO_BUILD_TARGET_DIR))/*')
PY_DOCSTRING_COVERAGE ?= 100

# The development build standard (concordat rule `rust-build-defaults`):
# the parallel rustc frontend and, on Linux, the mold linker. An assigned
# RUSTFLAGS replaces every `rustflags` table in .cargo/config.toml, so each
# recipe that sets it composes these onto any inherited value (CI's
# setup-rust exports one), except coverage, which stays on LLVM and the
# platform linker.
BUILD_HOST_OS := $(shell uname -s)
STANDARD_RUSTFLAGS := -Zthreads=8$(if $(filter Linux,$(BUILD_HOST_OS)), -Clink-arg=-fuse-ld=mold)

test-workflow-contracts: ## Check the CV-005 CodeScene workflow contracts
	$(CV005_CONTRACTS) check --repository .

build: ## Build debug binary
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }$(STANDARD_RUSTFLAGS)" $(CARGO) build $(BUILD_JOBS) --bin "$(APP)"

release: ## Build release binaries
	RUSTFLAGS="$${RUSTFLAGS-}" $(CARGO) build $(BUILD_JOBS) --release $(foreach bin,$(RELEASE_BINARIES),--bin $(bin))

# `nixie` and `test-loom` are deliberately outside the local gate. Nixie and
# Merman are not provisioned by local Make, and Loom is opt-in and bounded at
# ten minutes in CI. `AGENTS.md` states when each must be run by hand.
all: check-fmt markdownlint lint test test-scripts test-release-scripts spelling test-workflow-contracts ## Perform local commit gates except nixie and test-loom (see AGENTS.md)

clean: ## Remove build artefacts
	$(CARGO) clean
	rm -rf "$(DIST_DIR)" .uv-cache .uv-tools

fetch: ## Download the locked dependencies once
	$(CARGO) fetch --locked

# The documentation examples run last, through `$(MAKE) test-doc`, not as a
# prerequisite: Make runs every prerequisite before the recipe, so a test-doc
# prerequisite would run before the suite.
test: fetch ## Run tests with warnings treated as errors
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }-D warnings $(STANDARD_RUSTFLAGS)" $(CARGO) test --no-run --all-targets --all-features $(BUILD_JOBS)
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }-D warnings $(STANDARD_RUSTFLAGS)" $(CARGO) nextest run --all-targets --all-features $(BUILD_JOBS)
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }-D warnings $(STANDARD_RUSTFLAGS)" $(CARGO) nextest run --tests --workspace --no-default-features --features dev-worker $(BUILD_JOBS)
	$(MAKE) test-doc

# The stale-cache regressions start real clusters from a tree that already
# holds PostgreSQL. Name one, such as a complete binary cache entry, in
# PGTESTKIT_STALE_CACHE_SEED; it is only read. Without one, a release is
# fetched first, outside any test's time limit.
PGTESTKIT_STALE_CACHE_SEED ?=
STALE_CACHE_PG ?= 18.7.0
STALE_CACHE_FETCH = $(CURDIR)/target/stale-cache-seed
STALE_CACHE_NEXTEST ?= $(CARGO) nextest run
STALE_CACHE_BIN = $(abspath $(or $(CARGO_TARGET_DIR),$(CARGO_BUILD_TARGET_DIR),target))/debug

test-stale-cache: fetch $(if $(PGTESTKIT_STALE_CACHE_SEED),,stale-cache-seed) ## Start clusters over stale cache entries
	PGTESTKIT_STALE_CACHE_SEED="$(or $(PGTESTKIT_STALE_CACHE_SEED),$(STALE_CACHE_FETCH)/install/$(STALE_CACHE_PG))" \
		$(STALE_CACHE_NEXTEST) --all-targets --all-features --run-ignored ignored-only \
		-E 'binary(=timezone_regression)' $(BUILD_JOBS)

stale-cache-seed: fetch ## Install PostgreSQL for the stale-cache regressions
	$(CARGO) build --all-features --bins $(BUILD_JOBS)
	PG_VERSION_REQ="=$(STALE_CACHE_PG)" PG_RUNTIME_DIR="$(STALE_CACHE_FETCH)/install" \
		PG_DATA_DIR="$(STALE_CACHE_FETCH)/data" PG_BINARY_CACHE_DIR="$(STALE_CACHE_FETCH)/cache" \
		PG_PASSWORD=postgres PG_EMBEDDED_WORKER="$(STALE_CACHE_BIN)/pg_worker" \
		"$(STALE_CACHE_BIN)/pgtestkit"

# nextest cannot run documentation examples, so `make test` above never
# compiled one: every `# Examples` block in this crate was unchecked prose
# until this target existed.
test-doc: ## Run the documentation examples
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }-D warnings $(STANDARD_RUSTFLAGS)" $(CARGO) test --doc --all-features $(BUILD_JOBS)

test-loom: ## Run the Loom model inventory under an exploration profile
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }$(STANDARD_RUSTFLAGS)" \
		$(UV_ENV) $(UV) run --script scripts/loom_runner.py \
		--profile "$(LOOM_PROFILE)" \
		--manifest "$(LOOM_MANIFEST)" \
		--output-dir "$(LOOM_OUTPUT_DIR)" \
		--cargo "$(CARGO)"

test-scripts: ## Run the Python release-tooling tests
	$(SCRIPT_PYTEST) -n auto $(SCRIPT_PY_TESTS) -c /dev/null --rootdir=. -p no:cacheprovider
	# The doctest run stays serial: it imports a few modules and takes seconds.
	$(SCRIPT_PYTEST) --doctest-modules $(SCRIPT_PY_DOCTESTS) -c /dev/null --rootdir=. -p no:cacheprovider

msrv: ## Build at the declared rust-version against a lockfile resolved for it
	$(UV) run --no-project --python 3.13 scripts/msrv_check.py

release-archive: ## Package release binaries for cargo-binstall
	@test -n "$(TARGET)" || (echo "TARGET is required" >&2; exit 1)
	@test "$(MANIFEST_VERSION)" = "$(VERSION)" || \
		(echo "VERSION ($(VERSION)) must match Cargo.toml package version ($(MANIFEST_VERSION))" >&2; exit 1)
	RUSTFLAGS="$${RUSTFLAGS-}" $(UV) run --script scripts/release_archive.py "$(TARGET)" \
		--release-version "$(VERSION)" \
		--dist-dir "$(DIST_DIR)" \
		--cargo "$(CARGO)" \
		$(if $(BUILD_JOBS),--build-jobs "$(BUILD_JOBS)") \
		$(foreach bin,$(RELEASE_BINARIES),--binary $(bin))

# The release recipes below ship, so they follow `release`: each assigns
# `RUSTFLAGS`, which displaces the `rustflags` in `.cargo/config.toml` and with
# them the mold linker a release runner does not install, and each keeps the
# caller's own flags. Archive bytes do not depend on the flags.
#
# Cargo packages the root package, the only one here, so no name is needed.
package-crates: ## Package and verify the published crate from a clean checkout
	RUSTFLAGS="$${RUSTFLAGS-}" $(CARGO) package --locked

install-lading: ## Install the locked release tool without running it
	$(UV_ENV) $(UV) sync --python 3.14 --project tools/lading --locked

# Runs lading's pre-flight first unless `LADING_SKIP_PREFLIGHT` is set. See
# docs/releasing.md.
publish-check: ## Rehearse the release with lading, without uploading anything
	RUSTFLAGS="$${RUSTFLAGS-}" $(LADING) publish --workspace-root .$(if $(strip $(EXPECTED_DIGESTS)), --expect-digests "$(EXPECTED_DIGESTS)")

# For `release.yml`, which has already tested the commit and obtained a
# short-lived token. `--no-sync` keeps uv from syncing lading's environment.
# Cargo can fetch dependencies and run build scripts while the token is
# present. An upload without the candidate digests is refused before lading
# starts.
publish-crates: ## Publish the crate to crates.io (release workflow only)
	$(if $(strip $(EXPECTED_DIGESTS)),,$(error publish-crates needs EXPECTED_DIGESTS, the candidate's archive digests))
	RUSTFLAGS="$${RUSTFLAGS-}" $(LADING_INSTALLED) publish --workspace-root . --live --forbid-dirty --skip-preflight --expect-digests "$(EXPECTED_DIGESTS)"

# Python 3.14 matches the release workflow, and the modules need it: see
# scripts/release/README.md. Doctests run too, so each module's examples stay
# true.
test-release-scripts: ## Test the scripts that authorize and verify a release
	PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=scripts/release:scripts/release/tests \
		$(UV_ENV) $(UV) run --no-project --python 3.14 \
		--with pytest==$(PYTEST_VERSION) \
		--with hypothesis==$(HYPOTHESIS_VERSION) \
		python -m pytest -q -c /dev/null --rootdir=. -p no:cacheprovider \
		--doctest-modules scripts/release

lint: lint-clippy lint-whitaker yamllint actionlint ## Run Clippy and the Whitaker Dylint suite with warnings denied

lint-clippy: ## Run docstring coverage, rustdoc and Clippy with warnings denied
	@owned="$$(git ls-files -- ':(glob)target/**/*.py' ':(glob)**/target/**/*.py' 2>/dev/null)"; \
	  if [ -n "$$owned" ]; then \
	    printf '%s\n' "interrogate: tracked Python under a target/ directory is excluded from the gate; move it:" "$$owned" >&2; \
	    exit 1; \
	  fi
	$(INTERROGATE) --fail-under $(PY_DOCSTRING_COVERAGE) $(INTERROGATE_EXCLUDES) .
	RUSTDOCFLAGS="$(RUSTDOC_FLAGS)" RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }$(STANDARD_RUSTFLAGS)" $(CARGO) doc --workspace --no-deps $(BUILD_JOBS)
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }$(STANDARD_RUSTFLAGS)" $(CARGO) clippy $(CLIPPY_FLAGS)

# Whitaker builds with its own installer-managed toolchain, which must not
# inherit this repository's development flags, backend or linker, so the route
# clears them. `RUSTFLAGS` is assigned empty rather than removed: an empty
# assignment is a boundary the Concordat rule can read, and with the variable
# unset Cargo would fall back to the flags in .cargo/config.toml. Dylint reads
# the warning policy from DYLINT_RUSTFLAGS.
WHITAKER_CLEAN_ENV = env -u CARGO_ENCODED_RUSTFLAGS \
	-u CARGO_BUILD_RUSTFLAGS \
	-u CARGO_PROFILE_DEV_CODEGEN_BACKEND -u CARGO_BUILD_TARGET \
	-u CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER \
	-u CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS \
	-u CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER \
	-u CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS \
	-u CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER \
	-u CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS -u CFLAGS -u LDFLAGS \
	RUSTFLAGS=

# --all: installer 0.2.12 prunes staged libraries by file name, so every
# library that the installation did not request is removed and the staging
# directory holds only the aggregate suite. An earlier installer leaves
# standalone lint libraries beside the suite, and `--all` then aborts rustc
# with "duplicate specification of lint" before any consumer source compiles.
# Keep WHITAKER_INSTALLER_VERSION at 0.2.12 or later.
# --fail-on-no-libraries keeps a missing suite from passing as a clean lint.
#
# --ignore-rust-version: the Whitaker Dylint driver toolchain predates the
# rust-version of some dependencies; the repo toolchain still enforces MSRV.
lint-whitaker: ## Run the Whitaker Dylint suite with clean driver inputs and warnings denied
	$(WHITAKER_CLEAN_ENV) DYLINT_RUSTFLAGS="-D warnings" $(WHITAKER) --all --fail-on-no-libraries -- --all-targets --all-features --ignore-rust-version

typecheck: ## Typecheck the workspace
	RUSTFLAGS="$${RUSTFLAGS:+$$RUSTFLAGS }$(STANDARD_RUSTFLAGS)" $(CARGO) check --workspace --all-targets --all-features $(BUILD_JOBS)

fmt: ## Format Rust and Markdown sources
	$(CARGO) fmt --all
	$(MDTABLEFIX) --in-place $(MDTABLEFIX_SELECT) $(MDTABLEFIX_RULES)
	$(MDLINT) --fix

check-fmt: ## Verify formatting
	$(CARGO) fmt --all -- --check
	$(MDTABLEFIX) --check $(MDTABLEFIX_SELECT) $(MDTABLEFIX_RULES)

markdownlint: spelling ## Lint Markdown files and enforce spelling
	$(MDLINT)

spelling: ## Enforce en-GB-oxendict spelling
	$(TYPOS_CONFIG_BUILDER) gate --repository .

nixie: ## Validate Mermaid diagrams
	nixie --no-sandbox

help: ## Show available targets
	@grep -E '^[a-zA-Z_-]+:.*?##' $(MAKEFILE_LIST) | \
	awk 'BEGIN {FS=":"; printf "Available targets:\n"} {printf "  %-20s %s\n", $$1, $$2}'

YAMLLINT ?= yamllint
ACTIONLINT ?= actionlint

.PHONY: yamllint actionlint

# yamllint reads `.yamllint.yml`, which extends `.yamllint-estate.yml`, and
# resolves that path against the current directory, so run it from the root.
yamllint: SHELL := bash
yamllint: .SHELLFLAGS := -eo pipefail -c
yamllint: ## Lint every tracked YAML file strictly
	git ls-files -z '*.yml' '*.yaml' | xargs -0 -r $(YAMLLINT) --strict --

actionlint: ## Lint the GitHub Actions workflows, including their shell scripts
	$(ACTIONLINT)
