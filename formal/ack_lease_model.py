#!/usr/bin/env python3
"""AttoMQ bounded ack/lease/crash-recovery reference model; no guest execution."""
from collections import deque
from dataclasses import dataclass, replace

MUTANTS = ("stale-ack", "double-ack", "crash-loss", "wrong-ack")

@dataclass(frozen=True)
class State:
    generation: int = 1
    phase: str = "open"
    next_id: int = 1
    ready: tuple[int, ...] = ()
    leased: tuple[int, int, int] | None = None  # (message id, generation, delivery tag)
    next_tag: int = 1
    acked: tuple[int, ...] = ()
    attempted_stale_ack: bool = False
    rejected_stale_ack: bool = False
    invalid_ack: bool = False


def edges(s, mutant=None):
    if s.phase == "closed":
        return
    if s.phase == "open" and s.next_id <= 2:
        yield "publish", replace(s, ready=s.ready + (s.next_id,), next_id=s.next_id + 1)
    if s.phase == "open" and s.ready and s.leased is None and s.next_tag <= 3:
        yield "lease", replace(s, ready=s.ready[1:],
                               leased=(s.ready[0], s.generation, s.next_tag),
                               next_tag=s.next_tag + 1)
    if s.leased:
        msg, lease_gen, _ = s.leased
        yield "ack", replace(s, leased=None, acked=s.acked + (msg,))
        yield "nack_requeue", replace(s, leased=None, ready=(msg,) + s.ready)
        if mutant == "wrong-ack" and s.ready:
            yield "ack_wrong_identity", replace(s, leased=None, acked=s.acked + (s.ready[0],))
        if mutant == "double-ack":
            yield "ack_twice", replace(s, leased=None, acked=s.acked + (msg, msg))
    if s.phase == "open" and s.generation == 1:
        if mutant == "crash-loss" and s.leased:
            yield "crash_drop_lease", replace(s, generation=2, leased=None, next_tag=1)
        else:
            # Recovering an unacknowledged lease restores exactly one ready message.
            ready = ((s.leased[0],) if s.leased else ()) + s.ready
            yield "crash_recover", replace(s, generation=2, leased=None, ready=ready,
                                           next_tag=1)
    if s.generation == 2 and s.phase == "open" and not s.attempted_stale_ack:
        if mutant == "stale-ack" and s.leased:
            yield "accept_old_generation_ack", replace(
                s, attempted_stale_ack=True, invalid_ack=True,
                leased=None, acked=s.acked + (s.leased[0],))
        else:
            yield "reject_old_generation_ack", replace(
                s, attempted_stale_ack=True, rejected_stale_ack=True)
    if s.phase == "open" and s.leased is None and not s.ready:
        yield "close", replace(s, phase="closed")


def invariant(s):
    if s.generation not in (1, 2) or s.phase not in ("open", "closed"):
        return "TypeOK"
    ids = list(s.ready) + list(s.acked) + ([s.leased[0]] if s.leased else [])
    if sorted(ids) != list(range(1, s.next_id)):
        return "ConservationAndUniqueOwner"
    if s.leased and s.leased[1] != s.generation:
        return "LeaseGenerationFence"
    if s.invalid_ack:
        return "StaleAckRejected"
    if s.phase == "closed" and (s.ready or s.leased):
        return "TerminalDrained"
    if len(s.acked) != len(set(s.acked)):
        return "AtMostOnceSettlement"
    return None


def explore(mutant=None):
    if mutant not in (*MUTANTS, None):
        raise ValueError(mutant)
    start = State()
    seen = {start}
    q = deque([(start, ())])
    count = 0
    witnesses = set()
    while q:
        s, trace = q.popleft()
        if s.generation == 2 and s.rejected_stale_ack:
            witnesses.add("replay-rejected")
        if s.generation == 2 and s.leased:
            witnesses.add("redelivery-after-restart")
        if s.acked and s.phase == "closed":
            witnesses.add("settle-and-close")
        for action, next_s in edges(s, mutant):
            count += 1
            failure = invariant(next_s)
            if failure:
                return len(seen), count, witnesses, failure, trace + (action,)
            if next_s not in seen:
                seen.add(next_s)
                q.append((next_s, trace + (action,)))
    return len(seen), count, witnesses, None, ()


def main():
    states, transitions, witnesses, failure, _ = explore()
    assert not failure, failure
    assert witnesses == {"replay-rejected", "redelivery-after-restart", "settle-and-close"}, witnesses
    print(f"ACK_LEASE_BOUNDED_PASS states={states} edges={transitions}")
    for mutant in MUTANTS:
        _, _, _, failure, trace = explore(mutant)
        assert failure, f"mutation escaped: {mutant}"
        print(f"MUTATION_REJECTED mutant={mutant} invariant={failure} trace={' -> '.join(trace)}")
    print("HOST_MODEL_ONLY broker_guest/backends=NOT_EXECUTED")


if __name__ == "__main__":
    main()
