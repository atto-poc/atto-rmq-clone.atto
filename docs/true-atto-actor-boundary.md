# Strict AttoLang actor boundary: implementation progress

This source uses the canonical `use namespace`, `declare actor`,
`define state on actor`, private `external mtd init/receive`, and
`critical mtd` plus nonescaping `using state.write`. It does **not**
substitute a Rust broker, a host-owned state machine, or a legacy inline actor.

- ConnectionActor owns byte accounting and **single-flight reservation tickets**.
  `reserve_frame_credit(bytes, expected_generation)` returns a nonzero,
  monotonic ticket only for a trusted activated generation and no outstanding
  frame; `finish_frame_credit(bytes, expected_generation, ticket)` clears
  the matching reservation exactly once. Zero/unactivated generations, wrong
  sizes, duplicate or stale tickets, and overflow fail closed. These tickets
  are accounting identifiers, **not authentication capabilities**.
  There is no await, host socket or I/O operation inside the critical loan.
  This conservative one-frame limit can be replaced by a bounded actor-owned
  receipt map once compiler-backed ownership and loan cleanup exist.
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

## Frame ticket hardening (draft, no native broker claim)

The original aggregate `in_flight_bytes` counter could not distinguish an
authentic asynchronous completion from a duplicate or a release for another
frame. The current actor-owned `active_frame_ticket` and
`active_frame_bytes` fields bind exactly one outstanding reservation to
a strictly increasing ticket and an activation generation. In a future
implementation, the trusted runtime must inject the generation and retain
the ticket on the private, owned frame-completion path. Guest-created
integers must **never** authorize cancellation, ACK or resource release.

A Rust source-shape guard and independent ticket oracle test this
contract but do not exercise Atto bytecode, parser lowering, native
I/O, guest supervision, or RabbitMQ delivery acknowledgments.
