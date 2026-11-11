# Broker architecture

## Target (not current capability)
AMQP 0-9-1 TCP listener -> ConnectionActor -> bounded frame reader/writer -> one ChannelActor per logical channel -> ExchangeActor/routing snapshot -> ClassicQueueActor or QuorumQueueActor.

Queues are shared by all channels in a virtual host. A connection never *owns* a queue. A queue owns ordered ready messages, in-flight reservations, requeue policy and its storage state. Channel actors own delivery-tag counters, confirms, qos and consumer registrations. The connection writer serializes complete frame sequences to prevent interleaving across logical channels.

Atto actor mailboxes are for control/data-plane actor messages and are **not** the AMQP wire channel. No TCP connection or mutable queue state is passed across actors. Network and storage are awaitable, never allowed to block a carrier.

### Ownership boundaries
- Wire ingress: connection actor retains descriptor, byte quotas, parser state and read deadline.
- Message payload: read-only, bounded immutable buffer in a generation-fenced shared region; queue mail conveys a validated handle/lease, never an unchecked raw pointer.
- Exchange routing: immutable snapshot with version; direct/fanout/topic/headers bindings; deduplicate targets per publish.
- Queue: one semantic mutable owner. A supervisor may restart it but cannot access its mutable state directly. Ownership changes fence stale generations and wait for outstanding borrows.
- Consumer: channel-scoped delivery tag; queue stores durable reservation state, channel maps delivery tag to queue/message. Disconnect requeues unsettled messages.
- Quorum: one Raft group per queue; persistent term/vote/log/commit and deterministic enqueue/delivery/ack state machine. All durable decisions require majority and stable storage. No independent minority leader.
- Storage: journal records, atomic snapshots, CRC, directory fsync and lease protection. A commit may not be confirmed until its configured durability contract is met.

### Operational limits
Max frame size 128KiB, max message 4MiB, max 32 channels per connection, bounded connection count and queue sizes in the reference implementation. Production configurations must be explicit, measured and enforced per tenant/virtual host. Admission for control/lifecycle traffic is independent of data queues.

### Separation of evidence
`reference/go` is an intentionally non-production host-side AMQP compatibility probe. Tests for it do not prove `src/*.atto` compiles, runs, isolates heaps, persists data or replicates quorum state. Production network listener requires an Atto-capability API with real native execution tests.
