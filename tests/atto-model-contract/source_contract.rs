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
        "critical mtd (ConnectionActor c) reserve_frame_credit(int bytes, int expected_generation): int",
        "critical mtd (ConnectionActor c) finish_frame_credit(int bytes, int expected_generation, int ticket): bool",
        "expected_generation > 0",
        "expected_generation == s.generation",
        "s.active_frame_ticket == 0",
        "s.active_frame_bytes == 0",
        "s.in_flight_bytes == 0",
        "s.next_frame_ticket < 9223372036854775807",
        "bytes > 0 and bytes <= s.frame_max",
        "ticket == s.active_frame_ticket",
        "bytes == s.active_frame_bytes",
        "s.active_frame_ticket = 0;",
        "s.active_frame_bytes = 0;",
        "s.closing = true;",
        "FAIL CLOSED until",
    ] {
        if !source.contains(invariant) {
            return Err("missing generation, budget or authentication fence");
        }
    }
    if source.matches("expected_generation == s.generation").count() != 2 {
        return Err("reserve and return must both fence trusted actor generation");
    }
    Ok(())
}
fn channel_contract(source: &str) -> Result<(), &'static str> {
    actor_contract(source, "rmq_transport", "ChannelActor")?;
    for invariant in [
        "critical mtd (ChannelActor c) reserve_delivery_tag(): int",
        "critical mtd (ChannelActor c) reserve_publish_seq(): int",
        "s.next_delivery_tag = s.next_delivery_tag + 1;",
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
    let unsafe_limit = CONNECTION.replacen("s.active_frame_ticket == 0", "true", 1);
    assert!(connection_contract(&unsafe_limit).is_err());
    let unsafe_ticket = CONNECTION.replacen("ticket == s.active_frame_ticket", "true", 1);
    assert!(connection_contract(&unsafe_ticket).is_err());
    let unsafe_size = CONNECTION.replacen("bytes == s.active_frame_bytes", "true", 1);
    assert!(connection_contract(&unsafe_size).is_err());
    let unsafe_overflow = CONNECTION.replacen(
        "s.next_frame_ticket < 9223372036854775807", "true", 1
    );
    assert!(connection_contract(&unsafe_overflow).is_err());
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


/// Independent Rust accounting *oracle*, NOT compiled or executed Atto code.
/// The native actor is still fail-closed; this only locks down expected
/// duplicate, stale-generation and single-flight lease semantics.
#[test]
fn independent_single_flight_ticket_oracle_rejects_stale_duplicate_and_wrong_size() {
    #[derive(Default)]
    struct Lease { generation: i64, next: i64, active: i64, bytes: i64 }
    impl Lease {
        fn reserve(&mut self, bytes: i64, generation: i64) -> i64 {
            if generation <= 0 || generation != self.generation || self.active != 0
                || self.bytes != 0 || bytes <= 0 || bytes > 131072
                || self.next < 0 || self.next == i64::MAX
            { return 0; }
            self.next += 1;
            self.active = self.next;
            self.bytes = bytes;
            self.active
        }
        fn complete(&mut self, ticket: i64, bytes: i64, generation: i64) -> bool {
            if generation <= 0 || generation != self.generation
                || ticket <= 0 || ticket != self.active
                || bytes <= 0 || bytes != self.bytes
            { return false; }
            self.active = 0;
            self.bytes = 0;
            true
        }
    }
    let mut lease = Lease::default();
    assert_eq!(lease.reserve(64, 0), 0); // unactivated actor
    lease.generation = 7; // trusted activation is simulated, not guest execution
    assert_eq!(lease.reserve(0, 7), 0);
    assert_eq!(lease.reserve(131073, 7), 0);
    assert_eq!(lease.reserve(64, 6), 0);
    let first = lease.reserve(64, 7);
    assert_eq!(first, 1);
    assert_eq!(lease.reserve(32, 7), 0); // single flight
    assert!(!lease.complete(first, 65, 7)); // wrong frame size
    assert!(!lease.complete(first + 1, 64, 7)); // forged ticket
    assert!(!lease.complete(first, 64, 8)); // other incarnation
    assert!(lease.complete(first, 64, 7));
    assert!(!lease.complete(first, 64, 7)); // duplicate completion
    let second = lease.reserve(1, 7);
    assert_eq!(second, first + 1);
    assert!(!lease.complete(first, 1, 7)); // stale ticket cannot release new frame
    assert!(lease.complete(second, 1, 7));
    lease.next = i64::MAX;
    assert_eq!(lease.reserve(1, 7), 0); // no ticket wrap/reuse
}
