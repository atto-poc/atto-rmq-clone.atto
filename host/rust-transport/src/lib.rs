//! Bounded **host-only** TCP ingress for the future AttoLang actor broker.
//! The host never invokes guest methods or holds guest heap/state pointers.
//! It owns file descriptors, parses AMQP framing, and pushes immutable owned
//! frames through bounded Rust channels. It is NOT an AttoLang runtime.
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc::SyncSender, mpsc::TrySendError, Arc};
use std::thread;
use std::time::{Duration, Instant};

pub const AMQP_FRAME_END: u8 = 0xCE;

// Only validate the framing envelope here. Decoding method classes, body
// continuity and connection/channel lifecycle belongs to Atto actor code.
fn valid_frame_shape(kind: u8, channel: u16, size: usize, frame_max: usize) -> bool {
    if size > frame_max.saturating_sub(8) {
        return false;
    }
    match kind {
        1 => true, // connection methods use channel 0; other methods do not.
        2 | 3 => channel != 0, // content headers and bodies are channel-bound.
        8 => channel == 0 && size == 0,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub frame_max: usize,
    pub max_connections: usize,
    pub io_timeout: Duration,
}
impl Limits {
    fn validate(self) -> io::Result<Self> {
        if !(4096..=131072).contains(&self.frame_max)
            || !(1..=1024).contains(&self.max_connections)
            || self.io_timeout.is_zero()
            || self.io_timeout > Duration::from_secs(120)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid transport limits",
            ));
        }
        Ok(self)
    }
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            frame_max: 131072,
            max_connections: 64,
            io_timeout: Duration::from_secs(5),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionId {
    pub supervisor_epoch: u64,
    pub connection: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub channel: u16,
    pub payload: Vec<u8>,
}
#[derive(Debug)]
pub struct DataIngress {
    pub source: SessionId,
    pub frame: Frame,
}

pub struct Listener {
    inner: TcpListener,
    limits: Limits,
    epoch: u64,
    issued: AtomicU64,
    active: Arc<AtomicUsize>,
}
impl Listener {
    pub fn bind_loopback(
        addr: SocketAddr,
        limits: Limits,
        supervisor_epoch: u64,
    ) -> io::Result<Self> {
        let limits = limits.validate()?;
        if !addr.ip().is_loopback() || supervisor_epoch == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "reference host requires loopback and a nonzero epoch",
            ));
        }
        let inner = TcpListener::bind(addr)?;
        inner.set_nonblocking(true)?;
        Ok(Self {
            inner,
            limits,
            epoch: supervisor_epoch,
            issued: AtomicU64::new(0),
            active: Arc::new(AtomicUsize::new(0)),
        })
    }
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }
    pub fn active_count(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }
    pub fn accept_until(&self, deadline: Instant) -> io::Result<Option<Connection>> {
        loop {
            match self.inner.accept() {
                Ok((stream, _)) => {
                    // The accepted socket is immediately dropped if quota is exhausted.
                    self.active
                        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                            (n < self.limits.max_connections).then_some(n + 1)
                        })
                        .map_err(|_| {
                            io::Error::new(io::ErrorKind::WouldBlock, "connection admission full")
                        })?;
                    // Saturate identity issuance permanently. A wrapped
                    // connection ID could let stale actor mail impersonate a
                    // new connection inside the same supervisor generation.
                    let id = match self.issued.fetch_update(
                        Ordering::AcqRel,
                        Ordering::Acquire,
                        |current| current.checked_add(1),
                    ) {
                        Ok(previous) => previous + 1,
                        Err(_) => {
                            self.active.fetch_sub(1, Ordering::AcqRel);
                            return Err(io::Error::other("connection identity exhausted"));
                        }
                    };
                    if let Err(e) = stream
                        .set_read_timeout(Some(self.limits.io_timeout))
                        .and_then(|()| stream.set_write_timeout(Some(self.limits.io_timeout)))
                    {
                        self.active.fetch_sub(1, Ordering::AcqRel);
                        return Err(e);
                    }
                    return Ok(Some(Connection {
                        socket: stream,
                        source: SessionId {
                            supervisor_epoch: self.epoch,
                            connection: id,
                        },
                        limits: self.limits,
                        active: Arc::clone(&self.active),
                    }));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
}
pub struct Connection {
    socket: TcpStream,
    source: SessionId,
    limits: Limits,
    active: Arc<AtomicUsize>,
}
impl Connection {
    pub fn source(&self) -> SessionId {
        self.source
    }
    pub fn read_frame(&mut self) -> io::Result<Frame> {
        let mut header = [0u8; 7];
        self.socket.read_exact(&mut header)?;
        let kind = header[0];
        let channel = u16::from_be_bytes([header[1], header[2]]);
        let size = u32::from_be_bytes(header[3..7].try_into().expect("header bound")) as usize;
        if !valid_frame_shape(kind, channel, size, self.limits.frame_max) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid AMQP frame header",
            ));
        }
        let mut payload = vec![0; size + 1];
        self.socket.read_exact(&mut payload)?;
        if payload.pop() != Some(AMQP_FRAME_END) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "bad AMQP frame end",
            ));
        }
        Ok(Frame {
            kind,
            channel,
            payload,
        })
    }
    pub fn send_frames(&mut self, frames: &[Frame]) -> io::Result<()> {
        // Reject malformed sequences before writing *any* bytes.
        for f in frames {
            if !valid_frame_shape(f.kind, f.channel, f.payload.len(), self.limits.frame_max) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "outgoing AMQP frame rejected",
                ));
            }
        }
        for f in frames {
            let mut header = [0u8; 7];
            header[0] = f.kind;
            header[1..3].copy_from_slice(&f.channel.to_be_bytes());
            header[3..7].copy_from_slice(&(f.payload.len() as u32).to_be_bytes());
            self.socket.write_all(&header)?;
            self.socket.write_all(&f.payload)?;
            self.socket.write_all(&[AMQP_FRAME_END])?;
        }
        Ok(())
    }
    pub fn publish_frame(&mut self, ingress: &SyncSender<DataIngress>) -> io::Result<()> {
        let frame = self.read_frame()?;
        // No blocking carrier call, no dropped frame masquerading as accepted mail.
        match ingress.try_send(DataIngress {
            source: self.source,
            frame,
        }) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "actor mailbox full",
            )),
            Err(TrySendError::Disconnected(_)) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "actor mailbox closed",
            )),
        }
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        // Socket closes as an ordinary owned field. Accounting is exactly once.
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausted_session_counter_never_wraps_or_leaks_admission_credit() {
        let listener = Listener::bind_loopback(
            "127.0.0.1:0".parse().unwrap(),
            Limits::default(),
            17,
        )
        .unwrap();
        listener.issued.store(u64::MAX, Ordering::Release);
        for _ in 0..2 {
            let _peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let err = match listener.accept_until(Instant::now() + Duration::from_secs(1)) {
                Err(e) => e,
                Ok(_) => panic!("exhausted identity must fail closed"),
            };
            assert_eq!(err.kind(), io::ErrorKind::Other);
            assert_eq!(listener.issued.load(Ordering::Acquire), u64::MAX);
            assert_eq!(listener.active_count(), 0);
        }
    }
}
