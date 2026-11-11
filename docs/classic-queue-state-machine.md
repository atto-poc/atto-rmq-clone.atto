# Classic FIFO queue actor — implementation and verification contract

**Current evidence:** deterministic Rust reference state machine in `model/rust-core` is executable and property-tested. Atto `src/actors/classic_queue.atto` and `exchange.atto` are **source contracts** and NOT guest-compiled/runnable. Native queue parity is pending.

## Queue ownership and ordering
- `ClassicQueueActor` owns one `ready` FIFO, one map of unsettled reservations keyed by **connection epoch, connection identity, channel number and incarnation, delivery tag**, and full byte/message quotas.
- `ExchangeActor` owns versioned binding tables and publishes read-only route snapshots. Duplicate bindings never cause duplicate deliveries to the same queue.
- On publish, check body <=4MiB, queue count <=10k, and byte budget <=16MiB **including unsettled messages**. Reject admission before taking any ownership; no false publisher confirm.
- On reserve, issue a channel-local, monotonic delivery tag; on explicit ACK free ownership and byte credits; on NACK-requeue and channel termination place unsettled messages back on ready FIFO with redelivery marker. No cross-channel ACK or stale-incarnation ACK.
- A consumer with prefetch N cannot hold >N unacked messages. Auto-ACK frees message quota immediately. No blocked I/O on the actor carrier.
- Close/STOP must seal ingress independently from a full DATA mailbox. Cleanup after quiescence and handle-generation fencing, never by a supervisor reading mutable queue state directly.

## Cross-process and memory
- Same-process immutable payload symbols/buffers may be shared with checked read-only leases and safe lifetime; mutable queue state stays actor-local.
- Over TCP, WAL, and between VMs, messages **must** be serialized and decoded with quotas. Never send raw pointers across VM or process.
- Raft quorum queues are a later independent actor implementation, with durable replicated commands, NOT the volatile classic actor model in this PR.

## Verification
```sh
cargo fmt --manifest-path model/rust-core/Cargo.toml --all --check
cargo test --manifest-path model/rust-core/Cargo.toml --offline --all-targets
cargo clippy --manifest-path model/rust-core/Cargo.toml --offline --all-targets -- -D warnings
```
These model tests establish invariants for a reference implementation; they **do not** prove the Atto guest matches until the exact `.atto` source is compiled and executed on Java/LLVM, with the same Rust client vectors and independent guest receipts.

## Lifecycle regression — closed channel incarnation fencing
The Rust oracle now retains explicit closed-channel tombstones. Once
`close_channel(Channel { epoch, connection, number, incarnation })` requeues
unsettled messages, that same channel identity may **never** reserve again
or settle a new reservation. A newer incarnation can reserve the redelivery
with tag numbering starting at one; the old identity is rejected instead of
reusing tag 1 and stealing a new message. Duplicate cleanup is idempotent.

The reference-model tombstone set is deliberately not a production allocation
contract. The real Atto `ChannelActor`/supervisor needs a **bounded**
generation-fenced registry with quiescent reclamation. No claim of physical
guest isolation or compiled actor state follows from these Rust oracle tests.
