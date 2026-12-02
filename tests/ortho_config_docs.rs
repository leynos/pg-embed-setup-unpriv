//! The vendored `OrthoConfig` guides stay byte-identical to the release.
//!
//! `docs/ortho-config-v0-12-0-provenance.md` records the SHA-256 values for
//! the two imported documents, and `.gitattributes` marks both paths `-text`
//! so checkout cannot rewrite their line endings. This test fails when either
//! file is edited, so a local documentation fix cannot silently diverge from
//! the pinned release.

use std::fmt::Write as _;

use camino::Utf8Path;
use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Result, ensure, eyre};
use sha2::{Digest, Sha256};

/// One imported document and the SHA-256 recorded in the provenance file.
const IMPORTED: [(&str, &str); 2] = [
    (
        "docs/ortho-config-users-guide.md",
        "cf9bfb6f8d1b51a6153cca43d1c3b11d1ce9078a62e1163e7d889772bd5e7eaf",
    ),
    (
        "docs/ortho-config-v0-12-0-migration-guide.md",
        "1df1d8a62835f0208af65ea88121fb4c6a8a2c174bfe1e8a679077a9d77447e1",
    ),
];

/// Compute the lower-case hexadecimal SHA-256 digest of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

#[test]
fn imported_guides_match_their_recorded_checksums() -> Result<()> {
    let root = Dir::open_ambient_dir(".", ambient_authority())?;
    for (path, expected) in IMPORTED {
        let relative = Utf8Path::new(path);
        let bytes = root
            .read(relative)
            .map_err(|err| eyre!("read {relative}: {err}"))?;
        let actual = sha256_hex(&bytes);
        ensure!(
            actual == expected,
            "the imported guide {relative} changed: expected {expected}, got {actual}"
        );
    }
    Ok(())
}
