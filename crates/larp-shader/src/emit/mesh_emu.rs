//! Alternate mesh exports. A group owns 128 packed triangles followed by
//! 128 vertices. No cross-group allocation or ordering assumptions.
use super::bitcode::{Attr, Bin, Cast, Term, V, pred};
use super::container::SigElement;
use super::shader::Shader;
use super::{Container, FourCC, HostShader, ShaderError};
use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const SLOT: u8 = 240;
pub const CORNERS: u32 = 384;
/// Byte size of one mesh group's contiguous `R32_UINT` triangle index buffer
/// (`128` primitives * `3` vertices * `4` bytes = `1536`, an exact multiple of 256).
pub const IDX_GROUP_BYTES: u32 = CORNERS * 4;
/// Per-group metadata slot size in Mesh-as-Vertex-Shader mode (`16` bytes:
/// `[original_group_id, scratch, 0, 0]`, divides 256 cleanly and keeps
/// `vtx_id_base = (vtx_base / 16) * 128` far below `i32::MAX` up to 256 MiB slabs).
pub const MESH_VS_GROUP_STRIDE: u32 = 16;
pub const MESH_VS_GROUP_BYTES: u32 = IDX_GROUP_BYTES + MESH_VS_GROUP_STRIDE;

static HOST_MIN_WAVE: AtomicU32 = AtomicU32::new(32);
static MESH_VS_LOWERED: AtomicU64 = AtomicU64::new(0);
static MESH_VS_FALLBACK: AtomicU64 = AtomicU64::new(0);

/// Records the host GPU's minimum native wave width (`D3D12_OPTIONS1::WaveLaneCountMin`).
/// Wave64-only GPUs (AMD Polaris RX 470/480/570/580/590, Vega) report `64` and must not
/// receive `WaveSize(32)` on emulated mesh compute shaders.
pub fn set_host_min_wave(min_wave: u32) {
    if min_wave > 0 {
        HOST_MIN_WAVE.store(min_wave, Ordering::Relaxed);
    }
}

pub fn host_min_wave() -> u32 {
    HOST_MIN_WAVE.load(Ordering::Relaxed)
}

/// Whether Mesh-as-Vertex-Shader lowering is enabled (`LARP_REMONO_MESH_VS`:
/// `1`/`on`/`true` forces ON, `0`/`off`/`false` forces OFF, default `auto`
/// enables automatically on Wave64-only GPUs — AMD Polaris RX 400/500 & Vega,
/// where `WaveLaneCountMin >= 64` — and keeps Classic on RDNA 1 / Pascal to
/// avoid dual-stage CPU descriptor bind overhead and cold VS PSO warmup).
pub fn mesh_vs_enabled() -> bool {
    static OVERRIDE: OnceLock<Option<bool>> = OnceLock::new();
    let ov = *OVERRIDE.get_or_init(|| {
        let raw = std::env::var("LARP_REMONO_MESH_VS").ok()?;
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "yes" => Some(true),
            "0" | "off" | "false" | "no" => Some(false),
            _ => None,
        }
    });
    ov.unwrap_or_else(|| host_min_wave() >= 64)
}

/// `(vs_mesh_lowered, classic_fallback)` telemetry counters.
pub fn mesh_vs_counts() -> (u64, u64) {
    (
        MESH_VS_LOWERED.load(Ordering::Relaxed),
        MESH_VS_FALLBACK.load(Ordering::Relaxed),
    )
}

/// Byte offset from the start of a mesh-emulation window to its Structure-of-Arrays
/// vertex buffer region for `group_limit` live groups plus 1 trailing trash group.
/// Always 256-byte aligned (`IDX_GROUP_BYTES == 6 * 256`) for D3D12 root descriptors.
#[inline]
pub const fn window_vtx_offset(group_limit: u32) -> u32 {
    (group_limit + 1) * IDX_GROUP_BYTES
}

/// Emulated Compute + passthrough Vertex shader pair for a console Mesh Shader.
///
/// Each window is laid out in two contiguous, 256-byte-aligned regions:
/// 1. Index region `[0, vtx_offset)`: `(group_limit + 1) * 1536` bytes of `R32_UINT`
///    triangle indices (`384` indices per group; unwritten/culled primitives hold
///    `(0, 0, 0)` so the IA discards them via cached vertex `0` with zero VS work).
/// 2. SoA vertex region `[vtx_offset, ...)`: `(group_limit + 1) * (stride * 128)`
///    bytes, where DWORD attribute `slot` of vertex `v` in group `g` lives at
///    `g * (stride * 128) + slot * 512 + v * 4` (100% coalesced 128-byte wave writes).
///
/// The Compute Shader expects:
/// - `u240` (`space1`): raw `RWByteAddressBuffer` pointing at the window start.
/// - `b240` (`space1`, 4 DWORDs / 16 bytes, bindable as Root Constants):
///   - `b240[0]`: `first_group` (added to `groupId.x` so the title sees its original group ID)
///   - `b240[1]`: `group_limit` (maximum live groups in this window; `id >= group_limit`
///     is redirected into the trailing trash slot at index `group_limit`)
///   - `b240[2]`: `vtx_offset` (`window_vtx_offset(group_limit)`)
///
/// The passthrough Vertex Shader expects:
/// - `IASetIndexBuffer` bound to the window start (`DXGI_FORMAT_R32_UINT`, `vtx_offset` bytes).
/// - `t240` (`space1`): raw `ByteAddressBuffer` pointing at `window_va + vtx_offset`.
/// - Indexed `DrawIndexedInstanced(group_count * 384, 1, 0, 0, 0)` with `TRIANGLELIST`.
pub struct Programs {
    pub compute: HostShader,
    pub vertex: Vec<u8>,
    /// When `Some`, `vertex` is the mesh shader itself lowered to `vs_6_6`
    /// (`LARP_REMONO_MESH_VS`), requiring the graphics root signature to bind
    /// the vertex stage's title descriptors/user-data (`VERTEX` visibility).
    pub vs_host: Option<HostShader>,
    pub group_bytes: u32,
    pub layout_key: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    ComputeClassic,
    ComputeMeshVs,
    VertexMeshVs,
}

#[derive(Clone)]
struct Output {
    idx_group: V,
    vtx_group: V,
    group_vtx_base: V,
    original: V,
    handle: V,
    stride: u32,
    /// Dense DWORD index (`0..stride/4`) for each `(element_id, col)`, or
    /// `None` if the component is unused or pruned in depth-only mode.
    slots: Vec<[Option<u32>; 4]>,
}

#[derive(Clone)]
struct VertexOutput {
    lane: V,
    original: V,
    /// Maps original mesh output element index -> compacted VS output index (`None` if pruned).
    id_map: Vec<Option<u32>>,
}

struct Translation {
    mode: Mode,
    depth_only: bool,
    output: Option<Output>,
    vertex: Option<VertexOutput>,
    signature: Vec<SigElement>,
    unsupported: Option<&'static str>,
    meets: bool,
    own_op: bool,
}

impl Default for Translation {
    fn default() -> Self {
        Self {
            mode: Mode::ComputeClassic,
            depth_only: false,
            output: None,
            vertex: None,
            signature: Vec::new(),
            unsupported: None,
            meets: false,
            own_op: false,
        }
    }
}

pub(super) fn note_meets() {
    ACTIVE.with_borrow_mut(|a| {
        if let Some(t) = a.as_mut() {
            t.meets = true;
        }
    });
}

pub(super) fn note_op(name: &str, opcode: u32) {
    ACTIVE.with_borrow_mut(|a| {
        let Some(t) = a.as_mut() else { return };
        if t.own_op || t.meets {
            return;
        }
        // Any cross-lane communication, barrier, atomic, or memory/UAV store disqualifies
        // Mesh-as-Vertex-Shader lowering so the shader safely uses classic CS + passthrough VS.
        // Note: `waveReadLaneFirst` (opcode 118) is emitted by GFX10 VGPR->SGPR scalarization of
        // group-uniform values; in `Mode::VertexMeshVs` each vertex reads its own value (`a[0]`).
        if opcode == 118 {
            return;
        }
        let disqualifies = matches!(opcode, 67 | 69 | 70 | 78 | 79 | 80 | 140)
            || name.starts_with("wave")
            || name.starts_with("quad")
            || name.starts_with("barrier")
            || name.starts_with("atomic")
            || name.starts_with("bufferStore")
            || name.starts_with("rawBufferStore")
            || name.starts_with("textureStore")
            || name.starts_with("bufferUpdateCounter");
        if disqualifies {
            #[cfg(test)]
            if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
                eprintln!("  [mesh_vs] meets=true op={name} ({opcode}) mode={:?}", t.mode as u8);
            }
            t.meets = true;
        }
    });
}

thread_local! {
    static ACTIVE: RefCell<Option<Translation>> = const { RefCell::new(None) };
}

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        ACTIVE.replace(None);
    }
}

/// System-value outputs required by the fixed-function rasterizer when no
/// Pixel Shader is bound (`SV_Position` = 3, `SV_ClipDistance` = 6,
/// `SV_CullDistance` = 7).
#[inline]
fn is_depth_only_output(e: &SigElement) -> bool {
    matches!(e.kind, 3 | 6 | 7)
}

/// Computes dense packed DWORD offsets for all output components included in
/// this mode, returning `(slots_per_element, stride_bytes)`.
///
/// Uses `e.cols` (declared width) rather than `e.usage` because `begin()` runs
/// before export lowering sets `e.usage` bits. In `depth_only` mode (`PS == None`),
/// all non-system outputs are pruned so stride drops to 16 bytes (`SV_Position`)
/// plus any clip/cull distances.
fn pack_output_slots(outputs: &[SigElement], depth_only: bool) -> (Vec<[Option<u32>; 4]>, u32) {
    let mut slots = Vec::with_capacity(outputs.len());
    let mut next_dword = 0u32;
    for e in outputs {
        let mut elem_slots = [None; 4];
        if !depth_only || is_depth_only_output(e) {
            for col in 0..usize::from(e.cols.min(4)) {
                elem_slots[col] = Some(next_dword);
                next_dword += 1;
            }
        }
        slots.push(elem_slots);
    }
    (slots, next_dword * 4)
}

/// Stable layout key for a mesh output signature so the runtime can share one
/// passthrough Vertex Shader DXIL across all mesh shaders with identical `OSG1`.
fn signature_layout_key(osg1: &[u8], stride: u32, depth_only: bool) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in osg1 {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= u64::from(stride);
    h = h.wrapping_mul(0x0000_0100_0000_01b3);
    h ^= u64::from(depth_only);
    h.wrapping_mul(0x0000_0100_0000_01b3)
}

/// Always translate from the original container. The native cache never sees
/// the temporary bindings or either emitted program.
pub fn translate(container: &[u8], native: &[u8]) -> Result<Programs, ShaderError> {
    translate_inner(container, native, false)
}

/// Depth-only / shadow-map variant (`PS == None`): prunes all non-system vertex
/// outputs (`SV_Position` / `SV_ClipDistance` / `SV_CullDistance` kept),
/// shrinking ring memory and bandwidth by 6-14x on shadow and Z-prepass draws.
pub fn translate_depth_only(container: &[u8], native: &[u8]) -> Result<Programs, ShaderError> {
    translate_inner(container, native, true)
}

fn translate_inner(container: &[u8], native: &[u8], depth_only: bool) -> Result<Programs, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    let ms = Container::parse(native)?;
    if ms
        .part(FourCC::PSG1)
        .is_some_and(|p| p.data.get(..4) != Some(&[0; 4]))
    {
        return Err(unsupported("per-primitive mesh attributes"));
    }
    if ACTIVE.with_borrow(Option::is_some) {
        return Err(unsupported("nested mesh translation"));
    }

    // Fast path (`LARP_REMONO_MESH_VS`, default ON): lower eligible mesh shaders
    // (no LDS, barrier, wave/quad op, atomic, or memory store) into a minimal
    // index-only Compute pass (16 B group-ID slot, zero vertex writes) + a direct
    // `vs_6_6` Vertex Shader that shades only surviving indexed vertices.
    if mesh_vs_enabled() {
        if let Some(progs) = try_translate_mesh_vs(container, &ms, depth_only)? {
            MESH_VS_LOWERED.fetch_add(1, Ordering::Relaxed);
            return Ok(progs);
        }
        MESH_VS_FALLBACK.fetch_add(1, Ordering::Relaxed);
    }

    ACTIVE.replace(Some(Translation {
        mode: Mode::ComputeClassic,
        depth_only,
        ..Translation::default()
    }));
    let _reset = Reset;
    let mut compute = super::translate(container)?;
    let state = ACTIVE.take().unwrap();
    if let Some(reason) = state.unsupported {
        return Err(unsupported(reason));
    }
    let out = state.output.ok_or_else(|| unsupported("missing mesh output"))?;
    let (final_slots, final_stride) = pack_output_slots(&state.signature, depth_only);
    if final_stride != out.stride || final_slots != out.slots {
        return Err(unsupported("mesh output stride changed during lowering"));
    }
    if !state.signature.iter().any(|s| s.kind == 3) {
        return Err(unsupported("mesh shader has no SV_Position export"));
    }
    let uav_pos = compute
        .root_uavs
        .iter()
        .position(|&s| s == SLOT)
        .ok_or_else(|| unsupported("missing mesh emulation UAV binding"))?;
    let cbv_pos = compute
        .root_cbvs
        .iter()
        .position(|&s| s == SLOT)
        .ok_or_else(|| unsupported("missing mesh emulation CBV binding"))?;
    compute.root_uavs.remove(uav_pos);
    compute.root_cbvs.remove(cbv_pos);
    // Reject if the title itself somehow also used SLOT.
    if compute.root_uavs.contains(&SLOT)
        || compute.root_cbvs.contains(&SLOT)
        || compute.root_srvs.contains(&SLOT)
    {
        return Err(unsupported("mesh emulation slot collision"));
    }
    compute.stage = crate::HwStage::Cs;
    let mut vs_outputs: Vec<SigElement> = if depth_only {
        state.signature.into_iter().filter(is_depth_only_output).collect()
    } else {
        state.signature
    };
    if depth_only {
        let mut row_map: Vec<(u32, u32)> = Vec::new();
        for e in &mut vs_outputs {
            if let Some(old_row) = e.row {
                let new_row = if let Some(&(_, mapped)) = row_map.iter().find(|&&(r, _)| r == old_row) {
                    mapped
                } else {
                    let next = row_map.len() as u32;
                    row_map.push((old_row, next));
                    next
                };
                e.row = Some(new_row);
            }
        }
    }
    let (vs_slots, vs_stride) = pack_output_slots(&vs_outputs, false);
    if vs_stride != out.stride {
        return Err(unsupported("depth-only vertex signature stride mismatch"));
    }
    let vertex = passthrough(vs_outputs, &vs_slots, out.stride);
    let vs = Container::parse(&vertex)?;
    let ms_osg1 = ms.part(FourCC::OSG1).map(|p| p.data);
    let vs_osg1 = vs.part(FourCC::OSG1).map(|p| p.data);
    if !depth_only && vs_osg1 != ms_osg1 {
        return Err(unsupported("mesh and vertex signatures differ"));
    }
    let layout_key = signature_layout_key(vs_osg1.unwrap_or(&[]), out.stride, depth_only);
    Ok(Programs {
        compute,
        vertex,
        vs_host: None,
        group_bytes: IDX_GROUP_BYTES + out.stride * 128,
        layout_key,
    })
}

fn try_translate_mesh_vs(
    container: &[u8],
    ms: &Container<'_>,
    depth_only: bool,
) -> Result<Option<Programs>, ShaderError> {
    // Pass 1: index-only Compute pass (drops vertex attribute stores, writes 16 B group-ID slot).
    ACTIVE.replace(Some(Translation {
        mode: Mode::ComputeMeshVs,
        depth_only,
        ..Translation::default()
    }));
    let mut compute = {
        let _reset = Reset;
        let c = super::translate(container)?;
        let st = ACTIVE.take().unwrap();
        if st.unsupported.is_some() || st.meets || st.output.is_none() {
            #[cfg(test)]
            if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
                eprintln!("  [mesh_vs] pass1 reject: unsup={:?} meets={} out={}", st.unsupported, st.meets, st.output.is_some());
            }
            return Ok(None);
        }
        if !st.signature.iter().any(|s| s.kind == 3) {
            #[cfg(test)]
            if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
                eprintln!("  [mesh_vs] pass1 reject: no SV_Position");
            }
            return Ok(None);
        }
        c
    };
    let Some(uav_pos) = compute.root_uavs.iter().position(|&s| s == SLOT) else {
        return Ok(None);
    };
    let Some(cbv_pos) = compute.root_cbvs.iter().position(|&s| s == SLOT) else {
        return Ok(None);
    };
    compute.root_uavs.remove(uav_pos);
    compute.root_cbvs.remove(cbv_pos);
    if compute.root_uavs.contains(&SLOT)
        || compute.root_cbvs.contains(&SLOT)
        || compute.root_srvs.contains(&SLOT)
    {
        return Ok(None);
    }
    compute.stage = crate::HwStage::Cs;

    // Pass 2: direct `vs_6_6` Vertex Shader pass (reads original group ID from `t240`).
    ACTIVE.replace(Some(Translation {
        mode: Mode::VertexMeshVs,
        depth_only,
        ..Translation::default()
    }));
    let mut vs_host = {
        let _reset = Reset;
        let v = match super::translate(container) {
            Ok(v) => v,
            Err(_e) => {
                #[cfg(test)]
                if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
                    eprintln!("  [mesh_vs] pass2 translate err: {_e}");
                }
                return Ok(None);
            }
        };
        let st = ACTIVE.take().unwrap();
        if st.unsupported.is_some() || st.meets || st.vertex.is_none() {
            #[cfg(test)]
            if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
                eprintln!("  [mesh_vs] pass2 reject: unsup={:?} meets={} vtx={}", st.unsupported, st.meets, st.vertex.is_some());
            }
            return Ok(None);
        }
        v
    };
    let Some(srv_pos) = vs_host.root_srvs.iter().position(|&s| s == SLOT) else {
        #[cfg(test)]
        if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
            eprintln!("  [mesh_vs] pass2 reject: missing SLOT srv");
        }
        return Ok(None);
    };
    vs_host.root_srvs.remove(srv_pos);
    // Reject if the vertex shader has UAVs (not universally legal in VS across older tiers) or SLOT collision.
    if !vs_host.root_uavs.is_empty()
        || vs_host.root_srvs.contains(&SLOT)
        || vs_host.root_cbvs.contains(&SLOT)
    {
        #[cfg(test)]
        if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
            eprintln!("  [mesh_vs] pass2 reject: uavs={:?} srvs={:?}", vs_host.root_uavs, vs_host.root_srvs);
        }
        return Ok(None);
    }
    let Ok(vs_parsed) = Container::parse(&vs_host.dxil) else {
        return Ok(None);
    };
    let ms_osg1 = ms.part(FourCC::OSG1).map(|p| p.data);
    let vs_osg1 = vs_parsed.part(FourCC::OSG1).map(|p| p.data);
    if !depth_only && vs_osg1 != ms_osg1 {
        #[cfg(test)]
        if std::env::var_os("LARP_MESH_VS_TRACE").is_some() {
            eprintln!("  [mesh_vs] pass2 reject: OSG1 mismatch (ms={} vs={})", ms_osg1.map_or(0, |d| d.len()), vs_osg1.map_or(0, |d| d.len()));
        }
        return Ok(None);
    }
    vs_host.stage = crate::HwStage::Vs;
    let vertex = vs_host.dxil.clone();
    Ok(Some(Programs {
        compute,
        vertex,
        vs_host: Some(vs_host),
        group_bytes: MESH_VS_GROUP_BYTES,
        layout_key: 0,
    }))
}

fn scale(s: &mut Shader, b: usize, value: V, factor: u32) -> V {
    let n = s.m.i32(factor);
    s.m.bin(b, Bin::Mul, value, n)
}

fn plus(s: &mut Shader, b: usize, value: V, offset: u32) -> V {
    let n = s.m.i32(offset);
    s.m.bin(b, Bin::Add, value, n)
}

fn with_own_op<R>(f: impl FnOnce() -> R) -> R {
    ACTIVE.with_borrow_mut(|a| {
        if let Some(t) = a.as_mut() {
            t.own_op = true;
        }
    });
    let r = f();
    ACTIVE.with_borrow_mut(|a| {
        if let Some(t) = a.as_mut() {
            t.own_op = false;
        }
    });
    r
}

fn store(s: &mut Shader, b: usize, h: V, address: V, value: V) -> V {
    let u = s.m.undef(s.t.i32);
    let args = [h, address, u, value, u, u, u, s.m.i8(1), s.m.i32(4)];
    with_own_op(|| s.op(b, "rawBufferStore.i32", Attr::NoUnwind, s.t.void, 140, &args))
}

fn store3(s: &mut Shader, b: usize, h: V, address: V, v0: V, v1: V, v2: V) -> V {
    let u = s.m.undef(s.t.i32);
    let args = [h, address, u, v0, v1, v2, u, s.m.i8(7), s.m.i32(4)];
    with_own_op(|| s.op(b, "rawBufferStore.i32", Attr::NoUnwind, s.t.void, 140, &args))
}

pub(super) fn begin(s: &mut Shader) -> Result<(), &'static str> {
    let Some((mode, depth_only)) = ACTIVE.with_borrow(|a| a.as_ref().map(|t| (t.mode, t.depth_only))) else {
        return Ok(());
    };
    let mesh = s.mesh.ok_or("not a mesh shader")?;
    if s.threads != Some([128, 1, 1])
        || mesh.max_vertices != 128
        || mesh.max_primitives != 128
        || mesh.topology != 2
        || !s.prims.is_empty()
        || !s.inputs.is_empty()
    {
        return Err("unsupported mesh layout");
    }

    if mode == Mode::VertexMeshVs {
        let mut id_map = Vec::with_capacity(s.outputs.len());
        let mut next_id = 0u32;
        for e in &s.outputs {
            if !depth_only || is_depth_only_output(e) {
                id_map.push(Some(next_id));
                next_id += 1;
            } else {
                id_map.push(None);
            }
        }
        s.inputs.push(SigElement {
            name: "SV_VertexID".into(),
            index: 0,
            kind: 1,
            comp: 5,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 1,
            usage: 1,
            half: false,
        });
        let b = s.entry;
        let h = s.root_srv_handle(SLOT);
        let zero = s.m.i32(0);
        let vid = with_own_op(|| {
            let args = [zero, zero, s.m.i8(0), s.m.undef(s.t.i32)];
            s.op(b, "loadInput.i32", Attr::ReadNone, s.t.i32, 4, &args)
        });
        let seven = s.m.i32(7);
        let four = s.m.i32(4);
        let mask127 = s.m.i32(127);
        let slot = s.m.bin(b, Bin::LShr, vid, seven);
        let lane = s.m.bin(b, Bin::And, vid, mask127);
        let slot_off = s.m.bin(b, Bin::Shl, slot, four);
        let original = with_own_op(|| load(s, b, h, slot_off));
        ACTIVE.with_borrow_mut(|a| {
            a.as_mut().unwrap().vertex = Some(VertexOutput {
                lane,
                original,
                id_map,
            });
        });
        return Ok(());
    }

    let (slots, stride) = pack_output_slots(&s.outputs, depth_only);
    if !(16..=512).contains(&stride) {
        return Err("unsupported mesh stride");
    }
    let b = s.entry;
    let handle = s.root_uav_handle(SLOT);
    let cb = s.root_cbv_handle(SLOT);
    let zero = s.m.i32(0);
    let constants = with_own_op(|| {
        s.op(b, "cbufferLoadLegacy.i32", Attr::ReadOnly, s.t.cbuf_ret, 59, &[cb, zero])
    });
    let first = s.m.extract(b, constants, 0);
    let limit_cb = s.m.extract(b, constants, 1);
    let vtx_base_cb = s.m.extract(b, constants, 2);
    // Optional GPU-packed arena metadata byte offset in `b240[3]`:
    // - `0`: direct / fixed-window mode (`u240` points at window start, `b240[1..2]` hold `limit`/`vtx_base`).
    // - `!= 0`: 1-arg GPU-packed mode (`u240` points at slab base, `u240[meta_off]` holds `{win_off, limit, vtx_base}`).
    let meta_off = s.m.extract(b, constants, 3);
    let is_packed = s.m.cmp(b, pred::NE, meta_off, zero);
    let meta = with_own_op(|| load_vec(s, b, handle, meta_off, 4));
    let p_win_off = s.m.extract(b, meta, 0);
    let p_limit = s.m.extract(b, meta, 1);
    let p_vtx_base = s.m.extract(b, meta, 2);
    let p_vtx_id_base = s.m.extract(b, meta, 3);
    let win_off = s.m.select(b, is_packed, p_win_off, zero);
    let limit = s.m.select(b, is_packed, p_limit, limit_cb);
    let vtx_base = s.m.select(b, is_packed, p_vtx_base, vtx_base_cb);
    let vtx_id_base = s.m.select(b, is_packed, p_vtx_id_base, zero);
    // The raw group id addresses the current window; the title sees its
    // original group number even when a large dispatch is split.
    // `ACTIVE.output` is `None` here so `groupId.i32` is emitted directly without recursing.
    ACTIVE.with_borrow_mut(|a| {
        if let Some(t) = a.as_mut() {
            t.output = None;
        }
    });
    let id = with_own_op(|| s.op(b, "groupId.i32", Attr::ReadNone, s.t.i32, 94, &[zero]));
    // Defense-in-depth bounds clamp: any out-of-range group ID is redirected into
    // the trailing trash group at index `limit`, preventing VRAM corruption or TDR.
    let in_bounds = s.m.cmp(b, pred::IULT, id, limit);
    let safe_id = s.m.select(b, in_bounds, id, limit);
    let idx_group_rel = scale(s, b, safe_id, IDX_GROUP_BYTES);
    let idx_group = s.m.bin(b, Bin::Add, win_off, idx_group_rel);
    let vtx_group_rel = if mode == Mode::ComputeMeshVs {
        let four = s.m.i32(4);
        s.m.bin(b, Bin::Shl, safe_id, four)
    } else {
        scale(s, b, safe_id, stride * 128)
    };
    let vtx_group = s.m.bin(b, Bin::Add, vtx_base, vtx_group_rel);
    let seven = s.m.i32(7);
    let local_vtx_base = s.m.bin(b, Bin::Shl, safe_id, seven);
    // Bake `vtx_id_base` (`(vtx_base / g_vtx) * 128`, always a multiple of 128)
    // directly into emitted indices because D3D12 `SV_VertexID` does NOT add
    // `BaseVertexLocation` on `DrawIndexedInstanced`.
    let group_vtx_base = s.m.bin(b, Bin::Add, vtx_id_base, local_vtx_base);
    let original = s.m.bin(b, Bin::Add, id, first);
    let lane = with_own_op(|| {
        s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, s.t.i32, 96, &[])
    });
    let idx_off = scale(s, b, lane, 12);
    let idx_at = s.m.bin(b, Bin::Add, idx_group, idx_off);
    // Every lane owns exactly one primitive. Pre-clear its 3 R32_UINT indices to
    // `(0, 0, 0)` (degenerate sentinel discarded by IA with zero VS work), even
    // for groups that exit early before reaching `setMeshOutputCounts`.
    store3(s, b, handle, idx_at, zero, zero, zero);
    if mode == Mode::ComputeMeshVs {
        // Store this group's original group ID at `vtx_group + 0` (lane 0);
        // other lanes write harmlessly to the unused `+4` scratch dword inside the 16 B slot.
        let four = s.m.i32(4);
        let is_lane0 = s.m.cmp(b, pred::EQ, lane, zero);
        let scratch_off = s.m.select(b, is_lane0, zero, four);
        let id_at = s.m.bin(b, Bin::Add, vtx_group, scratch_off);
        store(s, b, handle, id_at, original);
    }
    ACTIVE.with_borrow_mut(|a| {
        a.as_mut().unwrap().output = Some(Output {
            idx_group,
            vtx_group,
            group_vtx_base,
            original,
            handle,
            stride,
            slots,
        });
    });
    Ok(())
}

pub(super) fn export(s: &mut Shader, b: usize, op: u32, a: &[V]) -> Option<V> {
    let mode = ACTIVE.with_borrow(|st| st.as_ref().map(|t| t.mode))?;
    let zero = s.m.i32(0);

    if mode == Mode::VertexMeshVs {
        let (lane, original) = ACTIVE.with_borrow(|st| {
            let v = st.as_ref()?.vertex.as_ref()?;
            Some((v.lane, v.original))
        })?;
        return match op {
            94 => match s.m.int_value(a[0]) {
                Some(0) => Some(original),
                Some(1 | 2) => Some(zero),
                _ => None,
            },
            95 => match s.m.int_value(a[0]) {
                Some(0) => Some(lane),
                Some(1 | 2) => Some(zero),
                _ => None,
            },
            96 => Some(lane),
            // In Mesh-as-VS, a host VS wave mixes vertices from different mesh groups;
            // GFX10 `v_readfirstlane_b32` (opcode 118) scalarizes group-uniform values,
            // so each vertex reads its own value directly.
            118 => Some(a[0]),
            93 => match s.m.int_value(a[0]) {
                Some(0) => {
                    let seven = s.m.i32(7);
                    let base = s.m.bin(b, Bin::Shl, original, seven);
                    Some(s.m.bin(b, Bin::Or, base, lane))
                }
                Some(1 | 2) => Some(zero),
                _ => None,
            },
            168 | 169 => Some(zero),
            171 => {
                let id = s.m.int_value(a[0])? as usize;
                let mapped = ACTIVE.with_borrow(|st| {
                    st.as_ref()?.vertex.as_ref()?.id_map.get(id).copied().flatten()
                });
                let Some(new_id) = mapped else {
                    return Some(zero);
                };
                let is_f32 = s.m.type_of(a[3]) == s.t.f32;
                let name = if is_f32 { "storeOutput.f32" } else { "storeOutput.i32" };
                let args = [s.m.i32(new_id), a[1], a[2], a[3]];
                Some(with_own_op(|| s.op(b, name, Attr::NoUnwind, s.t.void, 5, &args)))
            }
            172 => {
                ACTIVE.with_borrow_mut(|st| {
                    if let Some(t) = st.as_mut() {
                        t.unsupported = Some("per-primitive mesh outputs (storePrimitiveOutput)");
                    }
                });
                Some(zero)
            }
            _ => None,
        };
    }

    let (idx_group, vtx_group, group_vtx_base, original, handle) = ACTIVE.with_borrow(|st| {
        let out = st.as_ref()?.output.as_ref()?;
        Some((
            out.idx_group,
            out.vtx_group,
            out.group_vtx_base,
            out.original,
            out.handle,
        ))
    })?;
    match op {
        94 if s.m.int_value(a[0]) == Some(0) => Some(original),
        // The original lowerer already bounds stores and checks indices
        // against the exact counts. Unwritten triangles remain `(0, 0, 0)`.
        168 => Some(zero),
        169 => {
            // `mesh_pre_cull` emits `(lane, 0, 0, 0)` at entry right after `begin()`
            // already zeroed all 128 primitives to `(0, 0, 0)` — elide the duplicate write.
            let all_const_zero = a[1..=3].iter().all(|&v| s.m.int_value(v) == Some(0));
            if all_const_zero && b == s.entry {
                return Some(zero);
            }
            let mask127 = s.m.i32(127);
            let prim = s.m.bin(b, Bin::And, a[0], mask127);
            let offset = scale(s, b, prim, 12);
            let at = s.m.bin(b, Bin::Add, idx_group, offset);
            if all_const_zero {
                return Some(store3(s, b, handle, at, zero, zero, zero));
            }
            let c0 = s.m.bin(b, Bin::And, a[1], mask127);
            let c1 = s.m.bin(b, Bin::And, a[2], mask127);
            let c2 = s.m.bin(b, Bin::And, a[3], mask127);
            // Dynamically culled triangles pass `(0, 0, 0)`: map them to global vertex 0
            // so the IA discards them via cached vertex 0 without running VS per group.
            let any = s.m.bin(b, Bin::Or, c0, c1);
            let any = s.m.bin(b, Bin::Or, any, c2);
            let is_culled = s.m.cmp(b, pred::EQ, any, zero);
            let vbase = s.m.select(b, is_culled, zero, group_vtx_base);
            let i0 = s.m.bin(b, Bin::Or, vbase, c0);
            let i1 = s.m.bin(b, Bin::Or, vbase, c1);
            let i2 = s.m.bin(b, Bin::Or, vbase, c2);
            Some(store3(s, b, handle, at, i0, i1, i2))
        }
        171 => {
            if mode == Mode::ComputeMeshVs {
                // Index-only CS pass: drop vertex attribute writes so LLVM DCE strips
                // vertex shading from CS; the direct `vs_6_6` pass computes them on demand.
                return Some(zero);
            }
            let id = s.m.int_value(a[0])? as usize;
            let col = s.m.int_value(a[2])? as usize;
            let slot = ACTIVE.with_borrow(|st| {
                st.as_ref()?
                    .output
                    .as_ref()?
                    .slots
                    .get(id)
                    .and_then(|arr| arr.get(col).copied().flatten())
            });
            let Some(slot) = slot else {
                // Pruned output (depth-only mode): drop the store so LLVM DCEs its inputs too.
                return Some(zero);
            };
            // SoA layout: `vtx_group + slot * 512 + (vtx & 127) * 4` coalesces 32 adjacent
            // vertex stores across a wave into a single 128-byte cache-line transaction.
            let mask127 = s.m.i32(127);
            let two = s.m.i32(2);
            let vtx = s.m.bin(b, Bin::And, a[4], mask127);
            let vtx_off = s.m.bin(b, Bin::Shl, vtx, two);
            let slot_base = plus(s, b, vtx_group, slot * 512);
            let at = s.m.bin(b, Bin::Add, slot_base, vtx_off);
            let word = if s.m.type_of(a[3]) == s.t.i32 {
                a[3]
            } else {
                s.m.cast(b, Cast::Bitcast, a[3], s.t.i32)
            };
            Some(store(s, b, handle, at, word))
        }
        172 => {
            ACTIVE.with_borrow_mut(|st| {
                if let Some(t) = st.as_mut() {
                    t.unsupported = Some("per-primitive mesh outputs (storePrimitiveOutput)");
                }
            });
            Some(zero)
        }
        _ => None,
    }
}

/// The wave size the emulated compute shader requires when it uses no wave
/// operations (so its result cannot depend on the width): `LARP_MESH_EMU_WAVE`
/// (`32`, `64`, or `default` for the driver's choice). A 128-thread group
/// fills whole waves of either width. On Wave64-only GPUs (AMD Polaris / Vega,
/// `WaveLaneCountMin >= 64`), defaults to `64` so D3D12 never refuses the PSO.
pub(super) fn compute_wave_size() -> Option<u32> {
    match std::env::var("LARP_MESH_EMU_WAVE").ok().as_deref().map(str::trim) {
        Some("64") => Some(64),
        Some("32") => Some(32),
        Some("default" | "0" | "off") => None,
        _ => {
            if host_min_wave() >= 64 {
                Some(64)
            } else {
                Some(32)
            }
        }
    }
}

pub(super) fn finish(s: &mut Shader) -> bool {
    ACTIVE.with_borrow_mut(|a| {
        let Some(state) = a else { return false };
        if state.mode == Mode::VertexMeshVs {
            if state.depth_only {
                let mut kept: Vec<SigElement> = s
                    .outputs
                    .drain(..)
                    .filter(is_depth_only_output)
                    .collect();
                let mut row_map: Vec<(u32, u32)> = Vec::new();
                for e in &mut kept {
                    if let Some(old_row) = e.row {
                        let new_row = if let Some(&(_, mapped)) = row_map.iter().find(|&&(r, _)| r == old_row) {
                            mapped
                        } else {
                            let next = row_map.len() as u32;
                            row_map.push((old_row, next));
                            next
                        };
                        e.row = Some(new_row);
                    }
                }
                s.outputs = kept;
            }
            s.mesh = None;
            s.threads = None;
            s.wave_size = None;
            return true;
        }
        state.signature = std::mem::take(&mut s.outputs);
        s.mesh = None;
        true
    })
}

fn load(s: &mut Shader, b: usize, h: V, address: V) -> V {
    let r = load_vec(s, b, h, address, 1);
    s.m.extract(b, r, 0)
}

/// Vectorized 1..=4 DWORD raw buffer load (`mask` = `1, 3, 7, 15`), coalescing
/// vertex attribute fetches into 128-bit memory transactions on the GPU.
fn load_vec(s: &mut Shader, b: usize, h: V, address: V, count: u8) -> V {
    debug_assert!((1..=4).contains(&count));
    let mask = (1u8 << count) - 1;
    let args = [h, address, s.m.undef(s.t.i32), s.m.i8(mask), s.m.i32(4)];
    let ret = s.m.named_struct("dx.types.ResRet.i32", vec![s.t.i32; 5]);
    s.op(b, "rawBufferLoad.i32", Attr::ReadOnly, ret, 139, &args)
}

/// Synthesizes a minimal valid Passthrough Vertex Shader (`SV_Position` +
/// `TEXCOORD0.xy`, stride 24 bytes) for D3D12 PSO smoke testing without
/// requiring an external shader cache.
pub fn passthrough_smoke_vs() -> Vec<u8> {
    let outputs = vec![
        SigElement {
            name: "SV_Position".into(),
            index: 0,
            kind: 3,
            comp: 9,
            interp: 4,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 0xf,
            half: false,
        },
        SigElement {
            name: "TEXCOORD".into(),
            index: 0,
            kind: 0,
            comp: 9,
            interp: 2,
            row: Some(1),
            col: 0,
            cols: 2,
            usage: 0x3,
            half: false,
        },
    ];
    let (slots, stride) = pack_output_slots(&outputs, false);
    passthrough(outputs, &slots, stride)
}

fn passthrough(outputs: Vec<SigElement>, slots: &[[Option<u32>; 4]], stride: u32) -> Vec<u8> {
    let mut s = Shader::new(false);
    s.inputs.push(SigElement {
        name: "SV_VertexID".into(),
        index: 0,
        kind: 1,
        comp: 5,
        interp: 0,
        row: Some(0),
        col: 0,
        cols: 1,
        usage: 1,
        half: false,
    });
    let b = s.entry;
    let h = s.root_srv_handle(SLOT);
    let zero = s.m.i32(0);
    let args = [zero, zero, s.m.i8(0), s.m.undef(s.t.i32)];
    let id = s.op(b, "loadInput.i32", Attr::ReadNone, s.t.i32, 4, &args);
    // Indexed draw passes `SV_VertexID = group * 128 + vtx` directly from the IA,
    // enabling hardware post-transform vertex cache reuse across shared meshlet
    // vertices and eliminating UDiv/3, index loads, and per-corner empty branching.
    let seven = s.m.i32(7);
    let mask127 = s.m.i32(127);
    let two = s.m.i32(2);
    let group = s.m.bin(b, Bin::LShr, id, seven);
    let vtx = s.m.bin(b, Bin::And, id, mask127);
    let group_base = scale(&mut s, b, group, stride * 128);
    let vtx_off = s.m.bin(b, Bin::Shl, vtx, two);
    let base = s.m.bin(b, Bin::Add, group_base, vtx_off);

    for (i, e) in outputs.iter().enumerate() {
        let Some(elem_slots) = slots.get(i) else { continue };
        for col in 0..e.cols.min(4) {
            if e.usage & (1 << col) == 0 {
                continue;
            }
            let Some(slot) = elem_slots[usize::from(col)] else { continue };
            let at = plus(&mut s, b, base, slot * 512);
            let word = load(&mut s, b, h, at);
            let (name, value) = if e.comp == 9 {
                ("storeOutput.f32", s.m.cast(b, Cast::Bitcast, word, s.t.f32))
            } else {
                ("storeOutput.i32", word)
            };
            let args = [s.m.i32(i as u32), zero, s.m.i8(col), value];
            s.op(b, name, Attr::NoUnwind, s.t.void, 5, &args);
        }
    }
    s.outputs = outputs;
    s.m.terminate(b, Term::Ret);
    s.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_vs_validates_with_dxil_validator() {
        let outputs = vec![
            SigElement {
                name: "SV_Position".into(),
                index: 0,
                kind: 3,
                comp: 9,
                interp: 1,
                row: Some(0),
                col: 0,
                cols: 4,
                usage: 0b1111,
                half: false,
            },
            SigElement {
                name: "TEXCOORD".into(),
                index: 0,
                kind: 0,
                comp: 9,
                interp: 2,
                row: Some(1),
                col: 0,
                cols: 2,
                usage: 0b0011,
                half: false,
            },
            SigElement {
                name: "SV_ClipDistance".into(),
                index: 0,
                kind: 6,
                comp: 9,
                interp: 2,
                row: Some(2),
                col: 0,
                cols: 2,
                usage: 0b0011,
                half: false,
            },
            SigElement {
                name: "COLOR".into(),
                index: 0,
                kind: 0,
                comp: 5,
                interp: 1,
                row: Some(3),
                col: 0,
                cols: 1,
                usage: 0b0001,
                half: false,
            },
        ];
        let (slots, stride) = pack_output_slots(&outputs, false);
        let mut vs = passthrough(outputs, &slots, stride);
        let parsed = Container::parse(&vs).expect("valid DXBC container");
        assert!(parsed.part(FourCC::OSG1).is_some());
        assert!(parsed.part(FourCC::ISG1).is_some());
        assert!(parsed.part(FourCC::PSG1).is_none());
        if let Ok(mut v) =
            super::super::validator::Validator::load(super::super::validator::Validator::default_path().as_deref())
        {
            v.validate(&mut vs).expect("passthrough VS DXIL validation failed");
        }
    }

    #[test]
    fn wave64_only_host_selects_wave64_for_emulated_compute() {
        let prev = host_min_wave();
        set_host_min_wave(64);
        assert_eq!(compute_wave_size(), Some(64));
        if std::env::var_os("LARP_REMONO_MESH_VS").is_none() {
            assert!(mesh_vs_enabled(), "auto mode should enable Mesh-as-VS on Wave64-only Polaris/Vega hosts");
        }
        set_host_min_wave(32);
        assert_eq!(compute_wave_size(), Some(32));
        if std::env::var_os("LARP_REMONO_MESH_VS").is_none() {
            assert!(!mesh_vs_enabled(), "auto mode should keep Classic on Wave32 RDNA1/Pascal hosts");
        }
        set_host_min_wave(prev);
    }

    #[test]
    fn translates_and_validates_real_mesh_shaders_when_cache_present() {
        let Some(bin_path) = std::env::var_os("LARP_TEST_CREATED_SHADERS").map(std::path::PathBuf::from) else {
            return;
        };
        if !bin_path.is_file() {
            return;
        }
        let data = std::fs::read(&bin_path).expect("read created-shaders.bin");
        assert!(data.len() >= 8 && &data[..8] == b"VICPSHD1");
        let mut validator = super::super::validator::Validator::load(
            super::super::validator::Validator::default_path().as_deref(),
        )
        .ok();
        let limit: usize = std::env::var("LARP_MESH_EMU_TEST_LIMIT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(120);

        let mut i = 8usize;
        let mut tested = 0usize;
        let mut min_group = u32::MAX;
        let mut max_group = 0u32;
        let mut unique_layouts = std::collections::HashSet::new();
        while i + 4 <= data.len() && tested < limit {
            let len = u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
            i += 4;
            if len == 0 || i + len > data.len() {
                break;
            }
            let body = &data[i..i + len];
            i += len;
            let Ok(native_hs) = super::super::translate(body) else {
                continue;
            };
            if native_hs.stage != crate::HwStage::Ms {
                continue;
            }
            let mut progs = translate(body, &native_hs.dxil)
                .unwrap_or_else(|e| panic!("mesh_emu::translate failed on mesh #{tested}: {e}"));
            assert_eq!(progs.compute.stage, crate::HwStage::Cs);
            assert_eq!(progs.compute.user_data, native_hs.user_data);
            assert_eq!(progs.compute.root_srvs, native_hs.root_srvs);
            assert_eq!(progs.compute.root_uavs, native_hs.root_uavs);
            assert_eq!(progs.compute.root_cbvs, native_hs.root_cbvs);
            assert_eq!(progs.compute.samplers, native_hs.samplers);
            assert_eq!(progs.compute.static_samplers, native_hs.static_samplers);
            // Verify native translation afterwards is byte-for-byte identical (no thread-local leak!).
            let native_after = super::super::translate(body).expect("re-translate native");
            assert_eq!(native_after.dxil, native_hs.dxil, "native DXIL changed after mesh_emu::translate");

            if let Some(ref mut v) = validator {
                v.validate(&mut progs.compute.dxil)
                    .unwrap_or_else(|e| panic!("emulated CS DXIL invalid on mesh #{tested}: {e}"));
                v.validate(&mut progs.vertex)
                    .unwrap_or_else(|e| panic!("emulated VS DXIL invalid on mesh #{tested}: {e}"));
            }
            // Validate depth-only variant (PS == None) shrinks group_bytes and passes DXIL validator.
            let mut depth = translate_depth_only(body, &native_hs.dxil)
                .unwrap_or_else(|e| panic!("mesh_emu::translate_depth_only failed on mesh #{tested}: {e}"));
            assert!(
                depth.group_bytes <= progs.group_bytes,
                "depth-only group_bytes ({}) exceeded full ({}) on mesh #{tested}",
                depth.group_bytes,
                progs.group_bytes
            );
            assert_eq!(depth.compute.stage, crate::HwStage::Cs);
            if let Some(ref mut v) = validator {
                v.validate(&mut depth.compute.dxil)
                    .unwrap_or_else(|e| panic!("depth-only CS DXIL invalid on mesh #{tested}: {e}"));
                v.validate(&mut depth.vertex)
                    .unwrap_or_else(|e| panic!("depth-only VS DXIL invalid on mesh #{tested}: {e}"));
            }
            min_group = min_group.min(progs.group_bytes);
            max_group = max_group.max(progs.group_bytes);
            unique_layouts.insert(progs.layout_key);
            tested += 1;
        }
        assert!(tested > 0, "expected at least one real mesh shader in created-shaders.bin");
        eprintln!(
            "mesh_emu validated {tested} real mesh shaders (CS + VS DXIL via dxil.dll): group_bytes {min_group}..={max_group}, unique VS layouts = {}",
            unique_layouts.len()
        );
    }
}
