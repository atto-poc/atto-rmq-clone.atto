# Strict AttoLang actor boundary: implementation progress

This source uses the canonical `use namespace`, `declare actor`,
`define state on actor`, private `external mtd init/receive`, and
`critical mtd` plus nonescaping `using state.write`. It does **not**
substitute a Rust broker, a host-owned state machine, or a legacy inline actor.

- ConnectionActor owns only byte-accounting credit and generation checks.
  `reserve_frame_credit` and `finish_frame_credit` are bounded, fail
  closed on quota/underflow and never await or access a host socket inside a
  critical loan.
- ChannelActor owns independent, monotonic delivery-tag and publisher-sequence
  counters; integer overflow fails closed. Tags are **not** ACK authority.
  ACK/NACK and publish confirms require a committed queue reservation receipt
  bound to the channel incarnation and actor generation.
- `rmq_handshake_bounds` implements pure Atto-defined preface and negotiated
  limit validation. It is not a credentials store or permission grant.

**Execution fence:** upstream Java #2892 parses/binds namespace actors but
rejects TypeChecker state/ingress lowering; Java #2894 provides provisional
async NIO through a separate legacy actor path. `receive` remains deliberately
fail-closed and `src/main.atto` still refuses to start the broker. Passing
Rust source-shape tests proves **only** source constraints, not native guest
state, mailbox, cancellation, ownership, AOT, or broker publish/consume.

Compiler follow-up must prove actual package-bound nominal actor identity,
runtime-only init/receive, fair critical loans and nonreentrant handler turns,
generation fencing, actor-owned heap/stack reclamation, genuine NIO/ActorMail
pipeline, authenticated handshake, and 1000-message end-to-end ACK results.
Even the Java draft currently admits only signed-int64 initializers for
attached state schemas, so typed bool state remains blocked on compiler work.
