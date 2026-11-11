//! Independent Rust TCP client for the **compiled Atto guest**.
//! No host-side broker, mocks, private tokens or cross-actor pointer transfer.
use atto_rmq_wire_tests::{decode_method, read_frame, PROTOCOL_HEADER};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

fn connect_guest(port: u16) -> io::Result<TcpStream> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut socket = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(s) => break s,
            Err(err) => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("compiled Atto guest did not listen: {err}"),
                    ));
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    };
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(socket)
}

fn valid_preface(mut socket: TcpStream) -> io::Result<()> {
    for byte in PROTOCOL_HEADER {
        socket.write_all(&[*byte])?;
        thread::sleep(Duration::from_millis(10));
    }
    let frame = read_frame(&mut socket)?;
    if frame.kind != 1 || frame.channel != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Atto guest returned non-method or nonzero-channel frame",
        ));
    }
    let (class, method, args) = decode_method(&frame.payload)?;
    if (class, method) != (10, 10) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Atto guest returned wrong AMQP class/method",
        ));
    }
    let expected = [
        &[0, 9, 0, 0, 0, 0, 0, 0, 0, 5][..],
        b"PLAIN",
        &[0, 0, 0, 5][..],
        b"en_US",
    ]
    .concat();
    if args != expected.as_slice() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Atto guest returned noncanonical connection.start arguments",
        ));
    }
    let mut extra = [0u8; 1];
    if socket.read(&mut extra)? != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "preface-only guest unexpectedly emitted extra protocol frames",
        ));
    }
    println!("REAL_ATTO_RUST_CLIENT_PREFACE=PASS");
    Ok(())
}

fn reject_preface(mut socket: TcpStream, bytes: &[u8], label: &str) -> io::Result<()> {
    socket.write_all(bytes)?;
    socket.shutdown(Shutdown::Write)?;
    let mut buffer = [0u8; 1];
    match socket.read(&mut buffer) {
        Ok(0) => {
            println!("REAL_ATTO_RUST_CLIENT_{label}=PASS");
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {
            // Peer may send RST on close; JUnit independently requires the
            // guest process to exit normally (not crash).
            println!("REAL_ATTO_RUST_CLIENT_{label}=PASS");
            Ok(())
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "malformed AMQP preface received unsolicited response",
        )),
        Err(err) => Err(err),
    }
}

fn main() -> io::Result<()> {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "valid".to_string());
    let port = std::env::var("ATTO_RMQ_PROBE_PORT")
        .unwrap_or_else(|_| "15674".to_string())
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid test port"))?;
    if port == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "port zero is invalid"));
    }
    let socket = connect_guest(port)?;
    match mode.as_str() {
        "valid" => valid_preface(socket),
        "wrong-version" => {
            reject_preface(socket, b"AMQP\x00\x00\x09\x00", "WRONG_VERSION")
        }
        "short-eof" => reject_preface(socket, b"AMQ", "TRUNCATED_EOF"),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "unknown probe mode")),
    }
}
