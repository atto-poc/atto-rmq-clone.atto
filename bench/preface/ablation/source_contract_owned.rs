//! Source-only invariants, NOT a real Atto compiler or runtime test.
const ACTOR: &str = include_str!("atto_actor_owned_12000.atto");
const NIO: &str = include_str!("atto_no_actor_owned_12000.atto");
const CANONICAL: &str = "Bytes.from_list([1, 0, 0, 0, 0, 0, 28, 0, 10, 0, 10, 0, 9, 0, 0, 0, 0, 0, 0, 0, 5, 80, 76, 65, 73, 78, 0, 0, 0, 5, 101, 110, 95, 85, 83, 206])";

#[test]
fn both_use_owned_binary_nio_without_legacy_boxed_network_io() {
    for source in [ACTOR, NIO] {
        assert!(source.starts_with("use namespace bench;"));
        assert!(source.contains("await socket.read_buffer_async(8 - header.size)"));
        assert!(source.contains("await socket.write_buffer_async(start)"));
        assert!(source.contains(CANONICAL));
        assert!(!source.contains("socket.read_bytes_async("));
        assert!(!source.contains("socket.write_bytes_async("));
        assert!(!source.contains("write_line("));
        assert!(source.contains("for let attempt = 0; attempt < 8;"));
        assert!(source.contains("if fragment.size == 0;"));
        assert!(source.contains("if header.size != 8;"));
        assert!(source.contains("await socket.close_async()"));
        assert!(source.contains("connection < 12000"));
    }
}

#[test]
fn actor_path_keeps_mailbox_and_nonactor_is_diagnostic_only() {
    assert!(ACTOR.contains("define actor AmqpPrefaceProbe as"));
    assert!(ACTOR.contains("ActorMail<List<int>>"));
    assert!(ACTOR.contains("val worker = spawn AmqpPrefaceProbe()"));
    assert!(ACTOR.contains("await worker.get_ready()"));
    assert!(ACTOR.contains("worker.send(header)"));
    assert!(ACTOR.contains("await worker.outputs.next()"));
    assert!(ACTOR.contains("await worker.get_done()"));
    assert!(!NIO.contains("spawn AmqpPrefaceProbe()"));
    assert!(!NIO.contains("worker.send("));
    assert!(!NIO.contains("worker.outputs.next()"));
}

#[test]
fn frame_and_validation_are_identical() {
    const EXPECTED: [u8; 36] = [1, 0, 0, 0, 0, 0, 28, 0, 10, 0, 10, 0, 9, 0, 0, 0, 0, 0, 0, 0, 5, 80, 76, 65, 73, 78, 0, 0, 0, 5, 101, 110, 95, 85, 83, 206];
    assert_eq!(EXPECTED.len(), 36);
    assert_eq!(EXPECTED[35], 0xce);
    for source in [ACTOR, NIO] {
        for (i, value) in [65, 77, 81, 80, 0, 0, 9, 1].iter().enumerate() {
            assert!(source.contains(&format!("header.get({i}) != {value}")));
        }
        assert_eq!(source.matches(CANONICAL).count(), 1);
    }
}
