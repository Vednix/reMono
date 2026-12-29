//! Critical-path ordering for subrender recording tasks (`LptMode::Behind`).
//!
//! The render thread registers each recorded task's command batch strictly in
//! the title's task-array order. If a short task in the middle of the frame is
//! scheduled last, it blocks registration of every task behind it while all
//! recording workers sit idle.
//!
//! Each task's priority rank is therefore `own_duration_us + behind_us`, where
//! `behind_us` is the running-mean sum of render-thread registration times from
//! that task through the end of the wave. Because command recording pages are
//! bounded and only granted past the pool limit once the render thread reaches
//! a task, at least one worker must always drain the earliest unfinished task
//! in title order (`next`) to guarantee deadlock freedom.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// Maximum task slots tracked per frame in the title's recording array.
const PLACES: usize = 128;

/// Base address and stride of the title's task-record array (retail 1.0.2.1).
static RECORDS: AtomicUsize = AtomicUsize::new(0);
static RECORD: AtomicUsize = AtomicUsize::new(0);
/// Offset of the recorded batch pointer inside a task record.
const BATCH_AT: usize = 0x10;

/// Number of tasks handed out in the current frame, and the next task index
/// awaiting render-thread batch registration.
static TASKS: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Bitmask of task places currently executing on recording workers.
static RUNNING: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Smoothed render-thread registration duration per task place (nanoseconds).
static REGISTRATION: [AtomicU32; PLACES] = [const { AtomicU32::new(0) }; PLACES];

/// Set to true only when `LptMode::Behind` actively hands out tasks, so the
/// render-thread `enqueueing_lists` hook pays a single relaxed load otherwise.
static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Configures the task-record array base (`base + tasks_rva`) and element stride.
pub(super) fn start(base: usize, tasks_rva: usize, record_stride: usize) {
    RECORD.store(record_stride, Relaxed);
    RECORDS.store(base + tasks_rva, Relaxed);
}

/// Returns the index (`0..PLACES`) of `task` in the title's task-record array.
#[inline]
pub(super) fn place(task: usize) -> Option<usize> {
    let (records, record) = (RECORDS.load(Relaxed), RECORD.load(Relaxed));
    if records == 0 || record == 0 {
        return None;
    }
    let off = task.checked_sub(records)?;
    if off % record != 0 {
        return None;
    }
    let place = off / record;
    (place < PLACES).then_some(place)
}

/// Records that task places `first..=last` have been queued; `first == 0`
/// begins a new frame.
pub(super) fn handed_out(first: usize, last: usize) {
    ACTIVE.store(true, Relaxed);
    if first == 0 {
        NEXT.store(0, Relaxed);
        TASKS.store(0, Relaxed);
        RUNNING[0].store(0, Relaxed);
        RUNNING[1].store(0, Relaxed);
    }
    TASKS.fetch_max(last + 1, Relaxed);
}

/// RAII timer for a single task's render-thread batch registration.
pub(crate) struct Registering(usize, Instant);

/// Fast-path gate for `heap_events::enqueueing_lists`: skips all scans and
/// timer reads when `LptMode::Behind` is not active.
#[inline]
pub(crate) fn registering_if_active(batch: usize) -> Option<Registering> {
    if !ACTIVE.load(Relaxed) {
        return None;
    }
    registering(batch)
}

/// Starts timing render-thread registration for `batch` if it corresponds to a
/// known queued task record.
#[inline]
pub(crate) fn registering(batch: usize) -> Option<Registering> {
    let (records, record) = (RECORDS.load(Relaxed), RECORD.load(Relaxed));
    if records == 0 || record == 0 {
        return None;
    }
    let (next, tasks) = (NEXT.load(Relaxed), TASKS.load(Relaxed).min(PLACES));
    let place = (next..tasks).find(|&p| {
        // SAFETY: `records + p * record + BATCH_AT` lies within the title's
        // static task-record array filled before the wave was handed out.
        let left: usize = unsafe { ((records + p * record + BATCH_AT) as *const usize).read_volatile() };
        left != 0 && batch.wrapping_sub(left) < 0x40
    })?;
    NEXT.store(place + 1, Relaxed);
    Some(Registering(place, Instant::now()))
}

impl Drop for Registering {
    fn drop(&mut self) {
        let took = u32::try_from(self.1.elapsed().as_nanos()).unwrap_or(u32::MAX).min(5_000_000);
        let mean = &REGISTRATION[self.0];
        let before = mean.load(Relaxed);
        mean.store(if before == 0 { took } else { before - before / 8 + took / 8 }, Relaxed);
    }
}

/// Suffix sum of smoothed registration durations (microseconds) from each
/// place through the end of the current frame's tasks.
pub(super) fn behind() -> [u32; PLACES] {
    let mut all = [0u32; PLACES];
    let mut sum = 0u32;
    for place in (0..TASKS.load(Relaxed).min(PLACES)).rev() {
        sum = sum.saturating_add(REGISTRATION[place].load(Relaxed));
        all[place] = sum / 1000;
    }
    all
}

/// Sorts `tasks` `(task_ptr, own_us, fifo_idx)` descending by
/// `own_us + behind(task_ptr)`, breaking ties by original title FIFO order.
pub(super) fn by_finish(tasks: &mut [(usize, u32, u8)], behind: impl Fn(usize) -> u32) {
    for task in tasks.iter_mut() {
        task.1 = task.1.saturating_add(behind(task.0));
    }
    tasks.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
}

/// Marks `place` as actively running on a worker (called under the queue lock).
#[inline]
pub(super) fn taken(place: usize) {
    if place < PLACES {
        RUNNING[place / 64].fetch_or(1u64 << (place % 64), Relaxed);
    }
}

/// Marks `place` as finished on its worker.
#[inline]
pub(super) fn done(place: usize) {
    if place < PLACES {
        RUNNING[place / 64].fetch_and(!(1u64 << (place % 64)), Relaxed);
    }
}

/// Fast-path worker completion hook: skips address division and atomic RMW
/// when `LptMode::Behind` is inactive (`LptMode::Dynamic` default).
#[inline]
pub(super) fn done_if_active(task: usize) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    if let Some(place) = place(task) {
        done(place);
    }
}

/// Counts how many currently running tasks sit strictly after `place`.
#[inline]
pub(super) fn running_after(place: usize) -> usize {
    if place >= PLACES - 1 {
        return 0;
    }
    let all = u128::from(RUNNING[1].load(Relaxed)) << 64 | u128::from(RUNNING[0].load(Relaxed));
    (all >> place >> 1).count_ones() as usize
}

/// Picks the next task index in `waiting` `(place, ready)` for a worker out of
/// `threads` total recorders:
/// - If all other `threads - 1` workers are already on tasks after the
///   earliest waiting place, forces this worker onto `earliest` so page
///   allocation can never stall.
/// - Otherwise picks the highest-ranked ready task (falling back to `earliest`
///   if none are immediately ready).
pub(super) fn next(waiting: &[(usize, bool)], running_after: impl Fn(usize) -> usize, threads: usize) -> usize {
    let Some((earliest, &(place, _))) = waiting.iter().enumerate().min_by_key(|(_, task)| task.0) else {
        return 0;
    };
    if running_after(place) + 1 >= threads {
        return earliest;
    }
    waiting.iter().position(|task| task.1).unwrap_or(earliest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_recorder_preserves_earliest_title_order() {
        let waiting = [(9, true), (4, true), (7, true)];
        assert_eq!(next(&waiting, |_| 5, 7), 0);
        assert_eq!(next(&waiting, |place| if place == 4 { 6 } else { 0 }, 7), 1);
        assert_eq!(next(&[(9, true), (4, false)], |_| 6, 7), 1);
    }

    #[test]
    fn unready_tasks_are_skipped_while_a_ready_task_exists() {
        assert_eq!(next(&[(9, false), (4, false), (7, true)], |_| 0, 7), 2);
        assert_eq!(next(&[(9, false), (4, false)], |_| 0, 7), 1);
    }

    #[test]
    fn running_after_counts_only_strictly_higher_places() {
        RUNNING[0].store(0, Relaxed);
        RUNNING[1].store(0, Relaxed);
        for place in [3, 63, 64, 127] {
            taken(place);
        }
        assert_eq!([0, 3, 62, 63, 64, 126, 127].map(running_after), [4, 3, 3, 2, 1, 1, 0]);
        for place in [3, 63, 64, 127] {
            done(place);
        }
        assert_eq!(running_after(0), 0);
    }

    #[test]
    fn critical_path_ranks_short_early_task_with_heavy_tail_above_late_task() {
        let behind = [5_000, 4_900, 300, 100];
        let mut tasks = [(0, 200, 0), (1, 1_000, 1), (2, 4_000, 2), (3, 9_000, 3)];
        by_finish(&mut tasks, |record| behind[record]);
        assert_eq!(tasks.map(|t| t.0), [3, 1, 0, 2]);
    }

    #[test]
    fn ties_keep_original_fifo_order() {
        let mut tasks = [(0, 10, 0), (1, 0, 1), (2, 700, 2), (3, 0, 3), (4, 700, 4)];
        by_finish(&mut tasks, |_| 0);
        assert_eq!(tasks.map(|t| t.0), [2, 4, 0, 1, 3]);
    }

    #[test]
    fn done_if_active_is_noop_when_inactive() {
        ACTIVE.store(false, Relaxed);
        RUNNING[0].store(0b1010, Relaxed);
        start(0x1000, 0x0, 0x30);
        done_if_active(0x1000 + 0x30);
        assert_eq!(RUNNING[0].load(Relaxed), 0b1010);
        ACTIVE.store(true, Relaxed);
        done_if_active(0x1000 + 0x30);
        assert_eq!(RUNNING[0].load(Relaxed), 0b1000);
        ACTIVE.store(false, Relaxed);
        RUNNING[0].store(0, Relaxed);
    }
}
