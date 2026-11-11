# AMQP 0-9-1 compatibility contract

The canonical target is traditional RabbitMQ AMQP 0-9-1, **not** streams, AMQP 1.0, MQTT or a Kafka log API.

| Feature | Atto guest | Go protocol reference | Acceptance gate |
|---|---|---|---|
| Connection negotiation + PLAIN auth | Not executed | Bootstrap implementation | Stock RabbitMQ client connects |
| Multiplexed channel.open/close | Not executed | Bootstrap implementation | Concurrent channels, errors isolated |
| Default exchange | Not executed | Bootstrap implementation | Publish/consume by queue name |
| Direct/fanout/topic exchanges | Not executed | Bootstrap implementation | Differential routing tests |
| Headers exchanges | Not executed | Not implemented | Headers any/all matching |
| basic.get / manual ACK / NACK | Not executed | Bootstrap implementation | Requeue and delivery-tag scoping |
| basic.consume / cancel / prefetch | Not executed | Pending | Competing consumers and credit |
| Publisher confirms | Not executed | Volatile-only baseline | Never confirm before durability where promised |
| Durable classic queues | Not executed | Explicitly rejected | fsync, restart, torn-write and lease tests |
| Quorum queues / Raft | Not executed | Explicitly rejected | 3-node failover, partitions and snapshots |
| TLS / user permissions / vhosts | Not executed | Loopback test-only auth | External binding forbidden until secure |
| Dead-lettering, TTL, priorities | Not executed | Pending | Differential tests |
| Transactions | Not executed | Pending | Commit/rollback tests |

**Do not deploy the reference service to the public internet.** It is not TLS-authenticated, durable, replicated or production hardened. RabbitMQ quorum queues have distinct restrictions: durable only, non-exclusive, not server-named and typically long-lived. A claim of quorum compatibility requires real Raft replication tests.

Official references:
- https://www.rabbitmq.com/docs/channels
- https://www.rabbitmq.com/docs/exchanges
- https://www.rabbitmq.com/docs/confirms
- https://www.rabbitmq.com/docs/quorum-queues
