//! Static samplers given to NVIDIA's Windows driver in one order in every run.
//!
//! The driver gives each distinct static sampler a place in a table of the
//! device's when a root signature with it is made, first come first served,
//! and a compiled pipeline holds its samplers' places. So does its cached
//! blob (`super::blobs`), and the driver takes the blob in a later run
//! whatever the places are then: the pipeline samples through other samplers,
//! with no error. The pipeline workers' order differs from run to run, so a
//! first start was right and the next ones showed blocky shadows and dark
//! skin (upstream #1858, #3431; gamingwithhomie/larp #1554, #1607).
//!
//! So the title's 27 static samplers ([`TITLE`]) are made right after the
//! device, in the table's order, and kept ([`prime`]). The places are part of
//! a blob's name ([`places`]): blobs written before this are not read.
//! Only reMono's own blob names change: the serialized root signatures stay
//! byte for byte the same, so the driver's own shader cache still serves
//! what it holds, and pipelines without static samplers, AMD, Intel and Wine
//! are as before.

use std::sync::{Mutex, OnceLock};

use larp_shader::emit::StaticSampler;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4};

/// Filter, the three address modes, LOD bias (bits), anisotropy, comparison,
/// border, least and greatest LOD (bits).
pub(super) type Words = [u32; 10];

/// Every static sampler of the title's shaders and of `shaders/replace`
/// (25 from upstream #1858 + 2 pixel-shader samplers from #3431).
/// Append only: an entry's index is its place, which blobs are named by.
pub(super) const TITLE: [Words; 27] = [
    [0x15, 0x3, 0x3, 0x3, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x1, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x3, 0x3, 0x3, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x14, 0x3, 0x3, 0x3, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x95, 0x4, 0x4, 0x3, 0x0, 0x1, 0x4, 0x2, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x3, 0x0, 0x1, 0x1, 0x2, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x1, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x95, 0x3, 0x3, 0x3, 0x0, 0x1, 0x4, 0x0, 0x0, 0x41400000],
    [0x14, 0x1, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x1, 0x1, 0x1, 0x0, 0x4, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x3, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x14, 0x1, 0x1, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x4, 0x4, 0x4, 0x0, 0x4, 0x1, 0x0, 0x0, 0x41400000],
    [0x14, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x3, 0x3, 0x3, 0x0, 0x4, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x3, 0x3, 0x3, 0x0, 0x8, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x1, 0x1, 0x1, 0xbfc00000, 0x2, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x2, 0x0, 0x41400000],
    [0x15, 0x1, 0x1, 0x1, 0xbf000000, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x3, 0x4, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x4, 0x4, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x3, 0x3, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    // #3431: remaining two pixel-shader static samplers (linear mirror, point clamp/clamp/wrap)
    [0x15, 0x2, 0x2, 0x2, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x3, 0x3, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
];

/// Appended 16x anisotropic static samplers primed at places `27..30` so
/// promoted world & water foam/ripple pipelines keep stable cache places
/// across restarts without shifting any existing `TITLE[0..27]` index.
const TITLE_ANISO16: [Words; 3] = [
    [0x55, 0x1, 0x1, 0x1, 0x0, 0x10, 0x1, 0x0, 0x0, 0x41400000], // wrap 16x
    [0x55, 0x4, 0x4, 0x4, 0x0, 0x10, 0x1, 0x0, 0x0, 0x41400000], // border 16x
    [0x55, 0x3, 0x3, 0x3, 0x0, 0x10, 0x1, 0x0, 0x0, 0x41400000], // clamp 16x
];

/// Index of the cracked car-window glass sampler (`-1.5` bias, `2x` aniso)
/// that must NEVER be promoted to 16x anisotropic filtering.
const CRACKED_GLASS_INDEX: usize = 18;

/// Pixel shaders whose trilinear wrap sampler (`TITLE[1]`) renders ocean foam
/// and water ripples and benefits from 16x anisotropic promotion.
const WATER_ANISO_SHADERS: [&str; 1] = ["87e1b24c2ba5f304"];

fn primed_word(index: usize) -> Option<&'static Words> {
    if let Some(w) = TITLE.get(index) {
        Some(w)
    } else {
        TITLE_ANISO16.get(index - TITLE.len())
    }
}

fn static_aniso_16x_env() -> Option<bool> {
    static ENV: OnceLock<Option<bool>> = OnceLock::new();
    *ENV.get_or_init(|| {
        match std::env::var("LARP_REMONO_STATIC_ANISO_16X")
            .ok()
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("0" | "off" | "false" | "no") => Some(false),
            Some("1" | "on" | "true" | "yes") => Some(true),
            _ => None,
        }
    })
}

/// Whether static anisotropic promotion (including 16x water foam/ripples on
/// `87e1b24c2ba5f304` while skipping cracked car-window glass `TITLE[18]`) is
/// enabled. Follows `crate::sampler::aniso_16x_enabled()` (auto ON on `>= 5 GiB`,
/// auto OFF on 4 GB-class GPUs); opt out with `LARP_REMONO_STATIC_ANISO_16X=0`.
pub(crate) fn static_aniso_16x_enabled() -> bool {
    static_aniso_16x_env().unwrap_or_else(crate::sampler::aniso_16x_enabled)
}

/// Returns the static samplers for `shader_hash`, promoting non-compute world
/// anisotropic static samplers and water foam/ripple trilinear wrap samplers
/// (`87e1b24c2ba5f304`) to 16x while preserving `TITLE[18]` (cracked car glass).
pub(crate) fn given(shader_hash: &str, compute: bool, samplers: &[StaticSampler]) -> Vec<StaticSampler> {
    given_with(shader_hash, compute, samplers, static_aniso_16x_enabled())
}

fn given_with(shader_hash: &str, compute: bool, samplers: &[StaticSampler], enable: bool) -> Vec<StaticSampler> {
    if !enable || compute || samplers.is_empty() {
        return samplers.to_vec();
    }
    let is_water = WATER_ANISO_SHADERS.contains(&shader_hash);
    samplers
        .iter()
        .map(|s| {
            let mut out = s.clone();
            let w = words(&out);
            // Never touch the cracked car-window glass sampler (`-1.5` bias).
            if w == TITLE[CRACKED_GLASS_INDEX] {
                return out;
            }
            // Existing world anisotropic static samplers (`TITLE[10, 14, 16, 17]`) -> 16x.
            if out.filter == 0x55
                && out.mip_lod_bias == 0.0
                && out.comparison == 1
                && out.border == 0
                && out.min_lod == 0.0
                && out.max_lod == 12.0
                && out.max_anisotropy < 16
                && matches!(out.address, [1, 1, 1] | [3, 3, 3] | [4, 4, 4])
            {
                out.max_anisotropy = 16;
                return out;
            }
            // Water surface foam/ripples (`PS_ResolveWaterSurface`, trilinear wrap) -> 16x.
            if is_water && w == TITLE[1] {
                out.filter = 0x55;
                out.max_anisotropy = 16;
            }
            out
        })
        .collect()
}

/// Part of the name of every blob with static samplers ([`places`]). Bumped
/// when a release must pass over earlier blobs with static samplers on native
/// Windows NVIDIA without touching serialized root signatures or the driver's
/// own shader cache.
const GENERATION: u32 = 1;

/// The samplers made, by place, and their root signatures: kept, so that the
/// driver keeps the places.
struct Made {
    samplers: Vec<Words>,
    _roots: Vec<ID3D12RootSignature>,
}

// SAFETY: D3D12 objects are free-threaded; these are only held.
unsafe impl Send for Made {}

/// Set by [`prime`] where the order matters (NVIDIA, native Windows).
static MADE: OnceLock<Mutex<Made>> = OnceLock::new();

/// Makes the title's samplers in their order. Called right after the device
/// is made, before anything else has a static sampler.
pub(crate) fn prime(device: &ID3D12Device) {
    if crate::host::on_wine() || !nvidia(device) {
        return;
    }
    let total = TITLE.len() + TITLE_ANISO16.len();
    let mut roots = Vec::with_capacity(total);
    let mut primed = Vec::with_capacity(total);
    for w in TITLE.iter().chain(TITLE_ANISO16.iter()) {
        match root_with(device, w) {
            Ok(root) => {
                roots.push(root);
                primed.push(*w);
            }
            Err(e) => {
                tracing::warn!(error = %e, sampler = ?w, "static samplers: one was refused, pipelines with any are not kept");
                let _ = MADE.set(Mutex::new(Made { samplers: Vec::new(), _roots: roots }));
                return;
            }
        }
    }
    tracing::info!(
        samplers = roots.len(),
        static_aniso_16x = static_aniso_16x_enabled(),
        "static samplers: made first, in a fixed order (NVIDIA, LARP_REMONO_STATIC_ANISO_16X)"
    );
    let _ = MADE.set(Mutex::new(Made { samplers: primed, _roots: roots }));
}

/// What the name of a blob takes besides its root signature: the places of
/// its samplers. Empty without samplers and where the order does not matter.
/// For a sampler not in [`TITLE`] the place is this run's own, and so is the
/// name: a later run never reads the blob. Call before the root signature is
/// made.
pub(crate) fn places(device: &ID3D12Device, samplers: &[StaticSampler]) -> Vec<u8> {
    let Some(made) = MADE.get().filter(|_| !samplers.is_empty()) else {
        return Vec::new();
    };
    let mut made = made.lock().unwrap_or_else(|e| e.into_inner());
    let Made { samplers: list, _roots: roots } = &mut *made;
    let mut run_own = false;
    let name = places_in(
        list,
        samplers,
        || {
            run_own = true;
            run()
        },
        |w| match root_with(device, w) {
            Ok(root) => roots.push(root),
            Err(e) => tracing::warn!(error = %e, "static samplers: refused"),
        },
    );
    drop(made);
    let (name, order_own) = with_order(name, super::sampler_order::order(device));
    if run_own || order_own {
        RUN_OWN.set(true);
    }
    name
}

/// Appends the verified cross-process sampler-numbering ID to `name`, returning whether
/// blobs produced in this run are process-local (`Order::OwnRun`).
fn with_order(mut name: Vec<u8>, order: super::sampler_order::Order) -> (Vec<u8>, bool) {
    use super::sampler_order::Order;
    match order {
        Order::Proven(id) => name.extend(id),
        Order::Unknown => name.extend(b"unchecked"),
        Order::OwnRun => name.extend(run().to_le_bytes()),
    }
    (name, order == Order::OwnRun)
}

/// Marker bytes folded into the warm pipeline manifest (`super::manifest`).
pub(super) fn markers(device: &ID3D12Device) -> Vec<u8> {
    let mut base = identity().to_vec();
    base.extend_from_slice(if static_aniso_16x_enabled() { b":aniso16" } else { b":aniso0" });
    if MADE.get().is_none() {
        return base;
    }
    with_order(base, super::sampler_order::order(device)).0
}

thread_local! {
    /// A name [`places`] made on this thread since [`take_run_own`] holds
    /// this run's own number.
    static RUN_OWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a name [`places`] made on this thread since the last call holds
/// this run's own number: its blob is never read in a later run, which must
/// not pass the pipeline over for it (`super::manifest`).
pub(crate) fn take_run_own() -> bool {
    RUN_OWN.replace(false)
}

/// What [`places`] puts in this run's names, for the identity of the
/// pipelines' warm manifest (`super::manifest`): nothing where the order does
/// not matter, the places of [`TITLE`] when [`prime`] made it whole, or this
/// run's own places when it refused one.
pub(crate) fn identity() -> &'static [u8] {
    let Some(made) = MADE.get() else {
        return b"unordered";
    };
    let made = made.lock().unwrap_or_else(|e| e.into_inner());
    if made.samplers.starts_with(&TITLE) {
        b"title places"
    } else {
        b"this run's places"
    }
}

fn places_in(
    made: &mut Vec<Words>,
    samplers: &[StaticSampler],
    mut run: impl FnMut() -> u128,
    mut unlisted: impl FnMut(&Words),
) -> Vec<u8> {
    let mut places = Vec::with_capacity(samplers.len());
    for s in samplers {
        let w = words(s);
        let place = made.iter().position(|m| *m == w).unwrap_or_else(|| {
            tracing::warn!(sampler = ?w, "static samplers: one not in the list, its pipelines are compiled at every start");
            unlisted(&w);
            made.push(w);
            made.len() - 1
        });
        places.push((place as u32, (primed_word(place) != Some(&w)).then(|| run())));
    }
    encode(&places)
}

fn encode(places: &[(u32, Option<u128>)]) -> Vec<u8> {
    if places.is_empty() {
        return Vec::new();
    }
    let mut name = b"sampler places".to_vec();
    name.extend(GENERATION.to_le_bytes());
    for &(place, run) in places {
        name.extend(place.to_le_bytes());
        if let Some(run) = run {
            name.extend(run.to_le_bytes());
        }
    }
    name
}

pub(super) fn run() -> u128 {
    static RUN: OnceLock<u128> = OnceLock::new();
    *RUN.get_or_init(|| std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_nanos()) ^ u128::from(std::process::id()) << 96)
}

fn nvidia(device: &ID3D12Device) -> bool {
    // SAFETY: plain calls on live objects.
    unsafe {
        CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid()))
            .and_then(|a| a.GetDesc1())
            .is_ok_and(|d| d.VendorId == 0x10de)
    }
}

fn words(s: &StaticSampler) -> Words {
    let [u, v, w] = s.address;
    [
        s.filter,
        u,
        v,
        w,
        s.mip_lod_bias.to_bits(),
        s.max_anisotropy,
        s.comparison,
        s.border,
        s.min_lod.to_bits(),
        s.max_lod.to_bits(),
    ]
}

pub(super) fn desc(w: &Words, register: u32) -> D3D12_STATIC_SAMPLER_DESC {
    D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER(w[0] as i32),
        AddressU: D3D12_TEXTURE_ADDRESS_MODE(w[1] as i32),
        AddressV: D3D12_TEXTURE_ADDRESS_MODE(w[2] as i32),
        AddressW: D3D12_TEXTURE_ADDRESS_MODE(w[3] as i32),
        MipLODBias: f32::from_bits(w[4]),
        MaxAnisotropy: w[5],
        ComparisonFunc: D3D12_COMPARISON_FUNC(w[6] as i32),
        BorderColor: D3D12_STATIC_BORDER_COLOR(w[7] as i32),
        MinLOD: f32::from_bits(w[8]),
        MaxLOD: f32::from_bits(w[9]),
        ShaderRegister: register,
        RegisterSpace: 0,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    }
}

fn root_with(device: &ID3D12Device, w: &Words) -> windows::core::Result<ID3D12RootSignature> {
    root_signature(device, &[], &[desc(w, 0)])
}

pub(super) fn root_signature(
    device: &ID3D12Device,
    params: &[D3D12_ROOT_PARAMETER],
    samplers: &[D3D12_STATIC_SAMPLER_DESC],
) -> windows::core::Result<ID3D12RootSignature> {
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        NumStaticSamplers: samplers.len() as u32,
        pStaticSamplers: samplers.as_ptr(),
        ..Default::default()
    };
    // SAFETY: the description points at the slices, which live through the
    // call; the blob is read before it is released.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
        let blob = blob.ok_or_else(windows::core::Error::empty)?;
        let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        device.CreateRootSignature(0, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampler(w: &Words) -> StaticSampler {
        StaticSampler {
            filter: w[0],
            address: [w[1], w[2], w[3]],
            mip_lod_bias: f32::from_bits(w[4]),
            max_anisotropy: w[5],
            comparison: w[6],
            border: w[7],
            min_lod: f32::from_bits(w[8]),
            max_lod: f32::from_bits(w[9]),
        }
    }

    #[test]
    fn the_titles_samplers_are_distinct() {
        let distinct: std::collections::HashSet<_> = TITLE.iter().collect();
        assert_eq!(distinct.len(), TITLE.len());
    }

    #[test]
    fn a_blob_is_named_for_the_numbering_it_was_made_in() {
        use super::super::sampler_order::Order;
        let name = |order| with_order(b"places".to_vec(), order);
        let orders = [Order::Proven([1; 8]), Order::Proven([2; 8]), Order::Unknown, Order::OwnRun];
        for (i, a) in orders.into_iter().enumerate() {
            assert_eq!(name(a), name(a), "the same in every start");
            assert_eq!(name(a).1, a == Order::OwnRun, "kept for later runs");
            for b in &orders[i + 1..] {
                assert_ne!(name(a).0, name(*b).0);
            }
        }
    }

    #[test]
    fn places_lookup_encodes_title_and_unlisted_with_generation() {
        use std::cell::Cell;
        let root = b"a serialized root signature".as_slice();
        let named = |places: &[u8]| super::super::blobs::name("compute", &[root, places].concat(), &[b"code"], "");
        let tag = |places: &[u32]| {
            let mut bytes = b"sampler places".to_vec();
            bytes.extend(GENERATION.to_le_bytes());
            places.iter().for_each(|p| bytes.extend(p.to_le_bytes()));
            bytes
        };
        let run_id = 0x0123_4567_89ab_cdef_0011_2233_4455_6677u128;
        let runs = Cell::new(0);
        let run = || {
            runs.set(runs.get() + 1);
            run_id
        };
        let made_now = Cell::new(0);
        let mut made = TITLE.to_vec();

        for (i, w) in TITLE.iter().enumerate() {
            let now = places_in(&mut made, &[sampler(w)], run, |_| made_now.set(made_now.get() + 1));
            assert_eq!(now, tag(&[i as u32]));
        }
        let two = places_in(&mut made, &[sampler(&TITLE[3]), sampler(&TITLE[5])], run, |_| unreachable!());
        assert_eq!(two, tag(&[3, 5]));
        assert_eq!((runs.get(), made_now.get(), made.len()), (0, 0, TITLE.len()));

        let mut other = TITLE[0];
        other[4] = 0.25f32.to_bits();
        let first = places_in(&mut made, &[sampler(&TITLE[2]), sampler(&other)], run, |w| {
            assert_eq!(*w, other);
            made_now.set(made_now.get() + 1);
        });
        let mut own = tag(&[2, TITLE.len() as u32]);
        own.extend(run_id.to_le_bytes());
        assert_eq!(first, own);
        assert_eq!((runs.get(), made_now.get(), made.len(), made[TITLE.len()]), (1, 1, TITLE.len() + 1, other));
        assert!(places_in(&mut made, &[], run, |_| unreachable!()).is_empty());
        assert_eq!(named(&[]), super::super::blobs::name("compute", root, &[b"code"], ""));
    }

    #[test]
    fn static_aniso_16x_promotes_water_and_world_while_skipping_cracked_glass_and_compute() {
        let water_s = sampler(&TITLE[1]);
        let glass_s = sampler(&TITLE[CRACKED_GLASS_INDEX]);
        let world_aniso4 = sampler(&TITLE[10]);

        // Water shader promotes TITLE[1] -> TITLE_ANISO16[0] (16x aniso), skips glass.
        let water_out = given_with("87e1b24c2ba5f304", false, &[water_s.clone(), glass_s.clone(), world_aniso4.clone()], true);
        assert_eq!(words(&water_out[0]), TITLE_ANISO16[0]);
        assert_eq!(words(&water_out[1]), TITLE[CRACKED_GLASS_INDEX]);
        assert_eq!(words(&water_out[2]), TITLE_ANISO16[0]);

        // Non-water pixel shader leaves TITLE[1] trilinear untouched, promotes aniso4 -> 16x, skips glass.
        let other_out = given_with("deadbeef00000000", false, &[water_s.clone(), glass_s.clone(), world_aniso4.clone()], true);
        assert_eq!(words(&other_out[0]), TITLE[1]);
        assert_eq!(words(&other_out[1]), TITLE[CRACKED_GLASS_INDEX]);
        assert_eq!(words(&other_out[2]), TITLE_ANISO16[0]);

        // Compute stage and opt-out both leave all samplers untouched.
        let cs_out = given_with("87e1b24c2ba5f304", true, &[water_s.clone(), world_aniso4.clone()], true);
        assert_eq!(words(&cs_out[0]), TITLE[1]);
        assert_eq!(words(&cs_out[1]), TITLE[10]);
        let off_out = given_with("87e1b24c2ba5f304", false, &[water_s, world_aniso4], false);
        assert_eq!(words(&off_out[0]), TITLE[1]);
        assert_eq!(words(&off_out[1]), TITLE[10]);

        // Primed list includes TITLE_ANISO16 at indices 27..30 with zero run-own fallback.
        let mut primed: Vec<Words> = TITLE.iter().chain(TITLE_ANISO16.iter()).copied().collect();
        let mut ran = 0;
        for (idx, w) in TITLE_ANISO16.iter().enumerate() {
            let p = places_in(&mut primed, &[sampler(w)], || { ran += 1; 99 }, |_| unreachable!());
            let mut expect = b"sampler places".to_vec();
            expect.extend(GENERATION.to_le_bytes());
            expect.extend(((TITLE.len() + idx) as u32).to_le_bytes());
            assert_eq!(p, expect);
        }
        assert_eq!(ran, 0);
    }
}
