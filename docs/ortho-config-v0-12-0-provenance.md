# OrthoConfig v0.12.0 documentation provenance

This file records the provenance of the OrthoConfig documentation vendored into
this repository. The two imported files are byte-for-byte copies of the files
in the OrthoConfig repository at the commit the `v0.12.0` tag names, so the
dependency's documented contract is available without network access. They are
excluded from local editorial rewriting.

## Import identity

- Upstream repository: <https://github.com/leynos/ortho-config>
- Tag: `v0.12.0`
- Annotated tag object: `33317381aeab22b4639aa1733658b1c23e2baa2a`
- Peeled commit: `00d273c3bf3fa0b8009195c67be354df907c4a41`
- Imported: 2026-12-02

| Upstream path                     | Local path                                     | SHA-256                                                            |
| --------------------------------- | ---------------------------------------------- | ------------------------------------------------------------------ |
| `docs/users-guide.md`             | `docs/ortho-config-users-guide.md`             | `cf9bfb6f8d1b51a6153cca43d1c3b11d1ce9078a62e1163e7d889772bd5e7eaf` |
| `docs/v0-12-0-migration-guide.md` | `docs/ortho-config-v0-12-0-migration-guide.md` | `1df1d8a62835f0208af65ea88121fb4c6a8a2c174bfe1e8a679077a9d77447e1` |

The tag was resolved independently with:

```sh
git ls-remote https://github.com/leynos/ortho-config.git \
  refs/tags/v0.12.0 'refs/tags/v0.12.0^{}'
```

The printed tag object and peeled commit match the values above. The import was
verified with `sha256sum` against the checksums published for the migration,
and with `cmp` against fresh downloads from the immutable commit. A
`.gitattributes` entry marks both paths `-text`, so Git never converts their
line endings on checkout and the recorded digests hold on every supported
platform.

## Retained history

The local guide that predated this import is retained unchanged at
`docs/ortho-config-users-guide-v0-5-0-beta2.md`. It documents the OrthoConfig
version this repository used when the guide was first added and remains a
historical record; it is not the current dependency contract. The
`docs/v0-5-0-migration-guide.md` through `docs/v0-8-0-migration-guide.md` files
are this package's own release migration guides and are unrelated to the
upstream import.

## Relative-link mapping

The imported files are not edited, so their relative links keep the upstream
spelling. This table records where each link points.

| Upstream link target                                                   | Navigable local or pinned target                                                                                                                                                    |
| ---------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `users-guide.md` (from the migration guide)                            | [ortho-config-users-guide.md](ortho-config-users-guide.md)                                                                                                                          |
| `users-guide.md#<anchor>`                                              | [ortho-config-users-guide.md](ortho-config-users-guide.md); anchors are unchanged                                                                                                   |
| `v0-12-0-migration-guide.md` (from the user guide)                     | [ortho-config-v0-12-0-migration-guide.md](ortho-config-v0-12-0-migration-guide.md)                                                                                                  |
| `v0-12-0-migration-guide.md#<anchor>`                                  | [ortho-config-v0-12-0-migration-guide.md](ortho-config-v0-12-0-migration-guide.md); anchors are unchanged                                                                           |
| `v0-9-0-migration-guide.md`                                            | [upstream v0.9.0 guide](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/v0-9-0-migration-guide.md)                                        |
| `v0-10-0-migration-guide.md`                                           | [upstream v0.10.0 guide](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/v0-10-0-migration-guide.md)                                      |
| `v0-11-0-migration-guide.md`                                           | [upstream v0.11.0 guide](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/v0-11-0-migration-guide.md)                                      |
| `adrs/adr-0004-cargo-external-subcommand-entry-point.md`               | [upstream ADR-0004](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/adrs/adr-0004-cargo-external-subcommand-entry-point.md)               |
| `adrs/adr-0029-windows-path-shapes-in-injected-working-directories.md` | [upstream ADR-0029](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/adrs/adr-0029-windows-path-shapes-in-injected-working-directories.md) |
| `cargo-orthohelp-api-guide.md`                                         | [upstream cargo-orthohelp API guide](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/cargo-orthohelp-api-guide.md)                        |
| `cargo-orthohelp-design.md`                                            | [upstream cargo-orthohelp design](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/cargo-orthohelp-design.md)                              |
| `developers-guide.md`                                                  | [upstream developers' guide](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/docs/developers-guide.md)                                         |
| `../README.md`                                                         | [upstream README](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/README.md)                                                                   |
| `../CHANGELOG.md`                                                      | [upstream changelog](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/CHANGELOG.md)                                                             |
| `../examples/hello_world/`                                             | [upstream hello_world example](https://github.com/leynos/ortho-config/tree/00d273c3bf3fa0b8009195c67be354df907c4a41/examples/hello_world)                                           |
| `../ortho_l10n/README.md`                                              | [upstream ortho_l10n README](https://github.com/leynos/ortho-config/blob/00d273c3bf3fa0b8009195c67be354df907c4a41/ortho_l10n/README.md)                                             |

Every target above is reachable: imported files use local links and
upstream-only targets use the pinned commit. The imported text itself is not
rewritten because the checksums in this record, and the byte-for-byte guarantee
they support, depend on it staying intact. Commands inside the imported guide
that say to run from a repository root assume an OrthoConfig source checkout at
the pinned commit, not this package's checkout.

### Link resolution in the imported text

Two upstream-relative links collide with this repository's own documents, so
they cannot be aliased without replacing those documents:

- `users-guide.md` in the migration guide resolves to `docs/users-guide.md`,
  which is this package's user guide. The OrthoConfig target is
  `docs/ortho-config-users-guide.md`.
- `../CHANGELOG.md` in the user guide resolves to this package's
  `CHANGELOG.md`. The OrthoConfig changelog was not imported.

The non-colliding direction is aliased: `docs/v0-12-0-migration-guide.md`
points at `docs/ortho-config-v0-12-0-migration-guide.md`, so the user guide's
`v0-12-0-migration-guide.md` link resolves to the imported guide, including the
`#update-subcommand-bounds` fragment. All other targets in the table above are
upstream-only paths that were not imported; the table is their navigable index.

### Tested examples

The imported guide carries `<!-- tested-example: ... -->` markers because
OrthoConfig's own
[`ortho_config/tests/documentation_examples/`](https://github.com/leynos/ortho-config/tree/00d273c3bf3fa0b8009195c67be354df907c4a41/ortho_config/tests/documentation_examples)
suite executes those fences at the pinned commit. This repository vendors the
documents as dependency reference material and does not adopt that harness or
execute the upstream examples. The checksums above define the contract: the
copies must stay byte-identical, and any local edit is a provenance change
rather than a documentation fix. The
[documentation index](ortho-config-docs.md) states the same scope beside the
guides.
