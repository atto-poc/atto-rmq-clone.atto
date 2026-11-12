use atto_rmq_transport_host::{Frame, Limits, Listener, SessionId, AMQP_FRAME_END};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

fn listener(max_connections: usize) -> Listener {
    Listener::bind_loopback(
        "127.0.0.1:0".parse().unwrap(),
        Limits {
            max_connections,
            io_timeout: Duration::from_secs(2),
            ..Limits::default()
        },
        41,
    )
    .unwrap()
}
fn connect(listener: &Listener) -> TcpStream {
    TcpStream::connect(listener.local_addr().unwrap()).unwrap()
}
fn frame(kind: u8, channel: u16, data: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&channel.to_be_bytes());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    out.push(AMQP_FRAME_END);
    out
}
#[test]
fn bound_listener_rejects_externally_exposed_addresses() {
    for raw in ["0.0.0.0:0", "192.0.2.1:0", "[::]:0"] {
        let addr: SocketAddr = raw.parse().unwrap();
        assert!(Listener::bind_loopback(addr, Limits::default(), 1).is_err());
    }
    assert!(Listener::bind_loopback("127.0.0.1:0".parse().unwrap(), Limits::default(), 0).is_err());
}
#[test]
fn accepts_real_tcp_frames_with_generation_fencing() {
    let listener = listener(2);
    let mut tcp = connect(&listener);
    let mut accepted = listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    assert_eq!(
        accepted.source(),
        SessionId {
            supervisor_epoch: 41,
            connection: 1
        }
    );
    let bytes = frame(1, 7, b"method");
    // Split header/bytes across network writes: read_exact must reassemble.
    std::thread::scope(|s| {
        s.spawn(|| {
            tcp.write_all(&bytes[..3]).unwrap();
            std::thread::sleep(Duration::from_millis(5));
            tcp.write_all(&bytes[3..]).unwrap();
        });
        let got = accepted.read_frame().unwrap();
        assert_eq!(
            got,
            Frame {
                kind: 1,
                channel: 7,
                payload: b"method".to_vec()
            }
        );
    });
    let mut tcp2 = connect(&listener);
    let mut accepted2 = listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    assert_eq!(accepted2.source().connection, 2);
    accepted2
        .send_frames(&[Frame {
            kind: 8,
            channel: 0,
            payload: vec![],
        }])
        .unwrap();
    let mut buffer = [0u8; 8];
    tcp2.read_exact(&mut buffer).unwrap();
    assert_eq!(buffer, frame(8, 0, &[]).as_slice());
}
#[test]
fn refuses_over_capacity_and_reclaims_on_drop() {
    let listener = listener(1);
    let _peer1 = connect(&listener);
    let session1 = listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    assert_eq!(listener.active_count(), 1);
    let _peer2 = connect(&listener);
    let err = listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .err()
        .unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(listener.active_count(), 1);
    drop(session1);
    assert_eq!(listener.active_count(), 0);
    let _peer3 = connect(&listener);
    assert!(listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .unwrap()
        .is_some());
}
#[test]
fn malformed_frames_fail_before_unbounded_allocation() {
    for input in [
        frame(8, 1, &[]),
        frame(99, 0, &[]),
        frame(2, 0, &[0; 14]),
        frame(3, 0, b"payload"),
        frame(1, 1, &[0, 0, 0, 0]),
    ] {
        let listener = listener(1);
        let mut peer = connect(&listener);
        let mut accepted = listener
            .accept_until(Instant::now() + Duration::from_secs(1))
            .unwrap()
            .unwrap();
        let mut corrupted = input.clone();
        if corrupted[0] == 1 {
            *corrupted.last_mut().unwrap() = 0;
        }
        peer.write_all(&corrupted).unwrap();
        assert!(accepted.read_frame().is_err());
    }
    let listener = listener(1);
    let mut peer = connect(&listener);
    let mut accepted = listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    let mut header = [0u8; 7];
    header[0] = 3;
    header[1..3].copy_from_slice(&1u16.to_be_bytes());
    header[3..7].copy_from_slice(&u32::MAX.to_be_bytes());
    peer.write_all(&header).unwrap();
    assert!(accepted.read_frame().is_err());
}
#[test]
fn bounded_mailbox_backpressure_never_silently_loses_mail() {
    let listener = listener(1);
    let mut tcp = connect(&listener);
    let mut session = listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    let (tx, rx) = sync_channel(1);
    tcp.write_all(&frame(1, 1, b"a")).unwrap();
    session.publish_frame(&tx).unwrap();
    tcp.write_all(&frame(1, 1, b"b")).unwrap();
    let err = session.publish_frame(&tx).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    let first = rx.try_recv().unwrap();
    assert_eq!(first.source, session.source());
    assert_eq!(first.frame.payload, b"a");
    // Caller must close/fail the connection on full admission; it cannot re-read b.
}
#[test]
fn rejects_bad_outgoing_frame_atomically() {
    let listener = listener(1);
    let mut peer = connect(&listener);
    peer.set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    let mut session = listener
        .accept_until(Instant::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    let err = session
        .send_frames(&[
            Frame {
                kind: 1,
                channel: 1,
                payload: b"good".to_vec(),
            },
            Frame {
                kind: 8,
                channel: 1,
                payload: vec![],
            },
        ])
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    let mut buf = [0u8; 1];
    assert!(
        peer.read(&mut buf).is_err(),
        "partial write before validation"
    );
}

#[test]
fn outbound_content_on_connection_channel_is_rejected_before_any_write() {
    for kind in [2u8, 3u8] {
        let listener = listener(1);
        let mut peer = connect(&listener);
        peer.set_read_timeout(Some(Duration::from_millis(150)))
            .unwrap();
        let mut session = listener
            .accept_until(Instant::now() + Duration::from_secs(1))
            .unwrap()
            .unwrap();
        let err = session
            .send_frames(&[
                Frame {
                    kind: 1,
                    channel: 0,
                    payload: vec![0, 10, 0, 10],
                },
                Frame {
                    kind,
                    channel: 0,
                    payload: vec![0; 14],
                },
            ])
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        let mut buf = [0u8; 1];
        assert!(peer.read(&mut buf).is_err(), "header must be prevalidated");
    }
}

#[test]
fn channel_zero_content_is_rejected_before_mailbox_admission() {
    // The transport must reject the header before reading any body and before
    // issuing guest mail, including when the peer only writes the 7-byte header.
    for kind in [2u8, 3u8] {
        let listener = listener(1);
        let mut peer = connect(&listener);
        let mut session = listener
            .accept_until(Instant::now() + Duration::from_secs(1))
            .unwrap()
            .unwrap();
        let (tx, rx) = sync_channel(1);
        let mut header = [0u8; 7];
        header[0] = kind;
        header[3..7].copy_from_slice(&u32::MAX.to_be_bytes());
        peer.write_all(&header).unwrap();
        let error = session.publish_frame(&tx).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(rx.try_recv().is_err(), "invalid channel-zero mail escaped");
        assert_eq!(
            listener.active_count(),
            1,
            "session credit changed on invalid ingress"
        );
        drop(session);
        assert_eq!(listener.active_count(), 0);
    }
}
