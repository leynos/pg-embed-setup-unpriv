# Migrate OrthoConfig v0.11.0 to v0.12.0 for pg-embed-setup-unpriv (#463)

This ExecPlan (execution plan) is a living document. The sections `Constraints`,
`Tolerances`, `Risks`, `Progress`, `Surprises & discoveries`, `Decision log`,
`Outcomes & retrospective`, `Conformance basis`, and `Verification plan` must
be kept up to date as work proceeds.

Status: COMPLETE (merge pending)

Branch: `issue-463-migrate-from-ortho-config-v0-11-0-to-v0-12-0`

Roadmap item: none. The governing issue is
[#463](https://github.com/leynos/pg-embed-setup-unpriv/issues/463); the
superseded open rollout issue is
[#366](https://github.com/leynos/pg-embed-setup-unpriv/issues/366).

## Purpose / big picture

`pg-embed-setup-unpriv` reads its bootstrap configuration from `PG_*`
environment variables and an optional `.pg.toml` through the `ortho_config`
facade. This plan moves the crate from the published `ortho_config` 0.11.0
release to 0.12.0 without changing the configuration names, the zero
configuration promise, the CLI surface, or the generated help text.

Before the change, a caller with no `PG_*` variable and no `.pg.toml` obtains
`PgEnvCfg::default()`, and `pg_embedded_setup_unpriv --help` prints the same
static help block that `tests/cli.rs` snapshots. A caller that names a
configuration file through `PG_CONFIG_PATH` can have a broken selected file
quietly ignored when a valid automatic candidate exists. After the change, the
same default and CLI behaviour is preserved, while a non-empty `PG_CONFIG_PATH`
becomes a required choice: a missing, unreadable, or malformed selected file
fails the load even when `.pg.toml` would have loaded.

The observable acceptance is: the repository's canonical gates pass on the
locked 0.12.0 graph, the new selector regression tests fail on 0.11.0 and pass
on 0.12.0, and the dependency graph contains exactly one `ortho_config`,
`ortho_config_macros`, and `ortho_l10n`, all at 0.12.0.

## Constraints

- Preserve the public `PgEnvCfg` type, its field names, the `PG_` prefix, the
  `.pg.toml` automatic candidate, and the zero-configuration fallback from
  #317/#318.
- `PgEnvCfg::load()` must continue to pass only a synthetic executable name to
  the generated loader; the library must not consume an embedding application's
  command-line arguments.
- Preserve the CLI contract in `tests/cli.rs`: `--version` and `--help` succeed
  without bootstrap work and the help snapshot remains byte-identical.
- Keep the `json5`, `yaml`, and `toml` features enabled on `ortho_config`, and
  keep its default features (the facade's default `serde_json` and `toml`
  features must not be disabled). Do not add the optional `metrics` feature.
- Keep the crate's declared Rust floor at 1.94 and the
  `nightly-2026-11-30` pin unless a test demonstrates that the migrated graph
  requires a newer compiler. Upstream's own floor is 1.89.0.
- Import the two release documents byte-for-byte. Never edit imported upstream
  text; record source, tag, commit, destination, and SHA-256 separately.
- All new tests must inject environment and file sources through `MapEnv`.
  Process environment mutation and `std::env::set_current_dir` remain forbidden
  by `clippy.toml`; binary-level checks use child processes.
- Only `ortho_config`, `ortho_config_macros`, and `ortho_l10n` may change
  version. Any other resolved-package change must be shown to be a required
  transitive consequence of the facade release.
- Do not merge the pull request or publish a release.

## Tolerances (exception triggers)

The authorized overrun measured at the assessed head `e8a764b` is recorded in
D14.

- Files: stop if implementation changes more than 10 non-ExecPlan files.
  Exclude this ExecPlan from the count.
- Code: stop if net production and test lines exceed 300. Measure with
  `git diff --numstat` over `src/**` and `tests/**`, excluding this ExecPlan.
- Configuration: stop if net lines in `Cargo.toml` and `Cargo.lock` exceed
  220 beyond the version-only changes and their unavoidable resolver rows.
- Documentation: stop if non-ExecPlan documentation changes exceed 4,500 net
  lines. This budget accommodates the byte-for-byte 3,402-line user guide and
  the 378-line migration guide; it is not an invitation for unrelated prose.
- Interface: stop if a public API change beyond the version requirement is
  needed.
- Dependencies: stop if a dependency other than the three OrthoConfig packages
  needs a direct manifest change.
- Iterations: after three focused attempts at the same failing gate, stop and
  report the log rather than guessing.
- Ambiguity: stop and present options if the byte-for-byte import conflicts
  with the Markdown or spelling gate in a way that cannot be resolved by a
  scoped ignore.

No comparable historical ExecPlan exists in this repository for a facade
version bump; #366's issue text is the closest precedent and supplies the
applicability-matrix and provenance expectations carried into this plan.

## Risks

- Risk: the 0.12 resolver pulls a different transitive graph than 0.11.
  Severity: low. Likelihood: low. Mitigation: compare `Cargo.lock` package set
  before and after; use a targeted
  `cargo update -p ortho_config --precise 0.12.0`; require `cargo tree -i`
  evidence for every changed row.
- Risk: the stricter explicit-selector policy changes an existing test or an
  application fallback. Severity: medium. Likelihood: low. Mitigation: search
  for `PG_CONFIG_PATH` and `CONFIG_PATH`; the repository has no current test
  that sets either, so add characterization coverage deliberately.
- Risk: imported upstream Markdown fails the repository's Markdown lint or
  spelling gate. Severity: medium. Likelihood: medium. Mitigation: import
  byte-for-byte first, run the gate, and if needed add a narrowly scoped ignore
  for the two vendored files rather than editing upstream text.
- Risk: the Windows path-shape change is not exercised locally. Severity: low.
  Likelihood: medium. Mitigation: keep the existing fully qualified temporary
  directory in injected tests; record that the Windows CI lane is the platform
  evidence.
- Risk: compile admission is heavily queued by other agents. Severity: low.
  Likelihood: high. Mitigation: start gates once, allow long timeouts, do not
  spawn competing builds, and report `build-limits-status` only if unhealthy.

## Progress

- [x] (2026-12-02 11:20Z) Branch renamed to
  `issue-463-migrate-from-ortho-config-v0-11-0-to-v0-12-0`; remote branch
  created and tracking configured; Lody session renamed; issue #463 annotated
  with the session link.
- [x] (2026-12-02 11:25Z) Release tag resolved to
  `00d273c3bf3fa0b8009195c67be354df907c4a41`; both documents downloaded and
  SHA-256 verified against the issue.
- [x] (2026-12-02 14:30Z) Baseline captured at
  `b01477372bfcebbada467d48433ae71b806ba77f` on rustc
  `1.102.0-nightly (2be539647 2026-11-29)` with `ortho_config` 0.11.0:
  check-fmt, spelling, markdownlint, interrogate, rustdoc, clippy, Whitaker,
  yamllint, and actionlint passed; `make test` passed 1,260 tests with 22
  skipped (all features), 968 tests with 8 skipped (`dev-worker`), the UI
  trybuild target, and 123 doctests with 16 ignored; `make test-scripts` passed
  310 + 8 tests; `make test-workflow-contracts` passed with no findings. The
  first `make all` attempt was stopped by the harness's 2-hour background cap
  during test compilation; the resumed `make test` completed green and is the
  canonical baseline.
- [x] (2026-12-02 15:50Z) `EP-M1` Documentation imported and committed as
  `aaeeb22` (rebased from `6e6b37c`); docs-only `check-fmt`/`markdownlint`
  passed, CodeRabbit reported zero findings after the index and alias were
  added.
- [x] (2026-12-02 16:35Z) `EP-M2` Red phase on 0.11.0 failed exactly five
  cases (three broken selectors, scalar/object conflict, over-limit extends)
  while five controls passed; after the 0.12.0 bump all 10 discovery cases, 3
  precedence cases, the integrity test, and the 7 zero-config cases pass. The
  lockfile diff is three version-and-checksum changes with 110 dependencies
  unchanged.
- [x] (2026-12-02 18:57Z) `EP-M3` Precedence, error-classification, and
  `extends` boundary coverage added; CHANGELOG and the applicability matrix
  updated. The full gate is green: `make all` (413 s), `make typecheck`,
  `make nixie`, and `make msrv` (rustc 1.94.1). Nextest reports 1,274 passed
  with 22 skipped and 982 passed with 8 skipped; doctests 123 passed with 16
  ignored; Python 310 + 8 passed; Whitaker reports zero diagnostics.
- [x] (2026-12-02 20:08Z) Rebasing onto `origin/main` `57bea44` (the
  nightly-2026-12-02 bump) replayed both commits identically; `range-diff`
  reports `=` for both. The active compiler is now
  `rustc 1.102.0-nightly (852931e6d 2026-12-01)`, and the gates are re-run on
  that pin.
- [x] (2026-12-02 20:20Z) Rebased gates green at `4317212`: check-fmt,
  markdownlint/spelling, lint (Whitaker 0 diagnostics), test (1,274/22 and
  982/8 nextest, doctests 123/16, UI), typecheck, nixie, msrv (rustc 1.94.1),
  test-scripts (310 + 8), and workflow contracts. The rebased branch was
  force-pushed with lease.
- [x] (2026-12-02 21:10Z) CodeRabbit reported zero findings on `bf63350`.
  PR CI passed MSRV, Linux root and unprivileged, Binstall, selftest,
  CodeScene, and Gecko; the Windows lane caught the test-only path-spelling
  assertion, now fixed and revalidated locally.
- [x] (2026-12-02 22:05Z) `EP-M4` complete: CodeRabbit reported zero
  findings, draft PR #465 is open, and all CI lanes passed on the corrected head
  `43cb8eb` (MSRV, Linux root and unprivileged, macOS, Windows, Binstall,
  selftest, CodeScene, Gecko). The macOS test job was cancelled once while
  queued without a runner; the failed-job re-run passed.
- [x] (2026-12-04) Cleared CodeRabbit's three pre-merge warnings: documented
  `PG_CONFIG_PATH` and the configuration-file contract in
  `docs/users-guide.md`, documented the vendored guides in
  `docs/developers-guide.md`, and added a proptest for layer precedence in
  `tests/config_precedence.rs`.
- [x] (2026-12-04) CodeRabbit returned substantive ExecPlan and original-issue
  assessments with the same MSRV-locked and tolerance gaps plus three
  additional evidence requests. D14 records the tolerance decision; the
  MSRV-locked check, unreadable-file test, binary-boundary tests, and Windows
  path-shape tests are being added.
- [x] (2026-12-04) Repaired the first assessment-repair push: open-handle
  chmod for the macOS `ENOTSUP`, a shared Windows selector helper to clear
  CodeScene duplication, and a positive drive-less rooted anchoring test.
- [x] (2026-12-04) Final head `b1c8777` passed every CI lane. The Windows job
  proves the positive anchoring assertion ran because the CI path fails when
  the drive root is unavailable.
- [x] (2026-12-04) Formal review requested changes: split the Windows tests to
  keep `config_discovery.rs` under 400 lines, use a `NamedTempFile` guard for
  the drive-root file, and add the crate-level v0.9.0 migration guide. All
  three are implemented.
- [x] (2026-12-04) CodeRabbit's focused documentation reply found two remaining
  style-guide gaps in `docs/v0-9-0-migration-guide.md`: impact-table priority
  labels outside the prescribed vocabulary, and no Common errors and fixes
  section. The table now uses the five prescribed labels, and the new section
  pairs the exact captured diagnostics for a missing, directory, malformed,
  scalar/object, and over-deep `extends` case with their fixes. The "what does
  not need to change" paragraph now names environment-key merging as affected.
- [x] (2026-12-05) CodeRabbit's review of `cba1bf8` approved the PR but left one
  Developer Documentation warning. All three requested items are now recorded:
  the configuration test-helper section in `docs/developers-guide.md`, the four
  selection rules as a design addendum in
  `docs/zero-config-raii-postgres-test-fixture-design.md`, and this plan's
  final status.
- [x] (2026-12-05) The ExecPlan and original-issue assessments for `e8a764b`
  confirmed the implementation and found only plan-traceability gaps. Corrected
  the Windows test artefact, replaced the removed `writable_drive_root`
  reference with the `NamedTempFile` guard, recorded `b1c8777` as an earlier
  head and named the assessed head's Actions run, corrected the binary-case
  non-vacuity statement, and updated D14 to the 20-file/721-test-line
  measurement over `57bea44..e8a764b`.

## Surprises & discoveries

- Observation: the repository has one manifest and one lockfile; no nested
  tools, fixtures, or `cargo-orthohelp` invocation depend on OrthoConfig.
  Evidence: `find` over `Cargo.toml`/`Cargo.lock` and `rg` over `scripts`,
  `.github`, `build.rs`, and `.cargo`. Impact: a single targeted lockfile
  update is sufficient.
- Observation: the only OrthoConfig API surface is the `PgEnvCfg` derive in
  `src/lib.rs` plus `compose_layers_from_iter_with_env` and
  `load_from_iter_with_env`; no subcommand merging, localizers, metadata
  literals, generated docs, or Fluent catalogues exist. Evidence:
  repository-wide `rg` for the corresponding symbols. Impact: most
  migration-guide rows are inapplicable; the discovery, nested-environment
  conflict, and `extends`-bound rows are the ones that can change a downstream
  load result.
- Observation: `make all` regenerates `typos.toml` but left the tree clean.
  Evidence: `git status --short` after the baseline spelling step. Impact: no
  unrelated generated-file commit is needed.
- Observation: the first baseline `make all` exceeded the harness's 2-hour
  background cap during `cargo test --no-run`; the compile cache persisted and
  a resumed `make test` finished in 1 h 31 m. Evidence:
  `/tmp/make-all-baseline-issue-463.out` stops mid-compile, and
  `/tmp/make-test-baseline-issue-463.out` reports the complete green run.
  Impact: long gates need resumable runs; the nine gates that passed before the
  stop remain valid because HEAD and the tree were unchanged.
- Observation: CodeRabbit initially reviewed the byte-for-byte guides as
  locally authored documents, repeatedly requesting rewritten links and an
  executable-example harness. Adding an adjacent index
  (`docs/ortho-config-docs.md`), the migration-guide alias, and the navigable
  link table cleared the review to zero findings without editing the imported
  bytes. Evidence: `/tmp/coderabbit-docs-issue-463-r1.out` through `r4.out`.
  Impact: future vendored-document imports should add the adjacent index up
  front.
- Observation: 0.11.0 silently fell back for all three broken explicit
  selectors, accepted the scalar/object environment overlap, and loaded the
  65-file `extends` chain. Evidence: `/tmp/red-config-discovery-issue-463.out`
  reports exactly those five failures and five passing controls. Impact: the
  migration guide's discovery, nested-environment, and `extends` rows are all
  observable in this consumer, and the regression set covers each one.
- Observation: the Windows CI lane failed only the malformed-selector
  assertion. OrthoConfig reports the canonicalized path, which on Windows
  expands the 8.3 short temp directory name (`RUNNER~1` to `runneradmin`), so
  comparing the full path was checkout-specific. Evidence:
  `/tmp/windows-fail-issue-463.log`. Impact: the test now asserts that the
  error names the selected file, which is stable across path spellings.
- Observation: the first macOS CI job on the corrected head was cancelled
  after 25 minutes without ever receiving a runner; no newer run superseded it.
  Evidence: job `143799069249` has `runner_id: 0` and no steps. Impact:
  re-running the failed jobs passed, and the cancellation was infrastructure,
  not a test result.
- Observation: CodeRabbit's draft-time pre-merge table flagged user-facing
  documentation, developer documentation, and missing property coverage even
  though the hosted CodeScene gate passed. Evidence: summary comment
  `7355733399`. Impact: the warnings were treated as required work, and the two
  guides plus a precedence proptest were added.
- Observation: one `make test` overlapped the `make msrv` gate's temporary
  MSRV-resolved lockfile and built a mixed dependency graph. Evidence: the
  scrutineer report on `/tmp/premerge-test-gate-issue-463.out`. Impact: that
  run was stopped and discarded; a clean `make test` after the verified
  lockfile restoration produced 1,275/22 and 983/8.
- Observation: the first assessment-repair push failed Windows compilation
  (`Component` has no `Display`), macOS permission restoration (`ENOTSUP`
  because path-based chmod reopens the mode-000 file), and CodeScene
  duplication between the two Windows tests. Evidence: Windows job
  `144952129807`, macOS job `144952129999`, CodeScene result `8736026`. Impact:
  the tests now use an open file handle for chmod, a shared Windows helper, and
  a positive drive-root anchoring case; the final head re-runs CI.

## Decision log

- D1. Decision: treat the upgrade as a version-and-lockfile change unless a
  focused test proves a source change is required. Rationale: the 0.11.0 to
  0.12.0 manifest diff only changes the sibling package versions; all other
  dependency requirements are identical. The derive APIs used here
  (`compose_layers_from_iter_with_env`, `load_from_iter_with_env`,
  `LayerComposition::into_parts`) retain their signatures. Date/Author:
  2026-12-02, implementation agent.
- D2. Decision: move the historical users' guide to
  `docs/ortho-config-users-guide-v0-5-0-beta2.md`, then import the 0.12.0 guide
  at the established `docs/ortho-config-users-guide.md` path, and import the
  migration guide as `docs/ortho-config-v0-12-0-migration-guide.md`. Rationale:
  the repository convention is a single current guide at the established path;
  a version suffix keeps the older imported guide without overwriting history.
  Both new files stay byte-identical to the tag. Date/Author: 2026-12-02,
  implementation agent.
- D3. Decision: add a red test for the fail-closed selector policy before the
  version bump. Rationale: this is the only 0.12 behaviour change that applies
  to this consumer. Running it on 0.11.0 documents the old fallback and proves
  the test is meaningful; running it on 0.12.0 proves the migration.
  Date/Author: 2026-12-02, implementation agent.
- D4. Decision: keep `composed_no_source` and `is_blank` unless a test shows
  the 0.12 loader returns defaults without them. Rationale: #366 requires
  behavioural evidence before removing the #317 compatibility code, and the
  workaround also emits the existing `empty_configuration` debug event. A
  characterization test will call the underlying `load_from_iter_with_env`
  directly. Date/Author: 2026-12-02, implementation agent.
- D5. Decision: do not adopt per-field environment parsers, structured-output
  metadata, profile redaction, skill-manifest validation, or Fluent isolation.
  Rationale: the application has no `CsvEnv` provider, no metadata
  construction, no generated documentation, and no localization; adopting them
  would add unused surface. Date/Author: 2026-12-02, implementation agent.
- D6. Decision: keep the nine baseline gates that already passed and resume
  only `make test`, `make test-scripts`, and `make test-workflow-contracts`
  after the harness stopped the first run. Rationale: HEAD and the working tree
  were unchanged between runs, so the earlier results still describe the same
  revision; rerunning them under the same contention would add hours without
  new evidence. Date/Author: 2026-12-02, implementation agent.
- D7. Decision: treat the `ortho_config` derive's internal `CsvEnv` provider
  as applicable even though `PgEnvCfg` has no nested fields. Rationale: the
  derive splits `PG_` keys on `__`, so a scalar/object overlap is observable
  through this consumer. The migration-guide sibling-merge row is otherwise
  inapplicable; one scalar/object conflict test covers the change. Date/Author:
  2026-12-02, implementation agent.
- D8. Decision: keep the imported byte-for-byte files and resolve links by a
  local alias plus documented mappings rather than rewriting upstream text.
  Rationale: the issue requires byte-identical copies and recorded link
  mappings. `docs/v0-12-0-migration-guide.md` aliases the non-colliding
  direction; `users-guide.md` and `../CHANGELOG.md` collide with this package's
  own files and cannot be aliased without replacing them, so the provenance
  document records those mappings. Date/Author: 2026-12-02, implementation
  agent (after CodeRabbit review).
- D9. Decision: do not adopt the upstream `tested-example` harness for the
  vendored guides; keep the copies byte-identical and let the provenance
  checksums (and an integration integrity test) guard them. Rationale: the
  markers describe the OrthoConfig repository's own test suite, and executing
  71 upstream fences would introduce a substantial new test harness unrelated
  to the dependency migration. Date/Author: 2026-12-02, implementation agent
  (after CodeRabbit review).
- D10. Decision: add `docs/ortho-config-docs.md` as the local index beside the
  vendored guides, naming the upstream example suite and pointing at the
  navigable link table. Rationale: the imported files cannot be edited, and
  their `users-guide.md` and `../CHANGELOG.md` links collide with this
  package's documents. An adjacent index gives readers a working navigation
  route and states the test scope without duplicating the guide bytes.
  Date/Author: 2026-12-02, implementation agent (after CodeRabbit review).
- D11. Decision: inherit main's `rust-toolchain` bump to
  `nightly-2026-12-02` during the rebase rather than pinning the branch back to
  `nightly-2026-11-30`. Rationale: main's only new commit changes the compiler
  pin; `range-diff` shows both branch commits replayed identically with no
  conflict, so the branch needs no source adaptation. The final gates are
  re-run on the new pin so the evidence matches the merged graph.
- D12. Decision: mark both imported guides `-text` in `.gitattributes` rather
  than normalizing line endings inside the checksum test. Rationale: `-text`
  preserves the byte-for-byte import on every checkout, including Windows with
  `core.autocrlf=true`, so the recorded SHA-256 values remain the contract.
  Normalizing in the test would weaken that guarantee by hashing a form the
  repository does not actually store.
- D13. Decision: treat CodeRabbit's three pre-merge warnings as in-scope work
  and repair them rather than rebutting them. Rationale: `PG_CONFIG_PATH` is
  user-visible, the vendored-documentation convention is developer-facing, and
  a proptest states the precedence invariant over generated presence and value
  combinations that the named rows do not exhaust.
- D14. Decision: accept and record the tolerance overrun rather than reverting
  required work. Measured over `57bea44..e8a764b` at the assessed head, the
  change touches 20 non-ExecPlan files (limit 10) and 721 net test lines (limit
  300); configuration is 0 net lines (7 added and 7 removed, version-only) and
  documentation is 4,201 net lines, both within their limits. At the earlier
  assessment-repair head `c677111` the same measurement was 19 files and 720
  net test lines (documentation 4,105 net lines); the later design addendum
  adds the twentieth file, the test-import fix adds one net test line, and the
  later documentation repairs add the remaining documentation lines. The
  overrun comes from the issue-mandated byte-for-byte imports and
  provenance/index files plus the CodeRabbit-required user-guide,
  developer-guide, and proptest repairs and the assessment-driven
  unreadable-file, binary-boundary, and Windows path-shape tests. The user's
  explicit pr-babysitting-and-merge instruction on 2026-12-04 authorizes those
  review-driven repairs; no production source line changed. Date/Author:
  2026-12-04, implementation agent (after CodeRabbit assessment); measurement
  updated 2026-12-05.
- D15. Decision: split the Windows path tests into
  `tests/config_discovery_windows.rs`, share the injected-environment helpers
  through `tests/support/ortho_env.rs`, use a `NamedTempFile` guard for the
  drive-root file, and add `docs/v0-9-0-migration-guide.md` linked from the
  users' guide and CHANGELOG. Rationale: the original discovery file exceeded
  the repository's 400-line limit, the manual drive-root cleanup leaked on an
  early return, and the formal pre-merge check requires a crate-level migration
  guide for the behaviour changes.

## Outcomes & retrospective

The migration is complete on the rebased branch. OrthoConfig 0.12.0 is the only
resolved version; the application's configuration names, CLI help snapshot,
zero-configuration fallback, and argument isolation are unchanged. The
observable deltas are the three the release documents: a non-empty
`PG_CONFIG_PATH` fails closed, scalar/object environment overlaps are
configuration errors, and `extends` chains are bounded at 64 files. Each has
regression coverage that failed on 0.11.0 and passed on 0.12.0.

The full local gates passed on the rebased `nightly-2026-12-02` pin
(`rustc 1.102.0-nightly (852931e6d 2026-12-01)`) and on the declared MSRV
`1.94.1`. The Linux nextest inventory grew by 18 tests, including the
assessment-driven unreadable-file and binary-boundary cases; the Windows lane
adds three path-shape tests. Doctests and the Python suites are unchanged.
Local CodeRabbit reported zero findings on an earlier head. The final head's CI
passed every lane, and the Windows job proves the positive drive-less rooted
anchoring assertion ran, because the test now fails the lane when the drive
root cannot be opened or written.

Lessons: split new discovery contracts into their own test file to keep
`zero_config_load.rs` under the 400-line limit and make the red phase
unambiguous. Vendored upstream docs need an adjacent navigation index and a
`.gitattributes` `-text` pin from the start. Assert on a stable file name, not
a full path, when a third-party error may canonicalize it. Change file modes
through an open handle, because path-based chmod reopens the file and fails
once the mode denies access. Windows-only `cfg` code must be compiled by CI;
the Linux cross-check is blocked by the Windows native-tls OpenSSL SDK.

## Context and orientation

The inspected base revision is `b01477372bfcebbada467d48433ae71b806ba77f` on
`main`. The candidate worktree is
`/home/leynos/.lody/repos/github---leynos---pg-embed-setup-unpriv/worktrees/d844ed25-cf00-40cc-abb1-1798c3306741`.

The baseline compiler is `rustc 1.102.0-nightly (2be539647 2026-11-29)` with
`cargo 1.102.0-nightly (39eba940b 2026-11-27)` from the then-pinned
`nightly-2026-11-30` toolchain, on `x86_64-unknown-linux-gnu`. After the rebase
onto `57bea44`, the active pin is `nightly-2026-12-02`, which reports
`rustc 1.102.0-nightly (852931e6d 2026-12-01)`; the final gates run on that
pin. The lockfile resolves `ortho_config`, `ortho_config_macros`, and
`ortho_l10n` at 0.11.0. The green baseline is recorded in
`/tmp/make-all-baseline-issue-463.out` and
`/tmp/make-test-baseline-issue-463.out`: 1,260 nextest cases passed with 22
skipped under all features, 968 passed with 8 skipped under
`--no-default-features --features dev-worker`, the `ui` trybuild target passed,
123 doctests passed with 16 ignored, 310 Python tests and 8 Python doctests
passed, and the workflow contracts reported no findings. No baseline test
failed.

`src/lib.rs` declares `PgEnvCfg` with
`#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, OrthoConfig,
Default)]`
and `#[ortho_config(prefix = "PG")]`. Every field is an `Option`, so there are
no required values, no configured defaults, no aliases, no append vectors, and
no nested child structs. `PgEnvCfg::load()` delegates to
`load_with_env(Arc::new(ProcessEnv))`. `load_with_env` composes layers with a
one-element argument list (`pg-embedded-setup-unpriv`), returns
`PgEnvCfg::default()` when `composed_no_source` reports no errors and every
layer is blank, and otherwise calls the generated `load_from_iter_with_env`.

`src/bootstrap/source.rs` is the production caller: the ambient bootstrap path
calls `PgEnvCfg::load()`; the explicit `TestBootstrapConfig` path never reads
the environment. `src/main.rs` parses only `--help`/`--version` with Clap and
then calls `run()`; it never parses configuration flags. `src/bin/pg_worker.rs`
uses a JSON payload, not OrthoConfig.

`tests/zero_config_load.rs` is the existing regression suite for the
zero-configuration contract. It builds an isolated `MapEnv` whose discovery
variables and working directory point at an empty `TempDir`, writes `.pg.toml`
with `cap_std`, and runs the process-backed `load()` in a child process.
`tests/settings.rs` covers conversion to `postgresql_embedded` settings.
`tests/cli.rs` snapshots `--help`.

The canonical gate is `make all`, which runs `check-fmt`, `markdownlint`,
`lint`, `test`, `test-scripts`, `spelling`, and `test-workflow-contracts`.
`make test` runs an all-target/all-feature nextest pass, a no-default-feature
`dev-worker` pass, and doctests. `make nixie` and `make test-loom` are outside
the local gate; this change touches no Mermaid or Loom-modelled code.
`make msrv` builds at the declared 1.94 floor against a lockfile resolved for
it. The cross-platform CI lane runs `cargo nextest` on macOS and Windows.

## Conformance basis

The governing artefacts are issue #463 (v0.12.0 migration), the carried-forward
acceptance criteria in issue #366 (v0.10.0 rollout), the OrthoConfig v0.12.0
migration guide at commit `00d273c3bf3fa0b8009195c67be354df907c4a41`, the
OrthoConfig 0.12.0 changelog at the same commit, repository `AGENTS.md`, and
the global agent instructions. No Terms of Reference or technical-design
document exists for this repository change.

Traced requirements:

- `REQ-docs-provenance`: import the two upstream documents intact with tag,
  commit, destination, and SHA-256 evidence, retaining the historical guide.
- `REQ-version-alignment`: every owned requirement and resolved package uses
  0.12.0, with intentional features preserved and no duplicate facade copies.
- `REQ-behaviour-preservation`: zero-configuration defaults, argument
  isolation, CLI help/version output, and configuration error visibility remain
  covered.
- `REQ-selector-fail-closed`: a non-empty `PG_CONFIG_PATH` must fail closed on
  a missing, malformed, or unreadable file even when `.pg.toml` is valid.
- `REQ-applicability`: every migration-guide section is recorded as applied or
  inapplicable with a reason.
- `REQ-gates`: canonical local gates and the declared MSRV pass on the locked
  graph; unavailable platform evidence is reported.

Trace links:

```plaintext
REQ-docs-provenance      -> EP-M1 -> docs/ortho-config-v0-12-0-provenance.md + sha256sum
REQ-version-alignment    -> EP-M2 -> Cargo.lock ortho packages at 0.12.0 + cargo tree -i
REQ-selector-fail-closed -> EP-M2 -> tests/config_discovery.rs selector cases
REQ-behaviour-preservation -> EP-M3 -> existing zero-config/CLI tests + gates
REQ-applicability        -> EP-M3 -> migration matrix in this plan and CHANGELOG
REQ-gates                -> EP-M4 -> scrutineer gate log and msrv result
```

## Verification plan

### Abstract model

The loader accepts four sources in ascending precedence: built-in defaults (all
fields `None`), a configuration file, `PG_*` environment variables, and
explicit command-line arguments. Discovery chooses a file from an optional
explicit selector (`PG_CONFIG_PATH`) and automatic candidates (`.pg.toml` in
the pinned working directory and platform config directories). In 0.12.0 a
non-empty selector is a required candidate; an unset or empty selector selects
nothing; automatic candidates remain optional. Errors from required candidates
surface as load errors even when another candidate is available.

### Invariants and lemmas

- `INV-zero-config`: with no `PG_*` variable, no selector, and no discoverable
  file, `load_with_env` returns `PgEnvCfg::default()` and emits the existing
  debug event.
- `INV-argument-isolation`: `PgEnvCfg::load()` and `load_with_env` pass only a
  synthetic program name, so hostile process arguments cannot alter the result.
  (`L-argument-isolation`: the generated loader sees no user flags.)
- `INV-error-visibility`: a malformed file, an invalid typed environment value,
  or an invalid explicit selector returns an error and never the default.
- `INV-selector-required`: a non-empty selector naming a missing, malformed, or
  unreadable path fails the load despite a valid `.pg.toml`.
- `INV-selector-empty`: an empty selector selects nothing and lets the
  automatic candidate load.
- `INV-precedence`: file < environment < explicit CLI; a valid explicit
  selector loads its chosen file.
- `INV-locked-graph`: the lockfile has exactly one version of each OrthoConfig
  package and it is 0.12.0.

### Axioms (trusted, not verified here)

- `AXIOM-upstream`: the published 0.12.0 crate implements the behaviour in its
  migration guide and changelog. The tests exercise the real published crate,
  not a mock.
- `AXIOM-cargo`: Cargo resolves caret requirements and `--precise` updates as
  documented.
- `AXIOM-platform`: Windows path semantics in 0.12.0 follow ADR-0029; local
  Linux tests cannot exercise drive-letter shapes, so the Windows CI lane is
  the platform evidence.

### Methods per obligation

- Obligation: `INV-zero-config` and `INV-argument-isolation`.
  Method: existing named integration tests plus a direct
  `load_from_iter_with_env` characterization test. Rationale: one scenario with
  a security boundary is best expressed as a named regression test; a generated
  input space adds no value. Domain: an empty temporary directory and an
  environment containing only discovery locations. Artefact:
  `tests/zero_config_load.rs` and the direct-loader case in
  `tests/config_discovery.rs`. Evidence:
  `cargo nextest run --test zero_config_load` and
  `cargo nextest run --test config_discovery generated_loader_defaults` pass;
  the child process test proves the process-backed path. Non-vacuity: the
  isolated environment is asserted non-empty only for discovery variables, and
  a separate case supplies `PG_PORT` to prove the same loader reads injected
  values.
- Obligation: `INV-selector-required`, `INV-selector-empty`, and the positive
  control for a valid selector. Method: parameterized `rstest` table over
  missing, malformed, and unreadable (directory) selector targets, plus an
  empty-selector case and a valid-selector case. Rationale: a finite set of
  normative discovery outcomes; a property test would restate the same table.
  Domain: `BrokenSelector::{Missing, Malformed, Directory}` and
  `Selector::Empty | Valid`. Artefact: `tests/config_discovery.rs`. Evidence:
  the broken cases fail on 0.11.0 and pass on 0.12.0; the empty and valid cases
  pass on both. Non-vacuity: the valid-selector case proves the selector is
  read; the empty-selector case proves the failure is specifically about
  non-empty selectors; `.pg.toml` is valid in every case so a fallback would
  succeed if the implementation were wrong.
- Obligation: `INV-precedence`.
  Method: named tests calling the generated `load_from_iter_with_env` with
  `["prog", "--port", "5545"]`, `PG_PORT`, and `.pg.toml` at different values.
  Rationale: precedence is a finite truth table with distinct semantic rows.
  Domain: file-only, environment-over-file, CLI-over-environment-and-file.
  Artefact: `tests/config_precedence.rs`. Evidence: each case returns its
  expected port. Non-vacuity: every layer carries a distinct value, so the
  winning layer is identifiable; no case relies on a value that equals another
  layer's value.
- Obligation: `INV-error-visibility`.
  Method: named tests for malformed TOML (existing), invalid `PG_PORT` (new),
  and a directory used as a selected file (new). Rationale: each is a distinct
  error class the empty-source fallback must not swallow. Domain: one malformed
  input per class. Artefact: `tests/zero_config_load.rs` for the existing
  malformed file, plus `tests/config_discovery.rs` for the new typed-value and
  directory cases. Evidence: each returns `Err`, and the report names the
  offending file where applicable. Non-vacuity: each test asserts the error
  text, not merely `is_err`.
- Obligation: `INV-file-error-boundary`.
  Method: a Unix mode-000 regular-file selector test, plus child-process binary
  tests for an invalid `PG_PORT` and a missing `PG_CONFIG_PATH`. Rationale: the
  library tests inject sources, while the binary boundary needs a real child
  process and exit-status/stream assertions. Domain: one unreadable file on
  Unix non-root; two binary failure cases. Artefacts:
  `tests/config_discovery.rs` and `tests/config_error_boundary.rs`. Evidence:
  each returns a non-zero exit or a load error naming the offending path.
  Non-vacuity: the missing-selector binary case also creates a valid
  `.pg.toml`, so a fallback would succeed if fail-closed were broken; the
  invalid-`PG_PORT` case has no automatic candidate and fails for the typed
  value. Limitation: root can read mode-000 files, so the root lane records a
  privilege limitation rather than a false pass.
- Obligation: `INV-windows-path-shapes`.
  Method: Windows-only tests for a drive-relative selector and a drive-less
  rooted selector, each with a valid `.pg.toml` present. Rationale: these
  shapes cannot be constructed on Linux; the Windows CI lane is the platform
  evidence. Domain: `C:config.toml` and `\<unique>.toml`. Artefact:
  `tests/config_discovery_windows.rs`. Evidence: both load attempts fail
  closed. Non-vacuity: the automatic candidate would otherwise load.
- Obligation: `INV-precedence-property`.
  Method: a proptest generating an optional port for each of the file,
  environment, and explicit CLI layers and asserting
  `cli.or(environment).or(file)`. Rationale: the presence combinations and
  value space are cheap and repeatable, and the property catches a layer
  ordering regression that a three-row table might miss. Domain: 32 generated
  cases. Artefact: `tests/config_precedence.rs`. Evidence: the property passes;
  an inverted precedence would fail it. Non-vacuity: generated cases include
  present and absent layers, and the all-absent case asserts `None`.
- Obligation: `INV-extends-bound`.
  Method: a parameterized boundary test that generates 64 and 65 files in one
  `extends` chain, with a port value in the deepest file. Rationale: the bound
  is a normative integer boundary, so 64 (accepted) and 65 (rejected) are the
  two cases that matter. Domain: exactly at and one over `MAX_EXTENDS_DEPTH`.
  Artefact: `tests/config_discovery.rs`. Evidence: the 64-file chain returns
  the deepest port; the 65-file chain returns
  `extends chain exceeds the maximum depth of 64 files`. Non-vacuity: the
  deepest file carries a distinct value, so a silently truncated chain would
  fail the accepted case rather than pass with defaults.
- Obligation: `INV-locked-graph`.
  Method: `cargo metadata`/`cargo tree -i` inspection. Rationale: dependency
  graphs are resolved data, not behaviour to sample. Domain: the single
  checked-in manifest and lockfile. Artefact: command transcripts in this plan.
  Evidence: one row per package at 0.12.0 and no reverse dependency on 0.11.0.
  Non-vacuity: the query names the package; an absent package would fail the
  command rather than silently pass.

### Formal verification decision

Model checking and formal proof are not proportionate here. The change is a
third-party version migration; the invariants are finite input-precedence and
discovery contracts already expressible as deterministic integration tests. The
residual gap is platform path behaviour on Windows, which is delegated to the
repository's existing Windows CI lane and recorded as an axiom.

### Suggested BDD features

The repository uses `rstest-bdd` for cluster behaviour, not for configuration
loading. A proposed feature, not adopted here, would read:

```gherkin
Feature: Configuration discovery honours an explicit selector
  Scenario: A broken explicit selector fails closed
    Given a valid .pg.toml in the working directory
    And PG_CONFIG_PATH names a missing file
    When PgEnvCfg is loaded with that injected environment
    Then the load fails and names the missing file

  Scenario: An empty selector is not a choice
    Given a valid .pg.toml in the working directory
    And PG_CONFIG_PATH is empty
    When PgEnvCfg is loaded with that injected environment
    Then the port from .pg.toml is returned
```

These scenarios are exercised by the `rstest` cases above; adding a new BDD
runner dependency would exceed this migration's scope.

## Migration applicability matrix

| Migration-guide section                | Applies     | Disposition                                                                                                                                                                       |
| -------------------------------------- | ----------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Update dependencies                    | Yes         | `ortho_config` 0.12.0 with `json5`, `yaml`, and `toml`; default features retained; targeted lockfile update.                                                                      |
| Check nested environment keys          | Partly      | The derive uses `CsvEnv`, but `PgEnvCfg` has no nested fields, so sibling merging has no surface. `PG_PORT` plus `PG_PORT__NESTED` is covered as a scalar/object conflict.        |
| Review CLI and key precedence          | Partly      | No field defaults, Serde aliases, append vectors, or null resets. File < environment < explicit CLI is covered. An explicit CLI value equal to a configured default cannot arise. |
| Handle missing required values         | No          | Every field is `Option`; no `MissingRequiredValues` path exists.                                                                                                                  |
| Update subcommand bounds               | No          | No subcommands or `SubcmdConfigMerge` callers.                                                                                                                                    |
| Check explicit configuration selectors | Yes         | `PG_CONFIG_PATH` is generated by the derive. Missing, malformed, and directory selections fail closed; empty and valid selections are covered.                                    |
| Review Windows path shapes             | Conditional | Tests pin fully qualified temporary directories; the Windows CI lane is the platform evidence. No drive-relative values exist in the repository.                                  |
| Check very deep `extends` chains       | Conditional | No owned `.pg.toml` uses `extends`, but a downstream chain is now bounded at 64 files. Boundary coverage: 64 files load; 65 fail with `ExtendsDepthExceeded`.                     |
| Correct nested `cli(...)` keys         | No          | No nested `cli(...)` attributes or spelling overrides.                                                                                                                            |
| Update metadata construction           | No          | No `DocMetadata`, `AgentCommand`, or `FieldMetadata` literals.                                                                                                                    |
| Update roff helper calls               | No          | No `cargo_orthohelp` or roff usage.                                                                                                                                               |
| Review generated documentation         | No          | No man pages, agent context, schemas, or localized summaries.                                                                                                                     |
| Adopt new capabilities                 | No          | No `CsvEnv` composition, structured-output metadata, profile redaction, skill manifests, or Fluent.                                                                               |

## Plan of work

### `EP-M1` Import documentation and provenance

Move the historical guide with `git mv` to
`docs/ortho-config-users-guide-v0-5-0-beta2.md`. Copy the verified scratch
files to `docs/ortho-config-users-guide.md` and
`docs/ortho-config-v0-12-0-migration-guide.md` without transformation. Write
`docs/ortho-config-v0-12-0-provenance.md` recording the repository, tag object,
peeled commit, source and destination paths, SHA-256 values, the import date,
and the relative-link mapping. Add `docs/ortho-config-docs.md` as the adjacent
index that names the upstream example suite and points at the navigable link
table, and add `docs/v0-12-0-migration-guide.md` as the local alias for the
imported migration guide. The mapping records that (upstream `users-guide.md`
maps to the local prefixed guide; upstream `cargo-orthohelp-api-guide.md`,
`developers-guide.md`, `adrs/adr-0029-...`, `v0-10-0-migration-guide.md`, and
`../CHANGELOG.md` are not imported and remain external references).

Acceptance: `sha256sum` of the two local files equals the recorded values and
the files are identical to the scratch copies (`cmp`).

### `EP-M2` Red selector test, then dependency bump

Add the fail-closed selector cases to `tests/config_discovery.rs` while the
manifest still says 0.11.0. Run the focused test and record the expected
failure: 0.11.0 falls back to the valid `.pg.toml` and returns `Ok`, so the
test fails with the "expected a failure" message. Then change the requirement to
`0.12.0`, run `cargo update -p ortho_config --precise 0.12.0` (and the
targeted macro/l10n updates Cargo requires), and rerun the focused test to
green. Record `cargo tree -i ortho_config`,
`cargo tree -i ortho_config_macros`, and `cargo tree -i ortho_l10n`, plus the
lockfile rows.

Acceptance: the red test transitions to green, and the lockfile has one copy of
each package at 0.12.0.

### `EP-M3` Precedence coverage, applicability matrix, and changelog

Add `tests/config_precedence.rs` for the file < environment < CLI table, the
remaining error-classification cases, and the 64/65-file `extends` boundary.
Add an applicability section to the `## 0.8.0` changelog entry (or a new
`## Unreleased` entry if the project convention prefers one) noting the
dependency change and the selector behaviour. Record the per-section
applicability matrix in this plan.

Acceptance: all new tests pass, the existing zero-config and CLI tests still
pass, and every migration-guide row has a recorded disposition.

### `EP-M4` Gates and delivery

Run `make all` through `scrutineer`, then `make msrv` (and `make test-doc`,
which `make all` already includes). Confirm the baseline and migrated test
inventories differ only by the new tests. Update this plan's `Progress`,
`Surprises`, and `Outcomes` sections. Commit atomically, push over SSH, open a
draft pull request with `Closes #463` and the Lody session link, and run
`coderabbit review --agent` after each major milestone as required.

## Milestones and plateaus

- `EP-M1`: documentation import and provenance. Requirements:
  REQ-docs-provenance. Acceptance: checksum and `cmp` evidence; gate on
  Markdown/spelling. Conformance: imported files untouched; no dependency or
  interface change. Recovery: restore the moved guide and re-copy from the
  verified scratch files. Remaining: dependency bump.
- `EP-M2`: 0.12.0 dependency bump with fail-closed selector regression.
  Requirements: REQ-version-alignment, REQ-selector-fail-closed. Acceptance:
  red-to-green focused test; lockfile graph evidence. Conformance: no source
  API change beyond the version; no new dependency. Recovery: `git revert` the
  version commit and rerun the focused test on the previous lockfile.
  Remaining: precedence and applicability coverage.
- `EP-M3`: precedence, error classes, changelog, and applicability matrix.
  Requirements: REQ-behaviour-preservation, REQ-applicability. Acceptance:
  focused tests and full gate pass; matrix complete. Conformance: no unused
  optional capability adopted; no CLI change. Recovery: revert the test commit;
  the migration remains a plateau at EP-M2. Remaining: delivery.
- `EP-M4`: gates, evidence, draft PR, CodeRabbit. Requirements: REQ-gates.
  Acceptance: gate log and PR URL. Conformance: no merge or release. Recovery:
  fix forward in the same branch; never force-push over review history without
  recording why. Remaining: maintainer merge.

## Concrete steps

```plaintext
Working directory: repository worktree root

Baseline (complete):
  make all -> /tmp/make-all-baseline-issue-463.out (nine gates passed)
  make test -> /tmp/make-test-baseline-issue-463.out (green)
  make test-scripts -> /tmp/make-test-scripts-baseline-issue-463.out
  make test-workflow-contracts -> /tmp/make-test-workflow-contracts-baseline-issue-463.out

EP-M1:
  sha256sum docs/ortho-config-users-guide.md docs/ortho-config-v0-12-0-migration-guide.md
  cmp /tmp/ortho-config-v0.12.0-import/users-guide.md docs/ortho-config-users-guide.md
  cmp /tmp/ortho-config-v0.12.0-import/v0-12-0-migration-guide.md docs/ortho-config-v0-12-0-migration-guide.md

EP-M2 red:
  cargo nextest run --test config_discovery broken_explicit_selector
  -> expected failure on ortho_config 0.11.0
  cargo nextest run --test zero_config_load
  -> expected green control for the pre-existing zero-source cases

EP-M2 green:
  cargo update -p ortho_config --precise 0.12.0
  cargo nextest run --test config_discovery
  cargo nextest run --test zero_config_load
  cargo tree -i ortho_config@0.12.0
  cargo tree -i ortho_config_macros@0.12.0
  cargo tree -i ortho_l10n@0.12.0

EP-M3:
  cargo nextest run --test config_precedence
  cargo nextest run --test config_discovery
  cargo nextest run --test ortho_config_docs
  cargo nextest run --test zero_config_load

EP-M4:
  make all
  make msrv
```

Logs are written with `tee` under `/tmp` using
`/tmp/<action>-issue-463-<branch>.out`; `pipefail` must be enabled.

## Validation and acceptance

- `make all` passes on the migrated tree; the log shows each target succeeded
  and the nextest summaries report zero failures.
- The new selector tests fail before the version bump for the intended reason
  and pass afterwards.
- `cargo tree -i ortho_config@0.12.0` succeeds; no 0.11.0 copy remains.
- `tests/cli.rs` still passes with its byte-identical help snapshot.
- `make msrv` passes at Rust 1.94.
- The final test inventory equals the baseline inventory plus the new tests,
  with no new skips or ignores. The baseline is 1,260 + 968 nextest cases, 139
  doctests (123 passing, 16 ignored), and 310 + 8 Python tests. The migration
  adds the selector/error, precedence, `extends` boundary, and
  documentation-integrity tests; any other difference must be explained.

Final gate evidence after the rebase, at HEAD `4317212` with
`rustc 1.102.0-nightly (852931e6d 2026-12-01)`:

```plaintext
make check-fmt   exit 0, 6 s
make markdownlint exit 0 (spelling included), 4 s
make lint        exit 0, 956 s; interrogate, rustdoc, clippy,
                 Whitaker (0 diagnostics), yamllint, actionlint
make test        exit 0, 1197 s; both nextest passes, UI, doctests
make typecheck   exit 0
make nixie       exit 0, all diagrams validated
make msrv        exit 0, rustc 1.94.1, "builds at the declared rust-version 1.94"
make test-scripts exit 0; 310 passed + 8 doctests
make test-workflow-contracts exit 0, no findings

nextest all features: 1274 run, 1274 passed, 22 skipped
nextest dev-worker:    982 run,  982 passed,  8 skipped
ui trybuild:           1 passed (7 fixtures)
doctests:              123 passed, 16 ignored
```

The pre-rebase gate run at `ea4c72e` on `nightly-2026-11-30` produced the same
test inventory; the rebase changed only the inherited compiler pin.

Pre-merge repair gates at `4f56517` with the warning repairs applied:

```plaintext
make test (clean)              exit 0, 845 s
  nextest all features         1275 run, 1275 passed, 22 skipped
  nextest dev-worker           983 run,  983 passed,  8 skipped
  ui trybuild                  1 passed (7 fixtures)
  doctests                     123 passed, 16 ignored
make test-scripts              exit 0; 310 passed + 8 doctests
make test-workflow-contracts   exit 0, no findings
make typecheck                 exit 0
make nixie                     exit 0, all diagrams validated
make msrv                      exit 0, rustc 1.94.1
make lint phases               check-fmt, markdownlint/spelling,
                               interrogate, rustdoc, clippy, Whitaker
                               (0 diagnostics), yamllint, actionlint pass
```

MSRV evidence on the committed lockfile (the `msrv` target regenerates the
lockfile, so this check is separate):

```plaintext
cargo +1.94 check --locked --all-targets --all-features
  rustc 1.94.1 (e408947bf 2026-03-25)
  exit 0, 11m 29s (final test set; an earlier check on the preceding head
  took 24m 09s)
```

Additional assessment-driven coverage:

```plaintext
config_discovery (Linux)        11 passed, including the mode-000 regular file
config_error_boundary           2 passed (invalid PG_PORT, missing selector)
nextest all features            1278 run, 1278 passed, 22 skipped
nextest dev-worker              986 run,  986 passed,  8 skipped
```

The Windows lane adds three path-shape tests: drive-relative rejection,
drive-less rooted rejection for a missing anchored file, and a positive
drive-less rooted load of an existing file at the drive root. Linux cannot
construct those shapes. A non-administrator Windows checkout records the
drive-root write limitation, while the CI lane fails loudly if the root cannot
be opened or written, so a passing Windows test proves the anchoring assertion
ran.

Pull-request CI on the assessed head `e8a764b`:

```plaintext
pass  Build at the declared rust-version (MSRV)
pass  Linux Build and Test (root)
pass  Linux Build and Test (unprivileged)
pass  Test (x86_64-pc-windows-msvc)
pass  Test (aarch64-apple-darwin)
pass  Binstall (linux, windows, macos)
pass  selftest, CodeScene Code Health Review, Gecko Security Review
```

Actions run 47559792631 (selftest in run 47559792615). The earlier head
`b1c8777` passed the same lanes.

The Windows job passing proves the positive drive-less rooted anchoring
assertion ran: creating the drive-root `NamedTempFile` returns an error in CI
when the file cannot be written, so the test cannot silently skip there.

Pull-request CI on the earlier head `43cb8eb` (superseded by the later heads
`b1c8777` and `e8a764b`):

```plaintext
pass  Build at the declared rust-version (MSRV)
pass  Linux Build and Test (root)
pass  Linux Build and Test (unprivileged)
pass  Test (x86_64-pc-windows-msvc)
pass  Test (aarch64-apple-darwin)  [failed-job re-run after a queued cancel]
pass  Binstall (linux, windows, macos)
pass  selftest, CodeScene Code Health Review, Gecko Security Review
```

## Idempotence and recovery

Every step is re-runnable. The import can be repeated from the verified scratch
files. The Cargo update can be repeated with `--precise`. If a gate fails, read
the cited log before rerunning; do not start a second build while one is
queued. If the imported documents fail lint, prefer a scoped
`.markdownlint-cli2.jsonc` ignore over editing upstream bytes, and record the
decision.

## Artefacts and notes

```plaintext
v0.12.0 tag object: 33317381aeab22b4639aa1733658b1c23e2baa2a
peeled commit:      00d273c3bf3fa0b8009195c67be354df907c4a41
users-guide.md      cf9bfb6f8d1b51a6153cca43d1c3b11d1ce9078a62e1163e7d889772bd5e7eaf
migration guide     1df1d8a62835f0208af65ea88121fb4c6a8a2c174bfe1e8a679077a9d77447e1
```

Baseline evidence at `b01477372bfcebbada467d48433ae71b806ba77f`:

```plaintext
rustc 1.102.0-nightly (2be539647 2026-11-29)
cargo 1.102.0-nightly (39eba940b 2026-11-27)
toolchain nightly-2026-11-30-x86_64-unknown-linux-gnu
ortho_config 0.11.0, ortho_config_macros 0.11.0, ortho_l10n 0.11.0

check-fmt, spelling, markdownlint, interrogate, rustdoc, clippy,
Whitaker, yamllint, actionlint: pass
nextest all features: 1260 run, 1260 passed, 22 skipped
nextest dev-worker:    968 run,  968 passed,  8 skipped
ui trybuild:           1 test passed (7 fixtures)
doctests:              123 passed, 16 ignored
test-scripts:          310 passed; 8 doctests passed
test-workflow-contracts: pass, no findings
```

Red/green evidence for the dependency bump:

```plaintext
Red on ortho_config 0.11.0 (/tmp/red-config-discovery-issue-463.out):
  10 tests run: 5 passed, 5 failed
  FAIL broken_explicit_selector...::{missing, malformed, unreadable_directory}
  FAIL scalar_and_object_environment_paths_conflict
  FAIL extends_chain_respects_the_depth_limit::case_2_over_the_limit
  PASS empty_explicit_selector_selects_nothing
  PASS valid_explicit_selector_loads_the_selected_file
  PASS invalid_typed_environment_value_fails
  PASS generated_loader_defaults_when_every_source_is_blank
  PASS extends_chain_respects_the_depth_limit::case_1_at_the_limit

Green on ortho_config 0.12.0:
  config_discovery    10 run, 10 passed
  config_precedence    3 run,  3 passed
  ortho_config_docs    1 run,  1 passed
  zero_config_load     7 run,  7 passed

Lockfile:
  ortho_config         0.11.0 -> 0.12.0
  ortho_config_macros  0.11.0 -> 0.12.0
  ortho_l10n           0.11.0 -> 0.12.0
  110 dependencies unchanged behind latest
```

## Interfaces and dependencies

No new public interface is planned. `PgEnvCfg` keeps its fields and inherent
methods. The only manifest change is
`ortho_config = { version = "0.12.0", features = ["json5", "yaml", "toml"] }`
with a caret requirement and default features retained. `ortho_config`
re-exports its derive macro, so no direct `ortho_config_macros` dependency is
added. The test-only `MapEnv` type remains reachable through the facade.

## Revision note

- 2026-12-02: Initial draft and baseline start. Records the documentation
  import decision, the expected version-only bump, and the fail-closed selector
  regression plan.
- 2026-12-02: `EP-M1` and `EP-M2` completed. Adds the CodeRabbit-driven
  navigation index, the red/green evidence, the applicability matrix updates
  for scalar/object conflicts and the `extends` bound, and the targeted
  lockfile graph evidence.
- 2026-12-02: Rebased onto `origin/main` `57bea44`, inheriting the
  `nightly-2026-12-02` toolchain bump. Both commits replayed identically; the
  final gate evidence is refreshed on the new compiler pin.
