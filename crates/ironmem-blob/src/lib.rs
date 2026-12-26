#![doc = include_str!("../README.md")]
// Copyright 2026 ExecLayer Inc. SPDX-License-Identifier: Apache-2.0
//! Database-free storage for the plain zstd format used by IronMem CCR.
//! This module stores bytes only. Authorization and replay state belong to the host.
#![forbid(unsafe_code)]

use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

pub type Key = [u8; 32];

pub fn key(data: &[u8]) -> Key {
    Sha256::digest(data).into()
}

pub fn hex(id: &Key) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for byte in id {
        write!(out, "{byte:02x}").expect("write to String");
    }
    out
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, msg)
}

/// Immutable storage. Keys identify the original bytes, not the encoded frames.
/// A successful put must make a complete frame readable. Never replace an
/// existing frame. A duplicate returns false. Honor the byte cap before copying.
pub trait BlobStore: Send + Sync {
    fn put_if_absent(&self, id: &Key, frame: &[u8]) -> io::Result<bool>;
    fn fetch(&self, id: &Key, cap: usize) -> io::Result<Vec<u8>>;
}

/// Use one checked interface for reads and writes with any backend.
pub struct Blobs<'a> {
    backend: &'a dyn BlobStore,
    max_bytes: usize,
    frame_cap: usize,
}

impl<'a> Blobs<'a> {
    /// Limit applies per original object. Maximum supported size is 64 MiB.
    pub fn new(backend: &'a dyn BlobStore, max_bytes: usize) -> io::Result<Self> {
        if !(1..=64 * 1024 * 1024).contains(&max_bytes) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "invalid object limit",
            ));
        }
        Ok(Self {
            backend,
            max_bytes,
            frame_cap: max_bytes + max_bytes / 64 + 65536,
        })
    }

    pub fn put(&self, data: &[u8]) -> io::Result<Key> {
        if data.len() > self.max_bytes {
            return Err(invalid("object too large"));
        }
        let id = key(data);
        let frame = zstd::encode_all(data, 19)?;
        if frame.len() > self.frame_cap {
            return Err(invalid("frame too large"));
        }
        if !self.backend.put_if_absent(&id, &frame)? {
            // Existing frames might come from a different zstd release.
            if self.get(&id)? != data {
                return Err(invalid("conflicting object"));
            }
        }
        Ok(id)
    }

    pub fn get(&self, id: &Key) -> io::Result<Vec<u8>> {
        let frame = self.backend.fetch(id, self.frame_cap)?;
        if frame.len() > self.frame_cap {
            return Err(invalid("frame too large"));
        }
        let mut stream = zstd::Decoder::new(frame.as_slice())?;
        stream.window_log_max(26)?;
        let mut data = Vec::new();
        stream
            .take(self.max_bytes as u64 + 1)
            .read_to_end(&mut data)?;
        if data.len() > self.max_bytes {
            return Err(invalid("object too large"));
        }
        if key(&data) != *id {
            return Err(invalid("object digest mismatch"));
        }
        Ok(data)
    }
}

/// Ephemeral. Caps total encoded payload and number of unique objects.
pub struct MemoryStore {
    inner: Mutex<Memory>,
    max_frames: usize,
}
struct Memory {
    frames: HashMap<Key, Vec<u8>>,
    remaining: usize,
}
impl MemoryStore {
    pub fn new(max_frames: usize, max_encoded_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(Memory {
                frames: HashMap::new(),
                remaining: max_encoded_bytes,
            }),
            max_frames,
        }
    }
    fn lock(&self) -> io::Result<std::sync::MutexGuard<'_, Memory>> {
        self.inner
            .lock()
            .map_err(|_| io::Error::other("memory lock poisoned"))
    }
}
impl BlobStore for MemoryStore {
    fn put_if_absent(&self, id: &Key, frame: &[u8]) -> io::Result<bool> {
        let mut state = self.lock()?;
        if state.frames.contains_key(id) {
            return Ok(false);
        }
        if state.frames.len() >= self.max_frames || frame.len() > state.remaining {
            return Err(io::Error::other("memory capacity reached"));
        }
        state.remaining -= frame.len();
        state.frames.insert(*id, frame.to_vec());
        Ok(true)
    }
    fn fetch(&self, id: &Key, cap: usize) -> io::Result<Vec<u8>> {
        let state = self.lock()?;
        let bytes = state
            .frames
            .get(id)
            .ok_or_else(|| io::Error::from(ErrorKind::NotFound))?;
        if bytes.len() > cap {
            return Err(invalid("frame too large"));
        }
        Ok(bytes.clone())
    }
}

/// Use an existing private directory on a local filesystem with hard links.
/// Do not share a directory between tenants. Storage is unencrypted.
pub struct FileStore {
    dir: PathBuf,
}
impl FileStore {
    pub fn open(dir: impl AsRef<Path>) -> io::Result<Self> {
        let dir = dir.as_ref().canonicalize()?;
        if !dir.is_dir() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "expected directory",
            ));
        }
        Ok(Self { dir })
    }
}
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
static NEXT: AtomicU64 = AtomicU64::new(0);
impl BlobStore for FileStore {
    fn put_if_absent(&self, id: &Key, frame: &[u8]) -> io::Result<bool> {
        let final_path = self.dir.join(hex(id));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        for _ in 0..128 {
            let tmp = self.dir.join(format!(
                ".tmp-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let f = match options.open(&tmp) {
                Ok(f) => f,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let _cleanup = Cleanup(tmp.clone());
            let mut f = f;
            f.write_all(frame)?;
            f.sync_all()?;
            drop(f);
            let made = match fs::hard_link(&tmp, &final_path) {
                Ok(()) => true,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
                Err(e) => return Err(e),
            };
            #[cfg(unix)]
            File::open(&self.dir)?.sync_all()?;
            return Ok(made);
        }
        Err(io::Error::other("temporary file collision limit reached"))
    }
    fn fetch(&self, id: &Key, cap: usize) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        File::open(self.dir.join(hex(id)))?
            .take((cap as u64).saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() > cap {
            return Err(invalid("frame too large"));
        }
        Ok(bytes)
    }
}
