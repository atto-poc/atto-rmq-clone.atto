//! Black-box AMQP 0-9-1 conformance checks (std only, no Python).
//!
//! Usage: `amqp_conformance 127.0.0.1:5672`
//!
//! Runs identical checks against any broker, so running it against the
//! official RabbitMQ and against AttoRMQ shows both behave the same on the
//! supported subset. Server-generated names and reply texts differ; those are
//! checked for shape, reply codes are checked exactly.
//! Exit status: 0 all passed, 1 a check failed, 2 usage/IO.
use amqp_client::{Connection, Event, Reader};
use std::env;
use std::io::{self, Read, Write};
use std::process::ExitCode;

struct Checker { passed: usize, failed: usize }

impl Checker {
    fn check<T: std::fmt::Debug + PartialEq>(&mut self, name: &str, got: T, want: T) {
        if got == want { self.passed += 1; } else {
            self.failed += 1;
            eprintln!("FAIL {name}:\n  want {want:?}\n  got  {got:?}");
        }
    }
}

/// Reply code of a channel.close (20.40) or connection.close (10.50) event.
fn close_code(e: &Event) -> Option<(u16, u16, u16)> {
    match e {
        Event::Method { class: 20, method: 40, args, .. } | Event::Method { class: 10, method: 50, args, .. } => {
            let mut r = Reader::new(args);
            let code = r.u16().ok()?;
            r.shortstr().ok()?;
            Some((code, r.u16().ok()?, r.u16().ok()?))
        }
        _ => None,
    }
}

fn body_of(e: &Event) -> Vec<u8> {
    match e {
        Event::Deliver { message, .. } | Event::GetOk { message, .. } | Event::Return { message, .. } => message.body.clone(),
        _ => Vec::new(),
    }
}

/// Publish on a confirm-mode channel and wait for its confirm, so a following
/// message count observes it (RabbitMQ applies publishes asynchronously).
fn publish_confirmed(conn: &mut Connection, ch: u16, exchange: &str, key: &str, body: &[u8]) -> io::Result<()> {
    conn.publish(ch, exchange, key, false, body)?;
    loop {
        if let Event::Method { class: 60, method: 80, .. } = conn.next_event()? { return Ok(()); }
    }
}

fn run(addr: &str) -> io::Result<Checker> {
    let mut c = Checker { passed: 0, failed: 0 };
    let tag = format!("conf{}", std::process::id());
    let q = |x: &str| format!("{tag}.{x}");

    // Handshake and protocol header handling.
    let mut a = Connection::open(addr, "guest", "guest")?;
    c.check("server speaks AMQP 0-9", a.server_version, (0, 9));
    c.check("server offers PLAIN", a.server_mechanisms.split(' ').any(|m| m == "PLAIN"), true);
    let mut wrong = Connection::raw(addr)?;
    wrong.stream.write_all(b"AMQP\x00\x00\x08\x00")?;
    let mut reply = [0u8; 8];
    wrong.stream.read_exact(&mut reply)?;
    // The broker answers with a header it does support (RabbitMQ 4 offers AMQP 1.0).
    c.check("unsupported header answered with an AMQP header", &reply[..4], b"AMQP");
    let refused = Connection::open(addr, "guest", "wrong-password").is_err();
    c.check("bad credentials refused", refused, true);

    a.channel_open(1)?;
    a.channel_open(3)?;
    a.confirm_select(3)?;
    // Queue declaration.
    c.check("declare named queue", a.queue_declare_ok(1, &q("plain"))?, (q("plain"), 0, 0));
    let (generated, _, _) = a.queue_declare_ok(1, "")?;
    c.check("server-named queue", generated.starts_with("amq.gen-"), true);
    a.queue_declare(1, &q("absent"), true)?;
    let e = a.next_event()?;
    c.check("passive declare of missing queue", close_code(&e).map(|x| x.0), Some(404));
    a.send_method(1, 20, 41, &[])?;
    a.channel_open(1)?;

    // Default exchange + basic.get.
    a.publish(1, "", &q("plain"), false, b"hello")?;
    a.publish(1, "", &q("plain"), false, b"world")?;
    a.get(1, &q("plain"), true)?;
    let e = a.next_event()?;
    match &e {
        Event::GetOk { message_count, message, .. } => {
            c.check("get-ok body", message.body.clone(), b"hello".to_vec());
            c.check("get-ok remaining count", *message_count, 1);
            c.check("get-ok routing key", message.routing_key.clone(), q("plain"));
            c.check("content properties preserved", message.content_type.clone(), Some("text/plain".to_string()));
        }
        other => c.check("get-ok", format!("{other:?}"), "GetOk".to_string()),
    }
    a.get(1, &q("plain"), true)?;
    c.check("second get", body_of(&a.next_event()?), b"world".to_vec());
    a.get(1, &q("plain"), true)?;
    let e = a.next_event()?;
    c.check("get-empty", matches!(e, Event::Method { class: 60, method: 72, .. }), true);

    // Direct, fanout and topic exchanges.
    a.exchange_declare(1, &q("dx"), "direct", false)?;
    a.expect_method(1, 40, 11)?;
    a.queue_declare_ok(1, &q("d1"))?;
    a.queue_bind(1, &q("d1"), &q("dx"), "red")?;
    publish_confirmed(&mut a, 3, &q("dx"), "red", b"r")?;
    publish_confirmed(&mut a, 3, &q("dx"), "blue", b"b")?;
    c.check("direct declare-ok count", a.queue_declare_ok(1, &q("d1"))?.1, 1);

    a.exchange_declare(1, &q("fx"), "fanout", false)?;
    a.expect_method(1, 40, 11)?;
    a.queue_declare_ok(1, &q("f1"))?;
    a.queue_declare_ok(1, &q("f2"))?;
    a.queue_bind(1, &q("f1"), &q("fx"), "")?;
    a.queue_bind(1, &q("f2"), &q("fx"), "")?;
    publish_confirmed(&mut a, 3, &q("fx"), "ignored", b"f")?;
    c.check("fanout reaches both", (a.queue_declare_ok(1, &q("f1"))?.1, a.queue_declare_ok(1, &q("f2"))?.1), (1, 1));

    a.exchange_declare(1, &q("tx"), "topic", false)?;
    a.expect_method(1, 40, 11)?;
    for (name, pattern) in [("star", "a.*"), ("hash", "a.#"), ("all", "#"), ("mid", "*.b.*")] {
        a.queue_declare_ok(1, &q(name))?;
        a.queue_bind(1, &q(name), &q("tx"), pattern)?;
    }
    for key in ["a", "a.b", "a.b.c", "x.b.y"] { publish_confirmed(&mut a, 3, &q("tx"), key, key.as_bytes())?; }
    let counts: Vec<u32> = ["star", "hash", "all", "mid"].iter().map(|n| a.queue_declare_ok(1, &q(n)).map(|x| x.1)).collect::<io::Result<_>>()?;
    // a.* : a.b | a.# : a, a.b, a.b.c | # : all four | *.b.* : a.b.c, x.b.y
    c.check("topic * and # semantics", counts, vec![1, 3, 4, 2]);

    a.exchange_declare(1, &q("dx"), "fanout", false)?;
    let e = a.next_event()?;
    c.check("redeclare with other type", close_code(&e).map(|x| x.0), Some(406));
    a.send_method(1, 20, 41, &[])?;
    a.channel_open(1)?;

    // Consume with no-ack: ordered deliveries.
    a.queue_declare_ok(1, &q("c1"))?;
    for i in 0..5 { a.publish(1, "", &q("c1"), false, format!("m{i}").as_bytes())?; }
    let ctag = a.consume(1, &q("c1"), "", true)?;
    c.check("server-generated consumer tag", ctag.is_empty(), false);
    let mut got = Vec::new();
    for _ in 0..5 { got.push(body_of(&a.next_event()?)); }
    c.check("no-ack deliveries in order", got, (0..5).map(|i| format!("m{i}").into_bytes()).collect::<Vec<_>>());

    // Prefetch + manual ack + multiple ack.
    let mut b = Connection::open(addr, "guest", "guest")?;
    b.channel_open(1)?;
    b.queue_declare_ok(1, &q("p1"))?;
    for i in 0..5 { b.publish(1, "", &q("p1"), false, format!("p{i}").as_bytes())?; }
    b.queue_declare_ok(1, &q("p1"))?; // round trip: all 5 are enqueued
    b.qos(1, 2)?;
    b.consume(1, &q("p1"), "pc", false)?;
    let first = b.next_event()?;
    let second = b.next_event()?;
    c.check("prefetch window delivers two", (body_of(&first), body_of(&second)), (b"p0".to_vec(), b"p1".to_vec()));
    b.queue_declare(1, &q("p1"), true)?;
    let e = b.next_event()?;
    let held = matches!(e, Event::Method { class: 50, method: 11, .. });
    c.check("no third delivery while window is full", held, true);
    let second_tag = match &second { Event::Deliver { message, .. } => message.delivery_tag, _ => 0 };
    b.ack(1, second_tag, true)?;
    let more: Vec<Vec<u8>> = (0..2).map(|_| b.next_event().map(|e| body_of(&e))).collect::<io::Result<_>>()?;
    c.check("multiple ack opens the window", more, vec![b"p2".to_vec(), b"p3".to_vec()]);

    // nack with requeue -> redelivered; reject without requeue -> dropped.
    let mut n = Connection::open(addr, "guest", "guest")?;
    n.channel_open(1)?;
    n.queue_declare_ok(1, &q("nq"))?;
    n.publish(1, "", &q("nq"), false, b"again")?;
    n.publish(1, "", &q("nq"), false, b"drop")?;
    n.get(1, &q("nq"), false)?;
    let e = n.next_event()?;
    let t1 = match &e { Event::GetOk { message, .. } => message.delivery_tag, _ => 0 };
    n.nack(1, t1, false, true)?;
    n.get(1, &q("nq"), false)?;
    let e = n.next_event()?;
    match &e {
        Event::GetOk { message, .. } => {
            c.check("requeued message comes back first", message.body.clone(), b"again".to_vec());
            c.check("requeued message is marked redelivered", message.redelivered, true);
            n.ack(1, message.delivery_tag, false)?;
        }
        other => c.check("redelivery", format!("{other:?}"), "GetOk".to_string()),
    }
    n.get(1, &q("nq"), false)?;
    let e = n.next_event()?;
    let t3 = match &e { Event::GetOk { message, .. } => message.delivery_tag, _ => 0 };
    n.reject(1, t3, false)?;
    n.get(1, &q("nq"), true)?;
    let e = n.next_event()?;
    c.check("rejected message is gone", matches!(e, Event::Method { class: 60, method: 72, .. }), true);

    // Publisher confirms (acks may be coalesced with `multiple`).
    n.confirm_select(1)?;
    for i in 0..3 { n.publish(1, "", &q("nq"), false, format!("c{i}").as_bytes())?; }
    let mut confirmed = 0u64;
    while confirmed < 3 {
        match n.next_event()? {
            Event::Method { class: 60, method: 80, args, .. } => {
                let mut r = Reader::new(&args);
                let t = r.u64()?;
                let multiple = r.u8()? & 1 == 1;
                if multiple || t == confirmed + 1 { confirmed = t; } else { break; }
            }
            _ => break,
        }
    }
    c.check("publisher confirms cover all publishes", confirmed, 3);

    // Mandatory unroutable publish is returned with 312 NO_ROUTE.
    n.publish(1, "", &q("nowhere"), true, b"lost")?;
    let e = n.next_event()?;
    let code = match &e { Event::Return { code, .. } => *code, _ => 0 };
    c.check("mandatory return code", code, 312);
    c.check("mandatory return body", body_of(&e), b"lost".to_vec());
    // With confirms on, the returned publish is still confirmed.
    let e = n.next_event()?;
    c.check("returned publish still confirmed", matches!(e, Event::Method { class: 60, method: 80, .. }), true);

    // Large body spanning multiple frames.
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    a.queue_declare_ok(1, &q("big"))?;
    a.publish(1, "", &q("big"), false, &big)?;
    a.get(1, &q("big"), true)?;
    c.check("300KB multi-frame body", body_of(&a.next_event()?) == big, true);

    // Cross-connection delivery, and requeue when the consuming channel closes.
    let mut consumer = Connection::open(addr, "guest", "guest")?;
    consumer.channel_open(2)?;
    consumer.queue_declare_ok(2, &q("x1"))?;
    consumer.consume(2, &q("x1"), "xc", false)?;
    a.publish(1, "", &q("x1"), false, b"cross")?;
    let e = consumer.next_event()?;
    c.check("delivered to another connection", body_of(&e), b"cross".to_vec());
    consumer.channel_close(2)?;
    a.get(1, &q("x1"), true)?;
    let e = a.next_event()?;
    let redelivered = match &e { Event::GetOk { message, .. } => message.redelivered, _ => false };
    c.check("unacked message requeued on channel close", (body_of(&e), redelivered), (b"cross".to_vec(), true));

    // Purge and delete report message counts.
    a.queue_declare_ok(1, &q("pd"))?;
    for _ in 0..3 { a.publish(1, "", &q("pd"), false, b"x")?; }
    let mut purge = 0u16.to_be_bytes().to_vec();
    purge.extend(amqp_client::shortstr(&q("pd")));
    purge.push(0);
    a.send_method(1, 50, 30, &purge)?;
    c.check("purge-ok count", Reader::new(&a.expect_method(1, 50, 31)?).u32()?, 3);
    a.publish(1, "", &q("pd"), false, b"y")?;
    let mut del = 0u16.to_be_bytes().to_vec();
    del.extend(amqp_client::shortstr(&q("pd")));
    del.push(0);
    a.send_method(1, 50, 40, &del)?;
    c.check("delete-ok count", Reader::new(&a.expect_method(1, 50, 41)?).u32()?, 1);

    // Channel errors.
    a.ack(1, 999_999, false)?;
    let e = a.next_event()?;
    c.check("ack of unknown delivery tag", close_code(&e).map(|x| x.0), Some(406));
    a.send_method(1, 20, 41, &[])?;
    a.channel_open(1)?;
    a.publish(1, &q("no-such-exchange"), "k", false, b"z")?;
    let e = a.next_event()?;
    c.check("publish to missing exchange", close_code(&e).map(|x| x.0), Some(404));
    a.send_method(1, 20, 41, &[])?;

    // Content frames on channel 0 are a connection error (vector from #11).
    let mut z = Connection::open(addr, "guest", "guest")?;
    let mut header = 60u16.to_be_bytes().to_vec();
    header.extend(0u16.to_be_bytes());
    header.extend(7u64.to_be_bytes());
    header.extend(0u16.to_be_bytes());
    z.send_frame(amqp_client::FRAME_HEADER, 0, &header)?;
    let e = z.next_event()?;
    let code = close_code(&e).map(|x| x.0).unwrap_or(0);
    c.check("content header on channel 0 closes the connection", matches!(e, Event::Method { class: 10, method: 50, .. }) && code >= 500, true);

    // Orderly connection close.
    let closed = a.close().is_ok();
    c.check("connection.close -> close-ok", closed, true);
    for conn in [&mut b, &mut n, &mut consumer] { let _ = conn.close(); }
    Ok(c)
}

fn main() -> ExitCode {
    let Some(addr) = env::args().nth(1) else {
        eprintln!("usage: amqp_conformance HOST:PORT");
        return ExitCode::from(2);
    };
    match run(&addr) {
        Ok(c) => {
            println!("amqp_conformance {addr}: {} passed, {} failed", c.passed, c.failed);
            if c.failed == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        Err(e) => {
            eprintln!("amqp_conformance {addr}: io error: {e}");
            ExitCode::from(2)
        }
    }
}
