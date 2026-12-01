# AttoRMQ — AMQP 0-9-1 RabbitMQ-compatible broker (experimental)

## Native AttoLang AMQP 0-9-1 broker, 2026-11-14 (current)

`src/server.atto` is an AMQP 0-9-1 broker core written entirely in AttoLang: frame codec, handshake, channels, exchanges (direct, fanout, topic), queues, consumers with prefetch, acks/nacks/requeue, `basic.get`, publisher confirms and mandatory returns. It passes **38/38** black-box checks in `tools/amqp-conformance`, the same checks RabbitMQ 4.4.0 passes. Throughput on the Java backend is about 5% of RabbitMQ, far below the 70% target. Queues are in memory only, and LLVM and .NET cannot compile it yet. Evidence and causes: [docs/NATIVE_ATTO_BROKER_2026_11_14.md](docs/NATIVE_ATTO_BROKER_2026_11_14.md).

The sections below describe the earlier bootstrap (Go reference server, preface-only guest).

AttoRMQ targets the **traditional RabbitMQ broker model**: TCP connections, multiplexed AMQP 0-9-1 channels, exchanges and bindings, competing consumers, acknowledgements, classic queues, and replicated **quorum queues**. RabbitMQ Streams / Kafka-style log consumers are intentionally out of scope.

> **Status: experimental bootstrap, NOT a production broker.** Source-only designs and host reference behavior must not be confused with compiled AttoLang guest execution. Features that lack durable, independently executed evidence are incomplete.

## Repository policy
* **Single repository** for all AttoLang code, host adapters, tests, CI, documentation, and deployment.
* Put broker logic in `.atto` files by default. Host code must be marked as an adapter or a temporary **reference**, not misrepresented as native AttoLang.
* Preserve strict ownership: a queue actor exclusively owns queue state; AMQP delivery tags belong to channels; immutable payloads can be safely shared only with valid loans/generations.
* Quorum queues use **Raft internally** and still expose queue/ack semantics, never a stream consumer API.
* Fail closed for unimplemented security, protocol, durability and replication capabilities.

## Planned execution path
1. Admission/CLI and protocol contracts; verified frame parser and real socket tests.
2. Connection/channel actors, exchanges, classic queue engine, acknowledgements/confirm semantics.
3. Journal, crash recovery and publisher confirms with durability evidence.
4. Raft quorum queues, network partitions and recovery.
5. AuthZ/TLS, observability, benchmarks, native AOT and deployment hardening.

## Verification contract
Document the *exact Git commit/tree*, executed CI job steps, input compiler/runtime revision, and test outcome. A zero-step job is runner-admission failure, not proof of a passing test. No claims of AttoLang native compilation or quorum durability without runtime evidence.

See [Architecture](docs/architecture.md), [Compatibility matrix](docs/amqp-compatibility.md), [Raft safety](docs/raft-invariants.md), and [Roadmap](docs/roadmap.md).

**Official compatibility references:** [AMQP 0-9-1](https://www.rabbitmq.com/tutorials/amqp-concepts), [channels](https://www.rabbitmq.com/docs/channels), [publisher confirms](https://www.rabbitmq.com/docs/confirms), [quorum queues](https://www.rabbitmq.com/docs/quorum-queues).

## Verified compiled AttoLang AMQP preface milestone (2026-11-11)

The **experimental preface-only** Atto guest at `examples/native-async-nio-amqp-preface.atto` has been compiled and executed by a pinned Java/GraalVM Truffle Atto compiler snapshot (guest Git blob `c68b33eb3c8be82c8debea04b8d02effa263b623`). An **independent Rust TCP client** at `tests/rust-wire/src/bin/amqp_guest_probe.rs` (blob `7a5415736520ecc388b09dac5abdd888392bee18`) passed three real-guest scenarios: fragmented valid AMQP header and canonical 36-byte `connection.start`, unsupported protocol version rejected, and EOF-truncated header rejected without a response.

[Executed private source-pinned guest/Rust CI #43103297359](https://github.com/voxletra/voxletra-e2e/actions/runs/43103297359): source verification, Rust client build, genuine compiler+Truffle guest JUnit, **1 test/0 failures/0 errors/0 skipped**. The compiler snapshot is a development candidate; **not** Java mainline or LLVM parity. This temporary guest uses legacy inline actor syntax and explicitly scoped `SHARED_MEMORY` in its test context. The intended namespace `external mtd` actors and production `src/main.atto` remain non-executable/fail-closed.

This is **not a working RabbitMQ broker**: no `start-ok` authentication, `tune/open`, channels, publish/consume/ACK, persistent classic queues or replicated quorum queues have executed in Atto. [Evidence and next gates](docs/native-nio-admission.md).

## Independent Java/Rust queue models (NOT an AMQP Java broker)

The Rust classic queue oracle now queries indexed per-channel credit and delivery tag ranges. The new Java `reference/java/ClassicQueueReference.java` separately models bounded FIFO, per-channel credit, ACK/NACK, close/requeue, incarnation fencing, and ownership copies. CI runs both test suites, including many-client tests. Neither implementation is a persistent or networked classic-queue broker; the Go reference continues to provide the AMQP TCP test target.

## Independent Rust TCP compatibility tests

The reference server is written in Go solely as a temporary, loopback-only wire implementation. **Rust is the independent black-box protocol test client** (no Python, no external crates), and both Rust tests and the existing Go race tests run in CI.

```sh
(cd reference/go && go build -o /tmp/atto-rmq-reference .)
ATTO_RMQ_REFERENCE_BIN=/tmp/atto-rmq-reference \
  cargo test --manifest-path tests/rust-wire/Cargo.toml --offline --all-targets
cargo clippy --manifest-path tests/rust-wire/Cargo.toml --offline --all-targets -- -D warnings
```

The tests exercise actual TCP connections, frame boundary/mutation behavior, multiple AMQP channels, ACK/requeue, duplicate consumers, publish limits, topic bindings, exclusive queue cleanup, and negotiated frame sizes. See [the current audit](docs/audit-2026-11-11.md) for vulnerabilities, fixes and outstanding evidence. Passing these tests **does not** establish native Atto actor, durable classic queue, or Raft quorum functionality.

## Wave 3 WAL oracle (not durable broker storage)

The independent Rust model now includes a checksummed, fsync-and-manifest WAL **oracle** with restart and corruption regressions. See [Wave 3 WAL stage 1](docs/wave3-wal-oracle.md). This is not wired to the native Atto actor engine, does not persist real AMQP topology or settlements, and does **not** authorize durable queue declarations, publisher confirms, or deployment.

<!-- atto-poc-roadmap-v1 -->
## Implementation roadmap

Proposed work, not verified functionality. Preserve existing evidence and holds.

**First executable demo:** Route messages by direct and topic keys, acknowledge and redeliver after consumer loss.

### Architecture
- exchange router
- queue actors
- delivery ledger
- client adapter

Use typed operations, explicit state ownership, bounded queues and replaceable I/O adapters.

### Milestones
1. Define state, operations, errors, package entry point and deterministic reference fixture.
2. Implement the components above and compare the demo against the reference.
3. Add applicable concurrency, cancellation, backpressure, resource bounds and negative tests.
4. Add applicable persistence and networking; exercise interruption, duplication and recovery.
5. Check domain invariants through property tests and bounded model checking or SMT where appropriate; record assumptions and counterexamples.
6. Qualify real guest execution and benchmark throughput, p50/p95/p99 latency, peak memory and allocations on pinned workloads.

### Acceptance
- No acknowledged message redelivered within defined model; bounded queue and explicit delivery semantics.
- Distinguish planned, implemented, executed, host-only, unsupported and NOT_EXECUTED; zero-step CI is not evidence.
- Test applicable Java, Rust, LLVM, Forge, Cranelift, .NET, WASM and JS independently. AOT/zero guest GC are targets where supported; pin source/compiler SHAs and runner receipts.
- Keep reproducible fixtures and report compiler/runtime/library gaps upstream.

Layout: `src/` domain/adapters, `tests/` fixtures, `formal/` models, `bench/` workloads, `docs/` evidence. See [spec](https://github.com/atto-lang/atto-spec) and [POC conformance](https://github.com/atto-poc/atto-poc-conformance).
<!-- /atto-poc-roadmap-v1 -->

<!-- atto-poc-implementation-v2 -->
## Detailed implementation design (proposed)

### Components and ownership
Exchange actor, routing table, queue actor, acknowledgment ledger. Typed message contracts, explicit owners, bounded buffers.

### Algorithm and implementation order
Implement direct exchange first; route to bounded queues; use delivery tags scoped to consumer session, explicit ack/nack and bounded redelivery. Add topic matching and persistence after deterministic routing.

### Executable acceptance workload
Publish 100 labeled messages to two queues; disconnect consumer before ack, reconnect and verify redelivery; reject invalid ack and queue overflow.

### Formal obligations
Check routing oracle equivalence, no acknowledged message redelivery within stated session model, and bounded unacked deliveries. Document assumptions, bounds, solver and counterexamples; model results do not certify compiled guests.

### Benchmark
Routing throughput, fanout cost, redelivery delay and queue memory. Pin workload, source/compiler SHA, environment and actual runner; report raw samples, allocation and peak memory.

### Delivery gates
- Deterministic Atto fixture and independent oracle; negative cases.
- Execute real guest, then add persistence/transport and interruption tests as applicable.
- Formal checks and applicable backend parity; AOT/zero-guest-GC require evidence. Host-only and zero-step CI are not executed guest evidence.
<!-- /atto-poc-implementation-v2 -->
