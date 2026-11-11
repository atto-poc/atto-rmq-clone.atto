# Wave 3, stage 1: single-writer classic WAL durability oracle

This work addresses a **subset** of [issue #3](https://github.com/atto-poc/atto-rmq-clone.atto/issues/3). It adds a dependency-free Rust journal oracle at `model/rust-core/src/wal.rs` and negative tests. It is **not** a native AttoLang queue engine. The production broker must continue to reject durable queue declarations and must not issue AMQP publisher confirms based on this oracle.

## Durable-write protocol

- Require a pre-created trusted private local directory (on Unix, mode 0700) and acquire an OS-managed exclusive lock on `classic.lock`. This is a cooperative advisory lock: all writers must honor it.
- New stores create `classic.wal` with a fixed magic/version, fsync the WAL, create a checksummed `classic.meta` with committed offset 8, fsync the manifest, and fsync the parent directory.
- Each append writes a bounded `u32-le payload_length | payload | CRC32(length + payload)` record (4 MiB maximum). Fsync the WAL **before** advancing the authoritative manifest offset.
- Write the next offset with its checksum to `classic.meta.tmp`, fsync the file, atomically rename over `classic.meta`, and fsync the parent directory. Return success only after all steps succeed.
- Any append I/O error poisons the writer. A caller cannot infer success from a partial write or retry blindly.
- On restart verify the manifest (magic, length, checksum, committed offset) and every record inside its committed prefix before mutating storage. Missing bytes, bad committed CRC, bad record length and invalid metadata **fail closed**. Bytes beyond the manifest boundary are unconfirmed and may be truncated, whether their CRC is valid or not. An orphan temporary manifest is discarded only after the previous manifest verifies.
- Bounds: 4 MiB per opaque record and 64 MiB per oracle journal. There is no compaction, checkpoint, batching, encryption or per-broker production key management yet.

The authoritative commit boundary is the fsynced manifest, **not** "the last well-formed WAL record." This guards against accidentally promoting pre-crash writes into acknowledged publishes. A crash during or just after manifest rename can still leave the caller uncertain whether its operation took effect; subsequent broker work must define idempotent publisher-sequence deduplication and handle this ambiguity.

## Rust tests

```sh
cargo fmt --manifest-path model/rust-core/Cargo.toml --all --check
cargo test --manifest-path model/rust-core/Cargo.toml --offline --all-targets
cargo clippy --manifest-path model/rust-core/Cargo.toml --offline --all-targets -- -D warnings
```

`tests/wal_recovery.rs` verifies restart replay, variable-length binary payloads, unconfirmed tail truncation including temporary manifest leftovers, committed CRC tamper, manifest checksum tamper, committed-prefix truncation, concurrent writer lease exclusion, oversized record rejection and symlink/permission denial on Unix. These are process-level filesystem tests, **not** destructive kill -9 stage-by-stage fault injection. Record real run IDs/heads and executed job steps; a green workflow with zero executed steps is not evidence.

## Unfinished gates before issue #3 can close

1. Define and compile the actual queue journal command ADT in `.atto`: durable topology, enqueue with immutable message identity, reserve, ACK, NACK/requeue, delete and queue-generation fencing. Make replay deterministic and bounded; persist ready and unsettled ownership.
2. Bridge the Atto actor to a capability-gated async file primitive without blocking a carrier or exposing a file handle to another actor. Keep Rust as independent protocol/disk oracle, never as the broker's queue algorithm.
3. Implement a real storage lease and secure path-opening policy for the selected native runtime/filesystem, plus an explicit disk-full, restart and key-rotation policy. The oracle's cooperative lock alone is not a security boundary against malicious local processes.
4. Add atomic snapshot/manifest compaction, safe reclaim and replay idempotence, then implement `kill -9` fault injection at every write/sync/rename stage using Rust harnesses, with full bounded-memory and disk-quota evidence.
5. Connect publisher confirms only to verified durable commit points. For quorum queues, require separately verified majority-safe persistent Raft commit.
6. Run official AMQP clients through the compiled Atto TCP + queue guest on Java and LLVM, with head/tree SHA identity and nonzero executed steps. Compare recovery and publisher confirmation semantics with stock RabbitMQ.

**Production status: FAIL CLOSED.** No claim of persistent RabbitMQ-compatible queues, end-to-end durability, quorum replication or native Atto broker runtime follows from this journal oracle.
