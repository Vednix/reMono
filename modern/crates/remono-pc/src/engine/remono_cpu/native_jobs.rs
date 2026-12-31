//! Clean-room AVX2 replacements and capacity fixes for hot retail `1.0.2.1`
//! title functions.
//!
//! Each patch verifies the exact retail BLAKE3 image hash and entry machine
//! bytes before modifying code, and can be disabled individually with `=0`:
//!
//! - `LARP_REMONO_RECYCLE_BUCKETS` (`+0x55ae100`, `+0x55ae190`): 16-wide
//!   read-only AVX2 scan (`vpor` + `vptest`) for sparse hash-bucket recyclers.
//!   Avoids rewriting null slots to zero (which dirties every cache line) and
//!   hoists the freelist head into a register.
//! - `LARP_REMONO_SPHERE_SELECT` (`+0x54c03e0`): AVX2+FMA+POPCNT sphere
//!   distance culling that hoists SoA pointers, uses a 2 KiB L1-resident pack
//!   table, skips unaligned stores completely on zero-hit blocks, and drops
//!   per-lane bounds checks on full interior blocks.
//! - `LARP_REMONO_AT_POOL_GROW` (`+0xcc83ec`): expands the fixed 48-byte entry
//!   pool from 20,000 slots (960,000 B) to 80,000 slots (3,840,000 B) to
//!   prevent late-session pool exhaustion crashes in dense open-world scenes.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::{
    __m256i, _CMP_LE_OS, _mm_loadl_epi64, _mm256_add_epi32, _mm256_and_ps, _mm256_broadcast_ss,
    _mm256_castsi256_pd, _mm256_castsi256_ps, _mm256_cmp_ps, _mm256_cmpeq_epi64,
    _mm256_cmpgt_epi32, _mm256_cvtepu8_epi32, _mm256_fmadd_ps, _mm256_loadu_ps,
    _mm256_loadu_si256, _mm256_movemask_pd, _mm256_movemask_ps, _mm256_mul_ps, _mm256_or_si256,
    _mm256_permutevar8x32_epi32, _mm256_permutevar8x32_ps, _mm256_set1_epi32, _mm256_setr_epi32,
    _mm256_setzero_ps, _mm256_setzero_si256, _mm256_storeu_ps, _mm256_storeu_si256, _mm256_sub_ps,
    _mm256_testz_si256,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const RETAIL_1021: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

fn env_enabled(name: &str) -> bool {
    match std::env::var(name) {
        Ok(v) => {
            let s = v.trim();
            !(s == "0"
                || s.eq_ignore_ascii_case("false")
                || s.eq_ignore_ascii_case("off")
                || s.eq_ignore_ascii_case("no"))
        }
        Err(_) => true,
    }
}

/// Retail hash-bucket table header shared by `+0x55ae100` (node next at +0x20)
/// and `+0x55ae190` (node next at +0x10).
#[repr(C)]
struct BucketTable {
    slots: *mut usize,
    capacity: u32,
    _pad0c: u32,
    count: u32,
    _pad14: [u32; 5],
    free: usize,
}

const _: () = {
    assert!(std::mem::offset_of!(BucketTable, slots) == 0x00);
    assert!(std::mem::offset_of!(BucketTable, capacity) == 0x08);
    assert!(std::mem::offset_of!(BucketTable, count) == 0x10);
    assert!(std::mem::offset_of!(BucketTable, free) == 0x28);
};

/// Retail SoA sphere culling set passed to `+0x54c03e0`.
#[repr(C)]
struct SphereSet {
    count: i32,
    _pad04: u32,
    x: *const f32,
    y: *const f32,
    z: *const f32,
    radius_sq: *const f32,
}

const _: () = {
    assert!(std::mem::offset_of!(SphereSet, count) == 0x00);
    assert!(std::mem::offset_of!(SphereSet, x) == 0x08);
    assert!(std::mem::offset_of!(SphereSet, y) == 0x10);
    assert!(std::mem::offset_of!(SphereSet, z) == 0x18);
    assert!(std::mem::offset_of!(SphereSet, radius_sq) == 0x20);
};

#[cfg(target_arch = "x86_64")]
#[repr(C, align(64))]
struct AlignedPackLut([[u8; 8]; 256]);

#[cfg(target_arch = "x86_64")]
const PACK_LUT: AlignedPackLut = {
    let mut table = [[0u8; 8]; 256];
    let mut mask = 0usize;
    while mask < 256 {
        let mut out = 0usize;
        let mut lane = 0usize;
        while lane < 8 {
            if (mask & (1 << lane)) != 0 {
                table[mask][out] = lane as u8;
                out += 1;
            }
            lane += 1;
        }
        mask += 1;
    }
    AlignedPackLut(table)
};

#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn unlink_bucket_chain<const NEXT_OFF: usize>(
    slots: *mut usize,
    index: usize,
    free: &mut usize,
    left: &mut u32,
) {
    // SAFETY: `index < capacity` and each chain node is valid title memory with
    // `free_next` at `+0x00` and `bucket_next` at `+NEXT_OFF`.
    unsafe {
        let mut node = *slots.add(index);
        *slots.add(index) = 0;
        while node != 0 {
            let next = *((node + NEXT_OFF) as *const usize);
            *(node as *mut usize) = *free;
            *free = node;
            *left = left.wrapping_sub(1);
            node = next;
        }
    }
}

/// Scans `table.slots[0..table.capacity]` read-only in 16-slot (128-byte) AVX2
/// chunks, writing only to non-null slots and flushing `table.free` once.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn recycle_table_avx2<const NEXT_OFF: usize>(table: *mut BucketTable) -> u32 {
    // SAFETY: `table` is a live `BucketTable` passed by the retail caller.
    unsafe {
        let cap = (*table).capacity;
        let mut left = (*table).count;
        if cap != 0 && left != 0 {
            let slots = (*table).slots;
            let mut free = (*table).free;
            let cap_usize = cap as usize;
            let mut i = 0usize;
            let zero = _mm256_setzero_si256();

            while i + 16 <= cap_usize {
                let p = slots.add(i) as *const __m256i;
                let v0 = _mm256_loadu_si256(p);
                let v1 = _mm256_loadu_si256(p.add(1));
                let v2 = _mm256_loadu_si256(p.add(2));
                let v3 = _mm256_loadu_si256(p.add(3));
                let any = _mm256_or_si256(_mm256_or_si256(v0, v1), _mm256_or_si256(v2, v3));
                if _mm256_testz_si256(any, any) != 0 {
                    i += 16;
                    continue;
                }
                let m0 = _mm256_movemask_pd(_mm256_castsi256_pd(_mm256_cmpeq_epi64(v0, zero))) as u32;
                let m1 = _mm256_movemask_pd(_mm256_castsi256_pd(_mm256_cmpeq_epi64(v1, zero))) as u32;
                let m2 = _mm256_movemask_pd(_mm256_castsi256_pd(_mm256_cmpeq_epi64(v2, zero))) as u32;
                let m3 = _mm256_movemask_pd(_mm256_castsi256_pd(_mm256_cmpeq_epi64(v3, zero))) as u32;
                let mut non_null = !(m0 | (m1 << 4) | (m2 << 8) | (m3 << 12)) & 0xFFFF;
                while non_null != 0 {
                    let bit = non_null.trailing_zeros() as usize;
                    non_null &= non_null - 1;
                    unlink_bucket_chain::<NEXT_OFF>(slots, i + bit, &mut free, &mut left);
                    if left == 0 {
                        (*table).free = free;
                        (*table).count = 0;
                        return cap;
                    }
                }
                i += 16;
            }

            while i < cap_usize {
                if *slots.add(i) != 0 {
                    unlink_bucket_chain::<NEXT_OFF>(slots, i, &mut free, &mut left);
                    if left == 0 {
                        break;
                    }
                }
                i += 1;
            }
            (*table).free = free;
        }
        (*table).count = 0;
        cap
    }
}

/// Replacement for retail `+0x55ae100` (`owner` -> table at `+0xf0010`, node
/// chain pointer at `+0x20`, resets `*(owner + 0xf001c) = 0x3000`, returns table).
#[cfg(target_arch = "x86_64")]
extern "system" fn recycle_buckets_owner(owner: usize) -> *mut BucketTable {
    // SAFETY: installed only after verifying AVX2 support and retail `+0x55ae100` bytes.
    unsafe {
        let table = *((owner + 0x000F_0010) as *const *mut BucketTable);
        recycle_table_avx2::<0x20>(table);
        *((owner + 0x000F_001C) as *mut u32) = 0x3000;
        table
    }
}

/// Replacement for retail `+0x55ae190` (`table` direct, node chain pointer at
/// `+0x10`, returns `capacity`).
#[cfg(target_arch = "x86_64")]
extern "system" fn recycle_buckets_direct(table: *mut BucketTable) -> usize {
    // SAFETY: installed only after verifying AVX2 support and retail `+0x55ae190` bytes.
    unsafe { recycle_table_avx2::<0x10>(table) as usize }
}

/// AVX2+FMA+POPCNT sphere culling core matching retail `+0x54c03e0` bit-for-bit.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma,popcnt")]
unsafe fn sphere_select_avx2(
    indices: *mut u32,
    distances: *mut f32,
    mut written: u32,
    spheres: *const SphereSet,
    first_block: u32,
    end_block: u32,
    center: *const f32,
) -> u32 {
    if first_block >= end_block {
        return written;
    }
    // SAFETY: caller provides valid aligned/readable SoA buffers for blocks
    // `[first_block..end_block)`, `center[0..3]`, and output buffers with at
    // least 8 elements of slack at every write position (same contract as retail).
    unsafe {
        let count = (*spheres).count;
        let px = (*spheres).x;
        let py = (*spheres).y;
        let pz = (*spheres).z;
        let pr2 = (*spheres).radius_sq;

        let cx = _mm256_broadcast_ss(&*center);
        let cy = _mm256_broadcast_ss(&*center.add(1));
        let cz = _mm256_broadcast_ss(&*center.add(2));
        let lanes = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let vstep = _mm256_set1_epi32(8);
        let lut_ptr = PACK_LUT.0.as_ptr();

        let mut store_hits = |mask: u32, vidx: __m256i, d2: std::arch::x86_64::__m256| {
            let packed_bytes = _mm_loadl_epi64(lut_ptr.add(mask as usize) as *const _);
            let perm = _mm256_cvtepu8_epi32(packed_bytes);
            let out_idx = _mm256_permutevar8x32_epi32(vidx, perm);
            let out_d2 = _mm256_permutevar8x32_ps(d2, perm);
            let dst = written as usize;
            _mm256_storeu_si256(indices.add(dst) as *mut __m256i, out_idx);
            _mm256_storeu_ps(distances.add(dst), out_d2);
            written = written.wrapping_add(mask.count_ones());
        };

        if count >= 0 && end_block < 0x1000_0000 {
            let count_u = count as u32;
            let effective_end = end_block.min(count_u.saturating_add(7) >> 3);
            if first_block >= effective_end {
                return written;
            }
            let full_end = effective_end.min(count_u >> 3);
            let mut vidx = _mm256_add_epi32(_mm256_set1_epi32((first_block << 3) as i32), lanes);

            // Fast interior loop: all 8 lanes are strictly < `count`, so no
            // per-block `vpcmpgtd` + `vandps` is needed.
            let mut b = first_block;
            while b < full_end {
                let off = (b as usize) << 3;
                let dx = _mm256_sub_ps(_mm256_loadu_ps(px.add(off)), cx);
                let dy = _mm256_sub_ps(_mm256_loadu_ps(py.add(off)), cy);
                let dz = _mm256_sub_ps(_mm256_loadu_ps(pz.add(off)), cz);
                let d2 = _mm256_fmadd_ps(dz, dz, _mm256_fmadd_ps(dy, dy, _mm256_mul_ps(dx, dx)));
                let hit = _mm256_cmp_ps::<_CMP_LE_OS>(d2, _mm256_loadu_ps(pr2.add(off)));
                let mask = _mm256_movemask_ps(hit) as u32;
                if mask != 0 {
                    store_hits(mask, vidx, d2);
                }
                vidx = _mm256_add_epi32(vidx, vstep);
                b += 1;
            }

            // At most one partial tail block when `count` is not a multiple of 8.
            if b < effective_end {
                let off = (b as usize) << 3;
                let vcount = _mm256_set1_epi32(count);
                let dx = _mm256_sub_ps(_mm256_loadu_ps(px.add(off)), cx);
                let dy = _mm256_sub_ps(_mm256_loadu_ps(py.add(off)), cy);
                let dz = _mm256_sub_ps(_mm256_loadu_ps(pz.add(off)), cz);
                let d2 = _mm256_fmadd_ps(dz, dz, _mm256_fmadd_ps(dy, dy, _mm256_mul_ps(dx, dx)));
                let in_range = _mm256_cmp_ps::<_CMP_LE_OS>(d2, _mm256_loadu_ps(pr2.add(off)));
                let in_bounds = _mm256_castsi256_ps(_mm256_cmpgt_epi32(vcount, vidx));
                let mask = _mm256_movemask_ps(_mm256_and_ps(in_bounds, in_range)) as u32;
                if mask != 0 {
                    store_hits(mask, vidx, d2);
                }
            }
            return written;
        }

        // Exact signed `i32` fallback for negative `count` or very large block indices.
        let vcount = _mm256_set1_epi32(count);
        let mut vidx = _mm256_add_epi32(_mm256_set1_epi32((first_block.wrapping_mul(8)) as i32), lanes);
        for b in first_block..end_block {
            let off = (b as usize) << 3;
            let dx = _mm256_sub_ps(_mm256_loadu_ps(px.add(off)), cx);
            let dy = _mm256_sub_ps(_mm256_loadu_ps(py.add(off)), cy);
            let dz = _mm256_sub_ps(_mm256_loadu_ps(pz.add(off)), cz);
            let d2 = _mm256_fmadd_ps(dz, dz, _mm256_fmadd_ps(dy, dy, _mm256_mul_ps(dx, dx)));
            let in_range = _mm256_cmp_ps::<_CMP_LE_OS>(d2, _mm256_loadu_ps(pr2.add(off)));
            let in_bounds = _mm256_castsi256_ps(_mm256_cmpgt_epi32(vcount, vidx));
            let mask = _mm256_movemask_ps(_mm256_and_ps(in_bounds, in_range)) as u32;
            if mask != 0 {
                store_hits(mask, vidx, d2);
            }
            vidx = _mm256_add_epi32(vidx, vstep);
        }
        written
    }
}

/// Global pointer address of retail audio buffer pool manager (`base + 0x0A92_3120`).
static AUDIO_POOL_GLOBAL: AtomicUsize = AtomicUsize::new(0);

/// Zeroes one 1 KiB audio mix buffer inline with 32 AVX2 `vmovdqu` stores,
/// preventing LLVM `LoopIdiomRecognize` from rewriting the zeroing loop into
/// an out-of-line `vcruntime140!memset` call on every buffer.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn zero_1k_inline_avx2(dst: *mut u8) {
    unsafe {
        std::arch::asm!(
            "vpxor ymm0, ymm0, ymm0",
            "vmovdqu [{p} + 0x000], ymm0",
            "vmovdqu [{p} + 0x020], ymm0",
            "vmovdqu [{p} + 0x040], ymm0",
            "vmovdqu [{p} + 0x060], ymm0",
            "vmovdqu [{p} + 0x080], ymm0",
            "vmovdqu [{p} + 0x0a0], ymm0",
            "vmovdqu [{p} + 0x0c0], ymm0",
            "vmovdqu [{p} + 0x0e0], ymm0",
            "vmovdqu [{p} + 0x100], ymm0",
            "vmovdqu [{p} + 0x120], ymm0",
            "vmovdqu [{p} + 0x140], ymm0",
            "vmovdqu [{p} + 0x160], ymm0",
            "vmovdqu [{p} + 0x180], ymm0",
            "vmovdqu [{p} + 0x1a0], ymm0",
            "vmovdqu [{p} + 0x1c0], ymm0",
            "vmovdqu [{p} + 0x1e0], ymm0",
            "vmovdqu [{p} + 0x200], ymm0",
            "vmovdqu [{p} + 0x220], ymm0",
            "vmovdqu [{p} + 0x240], ymm0",
            "vmovdqu [{p} + 0x260], ymm0",
            "vmovdqu [{p} + 0x280], ymm0",
            "vmovdqu [{p} + 0x2a0], ymm0",
            "vmovdqu [{p} + 0x2c0], ymm0",
            "vmovdqu [{p} + 0x2e0], ymm0",
            "vmovdqu [{p} + 0x300], ymm0",
            "vmovdqu [{p} + 0x320], ymm0",
            "vmovdqu [{p} + 0x340], ymm0",
            "vmovdqu [{p} + 0x360], ymm0",
            "vmovdqu [{p} + 0x380], ymm0",
            "vmovdqu [{p} + 0x3a0], ymm0",
            "vmovdqu [{p} + 0x3c0], ymm0",
            "vmovdqu [{p} + 0x3e0], ymm0",
            p = in(reg) dst,
            out("ymm0") _,
            options(nostack, preserves_flags),
        );
    }
}

/// Zeroes one 1 KiB audio mix buffer inline with 32 AVX2 `vmovdqu` stores
/// while interleaving 16 `prefetchw` hints across all cache lines of the next
/// 1 KiB buffer (`nxt`), pulling lines directly into L1D Exclusive/Modified
/// state before stores hit the second half (`+0x200..+0x3e0`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn zero_1k_inline_avx2_prefetchw(dst: *mut u8, nxt: *mut u8) {
    unsafe {
        std::arch::asm!(
            "vpxor ymm0, ymm0, ymm0",
            "prefetchw [{q} + 0x000]",
            "vmovdqu [{p} + 0x000], ymm0",
            "vmovdqu [{p} + 0x020], ymm0",
            "prefetchw [{q} + 0x040]",
            "vmovdqu [{p} + 0x040], ymm0",
            "vmovdqu [{p} + 0x060], ymm0",
            "prefetchw [{q} + 0x080]",
            "vmovdqu [{p} + 0x080], ymm0",
            "vmovdqu [{p} + 0x0a0], ymm0",
            "prefetchw [{q} + 0x0c0]",
            "vmovdqu [{p} + 0x0c0], ymm0",
            "vmovdqu [{p} + 0x0e0], ymm0",
            "prefetchw [{q} + 0x100]",
            "vmovdqu [{p} + 0x100], ymm0",
            "vmovdqu [{p} + 0x120], ymm0",
            "prefetchw [{q} + 0x140]",
            "vmovdqu [{p} + 0x140], ymm0",
            "vmovdqu [{p} + 0x160], ymm0",
            "prefetchw [{q} + 0x180]",
            "vmovdqu [{p} + 0x180], ymm0",
            "vmovdqu [{p} + 0x1a0], ymm0",
            "prefetchw [{q} + 0x1c0]",
            "vmovdqu [{p} + 0x1c0], ymm0",
            "vmovdqu [{p} + 0x1e0], ymm0",
            "prefetchw [{q} + 0x200]",
            "vmovdqu [{p} + 0x200], ymm0",
            "vmovdqu [{p} + 0x220], ymm0",
            "prefetchw [{q} + 0x240]",
            "vmovdqu [{p} + 0x240], ymm0",
            "vmovdqu [{p} + 0x260], ymm0",
            "prefetchw [{q} + 0x280]",
            "vmovdqu [{p} + 0x280], ymm0",
            "vmovdqu [{p} + 0x2a0], ymm0",
            "prefetchw [{q} + 0x2c0]",
            "vmovdqu [{p} + 0x2c0], ymm0",
            "vmovdqu [{p} + 0x2e0], ymm0",
            "prefetchw [{q} + 0x300]",
            "vmovdqu [{p} + 0x300], ymm0",
            "vmovdqu [{p} + 0x320], ymm0",
            "prefetchw [{q} + 0x340]",
            "vmovdqu [{p} + 0x340], ymm0",
            "vmovdqu [{p} + 0x360], ymm0",
            "prefetchw [{q} + 0x380]",
            "vmovdqu [{p} + 0x380], ymm0",
            "vmovdqu [{p} + 0x3a0], ymm0",
            "prefetchw [{q} + 0x3c0]",
            "vmovdqu [{p} + 0x3c0], ymm0",
            "vmovdqu [{p} + 0x3e0], ymm0",
            p = in(reg) dst,
            q = in(reg) nxt,
            out("ymm0") _,
            options(nostack, preserves_flags),
        );
    }
}

static AUDIO_ZERO_ASM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static AUDIO_ZERO_PREFETCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Zeroes all 1 KiB (256-float) audio mix buffers listed at `[ctx + 0x628]`
/// (`count` u16 indices at `[ctx + 0x7d0]`) in one hoisted AVX2 loop,
/// eliminating `count` nested `0x4d9f670 -> 0x4d9f6a0 -> 0x4d9f6c0` calls,
/// per-buffer `vzeroupper` transitions, out-of-line `memset` calls, and
/// repeated global pointer reloads.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn zero_audio_buffers_avx2(pool_base: *mut u8, indices: *const u16, count: u32) {
    use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
    let use_asm = AUDIO_ZERO_ASM.load(Ordering::Relaxed);
    let use_pfw = AUDIO_ZERO_PREFETCH.load(Ordering::Relaxed);
    let mut i = 0usize;
    let n = count as usize;
    if use_asm {
        while i < n {
            // SAFETY: caller verified `indices[0..n]` and `pool_base + (idx << 10)` for `idx <= 0xfffe`.
            let idx = unsafe { *indices.add(i) } as usize;
            if idx <= 0xFFFE {
                let dst = unsafe { pool_base.add(idx << 10) };
                if i + 1 < n {
                    let next_idx = unsafe { *indices.add(i + 1) } as usize;
                    if next_idx <= 0xFFFE {
                        let nxt = unsafe { pool_base.add(next_idx << 10) };
                        if use_pfw {
                            unsafe { zero_1k_inline_avx2_prefetchw(dst, nxt) };
                            i += 1;
                            continue;
                        }
                        _mm_prefetch::<_MM_HINT_T0>(nxt as *const i8);
                    }
                }
                unsafe { zero_1k_inline_avx2(dst) };
            }
            i += 1;
        }
    } else {
        let zero = _mm256_setzero_ps();
        while i < n {
            let idx = unsafe { *indices.add(i) } as usize;
            if idx <= 0xFFFE {
                let dst = unsafe { pool_base.add(idx << 10) } as *mut f32;
                let mut off = 0usize;
                while off < 256 {
                    unsafe {
                        _mm256_storeu_ps(dst.add(off), zero);
                        _mm256_storeu_ps(dst.add(off + 8), zero);
                        _mm256_storeu_ps(dst.add(off + 16), zero);
                        _mm256_storeu_ps(dst.add(off + 24), zero);
                    }
                    off += 32;
                }
            }
            i += 1;
        }
    }
}

/// Replacement for retail `+0x12072d` (`call 0x144f4b620`, a `pause; ret` inside
/// the 2.0 ms `QueryPerformanceCounter` busy-wait loop of `+0x120530`). Yielding the
/// logical processor via `SwitchToThread` instead of busy-spinning frees ~0.18 CPU
/// cores on saturated 6C/8C CPUs while keeping sub-millisecond wakeup latency.
#[cfg(all(windows, target_arch = "x86_64"))]
extern "system" fn pacer_yield_entry() {
    unsafe extern "system" {
        fn SwitchToThread() -> i32;
    }
    // SAFETY: Win32 `SwitchToThread` takes no arguments and preserves all Win64 callee-saved state.
    unsafe {
        let _ = SwitchToThread();
    }
}

/// Replacement for retail `+0x4d9f630` (top `#1` hotspot in title image at ~4.0%).
#[cfg(target_arch = "x86_64")]
extern "system" fn zero_audio_buffers_entry(ctx: usize) {
    // SAFETY: installed only after verifying AVX2 support and retail `+0x4d9f630` bytes.
    unsafe {
        let count = *((ctx + 0x7D0) as *const u32);
        if count == 0 {
            return;
        }
        let mgr_ptr = AUDIO_POOL_GLOBAL.load(Ordering::Relaxed) as *const usize;
        let mgr = *mgr_ptr;
        let pool_base = *((mgr + 0x28) as *const *mut u8);
        let indices = (ctx + 0x628) as *const u16;
        zero_audio_buffers_avx2(pool_base, indices, count);
    }
}

/// Replacement for retail `+0x54c03e0`.
#[cfg(target_arch = "x86_64")]
extern "system" fn sphere_select_entry(
    indices: *mut u32,
    distances: *mut f32,
    written: u32,
    spheres: *const SphereSet,
    first_block: u32,
    end_block: u32,
    center: *const f32,
) -> u32 {
    // SAFETY: installed only after verifying AVX2+FMA+POPCNT and retail `+0x54c03e0` bytes.
    unsafe { sphere_select_avx2(indices, distances, written, spheres, first_block, end_block, center) }
}

/// Installs Wave 1 clean-room native job replacements & pool fixes on retail `1.0.2.1`.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != RETAIL_1021 {
        return;
    }

    #[cfg(target_arch = "x86_64")]
    if env_enabled("LARP_REMONO_RECYCLE_BUCKETS") && std::is_x86_feature_detected!("avx2") {
        // `+0x55ae100`: `push rsi; mov rax, [rcx+0xf0010]` (8 bytes)
        const OWNER_ENTRY: [u8; 8] = [0x56, 0x48, 0x8B, 0x81, 0x10, 0x00, 0x0F, 0x00];
        // `+0x55ae190`: `mov eax, [rcx+0x8]; test rax, rax` (6 bytes)
        const DIRECT_ENTRY: [u8; 6] = [0x8B, 0x41, 0x08, 0x48, 0x85, 0xC0];
        // SAFETY: byte-verified retail 1.0.2.1 entry points placed before title threads run.
        let r_owner = unsafe {
            remono_loader::replace(
                base + 0x055A_E100,
                &OWNER_ENTRY,
                recycle_buckets_owner as *const () as usize,
            )
        };
        let r_direct = unsafe {
            remono_loader::replace(
                base + 0x055A_E190,
                &DIRECT_ENTRY,
                recycle_buckets_direct as *const () as usize,
            )
        };
        tracing::info!(
            owner_ok = r_owner.is_ok(),
            direct_ok = r_direct.is_ok(),
            "reMono (LARP_REMONO_RECYCLE_BUCKETS): AVX2 read-only sparse bucket recyclers (+0x55ae100, +0x55ae190)"
        );
    }

    #[cfg(target_arch = "x86_64")]
    if env_enabled("LARP_REMONO_SPHERE_SELECT")
        && std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("fma")
        && std::is_x86_feature_detected!("popcnt")
    {
        // `+0x54c03e0`: `push rsi; push rdi; sub rsp, 0x48` (6 bytes)
        const ENTRY: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x48];
        // SAFETY: byte-verified retail 1.0.2.1 entry point placed before title threads run.
        let r = unsafe {
            remono_loader::replace(
                base + 0x054C_03E0,
                &ENTRY,
                sphere_select_entry as *const () as usize,
            )
        };
        tracing::info!(
            ok = r.is_ok(),
            "reMono (LARP_REMONO_SPHERE_SELECT): AVX2+FMA zero-hit skip sphere selector (+0x54c03e0)"
        );
    }

    if env_enabled("LARP_REMONO_AT_POOL_GROW") {
        // `+0xcc83ec`: `mov eax, [rax+0x18]; shl eax, 4; lea ebx, [rax+rax*2]` (20,000 * 48 = 960,000 B)
        // -> `mov ebx, 0x3a9800; nop x4` (80,000 * 48 = 3,840,000 B, within 17-bit index ceiling).
        const OLD_9: [u8; 9] = [0x8B, 0x40, 0x18, 0xC1, 0xE0, 0x04, 0x8D, 0x1C, 0x40];
        const NEW_9: [u8; 9] = [0xBB, 0x00, 0x98, 0x3A, 0x00, 0x90, 0x90, 0x90, 0x90];
        // SAFETY: byte-verified retail 1.0.2.1 patch; `eax` is dead at `+0xcc83f5`.
        let r = unsafe { remono_loader::patch(base + 0x00CC_83EC, &OLD_9, &NEW_9) };
        tracing::info!(
            ok = r.is_ok(),
            "reMono (LARP_REMONO_AT_POOL_GROW): expanded 48B fixed pool 20k -> 80k entries (+0xcc83ec)"
        );
    }

    #[cfg(target_arch = "x86_64")]
    if env_enabled("LARP_REMONO_AUDIO_ZERO_LOOP") && std::is_x86_feature_detected!("avx2") {
        // `+0x4d9f630`: `push rsi; push rdi; sub rsp, 0x28; cmp dword ptr [rcx+0x7d0], 0` (13 bytes)
        const ENTRY_13: [u8; 13] = [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0xB9, 0xD0, 0x07, 0x00, 0x00, 0x00,
        ];
        AUDIO_POOL_GLOBAL.store(base + 0x0A92_3120, Ordering::Relaxed);
        let asm = env_enabled("LARP_REMONO_AUDIO_ZERO_ASM") && env_enabled("LARP_AUDIO_ZERO_ASM");
        let pfw = env_enabled("LARP_REMONO_AUDIO_ZERO_PREFETCH") && env_enabled("LARP_AUDIO_ZERO_PREFETCH");
        AUDIO_ZERO_ASM.store(asm, Ordering::Relaxed);
        AUDIO_ZERO_PREFETCH.store(pfw, Ordering::Relaxed);
        // SAFETY: byte-verified retail 1.0.2.1 entry point placed before title threads run.
        let r = unsafe {
            remono_loader::replace(
                base + 0x04D9_F630,
                &ENTRY_13,
                zero_audio_buffers_entry as *const () as usize,
            )
        };
        tracing::info!(
            ok = r.is_ok(),
            asm,
            prefetchw = pfw,
            "reMono (LARP_REMONO_AUDIO_ZERO_LOOP): hoisted AVX2 1 KiB audio mix buffer zeroer (+0x4d9f630)"
        );
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    if env_enabled("LARP_REMONO_PACER_YIELD") {
        // `+0x12072d`: `call 0x144f4b620` (`e8 ee ae e2 04`) inside `+0x120530`'s 2.0 ms QPC spin loop.
        const CALL_5: [u8; 5] = [0xE8, 0xEE, 0xAE, 0xE2, 0x04];
        // SAFETY: byte-verified retail 1.0.2.1 call site with 16-byte aligned 0x40-byte stack frame.
        let r = unsafe {
            remono_loader::call_site(
                base + 0x0012_072D,
                &CALL_5,
                pacer_yield_entry as *const () as usize,
            )
        };
        tracing::info!(
            ok = r.is_ok(),
            "reMono (LARP_REMONO_PACER_YIELD): replaced 2ms QPC busy-spin pause with SwitchToThread (+0x12072d)"
        );
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    fn scalar_sphere_select(
        count: i32,
        x: &[f32],
        y: &[f32],
        z: &[f32],
        r2: &[f32],
        first_block: u32,
        end_block: u32,
        center: [f32; 3],
        initial_written: u32,
    ) -> (Vec<u32>, Vec<f32>, u32) {
        let mut idx_out = Vec::new();
        let mut dist_out = Vec::new();
        let mut written = initial_written;
        if first_block >= end_block {
            return (idx_out, dist_out, written);
        }
        for b in first_block..end_block {
            for lane in 0..8u32 {
                let idx = b.wrapping_mul(8).wrapping_add(lane) as i32;
                let off = ((b as usize) << 3) + lane as usize;
                let dx = x[off] - center[0];
                let dy = y[off] - center[1];
                let dz = z[off] - center[2];
                let d2 = dz.mul_add(dz, dy.mul_add(dy, dx * dx));
                if count > idx && d2 <= r2[off] {
                    idx_out.push(idx as u32);
                    dist_out.push(d2);
                    written = written.wrapping_add(1);
                }
            }
        }
        (idx_out, dist_out, written)
    }

    #[test]
    fn sphere_select_matches_scalar_across_edge_cases() {
        if !(std::is_x86_feature_detected!("avx2")
            && std::is_x86_feature_detected!("fma")
            && std::is_x86_feature_detected!("popcnt"))
        {
            return;
        }
        let blocks = 17usize;
        let len = blocks * 8;
        let mut x = vec![0.0f32; len];
        let mut y = vec![0.0f32; len];
        let mut z = vec![0.0f32; len];
        let mut r2 = vec![0.0f32; len];
        let center = [1.25f32, -2.5f32, 3.75f32];

        for i in 0..len {
            let b = i / 8;
            match b {
                // All-miss block
                0 | 4 | 9 | 14 => {
                    x[i] = 100.0 + i as f32;
                    y[i] = -50.0;
                    z[i] = 20.0;
                    r2[i] = 1.0;
                }
                // All-hit block
                2 | 10 => {
                    x[i] = center[0] + (i % 8) as f32 * 0.1;
                    y[i] = center[1];
                    z[i] = center[2];
                    r2[i] = 100.0;
                }
                // Exact boundary + NaN rejection block
                5 => {
                    x[i] = if i % 8 == 3 { f32::NAN } else { center[0] + 2.0 };
                    y[i] = center[1];
                    z[i] = center[2];
                    r2[i] = if i % 8 == 4 { f32::NAN } else { 4.0 };
                }
                // Mixed partial hit masks
                _ => {
                    x[i] = center[0] + ((i * 7) % 13) as f32 - 6.0;
                    y[i] = center[1] + ((i * 5) % 11) as f32 - 5.0;
                    z[i] = center[2] + ((i * 3) % 9) as f32 - 4.0;
                    r2[i] = if (i * 11 + b) % 3 == 0 { 45.0 } else { 4.0 };
                }
            }
        }

        let cases = [
            (-5i32, 0u32, 17u32, 0u32),
            (0, 0, 17, 3),
            (1, 0, 1, 0),
            (7, 0, 2, 2),
            (8, 0, 1, 0),
            (13, 0, 4, 5),
            (len as i32, 0, 17, 0),
            (len as i32 - 3, 0, 17, 4),
            (len as i32 - 5, 3, 17, 1),
            (len as i32, 10, 10, 9), // first == end
            (len as i32, 12, 8, 9),  // first > end
            (20, 4, 17, 7),          // first_block past count
        ];

        for (count, first, end, init_written) in cases {
            let spheres = SphereSet {
                count,
                _pad04: 0,
                x: x.as_ptr(),
                y: y.as_ptr(),
                z: z.as_ptr(),
                radius_sq: r2.as_ptr(),
            };
            let (exp_idx, exp_dist, exp_written) =
                scalar_sphere_select(count, &x, &y, &z, &r2, first, end, center, init_written);

            let mut out_idx = vec![0xDEAD_BEEFu32; init_written as usize + len + 16];
            let mut out_dist = vec![-999.0f32; init_written as usize + len + 16];
            let got_written = unsafe {
                sphere_select_avx2(
                    out_idx.as_mut_ptr(),
                    out_dist.as_mut_ptr(),
                    init_written,
                    &spheres,
                    first,
                    end,
                    center.as_ptr(),
                )
            };
            assert_eq!(got_written, exp_written, "case=({count},{first},{end},{init_written})");
            let start = init_written as usize;
            let stop = got_written as usize;
            assert_eq!(&out_idx[start..stop], &exp_idx[..]);
            for (g, e) in out_dist[start..stop].iter().zip(&exp_dist) {
                assert_eq!(g.to_bits(), e.to_bits());
            }
        }
    }

    #[repr(C, align(16))]
    #[derive(Default)]
    struct TestNode {
        free_next: usize, // +0x00
        pad08: usize,     // +0x08
        next10: usize,    // +0x10 (direct table)
        pad18: usize,     // +0x18
        next20: usize,    // +0x20 (owner table)
    }

    fn verify_recycle<const NEXT_OFF: usize>(cap: usize, occupied: &[(usize, usize)], early_count: Option<u32>) {
        let total_nodes: usize = occupied.iter().map(|&(_, n)| n).sum();
        let mut nodes: Vec<TestNode> = (0..total_nodes).map(|_| TestNode::default()).collect();
        let mut slots = vec![0usize; cap];

        let mut cursor = 0usize;
        for &(slot_idx, chain_len) in occupied {
            assert!(chain_len > 0);
            let head = &mut nodes[cursor] as *mut TestNode as usize;
            slots[slot_idx] = head;
            for k in 0..chain_len {
                let next_ptr = if k + 1 < chain_len {
                    &mut nodes[cursor + k + 1] as *mut TestNode as usize
                } else {
                    0
                };
                if NEXT_OFF == 0x20 {
                    nodes[cursor + k].next20 = next_ptr;
                } else {
                    nodes[cursor + k].next10 = next_ptr;
                }
            }
            cursor += chain_len;
        }

        let sentinel_free = 0x1234_5678usize;
        let mut table = BucketTable {
            slots: slots.as_mut_ptr(),
            capacity: cap as u32,
            _pad0c: 0,
            count: early_count.unwrap_or(total_nodes as u32),
            _pad14: [0; 5],
            free: sentinel_free,
        };

        // Compute expected free list order from retail scalar traversal.
        let mut exp_order = Vec::new();
        let mut left = table.count;
        if cap != 0 && left != 0 {
            for &slot_head in &slots {
                let mut cur = slot_head;
                while cur != 0 {
                    exp_order.push(cur);
                    let next = unsafe { *((cur + NEXT_OFF) as *const usize) };
                    left = left.wrapping_sub(1);
                    cur = next;
                }
                if left == 0 {
                    break;
                }
            }
        }

        let ret_cap = unsafe { recycle_table_avx2::<NEXT_OFF>(&mut table) };
        assert_eq!(ret_cap, cap as u32);
        assert_eq!(table.count, 0);

        // Walk resulting freelist from `table.free` back to `sentinel_free`.
        let mut got_order = Vec::new();
        let mut cur = table.free;
        while cur != sentinel_free {
            got_order.push(cur);
            cur = unsafe { *(cur as *const usize) };
        }
        // Pushing nodes onto a LIFO freelist reverses traversal order.
        exp_order.reverse();
        assert_eq!(got_order, exp_order);

        if early_count.is_none() {
            assert!(slots.iter().all(|&s| s == 0));
        }
    }

    #[test]
    fn recycle_buckets_matches_scalar_for_both_layouts() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        for cap in [0, 1, 7, 15, 16, 17, 31, 32, 65, 257] {
            verify_recycle::<0x20>(cap, &[], None);
            verify_recycle::<0x10>(cap, &[], None);
            if cap >= 20 {
                let occ = [(0, 1), (3, 3), (15, 2), (16, 1), (cap - 1, 2)];
                verify_recycle::<0x20>(cap, &occ, None);
                verify_recycle::<0x10>(cap, &occ, None);
                // Early exit after first two occupied buckets (1 + 3 = 4 nodes).
                verify_recycle::<0x20>(cap, &occ, Some(4));
                verify_recycle::<0x10>(cap, &occ, Some(4));
            }
        }
    }

    #[test]
    fn recycle_buckets_owner_sets_state_and_returns_table() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        let mut slots = vec![0usize; 32];
        let mut node = TestNode::default();
        slots[19] = &mut node as *mut TestNode as usize;
        let mut table = BucketTable {
            slots: slots.as_mut_ptr(),
            capacity: 32,
            _pad0c: 0,
            count: 1,
            _pad14: [0; 5],
            free: 0,
        };
        let mut owner = vec![0u8; 0x000F_0028];
        let owner_addr = owner.as_mut_ptr() as usize;
        unsafe {
            *((owner_addr + 0x000F_0010) as *mut *mut BucketTable) = &mut table;
            *((owner_addr + 0x000F_001C) as *mut u32) = 0x1111;
        }
        let ret = recycle_buckets_owner(owner_addr);
        assert_eq!(ret, &mut table as *mut BucketTable);
        assert_eq!(table.count, 0);
        assert_eq!(slots[19], 0);
        assert_eq!(table.free, &mut node as *mut TestNode as usize);
        let state = unsafe { *((owner_addr + 0x000F_001C) as *const u32) };
        assert_eq!(state, 0x3000);
    }

    #[test]
    fn zero_audio_buffers_avx2_clears_selected_slots_and_skips_invalid() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        for pfw in [true, false] {
            AUDIO_ZERO_PREFETCH.store(pfw, Ordering::Relaxed);
            // 8 slots * 1024 bytes, filled with non-zero sentinel pattern.
            let mut pool = vec![0xA5u8; 8 * 1024];
            let indices: [u16; 5] = [1, 3, 0xFFFF, 5, 0];
            unsafe {
                zero_audio_buffers_avx2(pool.as_mut_ptr(), indices.as_ptr(), indices.len() as u32);
            }
            for slot in 0..8usize {
                let slice = &pool[slot * 1024..(slot + 1) * 1024];
                if matches!(slot, 0 | 1 | 3 | 5) {
                    assert!(slice.iter().all(|&b| b == 0), "pfw={pfw} slot {slot} was not zeroed");
                } else {
                    assert!(slice.iter().all(|&b| b == 0xA5), "pfw={pfw} slot {slot} was clobbered");
                }
            }
            // Zero count is a safe no-op.
            unsafe {
                zero_audio_buffers_avx2(pool.as_mut_ptr(), indices.as_ptr(), 0);
            }
            assert!(pool[2 * 1024..3 * 1024].iter().all(|&b| b == 0xA5));
        }
        AUDIO_ZERO_PREFETCH.store(true, Ordering::Relaxed);
    }
}
