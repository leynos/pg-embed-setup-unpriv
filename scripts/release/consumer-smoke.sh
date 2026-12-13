#!/usr/bin/env bash
# Build a throwaway consumer of a published release, from crates.io alone.
#
# The consumer lives outside the repository, so it sees none of its Cargo
# configuration and no path dependency, exactly as a reader of the docs would.
# The crate, its library and the minimum Rust version are read from the
# repository's manifest, so a rename needs no change here.

set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: consumer-smoke.sh <version>" >&2
    exit 2
fi
version=$1
repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)

# Print the first quoted value of <key> in the manifest's [<table>] table.
manifest_value() {
    awk -v table="[$1]" -v key="$2" '
        /^\[/ { in_table = ($0 == table); next }
        in_table && $0 ~ "^" key "[[:space:]]*=" {
            if (match($0, /"[^"]*"/)) {
                print substr($0, RSTART + 1, RLENGTH - 2)
                exit
            }
        }' "$repo_root/Cargo.toml"
}

crate=$(manifest_value package name)
if [[ -z $crate ]]; then
    echo "consumer smoke: Cargo.toml declares no package name" >&2
    exit 1
fi
# Cargo names the library after the package, with underscores, unless the
# manifest's [lib] table says otherwise.
library=$(manifest_value lib name)
library=${library:-${crate//-/_}}

# The minimum Rust version users are promised, rather than the pinned nightly.
msrv=$(manifest_value package rust-version)
if [[ -z $msrv ]]; then
    echo "consumer smoke: Cargo.toml declares no rust-version" >&2
    exit 1
fi
rustup toolchain install "$msrv" --profile minimal --no-self-update

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/src"
cat >"$work/Cargo.toml" <<MANIFEST
[package]
name = "release-consumer"
version = "0.0.0"
edition = "2024"
rust-version = "$msrv"
publish = false

[dependencies]
$crate = "=$version"

[workspace]
MANIFEST
cat >"$work/src/lib.rs" <<SOURCE
//! Throwaway consumer of a published release.

pub use $library;
SOURCE
(
    cd "$work"
    cargo "+$msrv" check
)
echo "consumer smoke: $crate $version builds"
