# Delivery leases, recovery, and ACK: bounded proof obligation

Run: python3 -B formal/ack_lease_model.py

This is a bounded **host-only state machine**, not an AttoMQ or RabbitMQ-compatible guest implementation.

A message has exactly one logical owner: ready queue, leased, or settled. A delivery lease has (message_id, actor_generation, delivery_tag). A valid ACK settles only the corresponding live lease. NACK requeues the unsettled message without duplicating it. Crash/restart requeues unsettled messages, preserves settled ones, and invalidates old-generation ACK tokens. Close is permitted only after the ready queue and outstanding lease are empty.

The exhaustive checker bounds two messages, two broker generations, one outstanding lease and three delivery tags per generation. It checks conservation, exclusive ownership, generation fencing and terminal drainage; it requires positive witnesses for settlement/close, recovery/redelivery and stale ACK rejection.

Four unsafe transitions MUST be rejected with counterexamples: stale-generation ACK, duplicate settlement, crash-lost lease and ACK of the wrong message identity.

## Scope boundary

This is not a Raft, WAL/fsync, persistence, liveness, unbounded-state, or real AttoLang guest proof. Atomic crash/restart abstracts recovery and must be refined against durable logs. Compare the same operation histories with real compiled .atto broker actors, and retain exact compiler/guest SHA, backend, test command, executed step and output. No host-only result should be reported as cross-backend conformance.