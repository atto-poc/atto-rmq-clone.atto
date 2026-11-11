# Atto native NIO guest acceptance smoke — separately gated

This repository now has a **one-connection binary echo fixture** in `examples/native-async-nio-actor-echo.atto` and a Rust client integration test in `tests/rust-wire/tests/native_atto_guest.rs`. It was transcribed from the compiler's real guest test shape in [Java PR #2894](https://github.com/ores-truffle-oreslang/oreslang-source.java/pull/2894), which uses `network.listen_async`, `listener.accept_async`, `socket.read_bytes_async` and `socket.write_bytes_async` on NIO2 Futures.

**This is an opt-in smoke, not default CI success.** The Java PR #2894 describes **3/3 real compiled guest tests passing** on a separate private carrier, but this repository's exact fixture has **NOT_EXECUTED** until its own Rust client runs against a pinned genuine compiler/runner. Do not claim production broker completion based on upstream tests.

Run with a real guest launcher installed and configured to permit only NETWORK and ACTOR_SPAWN (no ambient filesystem or shell capabilities):

```sh
ATTO_NATIVE_GUEST_LAUNCHER=/absolute/path/to/pinned-oreslang-compiler \
  cargo test --manifest-path tests/rust-wire/Cargo.toml --offline \
  --test native_atto_guest -- --ignored --nocapture
```

The command requires that the launcher accept a source pathname and execute the guest with its capability grants. If it does not, use a pinned wrapper script with bounded arguments, no secrets and explicit capability policy. No Python.

This temporary **legacy inline actor** is solely for NIO guest execution proof. Production broker `ConnectionActor`, `ChannelActor` and queue/exchange declarations remain **namespace-based** with `declare actor`, private `external mtd` lifecycle ingress and critical-only sealed state. Java [#2892](https://github.com/ores-truffle-oreslang/oreslang-source.java/pull/2892) explicitly reports static-only lowering for that source form. It is not runnable just because NIO echo works with a legacy inline actor. Port 15673 must be free and loopback scoped.

**Next gate:** integrate Java #2892 actor ingress/state lowering with #2894 NIO future sockets, then drive the actual Atto broker with the 17+ Rust AMQP real-socket vectors, followed by native LLVM parity. Verify exact compiler SHA + source tree + executed nonzero-step job receipts.
