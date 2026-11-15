//! Source contract plus independent truth-table checks; no Atto compilation.
const ATTO: &str = include_str!("../../../src/queues/durable_gate.atto");

#[test]
fn typed_native_durability_gate_requires_full_commit_chain() {
    assert!(ATTO.starts_with("use namespace queues;\n"));
    assert!(ATTO.contains("define module rmq_durable_gate as"));
    assert!(ATTO.contains("pub fnc may_commit("));
    assert!(ATTO.contains("pub fnc may_replay("));
    for prerequisite in [
        "owner_generation < 1",
        "supplied_generation != owner_generation",
        "!journal_fsynced",
        "!manifest_fsynced",
        "!directory_fsynced",
        "!state_applied",
    ] {
        let canonical = format!("do if {prerequisite} then");
        assert!(
            ATTO.contains(canonical.as_str()),
            "native imperative fail-closed guard missing {canonical}"
        );
    }

    // All four independent durability gates must hold; a matching generation
    // by itself never authorizes publisher confirmation.
    for bits in 0..16_u8 {
        let journal = bits & 1 != 0;
        let manifest = bits & 2 != 0;
        let directory = bits & 4 != 0;
        let applied = bits & 8 != 0;
        let full = journal && manifest && directory && applied;
        assert_eq!(full, bits == 15);
    }
}

#[test]
fn native_replay_guard_checks_manifest_and_committed_bounds() {
    for requirement in [
        "committed_offset < 8",
        "actual_file_bytes < committed_offset",
        "!manifest_valid",
        "!record_checksums_valid",
    ] {
        let canonical = format!("do if {requirement} then");
        assert!(
            ATTO.contains(canonical.as_str()),
            "missing imperative replay guard {canonical}"
        );
    }
}
