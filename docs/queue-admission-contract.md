# Configurable classic-queue admission contract

`rmq_fifo_math.may_publish_with_limits(total_messages, charged_bytes, payload_bytes, max_messages, max_bytes, max_payload_bytes)` is an AttoLang **pure** predicate. A queue actor must atomically check the predicate and reserve storage before accepting a publish. Counts include **ready and unsettled** messages; byte credits are returned on ACK, discard, or no-ack delivery, not merely on reservation.

All counters and payload sizes must be nonnegative; all three limits must be positive. The next publish must satisfy both the message count limit and the byte budget. A zero-length payload still occupies one message slot. The calculation uses `charged_bytes <= max_bytes - payload_bytes` rather than adding potentially overflowing signed integers.

| total | bytes | payload | max messages | max bytes | max payload | Admit |
| ---: | ---: | ---: | ---: | ---: | ---: | :---: |
| 0 | 0 | 4 | 2 | 4 | 4 | yes |
| 1 | 4 | 0 | 2 | 4 | 4 | yes |
| 2 | 4 | 0 | 2 | 4 | 4 | no |
| 1 | 4 | 1 | 2 | 4 | 4 | no |
| -1 | 0 | 0 | 2 | 4 | 4 | no |
| 0 | 0 | 5 | 2 | 4 | 4 | no |
| 0 | 0 | 0 | 0 | 4 | 4 | no |

`may_publish` preserves the established defaults: 10,000 messages, 16 MiB of charged queue bytes, 4 MiB per message.

## Validation and evidence

`cargo test --manifest-path model/rust-core/Cargo.toml --all-targets` checks the **independent Rust queue reference** and static Atto source-shape assertions. These tests do not compile the Atto predicate. Java/GraalVM, LLVM, and .NET backend execution against the table above remains required before claiming runtime parity or wiring the predicate into durable queue actors.
