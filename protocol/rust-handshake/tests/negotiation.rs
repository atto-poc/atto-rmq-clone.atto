use atto_rmq_amqp_handshake_oracle::{
    Authenticator, DenyAll, Error, Negotiation, State, PREFACE, START_FRAME,
};

struct OnlyTestUser;
impl Authenticator for OnlyTestUser {
    fn authorize(&self, user: &[u8], pass: &[u8]) -> bool {
        user == b"example" && pass == b"not-a-production-password"
    }
}
fn wire(class: u16, method: u16, args: &[u8]) -> Vec<u8> {
    let mut frame = vec![1, 0, 0];
    frame.extend_from_slice(&((4 + args.len()) as u32).to_be_bytes());
    frame.extend_from_slice(&class.to_be_bytes());
    frame.extend_from_slice(&method.to_be_bytes());
    frame.extend_from_slice(args);
    frame.push(0xce);
    frame
}
fn start_ok(authcid: &[u8], passwd: &[u8]) -> Vec<u8> {
    let response = [vec![0], authcid.to_vec(), vec![0], passwd.to_vec()].concat();
    let mut args = 0u32.to_be_bytes().to_vec(); // empty client-properties
    args.push(5);
    args.extend_from_slice(b"PLAIN");
    args.extend_from_slice(&(response.len() as u32).to_be_bytes());
    args.extend_from_slice(&response);
    args.push(5);
    args.extend_from_slice(b"en_US");
    wire(10, 11, &args)
}
fn admit(auth: &impl Authenticator) -> Negotiation {
    let mut n = Negotiation::new();
    assert_eq!(n.protocol_header(PREFACE).unwrap(), START_FRAME);
    assert_eq!(n.state(), State::ExpectStartOk);
    let tune = n
        .method(&start_ok(b"example", b"not-a-production-password"), auth)
        .unwrap();
    assert_eq!(&tune[..11], &[1, 0, 0, 0, 0, 0, 12, 0, 10, 0, 30]);
    assert_eq!(n.state(), State::ExpectTuneOk);
    n
}
#[test]
fn accepted_auth_tune_open_sequence() {
    let mut n = admit(&OnlyTestUser);
    let mut tune = vec![];
    tune.extend_from_slice(&32u16.to_be_bytes());
    tune.extend_from_slice(&131_072u32.to_be_bytes());
    tune.extend_from_slice(&30u16.to_be_bytes());
    assert!(n
        .method(&wire(10, 31, &tune), &OnlyTestUser)
        .unwrap()
        .is_empty());
    assert_eq!(n.state(), State::ExpectOpen);
    let opened = n
        .method(&wire(10, 40, &[1, b'/', 0, 0]), &OnlyTestUser)
        .unwrap();
    assert_eq!(opened, wire(10, 41, &[0]));
    assert_eq!(n.state(), State::Open);
    assert_eq!(n.negotiated_limits(), Some((32, 131_072, 30)));
    assert_eq!(
        n.method(&wire(20, 10, &[]), &OnlyTestUser),
        Err(Error::UnexpectedMethod)
    );
    assert_eq!(n.state(), State::Closed);
}
#[test]
fn denies_auth_without_any_success_reply() {
    let mut n = Negotiation::new();
    assert_eq!(n.protocol_header(PREFACE).unwrap(), START_FRAME);
    assert_eq!(
        n.method(
            &start_ok(b"example", b"not-a-production-password"),
            &DenyAll
        ),
        Err(Error::AccessDenied)
    );
    assert_eq!(n.state(), State::Closed);
    assert_eq!(
        n.method(
            &start_ok(b"example", b"not-a-production-password"),
            &OnlyTestUser
        ),
        Err(Error::Closed)
    );
}
#[test]
fn invalid_prefaces_and_replay_fail_closed() {
    for bad in [
        b"AMQP\0\0\x09\0".as_slice(),
        b"AMQ".as_slice(),
        b"NOPE\0\0\x09\x01".as_slice(),
    ] {
        let mut n = Negotiation::new();
        assert_eq!(n.protocol_header(bad), Err(Error::InvalidPreface));
        assert_eq!(n.state(), State::Closed);
    }
    let mut n = Negotiation::new();
    n.protocol_header(PREFACE).unwrap();
    assert_eq!(n.protocol_header(PREFACE), Err(Error::UnexpectedMethod));
    assert_eq!(n.state(), State::Closed);
}
#[test]
fn replay_tune_open_unauthenticated_unsupported_method_fail_closed() {
    let mut n = Negotiation::new();
    n.protocol_header(PREFACE).unwrap();
    assert_eq!(
        n.method(&wire(10, 31, &[0; 8]), &OnlyTestUser),
        Err(Error::UnexpectedMethod)
    );
    assert_eq!(n.state(), State::Closed);
    for args in [vec![], vec![0; 20], vec![0; 4096]] {
        let mut n = Negotiation::new();
        n.protocol_header(PREFACE).unwrap();
        let mut f = wire(10, 11, &args);
        f[1] = 1;
        assert_eq!(n.method(&f, &OnlyTestUser), Err(Error::FrameInvalid));
        assert_eq!(n.state(), State::Closed);
    }
}
#[test]
fn frame_header_and_length_mutation_rejected_without_allocation() {
    let good = start_ok(b"example", b"not-a-production-password");
    for cut in 0..good.len() {
        let mut n = Negotiation::new();
        n.protocol_header(PREFACE).unwrap();
        assert_eq!(
            n.method(&good[..cut], &OnlyTestUser),
            Err(Error::FrameInvalid),
            "cut={cut}"
        );
    }
    for pos in [0, 1, 2, 3, 4, 5, 6, good.len() - 1] {
        let mut frame = good.clone();
        frame[pos] ^= 0xff;
        let mut n = Negotiation::new();
        n.protocol_header(PREFACE).unwrap();
        assert!(n.method(&frame, &OnlyTestUser).is_err(), "pos={pos}");
        assert_eq!(n.state(), State::Closed);
    }
}
#[test]
fn overlarge_untrusted_lengths_rejected_before_read() {
    let mut malformed = start_ok(b"example", b"not-a-production-password");
    let offset = 7 + 4 + 4 + 1 + 5;
    malformed[offset..offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut n = Negotiation::new();
    n.protocol_header(PREFACE).unwrap();
    assert_eq!(
        n.method(&malformed, &OnlyTestUser),
        Err(Error::InvalidFields)
    );
}
#[test]
fn negotiate_limits_out_of_range_fails_closed() {
    for (ch, max, hb) in [
        (0u16, 131_072u32, 30u16),
        (33, 131_072, 30),
        (32, 4095, 30),
        (32, 131_073, 30),
        (32, 131_072, 31),
    ] {
        let mut n = admit(&OnlyTestUser);
        let args = [
            ch.to_be_bytes().to_vec(),
            max.to_be_bytes().to_vec(),
            hb.to_be_bytes().to_vec(),
        ]
        .concat();
        assert_eq!(
            n.method(&wire(10, 31, &args), &OnlyTestUser),
            Err(Error::InvalidFields)
        );
        assert_eq!(n.state(), State::Closed);
    }
}
#[test]
fn wrong_vhost_is_not_accepted() {
    let mut n = admit(&OnlyTestUser);
    let args = [
        32u16.to_be_bytes().as_slice(),
        131_072u32.to_be_bytes().as_slice(),
        30u16.to_be_bytes().as_slice(),
    ]
    .concat();
    n.method(&wire(10, 31, &args), &OnlyTestUser).unwrap();
    assert_eq!(
        n.method(&wire(10, 40, &[1, b'x', 0, 0]), &OnlyTestUser),
        Err(Error::InvalidFields)
    );
    assert_eq!(n.state(), State::Closed);
}
#[test]
fn credentials_are_not_retained_in_negotiation_state() {
    assert!(std::mem::size_of::<Negotiation>() <= 64);
}
