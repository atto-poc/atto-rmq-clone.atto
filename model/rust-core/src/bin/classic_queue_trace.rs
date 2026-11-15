//! Fixed trace over the independent Rust classic queue model.
//! Compare with reference/java/ClassicQueueTrace.java on the SAME PR head.
//! This is deterministic model equivalence, not a native Atto/AMQP gate.
use atto_rmq_classic_model::{Channel, ClassicQueue, Settlement};

fn channel(id: u64) -> Channel {
    Channel {
        connection_epoch: 1,
        connection: id,
        number: 1,
        incarnation: 1,
    }
}

fn event(checksum: &mut u64, events: &mut u64, kind: u64, value: u64) {
    assert!(kind < 256 && value < (1_u64 << 56));
    let packed = (kind << 56) | value;
    for byte in packed.to_le_bytes() {
        *checksum ^= u64::from(byte);
        *checksum = checksum.wrapping_mul(0x100000001b3);
    }
    *events += 1;
}

fn main() {
    let mut q = ClassicQueue::new(4096, 1024 * 1024).expect("queue");
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut events = 0_u64;
    for i in 0..256_u64 {
        let id = q
            .publish(vec![(i % 251) as u8, ((i * 3) % 251) as u8])
            .expect("publish");
        event(&mut hash, &mut events, 1, id);
    }
    for i in 1..=64_u64 {
        let c = channel(i);
        let delivery = q.reserve(c, 1, false).expect("reserve").expect("ready");
        assert_eq!(delivery.message.id, i);
        event(&mut hash, &mut events, 2, delivery.message.id);
        event(&mut hash, &mut events, 3, delivery.tag);
        assert!(q.reserve(c, 1, false).expect("prefetch").is_none());
        event(&mut hash, &mut events, 11, 1);
    }
    for i in 1..=64_u64 {
        let settle = if i % 2 == 1 {
            Settlement::Ack
        } else {
            Settlement::Reject { requeue: true }
        };
        let count = q.settle(channel(i), 0, true, settle).expect("settle");
        event(&mut hash, &mut events, 4, count as u64);
        event(&mut hash, &mut events, 5, i % 2);
    }
    for i in 0..32_u64 {
        let delivery = q
            .reserve(channel(1001), 0, false)
            .expect("redelivery")
            .expect("requeued ready");
        // Independent NACKs each push to the front; newest-requeued is first.
        assert_eq!(delivery.message.id, 64 - i * 2);
        assert!(delivery.message.redelivered);
        event(&mut hash, &mut events, 6, delivery.message.id);
        event(&mut hash, &mut events, 7, delivery.tag);
        event(
            &mut hash,
            &mut events,
            8,
            u64::from(delivery.message.redelivered),
        );
    }
    let count = q
        .settle(channel(1001), 0, true, Settlement::Ack)
        .expect("batch-ack");
    assert_eq!(count, 32);
    event(&mut hash, &mut events, 9, count as u64);
    let closed = q.close_channel(channel(1)).expect("close");
    assert_eq!(closed, 0);
    event(&mut hash, &mut events, 10, closed as u64);
    q.assert_invariants();
    println!(
        "RMQ_TRACE_HASH={hash} EVENTS={events} READY={} UNACKED={} BYTES={} ATTO_GUEST=NOT_EXECUTED",
        q.ready(),
        q.unsettled(),
        q.charged_bytes()
    );
}
