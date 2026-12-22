//! Records what the shared cluster's bootstrap read from its environment.
//!
//! The supported `fixtures::*_in` helpers promise never to hand back a cluster
//! built from different values. Rather than keep a list of the variables
//! bootstrap reads, which could drift from the code, the singleton wraps the
//! first initialization's environment and notes each lookup made through it.
//!
//! Recorded values can be secret, so nothing here prints them: errors name
//! variables only, and no type that holds values derives `Debug`.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fmt,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use camino::Utf8PathBuf;
use ortho_config::{EnvSource, MapEnv, ScanEnvSource};

use crate::{
    PgEnvCfg,
    bootstrap::{ConfigSource, discover_worker_from_path_with_env},
    error::{BootstrapError, BootstrapResult},
};

/// Compared through the worker it resolves to, not through its text.
const SEARCH_PATH: &str = "PATH";

/// An environment source that remembers each lookup and the value it returned.
pub(super) struct RecordingEnv {
    inner: MapEnv,
    reads: Mutex<BTreeMap<String, Option<OsString>>>,
}

impl RecordingEnv {
    pub(super) const fn new(inner: MapEnv) -> Self {
        Self {
            inner,
            reads: Mutex::new(BTreeMap::new()),
        }
    }
}

impl fmt::Debug for RecordingEnv {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RecordingEnv { .. }")
    }
}

impl EnvSource for RecordingEnv {
    fn get(&self, key: &str) -> Option<OsString> {
        let value = self.inner.get(key);
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.to_owned())
            .or_insert_with(|| value.clone());
        value
    }

    fn home_fallback(&self) -> Option<PathBuf> { self.inner.home_fallback() }

    fn current_dir(&self) -> std::io::Result<PathBuf> { self.inner.current_dir() }

    fn config_dir_fallback(&self) -> Option<PathBuf> { self.inner.config_dir_fallback() }
}

impl ScanEnvSource for RecordingEnv {
    // The scan feeds `PgEnvCfg`, which is compared as loaded instead: that
    // counts only the `PG_*` settings bootstrap recognizes.
    fn scan(&self) -> Vec<(OsString, OsString)> { self.inner.scan() }
}

/// What the first initialization took from its environment.
pub(super) struct CapturedEnv {
    reads: BTreeMap<String, Option<OsString>>,
    /// The `PG_*` configuration, for a first call that loaded it from the
    /// environment. `None` when the first call supplied an explicit one.
    config: Option<LoadedConfig>,
    /// What searching `PATH` gave, for when bootstrap read it.
    search: PathSearch,
}

/// The outcome of loading the `PG_*` configuration.
#[derive(PartialEq)]
enum LoadedConfig {
    Loaded(Box<PgEnvCfg>),
    /// The load failed. The settings it was given are kept, because different
    /// values can fail with the same message.
    Failed(BTreeMap<String, OsString>),
}

/// The outcome of looking for a worker on a source's `PATH`.
#[derive(PartialEq, Eq)]
enum PathSearch {
    /// The search ran, finding a worker or none.
    Ran(Option<Utf8PathBuf>),
    /// `PATH` could not be searched. Its text is kept, so that only the same
    /// unusable value counts as the same outcome.
    Unusable(Option<OsString>),
}

/// How a later environment differs from the captured one.
#[derive(Default)]
struct Differences {
    /// Variables with a different effect.
    names: BTreeSet<String>,
    /// The `PG_*` configuration loads differ with no setting to name, because
    /// one of them failed.
    loads: bool,
}

impl Differences {
    /// Describes the differences for an error, or `None` if there are none.
    fn describe(self) -> Option<String> {
        let mut described = Vec::from_iter(self.names);
        if self.loads {
            described.push("the PG_* configuration (the loads differ)".to_owned());
        }
        (!described.is_empty()).then(|| described.join(", "))
    }
}

impl CapturedEnv {
    /// Captures what `recorder` saw whilst initializing from `source`.
    ///
    /// `selected_worker` is the worker a successful bootstrap chose. A failed
    /// one reports none, so `PATH` is then searched again.
    pub(super) fn new(
        source: &ConfigSource,
        recorder: &RecordingEnv,
        selected_worker: Option<&Utf8PathBuf>,
    ) -> Self {
        let reads = recorder
            .reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Self {
            reads,
            config: matches!(source, ConfigSource::Ambient).then(|| load_config(&recorder.inner)),
            search: selected_worker.map_or_else(
                || search_path(&recorder.inner),
                |worker| PathSearch::Ran(Some(worker.clone())),
            ),
        }
    }

    /// Rejects `env` if bootstrap would have read something different from it.
    ///
    /// `failed` says whether the cached result is a failure, so that a conflict
    /// does not hide it.
    pub(super) fn ensure_matches(
        &self,
        requested: &ConfigSource,
        env: &MapEnv,
        failed: bool,
    ) -> BootstrapResult<()> {
        let complaint = if matches!(requested, ConfigSource::Ambient) && self.config.is_none() {
            "shared cluster was initialized from an explicit configuration; pass that \
             configuration to shared_cluster_handle_with_config_in, or use a separate process"
                .to_owned()
        } else {
            let Some(differences) = self.differences(env).describe() else {
                return Ok(());
            };
            format!(
                "shared cluster was already initialized with different environment values for \
                 {differences}; pass the same values or use a separate process"
            )
        };
        let history = if failed {
            "; the first initialization attempt failed"
        } else {
            ""
        };
        Err(BootstrapError::from(color_eyre::eyre::eyre!(
            "{complaint}{history}"
        )))
    }

    /// Finds the variables whose effect in `env` differs from the capture.
    fn differences(&self, env: &MapEnv) -> Differences {
        let mut differences = Differences {
            names: self
                .reads
                .iter()
                .filter(|(key, value)| {
                    if key.as_str() == SEARCH_PATH {
                        search_path(env) != self.search
                    } else {
                        env.get(key) != **value
                    }
                })
                .map(|(key, _)| key.clone())
                .collect(),
            loads: false,
        };
        if let Some(captured) = &self.config {
            compare_configs(captured, &load_config(env), &mut differences);
        }
        differences
    }
}

fn load_config(env: &MapEnv) -> LoadedConfig {
    PgEnvCfg::load_with_env(Arc::new(env.clone())).map_or_else(
        |_| LoadedConfig::Failed(setting_inputs(env)),
        |config| LoadedConfig::Loaded(Box::new(config)),
    )
}

/// The values `env` gives for the names `PgEnvCfg` recognizes.
fn setting_inputs(env: &MapEnv) -> BTreeMap<String, OsString> {
    let recognized = settings_of(&PgEnvCfg::default());
    env.scan()
        .into_iter()
        .filter_map(|(name, value)| Some((name.into_string().ok()?.to_ascii_uppercase(), value)))
        .filter(|(name, _)| recognized.contains_key(name))
        .collect()
}

/// The configuration's fields, under the names of their variables.
fn settings_of(config: &PgEnvCfg) -> BTreeMap<String, serde_json::Value> {
    serde_json::to_value(config)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|(field, value)| (format!("PG_{}", field.to_ascii_uppercase()), value))
        .collect()
}

fn search_path(env: &MapEnv) -> PathSearch {
    discover_worker_from_path_with_env(env).map_or_else(
        |_| PathSearch::Unusable(env.get(SEARCH_PATH)),
        PathSearch::Ran,
    )
}

/// Adds the `PG_*` settings that differ between two loaded configurations.
fn compare_configs(
    captured: &LoadedConfig,
    requested: &LoadedConfig,
    differences: &mut Differences,
) {
    if captured == requested {
        return;
    }
    let names = match (captured, requested) {
        (LoadedConfig::Loaded(before), LoadedConfig::Loaded(after)) => {
            differing_names(&settings_of(before), &settings_of(after))
        }
        (LoadedConfig::Failed(before), LoadedConfig::Failed(after)) => {
            differing_names(before, after)
        }
        _ => Vec::new(),
    };
    // The loads differ, so finding nothing to name must never read as a match.
    differences.loads = names.is_empty();
    differences.names.extend(names);
}

/// The names whose values differ, including those only one side has.
fn differing_names<V: PartialEq>(
    before: &BTreeMap<String, V>,
    after: &BTreeMap<String, V>,
) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .filter(|name| before.get(*name) != after.get(*name))
        .cloned()
        .collect()
}

#[cfg(test)]
#[path = "shared_env_tests.rs"]
mod tests;
