//! The pipelines of the engine's pipeline objects ([`super::pipelines`] has them by description).
//!
//! The engine draws with an object of its device's; what it described when it created the object was written down then
//! ([`super::device::described`]). An object's address is used again when it is gone, so the description decides: another one at the same address
//! is another pipeline.
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use super::ahead::{Drawn, Wanted};
use super::created;
use super::desc::Pipeline;
use super::fast::Map;
use super::light;
use super::pipelines::{Made, Pipelines};
use super::slow::{self, On};

/// Known bake/LUT/sky/hair pixel shaders whose first-frame output is cached and
/// reused by later frames — these must always wait synchronously so initial
/// scene lighting/hair/atlases never start uninitialized.
const BAKE_PIXEL_SHADERS: [u64; 4] = [
    0xc0a7_fe77_b186_2e10,
    0x0d15_75a3_96df_e513,
    0xb7cf_d8dd_a91e_bb6b,
    0x2809_67ad_158c_ee0b,
];

/// `LARP_WAIT_PIPELINES=1` forces synchronous waits even on depth-tested world
/// geometry PSOs (useful for deterministic benchmarks or debugging).
fn wait_all_graphics() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("LARP_WAIT_PIPELINES").is_some_and(|v| v == "1");
        if on {
            tracing::info!("PC renderer: synchronous waits forced on all graphics pipelines (LARP_WAIT_PIPELINES=1)");
        }
        on
    })
}

/// `LARP_QUAD_VARIANT_WAIT=1` restores synchronous waiting on non-lasting quad
/// mask PSO variants. Off by default so draws fall back immediately to the base
/// PSO (`Program::whole`) while background workers finish compiling `Program::quad`.
fn quad_variant_waits() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("LARP_QUAD_VARIANT_WAIT").is_some_and(|v| v == "1");
        if on {
            tracing::info!("PC renderer: draws wait for quad-mask PSO variants (LARP_QUAD_VARIANT_WAIT=1)");
        }
        on
    })
}

/// Compute shaders and bake pixel shaders write persistent tables/caches and
/// must never be skipped asynchronously.
fn is_lasting(of: &Pipeline) -> bool {
    of.compute.is_some() || of.pixel.is_some_and(|h| BAKE_PIXEL_SHADERS.contains(&h))
}

/// Depth-tested 3D world geometry pipelines (`DepthEnable` + known depth format
/// + color targets, non-lasting) can compile asynchronously on worker threads
/// without stalling the render thread (zero-stall gameplay parity with Legacy).
fn is_async_geometry(of: &Pipeline) -> bool {
    !is_lasting(of)
        && of.graphics.as_ref().is_some_and(|g| {
            g.depth.DepthEnable.as_bool()
                && g.depth_format != windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN
                && g.targets.NumRenderTargets > 0
        })
}

/// After so many turns what was drawn with in them is written down ([`Drawn::lately`]).
const LATELY: u32 = 120;

/// How many of the pipelines this PC drew with a start makes, where so many may stay ([`super::pipelines::kept_with`]). The rest of the room is for what is
/// new. A PC with 32 GB or more leaves a sixteenth: one that had drawn with 6,661 left 517 of them out, and in play each came from disk while a frame waited
/// for it, up to 17 of them behind each other. One with less memory leaves a quarter: each takes 0.3 to 0.5 MB of it.
/// `nearly_all`: it has that much, and [`nearly_all`].
fn at_start(most: usize, nearly_all: bool) -> usize {
    if !nearly_all { most * 3 / 4 } else { most * 15 / 16 }
}

/// `LARP_REMONO_RENDER_START_MOST=0`: a PC with 32 GB leaves a quarter of the room too.
fn nearly_all() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| {
        let on = std::env::var("LARP_REMONO_RENDER_START_MOST").map_or(true, |v| v.trim() != "0");
        if !on {
            tracing::info!("PC renderer: a start makes three quarters of the pipelines that may stay, whatever memory the PC has (LARP_REMONO_RENDER_START_MOST=0)");
        }
        on
    });
    *ON
}

/// What the engine's object stands for.
pub(crate) struct Program {
    of: Pipeline,
    /// The engine's words for it.
    words: Arc<[u8]>,
    /// As drawn as a rule, and the form that leaves out pixels of each four ([`super::engine::quad_pixels`]).
    whole: Arc<Made>,
    quad: OnceLock<Arc<Made>>,
    /// The raw form of a dispatch behind the reflections ([`super::rr::raw`]).
    raw: Option<Arc<Made>>,
    pub(crate) samples: u32,
    pub(crate) sample_mask: u32,
    /// Which of the passes a player can leave out it is of ([`light::part_of`]).
    light: u8,
    /// What of ours follows it while rays find nothing.
    pub(crate) role: Option<super::recorder::estimate::Role>,
}

/// The words the engine described an object with.
pub(crate) type Describe = Box<dyn Fn(usize) -> Option<Arc<[u8]>> + Send + Sync>;

/// The pipeline of a dispatch's raw form ([`super::pack::Pack::with_raw`]).
fn raw_form(of: &Pipeline) -> Pipeline {
    Pipeline { compute: of.compute.map(super::pack::raw_of), ..of.clone() }
}

type Known = (Arc<[u8]>, Option<Arc<Program>>);

pub(crate) struct Programs {
    pub(crate) pipelines: Pipelines,
    /// Whether a compute program has a raw form.
    has_raw: Box<dyn Fn(u64) -> bool + Send + Sync>,
    describe: Describe,
    by_object: RwLock<Map<usize, Known>>,
    /// Draws wait this long for a pipeline that is not made yet; then they are left out.
    wait: Duration,
    /// The list of what is drawn with, for the next start.
    drawn: Option<Drawn>,
    pub(crate) counts: Counts,
    failed: Mutex<Vec<String>>,
}

#[derive(Default)]
pub(crate) struct Counts {
    objects: AtomicU64,
    /// Objects nobody described, or whose description says something new.
    unknown: AtomicU64,
    /// Draws and dispatches left out because their pipeline was not there yet, and because there never will be one.
    pub(crate) late: AtomicU64,
    pub(crate) without: AtomicU64,
    waited_us: AtomicU64,
    /// Made because a draw waited for one that earlier runs met beside them.
    beside: AtomicU64,
    /// Threads whose draw waits now.
    standing: AtomicU64,
}

impl Program {
    /// Its programs' hashes: compute, vertex, pixel.
    pub(super) fn hashes(&self) -> [Option<u64>; 3] {
        [self.of.compute, self.of.vertex, self.of.pixel]
    }

    /// Its programs' hashes, for people.
    pub(crate) fn names(&self) -> String {
        let of = &self.of;
        let mut names: Vec<String> = Vec::new();
        for (stage, hash) in [("cs", of.compute), ("ms", of.mesh), ("vs", of.vertex), ("ps", of.pixel)] {
            names.extend(hash.map(|h| format!("{stage}={h:016x}")));
        }
        names.join(" ")
    }
}

impl Programs {
    pub(crate) fn new(pipelines: Pipelines, describe: Describe, wait: Duration) -> Programs {
        Programs { pipelines, has_raw: Box::new(|_| false), describe, by_object: RwLock::default(), wait, drawn: None, counts: Counts::default(), failed: Mutex::default() }
    }

    /// With the raw forms of `pack`.
    pub(crate) fn with_raw_of(self, pack: Arc<super::pack::Pack>) -> Programs {
        Programs { has_raw: Box::new(move |hash| pack.has_raw(hash, super::desc::Stage::Compute)), ..self }
    }

    /// Writes down from now on what is drawn with.
    pub(crate) fn noted_in(self, drawn: Option<Drawn>) -> Programs {
        Programs { drawn, ..self }
    }

    /// Makes what was drawn with in earlier runs, the first of `before` first, and leaves room for what is new. (Behind what a draw waits for.)
    pub(crate) fn ahead(&self, before: &[Wanted]) {
        before.iter().take(at_start(self.pipelines.most(), super::pipelines::much_memory() && nearly_all())).for_each(|(of, quad)| drop(self.pipelines.prepare(of, *quad)));
    }

    /// Makes what runs usually draw with ([`super::usual`]), as far as the room of [`Self::ahead`] goes, behind the `before` of this PC's own runs.
    /// How many that are.
    pub(crate) fn usual(&self, lists: &[std::path::PathBuf], before: &[Wanted]) -> usize {
        let room = (self.pipelines.most() * 3 / 4).saturating_sub(before.len());
        let mut all = super::usual::wanted(lists, before);
        // (One that is not on disk would be compiled beside the game. That is for the step before play.)
        all.retain(|(of, quad)| self.pipelines.missing(of, *quad).is_ok_and(|(what, _)| what == super::pipelines::Missing::Nothing));
        all.truncate(room);
        all.iter().for_each(|(of, quad)| drop(self.pipelines.prepare(of, *quad)));
        all.len()
    }

    /// Has the driver compile what is in this PC's own list ([`super::met`]) and not kept yet: some pipelines more after each run. How many that were.
    pub(crate) fn keep(&self, list: &Path) -> usize {
        let all = created::pipelines(list).unwrap_or_default();
        all.iter().filter(|of| self.pipelines.keep(of, false) == Ok(true)).count()
    }

    /// A turn of the pipelines is over ([`Pipelines::turn`]). Now and then it is written down what was drawn with lately.
    ///
    /// # Safety
    /// As there.
    pub(crate) unsafe fn turn(&self, through: &dyn Fn(Instant) -> bool) {
        // SAFETY: the caller's.
        let now = unsafe { self.pipelines.turn(through) };
        if now.is_multiple_of(LATELY)
            && let Some(d) = &self.drawn
        {
            d.lately(&self.pipelines.wanted_since(now - LATELY));
        }
    }

    fn note(&self, of: &Pipeline, quad: bool, words: &[u8]) {
        if let Some(d) = &self.drawn {
            d.note(of, quad, words);
        }
    }

    /// What an API object of the engine's draws with. `None`: nobody knows it.
    pub(crate) fn of(&self, object: usize) -> Option<Arc<Program>> {
        let words = (self.describe)(object)?;
        if let Some((w, p)) = self.by_object.read().unwrap_or_else(|e| e.into_inner()).get(&object)
            && Arc::ptr_eq(w, &words)
        {
            return p.clone();
        }
        let program = match created::pipeline(&words) {
            Ok(of) => {
                let whole = self.pipelines.get(&of, false);
                self.note(&of, false, &words);
                // (Not noted: the list is of what the engine described.)
                let raw = of.compute.filter(|&hash| (self.has_raw)(hash)).map(|_| self.pipelines.get(&raw_form(&of), false));
                let (samples, sample_mask) = of.graphics.as_ref().map_or((1, 1), |g| (g.samples.Count.max(1), g.sample_mask));
                self.counts.objects.fetch_add(1, Relaxed);
                let light = light::part_of(&of);
                Some(Arc::new(Program { light, role: super::recorder::estimate::role_of(&of), of, words: words.clone(), whole, quad: OnceLock::new(), raw, samples, sample_mask }))
            }
            Err(why) => {
                self.counts.unknown.fetch_add(1, Relaxed);
                self.say(&format!("a pipeline's description: {why}"));
                None
            }
        };
        self.by_object.write().unwrap_or_else(|e| e.into_inner()).insert(object, (words, program.clone()));
        program
    }

    /// The pipeline to draw with now. `None`: not yet, or never (counted), or the player wants none of it.
    pub(crate) fn ready<'a>(&self, p: &'a Program, quad: bool) -> Option<&'a Arc<Made>> {
        if light::left_out(p.light) {
            return None;
        }
        // (Until it is made, and if it never is, the usual one goes on.)
        if let Some(raw) = p.raw.as_ref().filter(|_| super::rr::raw()) {
            if self.pipelines.want(raw) {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| tracing::info!("Ray Reconstruction: the programs behind the reflections run in their raw forms"));
                return Some(raw);
            }
            if raw.failed().is_none() {
                // (Its state may have gone while nobody wanted it.)
                let _ = self.pipelines.get(&raw_form(&p.of), false);
            }
        }
        let with_mask = || {
            self.note(&p.of, true, &p.words);
            self.pipelines.get(&p.of, true)
        };
        let made = if quad { p.quad.get_or_init(with_mask) } else { &p.whole };
        if self.pipelines.want(made) {
            return Some(made);
        }
        if let Some(why) = made.failed() {
            self.counts.without.fetch_add(1, Relaxed);
            self.say(why);
            return None;
        }
        // (It may only have been asked for ahead of its time, or its state went because nobody wanted it for long: now it is wanted.)
        let _ = self.pipelines.get(&p.of, quad);
        // Non-lasting quad-mask variants seamlessly fall back to the already-compiled
        // base PSO (`p.whole`) while worker threads finish compiling the quad variant.
        if quad && !is_lasting(&p.of) && !quad_variant_waits() && self.pipelines.want(&p.whole) {
            return Some(&p.whole);
        }
        if let Some(of) = made.stuck() {
            self.counts.late.fetch_add(1, Relaxed);
            self.say(&format!("{of}: the driver has been compiling it for more than half a minute; what it draws is left out until it is there"));
            return None;
        }
        // Depth-tested world geometry compiles asynchronously on background worker
        // threads without blocking the render thread (eliminates 1–2s gameplay stalls).
        if is_async_geometry(&p.of) && !wait_all_graphics() {
            self.beside(&p.of, quad);
            self.counts.late.fetch_add(1, Relaxed);
            return None;
        }
        let began = Instant::now();
        self.counts.standing.fetch_add(1, Relaxed);
        self.beside(&p.of, quad);
        let there = !self.wait.is_zero() && made.wait(self.wait).is_some();
        self.counts.standing.fetch_sub(1, Relaxed);
        self.counts.waited_us.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Programs, began.elapsed());
        if !there {
            // (Whoever asks only once would else never hear why.)
            made.failed().inspect(|why| self.say(why));
            self.counts.late.fetch_add(1, Relaxed);
        }
        there.then_some(made)
    }

    /// A draw waits for a pipeline: has those made that earlier runs met beside it. Only what is kept on disk: whoever has no more than the one to
    /// compile gets the processor for that.
    fn beside(&self, of: &Pipeline, quad: bool) {
        let kept = |of: &Pipeline, quad: bool| self.pipelines.missing(of, quad).is_ok_and(|(what, _)| what == super::pipelines::Missing::Nothing);
        let Some(drawn) = self.drawn.as_ref().filter(|_| !self.wait.is_zero()) else { return };
        let mut others = drawn.beside(of, quad, self.pipelines.turn_now(), super::pipelines::STAYS).peekable();
        if others.peek().is_some() && kept(of, quad) {
            others.filter(|(of, quad)| kept(of, *quad)).for_each(|(of, quad)| {
                self.counts.beside.fetch_add(1, Relaxed);
                drop(self.pipelines.prepare(of, *quad));
            });
        }
    }

    fn say(&self, why: &str) {
        let mut f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        if f.len() < 40 && !f.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a pipeline that will not draw");
            f.push(why.to_owned());
        }
    }

    pub(crate) fn waiting(&self) -> u64 {
        self.pipelines.stats().waiting
    }

    /// How draws wait, for the player ([`crate::panels::building`]).
    pub(super) fn waits(&self) -> crate::panels::building::Counts {
        let s = self.pipelines.stats();
        let [standing, waited] = [&self.counts.standing, &self.counts.waited_us].map(|n| n.load(Relaxed));
        crate::panels::building::Counts {
            standing,
            waited,
            compiled: s.made.saturating_sub(s.from_disk),
            loaded: s.from_disk,
            waiting: s.waiting,
        }
    }

    /// Draws left out until their pipeline was there, and pipelines made.
    pub(super) fn late(&self) -> u64 {
        self.counts.late.load(Relaxed)
    }

    pub(super) fn made(&self) -> u64 {
        self.pipelines.stats().made
    }

    /// `[fresh_made, loaded_from_disk, waiting]` for the canonical F9 overlay.
    pub(super) fn made_and_loaded(&self) -> [u64; 3] {
        let s = self.pipelines.stats();
        [s.made.saturating_sub(s.from_disk), s.from_disk, s.waiting]
    }

    pub(crate) fn line(&self) -> String {
        let (c, s) = (&self.counts, self.pipelines.stats());
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!(
            "pipelines: {} objects of the engine's ({} not understood), {} made in {:.0} ms of threads (longest {:.0} ms), {} of them from disk in {:.0} ms, {} gone again ({} \
             may stay), {} waiting, {} failed; \
             {} draws left out until theirs is there, {} for good; waited {} ms; {} root signatures; {}; {} drawn with so far, in all runs; {} asked for beside one a draw waited for",
            n(&c.objects),
            n(&c.unknown),
            s.made,
            s.milliseconds,
            s.longest_milliseconds,
            s.from_disk,
            s.from_disk_milliseconds,
            s.gone,
            self.pipelines.most(),
            s.waiting,
            s.failed,
            n(&c.late),
            n(&c.without),
            n(&c.waited_us) / 1000,
            s.signatures,
            self.pipelines.kept(),
            self.drawn.as_ref().map_or(0, Drawn::len),
            n(&c.beside)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{BAKE_PIXEL_SHADERS, at_start, is_async_geometry, is_lasting};
    use crate::render::desc::{Graphics, Pipeline};
    use crate::render::pipelines::kept_with;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    fn depth_graphics(depth_on: bool, depth_fmt: DXGI_FORMAT, rt_count: u32) -> Graphics {
        let mut g = Graphics {
            blend: D3D12_BLEND_DESC::default(),
            sample_mask: u32::MAX,
            rasterizer: D3D12_RASTERIZER_DESC::default(),
            depth: D3D12_DEPTH_STENCIL_DESC1::default(),
            inputs: Vec::new(),
            strip_cut: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED,
            topology: 3,
            targets: D3D12_RT_FORMAT_ARRAY::default(),
            depth_format: depth_fmt,
            samples: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        };
        g.depth.DepthEnable = depth_on.into();
        g.targets.NumRenderTargets = rt_count;
        g
    }

    #[test]
    fn async_geometry_skips_world_meshes_but_preserves_compute_ui_and_bakes() {
        let world = Pipeline {
            compute: None,
            mesh: Some(0x1111),
            vertex: None,
            pixel: Some(0x2222),
            graphics: Some(depth_graphics(true, DXGI_FORMAT_D32_FLOAT, 1)),
        };
        assert!(is_async_geometry(&world));
        assert!(!is_lasting(&world));

        // Compute shaders always wait synchronously.
        let compute = Pipeline { compute: Some(0x3333), mesh: None, vertex: None, pixel: None, graphics: None };
        assert!(!is_async_geometry(&compute));
        assert!(is_lasting(&compute));

        // Bake/LUT pixel shaders always wait synchronously.
        let bake = Pipeline {
            compute: None,
            mesh: None,
            vertex: Some(0x1111),
            pixel: Some(BAKE_PIXEL_SHADERS[0]),
            graphics: Some(depth_graphics(true, DXGI_FORMAT_D32_FLOAT, 1)),
        };
        assert!(!is_async_geometry(&bake));
        assert!(is_lasting(&bake));

        // Non-depth fullscreen/UI passes and depth-only passes wait synchronously.
        let ui = Pipeline {
            compute: None,
            mesh: None,
            vertex: Some(0x1111),
            pixel: Some(0x2222),
            graphics: Some(depth_graphics(false, DXGI_FORMAT_UNKNOWN, 1)),
        };
        assert!(!is_async_geometry(&ui));

        let depth_only = Pipeline {
            compute: None,
            mesh: Some(0x1111),
            vertex: None,
            pixel: None,
            graphics: Some(depth_graphics(true, DXGI_FORMAT_D32_FLOAT, 0)),
        };
        assert!(!is_async_geometry(&depth_only));
    }

    #[test]
    fn a_start_makes_nearly_all_that_a_pc_with_32_gb_drew_with() {
        let of = |nearly_all| [32, 64].map(|gb: u64| at_start(kept_with(gb << 30, 0), nearly_all));
        assert_eq!((of(true), of(false)), ([7_680, 15_360], [6_144, 12_288]));
        // 16 GB, most of it free: as many stay, three quarters of them come at the start.
        assert_eq!(at_start(kept_with(16 << 30, 12 << 30), false), 6_144);
    }
}
