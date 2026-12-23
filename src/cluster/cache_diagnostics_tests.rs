//! Tests for what a cache lookup says about entries it passed over.

use std::io;

use camino::Utf8PathBuf;
use postgresql_embedded::VersionReq;
use rstest::{fixture, rstest};
use tempfile::{TempDir, tempdir};

use crate::{
    ExecutionPrivileges,
    cache::{BinaryCacheConfig, test_trees::write_entry},
    cluster::cache_integration::try_use_binary_cache,
    test_support::{capture_warn_logs, dummy_settings},
};

const WHOLE: &[&str] = &["UTC", "Etc/UTC"];
const STALE: &[&str] = &["Etc/UTC"];
const OLDER: &str = "18.4.0";
const NEWER: &str = "18.7.0";

/// A temporary directory and its UTF-8 path.
#[fixture]
fn scratch() -> io::Result<(TempDir, Utf8PathBuf)> {
    let temp = tempdir()?;
    let path = Utf8PathBuf::from_path_buf(temp.path().to_path_buf())
        .map_err(|path| io::Error::other(format!("non-UTF-8 path: {}", path.display())))?;
    Ok((temp, path))
}

/// Looks up `^18` in the cache under `root`, and returns the warnings and
/// whether an entry was applied.
fn look_up(root: &Utf8PathBuf) -> (Vec<String>, bool) {
    let config = BinaryCacheConfig::with_dir(root.join("cache"));
    let mut bootstrap = dummy_settings(ExecutionPrivileges::Unprivileged);
    bootstrap.settings.installation_dir = root.join("install").into_std_path_buf();
    let range = VersionReq::parse("^18").expect("valid requirement");
    capture_warn_logs(|| try_use_binary_cache(&config, &range, &mut bootstrap))
}

#[rstest]
fn a_newer_stale_entry_passed_over_is_named(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let newer = root.join("cache").join(NEWER);
    write_entry(&root.join("cache").join(OLDER), WHOLE).expect("write whole entry");
    write_entry(&newer, STALE).expect("write stale entry");

    let (logs, applied) = look_up(&root);

    assert!(applied, "{logs:?}");
    assert!(
        root.join("install")
            .join(OLDER)
            .join("bin/postgres")
            .is_file()
    );
    assert!(
        logs.iter().any(|line| {
            line.contains("passing over a newer cached entry")
                && line.contains(newer.as_str())
                && line.contains("missing=UTC")
        }),
        "{logs:?}"
    );
}

#[rstest]
fn an_older_stale_entry_passes_without_a_warning(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    write_entry(&root.join("cache").join(OLDER), STALE).expect("write stale entry");
    write_entry(&root.join("cache").join(NEWER), WHOLE).expect("write whole entry");

    let (logs, applied) = look_up(&root);

    assert!(applied, "{logs:?}");
    assert!(logs.is_empty(), "{logs:?}");
}

#[rstest]
fn a_lookup_with_no_usable_entry_names_the_rejected_one(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    let entry = root.join("cache").join(NEWER);
    write_entry(&entry, STALE).expect("write stale entry");

    let (logs, applied) = look_up(&root);

    assert!(!applied, "{logs:?}");
    assert!(
        logs.iter().any(|line| {
            line.contains("it will be replaced")
                && line.contains(entry.as_str())
                && line.contains("missing=UTC")
        }),
        "{logs:?}"
    );
}
