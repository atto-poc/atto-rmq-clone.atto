#![cfg(unix)]
//! Real OS-process SIGKILL and WAL replay for the independent Rust owner.
//! Atto guest actor execution remains NOT_EXECUTED.
use atto_rmq_classic_model::durable_queue::DurableQueueOwner;
use atto_rmq_classic_model::wal::{WalOracle, MANIFEST_FILE, WAL_FILE};
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;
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

    // A wedged child must never hold the entire test job indefinitely.
    // The reader thread owns the pipe and exits once the parent kills/reaps.
    let stdout = child.stdout.take().expect("child stdout");
    let (tx, rx) = mpsc::sync_channel(1);
    let reader = std::thread::spawn(move || {
        let mut line = String::new();
        let outcome = BufReader::new(stdout)
            .read_line(&mut line)
            .map(|count| (count, line));
        let _ = tx.send(outcome);
    });
    let outcome = rx.recv_timeout(Duration::from_secs(15));
    // We deliberately kill *before* joining the pipe reader even on failure.
    // No receipt, delayed receipt, or spontaneous exit counts as a kill test.
    let alive_at_kill = child.try_wait().expect("inspect child").is_none();
    if alive_at_kill {
        child.kill().expect("send SIGKILL to durable owner");
    }
    let status = child.wait().expect("reap durable owner process");
    reader
        .join()
        .expect("join stdout reader after process retirement");
    let (count, output) = outcome
        .expect("durable child did not produce a receipt before deadline")
        .expect("read durable confirmation");
    assert!(
        count > 0 && output.starts_with(receipt),
        "wrong receipt: {output:?}"
    );
    assert!(alive_at_kill, "durable child quit before SIGKILL");
    assert_eq!(
        status.signal(),
        Some(9),
        "durable child must really terminate by SIGKILL, not other failure"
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

/// Tests below use an independently CRC-checked WAL append to inject events
/// that look physically committed, but violate the queue protocol.
fn encoded_event(kind: u8, generation: u64, id: u64, payload: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(25 + payload.len());
    data.extend_from_slice(b"DQA1");
    data.push(kind);
    data.extend_from_slice(&generation.to_le_bytes());
    data.extend_from_slice(&id.to_le_bytes());
    data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    data.extend_from_slice(payload);
    data
}

#[test]
fn rejected_commands_do_not_mutate_durable_bytes_or_consume_ids() {
    let d = PrivateDir::new();
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let generation = owner.generation();
    assert_eq!(owner.enqueue(generation, b"valid").unwrap(), 0);
    let wal_before = fs::read(d.path().join(WAL_FILE)).unwrap();
    let manifest_before = fs::read(d.path().join(MANIFEST_FILE)).unwrap();

    assert!(owner.enqueue(generation + 1, b"stale").is_err());
    assert!(owner.reserve(generation + 1).is_err());
    assert!(
        owner.ack(generation, 0).is_err(),
        "an undelivered message cannot be ACKed"
    );
    assert!(owner.nack_requeue(generation, 0).is_err());
    assert!(owner
        .enqueue(generation, &vec![0u8; 4 * 1024 * 1024])
        .is_err());

    assert_eq!(owner.ready_count(), 1);
    assert_eq!(owner.next_id(), 1);
    assert_eq!(owner.charged_bytes(), b"valid".len());
    assert_eq!(fs::read(d.path().join(WAL_FILE)).unwrap(), wal_before);
    assert_eq!(
        fs::read(d.path().join(MANIFEST_FILE)).unwrap(),
        manifest_before
    );

    // Input admission failures must not poison a sound WAL owner.
    assert_eq!(owner.enqueue(generation, b"after-denials").unwrap(), 1);
    drop(owner);
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let epoch = owner.generation();
    assert_eq!(owner.reserve(epoch).unwrap().unwrap().payload, b"valid");
    assert_eq!(
        owner.reserve(epoch).unwrap().unwrap().payload,
        b"after-denials"
    );
}

#[test]
fn replay_restores_multiple_outstanding_leases_in_fifo_order() {
    let d = PrivateDir::new();
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let generation = owner.generation();
    for payload in [b"zero".as_slice(), b"one", b"two"] {
        owner.enqueue(generation, payload).unwrap();
    }
    assert_eq!(owner.reserve(generation).unwrap().unwrap().id, 0);
    assert_eq!(owner.reserve(generation).unwrap().unwrap().id, 1);
    assert_eq!(owner.unsettled_count(), 2);
    drop(owner);

    let mut restarted = DurableQueueOwner::open(d.path()).unwrap();
    let next = restarted.generation();
    assert!(next > generation);
    assert_eq!(restarted.unsettled_count(), 0);
    let a = restarted.reserve(next).unwrap().unwrap();
    let b = restarted.reserve(next).unwrap().unwrap();
    let c = restarted.reserve(next).unwrap().unwrap();
    assert_eq!((a.id, b.id, c.id), (0, 1, 2));
    assert!(a.redelivered && b.redelivered);
    assert!(!c.redelivered);
    for message in [a, b, c] {
        restarted.ack(next, message.id).unwrap();
    }
    drop(restarted);
    let restarted = DurableQueueOwner::open(d.path()).unwrap();
    assert_eq!(restarted.ready_count(), 0);
    assert_eq!(restarted.charged_bytes(), 0);
}

#[test]
fn forged_physically_valid_events_fail_queue_replay_without_mutating_disk() {
    for variant in 0..8 {
        let d = PrivateDir::new();
        let mut owner = DurableQueueOwner::open(d.path()).unwrap();
        let generation = owner.generation();
        owner.enqueue(generation, b"first").unwrap();
        drop(owner);

        let mut data = match variant {
            0 => encoded_event(2, generation, 0, b"duplicate-id"),
            1 => encoded_event(3, generation, 1, b""),
            2 => encoded_event(4, generation, 0, b""),
            3 => encoded_event(5, generation, 0, b""),
            4 => encoded_event(1, generation + 2, 0, b""),
            5 => encoded_event(2, 0, 1, b""),
            6 => encoded_event(255, generation, 1, b""),
            _ => encoded_event(4, generation, 0, b"illicit-ack-payload"),
        };
        if variant == 7 {
            // Frame remains WAL-CRC valid; actor envelope forbids ACK payload.
            assert!(!data.is_empty());
        }
        let (mut wal, _) = WalOracle::open(d.path()).unwrap();
        wal.append(&data).unwrap();
        drop(wal);
        data.fill(0);
        let wal_before = fs::read(d.path().join(WAL_FILE)).unwrap();
        let manifest_before = fs::read(d.path().join(MANIFEST_FILE)).unwrap();

        assert!(
            DurableQueueOwner::open(d.path()).is_err(),
            "bad physically committed queue event variant {variant} was accepted"
        );
        assert_eq!(fs::read(d.path().join(WAL_FILE)).unwrap(), wal_before);
        assert_eq!(
            fs::read(d.path().join(MANIFEST_FILE)).unwrap(),
            manifest_before
        );
    }
}

#[test]
fn two_durable_owners_never_hold_the_same_writer_lease() {
    let d = PrivateDir::new();
    let first = DurableQueueOwner::open(d.path()).unwrap();
    let epoch = first.generation();
    assert!(DurableQueueOwner::open(d.path()).is_err());
    drop(first);
    let second = DurableQueueOwner::open(d.path()).unwrap();
    assert!(second.generation() > epoch);
}

#[test]
fn failed_manifest_commit_poisons_owner_until_verified_reopen() {
    let d = PrivateDir::new();
    let mut owner = DurableQueueOwner::open(d.path()).unwrap();
    let generation = owner.generation();
    owner
        .enqueue(generation, b"committed-before-error")
        .unwrap();
    let next = owner.next_id();
    let ready = owner.ready_count();
    let bytes = owner.charged_bytes();

    // Deterministic I/O failure after WAL write/fsync, before manifest rename.
    // The fixed temp name must be created exclusively: EEXIST denies commit.
    let colliding_temp = d.path().join("classic.meta.tmp");
    fs::write(&colliding_temp, b"collision").unwrap();
    assert!(owner.enqueue(generation, b"not-committed").is_err());
    assert_eq!(owner.next_id(), next);
    assert_eq!(owner.ready_count(), ready);
    assert_eq!(owner.charged_bytes(), bytes);
    assert!(
        owner
            .enqueue(generation, b"must-not-retry-poisoned")
            .is_err(),
        "a failed commit must poison subsequent commands until replay"
    );
    drop(owner);

    let mut recovered = DurableQueueOwner::open(d.path()).unwrap();
    let new_generation = recovered.generation();
    assert!(new_generation > generation);
    assert_eq!(recovered.next_id(), next);
    assert_eq!(recovered.ready_count(), ready);
    assert_eq!(recovered.charged_bytes(), bytes);
    assert!(!colliding_temp.exists(), "replay removes uncommitted temp");
    assert!(recovered.enqueue(generation, b"stale").is_err());
    let message = recovered.reserve(new_generation).unwrap().unwrap();
    assert_eq!(message.payload, b"committed-before-error");
    assert!(recovered.reserve(new_generation).unwrap().is_none());
    recovered.ack(new_generation, message.id).unwrap();
    assert_eq!(
        recovered.enqueue(new_generation, b"after-replay").unwrap(),
        next
    );
}
