//! Capability helpers for the settings integration suite.
//!
//! The settings tests only need capability metadata and temporary directory guards to
//! validate configuration behaviour. This module re-exports the shared helpers from
//! `pgtestkit::test_support` to keep the suite's namespace focused on
//! settings-specific assertions.

pub use pgtestkit::test_support::{CapabilityTempDir, metadata};
