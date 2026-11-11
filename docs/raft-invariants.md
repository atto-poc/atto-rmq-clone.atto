# Raft quorum queue invariants — implementation contract

Status: **design, NOT implemented or tested**.

1. Each quorum queue has stable `queue_id`, `generation`, `member_set` and one consensus log. Even an actor restart may not reset term or vote.
2. Persist `currentTerm` and `votedFor` before replying to a vote request. Persist log entries before counting local durability.
3. Voters reject stale terms and conflicting log history. A candidate must satisfy the Raft up-to-date log restriction.
4. Leaders can commit a current-term entry only after its index is stored by a majority; earlier entries then become committed by log ordering. Never elect a minority leader.
5. Committed entries are never overwritten or acknowledged before stable durability. Client publisher confirms follow commit and queue enqueue application; ambiguity after TCP loss is handled using publisher sequence/dedup semantics, not guessed success.
6. Queue commands are deterministic: declare, enqueue, lease/reserve, acknowledge, reject, requeue, delete. Stable message identities and delivery-attempt bookkeeping are required.
7. A consumer's network delivery is not a committed acknowledgement. Unsettled messages become eligible for redelivery under explicitly recorded channel/session-loss semantics.
8. Snapshots preserve commit index/term, the exact ready/unacked queue state and generation. Installation is atomic; stale snapshots are rejected. Compaction retains all still-live message data.
9. Followers do not perform independent externally visible queue mutations. All committed transitions are applied exactly once in log order.
10. Membership change must use a documented safe transition mechanism (joint consensus or a justified, tested equivalent), not direct replacement of an arbitrary voter list.
11. No leader leases based only on local clocks; fail closed on quorum loss and stale generations. No two active writers after partitions or recovery.
12. Test deterministic state machine and Raft transport with reordered, dropped and duplicated packets, disk errors, clock skew, pause/resume and process termination.

Required evidence: 3 nodes survive one crash, no minority commits, term/vote survive crash, follower catch-up, snapshot restore, torn-tail replay, exactly once state-machine application, safe confirmed publish with durable storage, and no duplicate ACK application under retries.
