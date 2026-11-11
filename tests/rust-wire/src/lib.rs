//! Independent AMQP 0-9-1 test framing codec; not a production broker.
use std::io::{self, Read, Write};
pub const MAX_FRAME_SIZE: usize = 131_072;
pub const FRAME_END: u8 = 0xCE;
pub const PROTOCOL_HEADER: &[u8; 8] = b"AMQP\x00\x00\x09\x01";
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub channel: u16,
    pub payload: Vec<u8>,
}
pub fn encode_frame(frame: &Frame) -> io::Result<Vec<u8>> {
    if frame.payload.len() > MAX_FRAME_SIZE - 8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "oversized frame",
        ));
    }
    let mut out = Vec::with_capacity(frame.payload.len() + 8);
    out.push(frame.kind);
    out.extend_from_slice(&frame.channel.to_be_bytes());
    out.extend_from_slice(&(frame.payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&frame.payload);
    out.push(FRAME_END);
    Ok(out)
}
pub fn write_frame<W: Write>(writer: &mut W, frame: &Frame) -> io::Result<()> {
    writer.write_all(&encode_frame(frame)?)
}
pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Frame> {
    let mut hdr = [0u8; 7];
    reader.read_exact(&mut hdr)?;
    let size = u32::from_be_bytes(hdr[3..7].try_into().unwrap()) as usize;
    if size > MAX_FRAME_SIZE - 8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized frame",
        ));
    }
    let mut payload = vec![0; size + 1];
    reader.read_exact(&mut payload)?;
    if payload.pop() != Some(FRAME_END) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad terminator"));
    }
    Ok(Frame {
        kind: hdr[0],
        channel: u16::from_be_bytes(hdr[1..3].try_into().unwrap()),
        payload,
    })
}
pub fn method(class: u16, operation: u16, args: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + args.len());
    out.extend_from_slice(&class.to_be_bytes());
    out.extend_from_slice(&operation.to_be_bytes());
    out.extend_from_slice(args);
    out
}
pub fn decode_method(payload: &[u8]) -> io::Result<(u16, u16, &[u8])> {
    if payload.len() < 4 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "short method"));
    }
    Ok((
        u16::from_be_bytes(payload[0..2].try_into().unwrap()),
        u16::from_be_bytes(payload[2..4].try_into().unwrap()),
        &payload[4..],
    ))
}
pub fn short(v: &str) -> Vec<u8> {
    assert!(v.len() <= 255);
    let mut out = vec![v.len() as u8];
    out.extend_from_slice(v.as_bytes());
    out
}
pub fn long(v: &[u8]) -> Vec<u8> {
    let mut out = (v.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(v);
    out
}
pub fn empty_table() -> [u8; 4] {
    0u32.to_be_bytes()
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn boundaries() {
        for n in [0, 1, 4, 127, 128, 4096, MAX_FRAME_SIZE - 8] {
            let sent = Frame {
                kind: 3,
                channel: 31,
                payload: vec![0xA5; n],
            };
            let got = read_frame(&mut Cursor::new(encode_frame(&sent).unwrap())).unwrap();
            assert_eq!(sent, got);
        }
        assert!(encode_frame(&Frame {
            kind: 3,
            channel: 1,
            payload: vec![0; MAX_FRAME_SIZE - 7]
        })
        .is_err());
    }
    #[test]
    fn malformed_and_truncated() {
        let good = encode_frame(&Frame {
            kind: 1,
            channel: 1,
            payload: method(20, 10, &short("")),
        })
        .unwrap();
        for len in 0..good.len() {
            assert!(read_frame(&mut Cursor::new(&good[..len])).is_err());
        }
        let mut bad = good.clone();
        *bad.last_mut().unwrap() = 0;
        assert!(read_frame(&mut Cursor::new(bad)).is_err());
        let mut huge = good;
        huge[3..7].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(read_frame(&mut Cursor::new(huge)).is_err());
    }
    #[test]
    fn deterministic_mutations_never_overallocate() {
        let mut x: u64 = 0xA770B002026;
        for _ in 0..3000 {
            let mut payload = [0u8; 32];
            for b in &mut payload {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = x as u8;
            }
            let _ = read_frame(&mut Cursor::new(payload));
        }
    }
}
