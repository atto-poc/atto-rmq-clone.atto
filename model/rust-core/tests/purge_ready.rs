use atto_rmq_classic_model::{Channel, ClassicQueue, QueueError, Settlement};

fn channel(incarnation: u64) -> Channel {
    Channel {
        connection_epoch: 1,
        connection: 1,
        number: 1,
        incarnation,
    }
}

#[test]
fn purge_discards_only_ready_messages_and_preserves_unacked_delivery() {
    let mut q = ClassicQueue::new(3, 6).unwrap();
    assert_eq!(q.publish(b"aa".to_vec()), Ok(1));
    assert_eq!(q.publish(b"bb".to_vec()), Ok(2));
    assert_eq!(q.publish(b"cc".to_vec()), Ok(3));
    let delivery = q.reserve(channel(1), 1, false).unwrap().unwrap();
    assert_eq!(delivery.message.id, 1);
    assert_eq!(q.purge_ready(), 2);
    assert_eq!((q.ready(), q.unsettled(), q.charged_bytes()), (0, 1, 2));
    assert_eq!(q.publish(b"12345".to_vec()), Err(QueueError::QuotaExceeded));
    assert_eq!(q.publish(b"ddd".to_vec()), Ok(4));
    assert_eq!(
        q.settle(channel(1), delivery.tag, false, Settlement::Ack),
        Ok(1)
    );
    assert_eq!(q.charged_bytes(), 3);
    let next = q.reserve(channel(1), 1, true).unwrap().unwrap();
    assert_eq!(next.message.id, 4);
    assert!(!next.message.redelivered);
    assert_eq!(q.charged_bytes(), 0);
    q.assert_invariants();
}

#[test]
fn purge_is_idempotent_and_requeued_messages_become_ready() {
    let mut q = ClassicQueue::new(2, 10).unwrap();
    assert_eq!(q.purge_ready(), 0);
    q.publish(b"old".to_vec()).unwrap();
    let delivery = q.reserve(channel(1), 1, false).unwrap().unwrap();
    assert_eq!(q.purge_ready(), 0);
    assert_eq!(q.close_channel(channel(1)), Ok(1));
    assert_eq!(q.purge_ready(), 1);
    assert_eq!(q.purge_ready(), 0);
    assert_eq!(q.charged_bytes(), 0);
    assert_eq!(
        q.settle(channel(1), delivery.tag, false, Settlement::Ack),
        Err(QueueError::ClosedChannel)
    );
    assert_eq!(q.publish(b"new".to_vec()), Ok(2));
    assert_eq!(
        q.reserve(channel(2), 0, true).unwrap().unwrap().message.id,
        2
    );
    q.assert_invariants();
}
