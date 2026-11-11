# AttoRMQ — AMQP 0-9-1 RabbitMQ-compatible broker (experimental)

AttoRMQ targets the **traditional RabbitMQ broker model**: TCP connections, multiplexed AMQP 0-9-1 channels, exchanges and bindings, competing consumers, acknowledgements, classic queues, and replicated **quorum queues**. RabbitMQ Streams / Kafka-style log consumers are intentionally out of scope.

> **Status: experimental bootstrap, NOT a production broker.** Source-only designs and host reference behavior must not be confused with compiled AttoLang guest execution. Features that lack durable, independently executed evidence are incomplete.

## Repository policy
* **Single repository** for all AttoLang code, host adapters, tests, CI, documentation, and deployment.
* Put broker logic in `.atto` files by default. Host code must be marked as an adapter or a temporary **reference**, not misrepresented as native AttoLang.
* Preserve strict ownership: a queue actor exclusively owns queue state; AMQP delivery tags belong to channels; immutable payloads can be safely shared only with valid loans/generations.
* Quorum queues use **Raft internally** and still expose queue/ack semantics, never a stream consumer API.
* Fail closed for unimplemented security, protocol, durability and replication capabilities.

## Planned execution path
1. Admission/CLI and protocol contracts; verified frame parser and real socket tests.
2. Connection/channel actors, exchanges, classic queue engine, acknowledgements/confirm semantics.
3. Journal, crash recovery and publisher confirms with durability evidence.
4. Raft quorum queues, network partitions and recovery.
5. AuthZ/TLS, observability, benchmarks, native AOT and deployment hardening.

## Verification contract
Document the *exact Git commit/tree*, executed CI job steps, input compiler/runtime revision, and test outcome. A zero-step job is runner-admission failure, not proof of a passing test. No claims of AttoLang native compilation or quorum durability without runtime evidence.

See [Architecture](docs/architecture.md), [Compatibility matrix](docs/amqp-compatibility.md), [Raft safety](docs/raft-invariants.md), and [Roadmap](docs/roadmap.md).

**Official compatibility references:** [AMQP 0-9-1](https://www.rabbitmq.com/tutorials/amqp-concepts), [channels](https://www.rabbitmq.com/docs/channels), [publisher confirms](https://www.rabbitmq.com/docs/confirms), [quorum queues](https://www.rabbitmq.com/docs/quorum-queues).
