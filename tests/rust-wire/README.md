# Rust AMQP TCP integration suite

Build the Go protocol reference and run a real TCP black-box suite:

```sh
(cd reference/go && go build -o /tmp/atto-rmq-reference .)
ATTO_RMQ_REFERENCE_BIN=/tmp/atto-rmq-reference cargo test --manifest-path tests/rust-wire/Cargo.toml --offline --all-targets
```

Pure Rust stdlib client; no Python and no downloaded Rust dependencies. Uses ephemeral loopback listeners, sends real AMQP 0-9-1 frames and checks close/error behavior. These tests prove **only** the temporary Go reference compatibility behavior, NOT compiled native Atto actors, persistent classic queues, or Raft quorum safety.
