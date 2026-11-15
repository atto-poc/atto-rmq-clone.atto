//! Minimal std-only AMQP 0-9-1 client used by the conformance and load tools.
//! It speaks exactly the wire protocol; it has no knowledge of either broker.
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub const FRAME_METHOD: u8 = 1;
pub const FRAME_HEADER: u8 = 2;
pub const FRAME_BODY: u8 = 3;
pub const FRAME_HEARTBEAT: u8 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub channel: u16,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub delivery_tag: u64,
    pub redelivered: bool,
    pub exchange: String,
    pub routing_key: String,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// Anything the broker can send that a test may wait for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Method { channel: u16, class: u16, method: u16, args: Vec<u8> },
    Deliver { channel: u16, tag: String, message: Message },
    GetOk { channel: u16, message_count: u32, message: Message },
    Return { channel: u16, code: u16, message: Message },
}

pub fn bad(msg: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, msg.to_string()) }

pub fn shortstr(s: &str) -> Vec<u8> {
    let mut v = vec![s.len() as u8];
    v.extend_from_slice(s.as_bytes());
    v
}

pub fn longstr(b: &[u8]) -> Vec<u8> {
    let mut v = (b.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(b);
    v
}

pub struct Reader<'a> { pub buf: &'a [u8], pub at: usize }

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self { Reader { buf, at: 0 } }
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.at + n > self.buf.len() { return Err(bad("truncated method arguments")); }
        let out = &self.buf[self.at..self.at + n];
        self.at += n;
        Ok(out)
    }
    pub fn u8(&mut self) -> io::Result<u8> { Ok(self.take(1)?[0]) }
    pub fn u16(&mut self) -> io::Result<u16> { Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap())) }
    pub fn u32(&mut self) -> io::Result<u32> { Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap())) }
    pub fn u64(&mut self) -> io::Result<u64> { Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap())) }
    pub fn shortstr(&mut self) -> io::Result<String> {
        let n = self.u8()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    pub fn longstr(&mut self) -> io::Result<Vec<u8>> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
}

pub struct Connection {
    pub stream: TcpStream,
    pub frame_max: u32,
    pub server_mechanisms: String,
    pub server_version: (u8, u8),
}

impl Connection {
    /// Full handshake with PLAIN credentials; returns after connection.open-ok.
    pub fn open(addr: &str, user: &str, pass: &str) -> io::Result<Connection> {
        let mut c = Connection::raw(addr)?;
        c.stream.write_all(b"AMQP\x00\x00\x09\x01")?;
        let start = c.expect_method(0, 10, 10)?;
        let mut r = Reader::new(&start);
        c.server_version = (r.u8()?, r.u8()?);
        r.longstr()?; // server-properties
        c.server_mechanisms = String::from_utf8_lossy(&r.longstr()?).into_owned();
        let mut caps = Vec::new();
        caps.extend(shortstr("authentication_failure_close"));
        caps.push(b't');
        caps.push(1);
        let mut props = Vec::new();
        props.extend(shortstr("capabilities"));
        props.push(b'F');
        props.extend(longstr(&caps));
        let mut args = longstr(&props);
        args.extend(shortstr("PLAIN"));
        let mut response = vec![0u8];
        response.extend_from_slice(user.as_bytes());
        response.push(0);
        response.extend_from_slice(pass.as_bytes());
        args.extend(longstr(&response));
        args.extend(shortstr("en_US"));
        c.send_method(0, 10, 11, &args)?;
        let tune = c.expect_method(0, 10, 30)?;
        let mut r = Reader::new(&tune);
        let channel_max = r.u16()?;
        let frame_max = r.u32()?;
        r.u16()?;
        c.frame_max = if frame_max == 0 { 131072 } else { frame_max.min(131072) };
        let mut ok = channel_max.to_be_bytes().to_vec();
        ok.extend(c.frame_max.to_be_bytes());
        ok.extend(0u16.to_be_bytes());
        c.send_method(0, 10, 31, &ok)?;
        let mut open = shortstr("/");
        open.extend(shortstr(""));
        open.push(0);
        c.send_method(0, 10, 40, &open)?;
        c.expect_method(0, 10, 41)?;
        Ok(c)
    }

    pub fn raw(addr: &str) -> io::Result<Connection> {
        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_nodelay(true)?;
        Ok(Connection { stream, frame_max: 131072, server_mechanisms: String::new(), server_version: (0, 0) })
    }

    pub fn send_frame(&mut self, kind: u8, channel: u16, payload: &[u8]) -> io::Result<()> {
        let mut f = vec![kind];
        f.extend(channel.to_be_bytes());
        f.extend((payload.len() as u32).to_be_bytes());
        f.extend_from_slice(payload);
        f.push(0xCE);
        self.stream.write_all(&f)
    }

    pub fn send_method(&mut self, channel: u16, class: u16, method: u16, args: &[u8]) -> io::Result<()> {
        let mut p = class.to_be_bytes().to_vec();
        p.extend(method.to_be_bytes());
        p.extend_from_slice(args);
        self.send_frame(FRAME_METHOD, channel, &p)
    }

    pub fn read_frame(&mut self) -> io::Result<Frame> {
        let mut head = [0u8; 7];
        self.stream.read_exact(&mut head)?;
        let size = u32::from_be_bytes(head[3..7].try_into().unwrap()) as usize;
        let mut payload = vec![0u8; size + 1];
        self.stream.read_exact(&mut payload)?;
        if payload[size] != 0xCE { return Err(bad("bad frame end")); }
        payload.truncate(size);
        Ok(Frame { kind: head[0], channel: u16::from_be_bytes([head[1], head[2]]), payload })
    }

    /// Next non-heartbeat event, assembling content for deliver/get-ok/return.
    pub fn next_event(&mut self) -> io::Result<Event> {
        loop {
            let f = self.read_frame()?;
            if f.kind == FRAME_HEARTBEAT { continue; }
            if f.kind != FRAME_METHOD { return Err(bad("expected a method frame")); }
            let mut r = Reader::new(&f.payload);
            let class = r.u16()?;
            let method = r.u16()?;
            let args = f.payload[4..].to_vec();
            match (class, method) {
                (60, 60) => {
                    let tag = r.shortstr()?;
                    let delivery_tag = r.u64()?;
                    let redelivered = r.u8()? & 1 == 1;
                    let exchange = r.shortstr()?;
                    let routing_key = r.shortstr()?;
                    let (content_type, body) = self.read_content(f.channel)?;
                    return Ok(Event::Deliver { channel: f.channel, tag, message: Message { delivery_tag, redelivered, exchange, routing_key, content_type, body } });
                }
                (60, 71) => {
                    let delivery_tag = r.u64()?;
                    let redelivered = r.u8()? & 1 == 1;
                    let exchange = r.shortstr()?;
                    let routing_key = r.shortstr()?;
                    let message_count = r.u32()?;
                    let (content_type, body) = self.read_content(f.channel)?;
                    return Ok(Event::GetOk { channel: f.channel, message_count, message: Message { delivery_tag, redelivered, exchange, routing_key, content_type, body } });
                }
                (60, 50) => {
                    let code = r.u16()?;
                    r.shortstr()?;
                    let exchange = r.shortstr()?;
                    let routing_key = r.shortstr()?;
                    let (content_type, body) = self.read_content(f.channel)?;
                    return Ok(Event::Return { channel: f.channel, code, message: Message { delivery_tag: 0, redelivered: false, exchange, routing_key, content_type, body } });
                }
                _ => return Ok(Event::Method { channel: f.channel, class, method, args }),
            }
        }
    }

    fn read_content(&mut self, channel: u16) -> io::Result<(Option<String>, Vec<u8>)> {
        let h = self.read_frame()?;
        if h.kind != FRAME_HEADER || h.channel != channel { return Err(bad("expected content header")); }
        let mut r = Reader::new(&h.payload);
        r.u16()?;
        r.u16()?;
        let size = r.u64()? as usize;
        let flags = r.u16()?;
        let content_type = if flags & 0x8000 != 0 { Some(r.shortstr()?) } else { None };
        let mut body = Vec::with_capacity(size);
        while body.len() < size {
            let b = self.read_frame()?;
            if b.kind != FRAME_BODY || b.channel != channel { return Err(bad("expected content body")); }
            body.extend(b.payload);
        }
        Ok((content_type, body))
    }

    /// Wait for one specific method; anything else is an error.
    pub fn expect_method(&mut self, channel: u16, class: u16, method: u16) -> io::Result<Vec<u8>> {
        match self.next_event()? {
            Event::Method { channel: ch, class: c, method: m, args } if ch == channel && c == class && m == method => Ok(args),
            other => Err(bad(&format!("expected {class}.{method} on channel {channel}, got {other:?}"))),
        }
    }

    pub fn channel_open(&mut self, ch: u16) -> io::Result<()> {
        self.send_method(ch, 20, 10, &shortstr(""))?;
        self.expect_method(ch, 20, 11).map(|_| ())
    }

    pub fn exchange_declare(&mut self, ch: u16, name: &str, kind: &str, passive: bool) -> io::Result<()> {
        let mut a = 0u16.to_be_bytes().to_vec();
        a.extend(shortstr(name));
        a.extend(shortstr(kind));
        a.push(u8::from(passive));
        a.extend(0u32.to_be_bytes());
        self.send_method(ch, 40, 10, &a)
    }

    pub fn queue_declare(&mut self, ch: u16, name: &str, passive: bool) -> io::Result<()> {
        let mut a = 0u16.to_be_bytes().to_vec();
        a.extend(shortstr(name));
        // RabbitMQ 4 refuses transient non-exclusive queues: named queues are
        // declared durable, server-named ones exclusive (the usual pattern).
        let shape: u8 = if name.is_empty() { 4 } else { 2 };
        a.push(u8::from(passive) | shape);
        a.extend(0u32.to_be_bytes());
        self.send_method(ch, 50, 10, &a)
    }

    /// Declare and return (queue name, message count, consumer count).
    pub fn queue_declare_ok(&mut self, ch: u16, name: &str) -> io::Result<(String, u32, u32)> {
        self.queue_declare(ch, name, false)?;
        let args = self.expect_method(ch, 50, 11)?;
        let mut r = Reader::new(&args);
        Ok((r.shortstr()?, r.u32()?, r.u32()?))
    }

    pub fn queue_bind(&mut self, ch: u16, queue: &str, exchange: &str, key: &str) -> io::Result<()> {
        let mut a = 0u16.to_be_bytes().to_vec();
        a.extend(shortstr(queue));
        a.extend(shortstr(exchange));
        a.extend(shortstr(key));
        a.push(0);
        a.extend(0u32.to_be_bytes());
        self.send_method(ch, 50, 20, &a)?;
        self.expect_method(ch, 50, 21).map(|_| ())
    }

    pub fn publish(&mut self, ch: u16, exchange: &str, key: &str, mandatory: bool, body: &[u8]) -> io::Result<()> {
        let mut a = 0u16.to_be_bytes().to_vec();
        a.extend(shortstr(exchange));
        a.extend(shortstr(key));
        a.push(u8::from(mandatory));
        let mut frames = Vec::new();
        let mut push = |kind: u8, payload: &[u8]| {
            frames.push(kind);
            frames.extend(ch.to_be_bytes());
            frames.extend((payload.len() as u32).to_be_bytes());
            frames.extend_from_slice(payload);
            frames.push(0xCE);
        };
        let mut m = 60u16.to_be_bytes().to_vec();
        m.extend(40u16.to_be_bytes());
        m.extend(a);
        push(FRAME_METHOD, &m);
        let mut h = 60u16.to_be_bytes().to_vec();
        h.extend(0u16.to_be_bytes());
        h.extend((body.len() as u64).to_be_bytes());
        h.extend(0x8000u16.to_be_bytes());
        h.extend(shortstr("text/plain"));
        push(FRAME_HEADER, &h);
        let chunk = self.frame_max as usize - 8;
        for part in body.chunks(chunk) { push(FRAME_BODY, part); }
        self.stream.write_all(&frames)
    }

    pub fn qos(&mut self, ch: u16, prefetch: u16) -> io::Result<()> {
        let mut a = 0u32.to_be_bytes().to_vec();
        a.extend(prefetch.to_be_bytes());
        a.push(0);
        self.send_method(ch, 60, 10, &a)?;
        self.expect_method(ch, 60, 11).map(|_| ())
    }

    pub fn consume(&mut self, ch: u16, queue: &str, tag: &str, no_ack: bool) -> io::Result<String> {
        let mut a = 0u16.to_be_bytes().to_vec();
        a.extend(shortstr(queue));
        a.extend(shortstr(tag));
        a.push(if no_ack { 2 } else { 0 });
        a.extend(0u32.to_be_bytes());
        self.send_method(ch, 60, 20, &a)?;
        let args = self.expect_method(ch, 60, 21)?;
        Reader::new(&args).shortstr()
    }

    pub fn get(&mut self, ch: u16, queue: &str, no_ack: bool) -> io::Result<()> {
        let mut a = 0u16.to_be_bytes().to_vec();
        a.extend(shortstr(queue));
        a.push(u8::from(no_ack));
        self.send_method(ch, 60, 70, &a)
    }

    pub fn ack(&mut self, ch: u16, tag: u64, multiple: bool) -> io::Result<()> {
        let mut a = tag.to_be_bytes().to_vec();
        a.push(u8::from(multiple));
        self.send_method(ch, 60, 80, &a)
    }

    pub fn nack(&mut self, ch: u16, tag: u64, multiple: bool, requeue: bool) -> io::Result<()> {
        let mut a = tag.to_be_bytes().to_vec();
        a.push(u8::from(multiple) | (u8::from(requeue) << 1));
        self.send_method(ch, 60, 120, &a)
    }

    pub fn reject(&mut self, ch: u16, tag: u64, requeue: bool) -> io::Result<()> {
        let mut a = tag.to_be_bytes().to_vec();
        a.push(u8::from(requeue));
        self.send_method(ch, 60, 90, &a)
    }

    pub fn confirm_select(&mut self, ch: u16) -> io::Result<()> {
        self.send_method(ch, 85, 10, &[0])?;
        self.expect_method(ch, 85, 11).map(|_| ())
    }

    pub fn channel_close(&mut self, ch: u16) -> io::Result<()> {
        let mut a = 200u16.to_be_bytes().to_vec();
        a.extend(shortstr("bye"));
        a.extend(0u16.to_be_bytes());
        a.extend(0u16.to_be_bytes());
        self.send_method(ch, 20, 40, &a)?;
        self.expect_method(ch, 20, 41).map(|_| ())
    }

    pub fn close(&mut self) -> io::Result<()> {
        let mut a = 200u16.to_be_bytes().to_vec();
        a.extend(shortstr("bye"));
        a.extend(0u16.to_be_bytes());
        a.extend(0u16.to_be_bytes());
        self.send_method(0, 10, 50, &a)?;
        self.expect_method(0, 10, 51).map(|_| ())
    }
}
