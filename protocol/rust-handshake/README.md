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
