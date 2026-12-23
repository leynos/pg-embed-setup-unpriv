//! Test utilities and unit checks for cluster fixtures.

use color_eyre::eyre::{Context, Result, ensure};
use pgtestkit::TestCluster;
use rstest::rstest;

use super::{
    TestSandbox,
    process_utils::{
        read_postmaster_pid,
        sandbox_root_path,
        wait_for_pid_file_removal,
        wait_for_process_exit,
    },
    serial::{ScenarioSerialGuard, serial_guard},
};

pub(super) fn run_unit_fixture_test<F>(name: &str, test: F) -> Result<()>
where
    F: FnOnce(TestCluster) -> Result<()>,
{
    let sandbox =
        TestSandbox::new(name).context("create rstest fixture sandbox for unit coverage")?;
    sandbox
        .reset()
        .context("reset rstest fixture sandbox before applying env")?;
    let result = sandbox.with_env(
        sandbox.env_without_timezone(),
        super::world::try_test_cluster,
    );
    result.map_or_else(super::world::handle_fixture_failure, test)
}

#[expect(
    clippy::used_underscore_binding,
    reason = "rstest binds fixtures even when ignored in the body"
)]
#[rstest]
pub(super) fn fixture_exposes_connection_metadata(
    _serial_guard: ScenarioSerialGuard,
) -> Result<()> {
    run_unit_fixture_test("rstest-fixture-metadata", |test_cluster| {
        let metadata = test_cluster.connection().metadata();
        ensure!(
            metadata.port() > 0,
            "fixture should yield a running PostgreSQL instance",
        );
        ensure!(
            metadata.superuser() == "postgres",
            "tests rely on deterministic sandbox credentials",
        );
        Ok(())
    })
}

#[expect(
    clippy::used_underscore_binding,
    reason = "rstest binds fixtures even when ignored in the body"
)]
#[rstest]
pub(super) fn fixture_reuses_cluster_environment(_serial_guard: ScenarioSerialGuard) -> Result<()> {
    run_unit_fixture_test("rstest-fixture-env", |test_cluster| {
        let env = test_cluster.environment();
        ensure!(
            env.pgpass_file.starts_with(env.home.as_str()),
            "pgpass file should live under HOME for the fixture",
        );
        ensure!(
            test_cluster.settings().data_dir.exists(),
            "data directory should exist whilst the cluster runs",
        );
        Ok(())
    })
}

#[expect(
    clippy::used_underscore_binding,
    reason = "rstest binds fixtures even when ignored in the body"
)]
#[rstest]
pub(super) fn fixture_teardown_resource_cleanup(_serial_guard: ScenarioSerialGuard) -> Result<()> {
    let sandbox = TestSandbox::new("rstest-fixture-teardown")
        .context("create sandbox for teardown coverage")?;
    sandbox
        .reset()
        .context("reset sandbox before teardown coverage")?;
    let sandbox_root = sandbox_root_path(&sandbox)?;
    let result = sandbox.with_env(
        sandbox.env_without_timezone(),
        super::world::try_test_cluster,
    );
    let cluster = match result {
        Ok(cluster) => cluster,
        Err(message) => {
            super::world::handle_fixture_failure(message)?;
            return Ok(());
        }
    };
    let data_dir = cluster.settings().data_dir.clone();
    let pid = read_postmaster_pid(data_dir.as_path())?;
    drop(cluster);
    wait_for_process_exit(pid)?;
    wait_for_pid_file_removal(data_dir.as_path())?;
    drop(sandbox);
    ensure!(
        !sandbox_root.exists(),
        "sandbox root should be removed once the guard drops",
    );
    Ok(())
}

/// The returned failure messages match the fixture's panic messages, which is
/// what lets the scenarios assert on them as they did on the panic payload.
#[rstest]
fn failure_messages_match_the_fixtures_panic_messages() {
    assert_eq!(
        super::world::startup_failure_message(&"boom"),
        "SKIP-TEST-CLUSTER: test_cluster fixture failed to start PostgreSQL: \"boom\"",
    );
}

/// The documented `fixtures` module names the same fixtures as `test_support`.
///
/// `#[rstest::fixture]` expands each fixture into a unit struct that owns a
/// `default` function, and the macro resolves a `test_cluster: TestCluster`
/// parameter by naming that struct — so two paths resolve a fixture to the
/// same thing exactly when they name the same type. These coercions compile
/// only when they do. That is the re-export question the issue asks to settle,
/// at no cost: neither fixture is constructed, so no cluster starts.
const _: () = {
    fn same_test_cluster(_: pgtestkit::fixtures::test_cluster) {}
    fn same_shared_test_cluster(_: pgtestkit::fixtures::shared_test_cluster) {}
    fn same_handle(_: pgtestkit::fixtures::shared_test_cluster_handle) {}

    let _: fn(pgtestkit::test_support::test_cluster) = same_test_cluster;
    let _: fn(pgtestkit::test_support::shared_test_cluster) = same_shared_test_cluster;
    let _: fn(pgtestkit::test_support::shared_test_cluster_handle) = same_handle;
};

/// Every supported helper is re-exported from `fixtures` with one signature.
///
/// Each `let` names the documented path, so dropping one line from the
/// `fixtures` re-export list stops this target from compiling. The two
/// non-generic helpers are coerced to one function-pointer type on both paths,
/// proving they resolve to the same signature; the generic
/// `shared_cluster_handle_with` takes `impl Into<TestBootstrapConfig>`, so its
/// `impl Trait` argument is fixed to `TestBootstrapConfig` to name a pointer
/// type. No helper is called, so no cluster starts.
const _: () = {
    use ortho_config::MapEnv;
    use pgtestkit::{
        BootstrapResult,
        ClusterHandle,
        TestBootstrapConfig,
        TestCluster,
        fixtures,
        test_support,
    };

    type NoOverrides = [(&'static str, Option<&'static str>); 0];

    let _: fn() -> BootstrapResult<&'static TestCluster> = fixtures::shared_cluster;
    let _: fn() -> BootstrapResult<&'static TestCluster> = test_support::shared_cluster;
    let _: fn() -> BootstrapResult<&'static ClusterHandle> = fixtures::shared_cluster_handle;
    let _: fn() -> BootstrapResult<&'static ClusterHandle> = test_support::shared_cluster_handle;
    let _: fn(TestBootstrapConfig) -> BootstrapResult<&'static ClusterHandle> =
        fixtures::shared_cluster_handle_with;
    let _: fn(TestBootstrapConfig) -> BootstrapResult<&'static ClusterHandle> =
        test_support::shared_cluster_handle_with;

    let _: fn(MapEnv) -> BootstrapResult<&'static ClusterHandle> =
        fixtures::shared_cluster_handle_in;
    let _: fn(MapEnv) -> BootstrapResult<&'static ClusterHandle> =
        test_support::shared_cluster_handle_in;
    let _: fn(TestBootstrapConfig, MapEnv) -> BootstrapResult<&'static ClusterHandle> =
        fixtures::shared_cluster_handle_with_config_in;
    let _: fn(TestBootstrapConfig, MapEnv) -> BootstrapResult<&'static ClusterHandle> =
        test_support::shared_cluster_handle_with_config_in;
    let _: fn() -> MapEnv = fixtures::injected_env;
    let _: fn() -> MapEnv = test_support::injected_env;
    let _: fn(NoOverrides) -> MapEnv = fixtures::injected_env_with;
    let _: fn(NoOverrides) -> MapEnv = test_support::injected_env_with;
};

/// Both fixture paths resolve when rstest injects them as parameters.
///
/// `#[rstest]` turns each `#[from(path)] test_cluster: TestCluster` parameter
/// into a call on that path's fixture struct, so this compiles only when both
/// the internal and the documented path name a fixture rstest can resolve. The
/// case is `#[ignore]`d rather than run: the fixture starts a real cluster in
/// the default directories, and the resolution itself is a compile-time
/// question that building this target already answers.
#[ignore = "compile-time proof; running it would start a cluster in the default directories"]
#[rstest]
fn both_fixture_paths_resolve_as_test_parameters(
    #[from(pgtestkit::test_support::test_cluster)] old_path: TestCluster,
    #[from(pgtestkit::fixtures::test_cluster)] new_path: TestCluster,
) {
    drop(old_path);
    drop(new_path);
}
