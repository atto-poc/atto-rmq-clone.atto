//! Opt-in genuine Atto guest AMQP 0-9-1 preface probe plus a
//! source-byte invariant test. Never substitute the Go reference for the guest.
use atto_rmq_wire_tests::{decode_method, read_frame, PROTOCOL_HEADER};
use std::env;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const GUEST_SOURCE: &str =
    include_str!("../../../examples/native-async-nio-amqp-preface.atto");

struct Guest(Child);

impl Drop for Guest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_guest() -> (Guest, TcpStream) {
    let launcher = env::var_os("ATTO_NATIVE_GUEST_LAUNCHER")
        .expect("set a reviewed real Atto guest launcher with NETWORK,ACTOR_SPAWN");
    let mut guest = Guest(
        Command::new(launcher)
            .arg("examples/native-async-nio-amqp-preface.atto")
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn real Atto guest compiler/runner"),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let stream = loop {
        if let Some(status) = guest.0.try_wait().expect("guest process status") {
            panic!("guest exited before listener readiness: {status}");
        }
        match TcpStream::connect("127.0.0.1:15674") {
            Ok(s) => break s,
            Err(_) => {
                assert!(Instant::now() < deadline, "Atto guest never listened");
                thread::sleep(Duration::from_millis(25));
            }
        }
    };
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    (guest, stream)
}

fn assert_guest_exited(mut guest: Guest) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = guest.0.try_wait().unwrap() {
            assert!(status.success(), "Atto guest terminated with {status}");
            break;
        }
        assert!(Instant::now() < deadline, "Atto guest did not terminate");
        thread::sleep(Duration::from_millis(10));
    }
}

fn assert_closed_without_reply(stream: &mut TcpStream) {
    let mut one_byte = [0u8; 1];
    match stream.read(&mut one_byte) {
        Ok(0) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
            ) => {}
        other => panic!("bad AMQP preface must not receive a reply: {other:?}"),
    }
}

#[test]
fn source_guest_emits_exact_canonical_connection_start_bytes() {
    // Static source check only. The opt-in guest test below proves execution.
    assert!(GUEST_SOURCE.starts_with("use namespace examples;\n"));
    let values: Vec<u8> = GUEST_SOURCE
        .lines()
        .filter_map(|line| line.trim().strip_prefix("start.add("))
        .map(|rest| {
            rest.strip_suffix(");")
                .expect("canonical numeric byte literal")
                .parse::<u8>()
                .expect("valid octet")
        })
        .collect();
    let mut cursor = std::io::Cursor::new(values.as_slice());
    let frame = read_frame(&mut cursor).expect("valid exact AMQP frame");
    assert_eq!(cursor.position() as usize, values.len());
    assert_eq!(frame.kind, 1);
    assert_eq!(frame.channel, 0);
    let (class, operation, args) = decode_method(&frame.payload).unwrap();
    assert_eq!((class, operation), (10, 10));
    assert_eq!(
        args,
        [
            &[0, 9, 0, 0, 0, 0, 0, 0, 0, 5][..],
            b"PLAIN",
            &[0, 0, 0, 5][..],
            b"en_US",
        ]
        .concat()
    );
    assert!(GUEST_SOURCE.contains("8 - header.size"));
    assert!(GUEST_SOURCE.contains("fragment.size == 0"));
}

#[test]
#[ignore = "requires real Java/Truffle Atto guest execution, never a mock server"]
fn real_atto_guest_valid_fragmentation_and_invalid_preface_fail_closed() {
    // All scenarios are in one test to avoid simultaneous binding to port 15674.
    for slices in [&[8usize][..], &[2, 3, 3][..], &[1, 1, 1, 1, 1, 1, 1, 1][..]] {
        let (guest, mut stream) = start_guest();
        let mut sent = 0;
        for &length in slices {
            stream
                .write_all(&PROTOCOL_HEADER[sent..sent + length])
                .unwrap();
            sent += length;
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(sent, PROTOCOL_HEADER.len());
        let response = read_frame(&mut stream).expect("Atto AMQP connection.start");
        assert_eq!(response.kind, 1);
        assert_eq!(response.channel, 0);
        let (class, method, _) = decode_method(&response.payload).unwrap();
        assert_eq!((class, method), (10, 10));
        drop(stream);
        assert_guest_exited(guest);
    }

    // Wrong signature: no method frame must be sent.
    let (guest, mut stream) = start_guest();
    let mut bad = *PROTOCOL_HEADER;
    bad[0] = b'X';
    stream.write_all(&bad).unwrap();
    assert_closed_without_reply(&mut stream);
    drop(stream);
    assert_guest_exited(guest);

    // Premature EOF: never treat a short read as the complete AMQP preface.
    let (guest, mut stream) = start_guest();
    stream.write_all(&PROTOCOL_HEADER[..3]).unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    assert_closed_without_reply(&mut stream);
    drop(stream);
    assert_guest_exited(guest);
}
