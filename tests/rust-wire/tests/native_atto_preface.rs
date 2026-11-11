//! Opt-in, real compiled Atto guest AMQP preface test. No Rust/Go mock.
use atto_rmq_wire_tests::{decode_method, read_frame, PROTOCOL_HEADER};
use std::env;
use std::io::Write;
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct Guest(Child);
impl Drop for Guest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
#[ignore = "requires pinned real Java/Truffle Atto compiler with async NIO and actor mailbox"]
fn native_atto_preface_emits_canonical_amqp_connection_start() {
    let launcher = env::var_os("ATTO_NATIVE_GUEST_LAUNCHER")
        .expect("set a reviewed real Atto guest launcher with NETWORK,ACTOR_SPAWN");
    let mut guest = Guest(
        Command::new(launcher)
            .arg("examples/native-async-nio-amqp-preface.atto")
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn actual Atto guest"),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stream = loop {
        if let Some(status) = guest.0.try_wait().unwrap() {
            panic!("Atto guest exited before listener readiness: {status}");
        }
        match TcpStream::connect("127.0.0.1:15674") {
            Ok(s) => break s,
            Err(_) => {
                assert!(Instant::now() < deadline, "compiled Atto guest never listened");
                thread::sleep(Duration::from_millis(25));
            }
        }
    };
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.write_all(PROTOCOL_HEADER).unwrap();
    let start = read_frame(&mut stream).expect("expected real AMQP method frame from Atto");
    assert_eq!(start.kind, 1);
    assert_eq!(start.channel, 0);
    let (class, operation, args) = decode_method(&start.payload).unwrap();
    assert_eq!((class, operation), (10, 10));
    assert_eq!(args, [
        &[0, 9, 0, 0, 0, 0, 0, 0, 0, 5][..],
        b"PLAIN",
        &[0, 0, 0, 5][..],
        b"en_US",
    ].concat());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = guest.0.try_wait().unwrap() {
            assert!(status.success(), "Atto guest failed: {status}");
            break;
        }
        assert!(Instant::now() < deadline, "Atto guest failed to exit");
        thread::sleep(Duration::from_millis(10));
    }
}
