# Temporary AMQP protocol reference (Go)

This is **not the intended AttoLang implementation**. It is a loopback-only, deliberately feature-limited AMQP 0-9-1 compatibility fixture. It lets us validate framing, connection negotiation, channels and volatile routing against real clients while Atto's server-side TCP/actor integration is being completed.

Run: `go run . -listen 127.0.0.1:5672`. Test: `go test -race ./...`.

All queue state is volatile and in-process. **Durable queues, quorum queues and unsupported AMQP methods must be rejected.** Publisher confirms on this reference mean accepted into volatile memory, not stable or replicated storage. Do not deploy it publicly or treat it as a substitute for the Atto actor engine.

Migration plan: replace this reference with compiled `src/*.atto` components, retain the same black-box tests, and remove it once native parity is verified.
