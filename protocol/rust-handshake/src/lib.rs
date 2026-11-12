//! Fail-closed AMQP 0-9-1 *negotiation oracle*, NOT an Atto broker.
//! Auth is an injected deny-by-default callback, never a hard-coded guest password.
//! The caller must provide a bounded, COMPLETE AMQP wire frame; this code is
//! intentionally not a TCP fragmentation/reassembly engine.
use std::fmt;
pub const FRAME_MAX: usize = 131_072;
pub const FRAME_END: u8 = 0xce;
pub const PREFACE: &[u8; 8] = b"AMQP\x00\x00\x09\x01";
pub const MAX_CLIENT_PROPS: usize = 4096;
pub const MAX_CREDENTIAL_BYTES: usize = 1024;
pub const CHANNEL_MAX: u16 = 32;
pub const HEARTBEAT_MAX: u16 = 30;
pub const START_FRAME: [u8; 36] = [
    1, 0, 0, 0, 0, 0, 28, 0, 10, 0, 10, 0, 9, 0, 0, 0, 0, 0, 0, 0, 5, 80, 76, 65, 73, 78, 0, 0, 0,
    5, 101, 110, 95, 85, 83, 206,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    ExpectPreface,
    ExpectStartOk,
    ExpectTuneOk,
    ExpectOpen,
    Open,
    Closed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidPreface,
    FrameInvalid,
    UnexpectedMethod,
    InvalidFields,
    UnsupportedMechanism,
    AccessDenied,
    Closed,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}

/// Production integration MUST provide a tenant- and vhost-aware authenticating
/// implementation. The oracle itself does not accept any username/password.
pub trait Authenticator {
    fn authorize(&self, username: &[u8], password: &[u8]) -> bool;
}
pub struct DenyAll;
impl Authenticator for DenyAll {
    fn authorize(&self, _username: &[u8], _password: &[u8]) -> bool {
        false
    }
}
#[derive(Debug)]
pub struct Negotiation {
    state: State,
    offered_channels: u16,
    offered_frame_max: u32,
    offered_heartbeat: u16,
    negotiated_channels: u16,
    negotiated_frame_max: u32,
    negotiated_heartbeat: u16,
}
impl Default for Negotiation {
    fn default() -> Self {
        Self::new()
    }
}
impl Negotiation {
    pub fn new() -> Self {
        Self {
            state: State::ExpectPreface,
            offered_channels: CHANNEL_MAX,
            offered_frame_max: FRAME_MAX as u32,
            offered_heartbeat: HEARTBEAT_MAX,
            negotiated_channels: 0,
            negotiated_frame_max: 0,
            negotiated_heartbeat: 0,
        }
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn negotiated_limits(&self) -> Option<(u16, u32, u16)> {
        (self.state == State::Open).then_some((
            self.negotiated_channels,
            self.negotiated_frame_max,
            self.negotiated_heartbeat,
        ))
    }
    pub fn protocol_header(&mut self, value: &[u8]) -> Result<&'static [u8], Error> {
        if self.state == State::Closed {
            return Err(Error::Closed);
        }
        if self.state != State::ExpectPreface {
            self.state = State::Closed;
            return Err(Error::UnexpectedMethod);
        }
        if value != PREFACE {
            self.state = State::Closed;
            return Err(Error::InvalidPreface);
        }
        self.state = State::ExpectStartOk;
        Ok(&START_FRAME)
    }
    pub fn method<A: Authenticator>(&mut self, bytes: &[u8], auth: &A) -> Result<Vec<u8>, Error> {
        if self.state == State::Closed {
            return Err(Error::Closed);
        }
        if bytes.len() < 12 || bytes.len() > FRAME_MAX {
            return self.reject(Error::FrameInvalid);
        }
        let n =
            u32::from_be_bytes(bytes[3..7].try_into().map_err(|_| Error::FrameInvalid)?) as usize;
        if bytes[0] != 1
            || bytes[1..3] != [0, 0]
            || n > FRAME_MAX - 8
            || bytes.len() != n + 8
            || bytes.last().copied() != Some(FRAME_END)
        {
            return self.reject(Error::FrameInvalid);
        }
        let payload = &bytes[7..bytes.len() - 1];
        if payload.len() < 4 {
            return self.reject(Error::FrameInvalid);
        }
        let class = u16::from_be_bytes([payload[0], payload[1]]);
        let method = u16::from_be_bytes([payload[2], payload[3]]);
        let args = &payload[4..];
        let action = match (self.state, class, method) {
            (State::ExpectStartOk, 10, 11) => self.start_ok(args, auth),
            (State::ExpectTuneOk, 10, 31) => self.tune_ok(args),
            (State::ExpectOpen, 10, 40) => self.open(args),
            _ => Err(Error::UnexpectedMethod),
        };
        match action {
            Ok(response) => Ok(response),
            Err(e) => self.reject(e),
        }
    }
    fn reject<T>(&mut self, error: Error) -> Result<T, Error> {
        self.state = State::Closed;
        Err(error)
    }
    fn start_ok<A: Authenticator>(&mut self, args: &[u8], auth: &A) -> Result<Vec<u8>, Error> {
        let mut r = Reader::new(args);
        // A nonempty field table requires a complete typed-table parser. Fail
        // closed instead of skipping untrusted nested length fields.
        if r.u32()? != 0 {
            return Err(Error::InvalidFields);
        }
        if r.short()? != b"PLAIN" {
            return Err(Error::UnsupportedMechanism);
        }
        let credentials = r.long(MAX_CREDENTIAL_BYTES)?;
        if r.short()? != b"en_US" || !r.done() {
            return Err(Error::InvalidFields);
        }
        // SASL PLAIN = empty authzid, NUL, authcid, NUL, passwd.
        if credentials.len() < 4 || credentials[0] != 0 {
            return Err(Error::InvalidFields);
        }
        let remaining = &credentials[1..];
        let separator = remaining
            .iter()
            .position(|x| *x == 0)
            .ok_or(Error::InvalidFields)?;
        let (username, password_with_zero) = remaining.split_at(separator);
        let password = &password_with_zero[1..];
        if username.is_empty()
            || password.is_empty()
            || username.contains(&0)
            || password.contains(&0)
        {
            return Err(Error::InvalidFields);
        }
        if !auth.authorize(username, password) {
            return Err(Error::AccessDenied);
        }
        self.state = State::ExpectTuneOk;
        // connection.tune: channel-max=32, frame-max=131072, heartbeat=30.
        let mut tune = Vec::with_capacity(8);
        tune.extend_from_slice(&self.offered_channels.to_be_bytes());
        tune.extend_from_slice(&self.offered_frame_max.to_be_bytes());
        tune.extend_from_slice(&self.offered_heartbeat.to_be_bytes());
        Ok(frame(10, 30, &tune))
    }
    fn tune_ok(&mut self, args: &[u8]) -> Result<Vec<u8>, Error> {
        if args.len() != 8 {
            return Err(Error::InvalidFields);
        }
        let channels = u16::from_be_bytes([args[0], args[1]]);
        let frame_max =
            u32::from_be_bytes(args[2..6].try_into().map_err(|_| Error::InvalidFields)?);
        let heartbeat = u16::from_be_bytes([args[6], args[7]]);
        if channels == 0
            || channels > self.offered_channels
            || frame_max < 4096
            || frame_max > self.offered_frame_max
            || heartbeat > self.offered_heartbeat
        {
            return Err(Error::InvalidFields);
        }
        self.negotiated_channels = channels;
        self.negotiated_frame_max = frame_max;
        self.negotiated_heartbeat = heartbeat;
        self.state = State::ExpectOpen;
        Ok(Vec::new()) // tune-ok never has a server reply
    }
    fn open(&mut self, args: &[u8]) -> Result<Vec<u8>, Error> {
        let mut r = Reader::new(args);
        if r.short()? != b"/" || r.short()? != b"" || r.byte()? != 0 || !r.done() {
            return Err(Error::InvalidFields);
        }
        self.state = State::Open;
        Ok(frame(10, 41, &[0])) // connection.open-ok: empty known-host shortstr
    }
}
fn frame(class: u16, method: u16, args: &[u8]) -> Vec<u8> {
    let payload_len = 4 + args.len();
    let mut bytes = Vec::with_capacity(payload_len + 8);
    bytes.push(1);
    bytes.extend_from_slice(&0u16.to_be_bytes());
    bytes.extend_from_slice(&(payload_len as u32).to_be_bytes());
    bytes.extend_from_slice(&class.to_be_bytes());
    bytes.extend_from_slice(&method.to_be_bytes());
    bytes.extend_from_slice(args);
    bytes.push(FRAME_END);
    bytes
}
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::InvalidFields)?;
        let bytes = self.data.get(self.pos..end).ok_or(Error::InvalidFields)?;
        self.pos = end;
        Ok(bytes)
    }
    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(
            self.take(4)?.try_into().map_err(|_| Error::InvalidFields)?,
        ))
    }
    fn short(&mut self) -> Result<&'a [u8], Error> {
        let len = self.byte()? as usize;
        self.take(len)
    }
    fn long(&mut self, limit: usize) -> Result<&'a [u8], Error> {
        let len = self.u32()? as usize;
        if len > limit {
            return Err(Error::InvalidFields);
        }
        self.take(len)
    }
    fn done(&self) -> bool {
        self.pos == self.data.len()
    }
}
