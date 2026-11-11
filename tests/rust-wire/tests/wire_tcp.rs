//! Executable black-box tests against the loopback-only reference broker.
//! These do not prove AttoLang native actor execution, disk durability or Raft.
use atto_rmq_wire_tests::{
    decode_method, empty_table, encode_frame, long, method, read_frame, short, write_frame, Frame,
    PROTOCOL_HEADER,
};
use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server {
    child: Child,
    address: String,
}

impl Server {
    fn launch() -> Self {
        let binary = env::var("ATTO_RMQ_REFERENCE_BIN")
            .expect("build the Go reference and set ATTO_RMQ_REFERENCE_BIN");
        let mut child = Command::new(binary)
            .args(["-listen", "127.0.0.1:0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn AMQP reference");
        let mut line = String::new();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        reader
            .read_line(&mut line)
            .expect("read listener readiness");
        let address = line
            .trim()
            .strip_prefix("AMQP_LISTEN=")
            .expect("Go server did not report listener readiness")
            .to_owned();
        Self { child, address }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Client {
    stream: TcpStream,
    frame_max: usize,
}

impl Client {
    fn raw(address: &str) -> Self {
        let stream = TcpStream::connect(address).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream.set_nodelay(true).unwrap();
        Self {
            stream,
            frame_max: 131_072,
        }
    }

    fn new(address: &str) -> Self {
        Self::with_frame_max(address, 131_072)
    }

    fn with_frame_max(address: &str, frame_max: u32) -> Self {
        let mut client = Self::raw(address);
        client.frame_max = frame_max as usize;
        client.stream.write_all(PROTOCOL_HEADER).unwrap();
        client.expect(0, 10, 10);
        let mut start = empty_table().to_vec();
        start.extend(short("PLAIN"));
        start.extend(long(b"\0guest\0guest"));
        start.extend(short("en_US"));
        client.send_method(0, 10, 11, &start);
        client.expect(0, 10, 30);
        let mut tune = 32u16.to_be_bytes().to_vec();
        tune.extend(frame_max.to_be_bytes());
        tune.extend(0u16.to_be_bytes());
        client.send_method(0, 10, 31, &tune);
        let mut open = short("/");
        open.extend(short(""));
        open.push(0);
        client.send_method(0, 10, 40, &open);
        client.expect(0, 10, 41);
        client
    }

    fn send_frame(&mut self, kind: u8, channel: u16, payload: &[u8]) {
        write_frame(
            &mut self.stream,
            &Frame {
                kind,
                channel,
                payload: payload.to_vec(),
            },
        )
        .unwrap();
    }

    fn send_method(&mut self, channel: u16, class: u16, operation: u16, args: &[u8]) {
        self.send_frame(1, channel, &method(class, operation, args));
    }

    fn recv(&mut self) -> Frame {
        let response = read_frame(&mut self.stream).expect("read response");
        assert!(
            response.payload.len() + 8 <= self.frame_max,
            "server violated negotiated frame_max"
        );
        response
    }

    fn expect(&mut self, channel: u16, class: u16, operation: u16) -> Vec<u8> {
        let frame = self.recv();
        assert_eq!(frame.channel, channel);
        assert_eq!(frame.kind, 1);
        let (got_class, got_op, params) = decode_method(&frame.payload).unwrap();
        assert_eq!((got_class, got_op), (class, operation));
        params.to_vec()
    }

    fn expect_disconnect(&mut self) {
        let mut byte = [0u8; 1];
        match self.stream.read(&mut byte) {
            Ok(0) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                ) => {}
            other => panic!("expected fail-closed TCP disconnect, got {other:?}"),
        }
    }

    fn open_channel(&mut self, channel: u16) {
        self.send_method(channel, 20, 10, &short(""));
        self.expect(channel, 20, 11);
    }

    fn declare_queue(&mut self, channel: u16, queue: &str, flags: u8) {
        let mut params = 0u16.to_be_bytes().to_vec();
        params.extend(short(queue));
        params.push(flags);
        params.extend(empty_table());
        self.send_method(channel, 50, 10, &params);
        self.expect(channel, 50, 11);
    }

    fn publish(&mut self, channel: u16, queue: &str, payload: &[u8], props: &[u8]) {
        let mut params = 0u16.to_be_bytes().to_vec();
        params.extend(short(""));
        params.extend(short(queue));
        params.push(0);
        self.send_method(channel, 60, 40, &params);
        let mut header = 60u16.to_be_bytes().to_vec();
        header.extend(0u16.to_be_bytes());
        header.extend((payload.len() as u64).to_be_bytes());
        header.extend(props);
        self.send_frame(2, channel, &header);
        for fragment in payload.chunks(self.frame_max - 8) {
            self.send_frame(3, channel, fragment);
        }
    }

    fn qos_barrier(&mut self, channel: u16) {
        let mut params = 0u32.to_be_bytes().to_vec();
        params.extend(0u16.to_be_bytes());
        params.push(0);
        self.send_method(channel, 60, 10, &params);
        self.expect(channel, 60, 11);
    }

    fn get(&mut self, channel: u16, queue: &str, no_ack: bool) -> Option<(u64, bool, Vec<u8>)> {
        let mut params = 0u16.to_be_bytes().to_vec();
        params.extend(short(queue));
        params.push(u8::from(no_ack));
        self.send_method(channel, 60, 70, &params);
        let first = self.recv();
        let (class, operation, params) = decode_method(&first.payload).unwrap();
        assert_eq!(first.channel, channel);
        assert_eq!(class, 60);
        if operation == 72 {
            return None;
        }
        assert_eq!(operation, 71);
        assert!(params.len() >= 9);
        let delivery_tag = u64::from_be_bytes(params[0..8].try_into().unwrap());
        let redelivered = params[8] != 0;
        let header = self.recv();
        assert_eq!(header.kind, 2);
        assert_eq!(header.channel, channel);
        assert!(header.payload.len() >= 14);
        let body_size = u64::from_be_bytes(header.payload[4..12].try_into().unwrap()) as usize;
        let mut body = Vec::new();
        while body.len() < body_size {
            let fragment = self.recv();
            assert_eq!(fragment.kind, 3);
            assert_eq!(fragment.channel, channel);
            assert!(!fragment.payload.is_empty());
            body.extend(fragment.payload);
        }
        assert_eq!(body.len(), body_size);
        Some((delivery_tag, redelivered, body))
    }
}

fn reply_code(params: &[u8]) -> u16 {
    assert!(params.len() >= 2);
    u16::from_be_bytes(params[0..2].try_into().unwrap())
}

#[test]
fn actual_tcp_publish_get_channel_isolation_and_redelivery() {
    let server = Server::launch();
    let mut c = Client::new(&server.address);
    c.open_channel(1);
    c.open_channel(2);
    c.declare_queue(1, "rust.jobs", 0);
    c.publish(1, "rust.jobs", b"work-item", &[0, 0]);
    c.qos_barrier(1);
    let (tag, redelivered, body) = c.get(1, "rust.jobs", false).expect("first delivery");
    assert!(!redelivered);
    assert_eq!(body, b"work-item");
    c.send_method(2, 60, 80, &[tag.to_be_bytes().as_slice(), &[0]].concat());
    assert_eq!(reply_code(&c.expect(2, 20, 40)), 406);
    c.send_method(2, 20, 41, &[]);
    c.send_method(1, 60, 90, &[tag.to_be_bytes().as_slice(), &[1]].concat());
    let (tag2, redelivered, body) = c.get(1, "rust.jobs", false).expect("requeued");
    assert_ne!(tag2, tag);
    assert!(redelivered);
    assert_eq!(body, b"work-item");
    c.send_method(1, 60, 80, &[tag2.to_be_bytes().as_slice(), &[0]].concat());
    c.qos_barrier(1);
    assert!(c.get(1, "rust.jobs", true).is_none());
}

#[test]
fn duplicate_consumer_tag_fails_closed_without_killing_tcp_connection() {
    let server = Server::launch();
    let mut c = Client::new(&server.address);
    c.open_channel(1);
    c.declare_queue(1, "rust.consumers", 0);
    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short("rust.consumers"));
    args.extend(short("dupe"));
    args.push(0);
    args.extend(empty_table());
    c.send_method(1, 60, 20, &args);
    assert_eq!(c.expect(1, 60, 21), short("dupe"));
    c.send_method(1, 60, 20, &args);
    assert_eq!(reply_code(&c.expect(1, 20, 40)), 406);
    c.send_method(1, 20, 41, &[]);
    c.open_channel(2);
    c.declare_queue(2, "rust.consumers", 1);
}

#[test]
fn invalid_reserved_flags_and_durable_queues_rejected() {
    let server = Server::launch();
    let mut c = Client::new(&server.address);
    c.open_channel(1);
    c.declare_queue(1, "rust.volatile", 0);
    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short("rust.volatile"));
    args.push(0x80);
    c.send_method(1, 60, 70, &args);
    assert_eq!(reply_code(&c.expect(1, 20, 40)), 540);
    c.send_method(1, 20, 41, &[]);
    c.open_channel(2);
    let mut durable = 0u16.to_be_bytes().to_vec();
    durable.extend(short("rust.durable"));
    durable.push(2);
    durable.extend(empty_table());
    c.send_method(2, 50, 10, &durable);
    assert_eq!(reply_code(&c.expect(2, 20, 40)), 540);
}

#[test]
fn valid_basic_properties_roundtrip_and_invalid_continuation_rejected() {
    let server = Server::launch();
    let mut c = Client::new(&server.address);
    c.open_channel(1);
    c.declare_queue(1, "rust.props", 0);
    let mut props = 0x9000u16.to_be_bytes().to_vec(); // content-type and delivery-mode
    props.extend(short("text/plain"));
    props.push(1);
    c.publish(1, "rust.props", b"body", &props);
    c.qos_barrier(1);
    let (_, _, body) = c.get(1, "rust.props", true).expect("valid header accepted");
    assert_eq!(body, b"body");
    c.publish(1, "rust.props", b"", &[0, 1]); // continuation bit is forbidden
    c.expect_disconnect();
    let mut next = Client::new(&server.address);
    next.open_channel(1);
    assert!(next.get(1, "rust.props", true).is_none());
}

#[test]
fn random_malformed_tcp_frames_close_instead_of_crashing_broker() {
    let server = Server::launch();
    let variants: Vec<Vec<u8>> = vec![
        vec![99, 0, 1, 0, 0, 0, 0, 0xCE],           // unsupported frame type
        vec![8, 0, 1, 0, 0, 0, 0, 0xCE],            // heartbeat on nonzero channel
        vec![3, 0, 1, 0, 2, 0, 0],                  // size > negotiated frame limit
        vec![1, 0, 1, 0, 0, 0, 4, 0, 20, 0, 10, 0], // corrupt frame end
    ];
    for (index, payload) in variants.iter().enumerate() {
        let mut c = Client::new(&server.address);
        c.open_channel(1);
        c.stream.write_all(payload).unwrap();
        c.expect_disconnect();
        let mut healthy = Client::new(&server.address);
        healthy.open_channel(1);
        healthy.declare_queue(1, &format!("rust.after-fuzz-{index}"), 0);
    }
}

#[test]
fn malformed_login_and_large_message_are_rejected() {
    let server = Server::launch();
    let mut raw = Client::raw(&server.address);
    raw.stream.write_all(PROTOCOL_HEADER).unwrap();
    raw.expect(0, 10, 10);
    let mut start = empty_table().to_vec();
    start.extend(short("PLAIN"));
    start.extend(long(b"\0guest\0wrong-password"));
    start.extend(short("en_US"));
    raw.send_method(0, 10, 11, &start);
    raw.expect_disconnect();

    let mut client = Client::new(&server.address);
    client.open_channel(1);
    client.declare_queue(1, "rust.size", 0);
    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short(""));
    args.extend(short("rust.size"));
    args.push(0);
    client.send_method(1, 60, 40, &args);
    let mut header = 60u16.to_be_bytes().to_vec();
    header.extend(0u16.to_be_bytes());
    header.extend(((4 << 20) + 1u64).to_be_bytes());
    header.extend([0, 0]);
    client.send_frame(2, 1, &header);
    client.expect_disconnect();
}

#[test]
fn external_bind_is_denied_for_reference_without_tls_or_authorization() {
    let binary = env::var("ATTO_RMQ_REFERENCE_BIN").unwrap();
    let result = Command::new(binary)
        .args(["-listen", "0.0.0.0:0"])
        .output()
        .expect("run bind guard");
    assert!(
        !result.status.success(),
        "reference must never bind publicly"
    );
}

#[test]
fn rust_wire_fixture_encodes_published_frames_with_valid_terminator() {
    let payload = encode_frame(&Frame {
        kind: 1,
        channel: 7,
        payload: method(20, 10, &short("")),
    })
    .unwrap();
    assert_eq!(payload.last(), Some(&0xCE));
}

#[test]
fn queue_byte_limit_returns_channel_error_without_false_confirm() {
    let server = Server::launch();
    let mut c = Client::new(&server.address);
    c.stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    c.stream
        .set_write_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    c.open_channel(1);
    c.declare_queue(1, "rust.byte-limit", 0);
    c.send_method(1, 85, 10, &[0]);
    c.expect(1, 85, 11);
    let body = vec![0x5A; 4 << 20];
    for expected in 1..=4u64 {
        c.publish(1, "rust.byte-limit", &body, &[0, 0]);
        let params = c.expect(1, 60, 80);
        assert_eq!(
            u64::from_be_bytes(params[0..8].try_into().unwrap()),
            expected
        );
    }
    c.publish(1, "rust.byte-limit", &body, &[0, 0]);
    let params = c.expect(1, 20, 40);
    assert_eq!(
        reply_code(&params),
        506,
        "over-limit publish must be rejected"
    );
}

#[test]
fn topic_bindings_match_without_duplicate_queue_delivery() {
    let server = Server::launch();
    let mut c = Client::new(&server.address);
    c.open_channel(1);
    c.declare_queue(1, "rust.topic.one", 0);
    c.declare_queue(1, "rust.topic.two", 0);
    let mut exchange_args = 0u16.to_be_bytes().to_vec();
    exchange_args.extend(short("rust.audit.topic"));
    exchange_args.extend(short("topic"));
    exchange_args.push(0);
    exchange_args.extend(empty_table());
    c.send_method(1, 40, 10, &exchange_args);
    c.expect(1, 40, 11);
    for (queue, pattern) in [
        ("rust.topic.one", "a.*.c"),
        ("rust.topic.two", "a.#"),
        ("rust.topic.two", "a.#"),
    ] {
        let mut args = 0u16.to_be_bytes().to_vec();
        args.extend(short(queue));
        args.extend(short("rust.audit.topic"));
        args.extend(short(pattern));
        args.push(0);
        args.extend(empty_table());
        c.send_method(1, 50, 20, &args);
        c.expect(1, 50, 21);
    }
    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short("rust.audit.topic"));
    args.extend(short("a.b.c"));
    args.push(0);
    c.send_method(1, 60, 40, &args);
    let mut header = 60u16.to_be_bytes().to_vec();
    header.extend(0u16.to_be_bytes());
    header.extend(1u64.to_be_bytes());
    header.extend([0, 0]);
    c.send_frame(2, 1, &header);
    c.send_frame(3, 1, b"t");
    c.qos_barrier(1);
    assert_eq!(c.get(1, "rust.topic.one", true).unwrap().2, b"t");
    assert_eq!(c.get(1, "rust.topic.two", true).unwrap().2, b"t");
    assert!(c.get(1, "rust.topic.two", true).is_none());
}

#[test]
fn negotiated_small_frames_are_chunked_both_directions() {
    let server = Server::launch();
    let mut c = Client::with_frame_max(&server.address, 4096);
    c.open_channel(1);
    c.declare_queue(1, "rust.small-frames", 0);
    let body = vec![0x3C; 16_001];
    c.publish(1, "rust.small-frames", &body, &[0, 0]);
    c.qos_barrier(1);
    let (_, _, received) = c.get(1, "rust.small-frames", true).unwrap();
    assert_eq!(body, received);
}

#[test]
fn negotiated_small_frame_limit_is_enforced_on_ingress() {
    let server = Server::launch();
    let mut c = Client::with_frame_max(&server.address, 4096);
    c.open_channel(1);
    c.send_frame(1, 1, &vec![0; 4090]); // length + AMQP framing exceeds 4096
    c.expect_disconnect();
}

#[test]
fn a_closing_channel_cannot_reopen_until_close_ok() {
    let server = Server::launch();
    let mut c = Client::new(&server.address);
    c.open_channel(1);
    c.send_method(1, 60, 70, &[0, 0, 1, b'q', 0x80]); // reserved basic.get flag
    assert_eq!(reply_code(&c.expect(1, 20, 40)), 540);
    c.send_method(1, 20, 10, &short("")); // no channel.close-ok yet
    c.expect_disconnect();

    let mut recovered = Client::new(&server.address);
    recovered.open_channel(1);
    recovered.send_method(1, 60, 70, &[0, 0, 1, b'q', 0x80]);
    assert_eq!(reply_code(&recovered.expect(1, 20, 40)), 540);
    recovered.send_method(1, 20, 41, &[]);
    recovered.open_channel(1);
}

#[test]
fn exclusive_queue_removal_also_removes_binding_before_name_reuse() {
    let server = Server::launch();
    let mut owner = Client::new(&server.address);
    owner.open_channel(1);
    owner.declare_queue(1, "rust.exclusive-reused", 4);

    let mut exchange = 0u16.to_be_bytes().to_vec();
    exchange.extend(short("rust.exclusive-exchange"));
    exchange.extend(short("direct"));
    exchange.push(0);
    exchange.extend(empty_table());
    owner.send_method(1, 40, 10, &exchange);
    owner.expect(1, 40, 11);

    let mut bind = 0u16.to_be_bytes().to_vec();
    bind.extend(short("rust.exclusive-reused"));
    bind.extend(short("rust.exclusive-exchange"));
    bind.extend(short("special"));
    bind.push(0);
    bind.extend(empty_table());
    owner.send_method(1, 50, 20, &bind);
    owner.expect(1, 50, 21);

    let mut goodbye = 200u16.to_be_bytes().to_vec();
    goodbye.extend(short("bye"));
    goodbye.extend(0u16.to_be_bytes());
    goodbye.extend(0u16.to_be_bytes());
    owner.send_method(0, 10, 50, &goodbye);
    owner.expect(0, 10, 51);
    drop(owner);

    let mut successor = None;
    for _ in 0..25 {
        let mut candidate = Client::new(&server.address);
        candidate.open_channel(1);
        let mut declare = 0u16.to_be_bytes().to_vec();
        declare.extend(short("rust.exclusive-reused"));
        declare.push(0);
        declare.extend(empty_table());
        candidate.send_method(1, 50, 10, &declare);
        let response = candidate.recv();
        let (class, op, _) = decode_method(&response.payload).unwrap();
        if (class, op) == (50, 11) {
            successor = Some(candidate);
            break;
        }
        assert_eq!((class, op), (20, 40));
        drop(candidate);
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut c = successor.expect("exclusive queue owner cleanup never completed");
    let mut publish = 0u16.to_be_bytes().to_vec();
    publish.extend(short("rust.exclusive-exchange"));
    publish.extend(short("special"));
    publish.push(0);
    c.send_method(1, 60, 40, &publish);
    let mut header = 60u16.to_be_bytes().to_vec();
    header.extend(0u16.to_be_bytes());
    header.extend(4u64.to_be_bytes());
    header.extend([0, 0]);
    c.send_frame(2, 1, &header);
    c.send_frame(3, 1, b"data");
    c.qos_barrier(1);
    assert!(
        c.get(1, "rust.exclusive-reused", true).is_none(),
        "new queue inherited a stale binding from an exclusive deleted queue"
    );
}
