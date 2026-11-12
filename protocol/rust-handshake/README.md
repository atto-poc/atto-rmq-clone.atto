# AMQP 0-9-1 connection handshake — fail-closed reference oracle

**Scope:** independent *Rust specification and executable negative tests* for
AttoRMQ's future `ConnectionActor`. This crate is **not** the production Atto
broker, network listener, credential store, or authentication provider.

States: `ExpectPreface → ExpectStartOk → ExpectTuneOk → ExpectOpen → Open`;
every malformed/unauthorized/out-of-order wire transition irreversibly
enters `Closed`. All AMQP method frames are bounded, channel zero, complete,
strictly terminated. It parses only empty client-properties tables; nonempty
tables fail closed until a fully bounded AMQP field-table parser is added.

SASL PLAIN authentication requires an injected `Authenticator` implementation;
`DenyAll` is the default. No usernames/passwords persist in session state,
are logged, or cross actor mailboxes. The test-specific `OnlyTestUser`
credential is *never* a deployable credential.

`connection.start-ok` must succeed with the authenticating callback before
the model emits `connection.tune`; `tune-ok` must stay under offered bounds;
`connection.open` is restricted to vhost `/`. The oracle emits
`connection.open-ok` only after valid auth/tune/open. Client channel methods
are not yet implemented and are rejected.

**Not implemented:** TCP-fragment reassembly, per-frame parser integration
with Atto NIO, namespace `external mtd` guest dispatch, state persistence,
publish/consume/ACK, broker authentication service, TLS/vhost ACLs.
In the production actor these decisions must be implemented in critical
actor-owned state with generation fencing, never delegated to a Rust broker
or given unchecked raw state access.

Run real Rust test and lint:
```sh
cargo fmt --manifest-path protocol/rust-handshake/Cargo.toml --all --check
cargo test --offline --manifest-path protocol/rust-handshake/Cargo.toml --all-targets
cargo clippy --offline --manifest-path protocol/rust-handshake/Cargo.toml --all-targets -- -D warnings
```
Only a compiled `.atto` guest executing the same state transitions counts
as native Atto broker evidence; this crate's checks prove the protocol
reference invariants, **not** guest execution.

## Native Atto scalar predicates — exact-source executable evidence

The companion `src/protocol/connection_gates.atto` begins with
`use namespace protocol;` and contains **pure Atto**, rather than Rust
broker dispatch, predicates for admitted phase/class/method, tune bounds,
and channel-zero method-frame shape. These are necessary preconditions
only: `ConnectionActor` must still authenticate credentials, verify vhost,
own the critical negotiation phase, decode complete frames, and fence its
supervisor/session generation before any transition.

The independently funded [compiler-backed carrier run #43141227115](https://github.com/voxletra/voxletra-e2e/actions/runs/43141227115)
executed on carrier head `fd5ebf5a493357c51efc8ea4e3c89056bb3c2dfb`.
It verified the exact Atto guest source blob
`b620aaed5beb2190a4285f48ae54897617744872`, the pinned
Java/Truffle parser/runtime blobs, then ran **5/5 JUnit tests, 0 skipped**.
One JUnit test compiled and executed 21 positive/negative predicate
vectors from this exact source within the Atto guest, returning zero
only after every vector passed. The other tests checked the canonical
namespace parser and compiled Atto NIO preface with an independent Rust
TCP client. Source-only Rust checks also run in this PR's own CI.

This is a **real guest scalar-semantics proof**, not a working
`ConnectionActor`, an authenticated broker, a real session state
transition, a 1,000-message round trip, a native AOT build, or LLVM
parity. Keep those release gates separate.
