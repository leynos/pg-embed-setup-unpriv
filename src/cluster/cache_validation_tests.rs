//! Tests for what a bootstrap does about incomplete trees.

use std::{
    fs,
    io,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use camino::{Utf8Path, Utf8PathBuf};
use color_eyre::eyre::eyre;
use postgresql_embedded::VersionReq;
use rstest::{fixture, rstest};
use tempfile::{TempDir, tempdir};

use super::{InstallOrigin, accept_extracted_tree, inspect_install, record_extracted_tree};
#[cfg(unix)]
use crate::cache::unreadable::Sealed;
use crate::{
    ExecutionPrivileges,
    TestBootstrapSettings,
    cache::{
        BinaryCacheConfig,
        find_rejected_entry,
        missing_timezone_file,
        test_trees::{write_entry, write_tree},
    },
    cluster::{
        cache_diagnostics::note_rejected_entry,
        cache_integration::{try_populate_binary_cache, try_use_binary_cache},
        extension_hook::{PostSetup, populate_cache_on_miss},
        setup_lock::InstallLock,
    },
    error::BootstrapError,
    test_support::{capture_warn_logs, dummy_settings, hash_directory},
};

const WHOLE: &[&str] = &["UTC", "Etc/UTC"];
const VERSION: &str = "18.7.0";
/// Enough files that a copy takes long enough to overlap the repair.
const FILLER_FILES: usize = 100;

/// A temporary directory and its UTF-8 path.
#[fixture]
fn scratch() -> io::Result<(TempDir, Utf8PathBuf)> {
    let temp = tempdir()?;
    let path = Utf8PathBuf::from_path_buf(temp.path().to_path_buf())
        .map_err(|path| io::Error::other(format!("non-UTF-8 path: {}", path.display())))?;
    Ok((temp, path))
}

/// Settings pinned to [`VERSION`] that install under `install_dir`.
fn settings_at(install_dir: &Utf8Path) -> TestBootstrapSettings {
    let mut bootstrap = dummy_settings(ExecutionPrivileges::Unprivileged);
    bootstrap.settings.installation_dir = install_dir.as_std_path().to_path_buf();
    bootstrap.settings.version = exact();
    bootstrap.settings.trust_installation_dir = false;
    bootstrap
}

fn exact() -> VersionReq { VersionReq::parse("=18.7.0").expect("valid requirement") }

#[rstest]
fn a_stale_installation_is_refused_and_left_alone(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let tree = root.join(VERSION);
    write_tree(&tree, &["Etc/UTC"]).expect("write tree");

    let err = inspect_install(&settings_at(&root), false).expect_err("a stale tree");

    let text = format!("{err:?}");
    assert!(text.contains(tree.as_str()), "{text}");
    assert!(text.contains("share/timezone/UTC"), "{text}");
    assert!(text.contains("data directory"), "{text}");
    assert!(text.contains(".pgpass"), "{text}");
    assert!(tree.join("bin/postgres").is_file());
    assert!(tree.join("share/timezone/Etc/UTC").is_file());
}

fn judge(cache: &Utf8Path) { drop(missing_timezone_file(&cache.join(VERSION))); }

fn inspect(cache: &Utf8Path) { drop(inspect_install(&settings_at(cache), false)); }

fn find_rejected(cache: &Utf8Path) { drop(find_rejected_entry(cache, &exact())); }

#[rstest]
fn a_query_leaves_the_tree_unchanged(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
    #[values(judge, inspect, find_rejected)] query: fn(&Utf8Path),
    #[values(WHOLE, &["Etc/UTC"])] zones: &[&str],
) {
    let (_temp, root) = scratch.expect("scratch directory");
    write_entry(&root.join(VERSION), zones).expect("write entry");
    let before = hash_directory(&root).expect("hash the tree");

    query(&root);

    assert_eq!(hash_directory(&root).expect("hash the tree"), before);
}

#[rstest]
fn a_note_that_cannot_be_written_only_warns(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");

    let (logs, ()) = capture_warn_logs(|| record_extracted_tree(&root.join("absent")));

    assert!(
        logs.iter()
            .any(|line| line.contains("failed to record the extraction")),
        "{logs:?}"
    );
}

#[cfg(unix)]
#[rstest]
fn an_unreadable_installation_is_reported_without_advising_deletion(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    let tree = root.join(VERSION);
    write_tree(&tree, WHOLE).expect("write tree");
    // Root reads it regardless, which leaves nothing to test.
    let Some(_sealed) = Sealed::zones_of(&tree).expect("seal the zones") else {
        return;
    };

    let err = inspect_install(&settings_at(&root), false).expect_err("an unreadable tree");

    let text = format!("{err:?}");
    assert!(text.contains(tree.as_str()), "{text}");
    assert!(text.contains("Permission denied"), "{text}");
    assert!(!text.contains("delete"), "{text}");
    assert!(!text.contains("is missing"), "{text}");
}

#[rstest]
#[case::nothing_installed(None, false, InstallOrigin::Extracted)]
#[case::a_whole_tree(Some(WHOLE), false, InstallOrigin::Reused)]
#[case::copied_from_the_cache(Some(WHOLE), true, InstallOrigin::Reused)]
fn the_origin_of_the_installation_is_recorded(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
    #[case] zones: Option<&[&str]>,
    #[case] cache_hit: bool,
    #[case] expected: InstallOrigin,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    if let Some(present) = zones {
        write_tree(&root.join(VERSION), present).expect("write tree");
    }

    let origin = inspect_install(&settings_at(&root), cache_hit).expect("acceptable");

    assert_eq!(origin, expected);
}

/// An archive that lacks the files itself must not be fetched on every run.
#[rstest]
fn a_fresh_extraction_is_accepted_and_cached(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let install = root.join("install");
    let tree = install.join(VERSION);
    write_tree(&tree, &[]).expect("write tree");
    let config = BinaryCacheConfig::with_dir(root.join("cache"));

    let (logs, ()) = capture_warn_logs(|| {
        populate_after_miss(&config, &settings_at(&install), InstallOrigin::Extracted);
    });

    assert!(
        logs.iter().any(|line| {
            line.contains("the extracted archive lacks a time zone file")
                && line.contains(tree.as_str())
                && line.contains("missing=UTC")
        }),
        "{logs:?}"
    );
    let mut next = settings_at(&root.join("next"));
    assert!(try_use_binary_cache(&config, &exact(), &mut next));
    assert!(matches!(missing_timezone_file(&tree), Ok(None)));
}

#[rstest]
fn a_reused_stale_tree_is_neither_accepted_nor_cached(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let install = root.join("install");
    write_tree(&install.join(VERSION), &[]).expect("write tree");
    let config = BinaryCacheConfig::with_dir(root.join("cache"));

    populate_after_miss(&config, &settings_at(&install), InstallOrigin::Reused);

    assert!(!root.join("cache").join(VERSION).join(".complete").exists());
}

#[rstest]
fn accepting_a_whole_tree_records_nothing(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let tree = root.join(VERSION);
    write_tree(&tree, WHOLE).expect("write tree");

    accept_extracted_tree(&settings_at(&root).settings);

    assert!(!tree.join(crate::cache::FRESH_EXTRACTION_MARKER).exists());
}

/// Without a network the download error alone would not say why the cache was
/// passed over.
#[rstest]
#[case::nothing_installed(false, true)]
#[case::a_tree_already_installed(true, false)]
fn a_failed_fetch_names_the_rejected_entry(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
    #[case] installed: bool,
    #[case] named: bool,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    let cache = root.join("cache");
    let install = root.join("install");
    if installed {
        write_tree(&install.join(VERSION), WHOLE).expect("write installation");
    }
    write_entry(&cache.join(VERSION), &["Etc/UTC"]).expect("write entry");
    let config = BinaryCacheConfig::with_dir(cache.clone());
    let offline = BootstrapError::from(eyre!("failed to resolve github.com"));

    let settings = settings_at(&install).settings;
    let err = note_rejected_entry(&config, &exact(), &settings, offline);

    let text = format!("{err:?}");
    assert!(text.contains("failed to resolve github.com"), "{text}");
    assert_eq!(text.contains(cache.join(VERSION).as_str()), named, "{text}");
    assert_eq!(text.contains("share/timezone/UTC"), named, "{text}");
}

/// Runs the post-setup population a lifecycle runs after a cache miss.
fn populate_after_miss(
    config: &BinaryCacheConfig,
    bootstrap: &TestBootstrapSettings,
    origin: InstallOrigin,
) {
    let post = PostSetup {
        cache_config: config,
        cache_hit: false,
        origin,
        install_lock: InstallLock::Held,
    };
    populate_cache_on_miss(post, bootstrap);
}

/// Looks the entry up until it hits, and returns the copied tree. A miss after
/// `repaired` was set is a failure.
fn read_until_hit(
    config: &BinaryCacheConfig,
    root: &Utf8Path,
    repaired: &AtomicBool,
) -> Utf8PathBuf {
    let mut attempt = 0_u32;
    loop {
        attempt += 1;
        // Read first: a miss after the repair finished is a bug.
        let was_repaired = repaired.load(Ordering::SeqCst);
        let target = root.join(format!("{attempt}"));
        if try_use_binary_cache(config, &exact(), &mut settings_at(&target)) {
            return target.join(VERSION);
        }
        assert!(!was_repaired, "the repaired entry was missed");
        // Paces the polling; the flag decides when to give up.
        thread::sleep(Duration::from_millis(2));
    }
}

/// Asserts that `tree` holds the zone files and every filler file.
fn assert_whole_copy(tree: &Utf8Path) {
    assert!(matches!(missing_timezone_file(tree), Ok(None)));
    for index in 0..FILLER_FILES {
        let filler = tree.join(format!("bin/tool{index}"));
        assert!(filler.is_file(), "missing {filler}");
    }
}

/// A reader that overlaps a repair misses or gets the whole tree, because the
/// completion marker goes in last. This does not test the shared lock.
#[rstest]
fn readers_overlapping_a_repair_never_copy_a_partial_tree(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    let fresh = root.join("fresh");
    write_tree(&fresh.join(VERSION), WHOLE).expect("write fresh tree");
    for index in 0..FILLER_FILES {
        fs::write(fresh.join(VERSION).join(format!("bin/tool{index}")), "tool")
            .expect("write filler");
    }
    let cache = root.join("cache");
    write_entry(&cache.join(VERSION), &["Etc/UTC"]).expect("write stale entry");
    let config = BinaryCacheConfig::with_dir(cache);

    let repaired = AtomicBool::new(false);
    thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|reader| {
                let (root_dir, cache_config, is_repaired) = (&root, &config, &repaired);
                scope.spawn(move || {
                    read_until_hit(
                        cache_config,
                        &root_dir.join(format!("{reader}")),
                        is_repaired,
                    )
                })
            })
            .collect();

        try_populate_binary_cache(&config, &settings_at(&fresh).settings);
        repaired.store(true, Ordering::SeqCst);

        for handle in readers {
            assert_whole_copy(&handle.join().expect("reader thread"));
        }
    });
}
