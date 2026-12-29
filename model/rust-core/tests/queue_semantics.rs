use atto_rmq_classic_model::{
    topic_match, Channel, ClassicQueue, Exchange, ExchangeKind, QueueError, Settlement,
};
use std::collections::BTreeSet;
fn ch(connection: u64, number: u16, incarnation: u64) -> Channel {
    Channel {
        connection_epoch: 5,
        connection,
        number,
        incarnation,
    }
}
fn q() -> ClassicQueue {
    ClassicQueue::new(100, 1024).unwrap()
}
#[test]
fn fifo_publish_get_and_ack_reclaims_owned_bytes() {
    let mut q = q();
    assert_eq!(q.publish(b"a".to_vec()).unwrap(), 1);
    assert_eq!(q.publish(b"bb".to_vec()).unwrap(), 2);
    let a = q.reserve(ch(1, 1, 1), 0, false).unwrap().unwrap();
    let b = q.reserve(ch(1, 1, 1), 0, false).unwrap().unwrap();
    assert_eq!((a.message.id, b.message.id), (1, 2));
    assert_eq!((a.tag, b.tag), (1, 2));
    assert_eq!((q.ready(), q.unsettled(), q.charged_bytes()), (0, 2, 3));
    assert_eq!(q.settle(ch(1, 1, 1), 1, false, Settlement::Ack).unwrap(), 1);
    assert_eq!(q.charged_bytes(), 2);
    assert_eq!(q.settle(ch(1, 1, 1), 2, false, Settlement::Ack).unwrap(), 1);
    assert_eq!(q.charged_bytes(), 0);
    q.assert_invariants();
}
#[test]
fn prefetch_and_competing_consumers_cannot_steal_credit() {
    let mut q = q();
    for _ in 0..3 {
        q.publish(b"x".to_vec()).unwrap();
    }
    assert!(q.reserve(ch(1, 1, 1), 1, false).unwrap().is_some());
    assert!(q.reserve(ch(1, 1, 1), 1, false).unwrap().is_none());
    assert!(q.reserve(ch(2, 1, 1), 1, false).unwrap().is_some());
    assert!(q.reserve(ch(2, 1, 1), 1, false).unwrap().is_none());
    assert_eq!(q.ready(), 1);
    q.assert_invariants();
}
#[test]
fn foreign_delivery_tag_never_acks_another_channel() {
    let mut q = q();
    q.publish(b"x".to_vec()).unwrap();
    let tag = q.reserve(ch(1, 1, 1), 0, false).unwrap().unwrap().tag;
    assert_eq!(
        q.settle(ch(1, 2, 1), tag, false, Settlement::Ack),
        Err(QueueError::UnknownDelivery)
    );
    assert_eq!(q.unsettled(), 1);
    assert_eq!(q.charged_bytes(), 1);
    q.assert_invariants();
}
#[test]
fn close_requeues_and_fences_prior_incarnation() {
    let mut q = q();
    q.publish(b"first".to_vec()).unwrap();
    let tag = q.reserve(ch(1, 1, 1), 0, false).unwrap().unwrap().tag;
    assert_eq!(q.close_channel(ch(1, 1, 1)).unwrap(), 1);
    let again = q.reserve(ch(1, 1, 2), 0, false).unwrap().unwrap();
    assert!(again.message.redelivered);
    assert_eq!(again.message.payload, b"first");
    assert_eq!(
        q.settle(ch(1, 1, 1), tag, false, Settlement::Ack),
        Err(QueueError::ClosedChannel)
    );
    q.assert_invariants();
}
#[test]
fn multiple_nack_orders_redelivery_by_original_message_identity() {
    let mut q = q();
    for c in b'a'..=b'd' {
        q.publish(vec![c]).unwrap();
    }
    for _ in 0..3 {
        q.reserve(ch(1, 1, 1), 0, false).unwrap();
    }
    assert_eq!(
        q.settle(ch(1, 1, 1), 0, true, Settlement::Reject { requeue: true })
            .unwrap(),
        3
    );
    for expected in b'a'..=b'd' {
        let got = q.reserve(ch(2, 1, 1), 0, true).unwrap().unwrap();
        assert_eq!(got.message.payload, vec![expected]);
        assert_eq!(got.message.redelivered, expected != b'd');
    }
    q.assert_invariants();
}
#[test]
fn multiple_ack_and_drop_are_atomic_for_one_channel() {
    let mut q = q();
    for _ in 0..5 {
        q.publish(vec![7]).unwrap();
        q.reserve(ch(1, 1, 1), 0, false).unwrap();
    }
    assert_eq!(q.settle(ch(1, 1, 1), 3, true, Settlement::Ack).unwrap(), 3);
    assert_eq!(q.unsettled(), 2);
    assert_eq!(
        q.settle(ch(1, 1, 1), 0, true, Settlement::Reject { requeue: false })
            .unwrap(),
        2
    );
    assert_eq!(q.total_messages(), 0);
    q.assert_invariants();
}
#[test]
fn quota_includes_unsettled_and_noack_releases_it() {
    let mut q = ClassicQueue::new(2, 4).unwrap();
    q.publish(b"aa".to_vec()).unwrap();
    q.publish(b"bb".to_vec()).unwrap();
    q.reserve(ch(1, 1, 1), 0, false).unwrap();
    assert_eq!(q.publish(b"x".to_vec()), Err(QueueError::QuotaExceeded));
    q.settle(ch(1, 1, 1), 1, false, Settlement::Ack).unwrap();
    assert_eq!(q.publish(b"x".to_vec()).unwrap(), 3);
    assert_eq!(
        q.reserve(ch(1, 2, 1), 0, true).unwrap().unwrap().message.id,
        2
    );
    q.assert_invariants();
}
#[test]
fn channel_epoch_zero_and_channel_number_zero_fail_closed() {
    let mut q = q();
    q.publish(vec![1]).unwrap();
    assert_eq!(
        q.reserve(ch(1, 0, 1), 0, false),
        Err(QueueError::InvalidChannel)
    );
    assert_eq!(
        q.reserve(ch(1, 1, 0), 0, false),
        Err(QueueError::InvalidChannel)
    );
    assert_eq!(q.ready(), 1);
    q.assert_invariants();
}
#[test]
fn exchange_route_direct_fanout_default_and_dedup() {
    let qs = BTreeSet::from(["a".to_string(), "b".to_string()]);
    let mut d = Exchange::new(ExchangeKind::Direct);
    assert!(d.bind("a", "red"));
    assert!(!d.bind("a", "red"));
    assert!(d.bind("b", "blue"));
    assert_eq!(d.route("red", &qs), vec!["a"]);
    let mut f = Exchange::new(ExchangeKind::Fanout);
    assert!(f.bind("a", "x"));
    assert!(f.bind("a", "y"));
    assert!(f.bind("b", "z"));
    assert_eq!(f.route("anything", &qs), vec!["a", "b"]);
    let default = Exchange::new(ExchangeKind::Default);
    assert_eq!(default.route("b", &qs), vec!["b"]);
    assert!(default.route("missing", &qs).is_empty());
    d.remove_queue("a");
    assert!(d.route("red", &qs).is_empty());
}
#[test]
fn exchange_unbind_removes_exact_binding_without_disturbing_other_routes() {
    let queues = BTreeSet::from(["a".to_string(), "b".to_string()]);
    let mut topic = Exchange::new(ExchangeKind::Topic);
    assert!(topic.bind("a", "events.*"));
    assert!(topic.bind("a", "events.#"));
    assert!(topic.bind("b", "events.#"));
    assert_eq!(topic.route("events.created", &queues), vec!["a", "b"]);
    assert!(!topic.unbind("a", "missing"));
    assert!(topic.unbind("a", "events.*"));
    assert_eq!(topic.route("events.created", &queues), vec!["a", "b"]);
    assert!(!topic.unbind("a", "events.*"));
    assert!(topic.unbind("a", "events.#"));
    assert_eq!(topic.route("events.created", &queues), vec!["b"]);
    assert!(topic.bind("a", "events.#"));
    topic.remove_queue("a");
    assert_eq!(topic.route("events.created", &queues), vec!["b"]);
    let mut default = Exchange::new(ExchangeKind::Default);
    assert!(!default.unbind("a", "a"));
    assert_eq!(default.route("a", &queues), vec!["a"]);
}

#[test]
fn topic_wildcards_and_bindings_are_bounded_and_exact() {
    for (pattern, key, want) in [
        ("a.#", "a", true),
        ("a.#", "a.b.c", true),
        ("a.*", "a.b", true),
        ("a.*", "a.b.c", false),
        ("#.events.*", "orders.events.created", true),
        ("a.#.b", "a.b", true),
        ("a.#.b", "a.x.y.b", true),
        ("a.#.b", "a.x.y.c", false),
        ("#", "", true),
    ] {
        assert_eq!(topic_match(pattern, key), want, "{pattern} versus {key}");
    }
    let mut t = Exchange::new(ExchangeKind::Topic);
    assert!(!t.bind("q", "a*"));
    assert!(!t.bind("q", "a..b"));
    assert!(t.bind("q", "a.#"));
    assert_eq!(
        t.route("a.b", &BTreeSet::from(["q".to_string()])),
        vec!["q"]
    );
}
#[test]
fn delivery_returns_copied_immutable_owned_payload_snapshot() {
    let mut q = q();
    q.publish(vec![1, 2, 3]).unwrap();
    let mut d = q.reserve(ch(1, 1, 1), 0, false).unwrap().unwrap();
    d.message.payload[0] = 99;
    q.close_channel(ch(1, 1, 1)).unwrap();
    let next = q.reserve(ch(1, 1, 2), 0, true).unwrap().unwrap();
    assert_eq!(next.message.payload, vec![1, 2, 3]);
    q.assert_invariants();
}
#[test]
fn deterministic_randomized_transitions_preserve_unique_ownership_and_quotas() {
    let mut q = ClassicQueue::new(100, 1024).unwrap();
    let one = ch(1, 1, 1);
    let two = ch(2, 1, 1);
    let mut seed: u64 = 0xA770_2026;
    for _ in 0..10_000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let who = if seed & 1 == 0 { one } else { two };
        match (seed >> 5) % 7 {
            0 | 1 => {
                let _ = q.publish(vec![seed as u8; (seed % 13) as usize]);
            }
            2 => {
                let _ = q.reserve(who, 3, false);
            }
            3 => {
                let _ = q.reserve(who, 0, true);
            }
            4 => {
                let _ = q.settle(who, 0, true, Settlement::Ack);
            }
            5 => {
                let _ = q.settle(who, 0, true, Settlement::Reject { requeue: true });
            }
            _ => {
                let _ = q.close_channel(who);
            }
        }
        q.assert_invariants();
    }
}

#[test]
fn closed_channel_reuse_cannot_steal_requeued_messages_or_reset_tags() {
    let mut q = q();
    let closed = ch(1, 1, 7);
    let next = ch(1, 1, 8);
    q.publish(b"redelivery".to_vec()).unwrap();
    let first = q.reserve(closed, 1, false).unwrap().unwrap();
    assert_eq!(first.tag, 1);
    assert_eq!(q.close_channel(closed), Ok(1));
    assert_eq!(
        q.close_channel(closed),
        Ok(0),
        "duplicate teardown is idempotent"
    );
    assert_eq!(q.reserve(closed, 1, false), Err(QueueError::ClosedChannel));
    assert_eq!(
        q.settle(closed, 1, false, Settlement::Ack),
        Err(QueueError::ClosedChannel)
    );
    assert_eq!(
        q.ready(),
        1,
        "stale delivery cannot consume a ready message"
    );
    let current = q.reserve(next, 1, false).unwrap().unwrap();
    assert_eq!(current.tag, 1);
    assert!(current.message.redelivered);
    assert_eq!(current.message.payload, b"redelivery");
    assert_eq!(q.settle(next, 1, false, Settlement::Ack), Ok(1));
    q.assert_invariants();
}
