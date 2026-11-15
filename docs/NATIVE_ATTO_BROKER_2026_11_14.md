# Native AttoLang AMQP 0-9-1 broker: executed evidence, 2026-11-14

`src/server.atto` is an AMQP 0-9-1 broker core written in AttoLang. The runtime provides only the spec chapter 26 primitives: async TCP with split halves, `Bytes` with big-endian codecs, and channels. Everything protocol-level is AttoLang code:

- the protocol header and frame codec, with the frame-end check;
- the start/tune/open handshake with PLAIN authentication;
- channel multiplexing and publish assembly (method, header, body frames);
- exchanges (default, `direct`, `fanout`, `topic` with `*`/`#`) and bindings;
- queues, server-named queues, and consumers with round-robin delivery and per-channel prefetch;
- per-channel delivery tags, ack and multiple-ack, nack/reject with requeue (`redelivered` set), `basic.get`;
- publisher confirms, mandatory `basic.return` (312), purge and delete;
- channel and connection exceptions with standard reply codes.

There is no Go reference server, Rust model or host bridge in the path.

## Architecture

- **Per connection:** a reader task handles frames, the handshake, channel state and publish assembly. A coalescing writer task drains the connection's outbox.
- **Broker:** one task exclusively owns exchanges, bindings, queues, consumers and unacked deliveries; there is no shared mutable memory. Unacked deliveries are keyed by (connection, channel, delivery tag), so acks are O(1), multiple-acks are O(range), and closing a channel or connection requeues its outstanding deliveries.
- **Shutdown and failures:** the broker is always the last writer to an outbox, because it sends the close sentinel. Sessions run in a supervised task scope, and a failed write drops only that connection.
- **v1 limits:**
  - queues are in memory (`durable` is accepted but not persisted, so data does not survive a restart);
  - heartbeats are not negotiated (tune proposes 0);
  - the message store is not compacted;
  - PLAIN `guest`/`guest` only;
  - no transactions, exchange-to-exchange bindings, priorities, TTLs, dead-lettering or quorum queues.

## Compiler

Java/GraalVM backend, `oreslang-source.java` main `239151bcc9`. Runtime: Labs OpenJDK 25 (jvmci-25.3) with Graal 25.3.4.1, Truffle optimizing runtime active, `-XX:-DontCompileHugeMethods`.

## Conformance

`tools/amqp-conformance` is a std-only Rust crate: a minimal AMQP client library plus `amqp_conformance`, which runs 38 black-box checks:

- the handshake, an unsupported protocol header, and refused credentials;
- named, server-named and passive-missing queue declares;
- default-exchange publish with `basic.get` and `get-empty`, with content properties preserved;
- direct, fanout and topic routing (`*` exactly one word, `#` zero or more), and redeclaring with another type (406);
- ordered no-ack consumption;
- prefetch windows with manual and multiple acks;
- nack-requeue (redelivered first) and reject;
- publisher confirms (coalesced `multiple` acks accepted), and mandatory returns that are still confirmed;
- a 300 KB multi-frame body and cross-connection delivery;
- requeue of unacked messages when a channel closes;
- purge/delete counts, content frames on channel 0 (connection error, vector from #11), unknown delivery tag (406), publish to a missing exchange (404), and an orderly connection close.

```sh
cargo build --release --offline --manifest-path tools/amqp-conformance/Cargo.toml
tools/amqp-conformance/target/release/amqp_conformance 127.0.0.1:5672   # RabbitMQ 4.4.0: 38 passed, 0 failed
tools/amqp-conformance/target/release/amqp_conformance 127.0.0.1:5673   # AttoRMQ:        38 passed, 0 failed
```

RabbitMQ 4 refuses transient non-exclusive queues, so the client declares named queues durable and server-named queues exclusive. Publishes used for counting go through a confirm channel, because RabbitMQ applies publishes asynchronously.

## Throughput

`amqp_bench HOST:PORT --msgs N --size 16 [--confirm --manual-ack]` uses one publisher connection and one consumer connection on a fresh queue. It is timed end to end, until the consumer has every message. Loopback, same machine, median of 3:

| Workload | RabbitMQ 4.4.0 | AttoRMQ (Java JIT) | Ratio |
| --- | ---: | ---: | ---: |
| Auto-ack, msg/s | 306,648 | 15,068 | 4.9% |
| Publisher confirms + manual acks (every 100, prefetch 1000), msg/s | 219,450 | 10,512 | 4.8% |

**The 70% target is not met.** The ceiling is the Java backend's tree-walking evaluator, as for AttoRedis and AttoNATS. Keying unacked deliveries by tag instead of scanning the delivery history doubled the manual-ack rate (4,975 → 10,512 msg/s). The remaining drift across trials comes from the uncompacted message store.

## Parity gaps for this program

- **LLVM main:** no `while`/`loop` beyond counted `for`, no `List`/`string`/`Bytes`, no `async`/`await`, no channels or tasks.
- **.NET main:** compiles one checked-i64 function only.
