# Durable queue ownership stage 1: committed WAL + restart fencing

**Status: host-only executed model; native Atto actor / AMQP durability NOT EXECUTED.**

RabbitMQ [PR #10](https://github.com/atto-poc/atto-rmq-clone.atto/pull/10) and [PR #16](https://github.com/atto-poc/atto-rmq-clone.atto/pull/16) are now merged into `main`, providing the checksummed WAL reference and an independent Raft gate. This draft was reconciled with both using an explicit two-parent Git merge and now targets `main`. Stage 1 adds `model/rust-core/src/durable_queue.rs`, an independent Rust single-writer owner that can recover *queue state*, not merely opaque WAL bytes. No AMQP/TCP listener or native Atto actor calls this reference implementation.

## Owner contract

- Exactly one writer holds the WAL lease for a private local directory. A reopen replays every committed event and persists a **new generation** before admitting any commands. Stale generation tokens are rejected prior to appending.
- An event envelope contains a fixed `DQA1` marker, event type, generation, message ID, bounded payload length and data, under the WAL's separate CRC. Any committed malformed actor event fails closed.
- The only events are `Begin`, `Enqueue`, `Reserve`, `Ack` and `Nack`. Each is appended to the WAL and verified durable (WAL fsync, manifest fsync, same-directory rename, directory fsync) before the in-memory owner applies the transition and returns an acknowledgment.
- `Begin` requeues leases that were not durably settled, marking them redelivered. A durably acknowledged message never returns after restart. Message IDs do not recycle.
- Per-owner limits: 10,000 live messages, 16 MiB live payload and at most 4 MiB minus the event envelope per command. The underlying WAL enforces 64 MiB total log capacity; compaction is not yet implemented.
- Ordinary rejection (stale generation, wrong delivery tag, oversized payload) happens **before** any journal mutation. An I/O failure poisons the underlying WAL and forbids further successful appends until a fresh verified reopen.
- The generation is a replay/epoch **fencing value, not authentication**. This model is one local writer, not a distributed consensus group.

## Executed acceptance tests

`model/rust-core/tests/durable_queue_process.rs` starts a **separate OS process** that prints a receipt **after** the WAL append returns and flushes stdout. The parent issues a real OS `SIGKILL`, waits for exit, and reopens the same journal.

1. Confirmed enqueue survives crash; a subsequent fsynced ACK remains settled across another restart.
2. In-flight delivery killed before ACK reappears as redelivered; stale generations and double settlement fail.
3. Fsynced ACK immediately before kill cannot be redelivered.
4. Committed invalid event data cannot masquerade as a valid actor operation, even if the WAL envelope CRC is correct.

These are **Rust host processes**, not native Atto guest processes. They prove neither abrupt power loss through volatile disk caches nor every fsync crash point. The previous WAL tests cover torn tails, checksums and temp manifest collisions separately.

## Native AttoLang integration contract

`src/queues/durable_gate.atto` supplies independently authored scalar predicates with snake_case methods. A real `ClassicQueueActor` must use these as *defense-in-depth* only: a boolean predicate is not a storage capability or a proof of fsync. The native `src/server.atto` currently owns an in-memory queue and must **not** advertise persistent confirms or accept durable queue declarations. [PR #35](https://github.com/atto-poc/atto-rmq-clone.atto/pull/35) explicitly rejects such declarations; it is a separate draft and is not a dependency of this Rust-only stage.

Before enabling durability:

1. Add backend-supported actor-owned **asynchronous file** APIs, cancellation-safe buffer ownership, and one-writer lease enforcement.
2. Make the actor serialize `Enqueue/Reserve/Ack/Nack` through the journal **before** publishing any reply or dispatching deliveries; persist metadata and queue-generation fencing. A crash after fsync but before AMQP delivery must be handled as an ambiguous outcome, never invented success.
3. Verify native Java/GraalVM actor execution with an independent AMQP TCP client and real `SIGKILL`/restart on the same durable queue. Record exact compiler/guest SHA and nonzero executed guest steps.
4. Prove directory sync and atomic replacement semantics on every targeted filesystem and enforce quotas/backpressure and supervisor notices.
5. Add separate LLVM/.NET parity checks; for replicated quorum queues, verify Raft log matching, majority durability, term/vote persistence and membership safety rather than reusing this local-only owner.

**Publisher confirms for durable queues stay disabled.** The Rust child prints `ACKED` as a *host model durability receipt*, not an AMQP publisher acknowledgment.
