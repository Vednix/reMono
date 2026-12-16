//! Native Rust multi-phase shader & PSO catalog predictor (zero Python / external script dependencies).
//!
//! Reads observed pipeline catalogs (`created-pipelines.bin`, `created-shaders.bin`,
//! `quad-pipelines.txt`) and the local `shaders.rpf` archive (SGD5 containers + PS09 tables)
//! to synthesize up to 10 phases of pre-compilation candidates for `reMono.exe warm-pipelines`.
//!
//! Includes canonical D3D12 state padding normalization, exact Rust-parity `GraphicsState::describe()`
//! + `key_of()` hashing, PS09 exact `(MS+PS, VS+PS, MS-only, VS-only)` extraction, `(0,)` Vertex-only
//! transitions, and full standalone clean-install support when no prior gameplay catalog exists.

use anyhow::{Context, Result};
use flate2::{Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

const TAG_PSOS: &[u8; 8] = b"VICPSOS1";
const TAG_SHADERS: &[u8; 8] = b"VICPSHD1";
const PS09_MAGIC: &[u8; 4] = b"PS\0\x09";
const MARKER_SGD5: [u8; 4] = 0x000D_DCE7u32.to_le_bytes();

const PAGE_BYTES: usize = 65_536;
const MAX_SHADER_BYTES: usize = 64 << 20;
const MAX_PS09_BYTES: usize = 512 << 20;
const MAX_PIPELINE_RECORD_BYTES: usize = 1 << 20;
const MISSING_IDX: u32 = 0xFFFF_FFFF;
const PHASE10_MAX_RECORDS: usize = 20_000;

const STAGES: [&str; 8] = [
    "vertex",
    "pixel",
    "domain",
    "hull",
    "geometry",
    "compute",
    "amplification",
    "mesh",
];

#[derive(Debug, Clone, Default)]
pub struct CatalogBuildReport {
    pub pipelines_written: usize,
    pub shaders_written: usize,
    pub quads_written: usize,
    pub seed_count: usize,
    pub ps09_ms_pairs: usize,
    pub ps09_vs_pairs: usize,
    pub ps09_ms_only: usize,
    pub ps09_vs_only: usize,
    pub phase_counts: Vec<(&'static str, usize)>,
}

type ShaderHashLe = [u8; 8];
type StageShader = (u8, ShaderHashLe);
type ShaderGroup = Vec<StageShader>;
type CanonStateKey = Vec<u8>;

fn pc_fmt(fmt: u32) -> u32 {
    match fmt {
        118 => 45,
        119 => 46,
        120 => 47,
        other => other,
    }
}

fn pc_fmt_i32(fmt: i32) -> i32 {
    match fmt {
        118 => 45,
        119 => 46,
        120 => 47,
        other => other,
    }
}

fn stand_in_fmt(fmt: i32) -> i32 {
    let f = pc_fmt_i32(fmt);
    match f {
        86 | 115 => 28,
        67 => 10,
        other => other,
    }
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let slice = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_i32_le(buf: &[u8], off: usize) -> Option<i32> {
    read_u32_le(buf, off).map(|v| v as i32)
}

#[inline]
fn read_f32_le(buf: &[u8], off: usize) -> Option<f32> {
    read_u32_le(buf, off).map(f32::from_bits)
}

#[inline]
fn align16(v: usize) -> usize {
    (v + 15) & !15
}

/// Little-endian u64 bytes matching `u64::from_str_radix(&blake3_hex[..16], 16).to_le_bytes()`.
pub fn blake3_short16_le(data: &[u8]) -> ShaderHashLe {
    let hash = blake3::hash(data);
    let b = hash.as_bytes();
    let val = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    val.to_le_bytes()
}

fn iter_framed_records<F>(path: &Path, tag: &[u8; 8], max_size: usize, mut on_record: F)
where
    F: FnMut(Vec<u8>),
{
    let Ok(mut f) = File::open(path) else {
        return;
    };
    let mut magic = [0u8; 8];
    if f.read_exact(&mut magic).is_err() || &magic != tag {
        return;
    }
    let mut hdr = [0u8; 4];
    loop {
        if f.read_exact(&mut hdr).is_err() {
            break;
        }
        let size = u32::from_le_bytes(hdr) as usize;
        if size == 0 || size > max_size {
            break;
        }
        let mut buf = vec![0u8; size];
        if f.read_exact(&mut buf).is_err() {
            break;
        }
        on_record(buf);
    }
}

fn decode_subobjects(state_bytes: &[u8]) -> Vec<(u32, &[u8])> {
    if state_bytes.first().copied() != Some(1) {
        return Vec::new();
    }
    let mut off = 1usize;
    let mut out = Vec::new();
    let n = state_bytes.len();
    while off + 8 <= n {
        let kind = read_u32_le(state_bytes, off).unwrap();
        let len = read_u32_le(state_bytes, off + 4).unwrap() as usize;
        off += 8;
        if off + len > n {
            break;
        }
        out.push((kind, &state_bytes[off..off + len]));
        off += len;
    }
    out
}

/// Zero uninitialized D3D12 struct padding in BLEND (8), RASTERIZER/DEPTH_STENCIL (11), and DEPTH_STENCIL1 (21).
pub fn normalize_state_bytes(state_bytes: &[u8]) -> Vec<u8> {
    if state_bytes.first().copied() != Some(1) {
        return state_bytes.to_vec();
    }
    let mut out = Vec::with_capacity(state_bytes.len());
    out.push(1u8);
    for (kind, d) in decode_subobjects(state_bytes) {
        let mut buf = d.to_vec();
        if kind == 8 && buf.len() >= 328 {
            for i in 0..8 {
                let base = 8 + i * 40;
                buf[base + 37] = 0;
                buf[base + 38] = 0;
                buf[base + 39] = 0;
            }
        } else if kind == 21 && buf.len() >= 56 {
            buf[18] = 0;
            buf[19] = 0;
            if buf.len() >= 60 {
                buf[56..60].fill(0);
            }
        } else if kind == 11 && buf.len() >= 52 {
            buf[18] = 0;
            buf[19] = 0;
        }
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(buf.len() as u32).to_le_bytes());
        out.extend_from_slice(&buf);
    }
    out
}

/// Compact canonical state key (identical semantics to Python `canonical_state_key`).
pub fn canonical_state_key(state_bytes: &[u8]) -> CanonStateKey {
    if state_bytes.first().copied() != Some(1) {
        return state_bytes.to_vec();
    }
    let mut out = Vec::with_capacity(state_bytes.len());
    out.push(1u8);
    for (kind, d) in decode_subobjects(state_bytes) {
        out.extend_from_slice(&kind.to_le_bytes());
        if kind == 8 && d.len() >= 328 {
            // 8 bytes header + 8 * 37 bytes RTBlend (excluding 3-byte pad per RT)
            out.extend_from_slice(&(8 + 8 * 37u32).to_le_bytes());
            out.extend_from_slice(&d[0..8]);
            for i in 0..8 {
                let base = 8 + i * 40;
                out.extend_from_slice(&d[base..base + 37]);
            }
        } else if kind == 21 && d.len() >= 56 {
            // 18 bytes + 36 bytes (skipping [18..20] pad and any trailing >56 pad)
            out.extend_from_slice(&54u32.to_le_bytes());
            out.extend_from_slice(&d[0..18]);
            out.extend_from_slice(&d[20..56]);
        } else if kind == 11 && d.len() >= 52 {
            // 18 bytes + 32 bytes (skipping [18..20] pad)
            out.extend_from_slice(&50u32.to_le_bytes());
            out.extend_from_slice(&d[0..18]);
            out.extend_from_slice(&d[20..52]);
        } else if kind == 10 && d.len() >= 44 {
            out.extend_from_slice(&44u32.to_le_bytes());
            out.extend_from_slice(&d[0..44]);
        } else {
            out.extend_from_slice(&(d.len() as u32).to_le_bytes());
            out.extend_from_slice(d);
        }
    }
    out
}

/// Default valid graphics state stream used only on brand-new installs with zero prior gameplay catalog.
fn fallback_default_graphics_state(with_color_rt: bool) -> Vec<u8> {
    let mut out = vec![1u8];
    // kind 14: primitive topology = 3 (TRIANGLE)
    out.extend_from_slice(&14u32.to_le_bytes());
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&3i32.to_le_bytes());
    // kind 15: RTFormats ([8 x i32], NumRenderTargets: u32)
    out.extend_from_slice(&15u32.to_le_bytes());
    out.extend_from_slice(&36u32.to_le_bytes());
    let rt0 = if with_color_rt { 28i32 } else { 0i32 };
    out.extend_from_slice(&rt0.to_le_bytes());
    for _ in 1..8 {
        out.extend_from_slice(&0i32.to_le_bytes());
    }
    let num_rt: u32 = if with_color_rt { 1 } else { 0 };
    out.extend_from_slice(&num_rt.to_le_bytes());
    // kind 16: DSVFormat = 45 (DXGI_FORMAT_D32_FLOAT)
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&45u32.to_le_bytes());
    // kind 17: SampleDesc (Count=1, Quality=0)
    out.extend_from_slice(&17u32.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

fn fmt_f32(v: f32) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let s = format!("{v:?}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        format!("{s}.0")
    } else {
        s
    }
}

/// Exact parity with `larp_gpu`'s `GraphicsState::describe()`.
pub fn describe_state(state_bytes: &[u8]) -> String {
    let def_rt: ([i32; 9], u8) = ([0, 0, 2, 1, 1, 2, 1, 1, 4], 15);
    let mut blend_alpha = 0i32;
    let mut blend_indep = 0i32;
    let mut blend_rts = [def_rt; 8];
    let mut sample_mask: u32 = 0xFFFF_FFFF;
    let mut rast_i: [i32; 9] = [3, 3, 0, 0, 1, 0, 0, 0, 0]; // fill, cull, front_ccw, depth_bias, depth_clip, msaa, aa_line, forced_sc(u32), cons_rast
    let mut rast_forced_sc: u32 = 0;
    let mut rast_bias_clamp: f32 = 0.0;
    let mut rast_slope_bias: f32 = 0.0;

    let mut ds_head: [i32; 4] = [1, 1, 2, 0];
    let mut ds_masks: [u8; 2] = [255, 255];
    let mut ds_front: [i32; 4] = [1, 1, 1, 8];
    let mut ds_back: [i32; 4] = [1, 1, 1, 8];
    let mut depth_bounds = false;

    let mut inputs: Vec<String> = Vec::new();
    let mut strip_cut: i32 = 0;
    let mut topology: i32 = 0;
    let mut rt_formats_arr: [i32; 8] = [0; 8];
    let mut rt_num: u32 = 0;
    let mut depth_format: u32 = 0;
    let mut sample_count: u32 = 1;
    let mut sample_quality: u32 = 0;

    for (kind, d) in decode_subobjects(state_bytes) {
        match kind {
            8 if d.len() >= 328 => {
                blend_alpha = read_i32_le(d, 0).unwrap();
                blend_indep = read_i32_le(d, 4).unwrap();
                for i in 0..8 {
                    let base = 8 + i * 40;
                    let mut vals = [0i32; 9];
                    for (j, slot) in vals.iter_mut().enumerate() {
                        *slot = read_i32_le(d, base + j * 4).unwrap();
                    }
                    let mask = d[base + 36];
                    blend_rts[i] = (vals, mask);
                }
            }
            9 if d.len() >= 4 => {
                sample_mask = read_u32_le(d, 0).unwrap();
            }
            10 if d.len() >= 44 => {
                rast_i[0] = read_i32_le(d, 0).unwrap();
                rast_i[1] = read_i32_le(d, 4).unwrap();
                rast_i[2] = read_i32_le(d, 8).unwrap();
                rast_i[3] = read_i32_le(d, 12).unwrap();
                rast_bias_clamp = read_f32_le(d, 16).unwrap();
                rast_slope_bias = read_f32_le(d, 20).unwrap();
                rast_i[4] = read_i32_le(d, 24).unwrap();
                rast_i[5] = read_i32_le(d, 28).unwrap();
                rast_i[6] = read_i32_le(d, 32).unwrap();
                rast_forced_sc = read_u32_le(d, 36).unwrap();
                rast_i[8] = read_i32_le(d, 40).unwrap();
            }
            11 if d.len() >= 52 => {
                for (j, slot) in ds_head.iter_mut().enumerate() {
                    *slot = read_i32_le(d, j * 4).unwrap();
                }
                ds_masks = [d[16], d[17]];
                for (j, slot) in ds_front.iter_mut().enumerate() {
                    *slot = read_i32_le(d, 20 + j * 4).unwrap();
                }
                for (j, slot) in ds_back.iter_mut().enumerate() {
                    *slot = read_i32_le(d, 36 + j * 4).unwrap();
                }
                depth_bounds = false;
            }
            21 if d.len() >= 56 => {
                for (j, slot) in ds_head.iter_mut().enumerate() {
                    *slot = read_i32_le(d, j * 4).unwrap();
                }
                ds_masks = [d[16], d[17]];
                for (j, slot) in ds_front.iter_mut().enumerate() {
                    *slot = read_i32_le(d, 20 + j * 4).unwrap();
                }
                for (j, slot) in ds_back.iter_mut().enumerate() {
                    *slot = read_i32_le(d, 36 + j * 4).unwrap();
                }
                depth_bounds = read_i32_le(d, 52).unwrap() != 0;
            }
            12 if d.len() >= 4 => {
                let cnt = read_u32_le(d, 0).unwrap() as usize;
                let mut p = 4usize;
                inputs.clear();
                for _ in 0..cnt {
                    let Some(nlen) = read_u32_le(d, p).map(|v| v as usize) else {
                        break;
                    };
                    p += 4;
                    if p + nlen + 24 > d.len() {
                        break;
                    }
                    let name = String::from_utf8_lossy(&d[p..p + nlen]).into_owned();
                    p += nlen;
                    let si = read_u32_le(d, p).unwrap();
                    let fmt = pc_fmt(read_u32_le(d, p + 4).unwrap());
                    let slot = read_u32_le(d, p + 8).unwrap();
                    let offb = read_u32_le(d, p + 12).unwrap();
                    let cls = read_u32_le(d, p + 16).unwrap();
                    let rate = read_u32_le(d, p + 20).unwrap();
                    p += 24;
                    inputs.push(format!("\"{name}\" {si} {fmt} {slot} {offb} {cls} {rate}"));
                }
            }
            13 if d.len() >= 4 => strip_cut = read_i32_le(d, 0).unwrap(),
            14 if d.len() >= 4 => topology = read_i32_le(d, 0).unwrap(),
            15 if d.len() >= 36 => {
                for (i, slot) in rt_formats_arr.iter_mut().enumerate() {
                    *slot = stand_in_fmt(read_i32_le(d, i * 4).unwrap());
                }
                rt_num = read_u32_le(d, 32).unwrap();
            }
            16 if d.len() >= 4 => {
                depth_format = pc_fmt(read_u32_le(d, 0).unwrap());
            }
            17 if d.len() >= 8 => {
                sample_count = read_u32_le(d, 0).unwrap();
                sample_quality = read_u32_le(d, 4).unwrap();
            }
            _ => {}
        }
    }

    let rts_joined = blend_rts
        .iter()
        .map(|(rt, mask)| {
            format!(
                "D3D12_RENDER_TARGET_BLEND_DESC {{ BlendEnable: BOOL({}), LogicOpEnable: BOOL({}), SrcBlend: D3D12_BLEND({}), DestBlend: D3D12_BLEND({}), BlendOp: D3D12_BLEND_OP({}), SrcBlendAlpha: D3D12_BLEND({}), DestBlendAlpha: D3D12_BLEND({}), BlendOpAlpha: D3D12_BLEND_OP({}), LogicOp: D3D12_LOGIC_OP({}), RenderTargetWriteMask: {} }}",
                rt[0], rt[1], rt[2], rt[3], rt[4], rt[5], rt[6], rt[7], rt[8], mask
            )
        })
        .collect::<Vec<_>>()
        .join(", ");

    let b_str = format!(
        "D3D12_BLEND_DESC {{ AlphaToCoverageEnable: BOOL({blend_alpha}), IndependentBlendEnable: BOOL({blend_indep}), RenderTarget: [{rts_joined}] }}"
    );
    let r_str = format!(
        "D3D12_RASTERIZER_DESC {{ FillMode: D3D12_FILL_MODE({}), CullMode: D3D12_CULL_MODE({}), FrontCounterClockwise: BOOL({}), DepthBias: {}, DepthBiasClamp: {}, SlopeScaledDepthBias: {}, DepthClipEnable: BOOL({}), MultisampleEnable: BOOL({}), AntialiasedLineEnable: BOOL({}), ForcedSampleCount: {}, ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE({}) }}",
        rast_i[0],
        rast_i[1],
        rast_i[2],
        rast_i[3],
        fmt_f32(rast_bias_clamp),
        fmt_f32(rast_slope_bias),
        rast_i[4],
        rast_i[5],
        rast_i[6],
        rast_forced_sc,
        rast_i[8]
    );
    let fmt_op = |op: [i32; 4]| {
        format!(
            "D3D12_DEPTH_STENCILOP_DESC {{ StencilFailOp: D3D12_STENCIL_OP({}), StencilDepthFailOp: D3D12_STENCIL_OP({}), StencilPassOp: D3D12_STENCIL_OP({}), StencilFunc: D3D12_COMPARISON_FUNC({}) }}",
            op[0], op[1], op[2], op[3]
        )
    };
    let d_str = format!(
        "D3D12_DEPTH_STENCIL_DESC {{ DepthEnable: BOOL({}), DepthWriteMask: D3D12_DEPTH_WRITE_MASK({}), DepthFunc: D3D12_COMPARISON_FUNC({}), StencilEnable: BOOL({}), StencilReadMask: {}, StencilWriteMask: {}, FrontFace: {}, BackFace: {} }}",
        ds_head[0],
        ds_head[1],
        ds_head[2],
        ds_head[3],
        ds_masks[0],
        ds_masks[1],
        fmt_op(ds_front),
        fmt_op(ds_back)
    );
    let bounds = if depth_bounds { " depth-bounds" } else { "" };
    let in_str = format!(
        "[{}]",
        inputs
            .iter()
            .map(|x| format!("\"{}\"", x.replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let rt_list = rt_formats_arr
        .iter()
        .map(|f| format!("DXGI_FORMAT({f})"))
        .collect::<Vec<_>>()
        .join(", ");
    let rt_str = format!(
        "D3D12_RT_FORMAT_ARRAY {{ RTFormats: [{rt_list}], NumRenderTargets: {rt_num} }}"
    );
    let s_str = format!("DXGI_SAMPLE_DESC {{ Count: {sample_count}, Quality: {sample_quality} }}");

    format!(
        "{b_str} {sample_mask} {r_str} {d_str}{bounds} {in_str} {strip_cut} {topology} {rt_str} {depth_format} {s_str}"
    )
}

pub fn parse_record(body: &[u8]) -> Option<(ShaderGroup, &[u8])> {
    let n = *body.first()? as usize;
    let mut pos = 1usize;
    if pos + n * 9 > body.len() {
        return None;
    }
    let mut shaders = Vec::with_capacity(n);
    for _ in 0..n {
        let stage = body[pos];
        let mut h = [0u8; 8];
        h.copy_from_slice(&body[pos + 1..pos + 9]);
        shaders.push((stage, h));
        pos += 9;
    }
    Some((shaders, &body[pos..]))
}

pub fn encode_record(shaders: &[StageShader], state_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + shaders.len() * 9 + state_bytes.len());
    out.push(shaders.len() as u8);
    for &(st, sh_le) in shaders {
        out.push(st);
        out.extend_from_slice(&sh_le);
    }
    out.extend_from_slice(state_bytes);
    out
}

pub fn key_of(body: &[u8], desc_cache: &mut HashMap<Vec<u8>, String>) -> String {
    let Some((shaders, state_bytes)) = parse_record(body) else {
        return String::new();
    };
    let mut hasher = blake3::Hasher::new();
    for (stage_id, sh_le) in shaders {
        if let Some(name) = STAGES.get(stage_id as usize) {
            hasher.update(name.as_bytes());
        }
        let val = u64::from_le_bytes(sh_le);
        let hex = format!("{val:016x}");
        hasher.update(hex.as_bytes());
    }
    if state_bytes.first().copied() == Some(1) {
        if let Some(cached) = desc_cache.get(state_bytes) {
            hasher.update(cached.as_bytes());
        } else {
            let desc = describe_state(state_bytes);
            hasher.update(desc.as_bytes());
            desc_cache.insert(state_bytes.to_vec(), desc);
        }
    }
    let hex = hasher.finalize().to_hex();
    hex.as_str()[..32].to_string()
}

// ---------------------------------------------------------------------------
// RPF9 / PS09 / SGD5 / DXBC parser (pure Rust, zero Python)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct Ps09Layout {
    graphics: usize,
    metadata: usize,
    shaders: usize,
    metadata_bytes: usize,
    metadata_index_at: usize,
    shader_index_at: usize,
    end: usize,
}

fn parse_ps09_layout(header: &[u8]) -> Option<Ps09Layout> {
    if header.len() < 128 || &header[..4] != PS09_MAGIC {
        return None;
    }
    let graphics = read_u32_le(header, 0x50)? as usize;
    let compute = read_u32_le(header, 0x54)? as usize;
    let metadata = read_u32_le(header, 0x58)? as usize;
    let shaders = read_u32_le(header, 0x5C)? as usize;
    let metadata_bytes = read_u32_le(header, 0x60)? as usize;
    let code_bytes = read_u32_le(header, 0x64)? as usize;

    let compute_at = 128usize.checked_add(graphics.checked_mul(112)?)?;
    let metadata_index_at = compute_at.checked_add(compute.checked_mul(24)?)?;
    let shader_index_at = metadata_index_at.checked_add(metadata.checked_mul(8)?)?;
    let metadata_at = shader_index_at.checked_add(shaders.checked_mul(8)?)?;
    let end = metadata_at
        .checked_add(metadata_bytes)?
        .checked_add(code_bytes)?;
    if shaders == 0 || code_bytes == 0 || end > MAX_PS09_BYTES {
        return None;
    }
    Some(Ps09Layout {
        graphics,
        metadata,
        shaders,
        metadata_bytes,
        metadata_index_at,
        shader_index_at,
        end,
    })
}

fn find_ps09(archive: &[u8]) -> Option<(usize, Ps09Layout)> {
    let mut off = 0usize;
    let len = archive.len();
    let mut out = [0u8; 128];
    while off + 16 <= len {
        if archive[off] == 0x78 && matches!(archive[off + 1], 0x01 | 0x9c | 0xda) {
            let mut dec = Decompress::new(true);
            let slice_end = (off + 4096).min(len);
            if dec
                .decompress(&archive[off..slice_end], &mut out, FlushDecompress::None)
                .is_ok()
                && dec.total_out() >= 128
                && &out[..4] == PS09_MAGIC
            {
                if let Some(layout) = parse_ps09_layout(&out) {
                    return Some((off, layout));
                }
            }
        }
        off += 16;
    }
    None
}

fn read_ps09(archive: &[u8], start: usize, total: usize, max_bytes: usize) -> Result<Vec<u8>> {
    let limit = total.min(max_bytes);
    let mut output = vec![0u8; limit];
    let mut written = 0usize;
    let mut offset = start;
    let mut block_buf = vec![0u8; PAGE_BYTES + 16];

    while written < limit {
        let expected = PAGE_BYTES.min(total - written);
        let chunk_end = (offset + PAGE_BYTES * 2).min(archive.len());
        let chunk = &archive[offset..chunk_end];
        let mut dec = Decompress::new(true);
        let status = dec
            .decompress(chunk, &mut block_buf[..expected + 1], FlushDecompress::Sync)
            .with_context(|| format!("PS09 zlib block error at 0x{offset:x}"))?;
        let produced = dec.total_out() as usize;
        if status != Status::StreamEnd || produced != expected {
            anyhow::bail!(
                "Unexpected PS09 block size at 0x{offset:x}: got {produced}, expected {expected}"
            );
        }
        let consumed = dec.total_in() as usize;
        offset = align16(offset + consumed);
        let take = produced.min(limit - written);
        output[written..written + take].copy_from_slice(&block_buf[..take]);
        written += take;
    }
    Ok(output)
}

fn inflate_raw_shader(archive: &[u8], at: usize, end: usize) -> Option<(usize, Vec<u8>)> {
    if at + 12 > end {
        return None;
    }
    let packed = read_u32_le(archive, at + 4)? as usize;
    let unpacked = read_u32_le(archive, at + 8)? as usize;
    if packed <= 12
        || packed > MAX_SHADER_BYTES
        || unpacked < 32
        || unpacked > MAX_SHADER_BYTES
        || at + packed > end
    {
        return None;
    }
    let comp = &archive[at + 12..at + packed];
    let mut dec = Decompress::new(false);
    let mut out = vec![0u8; unpacked + 1];
    let status = dec
        .decompress(comp, &mut out, FlushDecompress::Finish)
        .ok()?;
    if status != Status::StreamEnd
        || dec.total_out() as usize != unpacked
        || dec.total_in() as usize != comp.len()
    {
        return None;
    }
    out.truncate(unpacked);
    Some((packed, out))
}

fn dxbc_stage(data: &[u8]) -> Option<u16> {
    if data.len() < 32 || &data[..4] != b"DXBC" {
        return None;
    }
    let version = read_u32_le(data, 20)?;
    let size = read_u32_le(data, 24)? as usize;
    let count = read_u32_le(data, 28)? as usize;
    let header_end = 32usize.checked_add(count.checked_mul(4)?)?;
    if version != 1 || size != data.len() || count == 0 || count > 256 || header_end > size {
        return None;
    }
    let mut stage = None;
    for i in 0..count {
        let part = read_u32_le(data, 32 + i * 4)? as usize;
        if part < header_end || part + 8 > size {
            return None;
        }
        let tag = &data[part..part + 4];
        let length = read_u32_le(data, part + 4)? as usize;
        if length > size - part - 8 {
            return None;
        }
        if tag == b"DXIL" && length >= 4 {
            let word = read_u32_le(data, part + 8)?;
            stage = Some((word >> 16) as u16);
        }
    }
    stage
}

fn parse_dxbc_parts(data: &[u8]) -> Option<HashMap<[u8; 4], &[u8]>> {
    if data.len() < 32 || &data[..4] != b"DXBC" {
        return None;
    }
    let total = read_u32_le(data, 0x18)? as usize;
    let count = read_u32_le(data, 0x1C)? as usize;
    if total > data.len() || count > 256 {
        return None;
    }
    let mut parts = HashMap::with_capacity(count);
    for i in 0..count {
        let off = read_u32_le(data, 0x20 + 4 * i)? as usize;
        if off + 8 > total {
            continue;
        }
        let mut fcc = [0u8; 4];
        fcc.copy_from_slice(&data[off..off + 4]);
        let sz = read_u32_le(data, off + 4)? as usize;
        if off + 8 + sz <= total {
            parts.insert(fcc, &data[off + 8..off + 8 + sz]);
        }
    }
    Some(parts)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct SigEntry {
    name: String,
    sem_idx: u32,
    reg: u32,
    mask: u8,
}

type SigKey = Vec<SigEntry>;

fn parse_sig_blob(blob: Option<&[u8]>, is_v1: bool) -> Vec<(String, u32, u32, u32, u8, u8)> {
    let Some(blob) = blob else {
        return Vec::new();
    };
    if blob.len() < 8 {
        return Vec::new();
    }
    let cnt = read_u32_le(blob, 0).unwrap() as usize;
    let stride = if is_v1 { 32 } else { 24 };
    let mut out = Vec::with_capacity(cnt.min(64));
    for i in 0..cnt {
        let base = 8 + i * stride;
        if base + stride > blob.len() {
            break;
        }
        let (name_off, sem_idx, sys_val, reg, mask, rw_mask) = if is_v1 {
            (
                read_u32_le(blob, base + 4).unwrap() as usize,
                read_u32_le(blob, base + 8).unwrap(),
                read_u32_le(blob, base + 12).unwrap(),
                read_u32_le(blob, base + 20).unwrap(),
                blob[base + 24],
                blob[base + 25],
            )
        } else {
            (
                read_u32_le(blob, base).unwrap() as usize,
                read_u32_le(blob, base + 4).unwrap(),
                read_u32_le(blob, base + 8).unwrap(),
                read_u32_le(blob, base + 16).unwrap(),
                blob[base + 20],
                blob[base + 21],
            )
        };
        if name_off >= blob.len() {
            continue;
        }
        let name = if let Some(rel) = blob[name_off..].iter().position(|&b| b == 0) {
            String::from_utf8_lossy(&blob[name_off..name_off + rel])
                .to_ascii_uppercase()
        } else {
            "?".to_string()
        };
        out.push((name, sem_idx, sys_val, reg, mask, rw_mask));
    }
    out
}

fn osg_sig_key(osg: &[(String, u32, u32, u32, u8, u8)]) -> SigKey {
    let mut v: SigKey = osg
        .iter()
        .filter(|(_, _, sv, _, _, _)| *sv == 0)
        .map(|(nm, idx, _, reg, mask, _)| SigEntry {
            name: nm.clone(),
            sem_idx: *idx,
            reg: *reg,
            mask: *mask,
        })
        .collect();
    v.sort();
    v
}

fn isg_sig_key(isg: &[(String, u32, u32, u32, u8, u8)]) -> SigKey {
    let mut v: SigKey = isg
        .iter()
        .filter(|(_, _, sv, _, _, rw)| *sv == 0 && *rw != 0)
        .map(|(nm, idx, _, reg, _, rw)| SigEntry {
            name: nm.clone(),
            sem_idx: *idx,
            reg: *reg,
            mask: *rw,
        })
        .collect();
    v.sort();
    v
}

fn ps_rt_count(osg: &[(String, u32, u32, u32, u8, u8)]) -> u32 {
    osg.iter()
        .filter(|(nm, _, _, _, _, _)| nm == "SV_TARGET")
        .count() as u32
}

/// Split `"SomeFunc_a1b2c3d4_Wrapped"` -> `("a1b2c3d4", "SomeFunc")`.
fn split_fx_wrapped(name: &str) -> (String, String) {
    const SUFFIX: &str = "_Wrapped";
    if name.len() >= 17 && name.ends_with(SUFFIX) {
        let prefix_end = name.len() - SUFFIX.len();
        let hex_start = prefix_end - 8;
        let bytes = name.as_bytes();
        if bytes[hex_start - 1] == b'_'
            && bytes[hex_start..prefix_end]
                .iter()
                .all(|b| b.is_ascii_hexdigit())
        {
            let fx = name[hex_start..prefix_end].to_ascii_lowercase();
            let base = name[..hex_start - 1].to_string();
            return (fx, base);
        }
    }
    (String::new(), name.to_string())
}

fn find_bytes(haystack: &[u8], needle: &[u8; 4], start: usize, end: usize) -> Option<usize> {
    let end = end.min(haystack.len());
    if start + 4 > end {
        return None;
    }
    haystack[start..end]
        .windows(4)
        .position(|w| w == needle)
        .map(|rel| start + rel)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ShaderMetaRec {
    dxil_stage: u16,
    fx_hash: String,
    base_fn: String,
    isg_key: SigKey,
    osg_key: SigKey,
    rt_count: u32,
}

#[derive(Default)]
struct RpfArchiveData {
    /// All unique SGD5 DXBC containers in archive order (`(dxil_kind, sh_le, bytes)`).
    sgd5_containers: Vec<(u16, ShaderHashLe, Vec<u8>)>,
    sh_meta: HashMap<ShaderHashLe, Vec<ShaderMetaRec>>,
    ps09_ms_pairs: BTreeSet<(ShaderHashLe, ShaderHashLe)>,
    ps09_vs_pairs: BTreeSet<(ShaderHashLe, ShaderHashLe)>,
    ps09_ms_only: BTreeSet<ShaderHashLe>,
    ps09_vs_only: BTreeSet<ShaderHashLe>,
}

/// Single-pass extraction of SGD5 containers, metadata, and PS09 graphics tables from `shaders.rpf`.
fn parse_shaders_rpf(shaders_rpf: &Path) -> Result<RpfArchiveData> {
    if !shaders_rpf.is_file() {
        return Ok(RpfArchiveData::default());
    }
    let archive = fs::read(shaders_rpf)
        .with_context(|| format!("Failed to read {}", shaders_rpf.display()))?;
    let Some((ps09_start, layout)) = find_ps09(&archive) else {
        return Ok(RpfArchiveData::default());
    };

    let mut data = RpfArchiveData::default();
    let mut seen_sha: HashSet<[u8; 32]> = HashSet::new();
    let mut hash16_to_sh: HashMap<[u8; 16], (ShaderHashLe, u16)> = HashMap::new();

    // Scan SGD5 markers before PS09 in one pass (extracts both raw containers and function/signature metadata).
    let mut pos = 0usize;
    while let Some(at) = find_bytes(&archive, &MARKER_SGD5, pos, ps09_start) {
        pos = at + 4;
        if at + 12 > ps09_start {
            continue;
        }
        let Some((packed, raw)) = inflate_raw_shader(&archive, at, ps09_start) else {
            continue;
        };
        let Some(dxil_st) = dxbc_stage(&raw) else {
            continue;
        };

        // Advance cursor past the compressed payload when valid, matching `inspect_rpf9_pso`.
        let n_prev = if at >= 4 {
            read_u32_le(&archive, at - 4).unwrap_or(0) as usize
        } else {
            0
        };
        let has_name_header = at >= 6 && n_prev == packed;

        let sh_le = blake3_short16_le(&raw);

        // Extract optional Pascal-prefixed ASCII shader name before `at - 6`.
        let mut name = String::new();
        if has_name_header && archive[at - 6] == 0 {
            let nul = at - 6;
            let chunk_start = nul.saturating_sub(255);
            let chunk = &archive[chunk_start..nul];
            for l_rel in (0..chunk.len()).rev() {
                if chunk[l_rel] as usize == (chunk.len() - l_rel) {
                    let cand = &chunk[l_rel + 1..];
                    if cand.iter().all(|&b| (33..=126).contains(&b)) {
                        name = String::from_utf8_lossy(cand).into_owned();
                        break;
                    }
                }
            }
        }

        if let Some(parts) = parse_dxbc_parts(&raw) {
            if let Some(hp) = parts.get(b"HASH") {
                if hp.len() >= 20 {
                    let mut h16 = [0u8; 16];
                    h16.copy_from_slice(&hp[4..20]);
                    hash16_to_sh.insert(h16, (sh_le, dxil_st));
                }
            }
            let isg = if let Some(b) = parts.get(b"ISG1") {
                parse_sig_blob(Some(b), true)
            } else {
                parse_sig_blob(parts.get(b"ISGN").copied(), false)
            };
            let osg = if let Some(b) = parts.get(b"OSG1") {
                parse_sig_blob(Some(b), true)
            } else {
                parse_sig_blob(parts.get(b"OSGN").copied(), false)
            };
            let rts = if dxil_st == 0 { ps_rt_count(&osg) } else { 0 };
            let (fx_hash, base_fn) = split_fx_wrapped(&name);
            let rec = ShaderMetaRec {
                dxil_stage: dxil_st,
                fx_hash,
                base_fn,
                isg_key: isg_sig_key(&isg),
                osg_key: osg_sig_key(&osg),
                rt_count: rts,
            };
            let list = data.sh_meta.entry(sh_le).or_default();
            if !list.contains(&rec) {
                list.push(rec);
            }
        }

        let sha: [u8; 32] = Sha256::digest(&raw).into();
        if seen_sha.insert(sha) {
            data.sgd5_containers.push((dxil_st, sh_le, raw));
        }
        pos = at + packed;
    }

    // Decompress PS09 header + tables up to the end of metadata section.
    let metadata_at = layout.shader_index_at + layout.shaders * 8;
    let ps09_needed = metadata_at + layout.metadata_bytes;
    let ps09_data = read_ps09(&archive, ps09_start, layout.end, ps09_needed)?;

    let mut meta_to_sh: HashMap<u32, (ShaderHashLe, u16)> = HashMap::new();
    for m_idx in 0..layout.metadata {
        let entry_off = layout.metadata_index_at + m_idx * 8;
        let off = read_u32_le(&ps09_data, entry_off).unwrap_or(0) as usize;
        let sz = read_u32_le(&ps09_data, entry_off + 4).unwrap_or(0) as usize;
        if sz >= 28 && metadata_at + off + sz <= ps09_data.len() {
            let start = metadata_at + off + sz - 28;
            let mut cand = [0u8; 16];
            cand.copy_from_slice(&ps09_data[start..start + 16]);
            if let Some(&mapped) = hash16_to_sh.get(&cand) {
                meta_to_sh.insert(m_idx as u32, mapped);
            }
        }
    }

    for i in 0..layout.graphics {
        let rec_off = 128 + i * 112;
        if rec_off + 112 > ps09_data.len() {
            break;
        }
        let mut found: BTreeMap<u16, ShaderHashLe> = BTreeMap::new();
        for j in 0..7 {
            let sh_idx = read_u32_le(&ps09_data, rec_off + 56 + j * 8).unwrap_or(MISSING_IDX);
            let bi_idx = read_u32_le(&ps09_data, rec_off + 60 + j * 8).unwrap_or(MISSING_IDX);
            if sh_idx != MISSING_IDX {
                if let Some(&(sh_le, dxil_st)) = meta_to_sh.get(&bi_idx) {
                    found.insert(dxil_st, sh_le);
                }
            }
        }
        match found.len() {
            2 => {
                if let (Some(&ms), Some(&ps)) = (found.get(&13), found.get(&0)) {
                    data.ps09_ms_pairs.insert((ms, ps));
                } else if let (Some(&vs), Some(&ps)) = (found.get(&1), found.get(&0)) {
                    data.ps09_vs_pairs.insert((vs, ps));
                }
            }
            1 => {
                if let Some(&ms) = found.get(&13) {
                    data.ps09_ms_only.insert(ms);
                } else if let Some(&vs) = found.get(&1) {
                    data.ps09_vs_only.insert(vs);
                }
            }
            _ => {}
        }
    }

    Ok(data)
}

// ---------------------------------------------------------------------------
// Multi-phase predictor engine (Phases 0..=9)
// ---------------------------------------------------------------------------

fn collect_pipeline_dirs(base: &Path, cache_dir: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let primary = cache_dir.join("pipelines");
    candidates.push(primary.clone());
    let base_pipes = base.join("cache").join("pipelines");
    if base_pipes != primary {
        candidates.push(base_pipes.clone());
    }

    // Only look for a sibling cache when the active cache has no observed pipelines yet,
    // avoiding slow redundant reads across old sibling installs and avoiding precompiler-seed pollution.
    let has_local_catalog = candidates
        .iter()
        .any(|d| d.join("created-pipelines.bin").is_file());

    if !has_local_catalog {
        if let Some(parent) = base.parent() {
            if let Ok(entries) = fs::read_dir(parent) {
                let mut sibs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                sibs.sort();
                sibs.reverse();
                for sib in sibs {
                    let p = sib.join("cache").join("pipelines");
                    if p.join("created-pipelines.bin").is_file() {
                        candidates.push(p);
                        break;
                    }
                }
            }
        }
    }

    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut unique = Vec::new();
    for d in candidates {
        let key = fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
        if seen.insert(key) {
            unique.push(d);
        }
    }
    unique
}

fn predict_stage_transitions(
    records_by_stage: &HashMap<ShaderGroup, HashSet<CanonStateKey>>,
    canonical_to_state: &HashMap<CanonStateKey, Vec<u8>>,
    known_keys: &mut HashSet<String>,
    desc_cache: &mut HashMap<Vec<u8>, String>,
    stage_order: Option<&[u8]>,
) -> Vec<(usize, Vec<u8>, String)> {
    let mut transitions: HashMap<&CanonStateKey, HashMap<&CanonStateKey, usize>> = HashMap::new();
    for states in records_by_stage.values() {
        if states.len() > 1 {
            for st in states {
                let entry = transitions.entry(st).or_default();
                for other in states {
                    if other != st {
                        *entry.entry(other).or_insert(0) += 1;
                    }
                }
            }
        }
    }

    let mut scores: HashMap<(&ShaderGroup, &CanonStateKey), usize> = HashMap::new();
    for (sh_grp, known_states) in records_by_stage {
        for st in known_states {
            if let Some(targets) = transitions.get(st) {
                for (&target_st, &sup) in targets {
                    if !known_states.contains(target_st) {
                        let e = scores.entry((sh_grp, target_st)).or_insert(0);
                        if sup > *e {
                            *e = sup;
                        }
                    }
                }
            }
        }
    }

    let mut ranked: Vec<((&ShaderGroup, &CanonStateKey), usize)> = scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut results = Vec::new();
    for ((sh_grp, canon_st), sup) in ranked {
        let Some(st_bytes) = canonical_to_state.get(canon_st) else {
            continue;
        };
        let ordered_grp: ShaderGroup = if let Some(order) = stage_order {
            let mut ordered = Vec::with_capacity(sh_grp.len());
            for &want in order {
                if let Some(&pair) = sh_grp.iter().find(|&&(s, _)| s == want) {
                    ordered.push(pair);
                }
            }
            ordered
        } else {
            sh_grp.clone()
        };
        let body = encode_record(&ordered_grp, st_bytes);
        let k = key_of(&body, desc_cache);
        if known_keys.insert(k.clone()) {
            results.push((sup, body, k));
        }
    }
    results
}

fn top_n_counts<K: Eq + std::hash::Hash + Ord + Clone>(
    counts: &HashMap<K, usize>,
    n: usize,
) -> Vec<K> {
    let mut items: Vec<(&K, usize)> = counts.iter().map(|(k, &c)| (k, c)).collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    items.into_iter().take(n).map(|(k, _)| k.clone()).collect()
}

/// Generate the expanded predicted catalog (`created-pipelines.bin`, `created-shaders.bin`,
/// `quad-pipelines.txt`) natively in Rust for `phases 0..=max_phase`.
pub fn generate_expanded_catalog<F>(
    base: &Path,
    cache_dir: &Path,
    game_dir: &Path,
    out_pipes: &Path,
    max_phase: usize,
    mut log: F,
) -> Result<CatalogBuildReport>
where
    F: FnMut(String),
{
    fs::create_dir_all(out_pipes)?;
    let pipe_dirs = collect_pipeline_dirs(base, cache_dir);
    let shaders_rpf = game_dir.join("shaders.rpf");

    // 1. Load observed shader containers and observed quad keys from available caches.
    let mut shaders_map: HashMap<ShaderHashLe, Vec<u8>> = HashMap::new();
    let mut observed_sh_le: HashSet<ShaderHashLe> = HashSet::new();
    let mut observed_quads: BTreeSet<String> = BTreeSet::new();

    for dir in &pipe_dirs {
        let sh_path = dir.join("created-shaders.bin");
        if sh_path.is_file() {
            iter_framed_records(&sh_path, TAG_SHADERS, MAX_SHADER_BYTES, |container| {
                let sh_le = blake3_short16_le(&container);
                shaders_map.entry(sh_le).or_insert(container);
            });
        }
        let qf = dir.join("quad-pipelines.txt");
        if qf.is_file() {
            if let Ok(txt) = fs::read_to_string(&qf) {
                for line in txt.lines() {
                    let s = line.trim();
                    if !s.is_empty() {
                        observed_quads.insert(s.to_string());
                    }
                }
            }
        }
    }

    // 2. Parse `shaders.rpf` in a single pass (SGD5 containers + metadata + PS09 exact pairs).
    log("[Catalog] Lendo shaders.rpf (SGD5 + PS09) nativamente em Rust...".to_string());
    let rpf_data = parse_shaders_rpf(&shaders_rpf)?;

    // Also inspect `pattern-evidence/archive-extra-shaders.bin` if present.
    let mut extra_rpf9: Vec<(u16, ShaderHashLe)> = Vec::new();
    let mut extra_seen: HashSet<ShaderHashLe> = HashSet::new();

    // Mark every shader referenced in existing pipeline catalogs as observed first.
    for dir in &pipe_dirs {
        let cat = dir.join("created-pipelines.bin");
        if cat.is_file() {
            iter_framed_records(&cat, TAG_PSOS, MAX_PIPELINE_RECORD_BYTES, |body| {
                if let Some((sh_raw, _)) = parse_record(&body) {
                    for (_, sh_le) in sh_raw {
                        observed_sh_le.insert(sh_le);
                    }
                }
            });
        }
    }

    for (dxil_kind, sh_le, container) in rpf_data.sgd5_containers {
        let is_new = !observed_sh_le.contains(&sh_le);
        shaders_map.entry(sh_le).or_insert(container);
        if is_new && extra_seen.insert(sh_le) {
            extra_rpf9.push((dxil_kind, sh_le));
        }
    }

    // 3. Load and canonically deduplicate all observed seed pipelines.
    let mut desc_cache: HashMap<Vec<u8>, String> = HashMap::new();
    let mut seed_bodies: Vec<Vec<u8>> = Vec::new();
    let mut known_keys: HashSet<String> = HashSet::new();
    let mut canon_seen: HashSet<(ShaderGroup, CanonStateKey)> = HashSet::new();
    let mut canonical_to_state: HashMap<CanonStateKey, Vec<u8>> = HashMap::new();
    let mut stage_groups: HashMap<Vec<u8>, HashMap<ShaderGroup, HashSet<CanonStateKey>>> =
        HashMap::new();
    let mut observed_meta: Vec<(Vec<u8>, String, Vec<u8>, ShaderGroup, CanonStateKey)> = Vec::new();

    for dir in &pipe_dirs {
        let cat = dir.join("created-pipelines.bin");
        if !cat.is_file() {
            continue;
        }
        iter_framed_records(&cat, TAG_PSOS, MAX_PIPELINE_RECORD_BYTES, |body| {
            let Some((sh_raw, st_raw)) = parse_record(&body) else {
                return;
            };
            if sh_raw.iter().any(|(_, sh_le)| !shaders_map.contains_key(sh_le)) {
                return;
            }
            let norm_st = normalize_state_bytes(st_raw);
            let norm_body = encode_record(&sh_raw, &norm_st);
            let k = key_of(&norm_body, &mut desc_cache);
            let mut sh_sorted = sh_raw;
            sh_sorted.sort_unstable();
            let stages_tuple: Vec<u8> = sh_sorted.iter().map(|&(s, _)| s).collect();
            let c_st = canonical_state_key(&norm_st);
            if known_keys.contains(&k) || canon_seen.contains(&(sh_sorted.clone(), c_st.clone())) {
                return;
            }
            known_keys.insert(k.clone());
            canon_seen.insert((sh_sorted.clone(), c_st.clone()));
            canonical_to_state
                .entry(c_st.clone())
                .or_insert_with(|| norm_st.clone());
            stage_groups
                .entry(stages_tuple.clone())
                .or_default()
                .entry(sh_sorted.clone())
                .or_default()
                .insert(c_st.clone());
            seed_bodies.push(norm_body.clone());
            observed_meta.push((norm_body, k, stages_tuple, sh_sorted, c_st));
        });
    }

    // Guarantee valid fallback canonical states even on brand-new installs with zero seed pipelines.
    let mut state_freq_7: HashMap<CanonStateKey, usize> = HashMap::new();
    let mut state_freq_0: HashMap<CanonStateKey, usize> = HashMap::new();
    let mut state_freq_01: HashMap<CanonStateKey, usize> = HashMap::new();
    let mut state_freq_17: HashMap<CanonStateKey, usize> = HashMap::new();
    let mut vs_freq_01: HashMap<ShaderHashLe, usize> = HashMap::new();
    let mut ps_freq_01: HashMap<ShaderHashLe, usize> = HashMap::new();
    let mut quad_canon_states: HashSet<CanonStateKey> = HashSet::new();
    let mut quad_shader_groups: HashSet<ShaderGroup> = HashSet::new();

    for (_, k, stages_tuple, sh_sorted, c_st) in &observed_meta {
        if observed_quads.contains(k) {
            quad_canon_states.insert(c_st.clone());
            quad_shader_groups.insert(sh_sorted.clone());
        }
        match stages_tuple.as_slice() {
            [7] => *state_freq_7.entry(c_st.clone()).or_insert(0) += 1,
            [0] => *state_freq_0.entry(c_st.clone()).or_insert(0) += 1,
            [1, 7] => *state_freq_17.entry(c_st.clone()).or_insert(0) += 1,
            [0, 1] => {
                *state_freq_01.entry(c_st.clone()).or_insert(0) += 1;
                *vs_freq_01.entry(sh_sorted[0].1).or_insert(0) += 1;
                *ps_freq_01.entry(sh_sorted[1].1).or_insert(0) += 1;
            }
            _ => {}
        }
    }

    let default_depth_st = normalize_state_bytes(&fallback_default_graphics_state(false));
    let default_color_st = normalize_state_bytes(&fallback_default_graphics_state(true));
    let default_depth_key = canonical_state_key(&default_depth_st);
    let default_color_key = canonical_state_key(&default_color_st);
    canonical_to_state
        .entry(default_depth_key.clone())
        .or_insert_with(|| default_depth_st.clone());
    canonical_to_state
        .entry(default_color_key.clone())
        .or_insert_with(|| default_color_st.clone());

    let common_state_7_key = top_n_counts(&state_freq_7, 1)
        .into_iter()
        .next()
        .unwrap_or_else(|| default_depth_key.clone());
    let common_state_0_key = top_n_counts(&state_freq_0, 1)
        .into_iter()
        .next()
        .unwrap_or_else(|| common_state_7_key.clone());
    let common_state_01_key = top_n_counts(&state_freq_01, 1)
        .into_iter()
        .next()
        .unwrap_or_else(|| default_color_key.clone());
    let common_state_17_key = top_n_counts(&state_freq_17, 1)
        .into_iter()
        .next()
        .unwrap_or_else(|| common_state_01_key.clone());

    let common_state_7 = canonical_to_state[&common_state_7_key].clone();
    let common_state_01 = canonical_to_state[&common_state_01_key].clone();
    let common_vs = top_n_counts(&vs_freq_01, 1).into_iter().next();
    let common_ps = top_n_counts(&ps_freq_01, 1).into_iter().next();

    // On a clean install with zero prior gameplay seeds, still extract Compute + PS09 exact pairs.
    let effective_max_phase = if seed_bodies.is_empty() {
        max_phase.max(7)
    } else {
        max_phase
    };

    // -----------------------------------------------------------------------
    // Phase 0: base_observed
    // -----------------------------------------------------------------------
    let mut phases: Vec<(&'static str, Vec<Vec<u8>>, Vec<String>)> = Vec::with_capacity(10);
    phases.push((
        "base_observed",
        seed_bodies.clone(),
        observed_quads.iter().cloned().collect(),
    ));

    // -----------------------------------------------------------------------
    // Phase 1: quad_observed
    // -----------------------------------------------------------------------
    let mut phase1_bodies = Vec::new();
    let mut phase1_quads = Vec::new();
    for (norm_body, k, stages_tuple, sh_sorted, c_st) in &observed_meta {
        if stages_tuple.as_slice() == [5] || observed_quads.contains(k) {
            continue;
        }
        if !stages_tuple.iter().any(|&s| s == 0 || s == 7) {
            continue;
        }
        if quad_canon_states.contains(c_st) || quad_shader_groups.contains(sh_sorted) {
            phase1_bodies.push(norm_body.clone());
            phase1_quads.push(k.clone());
        }
    }
    phases.push(("quad_observed", phase1_bodies, phase1_quads));

    // -----------------------------------------------------------------------
    // Phase 2: pred_mesh_only (7,)
    // -----------------------------------------------------------------------
    let p3_ranked = if effective_max_phase >= 2 {
        stage_groups
            .get(&vec![7u8])
            .map(|m| {
                predict_stage_transitions(m, &canonical_to_state, &mut known_keys, &mut desc_cache, None)
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let phase2_bodies: Vec<Vec<u8>> = p3_ranked.iter().map(|(_, b, _)| b.clone()).collect();
    phases.push(("pred_mesh_only", phase2_bodies, Vec::new()));

    // -----------------------------------------------------------------------
    // Phase 3: pred_mesh_pixel (1, 7) -> ordered (7, 1)
    // -----------------------------------------------------------------------
    let p4_ranked = if effective_max_phase >= 3 {
        stage_groups
            .get(&vec![1u8, 7u8])
            .map(|m| {
                predict_stage_transitions(
                    m,
                    &canonical_to_state,
                    &mut known_keys,
                    &mut desc_cache,
                    Some(&[7, 1]),
                )
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let phase3_bodies: Vec<Vec<u8>> = p4_ranked.iter().map(|(_, b, _)| b.clone()).collect();
    phases.push(("pred_mesh_pixel", phase3_bodies, Vec::new()));

    // -----------------------------------------------------------------------
    // Phase 4: pred_vertex_pixel (0, 1) + NEW pred_vertex_only (0,)
    // -----------------------------------------------------------------------
    let mut phase4_bodies = Vec::new();
    if effective_max_phase >= 4 {
        if let Some(m) = stage_groups.get(&vec![0u8, 1u8]) {
            let p5 = predict_stage_transitions(
                m,
                &canonical_to_state,
                &mut known_keys,
                &mut desc_cache,
                Some(&[0, 1]),
            );
            phase4_bodies.extend(p5.into_iter().map(|(_, b, _)| b));
        }
        // NEW pattern: Vertex-only depth/shadow passes (0,) observed in live captures.
        if let Some(m) = stage_groups.get(&vec![0u8]) {
            let p5_vo = predict_stage_transitions(
                m,
                &canonical_to_state,
                &mut known_keys,
                &mut desc_cache,
                None,
            );
            phase4_bodies.extend(p5_vo.into_iter().map(|(_, b, _)| b));
        }
    }
    phases.push(("pred_vertex_pixel", phase4_bodies, Vec::new()));

    // -----------------------------------------------------------------------
    // Phase 5: extra_rpf9_shaders (SGD5 Compute/Mesh/Pixel/Vertex)
    // -----------------------------------------------------------------------
    let mut phase5_bodies = Vec::new();
    if effective_max_phase >= 5 {
        for &(dxil_kind, sh_le) in &extra_rpf9 {
            let body = match dxil_kind {
                5 => Some(encode_record(&[(5, sh_le)], &[0u8])),
                13 => Some(encode_record(&[(7, sh_le)], &common_state_7)),
                0 => common_vs
                    .map(|vs| encode_record(&[(0, vs), (1, sh_le)], &common_state_01)),
                1 => common_ps
                    .map(|ps| encode_record(&[(0, sh_le), (1, ps)], &common_state_01)),
                _ => None,
            };
            if let Some(body) = body {
                let k = key_of(&body, &mut desc_cache);
                if known_keys.insert(k) {
                    phase5_bodies.push(body);
                }
            }
        }
    }
    phases.push(("extra_rpf9_shaders", phase5_bodies, Vec::new()));

    // -----------------------------------------------------------------------
    // Phase 6: pred_quad_variants
    // -----------------------------------------------------------------------
    let mut phase6_bodies = Vec::new();
    let mut phase6_quads = Vec::new();
    if effective_max_phase >= 6 {
        let mut items: Vec<(usize, Vec<u8>, String)> = Vec::new();
        for (sup, body, k) in p3_ranked.iter().chain(p4_ranked.iter()) {
            if let Some((_, st_bytes)) = parse_record(body) {
                let c_st = canonical_state_key(st_bytes);
                if quad_canon_states.contains(&c_st) {
                    items.push((*sup, body.clone(), k.clone()));
                }
            }
        }
        items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
        for (_, b, k) in items {
            phase6_bodies.push(b);
            phase6_quads.push(k);
        }
    }
    phases.push(("pred_quad_variants", phase6_bodies, phase6_quads));

    // -----------------------------------------------------------------------
    // Phases 7..=9: PS09 exact unseen pairs + MS/VS-only + SGD5 families & fx_hash
    // -----------------------------------------------------------------------
    let mut phase7_bodies = Vec::new();
    let mut phase7_quads = Vec::new();
    let mut phase8_bodies = Vec::new();
    let mut phase8_quads = Vec::new();
    let mut phase9_bodies = Vec::new();
    let mut phase9_quads = Vec::new();

    if effective_max_phase >= 7 {
        let sh_meta = &rpf_data.sh_meta;

        let mut obs_pairs_ms: HashSet<(ShaderHashLe, ShaderHashLe)> = HashSet::new();
        let mut obs_pairs_vs: HashSet<(ShaderHashLe, ShaderHashLe)> = HashSet::new();
        let mut obs_ms_only_set: HashSet<ShaderHashLe> = HashSet::new();
        let mut obs_vs_only_set: HashSet<ShaderHashLe> = HashSet::new();

        let mut fn_states_ms: HashMap<(String, String, u32), HashMap<CanonStateKey, usize>> =
            HashMap::new();
        let mut fn_states_vs: HashMap<(String, String, u32), HashMap<CanonStateKey, usize>> =
            HashMap::new();
        let mut rt_states_ms: HashMap<u32, HashMap<CanonStateKey, usize>> = HashMap::new();
        let mut rt_states_vs: HashMap<u32, HashMap<CanonStateKey, usize>> = HashMap::new();
        let mut ms_only_states: HashMap<String, HashMap<CanonStateKey, usize>> = HashMap::new();
        let mut vs_only_states: HashMap<String, HashMap<CanonStateKey, usize>> = HashMap::new();

        type ExactTplKey = (String, String, SigKey, SigKey, u32);
        let mut obs_exact_tpl_ms: HashMap<ExactTplKey, usize> = HashMap::new();
        let mut obs_exact_tpl_vs: HashMap<ExactTplKey, usize> = HashMap::new();

        for (_, _, stages_tuple, sh_sorted, c_st) in &observed_meta {
            match stages_tuple.as_slice() {
                [1, 7] => {
                    let ps_le = sh_sorted[0].1;
                    let ms_le = sh_sorted[1].1;
                    obs_pairs_ms.insert((ms_le, ps_le));
                    if let (Some(ms_list), Some(ps_list)) = (sh_meta.get(&ms_le), sh_meta.get(&ps_le))
                    {
                        for xm in ms_list.iter().filter(|r| r.dxil_stage == 13) {
                            for xp in ps_list.iter().filter(|r| r.dxil_stage == 0) {
                                *fn_states_ms
                                    .entry((xm.base_fn.clone(), xp.base_fn.clone(), xp.rt_count))
                                    .or_default()
                                    .entry(c_st.clone())
                                    .or_insert(0) += 1;
                                *rt_states_ms
                                    .entry(xp.rt_count)
                                    .or_default()
                                    .entry(c_st.clone())
                                    .or_insert(0) += 1;
                                if !xm.fx_hash.is_empty() && xm.fx_hash == xp.fx_hash {
                                    *obs_exact_tpl_ms
                                        .entry((
                                            xm.base_fn.clone(),
                                            xp.base_fn.clone(),
                                            xm.osg_key.clone(),
                                            xp.isg_key.clone(),
                                            xp.rt_count,
                                        ))
                                        .or_insert(0) += 1;
                                }
                            }
                        }
                    }
                }
                [0, 1] => {
                    let vs_le = sh_sorted[0].1;
                    let ps_le = sh_sorted[1].1;
                    obs_pairs_vs.insert((vs_le, ps_le));
                    if let (Some(vs_list), Some(ps_list)) = (sh_meta.get(&vs_le), sh_meta.get(&ps_le))
                    {
                        for xv in vs_list.iter().filter(|r| r.dxil_stage == 1) {
                            for xp in ps_list.iter().filter(|r| r.dxil_stage == 0) {
                                *fn_states_vs
                                    .entry((xv.base_fn.clone(), xp.base_fn.clone(), xp.rt_count))
                                    .or_default()
                                    .entry(c_st.clone())
                                    .or_insert(0) += 1;
                                *rt_states_vs
                                    .entry(xp.rt_count)
                                    .or_default()
                                    .entry(c_st.clone())
                                    .or_insert(0) += 1;
                                if !xv.fx_hash.is_empty() && xv.fx_hash == xp.fx_hash {
                                    *obs_exact_tpl_vs
                                        .entry((
                                            xv.base_fn.clone(),
                                            xp.base_fn.clone(),
                                            xv.osg_key.clone(),
                                            xp.isg_key.clone(),
                                            xp.rt_count,
                                        ))
                                        .or_insert(0) += 1;
                                }
                            }
                        }
                    }
                }
                [7] => {
                    let ms_le = sh_sorted[0].1;
                    obs_ms_only_set.insert(ms_le);
                    if let Some(ms_list) = sh_meta.get(&ms_le) {
                        for xm in ms_list
                            .iter()
                            .filter(|r| r.dxil_stage == 13 && !r.base_fn.is_empty())
                        {
                            *ms_only_states
                                .entry(xm.base_fn.clone())
                                .or_default()
                                .entry(c_st.clone())
                                .or_insert(0) += 1;
                        }
                    }
                }
                [0] => {
                    let vs_le = sh_sorted[0].1;
                    obs_vs_only_set.insert(vs_le);
                    if let Some(vs_list) = sh_meta.get(&vs_le) {
                        for xv in vs_list
                            .iter()
                            .filter(|r| r.dxil_stage == 1 && !r.base_fn.is_empty())
                        {
                            *vs_only_states
                                .entry(xv.base_fn.clone())
                                .or_default()
                                .entry(c_st.clone())
                                .or_insert(0) += 1;
                        }
                    }
                }
                _ => {}
            }
        }

        let pick_pair_states = |is_ms: bool,
                                prod_le: ShaderHashLe,
                                ps_le: ShaderHashLe,
                                top_n: usize,
                                fb_n: usize|
         -> Vec<CanonStateKey> {
            let want_stage = if is_ms { 13 } else { 1 };
            let fn_map = if is_ms { &fn_states_ms } else { &fn_states_vs };
            let rt_map = if is_ms { &rt_states_ms } else { &rt_states_vs };
            let mut agg: HashMap<CanonStateKey, usize> = HashMap::new();
            let mut rts_seen: HashMap<u32, usize> = HashMap::new();

            if let (Some(prod_list), Some(ps_list)) = (sh_meta.get(&prod_le), sh_meta.get(&ps_le)) {
                for rp in prod_list.iter().filter(|r| r.dxil_stage == want_stage) {
                    for rps in ps_list.iter().filter(|r| r.dxil_stage == 0) {
                        *rts_seen.entry(rps.rt_count).or_insert(0) += 1;
                        if let Some(sts) =
                            fn_map.get(&(rp.base_fn.clone(), rps.base_fn.clone(), rps.rt_count))
                        {
                            for (st, &cnt) in sts {
                                *agg.entry(st.clone()).or_insert(0) += cnt;
                            }
                        }
                    }
                }
            }
            if !agg.is_empty() {
                return top_n_counts(&agg, top_n);
            }
            if let Some(rt) = top_n_counts(&rts_seen, 1).into_iter().next() {
                if let Some(sts) = rt_map.get(&rt) {
                    let top = top_n_counts(sts, fb_n);
                    if !top.is_empty() {
                        return top;
                    }
                }
            }
            vec![if is_ms {
                common_state_17_key.clone()
            } else {
                common_state_01_key.clone()
            }]
        };

        // Phase 7: PS09 exact unseen pairs (MS+PS, VS+PS) + NEW PS09 exact MS-only (1,336) & VS-only (24)
        let mut phase7_seen_pairs: HashSet<(u8, ShaderHashLe, ShaderHashLe)> = HashSet::new();
        for &(ms_le, ps_le) in &rpf_data.ps09_ms_pairs {
            if obs_pairs_ms.contains(&(ms_le, ps_le))
                || !shaders_map.contains_key(&ms_le)
                || !shaders_map.contains_key(&ps_le)
            {
                continue;
            }
            phase7_seen_pairs.insert((7, ms_le, ps_le));
            for c_st in pick_pair_states(true, ms_le, ps_le, 12, 2) {
                let body = encode_record(&[(7, ms_le), (1, ps_le)], &canonical_to_state[&c_st]);
                let k = key_of(&body, &mut desc_cache);
                if known_keys.insert(k.clone()) {
                    phase7_bodies.push(body);
                    if quad_canon_states.contains(&c_st) {
                        phase7_quads.push(k);
                    }
                }
            }
        }
        for &(vs_le, ps_le) in &rpf_data.ps09_vs_pairs {
            if obs_pairs_vs.contains(&(vs_le, ps_le))
                || !shaders_map.contains_key(&vs_le)
                || !shaders_map.contains_key(&ps_le)
            {
                continue;
            }
            phase7_seen_pairs.insert((0, vs_le, ps_le));
            for c_st in pick_pair_states(false, vs_le, ps_le, 12, 2) {
                let body = encode_record(&[(0, vs_le), (1, ps_le)], &canonical_to_state[&c_st]);
                let k = key_of(&body, &mut desc_cache);
                if known_keys.insert(k.clone()) {
                    phase7_bodies.push(body);
                    if quad_canon_states.contains(&c_st) {
                        phase7_quads.push(k);
                    }
                }
            }
        }
        // NEW pattern: PS09 exact unseen Mesh-only ({13})
        for &ms_le in &rpf_data.ps09_ms_only {
            if obs_ms_only_set.contains(&ms_le) || !shaders_map.contains_key(&ms_le) {
                continue;
            }
            let mut sts: HashMap<CanonStateKey, usize> = HashMap::new();
            if let Some(recs) = sh_meta.get(&ms_le) {
                for r in recs.iter().filter(|r| r.dxil_stage == 13) {
                    if let Some(m) = ms_only_states.get(&r.base_fn) {
                        for (st, &cnt) in m {
                            *sts.entry(st.clone()).or_insert(0) += cnt;
                        }
                    }
                }
            }
            let chosen = if !sts.is_empty() {
                top_n_counts(&sts, 6)
            } else {
                vec![common_state_7_key.clone()]
            };
            for c_st in chosen {
                let body = encode_record(&[(7, ms_le)], &canonical_to_state[&c_st]);
                let k = key_of(&body, &mut desc_cache);
                if known_keys.insert(k.clone()) {
                    phase7_bodies.push(body);
                    if quad_canon_states.contains(&c_st) {
                        phase7_quads.push(k);
                    }
                }
            }
        }
        // NEW pattern: PS09 exact unseen Vertex-only ({1})
        for &vs_le in &rpf_data.ps09_vs_only {
            if obs_vs_only_set.contains(&vs_le) || !shaders_map.contains_key(&vs_le) {
                continue;
            }
            let mut sts: HashMap<CanonStateKey, usize> = HashMap::new();
            if let Some(recs) = sh_meta.get(&vs_le) {
                for r in recs.iter().filter(|r| r.dxil_stage == 1) {
                    if let Some(m) = vs_only_states.get(&r.base_fn) {
                        for (st, &cnt) in m {
                            *sts.entry(st.clone()).or_insert(0) += cnt;
                        }
                    }
                }
            }
            let chosen = if !sts.is_empty() {
                top_n_counts(&sts, 4)
            } else {
                vec![common_state_0_key.clone()]
            };
            for c_st in chosen {
                let body = encode_record(&[(0, vs_le)], &canonical_to_state[&c_st]);
                let k = key_of(&body, &mut desc_cache);
                if known_keys.insert(k.clone()) {
                    phase7_bodies.push(body);
                    if quad_canon_states.contains(&c_st) {
                        phase7_quads.push(k);
                    }
                }
            }
        }

        // Phase 8: SGD5 unseen Mesh-only shaders matching observed MS-only technique families
        if effective_max_phase >= 8 {
            let mut sorted_sh: Vec<ShaderHashLe> = sh_meta.keys().copied().collect();
            sorted_sh.sort_unstable();
            for sh_le in sorted_sh {
                if obs_ms_only_set.contains(&sh_le) || !shaders_map.contains_key(&sh_le) {
                    continue;
                }
                let mut sts: HashMap<CanonStateKey, usize> = HashMap::new();
                if let Some(recs) = sh_meta.get(&sh_le) {
                    for r in recs.iter().filter(|r| r.dxil_stage == 13) {
                        if let Some(m) = ms_only_states.get(&r.base_fn) {
                            for (st, &cnt) in m {
                                *sts.entry(st.clone()).or_insert(0) += cnt;
                            }
                        }
                    }
                }
                if sts.is_empty() {
                    continue;
                }
                for c_st in top_n_counts(&sts, 6) {
                    let body = encode_record(&[(7, sh_le)], &canonical_to_state[&c_st]);
                    let k = key_of(&body, &mut desc_cache);
                    if known_keys.insert(k.clone()) {
                        phase8_bodies.push(body);
                        if quad_canon_states.contains(&c_st) {
                            phase8_quads.push(k);
                        }
                    }
                }
            }
        }

        // Phase 9: SGD5 unseen fx_hash + (prod_fn, ps_fn, osg_k, isg_k, rt_count) pairs (capped)
        if effective_max_phase >= 9 {
            struct FxGroup<'a> {
                ms: Vec<(ShaderHashLe, &'a str, &'a SigKey)>,
                vs: Vec<(ShaderHashLe, &'a str, &'a SigKey)>,
                ps: Vec<(ShaderHashLe, &'a str, &'a SigKey, u32)>,
            }
            let mut by_fx: HashMap<&str, FxGroup<'_>> = HashMap::new();
            for (&sh_le, recs) in sh_meta {
                if !shaders_map.contains_key(&sh_le) {
                    continue;
                }
                for r in recs {
                    if r.fx_hash.is_empty() {
                        continue;
                    }
                    let grp = by_fx.entry(r.fx_hash.as_str()).or_insert_with(|| FxGroup {
                        ms: Vec::new(),
                        vs: Vec::new(),
                        ps: Vec::new(),
                    });
                    match r.dxil_stage {
                        13 => grp.ms.push((sh_le, r.base_fn.as_str(), &r.osg_key)),
                        1 => grp.vs.push((sh_le, r.base_fn.as_str(), &r.osg_key)),
                        0 => grp
                            .ps
                            .push((sh_le, r.base_fn.as_str(), &r.isg_key, r.rt_count)),
                        _ => {}
                    }
                }
            }

            let mut p10_candidates: HashMap<
                (bool, ShaderHashLe, ShaderHashLe),
                (usize, String, String, u32),
            > = HashMap::new();

            for grp in by_fx.values() {
                for &(ms_le, mfn, osg_k) in &grp.ms {
                    for &(ps_le, pfn, isg_k, rts) in &grp.ps {
                        if observed_sh_le.contains(&ms_le) && observed_sh_le.contains(&ps_le) {
                            continue;
                        }
                        if obs_pairs_ms.contains(&(ms_le, ps_le))
                            || phase7_seen_pairs.contains(&(7, ms_le, ps_le))
                        {
                            continue;
                        }
                        let tpl_key = (
                            mfn.to_string(),
                            pfn.to_string(),
                            osg_k.clone(),
                            isg_k.clone(),
                            rts,
                        );
                        if let Some(&sup) = obs_exact_tpl_ms.get(&tpl_key) {
                            if sup > 0 {
                                let pkey = (true, ms_le, ps_le);
                                match p10_candidates.get(&pkey) {
                                    Some(prev) if prev.0 >= sup => {}
                                    _ => {
                                        p10_candidates.insert(
                                            pkey,
                                            (sup, mfn.to_string(), pfn.to_string(), rts),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                for &(vs_le, vfn, osg_k) in &grp.vs {
                    for &(ps_le, pfn, isg_k, rts) in &grp.ps {
                        if observed_sh_le.contains(&vs_le) && observed_sh_le.contains(&ps_le) {
                            continue;
                        }
                        if obs_pairs_vs.contains(&(vs_le, ps_le))
                            || phase7_seen_pairs.contains(&(0, vs_le, ps_le))
                        {
                            continue;
                        }
                        let tpl_key = (
                            vfn.to_string(),
                            pfn.to_string(),
                            osg_k.clone(),
                            isg_k.clone(),
                            rts,
                        );
                        if let Some(&sup) = obs_exact_tpl_vs.get(&tpl_key) {
                            if sup > 0 {
                                let pkey = (false, vs_le, ps_le);
                                match p10_candidates.get(&pkey) {
                                    Some(prev) if prev.0 >= sup => {}
                                    _ => {
                                        p10_candidates.insert(
                                            pkey,
                                            (sup, vfn.to_string(), pfn.to_string(), rts),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let mut ranked_p10: Vec<_> = p10_candidates.into_iter().collect();
            ranked_p10.sort_by(|a, b| {
                b.1 .0
                    .cmp(&a.1 .0)
                    .then_with(|| (!a.0 .0).cmp(&(!b.0 .0)))
                    .then_with(|| a.0 .1.cmp(&b.0 .1))
                    .then_with(|| a.0 .2.cmp(&b.0 .2))
            });

            for ((is_ms, prod_le, ps_le), (_sup, prod_fn, ps_fn, rts)) in ranked_p10 {
                if phase9_bodies.len() >= PHASE10_MAX_RECORDS {
                    break;
                }
                let fn_map = if is_ms { &fn_states_ms } else { &fn_states_vs };
                let rt_map = if is_ms { &rt_states_ms } else { &rt_states_vs };
                let chosen = if let Some(sts) = fn_map.get(&(prod_fn, ps_fn, rts)) {
                    top_n_counts(sts, 2)
                } else if let Some(sts) = rt_map.get(&rts) {
                    top_n_counts(sts, 2)
                } else {
                    vec![if is_ms {
                        common_state_17_key.clone()
                    } else {
                        common_state_01_key.clone()
                    }]
                };
                let pair: [StageShader; 2] = if is_ms {
                    [(7, prod_le), (1, ps_le)]
                } else {
                    [(0, prod_le), (1, ps_le)]
                };
                for c_st in chosen {
                    if phase9_bodies.len() >= PHASE10_MAX_RECORDS {
                        break;
                    }
                    let body = encode_record(&pair, &canonical_to_state[&c_st]);
                    let k = key_of(&body, &mut desc_cache);
                    if known_keys.insert(k.clone()) {
                        phase9_bodies.push(body);
                        if quad_canon_states.contains(&c_st) {
                            phase9_quads.push(k);
                        }
                    }
                }
            }
        }
    }

    phases.push(("ps09_exact_unseen_pairs", phase7_bodies, phase7_quads));
    phases.push(("sgd5_unseen_ms_only", phase8_bodies, phase8_quads));
    phases.push(("sgd5_unseen_fx_sig_pairs", phase9_bodies, phase9_quads));

    // Combine selected phases 0..=max_phase and deduplicate records preserving order.
    let mut final_records: Vec<Vec<u8>> = Vec::new();
    let mut seen_bodies: HashSet<Vec<u8>> = HashSet::new();
    let mut final_quads: BTreeSet<String> = observed_quads;
    let mut phase_counts: Vec<(&'static str, usize)> = Vec::new();

    for (idx, (id, recs, quads)) in phases.into_iter().enumerate() {
        phase_counts.push((id, recs.len()));
        if idx <= effective_max_phase {
            for r in recs {
                if seen_bodies.insert(r.clone()) {
                    final_records.push(r);
                }
            }
            for q in quads {
                final_quads.insert(q);
            }
        }
    }

    // Write `created-pipelines.bin`
    if !final_records.is_empty() {
        let mut w = BufWriter::new(File::create(out_pipes.join("created-pipelines.bin"))?);
        w.write_all(TAG_PSOS)?;
        for rec in &final_records {
            w.write_all(&(rec.len() as u32).to_le_bytes())?;
            w.write_all(rec)?;
        }
        w.flush()?;
    }

    // Write `created-shaders.bin`
    if !shaders_map.is_empty() {
        let mut w = BufWriter::new(File::create(out_pipes.join("created-shaders.bin"))?);
        w.write_all(TAG_SHADERS)?;
        let mut keys: Vec<ShaderHashLe> = shaders_map.keys().copied().collect();
        keys.sort_unstable();
        for k in keys {
            if let Some(container) = shaders_map.get(&k) {
                w.write_all(&(container.len() as u32).to_le_bytes())?;
                w.write_all(container)?;
            }
        }
        w.flush()?;
    }

    // Write `quad-pipelines.txt`
    if !final_quads.is_empty() {
        let mut content = String::with_capacity(final_quads.len() * 34);
        for q in &final_quads {
            content.push_str(q);
            content.push('\n');
        }
        fs::write(out_pipes.join("quad-pipelines.txt"), content)?;
    }

    let report = CatalogBuildReport {
        pipelines_written: final_records.len(),
        shaders_written: shaders_map.len(),
        quads_written: final_quads.len(),
        seed_count: seed_bodies.len(),
        ps09_ms_pairs: rpf_data.ps09_ms_pairs.len(),
        ps09_vs_pairs: rpf_data.ps09_vs_pairs.len(),
        ps09_ms_only: rpf_data.ps09_ms_only.len(),
        ps09_vs_only: rpf_data.ps09_vs_only.len(),
        phase_counts,
    };

    log(format!(
        "CATALOG_READY seeds={} pipelines={} shaders={} quads={} (PS09: MS+PS={} VS+PS={} MS-only={} VS-only={})",
        report.seed_count,
        report.pipelines_written,
        report.shaders_written,
        report.quads_written,
        report.ps09_ms_pairs,
        report.ps09_vs_pairs,
        report.ps09_ms_only,
        report.ps09_vs_only
    ));

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blake3_short16_matches_be_hex_packed_le() {
        let data = b"hello remono shader";
        let hex = blake3::hash(data).to_hex();
        let expected_u64 = u64::from_str_radix(&hex.as_str()[..16], 16).unwrap();
        assert_eq!(blake3_short16_le(data), expected_u64.to_le_bytes());
    }

    #[test]
    fn split_fx_wrapped_parses_suffix_cleanly() {
        assert_eq!(
            split_fx_wrapped("DrawMesh_1A2b3c4D_Wrapped"),
            ("1a2b3c4d".to_string(), "DrawMesh".to_string())
        );
        assert_eq!(
            split_fx_wrapped("PlainShaderName"),
            (String::new(), "PlainShaderName".to_string())
        );
    }

    #[test]
    fn normalize_and_canonical_zero_padding_identically() {
        let mut st_a = vec![1u8];
        st_a.extend_from_slice(&21u32.to_le_bytes());
        st_a.extend_from_slice(&60u32.to_le_bytes());
        let mut body_a = vec![0x11u8; 60];
        body_a[18] = 0xAA;
        body_a[19] = 0xBB;
        body_a[56..60].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        st_a.extend_from_slice(&body_a);

        let mut st_b = vec![1u8];
        st_b.extend_from_slice(&21u32.to_le_bytes());
        st_b.extend_from_slice(&60u32.to_le_bytes());
        let mut body_b = vec![0x11u8; 60];
        body_b[18] = 0x00;
        body_b[19] = 0x00;
        body_b[56..60].fill(0);
        st_b.extend_from_slice(&body_b);

        assert_eq!(normalize_state_bytes(&st_a), normalize_state_bytes(&st_b));
        assert_eq!(canonical_state_key(&st_a), canonical_state_key(&st_b));
    }

    #[test]
    fn fallback_state_describes_and_hashes_cleanly() {
        let st = fallback_default_graphics_state(true);
        let desc = describe_state(&st);
        assert!(desc.contains("DXGI_FORMAT(28)"));
        assert!(desc.contains("NumRenderTargets: 1"));
        assert!(desc.contains("DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }"));
        let rec = encode_record(&[(7, [1, 2, 3, 4, 5, 6, 7, 8])], &st);
        let mut cache = HashMap::new();
        let k = key_of(&rec, &mut cache);
        assert_eq!(k.len(), 32);
    }

    #[test]
    fn clean_install_without_prior_catalog_does_not_fail() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("reMono");
        let cache = base.join("cache");
        let game = tmp.path().join("game");
        let out = cache.join("pipelines").join("predicted-catalog");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&game).unwrap();
        let rep = generate_expanded_catalog(&base, &cache, &game, &out, 9, |_| {}).unwrap();
        assert_eq!(rep.pipelines_written, 0);
        assert_eq!(rep.phase_counts.len(), 10);
    }

    #[test]
    #[ignore]
    fn live_parity_test_from_env() {
        let base = PathBuf::from(std::env::var("REMONO_TEST_BASE").unwrap());
        let game = PathBuf::from(std::env::var("REMONO_TEST_GAME").unwrap());
        let cache = base.join("cache");
        let tmp = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let rep = generate_expanded_catalog(&base, &cache, &game, tmp.path(), 9, |l| {
            println!("{l}");
        })
        .unwrap();
        println!("Elapsed: {:.2}s", started.elapsed().as_secs_f64());
        for (id, cnt) in &rep.phase_counts {
            println!("  phase {id:28}: {cnt}");
        }
        // Verify quad-pipelines.txt key_of() parity against generated created-pipelines.bin
        let qf = cache.join("pipelines").join("quad-pipelines.txt");
        if qf.is_file() {
            let ref_quads: HashSet<String> = fs::read_to_string(&qf)
                .unwrap()
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            let mut desc_cache = HashMap::new();
            let mut cat_keys = HashSet::new();
            iter_framed_records(
                &tmp.path().join("created-pipelines.bin"),
                TAG_PSOS,
                MAX_PIPELINE_RECORD_BYTES,
                |body| {
                    cat_keys.insert(key_of(&body, &mut desc_cache));
                },
            );
            let matched = ref_quads.iter().filter(|k| cat_keys.contains(*k)).count();
            println!(
                "QUAD_KEY_PARITY: {matched}/{} ({:.1}%)",
                ref_quads.len(),
                100.0 * matched as f64 / ref_quads.len().max(1) as f64
            );
            assert!(matched * 100 >= ref_quads.len() * 95, "quad key parity dropped below 95%");
        }
        assert!(rep.pipelines_written > 180_000, "expected >180k pipelines, got {}", rep.pipelines_written);
        assert!(rep.shaders_written > 20_000, "expected >20k shaders, got {}", rep.shaders_written);
    }
}
