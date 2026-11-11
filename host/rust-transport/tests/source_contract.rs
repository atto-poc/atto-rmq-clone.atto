//! Static source-shape guard, explicitly **not** a compiler or runtime test.
const BROKER: &str = include_str!("../../../src/actors/broker_supervisor.atto");
const CONNECTION: &str = include_str!("../../../src/actors/connection.atto");
const CHANNEL: &str = include_str!("../../../src/actors/channel.atto");

#[test]
fn actor_sources_follow_namespace_declaration_and_ingress_rules() {
    for (source, name) in [
        (BROKER, "BrokerSupervisor"),
        (CONNECTION, "ConnectionActor"),
        (CHANNEL, "ChannelActor"),
    ] {
        assert!(source.starts_with("use namespace rmq_transport;\n"));
        assert!(source.contains("namespace rmq_transport;"));
        assert!(source.contains(&format!("declare actor {name};")));
        assert!(source.contains(&format!("define state on actor {name} as")));
        assert!(source.contains(&format!("external mtd ({name} ")));
        assert!(source.contains("init(): void"));
        assert!(source.contains("receive(ActorMail<"));
        assert!(source.contains("critical mtd ("));
        assert!(!source.contains("pub external mtd"));
        assert!(!source.contains("external pub mtd"));
        assert!(!source.contains("pub mtd ("));
    }
}
#[test]
fn state_mutation_is_expressly_critical() {
    for source in [BROKER, CONNECTION, CHANNEL] {
        if source.contains("state.write(") {
            assert!(source.contains("using state.write(critical |"));
        }
    }
}
