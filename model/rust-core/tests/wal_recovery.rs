use atto_rmq_classic_model::wal::{
    WalOracle, LOCK_FILE, MANIFEST_FILE, MAX_RECORD_BYTES, WAL_FILE,
};
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static UNIQUE: AtomicU64 = AtomicU64::new(0);

struct PrivateDir(PathBuf);
impl PrivateDir {
    fn new() -> Self {
        let id = UNIQUE.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("atto-rmq-wal-{}-{stamp}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for PrivateDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn committed_bytes_survive_reopen_in_order() {
    let d = PrivateDir::new();
    let (mut writer, empty) = WalOracle::open(d.path()).unwrap();
    assert!(empty.is_empty());
    writer.append(b"enqueue:1").unwrap();
    writer.append(b"ack:1").unwrap();
    writer.append(&[0, 255, 0, 17]).unwrap();
    let offset = writer.committed_offset();
    drop(writer);
    let (writer, replayed) = WalOracle::open(d.path()).unwrap();
    assert_eq!(
        replayed,
        vec![
            b"enqueue:1".to_vec(),
            b"ack:1".to_vec(),
            vec![0, 255, 0, 17]
        ]
    );
    assert_eq!(writer.committed_offset(), offset);
}

#[test]
fn torn_or_complete_uncommitted_tail_is_discarded() {
    let d = PrivateDir::new();
    let (mut writer, _) = WalOracle::open(d.path()).unwrap();
    writer.append(b"confirmed").unwrap();
    let committed = writer.committed_offset();
    drop(writer);
    // A crash may happen after WAL fsync, before manifest atomic replace.
    let mut wal = OpenOptions::new()
        .append(true)
        .open(d.path().join(WAL_FILE))
        .unwrap();
    wal.write_all(b"uncommitted-extra-bytes").unwrap();
    wal.sync_all().unwrap();
    drop(wal);
    // Crash during manifest creation leaves a temporary file. Only the
    // preexisting checksummed manifest may govern replay.
    fs::write(d.path().join("classic.meta.tmp"), b"incomplete").unwrap();
    let (writer, records) = WalOracle::open(d.path()).unwrap();
    assert_eq!(records, vec![b"confirmed".to_vec()]);
    assert_eq!(writer.committed_offset(), committed);
    assert_eq!(
        fs::metadata(d.path().join(WAL_FILE)).unwrap().len(),
        committed
    );
    assert!(!d.path().join("classic.meta.tmp").exists());
}

#[test]
fn committed_record_checksum_damage_fails_closed() {
    let d = PrivateDir::new();
    let (mut writer, _) = WalOracle::open(d.path()).unwrap();
    writer.append(b"data").unwrap();
    drop(writer);
    let mut wal = OpenOptions::new()
        .write(true)
        .open(d.path().join(WAL_FILE))
        .unwrap();
    // WAL magic occupies 8 bytes; record length occupies the next 4.
    wal.seek(SeekFrom::Start(12)).unwrap();
    wal.write_all(b"X").unwrap();
    wal.sync_all().unwrap();
    assert_eq!(
        WalOracle::open(d.path()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn committed_length_truncation_never_masquerades_as_torn_tail() {
    let d = PrivateDir::new();
    let (mut writer, _) = WalOracle::open(d.path()).unwrap();
    writer.append(b"committed").unwrap();
    let length = writer.committed_offset();
    drop(writer);
    let wal = OpenOptions::new()
        .write(true)
        .open(d.path().join(WAL_FILE))
        .unwrap();
    wal.set_len(length - 1).unwrap();
    wal.sync_all().unwrap();
    assert_eq!(
        WalOracle::open(d.path()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn corrupt_manifest_is_never_reconstructed_from_unconfirmed_wal() {
    let d = PrivateDir::new();
    let (mut writer, _) = WalOracle::open(d.path()).unwrap();
    writer.append(b"confirmed").unwrap();
    drop(writer);
    let mut meta = OpenOptions::new()
        .write(true)
        .open(d.path().join(MANIFEST_FILE))
        .unwrap();
    meta.seek(SeekFrom::Start(10)).unwrap();
    meta.write_all(&[0xff]).unwrap();
    meta.sync_all().unwrap();
    assert_eq!(
        WalOracle::open(d.path()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn concurrent_storage_lease_rejects_second_writer() {
    let d = PrivateDir::new();
    let (mut first, _) = WalOracle::open(d.path()).unwrap();
    let result = WalOracle::open(d.path());
    assert!(result.is_err(), "must never admit two WAL writers");
    first.append(b"one").unwrap();
    drop(first);
    assert_eq!(WalOracle::open(d.path()).unwrap().1, vec![b"one".to_vec()]);
}

#[test]
fn oversized_record_is_rejected_before_any_write_or_poison() {
    let d = PrivateDir::new();
    let (mut writer, _) = WalOracle::open(d.path()).unwrap();
    let at = writer.committed_offset();
    assert!(writer.append(&vec![0; MAX_RECORD_BYTES + 1]).is_err());
    assert_eq!(writer.committed_offset(), at);
    writer.append(b"still-good").unwrap();
    drop(writer);
    assert_eq!(
        WalOracle::open(d.path()).unwrap().1,
        vec![b"still-good".to_vec()]
    );
}

#[test]
fn hundreds_of_variable_length_binary_records_replay_byte_identically() {
    let d = PrivateDir::new();
    let (mut writer, _) = WalOracle::open(d.path()).unwrap();
    let mut wanted = Vec::new();
    let mut seed = 0xA770_2026u64;
    for i in 0..256 {
        let mut data = vec![0u8; i % 97];
        for byte in &mut data {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *byte = seed as u8;
        }
        writer.append(&data).unwrap();
        wanted.push(data);
    }
    drop(writer);
    assert_eq!(WalOracle::open(d.path()).unwrap().1, wanted);
}

#[test]
fn manifest_temp_collision_poison_and_restart_discards_unconfirmed_append() {
    let d = PrivateDir::new();
    let (mut writer, _) = WalOracle::open(d.path()).unwrap();
    writer.append(b"acknowledged").unwrap();
    let committed = writer.committed_offset();
    let temp = d.path().join("classic.meta.tmp");
    fs::write(&temp, b"leftover-uncommitted-manifest").unwrap();

    // The WAL append and fsync may succeed, but the manifest update must not
    // claim success when the temporary path cannot be created exclusively.
    assert_eq!(
        writer.append(b"unacknowledged").unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(writer.committed_offset(), committed);
    assert!(
        writer.append(b"unsafe-retry").is_err(),
        "writer must remain poisoned"
    );
    drop(writer);

    // The previously acknowledged prefix must survive; no unconfirmed bytes
    // may be promoted even if a complete record reached the WAL.
    let (recovered, records) = WalOracle::open(d.path()).unwrap();
    assert_eq!(records, vec![b"acknowledged".to_vec()]);
    assert_eq!(recovered.committed_offset(), committed);
    assert!(!temp.exists());
    assert_eq!(
        fs::metadata(d.path().join(WAL_FILE)).unwrap().len(),
        committed
    );
}

#[cfg(unix)]
#[test]
fn symlinked_lock_wal_and_manifest_are_rejected() {
    use std::os::unix::fs::symlink;
    for name in [LOCK_FILE, WAL_FILE, MANIFEST_FILE] {
        let d = PrivateDir::new();
        let outside = d.path().join("outside");
        fs::write(&outside, b"do not touch").unwrap();
        symlink(&outside, d.path().join(name)).unwrap();
        assert!(WalOracle::open(d.path()).is_err(), "{name}");
        assert_eq!(fs::read(&outside).unwrap(), b"do not touch");
    }
}

#[cfg(unix)]
#[test]
fn journal_in_world_readable_directory_is_denied() {
    use std::os::unix::fs::PermissionsExt;
    let d = PrivateDir::new();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        WalOracle::open(d.path()).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
}
