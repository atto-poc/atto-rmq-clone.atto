//! Host-only ownership and credit regression, not a compiled Atto guest.
use atto_rmq_classic_model::{Channel, ClassicQueue, QueueError, Settlement};

fn channel(connection: u64, incarnation: u64) -> Channel {
    Channel {
        connection_epoch: 1,
        connection,
        number: 1,
        incarnation,
    }
}

#[test]
fn repeated_turns_preserve_payload_ownership_and_credit() {
    let mut queue = ClassicQueue::new(3, 12).unwrap();
    let mut previous = None;
    for epoch in 1..=64 {
        let owner = channel(1, epoch);
        let peer = channel(2, epoch);
        let original = vec![epoch as u8, 10, 20, 30];
        let second = vec![40, 50, 60, epoch as u8];
        let third = vec![70, 80, 90, epoch as u8];
        let first_id = queue.publish(original.clone()).unwrap();
        let second_id = queue.publish(second.clone()).unwrap();
        let third_id = queue.publish(third.clone()).unwrap();
        if let Some(old) = previous {
            assert_eq!(queue.reserve(old, 1, false), Err(QueueError::ClosedChannel));
        }
        let mut snapshot = queue.reserve(owner, 1, false).unwrap().unwrap();
        let peer_delivery = queue.reserve(peer, 1, false).unwrap().unwrap();
        assert_eq!(snapshot.message.id, first_id);
        assert_eq!(peer_delivery.message.id, second_id);
        assert_eq!(queue.reserve(owner, 1, false).unwrap(), None);
        assert_eq!(queue.reserve(peer, 1, false).unwrap(), None);
        assert_eq!(
            (queue.ready(), queue.unsettled(), queue.charged_bytes()),
            (1, 2, 12)
        );
        snapshot.message.payload.clear();
        snapshot.message.payload.push(255);
        // Closing the turn requeues its owned value, not the caller's snapshot.
        assert_eq!(queue.close_channel(owner), Ok(1));
        assert_eq!(queue.close_channel(owner), Ok(0));
        assert_eq!(
            queue.settle(peer, peer_delivery.tag, false, Settlement::Ack),
            Ok(1)
        );
        assert_eq!(
            (queue.ready(), queue.unsettled(), queue.charged_bytes()),
            (2, 0, 8)
        );
        let redelivered = queue.reserve(peer, 1, false).unwrap().unwrap();
        assert_eq!(redelivered.message.id, first_id);
        assert_eq!(redelivered.message.payload, original);
        assert!(redelivered.message.redelivered);
        assert_eq!(redelivered.tag, peer_delivery.tag + 1);
        assert_eq!(
            queue.settle(peer, redelivered.tag, false, Settlement::Ack),
            Ok(1)
        );
        let remaining = queue.reserve(peer, 1, true).unwrap().unwrap();
        assert_eq!(remaining.message.id, third_id);
        assert_eq!(remaining.message.payload, third);
        assert!(!remaining.message.redelivered);
        assert_eq!(peer_delivery.message.payload, second);
        assert_eq!(queue.close_channel(peer), Ok(0));
        assert_eq!(
            (queue.ready(), queue.unsettled(), queue.charged_bytes()),
            (0, 0, 0)
        );
        queue.assert_invariants();
        previous = Some(owner);
    }
}
