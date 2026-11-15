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

## Pipelined-method safety during a server channel.close

The reader now marks the channel as **server-closing** before sending the
durable-declaration `channel.close(540)`. Every subsequent method frame,
including a pipelined `channel.open`, is rejected at the reader's method
dispatcher unless it is the required `channel.close-ok`. A premature method
causes a connection-level `CHANNEL_ERROR` and stops the reader, preventing
transient queue/exchange mutations from being dispatched on the rejected
channel number. After `channel.close-ok` the closing fence is cleared and
the broker receives the channel-retirement command before a new open may be
processed.

The Rust regression in `native_durable_admission.rs` checks source ordering
and the admission truth table. **It does not execute an Atto guest or AMQP
TCP session.** The native loopback test must pipeline a durable declare and
`channel.open` before `channel.close-ok`, verify that no topology mutation
occurred, and test normal reopen after a completed close handshake.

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
