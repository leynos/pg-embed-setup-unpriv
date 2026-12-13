//! Compile-time checks for the crate's feature-gated public test surfaces.
//!
//! Each fixture under `tests/ui/pass` is a consumer of the crate's public API.
//! Including the fixtures as modules of this integration test compiles them in
//! the same Cargo build as the rest of the suite, and running each
//! `verify_surface` checks the behaviour the surface promises. A nested Cargo
//! build inside the test would instead measure the shared compiler queue: on a
//! loaded host that queue can keep a fixture build waiting longer than any
//! per-test allowance (#383).

#[path = "ui/pass/shutdown_hook_test_support.rs"]
mod shutdown_hook_test_support;

#[path = "ui/pass/install_root_surface.rs"]
mod install_root_surface;

#[path = "ui/pass/password_reuse_surface.rs"]
mod password_reuse_surface;

#[path = "ui/pass/observability_surface.rs"]
mod observability_surface;

#[path = "ui/pass/extensions_compile_target.rs"]
mod extensions_compile_target;

#[path = "ui/pass/const_connection_accessors.rs"]
mod const_connection_accessors;

#[path = "ui/pass/explicit_settings_surface.rs"]
mod explicit_settings_surface;

#[path = "ui/pass/env_injected_surface.rs"]
mod env_injected_surface;

/// Compiles and exercises every public-surface fixture.
///
/// # Errors
///
/// Returns the first fixture failure, naming the surface that broke.
#[test]
fn public_surfaces_compile() -> Result<(), Box<dyn std::error::Error>> {
    shutdown_hook_test_support::verify_surface()?;
    install_root_surface::verify_surface()?;
    password_reuse_surface::verify_surface()?;
    observability_surface::verify_surface();
    extensions_compile_target::verify_surface()?;
    const_connection_accessors::verify_surface();
    explicit_settings_surface::verify_surface();
    env_injected_surface::verify_surface();
    Ok(())
}
