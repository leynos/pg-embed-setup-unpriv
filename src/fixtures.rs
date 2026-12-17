//! Supported `rstest` fixtures and shared-cluster helpers.
//!
//! This is the documented home of the crate's test fixtures. The same items
//! remain reachable through the internal `test_support` module, whose other
//! contents are test plumbing rather than a supported surface.
//!
//! Import a fixture by name and declare a parameter of its type in an
//! `#[rstest]` function; the macro injects a running cluster:
//!
//! ```no_run
//! use pg_embedded_setup_unpriv::{TestCluster, fixtures::test_cluster};
//! use rstest::rstest;
//!
//! #[rstest]
//! fn exercises_database(test_cluster: TestCluster) {
//!     assert!(test_cluster.connection().metadata().port() > 0);
//! }
//! ```
//!
//! For a process-wide cluster that tests share, use [`shared_test_cluster`] or
//! [`shared_test_cluster_handle`]; the handle is `Send + Sync` and suits
//! `rstest` timeouts. Programmatic callers that are not using `rstest` can call
//! [`shared_cluster`], [`shared_cluster_handle`] and
//! [`shared_cluster_handle_with`] directly.

pub use crate::test_support::{
    shared_cluster,
    shared_cluster_handle,
    shared_cluster_handle_with,
    shared_test_cluster,
    shared_test_cluster_handle,
    test_cluster,
};
