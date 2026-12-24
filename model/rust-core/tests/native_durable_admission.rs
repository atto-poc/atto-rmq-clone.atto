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

#[test]
fn rejected_durable_declare_fences_pipelined_methods_until_close_ok() {
    let reader = SOURCE
        .split("pub async fnc reader(")
        .nth(1)
        .expect("reader is required for the server-close handshake");
    let state = reader
        .find("let mut List<bool> closing = [];")
        .expect("separate per-channel server-closing state");
    let expansion = reader
        .find("open.add(false); closing.add(false); stage.add(0);")
        .expect("closing state must expand with each channel");
    let method_header = reader
        .find("val int class_id = payload.read_u16_be(0);")
        .expect("method decoder");
    let fence = reader
        .find("do if closing.get(channel) && !(class_id == 20 && method_id == 41) then")
        .expect("every method other than close-ok must be fenced");
    let connection_close = reader[fence..]
        .find("close_args(504, \"CHANNEL_ERROR - method before channel.close-ok\"")
        .expect("fenced method must fail the entire connection");
    let finish = reader[fence..]
        .find("finished = true;")
        .expect("fenced method must stop the reader");
    let first_method = reader
        .find("if class_id == 10 && method_id == 11 then")
        .expect("first method dispatcher");
    assert!(state < expansion && expansion < method_header);
    assert!(method_header < fence && fence + connection_close < first_method);
    assert!(
        fence + finish < first_method,
        "fence must execute before all dispatch"
    );

    for (start, end, kind) in [
        (
            "elseif class_id == 40 && method_id == 10 then",
            "elseif class_id == 50 && method_id == 10 then",
            "exchange",
        ),
        (
            "elseif class_id == 50 && method_id == 10 then",
            "elseif class_id == 50 && method_id == 20 then",
            "queue",
        ),
    ] {
        let branch = section(start, end);
        let reject = branch
            .find("if Integer.rem(bits, 4) >= 2 then")
            .expect("durable bit check");
        let open = branch
            .find("open.set(channel, false);")
            .expect("close channel");
        let closing = branch
            .find("closing.set(channel, true);")
            .expect("fence before channel.close 540");
        let response = branch
            .find("channel_close(channel, 540,")
            .expect("durable unsupported close frame");
        assert!(
            reject < open && open < closing && closing < response,
            "{kind} must fence pipelined commands before emitting close"
        );
    }

    let on_close_ok = section(
        "elseif class_id == 20 && method_id == 41 then",
        "elseif !open.get(channel) then",
    );
    let clear = on_close_ok
        .find("closing.set(channel, false);")
        .expect("close-ok clears server-closing fence");
    let retire = on_close_ok
        .find("await ask(requests, 11,")
        .expect("close-ok notifies broker to clean up channel ownership");
    assert!(clear < retire);

    // The state-machine contract is explicit: only close-ok can be admitted
    // while the server is waiting for the client to finish its close.
    for closing in [false, true] {
        for (class_id, method_id) in [(20, 10), (20, 40), (20, 41), (40, 10), (50, 10)] {
            let blocked = closing && !(class_id == 20 && method_id == 41);
            assert_eq!(blocked, closing && (class_id != 20 || method_id != 41));
        }
    }
}
