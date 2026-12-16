//! Opt-in wall-time attribution by present. EARLY and LATE enclose the
//! owned-buffer substeps; waits and work on other threads can overlap.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) const PIECES: usize = 0;
pub(super) const EARLY: usize = 1;
pub(super) const SIGNAL: usize = 2;
pub(super) const LATE_PIECES: usize = 3;
pub(super) const LATE: usize = 4;
pub(super) const DRAIN: usize = 5;
pub(super) const MAP: usize = 6;
pub(super) const COPY: usize = 7;
pub(super) const RETIRE: usize = 8;
pub(super) const READBACK: usize = 9;
static TIMES: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

pub(super) fn add(slot: usize, us: u64) {
    if us != 0 { TIMES[slot].fetch_add(us, Relaxed); }
}

pub(super) struct Clock(Option<Instant>);

impl Clock {
    pub(super) fn start() -> Self {
        Self(crate::overlay::perf::job_profile().then(Instant::now))
    }

    pub(super) fn mark(&mut self, slot: usize) {
        if let Some(last) = &mut self.0 {
            let now = Instant::now();
            add(slot, (now - *last).as_micros() as u64);
            *last = now;
        }
    }
}

pub(super) fn frame(dt_us: u32, draws: u64, h: &[u64]) {
    let [pieces, early, signal, late_pieces, late, drain, map, copy, retire, readback] =
        TIMES.each_ref().map(|v| v.swap(0, Relaxed));
    if crate::pipeline::startup_active() { return; }
    tracing::info!(dt_us, draws, prep = h[super::HITCH_PREP], before = h[super::HITCH_PRE_PREP],
        thin = h[super::HITCH_THIN_WAIT], gpu = h[super::HITCH_GPU_WAIT], pieces, early, signal,
        late_pieces, late, drain, map, copy, retire, readback, "frame uploads us");
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(super) enum PiecePhase {
    Take,
    Sparse,
    TileWait,
    CopyPlan,
    CopyList,
    CopyQueue,
    CopyKeep,
    Sent,
    Retire,
}

const PIECE_PHASES: usize = PiecePhase::Retire as usize + 1;

#[derive(Default)]
pub(super) struct PieceClock(Option<(Instant, PieceSend)>);

struct PieceSend {
    phases: [Duration; PIECE_PHASES],
    copies: u64,
    bytes: u64,
    copy_lists: u64,
    regions: u64,
    region_bytes: u64,
}

impl PieceSend {
    const EMPTY: Self = Self {
        phases: [Duration::ZERO; PIECE_PHASES],
        copies: 0,
        bytes: 0,
        copy_lists: 0,
        regions: 0,
        region_bytes: 0,
    };
}

impl PieceClock {
    pub(super) fn start() -> Self {
        Self(crate::overlay::perf::path_profile().then(|| (Instant::now(), PieceSend::EMPTY)))
    }

    pub(super) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn mark(&mut self, phase: PiecePhase) {
        if let Some((last, send)) = &mut self.0 {
            let now = Instant::now();
            send.phases[phase as usize] += now - *last;
            *last = now;
        }
    }

    #[allow(dead_code)]
    pub(super) fn copied(&mut self, regions: u64, bytes: u64) {
        if let Some((_, send)) = &mut self.0 {
            send.copy_lists += 1;
            send.regions += regions;
            send.region_bytes += bytes;
        }
    }

    pub(super) fn finish(self, copies: u64, bytes: u64) {
        if let Some((_, mut send)) = self.0 {
            send.copies = copies;
            send.bytes = bytes;
            piece_totals().record_send(send);
        }
    }
}

pub(crate) enum PieceAllocation {
    Destination,
    Upload,
}

/// Time slow creation attempts (including failures), never normal arena cuts.
pub(crate) fn piece_allocation<T>(kind: PieceAllocation, allocate: impl FnOnce() -> T) -> T {
    let begin = crate::overlay::perf::path_profile().then(Instant::now);
    let result = allocate();
    if let Some(begin) = begin {
        let elapsed = begin.elapsed();
        let mut totals = piece_totals();
        let allocation = &mut totals.allocations[kind as usize];
        allocation.0 += 1;
        allocation.1 += elapsed;
    }
    result
}

struct PieceTotals {
    sent: PieceSend,
    drains: u64,
    batches: u64,
    allocations: [(u64, Duration); 2],
}

impl PieceTotals {
    const EMPTY: Self = Self {
        sent: PieceSend::EMPTY,
        drains: 0,
        batches: 0,
        allocations: [(0, Duration::ZERO); 2],
    };

    fn record_send(&mut self, send: PieceSend) {
        self.drains += 1;
        self.batches += u64::from(send.copies != 0);
        self.sent.copies += send.copies;
        self.sent.bytes += send.bytes;
        self.sent.copy_lists += send.copy_lists;
        self.sent.regions += send.regions;
        self.sent.region_bytes += send.region_bytes;
        for (total, elapsed) in self.sent.phases.iter_mut().zip(send.phases) {
            *total += elapsed;
        }
    }

    fn take(&mut self) -> Self {
        std::mem::replace(self, Self::EMPTY)
    }
}

fn piece_totals() -> std::sync::MutexGuard<'static, PieceTotals> {
    static TOTALS: Mutex<PieceTotals> = Mutex::new(PieceTotals::EMPTY);
    TOTALS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Samples are attributed by completion since the preceding counted present.
/// Producer work can overlap sends, and sparse work can include other classes.
pub(super) fn piece_frame(dt_us: Option<u32>, draws: u64) {
    if !crate::overlay::perf::path_profile() {
        return;
    }
    let totals = piece_totals().take();
    let Some(dt_us) = dt_us else { return };
    if crate::pipeline::startup_active() {
        return;
    }
    let [take_us, sparse_us, tile_wait_us, copy_plan_us, copy_list_us, copy_queue_us, copy_keep_us, sent_us, retire_us] =
        totals.sent.phases.map(|d| d.as_micros() as u64);
    let [(dst_allocs, dst_alloc), (upload_allocs, upload_alloc)] = totals.allocations;
    tracing::info!(dt_us, draws, drains = totals.drains, batches = totals.batches,
        copies = totals.sent.copies, bytes = totals.sent.bytes, copy_lists = totals.sent.copy_lists,
        regions = totals.sent.regions, region_bytes = totals.sent.region_bytes,
        take_us, sparse_us, tile_wait_us, copy_plan_us, copy_list_us, copy_queue_us, copy_keep_us,
        sent_us, retire_us, dst_allocs, dst_alloc_us = dst_alloc.as_micros() as u64,
        upload_allocs, upload_alloc_us = upload_alloc.as_micros() as u64, "piece phases us");
}

#[cfg(test)]
mod tests {
    use super::{PiecePhase, PieceSend, PieceTotals};
    use std::time::Duration;

    #[test]
    fn piece_sample_counts_empty_drains_and_preserves_sub_microsecond_time() {
        let mut totals = PieceTotals::EMPTY;
        let mut empty = PieceSend::EMPTY;
        empty.phases[PiecePhase::Take as usize] = Duration::from_nanos(700);
        totals.record_send(empty);
        let mut work = PieceSend {
            copies: 3,
            bytes: 256,
            copy_lists: 1,
            regions: 2,
            region_bytes: 128,
            ..PieceSend::EMPTY
        };
        work.phases[PiecePhase::Take as usize] = Duration::from_nanos(600);
        totals.record_send(work);
        totals.allocations[0] = (1, Duration::from_micros(12));

        let sample = totals.take();
        assert_eq!((sample.drains, sample.batches), (2, 1));
        assert_eq!((sample.sent.copies, sample.sent.bytes), (3, 256));
        assert_eq!((sample.sent.copy_lists, sample.sent.regions, sample.sent.region_bytes), (1, 2, 128));
        assert_eq!(sample.sent.phases[PiecePhase::Take as usize].as_micros(), 1);
        assert_eq!(sample.allocations[0], (1, Duration::from_micros(12)));
        assert_eq!((totals.drains, totals.batches, totals.sent.copies), (0, 0, 0));
        assert_eq!(totals.sent.phases, [Duration::ZERO; super::PIECE_PHASES]);
        assert_eq!(totals.allocations, [(0, Duration::ZERO); 2]);
    }
}
