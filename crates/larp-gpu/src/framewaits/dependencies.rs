//! Per-thread title synchronization endpoints. Same-handle activity in one
//! interval suggests dependencies, not a particular signal/wake pairing.
//! Handles can be recycled; timeouts are not successful acquisitions.
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    tid: u32,
    at: usize,
    object: usize,
    kind: u8,
}

#[repr(align(64))]
struct Slot {
    key: OnceLock<Key>,
    // Only the thread in the key writes. The reader skips a busy slot.
    values: Mutex<[u64; 5]>,
}

impl Slot {
    const fn new() -> Self {
        Self { key: OnceLock::new(), values: Mutex::new([0; 5]) }
    }
}

const SIZE: usize = 8192;
static SLOTS: [Slot; SIZE] = [const { Slot::new() }; SIZE];
static LOST: AtomicU64 = AtomicU64::new(0);

fn note(slots: &[Slot], key: Key, units: u64, us: u64, timeout: bool) -> bool {
    let hash = (key.object >> 2) ^ key.at.rotate_left(9) ^ (key.tid as usize).rotate_left(19) ^ key.kind as usize;
    let start = hash.wrapping_mul(0x9e3779b97f4a7c15) >> 51;
    for i in 0..slots.len().min(32) {
        let slot = &slots[start.wrapping_add(i) % slots.len()];
        if *slot.key.get_or_init(|| key) != key { continue; }
        let Ok(mut sums) = slot.values.try_lock() else { return false };
        sums[0] += units;
        sums[1] += us;
        sums[2] += u64::from(us >= 1000);
        sums[3] = sums[3].max(us);
        sums[4] += u64::from(timeout);
        return true;
    }
    false
}

/// kind: 0 wait (success or timeout), 1 semaphore units, 2 event sets.
pub fn endpoint(tid: u32, at: usize, object: usize, kind: u8, units: u64, us: u64, timeout: bool) {
    if !note(&SLOTS, Key { tid, at, object, kind }, units, us, timeout) {
        LOST.fetch_add(1, Relaxed);
    }
}

pub(super) fn report(elapsed: Duration) {
    let mut rows = Vec::new();
    for slot in &SLOTS {
        let Some(&Key { tid, at, object, kind }) = slot.key.get() else { continue };
        let Ok(mut sums) = slot.values.try_lock() else { continue };
        let [n, us, long, peak, timeouts] = std::mem::take(&mut *sums);
        drop(sums);
        if n != 0 { rows.push((tid, at, object, kind, n, us, long, peak, timeouts)); }
    }
    let lost = LOST.swap(0, Relaxed);
    tracing::info!(elapsed_us = elapsed.as_micros() as u64, lost, endpoints = ?rows, "title sync interval");
}

#[test]
fn colliding_endpoints_do_not_merge_signals_and_waits() {
    let slots = [Slot::new(), Slot::new()];
    let key = Key { tid: 8, at: 22, object: 40, kind: 0 };
    assert!(note(&slots, key, 1, 1500, false));
    assert!(note(&slots, key, 1, 7, true));
    assert!(note(&slots, Key { kind: 2, ..key }, 3, 0, false));
    assert!(!note(&slots, Key { tid: 12, ..key }, 1, 0, false));
    let slot = slots.iter().find(|s| s.key.get() == Some(&key)).unwrap();
    let sums = slot.values.lock().unwrap();
    assert_eq!(*sums, [2, 1507, 1, 1500, 1]);
    assert!(!note(&slots, key, 1, 8000, false));
}
