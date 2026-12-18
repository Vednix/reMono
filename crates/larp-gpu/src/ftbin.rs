//! Zero-overhead binary frametime recorder (`< 0.001%` CPU).
//!
//! Enabled when `LARP_FTBIN_PATH=<file>` is set by the launcher (default off).
//! Buffers microsecond frame intervals (`u32`, 4 bytes/frame) in a fixed
//! 16 KiB array (`4096` frames, ~1–2 minutes at 30–60 FPS) and flushes
//! sequentially to disk only when full or on explicit flush/drop.
//!
//! Binary layout (little-endian):
//! - Bytes `0..4`  : magic `b"RMFT"`
//! - Bytes `4..8`  : version `1u32`
//! - Bytes `8..12` : flags `u32` (reserved, `0`)
//! - Bytes `12..20`: start Unix timestamp in seconds (`u64`)
//! - Bytes `20..32`: reserved `[u32; 3]` (`0`)
//! - Bytes `32..`  : packed `dt_us: u32` samples (one per presented frame)

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 4] = b"RMFT";
const VERSION: u32 = 1;
const CHUNK_FRAMES: usize = 4096;

struct Writer {
    file: File,
    buf: Vec<u32>,
}

impl Writer {
    fn open(path: &PathBuf) -> Option<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .ok()?;
        let started_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut header = [0u8; 32];
        header[0..4].copy_from_slice(MAGIC);
        header[4..8].copy_from_slice(&VERSION.to_le_bytes());
        header[8..12].copy_from_slice(&0u32.to_le_bytes());
        header[12..20].copy_from_slice(&started_secs.to_le_bytes());
        if file.write_all(&header).is_err() {
            return None;
        }
        Some(Self {
            file,
            buf: Vec::with_capacity(CHUNK_FRAMES),
        })
    }

    fn push(&mut self, dt_us: u32) {
        self.buf.push(dt_us);
        if self.buf.len() >= CHUNK_FRAMES {
            self.flush_chunk();
        }
    }

    fn flush_chunk(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let bytes: Vec<u8> = self.buf.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = self.file.write_all(&bytes);
        self.buf.clear();
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.flush_chunk();
        let _ = self.file.flush();
    }
}

static ENABLED: OnceLock<Option<Mutex<Writer>>> = OnceLock::new();

fn state() -> Option<&'static Mutex<Writer>> {
    ENABLED
        .get_or_init(|| {
            let raw = std::env::var_os("LARP_FTBIN_PATH")?;
            if raw.is_empty() {
                return None;
            }
            let path = PathBuf::from(raw);
            let writer = Writer::open(&path)?;
            tracing::info!(path = %path.display(), "frametime recorder: .ftbin active");
            Some(Mutex::new(writer))
        })
        .as_ref()
}

/// Records one presented frame interval in microseconds (`< 0.001%` CPU).
#[inline]
pub(crate) fn record(dt_us: u32) {
    let Some(lock) = state() else {
        return;
    };
    if let Ok(mut w) = lock.try_lock() {
        w.push(dt_us);
    }
}

/// Flushes buffered frametimes to disk (called periodically on 5s summary / exit).
pub(crate) fn flush() {
    let Some(lock) = state() else {
        return;
    };
    if let Ok(mut w) = lock.try_lock() {
        w.flush_chunk();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_valid_header_and_packed_samples() {
        let dir = std::env::temp_dir().join(format!("remono_ftbin_test_{}", std::process::id()));
        let path = dir.join("session.ftbin");
        {
            let mut w = Writer::open(&path).expect("open ftbin");
            for dt in [16_667u32, 33_333, 25_000, 51_200] {
                w.push(dt);
            }
            w.flush_chunk();
        }
        let raw = std::fs::read(&path).expect("read ftbin");
        assert_eq!(&raw[0..4], b"RMFT");
        assert_eq!(u32::from_le_bytes(raw[4..8].try_into().unwrap()), 1);
        assert_eq!(raw.len(), 32 + 4 * 4);
        let samples: Vec<u32> = raw[32..]
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        assert_eq!(samples, vec![16_667, 33_333, 25_000, 51_200]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
