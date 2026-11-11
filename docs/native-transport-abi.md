# Native TCP adapter and AttoLang actor ABI — admission gates

**Status: adapter executable in Rust; proposed .atto actors NOT native-compiled or wired.**

## Host/guest separation
- `host/rust-transport` owns TCP descriptors, bounded accept, AMQP frame ingress/egress, process-local session identity, deadlines and rejection on exhausted mailbox credits. The host neither owns broker routing/queue state nor invokes guest callbacks.
- `BrokerSupervisor`, `ConnectionActor`, `ChannelActor` in `src/actors/*.atto` are the Atto actor source **contract** for runtime-controlled `external mtd` init/receive and `critical mtd` state writes. They currently contain placeholders rather than a runnable broker.
- Future guest ABI must pass `SessionId {supervisor_epoch, connection}`, channel, frame kind, and immutable bounded frame payload; queue mail requires explicit `rt share` read-only leases, or `rt take` ownership transfer. No cross-actor native socket object, Java object or OS fd.
- Host input workers may block on OS TCP I/O but must not occupy an Atto actor carrier. A bounded `SyncSender` admits only data-plane messages; a separate reserved CONTROL lane will be necessary for stop/cancel even under quota exhaustion.
- Stale epoch/channel IDs and messages from prior incarnations must fail closed. Connection close seals data admission; outstanding queue reservations are redelivered after deterministic ownership cleanup. The guest owns channel close/close-ok state.
- External services bind to loopback only until TLS/authz/vhost gates exist. The Rust adapter rejects public listen addresses.

## Verification matrix
| Evidence | Status |
|---|---|
| Rust real-TCP accept/read/write and malformed/oversize frame tests | Executable by CI |
| Rust bounded admission and deterministic close accounting | Executable by CI |
| Atto actor source shape (declare/state/external/critical) | **Text/static guard only** |
| Java/GraalVM compile and run `src/actors` | **NOT_EXECUTED** |
| LLVM source-to-native/AOT compile and run `src/actors` | **NOT_EXECUTED** |
| Host-to-guest mail/continuation transport | **NOT_IMPLEMENTED** |
| Stock RabbitMQ client against a compiled native Atto broker | **NOT_EXECUTED** |

No CI success in this branch is evidence that Atto actor ingress or state syntax is implemented by the selected compiler. Native admission requires pinning and running real Java/LLVM toolchains on the exact guest tree, with negative direct-call and non-critical-write cases and a live AMQP 0-9-1 handshake.

## Local Rust adapter gate
```sh
cargo fmt --manifest-path host/rust-transport/Cargo.toml --check
cargo test --manifest-path host/rust-transport/Cargo.toml --offline --all-targets
cargo clippy --manifest-path host/rust-transport/Cargo.toml --offline --all-targets -- -D warnings
```

No Python tools. Do not deploy this adapter alone as an AMQP broker; it does not perform the AMQP connection negotiation, authentication, queue routing or guest execution.
