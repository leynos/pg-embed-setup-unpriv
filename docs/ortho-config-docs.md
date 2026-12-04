# OrthoConfig documentation index

This repository vendors the OrthoConfig v0.12.0 user's guide and migration
guide so the dependency's contract is available offline. Both files are
byte-for-byte copies of the upstream documents; see
[ortho-config-v0-12-0-provenance.md](ortho-config-v0-12-0-provenance.md) for
the source commit, checksums, and the full relative-link map.

## Local guides

- [OrthoConfig user's guide](ortho-config-users-guide.md)
- [OrthoConfig v0.12.0 migration guide](ortho-config-v0-12-0-migration-guide.md)
- [Alias for the migration guide](v0-12-0-migration-guide.md)

## Upstream test scope

The user's guide says its examples are checked by "the test suite". That suite
is OrthoConfig's own
[`ortho_config/tests/documentation_examples/`](https://github.com/leynos/ortho-config/tree/00d273c3bf3fa0b8009195c67be354df907c4a41/ortho_config/tests/documentation_examples)
suite at the pinned commit. This repository vendors the documents for
reference and does not execute those examples; the provenance checksums keep
the copies byte-identical.

## Following upstream links

The imported text keeps upstream-relative link targets. When a target names a
file this repository does not have, or names a path that this package also uses
(such as `users-guide.md` or `../CHANGELOG.md`), use the
[navigable link table](ortho-config-v0-12-0-provenance.md#relative-link-mapping)
in the provenance record. Commands in the imported guide that say to run from
a repository root assume an OrthoConfig source checkout at the pinned commit.
