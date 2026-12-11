//! Contract tests for the Rust build standard.
//!
//! The standard makes the parallel `rustc` frontend and, on Linux, mold the
//! default for every development build. Cargo applies one `rustflags` source
//! rather than merging them, and an assigned `RUSTFLAGS` replaces every source,
//! so the flags are repeated in each configuration source, restated by each
//! development recipe, and kept out of the coverage and release recipes. The
//! Makefile clauses read what `make -n` prints on a Linux and a macOS host; each
//! listed `setup-rust` step passes `install-mold`. Fixtures come first, so no
//! rule passes by detecting nothing.

#[path = "build_standard_support/chain_exhaustive.rs"]
mod chain_exhaustive;
#[path = "build_standard_support/ci_steps.rs"]
mod ci_steps;
#[path = "build_standard_support/command_reader.rs"]
mod command_reader;
#[path = "build_standard_support/config.rs"]
mod config;
#[path = "build_standard_support/coverage_env.rs"]
mod coverage_env;
#[path = "build_standard_support/cranelift.rs"]
mod cranelift;
#[path = "build_standard_support/development.rs"]
mod development;
#[path = "build_standard_support/exhaustive.rs"]
mod exhaustive;
#[path = "build_standard_support/fixtures.rs"]
mod fixtures;
#[path = "build_standard_support/injected.rs"]
mod injected;
#[path = "build_standard_support/injected_held_out.rs"]
mod injected_held_out;
#[path = "build_standard_support/make.rs"]
mod make;
#[path = "build_standard_support/policy_cases.rs"]
mod policy_cases;
#[path = "build_standard_support/process.rs"]
mod process;
#[path = "build_standard_support/reader_cases.rs"]
mod reader_cases;
#[path = "build_standard_support/shell.rs"]
mod shell;
#[path = "build_standard_support/workflow_exhaustive.rs"]
mod workflow_exhaustive;
use ci_steps::workflow_problems;
use config::{CONFIG, Pin, Problems, TOOLCHAIN, config_problems};
use coverage_env::coverage_recipe_problems;
use development::development_problems;
use make::{Host, Target, held_out_problems, held_out_target_count};
use process::real_make;

/// Turns a list of complaints into a test result.
fn none_of(problems: &Problems) -> Result<(), String> {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{problems:#?}"))
    }
}

/// Every workflow that builds under the standard installs mold. A repository
/// whose workflows do not set up Rust through `setup-rust` lists none, and the
/// check then reads nothing; a listed workflow must have a step to read.
#[test]
fn every_setup_rust_step_installs_linker() -> Result<(), String> { none_of(&workflow_problems()) }

#[test]
fn every_rustflags_source_is_consistent_with_the_pin() -> Result<(), String> {
    none_of(&config_problems(CONFIG, Pin::read(TOOLCHAIN)?)?)
}

#[test]
fn development_targets_restate_the_flags_on_linux() -> Result<(), String> {
    let (problems, read) = development_problems(real_make, Host::Linux, Pin::read(TOOLCHAIN)?)?;
    none_of(&problems)?;
    if read == 0 {
        return Err(
            "no development target assigns RUSTFLAGS, so the check proves nothing".to_owned(),
        );
    }
    Ok(())
}

#[test]
fn development_targets_keep_the_frontend_but_not_the_linker_elsewhere() -> Result<(), String> {
    none_of(&development_problems(real_make, Host::Darwin, Pin::read(TOOLCHAIN)?)?.0)
}

/// Coverage measures and release ships, so both stay on the default flags. A
/// repository that lists no such target has nothing local to hold out, and the
/// check then reads no commands; otherwise it must read at least one.
#[test]
fn coverage_and_release_take_neither_flag() -> Result<(), String> {
    let (problems, read) = held_out_problems(real_make)?;
    none_of(&problems)?;
    if held_out_target_count() > 0 && read == 0 {
        return Err(
            "the held-out targets run no cargo command, so the check proves nothing".to_owned(),
        );
    }
    Ok(())
}

/// The coverage recipe assigns what it recorded besides `RUSTFLAGS`: the LLVM backend, the linker
/// and the link arguments a measurement needs. A repository with no local coverage recipe records
/// nothing.
#[test]
fn the_coverage_recipe_assigns_its_recorded_environment() -> Result<(), String> {
    none_of(&coverage_recipe_problems(real_make)?)
}

/// The inherited settings the Whitaker route must clear, so its installer-managed toolchain builds
/// with Cargo's repository defaults: flags, encoded flags, backend, target, the linker and
/// rustflags of each supported host's target, and the C compiler's flags.
const WHITAKER_CLEARED: [&str; 13] = [
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_BUILD_RUSTFLAGS",
    "CARGO_PROFILE_DEV_CODEGEN_BACKEND",
    "CARGO_BUILD_TARGET",
    "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
    "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
    "CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER",
    "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS",
    "CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER",
    "CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS",
    "CFLAGS",
    "LDFLAGS",
];

/// Returns the complaints about the `make -n lint-whitaker` output of one host. The command is the
/// line whose program the shell executes is Whitaker (after assignments and the `env` wrapper), so
/// a line that only prints its name does not count; it must clear every inherited setting, assign
/// no flag, backend or profile in any spelling, pass the warning policy through Dylint's input,
/// select every staged library with `--all`, and keep the target and feature selections as words,
/// since other Cargo options may follow them.
fn whitaker_route_problems(recipe: &str, host: &str) -> Problems {
    let Some(whitaker) = recipe.lines().find(|line| {
        shell::executed_program(line).is_some_and(|word| shell::names_program(word, "whitaker"))
    }) else {
        return vec![format!(
            "`make lint-whitaker` on {host} must execute the Whitaker program: {recipe}"
        )];
    };
    let command = shell::without_comment(whitaker);
    let mut problems = clearing_problems(command, host);
    problems.extend(assignment_problems(command));
    problems.extend(selection_problems(command));
    problems
}

/// Returns a complaint for each inherited setting the Whitaker command does not clear with `-u`.
fn clearing_problems(whitaker: &str, host: &str) -> Problems {
    WHITAKER_CLEARED
        .iter()
        .filter(|setting| {
            // `RUSTFLAGS` may be assigned empty instead of removed: the Concordat rule reads an
            // explicit empty assignment as a statically known boundary, and an unset variable
            // lets Cargo fall back to the configuration's flags.
            let emptied = **setting == "RUSTFLAGS" && whitaker.contains(" RUSTFLAGS= ");
            !emptied && !whitaker.contains(&format!("-u {setting} "))
        })
        .map(|setting| format!("Whitaker on {host} must remove inherited {setting}: {whitaker}"))
        .collect()
}

/// Returns whether a word assigns a flag, encoded-flag or backend variable in any spelling (empty,
/// bare, single or double quoted), each of which replaces Cargo's repository defaults.
fn assigns_build_variable(word: &str) -> bool {
    [
        "RUSTFLAGS=",
        "CARGO_ENCODED_RUSTFLAGS=",
        "CARGO_BUILD_RUSTFLAGS=",
    ]
    .iter()
    .any(|prefix| word.starts_with(prefix) && word != "RUSTFLAGS=")
        || (word.starts_with("CARGO_PROFILE_") && word.contains("_CODEGEN_BACKEND="))
}

/// Returns the complaint when the Whitaker command assigns flags or selects LLVM.
fn assignment_problems(whitaker: &str) -> Problems {
    if whitaker.split_whitespace().any(assigns_build_variable) || whitaker.contains("=llvm") {
        return vec![format!(
            "Whitaker must not replace Cargo defaults with assigned flags or LLVM: {whitaker}"
        )];
    }
    Problems::new()
}

/// Returns the complaints about the warning policy, the library selection and the target and
/// feature selections. The selection is read before the `--` Cargo separator, so an option passed
/// to Cargo cannot satisfy it; the target and feature flags are read as words after it.
fn selection_problems(whitaker: &str) -> Problems {
    let mut problems = Problems::new();
    if !whitaker.contains("DYLINT_RUSTFLAGS=\"-D warnings") {
        problems.push(format!(
            "warnings must reach the check through Dylint's input: {whitaker}"
        ));
    }
    let arguments = shell::executed_arguments(whitaker);
    let separator = arguments
        .iter()
        .position(|word| word.as_str() == "--")
        .unwrap_or(arguments.len());
    let (selection, _) = arguments.split_at(separator);
    if !selection.iter().any(|word| word.as_str() == "--all") {
        problems.push(format!(
            "the selection before `--` must load every staged library with `--all`: {whitaker}"
        ));
    }
    if !selection
        .iter()
        .any(|word| word.as_str() == "--fail-on-no-libraries")
    {
        problems.push(format!(
            "the selection before `--` must keep `--fail-on-no-libraries`: {whitaker}"
        ));
    }
    if selection
        .iter()
        .any(|word| word.as_str() == "--lib" || word.starts_with("--lib="))
    {
        problems.push(format!(
            "the selection before `--` must not name one library with `--lib`; use `--all`: \
             {whitaker}"
        ));
    }
    problems.extend(
        ["--all-targets", "--all-features"]
            .iter()
            .filter(|option| !arguments.iter().any(|word| word.as_str() == **option))
            .map(|option| {
                format!(
                    "the check must keep {option}, which is how Whitaker reaches every target: \
                     {whitaker}"
                )
            }),
    );
    problems
}

/// Returns the complaints about the `make -n lint` output: one command executes Cargo with the
/// `clippy` word and another executes Whitaker, so isolating the Whitaker route cannot drop either
/// from the gate, and a recipe that only prints their names runs neither.
fn lint_problems(recipe: &str) -> Problems {
    let runs = |program: &str, subcommand: Option<&str>| {
        recipe.lines().any(|line| {
            shell::executed_program(line).is_some_and(|word| shell::names_program(word, program))
                && subcommand.is_none_or(|sub| line.split_whitespace().any(|word| word == sub))
        })
    };
    let mut problems = Problems::new();
    if !runs("cargo", Some("clippy")) {
        problems.push(format!(
            "`make lint` no longer executes `cargo clippy`: {recipe}"
        ));
    }
    if !runs("whitaker", None) {
        problems.push(format!("`make lint` no longer executes Whitaker: {recipe}"));
    }
    problems
}

/// Whitaker builds with its own installer-managed toolchain, so its route clears every inherited
/// flag, backend and linker setting instead of restating the standard, and passes the warning
/// policy through Dylint's own input. It neither assigns `RUSTFLAGS` nor selects LLVM, so Cargo's
/// repository defaults stay in force for the checked crate. The route runs on Linux and macOS
/// hosts, so both are read and each clears its own target settings.
#[test]
fn whitaker_clears_inherited_settings_and_takes_the_repository_defaults() -> Result<(), String> {
    let mut problems = Problems::new();
    for host in [Host::Linux, Host::Darwin] {
        let recipe = real_make(Target("lint-whitaker"), host)?;
        problems.extend(whitaker_route_problems(&recipe, host.make_value()));
    }
    none_of(&problems)
}

/// `make lint` runs both halves, so isolating Whitaker cannot drop either from the gate.
#[test]
fn lint_runs_clippy_and_whitaker() -> Result<(), String> {
    none_of(&lint_problems(&real_make(Target("lint"), Host::Linux)?))
}

/// A compliant `lint-whitaker` line, as `make -n` prints it.
const WHITAKER_OK: &str =
    "env -u CARGO_ENCODED_RUSTFLAGS -u CARGO_BUILD_RUSTFLAGS -u CARGO_PROFILE_DEV_CODEGEN_BACKEND \
     -u CARGO_BUILD_TARGET -u CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER -u \
     CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS -u CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER \
     -u CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS -u CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER -u \
     CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS -u CFLAGS -u LDFLAGS RUSTFLAGS= \
     DYLINT_RUSTFLAGS=\"-D warnings\" whitaker --all --fail-on-no-libraries -- --all-targets \
     --all-features";

/// The readers judge canned recipes, so the checks above cannot pass by finding nothing. The
/// compliant line passes, with and without a trailing Cargo option.
#[test]
fn the_whitaker_reader_accepts_compliant_recipes() -> Result<(), String> {
    none_of(&whitaker_route_problems(WHITAKER_OK, "Linux"))?;
    none_of(&whitaker_route_problems(
        &format!("{WHITAKER_OK} --locked"),
        "Linux",
    ))?;
    none_of(&whitaker_route_problems(
        &format!("{WHITAKER_OK} --note \"a #b\""),
        "Linux",
    ))
}

/// Recipes whose library selection must be refused: the wrong program, a wrong or absent
/// library, a missing guard, a guard after the separator, or a flag hidden in an assignment.
fn broken_selection_recipes() -> [(&'static str, String); 7] {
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
            "flags in a quoted assignment",
            WHITAKER_OK
                .replace("RUSTFLAGS= ", "RUSTFLAGS=\"--all --fail-on-no-libraries\" ")
                .replace("whitaker --all --fail-on-no-libraries", "whitaker"),
        ),
    ]
}

/// Recipes whose environment isolation or target selection must be refused: an assigned flag or
/// backend, a kept inherited setting, or an option hidden by a comment.
fn broken_environment_recipes() -> [(&'static str, String); 8] {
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

/// Each broken Whitaker recipe is refused by name, so the reader cannot pass by finding nothing.
#[test]
fn the_whitaker_reader_refuses_each_broken_recipe() -> Result<(), String> {
    for (name, recipe) in broken_selection_recipes()
        .into_iter()
        .chain(broken_environment_recipes())
    {
        if whitaker_route_problems(&recipe, "Linux").is_empty() {
            return Err(format!("a recipe with {name} passed: {recipe}"));
        }
    }
    Ok(())
}

/// The lint reader rejects a recipe that only prints its commands and accepts one that executes
/// both Cargo Clippy and Whitaker.
#[test]
fn the_lint_reader_refuses_printed_recipes() -> Result<(), String> {
    let printed = "echo cargo clippy --all-targets\necho whitaker --all";
    if lint_problems(printed).len() != 2 {
        return Err(format!("a lint recipe that only prints passed: {printed}"));
    }
    let real = "RUSTFLAGS=\"-D warnings\" cargo clippy --all-targets\nenv -u X \
                DYLINT_RUSTFLAGS=\"-D warnings\" whitaker --all";
    none_of(&lint_problems(real))
}
