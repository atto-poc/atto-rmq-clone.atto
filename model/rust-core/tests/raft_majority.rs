use atto_rmq_classic_model::raft_gate::{GateError, MajorityCommitGate};

#[test]
fn minority_cannot_commit_even_when_leader_persisted_entry() {
    let mut raft = MajorityCommitGate::new();
    raft.admit_election(1, 1, &[1, 2]).unwrap();
    assert_eq!(raft.propose_durable(1, 1).unwrap(), 1);
    assert_eq!(raft.advance_commit(), 0);
    raft.attest_durable_prefix(1, 2, 1).unwrap();
    assert_eq!(raft.advance_commit(), 1);
}

#[test]
fn duplicate_votes_unknown_voters_and_nonvoting_candidate_never_elect() {
    let mut raft = MajorityCommitGate::new();
    assert_eq!(
        raft.admit_election(1, 1, &[1, 1]),
        Err(GateError::InsufficientVotes)
    );
    assert_eq!(
        raft.admit_election(1, 1, &[2, 3]),
        Err(GateError::InsufficientVotes)
    );
    assert_eq!(
        raft.admit_election(1, 1, &[1, 4]),
        Err(GateError::InvalidVoter)
    );
    raft.admit_election(1, 1, &[1, 2]).unwrap();
    assert_eq!(
        raft.admit_election(1, 1, &[1, 3]),
        Err(GateError::StaleTerm)
    );
}

#[test]
fn prior_term_majority_does_not_commit_until_current_term_entry_durable() {
    let mut raft = MajorityCommitGate::new();
    raft.admit_election(1, 1, &[1, 2]).unwrap();
    raft.propose_durable(1, 1).unwrap();
    raft.attest_durable_prefix(1, 2, 1).unwrap();
    assert_eq!(raft.advance_commit(), 1);
    assert_eq!(raft.propose_durable(1, 1).unwrap(), 2); // old term, not committed
    raft.admit_election(2, 2, &[2, 3]).unwrap();
    // Assume an external log-matching proof has persisted the entire prefix.
    raft.attest_durable_prefix(2, 2, 2).unwrap();
    raft.attest_durable_prefix(2, 3, 2).unwrap();
    assert_eq!(raft.advance_commit(), 1);
    assert_eq!(raft.propose_durable(2, 2).unwrap(), 3);
    assert_eq!(raft.advance_commit(), 1); // only leader persisted term-2 entry
    raft.attest_durable_prefix(2, 3, 3).unwrap();
    assert_eq!(raft.advance_commit(), 3); // old term entry 2 committed via entry 3
}

#[test]
fn stale_term_and_wrong_leader_writes_never_enter_log() {
    let mut raft = MajorityCommitGate::new();
    raft.admit_election(7, 1, &[1, 2]).unwrap();
    assert_eq!(raft.propose_durable(6, 1), Err(GateError::StaleTerm));
    assert_eq!(raft.propose_durable(7, 2), Err(GateError::WrongLeader));
    assert_eq!(raft.last_index(), 0);
    raft.propose_durable(7, 1).unwrap();
    raft.admit_election(8, 1, &[1, 3]).unwrap();
    assert_eq!(raft.propose_durable(7, 1), Err(GateError::StaleTerm));
    assert_eq!(
        raft.attest_durable_prefix(7, 2, 1),
        Err(GateError::StaleTerm)
    );
}

#[test]
fn candidate_missing_committed_prefix_cannot_be_admitted() {
    let mut raft = MajorityCommitGate::new();
    raft.admit_election(1, 1, &[1, 2]).unwrap();
    raft.propose_durable(1, 1).unwrap();
    raft.attest_durable_prefix(1, 2, 1).unwrap();
    assert_eq!(raft.advance_commit(), 1);
    assert_eq!(
        raft.admit_election(2, 3, &[2, 3]),
        Err(GateError::MissingPrefix)
    );
    assert_eq!(raft.propose_durable(1, 1).unwrap(), 2);
}

#[test]
fn durable_prefix_never_regresses_or_claims_nonexistent_index() {
    let mut raft = MajorityCommitGate::new();
    raft.admit_election(1, 1, &[1, 2]).unwrap();
    raft.propose_durable(1, 1).unwrap();
    raft.propose_durable(1, 1).unwrap();
    assert_eq!(
        raft.attest_durable_prefix(1, 2, 3),
        Err(GateError::InvalidIndex)
    );
    raft.attest_durable_prefix(1, 2, 2).unwrap();
    assert_eq!(
        raft.attest_durable_prefix(1, 2, 1),
        Err(GateError::InvalidIndex)
    );
    assert_eq!(
        raft.attest_durable_prefix(1, 4, 2),
        Err(GateError::InvalidVoter)
    );
    assert_eq!(raft.advance_commit(), 2);
}
