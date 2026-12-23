//! Tests for cache entries and trees whose time zone files are incomplete.

use std::{fs, io};

#[cfg(unix)]
use camino::Utf8Path;
use camino::Utf8PathBuf;
use postgresql_embedded::VersionReq;
use rstest::{fixture, rstest};
use tempfile::{TempDir, tempdir};

#[cfg(unix)]
use super::unreadable::Sealed;
use super::{
    test_trees::{write_entry, write_tree},
    *,
};

/// Both sentinel zones, as a whole tree holds them.
const WHOLE: &[&str] = &["UTC", "Etc/UTC"];

/// A temporary directory and its UTF-8 path.
#[fixture]
fn scratch() -> io::Result<(TempDir, Utf8PathBuf)> {
    let temp = tempdir()?;
    let path = Utf8PathBuf::from_path_buf(temp.path().to_path_buf())
        .map_err(|path| io::Error::other(format!("non-UTF-8 path: {}", path.display())))?;
    Ok((temp, path))
}

/// Returns whether both sentinel zones resolve under `tree`.
#[cfg(unix)]
fn is_whole(tree: &Utf8Path) -> bool {
    WHOLE
        .iter()
        .all(|zone| tree.join("share/timezone").join(zone).is_file())
}

#[rstest]
#[case::whole(WHOLE, None)]
#[case::without_utc(&["Etc/UTC"], Some("UTC"))]
#[case::without_etc_utc(&["UTC"], Some("Etc/UTC"))]
#[case::without_either(&[], Some("UTC"))]
fn a_tree_is_judged_by_both_names(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
    #[case] zones: &[&str],
    #[case] missing: Option<&str>,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    write_tree(&root, zones).expect("write tree");

    assert_eq!(missing_timezone_file(&root).expect("readable"), missing);
}

/// Archives built to use the host's zone database carry no directory.
#[rstest]
fn a_tree_without_zone_data_of_its_own_passes(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");

    assert_eq!(missing_timezone_file(&root).expect("readable"), None);
}

#[rstest]
fn a_tree_recorded_as_freshly_extracted_passes(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    write_tree(&root, &[]).expect("write tree");
    fs::write(root.join(FRESH_EXTRACTION_MARKER), "").expect("write marker");

    assert_eq!(missing_timezone_file(&root).expect("readable"), None);
}

#[rstest]
fn a_stale_entry_is_a_miss_for_an_exact_and_a_range_lookup(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
) {
    let (_temp, cache) = scratch.expect("scratch directory");
    write_entry(&cache.join("18.4.0"), WHOLE).expect("write entry");
    write_entry(&cache.join("18.7.0"), &["Etc/UTC"]).expect("write entry");
    let range = VersionReq::parse("^18").expect("valid requirement");

    assert!(matches!(
        check_cache(&cache, "18.7.0"),
        CacheLookupResult::Miss
    ));
    let (version, _) = find_matching_cached_version(&cache, &range).expect("the older entry");
    assert_eq!(version, "18.4.0");
    let rejected = find_rejected_entry(&cache, &range).expect("the stale entry");
    assert_eq!(rejected.path, cache.join("18.7.0"));
    assert_eq!(rejected.missing, "UTC");
}

/// An entry that cannot be read is not served, and not rewritten either.
#[cfg(unix)]
#[rstest]
fn an_unreadable_entry_is_neither_served_nor_repaired(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let source = root.join("source");
    write_tree(&source, WHOLE).expect("write source");
    let cache = root.join("cache");
    let entry = cache.join("18.7.0");
    write_entry(&entry, WHOLE).expect("write entry");
    // Root reads it regardless, which leaves nothing to test.
    let Some(_sealed) = Sealed::zones_of(&entry).expect("seal the zones") else {
        return;
    };
    let range = VersionReq::parse("^18").expect("valid requirement");

    assert!(matches!(
        check_cache(&cache, "18.7.0"),
        CacheLookupResult::Miss
    ));
    assert!(find_rejected_entry(&cache, &range).is_none());
    let err = populate_cache(&source, &cache, "18.7.0").expect_err("an unreadable entry");

    assert!(format!("{err:?}").contains("Permission denied"), "{err:?}");
    assert!(entry.join(".complete").exists());
}

#[rstest]
fn populating_refuses_a_stale_source(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let source = root.join("install");
    let cache = root.join("cache");
    write_tree(&source, &["Etc/UTC"]).expect("write tree");

    let err = populate_cache(&source, &cache, "18.7.0").expect_err("a stale source");

    assert!(format!("{err:?}").contains("share/timezone/UTC"), "{err:?}");
    assert!(!cache.join("18.7.0").exists());
}

/// A destination zone that is a symlink, to a file or to nothing, is replaced;
/// what it pointed at is left alone.
#[cfg(unix)]
#[rstest]
fn a_symlink_in_the_destination_is_replaced_not_written_through(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
    #[values(true, false)] dangling: bool,
    #[values("repair_cache_entry", "copy_into_installation")] operation: &str,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    let source = root.join("source");
    write_tree(&source, WHOLE).expect("write source");
    let cache = root.join("cache");
    let target = if operation == "repair_cache_entry" {
        cache.join("18.7.0")
    } else {
        root.join("install")
    };
    write_entry(&target, &["Etc/UTC"]).expect("write target");
    let outside = root.join("outside");
    if !dangling {
        fs::write(&outside, "keep").expect("write outside file");
    }
    std::os::unix::fs::symlink(&outside, target.join("share/timezone/UTC")).expect("symlink");

    if operation == "repair_cache_entry" {
        populate_cache(&source, &cache, "18.7.0").expect("repair");
    } else {
        copy_from_cache(&source, &target).expect("copy");
    }

    let zone = target.join("share/timezone/UTC");
    assert!(fs::symlink_metadata(&zone).expect("zone").is_file());
    assert!(is_whole(&target));
    let kept = fs::read_to_string(&outside).ok();
    assert_eq!(kept.as_deref(), (!dangling).then_some("keep"));
}

/// A directory symlink in the destination is replaced by a real directory.
#[cfg(unix)]
#[rstest]
fn a_symlinked_directory_in_the_destination_is_replaced(
    scratch: io::Result<(TempDir, Utf8PathBuf)>,
) {
    let (_temp, root) = scratch.expect("scratch directory");
    let source = root.join("source");
    write_tree(&source, WHOLE).expect("write source");
    let target = root.join("install");
    fs::create_dir_all(target.join("share")).expect("create share");
    let outside = root.join("outside");
    fs::create_dir(&outside).expect("create outside");
    let zones = target.join("share/timezone");
    std::os::unix::fs::symlink(&outside, &zones).expect("symlink");

    copy_from_cache(&source, &target).expect("copy");

    assert!(fs::symlink_metadata(&zones).expect("zones").is_dir());
    assert!(is_whole(&target));
    assert_eq!(fs::read_dir(&outside).expect("outside").count(), 0);
}

/// A copied marker could vouch for a repair that was then interrupted.
#[rstest]
fn a_copy_never_carries_the_completion_marker(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    write_entry(&root.join("source"), WHOLE).expect("write source");

    copy_from_cache(&root.join("source"), &root.join("copy")).expect("copy");

    assert!(!root.join("copy/.complete").exists());
}

/// A repair that cannot finish leaves no marker behind to vouch for it.
#[cfg(unix)]
#[rstest]
fn a_failed_repair_leaves_the_entry_unmarked(scratch: io::Result<(TempDir, Utf8PathBuf)>) {
    let (_temp, root) = scratch.expect("scratch directory");
    let source = root.join("source");
    write_tree(&source, WHOLE).expect("write source");
    let entry = root.join("cache/18.7.0");
    write_entry(&entry, &["Etc/UTC"]).expect("write entry");
    // A directory where a file belongs stops the copy part of the way.
    fs::create_dir(entry.join("share/timezone/UTC")).expect("block the copy");

    populate_cache(&source, &root.join("cache"), "18.7.0").expect_err("a blocked copy");

    assert!(!entry.join(".complete").exists());
}
