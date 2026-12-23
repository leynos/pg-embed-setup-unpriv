//! Admission check for an extracted `PostgreSQL` tree.
//!
//! Releases of this library before 0.7.0 extracted archives without their tar
//! hard links, which left `share/timezone` without most of its zone names, and
//! the completion marker of such a cache entry still says it is whole. This
//! check is what tells the two apart. It applies to a cache entry and to an
//! installation directory alike.

use std::{fs, io};

use camino::Utf8Path;

/// File recording that this library saw the tree extracted and found it failing
/// the check, so the archive itself is like that and another copy would be too.
///
/// It lives inside the tree, so it travels with it into and out of the cache.
/// No genuine archive surveyed needs it.
pub(crate) const FRESH_EXTRACTION_MARKER: &str = ".pgtestkit-extracted";

/// Zone names a whole tree must resolve.
///
/// Which of the hard-linked names holds the bytes varies between archives, so a
/// tree without its links can keep one of these, but never both.
const SENTINEL_ZONES: [&str; 2] = ["UTC", "Etc/UTC"];

/// Returns the first zone file missing from `tree`, relative to
/// `share/timezone`, or `None` when the tree is acceptable.
///
/// A tree without `share/timezone` uses the host's zone database and passes, as
/// does one recorded in [`FRESH_EXTRACTION_MARKER`]. A dangling symlink counts
/// as missing.
///
/// # Errors
///
/// Fails when the tree cannot be read, for instance for want of permission.
/// That says nothing about what it holds, so a caller must not treat it as
/// missing files.
///
/// # Examples
///
/// ```ignore
/// // `share/timezone` holds `Etc/UTC` but no `UTC`.
/// assert_eq!(missing_timezone_file(stale_tree)?, Some("UTC"));
/// // Both names resolve.
/// assert_eq!(missing_timezone_file(whole_tree)?, None);
/// ```
pub(crate) fn missing_timezone_file(tree: &Utf8Path) -> io::Result<Option<&'static str>> {
    let zones = tree.join("share/timezone");
    let has_zones = find_metadata(&zones)?.is_some_and(|found| found.is_dir());
    if !has_zones || find_metadata(&tree.join(FRESH_EXTRACTION_MARKER))?.is_some() {
        return Ok(None);
    }
    for zone in SENTINEL_ZONES {
        if !find_metadata(&zones.join(zone))?.is_some_and(|found| found.is_file()) {
            return Ok(Some(zone));
        }
    }
    Ok(None)
}

/// Follows symlinks to `path`, giving `None` only when nothing is there.
fn find_metadata(path: &Utf8Path) -> io::Result<Option<fs::Metadata>> {
    match fs::metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
pub(crate) mod test_trees {
    //! Writes mock trees with a chosen set of zone files.

    use std::{fs, io};

    use camino::Utf8Path;

    /// Writes a tree with `bin/` and a `share/timezone` holding `zones`.
    pub(crate) fn write_tree(tree: &Utf8Path, zones: &[&str]) -> io::Result<()> {
        fs::create_dir_all(tree.join("bin"))?;
        fs::write(tree.join("bin/postgres"), "mock postgres binary")?;
        fs::create_dir_all(tree.join("share/timezone/Etc"))?;
        for zone in zones {
            fs::write(tree.join("share/timezone").join(zone), "TZif")?;
        }
        Ok(())
    }

    /// Writes a tree marked as a complete cache entry.
    pub(crate) fn write_entry(tree: &Utf8Path, zones: &[&str]) -> io::Result<()> {
        write_tree(tree, zones)?;
        fs::write(tree.join(".complete"), "")
    }
}

#[cfg(all(test, unix))]
pub(crate) mod unreadable {
    //! Makes a tree's zone directory unreadable for as long as a test needs.

    use std::{
        fs,
        io::{self, Write as _},
        os::unix::fs::PermissionsExt,
    };

    use camino::{Utf8Path, Utf8PathBuf};

    /// A zone directory nothing may search. Dropping it restores access.
    pub(crate) struct Sealed(Utf8PathBuf);

    impl Sealed {
        /// Seals `tree`, or returns `None`, saying that the test is skipped, for
        /// a user who can read it anyway.
        pub(crate) fn zones_of(tree: &Utf8Path) -> io::Result<Option<Self>> {
            let zones = tree.join("share/timezone");
            fs::set_permissions(&zones, fs::Permissions::from_mode(0o000))?;
            let sealed = Self(zones);
            if fs::metadata(sealed.0.join("UTC")).is_err() {
                return Ok(Some(sealed));
            }
            writeln!(
                io::stderr(),
                "skipping the unreadable-tree test: this user can read a mode 000 directory"
            )?;
            Ok(None)
        }
    }

    impl Drop for Sealed {
        fn drop(&mut self) {
            // Best effort: a failure shows up as a temporary directory left over.
            drop(fs::set_permissions(
                &self.0,
                fs::Permissions::from_mode(0o755),
            ));
        }
    }
}
