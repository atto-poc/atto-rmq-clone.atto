//! Deterministic majority-commit *gate* oracle for three fixed Raft voters.
//!
//! This does NOT implement Raft election, durable term/vote storage, log matching,
//! AppendEntries, snapshots, transport or an Atto quorum queue. A caller may
//! report a follower's persisted prefix only after separately validating those
//! properties. This oracle checks majority and current-term commit arithmetic.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateError {
    StaleTerm,
    InvalidVoter,
    InsufficientVotes,
    WrongLeader,
    MissingPrefix,
    InvalidIndex,
}

#[derive(Debug)]
pub struct MajorityCommitGate {
    current_term: u64,
    leader: u8,
    entry_terms: Vec<u64>,
    durable_prefix: BTreeMap<u8, u64>,
    committed: u64,
}

impl Default for MajorityCommitGate {
    fn default() -> Self {
        Self::new()
    }
}

impl MajorityCommitGate {
    pub fn new() -> Self {
        Self {
            current_term: 0,
            leader: 0,
            entry_terms: Vec::new(),
            durable_prefix: BTreeMap::from([(1, 0), (2, 0), (3, 0)]),
            committed: 0,
        }
    }

    pub fn committed(&self) -> u64 {
        self.committed
    }

    pub fn last_index(&self) -> u64 {
        self.entry_terms.len() as u64
    }

    /// Caller must have verified votes were actually cast and durably stored.
    /// Duplicates cannot elect, and the candidate must retain the committed
    /// prefix. A successful vote proof does not prove log up-to-date checks.
    pub fn admit_election(
        &mut self,
        term: u64,
        candidate: u8,
        votes: &[u8],
    ) -> Result<(), GateError> {
        if term <= self.current_term {
            return Err(GateError::StaleTerm);
        }
        if !self.durable_prefix.contains_key(&candidate) {
            return Err(GateError::InvalidVoter);
        }
        let unique: BTreeSet<u8> = votes.iter().copied().collect();
        if unique
            .iter()
            .any(|id| !self.durable_prefix.contains_key(id))
        {
            return Err(GateError::InvalidVoter);
        }
        if unique.len() < 2 || !unique.contains(&candidate) {
            return Err(GateError::InsufficientVotes);
        }
        if self.durable_prefix[&candidate] < self.committed {
            return Err(GateError::MissingPrefix);
        }
        self.current_term = term;
        self.leader = candidate;
        Ok(())
    }

    /// An entry is proposed only after the caller proves a local durable write.
    /// The active leader must have the entire modeled log prefix before
    /// appending. This is an oracle assumption, not a persistent disk operation.
    pub fn propose_durable(&mut self, term: u64, leader: u8) -> Result<u64, GateError> {
        if term != self.current_term || term == 0 {
            return Err(GateError::StaleTerm);
        }
        if leader != self.leader {
            return Err(GateError::WrongLeader);
        }
        if self.durable_prefix[&leader] != self.last_index() {
            return Err(GateError::MissingPrefix);
        }
        let next = self
            .last_index()
            .checked_add(1)
            .ok_or(GateError::InvalidIndex)?;
        self.entry_terms.push(term);
        self.durable_prefix.insert(leader, next);
        Ok(next)
    }

    /// Caller attests that a follower has persisted and verified *every* log
    /// entry through index, including the matching predecessor and entry term.
    pub fn attest_durable_prefix(
        &mut self,
        term: u64,
        voter: u8,
        index: u64,
    ) -> Result<(), GateError> {
        if term != self.current_term || term == 0 {
            return Err(GateError::StaleTerm);
        }
        if !self.durable_prefix.contains_key(&voter) {
            return Err(GateError::InvalidVoter);
        }
        if index > self.last_index() {
            return Err(GateError::InvalidIndex);
        }
        let prior = self.durable_prefix[&voter];
        if index < prior {
            return Err(GateError::InvalidIndex);
        }
        self.durable_prefix.insert(voter, index);
        Ok(())
    }

    /// Raft's current-term restriction: a majority for an older-term entry
    /// alone cannot advance commitIndex. Committing a newer-term entry can
    /// subsequently commit its entire earlier prefix.
    pub fn advance_commit(&mut self) -> u64 {
        if self.current_term == 0 {
            return self.committed;
        }
        for index in ((self.committed + 1)..=self.last_index()).rev() {
            if self.entry_terms[(index - 1) as usize] != self.current_term {
                continue;
            }
            let durable = self
                .durable_prefix
                .values()
                .filter(|&&n| n >= index)
                .count();
            if durable >= 2 {
                self.committed = index;
                break;
            }
        }
        self.committed
    }
}
