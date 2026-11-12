//! Negative source-mutation gate for nominal, typed ConnectionMail and ChannelMail.
//! This is not executable AttoLang guest evidence. The Java compiler and
//! ActorRuntime exact-source suite independently prove checked Truffle dispatch.

const CONNECTION: &str = include_str!("../../src/actors/connection.atto");
const CHANNEL: &str = include_str!("../../src/actors/channel.atto");

fn closed_mail_contract(source: &str, kind: &str, variants: &[(&str, &str)])
    -> Result<(), &'static str>
{
    if !source.lines().next().is_some_and(|line| line.starts_with("use namespace ")) {
        return Err("namespace must be first");
    }
    if !source.contains(&format!("define enum {kind} as")) {
        return Err("sealed nominal actor mail ADT missing");
    }
    if !source.contains(&format!("receive(ActorMail<{kind}> mail): void")) {
        return Err("private nominal receive signature missing");
    }
    if !source.contains("match mail.value over")
        || source.contains("on _ ->")
        || source.contains("pub external mtd")
    {
        return Err("match must be nominal, exhaustive and private");
    }
    for (variant, typed_declaration) in variants {
        if !source.contains(typed_declaration)
            || source.matches(&format!("on {kind}.{variant} as (")).count() != 1
        {
            return Err("missing, duplicate or retyped nominal variant arm");
        }
    }
    if source.matches(&format!("on {kind}.")).count() != variants.len() {
        return Err("unexpected or extra mail variant arm");
    }
    if source.contains("s.authenticated = true")
        || source.contains("s.activated = true")
        || source.contains("s.generation =")
        || source.contains("s.connection_generation =")
    {
        return Err("guest messages must never issue authentication or activation authority");
    }
    if !source.contains("using state.write(critical |s| -> {")
        || source.contains("await socket.")
    {
        return Err("state must be actor-owned and non-suspending under critical loan");
    }
    Ok(())
}

fn connection(source: &str) -> Result<(), &'static str> {
    closed_mail_contract(source, "ConnectionMail", &[
        ("FrameCreditRequested", "FrameCreditRequested(int bytes);"),
        ("FrameCreditCompleted", "FrameCreditCompleted(int bytes, int expected_generation);"),
        ("CloseRequested", "CloseRequested;"),
    ])?;
    if !source.contains("let bool authenticated : false;")
        || !source.contains("c.send(c.reserve_frame_credit(bytes));")
        || !source.contains("c.send(c.finish_frame_credit(bytes, expected_generation));")
        || !source.contains("s.authenticated and !s.closing")
        || !source.contains("expected_generation == s.generation")
    {
        return Err("connection mail or authentication generation guard missing");
    }
    Ok(())
}

fn channel(source: &str) -> Result<(), &'static str> {
    closed_mail_contract(source, "ChannelMail", &[
        ("DeliveryTagRequested", "DeliveryTagRequested;"),
        ("PublisherSequenceRequested", "PublisherSequenceRequested;"),
        ("CloseRequested", "CloseRequested;"),
    ])?;
    if !source.contains("let bool activated : false;")
        || !source.contains("c.send(c.reserve_delivery_tag());")
        || !source.contains("c.send(c.reserve_publish_seq());")
        || source.matches("if s.activated and !s.closing").count() != 2
    {
        return Err("channel mail or generation activation guard missing");
    }
    Ok(())
}

#[test]
fn actual_broker_mail_has_nominal_exhaustive_adt_shapes() {
    assert_eq!(connection(CONNECTION), Ok(()));
    assert_eq!(channel(CHANNEL), Ok(()));
}

#[test]
fn source_contract_rejects_non_exhaustive_cross_nominal_or_duplicate_match() {
    let removed = CONNECTION.replacen(
        "on ConnectionMail.CloseRequested as () -> {",
        "on _ -> {", 1);
    assert!(connection(&removed).is_err());
    let forged = CONNECTION.replacen(
        "on ConnectionMail.CloseRequested as () -> {",
        "on ChannelMail.CloseRequested as () -> {", 1);
    assert!(connection(&forged).is_err());
    let duplicate = CHANNEL.replacen(
        "on ChannelMail.PublisherSequenceRequested as () -> {",
        "on ChannelMail.DeliveryTagRequested as () -> {", 1);
    assert!(channel(&duplicate).is_err());
}

#[test]
fn source_contract_rejects_privileged_flag_mutations_and_missing_fences() {
    let forged = CONNECTION.replacen(
        "let bool authenticated : false;",
        "let bool authenticated : true;", 1);
    assert!(connection(&forged).is_err());
    let forged = CONNECTION.replacen(
        "s.in_flight_bytes = s.in_flight_bytes + bytes;",
        "s.authenticated = true; s.in_flight_bytes = s.in_flight_bytes + bytes;", 1);
    assert!(connection(&forged).is_err());
    let forged = CHANNEL.replacen(
        "let bool activated : false;",
        "let bool activated : true;", 1);
    assert!(channel(&forged).is_err());
    let forged = CHANNEL.replacen(
        "s.next_delivery_tag = s.next_delivery_tag + 1;",
        "s.activated = true; s.next_delivery_tag = s.next_delivery_tag + 1;", 1);
    assert!(channel(&forged).is_err());
    let unchecked = CHANNEL.replacen(
        "if s.activated and !s.closing",
        "if !s.closing", 1);
    assert!(channel(&unchecked).is_err());
}
