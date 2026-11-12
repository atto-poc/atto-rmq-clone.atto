// Rust executable static gate: both Atto variants remain TCP preface-only.
// This does NOT substitute for compiling or executing the Atto guest.
const ACTOR: &str = include_str!("atto_actor_12000.atto");
const NO_ACTOR: &str = include_str!("atto_no_actor_12000.atto");
#[test]
fn both_sources_have_same_connection_count_and_bounded_io() {
    for source in [ACTOR, NO_ACTOR] {
        assert!(source.contains("connection < 12000"));
        assert!(source.contains("read_bytes_async(8 - header.size)"));
        assert!(source.contains("await socket.write_bytes_async(start)"));
        assert!(source.contains("socket.close_async()"));
        assert_eq!(source.matches("start.add(").count(), 36);
        assert!(source.starts_with("use namespace bench;"));
        assert!(!source.contains("0.0.0.0"));
    }
}
#[test]
fn isolation_ablation_is_exact_and_nonproduction() {
    assert!(ACTOR.contains("spawn AmqpPrefaceProbe()"));
    assert!(ACTOR.contains("worker.outputs.next()"));
    assert!(ACTOR.contains("worker.get_done()"));
    assert!(!NO_ACTOR.contains("= spawn AmqpPrefaceProbe()"));
    assert!(!NO_ACTOR.contains("worker.outputs"));
    assert!(!NO_ACTOR.contains("get_done()"));
    assert!(NO_ACTOR.contains("\npub async routine main()"));
    assert!(!NO_ACTOR.contains("\\npub async routine main()"));
    assert!(ACTOR.contains("127.0.0.1"));
    assert!(NO_ACTOR.contains("127.0.0.1"));
}
