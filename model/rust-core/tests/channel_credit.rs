//! Regression for range-indexed per-channel credit and settlement.
//! This is a Rust-only queue oracle; it does not execute Atto or AMQP TCP.
use atto_rmq_classic_model::{Channel, ClassicQueue, QueueError, Settlement};

fn channel(id: u64) -> Channel {
    Channel {
        connection_epoch: 1,
        connection: id,
        number: 1,
        incarnation: 1,
    }
}

#[test]
fn many_clients_have_independent_credit_and_settlement_ranges() {
    let mut q = ClassicQueue::new(10_000, 1024 * 1024).unwrap();
    let clients: Vec<_> = (1..=256).map(channel).collect();
    for _ in 0..512 {
        q.publish(vec![42]).unwrap();
    }
    for client in &clients {
        let delivery = q.reserve(*client, 2, false).unwrap().unwrap();
        assert_eq!(delivery.tag, 1);
        assert_eq!(q.outstanding_for(*client), 1);
    }
    for client in &clients {
        assert_eq!(q.reserve(*client, 1, false).unwrap(), None);
    }
    assert_eq!(q.unsettled(), 256);
    for client in clients.iter().step_by(2) {
        assert_eq!(q.settle(*client, 0, true, Settlement::Ack), Ok(1));
        assert_eq!(q.outstanding_for(*client), 0);
    }
    for client in clients.iter().skip(1).step_by(2) {
        assert_eq!(q.outstanding_for(*client), 1);
        assert_eq!(
            q.settle(*client, 1, false, Settlement::Reject { requeue: true }),
            Ok(1)
        );
    }
    assert_eq!(q.unsettled(), 0);
    assert_eq!(q.ready(), 384);
    q.assert_invariants();
}

#[test]
fn channel_close_and_reopen_cannot_consume_or_settle_old_delivery_tags() {
    let mut q = ClassicQueue::new(10, 4096).unwrap();
    let old = channel(3);
    let other = channel(4);
    q.publish(vec![1]).unwrap();
    q.publish(vec![2]).unwrap();
    let first = q.reserve(old, 1, false).unwrap().unwrap();
    let second = q.reserve(other, 1, false).unwrap().unwrap();
    assert_eq!(q.close_channel(old), Ok(1));
    assert_eq!(
        q.settle(old, first.tag, false, Settlement::Ack),
        Err(QueueError::ClosedChannel)
    );
    assert_eq!(q.outstanding_for(other), 1);
    let reopened = Channel {
        incarnation: 2,
        ..old
    };
    let redelivery = q.reserve(reopened, 1, false).unwrap().unwrap();
    assert_eq!(redelivery.message.id, first.message.id);
    assert!(redelivery.message.redelivered);
    assert_eq!(q.settle(other, second.tag, false, Settlement::Ack), Ok(1));
    assert_eq!(q.settle(reopened, 0, true, Settlement::Ack), Ok(1));
    assert_eq!(q.total_messages(), 0);
    q.assert_invariants();
}
