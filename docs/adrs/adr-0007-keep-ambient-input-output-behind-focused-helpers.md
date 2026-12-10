# Architectural decision record (ADR) 007: Keep ambient input/output behind focused helpers

## Status

Accepted on 2026-12-10. The crate keeps ambient input/output behind focused
helpers and does not adopt mandatory injected transport and storage boundaries
in the extension feature or elsewhere.

## Date

2026-12-10.

## Context and problem statement

Five review rounds on pull request #223 raised the same request from two
CodeRabbit checks, Unit Architecture and Domain Architecture: split the
extension feature into a transport- and persistence-independent domain layer
with injected adapters. The checks ask that validated names, digests, manifest
values, artefact selection, archive-layout rules and the extension error
categories be free of `serde`, `reqwest`, `tomllib`-equivalent parsing, `Path`,
`tarfile`-equivalent extraction, JSON shapes and GitHub URLs. They also ask for
narrow injected interfaces for manifest transport, archive storage, `pg_config`
execution, environment and cache-directory resolution, and retry timing.

This crate exists to perform ambient filesystem and process setup for embedded
PostgreSQL as an unprivileged user: it prepares data directories, adjusts
ownership and permissions, and stages worker binaries before any capability
handle can exist. The same ambient style runs through `bootstrap`, `cluster` and
`privileges`, which call `std::fs`, `Command` and the network behind focused
functions, and whose tests stage real files and serve real bytes over loopback.
The `dylint.toml` exclusion list records ambient filesystem access as this
crate's subject matter rather than a lapse. The hook's user-facing contract is
in [`docs/extensions.md`](../extensions.md); the internal module map is in the
developer guide.

The review request is therefore a question about the crate, not about one
module. Applied to `extensions` alone it would leave two idioms with no
recorded choice between them. Applied to the whole crate it would rewrite every
subsystem. Left unanswered, it returns on each pull request that touches the
module.

## Decision drivers

- Policy in the extension feature should stay testable without a network or a
  filesystem.
- The crate should have one architecture, not a different idiom per module.
- Tests should exercise the real translation boundaries: archive bytes, HTTP
  responses, filesystem permissions and ownership.
- The public API should not gain generics or trait objects that exist only to
  make a test double possible.
- A reviewer should have one recorded answer to cite instead of re-arguing the
  same request on every pull request.

## Options considered

### Option A: inject transport and storage in the extension feature only

Define ports for manifest transport, archive storage, `pg_config` execution,
environment and cache-directory resolution, and retry timing, and adapt the
extension feature to them. Every other module keeps its ambient calls.

This answers the two checks for `extensions`, but leaves the crate with two
architectures. The same request could then be made of `bootstrap`, `cluster` and
`privileges` with equal justification, and each port adds a trait, an adapter
and a test double to a feature whose policy is already separable.

### Option B: inject transport and storage across the crate

Apply the same ports and adapters to every subsystem that touches the
filesystem, a process or the network.

This is internally consistent, but it is a rewrite of the crate that inverts
its purpose. The library is the ambient boundary for embedded PostgreSQL, and
its tests deliberately stage real files and serve real bytes over loopback. The
churn would buy mockability the existing tests do not need, and it would put
infrastructure-modelling types into public signatures.

### Option C: keep ambient input/output behind focused helpers

Keep direct input/output (I/O) where it belongs, but hold it behind small
functions with one job. Focused helpers handle transport, storage, process
execution, environment and cache resolution, and retry timing. Keep policy that
can be pure in pure functions or modules, and test it without input or output.
Do not introduce mandatory ports or adapters.

This is the option taken. It preserves the crate's purpose and its tests, and
it keeps the policy seam where most of the value lies. The extension feature
already follows it: `Manifest::parse` and `Manifest::select` are pure and
tested without I/O; `extensions::layout::classify_entry_path` applies the
archive rules without touching the filesystem; `parse_pg_config_version` is a
pure function with a doctest; and `ExtensionName` and `Sha256Hex` validate at
the boundary.

The existing `serde`, `Path`, `tar`, URL and error interfaces describe the wire
and filesystem contracts the hook must honour. A separate domain model would
duplicate those contracts without removing an I/O boundary: the manifest is
JSON because the publisher writes JSON, an archive is a tar because the
publisher ships a tar, and the layout rules speak of paths because the tree is
a directory hierarchy. Policy is separated from those interfaces where it can
be, not re-modelled around them.

| Topic                           | Option A        | Option B         | Option C             |
| ------------------------------- | --------------- | ---------------- | -------------------- |
| Scope                           | extensions only | whole crate      | whole crate          |
| Consistency                     | two idioms      | one new idiom    | one existing idiom   |
| Churn                           | medium          | high             | none                 |
| Pure policy tested without I/O  | yes             | yes              | yes, where separable |
| I/O translation tested directly | unchanged       | through adapters | unchanged            |

_Table 1: Comparison of the options._

## Decision outcome

The crate does not adopt mandatory injected transport and storage boundaries,
in the extension feature or elsewhere. Direct filesystem, process and network
access stays behind focused helpers, and policy that can be expressed as a pure
function or module stays pure and is tested without I/O.

This is not a prohibition on injection. The crate already injects where a
specific hazard justifies it. `PgEnvCfg::load_with_env` accepts an
`ortho_config::EnvSource` so configuration tests avoid the process environment,
and the extension writer reaches the install tree through a `cap_std::fs::Dir`
capability handle rather than a path. Those are local solutions to local
problems, not a port-and-adapter architecture, and they do not imply that every
dependency needs a trait.

The Unit Architecture and Domain Architecture checks on pull request #223 are
answered by this record. Concrete defects in validation, side effects or test
coverage remain actionable on their own terms and do not require a port. A
proposal to inject boundaries across the crate needs its own ADR, must address
`bootstrap`, `cluster` and `privileges` alongside `extensions`, and must
supersede this one.

## Consequences

- `serde`, `reqwest`, `tar`, `Path` and the manifest's JSON and GitHub shapes
  remain visible in the extension feature. Its policy is separable at the
  function and module level, not provable from types alone.
- The crate keeps one idiom, so a change in `extensions` follows the same
  review standard as one in `bootstrap`, `cluster` or `privileges`.
- Tests that cross an I/O boundary continue to use real files, an in-memory
  archive builder, a loopback HTTP server and child processes. They are slower
  and more platform-sensitive than mock-based unit tests, but they exercise the
  translations a mock would replace.
- The public API gains no generic parameter or trait object for this purpose.

## Known risks and limitations

- The dependency rule is enforced by module and function boundaries rather
  than by the type system. A review cannot mechanically prove that policy is
  infrastructure-free, so the separation depends on the same care that keeps
  `layout.rs` and `manifest/select.rs` pure.
- A future crate-wide injection would be a substantial rewrite of every
  subsystem. The cost is recorded here rather than rediscovered during review.
- The decision does not claim that injection is never useful. It rejects it as
  a mandatory crate-wide architecture, and leaves room for a targeted interface
  when a supported alternate backend, a specific defect or a test hazard
  justifies one. Revisit it in a separate ADR rather than by adding a port to
  one module.

## Architectural rationale

The crate's value is that it owns the ambient boundary: it performs the
filesystem and process work that a consumer cannot or should not perform. A
port-and-adapter split would move that boundary inward and require adapters for
the very operations the crate exists to perform. Keeping the policy pure where
it can be, and the I/O small and explicit where it cannot, gives the same
testability without that inversion.
