# P0 native Atto AMQP round-trip admission (not yet passing)

**Release status: BLOCKED.** This PR adds an executable *acceptance test*, not
a compiled broker. The production `src/main.atto` is intentionally fail-closed;
the Rust/Go reference behavior must not be reported as native guest parity.

## What changed and what does not change

- All tracked `.atto` files must start, on line **one**, with
  `use namespace identifier;`. The repository-wide shell gate and four
  negative mutations execute in the ordinary PR CI.
- The actual compiled-guest acceptance test lives in
  `tests/rust-wire/tests/native_atto_roundtrip.rs`. It sends a real
  AMQP 0-9-1 preface, PLAIN start-ok, tune-ok, open, channel.open,
  queue.declare, one binary publish/get/ACK smoke with an empty-queue barrier, followed by 1,000 binary basic.publish contents, then 1,000
  basic.get + explicit ACK operations. Finally it verifies basic.get-empty.
- The test remains `#[ignore]` in ordinary Rust/Go CI. It **must fail**
  when pointed at the current `src/main.atto`, which refuses to start.
  It cannot be marked passing until the namespace actor runtime, full
  negotiation and guest network/mailbox wiring exist.

## New exact-source compiler evidence

A fresh compiler-backed [carrier run #43124323127](https://github.com/voxletra/voxletra-e2e/actions/runs/43124323127) first **FAILED** at `1:1` because the older Java parser rejected `use namespace examples;`. The isolated parser patch recognizes contextual `use namespace <flat-name>;` and preserves legacy `namespace`; the [final retest #43124848591](https://github.com/voxletra/voxletra-e2e/actions/runs/43124848591) **PASSED** after checking exact guest and compiler blobs, building a Rust TCP client, then executing 3 parser JUnit checks and 1 real guest JUnit with zero skipped/errors/failures. The source blob matched the current repository's `examples/native-async-nio-amqp-preface.atto` exactly. This is a **patched compiler candidate**, not certified Java main or native namespace actor dispatch. Java PR #2892 now contains the parser fix and additional negative tests; its own exact-head verification remains separate.

## Compiler prerequisites

1. Integrate upstream Java compiler namespace `declare actor`,
   sealed state, `external mtd init/receive`, critical-only mutation
   and negative direct-call/borrow checks (Java PR #2892 is a draft).
2. Integrate the Java async NIO2 socket Futures (Java PR #2894 is a draft).
   The old compiler-backed AMQP-preface receipt covered a **different
   source Git blob before the new `use namespace` header**.
   Recompile the exact current blob; never relabel the older receipt.
3. Replace the fail-closed `src/main.atto` with an actually compiled
   loopback-only broker: handshake/authentication, channel state,
   exchange/default routing, classic queue ownership and ACK settlement.
   Keep protocol/queue logic in Atto actors; Rust host is primitives-only.
4. Run Java guest and independent Rust client, then repeat on LLVM/AOT
   with the same wire vectors. Keep source, hosted guest and backend
   parity results in separate rows.

## First runtime-controlled namespace actor bootstrap (limited)

`examples/native-namespace-return-only.atto` is **byte-identical** to the
Java namespace-actor bootstrap fixture (Git source blob
`b210f9d50a5c437af9d900c22615aca83babbbd3`). It contains a single
`declare actor Probe;` with private `external mtd init` and
`receive(ActorMail<int>)`, both limited to `return;`. The Java-only,
package-private bootstrap executes it through the existing
`ActorRuntime.ActorCodeExecutor` and preserves the ordinary TypeChecker's
mandatory nonexecution fence.

Funded [carrier #43146915489](https://github.com/voxletra/voxletra-e2e/actions/runs/43146915489)
executed **6/6 non-skipped JUnit** on exact file blobs: actor initialization,
two mailbox turns and drain; wrong-type mail rejection; attempted direct
entrypoint calls; unsupported declaration rejection; normal TypeChecker
fail-closed; and stale ActorRef rejection after reincarnation.

**Not yet:** a guest-executable `ConnectionActor` source, actor-owned state,
`critical` write lowering, a working AMQP broker, a normal
Graal/Atto namespace guest execution path, or full-PR-tree evidence. The
carrier tree differs from the upstream PR tree, and the fixture's Rust
checks are source-shape checks only.

## Exact-tree guest execution

A separate trusted carrier **with the real Atto compiler installed** must
first verify compiler source commit, source tree, runner admission and nonzero
executed steps. Do not use the Go reference, a mock launcher or a zero-step
workflow to meet this gate.

```sh
set -euo pipefail
git rev-parse HEAD
git rev-parse 'HEAD^{tree}'
# Independently verify the actual compiler checkout HEAD/tree and its build.
export ATTO_RMQ_EXACT_TREE_SHA="$(git rev-parse 'HEAD^{tree}')"
export ATTO_NATIVE_BROKER_LAUNCHER=/absolute/path/to/reviewed-real-atto-launcher
cargo test --manifest-path tests/rust-wire/Cargo.toml --offline \
  --test native_atto_roundtrip -- --ignored --nocapture
```

The launcher is given `src/main.atto`, with the fixed test-only
`ATTO_RMQ_BIND_ADDR=127.0.0.1:15679`. It must actually compile and
execute the Atto guest with explicit `NETWORK` and `ACTOR_SPAWN`
capabilities and only the minimum extra capabilities required by its
verified actor implementation. No ambient filesystem/shell or public bind.
The test independently checks the Git tree pin using `git rev-parse`.
That check **does not attest the compiler binary**; the CI carrier must
also record and validate the compiler commit/tree and actual compilation
command.

## Evidence ledger

| Gate | Classification |
| --- | --- |
| Source namespace selector and four negative mutations | PR CI required |
| Go protocol + Rust wire reference | PR CI required; **reference-only** |
| Real legacy-inline Atto connection.start on old pinned blob | Previously executed; **superseded by header edit** |
| New header's real Atto preface recompile | **PASS** on separate patched Java/Truffle carrier [run #43124848591](https://github.com/voxletra/voxletra-e2e/actions/runs/43124848591), guest blob `b7efa20ae6a690ba191b71312e1b585d9dd4b5fc`, 4/4 JUnit executed with zero skips; **preface only, not full broker** |
| Namespace `external mtd`/critical state compilation | **NOT_EXECUTED** |
| Real Atto 1,000-message publish/get/ACK | **NOT_EXECUTED** |
| LLVM/AOT guest parity | **NOT_EXECUTED** |
| Durable WAL, quorum queues, TLS/public deployment | **NOT_IMPLEMENTED** |

Never advertise a complete broker based on the Rust deterministic oracle,
a Go reference, an ignored test, or a historical native preface receipt.
