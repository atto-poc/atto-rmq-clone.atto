//! Source-contract tests, not compiler guest execution or actor dispatch.
//! Negative mutations prove this gate is sensitive to unsafe source edits.
const CONNECTION: &str = include_str!("../../src/actors/connection.atto");
const CHANNEL: &str = include_str!("../../src/actors/channel.atto");
const PURE: &str = include_str!("../../src/protocol/handshake_bounds.atto");

fn critical_regions(source: &str) -> Result<Vec<(usize, usize)>, &'static str> {
    let mut spans = Vec::new();
    for (start, _) in source.match_indices("critical mtd (") {
        let opening = source[start..].find('{').ok_or("critical body missing")? + start;
        let mut depth: i32 = 0;
        let mut closed = None;
        for (offset, ch) in source[opening..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        closed = Some(opening + offset + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = closed.ok_or("unbalanced critical method")?;
        let body = &source[opening..end];
        if body.contains("await ") || body.contains("socket.") || body.contains("network.") {
            return Err("blocking or async host I/O inside critical loan");
        }
        if !body.contains("using state.write(critical |s| -> {") {
            return Err("critical state write not loaned");
        }
        spans.push((start, end));
    }
    if spans.is_empty() {
        return Err("no checked critical actor methods");
    }
    for (offset, _) in source.match_indices("using state.write") {
        if !spans.iter().any(|(a, b)| *a <= offset && offset < *b) {
            return Err("mutable actor state escapes a critical method");
        }
    }
    Ok(spans)
}

fn actor_contract(source: &str, namespace: &str, actor: &str) -> Result<(), &'static str> {
    let header = format!("use namespace {namespace};");
    if source.lines().next() != Some(header.as_str()) {
        return Err("noncanonical namespace header");
    }
    if !source.contains(&format!("declare actor {actor};")) {
        return Err("actor must be declared out of line");
    }
    if !source.contains(&format!("define state on actor {actor} as {{")) {
        return Err("actor does not own sealed state");
    }
    if source.contains("pub external mtd")
        || source.contains("pub declare actor")
        || source.contains(&format!("define actor {actor} as"))
    {
        return Err("runtime ingress exposed or legacy inline actor used");
    }
    for method in ["init(): void", "receive(ActorMail<"] {
        if !source.contains(&format!("external mtd ({actor} ")) || !source.contains(method) {
            return Err("private runtime ingress missing");
        }
    }
    critical_regions(source)?;
    Ok(())
}

fn connection_contract(source: &str) -> Result<(), &'static str> {
    actor_contract(source, "rmq_transport", "ConnectionActor")?;
    for invariant in [
        "critical mtd (ConnectionActor c) reserve_frame_credit(int bytes): bool",
        "critical mtd (ConnectionActor c) finish_frame_credit(int bytes, int expected_generation): bool",
        "expected_generation == s.generation",
        "let bool authenticated : false;",
        "s.authenticated and !s.closing",
        "s.in_flight_bytes <= 4194304 - bytes",
        "bytes > 0 and bytes <= s.frame_max",
        "bytes > 0 and bytes <= s.in_flight_bytes",
        "s.closing = true;",
        "FAIL CLOSED until",
    ] {
        if !source.contains(invariant) {
            return Err("missing generation, budget or authentication fence");
        }
    }
    Ok(())
}
fn channel_contract(source: &str) -> Result<(), &'static str> {
    actor_contract(source, "rmq_transport", "ChannelActor")?;
    for invariant in [
        "critical mtd (ChannelActor c) reserve_delivery_tag(): int",
        "critical mtd (ChannelActor c) reserve_publish_seq(): int",
        "s.next_delivery_tag = s.next_delivery_tag + 1;",
        "let bool activated : false;",
        "if s.activated and !s.closing",
        "s.next_publish_seq = s.next_publish_seq + 1;",
        "s.next_delivery_tag < 9223372036854775807",
        "s.next_publish_seq < 9223372036854775807",
        "critical mtd (ChannelActor c) close_channel(): void",
        "s.closing = true;",
        "NOT a completed",
    ] {
        if !source.contains(invariant) {
            return Err("missing channel tag, confirm or overflow fence");
        }
    }
    if source.matches("if s.activated and !s.closing").count() != 2 {
        return Err("both channel sequence reservations must be activation fenced");
    }
    Ok(())
}

#[test]
fn true_atto_namespace_actor_critical_ownership_contracts() {
    assert_eq!(connection_contract(CONNECTION), Ok(()));
    assert_eq!(channel_contract(CHANNEL), Ok(()));
}

#[test]
fn source_guard_rejects_missing_critical_and_await_inside_state_loan() {
    let invalid = CONNECTION.replacen("critical mtd", "pub mtd", 1);
    assert!(critical_regions(&invalid).is_err()); // State write escaped critical.
    assert!(connection_contract(&invalid).is_err()); // first method fence lost.
    let invalid = CHANNEL.replacen(
        "using state.write(critical |s| -> {",
        "await socket.read_bytes_async(8);\n    using state.write(critical |s| -> {",
        1,
    );
    assert!(channel_contract(&invalid).is_err());
}

#[test]
fn source_guard_rejects_guest_exposed_runtime_ingress() {
    let exposed = CHANNEL.replacen(
        "external mtd (ChannelActor c) receive",
        "pub external mtd (ChannelActor c) receive",
        1,
    );
    assert!(channel_contract(&exposed).is_err());
    let inline = CHANNEL.replacen(
        "declare actor ChannelActor;",
        "define actor ChannelActor as end",
        1,
    );
    assert!(channel_contract(&inline).is_err());
}

#[test]
fn source_guard_rejects_omitted_credit_or_generation_fence() {
    let unsafe_generation =
        CONNECTION.replacen("expected_generation == s.generation", "true", 1);
    assert!(connection_contract(&unsafe_generation).is_err());
    let unsafe_limit =
        CONNECTION.replacen("s.in_flight_bytes <= 4194304 - bytes", "true", 1);
    assert!(connection_contract(&unsafe_limit).is_err());
}

#[test]
fn source_guard_rejects_delivery_tag_overflow_regression() {
    let unsafe_tag = CHANNEL.replacen(
        "s.next_delivery_tag < 9223372036854775807",
        "true",
        1,
    );
    assert!(channel_contract(&unsafe_tag).is_err());
}

#[test]
fn pure_atto_handshake_predicates_do_not_grant_runtime_authority() {
    assert_eq!(PURE.lines().next(), Some("use namespace rmq_protocol;"));
    for function in ["valid_preface(List<int> bytes): bool",
        "frame_payload_allowed(int bytes, int frame_max): bool",
        "tune_allowed(int channels, int frame_max, int heartbeat): bool"]
    {
        assert!(PURE.contains(function), "missing {function}");
    }
    assert!(PURE.contains("bytes.get(7) != 1"));
    assert!(PURE.contains("frame_max - 8"));
    for banned in ["network.listen", "socket.", "state.write", "spawn ", "Authenticator", "password"] {
        assert!(!PURE.contains(banned), "pure source contains unsafe capability: {banned}");
    }
}

#[test]
fn source_guard_rejects_pre_auth_connection_and_pre_activation_channel_use() {
    let untrusted_connection =
        CONNECTION.replacen("s.authenticated and !s.closing", "!s.closing", 1);
    assert!(connection_contract(&untrusted_connection).is_err(),
        "connection credit must require runtime-issued authentication");

    let untrusted_channel =
        CHANNEL.replacen("if s.activated and !s.closing", "if !s.closing", 1);
    assert!(channel_contract(&untrusted_channel).is_err(),
        "channel counters must require runtime activation");

    let spoofed_conn = CONNECTION.replacen(
        "let bool authenticated : false;",
        "let bool authenticated : true;", 1);
    assert!(connection_contract(&spoofed_conn).is_err(),
        "sealed connection authentication must start false");

    let spoofed_chan = CHANNEL.replacen(
        "let bool activated : false;",
        "let bool activated : true;", 1);
    assert!(channel_contract(&spoofed_chan).is_err(),
        "sealed channel activation must start false");
}
