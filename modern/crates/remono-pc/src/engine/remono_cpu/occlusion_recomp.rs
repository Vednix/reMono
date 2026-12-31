//! Clean-room AVX2+FMA / AVX-512 native Rust recompilation of the four hottest
//! `CPreScanGraph` CPU software occlusion rasterizer & triangle binner functions
//! (`LARP_OCCLUSION_RECOMP`, default ON; `=0` disables):
//!
//! - `OCC_TransformAndBinMesh` (`+0x4de9760`): 4-wide batched vertex transform
//!   (exact 2-step Newton-Raphson `vrcpps`) + inlined triangle setup & binning.
//! - `OCC_SetupAndBinTriangle` (`+0x4de98b0`): screen-space triangle setup,
//!   inlined subpixel coverage test, and 4x3 tile binning.
//! - `OCC_RasterizeSmallTriangles` (`+0x52836e0`): 4x4 quad depth rasterizer.
//! - `OCC_RasterizeLargeTriangles` (`+0x5283bf0`): 4x4 sub-tile (8x6 quad)
//!   depth rasterizer with `u16::trailing_zeros` sub-tile iteration and zero
//!   stack spills.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const RETAIL_1021: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const SWITCH: &str = "LARP_REMONO_OCCLUSION_RECOMP";
const LEGACY_SWITCH: &str = "LARP_OCCLUSION_RECOMP";

const RVA_TRANSFORM_AND_BIN_MESH: usize = 0x04de_9760;
const RVA_SETUP_AND_BIN_TRIANGLE: usize = 0x04de_98b0;
const RVA_RASTERIZE_SMALL: usize = 0x0528_36e0;
const RVA_RASTERIZE_LARGE: usize = 0x0528_3bf0;
const RVA_CLIP_AND_BIN_MESH: usize = 0x04de_a190;

static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);

const PROLOGUE_TRANSFORM_AND_BIN_MESH: [u8; 24] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
    0xb8, 0x78, 0x10, 0x00, 0x00, 0xe8, 0xca, 0xd9, 0x85, 0x00, 0x48, 0x29,
];
const PROLOGUE_SETUP_AND_BIN_TRIANGLE: [u8; 24] = [
    0x56, 0x57, 0x48, 0x81, 0xec, 0x38, 0x01, 0x00, 0x00, 0xc5, 0x78, 0x29,
    0xbc, 0x24, 0x20, 0x01, 0x00, 0x00, 0xc5, 0x78, 0x29, 0xb4, 0x24, 0x10,
];
const PROLOGUE_RASTERIZE_SMALL: [u8; 24] = [
    0x56, 0x48, 0x81, 0xec, 0xd0, 0x01, 0x00, 0x00, 0xc5, 0x78, 0x29, 0xbc,
    0x24, 0xc0, 0x01, 0x00, 0x00, 0xc5, 0x78, 0x29, 0xb4, 0x24, 0xb0, 0x01,
];
const PROLOGUE_RASTERIZE_LARGE: [u8; 24] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
    0x48, 0x81, 0xec, 0x18, 0x07, 0x00, 0x00, 0xc5, 0x78, 0x29, 0xbc, 0x24,
];

type ClipAndBinMeshFn = unsafe extern "win64" fn(
    *mut u8,
    *const [f32; 4],
    *const u8,
    i32,
    i32,
    *mut u8,
    i32,
) -> i32;

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct AlignedVec4([f32; 4]);

const GRAPH_COUNTS_LARGE_OFF: usize = 0x00;
const GRAPH_COUNTS_SMALL_OFF: usize = 0x30;
const GRAPH_MATRIX_OFF: usize = 0x60;
const GRAPH_Z_THRESH_OFF: usize = 0xf0;
const GRAPH_FLAGS_OFF: usize = 0xf4;
const GRAPH_TRI_COUNT_OFF: usize = 0xf8;
const GRAPH_TILE_LISTS_OFF: usize = 0xfc;
const GRAPH_TILE_STRIDE: usize = 0xe00;
const GRAPH_TRI_BUFFER_OFF: usize = 0xa900;
const MAX_BATCH_TRIS: i32 = 0x700;

fn enabled() -> bool {
    !std::env::var(SWITCH)
        .ok()
        .or_else(|| std::env::var(LEGACY_SWITCH).ok())
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn rcp_nr2_ps(x: __m128, one: __m128) -> __m128 {
    let r0 = _mm_rcp_ps(x);
    let e0 = _mm_fmsub_ps(r0, x, one);
    let r1 = _mm_fnmadd_ps(e0, r0, r0);
    let e1 = _mm_fmsub_ps(x, r1, one);
    _mm_fnmadd_ps(e1, r1, r1)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn transform_vertices_avx2(
    mat_ptr: *const u8,
    verts_in: *const [f32; 4],
    verts_out: *mut AlignedVec4,
    vert_count: i32,
) {
    if vert_count <= 0 {
        return;
    }
    let count = vert_count as usize;
    let r0 = unsafe { _mm_loadu_ps(mat_ptr.cast()) };
    let r1 = unsafe { _mm_loadu_ps(mat_ptr.add(0x10).cast()) };
    let r2 = unsafe { _mm_loadu_ps(mat_ptr.add(0x20).cast()) };
    let r3 = unsafe { _mm_loadu_ps(mat_ptr.add(0x30).cast()) };
    let z_scale = unsafe { _mm_broadcast_ss(&*(mat_ptr.add(0x6c) as *const f32)) };
    let one = _mm_set1_ps(1.0);

    let mut i = 0usize;
    while i + 4 <= count {
        let p0 = unsafe {
            let vp = verts_in.add(i) as *const f32;
            _mm_fmadd_ps(
                _mm_broadcast_ss(&*vp.add(2)),
                r2,
                _mm_fmadd_ps(_mm_broadcast_ss(&*vp.add(1)), r1, _mm_fmadd_ps(_mm_broadcast_ss(&*vp), r0, r3)),
            )
        };
        let p1 = unsafe {
            let vp = verts_in.add(i + 1) as *const f32;
            _mm_fmadd_ps(
                _mm_broadcast_ss(&*vp.add(2)),
                r2,
                _mm_fmadd_ps(_mm_broadcast_ss(&*vp.add(1)), r1, _mm_fmadd_ps(_mm_broadcast_ss(&*vp), r0, r3)),
            )
        };
        let p2 = unsafe {
            let vp = verts_in.add(i + 2) as *const f32;
            _mm_fmadd_ps(
                _mm_broadcast_ss(&*vp.add(2)),
                r2,
                _mm_fmadd_ps(_mm_broadcast_ss(&*vp.add(1)), r1, _mm_fmadd_ps(_mm_broadcast_ss(&*vp), r0, r3)),
            )
        };
        let p3 = unsafe {
            let vp = verts_in.add(i + 3) as *const f32;
            _mm_fmadd_ps(
                _mm_broadcast_ss(&*vp.add(2)),
                r2,
                _mm_fmadd_ps(_mm_broadcast_ss(&*vp.add(1)), r1, _mm_fmadd_ps(_mm_broadcast_ss(&*vp), r0, r3)),
            )
        };

        let ws = _mm_movehl_ps(_mm_unpackhi_ps(p2, p3), _mm_unpackhi_ps(p0, p1));
        let inv_ws = unsafe { rcp_nr2_ps(ws, one) };

        let o0 = _mm_blend_ps::<0x04>(_mm_mul_ps(_mm_shuffle_ps::<0x00>(inv_ws, inv_ws), p0), _mm_mul_ps(p0, z_scale));
        let o1 = _mm_blend_ps::<0x04>(_mm_mul_ps(_mm_shuffle_ps::<0x55>(inv_ws, inv_ws), p1), _mm_mul_ps(p1, z_scale));
        let o2 = _mm_blend_ps::<0x04>(_mm_mul_ps(_mm_shuffle_ps::<0xaa>(inv_ws, inv_ws), p2), _mm_mul_ps(p2, z_scale));
        let o3 = _mm_blend_ps::<0x04>(_mm_mul_ps(_mm_shuffle_ps::<0xff>(inv_ws, inv_ws), p3), _mm_mul_ps(p3, z_scale));

        unsafe {
            _mm_store_ps(verts_out.add(i).cast(), o0);
            _mm_store_ps(verts_out.add(i + 1).cast(), o1);
            _mm_store_ps(verts_out.add(i + 2).cast(), o2);
            _mm_store_ps(verts_out.add(i + 3).cast(), o3);
        }
        i += 4;
    }

    while i < count {
        unsafe {
            let vp = verts_in.add(i) as *const f32;
            let p = _mm_fmadd_ps(
                _mm_broadcast_ss(&*vp.add(2)),
                r2,
                _mm_fmadd_ps(_mm_broadcast_ss(&*vp.add(1)), r1, _mm_fmadd_ps(_mm_broadcast_ss(&*vp), r0, r3)),
            );
            let inv_w = rcp_nr2_ps(_mm_shuffle_ps::<0xff>(p, p), one);
            let out = _mm_blend_ps::<0x04>(_mm_mul_ps(inv_w, p), _mm_mul_ps(p, z_scale));
            _mm_store_ps(verts_out.add(i).cast(), out);
        }
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn has_pixel_coverage_avx2(c: __m128, a: __m128, b: __m128, bbox: __m128) -> bool {
    let two = _mm_set1_ps(2.0);
    let diff = _mm_sub_ps(_mm_shuffle_ps::<0xfe>(bbox, bbox), bbox);
    if (!_mm_movemask_ps(_mm_cmp_ps::<_CMP_LE_OS>(diff, two)) & 3) != 0 {
        return true;
    }
    let sub_y = _mm_set_ps(0.5, 0.5, 0.0, 0.0);
    let sub_x = _mm_set_ps(0.5, 0.0, 0.5, 0.0);
    let sign = _mm_set1_ps(-0.0);
    let sign256 = _mm256_set1_ps(-0.0);

    let off0_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x00>(b, b), _mm_mul_ps(_mm_shuffle_ps::<0x00>(a, a), sub_y));
    let off1_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x55>(b, b), _mm_mul_ps(_mm_shuffle_ps::<0x55>(a, a), sub_y));
    let off2_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0xaa>(b, b), _mm_mul_ps(_mm_shuffle_ps::<0xaa>(a, a), sub_y));

    let mut off0 = _mm256_set_m128(off0_128, off0_128);
    let mut off1 = _mm256_set_m128(off1_128, off1_128);
    let mut off2 = _mm256_set_m128(off2_128, off2_128);

    let neg_b_128 = _mm_xor_ps(b, sign);
    let neg_b = _mm256_set_m128(neg_b_128, neg_b_128);
    let base_128 = _mm_fnmadd_ps(
        b,
        _mm_shuffle_ps::<0x00>(bbox, bbox),
        _mm_fmadd_ps(_mm_shuffle_ps::<0xaa>(bbox, bbox), a, c),
    );
    let base = _mm256_set_m128(base_128, base_128);
    let q01 = _mm256_fmadd_ps(neg_b, _mm256_set_ps(1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0), base);

    let e0 = _mm256_shuffle_ps::<0x00>(q01, q01);
    let e1 = _mm256_shuffle_ps::<0x55>(q01, q01);
    let e2 = _mm256_shuffle_ps::<0xaa>(q01, q01);

    let m0 = _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_xor_ps(off0, sign256), e0);
    let m1 = _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_xor_ps(off1, sign256), e1);
    let m2 = _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_xor_ps(off2, sign256), e2);
    if _mm256_testz_ps(_mm256_and_ps(m1, m2), m0) == 0 {
        return true;
    }

    let neg_a = _mm_xor_ps(a, sign);
    let da0 = _mm256_broadcastss_ps(neg_a);
    let da1 = _mm256_broadcastss_ps(_mm_shuffle_ps::<0x55>(neg_a, neg_a));
    let da2 = _mm256_broadcastss_ps(_mm_shuffle_ps::<0xaa>(neg_a, neg_a));

    off0 = _mm256_sub_ps(da0, off0);
    off1 = _mm256_sub_ps(da1, off1);
    off2 = _mm256_sub_ps(da2, off2);
    for row in 1..4u32 {
        let m0 = _mm256_cmp_ps::<_CMP_LT_OS>(off0, e0);
        let m1 = _mm256_cmp_ps::<_CMP_LT_OS>(off1, e1);
        let m2 = _mm256_cmp_ps::<_CMP_LT_OS>(off2, e2);
        if _mm256_testz_ps(_mm256_and_ps(m1, m2), m0) == 0 {
            return true;
        }
        if row < 3 {
            off0 = _mm256_add_ps(off0, da0);
            off1 = _mm256_add_ps(off1, da1);
            off2 = _mm256_add_ps(off2, da2);
        }
    }
    false
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[inline]
unsafe fn pack_two_rows_512(a: __m128, b: __m128) -> __m512 {
    let z = _mm512_broadcast_f32x4(a);
    let z = _mm512_insertf32x4::<2>(z, b);
    _mm512_insertf32x4::<3>(z, b)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[inline]
unsafe fn has_pixel_coverage_avx512(c: __m128, a: __m128, b: __m128, bbox: __m128) -> bool {
    let two = _mm_set1_ps(2.0);
    let diff = _mm_sub_ps(_mm_shuffle_ps::<0xfe>(bbox, bbox), bbox);
    if (!_mm_movemask_ps(_mm_cmp_ps::<_CMP_LE_OS>(diff, two)) & 3) != 0 {
        return true;
    }
    let sub_y = _mm_set_ps(0.5, 0.5, 0.0, 0.0);
    let sub_x = _mm_set_ps(0.5, 0.0, 0.5, 0.0);
    let sign = _mm_set1_ps(-0.0);

    let off0 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x00>(b, b), _mm_mul_ps(_mm_shuffle_ps::<0x00>(a, a), sub_y));
    let off1 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x55>(b, b), _mm_mul_ps(_mm_shuffle_ps::<0x55>(a, a), sub_y));
    let off2 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0xaa>(b, b), _mm_mul_ps(_mm_shuffle_ps::<0xaa>(a, a), sub_y));

    let neg_b = _mm_xor_ps(b, sign);
    let base = _mm_fnmadd_ps(
        b,
        _mm_shuffle_ps::<0x00>(bbox, bbox),
        _mm_fmadd_ps(_mm_shuffle_ps::<0xaa>(bbox, bbox), a, c),
    );
    let z_q = _mm512_fmadd_ps(
        _mm512_broadcast_f32x4(neg_b),
        _mm512_set_ps(1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0),
        _mm512_broadcast_f32x4(base),
    );
    let e0 = _mm512_permute_ps::<0x00>(z_q);
    let e1 = _mm512_permute_ps::<0x55>(z_q);
    let e2 = _mm512_permute_ps::<0xaa>(z_q);

    let neg_a = _mm_xor_ps(a, sign);
    let da0 = _mm_shuffle_ps::<0x00>(neg_a, neg_a);
    let da1 = _mm_shuffle_ps::<0x55>(neg_a, neg_a);
    let da2 = _mm_shuffle_ps::<0xaa>(neg_a, neg_a);

    let r0_0 = _mm_xor_ps(off0, sign);
    let r0_1 = _mm_xor_ps(off1, sign);
    let r0_2 = _mm_xor_ps(off2, sign);
    let r1_0 = _mm_sub_ps(da0, off0);
    let r1_1 = _mm_sub_ps(da1, off1);
    let r1_2 = _mm_sub_ps(da2, off2);

    let k01 = _mm512_cmp_ps_mask::<_CMP_LT_OS>(unsafe { pack_two_rows_512(r0_0, r1_0) }, e0);
    let k01 = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k01, unsafe { pack_two_rows_512(r0_1, r1_1) }, e1);
    let k01 = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k01, unsafe { pack_two_rows_512(r0_2, r1_2) }, e2);
    if k01 != 0 {
        return true;
    }

    let r2_0 = _mm_add_ps(r1_0, da0);
    let r2_1 = _mm_add_ps(r1_1, da1);
    let r2_2 = _mm_add_ps(r1_2, da2);
    let r3_0 = _mm_add_ps(r2_0, da0);
    let r3_1 = _mm_add_ps(r2_1, da1);
    let r3_2 = _mm_add_ps(r2_2, da2);

    let k23 = _mm512_cmp_ps_mask::<_CMP_LT_OS>(unsafe { pack_two_rows_512(r2_0, r3_0) }, e0);
    let k23 = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k23, unsafe { pack_two_rows_512(r2_1, r3_1) }, e1);
    let k23 = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k23, unsafe { pack_two_rows_512(r2_2, r3_2) }, e2);
    k23 != 0
}

#[cfg(target_arch = "x86_64")]
macro_rules! setup_and_bin_triangle_avx2 {
    ($graph:expr, $v0:expr, $v1:expr, $v2:expr, $tri_out_base:expr, $local_tri_idx:expr, $base_tri_idx:expr) => {{
        let graph: *mut u8 = $graph;
        let v0: __m128 = $v0;
        let v1: __m128 = $v1;
        let v2: __m128 = $v2;
        let tri_out_base: *mut u8 = $tri_out_base;
        let local_tri_idx: i32 = $local_tri_idx;
        let base_tri_idx: i32 = $base_tri_idx;
        'bin: {
            let zero = _mm_setzero_ps();
            let t0 = _mm_unpacklo_ps(v0, v2);
            let t1 = _mm_unpacklo_ps(v1, zero);
            let xs = _mm_unpacklo_ps(t0, t1);
            let ys = _mm_unpackhi_ps(t0, t1);

            let dx = _mm_sub_ps(xs, _mm_shuffle_ps::<0xc9>(xs, xs));
            let dy = _mm_sub_ps(ys, _mm_shuffle_ps::<0xc9>(ys, ys));

            let dy0 = _mm_shuffle_ps::<0x00>(dy, dy);
            let dx2 = _mm_shuffle_ps::<0xaa>(dx, dx);
            let dy2 = _mm_shuffle_ps::<0xaa>(dy, dy);
            let dx0 = _mm_shuffle_ps::<0x00>(dx, dx);
            let area = _mm_fmsub_ps(dx0, dy2, _mm_mul_ps(dy0, dx2));
            let area_nle = _mm_cmp_ps::<_CMP_NLE_US>(area, zero);
            if _mm_testz_ps(area_nle, area_nle) != 0 {
                break 'bin 0u64;
            }

            let flags = unsafe { (graph.add(GRAPH_FLAGS_OFF) as *const u32).read() };
            let vmin = _mm_min_ps(_mm_min_ps(v0, v1), v2);
            let floor_min = _mm_round_ps::<0x01>(vmin);
            let vmax = _mm_max_ps(_mm_max_ps(v0, v1), v2);
            let extent = _mm_sub_ps(vmax, floor_min);
            let size = _mm_cvtss_f32(_mm_max_ss(extent, _mm_movehdup_ps(extent)));

            let is_small = 4.0_f32 >= size;
            let is_tiny = 2.0_f32 >= size;
            if is_tiny {
                if flags & 1 != 0 {
                    let z_thresh = unsafe { (graph.add(GRAPH_Z_THRESH_OFF) as *const f32).read() };
                    let z0 = _mm_cvtss_f32(_mm_castpd_ps(_mm_shuffle_pd::<1>(_mm_castps_pd(v0), _mm_castps_pd(v0))));
                    let z1 = _mm_cvtss_f32(_mm_castpd_ps(_mm_shuffle_pd::<1>(_mm_castps_pd(v1), _mm_castps_pd(v1))));
                    let z2 = _mm_cvtss_f32(_mm_castpd_ps(_mm_shuffle_pd::<1>(_mm_castps_pd(v2), _mm_castps_pd(v2))));
                    if z0 > z_thresh && z1 > z_thresh && z2 > z_thresh {
                        break 'bin 0u64;
                    }
                }
                if flags & 2 != 0 {
                    let half = _mm_set1_ps(0.5);
                    let r0 = _mm_round_ps::<0x03>(_mm_add_ps(half, v0));
                    let r1 = _mm_round_ps::<0x03>(_mm_add_ps(v1, half));
                    if (!_mm_movemask_ps(_mm_cmp_ps::<_CMP_EQ_OQ>(r0, r1)) & 3) == 0 {
                        let r2 = _mm_round_ps::<0x03>(_mm_add_ps(half, v2));
                        if (!_mm_movemask_ps(_mm_cmp_ps::<_CMP_EQ_OQ>(r2, r1)) & 3) == 0 {
                            break 'bin 0u64;
                        }
                    }
                }
            }

            let one = _mm_set1_ps(1.0);
            let sign = _mm_set1_ps(-0.0);
            let zs = _mm_unpacklo_ps(_mm_unpackhi_ps(v0, v2), _mm_unpackhi_ps(v1, zero));
            let inv_z = unsafe { rcp_nr2_ps(zs, one) };

            let dz = _mm_sub_ps(inv_z, _mm_shuffle_ps::<0xc9>(inv_z, inv_z));
            let dz0 = _mm_shuffle_ps::<0x00>(dz, dz);
            let dz2 = _mm_shuffle_ps::<0xaa>(dz, dz);

            let num_x = _mm_fmsub_ps(dy0, dz2, _mm_mul_ps(dy2, dz0));
            let num_y = _mm_fmsub_ps(dx2, dz0, _mm_mul_ps(dz2, dx0));

            let inv_area = unsafe { rcp_nr2_ps(area, one) };
            let dz_dx = _mm_mul_ps(inv_area, num_x);
            let dz_dy = _mm_mul_ps(inv_area, num_y);

            let z_base = _mm_fmadd_ps(
                dz_dy,
                _mm_shuffle_ps::<0x55>(v0, v0),
                _mm_fmadd_ps(dz_dx, _mm_shuffle_ps::<0x00>(v0, v0), _mm_shuffle_ps::<0x00>(inv_z, inv_z)),
            );
            let edge_c = _mm_fnmadd_ps(ys, dx, _mm_mul_ps(dy, xs));

            let tri_c = _mm_insert_ps::<0x30>(edge_c, z_base);
            let tri_a = _mm_blend_ps::<0x08>(dx, _mm_xor_ps(sign, _mm_shuffle_ps::<0x00>(dz_dy, dz_dy)));
            let tri_b = _mm_insert_ps::<0x30>(dy, dz_dx);
            let tri_bbox = _mm_unpacklo_ps(floor_min, vmax);

            if is_tiny && (flags & 4 != 0) && !unsafe { has_pixel_coverage_avx2(tri_c, tri_a, tri_b, tri_bbox) } {
                break 'bin 0u64;
            }

            let area_ok = _mm_cmp_ps::<_CMP_LT_OS>(_mm_xor_ps(area, sign), area);
            let step_raw = _mm_castsi128_ps(_mm_set1_epi32(if is_small { -1 } else { 1 }));
            let step_vec = _mm_and_ps(area_ok, step_raw);

            let c32 = _mm_set1_ps(32.0);
            let c24 = _mm_set1_ps(24.0);
            let corner_x = _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(tri_b, zero), c32);
            let corner_y = _mm_and_ps(_mm_cmp_ps::<_CMP_NLT_US>(tri_a, zero), c24);
            let step_y24 = _mm_mul_ps(tri_a, c24);
            let base_e = _mm_fmsub_ps(tri_b, corner_x, _mm_mul_ps(tri_a, corner_y));

            let col_x_lo = _mm_set_ps(96.0, 64.0, 32.0, 0.0);
            let col_x_hi = _mm_set_ps(128.0, 96.0, 64.0, 32.0);

            let rhs_e0 = _mm_fnmadd_ps(col_x_lo, _mm_shuffle_ps::<0x00>(tri_b, tri_b), _mm_shuffle_ps::<0x00>(tri_c, tri_c));
            let rhs_e1 = _mm_fnmadd_ps(col_x_lo, _mm_shuffle_ps::<0x55>(tri_b, tri_b), _mm_shuffle_ps::<0x55>(tri_c, tri_c));
            let rhs_e2 = _mm_fnmadd_ps(col_x_lo, _mm_shuffle_ps::<0xaa>(tri_b, tri_b), _mm_shuffle_ps::<0xaa>(tri_c, tri_c));

            let col_ok = _mm_and_ps(
                _mm_cmp_ps::<_CMP_LT_OS>(col_x_lo, _mm_shuffle_ps::<0x00>(vmax, vmax)),
                _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x00>(floor_min, floor_min), col_x_hi),
            );
            let min_y_s = _mm_movehdup_ps(floor_min);
            let max_y_s = _mm_movehdup_ps(vmax);

            let r0_s = _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(min_y_s, _mm_set_ss(24.0)), _mm_cmp_ps::<_CMP_LT_OS>(zero, max_y_s));
            let r0_ok = _mm_shuffle_ps::<0x00>(r0_s, r0_s);
            let mask_r0 = _mm_and_ps(
                _mm_and_ps(
                    _mm_and_ps(
                        _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x00>(base_e, base_e), rhs_e0),
                        _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x55>(base_e, base_e), rhs_e1),
                    ),
                    _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0xaa>(base_e, base_e), rhs_e2), col_ok),
                ),
                _mm_and_ps(r0_ok, step_vec),
            );

            let lhs1 = _mm_sub_ps(base_e, step_y24);
            let r1_s = _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(min_y_s, _mm_set_ss(48.0)), _mm_cmp_ps::<_CMP_LT_OS>(_mm_set_ss(24.0), max_y_s));
            let r1_ok = _mm_shuffle_ps::<0x00>(r1_s, r1_s);
            let mask_r1 = _mm_and_ps(
                _mm_and_ps(
                    _mm_and_ps(
                        _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x00>(lhs1, lhs1), rhs_e0),
                        _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x55>(lhs1, lhs1), rhs_e1),
                    ),
                    _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0xaa>(lhs1, lhs1), rhs_e2), col_ok),
                ),
                _mm_and_ps(r1_ok, step_vec),
            );

            let lhs2 = _mm_sub_ps(lhs1, step_y24);
            let r2_s = _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(min_y_s, _mm_set_ss(72.0)), _mm_cmp_ps::<_CMP_LT_OS>(_mm_set_ss(48.0), max_y_s));
            let r2_ok = _mm_shuffle_ps::<0x00>(r2_s, r2_s);
            let mask_r2 = _mm_and_ps(
                _mm_and_ps(
                    _mm_and_ps(
                        _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x00>(lhs2, lhs2), rhs_e0),
                        _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x55>(lhs2, lhs2), rhs_e1),
                    ),
                    _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0xaa>(lhs2, lhs2), rhs_e2), col_ok),
                ),
                _mm_and_ps(r2_ok, step_vec),
            );

            let any = _mm_or_ps(mask_r2, _mm_or_ps(mask_r1, mask_r0));
            if _mm_testz_si128(_mm_castps_si128(any), _mm_castps_si128(any)) != 0 {
                break 'bin 0u64;
            }

            let dst = unsafe { tri_out_base.offset((local_tri_idx as isize) << 6) };
            unsafe {
                _mm_storeu_ps(dst.cast(), tri_c);
                _mm_storeu_ps(dst.add(0x10).cast(), tri_a);
                _mm_storeu_ps(dst.add(0x20).cast(), tri_b);
                _mm_storeu_ps(dst.add(0x30).cast(), tri_bbox);
            }

            let tri_id = local_tri_idx.wrapping_add(base_tri_idx) as u16;
            let counts_off = if is_small { GRAPH_COUNTS_SMALL_OFF } else { GRAPH_COUNTS_LARGE_OFF };
            let counts_ptr = unsafe { graph.add(counts_off) as *mut i32 };
            for t in 0..12usize {
                unsafe {
                    let slot = counts_ptr.add(t).read() as isize;
                    let list_base = graph.add(GRAPH_TILE_LISTS_OFF + t * GRAPH_TILE_STRIDE) as *mut u16;
                    list_base.offset(slot).write(tri_id);
                }
            }
            unsafe {
                let c0 = _mm_loadu_si128(counts_ptr.cast());
                let c1 = _mm_loadu_si128(counts_ptr.add(4).cast());
                let c2 = _mm_loadu_si128(counts_ptr.add(8).cast());
                _mm_storeu_si128(counts_ptr.cast(), _mm_add_epi32(_mm_castps_si128(mask_r0), c0));
                _mm_storeu_si128(counts_ptr.add(4).cast(), _mm_add_epi32(_mm_castps_si128(mask_r1), c1));
                _mm_storeu_si128(counts_ptr.add(8).cast(), _mm_add_epi32(_mm_castps_si128(mask_r2), c2));
            }
            1u64
        }
    }};
}

#[cfg(target_arch = "x86_64")]
macro_rules! setup_and_bin_triangle_avx512 {
    ($graph:expr, $v0:expr, $v1:expr, $v2:expr, $tri_out_base:expr, $local_tri_idx:expr, $base_tri_idx:expr) => {{
        let graph: *mut u8 = $graph;
        let v0: __m128 = $v0;
        let v1: __m128 = $v1;
        let v2: __m128 = $v2;
        let tri_out_base: *mut u8 = $tri_out_base;
        let local_tri_idx: i32 = $local_tri_idx;
        let base_tri_idx: i32 = $base_tri_idx;
        'bin: {
            let zero = _mm_setzero_ps();
            let t0 = _mm_unpacklo_ps(v0, v2);
            let t1 = _mm_unpacklo_ps(v1, zero);
            let xs = _mm_unpacklo_ps(t0, t1);
            let ys = _mm_unpackhi_ps(t0, t1);

            let dx = _mm_sub_ps(xs, _mm_shuffle_ps::<0xc9>(xs, xs));
            let dy = _mm_sub_ps(ys, _mm_shuffle_ps::<0xc9>(ys, ys));

            let dy0 = _mm_shuffle_ps::<0x00>(dy, dy);
            let dx2 = _mm_shuffle_ps::<0xaa>(dx, dx);
            let dy2 = _mm_shuffle_ps::<0xaa>(dy, dy);
            let dx0 = _mm_shuffle_ps::<0x00>(dx, dx);
            let area = _mm_fmsub_ps(dx0, dy2, _mm_mul_ps(dy0, dx2));
            let area_nle = _mm_cmp_ps::<_CMP_NLE_US>(area, zero);
            if _mm_testz_ps(area_nle, area_nle) != 0 {
                break 'bin 0u64;
            }

            let flags = unsafe { (graph.add(GRAPH_FLAGS_OFF) as *const u32).read() };
            let vmin = _mm_min_ps(_mm_min_ps(v0, v1), v2);
            let floor_min = _mm_round_ps::<0x01>(vmin);
            let vmax = _mm_max_ps(_mm_max_ps(v0, v1), v2);
            let extent = _mm_sub_ps(vmax, floor_min);
            let size = _mm_cvtss_f32(_mm_max_ss(extent, _mm_movehdup_ps(extent)));

            let is_small = 4.0_f32 >= size;
            let is_tiny = 2.0_f32 >= size;
            if is_tiny {
                if flags & 1 != 0 {
                    let z_thresh = unsafe { (graph.add(GRAPH_Z_THRESH_OFF) as *const f32).read() };
                    let z0 = _mm_cvtss_f32(_mm_castpd_ps(_mm_shuffle_pd::<1>(_mm_castps_pd(v0), _mm_castps_pd(v0))));
                    let z1 = _mm_cvtss_f32(_mm_castpd_ps(_mm_shuffle_pd::<1>(_mm_castps_pd(v1), _mm_castps_pd(v1))));
                    let z2 = _mm_cvtss_f32(_mm_castpd_ps(_mm_shuffle_pd::<1>(_mm_castps_pd(v2), _mm_castps_pd(v2))));
                    if z0 > z_thresh && z1 > z_thresh && z2 > z_thresh {
                        break 'bin 0u64;
                    }
                }
                if flags & 2 != 0 {
                    let half = _mm_set1_ps(0.5);
                    let r0 = _mm_round_ps::<0x03>(_mm_add_ps(half, v0));
                    let r1 = _mm_round_ps::<0x03>(_mm_add_ps(v1, half));
                    if (!_mm_movemask_ps(_mm_cmp_ps::<_CMP_EQ_OQ>(r0, r1)) & 3) == 0 {
                        let r2 = _mm_round_ps::<0x03>(_mm_add_ps(half, v2));
                        if (!_mm_movemask_ps(_mm_cmp_ps::<_CMP_EQ_OQ>(r2, r1)) & 3) == 0 {
                            break 'bin 0u64;
                        }
                    }
                }
            }

            let one = _mm_set1_ps(1.0);
            let sign = _mm_set1_ps(-0.0);
            let zs = _mm_unpacklo_ps(_mm_unpackhi_ps(v0, v2), _mm_unpackhi_ps(v1, zero));
            let inv_z = unsafe { rcp_nr2_ps(zs, one) };

            let dz = _mm_sub_ps(inv_z, _mm_shuffle_ps::<0xc9>(inv_z, inv_z));
            let dz0 = _mm_shuffle_ps::<0x00>(dz, dz);
            let dz2 = _mm_shuffle_ps::<0xaa>(dz, dz);

            let num_x = _mm_fmsub_ps(dy0, dz2, _mm_mul_ps(dy2, dz0));
            let num_y = _mm_fmsub_ps(dx2, dz0, _mm_mul_ps(dz2, dx0));

            let inv_area = unsafe { rcp_nr2_ps(area, one) };
            let dz_dx = _mm_mul_ps(inv_area, num_x);
            let dz_dy = _mm_mul_ps(inv_area, num_y);

            let z_base = _mm_fmadd_ps(
                dz_dy,
                _mm_shuffle_ps::<0x55>(v0, v0),
                _mm_fmadd_ps(dz_dx, _mm_shuffle_ps::<0x00>(v0, v0), _mm_shuffle_ps::<0x00>(inv_z, inv_z)),
            );
            let edge_c = _mm_fnmadd_ps(ys, dx, _mm_mul_ps(dy, xs));

            let tri_c = _mm_insert_ps::<0x30>(edge_c, z_base);
            let tri_a = _mm_blend_ps::<0x08>(dx, _mm_xor_ps(sign, _mm_shuffle_ps::<0x00>(dz_dy, dz_dy)));
            let tri_b = _mm_insert_ps::<0x30>(dy, dz_dx);
            let tri_bbox = _mm_unpacklo_ps(floor_min, vmax);

            if is_tiny && (flags & 4 != 0) && !unsafe { has_pixel_coverage_avx512(tri_c, tri_a, tri_b, tri_bbox) } {
                break 'bin 0u64;
            }

            let area_f = _mm_cvtss_f32(area);
            if !(-area_f < area_f) {
                break 'bin 0u64;
            }

            let c32 = _mm_set1_ps(32.0);
            let c24 = _mm_set1_ps(24.0);
            let corner_x = _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(tri_b, zero), c32);
            let corner_y = _mm_and_ps(_mm_cmp_ps::<_CMP_NLT_US>(tri_a, zero), c24);
            let step_y24 = _mm_mul_ps(tri_a, c24);
            let lhs0 = _mm_fmsub_ps(tri_b, corner_x, _mm_mul_ps(tri_a, corner_y));
            let lhs1 = _mm_sub_ps(lhs0, step_y24);
            let lhs2 = _mm_sub_ps(lhs1, step_y24);

            let col_x_lo = _mm_set_ps(96.0, 64.0, 32.0, 0.0);
            let col_x_hi = _mm_set_ps(128.0, 96.0, 64.0, 32.0);

            let rhs_e0_128 = _mm_fnmadd_ps(col_x_lo, _mm_shuffle_ps::<0x00>(tri_b, tri_b), _mm_shuffle_ps::<0x00>(tri_c, tri_c));
            let rhs_e1_128 = _mm_fnmadd_ps(col_x_lo, _mm_shuffle_ps::<0x55>(tri_b, tri_b), _mm_shuffle_ps::<0x55>(tri_c, tri_c));
            let rhs_e2_128 = _mm_fnmadd_ps(col_x_lo, _mm_shuffle_ps::<0xaa>(tri_b, tri_b), _mm_shuffle_ps::<0xaa>(tri_c, tri_c));

            let col_ok4 = (_mm_movemask_ps(_mm_and_ps(
                _mm_cmp_ps::<_CMP_LT_OS>(col_x_lo, _mm_shuffle_ps::<0x00>(vmax, vmax)),
                _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x00>(floor_min, floor_min), col_x_hi),
            )) & 0x0f) as u16;
            let col_mask12 = col_ok4 | (col_ok4 << 4) | (col_ok4 << 8);

            let min_y_4 = _mm_shuffle_ps::<0x55>(floor_min, floor_min);
            let max_y_4 = _mm_shuffle_ps::<0x55>(vmax, vmax);
            let row_ok3 = _mm_movemask_ps(_mm_and_ps(
                _mm_cmp_ps::<_CMP_LT_OS>(min_y_4, _mm_set_ps(0.0, 72.0, 48.0, 24.0)),
                _mm_cmp_ps::<_CMP_LT_OS>(_mm_set_ps(0.0, 48.0, 24.0, 0.0), max_y_4),
            )) & 0x07;
            let row_mask12 = (if row_ok3 & 1 != 0 { 0x000f_u16 } else { 0 })
                | (if row_ok3 & 2 != 0 { 0x00f0_u16 } else { 0 })
                | (if row_ok3 & 4 != 0 { 0x0f00_u16 } else { 0 });

            let bbox_mask12 = col_mask12 & row_mask12;
            if bbox_mask12 == 0 {
                break 'bin 0u64;
            }

            let mut z_lhs = _mm512_broadcast_f32x4(lhs0);
            z_lhs = _mm512_insertf32x4::<1>(z_lhs, lhs1);
            z_lhs = _mm512_insertf32x4::<2>(z_lhs, lhs2);

            let k_tiles = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(
                bbox_mask12,
                _mm512_permute_ps::<0x00>(z_lhs),
                _mm512_broadcast_f32x4(rhs_e0_128),
            );
            let k_tiles = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(
                k_tiles,
                _mm512_permute_ps::<0x55>(z_lhs),
                _mm512_broadcast_f32x4(rhs_e1_128),
            );
            let k_tiles = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(
                k_tiles,
                _mm512_permute_ps::<0xaa>(z_lhs),
                _mm512_broadcast_f32x4(rhs_e2_128),
            );
            if k_tiles == 0 {
                break 'bin 0u64;
            }

            let dst = unsafe { tri_out_base.offset((local_tri_idx as isize) << 6) };
            unsafe {
                _mm_storeu_ps(dst.cast(), tri_c);
                _mm_storeu_ps(dst.add(0x10).cast(), tri_a);
                _mm_storeu_ps(dst.add(0x20).cast(), tri_b);
                _mm_storeu_ps(dst.add(0x30).cast(), tri_bbox);
            }

            let tri_id = local_tri_idx.wrapping_add(base_tri_idx) as u16;
            let counts_off = if is_small { GRAPH_COUNTS_SMALL_OFF } else { GRAPH_COUNTS_LARGE_OFF };
            let counts_ptr = unsafe { graph.add(counts_off) as *mut i32 };
            for t in 0..12usize {
                unsafe {
                    let slot = counts_ptr.add(t).read() as isize;
                    let list_base = graph.add(GRAPH_TILE_LISTS_OFF + t * GRAPH_TILE_STRIDE) as *mut u16;
                    list_base.offset(slot).write(tri_id);
                }
            }
            let step = _mm512_set1_epi32(if is_small { -1 } else { 1 });
            unsafe {
                let cur = _mm512_maskz_loadu_epi32(0x0fff, counts_ptr.cast());
                let updated = _mm512_mask_add_epi32(cur, k_tiles, cur, step);
                _mm512_mask_storeu_epi32(counts_ptr.cast(), 0x0fff, updated);
            }
            1u64
        }
    }};
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn occ_transform_and_bin_mesh_avx2(
    graph: *mut u8,
    verts_in: *const [f32; 4],
    indices: *const u8,
    index_count: i32,
    vert_count: i32,
    clip_flag: u8,
) {
    let base_tri_idx = unsafe { (graph.add(GRAPH_TRI_COUNT_OFF) as *const i32).read() };
    if base_tri_idx > 0x6fd {
        return;
    }
    let tri_out_base = unsafe { graph.add(GRAPH_TRI_BUFFER_OFF).offset((base_tri_idx as isize) << 6) };
    if clip_flag != 0 {
        let img = IMAGE_BASE.load(Relaxed);
        if img != 0 {
            let clip_fn: ClipAndBinMeshFn = unsafe { std::mem::transmute(img + RVA_CLIP_AND_BIN_MESH) };
            let added = unsafe { clip_fn(graph, verts_in, indices, index_count, vert_count, tri_out_base, base_tri_idx) };
            unsafe {
                let p = graph.add(GRAPH_TRI_COUNT_OFF) as *mut i32;
                p.write(p.read().wrapping_add(added));
            }
        }
        return;
    }

    let mut stack_verts = std::mem::MaybeUninit::<[AlignedVec4; 256]>::uninit();
    let mut heap_verts: Vec<AlignedVec4>;
    let verts_out_ptr = if vert_count <= 256 {
        stack_verts.as_mut_ptr().cast::<AlignedVec4>()
    } else {
        heap_verts = vec![AlignedVec4([0.0; 4]); vert_count as usize];
        heap_verts.as_mut_ptr()
    };

    unsafe { transform_vertices_avx2(graph.add(GRAPH_MATRIX_OFF), verts_in, verts_out_ptr, vert_count) };
    if index_count <= 0 {
        return;
    }

    let limit = (index_count as u32) as usize;
    let mut idx_pos = 3usize;
    let mut emitted = 0i32;
    loop {
        let v0 = unsafe { _mm_load_ps(verts_out_ptr.add(indices.add(idx_pos - 3).read() as usize).cast()) };
        let v1 = unsafe { _mm_load_ps(verts_out_ptr.add(indices.add(idx_pos - 2).read() as usize).cast()) };
        let v2 = unsafe { _mm_load_ps(verts_out_ptr.add(indices.add(idx_pos - 1).read() as usize).cast()) };
        let added = setup_and_bin_triangle_avx2!(graph, v0, v1, v2, tri_out_base, emitted, base_tri_idx) as i32;
        emitted = emitted.wrapping_add(added);
        if idx_pos >= limit {
            break;
        }
        idx_pos += 3;
        if emitted.wrapping_add(base_tri_idx) >= MAX_BATCH_TRIS {
            break;
        }
    }
    unsafe {
        let p = graph.add(GRAPH_TRI_COUNT_OFF) as *mut i32;
        p.write(p.read().wrapping_add(emitted));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn occ_transform_and_bin_mesh_avx512(
    graph: *mut u8,
    verts_in: *const [f32; 4],
    indices: *const u8,
    index_count: i32,
    vert_count: i32,
    clip_flag: u8,
) {
    let base_tri_idx = unsafe { (graph.add(GRAPH_TRI_COUNT_OFF) as *const i32).read() };
    if base_tri_idx > 0x6fd {
        return;
    }
    let tri_out_base = unsafe { graph.add(GRAPH_TRI_BUFFER_OFF).offset((base_tri_idx as isize) << 6) };
    if clip_flag != 0 {
        let img = IMAGE_BASE.load(Relaxed);
        if img != 0 {
            let clip_fn: ClipAndBinMeshFn = unsafe { std::mem::transmute(img + RVA_CLIP_AND_BIN_MESH) };
            let added = unsafe { clip_fn(graph, verts_in, indices, index_count, vert_count, tri_out_base, base_tri_idx) };
            unsafe {
                let p = graph.add(GRAPH_TRI_COUNT_OFF) as *mut i32;
                p.write(p.read().wrapping_add(added));
            }
        }
        return;
    }

    let mut stack_verts = std::mem::MaybeUninit::<[AlignedVec4; 256]>::uninit();
    let mut heap_verts: Vec<AlignedVec4>;
    let verts_out_ptr = if vert_count <= 256 {
        stack_verts.as_mut_ptr().cast::<AlignedVec4>()
    } else {
        heap_verts = vec![AlignedVec4([0.0; 4]); vert_count as usize];
        heap_verts.as_mut_ptr()
    };

    unsafe { transform_vertices_avx2(graph.add(GRAPH_MATRIX_OFF), verts_in, verts_out_ptr, vert_count) };
    if index_count <= 0 {
        return;
    }

    let limit = (index_count as u32) as usize;
    let mut idx_pos = 3usize;
    let mut emitted = 0i32;
    loop {
        let v0 = unsafe { _mm_load_ps(verts_out_ptr.add(indices.add(idx_pos - 3).read() as usize).cast()) };
        let v1 = unsafe { _mm_load_ps(verts_out_ptr.add(indices.add(idx_pos - 2).read() as usize).cast()) };
        let v2 = unsafe { _mm_load_ps(verts_out_ptr.add(indices.add(idx_pos - 1).read() as usize).cast()) };
        let added = setup_and_bin_triangle_avx512!(graph, v0, v1, v2, tri_out_base, emitted, base_tri_idx) as i32;
        emitted = emitted.wrapping_add(added);
        if idx_pos >= limit {
            break;
        }
        idx_pos += 3;
        if emitted.wrapping_add(base_tri_idx) >= MAX_BATCH_TRIS {
            break;
        }
    }
    unsafe {
        let p = graph.add(GRAPH_TRI_COUNT_OFF) as *mut i32;
        p.write(p.read().wrapping_add(emitted));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn occ_rasterize_small_avx2(
    tri_indices: *const u16,
    tri_count: u32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    if tri_count == 0 {
        return;
    }
    let orig = unsafe { _mm_loadu_ps(tile_origin.cast()) };
    let tile_xy = _mm_permute_ps::<0x50>(orig);
    let tile_xy_max = _mm_add_ps(tile_xy, _mm_set_ps(20.0, 20.0, 28.0, 28.0));

    let sub_y = _mm_set_ps(0.5, 0.5, 0.0, 0.0);
    let sub_x = _mm_set_ps(0.5, 0.0, 0.5, 0.0);
    let sign = _mm_set1_ps(-0.0);
    let sign256 = _mm256_set1_ps(-0.0);
    let q01_mul = _mm256_set_ps(1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0);
    let q23_mul = _mm256_set_ps(3.0, 3.0, 3.0, 3.0, 2.0, 2.0, 2.0, 2.0);

    for i in 0..(tri_count as usize) {
        let tri_idx = unsafe { tri_indices.add(i).read() as usize };
        let tp = unsafe { tri_data.add(tri_idx << 6) };

        let c = unsafe { _mm_loadu_ps(tp.cast()) };
        let a = unsafe { _mm_loadu_ps(tp.add(0x10).cast()) };
        let b = unsafe { _mm_loadu_ps(tp.add(0x20).cast()) };
        let bbox = unsafe { _mm_loadu_ps(tp.add(0x30).cast()) };

        let off0_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x00>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0x00>(a, a)));
        let off1_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x55>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0x55>(a, a)));
        let off2_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0xaa>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0xaa>(a, a)));
        let offz_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0xff>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0xff>(a, a)));

        let off0 = _mm256_set_m128(off0_128, off0_128);
        let off1 = _mm256_set_m128(off1_128, off1_128);
        let off2 = _mm256_set_m128(off2_128, off2_128);
        let offz = _mm256_set_m128(offz_128, offz_128);

        let clamped = _mm_min_ps(_mm_max_ps(bbox, tile_xy), tile_xy_max);
        let offs_i = _mm_cvttps_epi32(_mm_sub_ps(clamped, tile_xy));
        let x_off = _mm_cvtsi128_si32(offs_i) as isize;
        let y_off_shifted = (_mm_extract_epi32::<2>(offs_i).wrapping_shl(5)) as isize;
        let row0_ptr = unsafe { depth_tile.offset((x_off << 2) + (y_off_shifted << 2)) };

        let base_128 = _mm_fnmadd_ps(
            b,
            _mm_shuffle_ps::<0x00>(clamped, clamped),
            _mm_fmadd_ps(_mm_shuffle_ps::<0xaa>(clamped, clamped), a, c),
        );
        let base = _mm256_set_m128(base_128, base_128);
        let neg_b_128 = _mm_xor_ps(sign, b);
        let neg_b = _mm256_set_m128(neg_b_128, neg_b_128);
        let q01 = _mm256_fmadd_ps(neg_b, q01_mul, base);
        let q23 = _mm256_fmadd_ps(neg_b, q23_mul, base);

        let e0_lo = _mm256_shuffle_ps::<0x00>(q01, q01);
        let e1_lo = _mm256_shuffle_ps::<0x55>(q01, q01);
        let e2_lo = _mm256_shuffle_ps::<0xaa>(q01, q01);
        let zz_lo = _mm256_shuffle_ps::<0xff>(q01, q01);

        let e0_hi = _mm256_shuffle_ps::<0x00>(q23, q23);
        let e1_hi = _mm256_shuffle_ps::<0x55>(q23, q23);
        let e2_hi = _mm256_shuffle_ps::<0xaa>(q23, q23);
        let zz_hi = _mm256_shuffle_ps::<0xff>(q23, q23);

        {
            let t0 = _mm256_xor_ps(sign256, off0);
            let t1 = _mm256_xor_ps(off1, sign256);
            let t2 = _mm256_xor_ps(sign256, off2);
            let m_lo = _mm256_and_ps(
                _mm256_and_ps(_mm256_cmp_ps::<_CMP_LT_OS>(t1, e1_lo), _mm256_cmp_ps::<_CMP_LT_OS>(t2, e2_lo)),
                _mm256_cmp_ps::<_CMP_LT_OS>(t0, e0_lo),
            );
            let m_hi = _mm256_and_ps(
                _mm256_and_ps(_mm256_cmp_ps::<_CMP_LT_OS>(t1, e1_hi), _mm256_cmp_ps::<_CMP_LT_OS>(t2, e2_hi)),
                _mm256_cmp_ps::<_CMP_LT_OS>(t0, e0_hi),
            );
            let d_lo = _mm256_and_ps(_mm256_add_ps(zz_lo, offz), m_lo);
            let d_hi = _mm256_and_ps(_mm256_add_ps(zz_hi, offz), m_hi);
            unsafe {
                _mm256_storeu_ps(row0_ptr, _mm256_max_ps(_mm256_loadu_ps(row0_ptr), d_lo));
                _mm256_storeu_ps(row0_ptr.add(8), _mm256_max_ps(_mm256_loadu_ps(row0_ptr.add(8)), d_hi));
            }
        }

        let neg_a = _mm_xor_ps(sign, a);
        let da0 = _mm256_broadcastss_ps(neg_a);
        let da1 = _mm256_broadcastss_ps(_mm_shuffle_ps::<0x55>(neg_a, neg_a));
        let da2 = _mm256_broadcastss_ps(_mm_shuffle_ps::<0xaa>(neg_a, neg_a));
        let da3 = _mm256_broadcastss_ps(_mm_shuffle_ps::<0xff>(neg_a, neg_a));

        let mut t0 = _mm256_sub_ps(da0, off0);
        let mut t1 = _mm256_sub_ps(da1, off1);
        let mut t2 = _mm256_sub_ps(da2, off2);
        let mut tz = _mm256_sub_ps(da3, offz);

        for row in 1..4usize {
            let m_lo = _mm256_and_ps(
                _mm256_cmp_ps::<_CMP_LT_OS>(t0, e0_lo),
                _mm256_and_ps(_mm256_cmp_ps::<_CMP_LT_OS>(t1, e1_lo), _mm256_cmp_ps::<_CMP_LT_OS>(t2, e2_lo)),
            );
            let m_hi = _mm256_and_ps(
                _mm256_and_ps(_mm256_cmp_ps::<_CMP_LT_OS>(t1, e1_hi), _mm256_cmp_ps::<_CMP_LT_OS>(t2, e2_hi)),
                _mm256_cmp_ps::<_CMP_LT_OS>(t0, e0_hi),
            );
            let d_lo = _mm256_and_ps(m_lo, _mm256_sub_ps(zz_lo, tz));
            let d_hi = _mm256_and_ps(m_hi, _mm256_sub_ps(zz_hi, tz));
            unsafe {
                let p = row0_ptr.add(row * 128);
                _mm256_storeu_ps(p, _mm256_max_ps(_mm256_loadu_ps(p), d_lo));
                _mm256_storeu_ps(p.add(8), _mm256_max_ps(_mm256_loadu_ps(p.add(8)), d_hi));
            }
            if row < 3 {
                t0 = _mm256_add_ps(t0, da0);
                t1 = _mm256_add_ps(da1, t1);
                t2 = _mm256_add_ps(t2, da2);
                tz = _mm256_add_ps(tz, da3);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn occ_rasterize_small_avx512(
    tri_indices: *const u16,
    tri_count: u32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    if tri_count == 0 {
        return;
    }
    let orig = unsafe { _mm_loadu_ps(tile_origin.cast()) };
    let tile_xy = _mm_permute_ps::<0x50>(orig);
    let tile_xy_max = _mm_add_ps(tile_xy, _mm_set_ps(20.0, 20.0, 28.0, 28.0));

    let sub_y = _mm_set_ps(0.5, 0.5, 0.0, 0.0);
    let sub_x = _mm_set_ps(0.5, 0.0, 0.5, 0.0);
    let sign = _mm_set1_ps(-0.0);
    let q0123_mul = _mm512_set_ps(
        3.0, 3.0, 3.0, 3.0, 2.0, 2.0, 2.0, 2.0,
        1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0,
    );

    for i in 0..(tri_count as usize) {
        let tri_idx = unsafe { tri_indices.add(i).read() as usize };
        let tp = unsafe { tri_data.add(tri_idx << 6) };

        let c = unsafe { _mm_loadu_ps(tp.cast()) };
        let a = unsafe { _mm_loadu_ps(tp.add(0x10).cast()) };
        let b = unsafe { _mm_loadu_ps(tp.add(0x20).cast()) };
        let bbox = unsafe { _mm_loadu_ps(tp.add(0x30).cast()) };

        let off0_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x00>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0x00>(a, a)));
        let off1_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0x55>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0x55>(a, a)));
        let off2_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0xaa>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0xaa>(a, a)));
        let offz_128 = _mm_fnmadd_ps(sub_x, _mm_shuffle_ps::<0xff>(b, b), _mm_mul_ps(sub_y, _mm_shuffle_ps::<0xff>(a, a)));

        let clamped = _mm_min_ps(_mm_max_ps(bbox, tile_xy), tile_xy_max);
        let offs_i = _mm_cvttps_epi32(_mm_sub_ps(clamped, tile_xy));
        let x_off = _mm_cvtsi128_si32(offs_i) as isize;
        let y_off_shifted = (_mm_extract_epi32::<2>(offs_i).wrapping_shl(5)) as isize;
        let row0_ptr = unsafe { depth_tile.offset((x_off << 2) + (y_off_shifted << 2)) };

        let base_128 = _mm_fnmadd_ps(
            b,
            _mm_shuffle_ps::<0x00>(clamped, clamped),
            _mm_fmadd_ps(_mm_shuffle_ps::<0xaa>(clamped, clamped), a, c),
        );
        let q0123 = _mm512_fmadd_ps(
            _mm512_broadcast_f32x4(_mm_xor_ps(sign, b)),
            q0123_mul,
            _mm512_broadcast_f32x4(base_128),
        );
        let e0 = _mm512_permute_ps::<0x00>(q0123);
        let e1 = _mm512_permute_ps::<0x55>(q0123);
        let e2 = _mm512_permute_ps::<0xaa>(q0123);
        let zz = _mm512_permute_ps::<0xff>(q0123);

        {
            let k = _mm512_cmp_ps_mask::<_CMP_LT_OS>(_mm512_broadcast_f32x4(_mm_xor_ps(sign, off0_128)), e0);
            let k = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k, _mm512_broadcast_f32x4(_mm_xor_ps(sign, off1_128)), e1);
            let k = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k, _mm512_broadcast_f32x4(_mm_xor_ps(sign, off2_128)), e2);
            let d = _mm512_maskz_add_ps(k, zz, _mm512_broadcast_f32x4(offz_128));
            unsafe {
                _mm512_storeu_ps(row0_ptr, _mm512_max_ps(_mm512_loadu_ps(row0_ptr), d));
            }
        }

        let neg_a = _mm_xor_ps(sign, a);
        let da0_128 = _mm_shuffle_ps::<0x00>(neg_a, neg_a);
        let da1_128 = _mm_shuffle_ps::<0x55>(neg_a, neg_a);
        let da2_128 = _mm_shuffle_ps::<0xaa>(neg_a, neg_a);
        let da3_128 = _mm_shuffle_ps::<0xff>(neg_a, neg_a);

        let mut t0 = _mm512_broadcast_f32x4(_mm_sub_ps(da0_128, off0_128));
        let mut t1 = _mm512_broadcast_f32x4(_mm_sub_ps(da1_128, off1_128));
        let mut t2 = _mm512_broadcast_f32x4(_mm_sub_ps(da2_128, off2_128));
        let mut tz = _mm512_broadcast_f32x4(_mm_sub_ps(da3_128, offz_128));
        let da0 = _mm512_broadcast_f32x4(da0_128);
        let da1 = _mm512_broadcast_f32x4(da1_128);
        let da2 = _mm512_broadcast_f32x4(da2_128);
        let da3 = _mm512_broadcast_f32x4(da3_128);

        for row in 1..4usize {
            let k = _mm512_cmp_ps_mask::<_CMP_LT_OS>(t0, e0);
            let k = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k, t1, e1);
            let k = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k, t2, e2);
            let d = _mm512_maskz_sub_ps(k, zz, tz);
            unsafe {
                let p = row0_ptr.add(row * 128);
                _mm512_storeu_ps(p, _mm512_max_ps(_mm512_loadu_ps(p), d));
            }
            if row < 3 {
                t0 = _mm512_add_ps(t0, da0);
                t1 = _mm512_add_ps(da1, t1);
                t2 = _mm512_add_ps(t2, da2);
                tz = _mm512_add_ps(tz, da3);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn occ_rasterize_large_avx2(
    tri_indices: *const u16,
    tri_count: i32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    if tri_count <= 0 {
        return;
    }
    let orig = unsafe { _mm_loadu_ps(tile_origin.cast()) };
    let tile_x = _mm_shuffle_ps::<0x00>(orig, orig);
    let tile_y = _mm_shuffle_ps::<0x55>(orig, orig);

    let sub_x_base = _mm_add_ps(tile_x, _mm_set_ps(0.5, 0.0, 0.5, 0.0));
    let sub_y_neg = _mm_sub_ps(_mm_set_ps(-0.5, -0.5, -0.0, -0.0), tile_y);

    let sub_x_lo = _mm_add_ps(tile_x, _mm_set_ps(24.0, 16.0, 8.0, 0.0));
    let sub_x_hi = _mm_add_ps(tile_x, _mm_set_ps(32.0, 24.0, 16.0, 8.0));
    let sub_y_lo = _mm_add_ps(tile_y, _mm_set_ps(18.0, 12.0, 6.0, 0.0));
    let sub_y_hi = _mm_add_ps(tile_y, _mm_set_ps(24.0, 18.0, 12.0, 6.0));

    let sign = _mm_set1_ps(-0.0);
    let eight = _mm_set1_ps(8.0);
    let six = _mm_set1_ps(6.0);
    let col_offs256 = _mm256_set_ps(24.0, 16.0, 8.0, 0.0, 24.0, 16.0, 8.0, 0.0);
    let r01_mul = _mm256_set_ps(-1.0, -1.0, -1.0, -1.0, -0.0, -0.0, -0.0, -0.0);
    let r23_mul = _mm256_set_ps(-3.0, -3.0, -3.0, -3.0, -2.0, -2.0, -2.0, -2.0);
    let q01_mul = _mm256_set_ps(1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0);
    let q23_mul = _mm256_set_ps(3.0, 3.0, 3.0, 3.0, 2.0, 2.0, 2.0, 2.0);
    let q45_mul = _mm256_set_ps(5.0, 5.0, 5.0, 5.0, 4.0, 4.0, 4.0, 4.0);
    let q67_mul = _mm256_set_ps(7.0, 7.0, 7.0, 7.0, 6.0, 6.0, 6.0, 6.0);

    for i in 0..(tri_count as usize) {
        let tri_idx = unsafe { tri_indices.add(i).read() as usize };
        let tp = unsafe { tri_data.add(tri_idx << 6) };

        let c = unsafe { _mm_loadu_ps(tp.cast()) };
        let a = unsafe { _mm_loadu_ps(tp.add(0x10).cast()) };
        let b = unsafe { _mm_loadu_ps(tp.add(0x20).cast()) };
        let bbox = unsafe { _mm_loadu_ps(tp.add(0x30).cast()) };

        let col_ok4 = (_mm_movemask_ps(_mm_and_ps(
            _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x00>(bbox, bbox), sub_x_hi),
            _mm_cmp_ps::<_CMP_LT_OS>(sub_x_lo, _mm_shuffle_ps::<0x55>(bbox, bbox)),
        )) & 0x0f) as u16;
        let row_ok4 = _mm_movemask_ps(_mm_and_ps(
            _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0xaa>(bbox, bbox), sub_y_hi),
            _mm_cmp_ps::<_CMP_LT_OS>(sub_y_lo, _mm_shuffle_ps::<0xff>(bbox, bbox)),
        )) & 0x0f;
        let bbox_mask16 = (col_ok4 | (col_ok4 << 4) | (col_ok4 << 8) | (col_ok4 << 12))
            & ((if row_ok4 & 1 != 0 { 0x000f_u16 } else { 0 })
                | (if row_ok4 & 2 != 0 { 0x00f0_u16 } else { 0 })
                | (if row_ok4 & 4 != 0 { 0x0f00_u16 } else { 0 })
                | (if row_ok4 & 8 != 0 { 0xf000_u16 } else { 0 }));
        if bbox_mask16 == 0 {
            continue;
        }

        let neg_b = _mm_xor_ps(sign, b);
        let neg_a = _mm_xor_ps(sign, a);
        let corner_x = _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(b, neg_b), eight);
        let corner_y = _mm_and_ps(_mm_cmp_ps::<_CMP_NLT_US>(a, neg_a), six);

        let mut corner_e = _mm_mul_ps(b, tile_x);
        corner_e = _mm_fnmadd_ps(a, tile_y, corner_e);
        corner_e = _mm_fnmadd_ps(a, corner_y, corner_e);
        corner_e = _mm_fmadd_ps(b, corner_x, corner_e);

        let step6a = _mm_mul_ps(six, a);
        let step6a256 = _mm256_set_m128(step6a, step6a);
        let ce256 = _mm256_set_m128(corner_e, corner_e);
        let rows01 = _mm256_fmadd_ps(step6a256, r01_mul, ce256);
        let rows23 = _mm256_fmadd_ps(step6a256, r23_mul, ce256);

        let rhs0 = _mm256_fmadd_ps(col_offs256, _mm256_broadcastss_ps(neg_b), _mm256_broadcastss_ps(c));
        let rhs1 = _mm256_fmadd_ps(
            col_offs256,
            _mm256_broadcastss_ps(_mm_shuffle_ps::<0x55>(neg_b, neg_b)),
            _mm256_broadcastss_ps(_mm_shuffle_ps::<0x55>(c, c)),
        );
        let rhs2 = _mm256_fmadd_ps(
            col_offs256,
            _mm256_broadcastss_ps(_mm_shuffle_ps::<0xaa>(neg_b, neg_b)),
            _mm256_broadcastss_ps(_mm_shuffle_ps::<0xaa>(c, c)),
        );

        let hit01 = _mm256_movemask_ps(_mm256_and_ps(
            _mm256_and_ps(
                _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_shuffle_ps::<0x00>(rows01, rows01), rhs0),
                _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_shuffle_ps::<0x55>(rows01, rows01), rhs1),
            ),
            _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_shuffle_ps::<0xaa>(rows01, rows01), rhs2),
        )) as u16;
        let hit23 = _mm256_movemask_ps(_mm256_and_ps(
            _mm256_and_ps(
                _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_shuffle_ps::<0x00>(rows23, rows23), rhs0),
                _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_shuffle_ps::<0x55>(rows23, rows23), rhs1),
            ),
            _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_shuffle_ps::<0xaa>(rows23, rows23), rhs2),
        )) as u16;

        let mut active_mask = (hit01 | (hit23 << 8)) & bbox_mask16;
        if active_mask == 0 {
            continue;
        }

        let r0_e0 = _mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0x00>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0x00>(b, b)));
        let r0_e1 = _mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0x55>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0x55>(b, b)));
        let r0_e2 = _mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0xaa>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0xaa>(b, b)));
        let r0_zz = _mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0xff>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0xff>(b, b)));

        let da0 = _mm_shuffle_ps::<0x00>(neg_a, neg_a);
        let da1 = _mm_shuffle_ps::<0x55>(neg_a, neg_a);
        let da2 = _mm_shuffle_ps::<0xaa>(neg_a, neg_a);
        let da3 = _mm_shuffle_ps::<0xff>(neg_a, neg_a);
        let neg_b256 = _mm256_set_m128(neg_b, neg_b);

        while active_mask != 0 {
            let sub = active_mask.trailing_zeros() as usize;
            active_mask &= active_mask - 1;
            let (sx, sy) = (sub & 3, sub >> 2);

            let sub_base_128 = _mm_fnmadd_ps(_mm_set1_ps((sx * 8) as f32), b, _mm_fmadd_ps(a, _mm_set1_ps((sy * 6) as f32), c));
            let sub_base = _mm256_set_m128(sub_base_128, sub_base_128);

            let q01 = _mm256_fmadd_ps(neg_b256, q01_mul, sub_base);
            let q23 = _mm256_fmadd_ps(neg_b256, q23_mul, sub_base);
            let q45 = _mm256_fmadd_ps(neg_b256, q45_mul, sub_base);
            let q67 = _mm256_fmadd_ps(neg_b256, q67_mul, sub_base);

            let (e0_0, e1_0, e2_0, zz_0) = (
                _mm256_shuffle_ps::<0x00>(q01, q01),
                _mm256_shuffle_ps::<0x55>(q01, q01),
                _mm256_shuffle_ps::<0xaa>(q01, q01),
                _mm256_shuffle_ps::<0xff>(q01, q01),
            );
            let (e0_1, e1_1, e2_1, zz_1) = (
                _mm256_shuffle_ps::<0x00>(q23, q23),
                _mm256_shuffle_ps::<0x55>(q23, q23),
                _mm256_shuffle_ps::<0xaa>(q23, q23),
                _mm256_shuffle_ps::<0xff>(q23, q23),
            );
            let (e0_2, e1_2, e2_2, zz_2) = (
                _mm256_shuffle_ps::<0x00>(q45, q45),
                _mm256_shuffle_ps::<0x55>(q45, q45),
                _mm256_shuffle_ps::<0xaa>(q45, q45),
                _mm256_shuffle_ps::<0xff>(q45, q45),
            );
            let (e0_3, e1_3, e2_3, zz_3) = (
                _mm256_shuffle_ps::<0x00>(q67, q67),
                _mm256_shuffle_ps::<0x55>(q67, q67),
                _mm256_shuffle_ps::<0xaa>(q67, q67),
                _mm256_shuffle_ps::<0xff>(q67, q67),
            );

            let sub_ptr = unsafe { depth_tile.add(sy * 768 + sx * 32) };
            let (mut cur_e0, mut cur_e1, mut cur_e2, mut cur_zz) = (r0_e0, r0_e1, r0_e2, r0_zz);

            for row in 0..6usize {
                let re0 = _mm256_set_m128(cur_e0, cur_e0);
                let re1 = _mm256_set_m128(cur_e1, cur_e1);
                let re2 = _mm256_set_m128(cur_e2, cur_e2);
                let rzz = _mm256_set_m128(cur_zz, cur_zz);
                let row_ptr = unsafe { sub_ptr.add(row * 128) };

                macro_rules! raster8 {
                    ($off:expr, $e0:expr, $e1:expr, $e2:expr, $zz:expr) => {{
                        let m = _mm256_and_ps(
                            _mm256_and_ps(_mm256_cmp_ps::<_CMP_LT_OS>(re0, $e0), _mm256_cmp_ps::<_CMP_LT_OS>(re1, $e1)),
                            _mm256_cmp_ps::<_CMP_LT_OS>(re2, $e2),
                        );
                        let d = _mm256_and_ps(m, _mm256_sub_ps($zz, rzz));
                        let p = unsafe { row_ptr.add($off) };
                        unsafe { _mm256_storeu_ps(p, _mm256_max_ps(_mm256_loadu_ps(p), d)) };
                    }};
                }
                raster8!(0, e0_0, e1_0, e2_0, zz_0);
                raster8!(8, e0_1, e1_1, e2_1, zz_1);
                raster8!(16, e0_2, e1_2, e2_2, zz_2);
                raster8!(24, e0_3, e1_3, e2_3, zz_3);

                if row < 5 {
                    cur_e0 = _mm_add_ps(cur_e0, da0);
                    cur_e1 = _mm_add_ps(cur_e1, da1);
                    cur_e2 = _mm_add_ps(cur_e2, da2);
                    cur_zz = _mm_add_ps(cur_zz, da3);
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn occ_rasterize_large_avx512(
    tri_indices: *const u16,
    tri_count: i32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    if tri_count <= 0 {
        return;
    }
    let orig = unsafe { _mm_loadu_ps(tile_origin.cast()) };
    let tile_x = _mm_shuffle_ps::<0x00>(orig, orig);
    let tile_y = _mm_shuffle_ps::<0x55>(orig, orig);

    let sub_x_base = _mm_add_ps(tile_x, _mm_set_ps(0.5, 0.0, 0.5, 0.0));
    let sub_y_neg = _mm_sub_ps(_mm_set_ps(-0.5, -0.5, -0.0, -0.0), tile_y);

    let sub_x_lo = _mm_add_ps(tile_x, _mm_set_ps(24.0, 16.0, 8.0, 0.0));
    let sub_x_hi = _mm_add_ps(tile_x, _mm_set_ps(32.0, 24.0, 16.0, 8.0));
    let sub_y_lo = _mm_add_ps(tile_y, _mm_set_ps(18.0, 12.0, 6.0, 0.0));
    let sub_y_hi = _mm_add_ps(tile_y, _mm_set_ps(24.0, 18.0, 12.0, 6.0));

    let sign = _mm_set1_ps(-0.0);
    let eight = _mm_set1_ps(8.0);
    let six = _mm_set1_ps(6.0);
    let col_offs512 = _mm512_broadcast_f32x4(_mm_set_ps(24.0, 16.0, 8.0, 0.0));
    let r0123_mul = _mm512_set_ps(
        -3.0, -3.0, -3.0, -3.0, -2.0, -2.0, -2.0, -2.0,
        -1.0, -1.0, -1.0, -1.0, -0.0, -0.0, -0.0, -0.0,
    );
    let q0123_mul = _mm512_set_ps(
        3.0, 3.0, 3.0, 3.0, 2.0, 2.0, 2.0, 2.0,
        1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0,
    );
    let q4567_mul = _mm512_set_ps(
        7.0, 7.0, 7.0, 7.0, 6.0, 6.0, 6.0, 6.0,
        5.0, 5.0, 5.0, 5.0, 4.0, 4.0, 4.0, 4.0,
    );

    for i in 0..(tri_count as usize) {
        let tri_idx = unsafe { tri_indices.add(i).read() as usize };
        let tp = unsafe { tri_data.add(tri_idx << 6) };

        let c = unsafe { _mm_loadu_ps(tp.cast()) };
        let a = unsafe { _mm_loadu_ps(tp.add(0x10).cast()) };
        let b = unsafe { _mm_loadu_ps(tp.add(0x20).cast()) };
        let bbox = unsafe { _mm_loadu_ps(tp.add(0x30).cast()) };

        let col_ok4 = (_mm_movemask_ps(_mm_and_ps(
            _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0x00>(bbox, bbox), sub_x_hi),
            _mm_cmp_ps::<_CMP_LT_OS>(sub_x_lo, _mm_shuffle_ps::<0x55>(bbox, bbox)),
        )) & 0x0f) as u16;
        let row_ok4 = _mm_movemask_ps(_mm_and_ps(
            _mm_cmp_ps::<_CMP_LT_OS>(_mm_shuffle_ps::<0xaa>(bbox, bbox), sub_y_hi),
            _mm_cmp_ps::<_CMP_LT_OS>(sub_y_lo, _mm_shuffle_ps::<0xff>(bbox, bbox)),
        )) & 0x0f;
        let bbox_mask16 = (col_ok4 | (col_ok4 << 4) | (col_ok4 << 8) | (col_ok4 << 12))
            & ((if row_ok4 & 1 != 0 { 0x000f_u16 } else { 0 })
                | (if row_ok4 & 2 != 0 { 0x00f0_u16 } else { 0 })
                | (if row_ok4 & 4 != 0 { 0x0f00_u16 } else { 0 })
                | (if row_ok4 & 8 != 0 { 0xf000_u16 } else { 0 }));
        if bbox_mask16 == 0 {
            continue;
        }

        let neg_b = _mm_xor_ps(sign, b);
        let neg_a = _mm_xor_ps(sign, a);
        let corner_x = _mm_and_ps(_mm_cmp_ps::<_CMP_LT_OS>(b, neg_b), eight);
        let corner_y = _mm_and_ps(_mm_cmp_ps::<_CMP_NLT_US>(a, neg_a), six);

        let mut corner_e = _mm_mul_ps(b, tile_x);
        corner_e = _mm_fnmadd_ps(a, tile_y, corner_e);
        corner_e = _mm_fnmadd_ps(a, corner_y, corner_e);
        corner_e = _mm_fmadd_ps(b, corner_x, corner_e);

        let rows0123 = _mm512_fmadd_ps(
            _mm512_broadcast_f32x4(_mm_mul_ps(six, a)),
            r0123_mul,
            _mm512_broadcast_f32x4(corner_e),
        );

        let rhs0 = _mm512_fmadd_ps(
            col_offs512,
            _mm512_broadcast_f32x4(_mm_shuffle_ps::<0x00>(neg_b, neg_b)),
            _mm512_broadcast_f32x4(_mm_shuffle_ps::<0x00>(c, c)),
        );
        let rhs1 = _mm512_fmadd_ps(
            col_offs512,
            _mm512_broadcast_f32x4(_mm_shuffle_ps::<0x55>(neg_b, neg_b)),
            _mm512_broadcast_f32x4(_mm_shuffle_ps::<0x55>(c, c)),
        );
        let rhs2 = _mm512_fmadd_ps(
            col_offs512,
            _mm512_broadcast_f32x4(_mm_shuffle_ps::<0xaa>(neg_b, neg_b)),
            _mm512_broadcast_f32x4(_mm_shuffle_ps::<0xaa>(c, c)),
        );

        let active_mask = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(bbox_mask16, _mm512_permute_ps::<0x00>(rows0123), rhs0);
        let active_mask = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(active_mask, _mm512_permute_ps::<0x55>(rows0123), rhs1);
        let mut active_mask = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(active_mask, _mm512_permute_ps::<0xaa>(rows0123), rhs2);
        if active_mask == 0 {
            continue;
        }

        let r0_e0 = _mm512_broadcast_f32x4(_mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0x00>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0x00>(b, b))));
        let r0_e1 = _mm512_broadcast_f32x4(_mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0x55>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0x55>(b, b))));
        let r0_e2 = _mm512_broadcast_f32x4(_mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0xaa>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0xaa>(b, b))));
        let r0_zz = _mm512_broadcast_f32x4(_mm_fmadd_ps(sub_y_neg, _mm_shuffle_ps::<0xff>(a, a), _mm_mul_ps(sub_x_base, _mm_shuffle_ps::<0xff>(b, b))));

        let da0 = _mm512_broadcast_f32x4(_mm_shuffle_ps::<0x00>(neg_a, neg_a));
        let da1 = _mm512_broadcast_f32x4(_mm_shuffle_ps::<0x55>(neg_a, neg_a));
        let da2 = _mm512_broadcast_f32x4(_mm_shuffle_ps::<0xaa>(neg_a, neg_a));
        let da3 = _mm512_broadcast_f32x4(_mm_shuffle_ps::<0xff>(neg_a, neg_a));
        let neg_b512 = _mm512_broadcast_f32x4(neg_b);

        while active_mask != 0 {
            let sub = active_mask.trailing_zeros() as usize;
            active_mask &= active_mask - 1;
            let (sx, sy) = (sub & 3, sub >> 2);

            let sub_base = _mm512_broadcast_f32x4(_mm_fnmadd_ps(_mm_set1_ps((sx * 8) as f32), b, _mm_fmadd_ps(a, _mm_set1_ps((sy * 6) as f32), c)));
            let q_lo = _mm512_fmadd_ps(neg_b512, q0123_mul, sub_base);
            let q_hi = _mm512_fmadd_ps(neg_b512, q4567_mul, sub_base);

            let (e0_lo, e1_lo, e2_lo, zz_lo) = (
                _mm512_permute_ps::<0x00>(q_lo),
                _mm512_permute_ps::<0x55>(q_lo),
                _mm512_permute_ps::<0xaa>(q_lo),
                _mm512_permute_ps::<0xff>(q_lo),
            );
            let (e0_hi, e1_hi, e2_hi, zz_hi) = (
                _mm512_permute_ps::<0x00>(q_hi),
                _mm512_permute_ps::<0x55>(q_hi),
                _mm512_permute_ps::<0xaa>(q_hi),
                _mm512_permute_ps::<0xff>(q_hi),
            );

            let sub_ptr = unsafe { depth_tile.add(sy * 768 + sx * 32) };
            let (mut re0, mut re1, mut re2, mut rzz) = (r0_e0, r0_e1, r0_e2, r0_zz);

            for row in 0..6usize {
                let row_ptr = unsafe { sub_ptr.add(row * 128) };

                let k_lo = _mm512_cmp_ps_mask::<_CMP_LT_OS>(re0, e0_lo);
                let k_lo = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k_lo, re1, e1_lo);
                let k_lo = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k_lo, re2, e2_lo);
                let d_lo = _mm512_maskz_sub_ps(k_lo, zz_lo, rzz);
                unsafe { _mm512_storeu_ps(row_ptr, _mm512_max_ps(_mm512_loadu_ps(row_ptr), d_lo)) };

                let k_hi = _mm512_cmp_ps_mask::<_CMP_LT_OS>(re0, e0_hi);
                let k_hi = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k_hi, re1, e1_hi);
                let k_hi = _mm512_mask_cmp_ps_mask::<_CMP_LT_OS>(k_hi, re2, e2_hi);
                let d_hi = _mm512_maskz_sub_ps(k_hi, zz_hi, rzz);
                unsafe {
                    let p_hi = row_ptr.add(16);
                    _mm512_storeu_ps(p_hi, _mm512_max_ps(_mm512_loadu_ps(p_hi), d_hi));
                }

                if row < 5 {
                    re0 = _mm512_add_ps(re0, da0);
                    re1 = _mm512_add_ps(re1, da1);
                    re2 = _mm512_add_ps(re2, da2);
                    rzz = _mm512_add_ps(rzz, da3);
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe extern "win64" fn entry_mesh_avx512(
    graph: *mut u8,
    verts_in: *const [f32; 4],
    indices: *const u8,
    index_count: i32,
    vert_count: i32,
    clip_flag: u8,
) {
    unsafe { occ_transform_and_bin_mesh_avx512(graph, verts_in, indices, index_count, vert_count, clip_flag) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe extern "win64" fn entry_mesh_avx2(
    graph: *mut u8,
    verts_in: *const [f32; 4],
    indices: *const u8,
    index_count: i32,
    vert_count: i32,
    clip_flag: u8,
) {
    unsafe { occ_transform_and_bin_mesh_avx2(graph, verts_in, indices, index_count, vert_count, clip_flag) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe extern "win64" fn entry_tri_avx512(
    graph: *mut u8,
    v0_ptr: *const [f32; 4],
    v1_ptr: *const [f32; 4],
    v2_ptr: *const [f32; 4],
    tri_out_base: *mut u8,
    local_tri_idx: i32,
    base_tri_idx: i32,
) -> u64 {
    let (v0, v1, v2) = unsafe {
        (_mm_loadu_ps(v0_ptr.cast()), _mm_loadu_ps(v1_ptr.cast()), _mm_loadu_ps(v2_ptr.cast()))
    };
    setup_and_bin_triangle_avx512!(graph, v0, v1, v2, tri_out_base, local_tri_idx, base_tri_idx)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe extern "win64" fn entry_tri_avx2(
    graph: *mut u8,
    v0_ptr: *const [f32; 4],
    v1_ptr: *const [f32; 4],
    v2_ptr: *const [f32; 4],
    tri_out_base: *mut u8,
    local_tri_idx: i32,
    base_tri_idx: i32,
) -> u64 {
    let (v0, v1, v2) = unsafe {
        (_mm_loadu_ps(v0_ptr.cast()), _mm_loadu_ps(v1_ptr.cast()), _mm_loadu_ps(v2_ptr.cast()))
    };
    setup_and_bin_triangle_avx2!(graph, v0, v1, v2, tri_out_base, local_tri_idx, base_tri_idx)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe extern "win64" fn entry_small_avx512(
    tri_indices: *const u16,
    tri_count: u32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    unsafe { occ_rasterize_small_avx512(tri_indices, tri_count, tri_data, depth_tile, tile_origin) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe extern "win64" fn entry_small_avx2(
    tri_indices: *const u16,
    tri_count: u32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    unsafe { occ_rasterize_small_avx2(tri_indices, tri_count, tri_data, depth_tile, tile_origin) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe extern "win64" fn entry_large_avx512(
    tri_indices: *const u16,
    tri_count: i32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    unsafe { occ_rasterize_large_avx512(tri_indices, tri_count, tri_data, depth_tile, tile_origin) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe extern "win64" fn entry_large_avx2(
    tri_indices: *const u16,
    tri_count: i32,
    tri_data: *const u8,
    depth_tile: *mut f32,
    tile_origin: *const [f32; 4],
) {
    unsafe { occ_rasterize_large_avx2(tri_indices, tri_count, tri_data, depth_tile, tile_origin) };
}

/// Replaces the four `CPreScanGraph` software occlusion hot functions on the
/// verified retail `1.0.2.1` image before title threads start.
pub fn install(blake3_hex: &str, base: usize) {
    if !blake3_hex.eq_ignore_ascii_case(RETAIL_1021) || !enabled() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        IMAGE_BASE.store(base, Relaxed);
        let (isa, fn_mesh, fn_tri, fn_small, fn_large): (&'static str, usize, usize, usize, usize) =
            if std::arch::is_x86_feature_detected!("avx512f") {
                (
                    "avx512f",
                    entry_mesh_avx512 as *const () as usize,
                    entry_tri_avx512 as *const () as usize,
                    entry_small_avx512 as *const () as usize,
                    entry_large_avx512 as *const () as usize,
                )
            } else if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
                (
                    "avx2+fma",
                    entry_mesh_avx2 as *const () as usize,
                    entry_tri_avx2 as *const () as usize,
                    entry_small_avx2 as *const () as usize,
                    entry_large_avx2 as *const () as usize,
                )
            } else {
                return;
            };

        // Verify all 24 prologue bytes before calling `remono_loader::replace` on
        // the exact leading instruction boundary (<= 19 bytes `MAX_DISPLACED`).
        let sites: [(&str, usize, &[u8; 24], usize, usize); 4] = [
            ("OCC_TransformAndBinMesh", RVA_TRANSFORM_AND_BIN_MESH, &PROLOGUE_TRANSFORM_AND_BIN_MESH, 6, fn_mesh),
            ("OCC_SetupAndBinTriangle", RVA_SETUP_AND_BIN_TRIANGLE, &PROLOGUE_SETUP_AND_BIN_TRIANGLE, 9, fn_tri),
            ("OCC_RasterizeSmallTriangles", RVA_RASTERIZE_SMALL, &PROLOGUE_RASTERIZE_SMALL, 8, fn_small),
            ("OCC_RasterizeLargeTriangles", RVA_RASTERIZE_LARGE, &PROLOGUE_RASTERIZE_LARGE, 6, fn_large),
        ];

        let mut replaced = 0usize;
        for (name, rva, full_prologue, boundary, hook) in sites {
            let target = base + rva;
            // SAFETY: mapped title code in the verified image before title threads start.
            let got = unsafe { std::slice::from_raw_parts(target as *const u8, full_prologue.len()) };
            if got != full_prologue {
                tracing::warn!(func = name, rva = format_args!("{rva:#x}"), "occlusion_recomp: prologue mismatch; skipped");
                continue;
            }
            match unsafe { remono_loader::replace(target, &full_prologue[..boundary], hook) } {
                Ok(()) => replaced += 1,
                Err(e) => tracing::warn!(func = name, rva = format_args!("{rva:#x}"), "occlusion_recomp: replace failed: {e}"),
            }
        }
        if replaced > 0 {
            tracing::info!(
                replaced,
                isa,
                "reMono ({SWITCH}): native SIMD software occlusion rasterizer active"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn avx2_small_triangle_rasterizer_writes_interior_depth() {
        if !std::arch::is_x86_feature_detected!("avx2") || !std::arch::is_x86_feature_detected!("fma") {
            return;
        }
        // Setup a single small front-facing triangle inside tile (0, 0) using our binner, then rasterize it.
        let mut graph = vec![0u8; GRAPH_TRI_BUFFER_OFF + 64 * 8];
        let v0 = [4.0f32, 4.0, 2.0, 1.0];
        let v1 = [4.0f32, 7.5, 2.0, 1.0];
        let v2 = [7.5f32, 4.0, 2.0, 1.0];
        let out_base = unsafe { graph.as_mut_ptr().add(GRAPH_TRI_BUFFER_OFF) };
        let added = unsafe { entry_tri_avx2(graph.as_mut_ptr(), &v0, &v1, &v2, out_base, 0, 0) };
        assert_eq!(added, 1);

        let mut depth = vec![0.0f32; 32 * 24 * 4];
        let idx = [0u16];
        let origin = [0.0f32, 0.0, 0.0, 0.0];
        unsafe {
            entry_small_avx2(idx.as_ptr(), 1, out_base, depth.as_mut_ptr(), &origin);
        }
        let max_depth = depth.iter().copied().fold(0.0f32, f32::max);
        assert!(max_depth > 0.45 && max_depth < 0.55, "expected ~0.5 (1/z=1/2), got {max_depth}");
    }
}
