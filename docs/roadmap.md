# Roadmap / exact-head test gate

**Wave 1:** Bootstrap .atto modules, define actor/ownership contracts, bounded AMQP framing reference, loopback TCP handshake, CI nonzero-step evidence.

**Wave 2:** Native listener and ChannelActor mapping, exchanges, bindings, classic queue consume/get, ACK/NACK, consumer credit, cancellation and channel-scoped errors. Replace reference queue logic with Atto guest logic; source-only code does not count.

**Wave 3:** Durable classic queue backend, journal + checksums + fsync + checkpoint + lease, publisher confirms after durability, restart and mutation tests. Reject durable declarations until this evidence is obtained.

**Wave 4:** Three-node quorum queues implemented by Raft member actors with persistent term/vote/log/snapshot, network transport, membership/leader placement, deterministic queue state, partitions and rolling restart tests.

**Wave 5:** TLS/mTLS, virtual-host permissions, metrics, tracing, DLX/TTL, management API, native AOT packaging, differential tests with RabbitMQ reference and p50/p95/p99 benchmarks.

For each PR record source SHA/tree and tested Atto compiler SHA, exact commands, actual nonzero steps and outcomes. A successful test of reference Go code is not evidence of running native Atto actors. If GitHub Actions minutes are unavailable, an exact-tree mirror may run on an independently funded org, with a local checkout and no source tokens; check tree identity before running. Never waive independent review.
