//! Cache lookup, population, and validation operations.
//!
//! Provides functions for checking cache status, copying binaries from cache,
//! and populating the cache after downloads.

mod copy;
mod lookup;
mod populate;
mod validate;

pub use copy::copy_from_cache;
pub use lookup::{CacheLookupResult, check_cache, find_matching_cached_version, try_use_cache};
pub(crate) use lookup::{RejectedEntry, find_rejected_entry};
pub use populate::{populate_cache, try_populate_cache};
#[cfg(test)]
pub(crate) use validate::test_trees;
#[cfg(all(test, unix))]
pub(crate) use validate::unreadable;
pub(crate) use validate::{FRESH_EXTRACTION_MARKER, missing_timezone_file};

#[cfg(test)]
mod stale_tests;
#[cfg(test)]
mod tests;
