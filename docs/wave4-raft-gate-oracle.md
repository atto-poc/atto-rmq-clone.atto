# Wave 4, stage 0: majority-commit gate reference model

The dependency-free Rust `model/rust-core/src/raft_gate.rs` is a **small independent oracle** for three fixed voters. It does not implement Raft: no actual election RPCs, persistent term/vote, Write-Ahead Log replication, log-matching proof, AppendEntries, snapshots, network partitions, actor execution or queue-state application.

The gate takes **attestations**, not packets. Callers are responsible for proving each attested prefix was fsynced and log-matched in a separate implementation. It tests the following arithmetic and fencing rules:

- Two distinct authorized votes including the candidate are required for a term to be admitted; a candidate lacking the committed prefix is rejected.
- Only the active leader and current term can propose. A leader must have the entire modeled log prefix first.
- A follower's attested durable prefix cannot go backward or beyond the proposed log.
- A majority of durable prefixes advances commit only for a **current-term** entry; earlier-term entries become committed as its prefix.
- Stale-term acknowledgments and proposals are rejected. Duplicate votes cannot masquerade as quorum.

Rust validation:
```sh
cargo fmt --manifest-path model/rust-core/Cargo.toml --all --check
cargo test --manifest-path model/rust-core/Cargo.toml --offline --all-targets
cargo clippy --manifest-path model/rust-core/Cargo.toml --offline --all-targets -- -D warnings
```

**Remaining issue #4 P0 gates:** native Atto per-queue Raft actors with persisted currentTerm/votedFor/log; safety-vetted RequestVote/AppendEntries and election timeouts; verified log matching and follower fsync; deterministic queue enqueue/reserve/ack/requeue application; majority commit then AMQP confirm; snapshots, compaction, membership safety; fault-injected three-node run with 1/2 partition, kill/restart/corruption/reordering, and no minority confirmations. Test exact source/compiler head and nonzero executed guest steps on Java and LLVM.

**DO NOT** treat the oracle's majority commit result as authorization to confirm messages or enable quorum queues. The reference model assumes external durability/log evidence that has not yet been implemented.
