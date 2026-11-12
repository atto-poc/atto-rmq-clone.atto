//! Source-shape checks only; a real Java/LLVM Atto compiler carrier is separate.
const SOURCE: &str = include_str!("../../../src/protocol/connection_gates.atto");

#[test]
fn pure_guest_admission_uses_canonical_namespace_and_no_host_dispatch() {
    assert!(SOURCE.starts_with("use namespace protocol;\n"));
    for name in [
        "pub fnc connection_method_allowed(",
        "pub fnc tune_limits_allowed(",
        "pub fnc connection_method_frame_allowed(",
    ] {
        assert!(SOURCE.contains(name), "missing {name}");
    }
    assert!(!SOURCE.contains("network.listen"));
    assert!(!SOURCE.contains("host."));
    assert!(!SOURCE.contains("state.write("));
    assert!(!SOURCE.contains("spawn "));
    assert!(!SOURCE.contains("external mtd"));
}
