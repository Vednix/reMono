//! `LARP_CPU_PROFILE=1`: where the busiest threads spend their time. A
//! thread samples, every 1 ms and in turn, each thread the CPU interval of
//! `overlay::perf` ranked busiest: it suspends it, reads its instruction
//! pointer and the top of its stack, and lets it go before doing anything
//! that could take a lock (allocation, logging, the loader). Each sample is
//! named by module and function (the title's from its own `.pdata`); one
//! outside the title also names the nearest title function below it on the
//! stack (a scan for return addresses after a call), and one sitting right
//! after a `syscall` counts as waiting in the kernel. `LARP_CPU_SAMPLE=0`
//! turns the sampling off while keeping the rest of the profile.

use std::collections::HashMap;
use std::sync::Mutex;

/// Each sampled thread's description and start (module+offset), named once.
static NAMES: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static TITLE_SIZE: AtomicUsize = AtomicUsize::new(0);
static BUSY: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// The title's threads, for `LARP_CPU_SAMPLE_TITLE=1` (sample only them).
static TITLE_THREADS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

// Deep mode samples the actual job pool, never the GPU driver. Identify all
// other threads by their Windows descriptions and start modules off the frame thread.
static WORKERS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static IDENTIFY: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());

pub struct JobThread(u32);

impl JobThread {
    pub fn register(tid: u32) -> Self {
        WORKERS.lock().unwrap_or_else(|e| e.into_inner()).push(tid);
        Self(tid)
    }
}

impl Drop for JobThread {
    fn drop(&mut self) {
        WORKERS.lock().unwrap_or_else(|e| e.into_inner()).retain(|&t| t != self.0);
    }
}

pub(crate) fn identify(rows: impl Iterator<Item = (u32, u64)>) {
    let mut pending = IDENTIFY.lock().unwrap_or_else(|e| e.into_inner());
    pending.clear();
    pending.extend(rows);
}

// Only a return to the pool's indirect dispatch site identifies an active
// job. Other children of the same root include the scheduler and waits.
fn dispatched(return_rva: usize, chain: &[usize]) -> Option<usize> {
    (return_rva == 0x221c29c).then(|| chain.last().copied()).flatten()
}

/// A thread the title started.
pub fn title_thread(tid: u32) {
    TITLE_THREADS.lock().unwrap_or_else(|e| e.into_inner()).push(tid);
}

/// Where the title's image is mapped.
pub fn set_title_image(base: usize, size: usize) {
    TITLE_SIZE.store(size, Relaxed);
    TITLE_BASE.store(base, Relaxed);
}

/// The busiest threads of the last CPU interval, busiest first.
pub(crate) fn busy(tids: impl Iterator<Item = u32>) {
    *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = tids.collect();
}

pub(crate) fn start() {
    if std::env::var("LARP_CPU_SAMPLE").as_deref() == Ok("0") {
        return;
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Err(e) = std::thread::Builder::new().name("larp-cpu-sample".into()).spawn(imp::run) {
        tracing::warn!(error = %e, "could not start the instruction sampler");
    }
}

/// The title image, if mapped: (base, end).
fn title() -> Option<(usize, usize)> {
    let base = TITLE_BASE.load(Relaxed);
    (base != 0).then(|| (base, base + TITLE_SIZE.load(Relaxed)))
}

/// Whether the bytes before `ret` end a call instruction.
fn after_call(code: &[u8]) -> bool {
    let n = code.len();
    n >= 7
        && (code[n - 5] == 0xE8
            || (code[n - 6] == 0xFF && code[n - 5] & 0x38 == 0x10)
            || (code[n - 2] == 0xFF && code[n - 1] & 0x38 == 0x10 && code[n - 1] >> 6 == 3)
            || (code[n - 3] == 0xFF && code[n - 2] & 0x38 == 0x10)
            || (code[n - 7..].len() == 7 && code[n - 7] == 0xFF && code[n - 6] & 0x38 == 0x10))
}

#[derive(Default)]
struct Tally {
    samples: u64,
    modules: HashMap<String, [u64; 2]>,
    functions: HashMap<(String, usize), u64>,
    callers: HashMap<(String, usize, usize), u64>,
    threads: HashMap<u32, [u64; 2]>,
    thread_functions: HashMap<(u32, String, usize), u64>,
    sites: HashMap<(u32, String, usize, bool), u64>,
    /// Samples outside syscall sites with a title function anywhere on the
    /// stack (the leaf or a scanned return address): inclusive counts.
    inclusive: HashMap<usize, u64>,
    /// Under a root (a task loop): the root and up to `DEPTH` functions
    /// below it, outward to inward, the work each task does (past executors
    /// and wrappers that call it through a pointer).
    jobs: HashMap<[usize; DEPTH + 1], u64>,
    /// Under a root: the leaf title function the sample was in.
    leaves: HashMap<(usize, usize), u64>,
    /// Samples in our own code on title threads: our functions from the leaf
    /// outward (RVAs in our image) and the title function that called in.
    own: HashMap<([usize; OWN_DEPTH], usize), u64>,
    /// Samples whose instruction was ours: its RVA in our image, to the
    /// instruction (for source lines through the build's debug information).
    own_pc: HashMap<usize, u64>,
}

const DEPTH: usize = 5;
const OWN_DEPTH: usize = 6;

/// Task loops whose callees name the work done under them,
/// `LARP_CPU_SAMPLE_ROOTS` (title RVAs, comma separated).
fn roots() -> Vec<usize> {
    let text = std::env::var("LARP_CPU_SAMPLE_ROOTS").unwrap_or_else(|_| "0x221c1f0,0x43c4140".into());
    text.split(',')
        .filter_map(|r| usize::from_str_radix(r.trim().trim_start_matches("0x"), 16).ok())
        .collect()
}

impl Tally {
    /// `chain`: title functions from the leaf outward, without repeats in a row.
    fn chain(&mut self, chain: &[usize], roots: &[usize]) {
        let mut seen: Vec<usize> = Vec::with_capacity(chain.len());
        for &f in chain {
            if !seen.contains(&f) {
                seen.push(f);
                *self.inclusive.entry(f).or_default() += 1;
            }
        }
        if let Some(i) = chain.iter().position(|f| roots.contains(f)) {
            let mut path = [0usize; DEPTH + 1];
            path[0] = chain[i];
            for (d, &f) in chain[..i].iter().rev().take(DEPTH).enumerate() {
                path[d + 1] = f;
            }
            *self.jobs.entry(path).or_default() += 1;
            *self.leaves.entry((chain[i], chain[0])).or_default() += 1;
        }
    }

    /// `own`: our functions met before the first title frame, leaf outward.
    fn own(&mut self, own: &[usize], chain: &[usize]) {
        if own.is_empty() {
            return;
        }
        let mut path = [0usize; OWN_DEPTH];
        for (p, &f) in path.iter_mut().zip(own) {
            *p = f;
        }
        *self.own.entry((path, chain.first().copied().unwrap_or(0))).or_default() += 1;
    }
}

impl Tally {
    fn report(&mut self) {
        let pct = |n: u64| (n as f64 * 1000.0 / self.samples as f64).round() / 10.0;
        let mut modules: Vec<_> = self.modules.iter().collect();
        modules.sort_by(|a, b| b.1[0].cmp(&a.1[0]));
        let modules: Vec<String> = modules
            .iter()
            .take(12)
            .map(|(m, [n, sys])| format!("{m} {}% ({}% in a syscall)", pct(*n), pct(*sys)))
            .collect();
        let mut functions: Vec<_> = self.functions.iter().collect();
        functions.sort_by(|a, b| b.1.cmp(a.1));
        let functions: Vec<String> =
            functions.iter().take(40).map(|((m, rva), n)| format!("{m}+{rva:#x} {}%", pct(**n))).collect();
        let mut callers: Vec<_> = self.callers.iter().collect();
        callers.sort_by(|a, b| b.1.cmp(a.1));
        let callers: Vec<String> =
            callers.iter().take(30).map(|((m, f, rva), n)| format!("{m}+{f:#x} <- title+{rva:#x} {}%", pct(**n))).collect();
        let mut threads: Vec<_> = self.threads.iter().collect();
        threads.sort_by(|a, b| b.1[1].cmp(&a.1[1]));
        let threads: Vec<String> = threads
            .iter()
            .map(|(t, [n, active])| {
                let name = NAMES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(t).cloned()).unwrap_or_default();
                format!("{t} [{name}]: {active}/{n} samples outside syscall sites")
            })
            .collect();
        let mut per_thread: Vec<_> = self.thread_functions.iter().collect();
        per_thread.sort_by(|a, b| b.1.cmp(a.1));
        let per_thread: Vec<String> =
            per_thread.iter().take(48).map(|((t, m, f), n)| format!("{t} {m}+{f:#x} {}%", pct(**n))).collect();
        // Keep raw counts even for sites below the global top 48. A sampled
        // PC outside a syscall is not evidence of scheduled CPU time.
        let mut sites: Vec<_> = self.sites.iter().collect();
        sites.sort_unstable_by_key(|((tid, ..), count)| (*tid, std::cmp::Reverse(**count)));
        for chunk in sites.chunks(96) {
            tracing::info!(tid_module_rva_syscall_count = ?chunk, "cpu thread sites");
        }
        tracing::info!(samples = self.samples, modules = ?modules, functions = ?functions,
            title_callers_of_outside = ?callers, threads = ?threads, thread_functions = ?per_thread, "cpu samples");
        // Raw counts, so intervals add up.
        let mut inclusive: Vec<_> = self.inclusive.iter().map(|(f, n)| (*n, *f)).collect();
        inclusive.sort_unstable_by(|a, b| b.cmp(a));
        let inclusive: Vec<String> = inclusive.iter().take(80).map(|(n, f)| format!("{f:#x}={n}")).collect();
        let mut jobs: Vec<_> = self.jobs.iter().map(|(k, n)| (*n, *k)).collect();
        jobs.sort_unstable_by(|a, b| b.cmp(a));
        let jobs: Vec<String> = jobs
            .iter()
            .take(120)
            .map(|(n, path)| {
                let path: Vec<String> = path.iter().take_while(|&&f| f != 0).map(|f| format!("{f:#x}")).collect();
                format!("{}={n}", path.join(">"))
            })
            .collect();
        let mut leaves: Vec<_> = self.leaves.iter().map(|(k, n)| (*n, *k)).collect();
        leaves.sort_unstable_by(|a, b| b.cmp(a));
        let leaves: Vec<String> = leaves.iter().take(80).map(|(n, (r, l))| format!("{r:#x}:{l:#x}={n}")).collect();
        let mut own: Vec<_> = self.own.iter().map(|(k, n)| (*n, *k)).collect();
        own.sort_unstable_by(|a, b| b.cmp(a));
        let own: Vec<String> = own
            .iter()
            .take(80)
            .map(|(n, (path, title))| {
                let path: Vec<String> = path.iter().take_while(|&&f| f != 0).map(|f| format!("{f:#x}")).collect();
                format!("{}<{title:#x}={n}", path.join("<"))
            })
            .collect();
        let mut own_pc: Vec<_> = self.own_pc.iter().map(|(k, n)| (*n, *k)).collect();
        own_pc.sort_unstable_by(|a, b| b.cmp(a));
        let own_pc: Vec<String> = own_pc.iter().take(200).map(|(n, pc)| format!("{pc:#x}@{n}")).collect();
        tracing::info!(samples = self.samples, inclusive = ?inclusive, jobs = ?jobs, leaves = ?leaves, own = ?own, own_pc = ?own_pc, "cpu sample stacks");
        *self = Tally::default();
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod imp {
    use super::*;
    use windows_sys::Win32::Foundation::{HANDLE, HMODULE};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64, GetThreadContext, ReadProcessMemory,
        RtlLookupFunctionEntry,
    };
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetProcessIdOfThread, OpenThread,
        ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    #[repr(C, align(16))]
    struct Context(CONTEXT);

    /// Reads `len` bytes at `at` without faulting.
    fn read(at: usize, out: &mut [u8]) -> usize {
        let mut n = 0;
        // SAFETY: the kernel checks the source; `out` is ours.
        let ok = unsafe {
            ReadProcessMemory(GetCurrentProcess(), at as *const _, out.as_mut_ptr().cast(), out.len(), &mut n)
        };
        if ok != 0 { out.len() } else { 0 }
    }

    /// The title's function table, sorted by start: start, end and the
    /// address of the entry in the image.
    fn title_functions(base: usize) -> Vec<(u32, u32, usize)> {
        let mut head = [0u8; 0x400];
        if read(base, &mut head) == 0 {
            return Vec::new();
        }
        let nt = u32::from_le_bytes(head[0x3c..0x40].try_into().unwrap()) as usize;
        let dir = nt + 0xA0;
        if dir + 8 > head.len() {
            return Vec::new();
        }
        let rva = u32::from_le_bytes(head[dir..dir + 4].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(head[dir + 4..dir + 8].try_into().unwrap()) as usize;
        let mut table = vec![0u8; size];
        if size == 0 || read(base + rva, &mut table) == 0 {
            return Vec::new();
        }
        let mut out: Vec<(u32, u32, usize)> = table
            .chunks_exact(12)
            .enumerate()
            .map(|(i, c)| {
                (
                    u32::from_le_bytes(c[0..4].try_into().unwrap()),
                    u32::from_le_bytes(c[4..8].try_into().unwrap()),
                    base + rva + i * 12,
                )
            })
            .collect();
        out.sort_unstable();
        out
    }

    fn title_entry(table: &[(u32, u32, usize)], rva: usize) -> Option<(usize, usize)> {
        let i = table.partition_point(|f| f.0 as usize <= rva).checked_sub(1)?;
        (rva < table[i].1 as usize).then_some((table[i].0 as usize, table[i].2))
    }

    fn title_function(table: &[(u32, u32, usize)], rva: usize) -> Option<usize> {
        title_entry(table, rva).map(|e| e.0)
    }

    /// Bytes past a stack copy, zeroed, so an unwind reading a little beyond
    /// it reads zeros.
    const PAD: usize = 256 * 1024;
    const COPY: usize = 64 * 1024;

    /// Unwinds a stack copied at `rsp0` (`copy`, followed by `PAD` zeros)
    /// from `ctx`, pushing the title functions met, leaf outward. Stops where
    /// a frame would leave the copy or rest on a register it does not hold.
    fn unwind(
        ctx: &CONTEXT,
        copy: &[u8],
        rsp0: usize,
        (base, end): (usize, usize),
        table: &[(u32, u32, usize)],
        out: &mut Vec<usize>,
        own_base: usize,
        own: &mut Vec<usize>,
    ) -> Option<usize> {
        use windows_sys::Win32::System::Diagnostics::Debug::{RtlVirtualUnwind, UNW_FLAG_NHANDLER};
        let lo = copy.as_ptr() as usize;
        let hi = lo + copy.len();
        let map = |v: u64| {
            let v = v as usize;
            if (rsp0..rsp0 + copy.len()).contains(&v) { (lo + v - rsp0) as u64 } else { v as u64 }
        };
        let mut c = *ctx;
        let mut job = None;
        c.Rsp = map(c.Rsp);
        c.Rbp = map(c.Rbp);
        for _ in 0..96 {
            let pc = c.Rip as usize;
            let (entry, image) = if (base..end).contains(&pc) {
                let found = title_entry(table, pc - base);
                let function = found.map_or(pc - base, |e| e.0);
                if function == 0x221c1f0 && job.is_none() {
                    job = dispatched(pc - base, out);
                }
                if out.last() != Some(&function) {
                    out.push(function);
                }
                (found.map_or(0, |e| e.1), base)
            } else {
                let mut image = 0u64;
                // SAFETY: a lookup in the loaded modules' tables.
                let entry = unsafe { RtlLookupFunctionEntry(pc as u64, &mut image, std::ptr::null_mut()) };
                // Our own functions, up to the first title frame.
                if out.is_empty() && !entry.is_null() && image as usize == own_base && own.len() < OWN_DEPTH {
                    // SAFETY: the entry the lookup returned.
                    let begin = unsafe { (*entry).BeginAddress } as usize;
                    if own.last() != Some(&begin) {
                        own.push(begin);
                    }
                }
                (entry as usize, image as usize)
            };
            if entry == 0 {
                let rsp = c.Rsp as usize;
                if rsp < lo || rsp + 8 > hi {
                    break;
                }
                // SAFETY: inside the copy.
                c.Rip = unsafe { (rsp as *const u64).read_unaligned() };
                c.Rsp += 8;
            } else {
                // A frame register other than rbp, or rbp off the copy: the
                // unwind would read memory we do not hold.
                let mut unwind = [0u8; 4];
                let mut at = [0u8; 4];
                if read(entry + 8, &mut at) == 0 || read(image + u32::from_le_bytes(at) as usize, &mut unwind) == 0 {
                    break;
                }
                let frame = unwind[3] & 0xF;
                if frame != 0 && (frame != 5 || !(lo..hi).contains(&(c.Rbp as usize))) {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut establisher = 0u64;
                // SAFETY: the entry is the image's own; the stack reads land
                // in the copy or its zeroed pad (checked above and below).
                unsafe {
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        image as u64,
                        pc as u64,
                        entry as *const _,
                        &mut c,
                        &mut data,
                        &mut establisher,
                        std::ptr::null_mut(),
                    );
                }
            }
            if !(lo..hi).contains(&(c.Rsp as usize)) || c.Rip == 0 {
                break;
            }
            c.Rbp = map(c.Rbp);
        }
        job
    }

    struct Module {
        base: usize,
        end: usize,
        name: String,
    }

    fn module(cache: &mut Vec<Module>, at: usize) -> (String, usize) {
        if let Some(m) = cache.iter().find(|m| (m.base..m.end).contains(&at)) {
            return (m.name.clone(), m.base);
        }
        let mut handle: HMODULE = std::ptr::null_mut();
        // SAFETY: an address lookup with no reference taken.
        let found = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                at as *const u16,
                &mut handle,
            )
        } != 0;
        if !found {
            return ("(no module)".into(), 0);
        }
        let base = handle as usize;
        let mut name = [0u16; 260];
        // SAFETY: a loaded module and our buffer.
        let n = unsafe { GetModuleFileNameW(handle, name.as_mut_ptr(), name.len() as u32) } as usize;
        let path = String::from_utf16_lossy(&name[..n]);
        let name = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_ascii_lowercase();
        let mut head = [0u8; 0x100];
        let size = if read(base, &mut head) != 0 {
            let nt = u32::from_le_bytes(head[0x3c..0x40].try_into().unwrap()) as usize;
            let mut size = [0u8; 4];
            read(base + nt + 0x50, &mut size);
            u32::from_le_bytes(size) as usize
        } else {
            0x1000
        };
        cache.push(Module { base, end: base + size.max(0x1000), name: name.clone() });
        (name, base)
    }

    /// `tid`'s description and the module+offset it started at.
    fn describe(tid: u32, modules: &mut Vec<Module>) -> String {
        use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        use windows_sys::Win32::System::Threading::{GetThreadDescription, THREAD_QUERY_INFORMATION, THREAD_QUERY_LIMITED_INFORMATION};
        type Query = unsafe extern "system" fn(HANDLE, u32, *mut core::ffi::c_void, u32, *mut u32) -> i32;
        // SAFETY: a thread of this process, queried and closed here.
        unsafe {
            let mut h = OpenThread(THREAD_QUERY_INFORMATION, 0, tid);
            if h.is_null() {
                h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid);
            }
            if h.is_null() {
                return String::new();
            }
            let mut text = std::ptr::null_mut::<u16>();
            let mut name = String::new();
            if GetThreadDescription(h, &mut text) >= 0 && !text.is_null() {
                let len = (0..).take_while(|&i| *text.add(i) != 0).count();
                name = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
                LocalFree(text.cast());
            }
            let mut affinity = windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY::default();
            if windows_sys::Win32::System::Threading::GetThreadGroupAffinity(h, &mut affinity) != 0 {
                name.push_str(&format!(" initial_group={} mask={:#x}", affinity.Group, affinity.Mask));
            }
            let mut start = 0usize;
            let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            if let Some(q) = GetProcAddress(ntdll, c"NtQueryInformationThread".as_ptr().cast()) {
                let q: Query = std::mem::transmute(q);
                // ThreadQuerySetWin32StartAddress.
                let status = q(h, 9, (&raw mut start).cast(), 8, std::ptr::null_mut());
                if status < 0 {
                    CloseHandle(h);
                    return format!("{name} @ unavailable ({status:#x})");
                }
            }
            CloseHandle(h);
            if start == 0 {
                return format!("{name} @ unknown");
            }
            let (module_name, base) = module(modules, start);
            format!("{name} @ {module_name}+{:#x}", start.wrapping_sub(base))
        }
    }

    pub(super) fn run() {
        let me = unsafe { GetCurrentThreadId() };
        let path = crate::overlay::perf::path_profile();
        let mut identities = HashMap::new();
        let mut dispatched_jobs = HashMap::<(usize, usize, usize), u32>::new();
        let (mut sampled, mut in_syscall, mut identified) = (0u32, 0u32, 0u32);
        let mut handles: HashMap<u32, HANDLE> = HashMap::new();
        let mut stack = vec![0u64; (COPY + PAD) / 8].into_boxed_slice();
        let mut modules: Vec<Module> = Vec::new();
        let mut table: Vec<(u32, u32, usize)> = Vec::new();
        let mut tally = Tally::default();
        let roots = roots();
        // 1: title threads only; 2: title threads and threads of ours (that
        // started in our image), leaving out the driver's and the system's,
        // whose suspension can hold the sampler up.
        let mode = std::env::var("LARP_CPU_SAMPLE_TITLE").ok().and_then(|v| v.trim().parse::<u8>().ok()).unwrap_or(0);
        let mut ours: HashMap<u32, bool> = HashMap::new();
        let burst: usize = if path { 1 } else {
            std::env::var("LARP_CPU_SAMPLE_BURST").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1)
        };
        let mut chain: Vec<usize> = Vec::with_capacity(96);
        let mut own: Vec<usize> = Vec::with_capacity(OWN_DEPTH);
        // SAFETY: the process's own image.
        let own_base = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) } as usize;
        let mut tids: Vec<u32> = Vec::new();
        let mut turn = 0usize;
        let mut last_report = std::time::Instant::now();
        loop {
            if turn % burst == 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            if path && turn % 64 == 0 {
                tids = WORKERS.lock().unwrap_or_else(|e| e.into_inner()).clone();
                handles.retain(|id, h| {
                    if tids.contains(id) { return true; }
                    // SAFETY: sampler-owned handle, no longer sampled.
                    if !h.is_null() { unsafe { windows_sys::Win32::Foundation::CloseHandle(*h) }; }
                    false
                });
                let rows = std::mem::take(&mut *IDENTIFY.lock().unwrap_or_else(|e| e.into_inner()));
                for (tid, created) in rows {
                    if identities.insert(tid, created) != Some(created) {
                        let description = describe(tid, &mut modules);
                        tracing::info!(tid, created, ?description, "cpu identity");
                    }
                }
            } else if turn % 64 == 0 {
                tids = BUSY.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().take(128).collect();
                tids.retain(|&t| t != me);
                if mode != 0 {
                    let title = TITLE_THREADS.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let own_name = format!("@ {}+", module(&mut modules, own_base).0);
                    tids.retain(|t| {
                        title.contains(t)
                            || (mode == 2
                                && *ours.entry(*t).or_insert_with(|| describe(*t, &mut modules).contains(&own_name)))
                    });
                }
            }
            turn += 1;
            if tids.is_empty() {
                continue;
            }
            let tid = tids[turn % tids.len()];
            let handle = *handles.entry(tid).or_insert_with(|| {
                let described = describe(tid, &mut modules);
                NAMES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(tid, described);
                // A tid from an earlier interval might already have been recycled.
                // SAFETY: verify ownership on the actual handle before first use.
                unsafe {
                    let rights = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION;
                    let h = OpenThread(rights, 0, tid);
                    if !h.is_null() && GetProcessIdOfThread(h) != GetCurrentProcessId() {
                        windows_sys::Win32::Foundation::CloseHandle(h);
                        return std::ptr::null_mut();
                    }
                    h
                }
            });
            if handle.is_null() {
                continue;
            }
            // SAFETY: a zeroed context with the control flag, aligned.
            let mut ctx: Context = unsafe { std::mem::zeroed() };
            ctx.0.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;
            let mut got = 0usize;
            // Nothing between suspend and resume allocates, logs or takes a
            // user-mode lock: the suspended thread may hold any of them.
            // SAFETY: a thread of this process, resumed below.
            let (rip, rsp) = unsafe {
                if SuspendThread(handle) == u32::MAX {
                    continue;
                }
                let ok = GetThreadContext(handle, &mut ctx.0) != 0;
                if ok {
                    let bytes = std::slice::from_raw_parts_mut(stack.as_mut_ptr().cast::<u8>(), COPY);
                    let rsp = ctx.0.Rsp as usize;
                    let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                    let len = if VirtualQuery(rsp as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) != 0 {
                        (info.BaseAddress as usize + info.RegionSize).saturating_sub(rsp).min(COPY)
                    } else {
                        0
                    };
                    for len in [len, 8192, 2048, 512] {
                        got = if len == 0 { 0 } else { read(rsp, &mut bytes[..len]) };
                        if got != 0 {
                            break;
                        }
                    }
                }
                ResumeThread(handle);
                if !ok {
                    continue;
                }
                (ctx.0.Rip as usize, ctx.0.Rsp as usize)
            };
            let title = title();
            if let Some((base, _)) = title
                && table.is_empty()
            {
                table = title_functions(base);
            }
            let in_title = |at: usize| title.is_some_and(|(b, e)| (b..e).contains(&at));
            if path {
                sampled += 1;
                let mut before = [0u8; 2];
                if read(rip.wrapping_sub(2), &mut before) != 0 && before == [0x0f, 0x05] {
                    in_syscall += 1;
                } else if let Some(title) = title && got != 0 {
                    chain.clear();
                    own.clear();
                    // SAFETY: same padded, private copy as the general sampler.
                    let bytes = unsafe { std::slice::from_raw_parts(stack.as_ptr().cast::<u8>(), got) };
                    if let Some(job) = unwind(&ctx.0, bytes, rsp, title, &table, &mut chain, own_base, &mut own) {
                        identified += 1;
                        // Zero: sampled outside the title, not a title leaf.
                        let leaf = if in_title(rip) { chain.first().copied().unwrap_or(0) } else { 0 };
                        // Many callbacks are wrappers around a shared inner loop.
                        let child = chain.windows(3).find(|w| w[1] == job && w[2] == 0x221c1f0)
                            .map_or(0, |w| w[0]);
                        *dispatched_jobs.entry((job, child, leaf)).or_default() += 1;
                    }
                }
                let elapsed = last_report.elapsed();
                if elapsed.as_secs() >= 1 {
                    let mut rows: Vec<_> = dispatched_jobs.drain().map(|((j, c, f), n)| (j, c, f, n)).collect();
                    rows.sort_unstable();
                    tracing::info!(elapsed_us = elapsed.as_micros() as u64, sampled, in_syscall, identified,
                        job_child_leaf_count = ?rows, "job dispatch samples");
                    last_report = std::time::Instant::now();
                    (sampled, in_syscall, identified) = (0, 0, 0);
                }
                continue;
            }
            tally.samples += 1;
            let (name, function) = if in_title(rip) {
                let base = title.unwrap().0;
                ("title".to_owned(), title_function(&table, rip - base).unwrap_or(rip - base))
            } else {
                let (name, base) = module(&mut modules, rip);
                let mut image = 0u64;
                // SAFETY: a lookup; the sampled thread runs again.
                let entry = unsafe { RtlLookupFunctionEntry(rip as u64, &mut image, std::ptr::null_mut()) };
                let function = if !entry.is_null() && image as usize == base && base != 0 {
                    unsafe { (*entry).BeginAddress as usize }
                } else {
                    rip.wrapping_sub(base) & !0xF
                };
                // The nearest title return address on the stack.
                for &value in &stack[..got.min(8192) / 8] {
                    let value = value as usize;
                    if in_title(value) && value >= title.unwrap().0 + 8 {
                        let mut code = [0u8; 7];
                        if read(value - 7, &mut code) != 0 && after_call(&code) {
                            let base = title.unwrap().0;
                            let caller = title_function(&table, value - base).unwrap_or(value - base);
                            *tally.callers.entry((name.clone(), function, caller)).or_default() += 1;
                            break;
                        }
                    }
                }
                (name, function)
            };
            let mut before = [0u8; 2];
            let syscall = read(rip.wrapping_sub(2), &mut before) != 0 && before == [0x0F, 0x05];
            if own_base != 0 && !in_title(rip) && module(&mut modules, rip).1 == own_base {
                *tally.own_pc.entry(rip - own_base).or_default() += 1;
            }
            if !syscall && let Some(title) = title && got != 0 {
                chain.clear();
                own.clear();
                // SAFETY: the buffer is COPY + PAD bytes; `got` of them copied.
                let bytes = unsafe { std::slice::from_raw_parts(stack.as_ptr().cast::<u8>(), got) };
                let _ = unwind(&ctx.0, bytes, rsp, title, &table, &mut chain, own_base, &mut own);
                tally.chain(&chain, &roots);
                tally.own(&own, &chain);
            }
            let counts = tally.modules.entry(name.clone()).or_default();
            counts[0] += 1;
            counts[1] += u64::from(syscall);
            let thread = tally.threads.entry(tid).or_default();
            thread[0] += 1;
            thread[1] += u64::from(!syscall);
            *tally.sites.entry((tid, name.clone(), function, syscall)).or_default() += 1;
            if !syscall {
                *tally.thread_functions.entry((tid, name.clone(), function)).or_default() += 1;
            }
            *tally.functions.entry((name, function)).or_default() += 1;
            if last_report.elapsed().as_secs() >= 5 && tally.samples > 0 {
                last_report = std::time::Instant::now();
                tally.report();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn direct_job_child_only_at_dispatch() {
        assert_eq!(super::dispatched(0x221c29c, &[0x10, 0x20, 0x30]), Some(0x30));
        assert_eq!(super::dispatched(0x221c3c2, &[0x10]), None);
        assert_eq!(super::dispatched(0x221c29c, &[]), None);
    }

    #[test]
    fn return_addresses_after_calls() {
        assert!(super::after_call(&[0, 0, 0xE8, 1, 2, 3, 4]));
        assert!(super::after_call(&[0, 0xFF, 0x15, 1, 2, 3, 4]));
        assert!(super::after_call(&[0, 0, 0, 0, 0, 0xFF, 0xD0]));
        assert!(!super::after_call(&[0, 0, 0, 0, 0, 0, 0xC3]));
    }

    #[test]
    fn work_under_task_loops() {
        let mut tally = super::Tally::default();
        tally.chain(&[0x10, 0x20, 0x30, 0x221c1f0, 0x40, 0x10], &[0x221c1f0]);
        tally.chain(&[0x221c1f0], &[0x221c1f0]);
        assert_eq!(tally.inclusive[&0x10], 1);
        assert_eq!(tally.inclusive[&0x221c1f0], 2);
        assert_eq!(tally.jobs[&[0x221c1f0, 0x30, 0x20, 0x10, 0, 0]], 1);
        assert_eq!(tally.jobs[&[0x221c1f0, 0, 0, 0, 0, 0]], 1);
        assert_eq!(tally.leaves[&(0x221c1f0, 0x10)], 1);
        tally.own(&[0x1800, 0x2000], &[0x69cd0, 0x221c1f0]);
        tally.own(&[], &[0x69cd0]);
        assert_eq!(tally.own.len(), 1);
        assert_eq!(tally.own[&([0x1800, 0x2000, 0, 0, 0, 0], 0x69cd0)], 1);
    }
}
