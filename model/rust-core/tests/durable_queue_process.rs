#![cfg(unix)]
//! Real OS-process SIGKILL and WAL replay for the independent Rust owner.
//! Atto guest actor execution remains NOT_EXECUTED.
use atto_rmq_classic_model::durable_queue::DurableQueueOwner;
use atto_rmq_classic_model::wal::WalOracle;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SERIAL: AtomicU64 = AtomicU64::new(0);

struct PrivateDir(PathBuf);
impl PrivateDir {
    fn new() -> Self {
        let unique = SERIAL.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "atto-rmq-owner-{}-{stamp}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("private directory creation");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("permissions");
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for PrivateDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove temp dir");
    }
}

fn sigkill_after_durable_receipt(dir: &Path, mode: &str, receipt: &str) {
    let executable = env!("CARGO_BIN_EXE_durable_queue_child");
    let mut child = Command::new(executable)
        .arg(mode)
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn durable owner process");
    let mut output = String::new();
    let count = BufReader::new(child.stdout.take().expect("stdout"))
        .read_line(&mut output)
        .expect("read durable confirmation");
    if count == 0 || !output.starts_with(receipt) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("durable child gave no matching receipt: {output:?}");
    }
    child.kill().expect("SIGKILL durable owner process");
    let status = child.wait().expect("reap durable owner process");
    assert!(
        !status.success(),
        "process must be killed, not exit normally"
    );
}

#[test]
fn acknowledged_enqueue_survives_real_sigkill_then_ack_survives_restart() {
    let d = PrivateDir::new();
    sigkill_after_durable_receipt(d.path(), "append-hold", "ACKED id=0 ");
    let mut owner = DurableQueueOwner::open(d.path()).expect("replay after SIGKILL");
    assert_eq!(owner.ready_count(), 1);
    assert_eq!(owner.next_id(), 1);
    assert_eq!(owner.charged_bytes(), b"confirmed-payload".len());
    let epoch = owner.generation();
    let m = owner.reserve(epoch).unwrap().expect("confirmed record");
    assert_eq!(m.payload, b"confirmed-payload");
    assert!(!m.redelivered);
    owner.ack(epoch, m.id).unwrap();
    drop(owner);
    let owner = DurableQueueOwner::open(d.path()).unwrap();
    assert_eq!(owner.ready_count(), 0);
    assert_eq!(owner.charged_bytes(), 0);
    assert_eq!(owner.next_id(), 1, "message IDs never recycle after ACK");
}

#[test]
fn unacknowledged_lease_requeues_on_real_sigkill_and_fences_old_epoch() {
    let d = PrivateDir::new();
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let old_epoch = owner.generation();
    assert_eq!(owner.enqueue(old_epoch, b"survive-unsettled").unwrap(), 0);
    drop(owner);

    sigkill_after_durable_receipt(d.path(), "reserve-hold", "RESERVED id=0 ");
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let epoch = owner.generation();
    assert!(epoch > old_epoch);
    assert_eq!(owner.ready_count(), 1);
    assert_eq!(owner.unsettled_count(), 0);
    assert!(owner.reserve(old_epoch).is_err());
    assert!(owner.enqueue(old_epoch, b"stale write").is_err());
    assert!(owner.ack(old_epoch, 0).is_err());
    let m = owner.reserve(epoch).unwrap().unwrap();
    assert!(m.redelivered);
    assert_eq!(m.payload, b"survive-unsettled");
    owner.nack_requeue(epoch, m.id).unwrap();
    let again = owner.reserve(epoch).unwrap().unwrap();
    assert!(again.redelivered);
    owner.ack(epoch, again.id).unwrap();
    assert!(
        owner.ack(epoch, again.id).is_err(),
        "double settlement rejected"
    );
    assert_eq!(owner.charged_bytes(), 0);
}

#[test]
fn fsynced_ack_stays_settled_after_real_sigkill() {
    let d = PrivateDir::new();
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let epoch = owner.generation();
    owner.enqueue(epoch, b"settle-before-crash").unwrap();
    drop(owner);
    sigkill_after_durable_receipt(d.path(), "settle-hold", "SETTLED id=0 ");
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    assert_eq!(owner.ready_count(), 0);
    assert_eq!(owner.unsettled_count(), 0);
    assert_eq!(owner.charged_bytes(), 0);
    let epoch = owner.generation();
    assert!(owner.reserve(epoch).unwrap().is_none());
    assert_eq!(owner.enqueue(epoch, b"after-crash").unwrap(), 1);
}

#[test]
fn valid_wal_checksum_does_not_authorize_invalid_queue_command() {
    let d = PrivateDir::new();
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let epoch = owner.generation();
    owner.enqueue(epoch, b"committed").unwrap();
    drop(owner);
    let (mut raw, _) = WalOracle::open(d.path()).unwrap();
    raw.append(b"not-an-actor-event").unwrap();
    drop(raw);
    assert!(
        DurableQueueOwner::open(d.path()).is_err(),
        "a committed but invalid actor event must fail replay closed"
    );
}
