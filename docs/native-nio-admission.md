# Atto native NIO guest acceptance smoke — separately gated

> **Updated 2026-11-11:** The historical receipts below attest the old guest
> blob `c68b33eb...`. A fresh [exact-blob compiler-backed run #43124848591](https://github.com/voxletra/voxletra-e2e/actions/runs/43124848591)
> executed the new namespaced blob `b7efa20ae6a690ba191b71312e1b585d9dd4b5fc`
> with a **patched** Java parser: 4/4 JUnit tests passed, including 1 real
> Atto guest/Rust-client preface test and 3 parser cases. The earlier unpatched
> compiler failed at line 1; Java mainline and out-of-line namespace actor
> runtime are still NOT_VERIFIED. See
> [native-amqp-roundtrip-gate.md](native-amqp-roundtrip-gate.md) for full-broker admission.

This repository now has a **one-connection binary echo fixture** in `examples/native-async-nio-actor-echo.atto` and a Rust client integration test in `tests/rust-wire/tests/native_atto_guest.rs`. It was transcribed from the compiler's real guest test shape in [Java PR #2894](https://github.com/ores-truffle-oreslang/oreslang-source.java/pull/2894), which uses `network.listen_async`, `listener.accept_async`, `socket.read_bytes_async` and `socket.write_bytes_async` on NIO2 Futures.

**This is an opt-in smoke, not default CI success.** The Java PR #2894 describes **3/3 real compiled guest tests passing** on a separate private carrier, but this repository's exact fixture has **NOT_EXECUTED** until its own Rust client runs against a pinned genuine compiler/runner. Do not claim production broker completion based on upstream tests.

Run with a real guest launcher installed and configured to permit only NETWORK and ACTOR_SPAWN (no ambient filesystem or shell capabilities):

```sh
ATTO_NATIVE_GUEST_LAUNCHER=/absolute/path/to/pinned-oreslang-compiler \
  cargo test --manifest-path tests/rust-wire/Cargo.toml --offline \
  --test native_atto_guest -- --ignored --nocapture
```

The command requires that the launcher accept a source pathname and execute the guest with its capability grants. If it does not, use a pinned wrapper script with bounded arguments, no secrets and explicit capability policy. No Python.

This temporary **legacy inline actor** is solely for NIO guest execution proof. Production broker `ConnectionActor`, `ChannelActor` and queue/exchange declarations remain **namespace-based** with `declare actor`, private `external mtd` lifecycle ingress and critical-only sealed state. Java [#2892](https://github.com/ores-truffle-oreslang/oreslang-source.java/pull/2892) explicitly reports static-only lowering for that source form. It is not runnable just because NIO echo works with a legacy inline actor. Port 15673 must be free and loopback scoped.

**Next gate:** integrate Java #2892 actor ingress/state lowering with #2894 NIO future sockets, then drive the actual Atto broker with the 17+ Rust AMQP real-socket vectors, followed by native LLVM parity. Verify exact compiler SHA + source tree + executed nonzero-step job receipts.

## First AMQP preface guest candidate — deliberately not a broker
`examples/native-async-nio-amqp-preface.atto` attempts a real Atto async-NIO
socket and **legacy-inline** actor mail turn to read the 8-byte AMQP 0-9-1
preface and return exactly one `connection.start` method frame. It is a
**one-connection, bounded 8-read/8-byte loopback-only protocol probe**. It intentionally
does not send `connection.tune`, authenticate `connection.start-ok`, maintain
channels/queues or provide a production TCP decoder. Up to 8 fragmented preface reads are
accepted; malformed or truncated input fails closed. Do not label it a working AMQP 0-9-1 server.

`tests/rust-wire/tests/native_atto_preface.rs` validates class=10, method=10,
the server properties / `PLAIN` / `en_US` bytes and guest process exit using
the existing independent Rust wire decoder. It is `#[ignore]` until a real
pinned Atto Java/Truffle launcher executes the guest; the Go reference must
never stand in for this test.

Run only with verified Java compiler #2894 or a subsequent equivalent compiler
snapshot, explicit NETWORK and ACTOR_SPAWN capabilities, and a free loopback
port 15674:

```sh
ATTO_NATIVE_GUEST_LAUNCHER=/path/to/pinned-real-atto-runner \
  cargo test --manifest-path tests/rust-wire/Cargo.toml --offline \
  --test native_atto_preface -- --ignored --nocapture
```

This test is **NOT_EXECUTED** until real compiler-backed JUnit/guest receipts
appear; the namespace actor runtime in Java #2892 remains static-only, and the
production `src/main.atto` stays fail-closed until actual actor/transport
integration and full AMQP authentication are implemented.

## Fragmented preface handling (revision)
The preface candidate now uses a bounded `List<int>` accumulator and a
maximum of eight sequential `read_bytes_async(remaining)` operations. A
successful short read does **not** imply message completion; EOF before eight
bytes explicitly retires the guest socket. No read or state loan crosses an
actor critical section. The legacy-inline actor is spawned and receives the validated eight-byte
message only after the entire header has passed protocol/version validation. This is still a **legacy inline
actor smoke**, not namespace `external mtd` lowering.

The independent Rust guest-client vectors must send the same eight-byte
header in 1-byte, 2+3+3-byte, and complete slices; malformed versions,
premature EOF, and no unsolicited `connection.start` on bad preface are
negative gates. These vectors have now executed via the standalone Rust client on an exact
Atto guest source blob in the private compiler carrier (see receipts below).
The in-repo `#[ignore]` standalone guest-launcher test remains **NOT_EXECUTED**
unless explicitly enabled; ordinary Rust/Go CI never substitutes for guest proof.

**Compiler/type-check gate:** the Java #2894 draft NIO writer admits `List<int>`, not an arbitrary `Array<int>` receiver. The source now creates both the reassembly buffer and outgoing frame using `List<int>`. The Rust source-byte test remains static-only, while real guest integration cases are ignored unless explicitly run with a pinned compiler. Real parser/typechecker, JVM/Truffle execution and Rust network evidence are
recorded below for the pinned guest blob, not for namespace actors.

## Exact native guest + Rust client receipts — 2026-11-11

**PASS — concrete scope:** Java/Truffle Atto compiler executes the actual
`examples/native-async-nio-amqp-preface.atto` source, accepting an 8-byte
AMQP 0-9-1 preface fragmented into eight separate TCP writes, and returns the
canonical 36-byte `connection.start` frame. A separately compiled **Rust TCP
client** performs positive and negative wire checks, not a Java/Go mock server.

- Original Atto guest Git blob: `c68b33eb3c8be82c8debea04b8d02effa263b623`.
- Latest Rust client Git blob: `7a5415736520ecc388b09dac5abdd888392bee18`.
- [Run #43101948031](https://github.com/voxletra/voxletra-e2e/actions/runs/43101948031): first real compiler-backed Atto preface test, 1/1 JUnit passing (Java test client).
- [Run #43102546151](https://github.com/voxletra/voxletra-e2e/actions/runs/43102546151): independent Rust binary validates real compiled Atto guest TCP response, JUnit 1/1 passing.
- [Run #43103072988](https://github.com/voxletra/voxletra-e2e/actions/runs/43103072988): real Rust client positive + wrong protocol version + premature EOF, JUnit 1/1 passing.
- [Run #43103297359](https://github.com/voxletra/voxletra-e2e/actions/runs/43103297359): **latest pinned Rust client** `7a541573...`, exact guest blob and NIO compiler SHA checks; 1/1 compiler-backed JUnit PASS, no skipped tests; all three scenarios pass.
- Private read-only CI carrier branch: `voxletra/voxletra-e2e@validation/atto-rmq-compiled-preface-20261111`, carrier head `e7a6fd741d332ac036682f7dd67767bfd9e3836f`. Java NIO compiler snapshot is older selected source with compiler blob pins `4b1a512bbd0d9cf33692bb2ed2649b133d615345` (TypeChecker), `df597aad62d431e3b4ebddd4539b785bebf4ae4b` (OresEvalRootNode), `32832a78cbd1b8eb24feb307db656f055cbe8746` (AsyncNioTcp). This is not latest Java mainline certification.

**Test security:** Only loopback NIO2 is exposed. Legacy shared actors need
`NETWORK,ACTOR_SPAWN,SHARED_MEMORY` in the isolated test Context. Never grant
`SHARED_MEMORY` implicitly to a production private/isolated actor. Negative
cases substitute only the loopback port (15675/15676) in the original Atto
source to avoid TCP rebind races, and require the guest to terminate normally.
Neither context is publicly bound or given filesystem or shell access.

**Still failing closed / NOT_EXECUTED:** namespace `declare actor` +
`external mtd` runtime dispatch, critical sealed-state guest transitions,
full AMQP 0-9-1 authentication/tune/open/channel negotiation, native Atto
exchange/classic FIFO queue publisher-confirm/ACK, disk WAL/fsync/crash recovery,
Raft quorum replication, LLVM/NativeAOT parity, and remote TLS/authz.
Do not deploy or merge this milestone as a complete RabbitMQ clone.
