# Loom-verify the production shutdown registration coordinator

This ExecPlan is a living document. The sections `Constraints`, `Tolerances`,
`Risks`, `Progress`, `Surprises & Discoveries`, `Decision Log`, and
`Outcomes & Retrospective` must be kept up to date as work proceeds.

Status: COMPLETE

## Purpose / big picture

The current Loom model in `src/cluster/shutdown_hook/loom_tests.rs` checks a
private, success-only copy of the registration state machine. It never runs the
production `Condvar` wait/notify protocol, never exercises a failing
registration, and never sees an `atexit`-style callback reading the slot. A
green Loom run therefore says nothing about a missing production
`notify_all()`, a broken rollback, or a callback observing half-published state
(issue [#233](https://github.com/leynos/pg-embed-setup-unpriv/issues/233)).

After this change, the production registration path and the Loom models share
one coordinator. Loom drives the same reserve, wait, build, commit and rollback
decisions through `loom::sync` primitives, with scripted external effects and
deterministic scenario gates. A developer can run `make test-loom` and watch
the models fail when a production notification or rollback is removed, and
`docs/developers-guide.md` states exactly which properties Loom does and does
not verify.

## Constraints

- Public API signatures do not change.
  `ClusterHandle::register_shutdown_on_exit` and the `libc::atexit` callback
  keep their current behaviour.
- `make test` and the native shutdown, cleanup and subprocess lifecycle tests
  continue to pass.
- The pull-request Loom exploration keeps the shared bounds: three threads, 64
  branches and a preemption bound of three. Scenarios shrink rather than raise
  those bounds. The original text required the pre-rebase `make test-loom` CI
  step and its ten-minute timeout to remain unchanged; main has since replaced
  that step with the dedicated `Loom` workflow and profile-based runner, and
  the rebase adopts it as a recorded exception (see Decision log).
- The Loom models must run the production coordinator. No independent copy of
  the state machine remains in test code.
- No new dependency is introduced; `loom` stays optional behind `loom-tests`.
- Code and documentation use en-GB-oxendict spelling. Source files stay under
  400 lines.
- The callback remains non-blocking: a busy slot lock returns no work instead
  of waiting inside process exit.
- Process exit during registration, construction or publication is explicitly
  unsupported. The plan documents that boundary rather than claiming coverage.

## Tolerances (exception triggers)

- Scope: more than 12 non-ExecPlan files or 900 net changed lines outside
  ExecPlan files.
- Interface: any change to a `pub` item's signature in `src/cluster/handle.rs`
  or `src/lib.rs`.
- Verification: a scenario cannot fit the shared Loom bounds after two
  reductions, or a mutation experiment survives after the scenario is
  strengthened once.
- Iterations: three failed attempts to make one model compile or converge.
- Time: any single milestone exceeding four hours.

ExecPlan files are excluded from the code and documentation line budgets.

## Risks

- Risk: Loom's `Condvar` deadlock detection may not flag every stranded waiter
  if a model leaves a thread unjoined. Mitigation: every scenario joins every
  thread, and a bounded exploration that deadlocks fails the model.
- Risk: the gated scenarios may exceed `max_branches` or the preemption bound.
  Mitigation: one builder plus one partner thread per scenario, and reduce
  scripted steps before touching shared bounds.
- Risk: `LoomRegistrationSync` diverges from the std adapter's poison and
  try-lock behaviour. Mitigation: these Loom models do not exercise poison
  recovery; the adapter still implements the same contract, and native tests
  cover std poison recovery.
- Risk: recording `callback_installed` across rollback changes retry behaviour
  in a way that hides a real failure. Mitigation: the native retry tests assert
  both the skip and the single installation count.

## Verification plan

The coordinator introduces these invariants:

1. At most one caller holds the reservation at a time, and at most one value is
   published.
2. A caller that finds `Registering` waits and rechecks; it never returns based
   on a stale observation.
3. Commit publishes the value and `callback_installed = true` together under
   the lock, then notifies while holding the lock.
4. Rollback returns the slot to `Empty`, preserves any recorded callback
   installation, and notifies while holding the lock, on both error and unwind.
5. The external callback is installed at most once per process, even across
   rollback and retry.
6. `snapshot` never blocks; it observes `Busy`, `NotPublished`, or a fully
   published value.

Methods and evidence:

- Invariants 1, 2, 3, 4 and 6 are model-checked by the Loom scenarios listed
  under Plan of Work, which drive the production coordinator through a
  `loom::sync` adapter. Non-vacuity comes from deterministic gates: the waiter
  scenario proves the waiter is parked before commit, and the mutation
  experiments show each model fails when the matching notification or rollback
  is removed.
- Invariant 5 is checked natively with fake effects and in Loom by counting
  installation attempts and successes separately.
- Native unit tests cover the std adapter, poison recovery, preflight,
  callback and failsafe rollback, retry, and unwind rollback.
- Axioms: `libc::atexit`, platform process control, PID-file contents and real
  process termination remain outside the model. Native subprocess and cleanup
  tests cover the parts that can be exercised in-process.

Mutation evidence is recorded in the Artefacts section and repeated in the
implementation pull request.

## Progress

- [x] (2026-12-05) Confirmed the audit: the existing model is success-only and
  does not call production orchestration.
- [x] (2026-12-05) Renamed the branch and linked the Lody session from issue
  #233.
- [x] (2026-12-05) M1: extract the coordinator, rewire production, add native
  tests, and pass the native gates.
  - Coordinator, production effects, snapshot and reset are written.
  - Native coordinator tests, including poisoned-lock recovery through `lock`,
    `try_lock` and `wait`, failsafe-failure rollback, and the two exit-hook
    busy-state tests are written and pass.
  - `make all` passes, including the native shutdown, cleanup and subprocess
    lifecycle tests.
- [x] (2026-12-05) M2: replace the Loom model with production-driven gated
  scenarios and pass `make test-loom`.
  - Scenarios and harness are written; the harness lives in
    `loom_tests/harness.rs` because the single file exceeded 400 lines.
  - The first bounded runs exceeded 64 branches in the three takeover
    scenarios. Consolidating shared harness state behind one `Arc` and making
    the takeover scripts role-agnostic (two threads, one gate) brought every
    model inside the shared bounds. In the lane as it stood at that date,
    `make test-loom` passed 22 Loom tests, including ten shutdown cases across
    7 test functions (historical count; the dedicated lane reports 25
    inventoried models after the rebase below). The registration and takeover
    cases each share one `#[rstest]` function.
- [x] (2026-12-05) M3: record mutation evidence, update developer documentation
  and Rustdoc, and run the full validation set.
  - Developer-guide section and Rustdoc for both registration entry points are
    written.
  - All five mutations are detected by both the per-model runs and the full
    `make test-loom` lane; the table is recorded below.
  - CodeRabbit CLI reviews cleared to zero findings.
  - `make all` and `make test-loom` passed locally in the pre-rebase lane;
    hosted CI run 47566080124 at head `0ab1a71` passed every job, including
    the then-current `Run Loom model tests (unprivileged)` step (historical).
  - Pull request #470 carries the change and the evidence above.
- [x] (2026-12-11) Rebased onto main's dedicated Loom lane and revalidated.
  - Main had replaced the `Run Loom model tests (unprivileged)` CI step with
    the `Loom` workflow, `scripts/loom_runner.py` and the
    `.config/loom-models.toml` inventory. The rebase keeps main's runner,
    inventory format and profile documentation and adds the ten shutdown
    cases to the inventory.
  - `make test-loom` passes all 25 inventoried models under the `pr` profile.
  - Hosted `Loom` run
    [48789964022](https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/48789964022)
    passed 25 models at merge commit `e7ca69f` (base `d159513`) for head
    `14f22da`, the last code-changing head. The records-only commit that adds
    this note reruns the same lane, and pull request #470 links that latest
    run.
  - Hosted CI run
    [48789963677](https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/48789963677)
    passed the Linux and macOS jobs. The two Windows jobs fail in `Setup Rust`
    because the runner image lacks `unzip` (exit 127), before any repository
    code runs; reruns reproduce the infrastructure failure.

## Surprises & discoveries

- Observation: the existing model's `Registering` branch drops the lock and
  calls `thread::yield_now()`, so it is a polling loop, not a
  condition-variable protocol. Evidence:
  `src/cluster/shutdown_hook/loom_tests.rs` at the audit revision. Impact:
  replacing it with the production `wait` is the core of the
  model-correspondence repair.
- Observation: the old test reset cleared the registration but not the
  fact that `libc::atexit` had already been installed, so every registration
  after a reset installed another process-wide callback. Evidence: the previous
  `reset_shutdown_registration_for_tests` set the state to `Empty` and nothing
  recorded the installation. Impact: the coordinator now preserves
  `callback_installed` across rollback and reset, and native tests assert one
  installation across retry and unwind.

## Decision log

- Decision: make `RegistrationSync` generic over the guarded value with a
  generic associated guard type, and implement concrete std and Loom adapters.
  Rationale: the transition logic stays single-sourced while each runtime keeps
  its own primitive types. Date/Author: 2026-12-05 / Claude
- Decision: keep `callback_installed` in the guarded slot state rather than in
  the reservation only. Rationale: rollback must preserve a successful
  installation, and commit must publish it atomically with the value.
  Date/Author: 2026-12-05 / Claude
- Decision: project snapshots through a caller-supplied closure that receives
  the published value and the callback flag together. Rationale: the callback
  model must be able to assert that a `Published` observation also saw
  `callback_installed = true`. Date/Author: 2026-12-05 / Claude
- Decision: the user supplied an approved coding plan with implementation
  instructions, so the ExecPlan approval gate is satisfied for this task.
  Date/Author: 2026-12-05 / Claude
- Decision: split the Loom model into `loom_tests/mod.rs` for scenarios and
  `loom_tests/harness.rs` for the adapter, gates and fake effects. Rationale:
  the single file exceeded the repository's 400-line limit. Date/Author:
  2026-12-05 / Claude
- Decision: keep the coordinator's native tests in `coordinator_tests.rs`
  rather than appending them to `tests.rs`. Rationale: `tests.rs` would exceed
  the 400-line limit, and the coordinator tests form a coherent unit.
  Date/Author: 2026-12-05 / Claude
- Decision: record an explicit scope exception for the line-count tolerance.
  The final change is 11 non-ExecPlan files and 1,643 net lines measured from
  the merge base `57bea44`, mainly the coordinator (352 lines), its native
  tests (366), the Loom harness (390), scenarios (388) and assertion helpers
  (174). The initial 900-line estimate was too small for the approved coding
  plan, but no feature beyond that plan was added; splitting the coordinator,
  its native tests or the Loom harness would break the verified correspondence
  the plan exists to establish. A review-time two-dot comparison against a moved
  `main` also counted the MSRV workflow change from #469 in reverse; this
  branch does not touch `.github/workflows/ci.yml`. Date/Author: 2026-12-05 /
  Claude
- Decision: accept main's dedicated `Loom` workflow as an exception to the
  constraint that the pre-rebase CI invocation and ten-minute timeout stay
  unchanged. Rationale: main introduced the workflow and inventory-driven
  runner before this branch merged, and the pull-request profile preserves the
  three-thread, 64-branch, preemption-three budget that the constraint existed
  to protect. The branch adds its models to the inventory instead of keeping a
  second lane. Date/Author: 2026-12-11 / Claude

## Outcomes & retrospective

Delivered in pull request
[#470](https://github.com/leynos/pg-embed-setup-unpriv/pull/470). Production
and the Loom models now share one registration coordinator, so removing a
production notification, breaking rollback, stranding a reservation on unwind
or reinstalling the callback after rollback each fails a named model. Native
coordinator tests cover the same transitions with the std adapter and scripted
effects, including poisoned-lock recovery through `lock`, `try_lock` and `wait`.

Validation evidence:

- `make all` passed: formatting, Markdown lint and spelling, Clippy, Whitaker,
  native and script tests, and workflow contracts. This was re-run after the
  rebase onto the dedicated Loom lane.
- After the rebase, `make test-loom` passes all 25 inventoried models under
  the `pr` profile (three threads, 64 branches, preemption three), including
  the ten shutdown cases.
- Hosted `Loom` run
  [48789964022](https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/48789964022)
  passed 25 models at merge commit `e7ca69f` (base `d159513`), the merge
  GitHub tested for head `14f22da`, the last code-changing head. The later
  documentation-only head reruns the same lane; pull request #470 links the
  latest run.
- Hosted CI run
  [48789963677](https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/48789963677)
  passed the Linux and macOS jobs, including the three required checks. The
  `Binstall (x86_64-pc-windows-msvc)` and `Test (x86_64-pc-windows-msvc)` jobs
  fail in `Setup Rust` with `unzip: command not found` (exit 127), before any
  repository code runs; bounded reruns reproduce it.
- Historical, pre-rebase evidence: the lane as it then stood passed 22 local
  Loom tests, and CI run
  [47566080124](https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/47566080124)
  succeeded on every job at head `0ab1a71` in attempt 2, with 20 Loom tests in
  the `Run Loom model tests (unprivileged)` step. `0ab1a71` was a
  documentation-only head with the same code as `7555173`, the last
  code-changing head. The failsafe takeover case was added after that run.
- The hosted CodeScene Code Health Review passed, and the local `cs delta`
  between the comparison base and the final head reported no issues.

Residual limits, documented in `docs/developers-guide.md`: the models assume
`libc::atexit`, PID files and platform process control; they do not distinguish
`notify_all` from `notify_one`; and process exit during registration remains
unsupported. Closing those gaps needs a wider scheduler budget or a different
model shape, not a small addition.

## Conformance basis

The upstream artefact is issue
[#233](https://github.com/leynos/pg-embed-setup-unpriv/issues/233), a follow-up
to the lifecycle verification delivered under
[#152](https://github.com/leynos/pg-embed-setup-unpriv/issues/152). The Loom
verification lane comes from
[#55](https://github.com/leynos/pg-embed-setup-unpriv/issues/55). At the audit
revision it was the `Run Loom model tests (unprivileged)` CI step; main has
since replaced it with the dedicated `Loom` workflow
(`.github/workflows/loom.yml`) and the inventory-driven runner
(`scripts/loom_runner.py`, `.config/loom-models.toml`), which explores a small
`pr` profile on pull requests and a larger `scheduled` profile daily. This
branch was rebased onto that change and adds its models to the inventory, so
the earlier step survives only as historical evidence. There is no separate
technical design or ADR for this narrow coverage repair; the issue body and the
user-supplied coding plan are the design of record.

## Context and orientation

`src/cluster/shutdown_hook/mod.rs` owns the process-exit hook. It exposes
`register_shutdown_hook`, called by `ClusterHandle::register_shutdown_on_exit`
in `src/cluster/handle.rs`. Registration currently:

1. Locks a global `Mutex<ShutdownRegistrationState>` and waits on a
   `Condvar` while another caller is `Registering`.
2. Reads the postmaster PID file and calls `libc::atexit` outside the lock.
3. Publishes `Registered(Box<RegisteredShutdownState>)` and notifies.
4. Rolls back to `Empty` if the preflight work fails.

`shutdown_work` performs a non-blocking `try_lock` read for the `atexit`
callback. `src/cluster/shutdown_hook/loom_tests.rs` currently reimplements the
reserve/commit idea with its own enum and a `yield_now` loop; it does not call
the production functions.

`src/loom_model.rs` holds `run_loom_model` and the exploration profiles. The
`pr` profile keeps the shared three-thread, 64-branch, preemption-three budget
and sets no duration, permutation or checkpoint ceiling; the daily `scheduled`
profile raises the branch budget to 65,536 and the preemption bound to ten.
`make test-loom` runs `scripts/loom_runner.py --profile pr` over the models
listed in `.config/loom-models.toml`, with the `loom-tests` feature. The
dedicated `Loom` workflow runs that target on pull requests against the merge
commit and on a daily schedule; its model step allows 60 minutes within a
90-minute job.

Native tests live in `src/cluster/shutdown_hook/tests.rs` (PID parsing and
registration) and `src/cluster/shutdown_hook/exit_hook_tests.rs` (callback
work). Both are gated on `cluster-unit-tests` or `unix` as noted in their
module attributes.

## Plan of work

M1: Extract the coordinator.

Create `src/cluster/shutdown_hook/coordinator.rs` with:

- `RegistrationState<T>` (`Empty`, `Registering`, `Registered(T)`) and
  `SlotState<T>` carrying the registration plus `callback_installed`.
- `RegistrationSync<T>` with `lock`, `try_lock`, `wait` and `notify_all`, plus
  `StdRegistrationSync<T>` over `std::sync::Mutex` and `Condvar`, recovering
  poison with `into_inner`.
- `RegistrationEffects` with `preflight`, `install_callback` and
  `prepare_failsafe`, and `register`, which reserves, runs the effects outside
  the lock, commits, and returns `AlreadyRegistered` without running effects
  when the slot is already published.
- A `Reservation` drop guard that releases the slot to `Empty`, preserves a
  recorded callback installation and notifies, on error and on unwind.
- `snapshot`, a non-blocking read returning `Busy`, `NotPublished` or
  `Published(projection)`, with poison recovery reported.

Rewire `src/cluster/shutdown_hook/mod.rs` to a single
`StdRegistrationSync<Box<RegisteredShutdownState>>`, production effects for the
PID read, `register_atexit` and the platform failsafe, and the shared snapshot
for `shutdown_work`. Keep logging and public behaviour. Update the test reset
to clear the registration while preserving `callback_installed`.

Add native tests with a private std slot and fake effects: callback failure
rolls back, retry succeeds, panic after installation rolls back without
reinstalling, and panic before installation lets the retry install once. Add
exit-hook tests that `shutdown_work` returns `None` while a reservation is
`Registering` and while another holder owns the slot lock.

M2: Replace the Loom model.

Rewrite `loom_tests.rs` to implement `RegistrationSync<T>` over `loom::sync`
mutex and condition variable, with a waiter-entry counter and a one-shot gate
opened inside `wait` before the condition-variable wait. Add fake effects with
scripted preflight/callback outcomes, a first-build gate wait, a panic point,
and separate counters for preflight attempts, callback attempts and callback
successes. Every scenario joins every thread and never spins.

Scenarios: concurrent pair; waiter observes success; waiter rechecks after an
early notification while the slot is still `Registering`; waiter takes over
after preflight, callback or failsafe failure; retry after rollback; unwind
releases the reservation; callback snapshot never sees partial registration; a
snapshot taken while the slot lock is held reports `Busy`.

M3: Prove sensitivity and document.

Apply temporary coordinator mutations, run `make test-loom`, and record which
model detects each. Restore the coordinator. Add
`docs/execplans/3-2-2-loom-shutdown-registration-coordination.md` (this file),
update `docs/developers-guide.md` with verified properties, assumed external
effects and unsupported exit scenarios, and correct the shared-bounds location
to `src/loom_model.rs`. Update Rustdoc for `register_shutdown_hook` and
`register_shutdown_on_exit`.

## Concrete steps

From the repository root:

    make check-fmt
    make lint
    make test
    make test-loom

Record long output with `tee /tmp/<action>-<branch>.out`. For mutation
experiments, edit `src/cluster/shutdown_hook/coordinator.rs`, run
`make test-loom`, capture the failing model name and failure form, then restore
the file with `git checkout -- src/cluster/shutdown_hook/coordinator.rs`.

## Validation and acceptance

- `make test` passes, including the native shutdown, cleanup and subprocess
  lifecycle tests.
- `make test-loom` passes all shutdown scenarios within the shared bounds.
- Each listed mutation fails a named model quickly: M1 success notification,
  M2 and M3 takeover models, M4 unwind model, M5 unwind model's success count.
- `make check-fmt`, `make lint`, `make test-doc`, `make markdownlint` and
  `make spelling` pass.
- A hosted `Loom` workflow run succeeds under the `pr` profile.

## Idempotence and recovery

Every step is re-runnable. If a Loom scenario exceeds the bounds, reduce the
scenario (fewer scripted steps or one fewer gate) rather than raising bounds.
If a mutation survives, strengthen the scenario and rerun; do not record a
survivor as detected. Restore mutation patches with `git checkout --` before
committing.

## Artefacts and notes

- Branch:
  `issue-233-loom-exercise-production-shutdown-registration-waiter-notification-and-failure-rollback`
- Lody session:
  <https://lody.ai/leynos/sessions/eba4b789-a337-4f79-a819-035a773743ac>
- Issue comment linking the session:
  <https://github.com/leynos/pg-embed-setup-unpriv/issues/233#issuecomment-7430162026>
- CI run for the last code-changing head (`14f22da`, merge commit `e7ca69f`,
  base `d159513`):
  <https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/48789963677>
- Loom run for the same head (25 models, `pr` profile):
  <https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/48789964022>
- Historical pre-rebase CI run:
  <https://github.com/leynos/pg-embed-setup-unpriv/actions/runs/47566080124>
- Pull request: <https://github.com/leynos/pg-embed-setup-unpriv/pull/470>

### Mutation evidence

Each mutation was applied as a temporary patch to
`src/cluster/shutdown_hook/coordinator.rs`. Two runs were recorded for each
mutation:

- the full lane, `make test-loom`; and
- each shutdown scenario alone with
  `cargo test --features loom-tests --lib -- --ignored <model-name>`.

The pristine coordinator was restored after each run (`cmp` confirmed the
restore). All five full-lane runs failed with exit status 2. The lane aborts
inside the first deadlocking model, so the per-model matrix below records the
complete detector set; M5 failed cleanly with 19 passed and 2 failed. Every run
ended well inside the pre-rebase ten-minute CI step.

Table 1: Mutation evidence for the shutdown registration coordinator.

| Mutation                                              | Failing models                                                                                                                                                                       | Failure form                                                                      |
| ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------- |
| M1: remove `notify_all` on commit                     | `shutdown_hook_registers_once_under_concurrent_calls::case_1_concurrent_calls`, same model's `case_2_success_notification`, `shutdown_hook_waiter_rechecks_after_early_notification` | Loom deadlock report: `deadlock; threads = [...]`                                 |
| M2: remove `notify_all` on rollback                   | all three `shutdown_hook_waiter_takes_over_after_failure` cases and `shutdown_hook_unwind_releases_reservation`                                                                      | Loom deadlock report                                                              |
| M3: rollback leaves `Registering`                     | all three takeover cases and the unwind model (deadlock); `shutdown_hook_retry_succeeds_after_rollback` (assertion)                                                                  | Deadlock, plus `rollback should leave the slot empty`                             |
| M4: disarm the reservation guard during unwind        | `shutdown_hook_unwind_releases_reservation`                                                                                                                                          | Loom deadlock report                                                              |
| M5: drop `callback_installed` persistence on rollback | `shutdown_hook_unwind_releases_reservation` and the failsafe takeover case                                                                                                           | Assertion `the takeover must reuse the installed callback`: `left: 2`, `right: 1` |

Full-lane observations: M1 was first detected by the success-notification case
(deadlock), M2 by the preflight-failure takeover case (deadlock), M3 by
`shutdown_hook_retry_succeeds_after_rollback` (assertion) and the unwind model
(deadlock), M4 by the unwind model (deadlock), and M5 by the unwind model and
the failsafe takeover case (assertions).

The callback-snapshot model passes under every mutation, as expected: the
mutations affect publication, wake-up or installation bookkeeping, while the
gated sample observes the pre-publication window and the second sample races
with publication. The ungated pair also detects M1 because Loom explores the
schedule where the losing caller parks on the condition variable before commit.

## Interfaces and dependencies

`src/cluster/shutdown_hook/coordinator.rs` exports crate-private
`RegistrationSync`, `StdRegistrationSync`, `RegistrationEffects`,
`RegisterOutcome`, `RegistrationState`, `SlotState`, `TryLock`, `Snapshot`,
`SnapshotState`, `Reservation`, `register`, `snapshot` and a test reset helper.
Production uses only the std adapter. Loom tests define their own adapter in
`src/cluster/shutdown_hook/loom_tests/harness.rs`, with the scenarios in the
parent `loom_tests/mod.rs`. No dependency or feature changes.

## Revision note

Initial draft created for issue #233 from the user-supplied coding plan.

2026-12-05: Recorded the split Loom model layout, the mutation evidence, the
local and hosted validation, and marked the plan complete after PR #470 reached
green CI and a clean local CodeScene delta.

2026-12-11: Recorded the rebase onto main's dedicated `Loom` workflow and
inventory-driven runner, the exception to the original invocation/timeout
constraint, the 25-model `pr`-profile run, and the current CI/Loom links. The
earlier 22-test and 20-model results are retained as historical evidence.
