//! Real TCP probe for the **compiled Atto guest** AMQP preface.
//! This program is a CLIENT, never a broker/mock/fake server.
//! The guest must already be executing on 127.0.0.1:15674.
use atto_rmq_wire_tests::{decode_method, read_frame, PROTOCOL_HEADER};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

fn main() -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut socket = loop {
        match TcpStream::connect("127.0.0.1:15674") {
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

    // A TCP client may split this octet sequence on any byte boundary.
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
            "Atto guest returned noncanonical AMQP connection.start arguments",
        ));
    }
    // This experimental guest is single-shot and must close after start.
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
