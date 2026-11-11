//! Pure Rust std thread-per-connection AMQP preface comparator, not a broker.
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
const HEADER: [u8; 8] = *b"AMQP\x00\x00\x09\x01";
const START: [u8; 36] = [1, 0, 0, 0, 0, 0, 28, 0, 10, 0, 10, 0, 9, 0, 0, 0, 0, 0, 0, 0, 5, 80, 76, 65, 73, 78, 0, 0, 0, 5, 101, 110, 95, 85, 83, 206];
fn handle(mut socket: TcpStream) -> io::Result<()> {
    let mut header = [0u8; 8];
    socket.read_exact(&mut header)?;
    if header != HEADER {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "AMQP preface"));
    }
    socket.write_all(&START)?;
    socket.flush()?;
    Ok(())
}
fn main() -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 15679))?;
    for _ in 0..450 {
        let (stream, _) = listener.accept()?;
        thread::spawn(move || handle(stream))
            .join()
            .map_err(|_| io::Error::other("worker panic"))??;
    }
    Ok(())
}
