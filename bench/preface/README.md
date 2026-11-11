# Atto vs Erlang/BEAM vs Rust vs Go — *preface-only* microbenchmark

**Not a RabbitMQ performance comparison.** AttoRMQ currently has no native
compiled publish/consume/ACK broker or disk/quorum path. Real broker messages
per second, publish confirm p99, durable WAL/fsync and quorum latencies are
**NOT_MEASURED**, and quoting any speedup for those would be misleading.

This suite compares one common *executable* operation over loopback TCP:
accept 8-byte AMQP 0-9-1 header (including fragmented-read safety), create
one isolated actor/process/worker per connection, return the exact canonical
36-byte `connection.start` frame, close. Every implementation accepts exactly
450 connections then exits. Each server is run sequentially on the same
GitHub-hosted runner; the same independent Rust driver makes 30 warmup + 120
measured *fresh TCP connections* for each of 3 trials per implementation.

Implementations:
- Atto: actual Java/GraalVM Truffle-compiled `.atto`, async NIO2 listener,
  spawned legacy inline actor per connection. Java source compiler tree pinned
  by carrier; source blob and explicit network+actor capabilities verified.
- Erlang: real OTP/BEAM `gen_tcp`, spawn/controlling_process/recv/send/close.
- Rust: rustc -O std TCP and one OS thread per connection.
- Go: compiled Go, one goroutine per connection.

Metrics are *client-observed*: elapsed wall time per warmup-excluded TCP
connect→write→36-byte read→EOF, p50/p95/p99 (microseconds) and
connections/second for each trial. The Rust driver rejects bad bytes,
noncanonical responses, errors and missing samples. Absolute throughput may
depend on GitHub runner noise, Truffle warmup, scheduler choice and network
stack behavior. A BEAM lightweight process is not identical to a Rust OS
thread or Atto actor; report configuration rather than a language speed claim.

Reproduction: `rustc -O bench/preface/driver.rs -o /tmp/preface-driver`,
`rustc -O bench/preface/rust_server.rs -o /tmp/preface-rust`,
`go build -o /tmp/preface-go bench/preface/go_server.go`,
`erlc -o /tmp bench/preface/atto_preface_bench.erl`. The compiler-backed Atto
runner is supplied by the exact-source Java/GraalVM CI carrier; source is
`bench/preface/atto_server.atto`. CI collects raw results and toolchain
versions, and enforces executed, nonzero-step evidence. No Python tests.

For an **actual broker comparison**, build the native queue path and then run
[RabbitMQ PerfTest](https://perftest.rabbitmq.com/) against both implementations
with identical AMQP publisher count, consumers, queue type, confirms,
durability, payload, topology and prefetch; compare p50/p95/p99, peak
throughput, CPU/RSS/GC and crash/recovery. Do not reuse these preface figures.
