# Fail-closed durable admission (stage 0)

**Status:** the Atto server in `src/server.atto` currently uses transient
in-memory routing, queue and message ownership. No native actor-owned WAL,
recoverable topology, fsync acknowledgement, or persistent Raft log is wired
into this server. The Rust WAL oracle in PR #10 is not a substitute.

This change **rejects** `exchange.declare(durable=true)` and
`queue.declare(durable=true)` with AMQP channel.close code 540
(`NOT_IMPLEMENTED`) before a name is generated or any server-side topology
changes. It rejects both passive and no-wait combinations, because a missing
reply must not masquerade as successful durable admission. Transient
declarations continue through the pre-existing path.

## Consequence for conformance

The original black-box conformance client declares named queues durable to
remain compatible with RabbitMQ 4's queue policy. After this change that
client is expected to receive 540 against AttoRMQ instead of reporting 38/38
parity. **Do not hide or waive that result.** A dedicated transient-mode
client and actual native runtime checks must be implemented before claiming
updated parity. Existing historical throughput/conformance receipts predate
this change; they are not evidence for this head.

## Steps required to permit durable declarations

1. Compile native actor journal command/response types on the target backend
   and prove queue-generation, ACK/requeue and stable message identity.
2. Wire serialized actor commands to capability-gated async file append/fsync,
   atomic manifest replacement, directory fsync and restart replay.
3. Keep publish confirmations after a durable commit and post-replay state
   application, including handling uncertain outcomes and retry deduplication.
4. Run actual Atto native loopback AMQP and process kill/restart tests at
   precise source/compiler SHAs; prove no acknowledged message disappears.
5. For quorum queues, separately prove replicated log matching, term/vote
   persistence and majority durability; don't reuse local WAL evidence.

The Rust test `native_durable_admission.rs` is only a static source
regression, not a compiler test or AMQP interoperability proof.
