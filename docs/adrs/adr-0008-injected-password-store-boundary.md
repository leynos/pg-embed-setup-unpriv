# ADR 008: an injected password-store boundary for password reuse

## Status

Accepted on 2026-12-10 for issue #237. This is a targeted interface, not a
crate-wide port-and-adapter architecture.
[ADR 007](adr-0007-keep-ambient-input-output-behind-focused-helpers.md) keeps
ambient input/output behind focused helpers and permits a local interface where
a specific hazard justifies it; the extension hook stays on that model.

## Date

2026-12-10.

## Context and problem statement

CodeRabbit's Domain Architecture check on #227 declined the password-reuse
module because it mixed domain policy with infrastructure. The module decided
that an explicit password wins, that a data directory with a `PG_VERSION`
marker must yield a usable password, and that a missing, unreadable or empty
password file fails closed. The same functions also performed the filesystem
access, mutated `postgresql_embedded::Settings`, emitted tracing events, and
recorded metrics.

The same question was raised against the extension hook and recorded as #236.
ADR 007 now records the crate-wide answer: the crate does not adopt mandatory
injected transport and storage boundaries, and direct filesystem, process and
network access stays behind focused helpers. It also allows a targeted
interface when a supported alternate backend, a specific defect or a test
hazard justifies one, provided the proposal is revisited in its own ADR rather
than imposed on a module by habit.

Password reuse is that targeted case. Its policy and its filesystem access sat
in the same functions, so the decision table could only be tested by staging
directories and permissions. The public API also exposes the two paths, so the
policy cannot move behind a public trait object without changing what callers
compile against. A private seam is the smallest change that separates the two
concerns.

Issue #231, which builds a test cluster from resolved configuration rather than
the process environment, keeps its existing configuration surface regardless of
this decision.

## Decision drivers

- Domain policy must be testable without staging a filesystem.
- The existing public API, configuration surface, error contract, telemetry
  labels and password-file location must not change.
- A consumer that only wants the default behaviour must pay no wiring cost.
- The decision must stay consistent with ADR 007: targeted and private, not a
  crate-wide architecture and not a public generic or trait object.
- The decision must be recorded in this repository rather than only in a
  review thread.

## Considered options

1. **Leave the module as it is.** Rejected: the policy would keep depending on
   `std::fs`, `camino`, `tracing` and `postgresql_embedded`, so the same review
   finding would recur on every change to password reuse.
2. **One adapter for every bootstrap subsystem.** Rejected: it would contradict
   ADR 007 and couple password reuse to the extension hook, whose focused
   helpers are already accepted. The extension hook keeps its model.
3. **A private password-store port with the default adapter injected inside
   the existing wrappers.** Chosen.

## Decision outcome

Password reuse adopts a private password-store interface:

- `src/bootstrap/prepare/password/mod.rs` stays the facade. It keeps the public
  `stored_cluster_password`, `reuse_existing_password` and
  `PasswordReuseOutcome`, constructs the default adapter, and remains the only
  place that mutates `Settings`, emits the `password_reuse` event or records a
  metric.
- `src/bootstrap/prepare/password/policy.rs` owns the private `PasswordStore`
  port and the decision table. It names no `std::fs`, `camino`, `tracing` or
  `postgresql_embedded` type. Its functions take `&S where S: PasswordStore`,
  so a test can drive every branch with an in-memory store. The decision's
  `Debug` rendering redacts the adopted password.
- `src/bootstrap/prepare/password/filesystem.rs` owns
  `FilesystemPasswordStore`. It resolves the `PG_VERSION` marker and the
  password file, performs the bounded read, and translates I/O results into the
  private `PasswordQueryFailure` that carries a bounded label and a categorized
  `BootstrapError`.
- `stale_password.rs` calls the same `filesystem::has_cluster` probe that the
  adapter uses for its `PasswordStore` implementation. It therefore receives
  the same `probe_failed` conversion as password reuse without opening the
  password file.

### Why the failure stays `PasswordQueryFailure`

The coding plan's typed shape, an associated `Cause` plus separate
`PasswordFileFailure` and `ProbeFailed` enums, was considered and not adopted.
`PasswordQueryFailure` is already the domain-shaped result the policy needs: it
carries a bounded outcome label, the matching bounded metric label and one
categorized `BootstrapError`, and the policy never inspects any of them beyond
passing the value through. A generic cause plus a second refusal enum would
duplicate the seven labels and the error-kind contract already pinned by the
tests without removing the policy's dependence on the failure type. Keeping one
failure type preserves exactly one event and one metric per branch and keeps
the public error messages unchanged. The policy remains free of paths,
filesystem calls, tracing calls, observability calls and
`postgresql_embedded::Settings`.

The port is a generic parameter rather than a trait object or a function
pointer: the facade always injects the filesystem adapter, so the abstraction
costs no allocation, no vtable, and no installation through process-wide state.
It is private, so a consumer of the public API sees no change and no new type
appears in a public signature. The existing tests that stage real directories
remain the fidelity check for the adapter; the new policy tests use a fake
store to prove the decision table and failure propagation without I/O.

Consistent with ADR 007, this is not a crate-wide port-and-adapter
architecture. The extension hook keeps its focused helpers, and a later
subsystem that proposes its own boundary would follow this pattern only if it
has a similar local justification and records its own decision.

## Consequences

- The password policy can be tested without `tempfile`, permissions or a
  `PG_VERSION` marker, while the adapter tests keep proving the real I/O
  contract.
- The public API, metrics, tracing labels and error messages are unchanged.
- ADR 007 remains the crate-wide decision; this ADR records one permitted
  targeted seam rather than superseding it.
- A future subsystem with the same entanglement can cite this ADR and decide
  its own private seam instead of inheriting an oversized shared adapter.
- CodeRabbit's Domain Architecture concern is resolved for password reuse
  without changing the extension hook's accepted model.
