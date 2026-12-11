//! Canned `make -n lint-whitaker` recipes for the Whitaker contract readers.
//!
//! The compliant line and its broken mutations are fixtures rather than
//! assertions, kept apart from the readers so the contract module stays within
//! the repository's 400-line limit. Each broken recipe is named for the defect
//! the reader must refuse.

/// A compliant `lint-whitaker` line, as `make -n` prints it.
pub const WHITAKER_OK: &str = concat!(
    "env -u CARGO_ENCODED_RUSTFLAGS -u CARGO_BUILD_RUSTFLAGS ",
    "-u CARGO_PROFILE_DEV_CODEGEN_BACKEND -u CARGO_BUILD_TARGET ",
    "-u CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER ",
    "-u CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS ",
    "-u CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER ",
    "-u CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS ",
    "-u CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER ",
    "-u CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS -u CFLAGS -u LDFLAGS ",
    "RUSTFLAGS= DYLINT_RUSTFLAGS=\"-D warnings\" whitaker --all ",
    "--fail-on-no-libraries -- --all-targets --all-features",
);

/// Recipes whose library or target selection must be refused: the wrong program, a wrong or
/// absent library, a missing guard, a guard or target option after the separator, or a flag
/// hidden in an assignment.
pub fn broken_selection_recipes() -> [(&'static str, String); 8] {
    [
        (
            "echoed",
            WHITAKER_OK.replace("whitaker --all", "echo whitaker --all"),
        ),
        (
            "named library",
            WHITAKER_OK.replace("whitaker --all", "whitaker --lib whitaker_suite"),
        ),
        (
            "equals-form library",
            WHITAKER_OK.replace("whitaker --all", "whitaker --lib=whitaker_suite"),
        ),
        (
            "no library selection",
            WHITAKER_OK.replace("whitaker --all", "whitaker"),
        ),
        (
            "no missing-library guard",
            WHITAKER_OK.replace("--fail-on-no-libraries ", ""),
        ),
        (
            "guard after the Cargo separator",
            WHITAKER_OK.replace(" --fail-on-no-libraries --", " -- --fail-on-no-libraries"),
        ),
        (
            "target options before the Cargo separator",
            WHITAKER_OK.replace(
                " -- --all-targets --all-features",
                " --all-targets --all-features --",
            ),
        ),
        (
            "flags in a quoted assignment",
            WHITAKER_OK
                .replace(
                    "RUSTFLAGS= ",
                    "RUSTFLAGS= WHITAKER_FLAGS=\"--all --fail-on-no-libraries\" ",
                )
                .replace("whitaker --all --fail-on-no-libraries", "whitaker"),
        ),
    ]
}

/// Recipes whose environment isolation or target selection must be refused: an assigned flag or
/// backend, a kept inherited setting, or an option hidden by a comment.
pub fn broken_environment_recipes() -> [(&'static str, String); 8] {
    [
        (
            "single quoted",
            WHITAKER_OK.replace("DYLINT", "RUSTFLAGS='-Zthreads=8' DYLINT"),
        ),
        (
            "bare",
            WHITAKER_OK.replace("DYLINT", "RUSTFLAGS=-Zthreads=8 DYLINT"),
        ),
        (
            "LLVM",
            WHITAKER_OK.replace("DYLINT", "CARGO_PROFILE_DEV_CODEGEN_BACKEND=llvm DYLINT"),
        ),
        ("kept flags", WHITAKER_OK.replace("RUSTFLAGS= ", "")),
        (
            "options hidden by a comment",
            WHITAKER_OK.replace(
                " --all-targets --all-features",
                " # --all-targets --all-features",
            ),
        ),
        (
            "options hidden by a tab-led comment",
            WHITAKER_OK.replace(
                " --all-targets --all-features",
                "\t# --all-targets --all-features",
            ),
        ),
        (
            "kept build flags",
            WHITAKER_OK.replace("-u CARGO_BUILD_RUSTFLAGS ", ""),
        ),
        (
            "no warning policy",
            WHITAKER_OK.replace("DYLINT_RUSTFLAGS=\"-D warnings\" ", ""),
        ),
    ]
}
