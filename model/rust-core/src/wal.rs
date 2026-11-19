//! Bounded, single-writer WAL oracle for classic queue durability experiments.
//!
//! This is not the Atto broker storage engine: it journals opaque byte records,
//! not queue ownership, topology or consumer settlement transitions. In
//! particular, a successful append must NEVER be wired to an AMQP publisher
//! confirm until the corresponding Atto state transition is durable.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const WAL_FILE: &str = "classic.wal";
pub const MANIFEST_FILE: &str = "classic.meta";
pub const LOCK_FILE: &str = "classic.lock";
pub const MAX_RECORD_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;

const WAL_MAGIC: &[u8; 8] = b"ARWAL001";
const META_MAGIC: &[u8; 8] = b"ARMETA01";
const HEADER_BYTES: u64 = 8;
const MANIFEST_BYTES: u64 = 20;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

fn regular_or_absent(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(true),
        Ok(_) => Err(invalid(
            "journal entry must be a regular file, never a symlink",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn manifest_bytes(committed: u64) -> [u8; MANIFEST_BYTES as usize] {
    let mut data = [0u8; MANIFEST_BYTES as usize];
    data[..8].copy_from_slice(META_MAGIC);
    data[8..16].copy_from_slice(&committed.to_le_bytes());
    let crc = crc32(&data[..16]);
    data[16..20].copy_from_slice(&crc.to_le_bytes());
    data
}

fn read_manifest(path: &Path) -> io::Result<u64> {
    if fs::metadata(path)?.len() != MANIFEST_BYTES {
        return Err(invalid("manifest length invalid"));
    }
    let raw = fs::read(path)?;
    if raw.len() != MANIFEST_BYTES as usize || &raw[..8] != META_MAGIC {
        return Err(invalid("manifest magic invalid"));
    }
    let expected = u32::from_le_bytes(raw[16..20].try_into().expect("fixed length"));
    if crc32(&raw[..16]) != expected {
        return Err(invalid("manifest checksum invalid"));
    }
    let committed = u64::from_le_bytes(raw[8..16].try_into().expect("fixed length"));
    if !(HEADER_BYTES..=MAX_LOG_BYTES).contains(&committed) {
        return Err(invalid("manifest offset invalid"));
    }
    Ok(committed)
}

fn replay(file: &mut File, committed: u64) -> io::Result<Vec<Vec<u8>>> {
    if file.metadata()?.len() < committed {
        return Err(invalid("committed WAL prefix truncated"));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut magic = [0u8; HEADER_BYTES as usize];
    file.read_exact(&mut magic)?;
    if &magic != WAL_MAGIC {
        return Err(invalid("WAL magic invalid"));
    }
    let mut offset = HEADER_BYTES;
    let mut records = Vec::new();
    while offset < committed {
        if committed - offset < 8 {
            return Err(invalid("partial committed WAL record"));
        }
        let mut len_bytes = [0u8; 4];
        file.read_exact(&mut len_bytes)?;
        let len = u32::from_le_bytes(len_bytes) as usize;
        if len > MAX_RECORD_BYTES {
            return Err(invalid("WAL record exceeds bound"));
        }
        let end = offset
            .checked_add(8)
            .and_then(|v| v.checked_add(len as u64))
            .ok_or_else(|| invalid("WAL record offset overflow"))?;
        if end > committed {
            return Err(invalid("committed WAL record crosses manifest boundary"));
        }
        let mut record = vec![0u8; len];
        file.read_exact(&mut record)?;
        let mut crc_bytes = [0u8; 4];
        file.read_exact(&mut crc_bytes)?;
        let expected = u32::from_le_bytes(crc_bytes);
        let mut checksum_input = Vec::with_capacity(4 + len);
        checksum_input.extend_from_slice(&len_bytes);
        checksum_input.extend_from_slice(&record);
        if crc32(&checksum_input) != expected {
            return Err(invalid("committed WAL record checksum invalid"));
        }
        records.push(record);
        offset = end;
    }
    Ok(records)
}

/// The parent directory must be private, trusted and pre-created. Files must
/// not be modified by any process that bypasses the advisory OS file lock.
/// Supported durability target: Linux local filesystems with working fsync and
/// atomic same-directory rename. Do not use a network filesystem.
#[derive(Debug)]
pub struct WalOracle {
    dir: PathBuf,
    wal: File,
    _lease: File,
    committed: u64,
    poisoned: bool,
}

impl WalOracle {
    /// Opens the WAL and replays only records present in its checksummed,
    /// directory-synced manifest. An unconfirmed trailing write is truncated;
    /// any corruption *inside* the committed prefix fails closed.
    pub fn open(dir: &Path) -> io::Result<(Self, Vec<Vec<u8>>)> {
        let meta = fs::symlink_metadata(dir)?;
        if !meta.file_type().is_dir() {
            return Err(invalid("journal directory must not be a symlink"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "journal directory must be private (mode 0700)",
                ));
            }
        }

        let lock_path = dir.join(LOCK_FILE);
        regular_or_absent(&lock_path)?;
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;
        lease.try_lock()?;
        let wal_path = dir.join(WAL_FILE);
        let meta_path = dir.join(MANIFEST_FILE);
        let temp_path = dir.join("classic.meta.tmp");
        let wal_exists = regular_or_absent(&wal_path)?;
        let meta_exists = regular_or_absent(&meta_path)?;
        regular_or_absent(&temp_path)?;
        if wal_exists != meta_exists {
            return Err(invalid(
                "partially initialized journal; manual recovery required",
            ));
        }

        let mut wal = if wal_exists {
            OpenOptions::new().read(true).write(true).open(&wal_path)?
        } else {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&wal_path)?
        };
        if !wal_exists {
            wal.write_all(WAL_MAGIC)?;
            wal.sync_all()?;
            let mut initial = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&meta_path)?;
            initial.write_all(&manifest_bytes(HEADER_BYTES))?;
            initial.sync_all()?;
            sync_directory(dir)?;
        }
        let committed = read_manifest(&meta_path)?;
        let records = replay(&mut wal, committed)?;
        if wal.metadata()?.len() > committed {
            // This may be a complete but unconfirmed record. It is *not*
            // committed merely because its checksum is valid.
            wal.set_len(committed)?;
            wal.sync_all()?;
        }
        if temp_path.exists() {
            // An interrupted manifest replacement left an uncommitted temp.
            // The previous verified manifest is always authoritative.
            fs::remove_file(&temp_path)?;
        }
        sync_directory(dir)?;
        Ok((
            Self {
                dir: dir.to_path_buf(),
                wal,
                _lease: lease,
                committed,
                poisoned: false,
            },
            records,
        ))
    }

    pub fn committed_offset(&self) -> u64 {
        self.committed
    }

    /// Returns only after WAL fsync, manifest file fsync, atomic replacement,
    /// and parent directory fsync. Any error poisons this writer; it cannot
    /// make further promises until a fresh verified replay.
    pub fn append(&mut self, payload: &[u8]) -> io::Result<u64> {
        if self.poisoned {
            return Err(io::Error::other("WAL writer poisoned; reopen and recover"));
        }
        if payload.len() > MAX_RECORD_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "WAL record too large",
            ));
        }
        let end = self
            .committed
            .checked_add(8)
            .and_then(|n| n.checked_add(payload.len() as u64))
            .ok_or_else(|| invalid("WAL offset overflow"))?;
        if end > MAX_LOG_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::OutOfMemory,
                "WAL capacity exhausted",
            ));
        }

        self.poisoned = true;
        let len_bytes = (payload.len() as u32).to_le_bytes();
        let mut input = Vec::with_capacity(4 + payload.len());
        input.extend_from_slice(&len_bytes);
        input.extend_from_slice(payload);
        let crc = crc32(&input).to_le_bytes();
        self.wal.seek(SeekFrom::Start(self.committed))?;
        self.wal.write_all(&input)?;
        self.wal.write_all(&crc)?;
        self.wal.sync_all()?;

        let temp = self.dir.join("classic.meta.tmp");
        let mut manifest = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        manifest.write_all(&manifest_bytes(end))?;
        manifest.sync_all()?;
        drop(manifest);
        fs::rename(&temp, self.dir.join(MANIFEST_FILE))?;
        sync_directory(&self.dir)?;
        self.committed = end;
        self.poisoned = false;
        Ok(end)
    }
}
