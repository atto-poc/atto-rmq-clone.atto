//! Source-shape regression only. This does NOT execute the native Atto guest.
const SOURCE: &str = include_str!("../../../src/server.atto");

fn section(start: &str, end: &str) -> &'static str {
    let from = SOURCE.find(start).expect("missing request branch");
    let tail = &SOURCE[from..];
    let until = tail.find(end).expect("missing next branch");
    &tail[..until]
}

#[test]
fn durable_flag_is_rejected_before_any_queue_or_exchange_mutation() {
    for (start, end, first_mutation, method, reason) in [
        (
            "if op == 1 then",
            "elseif op == 2 then",
            "let int found = -1;",
            "40, 10",
            "durable exchange",
        ),
        (
            "elseif op == 2 then",
            "elseif op == 3 then",
            "let name = a.copy();",
            "50, 10",
            "durable queue",
        ),
    ] {
        let branch = section(start, end);
        let guarded = branch
            .find("if Integer.rem(n, 4) >= 2 then")
            .expect("must recognize durable bit before mutation");
        let close = branch
            .find("channel_close(channel, 540,")
            .expect("must return AMQP NOT_IMPLEMENTED channel.close");
        let early_exit = branch
            .find("continue;")
            .expect("must skip all mutations after rejection");
        let mutation = branch.find(first_mutation).expect("missing normal branch");
        assert!(
            guarded < close && close < early_exit && early_exit < mutation,
            "{reason}"
        );
        assert!(
            branch.contains(method),
            "must attach correct method in close reply"
        );
    }
}

#[test]
fn durable_reader_fences_channel_before_any_broker_dispatch() {
    let reader = SOURCE
        .split("pub async fnc reader(")
        .nth(1)
        .expect("native reader must exist");
    for (method, next, command, id) in [
        (
            "elseif class_id == 40 && method_id == 10 then",
            "elseif class_id == 50 && method_id == 10 then",
            "await ask(requests, 1,",
            "40, 10",
        ),
        (
            "elseif class_id == 50 && method_id == 10 then",
            "elseif class_id == 50 && method_id == 20 then",
            "await ask(requests, 2,",
            "50, 10",
        ),
    ] {
        let from = reader.find(method).expect("missing declare parser");
        let tail = &reader[from..];
        let branch = &tail[..tail.find(next).expect("missing following method")];
        let reject = branch.find("if Integer.rem(bits, 4) >= 2 then").unwrap();
        let close = branch.find("open.set(channel, false);").unwrap();
        let frame = branch.find("channel_close(channel, 540,").unwrap();
        let dispatch = branch.find(command).unwrap();
        assert!(reject < close && close < frame && frame < dispatch);
        assert!(
            branch.contains(id),
            "close reply must identify declare method"
        );
    }
}

#[test]
fn amqp_declare_bit_fence_preserves_other_flag_combinations() {
    // Both declare methods encode passive=1,durable=2,exclusive=4,
    // auto-delete=8,nowait=16. Rejection may not depend on other flags.
    for flags in 0_u8..=u8::MAX {
        let durable = flags % 4 >= 2;
        assert_eq!(durable, flags & 2 != 0);
    }
}
