//! How much system memory the RAM→VRAM texture cache may hold: automatically from free RAM and commit headroom,
//! off, or a fixed number of MiB. Set in F1 → Memory (`host_cache`) and applied at once.

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Automatic: as much as the headroom safely allows, up to a quarter of the PC's memory and the largest tier.
const AUTO: u64 = u64::MAX;
/// Off: no snapshots are captured and existing ones are released.
const OFF: u64 = 0;
/// The most automatic mode may take (and the largest fixed choice offered by the menu).
const MAX_AUTO: u64 = 16 << 30;
/// Memory left for Windows and the rest of the program before any cache is allowed.
const RESERVE: u64 = 2 << 30;
const MIB: u64 = 1 << 20;

const TIERS: [u64; 11] = [16 << 30, 12 << 30, 8 << 30, 6 << 30, 4 << 30, 3 << 30, 2 << 30, 1536 << 20, 1 << 30, 512 << 20, 256 << 20];

/// The values F1's row offers, in its order: automatic first, off, then fixed MiB.
pub(crate) const CHOICES: &[&str] = &["auto", "0", "256", "512", "1024", "2048", "3072", "4096", "6144", "8192", "12288", "16384"];

static CHOICE: AtomicU64 = AtomicU64::new(AUTO);
/// Card VRAM budget reported by `files.rs` once the adapter is known (0 = unknown yet).
static CARD_ROOM: AtomicU64 = AtomicU64::new(0);

/// Records the card's DXGI local VRAM budget so smart `auto` sizing knows whether the GPU has plentiful VRAM.
pub(crate) fn set_card_room(bytes: u64) {
    if bytes > 0 {
        CARD_ROOM.store(bytes, Relaxed);
    }
}

/// Whether smart storage/VRAM-aware `auto` sizing (`LARP_REMONO_HOST_CACHE_SMART`, opt-out `=0`) is enabled.
pub(crate) fn smart_auto_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var("LARP_REMONO_HOST_CACHE_SMART")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    })
}

/// Detects whether the drive holding the game files incurs mechanical seek penalty (HDD vs SSD/NVMe)
/// using Win32 `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageDeviceSeekPenaltyProperty`, zero admin needed).
/// Returns `Some(true)` for HDD, `Some(false)` for SSD/NVMe, or `None` if indeterminate.
fn detect_game_drive_is_hdd() -> Option<bool> {
    let dir = std::env::var("LARP_GAME_DIR").ok().filter(|s| !s.trim().is_empty());
    let drive_letter = dir
        .as_deref()
        .and_then(|p| {
            let bytes = p.as_bytes();
            (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()).then_some(bytes[0].to_ascii_uppercase() as char)
        })
        .unwrap_or('C');
    let vol: Vec<u16> = format!("\\\\.\\{drive_letter}:\0").encode_utf16().collect();
    // SAFETY: zero access asks only for device metadata; handle is always closed if valid.
    unsafe {
        let handle = CreateFileW(
            vol.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return None;
        }
        #[repr(C)]
        struct StoragePropertyQuery {
            property_id: u32,
            query_type: u32,
            additional: [u8; 4],
        }
        #[repr(C)]
        struct DeviceSeekPenaltyDescriptor {
            version: u32,
            size: u32,
            incurs_seek_penalty: u8,
            _pad: [u8; 3],
        }
        const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
        const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;
        const PROPERTY_STANDARD_QUERY: u32 = 0;
        let query = StoragePropertyQuery {
            property_id: STORAGE_DEVICE_SEEK_PENALTY_PROPERTY,
            query_type: PROPERTY_STANDARD_QUERY,
            additional: [0; 4],
        };
        let mut out = DeviceSeekPenaltyDescriptor { version: 0, size: 0, incurs_seek_penalty: 0, _pad: [0; 3] };
        let mut returned = 0u32;
        let ok = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            (&raw mut out).cast(),
            std::mem::size_of::<DeviceSeekPenaltyDescriptor>() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        );
        CloseHandle(handle);
        if ok != 0 && returned as usize >= 9 {
            Some(out.incurs_seek_penalty != 0)
        } else {
            None
        }
    }
}

/// Cached storage type (`true` = mechanical HDD or indeterminate fallback; `false` = confirmed SSD/NVMe).
pub(crate) fn game_drive_is_hdd() -> bool {
    static IS_HDD: OnceLock<bool> = OnceLock::new();
    *IS_HDD.get_or_init(|| match detect_game_drive_is_hdd() {
        Some(false) => false,
        Some(true) | None => true,
    })
}

/// Pure policy helper for smart `auto` RAM→VRAM texture cache cap.
/// - Confirmed SSD/NVMe + plentiful VRAM (`>= 10 GiB`): `0` (avoids 1.8+ GiB GPU-visible Shared VRAM bloat & copy-queue jitter).
/// - Confirmed SSD/NVMe + tight VRAM (`< 10 GiB`, e.g. 4–8 GB cards): cap at `1 GiB`.
/// - Mechanical HDD (or indeterminate): cap at `2 GiB` so evicted textures reload from RAM without HDD seek hitches or 16+ GiB RAM bloat.
fn smart_auto_cap(is_hdd: bool, card_room: u64) -> u64 {
    const GIB: u64 = 1 << 30;
    if is_hdd {
        2 * GIB
    } else if card_room >= 10 * GIB {
        0
    } else {
        1 * GIB
    }
}

/// What the cache has now, for F3 and the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    pub(crate) limit: u64,
    pub(crate) used: u64,
    pub(crate) entries: u64,
    pub(crate) saved: u64,
    pub(crate) restores: u64,
    pub(crate) errors: u64,
    pub(crate) captures: u64,
    pub(crate) refresh: u64,
    pub(crate) capacity_evicted: u64,
    pub(crate) expired: u64,
    pub(crate) expired_asked: u64,
    pub(crate) skipped: u64,
    pub(crate) skipped_no_pressure: u64,
    pub(crate) pending_peak: u64,
    pub(crate) duplicate_bytes: u64,
    pub(crate) duplicate_peak: u64,
}

/// What the cache's own books say, published together.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Meter {
    pub(crate) limit: u64,
    pub(crate) used: u64,
    pub(crate) entries: u64,
    pub(crate) captures: u64,
    pub(crate) refresh: u64,
    pub(crate) capacity_evicted: u64,
    pub(crate) expired: u64,
    pub(crate) expired_asked: u64,
    pub(crate) skipped: u64,
    pub(crate) skipped_no_pressure: u64,
    pub(crate) pending_peak: u64,
    pub(crate) duplicate_bytes: u64,
    pub(crate) duplicate_peak: u64,
}

static STATS: Mutex<Stats> = Mutex::new(Stats {
    limit: 0,
    used: 0,
    entries: 0,
    saved: 0,
    restores: 0,
    errors: 0,
    captures: 0,
    refresh: 0,
    capacity_evicted: 0,
    expired: 0,
    expired_asked: 0,
    skipped: 0,
    skipped_no_pressure: 0,
    pending_peak: 0,
    duplicate_bytes: 0,
    duplicate_peak: 0,
});

fn books() -> std::sync::MutexGuard<'static, Stats> {
    STATS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn stats() -> Stats {
    *books()
}

/// A new set of books starts with nothing kept.
pub(crate) fn reset() {
    *books() = Stats::default();
}

pub(crate) fn set_limit(bytes: u64) {
    books().limit = bytes;
}

pub(crate) fn publish(meter: Meter) {
    let mut s = books();
    s.limit = meter.limit;
    s.used = meter.used;
    s.entries = meter.entries;
    s.captures = meter.captures;
    s.refresh = meter.refresh;
    s.capacity_evicted = meter.capacity_evicted;
    s.expired = meter.expired;
    s.expired_asked = meter.expired_asked;
    s.skipped = meter.skipped;
    s.skipped_no_pressure = meter.skipped_no_pressure;
    s.pending_peak = meter.pending_peak;
    s.duplicate_bytes = meter.duplicate_bytes;
    s.duplicate_peak = meter.duplicate_peak;
}

pub(crate) fn hit(bytes: u64) {
    let mut s = books();
    s.saved = s.saved.saturating_add(bytes);
}

pub(crate) fn restored() {
    let mut s = books();
    s.restores = s.restores.saturating_add(1);
}

pub(crate) fn failed() {
    let mut s = books();
    s.errors = s.errors.saturating_add(1);
}

fn parse(text: &str) -> Option<u64> {
    match text.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(AUTO),
        "0" | "off" => Some(OFF),
        other => other.parse::<u64>().ok().filter(|&mib| mib > 0 && mib <= MAX_AUTO / MIB).map(|mib| mib * MIB),
    }
}

fn cache_name(value: u64) -> String {
    match value {
        AUTO => "auto".to_owned(),
        OFF => "off".to_owned(),
        bytes => format!("{} MiB", bytes / MIB),
    }
}

/// Sets the row's value (`auto`, `0`/`off`, or a fixed number of MiB). Counts at once; `false` for a value it does not have.
pub(crate) fn set(text: &str) -> bool {
    let Some(value) = parse(text) else { return false };
    let old = CHOICE.swap(value, Relaxed);
    if old != value {
        let allowed = if let Some(files) = super::handles::files() {
            files.refresh_host_cache();
            stats().limit
        } else {
            let allowed = allowed_bytes(stats().used);
            set_limit(allowed);
            allowed
        };
        tracing::info!("PC renderer: RAM-VRAM texture cache: {} (allowed {} MiB)", cache_name(value), allowed >> 20);
    }
    true
}

/// What this PC has free now, in physical memory and commit, and its physical memory in all.
fn free_memory() -> Option<(u64, u64, u64)> {
    // SAFETY: a plain question with a structure that says how large it is.
    let said = unsafe {
        let mut all: MEMORYSTATUSEX = std::mem::zeroed();
        all.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut all) != 0).then_some(all)
    };
    said.map(|all| (all.ullAvailPhys, all.ullAvailPageFile, all.ullTotalPhys))
}

/// The bytes that may be used with `used` already held by the cache. The cache's own bytes are added back so that
/// filling the cache does not lower the very limit it is filling against.
fn room(avail_phys: u64, avail_page: u64, used: u64) -> u64 {
    avail_phys.saturating_add(used).min(avail_page.saturating_add(used)).saturating_sub(RESERVE)
}

/// The most that automatic takes of a PC with so much memory: a quarter. (What is free as the world loads is not free for long on a PC
/// with 16 GiB. Windows says a little less than what is built in.)
fn quarter(total_phys: u64) -> u64 {
    total_phys.next_multiple_of(4 << 30) / 4
}

fn allowed_for(choice: u64, avail_phys: u64, avail_page: u64, total_phys: u64, used: u64) -> u64 {
    match choice {
        OFF => 0,
        AUTO => {
            let room = room(avail_phys, avail_page, used).min(MAX_AUTO).min(quarter(total_phys));
            TIERS.iter().copied().filter(|&tier| tier <= room).max().unwrap_or(0)
        }
        fixed => fixed.min(room(avail_phys, avail_page, used)),
    }
}

/// Whether the player turned the cache off.
pub(crate) fn off() -> bool {
    CHOICE.load(Relaxed) == OFF
}

/// Bytes the RAM→VRAM cache may hold now, with `used` already kept by it.
pub(crate) fn allowed_bytes(used: u64) -> u64 {
    let (avail_phys, avail_page, total_phys) = free_memory().unwrap_or((0, 0, 0));
    let choice = CHOICE.load(Relaxed);
    let base = allowed_for(choice, avail_phys, avail_page, total_phys, used);
    if choice != AUTO || !smart_auto_enabled() {
        return base;
    }
    let card_room = CARD_ROOM.load(Relaxed);
    let is_hdd = game_drive_is_hdd();
    let cap = smart_auto_cap(is_hdd, card_room);
    let final_allowed = base.min(cap);
    if card_room > 0 {
        static LOGGED: OnceLock<()> = OnceLock::new();
        LOGGED.get_or_init(|| {
            tracing::info!(
                "reMono (LARP_REMONO_HOST_CACHE_SMART=1): storage={}, card_budget={} MiB -> auto RAM-VRAM cache cap={} MiB (effective={} MiB)",
                if is_hdd { "HDD/unknown" } else { "SSD/NVMe" },
                card_room >> 20,
                cap >> 20,
                final_allowed >> 20
            );
        });
    }
    final_allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn values_parse_as_auto_off_or_mib() {
        assert_eq!(["auto", "0", "off", "256", "512", "2048", "8192", "12288", "16384"].map(parse), [Some(AUTO), Some(OFF), Some(OFF), Some(256 * MIB), Some(512 * MIB), Some(2048 * MIB), Some(8192 * MIB), Some(12288 * MIB), Some(16384 * MIB)]);
        assert_eq!(["", "-1", "16385", "abc"].map(parse), [None, None, None, None]);
    }

    #[test]
    fn the_rows_values_are_the_ones_this_accepts() {
        assert!(CHOICES.iter().all(|value| parse(value).is_some()));
        assert_eq!(CHOICES.len(), 12);
    }

    #[test]
    fn kept_bytes_are_added_back_before_choosing_the_limit() {
        // 7 GiB free alone leaves 5 GiB after the reserve: the 4 GiB tier. With 4 GiB already kept by the cache,
        // 11 GiB is available to the game before it: the 8 GiB tier.
        assert_eq!(allowed_for(AUTO, 7 * GIB, 15 * GIB, 32 * GIB, 0), 4 * GIB);
        assert_eq!(allowed_for(AUTO, 7 * GIB, 15 * GIB, 32 * GIB, 4 * GIB), 8 * GIB);
        // A fixed size is held to the same headroom, with the cache's own bytes counted back in.
        assert_eq!(allowed_for(8 * GIB, 7 * GIB, 15 * GIB, 16 * GIB, 4 * GIB), 8 * GIB);
        assert_eq!(allowed_for(16 * GIB, 5 * GIB, 10 * GIB, 16 * GIB, 0), 3 * GIB);
        assert_eq!(allowed_for(OFF, 30 * GIB, 30 * GIB, 64 * GIB, 4 * GIB), 0);
    }

    #[test]
    fn auto_can_reach_sixteen_gib_when_the_pc_has_room() {
        assert_eq!(allowed_for(AUTO, 18 * GIB, 20 * GIB, 64 * GIB, 0), 16 * GIB);
        assert_eq!(allowed_for(AUTO, 15 * GIB, 20 * GIB, 64 * GIB, 0), 12 * GIB);
        assert_eq!(allowed_for(AUTO, 30 * GIB, 30 * GIB, 64 * GIB, 0), 16 * GIB);
    }

    #[test]
    fn auto_takes_a_quarter_of_the_pcs_memory_at_the_most() {
        // As Windows says it: 15.9 GiB of 16.
        let sixteen = 16 * GIB - 100 * MIB;
        assert_eq!(allowed_for(AUTO, 11 * GIB, 20 * GIB, sixteen, 0), 4 * GIB);
        assert_eq!(allowed_for(AUTO, 7 * GIB, 16 * GIB, sixteen, 4 * GIB), 4 * GIB);
        assert_eq!(allowed_for(AUTO, 26 * GIB, 40 * GIB, 32 * GIB - 200 * MIB, 0), 8 * GIB);
        assert_eq!(allowed_for(AUTO, 5 * GIB, 9 * GIB, 8 * GIB, 0), 2 * GIB);
        // A size the player chose is theirs.
        assert_eq!(allowed_for(8 * GIB, 11 * GIB, 20 * GIB, sixteen, 0), 8 * GIB);
    }

    #[test]
    fn smart_auto_cap_distinguishes_ssd_vs_hdd_and_vram_tier() {
        assert_eq!(smart_auto_cap(false, 15 * GIB), 0);
        assert_eq!(smart_auto_cap(false, 10 * GIB), 0);
        assert_eq!(smart_auto_cap(false, 8 * GIB), 1 * GIB);
        assert_eq!(smart_auto_cap(false, 4 * GIB), 1 * GIB);
        assert_eq!(smart_auto_cap(true, 15 * GIB), 2 * GIB);
        assert_eq!(smart_auto_cap(true, 8 * GIB), 2 * GIB);
    }
}
