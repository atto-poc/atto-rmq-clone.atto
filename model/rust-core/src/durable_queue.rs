//! Single-writer durable classic-queue state machine backed by the WAL oracle.
//!
//! HOST-ONLY reference: this does not compile or execute an Atto actor. Never
//! feed its successful I/O result directly to AMQP publisher confirmations.
//! All transitions are journaled before they become visible to this owner.
use crate::wal::{WalOracle, MAX_RECORD_BYTES};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, ErrorKind};
use std::path::Path;

const EVENT_MAGIC: &[u8; 4] = b"DQA1";
const EVENT_HEADER: usize = 25;
const MAX_LIVE_MESSAGES: usize = 10_000;
const MAX_LIVE_BYTES: usize = 16 * 1024 * 1024;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, reason)
}
fn reject(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, reason)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    pub payload: Vec<u8>,
    pub redelivered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Begin = 1,
    Enqueue = 2,
    Reserve = 3,
    Ack = 4,
    Nack = 5,
}
impl TryFrom<u8> for Kind {
    type Error = io::Error;
    fn try_from(value: u8) -> io::Result<Self> {
        match value {
            1 => Ok(Self::Begin),
            2 => Ok(Self::Enqueue),
            3 => Ok(Self::Reserve),
            4 => Ok(Self::Ack),
            5 => Ok(Self::Nack),
            _ => Err(invalid("unknown durable queue event")),
        }
    }
}

#[derive(Debug)]
struct Event {
    kind: Kind,
    generation: u64,
    id: u64,
    payload: Vec<u8>,
}
impl Event {
    fn encode(&self) -> io::Result<Vec<u8>> {
        let length = EVENT_HEADER
            .checked_add(self.payload.len())
            .ok_or_else(|| reject("event size overflow"))?;
        if length > MAX_RECORD_BYTES {
            return Err(reject("queue event exceeds WAL record limit"));
        }
        let mut data = Vec::with_capacity(length);
        data.extend_from_slice(EVENT_MAGIC);
        data.push(self.kind as u8);
        data.extend_from_slice(&self.generation.to_le_bytes());
        data.extend_from_slice(&self.id.to_le_bytes());
        data.extend_from_slice(&(self.payload.len() as u32).to_le_bytes());
        data.extend_from_slice(&self.payload);
        Ok(data)
    }
    fn decode(data: &[u8]) -> io::Result<Self> {
        if data.len() < EVENT_HEADER || &data[..4] != EVENT_MAGIC {
            return Err(invalid("durable queue event magic/length invalid"));
        }
        let kind = Kind::try_from(data[4])?;
        let generation = u64::from_le_bytes(data[5..13].try_into().expect("fixed slice"));
        let id = u64::from_le_bytes(data[13..21].try_into().expect("fixed slice"));
        let len = u32::from_le_bytes(data[21..25].try_into().expect("fixed slice")) as usize;
        if len != data.len() - EVENT_HEADER {
            return Err(invalid("durable queue event payload length invalid"));
        }
        if kind != Kind::Enqueue && len != 0 {
            return Err(invalid("unexpected payload for non-enqueue event"));
        }
        Ok(Self {
            kind,
            generation,
            id,
            payload: data[EVENT_HEADER..].to_vec(),
        })
    }
}

#[derive(Default, Debug)]
struct QueueState {
    generation: u64,
    next_id: u64,
    ready: VecDeque<u64>,
    leased: BTreeSet<u64>,
    messages: BTreeMap<u64, Message>,
    charged: usize,
}
impl QueueState {
    fn apply(&mut self, event: Event) -> io::Result<()> {
        if event.kind == Kind::Begin {
            if event.id != 0
                || event.generation
                    != self
                        .generation
                        .checked_add(1)
                        .ok_or_else(|| invalid("epoch overflow"))?
            {
                return Err(invalid("nonmonotonic durable queue generation"));
            }
            // Crash or restart converts outstanding leases into redeliveries.
            // The persisted ACK is authoritative; an unacknowledged delivery
            // never causes the message to disappear.
            for id in self.leased.iter().rev() {
                let msg = self
                    .messages
                    .get_mut(id)
                    .ok_or_else(|| invalid("lease references missing message"))?;
                msg.redelivered = true;
                self.ready.push_front(*id);
            }
            self.leased.clear();
            self.generation = event.generation;
            return Ok(());
        }
        if event.generation != self.generation || self.generation == 0 {
            return Err(invalid("stale durable queue event generation"));
        }
        match event.kind {
            Kind::Begin => unreachable!(),
            Kind::Enqueue => {
                if event.id != self.next_id
                    || self.next_id == u64::MAX
                    || self.messages.len() >= MAX_LIVE_MESSAGES
                    || event.payload.len() > MAX_LIVE_BYTES.saturating_sub(self.charged)
                {
                    return Err(invalid("duplicate, out-of-order or over-quota enqueue"));
                }
                self.charged += event.payload.len();
                self.next_id += 1;
                self.messages.insert(
                    event.id,
                    Message {
                        id: event.id,
                        payload: event.payload,
                        redelivered: false,
                    },
                );
                self.ready.push_back(event.id);
            }
            Kind::Reserve => {
                if self.ready.front() != Some(&event.id) || !self.messages.contains_key(&event.id) {
                    return Err(invalid("reserve of non-ready message"));
                }
                self.ready.pop_front();
                self.leased.insert(event.id);
            }
            Kind::Ack | Kind::Nack => {
                if !self.leased.remove(&event.id) {
                    return Err(invalid("settlement of non-leased message"));
                }
                if event.kind == Kind::Ack {
                    let message = self
                        .messages
                        .remove(&event.id)
                        .ok_or_else(|| invalid("ACK for missing message"))?;
                    self.charged -= message.payload.len();
                } else {
                    let message = self
                        .messages
                        .get_mut(&event.id)
                        .ok_or_else(|| invalid("NACK for missing message"))?;
                    message.redelivered = true;
                    self.ready.push_front(event.id);
                }
            }
        }
        Ok(())
    }
}

/// One logical owner with exactly one journal lease and session generation.
/// External actor mail MUST authenticate ownership separately: `generation`
/// is a fencing field, NOT a security capability or distributed consensus.
pub struct DurableQueueOwner {
    wal: WalOracle,
    state: QueueState,
}
impl DurableQueueOwner {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let (wal, records) = WalOracle::open(dir)?;
        let mut state = QueueState::default();
        for record in records {
            state.apply(Event::decode(&record)?)?;
        }
        let next_generation = state
            .generation
            .checked_add(1)
            .ok_or_else(|| invalid("epoch overflow"))?;
        let mut owner = Self { wal, state };
        owner.persist(Event {
            kind: Kind::Begin,
            generation: next_generation,
            id: 0,
            payload: Vec::new(),
        })?;
        Ok(owner)
    }
    fn persist(&mut self, event: Event) -> io::Result<()> {
        // Every public entry point validates all state prerequisites before
        // fsync. This apply is then infallible for a single local owner.
        let bytes = event.encode()?;
        self.wal.append(&bytes)?;
        self.state
            .apply(event)
            .expect("validated durable owner transition failed after fsync");
        Ok(())
    }
    fn check_generation(&self, expected: u64) -> io::Result<()> {
        if self.state.generation == 0 || self.state.generation != expected {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "stale queue generation",
            ));
        }
        Ok(())
    }
    pub fn generation(&self) -> u64 {
        self.state.generation
    }
    pub fn next_id(&self) -> u64 {
        self.state.next_id
    }
    pub fn ready_count(&self) -> usize {
        self.state.ready.len()
    }
    pub fn unsettled_count(&self) -> usize {
        self.state.leased.len()
    }
    pub fn charged_bytes(&self) -> usize {
        self.state.charged
    }
    pub fn enqueue(&mut self, generation: u64, payload: &[u8]) -> io::Result<u64> {
        self.check_generation(generation)?;
        if payload.len() > MAX_RECORD_BYTES - EVENT_HEADER
            || self.state.messages.len() >= MAX_LIVE_MESSAGES
            || payload.len() > MAX_LIVE_BYTES.saturating_sub(self.state.charged)
            || self.state.next_id == u64::MAX
        {
            return Err(reject("queue message or memory capacity exceeded"));
        }
        let id = self.state.next_id;
        self.persist(Event {
            kind: Kind::Enqueue,
            generation,
            id,
            payload: payload.to_vec(),
        })?;
        Ok(id)
    }
    pub fn reserve(&mut self, generation: u64) -> io::Result<Option<Message>> {
        self.check_generation(generation)?;
        let id = match self.state.ready.front() {
            Some(id) => *id,
            None => return Ok(None),
        };
        let copy = self
            .state
            .messages
            .get(&id)
            .expect("ready message missing")
            .clone();
        self.persist(Event {
            kind: Kind::Reserve,
            generation,
            id,
            payload: Vec::new(),
        })?;
        Ok(Some(copy))
    }
    pub fn ack(&mut self, generation: u64, id: u64) -> io::Result<()> {
        self.check_generation(generation)?;
        if !self.state.leased.contains(&id) {
            return Err(reject("delivery is not leased"));
        }
        self.persist(Event {
            kind: Kind::Ack,
            generation,
            id,
            payload: Vec::new(),
        })
    }
    pub fn nack_requeue(&mut self, generation: u64, id: u64) -> io::Result<()> {
        self.check_generation(generation)?;
        if !self.state.leased.contains(&id) {
            return Err(reject("delivery is not leased"));
        }
        self.persist(Event {
            kind: Kind::Nack,
            generation,
            id,
            payload: Vec::new(),
        })
    }
}
