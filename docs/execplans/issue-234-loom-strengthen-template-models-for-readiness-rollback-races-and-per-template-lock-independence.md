# Strengthen template Loom models for readiness, rollback races and per-template lock independence

This ExecPlan (execution plan) is a living document. The sections `Constraints`,
`Tolerances`, `Risks`, `Progress`, `Surprises & discoveries`, `Decision log`,
`Outcomes & retrospective`, `Conformance basis`, and `Verification plan` must
be kept up to date as work proceeds.

Status: IN PROGRESS

Branch:
`issue-234-loom-strengthen-template-models-for-readiness-rollback-races-and-per-template-lock-independence`

Roadmap item: none. This is issue #234 in `leynos/pg-embed-setup-unpriv`, a
follow-up to completed issue #152.

## Purpose / big picture

The template-database helper lets tests share one migrated PostgreSQL template
instead of re-running migrations for every test.
`TestClusterConnection:: ensure_template_exists` delegates to the shared
orchestration function `ensure_template_exists_with_lock` in
`src/cluster/lifecycle_template/mod.rs`. That function takes a per-template
lock, checks whether the template exists, creates it if missing, runs the
caller's setup callback, and rolls the template back when setup returns an
error or panics.

Production coordinates through `StdTemplateLocks`, a `OnceLock<DashMap<...>>`
of per-name mutexes. The Loom models in `src/cluster/lifecycle_loom_tests/`
exercise the same orchestration function with `LoomTemplateLocks`, a Loom-mutex
replacement. Before this change the models asserted only final counters: one
created template and one setup invocation under a same-name race, and two of
each under a distinct-name race. Those counters do not prove that a second
caller cannot observe a created-but-not-ready template, that a failed setup is
rolled back before another caller proceeds, or that distinct names use
independent locks.

After this change, a developer who runs `make test-loom` gets models that
assert:

- a successful call's recorded terminal state is either `Ready` with an earlier
  `SetupCompleted` event, or a deliberately reused `Abandoned` template with an
  earlier `RollbackFailed` event;
- setup-error paths roll back before another caller recreates the template, and
  error paths release the per-name lock;
- distinct template names can make progress while another name is still in
  setup, witnessed existentially across explored schedules.

The native conformance tests run under `make test` (or targeted `cargo test`
commands), not `make test-loom`. They tie `StdTemplateLocks` to the properties
the Loom replacement models, including stable lock identity, non-blocking
same-name exclusion, release of the registry entry guard before user setup,
poison-tolerant recovery after a real setup panic, and distinct-name
independence under a supervised child process. The per-name mutex remains held
throughout setup; only the registry entry guard is released first.

The ordinary database lifecycle and the existing native rollback tests remain
unchanged in behaviour. The failed-rollback contract is unchanged too: when
rollback fails, the partial template can remain, later callers accept it, and
the returned error combines the setup and rollback failures. Documentation will
state that contract instead of implying rollback always succeeds.

## Constraints

- Keep `ensure_template_exists_with_lock` as the subject of the Loom models. All
  Loom scenarios call the real function; none reimplement its ordering.
- Do not change production orchestration behaviour
  (`src/cluster/lifecycle_template/mod.rs`). Documentation may be corrected;
  the code paths stay as they are.
- Keep `LoomTemplateLocks` unchanged until the distinct-name mutation evidence
  is recorded; it is the model's lock provider.
- Preserve `src/cluster/lifecycle_template/tests.rs` native rollback coverage,
  including real panic and backend effects.
- Keep `max_threads = 3`, `max_branches = 64`, and `preemption_bound = Some(3)`
  shared through `src/loom_model.rs` unless measured branch exhaustion requires
  a justified template-specific bound. Never introduce sleeps or timing-based
  assertions.
- The CI Loom timeout is ten minutes. Do not change the `Makefile`; change the
  workflow timeout only with recorded measurement and justification.
- A Loom simulation is not a real unwind. The native conformance tests, not the
  model, must exercise the real `catch_unwind`/`resume_unwind` path.
- Do not claim Loom verifies `DashMap` internals. The conformance tests exercise
  the production adapter through its observable lock contract; the container's
  internal linearizability is a trusted assumption.
- Code files stay under 400 lines, modules begin with `//!` docs, and the
  spelling is en-GB-oxendict.
- Quality gates: `make all` before every commit; `make test-loom` after Loom
  changes; `make fmt` after documentation changes.

## Tolerances (exception triggers)

- Files: more than 18 non-ExecPlan files changed requires escalation. The
  original estimate of 14 was revised on 2026-12-05 because the repository's
  400-line module rule requires the traced harness, model types, lock provider,
  and scenario groups to live in separate files; this is structure, not scope
  growth.
- Code: more than 1,600 net lines (tests included) requires escalation. The
  original estimate of 1,300 was revised on 2026-12-05 after measuring 1,405
  net code lines; the supervised-child conformance suite and the traced fake
  backend carry more test code than the initial survey predicted.
- Documentation: more than 250 net lines, excluding ExecPlan files, requires
  escalation.
- Configuration: no configuration changes are planned; any change requires
  escalation.
- Iterations: three failed fix attempts on one assertion requires escalation.
- Ambiguity: if the real Loom unwind probe cannot be expressed, record the exact
  limitation and rely on native unwind coverage rather than silently weakening
  the model.

Historical evidence: no comparable ExecPlan exists for this module; the
template feature's plan (`docs/execplans/database-templates.md`) records that
the Loom models were added as a final verification step without a budget. The
budgets above are sized for a new harness, five Loom scenarios, a conformance
module, and documentation updates.

## Risks

- Risk: Loom's mocked mutex poisons the inner `std::sync::Mutex` during unwind,
  so a waiter may panic when it reacquires after a resumed unwind. Severity:
  high. Likelihood: medium. Mitigation: run a temporary real-panic probe before
  committing to a Loom panic-retry scenario; if unsupported, document the
  limitation and keep native unwinding coverage.
- Risk: the distinct-name witness is not explored within the branch budget.
  Severity: medium. Likelihood: medium. Mitigation: add explicit
  `loom::thread::yield_now()` points inside the fake setup and verify a failing
  mutation (global lock) makes the witness false; if branch exhaustion appears,
  add only a justified template-specific bound.
- Risk: supervised child tests hang under a mutation.
  Severity: medium. Likelihood: low. Mitigation: absolute deadline, kill and
  reap in a guard, and explicit cleanup errors.
- Risk: the Loom suite exceeds the CI ten-minute limit as scenarios grow.
  Severity: medium. Likelihood: medium. Mitigation: measure `make test-loom`
  wall time and keep scenario closures small.

## Progress

- [x] (2026-12-05) Reconnaissance of the current models, production module,
  docs, and gate targets.
- [x] (2026-12-05) Branch renamed and Lody session linked on the issue.
- [x] (2026-12-05) `EP-M1` Corrected the failed-rollback documentation and
  rebuilt the traced fake backend; rewrote the same-name readiness model.
- [x] (2026-12-05) `EP-M2` Added the setup-error retry, rollback-failure reuse,
  first-existence error, first-create error, and distinct-name witness
  scenarios; recorded the Loom panic-probe limitation.
- [x] (2026-12-05) `EP-M3` Added the native `StdTemplateLocks` conformance tests
  and supervised children; all seven parent cases pass.
- [x] (2026-12-06) CodeRabbit review of the implementation raised two findings:
  sibling tests could hold the same registry shard while the non-blocking probe
  runs, and two helper `.expect()` calls could trip a no-expect rule. Fixed by
  sharing the `template_lock_registry` serial key and by replacing the helper
  expects with explicit `match` panics.
- [x] (2026-12-06) `EP-M4` Recorded the M1, M2, M3a, M3b, and M4 mutation
  results, including the original-model contrasts, and updated the developer
  guide and template ExecPlan. `make all` passed in 934 s.
- [x] (2026-12-06) Addressed the CodeRabbit ExecPlan, proof, and original-issue
  assessments: corrected the last-callback snapshot wording, the PostgreSQL
  coverage attribution, the Loom/native role separation, and required a
  supervised-child run marker with a negative control. Rebased onto the current
  base and re-ran `make all`.
- [x] (2026-12-06) Pushed, opened draft PR #471, marked it ready after green CI,
  clear CodeScene, and clear assessments for head `d1c5ba6`.
- [ ] Formal CodeRabbit review (queue `230b380f`), finding dispositions, and the
  authorized merge.

## Surprises & discoveries

- Observation: the `codegraph` MCP server timed out during session
  initialization. Evidence: repeated `CONNECT_TIMEOUT` messages. Impact: file
  and search tools are used directly; no code-intelligence dependency exists.
- Observation: `loom::sync::Mutex::lock` wraps a `std::sync::Mutex` and unwraps
  its `PoisonError` internally, so production's poison-tolerant
  `unwrap_or_else(PoisonError::into_inner)` cannot recover a Loom-mocked mutex
  poisoned by an unwind. Evidence:
  `~/.cargo/registry/src/.../loom-0.7.2/src/sync/mutex.rs`. Impact: the panic
  probe decides whether a Loom panic-retry scenario is expressible at all.
- Observation: piping a gate through `tee` without `set -o pipefail` reports
  `tee`'s exit status, not the gate's. Evidence: the first baseline
  `make test-loom | tee` run printed a compile error and `make: *** Error 101`
  but the pipeline exited 0. Impact: every logged gate command now sets
  `pipefail` and checks `PIPESTATUS`.
- Observation: a Loom panic-retry scenario is not expressible with loom 0.7.2.
  Evidence: the temporary probe `setup_panic_rolls_back_and_retries` run as
  `cargo test --features loom-tests --lib -- --ignored --nocapture setup_panic_rolls_back_and_retries`
  failed at `scenarios/failures.rs` with
  `left: Panic("called `Result::unwrap()` on an `Err` value: PoisonError { .. }")`
  and `right: Success`. The first worker resumed the setup panic through the
  provider guard, poisoning the inner `std::sync::Mutex`; Loom's `Mutex::lock`
  unwraps that poison internally, so the waiter panicked before entering the
  orchestration. Impact: the Loom suite omits the panic-retry scenario, and the
  native conformance test `setup_panic_releases_lock_and_later_callers_recover`
  is the evidence for the real unwind and poison-tolerant recovery.

## Decision log

- D1. Decision: model readiness as an explicit per-name state machine
  (`Absent`, `Created`, `SetupInProgress`, `Ready`, `RollbackInProgress`,
  `Abandoned`) plus an ordered event trace, rather than counters. Rationale:
  counters cannot distinguish "returned success after setup" from "returned
  success after creation only"; the trace makes the ordering assertion
  possible. Date/Author: 2026-12-05, implementer.
- D2. Decision: script each backend operation by global attempt index with a
  state-derived default. Rationale: deterministic attempt indices avoid worker
  identity assumptions while state defaults reproduce natural existence checks.
  Date/Author: 2026-12-05, implementer.
- D3. Decision: encode the existing failed-rollback contract (partial template
  may remain and be reused) rather than inventing a recovery policy. Rationale:
  the issue asks for the documented contract, not a new one; the native test
  already asserts the combined error. Date/Author: 2026-12-05, implementer.
- D4. Decision (Assumption 5): the correspondence between `LoomTemplateLocks`
  and `StdTemplateLocks` is per-name mutual exclusion plus independence across
  names. It is not a claim about `DashMap` internals. Native conformance tests
  verify the production adapter's observable properties; Loom verifies the
  orchestration that uses any conforming provider. Date/Author: 2026-12-05,
  implementer.
- D7. Decision: record each call's terminal state as a snapshot taken by its
  last callback while the per-name lock is held, not as a fresh read at return.
  Rationale: after the lock is released, another caller can legitimately move
  the shared state before the first call records its event; a fresh read would
  then misreport the first call's own outcome. The snapshot supports the
  readiness and terminal-state invariants without asserting a global-state
  guarantee that the orchestration does not provide. Date/Author: 2026-12-06,
  implementer.
- D5. Decision: do not model setup panic followed by a retry under Loom.
  Rationale: the probe showed Loom cannot reacquire the poisoned mock mutex, so
  any such scenario fails for a tooling reason, not a production defect. The
  fake backend therefore scripts only success and error; the native conformance
  test exercises the real unwind, rollback, and poison-tolerant reacquisition.
  Date/Author: 2026-12-05, implementer.
- D6. Decision: serialize the in-process registry conformance tests under one
  `serial_test` key rather than bounding the probe by elapsed time. Rationale:
  serialization removes the sibling-shard contention that motivated the
  CodeRabbit finding, without a timing heuristic; a guard the adapter holds
  across setup still makes `try_get` report `Locked` and fails the probe.
  Date/Author: 2026-12-06, implementer.

## Outcomes & retrospective

The traced backend and native conformance suite are implemented and pass. The
Loom suite now distinguishes duplicate-creation prevention from readiness
publication, exercises contended setup-error and rollback-failure paths, and
demonstrates an explored schedule where distinct names progress independently.
The production adapter has a tested correspondence to the model provider, and
the documentation states the actual obligation split and verification
boundaries. Each representative mutation (early success, omitted rollback,
accidental global serialization in either provider, and a held registry guard)
was rejected at its intended detection point, while the original counter-only
models passed the early-success and global-serialization mutations.

Lessons: a counter-only model can pass while the readiness property it appears
to protect is broken; Loom's mocked mutex makes a resumed-panic retry
unmodellable, so real unwind coverage must stay native; and a
`cfg(all(test, feature = …))` module is not treated as test code by some lints,
so its helpers must meet production lint standards.

## Context and orientation

- `src/cluster/lifecycle_template/mod.rs` owns `TemplateLockOps`,
  `StdTemplateLocks`, `TEMPLATE_LOCKS`, `STD_TEMPLATE_LOCKS`,
  `TemplateCreationOps`, and `ensure_template_exists_with_lock`. The shared
  function locks per name, checks existence, creates, then calls
  `setup_template_or_rollback`, which catches unwinds, rolls back on error or
  panic, resumes a panic after successful rollback, and returns a combined
  `BootstrapError` of kind `Other` when rollback also fails.
- `src/cluster/lifecycle.rs` owns the public
  `TestClusterConnection::ensure_template_exists` and its Rustdoc.
- `src/cluster/lifecycle_loom_tests/` owns the traced fake backend, the
  scripted scenarios, and the Loom provider `LoomTemplateLocks`.
- `src/loom_model.rs` owns the shared Loom scheduler budget.
- `src/cluster/lifecycle_template/tests.rs` owns native rollback tests.
- `src/cache/lock_process_tests.rs` and `tests/support/cluster_children.rs`
  are the repository precedents for spawning the test binary as a supervised
  child with a marker and polling `try_wait` to a deadline.
- `docs/developers-guide.md` §"Lifecycle verification" and
  `docs/users-guide.md` §"Template databases for fast test isolation" describe
  the current claims.
- `docs/execplans/database-templates.md` §3.2 lists the Loom scenarios.

## Conformance basis

Upstream: GitHub issue #234, inspected 2026-12-05. No Terms of Reference or ADR
covers this verification gap; ADR 0002 defines the template feature itself.
Derived requirements:

- `REQ-readiness`: same-name callers cannot return success on a newly created
  template until setup completed successfully or a previous rollback failure
  left a documented partial template.
- `REQ-rollback`: setup error and setup panic roll back before another caller
  recreates; rollback failure combines errors and does not resume the panic.
- `REQ-release`: errors and unwinds release the per-name lock.
- `REQ-independence`: distinct template names can progress independently.
- `REQ-correspondence`: the production provider satisfies the same observable
  lock contract that the Loom replacement models.
- `REQ-evidence`: representative mutations are rejected, and documentation
  states the actual coverage and external-effect assumptions.

Trace links:

```plaintext
REQ-readiness -> EP-M1 -> lifecycle_loom_tests::same_template_setup_runs_once_under_race
REQ-rollback  -> EP-M2+EP-M3 -> retry / rollback_failure scenarios + native panic test
REQ-release   -> EP-M2+EP-M3 -> Loom error returns + native panic/error probes
REQ-independence -> EP-M2+EP-M3 -> witness + supervised child handshake
REQ-correspondence -> EP-M3 -> lock_conformance_tests
REQ-evidence -> EP-M4 -> mutation transcript in Artefacts and notes
```

## Verification plan

### Abstract model

Per template name, the fake backend has states `Absent`, `Created`,
`SetupInProgress`, `Ready`, `RollbackInProgress`, and `Abandoned`. Creation is
allowed only from `Absent` and moves to `Created`. Setup moves `Created` to
`SetupInProgress`, then to `Ready` on success. Rollback moves a created or
in-setup template through `RollbackInProgress` to `Absent` (success) or
`Abandoned` (failure). Scripts supply existence-error, create-error, setup
error, and rollback-error outcomes by global attempt index; unscripted attempts
default to the state-derived answer (existence) or success. Every transition
appends an event to one ordered trace guarded by one Loom mutex. Each call
captures the state left by its last callback while the per-name lock is held,
and records that snapshot with its return outcome; a later caller cannot
rewrite it after the lock is released.

### Invariants and lemmas

- `INV-no-duplicate-creation`: creation succeeds only from `Absent`, so a name
  is created at most once per successful creation.
- `INV-ready-on-success`: a success return's recorded terminal state is `Ready`
  with an earlier `SetupCompleted`, or `Abandoned` with an earlier
  `RollbackFailed`.
- `INV-failure-terminal`: in the scripted error scenarios an error return's
  recorded terminal state is `Absent` or `Abandoned`; the native panic test
  likewise leaves `Absent` after a successful rollback. `Abandoned` always has
  an earlier `RollbackFailed`. This is not a universal error-state rule: a
  pre-existing `Ready` template can survive a later existence error. The
  scripted existence-error scenario fails while the name is absent, whereas
  setup and rollback failures occur after creation.
- `INV-rollback-order`: after a setup failure, `RollbackCompleted` precedes any
  later `Created` event for the same name.
- `INV-release`: after any ordinary return or caught unwind, the per-name lock
  is acquirable without blocking.
- `INV-independence`: at least one explored schedule lets setup for one name
  complete while another name is `SetupInProgress`.
- `L-correspondence`: `StdTemplateLocks` provides stable per-name lock identity,
  same-name exclusion, no held registry guard during setup, and cross-name
  independence, matching the Loom replacement's contract.

### Axioms (trusted, not verified here)

- `AXIOM-std-mutex`: `std::sync::Mutex` provides mutual exclusion and poisoning
  as documented.
- `AXIOM-dashmap`: `DashMap` provides entry insertion, `try_get`, and shard
  locking as documented; its internal linearizability is not verified.
- `AXIOM-postgres`: PostgreSQL enforces the `DROP DATABASE` restrictions,
  including the active-connection rule; no repository test exercises that
  restriction, so it is a trusted external assumption. The models treat backend
  operations as external effects.
- `AXIOM-loom`: Loom explores all schedules within the configured bounds.

### Methods per obligation

- `INV-ready-on-success`, `INV-no-duplicate-creation`, `INV-rollback-order`:
  Loom state-machine checks over the fake backend. Non-vacuity: the unmutated
  model explores both success interleavings, and mutations M1 (early release)
  and M2 (omitted rollback) must fail.
- `INV-failure-terminal`: Loom error scenarios plus the native panic/rollback
  test, which exercise the return and unwind paths respectively.
- `INV-release`: Loom error scenarios plus native panic and error `try_lock`
  probes. Non-vacuity: a deliberately held lock fails the probe; the unmutated
  paths release it.
- `INV-independence`: Loom existential witness plus supervised native children.
  Non-vacuity: mutation M3a fails the Loom witness and M3b times out the child.
- `L-correspondence`: native conformance tests through the real provider.
  Non-vacuity: mutation M4 makes `try_get` return `Locked`; mutation M3b makes
  the nested acquisition hang.

### Formal verification decision

Loom bounded model checking plus native conformance tests are proportionate. A
formal proof would need a model of `std::sync::Mutex` and PostgreSQL effects
and would still leave the same external-effect gaps, so it is not selected.

## Plan of work

- `EP-M1`: correct `lifecycle.rs` Rustdoc and `docs/users-guide.md`; replace
  the Loom fake counters with the traced state machine; rewrite
  `same_template_setup_runs_once_under_race` with duplicate-creation and
  readiness assertions.
- `EP-M2`: add the setup-error retry, rollback-failure reuse, first-existence
  error, and first-create-error scenarios; probe real panic under Loom; add the
  distinct-name existential witness scenario; measure the suite.
- `EP-M3`: add `src/cluster/lifecycle_template/lock_conformance_tests.rs` with
  identity, exclusion, guard-release, panic-release, error-release, child
  handshake, and nested-acquisition tests.
- `EP-M4`: apply and record M1, M2, M3a, M3b, and M4 mutations; update
  `docs/developers-guide.md`, `docs/users-guide.md` if needed, and
  `docs/execplans/database-templates.md`.

## Concrete steps

```plaintext
Working directory: repository root
Red:   make test-loom -> new readiness assertion fails for the early-release probe
Green: make test-loom -> all Loom scenarios pass
Native: cargo test --features loom-tests --lib -- lock_conformance_tests
Gates: make all -> check-fmt, markdownlint, lint, test, test-scripts, spelling,
       test-workflow-contracts pass
Loom:  make test-loom -> passes within the CI ten-minute limit
```

## Validation and acceptance

- `make test-loom` passes and the new models fail under the recorded M1/M2
  mutations for the intended assertions.
- `make test` passes, including the new native conformance tests and the
  preserved rollback tests.
- `make all` passes.
- The developer guide states the four-owner obligation split, the Loom bounds,
  the ordinary-lane command, and the explicit non-claims.

## Idempotence and recovery

Mutations are temporary uncommitted patches; revert each with
`git checkout -- <file>` before the next. New tests use unique template names
so repeated runs are safe. Child processes are killed and reaped by their guard.

## Artefacts and notes

- `make test-loom` after the rewrite: 19 ignored tests passed, test execution
  1.02 s; a warm step (including the crate rebuild) took 42 s wall time. The CI
  ten-minute allowance is unchanged and comfortable. Two of those entries are
  the supervised-child tests, which return immediately without running their
  scenarios when the child marker is absent; the parent conformance tests are
  their evidence.
- `cargo test --features loom-tests --lib lock_conformance`: 8 tests passed
  (7 parent cases plus the `unmatched_child_selector_is_rejected` negative
  control), with the 2 child entries ignored because their parents re-execute
  them. Each parent now requires the child's `TEMPLATE-LOCK-CHILD:` marker, so
  a zero-test child exit is rejected.
- The Loom panic probe failed with
  `left: Panic("called `Result::unwrap()` on an `Err` value: PoisonError { .. }")`
  and `right: Success`, confirming the loom mutex poisoning limitation.

- `make all`: passed in 934 s (2,245 PASS lines), covering check-fmt,
  markdownlint/spelling, Clippy, Whitaker, the UI trybuild fixtures, nextest
  with all features, the `dev-worker` lane, doctests, the script tests, and the
  workflow contracts.

### Mutation evidence

Temporary, uncommitted patches were applied to the implementation commits and
reverted after each run. During each run `git status` showed only the intended
file changed, and no `MUTATION M` marker remains in the tree.

| Mutation                                         | Command                                                                                                                           | Observed result                                                                                                                                                                                 |
| ------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| M1: create under the lock, release before setup  | `make test-loom`                                                                                                                  | `same_template_setup_runs_once_under_race` fails: "success for template observed SetupInProgress rather than a ready or abandoned template"; the retry and rollback-failure scenarios also fail |
| M1 contrast: original count-only model           | `cargo test --features loom-tests --lib -- --ignored same_template_setup_runs_once_under_race` (original module)                  | 1 passed                                                                                                                                                                                        |
| M2: report rollback success without dropping     | `make test-loom`                                                                                                                  | retry fails "the retry must start setup a second time"; rollback-failure reuse returns `ClusterPasswordEmpty` instead of the combined `Other` error                                             |
| M2: native rollback cases                        | `cargo test --features loom-tests --lib rollback_scenarios`                                                                       | all 4 cases fail with "failed setup should invoke rollback"                                                                                                                                     |
| M3a: one Loom lock for all names                 | `make test-loom`                                                                                                                  | `different_template_names_progress_independently` fails "Loom must explore a schedule where one template completes setup while the other is in setup"                                           |
| M3a contrast: original model with one shared key | `cargo test --features loom-tests --lib -- --ignored different_template_setups_do_not_deadlock` (original module, shared map key) | 1 passed                                                                                                                                                                                        |
| M3b: global lock in `StdTemplateLocks`           | `cargo test --features loom-tests --lib lock_conformance_tests::distinct_names_are_independent_in_a_supervised_child`             | child times out after 30.05 s: "B must enter while A holds a different name: Timeout"; the parent reports exit status 101                                                                       |
| M4: registry entry guard held during setup       | `cargo test --features loom-tests --lib lock_conformance_tests::provider_reuses_one_lock_per_template_name`                       | panic: "the registry entry guard for lock-conformance-identity-… is held during user setup"                                                                                                     |

## Interfaces and dependencies

No new dependencies. The fake backend remains private to the Loom module. The
conformance module is `#[cfg(test)] mod lock_conformance_tests;` inside
`src/cluster/lifecycle_template/mod.rs` and uses the production provider
directly. The existing `TemplateCreationOps` and
`ensure_template_exists_with_lock` signatures remain unchanged.

## Revision note

- 2026-12-05: Initial plan created from issue #234 and the supplied coding
  plan.
- 2026-12-06: Recorded the CodeRabbit review findings and fixes, the mutation
  evidence and contrasts, the measured gate times, and the revised file/code
  tolerances. The implementation, verification, and documentation milestones
  are complete; delivery and review convergence remain.
