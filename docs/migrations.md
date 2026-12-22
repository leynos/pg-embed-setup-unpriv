# Migration guides

Each guide covers one step between releases. To cross several releases, apply
every guide from the release in use to the target, in the order below. No guide
repeats the obligations of an earlier one.

| From  | To    | Guide                                               |
| ----- | ----- | --------------------------------------------------- |
| 0.4.0 | 0.5.0 | [v0.5.0 migration guide](v0-5-0-migration-guide.md) |
| 0.5.0 | 0.6.x | [v0.6.0 migration guide](v0-6-0-migration-guide.md) |
| 0.6.x | 0.7.0 | [v0.7.0 migration guide](v0-7-0-migration-guide.md) |
| 0.7.0 | 0.8.0 | [v0.8.0 migration guide](v0-8-0-migration-guide.md) |
| 0.8.0 | 0.9.0 | [v0.9.0 migration guide](v0-9-0-migration-guide.md) |
| 0.9.0 | 0.9.1 | [v0.9.1 upgrade note](v0-9-1-migration-guide.md)    |

_Table 1: Migration guides in the order to apply them._

The package is named `pg-embed-setup-unpriv` up to 0.8.0, and `pgtestkit` from
0.9.0, which was published under both names. A project on an older release can
apply the earlier guides under the old name, then follow
[task 8 of the v0.9.0 guide](v0-9-0-migration-guide.md#8-move-the-dependency-to-pgtestkit)
to rename.
