//! Metrics recorded by the extension hook's terminal outcome.

use std::sync::Arc;

use color_eyre::eyre::{Result, ensure, eyre};
use rstest::rstest;
use serial_test::serial;

#[cfg(target_os = "linux")]
use super::extension_fixtures::preflight_failing_case;
use super::{
    extension_fixtures::{
        failing_bootstrap,
        lifecycle_case,
        no_extension_bootstrap,
        ordering_bootstrap,
    },
    *,
};
use crate::{
    extensions::tests::metrics_capture::{MetricsCapture, hook_outcomes, metrics_capture},
    observability::ExtensionHookOutcomeMetric,
};

/// How one hook case drives the lifecycle.
#[derive(Debug, Clone, Copy)]
enum HookCase {
    /// The hook installs a configured request successfully.
    Installed,
    /// The synchronous lifecycle fails on a broken manifest.
    FailingSync,
    /// The setup-only lifecycle fails on a broken manifest.
    FailingSetupOnly,
    /// No extensions are declared, so the hook is inert.
    NoExtensions,
}

/// Drives the lifecycle each case names.
fn drive_hook_case(case: HookCase, paths: &RootSetupPaths) -> Result<()> {
    match case {
        HookCase::Installed => {
            let staged = lifecycle_case(paths, ordering_bootstrap)?;
            start_postgres(
                &staged.runtime,
                staged.bootstrap,
                &staged.env_vars,
                &staged.cache_config,
            )?;
            Ok(())
        }
        HookCase::FailingSync => {
            let staged = lifecycle_case(paths, failing_bootstrap)?;
            start_postgres(
                &staged.runtime,
                staged.bootstrap,
                &staged.env_vars,
                &staged.cache_config,
            )
            .err()
            .ok_or_else(|| eyre!("a broken manifest must fail the hook"))?;
            Ok(())
        }
        HookCase::FailingSetupOnly => {
            let staged = lifecycle_case(paths, failing_bootstrap)?;
            setup_lifecycle(
                &staged.runtime,
                staged.bootstrap,
                &staged.env_vars,
                &staged.cache_config,
            )
            .err()
            .ok_or_else(|| eyre!("a broken manifest must fail the setup-only hook"))?;
            Ok(())
        }
        HookCase::NoExtensions => {
            let staged = lifecycle_case(paths, no_extension_bootstrap)?;
            start_postgres(
                &staged.runtime,
                staged.bootstrap,
                &staged.env_vars,
                &staged.cache_config,
            )?;
            Ok(())
        }
    }
}

/// Every configured hook records exactly one terminal outcome, and an inert
/// hook records none.
#[rstest]
#[serial(worker_hook)]
#[serial(metrics_recorder)]
#[case::installed(HookCase::Installed, Some(ExtensionHookOutcomeMetric::Installed))]
#[case::failing_sync(
    HookCase::FailingSync,
    Some(ExtensionHookOutcomeMetric::ManifestInvalid)
)]
#[case::failing_setup_only(
    HookCase::FailingSetupOnly,
    Some(ExtensionHookOutcomeMetric::ManifestInvalid)
)]
#[case::no_extensions(HookCase::NoExtensions, None)]
fn hook_terminal_metrics_record_once(
    #[from(root_setup_paths)] root_setup_paths_res: Result<Arc<RootSetupPaths>>,
    #[from(metrics_capture)] capture: MetricsCapture,
    #[case] case: HookCase,
    #[case] expected: Option<ExtensionHookOutcomeMetric>,
) -> Result<()> {
    let paths = root_setup_paths_res?;
    drive_hook_case(case, &paths)?;
    let outcomes = hook_outcomes(&capture.drain());
    if let Some(want) = expected {
        ensure!(
            outcomes == [want],
            "expected one {want:?} terminal, got {outcomes:?}"
        );
    } else {
        ensure!(
            outcomes.is_empty(),
            "an inert hook records no terminal, got {outcomes:?}"
        );
    }
    Ok(())
}

/// A staged executable the preflight cannot check records `OtherFailure`,
/// rather than leaving the configured hook silent.
#[cfg(target_os = "linux")]
#[rstest]
#[serial(worker_hook)]
#[serial(metrics_recorder)]
fn a_preflight_failure_records_other_failure(
    #[from(root_setup_paths)] root_setup_paths_res: Result<Arc<RootSetupPaths>>,
    #[from(metrics_capture)] capture: MetricsCapture,
) -> Result<()> {
    let paths = root_setup_paths_res?;
    let staged = preflight_failing_case(&paths, ordering_bootstrap)?;
    start_postgres(
        &staged.runtime,
        staged.bootstrap,
        &staged.env_vars,
        &staged.cache_config,
    )
    .err()
    .ok_or_else(|| eyre!("an uncheckable staged executable must fail the hook"))?;
    ensure!(
        hook_outcomes(&capture.drain()) == [ExtensionHookOutcomeMetric::OtherFailure],
        "a preflight failure is recorded as OtherFailure"
    );
    Ok(())
}

/// The asynchronous lifecycle records the same preflight failure.
#[cfg(all(target_os = "linux", feature = "async-api"))]
#[rstest]
#[serial(worker_hook)]
#[serial(metrics_recorder)]
fn a_preflight_failure_in_the_async_lifecycle_records_other_failure(
    #[from(root_setup_paths)] root_setup_paths_res: Result<Arc<RootSetupPaths>>,
    #[from(metrics_capture)] capture: MetricsCapture,
) -> Result<()> {
    let paths = root_setup_paths_res?;
    let staged = preflight_failing_case(&paths, ordering_bootstrap)?;
    staged
        .runtime
        .block_on(start_postgres_async(
            staged.bootstrap,
            &staged.env_vars,
            &staged.cache_config,
        ))
        .err()
        .ok_or_else(|| eyre!("an uncheckable staged executable must fail the async hook"))?;
    ensure!(
        hook_outcomes(&capture.drain()) == [ExtensionHookOutcomeMetric::OtherFailure],
        "an async preflight failure is recorded as OtherFailure"
    );
    Ok(())
}

/// The asynchronous lifecycle records the same terminal outcome.
#[cfg(feature = "async-api")]
#[rstest]
#[serial(worker_hook)]
#[serial(metrics_recorder)]
fn a_failing_async_hook_records_one_manifest_invalid_metric(
    #[from(root_setup_paths)] root_setup_paths_res: Result<Arc<RootSetupPaths>>,
    #[from(metrics_capture)] capture: MetricsCapture,
) -> Result<()> {
    let paths = root_setup_paths_res?;
    let case = lifecycle_case(&paths, failing_bootstrap)?;
    case.runtime
        .block_on(start_postgres_async(
            case.bootstrap,
            &case.env_vars,
            &case.cache_config,
        ))
        .err()
        .ok_or_else(|| eyre!("a broken manifest must fail the async hook"))?;
    ensure!(
        hook_outcomes(&capture.drain()) == [ExtensionHookOutcomeMetric::ManifestInvalid],
        "the async hook records the kind that ended it"
    );
    Ok(())
}
