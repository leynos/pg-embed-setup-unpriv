//! Test-only binary that runs the root-playbook cluster example.
//!
//! Cargo builds this binary target with the integration test's feature
//! selection, so `root_playbook_example_e2e` spawns an executable the suite
//! has already built instead of starting a nested `cargo build` inside its
//! timeout. The example source remains in `examples/root_playbook_cluster.rs`,
//! so the documented `cargo run --example root_playbook_cluster` command works
//! unchanged.

#[path = "../../examples/root_playbook_cluster.rs"]
mod example;

fn main() -> color_eyre::eyre::Result<()> { example::main() }
