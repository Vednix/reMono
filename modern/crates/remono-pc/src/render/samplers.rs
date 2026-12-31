//! The engine's samplers (`docs/PC_RENDER.md`, "The device").
//!
//! It describes one in the console's words, which name the fields of the card there, and has 16 bytes for it, into which a description of the PC's
//! does not fit. So what is written there is a number: which one of those made so far it is.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use remono_game::settings::{MIP_AUTO, MIP_AUTO_SOFT, MIP_NONE};
use windows::Win32::Graphics::Direct3D12::*;

use super::records::Numbers;

const TAG: u32 = u32::from_le_bytes(*b"smPC");
/// Room for as many as differ. (The engine has 128 at a time.)
const ROOM: usize = 4096;

/// The engine's samplers for rays lie so many places behind those for pictures. (The converter's rule, `emit::with_samplers_for_rays`, has the number, too.)
pub(super) const RAYS: u32 = 128;
/// And those with no more texels at a slant than the engine asks for so many (`emit::with_samplers_as_described`): for paint that cuts the mask of its
/// pattern off at a limit. The mean of 16 texels along a slant is so pale where a line is thin that all of it was cut away.
pub(super) const DESCRIBED: u32 = 256;

/// A sampler's record.
pub(super) type Record = [u32; 4];
/// `D3D12_SAMPLER_DESC` as words.
pub(super) type Desc = [u32; 13];

pub(super) struct Samplers {
    numbers: Numbers<Desc>,
    /// Texels an anisotropic sampler takes at least, and whether those that only mix two levels become such ones.
    finer: (u32, bool),
    /// What the player wants added to the level they read.
    bias: fn() -> Option<f32>,
}

impl Samplers {
    pub(super) fn new() -> Samplers {
        Samplers { numbers: Numbers::new(ROOM), finer: finer(), bias }
    }

    /// What the engine keeps for the sampler it describes: the one for pictures, the one for rays ([`for_its_upscaler`]), and the one
    /// that is only as fine as it says ([`DESCRIBED`]). `None`: there is no
    /// room for another one.
    pub(super) fn record(&self, described: &[u32; 27]) -> Option<Record> {
        let own = plain(described);
        let d = sharpened(own, self.finer);
        let number = |d: D3D12_SAMPLER_DESC| {
            // SAFETY: 52 bytes of numbers.
            let words = unsafe { (&raw const d).cast::<Desc>().read() };
            Some(u32::from(self.numbers.number(&words)?))
        };
        let bias = (self.bias)();
        let shown = |d| number(bias.map_or(d, |bias| moved(d, bias)));
        let seen = shown(d)?;
        Some([TAG, seen, number(for_its_upscaler(d, f32::from_bits(described[12])))?, shown(own)?])
    }

    /// What a record says: the sampler for pictures, the one for rays, and the one as the engine describes it.
    pub(super) fn read(&self, r: &Record) -> Option<[&Desc; 3]> {
        (r[0] == TAG).then(|| Some([self.numbers.at(r[1] as usize)?, self.numbers.at(r[2] as usize)?, self.numbers.at(r[3] as usize)?])).flatten()
    }
}

/// `LARP_ANISO`: 16 texels unless it says otherwise (0: as the engine wants it, which is one). `LARP_ANISO_ALL=0`: only for the samplers that ask for
/// several themselves. (The engine has the writing on trucks and the like read by others: seen from the side it was a smear with 16 texels, too.)
fn finer() -> (u32, bool) {
    static SAID: OnceLock<(u32, bool)> = OnceLock::new();
    *SAID.get_or_init(|| {
        let var = |name| std::env::var(name).ok();
        let texels = var("LARP_ANISO").and_then(|v| v.trim().parse::<u32>().ok()).map_or(16, |n| n.min(16));
        (texels, var("LARP_ANISO_ALL").is_none_or(|v| v.trim() != "0"))
    })
}

/// What the player wants added to the level of every sampler of surfaces, the bits of it ([`remono_game::settings::Target::MipBias`]).
static BIAS: AtomicU32 = AtomicU32::new(0);

/// Counts for the samplers the engine makes from then on, which it does as it starts.
pub(crate) fn set_bias(bias: Option<f64>) {
    BIAS.store((bias.unwrap_or(0.0) as f32).to_bits(), Relaxed);
}

fn bias() -> Option<f32> {
    let wanted = f32::from_bits(BIAS.load(Relaxed));
    if wanted == 0.0 {
        return None;
    }
    let part = super::upscaler::part();
    let added = added(wanted, part);
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::info!("PC renderer: {added:+.3} is added to the level of textures (part of the output that is drawn: {part:?})"));
    Some(added)
}

/// `part`: how much of the output's width is drawn for an upscaler of ours. The scene has fewer pixels than the screen then, and textures would be read
/// a level too coarse for it; NVIDIA's guide for DLSS wants one level more on top.
fn added(wanted: f32, part: Option<f32>) -> f32 {
    let coarser = part.filter(|&p| p > 0.0).map(f32::log2);
    match f64::from(wanted) {
        MIP_AUTO => coarser.map_or(0.0, |c| c - 1.0),
        MIP_AUTO_SOFT => coarser.unwrap_or(0.0),
        MIP_NONE => 0.0,
        _ => wanted,
    }
}

/// The engine has a second number to add to a sampler's level (`second`, word 12): `log2(drawn / output) - 1` for those of its materials while an
/// upscaler makes the picture larger, 0 for all others. The program that lights what a ray hits needs it: it takes glass for solid where the glass's
/// texture says so, and a level too coarse knows of no clear glass at all, so that no daylight came through a window. So that program has samplers
/// of its own with it ([`RAYS`]). In the picture it is left out unless the player asks for it (F1's "Auto (DLSS)" is the same number): with it for
/// everything, surfaces took a card twice the time (9.6 and 18.2 ms at 3440x1440), and asphalt, carpets and cloth had waves.
/// The console's card has it in steps from -2 to 31/16.
fn for_its_upscaler(mut d: D3D12_SAMPLER_DESC, second: f32) -> D3D12_SAMPLER_DESC {
    if second.is_finite() && second != 0.0 {
        d.MipLODBias = (d.MipLODBias + second.clamp(-2.0, 31.0 / 16.0)).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
    }
    d
}

/// With `bias` added to the level it reads. (Not where a sampler compares, or takes the least or greatest, or reads one level alone, or mixes no texels:
/// those are for calculations. From reMono's `mip_bias.rs`, GPL-3.0-or-later.)
fn moved(mut d: D3D12_SAMPLER_DESC, bias: f32) -> D3D12_SAMPLER_DESC {
    let filter = d.Filter.0;
    let looks = filter >> 7 == 0 && d.ComparisonFunc.0 <= 1 && d.MinLOD < d.MaxLOD && filter & 0x54 != 0;
    if bias != 0.0 && looks {
        d.MipLODBias = (d.MipLODBias + bias).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
    }
    d
}

/// The engine's description as the PC has it. Its words: flags; how it mixes texels when it magnifies and when it shrinks (0 not, 1 four of them,
/// 2 and 3 the same with several samples), levels (0: there is only the first, 1 not, 2 two of them) and depth; what it makes of the texels (0 their mix,
/// 1 the least, 2 the greatest); how it goes on past the edges, three words; the least and the greatest level and what is added to it (decimals);
/// another such ([`for_its_upscaler`]); samples; two words on those; the comparison; the colour past the edges, four words; the rest is the console's.
fn plain(w: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    const COMPARES: std::ops::RangeInclusive<u32> = 2..=7;
    let number = |i: usize| f32::from_bits(w[i]);
    let mixes = |f: u32| u32::from(f == 1 || f == 3);
    let several = w[1] >= 2 || w[2] >= 2;
    // (There the instruction says that it compares, and the sampler only how. Here a sampler that compares is another one.)
    let makes = match w[5] {
        1 => 2,
        2 => 3,
        _ => u32::from(COMPARES.contains(&w[16])),
    };
    let filter = if several { 0x55 } else { mixes(w[2]) << 4 | mixes(w[1]) << 2 | u32::from(w[3] == 2) };
    let past = |i: usize| D3D12_TEXTURE_ADDRESS_MODE(w[i] as i32);
    D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER((makes << 7 | filter) as i32),
        AddressU: past(6),
        AddressV: past(7),
        AddressW: past(8),
        MipLODBias: number(11),
        MaxAnisotropy: if several { w[13].clamp(1, 16) } else { 1 },
        ComparisonFunc: D3D12_COMPARISON_FUNC(w[16].max(1) as i32),
        BorderColor: [17, 18, 19, 20].map(number),
        MinLOD: number(9),
        MaxLOD: number(if w[3] == 0 { 9 } else { 10 }),
    }
}

/// The picture setting of every game on the PC: surfaces seen at a slant are read with up to `texels` samples. (Not where a sampler compares, or takes
/// the least or greatest, or reads one level alone: those are for calculations.)
fn sharpened(mut d: D3D12_SAMPLER_DESC, (texels, all): (u32, bool)) -> D3D12_SAMPLER_DESC {
    let filter = d.Filter.0;
    let looks = filter >> 7 == 0 && d.ComparisonFunc.0 <= 1 && d.MinLOD < d.MaxLOD;
    let (several, two_levels) = (filter & 0x40 != 0, filter & 0x15 == 0x15);
    if texels >= 2 && looks && (several || two_levels && all) {
        d.Filter = D3D12_FILTER_ANISOTROPIC;
        d.MaxAnisotropy = d.MaxAnisotropy.max(texels).min(16);
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::textures::as_desc;

    fn described(filters: [u32; 3], makes: u32, compares: u32) -> [u32; 27] {
        let mut w = [0; 27];
        w[1..4].copy_from_slice(&filters);
        (w[5], w[16]) = (makes, compares);
        w[6..9].copy_from_slice(&[1, 2, 3]);
        (w[9], w[10], w[11], w[13]) = (0, 8f32.to_bits(), (-0.5f32).to_bits(), 1);
        w[17..21].copy_from_slice(&[1f32, 0.5, 0.25, 1.0].map(f32::to_bits));
        w
    }

    #[test]
    fn a_sampler_is_the_same_on_the_pc() {
        let filter = |filters, makes, compares| plain(&described(filters, makes, compares)).Filter;
        assert_eq!(filter([0, 0, 1], 0, 0), D3D12_FILTER_MIN_MAG_MIP_POINT);
        assert_eq!(filter([1, 1, 2], 0, 0), D3D12_FILTER_MIN_MAG_MIP_LINEAR);
        assert_eq!(filter([1, 0, 1], 0, 0), D3D12_FILTER_MIN_POINT_MAG_LINEAR_MIP_POINT);
        assert_eq!(filter([1, 1, 1], 0, 4), D3D12_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT);
        assert_eq!(filter([1, 1, 1], 0, 8), D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT, "always is no comparison");
        assert_eq!(filter([1, 1, 2], 1, 0), D3D12_FILTER_MINIMUM_MIN_MAG_MIP_LINEAR);
        assert_eq!(filter([0, 0, 1], 2, 0), D3D12_FILTER_MAXIMUM_MIN_MAG_MIP_POINT);
        assert_eq!(filter([3, 3, 2], 0, 0), D3D12_FILTER_ANISOTROPIC);
        let d = plain(&described([3, 3, 2], 0, 0));
        assert_eq!((d.AddressU.0, d.AddressV.0, d.AddressW.0, d.MaxAnisotropy, d.ComparisonFunc.0), (1, 2, 3, 1, 1));
        assert_eq!((d.MipLODBias, d.MinLOD, d.MaxLOD, d.BorderColor), (-0.5, 0.0, 8.0, [1.0, 0.5, 0.25, 1.0]));
        assert_eq!(plain(&described([1, 1, 0], 0, 0)).MaxLOD, 0.0, "only the first level");
    }

    #[test]
    fn slanted_surfaces_are_read_with_more_texels() {
        let of = |filters, makes, compares, finer| {
            let d = sharpened(plain(&described(filters, makes, compares)), finer);
            (d.Filter, d.MaxAnisotropy)
        };
        assert_eq!(of([3, 3, 2], 0, 0, (16, false)), (D3D12_FILTER_ANISOTROPIC, 16));
        assert_eq!(of([3, 3, 2], 0, 0, (0, false)), (D3D12_FILTER_ANISOTROPIC, 1));
        assert_eq!(of([1, 1, 2], 0, 0, (16, false)), (D3D12_FILTER_MIN_MAG_MIP_LINEAR, 1));
        assert_eq!(of([1, 1, 2], 0, 0, (8, true)), (D3D12_FILTER_ANISOTROPIC, 8));
        assert_eq!(of([1, 1, 2], 0, 4, (8, true)), (D3D12_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR, 1));
        assert_eq!(of([3, 3, 2], 2, 0, (8, true)), (D3D12_FILTER_MAXIMUM_ANISOTROPIC, 1));
        assert_eq!(of([3, 3, 0], 0, 0, (8, true)), (D3D12_FILTER_ANISOTROPIC, 1), "one level");
    }

    #[test]
    fn surfaces_are_read_finer_or_coarser() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} {b}");
        let (auto, soft) = (MIP_AUTO as f32, MIP_AUTO_SOFT as f32);
        near(added(auto, Some(0.5)), -2.0);
        near(added(auto, Some(2.0 / 3.0)), -1.585);
        near(added(soft, Some(0.5)), -1.0);
        assert_eq!([added(auto, None), added(soft, None), added(-1.5, None), added(0.5, Some(0.5))], [0.0, 0.0, -1.5, 0.5]);
        let of = |filters, makes, compares, by| moved(plain(&described(filters, makes, compares)), by).MipLODBias;
        assert_eq!(of([1, 1, 2], 0, 0, -1.0), -1.5, "on top of the engine's own");
        assert_eq!(of([3, 3, 2], 0, 0, -20.0), D3D12_MIP_LOD_BIAS_MIN);
        for kept in [of([1, 1, 2], 0, 4, -1.0), of([1, 1, 2], 1, 0, -1.0), of([1, 1, 0], 0, 0, -1.0), of([0, 0, 2], 0, 0, -1.0), of([1, 1, 2], 0, 0, 0.0)] {
            assert_eq!(kept, -0.5);
        }
    }

    /// Without it the glass of a window was solid to every ray (its texture is 1024 texels wide, of which 128 are loaded).
    #[test]
    fn what_the_engine_adds_for_its_upscaler_is_for_the_rays_alone() {
        let level = |second: f32, bias: fn() -> Option<f32>| {
            let all = Samplers { numbers: Numbers::new(3), finer: (16, true), bias };
            let mut w = described([1, 1, 2], 0, 0);
            w[12] = second.to_bits();
            let [seen, by_rays, _] = all.read(&all.record(&w).unwrap()).unwrap().map(|d| as_desc::<D3D12_SAMPLER_DESC, 13>(d).MipLODBias);
            [seen, by_rays]
        };
        assert_eq!(level(-1.75, || None), [-0.5, -2.25], "on top of its first number");
        assert_eq!([level(0.0, || None), level(f32::NAN, || None)], [[-0.5; 2]; 2]);
        assert_eq!(level(-9.0, || None), [-0.5, -2.5], "no more than the console's card can");
        assert_eq!(level(-1.75, || Some(-1.0)), [-1.5, -2.25], "the player's is for the picture");
        assert_eq!(level(-1.75, || Some(added(MIP_NONE as f32, Some(0.5)))), [-0.5, -2.25], "neither");
    }

    /// A pattern's thin lines went from the paint of cars seen at a slant.
    #[test]
    fn one_of_them_takes_no_more_texels_than_the_engine_asks_for() {
        let all = Samplers { numbers: Numbers::new(8), finer: (16, true), bias: || Some(-1.0) };
        let of = |filters| all.read(&all.record(&described(filters, 0, 0)).unwrap()).unwrap().map(|d| as_desc::<D3D12_SAMPLER_DESC, 13>(d));
        let texels = |filters| of(filters).map(|d| (d.Filter, d.MaxAnisotropy));
        let (many, two_levels) = ((D3D12_FILTER_ANISOTROPIC, 16), (D3D12_FILTER_MIN_MAG_MIP_LINEAR, 1));
        assert_eq!(texels([1, 1, 2]), [many, many, two_levels]);
        assert_eq!(texels([3, 3, 2]), [many, many, (D3D12_FILTER_ANISOTROPIC, 1)]);
        assert_eq!(of([1, 1, 2]).map(|d| d.MipLODBias), [-1.5, -0.5, -1.5], "the player's level counts for it");
    }

    #[test]
    fn a_record_says_which_sampler_it_is() {
        let all = Samplers { numbers: Numbers::new(2), finer: (16, false), bias: || None };
        let (a, b) = (described([1, 1, 2], 0, 0), described([0, 0, 1], 0, 0));
        let (first, second) = (all.record(&a).unwrap(), all.record(&b).unwrap());
        assert_ne!(first, second);
        assert_eq!(all.record(&a), Some(first));
        let d: D3D12_SAMPLER_DESC = as_desc(all.read(&second).unwrap()[0]);
        assert_eq!((d.Filter, d.MaxLOD), (D3D12_FILTER_MIN_MAG_MIP_POINT, 8.0));
        assert!(all.record(&described([3, 3, 2], 0, 0)).is_none(), "there is no room");
        assert!(all.read(&[0; 4]).is_none() && all.read(&[TAG, 7, 0, 0]).is_none());
    }
}
