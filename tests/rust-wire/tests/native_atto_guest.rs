//! Opt-in *real* Atto guest TCP test. Intentionally ignored in ordinary CI
//! until ATTO_NATIVE_GUEST_LAUNCHER points to a pinned compiler runner that
//! actually executes the .atto guest (e.g. Java PR #2894). It must not pass
//! from a Go or Rust mock server.
use std::env;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct Guest(Child);
impl Drop for Guest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
#[ignore = "requires a real, externally pinned AttoLang guest compiler/runner; execute with --ignored"]
fn compiled_atto_actor_echoes_binary_over_real_async_nio() {
    let launcher = env::var_os("ATTO_NATIVE_GUEST_LAUNCHER")
        .expect("ATTO_NATIVE_GUEST_LAUNCHER must be a real Atto guest execution command path");
    let mut child = Guest(
        Command::new(launcher)
            .arg("examples/native-async-nio-actor-echo.atto")
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn real Atto guest compiler/runner"),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut connected = None;
    while Instant::now() < deadline {
        if let Some(status) = child.0.try_wait().expect("guest status") {
            panic!("Atto guest exited before TCP readiness: {status}");
        }
        match TcpStream::connect("127.0.0.1:15673") {
            Ok(s) => { connected = Some(s); break; }
            Err(_) => thread::sleep(Duration::from_millis(25)),
        }
    }
    let mut conn = connected.expect("compiled Atto guest did not listen on loopback");
    conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    conn.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let payload = [0xff, 0x00, 0x0d, 0x0a, 0x07];
    conn.write_all(&payload).unwrap();
    let mut echo = [0u8; 5];
    conn.read_exact(&mut echo).unwrap();
    assert_eq!(echo, payload);
    drop(conn);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(status.success(), "Atto guest terminated with {status}");
            break;
        }
        assert!(Instant::now() < deadline, "Atto guest never terminated cleanly");
        thread::sleep(Duration::from_millis(10));
    }
}
