//! Static source-shape gate only, never described as native guest compilation.
const QUEUE: &str = include_str!("../../../src/actors/classic_queue.atto");
const EXCHANGE: &str = include_str!("../../../src/actors/exchange.atto");
const FIFO: &str = include_str!("../../../src/queues/fifo_math.atto");
const DELIVERY: &str = include_str!("../../../src/queues/delivery_guard.atto");
#[test]
fn namespace_actors_use_critical_state_and_runtime_external_mail() {
    for (source, actor) in [(QUEUE, "ClassicQueueActor"), (EXCHANGE, "ExchangeActor")] {
        assert!(source.starts_with("use namespace "));
        assert!(source.contains(&format!("declare actor {actor};")));
        assert!(source.contains(&format!("define state on actor {actor} as")));
        assert!(source.contains(&format!("external mtd ({actor} ")));
        assert!(source.contains("init(): void"));
        assert!(source.contains("receive(ActorMail<"));
        assert!(source.contains("critical mtd ("));
        assert!(!source.contains("pub mtd ("));
        assert!(!source.contains("pub external"));
    }
}
#[test]
fn pure_scalar_guards_remain_in_canonical_guest_files() {
    assert!(FIFO.starts_with("use namespace queues;\n"));
    assert!(DELIVERY.starts_with("use namespace queues;\n"));
    assert!(FIFO.contains("pub fnc may_publish("));
    assert!(FIFO.contains("pub fnc may_publish_with_limits("));
    assert!(FIFO.contains("total_messages >= max_messages"));
    assert!(FIFO.contains("payload_bytes > max_payload_bytes"));
    assert!(FIFO.contains("charged_bytes > max_bytes - payload_bytes"));
    assert!(FIFO.contains("10000, 16777216, 4194304"));

    assert!(FIFO.contains("pub fnc can_deliver("));
    assert!(DELIVERY.contains("pub fnc same_channel("));
    assert!(QUEUE.contains("using state.write(critical |"));
}
