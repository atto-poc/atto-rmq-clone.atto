//! Independent deterministic RabbitMQ **classic queue** model.
//! Host-only model: WAL-backed queue recovery and independent Raft oracle, not a native Atto broker.
//! Native Atto AMQP confirms remain disabled until an independently executed guest crash/restart proof.
//! Reconciled with the merged Raft model; quorum consensus remains separately unverified.
pub mod durable_queue;
pub mod raft_gate;
pub mod wal;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_QUEUE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_QUEUE_MESSAGES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueError {
    InvalidChannel,
    UnknownDelivery,
    ClosedChannel,
    QuotaExceeded,
    Overflow,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    pub payload: Vec<u8>,
    pub redelivered: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Channel {
    pub connection_epoch: u64,
    pub connection: u64,
    pub number: u16,
    pub incarnation: u64,
}
impl Channel {
    pub fn validate(self) -> Result<(), QueueError> {
        if self.connection_epoch == 0
            || self.connection == 0
            || self.number == 0
            || self.number > 32
            || self.incarnation == 0
        {
            Err(QueueError::InvalidChannel)
        } else {
            Ok(())
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub channel: Channel,
    pub tag: u64,
    pub message: Message,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    Ack,
    Reject { requeue: bool },
}
#[derive(Debug)]
pub struct ClassicQueue {
    ready: VecDeque<Message>,
    unacked: BTreeMap<(Channel, u64), Message>,
    next_tag: BTreeMap<Channel, u64>,
    // Tombstones are an actor-epoch test oracle. Production needs bounded
    // generation-fenced ActorRefs and retirement/reclamation policy.
    closed_channels: BTreeSet<Channel>,
    last_message_id: u64,
    bytes: usize,
    max_messages: usize,
    max_bytes: usize,
}
impl ClassicQueue {
    pub fn new(max_messages: usize, max_bytes: usize) -> Result<Self, QueueError> {
        if max_messages == 0
            || max_messages > MAX_QUEUE_MESSAGES
            || max_bytes == 0
            || max_bytes > MAX_QUEUE_BYTES
        {
            return Err(QueueError::QuotaExceeded);
        }
        Ok(Self {
            ready: VecDeque::new(),
            unacked: BTreeMap::new(),
            next_tag: BTreeMap::new(),
            closed_channels: BTreeSet::new(),
            last_message_id: 0,
            bytes: 0,
            max_messages,
            max_bytes,
        })
    }
    /// Discard ready entries only; unsettled deliveries retain ownership and quota.
    /// Host reference operation, not a durable broker acknowledgment.
    pub fn purge_ready(&mut self) -> usize {
        let count = self.ready.len();
        for message in self.ready.drain(..) {
            self.bytes -= message.payload.len();
        }
        count
    }
    pub fn ready(&self) -> usize {
        self.ready.len()
    }
    pub fn unsettled(&self) -> usize {
        self.unacked.len()
    }
    pub fn total_messages(&self) -> usize {
        self.ready() + self.unsettled()
    }
    pub fn charged_bytes(&self) -> usize {
        self.bytes
    }
    pub fn outstanding_for(&self, channel: Channel) -> usize {
        // The delivery key is (Channel, tag): use the ordered channel range
        // rather than scanning unrelated clients on the hot prefetch path.
        self.unacked
            .range((channel, 0)..=(channel, u64::MAX))
            .count()
    }
    pub fn publish(&mut self, payload: Vec<u8>) -> Result<u64, QueueError> {
        if payload.len() > MAX_MESSAGE_BYTES
            || self.total_messages() >= self.max_messages
            || payload.len() > self.max_bytes.saturating_sub(self.bytes)
        {
            return Err(QueueError::QuotaExceeded);
        }
        let id = self
            .last_message_id
            .checked_add(1)
            .ok_or(QueueError::Overflow)?;
        self.last_message_id = id;
        self.bytes += payload.len();
        self.ready.push_back(Message {
            id,
            payload,
            redelivered: false,
        });
        Ok(id)
    }
    pub fn reserve(
        &mut self,
        channel: Channel,
        prefetch: usize,
        auto_ack: bool,
    ) -> Result<Option<Delivery>, QueueError> {
        channel.validate()?;
        if self.closed_channels.contains(&channel) {
            return Err(QueueError::ClosedChannel);
        }
        if self.ready.is_empty()
            || (!auto_ack && prefetch != 0 && self.outstanding_for(channel) >= prefetch)
        {
            return Ok(None);
        }
        let next = self
            .next_tag
            .get(&channel)
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(QueueError::Overflow)?;
        let message = self.ready.pop_front().expect("checked nonempty");
        self.next_tag.insert(channel, next);
        if auto_ack {
            self.bytes -= message.payload.len();
        } else {
            // The queue retains its own owned value. Delivery is an immutable
            // snapshot: changing client memory never mutates the owner state.
            self.unacked.insert((channel, next), message.clone());
        }
        Ok(Some(Delivery {
            channel,
            tag: next,
            message,
        }))
    }
    pub fn settle(
        &mut self,
        channel: Channel,
        tag: u64,
        multiple: bool,
        decision: Settlement,
    ) -> Result<usize, QueueError> {
        channel.validate()?;
        if self.closed_channels.contains(&channel) {
            return Err(QueueError::ClosedChannel);
        }
        if tag == 0 && !multiple {
            return Err(QueueError::UnknownDelivery);
        }
        // Select only this channel's delivery tags. A multiple ACK/NACK with
        // tag=0 means all outstanding deliveries for the current channel.
        let upper = if multiple && tag == 0 { u64::MAX } else { tag };
        let tags: Vec<u64> = if multiple {
            self.unacked
                .range((channel, 0)..=(channel, upper))
                .map(|((_, current), _)| *current)
                .collect()
        } else if self.unacked.contains_key(&(channel, tag)) {
            vec![tag]
        } else {
            Vec::new()
        };
        if tags.is_empty() {
            return Err(QueueError::UnknownDelivery);
        }
        let mut requeued = Vec::new();
        for key in tags.iter().copied() {
            let mut m = self.unacked.remove(&(channel, key)).expect("selected key");
            if matches!(decision, Settlement::Reject { requeue: true }) {
                m.redelivered = true;
                requeued.push(m);
            } else {
                self.bytes -= m.payload.len();
            }
        }
        // Deterministic oldest-first redelivery. In actual queues this must
        // be replicated as ordered actor-local transitions.
        requeued.sort_by_key(|m| m.id);
        for m in requeued.into_iter().rev() {
            self.ready.push_front(m);
        }
        Ok(tags.len())
    }
    pub fn close_channel(&mut self, channel: Channel) -> Result<usize, QueueError> {
        channel.validate()?;
        // A close cannot be undone by reusing the same logical incarnation.
        // Duplicate close/cleanup is harmless; increment incarnation to reopen.
        if !self.closed_channels.insert(channel) {
            return Ok(0);
        }
        let keys: Vec<u64> = self
            .unacked
            .range((channel, 0)..=(channel, u64::MAX))
            .map(|((_, tag), _)| *tag)
            .collect();
        let mut messages = Vec::new();
        for key in keys {
            let mut m = self.unacked.remove(&(channel, key)).expect("selected key");
            m.redelivered = true;
            messages.push(m);
        }
        messages.sort_by_key(|m| m.id);
        let count = messages.len();
        for m in messages.into_iter().rev() {
            self.ready.push_front(m);
        }
        self.next_tag.remove(&channel);
        Ok(count)
    }
    pub fn assert_invariants(&self) {
        assert!(self.total_messages() <= self.max_messages);
        let mut ids = BTreeSet::new();
        let mut bytes = 0;
        for m in self.ready.iter().chain(self.unacked.values()) {
            assert!(ids.insert(m.id), "message has two owners");
            bytes += m.payload.len();
        }
        assert_eq!(self.bytes, bytes, "lost or doubly charged queue bytes");
        assert!(self.bytes <= self.max_bytes);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExchangeKind {
    Default,
    Direct,
    Fanout,
    Topic,
}

#[derive(Debug, Clone)]
struct Binding {
    queue: String,
    key: String,
}

#[derive(Debug)]
pub struct Exchange {
    kind: ExchangeKind,
    bindings: Vec<Binding>,
}
impl Exchange {
    pub fn new(kind: ExchangeKind) -> Self {
        Self {
            kind,
            bindings: Vec::new(),
        }
    }
    pub fn bind(&mut self, queue: &str, key: &str) -> bool {
        if matches!(self.kind, ExchangeKind::Default)
            || queue.is_empty()
            || queue.len() > 255
            || key.len() > 255
            || !valid_topic_binding(self.kind, key)
        {
            return false;
        }
        if self
            .bindings
            .iter()
            .any(|b| b.queue == queue && b.key == key)
        {
            return false;
        }
        self.bindings.push(Binding {
            queue: queue.to_string(),
            key: key.to_string(),
        });
        true
    }
    /// Remove exactly one binding, preserving other routing keys on the queue.
    /// Returns false for a missing binding or an implicit default-exchange route.
    pub fn unbind(&mut self, queue: &str, key: &str) -> bool {
        if self.kind == ExchangeKind::Default {
            return false;
        }
        let previous = self.bindings.len();
        self.bindings.retain(|b| b.queue != queue || b.key != key);
        previous != self.bindings.len()
    }
    pub fn remove_queue(&mut self, queue: &str) {
        self.bindings.retain(|b| b.queue != queue);
    }
    pub fn route(&self, key: &str, existing_queues: &BTreeSet<String>) -> Vec<String> {
        if key.len() > 255 {
            return Vec::new();
        }
        if self.kind == ExchangeKind::Default {
            return existing_queues
                .contains(key)
                .then(|| key.to_string())
                .into_iter()
                .collect();
        }
        let mut seen = BTreeSet::new();
        let mut targets = Vec::new();
        for b in &self.bindings {
            let matched = match self.kind {
                ExchangeKind::Direct => b.key == key,
                ExchangeKind::Fanout => true,
                ExchangeKind::Topic => topic_match(&b.key, key),
                ExchangeKind::Default => false,
            };
            if matched && existing_queues.contains(&b.queue) && seen.insert(&b.queue) {
                targets.push(b.queue.clone());
            }
        }
        targets
    }
}
fn valid_topic_binding(kind: ExchangeKind, key: &str) -> bool {
    if kind != ExchangeKind::Topic {
        return true;
    }
    // Literal '*' and '#' tokens are reserved for matching, not partial words.
    !key.split('.').any(|segment| {
        segment.is_empty()
            || (segment.contains('*') && segment != "*")
            || (segment.contains('#') && segment != "#")
    })
}
pub fn topic_match(pattern: &str, key: &str) -> bool {
    if pattern.len() > 255 || key.len() > 255 {
        return false;
    }
    let p: Vec<&str> = pattern.split('.').collect();
    let k: Vec<&str> = if key.is_empty() {
        Vec::new()
    } else {
        key.split('.').collect()
    };
    if p.len() > 128 || k.len() > 128 {
        return false;
    }
    let mut dp = vec![vec![false; k.len() + 1]; p.len() + 1];
    dp[p.len()][k.len()] = true;
    for i in (0..p.len()).rev() {
        for j in (0..=k.len()).rev() {
            dp[i][j] = match p[i] {
                "#" => dp[i + 1][j] || (j < k.len() && dp[i][j + 1]),
                "*" => j < k.len() && dp[i + 1][j + 1],
                literal => j < k.len() && literal == k[j] && dp[i + 1][j + 1],
            };
        }
    }
    dp[0][0]
}
