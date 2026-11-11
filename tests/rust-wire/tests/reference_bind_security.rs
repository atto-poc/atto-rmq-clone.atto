//! Black-box security check for the temporary, non-production Go AMQP fixture.
//! The main broker must still fail closed until native Atto + TLS/AuthZ land.
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn insecure_reference_denies_hostnames_wildcards_and_public_interfaces() {
    let Some(bin) = std::env::var_os("ATTO_RMQ_REFERENCE_BIN") else {
        eprintln!("reference executable not configured: CI provides ATTO_RMQ_REFERENCE_BIN");
        return;
    };
    for address in [
        "localhost:0",
        "LOCALHOST:0",
        "0.0.0.0:0",
        "[::]:0",
        "192.0.2.1:0",
        "not-a-loopback-name:0",
    ] {
        let mut child = Command::new(&bin)
            .arg("-listen")
            .arg(address)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("launch reference binary");
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if child.try_wait().expect("poll reference").is_some() {
                break;
            }
            if Instant::now() >= until {
                child.kill().expect("kill unsafe listener");
                let output = child.wait_with_output().unwrap();
                panic!(
                    "reference stayed live for unsafe {address}: {}",
                    String::from_utf8_lossy(&output.stdout)
                );
            }
            thread::sleep(Duration::from_millis(10));
        }
        let output = child.wait_with_output().unwrap();
        assert!(!output.status.success(), "unsafe address accepted: {address}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("refusing non-literal-loopback"),
            "unexpected failure for {address}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains("AMQP_LISTEN="),
            "unsafe listener became ready: {address}"
        );
    }
}
