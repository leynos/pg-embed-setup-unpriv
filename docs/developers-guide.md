# pgtestkit developer guide

This guide captures contributor-focused notes for maintaining the library. It
complements the user guide and omits consumer-facing usage details.

Consumer integrations should start with `docs/users-guide.md` for
consumer-facing guidance.

## Bootstrap configuration sources

`src/bootstrap/env_api.rs` holds the entry points and `src/bootstrap/source.rs`
holds the one resolver they share. Every bootstrap reads its inputs through an
`ortho_config::EnvSource`:

- The classic entry points (`run`, `bootstrap_for_tests`,
  `bootstrap_for_tests_with`) default the source to `ProcessEnv` and delegate
  to the `*_with_env` variants.
- `run_with_env`, `bootstrap_for_tests_with_env` and
  `bootstrap_for_tests_with_config_and_env` take an injected
  `Arc<E: EnvSource>` (and, for the last, a `TestBootstrapConfig`), so a caller
  can supply the whole environment without touching the process.

`resolve_inputs(ResolveInputs { kind, cfg, source, privileges, env })` in
`src/bootstrap/source.rs` is the shared resolver. It selects ambient or
explicit inputs, and `LaunchPlan::resolve` reads the worker binary, shutdown
timeout and orphan-watcher toggle from the same `env`. Ambient callers pass
`ProcessEnv`; explicit callers pass their own source and skip the ambient-only
reads (`PG_TEST_BACKEND`, `PG_EMBEDDED_WORKER`, `PG_SHUTDOWN_TIMEOUT_SECS`).
Keep the ambient read order: it preserves the error precedence callers already
observe. When adding an input, route it through `env` rather than the process
so an injected source stays closed. `TestBootstrapConfig` lives in
`src/bootstrap/config.rs`; its `Debug` implementation redacts the password.
`prepare_bootstrap` and the rest of the flow are shared by both paths.

The shared singleton records its initialization origin in
`src/test_support/shared_config.rs`. Ambient callers always reuse the cached
result; explicit callers reuse it only when the recorded configuration is
equal, and otherwise receive a conflict error that does not echo configuration
values.

## Test coverage notes

- Unit and behavioural tests assert that `postmaster.pid` disappears after
  `TestCluster` teardown, demonstrating that no orphaned processes remain.
- Behavioural tests driven by `rstest-bdd` exercise both privilege branches to
  guard against regressions in ownership or permission handling.
- Property tests exercise lifecycle invariants that do not depend on a
  particular thread schedule, including repeated cleanup, partial setup
  cleanup, cleanup-mode relationships, and pure bootstrap path preparation.
- Behavioural suites coordinate via a shared lock file on Unix and an atomic
  lock directory on non-Unix platforms, so concurrent test binaries do not
  contend over PostgreSQL setup or cache directories. The non-Unix lock keeps a
  short owner grace window for missing, malformed, or unreadable owner files,
  so a competing process cannot delete a newly created lock while the owner is
  still being recorded.
- Every binary that takes that lock directly, and every binary's embedded
  `serial::tests::*` lock cases, joins the one-slot nextest `serial` group.
  nextest does not count a wait for a group slot against `slow-timeout`, but it
  does count time blocked in `flock` once the test has started.
  `tests/support/serial.rs` reports a completed wait of one second or more on
  stderr, so a timeout separates lock queueing from cluster work. A test that
  nextest terminates while it is still blocked emits no such line: the
  diagnostic covers waits that completed, not waits in progress.
  `tests/scenario_lock_wait.rs` drives that path end to end: it holds the lock,
  a spawned child blocks in the same `acquire_process_lock` call, and the
  parent releases only after the child has waited past the threshold, then
  asserts the captured stderr names the lock file and the completed duration.
  The binary gives the child a private `CARGO_TARGET_DIR`, so it takes no
  `serial` group slot.
- Tests that use the local guard with an isolated root stay out of the group.
  `observability`, `data_dir_recovery` and `test_cluster_async` are the
  examples. They share no lock or directory with the other scenarios, so
  serializing them would add wall time without preventing contention. Their
  embedded `serial::tests::*` cases still join through the test-name term.
  `scripts/tests/test_serial_group_contract.py` derives both sets from the
  sources, so a binary that starts taking the lock cannot be left out.

### Configuration discovery test helpers

`tests/support/ortho_env.rs` holds the shared helpers for the configuration
discovery tests:

- `isolated_environment` builds a `MapEnv` whose working directory and every
  discovery location (`XDG_CONFIG_HOME`, `XDG_CONFIG_DIRS`, `HOME`, `APPDATA`
  and `USERPROFILE`) point at the test's temporary directory.
- `write_config` and `write_pg_toml` write files into that directory through
  `cap_std::fs::Dir`.
- The `empty` fixture creates and checks the temporary directory.

The discovery tests must load configuration through these injected sources,
never through the process environment or the host's configuration directories.
A test that changed `std::env` would race the rest of the test binary and read
host state; the injected route also makes the working-directory and discovery
locations explicit.

`tests/config_discovery_windows.rs` holds the Windows-only selector tests. Its
positive drive-less rooted test creates a `NamedTempFile` on the drive root and
asserts the load. The test fails the CI lane when that file cannot be created,
so a passing Windows job proves the anchoring assertion ran; a non-CI checkout
records the permission limitation by returning early.

`tests/config_source_formats.rs` pins the other half of the empty-source
policy: a supplied file that cannot be used is an error, never the defaults. It
supplies JSON5 both through automatic discovery (the `pg/config.<ext>` variants
beside `pg/config.toml`) and through the required `PG_CONFIG_PATH` selector,
and covers a malformed document and an explicit top-level `null`. Each unusable
document is paired with a valid one at the same location, so a rejection cannot
pass because discovery never reached the file. The `null` case also proves
first that the same isolated environment yields the defaults with no file,
which is what makes "supplied but unusable" distinct from "absent". The
enabled-format cases are gated on this crate's `json5` feature and run in the
`--all-features` lane; the disabled JSON5 cases run in the existing
`--no-default-features` lane.

No feature of this crate reads YAML. `src/removed_yaml.rs` walks the discovery
candidates in the order 0.9.0 used and fails the load where it would have taken
a YAML file; `tests/config_removed_yaml.rs` pins that. Delete both when YAML
returns.

`ortho_config` is declared with `default-features = false` and only
`serde_json` and `toml`, because 0.12.0 needs both to compile. The `json5` and
`toml` Cargo features on this crate forward to the matching `ortho_config`
features; `json5` is in `default`, and `yaml` is an empty name kept from 0.9.0.
Do not enable `ortho_config`'s `json5` or `yaml` features directly in a
dependency or dev-dependency, because Cargo unifies them across the graph and a
dev-dependency would mask the downstream check. Test-only YAML parsing for
documented CI recipes uses the `serde-saphyr` dev-dependency, not
`ortho_config`'s YAML re-export, so parsing those recipes does not enable
`ortho_config`'s `yaml` feature in the test graph.

### Root playbook password guard tests

`tests/root_playbook_password_guard.rs` (gated on `cfg(unix)`) loads the bash
fences from `docs/testing-playbook-root.md` and runs the password handoffs
against stub commands. The document marks every fence with a
`<!-- tested-example: <id> -->` comment. `tests/support/root_playbook.rs`
validates those markers and rejects unmarked, malformed, duplicate, or
unterminated markers. It accepts backtick and tilde fences with runs of three
or more delimiters, trims the language tag, and syntax-checks every shell tag
with the shell it names; the illustrative `rust` fences are not shell-checked.
`tests/support/root_playbook_props.rs` adds proptest coverage that round-trips
supported fences, rejects short or mismatched closing runs, and ties the
identifier judgement to the characters an identifier may contain.

`tests/support/root_playbook_run.rs` installs the stub `cargo` and `psql`
commands, records each invocation's `PG_PASSWORD` and `PGPASSWORD` separately,
and redacts them from failure diagnostics. A setup fence must deliver the
secret through `PG_PASSWORD` and the `psql` fence through `PGPASSWORD`, so a
recipe that exported the other variable fails its test. Traced runs assign
`PS4` inside the child shell, because Bash running as root ignores an inherited
`PS4`; negative controls remove `set +x` from the documented setup and `psql`
handoffs and prove the leak is detected. `tests/support/root_playbook_pty.rs`
(Linux only) drives the silent read through `script(1)` and waits for the
terminal to report both `-echo` and `icanon`, which distinguishes the read from
Readline. It needs `script` and `stty` on the host.

The crate is in the `no_std_fs_operations` exclusion list in `dylint.toml` for
the same reason as the other integration-test crates: its support modules stage
stub files through `std::fs`. The style guide records the privileged-recipe
exception these tests follow: root- and PostgreSQL-dependent recipes and
illustrative fragments need a separate privileged harness, while every fence is
still marked and parsed and the password handoffs run with stubs.

`tests/root_playbook_example_e2e.rs` runs the example against a real cluster in
an isolated sandbox. Nextest does not build examples, so the suite compiles the
Cargo binary target `root_playbook_cluster_bin` from
`examples/root_playbook_cluster.rs`, gated on the same `cluster-unit-tests` and
`diesel-support` features as the test. The test resolves the suite-built
executable through nextest's `NEXTEST_BIN_EXE_root_playbook_cluster_bin` or
Cargo's `CARGO_BIN_EXE_root_playbook_cluster_bin`, never by starting a nested
Cargo build. It authenticates with the supplied password, proves a wrong
password is rejected, checks that the printed details omit the password, stops
the example with Enter, and proves both the data and installation directories
survive. A second run reuses the cluster, authenticates again with the reused
password, and closes stdin to prove the documented error. Both runs redact the
synthetic password before any captured stderr reaches a failure message, and
both check every stream for it.

A developer host without an embedded cluster soft-skips the test. The two
required CI lanes set `PG_EMBED_REQUIRE_LIVE=1`, which turns that skip into a
hard failure, so a passing lane proves the live run and its authentication
executed rather than returning success after a skip. The root lane runs the
same test as root with `PG_EMBEDDED_WORKER` set, exercising the worker path.
The test runs in the cluster timeout tier and takes no scenario lock.

## Fetching dependencies before tests

Cargo resolves dependencies while it holds the package-cache lock in
`$CARGO_HOME`, so a run that starts cold can wait on another repository's build
for many minutes, and a resolution failure would surface halfway through the
suite. The fix is to fetch once, before any test starts:

- `make test` depends on the `fetch` target, which runs
  `cargo fetch --locked`. A failed fetch stops the run.
- Every `ci.yml` job that runs tests, and `coverage-main.yml`, runs
  `cargo fetch --locked` as an unconditional step before its first test or
  coverage step, with no `|| true`.

Prepare a direct or offline run with `cargo fetch --locked` first. The estate
lint rule `nested-cargo-offline-tests` checks both.

## Public-surface fixtures compile with the test suite

`tests/ui.rs` includes each fixture under `tests/ui/pass` as a module and runs
its `verify_surface` from the `ui` integration test binary. The fixtures are
therefore compiled by the same Cargo invocation as the rest of the suite, and
the test itself only exercises already-built code.

This is deliberate. When the fixtures were compiled through a nested `trybuild`
build, the test measured the shared compiler queue rather than the public
surfaces: on a loaded host a cold worktree timed out at 900 s with 160–360
compiler invocations ahead of its build (#383). Including the fixtures as
modules also gives Windows the same checks as every other platform. `make test`
needs no warm-up step, and `.config/nextest.toml` keeps only the cluster tier
above the default per-test budget.

## The supported `fixtures` surface and the hidden `test_support` module

`src/fixtures.rs` is the documented, supported home of the `rstest` fixtures
(`test_cluster`, `shared_test_cluster`, `shared_test_cluster_handle`) and the
shared-cluster helpers (`shared_cluster`, `shared_cluster_handle`,
`shared_cluster_handle_with`, `shared_cluster_handle_in`,
`shared_cluster_handle_with_config_in`) and the environment builders
(`injected_env`, `injected_env_with`). It re-exports each item from
`test_support`, so the two paths name the same type. Add a new supported
fixture here and in `test_support`, and pin it in the compile-time coercion
block in `tests/test_cluster_fixture/unit_tests.rs`, so a dropped re-export
fails the build.

`test_support` stays `#[doc(hidden)]` because it also holds the crate's own
test plumbing — the `install_run_root_operation_hook` machinery,
`CapabilityTempDir`, `hash_directory`, the logging capture helpers,
`worker_binary_for_tests`, and the `Postmaster*` re-exports — which is not a
supported surface. Keep plumbing out of `fixtures`; the rendered documentation
shows only the supported items, and the plumbing has no docs.rs page.

## Feature coverage in CI

The default feature set keeps Diesel optional for consumers, while `make test`
enables `--all-features` so the Diesel helpers are exercised by smoke tests. CI
also runs a Linux matrix for unprivileged and root execution. The root variant
runs the test suite under `sudo` so root-only privilege paths execute, while
the unprivileged variant continues to collect coverage.

The root step sets `CARGO_UNSTABLE_BUILD_DIR_NEW_LAYOUT=false` because nextest
0.9.122 reads build-script metadata from `output`. The pinned nightly writes it
to `run/stdout` by default. Keep this override local to the root step.

The root leg builds both nextest archives and the staged worker as the runner
user, so compilation uses the job's sccache wrapper. Nextest extracts each
archive to a fresh temporary directory and exposes the remapped binary paths
through `NEXTEST_BIN_EXE_<name>` at run time, which the test harness resolves
without falling back to the original build tree. Root runs only
`cargo nextest run --archive-file` for each archive, in the order the Makefile
lists them, with `--workspace-remap "$PWD"` and no build options. The archives
keep the default nextest profile and timeouts. `run_as_root` passes the Cargo
and Rustup paths, download credentials, `PG_EMBED_REQUIRE_LIVE=1`, the absolute
staged `PG_EMBEDDED_WORKER` path, and an empty `RUSTC_WRAPPER` as a guard at
the sudo boundary. Nextest archives do not include doctests, so `make test-doc`
runs as the runner user after both archive runs with `PG_EMBED_REQUIRE_LIVE=1`.

To validate archive parity, list each archive and compare its test count,
identities and ignored and selected tests against the pre-change baseline:

```sh
cargo nextest list --archive-file <archive> --workspace-remap "$PWD" \
  --message-format json
```

Compare the runner-side doctest totals as well, and check that archive
execution invokes no compiler.

macOS and Windows CI legs build the production binaries and run the
unprivileged surface tests. These legs deliberately avoid root privilege-drop
coverage, which is a Linux/Unix allowlisted path. macOS root execution fails
fast through the shared privilege-drop support predicate, while Windows runs
the worker as the unprivileged current user.

Every lane that runs cluster tests needs `pg_worker`, because each lifecycle
runs in it. The Linux unprivileged lane builds the worker with the same
`RUSTFLAGS`, features and rustc as its test step and exports
`PG_EMBEDDED_WORKER` to the staged binary before testing. The macOS and Windows
lanes build all bins and export `PG_EMBEDDED_WORKER` in the unprivileged
surface step (on Windows the path ends in `.exe`), so the suite starts a real
cluster rather than reporting `WorkerBinaryMissing`.

## Coverage publication

Pull requests measure coverage and compare it with the ratchet baseline on the
runner; they never contact CodeScene. `coverage-main.yml` is the only
publisher: it uploads on a push to `main`, serialized by the concurrency group
`${{ github.workflow }}-${{ github.ref }}`, which never cancels a run in
progress.

The token is kept out of every `env` mapping, because the upload action is a
composite whose nested steps inherit its environment. A step with an id, no
`if:` and no `env` runs one command,
`echo "available=${{ secrets.CS_ACCESS_TOKEN != '' }}" >> "$GITHUB_OUTPUT"`.
The upload step runs only when that output is `'true'` and the ref is
`refs/heads/main`, takes the token directly from the secret through its
`access-token` input, and suppresses no failure with `continue-on-error`.

The publisher job runs in the `codescene` environment, whose deployment policy
admits `main` alone. That job is the only one to declare it, and no workflow a
pull request can start declares it in any job, since a declaration there would
let branch code ask for the token. The environment is repository configuration
and is not changed from this repository's files.

Two gaps are known. A merge made by the Dependabot automerge workflow uses the
workflow token, and GitHub starts no workflow for a push made with that token.
So this workflow does not run for those merges, and the baseline waits for the
next push ([shared-actions issue 518][shared-actions-518] tracks a dispatch).
Only one run waits in a concurrency group, and a newer run replaces a pending
one. A dispatch that replaces a pending push publishes its own commit's
coverage to CodeScene when the token is available, but `generate-coverage`
saves the ratchet baseline only on a push, so the baseline stays one commit
behind until the next push.

Those orderings hold for triggered runs, a push or a dispatch. A manual "Re-run
jobs" on an older `main` run is an operator action outside them: it keeps that
run's commit, so it republishes that commit's coverage and ratchet baseline,
and they stand until the next push supersedes them.

[shared-actions-518]: https://github.com/leynos/shared-actions/issues/518

`make test-workflow-contracts` holds the workflows to that shape by running
`cv005-contracts check`, the shared contract library in `leynos/shared-actions`
(`packages/cv005-contracts`), from a full commit named by `CV005_CONTRACTS_REF`
in the Makefile; CI runs it in a "Check the CV-005 contracts" step. A fix to
the rules is therefore a pin bump. The target needs `uv`, which fetches the
Python 3.13 the library runs under. The repository's parameters are in
`.github/cv005.toml`: its `repository` name and one `[[pairing]]` for the
pull-request coverage step, which runs on the unprivileged leg of the
`build-test` matrix alone, so its condition is the pull-request guard plus
`matrix.privilege == 'unprivileged'`. The library's own suite proves each rule
refuses the shape it exists to refuse, so this repository keeps no copy of the
readers or the refusal cases. It reads workflows strictly, refusing a mapping
key declared twice and reading every trigger spelling, and it follows calls to
local reusable workflows, so a workflow that only answers `workflow_call` is
judged as a pull-request lane when one calls it. It also holds the uploader's
retired inputs retired: no `installer-checksum` input and no
`CODESCENE_CLI_SHA256` variable. The generator and uploader actions must share
one commit.

`make test-scripts` holds the rest of the workflow contracts through
`scripts/tests/workflow_reader.py`, which parses workflows as GitHub reads
them: it refuses a mapping key declared twice and reads every trigger spelling
(scalar, sequence, or mapping, under the bare `on` key that YAML 1.1 reads as
`True` or the quoted one). `test_workflow_reader.py` constructs the hazards it
exists for. A new workflow contract should reuse `workflow_reader.py` rather
than parse workflows with `yaml.safe_load`, which keeps the last of two
duplicate keys and says nothing.

## Runner placement

`ci.yml`'s `build-test` runs on `ubicloud-standard-4-ubuntu-2404` and
`coverage-main.yml`'s `coverage-upload`, main's only cache writer, on
`ubicloud-standard-2-ubuntu-2404`. The `-ubuntu-2404` suffix pins the image, so
the PostgreSQL lanes that run the runtime preflight see the same runtime
libraries on every run (issue 436). Ubuntu 26.04 has no package providing
`libxml2.so.2`. The bare `ubuntu:26.04` image also lacked
`libgssapi_krb5.so.2`, which can be installed with `libgssapi-krb5-2`. The
17.11.0 and 18.6.0 archives need both libraries from the host, while 18.6.1 and
19.0.0 bundle them. See the
[Ubuntu 26.04 known gap](users-guide.md#known-gap-ubuntu-2604). `runs-on`
selects the class with the runner-selection expression, shown here for
`standard-2`:

```yaml
runs-on: >-
  ${{ (vars.UBICLOUD_RUNNERS == 'off'
  || github.event.pull_request.head.repo.fork
  || github.event.pull_request.user.login == 'dependabot[bot]')
  && 'ubuntu-24.04' || 'ubicloud-standard-2-ubuntu-2404' }}
```

`ci.yml`'s `non-rust-gates` job (`Non-Rust gates`) runs on `ubuntu-24.04` with
no Rust cache. It holds the gates that read the repository and never compile
Rust: Markdown lint, spelling, the script and CodeScene contract tests,
`make yamllint actionlint` and `make nixie`. `build-test` keeps the gates that
need the Rust toolchain, and runs `make lint-clippy lint-whitaker` rather than
`make lint`. `scripts/tests/test_lint_gate_union_contract.py` fails when a
prerequisite of `lint` is run by neither job, so name a new non-Rust goal in
`non-rust-gates`.

`ci.yml`'s `msrv` job ("Build at the declared rust-version") runs on
`ubuntu-24.04`: it is not a required check, nothing waits on it, and no
Ubicloud job restores a cache it writes, so it left Ubicloud when the
`UBICLOUD_RUNNERS` toggle arrived.

`build-test` is `standard-4` on a measured shortfall: its unprivileged leg ran
out of disk on `standard-2` (`No space left on device`, run 36565376334). A
pull request from a fork cannot obtain an Ubicloud runner, so it falls back to
the pinned `ubuntu-24.04`. So does a pull request Dependabot opened: hosted
minutes cost nothing on a public repository, and Dependabot opens many pull
requests. The expression tests the pull request's author, not `github.actor`,
because the actor is whoever triggered the run, so a person pushing to a
Dependabot branch would flip the runner. A push and a dispatch have no pull
request, so both values are empty strings (falsy) and the expression selects
Ubicloud; a Dependabot pull request therefore builds cold on the hosted pool.

The writer sits on Ubicloud because Ubicloud's cache proxy is scoped by ref. A
pull request's Ubicloud lane reads a warm main scope only when a main job on
Ubicloud writes it, so a lane can move to Ubicloud only after its main writer
has.

Both `build-test` legs record their processor, memory and disk use: the
shared-actions `ci-telemetry-start` step follows the checkout, and
`ci-telemetry-finish` runs last, under `if: always()`, printing one
`DF12_CI_TELEMETRY` line in the job log. The record informs runner sizing and
never fails the job.

An Ubicloud runner is a self-hosted just-in-time runner, so GitHub's six-hour
cap for hosted jobs does not bound it and a hung job would hold a billable
runner. Every job whose `runs-on` can select Ubicloud therefore states its own
`timeout-minutes`. Both keep their 66 minutes, which the timeout ordering
contract holds above the 1,800 s cargo watchdog, so neither can be set to twice
a warm run. A fork's pull request restores a hosted cache that main no longer
refreshes; fork pull requests are rare here, and a second hosted writer would
pay double on every main push.

`binstall-packaging` runs every row on a GitHub-hosted runner. Its `runs-on`
reads `${{ matrix.runner }}`, and the Linux row's `runner` is the pinned
`ubuntu-24.04`, as it is for the hosted fork arm; the macOS and Windows rows
are unchanged, and the required check names (which carry the target, not the
runner) are too. The job's one ceiling covers its slowest row: 15 minutes,
twice the 5.5 the Windows row took (run 36721523547), rounded up to 5.

`scripts/tests/test_runner_placement.py` holds this to the files. It evaluates
the expression for a push or dispatch, a same-repository pull request, a fork
and a Dependabot pull request, rejects a literal label, inverted arms, another
label, another condition, a missing Dependabot arm and an actor test. It no
longer asserts an inventory of the Ubicloud jobs: that test was deleted under
the waiver on tests that pin runner placement when the `UBICLOUD_RUNNERS`
toggle arrived.

`UBICLOUD_RUNNERS` is a repository Actions variable. Unset or `on` changes
nothing; `off` sends `build-test` and `coverage-upload`, the two jobs still on
Ubicloud, to the hosted pool (`ubuntu-24.04`, not `ubuntu-latest`: an earlier
`ubuntu-latest` trial failed a process-table-sensitive coverage test). The
toggle term sits inside the existing guard, next to the fork and Dependabot
terms, so those pull requests go hosted whatever the variable says. `msrv` and
`binstall-packaging` are not required and feed no Ubicloud cache, so they run
hosted outright.

`release-package.yml`, which `release-dry-run.yml` calls for every pull request
and `release.yml` for a tag, runs on the hosted `ubuntu-24.04` pool whatever
the origin. A release reads no Ubicloud cache, and the rehearsal runs where the
release does.

## The sccache wrapper in CI

The pinned `setup-rust` action (`a84a9e93`) starts an sccache server and exports
`RUSTC_WRAPPER` (and `SCCACHE_CONF`) for the whole job. The following CI steps
handle the wrapper:

- **Root lane** (`Build and run nextest archives (root)`): runner-user builds
  of `pg_worker` and both nextest archives keep the inherited sccache wrapper
  active. `run_as_root` passes `RUSTC_WRAPPER=` as a guard through
  `sudo -E env`, and root runs only
  `cargo nextest run --archive-file <archive> --workspace-remap "$PWD"` for the
  two archives. Root never compiles, so it cannot talk to a server owned by the
  runner user that cannot write into root's target directory. Nextest archives
  omit doctests, so `make test-doc` runs as the runner user after both archive
  runs.
- **Unprivileged test step** (`Test with all features (unprivileged)`): runs
  plain rustc. It first cleared the wrapper because its UI cases used nested
  trybuild builds that exceeded their slow timeout under sccache; those
  fixtures now compile with the test binary, and the wrapper stays empty so the
  build matches the staging step's plain-rustc tree. On pull requests this step
  does not run: the coverage step below runs the same tests.
- **Windows test and packaging jobs** use plain rustc because sccache's expanded
  command exceeds the Windows process command-line limit.

`scripts/tests/test_rustc_wrapper_contract.py` and
`scripts/tests/test_root_archive_execution.py` check the unprivileged step and
the root step's permitted command sequence, including the runner wrapper,
sudo-status distinction, live-test settings, staged executable accessibility,
archive pairing, trailing doctests and cleanup trap. Local builds retain the
configured compiler admission wrapper.

## Test worker staging

The `test_support::worker_binary_for_tests` helper resolves the worker once per
process, preferring `PG_EMBEDDED_WORKER`, then nextest's runtime
`NEXTEST_BIN_EXE_pg_worker`, then Cargo's runtime `CARGO_BIN_EXE_pg_worker`,
then local discovery. The result, including no worker found, is cached for that
process. On Unix, the selected executable is copied into a profile- and
source-path-specific directory under the system temporary directory so
privilege-dropped test processes can run it. If staging fails, the helper
retains the original path; it does not report the staging error. Publishing the
optional `target/{profile}/pg_worker_staged.path` cleanup pointer is
best-effort, and pointer-write errors are ignored.

Test helper binaries share `test_support::resolve_test_binary` (used for
`pgtestkit`, `pg_worker` and `pg_worker_hang`). Under nextest it resolves
`NEXTEST_BIN_EXE_<name>` at run time and treats a missing or invalid value as a
failure or absent optional binary, never falling back to the build tree.
Ordinary Cargo tests prefer runtime `CARGO_BIN_EXE_<name>`, then the supplied
compile-time path. Optional binaries remain absent when their feature was not
compiled, and missing expected archive binaries fail validation.

The staged executable is replaced by copying to a temporary sibling, setting
mode `0o755`, then atomically renaming it into place. This lets another test
process continue using the previous inode during replacement. Restaging uses a
metadata heuristic: it occurs when the source modification time is newer, the
file sizes differ, or the staged mode is not `0o755`. It does not compare file
contents, so same-size changes with an unchanged or older source timestamp may
not be detected. The pointer file is also written to a temporary sibling and
renamed into place. This staging and discovery contract belongs to test
support; it does not describe production worker installation or updates.

The source precedence, per-process cache, fallback, metadata checks, and atomic
executable and pointer publication are covered by
`src/test_support/worker_env_tests.rs` and
`src/test_support/worker_env_additional_tests.rs`. The shared runtime binary
resolver is covered by `src/test_support/binaries_tests.rs`.

## Lint and formatting toolchain

The repository pins a dated nightly in `rust-toolchain.toml` because the
imported `rustfmt.toml` template uses unstable rustfmt options. Use the
Makefile targets rather than invoking Cargo directly so local checks and CI
exercise the same nightly formatter and Clippy policy:

```sh
make check-fmt
```

Run the complete lint gate before committing changes:

```sh
make lint
```

`make lint` runs four tiers in order, each gating the next:

1. `interrogate --fail-under 100 .` — Python docstring coverage at 100%.
2. `cargo doc --workspace --no-deps` with `RUSTDOCFLAGS` set to deny warnings.
3. `cargo clippy --all-targets --all-features -- -D warnings`.
4. `$(WHITAKER) --all -- --all-targets --all-features`, the Whitaker Dylint
   suite, with `DYLINT_RUSTFLAGS="-D warnings"` denying lint warnings (the
   driver's own `RUSTFLAGS` are cleared first). The route uses `--all` because
   installer 0.2.12 or later prunes staged libraries by file name, removing
   everything the installation did not request and leaving only the aggregate
   suite. An older installer leaves standalone lint libraries beside the suite,
   and rustc then refuses the duplicate lint registration before any consumer
   source compiles; keep the installer pin at 0.2.12 or later. Key lints include
   `module_max_lines` (a 400-line cap per module) and
   `no_expect_outside_tests` (bans `.expect()`/`.unwrap()` outside test-only
   code). Cognitive complexity is not gated by Clippy, because Clippy's
   `cognitive_complexity` scores code after macro expansion and counts
   branching a macro generated. Whitaker's experimental
   `macro_aware_cognitive_complexity` gates it at `max_complexity = 9`,
   CodeScene's ceiling; `dylint.toml` opts in through the `experimental` key in
   its `[whitaker]` table. An older local `whitaker_suite` may not include this
   lint, in which case `make lint` passes without checking complexity: rerun
   `whitaker-installer` when upgrading from an older suite. Fix a finding by
   extracting named helpers, never by raising the threshold.

Attribute macros are gone by the time a Dylint lint sees HIR, so
`no_expect_outside_tests` cannot recognize a `#[serial]`-wrapped `#[test]`
function, nor any plain helper called from one, even inside a `#[cfg(test)]`
module. Configuring `additional_test_attributes` does not help, because
`#[serial]` consumes the attribute it would match. Make such a test fallible
and propagate with `?` instead of reaching for `.expect()`; where a fallible
call is only being asserted on, run it as its own statement and assert on the
result, never inside `assert!`. The `resume_unwind` helper in
`src/cluster/shutdown_hook/tests.rs` shows the shape: a worker thread returns a
typed error, and the joining test re-raises a genuine panic while surfacing an
orderly failure.

CI installs the pinned `interrogate==1.7.0` uv tool before running
`make lint-clippy`. Keep the Makefile and workflow versions aligned when
updating the docstring-coverage policy.

The Whitaker suite itself is installed by the shared `install-whitaker` action,
pinned to a commit SHA, which resolves a checksum-verified release archive for
the installer version named by `WHITAKER_INSTALLER_VERSION`, currently
`0.2.12`. That release prunes staged libraries by file name, which is what makes
`--all` safe in `lint-whitaker`: everything the installation did not request
is removed. Do not lower the pin. It also builds the Dylint driver from a
verified Clippy snapshot (earlier versions clone Clippy's deleted `master`
branch and fail on a cold build). The action is pinned to a full commit SHA of
shared-actions, which the Dependabot shared-actions group bumps.

Which revisions satisfy the concordat QG-002 rule is the rule's decision: its
`compliant_install_whitaker_refs` list is derived from reviewed roots, not
handwritten. `tests/whitaker_install_pin.rs` therefore checks the shape of the
workflow's pin (a full lowercase SHA on the shared action, one `uses` entry)
rather than a value or a copy of the rule's list. A value assertion passes for
exactly one upstream commit and turns red on the next approved bump, and a
copied list has to be refreshed by hand each time. Parameterized negative cases
prove a truncated SHA, a branch name and an uppercase SHA are all refused.

The previous inline step fell back to
`cargo install --locked whitaker-installer`, building the tool from source in
CI and verifying nothing; the suite still refuses every Cargo route to the
installer. Note that the installer still resolves the lint suite from the tip
of the Whitaker repository, so the lints themselves are not yet pinned; a suite
change can turn this gate red without any commit here. That is what happened
between 2026-08-19 and 2026-09-04, when the same installer version and
toolchain built suite commit `b4d3101` instead of `2bc0c3f` and the gate failed
on every branch. Two issues track closing the gap:
[whitaker#402][whitaker-suite-pin] asks the installer for a ref or
suite-version input, and [shared-actions#454][shared-actions-suite-pin] asks
`install-whitaker` to expose and pass it through.

[whitaker-suite-pin]: https://github.com/leynos/whitaker/issues/402
[shared-actions-suite-pin]: https://github.com/leynos/shared-actions/issues/454

### Markdown lint toolchain

`make markdownlint` lints the Markdown with `markdownlint-cli2` after enforcing
en-GB-oxendict spelling. File selection, rule configuration and ignores live
only in `.markdownlint-cli2.jsonc`. The CI action step and the Makefile pass no
positional globs, because the CLI appends configuration globs to command-line
globs, so a caller glob would widen the set rather than replace it.

The local CLI runs through `npx` and is pinned by `MARKDOWNLINT_CLI2_VERSION`
in the `Makefile` (currently `0.23.2`), which must equal the version bundled by
the pinned `DavidAnson/markdownlint-cli2-action` commit in `ci.yml`. Node.js 22
or later is required. Override `MDLINT` only to run the same pinned version
through a different runner. `scripts/tests/test_markdown_gate_contract.py`
checks the pairing, the glob-free invocations, the shared selection and
membership of `make all`.

When the action commit changes, update its entry in `APPROVED_PAIRINGS` in
`scripts/tests/markdown_gate.py` and `MARKDOWNLINT_CLI2_VERSION` in the
`Makefile` together; the contract test fails until both agree.

### Markdown gate helpers

The gate's checks are split into two pure judgement modules and one behavioural
test, so each judgement can be driven against a mutated fixture before it is
applied to the real files.

`scripts/tests/markdown_gate.py` judges the workflow and the configuration.
Every function takes text or a parsed `Workflow` and returns a list of fault
messages: an empty list means the input satisfies the contract, and each
message names the offending value.

- `config_faults(text)` takes the JSONC configuration document. It reports
  malformed JSONC, a top level that is not a JSON object, a `globs` value that
  is not a non-empty array, a selection that omits `**/*.md`, a negation that
  cancels the Markdown selection, and an `ignores` entry that removes every
  Markdown file. It never raises a parser exception.
- `glob_faults(workflow)` takes the parsed workflow and reports any `globs`
  input passed to the action step; the step must pass none.
- `pairing_faults(revision, version)` takes an action commit SHA and a CLI
  version and reports a revision absent from `APPROVED_PAIRINGS` or a version
  that disagrees with its approved entry.
- `pairing_faults_for(workflow, makefile)` applies that pairing to every
  action step, using the version `makefile_version(makefile)` reads from
  `MARKDOWNLINT_CLI2_VERSION`.
- `makefile_version(makefile)` returns the pinned version, or an empty
  string when the assignment is absent.

`scripts/tests/makefile_gate.py` judges the Makefile. Its functions take the
Makefile text and a target name and return fault messages in the same way.

- `prerequisites(makefile, target)` returns the names on the target's
  declaration line; `prerequisite_faults(makefile, target, wanted)` reports
  each wanted name that is missing.
- `recipe_lines(makefile, target)` returns the target's recipe with leading
  tabs removed.
- `mdlint_faults(makefile, target)` reports a recipe that does not invoke
  `$(MDLINT)`, mentions it without running it, ignores its failure with Make's
  `-` prefix, or passes any argument other than `--fix`. `fmt` must pass
  `--fix`; every other target must pass nothing.
- `mdlint_runner_faults(makefile)` requires the default `MDLINT` to be
  exactly `npx --yes markdownlint-cli2@$(MARKDOWNLINT_CLI2_VERSION)`, so a
  no-op that merely mentions the pinned version is reported.

`scripts/tests/test_markdown_gate_e2e.py` runs the gate itself in a temporary
tree holding a copy of the repository configuration. It checks that clean
documents pass, a document under an ignored directory is never linted, and an
invalid document fails and names itself. It also runs `make markdownlint` with
the repository's own `MDLINT` definition, declared prerequisites and recipe,
and the bare pinned CLI that the CI action runs, then compares the set of
flagged files. Every selectable document in that tree carries a violation, so
the flagged set is the selected set and a path cannot drop a document or lint
an ignored one without changing it. The spelling prerequisite is declared but
stubbed, because its gate needs the repository's git history and network
toolchain. The tests need Node.js, `make` and a reachable package registry;
they skip on a development host but fail in CI when either tool is unavailable.

## Spelling policy

Run `make spelling` to enforce en-GB-oxendict spelling. The target invokes the
pinned shared `typos-config-builder` gate, which regenerates `typos.toml`,
scans the tracked Markdown with the pinned Typos release, and enforces the
shared phrase corrections that Typos cannot express.

`TYPOS_CONFIG_BUILDER_VERSION` in the `Makefile` pins the
`typos-config-builder` release the gate runs (currently `v0.1.3`). Raise it
together with the regenerated `typos.toml`, never on its own.

The tracked `typos.toml` is regenerated on every run from the live shared
dictionary and the narrow repository policy in `typos.local.toml`; never edit
the generated file by hand. The gate refreshes the untracked shared-dictionary
cache only when its authority is newer, and a valid cache remains usable when
the network is unavailable. Because the dictionary is live, `typos.toml` must
never be drift checked in continuous integration.

Repository exceptions belong in `typos.local.toml` as narrow exact or full-line
patterns. Preserve upstream APIs, command-line options, formal terminology and
fixtures without adding broad accepted words that could hide ordinary prose
mistakes.

`make nixie` validates the repository's Mermaid diagrams. CI installs Nixie
1.1.0 and Merman CLI 0.7.0 through the shared `install-nixie` action, which
downloads a prebuilt Merman binary and fails rather than compiling it, so no
extra Rust toolchain is installed for it. Local Make does not provision Nixie
or Merman, so `make all` omits `nixie`; run it by hand after changing a Mermaid
diagram.

## Tested documentation examples

Every fenced example in `README.md`, `docs/users-guide.md` and the v0.9.0 and
v0.9.1 migration guides is a contract. The approach follows `leynos/netsuke`:
each fence is preceded by a marker comment carrying a stable identifier, and
the tests read the published text, not a copied fixture.

```markdown
<!-- tested-example: guide-first-test -->
```

`tests/documentation_examples/mod.rs` is the shared loader. It fails on an
unmarked fence, an unterminated fence, a fence with no language, an empty
identifier, a malformed marker, or a duplicate identifier. Inside a numbered
step the loader removes the fence indentation from the example body. A closing
fence can be indented by up to three spaces relative to the list item’s content
column, or to the left margin outside a list. The test-only dependency
`pulldown-cmark` handles CommonMark containers, including unindented paragraph
continuations. The loader requires an explicit closing delimiter even where
CommonMark would implicitly close a block.

Table: How each kind of example is tested.

| Language     | Contract                                                                                        | Run by           |
| ------------ | ----------------------------------------------------------------------------------------------- | ---------------- |
| `rust`       | Compiled as a doctest through `documentation_doctests` in `src/lib.rs`; pure examples also run. | `make test-doc`  |
| `toml`       | Dependencies, versions and features match `Cargo.toml`; the worker configuration is checked.    | `make test`      |
| `sh`, `bash` | Compared with the expected command, or exercised by a named test; `PG_*` names must be read.    | `make test`      |
| `yaml`       | The cache recipe runs the real setup binary with matching settings; the worker step is checked. | `make test`      |
| `text`       | Reproduced by running the setup binary (`tests/documentation_migration_errors.rs`).             | `make test`      |
| `gherkin`    | Must match the feature file used by the guide’s scenario macro.                                 | `make test`      |
| `mermaid`    | Must carry `accTitle` and `accDescr`; rendered by `make nixie`.                                 | `make nixie`, CI |

`tests/documentation_examples_contracts.rs` holds the table above to account:
an example in a language with no contract fails the suite. Both first-test
snippets must declare the package and `rstest`. The password guard test loads
both shell fences by identifier. The recipe checks validate literal exports and
parse the two CI steps with the `serde-saphyr` dev-dependency, so the YAML
parser is test tooling rather than an `ortho_config` feature. Each step must
supply the same cache and version settings.

The worker examples have their own checks. `guide-worker-export` and
`guide-worker-sudo` are compared with the expected commands.
`guide-worker-cargo-config` and `guide-worker-ci-step` must give
`PG_EMBEDDED_WORKER` as an absolute path whose file name is `pg_worker`. The CI
example must be a single step that runs `cargo nextest run` and sets the
variable in its `env`.

When adding an example, follow these rules.

- Give it a marker with a new identifier, prefixed `readme-`, `guide-` or
  `migration-`.
- Write Rust examples as complete programs or items that a reader can paste.
  Use `rust,no_run` when the example starts a cluster, and
  `rust,test_harness,no_run` when it declares a test (`#[rstest]`,
  `#[tokio::test]`, `#[scenario]`). Without `test_harness`, the compiler drops
  the test function before checking its body. The contract parses Rust items
  with `syn` to recognize test attributes, including configured ones. Use only
  the three fence forms `rust`, `rust,no_run` and `rust,test_harness,no_run`.
  The contract rejects other forms so that rustdoc cannot silently skip an
  example. Keep the examples unconditional. The contract rejects `cfg` and
  `cfg_attr` because they can hide an item or change whether it needs a test
  harness.
- The doctest module is gated on the `async-api` and `diesel-support`
  features, because the guide documents both. `make test-doc` enables every
  feature; a plain `cargo test --doc` skips these documents.
- For a shell example that is not a fixed command, add a test that runs the
  published text and name it in `SHELL_EXAMPLES_TESTED_ELSEWHERE`.

When a release adds a migration guide, add it to `DOCUMENTS` in the loader and
to `documentation_doctests`; the contract test fails until both name the same
documents.

## Vendored OrthoConfig documentation

`docs/ortho-config-users-guide.md` and
`docs/ortho-config-v0-12-0-migration-guide.md` are byte-for-byte imports of the
OrthoConfig v0.12.0 release documentation. Do not edit either file. The
provenance record at `docs/ortho-config-v0-12-0-provenance.md` holds the tag
object, peeled commit, source and destination paths, SHA-256 values, and the
relative-link map.

`.gitattributes` marks both paths `-text`, so a checkout never converts their
line endings, and `tests/ortho_config_docs.rs` fails when either digest changes.
`docs/ortho-config-docs.md` is the navigation index beside the guides, and
`docs/v0-12-0-migration-guide.md` is a local alias that keeps the imported user
guide's upstream-relative migration link resolvable. To update the vendored
documentation, import both files from a new immutable tag commit, update the
provenance record and the integrity test, and retain the previous copies as
historical records.

## Release process

Pushing a tag that starts with `v` triggers `.github/workflows/release.yml`,
and nothing else does: the workflow has no `workflow_dispatch` and no
`workflow_call`. One run publishes the crate to crates.io through Trusted
Publishing and publishes a GitHub release that carries the binary archives.
Before a release, compare the public API with the previous one, using
`cargo public-api` over rustdoc JSON, as
[Finding removed public items](releasing.md#finding-removed-public-items)
describes.

[The releasing guide](releasing.md) gives the procedure and the settings an
owner must make, and
[ADR 007](adrs/adr-0007-publish-through-trusted-publishing.md) records the
decision.

The jobs run in this order, so that every step that can be undone comes before
the upload to crates.io, which cannot:

1. `prepare` validates the tag and derives the version and the pre-release
   flag.
2. `package` calls `release-package.yml`, which packages the crate, records the
   archive's digest and commit as the release candidate, surveys crates.io, and
   rehearses the publication with lading.
3. `require-main` requires the tagged commit to be on `main`.
4. `create-release` creates a draft GitHub release.
5. `build-assets` builds native archives for Linux `x86_64`/`aarch64`, macOS
   Apple Silicon/Intel, and Windows x86-64, then uploads
   `pgtestkit-{target}-v{version}.tgz` assets containing both `pgtestkit` and
   `pg_worker`. Each archive is published alongside a `sha256sum`-compatible
   `.tgz.sha256` sidecar, so consumers can pin and verify a download without a
   second network round trip.
6. `audit-draft-assets` verifies every sidecar and installs from the draft's
   archives with `cargo binstall`.
7. `publish-crates-io` reproduces the candidate, exchanges the run's GitHub
   identity for a short-lived crates.io token, and publishes with lading. It is
   the only job with `id-token: write`, and it runs in the `crates-io`
   environment, whose reviewer approves each upload.
8. `verify-crates-io` compares what crates.io serves with the candidate and
   builds a consumer from crates.io on the minimum Rust version.
9. `publish-release` attaches the crate archive and its sidecar to the draft
   and makes the release public.
10. `verify-published-assets` resolves the public archive URLs with
    `cargo binstall`.

Tags must look like `vMAJOR.MINOR.PATCH`, optionally followed by a semver
suffix such as `-beta1`. A prerelease tag creates and publishes the GitHub
release with `--prerelease`, so it never becomes "Latest"; a stable tag
publishes with `--latest`.

An interrupted release is completed by re-running the failed jobs of the same
run. `create-release` reuses an existing draft, lading skips a version whose
published bytes match the candidate, and `scripts/release/github-release.sh`
leaves a public release alone. `publish-crates-io` is skipped when the survey
finds the version already published with the candidate's bytes, so
`verify-crates-io`, `publish-release` and `verify-published-assets` each state
their own `!cancelled()` condition: GitHub would otherwise skip every job that
follows a skipped one.

The workflow sets `permissions: {}` and each job states what it needs. It reads
the run's own token as `github.token` and names no stored secret. Every
checkout takes `github.sha`, the commit the tag named when the run started,
rather than the tag, so a tag moved during a run cannot split one release
across two trees. The workflow and the scripts it runs therefore always come
from the tagged commit.

The `create-release` job deliberately runs without a checkout: it only calls
the GitHub API. It therefore sets `GH_REPO: ${{ github.repository }}`, because
`gh` otherwise infers the repository from a git remote and fails with
`not a git repository`. For the same reason it checks tag existence through
`gh api repos/<owner>/<repo>/git/ref/tags/<tag>` rather than
`gh release create --verify-tag`, which needs a local clone.
`audit-draft-assets` requests `contents: write` even though it only reads,
because draft releases are invisible to read-scoped tokens.

`build-assets` uploads archives and sidecars by glob, so it guarantees a
`.sha256` sidecar for each archive before uploading. A packaging script that
stopped writing sidecars would otherwise publish archives nobody can verify.

The release workflow invokes `scripts/release_archive.py` through `uv run`, so
Python 3.13 and the script dependencies are provisioned explicitly on every
runner. The script builds the selected production binaries, applies the Windows
`.exe` suffix when staging the archive, rejects path-like `target` and
`--binary` values before joining filesystem paths, and writes the shared
`cargo-binstall` `.tgz` layout plus its checksum sidecar. `Cargo.toml` exposes
matching `[package.metadata.binstall]` entries so `cargo binstall pgtestkit`
can install those published assets on the supported host triples.

Pull-request CI also performs a local `cargo-binstall` install-and-run check on
Linux, macOS, and Windows using cargo-binstall 1.19.1, verifying the generated
sidecar on each runner. The release workflow audits published asset URLs with
the same pinned cargo-binstall bootstrap before the draft release is published,
and verifies every downloaded sidecar first.

Both Windows matrix jobs in the pull-request workflow (`cross-platform-tests`
and `binstall-packaging`) install `unzip` through Chocolatey before the pinned
`Setup Rust` action runs, because that action needs `unzip` to install
cargo-binstall. The step is skipped on non-Windows runners.

Every pull request also runs `release-dry-run.yml`, which calls
`release-package.yml` with no tag. A manual dispatch runs that same read-only
job to
[compare the landing archive](releasing.md#compare-the-upload-with-the-workflow-archive)
before publication. The packaging steps of a release are therefore exercised
on every change, by a workflow that holds only `contents: read`. Publication is
deliberately not in the reusable workflow: crates.io identifies a trusted
publisher by the file that declares the job, and anything a reusable workflow
does, any caller can reach.

### Release targets

The release targets need [uv](https://docs.astral.sh/uv/), which supplies
Python 3.14 for lading and for the release scripts.
`tools/lading/pyproject.toml` pins the lading commit that provides
`publish --expect-digests` until the next beta ships. `tools/lading/uv.lock`
records that commit and hashes its registry dependencies. The Makefile runs
lading with `--locked`, which refuses a lock that no longer matches the pin.

- `make package-crates` runs `cargo package --locked`, which packages the root
  package and builds it from the package alone.
- `make publish-check` runs `lading publish` as a dry run. It runs lading's
  pre-flight first, a workspace check and the unit tests, unless
  `LADING_SKIP_PREFLIGHT` is set.
- `make install-lading` runs `uv sync --locked` for `tools/lading`, which
  installs the locked tool without running it. The release workflow runs it
  before exchanging its identity for a token, so nothing is downloaded while
  the token exists. A developer has no reason to run it: `make publish-check`
  installs the tool itself.
- `make publish-crates` runs the installed lading in live mode, rejects dirty
  worktrees, skips lading's pre-flight, and requires `EXPECTED_DIGESTS` for
  `--expect-digests`. `release.yml` calls it after the token exchange. The
  target uploads to crates.io and is reserved for the release workflow.
- `make test-release-scripts` runs the tests and doctests of `scripts/release`
  on Python 3.14. It is part of `make all`, and CI runs it in the "Release
  script tests" step.

`publish-check` and `publish-crates` reach lading differently. `LADING`, which
`publish-check` uses, is `uv run --locked`, so it installs the locked tool when
it is missing. `LADING_INSTALLED`, which `publish-crates` uses, is
`uv run --no-sync`, so it runs only what `install-lading` installed, and fails
rather than downloading anything.

`package-crates`, `publish-check` and `publish-crates` assign `RUSTFLAGS` as the
`release` recipe does: the caller's own flags and nothing else. The assignment
displaces the `rustflags` in `.cargo/config.toml`, which name a linker that a
release runner does not install; the archive bytes do not depend on it.
[The build standard](#the-build-standard) holds `package-crates` to that form,
and `scripts/tests/test_lading_config_contract.py` holds all three.

### Release verification scripts

`scripts/release` holds the modules that record a release candidate, observe
crates.io, and check what a release published. They were imported from
`leynos/wireframe`, which had imported the registry modules from
`leynos/netsuke`; [the scripts' README](../scripts/release/README.md) records
both source commits and what differs here. lading handles registry
authentication and upload, so no module takes a credential.

`release_workspace_cli` is the entry point the workflows call. Its `record`
command describes the archive `cargo package` wrote and binds it to a commit
and tag; `check` requires a repackaged archive to match that record; `survey`
asks crates.io about the version and writes `publish` or `skip` for the
workflow, as `plan_publication` or `plan_rehearsal` decides; `digests` writes
the record's digest for lading; `check-rehearsal` requires lading's summary to
report the archive as verified; and `verify` downloads the published archive
and compares its digest.

Each module owns one boundary, and only the transport modules touch the network:

- `workspace_candidate` reads the crate's name from `publish.order` in
  `lading.toml` and the version from `Cargo.toml`, and refuses an archive that
  records another commit or was packaged from uncommitted changes.
- `release_workspace_registry` reads crates.io through the shared transport.
  `Registry` carries the allowlisted opener and retry delay; `observe_state` and
  `observe_download` return typed observations; and `survey` collects every
  crate's state for the policy.
- `release_workspace_policy` turns those observations into a decision.
  `plan_publication` and `plan_rehearsal` return `publish` or `skip`, and
  `verify_published` checks each candidate archive against its expected digest.
- `rehearsal_report` checks lading's archive summary against the release
  candidate. The crate must be verified or already published and identical. The
  checker rejects missing, repeated or unexpected outcomes.
- `crates_io_registry_http` builds requests and refuses any URL that is not
  HTTPS on `crates.io` or `static.crates.io`, or that carries userinfo, an
  explicit port, or a fragment. Its opener rechecks every redirect target
  against the same allowlist, so a redirect cannot leave the registry.
- `crates_io_transport_http` reads responses and polls for an archive within a
  `DownloadPollPolicy`: a fixed number of attempts, a delay between them, and a
  per-request timeout. It retries absence (403 or 404), server errors, and
  transport failures, and stops at once on a rejected redirect.
- `crates_io_transport_cli` and `crates_io_transport_records` are a
  command-line front end that records one probe or download for an offline
  check. The workflows here do not call it; it is kept so the import stays
  whole.
- `release_registry_response` turns a registry response into a typed
  observation, and `release_crates_io_adapter` does the same for a download. An
  empty body or the XML refusal body under status 200 means the archive is
  absent.
- `release_reconcile_crates` decides, from an observation alone, what the
  registry holds for the intended version.
- `verify_crates_io_bytes` decides whether a downloaded archive is the one the
  release meant to publish.
- `release_digest` and `release_digest_files` hash files and compare digests in
  constant time.

`classify_registry_state` reads the observation against the intended version
and digest, and `plan_crates_action` maps the result to an action, as the table
below shows. A yank outranks a matching digest, and the version counts as
identical only when every record for it carries the intended digest.

| State           | Meaning                                         | Action    |
| --------------- | ----------------------------------------------- | --------- |
| `ABSENT`        | The registry has no such version                | `publish` |
| `IDENTICAL`     | Every record for the version has the same bytes | `skip`    |
| `CONFLICT`      | The version exists with different bytes         | `fail`    |
| `YANKED`        | The version exists and was yanked               | `fail`    |
| `INDETERMINATE` | The response settles nothing                    | `fail`    |

*Table: registry states and the actions `plan_crates_action` returns.*

A tagged run follows that table. A rehearsal, which has no tag, treats a known
conflict or yank as `skip` instead: a pull request usually carries the last
published version with newer content, so there is no release to rehearse.

The byte-verification gate is `verify_observation`. It returns the observed
digest only when the archive was present and its digest equals the trusted one.
Otherwise it raises: `ArchiveAbsentError` for an absent archive,
`ArchiveMismatchError` for different bytes, and `UnverifiableObservationError`
when the download established neither. A release that cannot prove what
crates.io serves therefore fails rather than passes.

### Release contracts

Run `make test-scripts` to exercise the Python release tooling. It covers the
archive packager and the workflow contract tests:

- `test_release_workflow_contract.py` asserts that every `gh`-invoking job has
  a checkout or `GH_REPO`, that the jobs that touch the draft release request
  `contents: write`, and that the staged archive name and members render the
  `[package.metadata.binstall]` templates exactly.
- `test_release_publishing_contract.py` pins the one trigger, the denied
  default permissions, the one job that may use OIDC, the action pins, the job
  order around the upload, and the commands the publishing steps reach.
- `test_release_steps.py` runs steps rather than reading them: the ancestry
  check against a real repository, `consumer-smoke.sh` against stand-in
  `rustup` and `cargo`, and the rehearsal's report check against a stand-in
  `make`. `test_github_release_script.py` runs `github-release.sh` against a
  stand-in `gh`.
- `test_lading_config_contract.py` holds `lading.toml` to the package the
  manifest declares, and the lading pin to one hash-locked commit.
- `test_release_scripts_lane_contract.py` keeps `make test-release-scripts` in
  `make all`.

These contracts read the workflows through `release_workflows.py`, which uses
the strict `workflow_reader.py` loader.

The first `make test-scripts` command runs under pytest-xdist: `-n auto`, with
`pytest-xdist` pinned by `PYTEST_XDIST_VERSION` in the Makefile (3.8.0). The
tests are independent, so any distribution works. A test that runs steps
against a stand-in repository, `rustup`, `cargo`, `make` or `gh` must build it
under pytest's `tmp_path`, never at a fixed path, because workers run tests at
the same time. The second command, the doctest run, stays serial on purpose: it
imports a few modules and takes seconds, so worker start-up would cost more
than it saves.

The same target holds the nextest timeout contracts. They share
`scripts/tests/nextest_filters.py`, a reader that accepts only a flat
disjunction of `binary(=name)` terms and, for the serial group, one exact
`kind(test) & test(/^serial::/)` term selecting the lock's embedded unit tests;
`all()`, an intersection, negation, nesting and a duplicated embedded term are
refused rather than interpreted. The reader carries doctests, which the second
`make test-scripts` command collects with `--doctest-modules`.

`test_nextest_tier_contract.py` pins the default, cluster, UI and whole-run
budgets and the exact cluster and serial registries by value.
`test_nextest_filters_contract.py` pins the reader's accepted and refused
shapes, and `test_timeout_ordering_contract.py` and
`test_timeout_exactness_contract.py` check the tiers against each other and the
watchdog. `test_cluster_tier_coverage_contract.py` derives the child-spawning
cluster binaries from the test sources, so a binary missing from both manually
maintained lists is still caught. Timeout-tier membership is separate from
serial-group membership: a binary whose cluster roots are isolated pays cold
startup without taking the shared scenario lock.

`test_serial_group_contract.py` closes the same gap for the lock. It derives
the binaries that take the cross-process lock from the test sources, following
`#[path]` declarations into `tests/support`, and requires the group's filter to
name exactly the registry `test_nextest_tier_contract.py` pins. A binary that
starts calling `serial_guard` therefore fails `make test-scripts` even though
nobody edited either list, and so does a lock-taking binary whose filter term
is dropped. A binary that compiles `tests/support/serial.rs` but keeps its
cases isolated stays out of the group because the lock module's uses are
covered by the embedded term rather than by whole-binary membership. That
exemption follows the namespace the module compiles, not its directory: a file
the lock module declares is named `serial::<name>`, while a file in
`tests/support/serial/` that a crate root declares itself is named under that
binary, so its lock use makes the binary a member. The declaration site decides
it: when the lock module and a crate root both declare the same file, the
binary compiles a second copy whose tests the embedded term does not cover, so
the binary joins the group as well. The same contract refuses a
`platform`-restricted serial override, and a group assigned ahead of the serial
one, which nextest would apply to a matching binary instead of the serial
assignment. `test_serial_group_faults_contract.py` drives every fault the
checker can report, and the tree both modules judge comes from
`serial_group_reference.py`. `test_nextest_filters_properties.py` uses
Hypothesis for filters no file in the repository writes, such as a name using
every permitted character and a term placed anywhere in the disjunction.

## Minimum supported Rust version

`rust-version` in `Cargo.toml` is a promise to downstream projects. It is 1.94
because `postgresql_embedded` 0.22.0 and `postgresql_archive` 0.22.0, the floor
this crate requires, need 1.94. The committed `Cargo.lock` resolves to the
newest releases, so building from it proves nothing about that promise: 0.6.1
declared 1.85 while a direct `postgresql_archive` requirement resolved to a
release that needs 1.94, and a project on 1.93 could not build it.

The one exception is the internal `loom-tests` feature, which exists for this
crate's own concurrency models: `loom`'s `generator` dependency can resolve to
a release that needs a newer compiler.

`make msrv` closes that gap, and CI runs it as the `msrv` job. It runs
`scripts/msrv_check.py`, which installs the declared toolchain, resolves a
lockfile with Cargo's rust-version-aware resolver
(`CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback`), and builds every target
with `cargo +<version> check --locked --all-targets --all-features`. It clears
`RUSTFLAGS`, because the repository's Cargo configuration sets nightly-only
flags. The committed `Cargo.lock` is restored afterwards.

Raising a dependency requirement past what the declared version can build now
fails that job. Fix it by relaxing the requirement to the lowest release that
does what is needed, or raise `rust-version` deliberately and say so in the
change log. `scripts/tests/test_msrv_check.py` holds the script's steps and the
contract that CI runs `make msrv`.

## File-locking dependency

The binary cache's `CacheLock` uses `fs4` 1.1.0 for cross-platform file
locks[^1]. It is licensed `MIT OR Apache-2.0` and was released on 28 April
2026. Its declared minimum Rust version is 1.75, comfortably below this crate's
1.92 floor. The dependency is declared with `default-features = false` and only
the `sync` feature, because the cache is synchronous and the async backends
would add unused dependencies. Upstream `al8n/fs4` is actively maintained;
1.1.0 was its latest release when this note was written.

[^1]: `fs4` on crates.io: <https://crates.io/crates/fs4>

## The default PostgreSQL version

`PgEnvCfg::apply_version` in `src/lib.rs` sets `Settings::version` from the
configured `version_req`, supplied by `PG_VERSION_REQ` or another configuration
source. If none supplies a requirement, the settings keep their default,
`VersionReq::STAR`. A matching binary-cache entry or an existing installation
can supply an older release. Only when the helper consults upstream does the
newest listed release win.

Development builds between 0.6.3 and 0.7.0 held that back with a default of
`=18.6.0`, which never shipped in a release. The `TimeZone` failure reached
downstream projects because the release that started shipping a bundled
`share/timezone` tree (18.6.1) also packed most of it as tar hard links, and
`postgresql_archive` before 0.22.0 dropped hard links while extracting, so
`share/timezone/UTC` was missing and `SET TimeZone = 'UTC'` failed with
`invalid value for parameter "TimeZone": "UTC"`. `postgresql_archive` 0.22.0
extracts hard links, which is why the MSRV is 1.94 and the pin is gone.
`tests/timezone_regression.rs` starts an unpinned cluster and asks the server
for named zones, so a regression in extraction fails there and not in a
downstream project.

A cache filled before 0.7.0 is covered separately. `make test-stale-cache`
installs `PostgreSQL` outside any test's time limit, then starts clusters over
copies of that tree with the zone names removed. Run it after changing cache
lookup, population, copying or the startup checks. `make test` does not run it.
`PGTESTKIT_STALE_CACHE_SEED` names an existing tree instead of fetching one;
the unprivileged Linux CI leg passes a cache entry its own suite left.

## Path resolution

`bootstrap()` resolves the installation and data directories once, in
`src/bootstrap/prepare/mod.rs`, before anything is created on disk:

1. `PG_RUNTIME_DIR` and `PG_DATA_DIR` win outright for their leaf.
2. Otherwise the leaf is `<root>/install` or `<root>/data`, where the root is
   `PG_EMBED_ROOT` when set.
3. Otherwise, on Linux and the BSDs, the root is `/var/tmp/pg-embed-{uid}`
   (`default_root_for`); the uid is `nobody`'s when running as root and the
   current user's otherwise. macOS and Windows have no per-user root and keep
   the `postgresql_embedded` defaults.

`default_paths_under(root)` is the single place that derives the two leaves, so
the privileged and portable resolvers cannot drift. Each resolver emits an
info-level `settings_decision` event with `root_source` (`Override`,
`PerUserDefault` or `SettingsDefault`), both directories, whether each was
derived, and the effective `max_connections`, so a bootstrap log shows which
override won. That last field is read from the resolved settings, not from
`PgEnvCfg`: a test bootstrap with no `PG_MAX_CONNECTIONS` still runs at 20
because `apply_worker_limits` put it there, and the event reports 20 rather
than nothing. A plain bootstrap that sets no limit leaves the key absent and
the event reads `server default`. `PG_MAX_CONNECTIONS` itself is validated in
`PgEnvCfg::to_settings` (floor `MIN_MAX_CONNECTIONS`, currently 4) before the
paths are resolved.

## Lifecycle verification

`proptest` cases run as part of the default unit suite and protect the
schedule-independent lifecycle guarantees. These cover idempotent cleanup,
cleanup after partial setup, dangerous cleanup path rejection, cleanup-mode
relationships, and deterministic bootstrap path preparation.

Loom-based checks are opt-in and only compile when the `loom-tests` feature is
enabled. Every model is marked `#[ignore = "requires Loom model checking"]`,
and ordinary test runs leave them dormant: the nextest run uses
`--all-features`, while the follow-up nextest run disables default features
(enabling `dev-worker` only). The dedicated
[`Loom` workflow](../.github/workflows/loom.yml) runs them explicitly, apart
from the build-and-test lane, because they need their own compilation, cache
and wall-clock budget.

### Command and schedule

Run the inventory locally with:

```sh
make test-loom LOOM_PROFILE=pr
```

`LOOM_PROFILE` selects an exploration profile and defaults to `pr`. The
workflow runs `pr` for pull requests, `scheduled` for the daily `45 17 * * *`
UTC schedule, and the profile a manual dispatch chooses (defaulting to
`scheduled`). Set `LOOM_OUTPUT_DIR` to place the report somewhere other than
`target/loom-report`, `LOOM_MANIFEST` to run a different inventory, and `CARGO`
to select the Cargo executable. Each summary records the command that repeats
the run with those inputs, quoting any path that needs it.

### The schedule gate

A daily trigger costs almost nothing; the exploration behind it does. The first
step of the workflow, after checkout and before any cache or toolchain, is
`scripts/loom_schedule_gate.py`. It asks GitHub one bounded, read-only
question: has an earlier `schedule` run of this workflow on this exact commit
already completed the model step successfully? If so, it publishes
`explore=false`, and the cache restorations, both toolchain setups and the
model run are skipped. The step summary and the uploaded report directory
record the commit and link the qualifying run.

Only one shape is proof: a run of this workflow, triggered by the schedule, on
the event SHA, whose own conclusion is `success` *and* whose `Run Loom models`
step finished `success`. Both are required: a run that passed its model step
and then failed later (while uploading the report, say) is a failed attempt and
is not proof. A pull request, a manual dispatch (including one that chose
`scheduled`), a green run whose model step was skipped or cancelled, and a
failed, cancelled or unfinished attempt are each reported as no proof, in
writing. A newer failed attempt does not by itself force a rerun: the gate
skips when *any* run in the listing is a qualifying success, and explores only
when none is. The commit is `github.sha`, never a fresh lookup of `main`, so
the skip can only name the commit this run checked out.

One consequence is deliberate. A skipped day is itself a scheduled run, so each
no-op occupies one of the five listing slots, and the current run occupies one
too. After four consecutive skips on an unchanged commit the original proof has
fallen off the page, and the fifth day's run explores once more. That is a
bounded safety net: an unchanged `main` is re-verified at most once every five
days, which costs one scheduled run and re-confirms the models still pass on a
commit no one has touched. It is also a reminder that the check is a five-run
window, not an unbounded memory.

The check is bounded to one run listing (`per_page=5`), at most five job
listings, a ten-second socket timeout and a thirty-second whole-check deadline.
Any refusal, unreadable body or expired deadline is logged and the lane
explores: the gate's only safe failure is to run. It always exits zero, so its
own fault cannot retire the daily check. The gate step also sets
`continue-on-error`, so an interpreter that never starts cannot fail the step
and skip every conditioned step through the implicit `success()` guard. Each
conditioned step runs unless the gate both succeeded *and* said `false`:
`steps.gate.outcome != 'success' || steps.gate.outputs.explore != 'false'`. An
absent output and a crashed gate therefore explore; only a gate that succeeded
and published `false` turns the models off.

A direct push that changes `main` counts as a merge, and several merges between
two daily triggers coalesce into one exploration on the newest commit. That is
deliberate: exploration is paid for once per distinct commit, however that
commit reached `main`.

`make test-loom` runs `uv run --script scripts/loom_runner.py`. The runner
builds the library test binary once with
`--features loom-tests --lib --no-run`, reads the binary's `--list --ignored`
output, validates it against the manifest, and then runs each model in its own
process with `--exact --ignored --nocapture --test-threads=1` under the
profile's per-model and whole-run deadlines. It does not use a global
`--cfg loom`; the feature is the activation mechanism.

### Inventory

`.config/loom-models.toml` names every expected model with its full libtest
name, suite, spawned-thread count and total participant count including the
execution thread. The runner builds the library test binary once, reads the
names it reports for `--list --ignored`, and refuses the run when an expected
model is missing or an ignored test under a `loom_tests` module is not
registered. Each model then runs alone with
`--exact --ignored --nocapture --test-threads=1`, so one model's failure cannot
mask another's and `--ignored` alone never selects an unrelated ignored test.
To add a model, add its manifest entry; `scripts/tests/test_loom_contracts.py`
fails until the source and the manifest agree.

The models cover the schedule-sensitive lifecycle paths: per-template database
creation, shared singleton initialization, and shutdown-hook registration.

### Profiles and bounds

`src/loom_model.rs` is the only place that builds a `loom::model::Builder`.

| Profile     | `max_threads` | `max_branches` | `preemption_bound` | Per-model ceiling |
| ----------- | ------------- | -------------- | ------------------ | ----------------- |
| `pr`        | 3             | 64             | 3                  | 120 s             |
| `scheduled` | 3             | 65,536         | 10                 | 1,200 s           |

*Table: exploration bounds and per-model ceiling for each Loom profile.*

`max_branches` bounds the number of scheduling branches Loom explores within
one execution: every choice at a branch point consumes budget, and a model that
needs more reports `branch_limit` instead of exploring indefinitely.
`preemption_bound` bounds how many times Loom may preempt a running thread
along one execution; it is a per-execution exploration limit, not a property of
the production scheduler. `max_threads` bounds the participants that may run at
once, including the execution thread, so a model recorded as spawning two
threads has three participants in total. The per-model wall-clock ceiling in
the table is a safety limit for the lane, not an exploration bound: it stops a
pathological model without claiming that its schedule space was explored.

The `pr` profile therefore claims every schedule reachable within 64 branches
and three preemptions of a three-participant model, and excludes interleavings
beyond either bound. The `scheduled` profile explores far more of that space,
up to 65,536 branches and ten preemptions, but makes the same bounded claim.

The manifest also records a whole-run budget per profile: 1,800 s for `pr` and
3,300 s for `scheduled`. The budget starts before the build and covers
discovery and every model, and it sits below the workflow's 3,600 s step
ceiling. The build's own timeout is the remaining budget, so a hung build is
killed and still leaves `build.log`. A model that starts when the budget is
already spent is recorded as `timeout` without running, so the run still writes
`summary.json` and `summary.md` instead of being cancelled mid-step.

Both profiles cap the participant count at three; the scheduled profile spends
its larger budget on branches and preemptions. Its preemption bound was chosen
by measurement. At 10, two local runs over the twelve-model inventory that
preceded #234's six template scenarios took 421 s and 547 s with worst cases of
308 s and 398 s; the template scenarios run under the same bounds. Against the
1,200 s per-model ceiling and the job's 60-minute step ceiling that leaves a
margin of at least 3x per model and over 6x for the step. Measured runs never
exhausted the branch budget; it is a ceiling that reports `branch_limit`
instead of exploring for ever, not a bound the models currently reach. The
shared model runner clears `max_duration`, `max_permutations` and
`checkpoint_file`, and the Python runner refuses to start when
`LOOM_MAX_BRANCHES`, `LOOM_MAX_PERMUTATIONS`, `LOOM_MAX_DURATION`,
`LOOM_MAX_PREEMPTIONS`, `LOOM_CHECKPOINT_FILE` or `LOOM_CHECKPOINT_INTERVAL` is
set, so the profile alone decides the bounds. `LOOM_LOG` and `LOOM_LOCATION`
remain available as diagnostics.

The shared scheduler budget is defined in `src/loom_model.rs`: both profiles
cap participants at three, and the table above records each profile's branch
and preemption budgets. Changing any of them requires justification, and may
need matching CI timeout adjustments. The template models add no
template-specific bound.

### Template lifecycle obligations

`src/cluster/lifecycle_loom_tests/` drives the production
`ensure_template_exists_with_lock` through a traced fake backend. The backend
records each template's lifecycle state (`Absent`, `Created`, `SetupInProgress`,
`Ready`, `RollbackInProgress`, `Abandoned`) and an ordered trace of
transitions and returns. A return records the state the call left behind at its
last callback, captured while the per-name lock was still held, so a later
caller cannot rewrite that call's evidence. Backend outcomes are scripted by
global attempt index, so the models do not assume which worker runs first. The
models assert:

- a successful call's recorded terminal state is `Ready` with an earlier setup
  completion, or `Abandoned` with an earlier rollback failure;
- an error call's recorded terminal state is `Absent` or `Abandoned`; the real
  unwind path is covered by the native conformance test, not by these scripts;
- a failed setup rolls back before another caller recreates the template;
- distinct template names can progress while another name is still in setup,
  recorded by an existential witness outside the model.

The suite contains `same_template_setup_runs_once_under_race`,
`different_template_names_progress_independently`,
`setup_error_rollback_then_retry_recreates_template`,
`rollback_failure_leaves_reusable_partial_template`,
`existence_error_releases_lock_for_other_caller`, and
`create_error_releases_lock_for_other_caller`.

The real setup-panic path is covered natively rather than under Loom. Loom's
mocked mutex wraps a `std::sync::Mutex` and panics when a later caller
reacquires a mutex poisoned by an unwind, so a resumed setup panic followed by
a second Loom caller cannot be modelled. The native conformance tests in
`src/cluster/lifecycle_template/lock_conformance_tests.rs` exercise the real
`catch_unwind`/`resume_unwind` path, poison-tolerant reacquisition, and lock
release after setup errors, rollback failures, and existence errors.

Scenarios that could block under a defective adapter run through the supervised
runner in `src/cluster/lifecycle_template/lock_conformance_supervisor.rs`. It
re-executes the test binary for the named ignored child, polls `try_wait` to an
absolute sixty-second deadline, and a guard kills and reaps the child on every
exit path. An unmatched libtest filter runs zero tests and still exits
successfully, so each child prints a `TEMPLATE-LOCK-CHILD:` marker when it
enters its scenario and the parent rejects a child whose captured output lacks
that marker. The `unmatched_child_selector_is_rejected` negative control proves
a mismatched selector fails rather than passing vacuously.

### Obligation owners for template verification

| Obligation                                                                                           | Owner                                     | Evidence                                                                           |
| ---------------------------------------------------------------------------------------------------- | ----------------------------------------- | ---------------------------------------------------------------------------------- |
| Readiness on success, rollback ordering, retry, error release                                        | Shared `ensure_template_exists_with_lock` | Loom models in `lifecycle_loom_tests`                                              |
| Lock identity, same-name exclusion, entry-guard release, poison recovery, distinct-name independence | Native `StdTemplateLocks`                 | `lifecycle_template::lock_conformance_tests`                                       |
| `DROP DATABASE` restrictions and database effects                                                    | PostgreSQL                                | External assumption; no repository test drops a template with an active connection |
| Real setup effects (for example migrations)                                                          | Caller callback                           | Not modelled or compensated                                                        |

Loom verifies the shared orchestration, not `DashMap` internals: the native
conformance tests exercise the production adapter through its observable lock
contract, and `DashMap`'s internal linearizability is a trusted assumption. The
active-connection `DROP DATABASE` restriction is PostgreSQL behaviour that no
repository test exercises directly; it is an external assumption, not
native-test evidence. External callback effects are not modelled, and the
helper does not compensate for effects a callback had before it failed. The
correspondence used by the models (Assumption 5) is per-name mutual exclusion
plus independence across names; `LoomTemplateLocks` is a replacement that
satisfies that contract, and the conformance tests verify the production
adapter separately.

### What a pass means

A pass means every model explored completely within the stated bounds. It is
not a proof for schedules outside them. Each model prints a `loom-model-start`
marker before exploration and a `loom-model-complete` marker only after it
returns; the runner requires both, one executed passing test, a zero exit code
and a profile match before it records `passed`. The other outcomes are `failed`,
`branch_limit`, `timeout` and `incomplete`.

### Triage and reproduction

Each run writes `target/loom-report/summary.json` and `summary.md`. The
summaries hold the commit, tool versions, the Loom version, the effective
bounds, each model's outcome and duration, and the failure tails. Each
per-model log holds only that model's captured standard output and standard
error; the runner does not copy the summary metadata into it. The workflow
uploads the directory even when the run fails. The runner clears it before
anything else, so an earlier success is never published beside a failure, and a
run refused during discovery writes its own failed summary naming every
expected model and the reason none of them ran.

A `branch_limit` outcome means the model exhausted `max_branches`, often
because an algorithm needs the processor to make progress. A `timeout` means
the model exceeded the profile's per-model wall-clock ceiling, that the
whole-run budget was already spent when its turn came, or that it started with
time left and the whole-run budget expired while it ran, in which case the
runner kills it at the smaller of the two limits. An `incomplete` outcome means
the markers, the executed test count or the profile disagreed with what the
runner expected. Rerun the whole profile with the command `summary.md` records
under `Reproduce`:

```sh
make test-loom LOOM_PROFILE=scheduled LOOM_OUTPUT_DIR=target/loom-report
```

To rerun one model, build the binary and run it with the model's exact name and
the profile it ran under:

```sh
cargo test --locked --features loom-tests --lib --no-run
PG_EMBED_LOOM_PROFILE=pr target/debug/deps/pgtestkit-<hash> \
  cluster::shutdown_hook::loom_tests::shutdown_hook_registers_once_under_concurrent_calls \
  --exact --ignored --nocapture --test-threads=1
```

### Shutdown-hook registration verification

The shutdown-hook models in `src/cluster/shutdown_hook/loom_tests/mod.rs` drive
the production coordinator in `src/cluster/shutdown_hook/coordinator.rs`
through the `loom::sync` adapter in
`src/cluster/shutdown_hook/loom_tests/harness.rs`. They do not contain a second
copy of the state machine. The models verify:

- a caller that finds `Registering` waits on the production condition variable
  and rechecks the slot after waking, rather than polling; an early wake while
  the slot is still `Registering` makes the waiter park again;
- commit publishes the value and `callback_installed` together and wakes the
  waiting caller;
- rollback after a preflight, callback or failsafe failure returns the slot to
  `Empty` and wakes the waiting caller, so it can take over;
- rollback during unwinding also releases the reservation, so a panicking
  constructor cannot strand later callers;
- the external callback is installed at most once across failure, retry and
  unwind, and attempts and successes are counted separately;
- the non-blocking snapshot used by the `atexit` callback observes `Busy`,
  `NotPublished`, or a fully published value with `callback_installed = true`,
  never a partially published registration, and a snapshot taken while the slot
  lock is held reports `Busy`.

Every shutdown model has one registrant and at most one waiting caller, so the
suite verifies that a waiting caller is notified; it does not distinguish
`notify_all` from `notify_one`. The production coordinator uses `notify_all`.

These are assumed external effects and are not verified by Loom: `libc::atexit`
and the real process-exit callback, PID-file contents and identity, platform
signals and Job Objects, and actual postmaster termination. Native unit tests,
subprocess lifecycle tests and cleanup tests cover the parts that can be
exercised in-process.

Process exit during registration is explicitly unsupported. The exit callback
yields no work when the slot is busy or has not published a registration. It
can observe a published registration if publication completes and unlocks the
slot before registration returns. It also provides no guarantee for `abort`,
forced termination, or process-level `_exit` paths that skip `atexit` handlers.
Do not present the registration models as exit-race coverage.

### Environment handling

The library does not change the process environment. Configuration and launch
inputs are read through `ortho_config::EnvSource`; the prepared `HOME`, XDG,
`PGPASSFILE`, `TZ` and `TZDIR` values travel to `pg_worker` in the request
payload. Tests inject a `MapEnv` instead of mutating the process, so the Loom
models no longer include an environment lock.

### Worker output capture

`src/worker_process/process.rs` captures the worker's standard output and
standard error in temporary files, not pipes. On Windows, `pg_ctl start`
launches the postmaster through a resident `cmd.exe /C` wrapper created with
`CreateRestrictedProcess` (`bInheritHandles = TRUE`, handles taken from
`pg_ctl`'s own `STARTF_USESTDHANDLES`), so the wrapper keeps the worker's
handles open for the server's lifetime. A pipe read would block until the
server stopped, even after the worker had exited successfully. A file has no
EOF wait: the parent reads a snapshot of what the worker wrote. The same
capture also stops a worker that writes past a pipe buffer from blocking before
it exits. On timeout, `terminate_child` kills the whole tree with `taskkill /T`
under a deadline, so a hung helper cannot outlast the parent's own recovery.

### Worker lifecycle contract

Every cluster lifecycle (setup, start, stop, cleanup) runs in `pg_worker`, so
the caller's process never starts a server or changes its environment.
`src/cluster/worker_invoker/mod.rs` owns the dispatch:

- `require_worker` rejects a bootstrap whose `ExecutionMode` is `InProcess` with
  `BootstrapErrorKind::WorkerBinaryMissing`, naming how to install the worker
  or set `PG_EMBEDDED_WORKER`.
- `invoke_worker` (through the sync `WorkerInvoker` and the async
  `AsyncInvoker`) runs the operation in the worker for
  `ExecutionMode::Subprocess`. A root caller demotes the worker to `nobody`; an
  unprivileged caller runs it as itself.

The worker and parent share one exit-code contract: `pg_worker` exits
`TRANSIENT_EXIT_CODE` (75) when a failure may succeed on retry, and the parent
maps that code to `WorkerTransientFailure` so the shared-cluster retry policy
applies. Any other non-zero code is a hard failure.

### Test conventions for the injected environment

Tests never mutate the process environment. `test_support::injected_env`
captures the process values into a `MapEnv`, and `injected_env_with` overrides
or removes individual keys. A test that genuinely must write the process
environment runs its body through `test_support::in_child_process`. Shared
clusters take the source explicitly through the `*_in` entry points, such as
`shared_cluster_handle_in` and `shared_cluster_handle_with_config_in`.

The `fixtures` functions of those two names also compare environments. The
singleton wraps the first initialization's source in a private `RecordingEnv`
(`src/test_support/shared_env.rs`), which notes every lookup bootstrap makes.
There is no list of variables to maintain: a new `env.get` in bootstrap is
compared from the day it lands, provided it goes through the supplied
`EnvSource`. `PG_*` settings arrive through a scan, so they are compared as a
loaded `PgEnvCfg`, and `PATH` is compared through the worker found on it. The
`test_support` functions skip the comparison. Recorded values may be secret, so
they are never logged and nothing that holds them derives `Debug`.

## Windows shutdown hook

Windows shared-cluster cleanup uses a platform-specific shutdown hook rather
than the POSIX signal path. The hook prepares a kill-on-close Job Object for
the validated postmaster process tree and keeps direct `TerminateProcess`
traversal as the forceful fallback. The root PID from `postmaster.pid` is
verified against the live postmaster identity before any action, and
descendants are revalidated against the current root tree before job assignment
or termination, so a reused PID is not treated as part of the original cluster.

Debug tracing records Job Object preparation, identity mismatches, descendant
validation skips, assignment attempts, and termination attempts with PID and
outcome fields. These logs are intentionally low-level because shutdown hooks
run during process exit and cannot recover interactively.

The process-tree tests are example-driven rather than property-generated: the
tree collector is a finite closure over the snapshot entries, rejects cycles by
bounding ancestor traversal to the snapshot length, and validates both
termination and Job Object assignment decisions against a reused-descendant-PID
case. The serial lock tests cover missing, partial, malformed, and stale owner
states around the grace window.

## Windows scenario lock

On targets without `flock`, `tests/support/serial/non_unix.rs` serializes
behavioural scenarios with a lock directory,
`<target dir>/pg-embed-setup-unpriv.serial.lockdir`, holding an `owner` file.
Taking it is a retry loop with a 120-second deadline: `create_dir` succeeding
means the caller owns the lock, and a failure is classified by
`is_lock_contention`.

- `AlreadyExists` is contention on every platform: another process holds the
  lock, or a stale owner is swept after its two-second grace.
- `PermissionDenied` is contention on Windows only. Windows reports it, instead
  of `AlreadyExists`, while a peer's removal of the directory is still pending
  because a handle on it stays open (#279). Elsewhere it is a real failure and
  panics at once.
- Any other error panics at once, naming the path.

When the deadline passes the panic names the last error, so a path that really
cannot be created is reported with its cause. The tests drive
`try_acquire_with`, which takes the directory creation as a parameter, through
each error kind without racing a real peer.

## Test timeouts: four tiers, outermost last

Four independent timers can end a test run, and the canonical statement of how
they must be ordered lives in the `generate-coverage` README in
[`leynos/shared-actions`][shared-actions-coverage]. All four are set here.

| Tier                     | What it bounds                     | Where it is set                               | Current value                                   |
| ------------------------ | ---------------------------------- | --------------------------------------------- | ----------------------------------------------- |
| Per-test `slow-timeout`  | one test                           | `.config/nextest.toml`                        | 180 s default; 30 s and 300 s for two overrides |
| nextest `global-timeout` | the whole test run                 | `.config/nextest.toml`                        | 1,100 s                                         |
| Cargo watchdog           | one `cargo` invocation, wall clock | `RUN_RUST_CARGO_WAIT_TIMEOUT` at job level    | 1,800 s (30 m)                                  |
| Job `timeout-minutes`    | the whole job                      | job level in `ci.yml` and `coverage-main.yml` | 66 m                                            |

*Table: the timers that can end a run, innermost first.*

### The cluster tier is sized against a measurement

The 180 s default was nextest's own default, not a figure chosen for these
tests. On the 6-core Rocky 10 host where #247 was filed, a single
`test_cluster_fixture unit_tests::fixture_exposes_connection_metadata` run with
nothing else in the same nextest run took 132.893 s. That leaves about 26% of
headroom under 180 s, and one full `make test` on the same host timed out sixty
cluster tests at exactly 180.00 s.

The cluster override in `.config/nextest.toml` gives 300 s to the selected
binaries that start or share a real PostgreSQL cluster; the filter there lists
them. That is 2.25 times the measurement, leaving 167 s of headroom for a
loaded developer host or a cold CI runner. The five-second grace period is
explicit: omitting it would select nextest's ten-second default and raise the
watchdog floor the contract derives from 1,765 s to 1,770 s.

The tier also covers parent tests whose children bootstrap a real cluster:
`shutdown_hook_lifecycle` was already listed, and the three added for #247 are
`durability_defaults`, `fresh_cluster_per_process` and
`per_cluster_directories`. The three added here have isolated roots, so they
take no scenario lock and stay out of the `serial` group, but the parent's
allowance still covers child startup and waiting. Tier membership and
serial-group membership are separate questions, and the contracts check each
list on its own terms.

The cluster tier is 300 s and is the only override above the default. The `ui`
fixtures compile with the integration test binary, so that binary runs in
milliseconds and needs no separate allowance (#383).

A repeat on a warm host of the same class, after the tier was in place, ran the
same single test in 1.479 s and the whole suite in 920 s: 1,062 of 1,063 tests
passed with no cluster timeout, and the slowest cluster test took 1.900 s. The
132.893 s figure is the cold, uncontended measurement the tier is sized
against; the warm repeat shows the allowance stops binding once the install
tree is cached. The run's one timeout was the `ui` trybuild test, which
compiled its fixtures inside a shared and heavily loaded compiler pool; those
fixtures now compile with the suite.

### The outermost tier was missing

Neither coverage job declared `timeout-minutes` before this was written, so
both inherited GitHub's six-hour default. The three inner tiers were correctly
ordered, which is what made the gap easy to miss: nothing was wrong until
something hung outside `cargo`, and then nothing would have stopped it for six
hours.

### The clocks do not start together

Comparing the configured numbers is not enough because the timers start at
different moments and cover different work.

The watchdog starts when `cargo` starts, so it covers the build as well as the
test run, while nextest's global timeout starts only once tests begin. A
watchdog merely larger than the global timeout still pre-empts it whenever the
build takes longer than the difference. Here the difference is 700 s, which
covers the 600 s cold-build allowance and 65 s termination allowance enforced
by the contract.

Hitting the global timeout does not stop the run instantly either. nextest
signals the process group and waits `slow-timeout.grace-period`, five seconds
here, before killing it; on Windows termination is immediate and the grace
period is ignored for timeouts. That allowance is seconds rather than minutes,
but it is not zero, and the contract reads it from the configuration so a
profile that raised it raises the requirement too.

The job timer starts when the job starts, before the checkout and the toolchain
setup, and it is still running through the plain `cargo nextest` step that
precedes coverage. So a ceiling merely above the watchdog still cancels the job
before the watchdog can report an overrun, and a cancellation discards the log
that would have explained it. Loom runs in its own workflow, so it no longer
adds to this job's ceiling.

### What the ceiling is sized against

The watchdog plus the work outside its window, measured from the worst of many
runs rather than one. Runs of every conclusion are read, not only successful
ones: a run cancelled at its ceiling is the very case the sizing exists to
prevent, so excluding it would size the ceiling against the runs that never
needed it.

| Lane                                  | Worst coverage step | Worst whole job | Widest gap | Run         |
| ------------------------------------- | ------------------- | --------------- | ---------- | ----------- |
| `ci.yml` `build-test`                 | 343 s               | 1,312 s         | 969 s      | 30024924292 |
| `coverage-main.yml` `coverage-upload` | 303 s               | 353 s           | 42 s       | 29354687551 |

*Table: measured coverage-step and whole-job durations. The gap is the job's
duration less its coverage steps, so it is the work the job timer bounds and
the watchdog does not.*

The sample is the last 115 `ci.yml` coverage jobs, 44 successful, 55 failed,
and 16 cancelled, and all 19 runs of `coverage-main.yml`, all successful. The
worst cancelled job reached 727 s of its 3,600 s budget, so no run in the
sample was ended by any of these four timers.

The widest gap is 969 s, so the contract allows 20 minutes, making the
requirement 50 minutes. Fifteen minutes above it is the margin the estate asks
for, and the estate's comparison is strict rather than inclusive, so the
ceiling is the next whole minute above that sum: 66 rather than 65, and rather
than the ten minutes of margin that 60 gave. That is a rise from the 15 minutes
first written here, which the wider sample showed to be below the worst gap
already observed. On the pull-request lane most of that gap is the suite's own
`cargo nextest` step. The measured gap also included the Loom models, which ran
outside the coverage step and so outside the watchdog; they now run in their
own workflow, so the ceiling keeps that headroom.

None of those runs was genuinely cold. One run is the coldest seen so far, not
a measurement of the cold case.

### The contract

`scripts/tests/test_timeout_ordering_contract.py`, run by `make test-scripts`,
asserts the ordering by value over every job invoking the coverage action, in
both the `.yml` and `.yaml` extensions. It reads the watchdog from the step,
then the job, then the workflow, as GitHub resolves it, and it fails on a
coverage-invoking job that declares no ceiling at all. The readings it rests on
live in `scripts/tests/timeout_budgets.py`, `nextest_budgets.py` and
`coverage_lanes.py`, and are exercised on their own in
`test_timeout_reading_contract.py`.

The nextest configuration is parsed as TOML rather than matched as text. A text
match finds a `slow-timeout` inside a comment, inside a `filter` string, or in
a table nextest never consults. The commented-out `global-timeout` is the case
that matters most: a scraping reader would go on reporting a tier that had been
switched off, and the four-tier contract would pass with three.

`terminate-after` is optional, and a `slow-timeout` without it marks a test
slow and never stops it, so the reading refuses that form rather than reporting
one period as the budget. Every table in `.config/nextest.toml` sets it
explicitly.

Durations are read with the grammar `humantime` accepts, which is what nextest
deserializes them with. A duration is a sequence of values each carrying a
unit, written `180s`, `1m 30s` or `1m30s`, with the long unit spellings. The
grammar was read from `humantime` 2.3.0, the version nextest resolves through
`humantime_serde`, rather than assumed. A value may carry a fractional part,
and whitespace is skipped wherever a digit could go: `1 0s` is ten seconds, and
`1.5m` and `1 . 5 m` are both ninety. A leading point, a trailing point and a
second point are refused. `0` is the one duration written without a unit, and
only in that exact form: `parse_duration` compares the untrimmed string, so
` 0 ` misses the shortcut and fails as a number with no unit.

The arithmetic uses integers, and splits into seconds and nanoseconds the way
`humantime` splits it because a floating-point reading accepts two classes of
text the runner refuses. `humantime` divides a fraction into its unit and
errors on any remainder, so `0.0000000002s` is an error rather than a rounding.
Every intermediate is held in a `u64`, so an oversized value is refused rather
than becoming a large float; the denominator is one of those intermediates, so
twenty fractional digits are refused however small the numerator is. Digits are
ASCII, `'0'..='9'` and nothing else, so an Arabic-Indic digit is not a number
there. The split matters too: whole hours, days, weeks, months, and years are
counted in seconds, so a duration of several centuries stays in range where a
single nanosecond counter would overflow.

Where the two halves meet is the subtle part, and the reading follows
`humantime` step for step rather than summing and carrying once at the end. The
running total is normalized after every whole part and every fraction, so a
nanosecond part that passes the `u64` ceiling at one addition is refused
however short the duration it names, and one that carries cleanly is read:
`18446744073709551615ns` twice over is thirty-seven seconds and is refused,
while the same value plus `1ns` is read. The carry itself is in two parts
because `humantime`'s is. Its own normalization runs only when the nanosecond
part is above one second, so a part of exactly one second reaches the duration
constructor, which carries it and aborts if that carry overflows. That is why
`0.5s 0.5s` is one second while `18446744073709551615s 500ms 500ms` is refused;
a reader made merely stricter to refuse the second gets the first wrong.

The whole set of inputs this was measured against, and the acceptance gate of
zero disagreements, is the estate's humantime reader differential rather than
anything invented here. The reading lives in
`scripts/tests/nextest_durations.py`, and the unit tables and patterns it
applies in `scripts/tests/nextest_duration_grammar.py`. The two are apart
because they are different kinds of statement: one is a transcription of
`humantime`'s tables, the other the checked arithmetic that applies them. The
abbreviations `wk`, `wks`, `yr` and `yrs` and the micro sign in `µs` are
accepted alongside the longer spellings. A reader taking a single short-unit
component would reject `1m 30s`, `1day` and `1w`, which nextest loads, and the
contract would then fail on a correct file and name the file rather than the
reader. Case is significant, `m` being minutes and `M` months. A duration
nextest would refuse raises `NextestConfigurationError`, the error the rest of
these readings report faults with, rather than tripping an assertion that
`python -O` would strip.

Exactness has to survive the comparison as well as the reading, and that is a
separate place to lose it. Every tier comparison is a sum, and each sum mixes a
duration from `.config/nextest.toml` with a budget read from a workflow and
with a constant declared in `timeout_budgets`. A sum is only as exact as its
least exact term: one `float` among them converts the whole of it back, and the
conversion is silent. So the workflow budgets are read as exact values too, and
every constant the tiers add is one. Above two to the fifty-third a `float` no
longer holds every integer second, and two budgets nextest reads as different
compare equal there, so an ordering that must hold strictly would pass on a
configuration that violates it.
`scripts/tests/test_timeout_exactness_contract.py` drives each composition with
inputs one second apart and far larger than anything this repository will
configure, which is exactly why the loss cannot be exposed by the real files: a
contract resting on them would pass with every term a `float`.

The contract also pins the condition each lane carries. A skipped step runs no
`cargo`, so its watchdog never arms and the tiers say nothing about it:
`if: false` on the step or on its job would leave a lane that looks bounded and
is not. The conditions are pinned rather than forbidden, because the one here
is legitimate: `ci.yml` runs the coverage step on the unprivileged leg of a
matrix that also runs as root, and only that leg measures coverage.
`coverage-main.yml` runs on the trunk and carries no condition. A lane gaining,
losing or changing a condition has to change this section with it, and a lane
appearing without an entry fails the contract too.

It pins two values as well as ordering them: the 1,100 s `global-timeout` and
the 66 m job ceiling. Two numbers are involved and they are worth keeping apart.

The **base requirement is 50 minutes**: the 1,800 s watchdog plus the 1,200 s
of measured work outside its window. That is what the job has to be allowed to
take.

The **configured ceiling is 66 minutes**: the base requirement plus a 900 s
margin, and then the next whole minute above that sum. The margin is a term of
what the contract demands rather than slack above it, because a ceiling equal
to the base requirement cancels the job at the moment the watchdog would have
reported the overrun, and the report is the only thing that makes an overrun
actionable. The estate states the comparison as strict as well as margined, and
`shared-actions`' own `ceiling_is_sufficient` applies it that way, so 65
minutes would sit exactly on the requirement and fail it. The ceiling was 60
minutes, which left only ten. The ordering holds for a wide range of both
values, so on its own it would let either drift away from the table above
without failing anything. It also requires the `global-timeout` to be present
rather than skipping when it is absent, since a skipped test would let this
tier be deleted and leave a four-tier contract passing with three.

The termination allowance it demands between the whole-run budget and the
watchdog is two terms, not one: the largest `grace-period` the configuration
sets, five seconds here, plus a fixed 60-second safety margin. A grace period
is what nextest promises a test after `SIGTERM`; the margin covers the process
teardown and report writing that follow it. Folding them into a single floor
would make raising the grace period from five seconds to thirty look free,
since both would vanish below the margin.

Two readings it makes explicit because both are easy to get wrong and neither
is exercised by this repository's own values:

- The per-test budget is `period` multiplied by `terminate-after`. Every
  multiplier here is one, so a reading that ignored it entirely would give the
  same answer against this file. The assertion is therefore driven with
  controlled configurations rather than this one.
- `period` and `grace-period` sit in the same inline table, so a matcher
  reading the first as a substring would take a grace period for a per-test
  budget whenever it were the larger.

`cross-platform-tests` also declares no ceiling. It invokes no coverage step,
so it is outside this contract, and bounding it is separate work.
`binstall-packaging` has a 15-minute job-level ceiling (see "Runner
placement"), which the placement contract holds; it is outside this contract
for the same reason.

[shared-actions-coverage]: https://github.com/leynos/shared-actions/blob/main/.github/actions/generate-coverage/README.md

## Further reading

- `tests/e2e_postgresql_embedded_diesel.rs` – example of combining the helper
  with Diesel-based integration tests while running under `root`.

## Password reuse

`src/bootstrap/prepare/password/mod.rs` keeps a reused data directory reachable.
`stored_cluster_password` is the query: `Ok(None)` when the data directory has
no regular-file `PG_VERSION` marker, the stored password otherwise, and an
error (with the `PG_PASSWORD` and remove-the-cluster remedies) when the file
the bootstrap handed to `initdb` is missing, unreadable, or empty. A nonregular
entry named `PG_VERSION` reads as no cluster, and only `NotFound` among probe
errors means absence; any other probe error is a failure.
`reuse_existing_password` is the command: it applies the query to
`settings.password` unless the caller supplied an explicit password, and
returns a `PasswordReuseOutcome`. That enum covers the three success results
only. It supplies the bounded `outcome` field of the `password_reuse` tracing
event on those branches; the four failure labels below are values of the same
field that the enum does not carry, because a failure returns an error rather
than an outcome. Neither a path nor a secret is ever a label. Both bootstrap
paths (`bootstrap_unprivileged` and `bootstrap_with_root`) call it immediately
after the settings paths are resolved and before the sanitized settings are
logged, so the password file is the one that `resolve_settings_paths_*` derived
(`<install>/.pgpass`). Both functions and the outcome enum are exported at the
crate root.

The decision is separate from the filesystem
([ADR 008](adrs/adr-0008-injected-password-store-boundary.md)). This is the
targeted private seam permitted by
[ADR 007](adrs/adr-0007-keep-ambient-input-output-behind-focused-helpers.md),
not a crate-wide port-and-adapter architecture; the extension hook keeps its
focused helpers. `src/bootstrap/prepare/password/mod.rs` is the facade;
`password/policy.rs` holds the private `PasswordStore` port and the decision
table, and `password/filesystem.rs` is the production adapter that resolves the
`PG_VERSION` marker and the password file. The policy names no `std::fs`,
`camino`, `tracing` or `postgresql_embedded` type: an explicit password wins
before the store is consulted, a cluster must yield a usable password, and the
adapter translates I/O results into the private `PasswordQueryFailure` that
carries the bounded label and the categorized error. The plan's typed
`Cause`/`PasswordFileFailure` shape was not adopted; ADR 008 records why the
bounded `PasswordQueryFailure` is the domain state. Its functions take
`&S where S: PasswordStore`, so the policy tests in `password/policy_tests.rs`
drive every branch with an in-memory store. The decision type redacts the
adopted password in its `Debug` rendering. The adapter keeps the real directory
tests in `password_tests.rs` as its fidelity check.

The query publishes nothing. `stored_cluster_password`, and the private policy
and filesystem adapter behind it, read and categorize but never emit, so
calling the public query has no observable effect beyond its return value. A
failure carries its bounded label to the caller in a private
`PasswordQueryFailure`, and `reuse_existing_password` is the single place that
emits: the `password_reuse` event at warning level with `outcome` set to
`probe_failed`, `missing_file`, `unreadable_file`, or `empty_file`, before the
error is returned. Those four are additional bounded values of the tracing
field, beyond the three the returned enum carries, so the field's full label
set has seven values and matches `PasswordReuseOutcomeMetric` rather than
`PasswordReuseOutcome`. A bootstrap that refuses a stale cluster is therefore
visible in the log without the caller rendering the error, while the query
stays free of side effects.

### Metrics

`src/observability/mod.rs` holds the metric seam alongside the log target.
There is no metrics dependency: a library should not pick one for its consumer,
so the crate defines `Metric`, a `MetricsRecorder` trait, and
`install_metrics_recorder`, which returns a guard restoring the previous
recorder on drop. That mirrors the crate's other process-wide hooks. With no
recorder installed, `observability::record` is a read lock, a branch and a
return.

`Metric::PasswordReuse` carries a `PasswordReuseOutcomeMetric`, an enum rather
than a string. That is the point of the design: the label set is bounded by
construction, so no password or path can reach a metric, and the requirement is
a property of the type rather than something a reviewer has to police.
`ProbeFailed` and `UnreadableFile` are separate variants even though both map to
`ClusterPasswordUnreadable`, because the label would otherwise collapse two
different operational failures.

`reuse_existing_password` records exactly one count per call, on every branch,
and the query records none. The tests in `password_tests.rs` under
`mod metrics` pin all seven outcomes, verify that the query is silent, and
assert that neither the password nor either directory path appears in a
recorded metric. They carry `#[serial(metrics_recorder)]`, because the recorder
is process-wide and two tests installing concurrently would collect each
other's counts.

The extension hook uses the same seam for five more counts.
`src/observability/extension.rs` holds their types: the hook terminal, the
cache-entry state, one bounded download with its target and attempt count, the
archive-validation outcome, and each file's written-or-reused outcome.
`src/extensions/metrics.rs` maps outcomes the pipeline already computes onto
those labels, and is the only place an extension recording site calls
`observability::record`. The hook terminal is recorded once by a helper in
`cluster/extension_hook.rs`, and only when the bootstrap declared extensions;
recording it inside the install pipeline would count a direct
`install_extensions` call as a hook run and double-count the hook case.

Cache and download counts for an archive are captured under the per-digest
cache lock but delivered after the guard drops. `observability::record` calls
the consumer's recorder inline, so delivering under the lock would deadlock a
recorder that re-enters acquisition for the same key. The label is still
captured when the entry is classified, and the GET outcome when the body copy
ends, but on a miss the callback arrives after the cache cleanup attempt and,
if reached, the download and its size and digest checks. The rustdoc for both
metric types states the revised delivery boundary, and
`src/extensions/tests/acquire_reentrant.rs` pins the lock ordering.

The extension metric tests use a thread-scoped capture in
`src/extensions/tests/metrics_capture.rs`. The recorder is process-wide, so it
keeps only the extension variants recorded on the installing thread and drops
everything else. That lets the extension tests and the hook tests share the
seam without seeing each other's counts or the password and orphan-watcher
outcomes; every test using it carries `#[serial(metrics_recorder)]`. The
behavioural binary serializes its scenarios on the same key, because one
scenario installs a recorder while the others install extensions.

### The end-to-end test

`tests/password_reuse_e2e.rs` is the only test that proves the adopted password
authenticates: it starts a real cluster with no `PG_PASSWORD`, bootstraps a
second time against the same directories, and opens a connection with whatever
that second bootstrap chose. Three things about it are deliberate.

- It is gated on `cfg(all(unix, feature = "diesel-support"))`. Opening the
  connection needs diesel and therefore `libpq`, and the macOS and Windows
  lanes build `--features cluster-unit-tests,async-api` on runners with no
  `libpq`. The Linux lane runs `--all-features` and does execute it.
- It joins the `serial` group in `.config/nextest.toml`, alongside every other
  binary that takes the process lock directly. It takes that lock and starts a
  postmaster, so running it concurrently starves both itself and the tests
  sharing the lock. The group makes the wait for the lock nextest queue time,
  which `slow-timeout` does not count, instead of runtime `flock` waiting,
  which it does. The wait itself is unchanged: `flock` already serialized these
  tests.
- Its crate name is in the `no_std_fs_operations` exclusion list in
  `dylint.toml`, for the reason the list already gives for the other
  integration-test crates: they share the ambient `tests/support` modules,
  which stage fixtures through `std::fs`. A new test crate that touches those
  modules fails the lint until it is added, which is the point; the policy
  decision stays visible.

## Extension hook

The extension hook installs prebuilt, digest-verified extension archives into
the embedded tree between `Setup` and `Start`. Its user-facing contract is in
[`docs/extensions.md`](extensions.md); this section covers the internals.

[ADR 007](adrs/adr-0007-keep-ambient-input-output-behind-focused-helpers.md)
records the crate's decision to keep ambient input/output behind focused
helpers rather than adopt injected transport and storage boundaries. Keep new
policy in pure functions or modules, as `manifest/select.rs` and `layout.rs`
already do, and keep the I/O in small helpers whose tests exercise the real
translation boundary.

### Modules

- `src/extensions/mod.rs`: the public surface (`ExtensionRequest`,
  `InstalledExtension`, `install_extensions`, `install_extensions_async`,
  `compile_target()`), the per-run span, and the two-phase orchestration: every
  requested name is selected against the manifest first, then each archive is
  acquired and installed.
- `config.rs`: `PG_EXTENSIONS*` to `ExtensionRequest`, and the extension
  cache directory resolution, which mirrors `cache::resolve_cache_dir`.
- `manifest/`: four modules, one question each. `mod.rs` holds the schema-1
  types, `Manifest::parse` and the validation; `select.rs` chooses one artefact
  for the running server, matching the `PostgreSQL` major **and** minor and the
  compile target, with no cross-minor fallback; `fetch.rs` is `load` (a
  filesystem path, `https://`, or loopback `http://`; size-capped and
  digest-verified); `source.rs` is `ManifestSource` and the redaction its
  `location()` applies. The digest is mandatory for every URL source, loopback
  included, and optional for a path.
- `archive.rs`: per-digest cache under `cache::CacheLock`, downloads to a
  permitted URL with a redirect policy that refuses any target the same rule
  would refuse, bounded retries for connection failures and 5xx, streaming
  SHA-256. Permitted means `https://` anywhere or `http://` to a loopback
  address, which is the one rule `is_permitted_url`, the GET and the redirect
  policy all consult; describing the download as HTTPS-only sends a reader
  looking for a second policy that does not exist. A cache entry is classified
  without following symlinks, so a link whose target hashes correctly is
  cleared rather than reused. Each acquisition captures its cache state when
  the entry is classified and delivers it through `metrics` after the
  per-digest lock drops — after the cleanup attempt and, if reached, the
  replacement download and its checks.
- `install.rs`: the archive is read into memory, re-hashed against the
  manifest digest, validated in full (`classify_entry_path`, the manifest
  `files` list) and only then written, each file to a temporary sibling that is
  renamed over the destination, with `0o755`/`0o644` modes and a chown to the
  tree owner. Validation returns a crate-private `ArchiveRefusal` carrying the
  bounded reason, so `install_archive` records exactly one archive outcome and
  returns the unchanged error.
- `metrics.rs`: maps each extension outcome onto its label and calls
  `observability::record`. Recording sites call these wrappers, so a label is
  derived where the outcome is already known: `acquire` records the cache state,
  `http_get` records one download, `http_get_with_outcome` returns the result,
  outcome and attempt count without recording for a caller that must defer
  delivery until its lock drops, `install_archive` records one validation
  outcome, `write_file` records each file, and the hook records its terminal
  outcome.
- `tree.rs` and `write.rs`: the installation tree as one `cap-std` directory
  handle held until the last rename, and the per-file writer that goes through
  it. Before writing, `inspect_destination` reports what is already there as
  one of five outcomes: an identical regular file, which is reused and only has
  its mode and ownership repaired; an absent, non-regular or differing
  destination; or one that could not be opened, stated or read. A symlink
  arrives as the last of those, because the open carries `O_NOFOLLOW` and so
  refuses it rather than following it to a file outside the tree. A directory
  reaches the non-regular outcome on Unix and the unreadable one on Windows,
  where it cannot be opened for reading without backup semantics; both refuse
  it, and the tests assert the outcome each platform actually produces rather
  than accepting either. Only the identical case changes what the writer does,
  but the outcomes are kept apart rather than collapsed into "not identical":
  an absent or differing destination is the ordinary course of an install,
  while an unreadable or non-regular one is a repair the operator should be
  able to see named, and it is logged at debug with its reason. `write_file`
  records `Written` or `Reused` after the operation succeeds and records
  nothing on failure.
- `version.rs`: running-version detection from the versioned directory name,
  then `bin/pg_config --version`.
- `name.rs` and `digest.rs`: validated newtypes and the `HashingWriter`.

### Lifecycle seam

`src/cluster/extension_hook.rs` owns `run_post_setup` (and its async twin).
`startup.rs` passes a `LifecycleContext` (runtime, environment, and a
`PostSetup` carrying the binary-cache configuration, hit flag and install
origin) through `run_lifecycle_steps`, which executes `Setup`, the hook,
`Start` and the port refresh with a dispatcher closure for the root and
unprivileged cases. The hook first refreshes the installation directory, then
populates the binary cache on a miss, then installs. Ordering invariants: the
binary cache sees the pristine Theseus tree, never extension files; extension
files exist before `Start`; the CLI setup-only path (`startup_setup_only.rs`)
runs the hook without a `Start`. The hook checks for a declared request first
and returns without recording when there is none; otherwise target resolution,
lock acquisition and the install run in one fallible block per path, whose
result passes through one helper that records the terminal metric and returns
the result unchanged.

`src/cache/operations/validate.rs` holds the admission check that lookup,
population and startup share. `src/cluster/cache_validation.rs` decides what a
bootstrap does about a failing tree. Before `Setup`, `inspect_install` refuses
a stale installation or records, as `InstallOrigin`, whether one has to be
extracted. Only an extracted tree may be accepted and cached despite the check.
`src/cluster/cache_diagnostics.rs` warns about, and reports, entries passed
over.

### Compile target

`build.rs` exports Cargo's `TARGET` as `PG_EMBED_TARGET`; `compile_target()` is
a `const fn` over `env!`, which `tests/ui/pass/extensions_compile_target.rs`
proves usable in a const context. Manifest artefacts match on that triple.

`build.rs` also registers the `privileged_unix_platform` cfg
(`cargo:rustc-check-cfg`) and emits it when `CARGO_CFG_TARGET_OS` is `linux`,
`android`, `freebsd`, `openbsd` or `dragonfly`. It reruns when
`CARGO_CFG_TARGET_OS` or `TARGET` changes. The classification lives in
`build_support/target_os.rs`, which both the build script and
`tests/build_target_os.rs` include, so the accepted values, an unsupported
value and an absent value are tested directly. The `cfg_aliases` build
dependency is gone.

### Tests

Unit tests live under `src/extensions/tests/` with an in-memory archive builder
that writes hostile names straight into GNU headers, a loopback HTTP server
with canned response sequences (retries, redirects, 4xx), proptests over entry
paths and the hashing writer, and end-to-end pipeline tests. The lifecycle
ordering is asserted in `src/cluster/startup_tests.rs` through the
root-operation hook. `tests/extensions_install.rs` is the rstest-bdd suite and
`tests/test_cluster_extensions.rs` loads a probe module (a renamed `autoinc`)
into a real cluster, synchronously and asynchronously.

## Shared-cluster retry

`src/test_support/bootstrap_retry/` holds the bounded retry that the two
shared-cluster singletons in `test_support/shared_singleton.rs` put around
`TestCluster::new_split` and `TestCluster::new`. The design document records
why ("Implementation update: bounded retry of transient bootstrap failures").
This section covers the internals and the rules for changing them.

- **Scope.** `retry_transient` is for the singletons alone, because they cache
  their first failure for the life of the process. Do not wrap other
  constructors in it: a direct `TestCluster::new` caller owns its own policy.
- **Classification is by type.** `is_transient` reads the report's cause chain
  for `postgresql_embedded::Error`, the crate's `LifecycleTimeout`, and the
  `ExtensionArchiveUnavailable` kind. A new transient cause gets a typed error,
  never a message match. `postgresql_archive` is a direct dependency only so
  the archive variants can be named; it must stay at the version
  `postgresql_embedded` uses, which the unit tests enforce by construction.
- **Cache hits.** `cache_integration::note_cached_binaries` wraps a lifecycle
  failure that followed a binary-cache hit in `CachedBinariesUsed`, except for
  extension kinds (`BootstrapErrorKind::is_extension`). The marker turns an I/O
  or archive cause deterministic and tells the user to remove the entry.
- **Tests.** Unit and property tests for the retry live in
  `bootstrap_retry/tests.rs`, and the marker's tests in
  `cluster/cache_integration_tests.rs`. `tests/shared_cluster_retry.rs` drives
  each singleton in a child process, with the fault injected through
  `Command::env`. Keep it that way: the singletons are process-wide, and the
  test rules forbid mutating the environment in process.

## Stale password files

`src/bootstrap/prepare/stale_password.rs` holds
`discard_orphaned_password_file`. Both preparation paths call it:
`bootstrap_unprivileged` in `prepare/mod.rs` and the root path in
`prepare/root.rs`. Each calls it after the data directory is prepared and
before the password file's permissions are set. When the data directory holds no
`PG_VERSION`, it removes the install tree's password file, so that
`postgresql_embedded` writes the password the bootstrap reports before `initdb`
reads it (#259). The design document records the reasoning.

- **Scope.** Call it only from preparation. It calls the same
  `filesystem::has_cluster` probe in `password/filesystem.rs` that password
  reuse reaches through its `PasswordStore` port, so the "no cluster" test is
  the one password reuse applies, including its refusal to read an unsearchable
  directory as empty, and the probe shares password reuse's `probe_failed`
  conversion without opening the password file.
- **Failure.** A path that cannot be removed returns
  `ClusterPasswordUnreadable` and logs a `warn` event naming the path and the
  I/O error kind, never the password.
- **Tests.** `stale_password_tests.rs` holds the unit cases.
  `tests/bootstrap_cases/pgpass.rs`, a module of the `bootstrap_for_tests`
  binary, drives preparation through `bootstrap_for_tests`, and it is the only
  test that reaches the root path, in the CI root lane.
  `tests/fresh_cluster_per_process.rs` runs two child processes in one root.
  Each case creates its own temporary root, so the cases share no state, take
  no cross-process scenario lock, and stay out of the `serial` group. They run
  in parallel with one another and with the grouped scenarios, and serializing
  them would only lengthen the run.

`cluster::connection::admin_connect_error` wraps a failed admin connection. It
keeps the `postgres` error as the source and appends that error's own source to
the message, because `tokio_postgres` displays a server-side failure as
`db error` alone.

## Disposable test clusters

`src/durability.rs` makes test clusters non-durable (#297).
`PgEnvCfg::to_settings_with_context(true)`, the path `to_settings_for_tests` and
`bootstrap_for_tests` take, adds `fsync`, `synchronous_commit` and
`full_page_writes` set to `off` to `Settings::configuration`, unless
`PG_EMBED_DURABLE=1`, in which case it states `fsync = on` (upstream starts
every server with `-F`, so only an explicit `-c fsync=on` after it restores
durability). The plain `to_settings`, used by `run` and the binary, adds
nothing.

The `fsync = off` entry is also the marker that a cluster is disposable.
`initialize_without_sync` (exported from the hidden `worker` module for the
worker binary) reads it: for a disposable cluster whose binaries are installed
and whose data directory has no `postgresql.conf`, it runs `initdb --no-sync`
itself, mirroring upstream's arguments, before `PostgreSQL::setup`, which then
skips initialization. The in-process invoker path calls it through
`durability::setup_disposable`, and `pg_worker`'s setup operation calls it
directly, so the worker path gets it through the settings snapshot. The
`initdb` it runs comes from the installation `PostgreSQL::setup` would choose
(a trusted directory, the directory itself when it is named for a version
`Settings::version` matches, else the highest matching child), so the two never
disagree on the major version; `initdb.exe` is looked up on Windows. It is
bounded by `Settings::timeout`, which the test bootstrap sets to `None` in
favour of `setup_timeout`, and `setup_disposable` ends it when the future
awaiting it is dropped, because a blocking task cannot be aborted: the child is
killed and reaped either way. Like upstream's own `initdb` call it passes
`--encoding=UTF8` and no locale, so `PG_LOCALE` and `PG_ENCODING` keep reaching
the server through `Settings::configuration` only, as before. When the binaries
are not installed yet (a cold install tree), `setup` installs and runs `initdb`
in one step that cannot be interleaved, so that first cluster keeps the synced
`initdb`.

Tests: `src/durability_tests.rs` covers the defaults, the opt-out, the entry
points and `initdb --no-sync` through a stand-in `initdb`, including version
selection, the timeout and cancellation; `tests/durability_defaults.rs` starts
real clusters in child processes and reads `current_setting` back for the
default and the opt-out. Each is mutation-proved.

## Per-cluster data directories

ADR 005 records the design; this section covers the code.

Both preparation paths clear upstream's `temporary` flag, so `CleanupMode`
solely owns directory removal: `DataOnly` and `Full` remove the data directory
after a successful stop, and `None` preserves it. Upstream otherwise removes
the directory during its own drop, regardless of the selected mode.

- `src/bootstrap/prepare/cluster_slot/mod.rs` holds `claim_slot` and
  `sweep_dead_slots`; `cluster_slot/removal.rs` removes a swept slot's files.
  `claim_derived_slot` in `prepare/layout.rs` calls `claim_slot` on both
  preparation paths, and only when the data directory was derived from a root.
  It takes `.claim-guard` first and holds it across the sweep and the creation
  of the next slot, so another bootstrap never sees a created but not yet
  locked file and mistakes it for a dead slot. It then sweeps, creates and locks
  `<name>.lock` with `create_new`, and keeps the `File` in a process-global
  list so the lock lasts until exit. Do not drop those files early: a dropped
  lock lets another process sweep a live cluster.
- `src/bootstrap/prepare/orphan.rs` decides whether a dead slot's directory
  still has a server. `OrphanStop` is the seam the tests use to refuse a stop.
  `SignalStop` sends `SIGQUIT` and waits. The identity check binds a PID to the
  slot: the process must be named `postgres` and serve the slot's directory. On
  Linux it reads `/proc/<pid>/comm` and compares `/proc/<pid>/cwd` with the
  directory; an unreadable working directory leaves the slot unconfirmed. On
  other Unix platforms it runs `ps` for the name and `lsof -d cwd` for the
  directory, and a missing or failing tool is unconfirmed. On Windows a live
  PID keeps the directory.
- `src/bootstrap/prepare/orphan_watch.rs` (Linux only; its process and
  registry halves are `orphan_watch_process.rs` and `orphan_watch_registry.rs`,
  and the lifecycle hooks are `src/cluster/startup_watch.rs`) stops a server
  the moment its owner dies (#287). `watch_slot_owner`, called before the
  lifecycle starts the server on the synchronous and asynchronous paths (and
  undone by `release_watcher` if the start fails), spawns
  `setsid flock --exclusive <slot.lock> sh -c WATCHER_SCRIPT`. The flock blocks
  until the kernel releases the owner's slot lock, held for the life of the
  process, and the script then sends `SIGQUIT` only to the PID in
  `postmaster.pid` if `/proc/<pid>/comm` is `postgres` and `/proc/<pid>/cwd` is
  the data directory: the same identity check as the sweep, in shell, so a
  library-only binary needs no helper. `slot_lock_path` distinguishes "not a
  slot" from "cannot tell". Handles are kept per data directory, and
  `cleanup_in_process` and `cleanup_worker_managed_with_runtime` call
  `release_watcher`, because the slot lock outlives the cluster and the watcher
  would otherwise wait until process exit. A missing `setsid` or `flock`, an
  unreadable slot, or `PG_EMBED_ORPHAN_WATCHER=off` skips the watcher, each
  recorded as a bounded `outcome`, both as a debug event and as a
  `Metric::OrphanWatcher` count. While a watcher runs it holds the slot lock,
  so a sweep skips the slot while the watcher holds the slot lock, and the next
  bootstrap reclaims it. The sweep tests set the opt-out so they exercise the
  sweep alone. A non-interactive bash ignores `SIGQUIT`, so the tests use a
  copy of `sleep` named `postgres`.
- `DataLayout` (in `src/bootstrap/prepare/layout.rs`) says whether a derived
  data directory becomes a slot: `PerCluster` for test bootstraps, `Persistent`
  for the setup-only `run`. A `Persistent` bootstrap also clears
  `Settings::temporary` in both preparation paths, so the handle that ran
  `initdb` does not delete the cluster when it drops: `run` leaves it for the
  process that comes next, and the root path needs the same because each worker
  subprocess drops after its operation. `has_live_peers` and `ClaimGuard` (in
  `cluster_slot/mod.rs`) let `plan_cleanup` in `src/cluster/cleanup.rs` demote
  `CleanupMode::Full` to data-only while another slot in the root holds its
  lock. The plan holds the claim guard across the probe and the removal, and
  `claim_slot` takes the same guard, so a claim cannot slip between them.
- `src/cluster/setup_lock.rs` holds `SetupLock`, taken by `start_postgres`,
  `start_postgres_async` (on the blocking pool) and the setup-only lifecycle. A
  start holds it while the tree is populated and releases it after a cache hit,
  before `Setup`'s `initdb`; `InstallLock` carries that decision to the
  extension hook, which retakes the lock when it writes into the tree. The lock
  and each lifecycle step emit debug events (`waited_ms`, `elapsed_ms`) so a
  slow start can be attributed to a phase. `tests/start_ramp.rs` measures the
  ramp:
  `START_RAMP_ROOT=/dev/shm/ramp cargo test --test start_ramp -- --ignored
  --nocapture`
  starts N processes at once and prints wall, lock wait and phase medians. Use
  a RAM-backed root to keep `initdb`'s fsync out of the numbers.
- Tests: `cluster_slot/tests.rs`, `cluster_slot/claim_guard_tests.rs` and
  `orphan_tests.rs` hold the unit cases. Their `FakePostgres` copies `/bin/sh`
  as `postgres` and runs `read line`. `tests/per_cluster_directories.rs` drives
  real children through concurrent bootstraps, a live-kept and dead-swept sweep
  with an orphaned server, the explicit `PG_DATA_DIR` case, the setup-lock wait
  (Linux only: it reads the blocked waiter from `/proc/locks`), and a run
  killed mid-test. Each case uses a fixed root under `CARGO_TARGET_TMPDIR`, so
  the next run's sweep reclaims whatever a killed run left. A `Running` guard
  closes each child's stdin, waits, then kills it.

## The build standard

Development, test, lint, and typecheck builds use the parallel `rustc` frontend
(`-Zthreads=8`) and, on Linux, the `mold` linker (`-Clink-arg=-fuse-ld=mold`).
These are defaults in `.cargo/config.toml`, which Cargo discovers on its own,
so a bare `cargo build` gets them. `mold` ships for Linux only, so the linker
flag lives in a Linux-only table and macOS and Windows keep their platform
linker. Cargo selects one `rustflags` source rather than merging them, so every
source repeats the same flags apart from the linker.

An assigned `RUSTFLAGS` replaces the configuration's flags, so the Makefile
recipes that set it compose the standard's flags onto any inherited value (CI's
`setup-rust` exports one). Two builds are deliberately excluded: coverage
assigns `RUSTFLAGS` without the fast flags because a measurement should not
depend on them, and the release recipe and workflow keep the platform linker
because they assign `RUSTFLAGS` (even an empty value displaces the
configuration). Cargo has no per-profile `rustflags`, so a direct
`cargo build --release` takes the configuration's flags unless `RUSTFLAGS` is
assigned too.

On Linux, install `mold` before building: the configuration names it, so a
build without it fails at link time. Its flag reaches the linker through the
default `cc` driver, which must be GCC 12.1 or newer, or clang (older GCC does
not accept `-fuse-ld=mold`); installing `clang` does not make it the driver, so
on an older host set `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=clang`. CI
installs mold through `setup-rust`'s `install-mold` input.
`tests/build_standard_contract.rs` holds the standard. It reads the
configuration sources, the commands `make -n` prints for each development
target on a Linux host and a macOS host (each keeping the caller's own
`RUSTFLAGS`) and for the `release` and `package-crates` targets (the coverage
exclusion is checked in the workflow steps) on a Linux host, and the
`setup-rust` steps of the CI workflows (each must pass `install-mold`), so a
flag lost through a recipe or workflow edit fails there. The decision is
recorded in [ADR 006](adrs/adr-0006-rust-build-standard.md). The contract runs
`make -n`, so a direct `cargo test` needs GNU make on the `PATH`. It fails when
`make` is missing instead of skipping, so a missing tool cannot read as a pass.

The release recipes assign `RUSTFLAGS` in the Makefile, and the release archive
script assigns it itself when it runs Cargo (the caller's value, or an empty
one), so the configuration's flags never reach a shipped binary whichever entry
point reached it: `make release`, `make release-archive` or the release
workflow's `Build release archive` step. The script tests read that assignment
from the execution context, and the release workflow contract requires every
release build in `release.yml` to go through the script. The crate's own
package is verified by `make package-crates`, and published by lading through
`make publish-crates`; [Release targets](#release-targets) describes their
assignment.

### The Whitaker route

`make lint` runs `lint-clippy` (which takes the standard's flags, as before) and
`lint-whitaker`. Whitaker builds with its own installer-managed toolchain,
which must not inherit the repository's development flags, so the route clears
encoded flags, backend, target and linker settings through
`WHITAKER_CLEAN_ENV`, assigns `RUSTFLAGS` empty (an unset variable would let
Cargo fall back to the flags in `.cargo/config.toml`, and the Concordat rule
reads an explicit empty assignment as the isolation boundary), and passes the
warning policy through `DYLINT_RUSTFLAGS`. It selects no LLVM backend, and it
passes `--all`: installer 0.2.12 or later prunes staged libraries by file name,
so everything the installation did not request is removed and the staging
directory holds only the aggregate suite. An older installer leaves standalone
lint libraries beside the suite, and `--all` then aborts rustc with a duplicate
lint before any consumer source compiles, so the installer pin must stay at
0.2.12 or later. `tests/build_standard_contract.rs` reads
`make -n lint-whitaker` on a Linux and a macOS host for exactly that. In CI,
the root job's direct `cargo build` assigns the standard's flags in its step
environment, because `setup-rust` would otherwise export `-D warnings` alone.

### The development footprint

The Concordat `rust-dev-build-footprint` rule keeps default development builds
small. `Cargo.toml` sets `incremental = false` and `debug = 0` in
`[profile.dev]`, which the test profile inherits, and `.cargo/config.toml` sets
`[unstable] embed-metadata = false`, the native Cargo setting for dated
nightlies from 2026-07-31. The trade-off is that a debugger sees no symbols or
line tables in a default development build and every rebuild recompiles whole
crates. To debug, run with `CARGO_PROFILE_DEV_DEBUG=true`; to rebuild
incrementally, set `CARGO_INCREMENTAL=1`. `tests/build_footprint_contract.rs`
holds all three settings.

### Cranelift

Exception: Cranelift is not the development-profile backend. The estate adopts
it only where the full suite passes under it, and that is not shown here. The
repository pins the nightly in `rust-toolchain.toml`. A partial re-measurement
on `nightly-2026-11-06` (2026-11-07) ran the `test_cluster_fixture` binary with
`--all-features` under Cranelift: 17 of 18 tests passed and
`scenario_fixture_missing_timezone` panicked, while the same binary passed 18
of 18 under LLVM. The full suite was not re-run on it. The earlier full
measurement was on `nightly-2026-04-25` (2026-10-02): 13 tests (the
`scenario_fixture_*` scenarios in `tests/test_cluster_fixture/steps.rs` among
them) failed under it while the suite passed under LLVM, 799 of 799 in the full
run. That is evidence of a past result, not of current behaviour, and no
deferral date is set.

Since that measurement, the tests that used `catch_unwind` only to observe a
failure no longer do: the `test_cluster_fixture` scenarios and unit tests call
a fallible `try_test_cluster` helper (`tests/test_cluster_fixture/world.rs`)
and read the failure message as data, and the "should not panic" probes in
`src/cluster/startup_tests.rs` are plain calls. The tests that still need
unwinding are genuine: `lifecycle_template`'s panic cleanup and the non-Unix
lock tests in `tests/support/serial/non_unix_tests.rs`, which do not build on
Linux. The `resume_unwind` helper (`src/cluster/shutdown_hook/tests.rs`) is not
a test of unwinding: it propagates a worker thread's panic to the test. The
`test_cluster_fixture` binary now passes 18 of 18 under Cranelift on
`nightly-2026-11-06` (2026-11-14; it was 17 of 18 before), but the rest of the
suite has not been re-measured since the conversion. Re-measure the whole suite
under the backend, with CI's environment, on the next attempt to adopt it, and
adopt it only if every test passes.

## Fresh-consumer check

CI builds with this repository's lockfile, which a consumer does not inherit.
The `Fresh consumer` workflow therefore builds the packaged crate in a new
resolver-2 workspace at `rust-version`, using the shared
[`fresh-consumer`](https://github.com/leynos/shared-actions/tree/main/.github/actions/fresh-consumer)
action. It runs on pull requests, except documentation-only ones, and weekly.
The weekly run also checks the latest release on crates.io: that release is
only warned of until one carries the declaration below, and is then checked in
full with no change to the workflow.

The check is not required. If it is made required, replace the workflow's
`paths-ignore` filter with a job-level condition, because a required check that
never starts blocks the pull request.

`[package.metadata.df12.consumer]` in `Cargo.toml` declares what is built, and
`consumer/canary.rs` is the program built against the crate. The canary is not
run, because starting a cluster downloads PostgreSQL.

A new feature that enables an optional dependency, or names
`dependency/feature`, must be added to a feature set or to `internal-features`
with a reason, or the check fails. When the check fails on a dependency that
needs a newer compiler, do not pin the lockfile, change the resolver or raise
`rust-version` to make it pass without a decision from the maintainer.

## YAML lint

`make lint` runs `make yamllint` and `make actionlint` as prerequisites.
`make yamllint` runs `yamllint --strict` over every tracked `.yml` and `.yaml`
file, reading `.yamllint.yml`, which extends the estate base
`.yamllint-estate.yml` (a verbatim copy of the concordat canon; do not edit
it). The base ignores Helm chart templates (`**/charts/**/templates/`), so a
tracked file there is passed to yamllint but not checked, and a local `ignore`
in `.yamllint.yml` replaces that entry rather than adding to it. Run it from
the repository root, because yamllint resolves `extends` against the current
directory. `make actionlint` checks the GitHub Actions workflows, accepting the
runner labels in `.github/actionlint.yaml`, and runs ShellCheck over their Bash
and `sh` `run:` scripts when it is on `PATH` (it skips PowerShell steps).

Install the tools locally at the versions CI uses:
`uv tool install yamllint==1.38.0`, and the `actionlint` 1.7.12 and
`shellcheck` 0.11.0 release binaries (a package manager's builds can differ and
change what the lint reports). CI installs the same pinned versions with the
`install-yaml-lint` action of `leynos/shared-actions` before its
`non-rust-gates` job runs `make yamllint actionlint`. The `YAMLLINT` and
`ACTIONLINT` variables name the commands when they are not on `PATH`.
