//! Opt-in acceptance against a *compiled AttoLang broker*, never Go/Rust reference.
//! The production src/main.atto currently fails closed, so this must remain
//! ignored until real namespace actor lowering and NIO mail ABI are integrated.
use atto_rmq_wire_tests::{
    decode_method, empty_table, long, method, read_frame, short, write_frame, Frame,
    PROTOCOL_HEADER,
};
use std::env;
use std::io::Write;
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const SOURCE: &str = include_str!("../../../src/main.atto");
const BOOTSTRAP_PROBE_SOURCE: &str =
    include_str!("../../../examples/native-namespace-return-only.atto");
const SCALAR_CRITICAL_SOURCE: &str =
    include_str!("../../../examples/native-namespace-critical-scalar.atto");
const MULTI_FIELD_CRITICAL_IR_SOURCE: &str =
    include_str!("../../../examples/native-namespace-critical-ir-multifield.atto");
const UNLEASED_SOURCE_SPAWN: &str =
    include_str!("../../../examples/native-namespace-unleased-source-spawn.atto");
const BIND: &str = "127.0.0.1:15679";
const QUEUE: &str = "native.roundtrip";

struct Guest(Child);
impl Drop for Guest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_compiled_guest() -> (Guest, TcpStream) {
    let launcher = env::var("ATTO_NATIVE_BROKER_LAUNCHER")
        .expect("absolute path to a reviewed *real* Atto compiler/guest launcher required");
    assert!(Path::new(&launcher).is_absolute(), "launcher must be absolute");

    // The source-tree pin is independent from the compiler identity pin.
    // A carrier must also verify its compiler SHA against the actual checkout.
    let expected_tree =
        env::var("ATTO_RMQ_EXACT_TREE_SHA").expect("pin the exact checked-out guest tree");
    assert!(
        expected_tree.len() == 40 && expected_tree.bytes().all(|b| b.is_ascii_hexdigit()),
        "expected full 40-hex Git tree"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let git = Command::new("git")
        .args(["rev-parse", "HEAD^{tree}"])
        .current_dir(&root)
        .output()
        .expect("read exact repository tree");
    assert!(git.status.success(), "cannot verify guest tree identity");
    let actual_tree = String::from_utf8(git.stdout).expect("valid Git tree output");
    assert_eq!(actual_tree.trim(), expected_tree, "guest tree does not match pin");

    let mut guest = Guest(
        Command::new(launcher)
            .arg("src/main.atto")
            .env("ATTO_RMQ_BIND_ADDR", BIND)
            .current_dir(root)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start real compiled Atto guest"),
    );
    let deadline = Instant::now() + Duration::from_secs(12);
    let socket = loop {
        if let Some(status) = guest.0.try_wait().expect("guest process status") {
            panic!("Atto guest exited before listening: {status}");
        }
        match TcpStream::connect(BIND) {
            Ok(s) => break s,
            Err(_) => {
                assert!(Instant::now() < deadline, "real Atto broker did not listen");
                thread::sleep(Duration::from_millis(30));
            }
        }
    };
    socket.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
    socket.set_write_timeout(Some(Duration::from_secs(6))).unwrap();
    socket.set_nodelay(true).unwrap();
    (guest, socket)
}

fn send_frame(socket: &mut TcpStream, kind: u8, channel: u16, payload: Vec<u8>) {
    write_frame(socket, &Frame { kind, channel, payload }).unwrap();
}

fn send_method(socket: &mut TcpStream, channel: u16, class: u16, op: u16, args: &[u8]) {
    send_frame(socket, 1, channel, method(class, op, args));
}

fn expect_method(socket: &mut TcpStream, channel: u16, class: u16, op: u16) -> Vec<u8> {
    let frame = read_frame(socket).expect("AMQP response frame from native guest");
    assert_eq!((frame.kind, frame.channel), (1, channel));
    let (actual_class, actual_op, args) = decode_method(&frame.payload).unwrap();
    assert_eq!((actual_class, actual_op), (class, op));
    args.to_vec()
}

fn handshake(socket: &mut TcpStream) {
    socket.write_all(PROTOCOL_HEADER).unwrap();
    expect_method(socket, 0, 10, 10); // connection.start

    let mut start_ok = empty_table().to_vec();
    start_ok.extend(short("PLAIN"));
    start_ok.extend(long(b"\0guest\0guest"));
    start_ok.extend(short("en_US"));
    send_method(socket, 0, 10, 11, &start_ok);
    let tune = expect_method(socket, 0, 10, 30);
    assert!(tune.len() >= 8, "connection.tune must include channel/frame/heartbeat");

    let mut tune_ok = 32u16.to_be_bytes().to_vec();
    tune_ok.extend(131_072u32.to_be_bytes());
    tune_ok.extend(0u16.to_be_bytes());
    send_method(socket, 0, 10, 31, &tune_ok);

    let mut open = short("/");
    open.extend(short(""));
    open.push(0);
    send_method(socket, 0, 10, 40, &open);
    expect_method(socket, 0, 10, 41); // connection.open-ok
}

fn open_and_declare(socket: &mut TcpStream) {
    send_method(socket, 1, 20, 10, &short(""));
    expect_method(socket, 1, 20, 11); // channel.open-ok

    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short(QUEUE));
    args.push(0); // non-durable, non-exclusive, non-auto-delete test queue
    args.extend(empty_table());
    send_method(socket, 1, 50, 10, &args);
    expect_method(socket, 1, 50, 11); // queue.declare-ok
}

fn publish(socket: &mut TcpStream, body: &[u8]) {
    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short("")); // default exchange
    args.extend(short(QUEUE));
    args.push(0);
    send_method(socket, 1, 60, 40, &args);

    let mut header = 60u16.to_be_bytes().to_vec();
    header.extend(0u16.to_be_bytes()); // weight
    header.extend((body.len() as u64).to_be_bytes());
    header.extend(0u16.to_be_bytes()); // no content properties
    send_frame(socket, 2, 1, header);
    send_frame(socket, 3, 1, body.to_vec());
}

fn qos_barrier(socket: &mut TcpStream) {
    let mut args = 0u32.to_be_bytes().to_vec();
    args.extend(0u16.to_be_bytes());
    args.push(0);
    send_method(socket, 1, 60, 10, &args);
    expect_method(socket, 1, 60, 11);
}

fn get_and_ack(socket: &mut TcpStream, expected: &[u8]) {
    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short(QUEUE));
    args.push(0); // manual ACK
    send_method(socket, 1, 60, 70, &args);
    let reply = expect_method(socket, 1, 60, 71); // basic.get-ok, not get-empty
    assert!(reply.len() >= 9, "delivery tag and redelivered bit missing");
    let tag: [u8; 8] = reply[..8].try_into().unwrap();
    assert_eq!(reply[8], 0, "unexpected redelivery in clean roundtrip");

    let header = read_frame(socket).unwrap();
    assert_eq!((header.kind, header.channel), (2, 1));
    assert!(header.payload.len() >= 14);
    assert_eq!(&header.payload[0..2], &60u16.to_be_bytes());
    let size = u64::from_be_bytes(header.payload[4..12].try_into().unwrap());
    assert_eq!(size, expected.len() as u64);
    let mut body = Vec::new();
    while body.len() < expected.len() {
        let fragment = read_frame(socket).unwrap();
        assert_eq!((fragment.kind, fragment.channel), (3, 1));
        assert!(!fragment.payload.is_empty(), "empty body fragment");
        body.extend(fragment.payload);
        assert!(body.len() <= expected.len(), "body exceeds announced size");
    }
    assert_eq!(body, expected, "binary message payload changed");

    let mut ack = tag.to_vec();
    ack.push(0); // multiple=false
    send_method(socket, 1, 60, 80, &ack);
}

fn assert_queue_drained(socket: &mut TcpStream) {
    let mut args = 0u16.to_be_bytes().to_vec();
    args.extend(short(QUEUE));
    args.push(1); // no_ack, but get-empty cannot consume a message
    send_method(socket, 1, 60, 70, &args);
    expect_method(socket, 1, 60, 72); // basic.get-empty
}

#[test]
fn namespaced_return_only_probe_is_not_mistaken_for_a_broker() {
    // Source-only regression: the separate Java funded carrier executes the
    // corresponding byte-identical fixture through ActorRuntime.
    assert_eq!(BOOTSTRAP_PROBE_SOURCE.lines().next(), Some("use namespace foo;"));
    assert!(BOOTSTRAP_PROBE_SOURCE.contains("declare actor Probe;"));
    assert!(BOOTSTRAP_PROBE_SOURCE.contains(
        "external mtd (Probe p) receive(ActorMail<int> mail): void"
    ));
    assert!(!BOOTSTRAP_PROBE_SOURCE.contains("network.listen_async"));
    assert!(!BOOTSTRAP_PROBE_SOURCE.contains("state.write"));
}

#[test]
fn critical_scalar_actor_fixture_is_separate_from_broker_runtime() {
    // This is a source-shape gate, not execution of a native AMQP broker.
    assert_eq!(SCALAR_CRITICAL_SOURCE.lines().next(), Some("use namespace foo;"));
    assert!(SCALAR_CRITICAL_SOURCE.contains("define state on actor Probe as"));
    assert!(SCALAR_CRITICAL_SOURCE.contains("critical mtd (Probe p) add(int delta)"));
    assert!(SCALAR_CRITICAL_SOURCE.contains(
        "p.state.count = p.state.count + delta;"
    ));
    assert!(SCALAR_CRITICAL_SOURCE.contains("p.add(mail.value);"));
    assert!(!SCALAR_CRITICAL_SOURCE.contains("network.listen_async"));
}

#[test]
fn multi_field_critical_ir_fixture_is_not_a_running_broker() {
    // Exact .atto source is independently executed only by the Java
    // ActorRuntime compiler-internal IR carrier, not as a Graal guest broker.
    assert_eq!(
        MULTI_FIELD_CRITICAL_IR_SOURCE.lines().next(),
        Some("use namespace foo;")
    );
    assert!(MULTI_FIELD_CRITICAL_IR_SOURCE.contains("let int received: 0;"));
    assert!(MULTI_FIELD_CRITICAL_IR_SOURCE.contains("let int budget: 10000;"));
    assert!(MULTI_FIELD_CRITICAL_IR_SOURCE.contains("critical mtd (Probe p) add(int delta)"));
    assert!(MULTI_FIELD_CRITICAL_IR_SOURCE.contains("critical mtd (Probe p) debit(int delta)"));
    assert!(MULTI_FIELD_CRITICAL_IR_SOURCE.contains("p.add(mail.value);"));
    assert!(MULTI_FIELD_CRITICAL_IR_SOURCE.contains("p.debit(mail.value);"));
    assert!(!MULTI_FIELD_CRITICAL_IR_SOURCE.contains("network.listen_async"));
}

#[test]
fn unleased_source_spawn_compiler_fixture_is_not_a_native_broker() {
    // This exact .atto file executes only under the *restricted* Java
    // checked source-spawn compiler, not as an AMQP ConnectionActor.
    assert_eq!(UNLEASED_SOURCE_SPAWN.lines().next(), Some("use namespace foo;"));
    assert!(UNLEASED_SOURCE_SPAWN.contains("declare actor Meter;"));
    assert!(UNLEASED_SOURCE_SPAWN.contains("const a = spawn Meter();"));
    assert!(UNLEASED_SOURCE_SPAWN.contains("const b = spawn Meter();"));
    assert!(UNLEASED_SOURCE_SPAWN.contains(
        "for (let i = 0; i < 1000; i = i + 1) do"
    ));
    assert!(UNLEASED_SOURCE_SPAWN.contains("a.send(1);"));
    assert!(UNLEASED_SOURCE_SPAWN.contains("b.send(7);"));
    assert!(UNLEASED_SOURCE_SPAWN.contains("critical mtd (Meter p) add(int delta)"));
    assert!(UNLEASED_SOURCE_SPAWN.contains("return 42;"));
    assert!(!UNLEASED_SOURCE_SPAWN.contains("network.listen_async"));
    assert!(!UNLEASED_SOURCE_SPAWN.contains("ConnectionActor"));
}

#[test]
fn native_broker_source_starts_with_namespace_selector() {
    assert_eq!(SOURCE.lines().next(), Some("use namespace rmq;"));
}

#[test]
#[ignore = "requires compiled namespace actor + async NIO broker, pinned source tree and compiler"]
fn compiled_atto_broker_one_then_1000_binary_message_roundtrips() {
    let (_guest, mut socket) = start_compiled_guest();
    handshake(&mut socket);
    open_and_declare(&mut socket);

    // P0 isolation gate: prove one real guest-owned publish/get/ACK
    // before running the larger 1,000-message fixture.
    let smoke = [0x00u8, 0xff, 0x80, 0x7f];
    publish(&mut socket, &smoke);
    qos_barrier(&mut socket);
    get_and_ack(&mut socket, &smoke);
    qos_barrier(&mut socket);
    assert_queue_drained(&mut socket);

    for i in 0..1000u32 {
        let mut payload = i.to_be_bytes().to_vec();
        payload.extend_from_slice(&[0x00, 0xff, 0x80, 0x7f]);
        publish(&mut socket, &payload);
    }
    qos_barrier(&mut socket);

    for i in 0..1000u32 {
        let mut payload = i.to_be_bytes().to_vec();
        payload.extend_from_slice(&[0x00, 0xff, 0x80, 0x7f]);
        get_and_ack(&mut socket, &payload);
    }
    qos_barrier(&mut socket);
    assert_queue_drained(&mut socket);
}
