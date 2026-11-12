# 12,000 connection Atto actor/NIO ablation

**Purpose:** diagnose the legacy inline Atto actor/NIO performance gap against
Erlang/BEAM, without presenting it as a native AttoRMQ broker benchmark.

Two **real .atto** sources differ only by actor/mailing overhead:
- `atto_actor_12000.atto`: original 8-byte preface validation, one spawned
  Atto actor/actor mailbox round-trip and a new 36-byte response list per
  accepted connection.
- `atto_no_actor_12000.atto`: same async NIO TCP operations, read bounds,
  canonical 36 bytes and socket close, but no actor spawned or mailbox turn.
  This is an ablation, **not** an allowed production actor-isolation design.

Each serves exactly **12,000 sequential fresh TCP clients** on loopback,
with the same independently compiled Rust driver. There are three trials of
**1,000 warmup and 3,000 measured requests** per program. Client validates
all 36 reply bytes and EOF, records p50/p95/p99, and reports no errors.

The Rust driver must be compiled and the actual .atto source compiled and
executed by the pinned Java/GraalVM compiler snapshot. Source-shape only CI
does not establish runtime performance. JFR profile plus GC/heap recordings
are uploaded when present; runs on shared GH runners remain noisy. Repeat in
AB/BA order under dedicated CPU pinning, randomized order and a persisted
long-lived actor for deeper attribution.

**Not evidence of:** compiler namespace actor `external mtd` lowering,
true AttoRMQ publish/consume/ACK or persistent/quorum performance, LLVM/AOT.
Do not alter the production `src/main.atto` fail-closed gate.
