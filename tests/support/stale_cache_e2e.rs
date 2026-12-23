//! Real bootstraps over stale cache entries and installations.
//!
//! These need a tree that already holds `PostgreSQL`, named by
//! `PGTESTKIT_STALE_CACHE_SEED`, so that no archive is fetched inside a test's
//! time limit. `make test-stale-cache` prepares one and runs them. Every
//! directory they change is a disposable copy.

use std::{fs, sync::Arc};

use camino::{Utf8Path, Utf8PathBuf};
use color_eyre::eyre::{Context, Result, ensure, eyre};
use pgtestkit::{TestCluster, cache::copy_from_cache};
use rstest::rstest;

use super::{
    sandbox::TestSandbox,
    serial::{ScenarioSerialGuard, serial_guard},
};

/// The names a tree extracted without hard links has lost.
const LINK_NAMES: [&str; 2] = ["share/timezone/UTC", "share/timezone/Etc/UTC"];

/// Which of the two trees lacks the names before the bootstrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stale {
    CacheEntry,
    Installation,
    Both,
}

/// The disposable trees of one scenario.
struct Trees {
    sandbox: TestSandbox,
    cache: Utf8PathBuf,
    entry: Utf8PathBuf,
    install: Utf8PathBuf,
    version: String,
}

impl Trees {
    fn seeded(stale: Stale) -> Result<Self> {
        let seed = Utf8PathBuf::from(std::env::var("PGTESTKIT_STALE_CACHE_SEED").context(
            "set PGTESTKIT_STALE_CACHE_SEED to an installed tree, or run `make test-stale-cache`",
        )?);
        let version = seed
            .file_name()
            .ok_or_else(|| eyre!("the seed path must end in a version"))?
            .to_owned();
        let sandbox = TestSandbox::new("stale-cache")?;
        sandbox.reset()?;
        let cache = sandbox.data_dir().with_file_name("binary-cache");
        let entry = cache.join(&version);
        let install = sandbox.install_dir().join(&version);
        copy_from_cache(&seed, &entry).map_err(|err| eyre!("{err}"))?;
        copy_from_cache(&seed, &install).map_err(|err| eyre!("{err}"))?;
        fs::write(entry.join(".complete"), "")?;
        if stale != Stale::Installation {
            remove_link_names(&entry)?;
        }
        if stale != Stale::CacheEntry {
            remove_link_names(&install)?;
        }
        Ok(Self {
            sandbox,
            cache,
            entry,
            install,
            version,
        })
    }

    /// Bootstraps a cluster pinned to the seed's version over these trees.
    fn bootstrap<R>(&self, then: impl FnOnce(&pgtestkit::ClusterHandle) -> Result<R>) -> Result<R> {
        let mut vars = self.sandbox.env_without_timezone();
        vars.push((
            "PG_VERSION_REQ".into(),
            Some(format!("={}", self.version).into()),
        ));
        vars.push((
            "PG_BINARY_CACHE_DIR".into(),
            Some(self.cache.as_str().into()),
        ));
        self.sandbox.with_env(vars, |env| {
            let (handle, guard) =
                TestCluster::new_split_with_env(Arc::new(env)).map_err(|err| eyre!("{err:?}"))?;
            let outcome = then(&handle);
            drop(guard);
            outcome
        })
    }
}

fn remove_link_names(tree: &Utf8Path) -> Result<()> {
    for name in LINK_NAMES {
        fs::remove_file(tree.join(name)).with_context(|| format!("remove {name} from {tree}"))?;
    }
    Ok(())
}

/// A Diesel connection accepts UTC, and the stale tree has been made whole.
#[rstest]
#[case::repaired_from_the_installation(Stale::CacheEntry)]
#[case::repaired_from_the_cache(Stale::Installation)]
#[ignore = "needs a seeded tree; run `make test-stale-cache`"]
fn a_stale_tree_is_repaired_and_utc_is_accepted(
    serial_guard: ScenarioSerialGuard,
    #[case] stale: Stale,
) -> Result<()> {
    let trees = Trees::seeded(stale)?;

    trees.bootstrap(super::verify_every_zone)?;

    for tree in [&trees.entry, &trees.install] {
        for name in LINK_NAMES {
            ensure!(tree.join(name).is_file(), "{tree} still lacks {name}");
        }
    }
    drop(serial_guard);
    Ok(())
}

#[rstest]
#[ignore = "needs a seeded tree; run `make test-stale-cache`"]
fn a_stale_installation_with_no_good_entry_is_refused(
    serial_guard: ScenarioSerialGuard,
) -> Result<()> {
    let trees = Trees::seeded(Stale::Both)?;

    let Err(err) = trees.bootstrap(|_| Ok(())) else {
        return Err(eyre!("a stale installation was started"));
    };

    let text = format!("{err:?}");
    ensure!(text.contains(trees.install.as_str()), "{text}");
    for advice in [
        "stop any server",
        "move out any data directory",
        ".pgpass",
        "delete that directory",
    ] {
        ensure!(text.contains(advice), "no {advice:?} in {text}");
    }
    ensure!(
        trees.install.join("bin/postgres").is_file(),
        "it was removed"
    );
    drop(serial_guard);
    Ok(())
}
