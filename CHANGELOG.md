# Changelog

All notable changes to **reMono** and **reMono Launcher** are documented in this file.

## Legacy 1.4.0 (included in 2.0.8)

**Legacy Engine Performance, 6 GB VRAM Residency, F9 GPU Stall Diagnostics, F10 Mouse-Close Fix & Fresh Multi-Scenario PGO** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation**, MSVC `x86-64-v3` Fat-LTO+PGO with freshly collected `1.58T`-count multi-scenario profile, `0` MinGW DLLs).

### Legacy D3D12.X Engine (`engines/legacy/reMono.exe` — `v1.4.0`)
- **VRAM Residency & 6 GB Stability Refinements (`LARP_REMONO_PHYSICAL_VRAM_TIER`, `LARP_REMONO_FG_ACTIVE_PRESSURE`, `LARP_REMONO_GEOMETRY_HEADROOM`, `LARP_REMONO_GEOMETRY_LOCAL_REUSE`):**
  - Separates physical dedicated VRAM tiering from transient DXGI budget fluctuations, avoids applying Frame Generation memory caps when Frame Generation is not actively running on `≥6 GB` cards, expands conditional local Geometry residency up to `768 MiB` (FG OFF) / `512 MiB` (FG ON) while WDDM headroom allows, and prioritizes local VRAM heap reuse before falling back to shared memory.
  - Adds per-pool L1/L0 residency fields to periodic memory summaries and fixes the 5-second telemetry frame-window divisor.
- **CPU Scheduling, Command Pool & Mesh Emulation Refinements (`LARP_REMONO_AUX_LIST_POOL`, `LARP_REMONO_THIN_BATCH_INDEX`, `LARP_REMONO_MESH_SKIP_EMPTY_FLUSH`, `LARP_REMONO_MESH_DIRTY_SLABS`):**
  - Improves auxiliary command-list recycling, reduces batch-scan lock hold time, avoids redundant wave flushes on masked draws, hardens indirect arena bounds and atomic allocation safety, and adds opt-in selective dirty-slab synchronization (`=1`).
- **Ray Reconstruction & Frame Generation Stability:**
  - Hardens hit-distance readback lifetime/generation handling, adds token-tracked descriptor retirement for specular motion vectors, fixes `dlssg_rearm()` reset signaling, and supports opt-in non-NVIDIA Streamline hosting (`LARP_STREAMLINE_ANY_VENDOR=1`) for universal ANR/OptiScaler compatibility.
- **Overlay & UX Parity (`F9`, `F10`, Boot Curtain):**
  - Adds **`GPU STALL (% TDP)`** detection (`LARP_REMONO_GPU_STALL_DETECT`) and live `% TDP` readout to the F9 Advanced overlay to distinguish memory/PCIe stalls from true compute saturation.
  - Adds the embedded 32×32 official reMono emblem to the F9 `Mini` capsule (matching Modern `v2.0.x`).
  - Fixes mouse-capture retention when closing the F10 menu via the `X` button, outside click, or right-click.
  - Auto-dismisses the `sunset.rgb` boot curtain once 3D world rendering is active.

## 2.0.1

**First-Boot Auto-Hardware & CPU-Aware FPS Cap, Faster Ultra-Fast Shader Prep (~6k + Prologue Seed) with Smoothed ETA, Official Logo on F9 Mini Overlay (Default ON), and Legacy-Style Lateral F10 Simple Sidebar.**

### Modern Engine (`reMono-modern.exe` + `remono_modern.dll` — `v2.0.1`)
- **Expanded Prologue + Open-World Embedded Seed & Faster Ultra-Fast Prep (`usual_seed.bin`, `prepare.rs`):** Merges opening Prologue pipelines into the embedded clean-room gameplay seed and limits `Ultra-Fast (~6k)` to priority gameplay + compute pipelines (~6,000 instead of padding to 10,000 with cold entries), cutting first-time GPU pipeline prep time nearly in half while preventing cold prologue stalls.
- **Official reMono Icon on F9 `Mini` Overlay (Default ON):** Embeds the official 32×32 RGBA reMono emblem on the left of the compact F9 `Mini` capsule and enables `Mini` by default when `LARP_PERF_OVERLAY` is unset (`=0` / `off` still hides 100% of overlays).
- **Legacy-Style Lateral `F10` Simple Sidebar (`look.rs`, `dmenu.rs`):** Defaults `F10` Simple mode to the docked lateral sidebar (auto-docking left when F9 is active on the right) while keeping all Modern options, removing truncated top-bar hints and redundant footer clutter.

### reMono Launcher (`reMono-Launcher.exe` — `v2.0.1`)
- **Automatic First-Boot Auto-Hardware & CPU-Aware FPS Cap (`main.ts`, `views.ts`, `config.rs`):** Applies `Auto-Hardware` automatically when completing the first-boot wizard on a clean install (never starting at `30 FPS` console default / `DLSS 100%`), defaults resolution to monitor-native (`default`), and scales `frame_rate` by CPU threads + GPU tier (`30 FPS` 4 GB legacy · `60 FPS` entry/mid `≤12T` · `90 FPS` mid/mid-high `≥16T` Modern · `120 FPS` Flagship `≥16T` Modern / `90 FPS` Legacy).
- **Smoothed EMA ETA Estimator (`shaders.rs`):** Replaces raw elapsed-time division with a warmed-up exponential moving average (`3 s` / `12 items` warm-up), eliminating misleading `"1h+"` initial ETA spikes.
- **`Mini` Overlay Naming & Default (`views.ts`, `i18n.ts`, `config.rs`):** Renames `Mini LARP` → `Mini` across the Launcher and enables `Mini` by default on fresh installs.

## 2.0.0

**Dual-Engine Architecture (`reMono Modern` Native D3D12 + `reMono Legado` v1.3.11), Modular `manifest.json` Updater, Non-Blocking Async World Pipelines, Smart Auto-Hardware (`RTX Ray Reconstruction`, `RTX 3050 8 GB`, Flagship 1080p/1440p/4K), Multi-GPU Selector, Calm Dark `F10` Menu (100% PT-BR), Full 3D Trees & Isolated Caches.** Introduces the clean-room native D3D12 Modern engine (`engines/modern/reMono-modern.exe` + `remono_modern.dll`, MSVC `x86-64-v3` Fat-LTO+PGO, `0` MinGW DLLs) alongside the updated Legacy D3D12.X engine (`engines/legacy/reMono.exe` `v1.3.11`, `translator-id: cf1b712316762b685aebef821902d9f7`), delivering major native CPU/GPU performance gains, zero-stall async world geometry compilation, proactive WDDM VRAM governance, Full 3D Trees with smooth crossfades, steady RT reflections, and a unified Dual-Engine Launcher with 1-Click Play, `Ctrl+K` quick search, ultra-compact `REMONO:<VER>:` share codes, Multi-GPU selection, unsupported-GPU warnings, and component-level updates without restarting the Launcher.

### Modern Native D3D12 Engine (`engines/modern/`)
- **Clean-Room Native Engine, Async Pipelines & Memory Suite (`modern/`):**
  - Static PE conversion + direct native D3D12 backend (`reMono-modern.exe` + `remono_modern.dll`, `GPL-3.0-or-later`) with balanced multi-threaded job scheduling, parallel command recording, and proactive WDDM local-VRAM residency management (`LARP_REMONO_MEMORY_GOVERNOR`).
  - **Non-Blocking Async World Geometry Pipelines & Embedded 4,226-Pipeline Gameplay Seed:** Depth-tested 3D world pipelines compile asynchronously on background worker threads with instant quad-mask base-PSO fallback (`LARP_WAIT_PIPELINES=1` / `LARP_QUAD_VARIANT_WAIT=1` opt-in), while compute, UI, and bake/LUT shaders wait synchronously for guaranteed visual integrity. Eliminates 1–2s gameplay compilation stalls.
  - Ports `reMono`'s in-memory CPU micro-optimizations (`remono_cpu`) gated cleanly under `LARP_REMONO_*` (`=0` opt-out), plus verified runtime shader optimizations (`LARP_REMONO_NATIVE_SHADERS`, zero `render.pack` rebuild), Full 3D Trees (`LARP_REMONO_TREE_REACH`, `LARP_REMONO_TREE_CHANGE`, `LARP_REMONO_TREE_FADE`), steady RT water reflections (`LARP_REMONO_RT_STEADY_OBJECTS`), expanded RT moving-object pool (`LARP_REMONO_BVH_LARGE_POOL`), non-half-res dynamic CSM (`LARP_REMONO_CSM_NO_HALFRES`), and Non-RT pre-upscaler firefly clamp (`LARP_REMONO_NON_RT_DESPIKE`).
  - Sets `rr_raw = on` (raw Ray Reconstruction reflections) and `vehicle_auto_center = auto` by default; keeps `LARP_REMONO_SOFT_SUN_SHADOWS` opt-in (`default OFF`).
  - Dedicated local cache in `cache-modern/` (`render.pack`, `render.raw.pack`, `render.pipelines`, native PSOs — zero derived files distributed in releases).
- **Unified Calm Dark `F10` Menu (100% PT-BR) & `reMono` Parity (`modern/crates/remono-pc/src/panels/`):**
  - Calm dark palette (`rgba(8, 12, 20, 0.94)`), flat row highlight `(18, 30, 48)` with `3px #38bdf8` left accent bar, geometric `reMono` badge, 1-click presets + `Otimizar automaticamente`, batched apply (`Aplicar alterações (N)` / `Descartar`), contextual help + live FPS/VRAM card, dynamic `HintDevice` prompts (Teclado / PlayStation / Xbox), and complete PT-BR localization.
  - Ports the canonical **Neon Sunset Glass `F9` overlay** (`REMONO-X`/`REMONO-S` badges, `Motor: Modern (D3D12 Native)` in Advanced, `LARP_REMONO_BENCH_NOTE` centered footer, `Off` hides 100% of overlays), top-center Cyan/Amber pipeline & notice toasts with 2s hysteresis, `sunset.rgb` D3D11 boot curtain with backbuffer start-prompt detection (single `SHIFT` to enter), Win32 `#1` reMono icon, `"reMono: <Splash>"` titles, `reMono-modern.exe nv-profile`, `LARP_REMONO_PAUSE_MENU=0` (`"Menu reMono"`), `LARP_REMONO_NR_COLOR_TONE`, FasterMP `F9 → Shift+F9`, and `5120×2880` 5K / sub-720p output resolutions.

### Dual-Engine Launcher, Smart Auto-Hardware & Modular Updater (`reMono-Launcher.exe`)
- **Dual-Engine Auto-Selection, 1-Click Play, `Ctrl+K` Search & Unified 3-Tier Shader Prep:**
  - Automatically selects **Modern (v2.0)** on hardware Mesh Shaders GPUs (RTX 20–50, GTX 16, RX 6000/7000/9000, Intel Arc) and **Legado (v1.3.11)** on pre-Mesh-Shader GPUs (GTX 10 / RX 5000 / Polaris), with 1-click manual override (`Automático (GPU)` / `Modern (v2.0)` / `Legado (v1.3.11)`).
  - Isolates `cache-modern/` and `cache/` (preserving existing `v1.3.x` caches transparently), runs all Modern `render.pack` + D3D12 pipeline preparation inside the Launcher across 3 tiers (`Ultra-Rápido` / `Recomendado` / `Completo`) with fluid 200 ms progress updates and RAM-aware thread capping.
  - **Smart Auto-Hardware Upgrades:** Enables **DLSS Ray Reconstruction** automatically on compatible RTX GPUs (RTX 40/50 8 GB+, RTX 10 GB+, Flagships) with `vrs_enabled = off` (including `PS5 Pro` preset) for spotless wooden-floor/wet-asphalt reflections; selects resolution-aware Flagship DLSS modes (`1080p Ultra Quality`, `1440p Quality`, `4K Performance/Balanced`); adds dedicated **RTX 3050 8 GB / RTX 2060** tuning (`Series S 1080p DLSS Balanced`, `ENTRY_GPU_OPT`, `Textures -1`, `Preload drawn` for 16 GB RAM); fixes automatic Frame Generator selection on RTX 20/30 (`FSR 3.1 FG 2×` instead of unsupported native DLSS FG); and normalizes cross-engine INI aliases cleanly during profile import.
  - Integrates 100% of `v1.3.10`/`v1.3.11` Launcher features (ultra-compact `REMONO:<VER>:` share codes, Import Preview Modal, Discord Rich Presence under `Settings → Main → Integrations`, calibrated VRAM estimator, HD/USB banner, DLSS 4.5 MFG `5×/6×`, aspect-ratio protection) plus Multi-GPU selection (`LARP_ADAPTER=#N`), unsupported-Modern GPU warning, and modular `manifest.json` updates (`full` / `launcher-only` / `legacy-only` / `modern-only` / `engines-only`) with `SHA256SUMS.txt` verification and `v1.3.x` fallback compatibility.

## 1.3.11

**Proactive WDDM 3.1 VRAM Governor, Dedicated 6 GB & 8 GB VRAM Tiers, `LARP_REMONO_KEPT_FLOOR` Anti-Detile Guard, Pure Non-RT Despike, Auto-Hardware GI/GTX 1060 Calibration, Fluid Shader Progress & Fresh PGO Profile** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.2–v1.3.10`, MSVC `x86-64-v3` Fat-LTO+PGO with freshly collected multi-scenario PGO profile, `0` MinGW DLLs).

### Engine Memory Management, Visual Stability & Fluid Shader Progress (`reMono.exe`)
- **Proactive WDDM 3.1 Local-VRAM Governor (`crates/larp-gpu/src/cardmem/governor.rs` · `LARP_REMONO_MEMORY_GOVERNOR`, default ON, `=0` opts out):**
  - Queries live kernel `D3DKMTQueryStatistics` local residency (`Requested`, `Demoted` PCIe spill, and cross-process VRAM usage) at 20 Hz on discrete Windows GPUs so selective `L0` spillover engages *before* WDDM demotions stall frametimes (`wddm=...` telemetry included in `card memory summary`).
- **Dedicated 6 GB (`5–6.25 GiB`) & 8 GB (`6.25–10 GiB`) Local-VRAM Caps (`crates/larp-gpu/src/{cardmem,heaps,texheap,ownedslab}.rs`):**
  - Bounds `Pool::Geometry` (`448/384 MiB` on 6 GB, `768/640 MiB` on 8 GB, override via `LARP_REMONO_GEOM_L1_CAP_MB`), `Pool::Copies` (`384/320 MiB` on 6 GB, `512/448 MiB` on 8 GB), and overflow `Pool::Streamed` (`768/640 MiB` @ `≥84%` on 6 GB, `1152/1024 MiB` @ `≥86%` on 8 GB) with selective `L0` spillover while reusing existing `L1` heaps first.
  - Verified live on physical **RX 5700 8 GB**: dedicated VRAM dropped `6.72 GB → 5.8–5.9 GB` (`Geometry` held at `628–636 MB` instead of `1,060 MB`), eliminating late-session VRAM overflow and FPS collapse; on **GTX 1060 6 GB** logs, cuts `~1.08 GB` of excess `Geometry/Streamed/Copies` pressure (`level=4` + `10,929` refusals).
- **Kept-Mip Cache Floor (`crates/larp-gpu/src/mips.rs` · `LARP_REMONO_KEPT_FLOOR`, default ON, `=0` opts out):**
  - Preserves a minimum hot mip cache (`64 MiB` on `≥5 GB` GPUs, `32 MiB` on `4 GB` GPUs) while under hard DXGI budget and without urgent WDDM demotion, preventing `kept_mb = 0` eviction/CPU-detile spirals (`reused` jumped `0 → 2,517` live on RX 5700).
- **Pure Non-RT Firefly Despike (`crates/larp-gpu/src/ambient.rs`):**
  - Refines `LARP_REMONO_WET_FIREFLY_CLAMP` to pure 3×3 median despiking (`soft_weight = 0.0`) and skips writing untouched dry/shadow pixels back into temporal resolve UAVs, eliminating spatial blur and `R9G9B9E5` repacking noise outside actual specular spikes.
- **Fluid Shader & Pipeline Progress (`apps/larp/src/translate/prepare.rs`, `crates/larp-gpu/src/pipeline/make.rs`):**
  - Adds a `200 ms` time-based fallback + `stdout` flush alongside the 64-item cadence for `PROGRESS` and `WARM_PROGRESS`, keeping the Launcher progress bar smoothly updated (~5×/s) even on heavy RT/Mesh PSOs or entry CPUs.
- **Fresh Multi-Scenario MSVC PGO Profile:**
  - Re-collected fresh PGO-GEN data covering Series X RT, Series X Non-RT, PS5 Pro 4K RR Ultra + FG, and `LARP_MESH_EMU=1` (`Classic` + `MESH_VS=1`) hot paths so `mesh_emu.rs`, `rr/`, `ambient.rs`, and `cardmem/governor.rs` receive full Fat-LTO profile optimization.

### Launcher Auto-Hardware Calibration & UI Polish (`reMono-Launcher.exe`)
- **Mesh-Emulation GI & Legacy 6 GB Auto-Hardware Fix (`launcher/src/views.ts`):**
  - Restores `global_illumination_quality: 'medium'` in `MESH_EMU_SHADOW_GI_OPT_SETTINGS` (eliminating oscillating light/dark probe blotches observed in `low` on skin, buildings, and vehicles in both sun and shadow).
  - Differentiates legacy mesh-emulated 6 GB GPUs (`GTX 1060 6 GB` / `RX 580`) from Turing hardware-mesh 6 GB GPUs (`GTX 1660 Super`): selects `1080p` + `FSR Performance (50%)`, `60% / 50% / 50%` density, and `2.4 GB` stream pool on `≤16 GB` RAM PCs to prevent `10–12 FPS` / `3 FPS 1% Low` stalls.
- **UI Alignment & Discord Rich Presence Placement (`launcher/src/{views,spotlight}.ts`):**
  - Fixes `.setting-row` hover-bar left alignment inside the Updates card (`Shaders & Updates` tab).
  - Moves **Discord Rich Presence** into a dedicated **Integrations** card at the bottom of **Settings → Main** (plus `Ctrl+K` Spotlight shortcut).

## 1.3.10

**Launcher Hotfix — Ultra-Compact `REMONO:<VER>:` Share Codes, 6 GB VRAM PC Setup Alignment, Mesh-Emu Shadow Preset Fix & Opt-In Shader Cache Stability** (`reMono.exe` unchanged from `v1.3.9`, `translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation**).

- **Ultra-Compact Profile Share Codes (`REMONO:<VER>:<payload>`):** Replaces verbose gzip-JSON codes with a compact binary delta + indexed settings codec (~15–20× shorter, fitting comfortably on a single chat line) while maintaining 100% backward compatibility with legacy `REMONO1:` codes and forward compatibility with `v2.0+` codes.
- **6 GB VRAM PC Setup Alignment (`pcsetup.rs`, `main.ts`):** Aligns PC Setup's `"Settings for your VRAM"` check and `"Apply recommended"` fix with Auto-Hardware (`5–7 GB` GPUs such as GTX 1060 / 1660 / 1660S recommend `Texture Detail −1` and accept `−1` or `−2` as OK; `< 5 GB` GPUs keep `−2`).
- **Mesh-Emulation Shadow Preset Fix (`views.ts`):** Restores `directional_screen_space_shadow_quality: '0'` in `MESH_EMU_SHADOW_GI_OPT_SETTINGS` to match native Series S defaults and prevent low-res screen-space shadow blotches on non-mesh-shader GPUs.
- **Opt-In Sidecar Fingerprint Hygiene (`shaders.rs`):** Excludes opt-in `shader-replace/soft-sun/` from default cache invalidation checks so updating to `v1.3.9+` never triggers a false shader rebuild prompt.

## 1.3.9

**Mesh-Emulation Wave & Overflow Overhaul (`+33.1%` on RX 5700 at `1080p`), Physical Soft Sun Cascade Shadows (`LARP_REMONO_SOFT_SUN_SHADOWS`), Upgraded Non-RT Rain Despike, Live F9 FG Latency, DLSS 4.5 MFG `5×/6×` & Smart Profile Sharing (`REMONO1:` + Import Preview Modal)** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.2–v1.3.8`, MSVC `x86-64-v3` Fat-LTO+PGO, `0` MinGW DLLs).

### Engine Rendering, Mesh-Emulation & Frame-Gen Upgrades (`reMono.exe`)
- **Mesh-Emulation Wave-512, Cross-List Slab Rotation & Anti-Overflow Stability (`crates/larp-gpu/src/{mesh_emu,draw,host,sampler}.rs`):**
  - `LARP_REMONO_MESH_WAVE_512` (default ON, `=0` opts out to `256`): doubles GPU-packed wave capacity to 512 draws per wave with cross-list ring slab rotation.
  - `LARP_REMONO_MESH_NO_OVERFLOW` (default ON, `=0` opts out): eliminates flickering background buildings on dense open-world routes by widening adaptive safety scaling (`up to 4×`, sticky floor `2×`, decoupled bump debounce) and reserving wake-up headroom for re-entering landmark shaders (`gpu_overflows`: `25,332 → 0` with `MESH_VS=1` and `-96.6%` in Classic mode on physical RX 5700).
  - Auto-disables `LARP_REMONO_HEAP_SCATTER` and `LARP_REMONO_ANISO_16X` (`LARP_ANISO_16X`) on mesh-emulated GPUs (`RDNA 1 / Pascal / Polaris`, with explicit `=1` override) while keeping hardware-mesh GPUs (`RTX / RDNA 2+`) untouched — hardware-verified **`+1.20 FPS` (`+4.0%`)** on physical RX 5700.
  - Combined with the calibrated `1080p` `70% / 50% / 50%` sweetspot on physical AMD RX 5700 (`VIrage fast-drive 150 + 220 km/h`), native performance jumped from **`24.16 FPS` → `31.07 FPS` (`+28.6%`, Classic) / `32.16 FPS` (`+33.1%`, `220 km/h: 32.63 FPS`, `0` overflows with `MESH_VS=1`)** and **FSR FG `2×`** climbed to **`28.78` native → `~57.6 FPS` displayed** (`+20.64 ms` extra input lag).
- **Opt-In 5-Tap Rotated PCF Sun Shadow Sidecar (`shaders/replace/191ecaed66eea3b1.compute.hlsl`, `crates/larp-gpu/src/shader_replace.rs` · `LARP_REMONO_SOFT_SUN_SHADOWS=1`, default OFF):**
  - Ships a compiled opt-in sidecar (`shader-replace/soft-sun/191ecaed66eea3b1.compute.dxil`) upgrading only the 3-tap PCF fallback to symmetric 5-tap rotated PCF while preserving retail PCSS thresholds/penumbra so default runs keep 100% artifact-free shadows and zero pipeline manifest rebuilds.
- **Upgraded Non-RT Rain Wet-Surface Despike (`crates/larp-gpu/src/ambient.rs`):**
  - Replaces the single-neighbor clamp in `WET_FIREFLY_CLAMP` with an exact 3×3 `top4` median filter to better suppress multi-pixel white specular rain speckles on wet vehicle clearcoat during camera motion.
- **Live F9 Frame-Generation Latency & DLSS 4.5 MFG `5× / 6×` (`crates/larp-gpu/src/{dlssfg,streamline,overlay/{canvas,perf,perf_ui}}.rs`, `crates/larp-game/src/settings.rs`, `crates/larp-hle/src/settings{,/menu}.rs`):**
  - Displays live **`FG Latency` / `Latência FG: +XX.X ms`** in Detailed (when FG is active) and Advanced F9 (`FLUIDEZ` section with dispatch breakdown), plus optically centered F9 footer notes.
  - Exposes DLSS 4.5 Multi-Frame Generation **`5×` and `6×`** on supported RTX 50-series GPUs (`Streamline 2.14.16` + `nvngx_dlssg 310.9.16`) while respecting per-backend hardware caps (AMD FSR `3.1.6`/`4.0.2` remains capped at `2×`).

### Launcher Profile Sharing, Preview Modal & Auto-Hardware Calibration (`reMono-Launcher.exe`)
- **`REMONO1:` Share Codes, Auto-Hardware-Style Import Preview Modal, Double Confirmation & Full-Slot Handling (`launcher/src-tauri/src/{config,settings,main}.rs`, `launcher/src/{types,state,views,main,style}.*`):**
  - Export any saved profile slot (1–5) as a compact **`REMONO1:<base64url(gzip(json))>`** share code (1-click copy for Discord/chat, tolerant of markdown quotes/backticks, protected against gzip bombs) or `.json` file.
  - Importing a code or `.json` opens a read-only **Import Preview Modal** displaying the full settings summary table, live **Estimated VRAM** for your GPU, expandable list of all graphics keys, and a complete **Compatibility Report** highlighting every unsupported/future-version (`unknown`), invalid (`reset_default`), or hardware-adapted (`hardware_adjusted`) option.
  - When all 5 slots are full, never overwrites Slot 1 silently — lets you choose which slot to replace OR **Apply directly without saving to a slot** (with automatic safety snapshot backup), gated behind **double confirmation**.
- **RX 5700 / 8 GB Mesh-Emulation Auto-Hardware Sweetspot (`launcher/src/views.ts`, `docs/AUTO-HARDWARE-MATRIX.md`):**
  - Updates the 8 GB mesh-emulated Auto-Hardware profile to the physically calibrated **`70% / 50% / 50%` + `MESH_EMU_SHADOW_GI_OPT_SETTINGS` + `3.0 GB` Stream Pool + `FSR Performance 50%` + `0.5` sharpening** preset (validated by automated Rust unit test `views_ts_preset_tables_and_auto_hardware_keys_are_all_valid`).
- **Storage Banner, Large Pages CRLF Fix & Updated Offline Guide (`launcher/src/views.ts`, `launcher/src-tauri/src/{pcsetup,benchmark}.rs`, `docs/LAUNCHER-GUIDE.md`):**
  - Adds a non-intrusive Home banner when the game folder resides on a mechanical HDD / external USB drive, fixes `SeLockMemoryPrivilege` CRLF/`*SID` verification in `pcsetup.rs`, clamps MFG choices to hardware `cap.maxMult`, and updates `docs/LAUNCHER-GUIDE.md` + the embedded ChatGPT diagnostic prompt to `v1.3.9+`.

## 1.3.8

**Non-RT Rain Wet-Surface Firefly Clamp (`LARP_REMONO_WET_FIREFLY_CLAMP`), 8 GB Mesh-Emulation FG Ring Stability (`256 MiB`), Auto-Hardware Save Integrity & PC Setup (`Large Pages` / `Windows Defender`) Fixes** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.2–v1.3.7`, MSVC `x86-64-v3` Fat-LTO+PGO, `0` MinGW DLLs). Directly resolves every issue reproduced during real-world `1920×1080` gameplay on AMD RX 5700 (8 GB RDNA 1 + Ryzen 5 5500 6C/12T) and Windows 11 PC Setup.

### Engine Non-RT Reflections & Mesh-Emulation Fixes (`reMono.exe`)
- **Non-RT Outdoor Wet-Car Firefly & Wet-Asphalt Mitigation (`crates/larp-gpu/src/ambient.rs` · `LARP_REMONO_WET_FIREFLY_CLAMP`, default ON when `!rt::on()`, `=0` opt-out):**
  - Previously, both `bound_light` (`CS_RayMiss`) and `clamp_spec_packed` / `clamp_spec_float` (`CS_ScreenProbes_TemporalResolve` specular UAVs) returned early whenever `outdoor_factor() >= 0.999`, leaving raw non-RT outdoor specular fireflies (1-px white speckles across wet vehicle clearcoat during camera motion) and stairstepped half-res wet-asphalt reflections unfiltered in rain.
  - Adds a zero-divergence `10×10` `groupshared` `3×3` second-brightest-neighbor firefly despike (`despike_tile`) in both passes plus gentle edge-preserving smoothing (`0.35 × outdoor`) on half-res `CS_RayMiss` reflections, eliminating isolated 1-px/2-px white speckles on wet cars and softening blocky wet asphalt without darkening daytime sky reflections or multi-pixel headlights.
- **8 GB Non-RT Mesh-Emulation Ring with Frame Generation (`crates/larp-gpu/src/mesh_emu.rs`):**
  - Keeps `256 MiB` (`4 × 64 MiB` slabs) on 8 GB GPUs (`effective_vram >= 6.5 GiB`) even when Frame Generation is active (previously dropped to `192 MiB` / `3` slabs, which hit `793` ring flushes and `1,667` GPU indirect overflows during `1080p` city driving with FSR FG `2×`). Automatic halving fallback and `LARP_MESH_EMU_MB` override remain intact.

### Launcher Auto-Hardware & PC Setup Fixes (`reMono-Launcher.exe`)
- **Fixed Auto-Hardware Silent Batch Save Abort (`launcher/src/{views,main}.ts`, `launcher/src-tauri/src/settings.rs`):**
  - Fixes three stale keys in `ENTRY_GPU_OPT_SETTINGS` (`people_texture_limit` → `ped_max_texture_quality`, `people_props_texture_limit` → `ped_prop_max_texture_quality`, removed nonexistent `sharper_textures`) that caused `settings::rewrite()` to abort the entire `settings.ini` write (leaving `frame_generation` and all other settings unchanged) while `main.ts` overwrote the error toast with a green success toast.
  - `saveSettingsBatch()` now returns `boolean` and `confirm-apply-recommended` only shows the success toast when saving actually succeeds.
  - Adds an automated Rust unit test (`views_ts_preset_tables_and_auto_hardware_keys_are_all_valid`) that parses `PS5_PRO_SETTINGS` and `ENTRY_GPU_OPT_SETTINGS` directly from `views.ts` and validates every key and `%` step against `crates/larp-game/src/settings.rs`.
  - Adds safe downward percentage rounding (`floor`) in both the Launcher (`launcher/src-tauri/src/settings.rs`) and runtime engine (`crates/larp-hle/src/settings.rs`) so manually entered intermediate `%` values (e.g. `draw_scale = 75%` → `70%`, `traffic_density = 60%` → `50%`) snap cleanly to the nearest lower valid step instead of failing or reverting to `100%`.
  - Adds [`docs/AUTO-HARDWARE-MATRIX.md`](docs/AUTO-HARDWARE-MATRIX.md) documenting every CPU/GPU/RAM/VRAM Auto-Hardware combination, Legacy vs Modern engine differences, and the calibration backlog.
- **8 GB Mesh-Emulation Auto-Hardware VRAM & CPU Balance (`launcher/src/views.ts`):**
  - Enables `Textures -1` (`1 level down`, freeing ~1.2–1.5 GB VRAM to eliminate `~2 GB` PCIe `Shared VRAM` spill and `108 MB/s` CPU detile thrash in `1080p` open-world driving) and `80% / 75% / 75%` (`draw_scale` / `traffic_density` / `crowd_density`) on `<= 12T` CPUs for 8 GB non-mesh-shader GPUs (e.g. RX 5700 / Vega 56/64).
- **Fixed PC Setup `Large Pages` (`secedit`) & `Windows Defender` Detection (`launcher/src-tauri/src/pcsetup.rs`):**
  - Inserts `SeLockMemoryPrivilege = *SID` immediately under `[Privilege Rights]` instead of appending at EOF (inside `[Version]`, where `secedit /configure` ignored it and failed verification).
  - Replaces invalid PowerShell `-join "\`n"` with `ForEach-Object { $_ }` and filters out Windows 11 un-elevated `"N/A"` redaction strings so verified exclusions in `remono-pcsetup-state.json` cleanly show `OK`.

## 1.3.7

**Polaris/Vega Wave64 Guard + Clean-Room Mesh-as-Vertex-Shader (`LARP_REMONO_MESH_VS`), Calibrated VRAM Estimator, Zero-Flicker Launcher Startup, Aspect-Ratio Protection & F9 Dual-Engine Parity** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.2–v1.3.6` on hardware Mesh-Shader GPUs, MSVC `x86-64-v3` Fat-LTO+PGO, `0` MinGW DLLs). Consolidates the Legacy `v1.3.x` branch cleanly ahead of `v2.0` convergence.

### Engine GPU, Mesh Emulation & Overlay Parity (`reMono.exe`)
- **Wave64-Only Host Guard (`crates/larp-shader/src/emit/mesh_emu.rs`, `crates/larp-gpu/src/host.rs`):**
  - Records `D3D12_OPTIONS1::WaveLaneCountMin` (`set_host_min_wave`) at device initialization so Wave64-only GPUs (AMD Polaris RX 470/480/570/580/590 and Vega, `WaveLaneCountMin >= 64`) never receive `WaveSize(32)` on emulated mesh compute shaders.
- **Clean-Room Mesh-as-Vertex-Shader Lowering (`LARP_REMONO_MESH_VS`, default `auto`, `1`/`0` override; `crates/larp-shader/src/emit/{mesh_emu,shader}.rs`, `crates/larp-gpu/src/{pipeline,pipeline/host,pipeline/manifest,mesh_emu}.rs`):**
  - Lowers eligible emulated mesh shaders (no LDS, barrier, wave/quad op, atomic, or memory store; `waveReadLaneFirst` mapped per-vertex in VS) into a minimal index-only Compute pass (`16 B` group-ID slot, `-91%` ring vertex write bandwidth) paired with a direct `vs_6_6` Vertex Shader (`99/100` offline `dxil.dll` validation PASS; `98.5%` / `1,470/1,492` live coverage in-game with `0` errors and pixel-identical output).
  - Isolates Mesh-as-VS warm pipeline manifests in `warm-manifest-v3-mesh-vs.bin` + `Parts::mesh_vs` (`manifest.rs`) so toggling `LARP_REMONO_MESH_VS` never collides with classic `warm-manifest-v2-mesh-emu.bin` and leaves hardware Mesh-Shader GPUs (`warm-manifest-v1.bin`, RTX / GTX 16xx / RX 6000+ / Arc) 100% untouched.
  - Empirically tuned to **`auto`** after A-B-B-A verification on physical AMD RX 5700 (RDNA 1 + Ryzen 5 5500 6C/12T): auto-enables on Wave64-only Polaris/Vega GPUs (`WaveLaneCountMin >= 64`, where `-61.5%` mesh compute and `-91%` ring write bandwidth directly relieve GPU/bandwidth limits), and keeps Classic by default on RDNA 1 / Pascal (`33.92` vs `34.11 FPS`, lower `prep_ms` `7.16` vs `7.60 ms`, tighter `P99` `38.78` vs `41.67 ms`, `0 s` extra PSO compile), while keeping `LARP_REMONO_MESH_VS=1` available for opt-in.
- **F9 Advanced Dual-Engine Parity (`crates/larp-gpu/src/overlay/{perf,perf_ui}.rs`):**
  - Adds **`Motor: Legado (DXIL Runtime)`** under `CONFIGURATION` and an optically centered discrete footer note (`LARP_REMONO_BENCH_NOTE`) with cyan status dot, matching the unified F9 visual contract pixel-for-pixel.
- **Expanded Safe Entry-Tier Tuning (`crates/larp-game/src/settings.rs`):**
  - Registers 5 additional verified `[untested]` entry-tier knobs for 4 GB / GTX 1650 / GTX 1660S presets without degrading visual integrity.

### Launcher UX, VRAM Calibration & Resolution Protection (`reMono-Launcher.exe`)
- **Zero-Flicker Launcher Startup (`launcher/src/{style.css,main.ts}`):**
  - Coalesces concurrent startup refreshes in `requestAnimationFrame` (`scheduleRender()`), suppresses redundant `remono-page-in` replay on same-view re-renders (`.page-wrap.no-anim`), and marks boot refreshes `silent = true`, eliminating the 2–4 s flicker after opening the Launcher.
- **Recalibrated VRAM Usage Estimator (`launcher/src/views.ts`):**
  - Fixes 7 under-estimation sources (inverted `rebarDelta` sign, individual `[untested]` keys, `DLSS 5 NR`, `RR Ultra`/`raw` with `upscaler=default`, `DLSS-G` vs `FSR/XeSS FG`, `meshEmu` ring overhead, and warm `Texture Objects` residency), calibrated against 11 live measured scenarios across 4 GB, 8 GB (RX 5700), and 16 GB (RTX 5070 Ti) tiers (`~10 GB` under-report fixed to match `~13–14 GB` real 4K Ultra + NR + FG peaks).
- **Aspect-Ratio Protection, 5K Support & Auto-Hardware Sync (`launcher/src/views.ts`, `launcher/src-tauri/src/config.rs`):**
  - Filters output resolutions in **Simple** mode to the active monitor's native aspect ratio (preventing accidental black bars), keeps the full range (`960×540` up to **`5120×2880` 5K**) in **Advanced** mode with an inline black-bars warning when aspect ratio diverges `> 4%`, fixes invalid Auto-Hardware `draw_scale`/`traffic_density`/`crowd_density` percentage steps (`65%/75%/85%` and `45%/60%/70%` → valid `60%/70%/80%` and `40%/50%/65%/75%` so values are never silently dropped to `100%`), syncs Entry/Low-Mid GPU auto-hardware (`GTX 1650 / GTX 1660S / RX 5600`: `1080p` output / `~720p` internal FSR Quality + 5 safe tuning keys), and registers `LARP_REMONO_MESH_VS` in `REMONO_OPT_KEYS`.

## 1.3.6

**Ray Reconstruction Ultra (`rr_raw` + Real `hit_distance` + `rr/motion` Specular MVs), Sealed Scene-Cut Drain, 16× Water Anisotropy, Multi-GPU `LARP_ADAPTER`, VRAM Shared Telemetry & Offline ChatGPT Manual Bundle** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.2–v1.3.5`, MSVC `x86-64-v3` Fat-LTO+PGO, `0` MinGW DLLs). Delivers clean, shimmer-free 4K Ray Reconstruction Ultra with real hit-distance snapshots and specular reflection motion vectors, seals scene-cut `mips_us`/`prep_ms` drain peaks without sacrificing streaming, enables `16×` static sampler anisotropy on ocean foam and ripples while skipping cracked glass, adds explicit `LARP_ADAPTER` multi-GPU selection and `shared_mb` VRAM audit telemetry, verifies AMD FSR `3.1.6` FG `2×` (`~60.5 FPS` displayed) vs Intel XeSS `3.0.2` FG `2×` (`52.5 FPS` displayed) on physical AMD RDNA 1 (RX 5700), and upgrades the Launcher's diagnostic `.zip` and AI prompt with an embedded offline `LAUNCHER-GUIDE.md`.

### Engine GPU, Ray Reconstruction & Anti-Hitch Improvements (`reMono.exe`)
- **Ray Reconstruction Ultra (`rr_raw`) + Real Hit-Distance Guide + Specular Reflection MVs (`crates/larp-gpu/src/rr/{hit,motion,convert}.rs`, `rr.rs`, `draw.rs`, `indirect.rs`, `apps/larp/src/gi_ultra.rs`, `crates/larp-game/src/settings.rs`, `crates/larp-hle/src/settings.rs`, `overlay/perf.rs`):**
  - Adds `ray_reconstruction = ultra` (`raw` alias; `LARP_REMONO_RR_ULTRA=0` opt-out) patching the verified reflection-denoiser globals cleanly at runtime (`BLUR_COUNT=0`, `SCREEN_TRUST=1.0`, `HISTORY_CUT=0`, preserving and restoring retail initial values) and displaying **`RT + RR Ultra`** in the F9 HUD.
  - Adds `crates/larp-gpu/src/rr/hit.rs` (`LARP_REMONO_RR_HIT_COPY=0` opt-out): snapshots real hit-distance targets (`R16G16B16A16`/`R16G16`/`R32`/`R16` float and typeless variants) into a 4-slot bounded `Pool::RayReconstruction` pool with async non-blocking dimension readback, feeding both `rr/convert` (8-SRV/5-UAV/24-constant shader with 3×3 sparse hole repair) and `rr/motion` (`LARP_REMONO_RR_SPEC_MV`, now supporting `D32_FLOAT_S8X24_UINT` / typeless depth formats).
  - Adds spatial-contrast `spark` reactive masking (`LARP_REMONO_RR_SPARK_REACTIVE=0` opt-out) and wet-asphalt Toksvig roughness softening (`LARP_REMONO_RR_TOKSVIG_WET=0` opt-out) to eliminate specular salt-and-pepper noise on wet roads during camera motion.
  - Extends 1D indirect dispatch splitting (`crates/larp-gpu/src/indirect.rs`) to `"1069ceb574bc92ca"`, `"4031c6c05fa7ec48"`, and `"441c0b3940ddfa2d"` so 4K full-resolution RR Ultra dispatches exceeding 65,535 thread groups execute cleanly with **zero shader recompilation**.
  - Fixes cosmetic startup `WARN` on `LARP_REMONO_NR_COLOR_TONE=<N>%` env parsing (`crates/larp-hle/src/settings.rs`) and adds PT-BR `F10` labeling (`neural_rendering_color_tone`).
- **Sealed Scene-Cut Texture Drain Budget (`crates/larp-gpu/src/mips.rs`, `host.rs` · `LARP_REMONO_SEAL_DRAIN_BUDGET=0` opt-out):**
  - Starts the drain deadline timer before `mips::submission()`, skips blocking compaction while `pending_ops() > 32`, caps burst escalation at `2×` (`128`), bounds `prepare_burst` to the front `48` ops / `24` textures, and defers remaining unmade textures cleanly via `requeue_front` once `1×` budget expires — cutting scene-cut `mips_us` from `~99 ms` down to `0.57–18.7 ms` and `worst_prep_ms` from `~153 ms` down to `5.8–8.0 ms` across all 5 benchmark tiers.
- **16× Static Sampler Anisotropy on Water Foam & Ripples (`crates/larp-gpu/src/sampler.rs`, `pipeline/{samplers,host}.rs` · `LARP_REMONO_STATIC_ANISO_16X=0` opt-out):**
  - Promotes world and water static anisotropic samplers to `16×` (auto-disabled on `< 5 GiB` GPUs), explicitly skipping 1-tap point samplers, compute stages, and the cracked-glass shader sampler (`TITLE[18]`), and folds `:aniso16`/`:aniso0` cleanly into pipeline sampler markers.
- **VRAM Audit Telemetry & Multi-GPU Adapter Selector (`crates/larp-gpu/src/{cardmem,host}.rs`):**
  - Adds `shared_mb` to `card memory summary` for dedicated vs shared VRAM diagnostics across every tier.
  - Adds explicit `LARP_ADAPTER=#N|name` DXGI adapter selection in `select_device()` for full multi-GPU parity with the Launcher.

### Launcher Upgrades & Offline ChatGPT Guide (`reMono-Launcher.exe`)
- **RR Ultra & Canonical Flag Sync (`launcher/src-tauri/src/{config,settings}.rs`, `launcher/src/views.ts`):**
  - Exposes `ray_reconstruction = ultra` (`raw` alias) and registers all 6 new `LARP_REMONO_*` flags (`RR_ULTRA`, `RR_HIT_COPY`, `RR_SPARK_REACTIVE`, `RR_TOKSVIG_WET`, `SEAL_DRAIN_BUDGET`, `STATIC_ANISO_16X`) in `REMONO_OPT_KEYS`.
- **Upgraded AI Diagnostic Prompt & Embedded Offline Manual (`launcher/src-tauri/src/{benchmark,process}.rs`, `docs/LAUNCHER-GUIDE.md`):**
  - Updates `"Copy Prompt for ChatGPT"` (PT-BR & EN) to report active engine/adapter (`LARP_ADAPTER`), `PS5 Pro`, `FPS Cap (20–120)`, `Ray Reconstruction (Off/On/Ultra)`, `Toksvig`, `VRS Foveated`, `DLSS 5 + Color Tone`, `Frame Gen`, `Custom Slots 1–5`, `Ultra-Fast (~10k)` 3-card shaders, `FasterMP Shift+F9`, and `Pause → reMono Menu`.
  - Embeds `docs/LAUNCHER-GUIDE.md` directly inside every exported `reMono-logs-*.zip` bundle so AI assistants can read the exact version-matched manual even offline.

### Verified Benchmark & Multi-Tier Summary (`0` Errors, `0` Evictions, `0` Shader Rebuild)
- **RTX 5070 Ti + Ryzen 7 5700X (60 s Deterministic Downtown Route, FG OFF, `frame_rate=120`, `reflex=off`, `made=0`, `CPU idle 1.0–3.1%`):**
  - **1440p Series X RT (DLSS Quality K, RR Off):** **`39.06 FPS`** (`1% Low = 24.44`, `fps_p99 = 30.23`, `P50 25.47 ms`, `P99 33.08 ms`, `VRAM 7,936 / 15,227 MB`, `Shared 1,070 MB`, `worst_prep 7.7 ms`).
  - **1080p Series S Max Fluency (DLSS Perf K, RT Off):** **`44.81 FPS`** (`1% Low = 30.81`, `fps_p99 = 33.96`, `P50 22.24 ms`, `P99 29.45 ms`, `max 53.79 ms`, `VRAM 5,760 / 15,227 MB`, `Shared 867 MB`, `worst_prep 5.9 ms`).
  - **1440p Series X Max Fluency (DLSS Perf K, RT Off):** **`41.54 FPS`** (`1% Low = 26.47`, `fps_p99 = 28.81`, `P50 24.00 ms`, `P99 34.71 ms`, `max 58.95 ms`, `VRAM 6,935 / 15,227 MB`, `Shared 903 MB`).
  - **4K Series X RT (DLSS Quality K, RR Off):** **`37.25 FPS`** (`1% Low = 24.48`, `fps_p99 = 27.29`, `P50 26.80 ms`, `P99 36.64 ms`, `max 51.81 ms`, `GPU 87.7% / 174.4 W`, `VRAM 9,581 / 15,227 MB`, `Shared 1,018 MB`).
  - **4K PS5 Pro Max Fidelity (DLSS Quality K, RT + RR Ultra `rr_raw` + GI Ultra):** **`26.99 FPS`** (`1% Low = 20.22`, `fps_p99 = 21.83`, `P50 36.93 ms`, `P99 45.81 ms`, `GPU 98.4% / 218.9 W`, `VRAM 10,861 / 15,227 MB`, `RayReconstruction 145 MB`, `Shared 974 MB`, 3 consecutive 4K PNGs verified 0% shimmer).
- **4 GB Entry Budget Validation (`--card-budget 3250`, 720p Series S `tex=-1`, RT Off, VRS Auto):** **`45.30 FPS`** (`P50 21.77 ms`, `VRAM peak 3,024 / 3,250 MB`, `+224 MB` headroom, `0` evictions, `worst_mips 15.7 ms`, `worst_prep 8.2 ms`).
- **Physical AMD RX 5700 (RDNA 1, 8 GB · `1280×800` Series S · FSR Quality `3.1.6`, `0` TDRs, `0` evictions):** Native **`31.81 FPS`** (`6,494 / 7,383 MB`) · **AMD FSR `3.1.6` FG `2×`** **`30.23` native → `~60.5 FPS` displayed** (`-5.0%` native cost, `6,560 / 7,383 MB`, `+641 MB` headroom) · **Intel XeSS `3.0.2` FG `2×` + XeLL** **`26.63` native → `52.3–52.6 FPS` displayed** (`P50 38.3 → P99 40.7 ms`, `0` > 50 ms steady, `6,463 / 7,338 MB`, `-97 MB` VRAM vs FSR).

## 1.3.5

**`GI = Ultra` Water Fix, Native Pause Menu, Dynamic F10 Hints, `LARP_REMONO_*` Naming, Quick Wins, GitHub Mod Importer & Clean-Room Discord RPC** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.0–v1.3.4`). Fixes all 5 `GI = Ultra` ocean/water specular & reflection defects, adds a native Pause Menu entry (`"Menu reMono"` / `"reMono Menu"`), dynamic Keyboard/PlayStation/Xbox `F10` footer prompts + `Y`/`△` mode toggle, standardized `LARP_REMONO_*` env-flag naming (keeping legacy `LARP_*` fallbacks), `rr/motion` specular reflection MV shader infrastructure, `NR Color Tone` blending, `volumetrics_raymarch_quality`, `quick_wins` byte-verified runtime patches (`rt_absent_scene` `+3.86%` on 4 GB 720p), a generic GitHub/Git URL Mod Importer, and an opt-in clean-room Discord Rich Presence Windows Named Pipe client.

### Engine GPU, Visual & Runtime Improvements (`reMono.exe`)
- **`GI = Ultra` Ocean & Water Specular Fixes (`apps/larp/src/gi_ultra.rs` · `LARP_REMONO_GI_ULTRA_FIX`):**
  - Applies 5 byte-verified runtime fixes when `GI = Ultra` is active: half-grid upscale flag driven live from `settings::gi_ultra_active()`, Ultra reflection range table (`[0.75, 1, 0.75, 0.75]`), reflection cell count `32 → 16`, probe spacing limit + 16-bit overflow guard, and reflection tile-list 2 slot separation.
- **Byte-Verified `quick_wins` & Audio Fix (`apps/larp/src/quick_wins.rs`, `crates/larp-formats/src/xma.rs`, `crates/larp-game/src/settings.rs`):**
  - Adds independent `LARP_REMONO_*`-gated runtime patches: `hair_shadow`, `named_room_60k`, `tree_reflections`, `near_tex_detail`, `rt_absent_scene` (skips CPU ray-scene prep when RT is off — **`+1.60 FPS (+3.86%) / -0.84 ms/f`** in 4 GB 720p A/B vs `v1.3.4`), and opt-in `car_detail_distance` (`LARP_REMONO_CAR_DETAIL`).
  - Clamps XMA2 stereo bit-count to `data.len() * 8` (`xma.rs`).
  - Adds `volumetrics_raymarch_quality` (`0x5e4`, `QUALITY`, `When::Reset`).
- **Ray Reconstruction Specular MVs, `NR Color Tone` & FG Controls (`crates/larp-gpu/src/rr/motion.{hlsl,rs}`, `dlss/nr*`, `dlssfg.rs`):**
  - Adds `rr/motion` compute shader (`cs_5_1`, `LARP_REMONO_RR_SPEC_MV=0` opt-out) ready to generate virtual mirror-image specular reflection motion vectors whenever a hit-distance guide texture is provided (zero cost when absent).
  - Adds chrominance-preserving `neural_rendering_color_tone` (`0%–100%`, `When::Now`, `LARP_REMONO_NR_COLOR_TONE`) in DLSS 5 Neural Rendering.
  - Adds opt-in/out `LARP_REMONO_FG_SYNC`, `LARP_REMONO_FG_DEFERRED_FREE` (waits & reaps before releasing DLSS-G), and `LARP_REMONO_FG_RESET_CUTS`.
- **Native Pause Menu & Dynamic `LastInput` `F10` Hints (`crates/larp-hle/src/pause_menu.rs`, `settings/menu.rs`, `settings/menu/i18n.rs`, `modules/gameinput.rs`):**
  - Adds `"Menu reMono"` / `"reMono Menu"` directly inside the game's Pause Menu (`LARP_REMONO_PAUSE_MENU=0` opt-out) using safe `ReadProcessMemory` probing.
  - Switches `F10` footer prompts dynamically between Keyboard/Mouse, PlayStation (`△`/`×`/`○`), and Xbox (`Y`/`A`/`B`) icons based on the latest input device, and maps gamepad `Y`/`△` (`MODE_TOGGLE`) to switch Simple / Advanced mode.
- **Standardized `LARP_REMONO_*` Env Naming (`crates/larp-gpu/src/lib.rs` & call sites):**
  - Introduces `remono_env` / `remono_enabled_by_default` supporting canonical `LARP_REMONO_*` env names with full backward-compatible fallback to the 7 legacy `LARP_*` keys.

### Launcher Features & Hygiene (`reMono-Launcher.exe`)
- **Generic GitHub / Git URL Mod Importer (`launcher/src-tauri/src/mods.rs`, `main.rs`, `launcher/src/{types,views,main}.ts`):**
  - Inspects, installs, updates, toggles, and removes custom mods from any GitHub/Git URL into `mods/custom/<slug>/` (`mods-custom.json`) with `SHA256SUMS.txt` verification, layout classification (`DllAsi`, `ViseBundle`, `CompanionFolder`), update checks, and release-note preview — keeping third-party game-branded repos strictly out of the base repository.
- **Clean-Room Discord Rich Presence (`launcher/src-tauri/src/discord_rpc.rs`, `config.rs`, `main.rs`):**
  - Optional pure-Rust Windows Named Pipe IPC (`\\.\pipe\discord-ipc-0..9`) toggle (`discord_rpc` + custom App ID) reporting only generic runtime metadata with zero external crates.
- **BAR1 / Resizable BAR Diagnostics & Density Cleanup (`launcher/src-tauri/src/pcsetup.rs`, `launcher/src/{views,main}.ts`):**
  - Reports `BAR1 >= 512 MiB` as Partial/Full with a clean-room UEFI BAR1 `Status::Info` note (GTX 1060 unsupported, laptop RTD3/Fast Startup/BitLocker cautions), updates `REMONO_OPT_KEYS` with canonical `LARP_REMONO_*` keys, and fixes the invalid `'35%'` density choice string to `'40%'`.

## 1.3.4

**4 GB GPU Frametime Surgery, RX 5700 / 8 GB Stability, FasterMP Auto-Support, Mod Safety & Drop-In Profile JSONs** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.0–v1.3.3`). Re-enables the 4 foliage/PBR G-buffer pixel replacements with dynamic `USER_ZERO` row indexing, auto-disables `LARP_HEAP_SCATTER` and `LARP_ANISO_16X` on `< 5 GiB` GPUs, extends foveated VRS Tier 2 to distant building windows, caps `Pool::Copies` on 5–10 GiB GPUs and `PACK_OVERFLOW_MULT` in `mesh_emu`, adds `LARP_TREE_FADE` + `DLSS 5 Force On` + sub-720p resolutions, integrates FasterMP deferred hosting (`F9 → Shift+F9`), adds drop-in `profiles\slot-1..5.json` export/import, 2-step delete confirmation, root-proxy mod alerts, mod release notes preview, and the calm flat Launcher row style.

### Engine GPU, VRAM & Stability (`reMono.exe`)
- **4 Foliage & PBR G-Buffer Pixel Replacements Re-Enabled (`crates/larp-gpu/src/{retired_shaders,shader_replace}.rs`, `shaders/replace/{prop_foliage_gbuffer.hlsli,43fc2af1f70920f1.pixel.hlsl,43e24028d4a1faef.pixel.hlsl}` · `LARP_FOLIAGE_PBR_REPLACE`):**
  - Widens user-data cbuffer reads to `uint4 ud[5]` and indexes rows dynamically via `ud[4].x` (`USER_ZERO` injected at dword `16`), restoring the 4 hand-written pixel shaders safely across NVIDIA/AMD/Intel (`LARP_FOLIAGE_PBR_REPLACE=0` opts out). All 4 `.mesh` replacements remain retired.
- **4 GB GPU Auto-Tuning & Sub-720p Resolutions (`crates/larp-gpu/src/{host,vrs,sampler}.rs`, `crates/larp-game/src/settings.rs`):**
  - Auto-disables `LARP_HEAP_SCATTER` and `LARP_ANISO_16X` on `< 5 GiB` GPUs (`=1`/`=0` override; lock-free VRAM budget propagation eliminates `cardmem::LOOK` ↔ `host::HOST` startup/test lock cycles and skips flat `min_lod == max_lod` samplers).
  - Extends foveated VRS Tier 2 to distant building windows (`LARP_VRS_DISTANT_WINDOWS`).
  - Adds `1152×648`, `1024×576`, and `960×540` output resolutions, and scales the `hitch:` log threshold to `2× avg_ms` when average FPS `< 22`.
- **8 GB / RDNA 1 Fixes (`crates/larp-gpu/src/{ambient,mesh_emu,cardmem}.rs`):**
  - Adds `CANYON_RECOVERY` (`LARP_AMBIENT_CANYON_RECOVERY`) in `ambient.rs` `compact_cells` for sunlit urban canyons exiting tunnels.
  - Caps `mesh_emu` `PACK_OVERFLOW_MULT` at `2×` when EWMA sizing is active (10 s decay, 1000 ms debounce) to prevent ring-flush storms.
  - Caps `Pool::Copies` L1 VRAM on 5–10 GiB GPUs at `512 MiB` (FG off) / `448 MiB` (FG on; `LARP_COPIES_CAP_MB=0` disables).
- **Cross-GPU, XeSS FG, FasterMP & Hygiene (`crates/larp-gpu/src/{host,frame,xefg,overlay/perf}.rs`, `dlss/nr*.rs`, `apps/larp/src/{hooks,run,mods,main,translate}.rs`, `crates/larp-hle/src/modules/{gameinput,mnk,settings}.rs`):**
  - Replaces `CreateToolhelp32Snapshot` in `larp-d3d-bg-pin` with process-local `ntdll!NtGetNextThread` (`LARP_BG_PIN_TOOLHELP=1` fallback).
  - Adds byte-verified `LARP_TREE_FADE` (default `10 m`) and `LARP_MENU_FPS_UNLOCK` (`USER_CAP_US`).
  - Adds `DLSS 5 Force On` (`neural_rendering = force`) bypassing the NVIDIA model allowlist / minimum-driver check while preserving DLL signature validation.
  - Hardens `xefg.rs` status/dimension checks, `frame_render_time`, and `> 150 ms` hitch history reset.
  - Supports deferred `sixm_host.dll` multiplayer loading with automatic `F9 → Shift+F9` HUD remap and localized passthrough toast, and skips irrelevant directories in `prepare-shaders` `WalkDir` scans.

### Launcher UX, Profiles & Mod Safety (`reMono-Launcher.exe`)
- **Flat Calm Row Design & Single Shaders CTA (`launcher/src/style.css`, `launcher/src/views.ts`):**
  - Applies flat dividers (`border-radius: 0`) with a subtle left accent bar on hover, and consolidates duplicate Shaders action buttons into a single bottom-right dock CTA.
- **Drop-In Profile JSONs & Safety Confirmations (`launcher/src-tauri/src/{config,process,main}.rs`, `launcher/src/{types,state,views,main}.ts`):**
  - Stores standalone `profiles\slot-1..5.json` files with **Export / Import `.json`** and **Open `profiles\` Folder** buttons, plus automatic `launcher-config.json.bak` recovery and `"detailed"` → `"full"` HUD normalization.
  - Adds 2-step double confirmation before deleting Save Slots or Custom Profile Slots.
  - Adds **Benchmarks → `LARP_CARD_TIMES`** toggle and quick **Zip Logs** button, sub-720p resolutions, `DLSS 5 Force On`, and fixes `LARP_HEAP_SCATTER` default emission so the engine's `< 5 GiB` auto-off works out of the box (plus marks `LARP_MODS` / `LARP_CARD_TIMES` as managed env keys).
- **Mod Manager Hardening (`launcher/src-tauri/src/mods.rs`, `launcher/src/views.ts`):**
  - Detects legacy root-proxy mod files with a 1-click disable banner, shows a FasterMP auto-detected badge, and adds a Mod Release Notes preview modal before updating.

## 1.3.3

**Zero-Rebuild GPU Boost: Host-Side D3D12 Foveated VRS Tier 2, 4 GB `Copies` VRAM Cap & Shaders Action Bar Fix** (`translator-id` preserved: `cf1b712316762b685aebef821902d9f7` — **0 seconds of shader recompilation** from `v1.3.2`). Brings native hardware Variable Rate Shading Tier 2 Foveated (`1×1` center / `1×2` mid / `2×2` edges, zero `4×4`) across 3D mesh+pixel and vertex+pixel depth passes (keeping HUD, menus, text, and 2D post-processing 100% `1×1`), caps 4 GB `Pool::Copies` L1 VRAM at `448 MiB` to keep active `-1` textures in fast local VRAM, exposes the VRS control in Launcher Settings, and keeps the **Clean & Rebuild** button immediately accessible beside the 3 shader tier cards and bottom dock.

### Engine GPU & VRAM Optimizations (`reMono.exe`)
- **Host-Side D3D12 Variable Rate Shading — Tier 1 & Tier 2 Foveated (`crates/larp-gpu/src/vrs.rs`, `draw.rs`, `host.rs`, `pipeline/host.rs` · `LARP_VRS`, `LARP_VRS_VERTEX`):**
  - Queries `D3D12_FEATURE_D3D12_OPTIONS6` at startup and caches tiny static `R8_UINT` radial foveated shading-rate images (`1×1` sharp inner ellipse `r <= 0.48`, `1×2` mid ring `r <= 0.80`, `2×2` outer periphery, zero `4×4`) via an isolated lock-free uploader (`< 64 KiB` VRAM total).
  - Applies strictly to eligible single-sample 3D color+depth passes (`rt_w >= 480`, `rt_h >= 270`, `rt_w != rt_h`, `depth != 0`, `has_pixel`, `rects == None`) covering both `mesh + pixel` and `vertex + pixel` draws (`LARP_VRS_VERTEX=0` restricts to mesh+pixel only), while keeping 2D UI, HUD, menus, text, shadow maps, cubemaps, MSAA, and post-processing 100% at `1×1`.
  - Default `LARP_VRS=auto` enables `foveated` automatically on 4 GB Tier 2 GPUs (`< 5 GiB`, e.g. Turing GTX 1650 / RTX 3050 4 GB / RX 6500 XT) and stays `off` (zero overhead) on `>= 6 GB` GPUs unless the user opts into `Foveated` for extra 4K GPU headroom.
- **4 GB `Pool::Copies` L1 VRAM Cap (`crates/larp-gpu/src/cardmem.rs`, `ownedslab.rs` · `LARP_COPIES_CAP_MB`):**
  - Caps local VRAM `Pool::Copies` at **`448 MiB`** on 4 GB cards with FG off (`384 MiB` with FG on; `LARP_COPIES_CAP_MB=0` disables or `<MB>` overrides), preventing `Copies` from growing to 500–638 MiB and displacing active `-1` textures out of local VRAM.

### Launcher Controls & Shaders UX (`reMono-Launcher.exe`)
- **VRS Foveated Control (`launcher/src-tauri/src/{config,process}.rs`, `launcher/src/{types,views,main}.ts`):**
  - Adds **VRS Foveado (DX12 Tier 2)** (`Auto (4 GB)` / `Foveado` / `Off`) in **Settings → Upscaling & Frame Generation** forwarding `LARP_VRS`.
- **No-Scroll Shader Update CTA (`launcher/src/views.ts`):**
  - Places the **Clean & Rebuild · `<tier>`** button directly inside the tier-selection banner inside **Preparation Level** (eliminating having to scroll back up after picking a tier), and switches the bottom-right dock CTA to start **Clean & Rebuild · `<tier>`** directly whenever you are already on the **Shaders & Updates** tab.
- **Alternating Row Contrast (Zebra Striping) & Simpler Home Layout (`launcher/src/style.css`, `launcher/src/views.ts`):**
  - Adds subtle alternating row shading (`light / dark / light / dark`), clearer row separators, and a soft blue full-row hover highlight across all `.setting-row` cards so tracking options from label to controls is effortless.
  - Moves the legacy **Quick Start Mode (Lazy Pipelines)** toggle out of Simple Home mode into **Advanced** mode (still shown automatically if currently enabled so users can easily turn it off) now that **Ultra-Fast (~10k)** is the default prewarm tier.

## 1.3.2

**AMD RDNA 1 GPU-Hang Hotfix, FidelityFX Version-Override Fix, 6C/12T & 6 GB Optimization, Splash Window Titles & Launcher UX Polish** (`translator-id: cf1b712316762b685aebef821902d9f7`). Fixes the critical AMD RDNA 1 (RX 5000 / RX 5700) World-Frame-1 `0x887A0006` GPU hang introduced in `v1.3.0`, corrects AMD FidelityFX `OVERRIDE_VERSION`, eliminates 6C/12T background drain contention and 6 GB DXGI VRAM spill, adds Terraria/Minecraft-style launch splash window titles, and resolves every reported Launcher PC Setup and Shaders UX issue.

### Engine & Shader Fixes (`reMono.exe`)
- **AMD RDNA 1 (RX 5000 / RX 5700) World-Frame-1 `0x887A0006` GPU Hang Fix (`crates/larp-shader/src/emit/bitcode/opt.rs`):**
  - Excludes RDNA 1 (`host_is_rdna1()`) from preserving uniform `waveReadLaneFirst` (`keep_rlf`) and uniform `nonUniformIndex=true` on `createHandleFromHeap`, restoring proven `v1.2.25` RDNA 1 folding semantics while keeping RDNA 2/3/4 descriptor scalarization 100% intact. Eliminates divergent waterfall-loop TDRs (`0x887A0006` / `LiveKernelEvent 141`) on World Frame 1 on physical RX 5700 (`amdxc64`).
- **AMD FidelityFX `OVERRIDE_VERSION` Collision Fix (`crates/larp-gpu/src/ffx.rs`):**
  - Fixes `ffx::OVERRIDE_VERSION` from `2` (which collided with `CREATE_BACKEND_DX12 = 2`) to the official `5` (`FFX_API_DESC_TYPE_OVERRIDE_VERSION`), ensuring non-RDNA4 AMD GPUs reliably lock FSR `3.1.x` without hitting FSR 4 dispatch faults.
- **Terraria / Minecraft-Style Launch Splash Window Titles (`crates/larp-gpu/src/host.rs`, `crates/larp-gpu/src/pipeline/manifest.rs` · `LARP_WINDOW_SPLASH`):**
  - Replaces the console executable's internal window caption on Frame 1 with clean, funny localized (`pt-BR` / `en`) random launch splashes (`reMono: <splash>`, without FPS/ms clutter — live metrics stay in the `F9` HUD). Ray-Reconstruction-specific jokes only appear when Ray Reconstruction is active. Set `LARP_WINDOW_SPLASH=0` for a plain `reMono` caption or pass custom text (`LARP_WINDOW_SPLASH=...`).

### Launcher UX, PC Setup & 6C/12T / 6 GB Fixes (`reMono-Launcher.exe`)
- **6C/12T & 16 GB RAM Background Drain Guard (`launcher/src-tauri/src/process.rs`):**
  - `should_enable_deferred_drain` now enables Ultra-Fast background catalog draining automatically only on systems with `>= 16` logical CPU threads **and** `>= 20 GiB` RAM, automatically setting `LARP_DEFERRED_DRAIN=0` on 6C/12T and 16 GB PCs to prevent CPU/RAM contention and `thin_wait` spikes.
- **4 GB & 6 GB Entry Auto-Hardware Overhaul (`launcher/src/views.ts`, `launcher/src/main.ts`):**
  - Refines **4 GB Native Mesh GPUs** (e.g. Turing GTX 1650) in **Auto-Hardware** and **Higher Smoothness** to keep crisp `Textures -1` (`1 level down`, fitting comfortably inside 4 GB thanks to `LARP_CARD_HEAP_16MB_4GB` `-220 MB` VRAM savings) and full `100%` Draw Distance while trimming `Traffic / Crowd` to `25%`, disabling `Depth of Field` + `Heat Haze` in `ENTRY_GPU_OPT_SETTINGS`, keeping `FSR Quality (848×480)` (or `Upscaler = Off` + `TAA = 0` for raw 720p native), and fixing `is4GbPresetApplied` so the yellow 4 GB banner clears cleanly once applied. **4 GB Legacy Non-Mesh GPUs** (e.g. GTX 1050 Ti) retain `FSR Performance (640×368)` + `Textures -2` + `Draw 50% / Traffic 35% / Crowd 35%`.
  - Automatically sets `streamBudget = 2800 MiB` in 6 GB Entry **Auto-Hardware** and **Higher Smoothness** presets (alongside `1 level down` textures, `DoF/Heat Haze Off`, and `Reflex Off` / `frameLatency = 2` without FG), preventing DXGI VRAM overflow and PCIe spill on 6 GB cards.
- **Aligned 3-Tier Shader Grid & Live Tier Switching (`launcher/src/state.ts`, `launcher/src/views.ts`, `launcher/src/main.ts`, `launcher/src-tauri/src/shaders.rs`):**
  - Removes the redundant fourth card so **Shaders & Updates** aligns cleanly across 3 tiers (**Ultra-Fast (~10k · Default)**, **Recommended**, **Complete**).
  - Clicking the Home/Dock outdated-shader banner now jumps to the tier selector with a clear choice banner instead of blindly auto-compiling; clicking another tier while compiling automatically stops, switches, and resumes reusing already-compiled cache.
  - Rewrites the Stage 1 advanced checkbox to an intuitive repair label (`Reconstruir shaders base do zero (reparo da Etapa 1)`) and adds tier-aware orphan-blob floors (`340k` Recommended / `420k` Complete) to eliminate false orphan alerts.
- **PC Setup Elevation, Persistence & AMD/Intel Status Fixes (`launcher/src-tauri/src/pcsetup.rs`, `launcher/src/main.ts`):**
  - Uses UTF-16LE `-EncodedCommand` for elevated PowerShell actions, verifies `Enable Large Pages` via `secedit` (reporting `Status::Info` pending Windows restart/sign-in), persists applied Defender/Large Pages state (`remono-pcsetup-state.json`) including disabled/redacted Defender environments, adds live `Aplicando...` disabled button feedback, and reports AMD/Intel DX12 GPUs cleanly as `Status::Ok` (removing the broken `Open upstream releases` button).

## 1.3.1

**Zero-rebuild CPU, Present-Path & Visual Polish Update** (`translator-id` preserved: `6cadb3d8a3153d27e441bc0eaa9df634` — **0 s shader rebuild** from `v1.3.0`). Delivers **`+2.29%` native FPS** / **`+3.02%` 1% Low** (`-2.90%` P99 frametime, `-2.00%` CPU/frame; all B runs beat all A runs) at 1440p Series X RT and **`+1.51%` native FPS** (`-1.58%` CPU/frame) at 4K PS5 Pro RT+RR in balanced VIrage Downtown A-B-B-A vs `v1.3.0`, alongside a **1-pass combined scene+UI present blit**, **non-blocking Lighting Part C** subrender scheduling, **30 FPS hair palette capture**, and **distant night window barrier** fixes.

### Engine CPU & Frame Pacing (`reMono.exe`)
- **Hot-Path `readable()` Buffer Early-Return & Cold Texture-Side Outlining (`crates/larp-gpu/src/draw.rs` · `LARP_FAST_READABLE=0` opt-out):**
  - Short-circuits buffer views immediately after resolving their host shadow copy instead of falling through into `TextureSide::of()` (`resource::hosted` + `resource::alias_of`), and outlines uncached `TextureSide::of` resolution out-of-line so `Option<TextureSide>` drop glue never executes on the hot path (`1.49B` PGO blocks eliminated; `resource::hosted` eliminated from `translate` samples).
- **Per-Mode Active RT Position Check Cache (`crates/larp-gpu/src/shader_replace.rs` · `LARP_FAST_RT_POS_CACHE=0` opt-out):**
  - Caches `replacements_read_positions()` per immutable `(shadow_od, rt_absent, nvapi_qualified)` 3-bit mode tuple, eliminating `631M` PGO blocks of repeated `HashMap` + binding-table scans on BLAS geometry builds.
- **Non-Blocking Lighting Part C & Optional Critical-Path Scheduler (`apps/larp/src/subrender.rs`, `apps/larp/src/subrender/order.rs`, `apps/larp/src/heap_events.rs`):**
  - Lets workers skip blocked Lighting Part C tasks until Part A1 completes (preventing worker convoy stalls on 6C/12T and 8C/16T CPUs) while prioritizing Part A1 by `EMA(A1) + EMA(C)`.
  - Adds opt-in critical-path `behind` scheduling (`LARP_SUBRENDER_LPT=behind`, default `dynamic` preserved) with `ACTIVE`-gated `order::registering_if_active` / `order::done_if_active` so default `dynamic` incurs zero atomic RMW overhead.
- **1-Pass Combined Scene + UI Present Blit (`crates/larp-gpu/src/planes.rs`, `crates/larp-gpu/src/host.rs` · `LARP_ONE_PASS_BLIT=0` opt-out):**
  - Combines SDR 2-plane scene + UI presentation into a single fullscreen composite pass, eliminating a full-screen `CopyResource`, `COPY_DEST → RENDER_TARGET` flush, and backbuffer read-modify-write every frame (reduces GPU memory bandwidth on 4 GB / 6 GB / 8 GB cards).
- **Ongoing Late D3D Background Thread Pinning & Optional Fast Value Watch (`crates/larp-gpu/src/host.rs`, `crates/larp-gpu/src/queue.rs`):**
  - Keeps scanning every 30 s after startup so late-spawned `D3D Background Thread`s also inherit background-core pinning; adds opt-in `LARP_FAST_VALUE_WATCH=1` (`0` default) 80 µs micro-spin before kernel timer sleep in `watch_values()`.

### Visual Accuracy (`reMono.exe`)
- **30 FPS Hair Palette Recording-Time Capture (`crates/larp-gpu/src/hairtables.rs`, `pipeline/host.rs`, `draw.rs`, `host.rs`, `list.rs`, `resource.rs` · `LARP_HAIR_AT_RECORD=0` opt-out):**
  - Captures hair-palette uploads at command-list recording time for precomputed `HostPipeline::hair_resolve` pipelines, fixing grey/flashing hair artifacts near 30 FPS with zero extra lookup cost on non-hair draws.
- **Distant Night Building Window Barrier (`crates/larp-gpu/src/barriers.rs`, `pipeline/host.rs`, `draw.rs` · `LARP_DISTANT_WINDOWS_BARRIER=0` opt-out):**
  - Emits the required transition barrier before precomputed `HostPipeline::distant_windows` draws, eliminating flashing/white distant building windows at night with zero overhead on other draws.

### Documentation & Compatibility
- Preserved `translator-id: 6cadb3d8a3153d27e441bc0eaa9df634` (`0` shader recompilation from `v1.3.0`).
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.3.1+`).

## 1.3.0

**Shader Engine 2.0** milestone — **1 single clean shader-translator upgrade** (`translator-id: 6cadb3d8a3153d27e441bc0eaa9df634`) with **automatic full purge of legacy DXIL/blobs** (preserving `drawn-pipelines.txt`, `quad-pipelines.txt`, saves, and settings) and **`8–12×` faster Ultra-Fast (`~8k–10k`) first-start compilation**. Delivers **`+3.81%` native FPS** / **`+5.58%` 1% Low** (`-4.23%` CPU/frame) at 1440p Series X RT and **`+2.93%` native FPS** / **`+10.91%` 1% Low** (`-9.83%` p99 frametime) at 4K PS5 Pro RT+RR in balanced VIrage Downtown A-B-B-A vs `v1.2.26`, **`-12%` to `-37%` faster individual GPU pixel/compute passes** (`LARP_CARD_TIMES=1`), **`-180` to `-215 MB` Ray Tracing VRAM saved** via native NVAPI `op98` RT triangle-vertex fetch, **`Carregando` vs `Compilando`** pipeline-pill distinction with silent background drain, and full AMD RDNA 1/2/3/4 shader & stability hardening.

> **One-Time Shader Rebuild (`v1.2.x → v1.3.0`):** Because Shader Engine 2.0 modernizes the DXIL translator (`6cadb3d8a3153d27e441bc0eaa9df634`), reMono Launcher automatically deletes obsolete `v1.2.x` DXIL files and old `blobs-*` caches before compiling the new **Ultra-Fast (`~8k–10k`)** set (~2–6 min, zero wasted SSD space). All subsequent `v1.3.x` updates will preserve this `translator-id`.

### Shader Engine 2.0 (`crates/larp-shader`, `shaders/replace`)
- **DXIL Translator & Optimizer Overhaul (32-lane NVIDIA & 64-lane AMD validated; RDNA 1 `+canon-br` preserved):**
  - **Root CBV Promotion (`promo_cap` / `LARP_PROMO_CBV`):** Promotes hot constant buffers to direct root CBVs across full-screen pixel & compute shaders (`constants_in_place` + `promo_in_place`), cutting final-composite and post-processing GPU pass cost by up to **`-37.3%`** (`pixel 8866d7d19733564c: 0.338 → 0.212 ms`, `pixel 19acd330dacc8f32: 1.240 → 0.863 ms`, `compute 8bbcbda6008eaa37: 0.444 → 0.300 ms`).
  - **16-Byte Vector Loads (`field_rows.rs`), Heap Raw Buffer Views (`heap_views.rs`), Zero-Safe Fused Multiplies (`host_multiplies.rs`) & Shared Address Limits (`roomy_addresses.rs`):** Reduces scalar buffer fetches, eliminates redundant bounds checks, and lowers ALU/memory pressure across both RT and 4 GB Non-RT `mesh_emu` workloads (`mesh compute: 6.305 → 6.048 ms`, `pixel 1cd9bc63: -16.0%`).
  - **Costly Pass & Parallel Shadow-Classifier Optimization (`costly.rs`, `opt.rs`, `lower.rs`):** Parallel clear in shadow ray classifiers, modern DXIL cleanup passes (`lds_init`, `phi_forwarders`, `use_recompute`, `wavec_barriers`, `quad_perm`), and optional **`night_windows`** (`window_rooms.rs`, `LARP_NIGHT_WINDOWS=1`) + `globes.rs` interior window-globe hook.
- **AMD RDNA 1 / 2 / 3 / 4 Compatibility & Stability (`crates/larp-shader`, `crates/larp-gpu/src/descriptor/host.rs`, `barriers.rs`):**
  - Preserves `waveReadLaneFirst` + `nonUniformIndex` semantics, marks coherent UAVs (`0x4000`), expands the shader-visible descriptor heap for 1M views (preventing RDNA 2/3 `0x887A0006` in-world GPU page faults), and applies AMD strict-FP NaN protection (`amd_strict_fp`) while keeping `reMono`'s RDNA 1 `+canon-br` branch canonicalizer 100% intact.
- **NVAPI `op98` Native RT Triangle-Vertex Fetch (`crates/larp-gpu/src/nvapi.rs`, `rt.rs`, `shader-replace/nvapi/*.dxil`):**
  - Fetches BLAS triangle vertices directly via NVAPI `op98` on NVIDIA DXR GPUs with a 0-ULP boot self-test and `ALLOW_DATA_ACCESS_EX`, removing CPU/GPU shadow vertex copies to save **`-192 MB` (`-40%`) Ray Tracing VRAM** at 1440p (`480.5 → 288.5 MB`) and **`-180 MB` (`-38%`)** at 4K PS5 Pro RT+RR with **`0%` CPU overhead** (`LARP_NVAPI_OP98=0` opt-out).

### Engine CPU, Pipeline Cache & Overlay (`reMono.exe`)
- **Hot-Path CPU & Promoted-CBV Cache (`pipeline/host.rs`, `draw.rs`, `shadow.rs`, `descriptor.rs`):**
  - Packed optional `Stage` fields (`promo_cbvs`, `promo_in_place`, `nvapi_extn_param`) into `Option<Box<StageExtras>>` (`-32 B` per `Stage`), moved `bind_stage_extras` / `resolve_promo_cbv` out-of-line (`#[inline(never)]`), hoisted `stores` / `stores_by_address` into `Plan`, and precomputed `HostPipeline::window_cull`.
  - Added a 32-slot direct-mapped per-command-list **`PromoCbvCache`** (`LARP_PROMO_CBV_CACHE=0` opt-out) with `upload_blocks` & `shadow::fed_kept` fast paths and software prefetching on persistent descriptor stripes/records (`descriptor::expect_record`), turning a `-3.17%` pre-optimization overhead into a **`+3.81%` native FPS / `+5.58%` 1% Low** win over `v1.2.26` (`-4.23%` CPU/frame).
- **Distinct `Loading` vs `Compiling` Pipeline Pill & Silent Deferred Drain (`pipeline/make.rs`, `overlay/perf_ui.rs`):**
  - The top pipeline toast now clearly distinguishes **`Loading Pipelines` / `Carregando Pipelines`** (Cyan → Mint, disk cache hits) from **`Compiling Pipelines` / `Compilando Pipelines`** (Amber → Pink, active GPU PSO compilation with 2-second hysteresis), eliminating the misleading impression of continuous recompilation.
  - Deduplicated background `spawn_deferred_drain()` with gentle pacing (`BATCH = 8`, `300 ms`) on the last 2 logical cores so deferred background warming never pops up intrusive top-bar notifications during gameplay while foreground `REQUESTED` draws still promote immediately.
- **NVIDIA `sampler_order` Cache Guard (`pipeline/samplers.rs`, `pipeline/sampler_order.rs`, `pipeline/blobs.rs`, `pipeline/manifest.rs`):**
  - Proofs sampler-table layout order in pipeline blob keys so driver/cache sampler-order mismatches can never corrupt textures across cache reuse.

### Launcher (`reMono-Launcher.exe`)
- **Seamless `v1.3.0` Migration & Legacy Cache Purge (`shaders.rs`, `process.rs`):**
  - Detects the new `v1.3.0` `translator-id` (`6cadb3d8a3153d27e441bc0eaa9df634`) and automatically removes obsolete `v1.2.x` `cache/shaders/` DXIL files, old `cache/pipelines/blobs-*` directories, and stale `predicted-catalog/` before building the compact **Ultra-Fast (`~8k–10k`)** cache — zero wasted disk space, while strictly keeping `drawn-pipelines.txt`, `quad-pipelines.txt`, saves, mods, and `settings.ini`.
  - Gates `shader-replace/nvapi/` fingerprinting strictly to NVIDIA DXR GPUs so AMD and non-RT GPUs never experience false cache-invalidation alerts.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.3.0+`).

## 1.2.26

Massive pre-`1.3.0` engine & Launcher milestone — **`+2.02%` native FPS** and **`-2.96%` 1% Low frametime** (`-2.34%` CPU/frame) in balanced VIrage A-B-B-A vs `v1.2.25`, **`-1.52 GB` (`-84%`) reduction in `Heaps Free Space`** at 4K PS5 Pro RT+RR+FG (`1,800 → 282 MB`), **`8–12×` faster Ultra-Fast (`~10k`) first-start shader compilation** (`7,832` essential pipelines + silent background drain), bounded scene-cut mip drain/compaction, Intel XeSS `3.0.2` FG live toggle + `PacingMode::Even`, AMD non-RDNA4 FSR `3.1.x` default + persistent `faulted-pipelines.txt`, and Launcher quality-of-life upgrades — **last `v1.2.x` release preserving `100%` shader & pipeline-cache compatibility** on NVIDIA (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero rebuild).

### Engine (`reMono.exe`)
- **Wave 17 + D3D12 Hot-Path Optimizations (`draw.rs`, `frame.rs`, `framewaits.rs`, `host.rs`, `pieces.rs`, `pipeline.rs`, `pipeline/make.rs`):**
  - Integrated validated Wave 17 hot-path wins (`LARP_FAST_BIND_STAGE`, `LARP_FAST_PLACE_SLAB`, `LARP_FAST_BUILT_KEEP`, `LARP_FAST_PIECES_ANSWER`, `LARP_FAST_USED_LATELY`, and leaf `#[inline(always)]` on `HostList`, `frame`, `framewaits`, and `pipeline`).
  - Added per-list constant-buffer raw SRV deduplication (`LARP_CONST_RAW_SRV_CACHE`, default ON) and inline `settled: AtomicPtr<HostPipeline>` fast path on `Pipeline`.
  - Promoted title GPU upload heaps (`card_mapped_buffer_as`, `uav_buffer_in_mapped_heap`) to `D3D12_RESIDENCY_PRIORITY_HIGH`.
- **VRAM Spill & Scene-Cut Hitch Elimination (`mips.rs`, `texheap.rs`, `cardmem.rs`, `cardmem/trim.rs`, `ownedslab.rs`, `heaps.rs`, `pager.rs`, `poolheap.rs`, `regions.rs`, `dlss.rs`, `streamline.rs`, `dlssfg.rs`):**
  - Added wall-clock submission caps `LARP_MIPS_DRAIN_MS` (`5 ms`) and `LARP_COMPACT_BUDGET_MS` (`2 ms`, max `16` textures / `16 MiB` per frame) with front re-queuing to eliminate `140–220 ms` scene-cut hitches and Streamline DLSS-G resets.
  - Tuned texture heap block sizing (`16 MiB` `< 5 GiB`, `32 MiB` `< 10 GiB` or `< 4 GiB` headroom or when DLSS 5 NR is active on `<= 18 GiB`, `64 MiB` `10–18 GiB`, `128 MiB` only `> 18 GiB` without NR), cutting 4K PS5 Pro `Heaps Free Space` from `~1.8 GB` to `282 MB`.
  - Enabled `LARP_CARD_HEAP_16MB_4GB` (default ON) for 4 GB GPUs (`32 MB` heap slack), flipped `LARP_DLSS_KEEP_SR` default OFF (`-150–300 MB` with RR), released DLSS-G VRAM (~300 MB) on FG off, cleared RR guides on frame reset, woke `cardmem::trim` on `RESULT_WARN_OUT_OF_VRAM`, and added `HitchDetector` (`LARP_FG_NO_HITCH`, default ON).
  - Added dynamic VRAM-following streaming pool (`LARP_DYNAMIC_STREAM_POOL`, anti-thrashing storm grant + `PAST_MOST = 192 MiB` over-budget step-down + `100 ms` streaming-pause give-way), `LARP_NR_STREAM_SCALE` auto budget scaling with DLSS 5 NR, `EIGHT_GB_FG_EXTRA_MARGIN` (`192 MiB`) + `3,600 MiB` startup pool cap on 8 GB GPUs with FG active, and synchronous `AliasPool` reclaim on preset change (`LARP_SYNC_POOL_RECLAIM`) + 1-page and `< 10 GB` `R8/R16_UINT` small-card poolheap isolation.
- **AMD RDNA 1/2/3 & Non-RT Improvements (`ambient.rs`, `mesh_emu.rs`, `ffx.rs`, `fsr.rs`, `pipeline/compiler_guard.rs`):**
  - Fixed camera-down ambient blackout (`LARP_AMBIENT_PITCH_HOLD`, default ON) when pitching the camera steeply toward the ground on non-RT GPUs.
  - Raised 8 GB non-RT `mesh_emu` ring to `256 MiB` (`4 × 64 MiB`) when FG is OFF (keeping `192 MiB` with FG ON) with tighter EWMA packing (`1.5× mean + 1`) to cut ring flushes.
  - Defaulted non-RDNA4 AMD GPUs to FSR `3.1.x` (`LARP_FSR_VERSION` override with safe fallback) to prevent `amdxc64` NULL crashes on RDNA 2/3, and added persistent per-driver `faulted-pipelines.txt` SEH skip-list (`LARP_AMD_FAULT_LIST=0` opt-out).
- **Intel XeSS `3.0.2` Frame Generation, Live F10 Controls & Stability (`xefg.rs`, `dlssfg.rs`, `dlss.rs`, `frame.rs`, `planes.rs`, `overlay/perf.rs`, `larp-loader`):**
  - Upgraded Intel XeSS FG to zero-copy `RV_UNTIL_NEXT_PRESENT` depth/MV sharing, fixed `RES_DEPTH` to pass render resolution, added `PacingMode::Even` (`LARP_XEFG_EVEN_PACE=0` opt-out, `4%` cap + smooth recovery), shown-FPS cap enforcement, letterbox tagging, and **live F10 toggle** via `settings.ini` (`frame_generator = xess`) without restarting.
  - Added live F10 **`dlss_preset`** picker (`Auto` → `K` for Quality/Balanced/DLAA, `M` for Performance, `L` for Ultra Perf; or explicit `K`/`J`/`L`/`M`/`E`).
  - Added `125 FPS` loading/menu cap before gameplay (`LARP_MENU_CAP_FPS=0` opt-out), zero-alpha `discard` on blended HUD planes, 3 byte-verified VEH title-stop crash guards (`LARP_TITLE_STOP_GUARDS=0` opt-out), and upgraded F9 HUD (`"ReBAR"` → **`"ReBAR Direct"`** + side-by-side **`Min / Max (60s)`** & **`Min / Max FG (60s)`**).
- **Ultra-Fast (`~10k`) First-Start Prewarm & Clean Exit (`crates/larp-game/src/early_pipelines*`, `crates/larp-gpu/src/pipeline/{make.rs, blobs.rs}`, `apps/larp/src/main.rs`):**
  - Expanded the embedded early-drawn pipeline seed to **6,841** verified opening-sequence + open-world keys (`b99f876b74d4a77f.txt`).
  - Added `warm-pipelines --essential` and `LARP_PREWARM_TIER=essential` + `LARP_DEFERRED_DRAIN=1` (low-priority background trickle pinned to the last 2 logical cores during gameplay), cutting initial warm count from `~99,000` down to **`~7,800–10,500`** (`~8–12×` faster first start) with synchronous 30 s blob flush and instant clean exit (fixing the 100% exit hang).

### Launcher (`reMono-Launcher.exe`)
- **Ultra-Fast (`~10k · New Default`) Shader Tier & Orphan-Blob Cleanup (`shaders.rs`, `config.rs`, `process.rs`, `views.ts`, `main.ts`, `shaderProgress.ts`):**
  - Added **`Ultra-Fast (~10k)`** (`ShaderTier::Essential`) as the default first-time tier (preserving existing users' saved tier), calling `warm-pipelines --essential` and enabling `LARP_PREWARM_TIER=essential` + `LARP_DEFERRED_DRAIN=1` at launch.
  - Added automatic **Orphan Shader Blob Detector** (`> 2×` active catalog & `> 120k` blobs) with a 1-click **Clean & Rebuild Cache** banner, and strengthened `prune_stale_blobs()` to delete legacy `blobs-*` folders and `predicted-catalog/` completely on translator/driver upgrades while preserving `drawn-pipelines.txt`, `quad-pipelines.txt`, `created-pipelines.bin`, saves, and `settings.ini` (ready for `v1.3.0`).
- **Home PostFX & Live Upscaler Controls + 4 GB Banner Fix (`views.ts`, `process.rs`):**
  - Added Home quick controls for **Depth of Field (`depth_of_field`)**, **Heat Haze (`heat_haze`)**, and live **DLSS Preset (`dlss_preset`)** synced directly to `settings.ini`.
  - Stopped forcing `LARP_XESS_FG` env var when XeSS FG is selected so Intel XeSS FG can now be toggled live in `F10` without restarting.
  - Automatically hides the yellow **4 GB Preset** reminder banner once the 4 GB Low-VRAM preset (`low_vram_fg` or `Series S · 720p · Textures -2`) is already applied.
- **PC Setup Windows Energy Saver Check (`pcsetup.rs`):**
  - Detects Windows Energy Saver / Battery Saver (`GetSystemPowerStatus`, even while plugged into AC power on Windows 11) and provides a 1-click button opening `ms-settings:powersleep`.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.26+`).

## 1.2.25

Faster dense-city texture streaming & lower CPU detile load on 6–8 GB GPUs (RX 5700 / RTX 5060 / RTX 4060 / GTX 1060), pinned/favorite quick-restore save slots with automatic-pruning protection, complete Series S/X default quality labels, and cleaner Ray Tracing / Toksvig row layout — preserves **`100%` shader & pipeline-cache compatibility** on NVIDIA (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero cache rebuild) and AMD GPUs.

### Engine (`reMono.exe`)
- **Headroom-Aware GPU Detile Scratch Arenas (`crates/larp-gpu/src/detile_gpu.rs`):**
  - Added `LARP_DETILE_HEADROOM_ARENAS` (default ON; `=0` opt-out): keeps the full 4-arena (`64 MiB`) GPU detile scratch pool on 6–8 GB GPUs (`budget >= 5 GiB`) whenever `>= 384 MiB` of VRAM remains free below `target()`, instead of clamping to 2 arenas (`32 MiB`) past the 80% compaction threshold and spilling dense-city streaming bursts onto CPU `dstorage` workers. 4 GB-class GPUs (`< 5 GiB`) remain strictly conservative (`3 / 2 / 1` arenas) and `trim_idle()` still releases excess idle arenas automatically.
- **Adaptive 8 GB Kept-Mip Headroom (`crates/larp-gpu/src/mips.rs`):**
  - Added `LARP_KEPT_ADAPTIVE_8GB` (default ON; `=0` opt-out): lets 8 GB-class GPUs (`target >= 6.25 GiB`) grow their kept-mip texture cache by `+64..192 MiB` (e.g., `~292 → ~484 MiB`) when ample spare VRAM exists above `reserve`, stepping smoothly back down to `base` before pressure trim ever fires — cutting repeated texture eviction, re-decompression, and re-detiling churn during fast city traversal while leaving 4 GB and 6 GB cards untouched.
- **2× Background Texture Pre-Makers, `NORMAL` Burst Helpers & Backlog-Aware Drain (`crates/larp-gpu/src/mips.rs`):**
  - Added `LARP_REMONO_EARLY_MAKERS` (default ON; `=0` opt-out): runs 2 background `larp-mips-textures` pre-make workers (`1,024` total queue capacity) on `>= 8`-thread CPUs to prevent `early_full` queue overflows during large city texture bursts, and runs `larp-mips-burst` helpers at `NORMAL` priority (depth 2) when actively unblocking the submission thread.
  - Made `slice_budget` (`LARP_REMONO_MIPS_BUDGET`) backlog-aware when `> 4×` budget (`> 256` ops) queues up during sudden area transitions, draining smoothly up to `4×` budget per submission so high-detail textures settle faster without stalling normal frames.
- **Compiler Warning Cleanup (`crates/larp-hle/src/settings.rs`):**
  - Narrowed `publish_overlay_summary` visibility to remove the `private_interfaces` build warning.

### Launcher (`reMono-Launcher.exe`)
- **Pinned / Favorite Quick-Restore Save Slots (`launcher/src-tauri/src/saves.rs`, `main.rs`, `launcher/src/views.ts`, `main.ts`, `types.ts`, `style.css`):**
  - Added a one-click **★ / ☆ Pin** button on every save card in the **Saves** tab so favorite checkpoints and backups stay pinned at the top for instant restoration, with a dedicated **`★ Pinned / Fixados`** filter pill and gold highlight badge.
  - Pinned status persists in `.remono-slot.json`, survives renames and overwrites, and **protects pinned automatic exit backups (`auto-*`) from automatic retention pruning**.
- **Complete Verified Series S & Series X Default Quality Labels (`launcher/src/views.ts`):**
  - Populated every verified Xbox Series S and Series X engine default from live `first settings apply` probes in `KNOWN_TITLE_DEFAULTS` (including `reflection_quality`, `local_shadow_quality`, `global_illumination_quality`, `rt_directional_shadows`, `lighting_quality`, `texture_quality`, `bvh_quality`, `shadow_*`, `volumetrics_*`, and `water_*`), so Home and Settings dropdowns always show the actual console level (e.g., `Default (Low)` / `Default (Medium)` / `Default (High)`) instead of bare `Default (Series S)` / `Default (Series X)`.
- **Clean Ray Tracing & Toksvig Sub-Row Layout (`launcher/src/views.ts`, `style.css`):**
  - Refactored the **Ray Tracing (RT)** row into a clean stacked layout (`.setting-row-stack` + `.setting-row-main` + `.rt-toksvig-subrow`) so the RT segmented buttons align neatly with the **Ray Tracing (RT)** header and the **RR Anti-Shimmer Filter (Toksvig)** control sits in its own subtle indented sub-row with right-aligned `Off | 0.5 (Soft) | 1.0 (Default)` buttons.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.25+`).

## 1.2.24

6 GB / legacy GPU stability & FPS overhaul (age-gated VRAM trim, live EWMA indirect Mesh Shader packing, 16 GB RAM + 6 GB VRAM Auto-Hardware tuning), F9 Advanced full Home-config telemetry + PS5 Pro profile detection + GPU Power false-alarm fix, custom quick-save graphics profile slots (1–5), and Launcher UI polish — preserves **`100%` shader & pipeline-cache compatibility** on NVIDIA (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero cache rebuild) and AMD GPUs.

### Engine (`reMono.exe`)
- **Age-Gated Kept-Mip VRAM Trim & Real Thrash Feedback (`crates/larp-gpu/src/cardmem/trim.rs`, `trim/rules.rs`, `mips.rs`):**
  - Added `LARP_VRAM_TRIM_AGE` (default ON; `=0` opt-out): records `kept_at_frame` and `kept_at_ms` when textures enter the kept-mip cache and stops proactive eviction in O(1) as soon as the oldest kept mip is younger than the tier's idle threshold (`Steady >= 75%` `60 s`, `Warm >= 85%` `30 s / 900 fr`, `Critical >= 95%` `5 s / 150 fr`), preventing healthy 6–16 GB GPUs from panic-evicting active working-set textures and re-detiling gigabytes per minute.
  - Gated `Tier::Critical` escalation on `used >= target` so healthy 6–8 GB cards sitting below target stay gently in `Tier::Warm` while 4 GB cards with tighter targets still escalate safely.
  - Wired real re-entry thrash feedback (`take_trim_thrash_back()`) into `cardmem::trim::step()` so `stretch` backs off automatically whenever trimmed textures are immediately re-requested.
- **Live Per-Program EWMA Indirect Mesh-Emulation Wave Packing (`crates/larp-gpu/src/mesh_emu.rs`):**
  - Added `LARP_MESH_EMU_EWMA` (default ON; `=0` opt-out): expands the indirect helper GPU stats UAV to track live per-program wrapping `raw_x` sum and call counts alongside `pipe_max`, updating an EWMA (`1/16`-group fixed-point) every `100 ms` with zero extra root-signature slots and zero GPU clears.
  - Sizes packed waves from `2× live mean + 2 groups` (capped by historical peak and `arena_cap / 3`, with `16 KiB` for 100%-culled slots and debounced `PACK_OVERFLOW_MULT` escalation), eliminating the `flushes=ring` / barrier storm caused by stale landmark peaks in `mesh-emu-rooms-v1.bin` on 6 GB non-Mesh-Shader GPUs (Pascal / RDNA 1).
- **F9 Advanced Overlay — PS5 Pro Profile, Complete Home Graphics Telemetry & GPU Power Fix (`crates/larp-gpu/src/overlay/perf.rs`, `sensors.rs`, `rt.rs`, `crates/larp-hle/src/settings.rs`, `settings/menu.rs`):**
  - Fixed `Profile / cap` showing `Series X` when the **PS5 Pro** preset is active — now detects the active PS5 Pro profile live (even after tweaking individual keys) and displays **`PS5 Pro · <cap>`**.
  - Expanded the F9 Advanced **`CONFIGURATION`** section to display all Launcher Home graphics & engine settings live (synced with `F10`): `Profile / cap`, `Upscaling` (method + mode + %), `Ray Tracing` (`RT Console` / `RT Light` / `RT + RR (Toksvig)` / `Off (SM 6.6)`), `DLSS 5 Neural`, `Frame Gen` (generator + multiplier), `Reflex`, `Textures`, `Draw / Traf / Crowd`, `Refl / Mir / GI`, `Shadows (S/L/RT)`, and `Engine / RAM` (`ReBAR`, `Preload`, `Lazy`, `4GB FG`).
  - Fixed false-positive `GPU POWER` alerts in Limiter / `Clock limit` when NVML's transient `NVML_SW_POWER` bit pulsed well below TDP (e.g., `195 / 300 W`): software power-cap reporting now requires board draw `>= 90%` of the enforced power limit while `NVML_HW_POWER_BRAKE` remains unconditional.
- **In-World Requested-Pipeline Backlog Burst (`crates/larp-gpu/src/pipeline/make.rs`):**
  - Added `LARP_REQUESTED_BURST` (default ON; `=0` opt-out): when an active in-world burst of drawn `REQUESTED` pipelines queues up (`>= 12` pending, e.g., when running with `Preload = Off` or entering a brand-new area), temporarily raises `REQUESTED` worker concurrency up to `min(6, steady * 3/4)` and boosts those workers to `THREAD_PRIORITY_NORMAL` until the backlog drains (`<= 2`), preventing multi-minute `BELOW_NORMAL` starvation and missing-geometry pop-in on 6C/12T CPUs while keeping steady gameplay at `0%` overhead.
- **Neon Sunset Glass Hotkey Toast Notifications & Clean Default Hotkeys (`crates/larp-gpu/src/overlay/perf_ui.rs`, `overlay.rs`, `host.rs`, `crates/larp-hle/src/settings/menu.rs`, `modules/gameinput/mnk.rs`):**
  - Added persistent (~3.5 s) top-center **Neon Sunset Glass** pill toasts (matching the `"Compiling Pipelines"` card design with keycap badge, localized PT/EN status pill, and smooth Cyan→Pink countdown bar) for every live non-menu hotkey on both ON and OFF transitions: **`F7`** (First-Person / Third-Person Camera), **`Alt + Enter`** (Borderless Fullscreen / Windowed), and **`[` / `]`** (live Aim Sensitivity readout). Coexists cleanly with pipeline progress toasts and uses zero CPU while idle.
  - Retired legacy diagnostic keys **`F5`** (Force On-Foot), **`F6`** (Unlock Cursor), and **`F8`** (Vehicle Auto-Center cycle — already in `F10 → Controls` and `Launcher → Controls`) from default bindings behind opt-in `LARP_DEBUG_HOTKEYS=1` to eliminate accidental presses during gameplay.
- **Faster Offline Compute Shader Skip & Finalizing Stage Signal (`crates/larp-gpu/src/pipeline/blobs.rs`, `make.rs`):**
  - Added `LARP_WARM_SKIP_COMPUTE` (default ON; `=0` opt-out) so offline `warm-pipelines` skips compute blobs already cached on disk without affecting live gameplay boot, and emits `WARM_FINALIZING` before disk flush / manifest writing.

### Launcher (`reMono-Launcher.exe`)
- **Custom Quick-Save Graphics Profiles — Slots 1–5 (`launcher/src-tauri/src/config.rs`, `main.rs`, `launcher/src/views.ts`, `main.ts`, `style.css`):**
  - Added 5 MSI-Afterburner-style quick-save slots right below the Home preset cards (`custom-profiles.json`) so players can save, name, overwrite, load in 1 click, or clear complete Launcher + `settings.ini` graphics profiles (showing console/PS5 Pro, resolution, RT, and FG badges).
- **Home Display Mode & Entry / 6 GB Auto-Hardware Tuning (`launcher/src-tauri/src/hardware.rs`, `launcher/src/views.ts`, `main.ts`):**
  - Added **Display Mode** (`Default (Fullscreen)` / `Borderless Fullscreen (Direct Flip)` / `Windowed`) directly on Home (`Início`) beneath Output Resolution, with a clear note that DX12 Borderless Fullscreen uses Direct Flip zero-latency presentation and `Alt+Enter` toggles live.
  - Kept **Shader Preload = `Essential` (`drawn`)** as the recommended default on `<= 16 GB RAM` / `<= 8 GB VRAM` systems (`~200 MB RAM`, built-in `2 GiB` free-RAM floor, prevents world-entry stalls and missing geometry caused by `Off`), while updating Entry GPUs with `FG = Off` to **NVIDIA Reflex = `Off`** + **`Frame Latency = 2`** (switching to `Reflex On` + `Frame Latency = 1` when opting into Frame Gen).
  - Added clear amber warning pills on **NVIDIA Reflex** (when `On`/`Boost` with `FG = Off`, or `Off` with `FG = On`) and **Shader Preload** (warning when set to `Off`, or when `Auto`/`Full` is used on `<= 16 GB RAM`).
- **UI & Shader Progress Polish (`launcher/src-tauri/src/shaders.rs`, `launcher/src/shaderProgress.ts`, `views.ts`, `main.ts`, `style.css`):**
  - Added **Step 3 of 3 (`Saving cache to disk & finalizing manifest...`)** so shader compilation never appears frozen at `100%` while writing manifests and cleaning obsolete blobs.
  - Fixed Ray Tracing segmented buttons all deselecting when choosing **PS5 Pro** or editing `RT Sun Shadows` — keeps `RT + Ray Recon` / `RT Console` highlighted alongside a `(Custom)` badge, and resets `rt_local_shadows` in `apply-preset('max-fidelity')`.
  - Populated verified Xbox Series X / Series S default labels (`KNOWN_TITLE_DEFAULTS`) for Home reflection, mirror, shadow, GI, and RT shadow selectors, removed technical `"A/B test"` phrasing from the Toksvig description, and fixed `.setting-ctrl` flex wrapping so `RT + Ray Recon` never clips at the right edge.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.24+`).

## 1.2.23

Launcher Home fidelity controls, persisted shader compilation tier, accurate phase counter, and automatic Windows obsolete blob-cache cleanup — ships on top of the proven `v1.2.22` PGO engine (`100%` shader & pipeline-cache compatibility on NVIDIA `translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` and AMD, zero cache rebuild).

### Launcher (`reMono-Launcher.exe`)
- **Home (`Início`) Fidelity & Latency Controls (`launcher/src/views.ts`, `main.ts`, `style.css`, `spotlight.ts`):**
  - Added a 4th 1-click Home preset card: **Max Fidelity · PS5 Pro + RT + Ray Recon** (`PS5 Pro` High/Ultra keys + hardware RT + DLSS Ray Reconstruction + Toksvig `1.0` + 60 FPS + NVIDIA Reflex `On`, with clean VRAM/runtime hints). Switching back to **Series X Quality** cleanly clears PS5 Pro overrides back to 1:1 Xbox Series X defaults.
  - Added **Reflections, Shadows & Lighting Quality** directly on Home: quick dropdowns for `Reflections`, `Mirrors`, `Sun Shadows`, `Local Shadows`, `Global Illumination`, and `RT Sun Shadows` (when RT is supported), with status badge (`Console Default` / `PS5 Pro` / `Custom`) and a 1-click `Console Default` reset button.
  - Added **RR Anti-Shimmer Filter (Toksvig · `LARP_RR_TOKSVIG`)** inline inside the Ray Tracing row (`Off` / `0.5 Soft` / `1.0 Default`, persisted in `config.json` and active by default at `1.0` whenever `RT + Ray Recon` is enabled, zero FPS cost).
  - Added **Texture Detail (VRAM Saver)** (`Auto / Full / -1 Level / -2 Levels`) and **NVIDIA Reflex (Low Latency)** (`Auto / Off / On / On + Boost`, shown on NVIDIA GPUs / Advanced mode) directly on Home, live-synced with `F10`.
- **Shader Updater, Phase Display & Automatic Disk Cleanup Fixes (`launcher/src/shaderProgress.ts`, `main.ts`, `views.ts`, `launcher/src-tauri/src/shaders.rs`, `config.rs`):**
  - Fixed shader progress phase denominator displaying `Phase X of 10` even during `Quick` (`basic`, 2 phases) or `Recommended` (6 phases) runs — now accurately displays `Phase 1 of 2` (`Quick`), `Phase 1 of 6` (`Recommended`), or `Phase 1 of 10` (`Complete`).
  - Persisted the user's selected compilation tier (`shaderTier`: `Quick` / `Recommended` / `Complete`) in `config.json` and stopped `Update & Clean Shaders` from silently overriding the chosen tier back to `Quick`; both the Home banner and bottom dock now display the active tier label and switch to `Compiling Shaders...` while a build is active.
  - Added automatic Windows dead-blob cleanup (`prune_stale_blobs`) before Stage 2 whenever the GPU driver, translator, or schema changes (`D3D12_ERROR_DRIVER_VERSION_MISMATCH`), freeing gigabytes of obsolete files in `cache/pipelines/blobs/` while strictly preserving `created-pipelines.bin` and preserving cached blobs during `shader-replace`-only updates.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.23+`).

## 1.2.22

Clean-room descriptor-table coalescing, zero-write 2-way shape caching, lock-free ReBAR direct-heap stripe marking, AVX2 `Built` buffer resets, and per-list batched draw/COM tracking optimization release — cuts total profile-guided executed blocks by **`-31.1B (-8.0%)`**, deterministic Downtown 60 s `P95` by **`-1.21 ms (-3.04%)`** and `P99` by **`-2.01 ms (-4.02%)`** (3/3 pairs won on P95 and P99 in balanced 6-run `A-B-B-A-A-B`, `0` errors), and delivers **`+0.58 FPS (+1.72%)`** mean FPS while preserving **`100%` shader & pipeline-cache compatibility** on both NVIDIA (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero rebuild) and AMD GPUs.

### Engine (`reMono.exe`)
- **Persistent Descriptor-Table Write Coalescing & Single-TLS Fill Tracking (`crates/larp-gpu/src/tablefill.rs`, `list.rs`, `list/thin.rs`):**
  - Added `LARP_FAST_TABLEFILL_COALESCE` (default ON): adds a thread-local 1-entry MRU persistent-table cache and `WRITTEN_BUMPED: Cell<u128>` per-rewrite write coalescing inside `Rewriting` (`written_lookup` calls `-99.975%` / `4,022×` fewer, `will_write_lookup` `-99.0%` / `100×` fewer), flushing the final generation bump before releasing write locks in `Rewriting::drop()`.
  - Added `LARP_FAST_TABLEFILL_NOTE` (default ON): cuts `noted()` to a single TLS access, outlines odd-layout warnings cold, and decodes layout entries from a single 64-bit header load with a cold `Vec::reserve` fallback and raw-pointer scalar loop (zero YMM spilling).
- **Read-Only 2-Way Placed-Shape TLS Cache & Disjoint Size-Sorted Shader Heaps (`crates/larp-gpu/src/descriptor.rs`, `descriptor/stage.rs`):**
  - Added `LARP_FAST_SHAPE_CACHE` (default ON): replaces `RefCell<Vec<[CachedShape; 2]>>` and 128-byte `ways.swap(0, 1)` copies on way-1 hits with a drop-safe borrow-free TLS cache (`ShapeCacheSlot`) using a 1-bit victim flag on `ways[0].number` so all read hits are 100% read-only (zero dirty cache lines), plus unrolled dual-lane SSE4.2 CRC32C hashing and branchless 64-bit XOR-OR `shape_eq` (`words_for_placed_inner` eliminated from Top 40 PGO hotspots).
  - Updated `LARP_FAST_SHADER_SLOT` to sort pairwise-disjoint shader heaps descending by span size in `shader_heaps_change()`, bringing the primary shader heap to `entries[0]` (`4.5 → 1.0001` iterations/hit, `99.99%` first-slot hit).
  - Inlined `stage::Table::made` / `made_with_page` and `KeyHasher` leaf methods (`stage::Table::made` and `KeyHasher::hash_one` eliminated from Top 40 PGO hotspots).
- **Interleaved Direct-Heap Stripe Marks & Lock-Free `FEED` Accounting (`crates/larp-gpu/src/heapfeed/direct.rs`, `heapfeed.rs`):**
  - Added `LARP_FAST_HEAPFEED_DIRECT` (default ON): interleaves `(copy, direct)` 4 KiB stripe marks into adjacent 8-byte words (`-50%` cache misses per stripe), replaces `LOCK CMPXCHG` `fetch_max` in `Marks::wrote` with a read-first monotonic store under `FEED` (eliminating `LOCK CMPXCHG` and redundant dirty stores within a submission), and accumulates `Feed` and `direct` telemetry in plain non-atomic counters under `FEED` (`-4` `LOCK XADD`s per announcement).
- **AVX2 `Built` Fills, Bitmask `State::clear`, Batched Draw Counters, Fast COM Retain & Lock-Free PSO L1 Lookup (`crates/larp-gpu/src/draw.rs`, `host.rs`, `list/thin.rs`, `apps/larp/src/title_opt.rs`):**
  - Added `LARP_FAST_BUILT_FILL` (default ON): inline AVX2 `fill_u32_raw` + `ptr::write_bytes` replacing `Vec::extend_with` on `Built` and `stage_lists` scratch vectors.
  - Added `LARP_FAST_STATE_CLEAR` (default ON): `vertex_dirty: u32` and `persistent_fast_live: [u64; 4]` bitmasks so `State::clear()` and `State::flush_tables()` touch only active slots.
  - Added `LARP_FAST_DRAW_COUNTERS` (default ON): batches per-draw/dispatch increments into `State` and flushes once per command-list close/clear (`-93%` TLS + `LOCK XADD` ops).
  - Added `LARP_FAST_RETAINED` (default ON): 1-entry MRU + 64-slot multiplicative-hashed COM pointer dedup table in `list::thin::Retained` with fast empty `clear()` (`Front::retain` eliminated from Top 40 PGO hotspots).
  - Added `LARP_FAST_PSO_LOOKUP` (default ON): borrow-free drop-safe `PsoCacheSlot` TLS, single 64-bit descriptor load, and branchless 6-qword `PsoKey::matches`.
- **Fresh 3-Pass Steady-State MSVC `x86-64-v3` Fat-LTO + PGO Build & Controlled Verification (`0` errors, `0` MinGW DLLs, 3 consecutive full-res visual frames verified):**
  - **Downtown 60 s · `2560×1440` Series X RT · DLSS Quality (K) (`v1.2.21 → v1.2.22`, 6-run balanced `A-B-B-A-A-B` under live background load tracking):** `33.908 → 34.491 FPS (+0.583 FPS / +1.72%)`, **`P50 29.15 → 28.76 ms (-1.34%)`**, **`P95 39.79 → 38.58 ms (-1.21 ms / -3.04%, 3/3 pairs won)`**, **`P99 49.99 → 47.98 ms (-2.01 ms / -4.02%, 3/3 pairs won)`**, `cpu_ms/f 370.07 → 366.80 (-0.89%)`.
  - **6 GB Tier-1 (`--card-budget 5200`, `1280×720` Series S FSR Quality):** `39.44 FPS`, `P50 25.10 ms`, `P95 31.75 ms`, `P99 35.80 ms`, `vram 4,503 / 5,037 MiB`, `refused_total=0`, `0` errors.
  - **4 GB Low-VRAM (`--card-budget 3250`, `1280×720` Series S FSR Quality, `LARP_LOW_VRAM=1`):** `35.73 FPS`, `P50 27.55 ms`, `P95 37.49 ms`, `P99 45.45 ms`, `vram 3,081 / 3,090 MiB`, `refused_total=0`, `0` errors.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.22+`).

## 1.2.21

Clean-room TLS elimination, lock-free descriptor-table range & shader-heap snapshot, bounded vertex-buffer bit-scan, and material-bind hot-path optimization release — cuts deterministic Downtown 60 s `P99` frametime by **`-3.19 ms (-7.71%)`**, worker command-list close time by **`-5.32%`**, and open time by **`-2.93%`**, delivering **`+0.65 FPS (+1.83%)`** mean FPS (3/3 pairs won in balanced 6-run `A-B-B-A-A-B`, `0` errors) while preserving **`100%` shader & pipeline-cache compatibility** on both NVIDIA (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero rebuild) and AMD GPUs.

### Engine (`reMono.exe`)
- **TLS-Free Shader-Store Propagation & Bounded Vertex-Buffer Bit-Scan (`crates/larp-gpu/src/draw.rs`):**
  - Eliminated the thread-local `STORES: Cell<bool>` TLS round-trip on every descriptor stage bind (previously `1.71B` profile blocks / ~30% of `bind_stage` samples) by propagating `stores: bool` directly from `Translated::stores` down to `readable()`.
  - Added `LARP_FAST_VB_SCAN` (default ON): bounds `D3D12_VERTEX_BUFFER_VIEW` stack zeroing to the active prefix `32 - slots.leading_zeros()` and iterates only set slots via `trailing_zeros()` bit-scanning in `State::inputs()`, eliminating ~90% of stack zero-fills and ~85% of empty loop iterations per vertex-buffer switch.
- **Read-Mostly Global-Table Rewrite Guard & Persistent Table Range Fast Path (`crates/larp-gpu/src/list/thin.rs`, `list.rs`, `tablefill.rs`):**
  - Added `LARP_FAST_REWRITING_GUARD` (default ON): guards `thin::rewriting()` behind a cache-line-isolated process-wide `REWRITING_ACTIVE: AtomicU32` counter so descriptor writes and copies outside global-table rewrites skip Windows MSVC TLS lookups (`1.52B` profile blocks eliminated), with `will_write()` inlining the fast check and outlining the rewrite path.
  - Added `LARP_FAST_TABLEFILL_RANGE` (default ON): publishes read-mostly `[PERSISTENT_LOW, PERSISTENT_HIGH)` bounds inside `PERSISTENT.get_or_init(...)` so non-persistent descriptor copies in `tablefill::written()` exit in two relaxed loads without touching `OnceLock` or dereferencing `Persistent`.
- **Flat Inline Shader-Heap Snapshot & Range Rejection (`crates/larp-gpu/src/descriptor.rs`):**
  - Added `LARP_FAST_SHADER_SLOT` (default ON): replaces `Vec` heap indirection and `Heap::index()` dereferences in `shader_slot()` (`893M` profile blocks) with a cache-line-aligned `[low, high)` fast reject plus a flat inline `ShaderHeapSnap` storing `(start, end, heap, shift)` directly, and reuses the `[low, high)` bounds check in `BatchHeap::resolve()` so multi-descriptor copies into CPU-only heaps never contend on `SHADER_HEAPS.read()`.
  - Added `LARP_FAST_PLACED_SHAPE` (default ON): eliminates redundant `normalize_placed_desc()` copies when `create_placed_srv` / `create_placed_uav` construct `Shape` keys (`shape_of_normalized`, unit-tested bit-exact across all SRV/UAV dimensions `1..=11`).
- **Pre-Resolved Title Descriptor-Fill, Audio-Zero & Material-Bind Hot Paths (`apps/larp/src/title_opt.rs`, `native_jobs.rs`, `heap_events.rs`):**
  - Pre-resolved table-fill null/helper statics and moved dirty-slot slow paths into `#[cold] #[inline(never)] table_fill_dirty_slow()` in `table_fill_avx2()` while preserving both 2-ahead and 1-ahead pointer prefetches.
  - Added `LARP_AUDIO_ZERO_PREFETCH` (default ON): interleaves `prefetchw` hints for the next 1 KiB audio mix buffer directly into the inline AVX2 zeroer.
  - Added `LARP_FAST_MATBIND_STATICS` (default ON): pre-resolves `ORIGINALS[MATERIAL_BIND]`, `HeapEvents` table pointer, and fast-mode flag into `Relaxed` statics in `material_binding()` and marks `setters_done()` cold, preserving exact `SeqCst` memory ordering.
- **Fresh 3-Pass Steady-State MSVC `x86-64-v3` Fat-LTO + PGO Build & Controlled Verification (`0` errors, `0` MinGW DLLs, 3 consecutive full-res visual frames verified):**
  - **Downtown 60 s · `2560×1440` Series X RT · DLSS Quality (K) (`v1.2.20 → v1.2.21`, 6-run balanced `A-B-B-A-A-B`, 3/3 pairs won):** `35.743 → 36.397 FPS (+0.653 FPS / +1.83%)`, **`P50 27.79 → 27.27 ms (-1.87%)`**, **`P95 35.23 → 34.22 ms (-1.02 ms / -2.89%)`**, **`P99 41.34 → 38.15 ms (-3.19 ms / -7.71%)`**, `prep 7.49 → 7.39 ms (-1.42%)`, **`close 10.27 → 9.72 ms (-5.32%)`**, **`open 21.49 → 20.86 ms (-2.93%)`**.
  - **6 GB Tier-1 (`--card-budget 5200`, `1280×720` Series S FSR Quality):** `40.34 FPS`, `P95 31.11 ms`, `P99 36.12 ms`, `vram 4,208 / 5,037 MiB`, `refused_total=0`, `0` errors.
  - **4 GB Low-VRAM (`--card-budget 3250`, `1280×720` Series S FSR Quality, `LARP_LOW_VRAM=1`):** `35.96 FPS`, `P95 36.10 ms`, `P99 41.59 ms`, `vram 3,103 / 3,090 MiB`, `refused_total=0`, `0` errors.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.21+`).

## 1.2.20

Clean-room command-list pool, multi-table descriptor-cache, and overlay SIMD optimization release — fixes a 100%-miss detached back-list pool leak in `list/thin.rs`, extends `own_table_cache` and zero-scratch standing-table binds to multi-table stages in `draw.rs`, and accelerates HUD canvas rendering with zero-copy pixel ownership and bit-exact AVX2 span blending. Verified across a balanced 6-run Downtown 60 s `A-B-B-A-A-B` sweep (**`+1.14 FPS / +3.23%`** mean, **`P50 -0.97 ms`**, **`P95 -1.07 ms`**, **`P99 -1.03 ms / -2.61%`**, **`closes -3.00%`**, 3/3 pairs won, 0 errors), while preserving **`100%` shader & pipeline-cache compatibility** on both NVIDIA (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero rebuild) and AMD RDNA 1 GPUs.

### Engine (`reMono.exe`)
- **Detached Back-List Pool Reuse Fix (`LARP_BACKS_REUSE`, default ON — `crates/larp-gpu/src/list/thin.rs`):**
  - Fixed `back_list()` checking `host.as_ref().is_some_and(|h| h.compute == compute)` on `BACKS[pool]`, which had a `0%` hit rate after `detach()` took `list.host` (`None`), clogging `BACKS` with 48 unused entries and forcing fresh `Box<List>` + `State::default()` + 12 KiB `RecordCache` allocations on every command list. Switching to `is_none_or(|h| h.compute == compute)` (keeping `BACKS_MOST = 48` so the warm `State` working set stays inside L3 cache) eliminated `RecordCache::default()` (`879M` profile blocks), `mi_malloc_aligned`, and `Mutex::lock_contended` from the Top 35 CPU hotspots and cut `thin::Recording::run_slice` samples by **`-75%`**.
- **Multi-Table `own_table_cache`, Zero-Scratch Multi-Table Fast Path & Fast Byte-View Collector (`LARP_MULTI_OWN_CACHE`, default ON — `crates/larp-gpu/src/draw.rs`):**
  - Extended `own_table_cache` (keyed by `(chunk, offset, table_plan_ptr, writes)`) and added `Source::CachedOwn` + automatic chunk-rollover retry so multi-table stages (2+ descriptor tables) reuse cached byte-view scratch placements instead of re-entering `State::stand()`, copying `built.words`, and re-resolving `view_entry()` on every draw.
  - Added `try_multi_table_fast()` zero-scratch stack fast path for `2..=4`-table stages sharing one scratch chunk (zero `TableScratch` checkout/clear).
  - Replaced `built.bytes.iter().filter_map(...)` (`4.01B` profile blocks) with specialized `collect_byte_views()` hoisting `every_slot` and `picks.is_empty()`, inlined `Built::begin_owe()`/`note_owed()` in the remaining `stand()` retake/dirty loops, and guarded `SlotTable::forget()` on `std::mem::take(&mut self.used)` so `State::clear()` skips untouched `Box<Built>` boxes.
- **Zero-Copy Overlay Canvas & Bit-Exact AVX2 Span Blending (`LARP_FAST_CANVAS`, default ON — `crates/larp-gpu/src/overlay/canvas.rs`, `overlay.rs`):**
  - Stored `Canvas::px` natively as `Vec<[u8; 4]>` so `Canvas::into_floating()` transfers pixels in `O(1)` with zero allocation or copy, and vectorized `blend_span()` with bit-exact AVX2 fixed-point premultiplied alpha blending (`_mm256_mulhi_epu16(..., 0x8081) >> 7`, unit-tested bit-exact across all channel/alpha combinations), eliminating `2.07B` profile block executions from the HUD redraw path.
- **Fresh 3-Pass Steady-State MSVC `x86-64-v3` Fat-LTO + PGO Build & Controlled Verification (`0` errors, `0` MinGW DLLs, 3 consecutive full-res visual frames verified):**
  - **Downtown 60 s · `2560×1440` Series X RT · DLSS Quality (K) (`v1.2.19 → v1.2.20`, 6-run balanced `A-B-B-A-A-B`):** `35.399 → 36.542 FPS (+1.143 FPS / +3.23%)`, **`P50 28.21 → 27.24 ms (-3.44%)`**, **`P95 35.03 → 33.96 ms (-3.05%)`**, **`P99 39.26 → 38.23 ms (-1.03 ms / -2.61%)`**, **`close 10.12 → 9.81 ms (-3.00%)`**, `draws/frame 5,680 → 5,825 (+2.55%)`.
  - **6 GB Tier-1 (`--card-budget 5200`, `1280×720` Series S FSR Quality):** `40.23 FPS`, `P95 31.23 ms`, `P99 36.59 ms`, `vram 4,423 / 5,037 MiB`, `refused_total=0`, `0` errors.
  - **4 GB Low-VRAM (`--card-budget 3250`, `1280×720` Series S FSR Quality, `LARP_LOW_VRAM=1`):** `37.09 FPS`, `P95 32.70 ms`, `P99 37.05 ms`, `vram 3,060 / 3,090 MiB`, `refused_total=0`, `0` errors.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.20+`).

## 1.2.19

Clean-room CPU, descriptor-pipeline, audio-codec, and input-polling optimization release — cuts Windows kernel overhead by **`-28.5%`** (`74.6 s → 53.4 s` per 60 s pass), improves deterministic Downtown 1440p Series X RT native FPS (`+0.47 FPS` mean, **`P99 -0.94 ms / -2.52%`**, `P95 -0.35 ms`, `P50 -0.26 ms`, `closes -1.31%`, `prep -1.22%`), and preserves **`100%` shader & pipeline-cache compatibility** on both NVIDIA (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero rebuild) and AMD RDNA 1 GPUs.

### Engine (`reMono.exe`)
- **Single-Pass Inline Descriptor Owed Accumulation (`crates/larp-gpu/src/draw.rs`):**
  - Added `LARP_INLINE_OWE` (default ON): accumulates `owed`, `lasts_mask`, and `owing` bitsets directly inside `State::stand()`'s entry write/carry pass instead of walking `built.entries` a second time in `Built::owe()`, eliminating ~3.3B profile block executions without adding any fields to `struct Built` (zero struct bloat).
- **Native AVX2 Descriptor Table Fill & Zero-Hop Dispatch (`apps/larp/src/title_opt.rs`, `apps/larp/src/hooks.rs`):**
  - Added `LARP_FAST_TABLE_FILL` (default ON): installs clean-room native AVX2 replacements for the title's graphics (`0x4d9efd0`) and async-compute (`0x4eec8e0`) descriptor-table fill routines directly behind `TABLE_FILLS` via `set_fast_table_fill()` — preserving `tablefill::filled(table, layout)` notifications with zero double-detour or trampoline overhead.
- **Hoisted Inline AVX2 Audio Mix Buffer Zeroer (`apps/larp/src/native_jobs.rs`):**
  - Added `LARP_AUDIO_ZERO_ASM` (default ON): replaces the CRT `memset` call inside the hoisted 1 KiB audio mix buffer zeroer (`+0x4d9f630`) with an inline AVX2 `vmovdqu` 128-byte-unrolled loop (`asm!`), verified zero `call memset` in disassembled output.
- **Submission & Lookup Micro-Optimizations (`crates/larp-gpu/src/host.rs`, `shadow.rs`, `descriptor/stage.rs`):**
  - Added `DIRTY_OPEN_USES` bit tracking in `HostList` so `take_open_uses()` skips acquiring the deferred mutex on lists without open buffer-object uses.
  - Replaced `std::collections::HashMap` with `FastMap` in `Batch::index` and added thread-local `SUBMIT_BATCH` reuse across submissions (eliminating per-submission heap allocations).
  - Returned `&'a Entry` directly from `shadow::holding_span()` to eliminate duplicate `BTreeMap` lookups on shadow-table misses while preserving the compact read-only `KEPT=16` TLS fast path, and marked `stage::heap()` `#[inline(always)]`.
- **XMA2 Audio Decoder Register-Resident Bitstream & AVX2 Band Scaling (`crates/larp-formats/src/xma.rs`):**
  - Marked `Bits::bit`, `Bits::signed`, `Bits::consumed`, and `Bits::overread` `#[inline(always)]` with branchless sign-bit extraction in `bit()`, hoisted `Decoder.tmp` out of `Decoder::subframe()` to eliminate per-subframe 2 KiB stack zeroing, and added AVX2/SSE2 `Kernels::scale_band()` (`LARP_XMA_SIMD=0` opts out; bit-exact unit tested).
- **Adaptive Gamepad Polling Cadence (`crates/larp-hle/src/modules/gameinput/sdl.rs`):**
  - Replaced 1 kHz unconditional `SDL_GetGamepads()` polling with adaptive `4 ms` (`250 Hz`, 2× faster than XInput's `8 ms` poll) when a gamepad is connected, `50 ms` idle when no gamepad is attached, and `250 ms` hotplug enumeration cadence (instant disconnect detection preserved; `LARP_SDL_POLL_MS=1` restores legacy 1 kHz polling). Cuts Windows kernel HID/timer overhead by **`-21.2 s` per 60 s (`-28.5%`)**.
- **Fresh 3-Pass Steady-State MSVC `x86-64-v3` Fat-LTO + PGO Build & Controlled A-B-B-A-A-B Verification (`0` errors, `0` MinGW DLLs, 3 consecutive full-res visual frames verified):**
  - **Downtown 60 s 1440p Series X RT · DLSS Quality (K) (`v1.2.18 → v1.2.19`, 6-run balanced `A-B-B-A-A-B`):** `36.883 → 37.351 FPS (+0.468 FPS / +1.27%)`, **`P50 26.95 → 26.70 ms`**, **`P95 33.36 → 33.01 ms`**, **`P99 37.45 → 36.51 ms (-0.94 ms / -2.52%)`**, `prep 7.13 → 7.04 ms`, `close 9.90 → 9.77 ms`, **`kernel CPU 74.6 → 53.4 s (-28.5%)`**.
  - **6 GB Tier-1 (`--card-budget 5200`, `1280×720` Series S FSR Quality):** `41.08 FPS`, `P95 29.81 ms`, `P99 33.46 ms`, `vram 4,437 / 5,037 MiB`, `refused_total=0`, `0` errors.
  - **4 GB Low-VRAM (`--card-budget 3250`, `1280×720` Series S FSR Quality, `LARP_LOW_VRAM=1`):** `38.54 FPS`, `P95 31.19 ms`, `P99 34.19 ms`, `vram 3,065 / 3,090 MiB`, `refused_total=0`, `0` errors.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.19+`).

## 1.2.18

AMD RDNA 1 sunlight & window-glass compiler fix, automatic 16 GB host RAM pressure relief, Ray Reconstruction input hygiene, Windows Sticky Keys session suppression, and atomic save-lock protection — eliminates **missing outdoor direct sunlight, flashing `16×16` bright screen-tile squares, and flickering dark window-glass blotches (`-98.9%` inter-frame flicker)** on physical AMD RDNA 1 GPUs (Radeon RX 5700) by fixing an `amdxc64` DXIL negated-branch miscompilation (`canonicalize_negated_branches`) while **preserving `100%` shader & pipeline-cache compatibility on NVIDIA** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`, zero cache rebuild on NVIDIA; automatic AMD-only cache refresh via `+canon-br`); adds automatic background host RAM & commit-charge relief (`LARP_RAM_RELIEF`) plus leaner `96 MiB` `inflate_cache` working-set budgets on 16 GB RAM PCs; orders Ray Reconstruction Toksvig roughness broadening before `EnvBRDFApprox2` with finite/non-negative sanitization; suppresses Windows 5×-Shift Sticky Keys popups cleanly during gameplay without touching the Registry (`LARP_ALLOW_STICKY_KEYS=1` opts out); and hardens atomic save commits (`LARP_SAVE_RETRY_MS`) and Launcher save management against transient antivirus/indexer locks and active-session races.

### Engine (`reMono.exe`)
- **AMD RDNA 1 Sunlight, `16×16` Squares & Window-Glass Flicker Fix (`larp-shader/src/emit/bitcode/opt.rs`, `emit/mod.rs`, `lib.rs`):**
  - Root-caused directly in disassembled RDNA 1 ISA emitted by `amdxc64`: AMD's DXIL equality-propagation pass mishandles `br i1 (xor i1 (icmp ne 0, %x), true), T, F`, inverting the branch polarity on the false edge (`%x != 0`) and substituting `v_mov_b32 v10, 0` for the live lane value — wiping out outdoor direct sunlight tile visibility (`9991e29feaa26e3e`) and corrupting window reflection masks (`a14c1da4be7b9837`).
  - Added `canonicalize_negated_branches()` on AMD hosts before DCE to rewrite `CondBr(xor(c, true), T, F)` and `CondBr(select(c, false, true), T, F)` to `CondBr(c, F, T)`, restoring the live `v_mov_b32` move and shaving 5 instructions from the shadow tile pass.
  - Appended `+canon-br` to AMD's effective `kills_go_on_key()` so stale AMD shader caches automatically refresh on first launch after upgrade, while gating the pass behind `// BEGIN AMD FIX` .. `// END AMD FIX` in `native_source()` so NVIDIA GPUs keep the **exact same `translator-id` (`c24bbe5c9a028f2d6c7ce4f5c31475ce`)** with zero shader retranslation.
  - **Hardware-Verified on Physical AMD Radeon RX 5700 (`1280×800` Series S FSR Quality, `0` errors):**
    - **Outdoor Pickup Scene:** full golden noon sunlight & shadows restored (`lower_mean 58.0 → 86.1`, `lower_p95 133.0 → 192.0`, `full 72.0 → 85.2`), zero `16×16` bright flashing squares (`inter-frame diff mean = 1.59`, `p99 = 7.0`).
    - **Back Porch & Window Glass:** sunlit porch deck/foliage restored and flickering dark window-glass blotches eliminated — window crop inter-frame diff dropped **`-98.9%`** (`mean 119.78 → 1.31–1.38`, `p99 214.0 → 4.0`, `max 245 → 13`).
    - **Interior Kitchen:** clean sunlit floor & terrarium glass (`inter-frame diff mean = 1.52`, `p99 = 7.0`, `31.3 FPS` native).
- **Automatic Host RAM & Commit-Charge Pressure Relief (`apps/larp/src/main.rs`, `cardmem.rs`, `cardmem/trim.rs`, `dstorage.rs`, `inflate_cache.rs`):**
  - Added `LARP_RAM_RELIEF` (default ON), polled every 5 s (`30 s` cooldown) on the low-priority `remono-vram-trim` worker: when available physical RAM falls below `1.5 GiB`, virtual commit reaches `>= 94%`, or (`< 4 GiB` available RAM and `>= 88%` commit), automatically releases disposable decoded zlib cache blocks (`dstorage::release_decoded_cache()`) and purges unused `mimalloc` segments (`mi_collect(true)`) back to Windows — mitigating 16 GB RAM pagefile stalls without disturbing high-RAM PCs.
  - Tuned `inflate_cache` decoded working-set budget on `15–20 GiB` RAM systems from `192 MiB → 96 MiB` (`512 MiB` on `21–47 GiB`, `768 MiB` on `48+ GiB`).
- **Ray Reconstruction Input Hygiene & Toksvig Ordering (`rr/convert.rs`):**
  - Applied Toksvig normal-variance roughness broadening *before* `EnvBRDFApprox2()` so specular BRDF evaluation uses the broadened roughness consistently, and sanitized `albedo`, `specular`, and `EnvBRDFApprox2` outputs against NaN/Inf/negative values (`all(isfinite(...)) ? max(..., 0.0) : 0.0`).
- **Windows Sticky Keys Session Guard (`apps/larp/src/sticky_keys.rs`, `apps/larp/src/run.rs`):**
  - Added a session-only RAII `StickyKeysGuard` that suppresses the Windows 5×-Shift Sticky Keys popup while the game runs without modifying the Registry and restores exact original flags on exit. Respects accessibility users who already have Sticky Keys enabled (`SKF_STICKYKEYSON`); opt-out via `LARP_ALLOW_STICKY_KEYS=1`.
- **Atomic Save Transient Lock Retry (`crates/larp-hle/src/modules/xgamesave.rs`):**
  - Added exponential-backoff retry (`LARP_SAVE_RETRY_MS`, default `1000 ms`, max `5000 ms`) around staging cleanup, file writes, hard-link/copy fallback, and atomic directory rename on transient Windows `ERROR_ACCESS_DENIED (5)`, `ERROR_SHARING_VIOLATION (32)`, and `ERROR_LOCK_VIOLATION (33)` errors caused by antivirus scanners or cloud sync indexers.
- **Streamline Frame Generation & Diagnostics Polish (`dlssfg.rs`, `descriptor/stage.rs`, `host.rs`):**
  - Logs active Streamline motion-vector scaling once at startup (`raw_scale`, `vectors_size`, `mvec_scale`) with diagnostic switch `LARP_FG_MVEC_NORMALIZE` (default `1`), fixes `diagnostics` feature compilation in `descriptor/stage.rs`, and completes clean-room comment cleanup in `host.rs`.

### Launcher (`reMono-Launcher.exe`)
- **Active-Session Save Protection & Transient Directory Skipping (`launcher/src-tauri/src/main.rs`, `saves.rs`):**
  - Blocks active save backup, restore, quick-checkpoint, import, and active-folder ZIP export while `reMono.exe` is running (exported archive of an already-saved slot remains allowed), preventing file-handle collisions during gameplay autosaves.
  - Skips transient `*.new` and `*.gone` atomic-commit directories across save statistics, copying, fingerprinting, and ZIP export so the Launcher never holds a handle on directories `xgamesave` is renaming.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.18+`).

## 1.2.17

Major cross-tier CPU, VRAM, visual-quality, F9 hardware-sensor, and `PC Setup` diagnostics release — delivers **1536-byte sub-allocated `4 MiB` copy slabs** (`LARP_DIRECT_SLAB`, both CPU-mapped ReBAR and GPU-zeroed non-ReBAR `DEFAULT` pools) + **proactive age-tiered background VRAM trimming** (`LARP_VRAM_TRIM`), cutting `Title Memory Copies` by **`-144` to `-156 MiB`** and total VRAM by up to **`-569 MiB`** (`8,741 → 8,172 MiB` on `PS5 Pro + RR`); upgrades indoor GI specular disocclusion stability (`34fb51b8a0312e82.compute.dxil`), adds **plane-aware Toksvig normal-variance roughness broadening** (`LARP_RR_TOKSVIG`) for cleaner Ray Reconstruction specular surfaces, and fixes **black bathroom mirror reflections** (`mirror_cbv=true`) and **underwater glass rendering** (`LARP_WATER_GLASS`); adds native **AVX2+FMA / AVX-512 software occlusion rasterization** (`LARP_OCCLUSION_RECOMP`), **44 `CAS → LOCK ADD/XADD` patches** (`LARP_CAS_TO_LOCK_ADD`), **lock-free per-thread PSO L1 cache** (`LARP_PSO_CACHE`), **64-way sharded global table locks** (`LARP_LOCK_SHARD`), **1-cycle `shr eax, 2`** (`LARP_DIV4_PATCH`), **`< 0.5 ULP` Padé `[7/6]` `tanf`** (`LARP_FAST_TANF`), **AVX2 `128B` sparse scan** (`LARP_FAST_SCAN_4DA9EC0`), uncapped script-rate clamping (`LARP_SCRIPT_RATE`), **low-RAM (`<= 20 GiB`) `10 ms` `mimalloc` purge tuning**, native **256-reset paced command-allocator retirement**, and tiered `dlssfg` copy-slot caps with idle reclaim; adds zero-driver **MSI Afterburner (`MAHMSharedMemory`) + Core Temp** fallback for live **CPU Temp** in the F9 Advanced HUD; and expands Launcher **`PC Setup`** with 1-click SID-safe **Large Pages**, SMBIOS **Dual-Channel / XMP RAM**, **NVMe/SSD/HDD/USB Storage**, 1-click **Power Plan**, **VBS/HVCI** checks, and automatic `shader-replace/` stray-file cleanup. **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.16`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`).

### Engine (`reMono.exe`)
- **1536-Byte Sub-Allocated `4 MiB` Copy Slabs & Proactive Age-Tiered VRAM Trimmer (`directslab.rs`, `cardmem/trim.rs`, `shadow.rs`, `host.rs`, `mips.rs`, `descriptor/`):**
  - Packed small (`<= 48 KiB`) `Shadow::uploaded_copy` buffers at `1536`-byte alignment into `4 MiB` `GPU_UPLOAD` slabs (CPU-mapped zero-fill + `_mm_sfence()`) on ReBAR GPUs and `4 MiB` `DEFAULT` slabs (GPU copy-queue zero-fill via `ownedslab::queue_zero_at`) on non-ReBAR 4–8 GB GPUs (`LARP_DIRECT_SLAB`, default ON), eliminating 64 KiB D3D12 placed-resource alignment waste while retaining per-slice `Arc<DirectLease>` lifetimes across `HostHeap`, `Staged`, and `HeldResource`.
  - Added the low-priority `remono-vram-trim` background worker (`LARP_VRAM_TRIM`, default ON) with 5 pressure tiers (`Calm <70%` = zero work; `Steady >=70%/60s`, `Warm >=80%/20s`, `Critical >=88%/5s`, `Over >=100%/2s`), 4% hysteresis, and thrash backoff to proactively trim stale kept-mips, idle upload windows, and unused copy slabs before VRAM spikes hit the DXGI ceiling.
  - Enabled native Windows paced command-allocator retirement (`RETIRE_AFTER_NATIVE = 256`, max 1/frame; `LARP_ALLOCATOR_RESETS=0` disables), tiered `dlssfg` copy-slot caps (`6` on 4 GB FG, `8` on `<= 8 GB`, `12` on `> 9.5 GB`) with 60 s calm idle reclaim down to `4`, and aggressive `10 ms` `MI_OPTION_PURGE_DELAY` on `<= 20 GiB` RAM PCs without Large Pages (`main.rs`).
- **Visual Quality Fixes (`subrender.rs`, `water_glass.rs`, `shaders/replace/34fb51b8a0312e82.compute.hlsl`, `rr/convert.rs`, `dlss.rs`):**
  - **Bathroom Mirror Reflections Fixed (`subrender.rs`):** Captured `MirrorWeights` constants in lighting split Part A/A2 (`0x025E_852E`) and rebound mirror CBV/UAV descriptors across split Parts B & C (`mirror_cbv=true`), restoring real interior mirror reflections instead of pitch-black glass.
  - **Indoor Specular Disocclusion GI Shader Upgrade (`34fb51b8a0312e82.compute.hlsl` / `.dxil`):** Fixed `doClear` specular-flag packing and integer G-buffer SRV typing (`Texture2D<uint4>`), added 16-tap stationary-occluder disocclusion history borrowing (`look_nearby()`), 8-tap young-history same-surface smoothing, half-res `writerMeta` validation, and `mad()` 6-5-5 blending — visibly eliminating blotchy sunlit wood-floor artifacts even with Ray Reconstruction OFF.
  - **Plane-Aware Toksvig Roughness Filter (`rr/convert.rs`, `rr.rs`, `dlss.rs`):** Extended Ray Reconstruction input conversion with a 3×3 plane-aware Toksvig normal-variance roughness broadening pass (`LARP_RR_TOKSVIG`, default `1.0`) fed with typeless-safe depth SRVs to stabilize specular micro-shimmer on glossy surfaces.
  - **Underwater Glass Pass Fix (`water_glass.rs`):** Preserved the glass scene pass when rendering underwater (`LARP_WATER_GLASS=1`).
- **Clean-Room CPU, SIMD Occlusion & Title Micro-Optimizations (`occlusion_recomp.rs`, `title_opt.rs`, `script_rate.rs`, `hooks.rs`):**
  - **Native SIMD Software Occlusion Rasterizer (`occlusion_recomp.rs`):** Recompiled all 4 `CPreScanGraph` software occlusion rasterization routines in native Rust AVX2+FMA / AVX-512 (`LARP_OCCLUSION_RECOMP`, default ON; verified `4/4` active, zero under-culling).
  - **Title Hot-Path Patches (`title_opt.rs`, `hooks.rs`, `script_rate.rs`):** Replaced 44 `[gfxContext+0x12198]` CAS retry loops with direct `LOCK ADD/XADD` (`LARP_CAS_TO_LOCK_ADD`), added a lock-free 128-set × 2-way per-thread PSO L1 lookup cache (`LARP_PSO_CACHE`), sharded global table bind locks 64 ways (`LARP_LOCK_SHARD`), replaced integer divide-by-4 with 1-cycle `shr eax, 2` (`LARP_DIV4_PATCH`), installed `< 0.5 ULP` Padé `[7/6]` `tanf` (`LARP_FAST_TANF`), added AVX2 `128B` `vptest` sparse qword scanning (`LARP_FAST_SCAN_4DA9EC0`), and clamped uncapped script tick rates cleanly (`LARP_SCRIPT_RATE`).
- **Live F9 Overlay CPU Temp Chain & Cleaner Logs (`overlay/sensors.rs`, `shader_replace.rs`, `rr.rs`):**
  - Extended zero-driver Shared Memory CPU Temp detection to **`HWiNFO64 → MSI Afterburner (MAHMSharedMemory) → Core Temp (CoreTempMappingObject)`** — verified live displaying real `CPU Temp` directly in the F9 Advanced HUD from MSI Afterburner without HWiNFO64 or any Ring-0 driver.
  - Silently ignores stray source/companion files (`.hlsl/.hlsli/.md/.txt/.bak/.pdb/.orig/.tmp`) inside `shader-replace/` and rate-limits transient cutscene Ray Reconstruction G-buffer fallback warnings.
- **Verified Live Multi-Tier Benchmarks (`v1.2.16 → v1.2.17`, `0` errors, `0` `.hlsl` warnings, all 94 replacement shaders active):**
  - **RTX 5070 Ti `2560×1440` Series X RT · DLSS Quality (M) · RR OFF (locked kitchen pose):** `36.43 → 36.63 FPS` steady, **`Copies 1,248 → 1,096 MiB (-152 MiB)`**, **`card_mb 8,489 → 8,327 MiB (-162 MiB)`**, `max 41.75 → 39.15 ms`, **`H50 = 0`**, visibly clean sunlit wood floor without RR, live `CPU Temp 60 °C` in F9 HUD.
  - **RTX 5070 Ti `2560×1440` PS5 Pro RT · DLSS Balanced (M) · RR ON (Toksvig `1.0`):** **`Copies 1,303 → 1,147 MiB (-156 MiB)`**, **`card_mb 8,741 → 8,172 MiB (-569 MiB)`**, **`1% Low 14.85 → 20.03 FPS (+34.9%)`**, `max 241.23 → 133.15 ms`; with **DLSS FG 2×**: **`39.05 FPS` native (`~78.1 FPS` displayed)**, **`1% Low 27.13 FPS`**, **`H50 = 0`**, **`max = 42.10 ms`**.
  - **6 GB Pascal Tier-1 (`--card-budget 5200`, 6C/12T, `1280×720` Series S FSR Quality · `50/40/40%` · `mesh_emu` `192 MiB`):** **`42.93 FPS` (`+3.2–4.0 FPS / +9%` vs `v1.2.16`)**, **`avg_wave = 82.00–83.08` (all-time record)**, **`gpu_indirect_overflows = 0`**, **`Copies = 508 MiB`**, **`card_mb = 4,685 / 5,200 MiB` (`+491 MiB` free, `over_budget = 0`)**, **`H50 = 0`**, `max = 48.58 ms`.
  - **4 GB Turing (`--card-budget 3250`, 6C/12T, `1280×720` Series S FSR Quality + REAL FSR 3.1.6 FG `2x` + Reflex):** **`38.24 FPS` native (`~76.5 FPS` displayed, `+3.2 FPS / +9.2%` vs `v1.2.16`)**, **`card_mb = 2,763 MiB`** (peak `2,790 / 3,250 MiB`, **`+460 MiB` free**, `over_target = 0`, `over_budget = 0`).

### Launcher (`reMono-Launcher.exe`)
- **Expanded `PC Setup` Diagnostics & 1-Click Fixes (`pcsetup.rs`, `main.rs`, `process.rs`, `updater.rs`, `spotlight.ts`):**
  - Added **Large Pages (`SeLockMemoryPrivilege`)** check + SID-safe 1-click UAC grant (resolves the current user's SID before elevating `secedit`).
  - Added pure zero-admin **SMBIOS Type 17 RAM Check** (detects Single-Channel vs Dual-Channel and JEDEC-base vs XMP/DOCP/EXPO speeds, supporting SMBIOS 2.7+ 32 GB+ DIMMs).
  - Added zero-admin **Storage Bus Check** (`IOCTL_STORAGE_QUERY_PROPERTY`) inspecting both game & cache drives for NVMe SSD vs SATA SSD vs HDD / USB bottleneck warnings.
  - Added **Windows Power Plan** check with non-admin 1-click switch to Balanced, plus informational **VBS / HVCI** notice and refined overlay detection (MSI Afterburner without RTSS shows an informational note highlighting live F9 CPU Temp support).
  - Fixed `audit_shader_replace` false positive in dev trees and added automatic `clean_stray_shader_sources()` hygiene on startup, pre-launch, and post-update to remove leftover `.hlsl/.hlsli/.md/.txt/.bak/.pdb/.orig/.tmp` files from runtime `shader-replace/`.
  - Added Spotlight Quick Search (`Ctrl+F` / `Ctrl+K`) entries for Large Pages, RAM XMP/Dual-Channel, NVMe/SSD Storage, Power Plan, and F9 Hardware Sensors.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.17+`).

## 1.2.16

Entry 6 GB (`mesh_emu`) & 4 GB (`FSR FG 2x` + input latency) hotfix — upgrades 6 GB GPU-packed mesh emulation to **`192 MiB` (`3 × 64 MiB` slabs)** with gradual `30 s` `PACK_OVERFLOW_MULT` step-down decay (`4 → 2 → 1`) and `64 KiB` / `1/64`-slab wave packing (hitting a record **`avg_wave = 79.47`**, **`0` GPU overflows**, and **`39.75 FPS`** / `H50 = 0`), reclaims **`+192 MiB`** of fast local L1 VRAM in 4 GB Frame Generation mode (`Copies 384 / Geometry 192 / Streamed 224 MiB`, keeping `+431–473 MiB` free headroom on `--card-budget 3250` / `+340+ MiB` on physical 4 GB cards), enables native zero-VRAM **`NVIDIA Reflex = On`** by default on NVIDIA GPUs in `Auto-Hardware` to eliminate queued-frame mouse latency, calibrates 6 GB Entry `Auto-Hardware` to **`50% / 40% / 40%`** density (keeping crisp `720p FSR Quality`), adds an **`Auto-active (4 GB)`** pill to the Launcher's Low-VRAM FG row, and refines the F9 `RAM FULL (Pagefile)` tip. **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.15`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`).

### Engine (`reMono.exe`)
- **6 GB Mesh-Shader Emulation `3 × 64 MiB` Ring & Gradual Overflow Decay (`mesh_emu.rs`):**
  - Raised 6 GB default ring budget (`SIX_GB_RING_MB`) from `168 MiB` (`3 × 56 MiB`) to **`192 MiB` (`3 × 64 MiB`)** (preserving automatic halving fallback if refused), raised common indirect draw packing floor (`48 → 64 KiB`, cap `1/96 → 1/64` slab), and replaced the abrupt 10 s `4 → 1` `PACK_OVERFLOW_MULT` reset with gradual **`4 → 2 → 1` step-down after 30 s** of zero overflows to prevent open-world overflow sawtooth storms.
  - **Verified (`ResourceHeapTier 1`, `--card-budget 5200`, 6C/12T, `1280×720` Series S FSR Quality · `50/40/40%` · `reflex=on`, `0` errors):** **`ring_mb = 192, slabs = 3`**, **`avg_wave = 79.42–79.47`** (all-time high), **`gpu_overflows = 0`**, `flushes=vp = 0`, **`card_mb = 4,711–4,776 / 5,200 MiB`** (`+424–489 MiB` free, `over_budget = 0`, `AliasPool = 578 MiB`), **`38.92–39.75 FPS`** (`1% Low = 24.63–26.10 FPS`, **`H50 = 0`**, `max = 39.57–41.85 ms`).
- **4 GB Frame Generation Local-VRAM Recovery (`cardmem.rs`):**
  - Reclaimed `+192 MiB` of unused 4 GB FG-on VRAM headroom (real 4 GB hardware previously sat `+514–584 MiB` under budget) by tuning 4 GB FG-on L1 caps to **`Copies <= 384 MiB`** (up from `256 MiB`), **`Geometry <= 192 MiB`** (up from `160 MiB`), and **`Streamed <= 224 MiB`** (up from `192 MiB`), reducing L0 PCIe spill and recovering native FPS while staying strictly under budget.
  - **Verified with REAL active FSR 3.1.6 FG `2x` + `reflex=on` (`--card-budget 3250`, WITHOUT manual `LARP_LOW_VRAM_FG`):** **`card_mb = 2,772–2,795 MiB`** (peak `2,802–2,819 / 3,250 MiB`, **`+431–473 MiB` free headroom**, **`over_target = 0`**, **`over_budget = 0`**, `level = 0`, `Copies = 387 MiB`, `Geometry = 192 MiB`, `Streamed = 250 MiB`, `FrameGen = 22 MiB`), **`34.95–35.02 FPS` native (`~70 FPS` displayed, `H50 = 0`, `0` errors)**.
- **Refined F9 `RAM FULL (Pagefile)` Hint (`overlay/limiter.rs`):**
  - Updated the localized tip (`"RAM full (paging). Close apps or Preload=Off."` / `"RAM cheia (pagefile). Feche apps/Preload=Off."`) so 16 GB PCs running cleanly with no background apps get actionable guidance (`Preload = Off`) instead of blaming browsers.

### Launcher (`reMono-Launcher.exe`)
- **Entry 6 GB `Auto-Hardware` Density & Universal NVIDIA Reflex (`launcher/src/views.ts`, `launcher/src/main.ts`):**
  - Updated 6 GB Entry `Auto-Hardware` and `More FPS · Series S` presets from `80% / 65% / 65%` to **`50% / 40% / 40%`** (`draw_scale = 50%`, `traffic_density = 40%`, `crowd_density = 40%`) while preserving crisp **`720p + FSR Quality`** on both 4 GB native Mesh-Shader and 6 GB Entry GPUs.
  - Enabled native zero-VRAM **`NVIDIA Reflex = On`** by default for NVIDIA GPUs across Entry & Mid presets to eliminate queued-frame mouse input lag on GTX 10/16 & RTX cards even when Frame Generation is OFF.
- **Automatic 4 GB Low-VRAM FG UI Indicator (`launcher/src/views.ts`):**
  - Added a green **`Auto-active (4 GB)`** / **`Ativo auto (4 GB)`** badge on the **Low-VRAM Frame Generation Mode (4 GB)** setting whenever a `<= 4 GB` GPU has Frame Generation enabled, and updated the live VRAM estimator to reflect automatic engine activation.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.16+`) with the updated 6 GB `50/40/40%` preset, `3 × 64 MiB` (`192 MiB`) 6 GB ring, `384/192/224 MiB` 4 GB FG-on L1 caps, and default NVIDIA Reflex latency guidance.

## 1.2.15

F9 Overlay hardware telemetry & red `Limiter` bottleneck alert hotfix — adds zero-overhead (`~950 ms` off-present background polling, `0.00%` FPS cost, zero Ring-0 driver / zero admin) **CPU Clock**, optional **CPU Temp** (via HWiNFO64 Shared Memory `Global\HWiNFO_SENS_SM2` with AMD/Intel GPU sensor fallback), **GPU Temp / Clock / Power / PCIe Link**, and **Power Plan / Battery** markers to the F9 Advanced overlay, plus priority-ordered **red (`PerfTone::Alert`) `Limiter` diagnostics** (`GPU THROTTLE`, `CPU THROTTLE` via thermal or sustained clock-drop under load, `BATTERY MODE` / `POWER SAVER`, `PCIe xN (max x16)`, `RAM FULL (Pagefile)`, `VRAM SPILL (PCIe)`, `GPU POWER`, and `BG CPU`). **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.14`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`).

### Engine (`reMono.exe`)
- **F9 Advanced Hardware Sensors (`overlay/sensors.rs`, `overlay/perf.rs`, `overlay/perf_ui.rs`):**
  - Added `PerfTone::Alert` (`#F87171` red) for critical hardware throttling and system bottlenecks across all F9 overlay modes (`Compact`, `Summary`, `Detailed`, `Advanced`).
  - Added native zero-admin **CPU Effective Clock** (`CallNtPowerInformation(11)` base clock + locale-independent `PdhAddEnglishCounterW("\Processor Information(_Total)\% Processor Performance")`), **Battery / Power Saver** detection (`GetSystemPowerStatus` + `PowerGetActiveScheme`), and **PCIe Link** live width/generation telemetry via NVML (`nvmlDeviceGetCurrPcieLinkGeneration/Width` + `nvmlDeviceGetCurrentClocksEventReasons`, ignoring idle PCIe Gen1/2 power-saving downclocks when GPU busy `< 50%`).
  - Added safe bounds-checked read-only **HWiNFO64 Shared Memory (`Global\HWiNFO_SENS_SM2`)** integration: automatically displays real **CPU Temp** (and AMD/Intel GPU Temp/Clock/Power fallback when NVML is absent) whenever HWiNFO64 Shared Memory Support is active, without installing any kernel driver or showing fake static ACPI temperatures.
  - All sensor queries execute strictly off the present thread (`off_present()` background worker, ~950 ms cache) — verified live on RTX 5070 Ti (`2560×1440` Series X Hardware RT DLSS Q K) at **`39.33 FPS` avg (`39.8 FPS` steady, `p50 = 25.26 ms`, `0` errors, zero FPS regression)**.
- **Smart Red `Limiter` Diagnostics (`overlay/limiter.rs`):**
  - Automatically surfaces localized (`EN` / `PT-BR`) critical red alerts in priority order: `GPU THROTTLE` (NVML thermal brake or `>= 87 °C` under load), `CPU THROTTLE` (`>= 92 °C` or sustained effective clock drop below base under `>= 35%` CPU load — detects silent 100 °C CPU overheating even without external monitoring tools), `RAM FULL (Pagefile)` (`< 1.2 GiB` available RAM or `>= 92%` commit), `VRAM SPILL (PCIe)` (calibrated to ignore healthy 4 GB / 6 GB cards running smoothly below budget with intentional L0 staging), `BATTERY MODE` / `POWER SAVER`, `PCIe xN (max x16)` degraded slot/lane link, `GPU POWER` limit, and `BG CPU` (`>= 20%` non-game background CPU load).
  - Verified with 30/30 passing `overlay::*` unit tests (`sensors`, `limiter`, `perf_ui`, `perf`) and 100% workspace unit-test pass rate.

### Documentation
- Synced `docs/LAUNCHER-GUIDE.md` (`v1.2.15+`) with the new F9 Advanced hardware telemetry rows, red `Limiter` alert meanings, and HWiNFO64 Shared Memory note.

## 1.2.14

4 GB VRAM headroom & automatic Frame Generation reservation hotfix — calibrates 4 GB FG-off local VRAM caps (`Geometry <= 224 MiB`, `Streamed <= 416 MiB` / `90%` budget while keeping hot `Copies` ~`630 MiB` in fast L1) so physical 4 GB GPUs stay strictly below dynamic ~3.25 GiB DXGI budgets (`at_budget_samples = 0`, `min_headroom = +132 MiB` on high-overhead drivers / `~+300+ MiB` on physical 4 GB cards), and **automatically activates prospective 4 GB Frame Generation VRAM reservation whenever `frame_generation != off` is requested** (`Copies <= 256 MiB`, `Geometry <= 160 MiB`, `Streamed <= 192 MiB`, `copy_slots = 6`, blocking `GPU_UPLOAD` `Copies` bypasses), delivering **`2,591 / 3,250 MiB` (`+658 MiB` free headroom, `level = 0`) with live FSR 3.1.6 Frame Generation 2× active**. Zero changes to 6+ GB GPU paths; **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.13`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`).

### Engine (`reMono.exe`)
- **4 GB FG-Off Zero-Overflow Calibration (`cardmem.rs`):**
  - Tightened 4 GB FG-off local VRAM caps to **`Geometry <= 224 MiB`** (down from `320 MiB`) and **`Streamed <= 416 MiB` / `90%` of DXGI budget** (down from `594 MiB` / `95%`), while keeping hot `Copies` (`~630 MiB`) in fast local L1 VRAM to preserve maximum GPU throughput.
  - **Verified (`--card-budget 3250`, 6C/12T, `1280×720` Series S FSR Quality · `50/40/40%` · `texture_detail = -1`, FG OFF):** **`card_mb = 3,117 / 3,250 MiB`** (**`at_budget_samples = 0`**, **`min_headroom_mb = +132 MiB`**, `Geometry = 224 MiB`, `Streamed = 378 MiB`, `Copies = 630 MiB`, `no_room = 0`, `34.20 FPS`, `0` errors).
- **Automatic Prospective 4 GB Frame Generation Headroom (`dlssfg.rs`, `cardmem.rs`, `shadow.rs`):**
  - Added `dlssfg::requested()` (`ASKED != 0`) and wired it into `cardmem::fg_pressure_for` / `fg_pressure_active` and `dlssfg::copy_slots_limit()` so any 4 GB GPU (`< 5 GiB`) with `frame_generation != off` in settings automatically reserves full FG VRAM headroom (`Copies <= 256 MiB`, `Geometry <= 160 MiB`, `Streamed <= 192 MiB`, `6` FG copy slots, 4K UI downsample) **before world load**, even if the user didn't separately toggle `LARP_LOW_VRAM_FG=1`.
  - Guarded `window_mapped_for` and `uploaded_copy` `GPU_UPLOAD` direct paths in `shadow.rs` so `Copies` strictly obeys `should_spill_copies_l0` on 4 GB cards.
  - **Verified with REAL active FSR 3.1.6 Frame Generation `2x` (`--card-budget 3250`, `frame_generation = 2x`, `frame_generator = fsr`, WITHOUT `LARP_LOW_VRAM_FG=1`):** **`FSR 3.1.6 FG 2x active` (`generated_each = 1`, `card_memory_mb = 69`)**, **`card_mb = 2,591–2,600 / 3,250 MiB`** (**`+658 MiB` minimum free headroom**, **`over_target_samples = 0`**, **`at_budget_samples = 0`**, **`level = 0`**, **`no_room = 0`**, `Copies = 257 MiB`, `Streamed = 210 MiB`, `Geometry = 160 MiB`, `FrameGen = 22 MiB`, `34.42 FPS` native / `~68.8 FPS` displayed, `0` errors).

## 1.2.13

Surgical 4 GB VRAM hotfix restoring target-gated `L0` overflow protection on physical 4 GB GPUs when Frame Generation is OFF while keeping hot `Copies`, `Textures`, `Streamed`, and up to `320 MiB` of active `Geometry` in fast local VRAM (`L1`), eliminating the `4.16–4.40 GiB` physical 4 GB overflow observed in `v1.2.12`, deepening `LARP_LOW_VRAM_FG=1` headroom to **`2,788 / 3,250 MiB` (`+461 MiB` free, `level = 0`)**, and calibrating the Launcher's 4 GB native Mesh-Shader auto-preset to **`720p FSR Quality · Textures -1 · 50/40/40%`**. Zero changes to 6+ GB GPU paths; **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.12`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce`).

### Engine (`reMono.exe`)
- **4 GB Hybrid L1/L0 VRAM Ceiling Fix (`cardmem.rs`):**
  - Re-enabled target-gated (`used >= target()`) `L0` overflow spilling for `Streamed`, `Copies`, and read-only `Texture` objects on 4 GB-class discrete GPUs (`< 5 GiB`) when Frame Generation is OFF, and added per-pool active local-VRAM caps on `Geometry` (`320 MiB` with FG OFF, `192 MiB` with FG ON) so hot buffers/meshes stay in fast local VRAM without letting `Geometry` (`840 MiB`) and `Streamed` (`958 MiB`) overflow a physical 4 GB GPU's ~3.3 GiB DXGI budget.
  - **Verified (`--card-budget 3250`, 6C/12T, Series S Non-RT, `0` errors):**
    - **`1280×720` FSR Quality (`50/40/40%`, `texture_detail = -1`, FG OFF):** `Geometry` **`840 → 320 MiB (-520 MiB)`**, `Streamed` **`958 → 468 MiB (-490 MiB)`**, `Copies = 618 MiB` in fast L1 (`-1.01 GiB` lower active VRAM pools vs `v1.2.12`), **`36.49 FPS`**, `0` errors.
    - **`1920×1080` TAAU (`50/40/40%`, `texture_detail = -1`, FG OFF):** `Geometry = 312 MiB`, `Streamed = 446 MiB`, `Copies = 543 MiB` in fast L1, **`graphics queue = 26.60 ms`** (`> 2×` faster than `v1.2.11`'s `54.72 ms`), **`32.45 FPS`**, `0` errors.
    - **`1280×720` FSR Quality + `LARP_LOW_VRAM_FG=1`:** **`2,788 / 3,250 MiB`** (**`+461 MiB` free headroom**, `over_target_samples = 0`, `at_budget_samples = 0`, `level = 0`, `no_room = 0`), **`35.16 FPS`**, `0` errors.

### Launcher (`reMono-Launcher.exe`)
- **4 GB Native Mesh-Shader Auto-Hardware Density Calibration (`launcher/src/views.ts`, `launcher/src/main.ts`):**
  - Calibrated 4 GB native Mesh-Shader auto-preset (`Auto-Hardware` and `Mais FPS · Series S`) to **`720p · FSR Quality (848×480) · Textures -1 · 50% / 40% / 40%`** (`draw_scale = 50%`, `traffic_density = 40%`, `crowd_density = 40%`), preserving crisp 720p Quality image clarity while cutting dense-city draw-call spikes by ~25% on 4 GB Turing GPUs.

## 1.2.12

Multi-tier GPU, VRAM, and CPU optimization release — eliminates the inverted-LRU `L0` PCIe stall on **4 GB GPUs** (**`-77.8%` / `4.5×` faster GPU time** with Frame Generation off while preserving strict `< 3.25 GB` VRAM headroom when Frame Generation is active), upgrades **6 GB non-Mesh-Shader GPUs** to `3 × 56 MiB` (`168 MiB`) ping-pong arenas with 256-draw GPU-packed waves, run grouping, and deferred viewport/scissor batching (**`0` indirect overflows**, **`-40.8%` helper dispatches**, **`< 10 ms`** graphics queue), enables lock-free descriptor buffer/stride mirroring (`LARP_OPT_VIEW_MIRROR`) by default (**`+0.99 FPS` / `-1.91 ms` P99** in deterministic 60 s downtown flyovers and **`+2.46 FPS`** indoors on 8C/16T + RTX 5070 Ti), and fixes the Launcher's `PS5 Pro` Ray Tracing preset highlight and 4 GB native Mesh-Shader auto-preset. **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.11`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader retranslation or PSO rebuild required).

### Engine (`reMono.exe`)
- **4 GB VRAM Architecture Overhaul — Zero Inverted-LRU PCIe Stalls (`cardmem.rs`, `heaps.rs`, `host.rs`, `mips.rs`):**
  - Eliminated premature explicit `D3D12_MEMORY_POOL_L0` pinning on 4 GB-class GPUs when Frame Generation is OFF (`Geometry`, `Copies`, `Textures`, and `Streamed` stay in `D3D12_HEAP_TYPE_DEFAULT` with compact 16 MiB texture blocks, 8 MiB geometry heaps, and adaptive streaming pressure so Windows WDDM keeps hot close-up assets in fast local VRAM instead of hard-pinning newly loaded streets over PCIe).
  - Preserved strict `L0` headroom protection automatically whenever Frame Generation (`fg_active` / `LARP_LOW_VRAM_FG=1`) is enabled (`3,214 / 3,250 MiB`, `0` errors), and added a 120-frame compaction backoff in `mips.rs` when `moved == 0 && refused > 0` to eliminate per-frame `no_room` lock/scan churn on tight-VRAM GPUs.
  - Fixed `pipeline/host.rs` `walks_listed` to skip `!translated.replaced` miss-stub shaders when RT is disabled, removing false-positive warning/bind overhead on non-RT GPUs.
  - **Verified (`--card-budget 3250`, 6C/12T, Series S Non-RT):**
    - **`1920×1080` TAAU (`draw_scale = 50%`, `texture_detail = -1`, FG OFF):** graphics queue **`54.72 → 12.15 ms (-77.8% / 4.50× faster GPU)`**, **`17.65 → 37.44 FPS (+112.1%)`**, `1% Low = 23.67 FPS`, **`H50 = 0`**, `max = 43.44 ms`.
    - **`1280×720` FSR Quality (`draw_scale = 70%`, `texture_detail = -1`, FG OFF):** graphics queue **`11.49 ms`**, **`35.79 FPS`**, `1% Low = 23.58 FPS`, **`H50 = 0`**, `max = 44.94 ms`.
    - **`1280×720` FSR Quality + `LARP_LOW_VRAM_FG=1`:** **`3,214 / 3,250 MiB`** VRAM (`< budget`), **`37.41 FPS`**, `0` errors.
- **6 GB Mesh-Shader Emulation Waves, Run Grouping & Viewport Batching (`mesh_emu.rs`, `draw.rs`):**
  - Expanded GPU-packed wave capacity from `128 → 256` draws (`INDIRECT_HLSL` `[numthreads(256,1,1)]`, `PACKED_META_TAIL_BYTES = 8192`), upgraded 6 GB rings from `3 × 48 MiB` (`144 MiB`) to **`3 × 56 MiB` (`168 MiB`)**, grouped interleaved indirect draws by `(src_va, count_va, dst_va)` inside `run_indirect_packed_batch`, and deferred `RSSetViewports` / `RSSetScissorRects` into `pending_mesh_fixed` so viewport changes no longer split mesh waves.
  - Rebalanced `est_packed_indirect_bytes` to isolate genuine mega-draws (`> 1,024` groups) while keeping common draws lean (`48 KiB` floor, `1/96` slab cap) with automatic `PACK_OVERFLOW_MULT` safety escalation up to `4×` and 10 s decay.
  - **Verified (`ResourceHeapTier 1`, 6 GB `--card-budget 5200`, 6C/12T, `1280×720` Series S FSR Quality, `0` D3D12 Debug Layer errors/warnings):** **`gpu_indirect_overflows = 0`** (down from 19,941 in real-world 6 GB logs / 12 local), **`helper_dispatches` `-40.8%`** (`29,200 → 17,277`), **`flushes=max` `-78.9%`** (`5,905 → 1,244`), **`flushes=vp = 0`**, `waves 16,075 → 15,028`, `avg_wave 69.46 → 72.61`, `ring_barriers 22,946 → 21,398`, **`graphics queue 10.27 → 9.99 ms`**, **`37.93 FPS`**, `1% Low = 24.03 FPS`, **`H50 = 0`**, `card_mb = 5,005 / 5,200 MiB` (`level = 0`, `-14 MiB` vs `v1.2.11`).
- **Lock-Free Descriptor Mirror Default ON & Fresh 3-Scenario Steady-State PGO (`renderopt.rs`, `detile_gpu.rs`):**
  - Promoted `LARP_OPT_VIEW_MIRROR` to **default ON** (opt-out via `LARP_OPT_VIEW_MIRROR=0`), skipping redundant write-combined stride updates and global `self.buffers` mutex locks on unchanged descriptor slots, backed by a fresh 3-scenario steady-state MSVC `x86-64-v3` Fat-LTO + PGO build (`40.16 MB` raw profile across indoor RT, downtown RT, and non-RT GPU-packed `mesh_emu`).
  - Added optional diagnostic `LARP_GPU_DETILE_FRAME_MB` knob (default `0` = uncapped after A/B showed capping GPU detiles shifts work onto CPU workers).
  - **Verified Head-to-Head PGO Benchmarks (`v1.2.11` → `v1.2.12`, RTX 5070 Ti + 8C/16T, `2560×1440` Series X Hardware RT DLSS Quality K, 100% density):**
    - **60 s deterministic downtown flyover:** **`35.40 → 36.39 FPS (+0.99 FPS / +2.8%)`**, **`P50 28.02 → 27.40 ms`**, **`P95 34.42 → 32.83 ms (-1.59 ms)`**, **`P99 37.44 → 35.53 ms (-1.91 ms)`**, `0` slow mips, `0` unmet `ValueWait`.
    - **Indoor safe-house:** **`37.70 → 40.16 FPS (+2.46 FPS / +6.5%)`**, **`P50 26.55 → 24.50 ms (-2.05 ms)`**, `GPU 72.7% → 74.5%` (steady-state `40.0–41.4 FPS`, `prep 5.0–5.2 ms`).
    - **Downtown streets worst frame:** **`49.11 → 43.29 ms (-5.82 ms)`**, **`H50 = 0`**.

### Launcher (`reMono-Launcher.exe`)
- **Fixed `PS5 Pro` Ray Tracing Preset Highlight (`launcher/src/views.ts`, `launcher/src/main.ts`):**
  - Updated `detectRtPreset`, `renderRtPresetRow`, and `apply-rt-preset` so selecting the `PS5 Pro` console preset properly highlights **`RT Console (Padrão)`** / **`RT + Ray Recon`** instead of leaving all 4 Ray Tracing buttons unselected, while preserving `PS5 Pro` RT parameters when toggling between RT presets.
- **Improved 4 GB Native Mesh-Shader Auto-Hardware Preset (`launcher/src/views.ts`, `launcher/src/main.ts`):**
  - Upgraded 4 GB GPUs with native Mesh Shaders (e.g., Turing 4 GB) from blurry `720p FSR Performance (640×368) · Textures -2` to crisp **`720p FSR Quality (848×480) · Textures -1 · 70/65/65%`**, keeping ultra-compact `720p Performance · Textures -2` exclusively for legacy non-Mesh-Shader 4 GB cards.

## 1.2.11

High-impact Mesh-Shader Emulation (`6 GB` GPUs), ReBAR direct-write (`post-cut`), and multi-core CPU throughput release — eliminates the `PACK_OVERFLOW_MULT` escalation spiral that collapsed batch sizes on 6 GB non-Mesh-Shader GPUs (upgrading 6 GB rings to `3 × 48 MiB` ping-pong slabs with automatic 10 s backoff decay and `-14.2%` faster `mesh compute`), narrows the `LARP_HEAP_DIRECT` post-cut window (`-70.5%` post-cut fallback volume, `-56.3%` `heap_tiles` submit cost), eliminates cross-core `LOCK XCHG` contention in `host()` and redundant `SFENCE` + double zero-fill overhead across `heapfeed`, `draw`, `safecopy`, and `list/thin`, caps `dstorage` `Urgent` priority boosts on `≤ 16T` CPUs (`0` hitches `≥ 100 ms` at `180 km/h`), and ships a fresh 3-scenario steady-state MSVC `x86-64-v3` Fat-LTO + PGO binary. **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.10`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader retranslation or PSO rebuild required).

### Engine (`reMono.exe`)
- **6 GB Mesh-Shader Emulation Backoff Fix, 3-Slab Ping-Pong & Barrier Reduction (`mesh_emu.rs`):**
  - Separated oversized single-draw indirect splits (`gpu_stats[2]`) from genuine multi-draw wave packing overflows (`gpu_stats[1]`) in `INDIRECT_HLSL` (`mode == 4`), preventing single large draws from ratcheting `PACK_OVERFLOW_MULT` from `1 → 8` and collapsing `avg_wave` down to `~14.5`.
  - Capped `PACK_OVERFLOW_MULT` at `2` with automatic decay back to `1` after 10 s without overflows, removed the redundant inter-run UAV barrier inside `run_indirect_packed_batch` (atomic `InterlockedAdd` writes strictly disjoint metadata/output slots; `0` D3D12 Debug Layer errors/warnings), and upgraded 6 GB default rings from `2 × 64 MiB` (`128 MiB`) to **`3 × 48 MiB` (`144 MiB`)** (`+16 MiB` total, staying under 6 GB soft VRAM targets while cutting `VS → CS` sync stalls by `~59%`).
  - Verified under `ResourceHeapTier 1` 6 GB budget (`--card-budget 5200`, `1280×720` Series S FSR Quality): **`avg_wave` lifted ~5× (`14.5 → 68.8–69.9`)**, ring flushes cut ~20×, `mesh compute` cut **`-14.2%`** (`1.74 → 1.49 ms`, total graphics queue `10.66 ms`), `card_mb = 5,032–5,043 / 5,200 MiB`, `0` refused allocations, `0` D3D12 errors/warnings.
- **ReBAR `post-cut` Window Narrowing, `host()` Cache-Line Fix & Write-Combining Serialization (`host.rs`, `heapfeed/direct.rs`):**
  - Moved `sparse::send`, `poolheap::send`, `declared_writes`, `card_before`, `tail.close`, and `card.check` ahead of `small_send` / `heap_send` and deferred `heapfeed::cut()` until immediately before `send_groups`, cutting `LARP_HEAP_DIRECT` post-cut fallback volume by **`-70.5%`** (`12.46 → 3.67 MB/frame`), `heap_tiles` submit CPU time by **`-56.3%`** (`971 → 424 µs/frame`), and `buffers` submit time by **`-31.3%`** (`1,766 → 1,213 µs/frame`).
  - Guarded `PREWARMED.swap(true, AcqRel)` in `host_for()` behind `PREWARMED.load(Relaxed)`, eliminating ~100k+/s global `LOCK XCHG` MESI cache-line bounces across all threads (`1.2% → 0%` CPU samples).
  - Removed the redundant `_mm_sfence()` ahead of `LOCK SUB` (`fetch_sub(..., AcqRel)`) on x86-64 in `heapfeed::direct::written()`, halving WC barrier serialization while holding `WRITE_ORDER`.
- **Descriptor Translation, Safe-Copy & Thin Command-List Hot Paths (`draw.rs`, `safecopy.rs`, `list/thin.rs`, `dstorage.rs`, `larp-deflate`):**
  - Added a 256-slot direct-mapped L1 `RecordCache` in `draw::State::stand()`, passed `list_ctx` directly into `view_shifts`/`heap_buffers`, reused `Built::records` buffers, skipped no-op `STORES.set(true)` TLS writes, and added 2-ahead `_mm_prefetch` on sparse descriptor-heap reads.
  - Added a 32-byte destination alignment prologue (eliminating split 64 B PCIe ReBAR WC store bursts) plus dual-line `prefetcht0` (`+256` / `+320`) in `larp_read_in_place_avx2` (`9.7% → 6.1%` of engine samples), and eliminated double zero-filling in `list::thin::Front::put_with` (`7.1% → 0%`).
  - Capped `dstorage` `Urgent` reader priority boosts at `THREAD_PRIORITY_NORMAL` on `≤ 16T` CPUs so background `libdeflate` bursts never preempt active render/simulation threads, and raised `larp-deflate` C optimization level to `-O3` (preserving full Adler-32 stream verification).
- **Verified Head-to-Head PGO Benchmarks (`v1.2.10` → `v1.2.11`, RTX 5070 Ti + 8C/16T, `2560×1440` Series X RT DLSS Quality K, 100% density):**
  - **Indoor safe-house:** **`38.07 → 39.55 FPS (+1.48 FPS / +3.9%)`**, `P50 26.17 → 24.94 ms`; steady-state last 25 s **`38.32 → 40.26 FPS (+1.94 FPS / +5.1%, peak 40.7 FPS)`**, `prep 5.78 → 4.90 ms (-15.2%)`.
  - **Downtown streets:** **`35.27 → 35.79 FPS (+0.52 FPS)`**, `P99 37.92 → 37.11 ms`, `worst 89.38 → 79.87 ms`, `prep 6.0–7.3 → 5.0–6.0 ms` (`CPU_PROFILE` run: `36.38 FPS`, `1% Low 27.43`, `H50 = 0`, `worst 38.71 ms`).
  - **60 s deterministic downtown flyover:** **`36.71 → 37.31 FPS (+0.60 FPS)`**, **`P95 32.96 → 31.84 ms (-1.12 ms)`**, **`P99 35.57 → 34.05 ms (-1.52 ms)`**.
  - **6C/12T high-speed streaming stress test (`180 km/h · 8.6 km`, 1080p RT):** `complete` (`36.27 FPS`), **`hitches ≥ 100 ms: 2 → 0`**, **`worst frame 116.52 → 70.21 ms (-46.3 ms)`**.

## 1.2.10

Major multi-GPU optimization and visual-stability release — introduces single-argument GPU-packed hardware `ExecuteIndirect` Mesh-Shader Emulation (`LARP_MESH_EMU_GPU_PACK=1` default ON), eliminates sunlit wooden-floor specular "butterfly" blotches and volumetric cloud/fog popping blocks at `0.0%` FPS cost, eliminates tail-list priority claim races and dead release-mode locks on multi-core CPUs, and adds an opt-in 2 MiB large-page PE executable mapper (`LARP_LARGE_IMAGE=1`) backed by a fresh 3-scenario steady-state MSVC Fat-LTO + PGO build. **100% base shader-translation compatible with `v1.2.6`–`v1.2.9`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — only the updated material-mask replacement, volumetric cloud/fog reconstruction, and non-Mesh-Shader GPU emulation PSOs refresh automatically on first launch).

### Engine (`reMono.exe`)
- **Single-Argument GPU-Packed Mesh-Shader Emulation (`mesh_emu.rs`, `draw.rs`, `barriers.rs`, `pipeline/host.rs`, `emit/mesh_emu.rs`):**
  - Replaced multi-argument `ExecuteIndirect` with a single-argument hardware indirect path feeding a GPU-packed dynamic output arena (`LARP_MESH_EMU_GPU_PACK=1`, default ON), eliminating Command Processor root-constant stalls while removing per-program worst-case ring reservations (`0` indirect overflows, `0` unbatched splits).
  - Cuts total `mesh_emu` GPU time by **`-43.2%`** (`6.30 → 3.58 ms` on 6 GB `ResourceHeapTier 1` GPUs: `mesh compute 1.74 ms`, `passthrough draws 1.50 ms`, `helper 0.34 ms`, sustaining **`45.5–46.6 FPS`** with **`210 MiB`** free VRAM headroom at `level=0`).
  - Lifts physical AMD RDNA 1 (RX 5700, `1280×800` Series S FSR Quality) past **30 FPS native** (**`30.3–30.8 FPS`** sustained indoors with `0` dropped frames and `0` GPU overflows; `mesh compute 2.85 ms`, `passthrough draws 4.52 ms`), while preserving clean outdoor/indoor lighting, clean windows, and leak-free live FSR mode switching (`AliasPool 1,227 → 1,248 → 1,231 MiB`, post-reset VRAM `6,018 MiB`, `0` refused allocations).
- **Sunlit Floor Specular "Butterfly" Fix (`shaders/replace/f0c91b4d2578f5bf.compute.hlsl`):**
  - Stabilized the stochastic RT specular transition band in `CS_GenerateMaterialMasks` (`eval_rt_stochastic`) with a deterministic high-confidence threshold (`> 0.99f`), reducing sunlit wooden-floor temporal luminance range (`rng_p99`) by **`-28.7%`** (`10.73 → 7.65`, `t_std_mean = 1.13`) across consecutive frames at **`0.0%` FPS cost** with zero outdoor paint, chrome, shadow, or skin regressions.
- **Volumetric Cloud & Fog Popping Fix (`larp-shader/src/emit/by_hash/code.rs`, `reflection_tests.rs`):**
  - Removed harmful forced temporal-history overrides on classified volumetric fog/cloud reconstruction passes, slashing frame-to-frame popping pixels (`step > 15`) by **`-99.65%+`** (`>30,000 → 104 px` across 16 consecutive frames) at **`0.0%` FPS cost** while keeping `translator-id` unchanged (`c24bbe5c9a028f2d6c7ce4f5c31475ce`).
- **Tail-List Priority Boost, Dead-Lock Removal & Steady-State PGO (`list/thin.rs`, `texevents.rs`, `pipeline/manifest.rs`):**
  - Added `LARP_THIN_TAIL_BOOST=1` (default ON) to re-boost the last required recording owner across claim races during `wait_for_required_close`, and removed release-mode mutex overhead on inactive diagnostic tracking in `texevents.rs`, paired with a 3-scenario steady-state MSVC Fat-LTO + PGO build.
  - Head-to-head on RTX 5070 Ti + 8C/16T (`2560×1440` Series X, Hardware RT, DLSS Quality K, 100% density): **`+1.08 FPS`** indoors (`37.79 → 38.87 FPS`, GPU `68.1% → 71.3%`, `0` unmet `ValueWait`), **`+0.65 FPS` / `+13.0%` 1% Low** (`23.93 → 27.05 FPS`) / **`H50 2 → 0`** / **`worst 78.01 → 43.42 ms`** in downtown streets (`35.73 → 36.38 FPS`), and **`+0.17 FPS`** in 60 s day-night downtown flyover (`37.60 → 37.77 FPS`, `P99 34.62 → 34.35 ms`).
  - High-speed streaming stress test (`180 km/h · 8.6 km`, Hardware RT, 1080p DLSS Quality K, 100% density): **`37.29 FPS`** mean on **6C/12T** (`P50 25.71 ms`, `P99 49.10 ms`, rolling 5 s minimum **`31.58 FPS`**, `worst 116.52 ms` — zero streaming collapse) and **`29.25 FPS`** mean on **4C/8T** (`P50 32.97 ms`, rolling 5 s minimum **`23.03 FPS`**, only `1` frame ≥ 100 ms).
- **Opt-In 2 MiB Large-Page PE Executable Mapper (`larp-loader`, `larp-hle`, `apps/larp`):**
  - Added opt-in `LARP_LARGE_IMAGE=1` (default OFF) mapping the title PE image onto 2 MiB OS large pages (`89 × 2 MiB`) with a lock-free 8 MiB large-page TLS slab, `.pdata` `RtlAddFunctionTable` exception registration, and direct PE export resolution for systems with `SeLockMemoryPrivilege` enabled.
- **4 GB VRAM Safety Parity Verified:**
  - Verified on shipping `v1.2.10` under a `3,250 MiB` 4 GB discrete budget (`1280×720` Series S FSR Quality, RT=off): steady `2,669 / 3,250 MiB` (`543 MiB` minimum headroom, `Copies 226 MiB`, `AliasPool 317 MiB`, `level = 0`, `0` budget hits, `0` refused allocations).

## 1.2.9

Urgent 4 GB VRAM overflow hotfix, AMD RDNA 1 / non-RT outdoor lighting & window parity fix, live `AliasPool` VRAM leak fix, `PS5 Pro` console preset, `90/120 FPS` caps, and explicit `FSR 3.1: max 2×` cap — stops world-load allocation bursts from permanently pinning ~600+ MiB of Title Memory Copies in L1 VRAM on 4 GB GPUs (preventing DXGI budget overflow and 11 FPS WDDM paging collapses); restores crisp daylight lighting, spotless glass/car windows, and 0-second boot lighting on AMD RDNA 1 and non-RT GPUs (eliminating darkened outdoor worlds, `8×8` window blocks, and 9 s black starts); eliminates the permanent `AliasPool` VRAM doubling on live upscaler quality switches; eliminates transient stationary-vehicle shader flicker via a 12 ms present `ValueWait` grace window; and adds the 48-key `PS5 Pro` profile, `90`/`120` FPS caps, and `FSR 3.1: max 2×` enforcement across both Launcher and F10. **100% shader & pipeline-cache compatible with `v1.2.6`–`v1.2.8`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader retranslation required).

### Engine (`reMono.exe`)
- **4 GB Discrete GPU VRAM Overflow & World-Load Burst Fix (`cardmem.rs`, `hostmem.rs`):**
  - Added lock-free live card-memory delta tracking (`hostmem::card_non_streamed_bytes` + `texheap` delta inside `cardmem::live_figures()`) so multi-hundred-MiB world-load bursts between DXGI samples immediately engage L0 spillover instead of overshooting a 4 GB card's ~3.2 GB DXGI budget.
  - Added a dedicated L1 `Pool::Copies` cap on 4 GB-class discrete GPUs (`192 MiB` with FG off / `96 MiB` with FG on) and tightened 4 GB L0 spill thresholds (`Copies` 60%/45%, read-only `Textures` 70%/55%, `Streamed` 80%/70%), freeing ~500–600 MiB of local L1 VRAM so streamed textures stay in fast VRAM without falling into `level=4` eviction thrash or WDDM PCIe paging (zero behavior change on 6+ GB GPUs).
- **Non-RT / AMD RDNA 1 Outdoor Daylight, Clean Windows & Zero-Black-Start Prewarm (`ambient.rs`, `host.rs`, `rt.rs`):**
  - Restored full outdoor pass-through in `raise`, `reflect_light`, `bound_light`, `clamp_spec_packed`, and `clamp_spec_float` while keeping `Role::Alpha` clamped outdoors (preserving tire-dust plume fixes), preserved `.a` alpha on 4-channel specular UAVs (`RWTexture2D<float4>`), and recalibrated `outdoor_factor()` thresholds (`top_open 0.16..0.42`, `sky_frac 0.05..0.15`, `far_frac 0.20..0.40`) — eliminating darkened daytime worlds, bright square probe blocks, and `8×8` binary window checkerboards across storefronts, homes, and vehicles on AMD RDNA 1 and non-RT GPUs while keeping interiors warm and clean.
  - Added `ambient::prewarm()` immediately after D3D12 device creation when `!rt::on()`, compiling non-RT ambient shaders during startup before the world loads (`0` skipped frames, eliminating the ~9.5 s initial pitch-black screen inside interiors).
- **Live `AliasPool` Reset VRAM Leak Fix (`poolheap.rs`, `descriptor.rs`, `descriptor/host.rs`, `shadow.rs`, `resource.rs`, `host.rs`):**
  - Tagged every placed/tiled `AliasPool` resource with a monotonic `PLACEMENT_KEY` GUID and extended `ResetSweep` to always arm `retired_before` (including late releases after `Layout` eviction), clearing stale host descriptor-heap views (`self.kept`) and retired `AliasPool` shadow buffers after `settle()` so switching upscaler quality live (e.g., FSR Quality ↔ Ultra Quality) never leaks a duplicate `AliasPool` heap in VRAM.
- **Stationary Vehicle Flicker Fix (`queue.rs`) & High-Refresh Caps / F10 FSR 2× Cap (`settings.rs`, `settings/menu.rs`):**
  - Increased present `ValueWait` grace from `2 ms` to `12 ms` (`LARP_PRESENT_VALUE_GRACE_MS`, zero overhead when queue is empty) and fixed `probe_unmet_value_wait()` to scan past already-satisfied fence waits, preventing single-frame vehicle/shader flashes on late signal completions.
  - Added `90` and `120` native FPS cap choices to `frame_rate` (`settings.rs`) and hid unsupported `3×`/`4×` Frame Generation options in the in-game F10 menu when the active generator caps at `2×` (e.g., AMD FSR 3.1).
- **CPU Throughput & Frame-Pacing Optimizations (`waits.rs`, `xmem/large.rs`, `main.rs`, `native_jobs.rs`, `hooks.rs`, `host.rs`, `pipeline/manifest.rs`):**
  - Added automatic 2 MiB OS large-page support (`LARP_LARGE_PAGES=auto`) across XMem CPU pools (up to 3 pools / ~2.3 GiB) and `mimalloc` when `SeLockMemoryPrivilege` is granted, lock-free `WaitOnAddress` user-mode fast paths (`LARP_OPT_USER_EVENTS`) on the title's 3 exclusive auto-reset worker-wake events, scratch-buffer retention (`LARP_OPT_KEEP_SCRATCH`), queue submission coalescing (`LARP_QUEUE_COALESCE`), `SwitchToThread` yielding inside the 2 ms QPC busy-spin pacer (`LARP_REMONO_PACER_YIELD`), and hoisted AVX2 1 KiB audio mix-buffer zeroing (`LARP_REMONO_AUDIO_ZERO_LOOP`) — lifting 8C/16T CPU-bound 1440p RT throughput by **`+1.9–2.0 FPS` (`+9.4%` draw throughput)** with sharper `1% Low` and `0` steady-state hitches ≥ 50 ms.

### Launcher (`reMono-Launcher.exe`)
- **PS5 Pro Console Preset, `90/120 FPS` Caps & `FSR 3.1: max 2×` Cap (`views.ts`, `main.ts`, `spotlight.ts`):**
  - Added the `PS5 Pro` console profile (48 Ultra/High RT, shadow, volumetric, and texture keys layered on Xbox Series X with accurate `+~1.05 GB` VRAM estimation and automatic pre-Pro backup/restore when switching back to Series X or Series S).
  - Added `90` and `120` FPS cap buttons in Home Quick Settings, Display Settings, and Spotlight search (`Ctrl+F`).
  - Disabled `3×`/`4×` buttons with a clear `FSR 3.1: max 2×` / `XeSS FG: max 2× (non-Arc)` pill and automatic clamp to `2×` when FSR or non-Arc XeSS Frame Generation is selected.

## 1.2.8

Outdoor non-RT lighting & particle fix, 8-core CPU scheduling boost, and empirically verified Entry-GPU Auto-Hardware presets — fixes outdoor non-RT stale screen-probe square blocks, dark shadowed vehicles/streets, blown-out car grilles/window blotches, and glowing white tire-dust smoke plumes beside moving vehicles (`ambient.rs`); switches deferred command-list translators to on-demand priority boosting on 8C/16T CPUs (`list/thin.rs`, eliminating preemptive contention against title simulation threads for **`+0.83 FPS` mean / `+1.28 FPS` 1% Low / `0` hitches ≥ 50 ms / `+5.4%` GPU utilization**); and wires 26 empirically benchmarked zero-visual-loss INI GPU optimizations (**`-12.8%` GPU time, `-542` draws, `-63 MiB` VRAM**) into the Launcher's 1-Click Entry-GPU presets with automatic reset on Mid/High tiers. **100% shader & pipeline-cache compatible with `v1.2.6` and `v1.2.7`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader retranslation or PSO rebuild required).

### Engine (`reMono.exe`)
- **Non-RT Outdoor GI, Particle Volume (`Alpha`) & Reflection Sanitization (`ambient.rs`):**
  - Replaced the unguarded outdoor `lerp(indoor_now, was, outdoor)` bypass in `raise` with a non-feedback outdoor band (`[0.65×, 2.25×] found`, mathematically contraction-safe at `0.65 × 0.72 < 1`), eliminating sharp grey/white square stale screen-probe blocks on canopies, foliage, and concrete overpasses as well as overly dark shadowed vehicles and streets while preserving vivid daylight contrast and leaving indoor scenes (`outdoor = 0`) byte-identical.
  - Distinguished `Role::Alpha` (`CS_SpatialFilterAlpha`, tire dust/spray/translucent particle volumes) from `Role::Air` in `clear_air`: atmospheric `Air` keeps its outdoor sunbeam bypass while `Alpha` remains clamped outdoors (`1.5×` daylight margin), eliminating glowing white smoke plumes beside moving vehicles on non-RT GPUs.
  - Replaced early outdoor bypasses in `reflect_light`, `bound_light`, `clamp_spec_packed`, and `clamp_spec_float` with wide outdoor sanitization bounds (`[0.35×, 4.0×]` for reflection fills and `3.5×` for specular GI UAVs), removing dark miss-stub blotches on car windows and white sky-spike blowouts on grilles/bumpers while preserving glossy outdoor sky reflections.
- **8C/16T On-Demand Translator Priority (`list/thin.rs`):**
  - Raised the automatic permanent `AboveNormal` threshold for `larp-list-*` deferred-list translator threads from `cpus >= 16` to `cpus >= 24`, keeping 8C/16T systems on `PriorityMode::Demand` (boosting translators to `AboveNormal` only when `submit` is actively waiting on a required list).
  - Prevents 8 translator threads from preempting busy title simulation threads during non-critical phases, delivering **`+0.83 FPS` mean (`35.80 → 36.63 FPS`), `+1.28 FPS` 1% Low (`25.48 → 26.76 FPS`), `0` hitches ≥ 50 ms (`worst 75.37 → 45.97 ms`), and `+5.4%` GPU utilization (`62.1% → 67.5%`)** in controlled 1440p Series X RT benchmarks on 8C/16T CPUs.

### Launcher (`reMono-Launcher.exe`)
- **Empirically Verified Entry-GPU INI Optimizations (`launcher/src/views.ts`, `launcher/src/main.ts`):**
  - Integrated 26 controlled `LARP_CARD_TIMES=1`-verified zero-visual-loss GPU settings (`pom_quality`, `tessellation`, `tree_tessellation_enabled`, `tree_quality`, `subsurface_scatter_quality`, `alpha_transmission`, `deepsurface_quality`, `decal_quality`, `particle_quality`, `imposter_quality`, `hair_simulation_quality`, `hair_gpu_memory_budget`, `fur_display_quality`, `vehicle_hd_count=1`, `volumetrics_*`, `water_*`, and `mirror_quality=low`) into Entry (`4–6 GB`) 1-Click Auto-Hardware and Series S Smoothness presets — delivering **`-12.8%` combined GPU frame time (`-1.50 ms`), `-11.0%` `mesh_emu` time, `-542` draws/frame, and `-63 MiB` VRAM** with zero visual regression.
  - Explicitly excluded settings that introduced specular grain, harsh shadow edges, or legacy GPU incompatibility (`reflection_quality`, `ssro_sample_count`, `shadow_soft_shadows`, `vrs_enabled`), and added clean resets back to `'default'` across Mid, High, and Series X presets so tier switches never leave stale overrides.

## 1.2.7

Focused 6–8 GB VRAM & Mesh-Shader Emulation performance release — enables 3-heap Tiled AliasPool on `ResourceHeapTier 1` GPUs (NVIDIA Pascal GTX 10-series, reclaiming **481+ MiB** of local VRAM and eliminating 6 GB budget exhaustion/eviction thrash) and overhauls software Mesh-Shader Emulation (`mesh_emu`) with large `64 MiB` ring slabs, tightened `1.125× + 16` indirect headroom, and proportional `jumpy` scaling — slashing Mesh-Shader emulation GPU time by **`-34.0%`** (`-18.4%` total GPU frame time), cutting ring flushes by **`2.5×–4.3×`**, and raising `1% Low` by **`+37%` to `+64%`** across non-Mesh-Shader GPUs (GTX 1060, GTX 1650, RX 5700). **100% shader & pipeline-cache compatible with `v1.2.6`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader retranslation or PSO rebuild required when upgrading from `v1.2.6`).

### Engine (`reMono.exe`)
- **3-Heap Tiled AliasPool for `ResourceHeapTier 1` GPUs (`poolheap.rs`, `pipeline/manifest.rs`):**
  - Extended 64 KiB reserved/tiled AliasPool layout beyond `ResourceHeapTier 2` (single universal heap) to `ResourceHeapTier 1` GPUs (three typed heaps: RT/DS textures, non-RT/DS textures, and buffers — e.g. NVIDIA Pascal GTX 1060/1070/1080 Ti) wherever `TiledResourcesTier >= 2`.
  - Cuts `AliasPool` VRAM usage on 6 GB Pascal GPUs from **`1,079 MiB` → `598 MiB` (`-481 MiB`, `-44.6%`)**, shifting steady-state 6 GB gameplay from chronic budget saturation (`level=4`, `-12 MiB` headroom, continuous texture eviction/CPU-detile thrash) back to **`level=0` with `+173 to +216 MiB` of free VRAM headroom** and `0` D3D12 Debug Layer errors/warnings.
  - Kept tiled aliasing automatically disabled on AMD GPUs (`!host.is_amd()`, preserving clean skin/SSS rendering on RDNA 1) with explicit `LARP_ALIAS_TILED=0/1` and `LARP_ALIAS_FORCE_TIER1=1` runtime testing overrides (registered as runtime-only in `pipeline/manifest.rs`).
- **Large-Slab Mesh-Shader Emulation & Proportional `jumpy` Scaling (`mesh_emu.rs`, `draw.rs`, `barriers.rs`, `pipeline/host.rs`):**
  - Replaced `8 MiB` fixed ring slabs (`16–24` slabs) with large `64 MiB` slabs (`2 × 64 MiB` on 6 GB, `3 × 64 MiB` on 8 GB, `4 × 64 MiB` on 12+ GB; `2 × 16 MiB` on 4 GB), eliminating `8 MiB` slab-end fragmentation and cutting per-wave D3D12 buffer barriers by up to `8×` while keeping single-argument hardware `ExecuteIndirect` fast on both NVIDIA and AMD.
  - Replaced the `jumpy` → `global_need()` (`~2,565` groups / `60–90 MiB`) cliff in `room_for()` with proportional `2.5× peak + 32` scaling (retaining per-program session peaks in `kept`) and tightened default per-program headroom from `1.5× + 16` to `1.125× + 16`.
  - Validated via `LARP_CARD_TIMES=1`: cuts `mesh compute` GPU time by **`-35.2%`** (`2.93 → 1.90 ms`), `passthrough draws` by **`-33.0%`** (`3.37 → 2.26 ms`), total `mesh_emu` GPU time by **`-34.0%`** (`6.30 → 4.16 ms`), and total frame GPU time by **`-18.4%`** (`13.24 → 10.81 ms`), while expanding `avg_wave` to **`42.5–43.0`** and eliminating multi-window splits (`139 → 0`).
  - Added opt-in experimental `LARP_MESH_EMU_GPU_PACK=1` (`CommandSignature`-driven GPU-packed dynamic ring allocation, default off).

## 1.2.6

Major CPU, reflection-stability, and 4 GB VRAM + Frame Generation release — slashes `LARP_HEAP_DIRECT` false-sharing overhead (`-1.71 ms/frame` on submit), eliminates patchy temporal specular ("butterfly") floor reflections via signed depth validity filtering, recovers **326+ MiB** of local VRAM on 4 GB GPUs so FSR Frame Generation 2× runs with `0` budget overflows, speeds up non-RT diffuse/AO compute passes, and upgrades Launcher search tags, `×16` internal resolution accuracy, and the 4 GB Performance preset. **100% base shader-translation compatible with `v1.1.0`–`v1.2.5`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero base DXIL retranslation; only the updated reflection replacement refreshes on next launch).

### Engine (`reMono.exe`)
- **Direct Heap-Feed 4 KiB Stripes & Streaming CPU Reductions (`heapfeed/direct.rs`, `host.rs`, `mips.rs`):**
  - Narrowed `LARP_HEAP_DIRECT` in-flight hazard tracking from `64 KiB` blocks to `4 KiB` page stripes (`STRIPE_SHIFT = 12`) with post-cut telemetry, raising in-place direct upload hit rates from `57.9%–70.0%` to `79.4%–85.2%` (`-88%` to `-91%` false-sharing fallbacks) and cutting submit-thread `buffers + heap_tiles` overhead by **`-1.71 ms/frame`** (`3.99 → 2.28 ms/frame`).
  - Elided empty `small_list` recordings, skipped unchanged upload slots, and lazily deferred `detile_gpu::pass_ready()` initialization in `mips_send` (`host.rs`).
  - Lowered `burst_min_batch` from `8` to `4` and split CPU vs. GPU detile throughput counters (`cpu_detiled_kib` / `gpu_detiled_kib`) in `mips.rs`.
- **Temporal Specular Floor Reflection Fix (`shader-replace/34fb51b8a0312e82.compute.dxil`):**
  - Fixed `CS_ScreenProbes_TemporalResolve` (`34fb51b8a0312e82.compute.hlsl`) to preserve the signed `prevDepth` specular validity bit instead of stripping it with `abs()`, filtering and renormalizing specular history strictly across valid specular neighbors and guarding `tonemap_inv` against near-zero denominators.
  - Eliminates dark/bright patchy temporal specular artifacts on glossy indoor wooden floors and sunbeam reflections across both Hardware-RT and Non-RT GPUs while keeping `translator-id` unchanged.
- **4 GB VRAM Recovery, Opt-In `LARP_LOW_VRAM_FG=1` & Non-RT GPU Speedups (`ownedslab.rs`, `cardmem.rs`, `dlssfg.rs`, `ambient.rs`, `draw.rs`, `pipeline/manifest.rs`):**
  - Segregated `ownedslab` reuse pools into 4 explicit `(Owned | Uploaded) × (Card | L0)` buckets so L0 spillover allocations can never reuse local VRAM slabs.
  - Added opt-in `LARP_LOW_VRAM_FG=1` prospective headroom reservation (`cardmem.rs`, registered as runtime-only in `pipeline/manifest.rs`), engaging FG spill and placement caps (`may_place`, `placement_room`, `compaction_threshold`) before the world loads on 4 GB discrete GPUs — cutting `Copies` from **`608 → 319 MiB` (`-289 MiB`, `-47.5%`)**.
  - Downsampled oversized 4K (`3840×2160`) SDR UI overlay planes to output resolution during Frame Generation on 4 GB VRAM budgets, capped low-VRAM FG input copy slots (`6`), and reaped idle `COPIES` once FG turns off — cutting the `FrameGen` VRAM pool from **`54 → 17 MiB` (`-37 MiB`, `-68.5%`)** and holding 4 GB FSR FG 2× well under budget (`2,873 / 3,267 MiB`, `228 MiB` minimum headroom, `0` budget hits).
  - Added uniform outdoor early-exit in non-RT `ambient.rs` (`clear_air`, `reflect_light`, `bound_light`), elided a redundant global UAV barrier between resolve and specular clamps, and auto-enabled `48×27` diffuse probes (`-43.8%` gather pairs) + `6` AO taps (`-25%` AO samples) on 4 GB non-RT budgets.

### Launcher (`reMono-Launcher.exe`)
- **4 GB Performance Preset & Opt-In Low-VRAM FG UI (`views.ts`, `main.ts`, `config.rs`, `process.rs`):**
  - Upgraded the 4 GB entry hardware recommendation (`Ultra-Compact 720p Performance`) to `1280×720` + `FSR Performance` (`640×368` internal, `-42.1%` pixels vs. Quality), `motion_blur=off`, and `water_reflection_ssr=off`, automatically wiring `LARP_LOW_VRAM_FG=1` when opting into 2× Frame Generation.
  - Added a dedicated `Low-VRAM Frame Generation Mode (LARP_LOW_VRAM_FG)` toggle under `Settings -> Upscaling`, ensured `More FPS (Series S)` stays at `720p` on entry GPUs, and managed `LARP_LOW_VRAM_FG` cleanly in `process.rs`.
- **Spotlight Search Tags (`Ctrl+F`), Exact `×16` Render Resolution & Naming Consistency (`spotlight.ts`, `views.ts`, `i18n.ts`, `style.css`):**
  - Added visual keyword tag pills and `LARP_*` environment-variable indexing to Spotlight search results, wired `data-setting-key` jump-highlighting across every Settings row, unified `Shader PSO Preload` naming (`EN`/`PT-BR`), and updated the internal render-resolution pill to round to the engine's exact `16`-pixel grid (`640×368`, `848×480`, etc.).

## 1.2.5

Focused Engine + Launcher fix release — restores bright daytime outdoor lighting and glossy car-paint reflections on non-RT GPUs (while preserving clean indoor lighting), eliminates the 6 GB Mesh-Shader emulation barrier bottleneck (doubling GPU utilization on GTX 1060 6GB), fixes clicking the boot intro curtain to focus the game window, and upgrades `1-Click Auto-Hardware` to classify GPUs by real compute tier + VRAM (never overshooting 4K on mid-tier cards or 1080p on entry/legacy cards). **100% base shader-translation compatible with `v1.1.0`–`v1.2.4`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero base DXIL retranslation).

### Engine (`reMono.exe`)
- **Non-RT Depth SRV Binding Fix & Adaptive Indoor/Outdoor Lighting (`draw.rs`, `ambient.rs`, `LARP_RT=off`):**
  - Fixed an off-by-one DXGI stencil format filter in `draw.rs` (`stencil_at` matched `21` `DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS` instead of `22` `DXGI_FORMAT_X32_TYPELESS_G8X24_UINT`), which caused non-RT `CS_ScreenProbes_TemporalResolve` to bind the stencil plane (reading `0.0` everywhere) instead of the true hardware depth SRV (`slot 0, offset 688`), disabling depth-bilateral GI probe weighting and screen-space crease AO on all non-RT GPUs.
  - Added zero-cost true-meter depth/sky scene classification (`camera_z`) with temporal hysteresis inside `compact_cells` so non-RT indoor specular/window clamps (`LARP_AMBIENT_RESOLVE_SPEC`, `bound_light`, `reflect_light`, `limit_probe_light`, `clear_air`) stay locked at `0.0` inside enclosed interiors while smoothly releasing outdoors (`1.0`).
  - Fixes daytime outdoor streets turning dark/night-like, eliminates bright square probe artifacts, and restores natural glossy car-paint sky reflections on non-RT GPUs (AMD RX 5000, NVIDIA GTX 10/16) while keeping indoor window frames, blinds, and floors spotless.
- **6 GB Mesh-Shader Emulation Ring Buffer Fix (`mesh_emu.rs`):**
  - Increased the default 6 GB VRAM Mesh-Shader emulation ring budget (`SIX_GB_RING_MB`) from `64 MiB` (`8 × 8 MiB` slabs) to `128 MiB` (`16 × 8 MiB` slabs, with automatic halving fallback if a tight driver refuses allocation).
  - Matches the `packed_splits <= 16` batch limit in `draw.rs`, preventing high-variance indirect mesh draws from falling back to unbatched serial splits and cutting excessive ring/wrap pipeline barriers on 6 GB Pascal/non-Mesh-Shader GPUs (fixing half-TDP GPU underutilization).
- **Boot Intro Window Click-to-Focus Fix (`overlay/boot.cpp`):**
  - Clicking anywhere on the reMono boot splash curtain while the game is unfocused now immediately restores and focuses the underlying game window (`SetForegroundWindow(owner)`) instead of requiring Alt-Tab or clicking the taskbar.

### Launcher (`reMono-Launcher.exe`)
- **GPU Compute-Tier + VRAM Aware `1-Click Auto-Hardware`:**
  - Replaced pure-VRAM tiering with combined **GPU Compute Tier + Mesh Shader + VRAM + CPU core** classification (`entry`, `mid`, `mid-high`, `flagship`):
    - **Entry / Legacy Compute GPUs** (GTX 1060, GTX 1650, RX 470–590, RX 5500 XT, RX 6400/6500 XT, RTX 3050 4–6 GB, Arc A380, or `< 5.5 GB` VRAM): capped at `1280×720` (`Quality` upscaling, `30 FPS`, Textures `-1`/`-2`, mission-safe `80/65/65%` or `70/50/50%` density) regardless of monitor resolution (even on 1080p–4K displays).
    - **Mid Compute GPUs** (RX 5600/5700, GTX 1070–1080 Ti, GTX 1660, RTX 2060–2080, RTX 3050 8 GB, RTX 3060 12 GB, RTX 4060/5060, RX 6600/7600, Arc A750/A770): capped at `1920×1080` (native if `< 1080p`, never 1440p/4K). Automatically selects Textures `-1` on 8 GB Hardware-RT GPUs (preventing VRAM eviction / CPU detile thrash) and `85/70/70%` density on 6-core CPUs with Hardware RT.
    - **Mid-High Compute GPUs (10–16 GB)** (RTX 3080, RTX 4070 / 5070, RX 6700–7800 XT, Arc B580): capped at `2560×1440` (never 4K on 4K displays).
    - **Flagship Compute GPUs (12 GB+)** (RTX 3080 Ti/3090, RTX 4070 Ti+/4080/4090, RTX 5070 Ti/5080/5090, RX 6800 XT/6900 XT/7900/9070): allows up to native `3840×2160` (4K).
  - Displays the estimated internal render resolution alongside output resolution (e.g., `1280×720 · ~854×480 internal via FSR Quality`) and automatically resets `diagnosticCapture = false` on Auto-Hardware apply.
- **Mesh Emulation Buffer UI & Search Polish:**
  - Added descriptive guidance, `160 MiB` / `192 MiB` presets, and `Ctrl+F` Spotlight search discovery for `Mesh emulation buffer (LARP_MESH_EMU_MB)` under `Settings -> Performance`.

## 1.2.4

Urgent Launcher hotfix release — fixes `Auto / Monitor` output resolution forcing 4K on Series X monitors, ensures `1-Click Auto-Hardware` resets all legacy overrides cleanly (including DLSS 5 Neural Rendering), and adds a rate-limit-proof GitHub web fallback plus visible warning badges when update checks fail. **Engine (`reMono.exe`) and shader cache are 100% unchanged from `v1.2.3`** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader recompilation).

### Launcher (`reMono-Launcher.exe`)
- **Fixed `Auto / Monitor` Output Resolution (`LARP_RESOLUTION`):**
  - Previously, leaving Output Resolution on `Auto / Monitor` (`default`) omitted `LARP_RESOLUTION`, causing Xbox Series X to default to `3840x2160` (4K) even on 1080p and 1440p displays.
  - `Auto / Monitor` now queries the primary monitor's native desktop dimensions (`hardware::desktop_resolution()`) and automatically passes the matching supported `LARP_RESOLUTION` (e.g., `2560x1440` on 1440p, `1920x1080` on 1080p, `3440x1440` on ultrawide; capped at `2560x1440` on Series S, and deferred to `uw-options.ini` when Ultrawide mode is enabled).
  - Updated the dropdown label (`Auto / Monitor (WxH)`) and internal render resolution pill to reflect the resolved native monitor resolution.
- **Full Clean Reset in `1-Click Auto-Hardware` and Preset Cards:**
  - `Recommended for Your PC` and quick preset cards now explicitly reset previously enabled experimental or manual overrides (`neural_rendering=off` / DLSS 5, `neural_rendering_scale=100%`, `frame_warp=default`, `dlss_int8=off`, `dlss_preset=default`, `mip_bias=null`, `force_mesh_emulation=false`, `remono_opt_overrides={}`, etc.) while preserving the automatic pre-apply backup (`Restore My Config`).
  - Kept `ReBAR Direct Slab` in `Auto` mode across all tiers (automatically off below 12 GB VRAM) and split the status pills into `Engine Opts: 25/25 ON` + `ReBAR: Auto (Off)` so users can clearly see that all 25 engine optimizations remain enabled.
- **Rate-Limit-Proof GitHub Updater + Warning Badges:**
  - Added an automatic GitHub web fallback (`releases/latest` redirect + `releases.atom` + `HEAD` asset probes) whenever `api.github.com` returns HTTP `403` / `429` (unauthenticated 60 req/hr IP limit).
  - Added visible warning indicators when update checks cannot complete: an amber titlebar badge (`Update Offline`), a `!` badge on the `Shaders & Updates` tab, a Home retry/GitHub banner, and the failure reason inside the Updates card.

## 1.2.3

Major performance, stability, non-RT lighting, and broad GPU compatibility stable release — introducing native MSVC Fat-LTO + steady-state PGO builds, hardware-free DirectX 12 Mesh Shader emulation (AMD RDNA 1 & NVIDIA Pascal), clean non-RT specular/window lighting, fast-driving stutter elimination on 4-core/6-core CPUs, and explicit 4 / 6 / 8 / 10 / 12 GB+ VRAM presets. **100% shader-cache compatible with `v1.1.0`–`v1.2.2-beta.2` on native Mesh Shader GPUs** (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader retranslation required).

### Engine (`reMono.exe`)
- **Native MSVC Fat-LTO + Steady-State PGO Build (`x86-64-v3`, Zero MinGW DLLs):**
  - Switched release compilation from MinGW GNU to native MSVC (`clang-cl` + `lld-link`, `lto = "fat"`, `codegen-units = 1`, steady-state gameplay PGO), eliminating ~10% GNU TLS overhead (`FlsSetValue`), cutting binary size to ~31 MB, and delivering higher average FPS, higher GPU utilization, and lower CPU usage across both indoor and open-world city scenes.
- **CPU, Command-List & Fast-Driving Optimizations (4C/6C/8C+ CPUs):**
  - Added `LARP_D3D_BG_PIN` (default ON): confines D3D12 background compiler threads to a single `IDLE`-priority logical thread so 4-core and 6-core CPUs keep maximum headroom for game and render workers.
  - Made disk caching of `plain-zlib` DirectStorage assets opt-in (`LARP_DSTORAGE_STORE_ZLIB=1`, default OFF; BCPack remains ON), eliminating multi-second streaming freezes while driving at high speed (validated across 180 km/h · 8.6 km runs with zero hitches >= 100 ms on 6C/12T + 8 GB VRAM).
  - Added AVX2 shadow-page scanning (`changed_runs_avx2`), `PRIVATE_COUNT` lock-skipping in object teardown, `watchable_pages` write-watch filtering, AVX2 hot-job acceleration, dynamic LPT subrender worker scheduling, opt-in queue coalescing (`LARP_QUEUE_COALESCE=1`), and reduced command-allocator churn (`DEFAULT_PENDING_CLOSES = 8`, `-60%` allocator usage).
- **DirectX 12 Mesh Shader Emulation (AMD RDNA 1 / RX 5000 & NVIDIA Pascal / GTX 1000):**
  - Automatically activates on GPUs without hardware Mesh Shaders (or via `LARP_MESH_EMU=1`), lowering console mesh shaders into `cs_6_6` compute + indexed branchless `vs_6_6` passthrough shaders while reusing the title's original Pixel Shaders.
  - Uses coalesced Structure-of-Arrays (SoA) vertex storage, contiguous `R32_UINT` triangle index buffers with `DrawIndexedInstanced` hardware post-transform vertex cache reuse, deferred fixed-state batching, adaptive multi-slab ring budgets (`32 MiB` on 4 GB, `64 MiB` on 6 GB, `192 MiB / 24 slabs` on 8 GB, `256 MiB` on 12 GB+), and an isolated warm manifest (`warm-manifest-v2-mesh-emu.bin`).
  - Note: Mesh Shader emulation is functional and validated on real AMD RX 5700 (RDNA 1) hardware and continues to receive performance improvements in upcoming releases.
- **Non-RT Interior & Window Lighting Fix (`LARP_RT=off`):**
  - Added `ambient.rs` specular and translucent GI resolve clamping (`LARP_AMBIENT_RESOLVE_SPEC`, default `0.15` when `!rt::on()`) alongside indirect `CS_RayMiss` hooking, eliminating frosted white window borders, speckled blinds, and tiled-floor blotches on non-RT GPUs (RX 5700, GTX 1060, GTX 1650) with zero impact on hardware RT or `translator-id`.
  - Added `SITE_LIGHT_62EB` to eliminate nighttime glass reflection flicker.
- **Overlay & Boot Splash Fixes:**
  - Fixed the boot shader-compilation progress bar prematurely displaying `100%` before the pipeline queue drained (now strictly monotonic and capped at `99%` until drained).
  - Fixed `REMONO-X` / `REMONO-S` HUD version badges across release, preview, beta, and dev builds.

### Launcher (`reMono-Launcher.exe`)
- **Explicit 4 / 6 / 8 / 10 / 12 GB+ `1-Click Auto-Hardware` Presets:**
  - Refined automatic hardware recommendations across all VRAM tiers: 4 GB (720p Quality, Textures -2, 70/50/50%, Essential preload), 6 GB (1080p, Textures -1, Essential preload), 8 GB (Series S 1080p, Essential preload, ReBAR Direct off), 10 GB (Series S 1440p Full textures, avoiding the Series X paging cliff), and 12–16 GB+ (Series X native resolution with ReBAR Direct Auto).
  - Updated hardware compatibility banners to clearly reflect active **Mesh Shader emulation** on RDNA 1 / Pascal GPUs, added controls for forced emulation and ring buffer sizing, and kept guided Frame Generation selection (Native first recommended).
  - Added automatic log rotation and physical-core-aware subrender worker limits.

## `v1.2.2-beta.2`

Community-driven stability, VRAM tuning, hardware capability diagnostics, and Launcher UX polish release based on real-world `v1.2.2-beta.1` testing across 4 GB, 6 GB, 8 GB, and 16 GB GPUs. Fully shader-cache compatible with `v1.1.0`–`v1.2.2-beta.1` (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — zero shader retranslation required).

### Engine (`reMono.exe`)
- **8 GB VRAM Stutter Fix (`proactive_trim_pct` 85% → 95% on 6+ GB GPUs):**
  - Raised the proactive mip/slab cache reclamation threshold on `>= 5 GiB` GPUs from `85%` to `95%` (while keeping `85%` on 4 GB-class cards), eliminating premature texture eviction churn and `> 50 ms` micro-stutters on 8 GB GPUs when 1+ GB of VRAM is still free.
- **4 GB VRAM + Frame Generation Headroom (`ultra_tight_budget`):**
  - Lowered `owned_copy` L0 spill threshold under Frame Generation from `70%` to `50%` and reserved an extra `256 MiB` dynamic target margin whenever Frame Generation is active on `< 5 GiB` GPUs so FSR Frame Generation `2×` stays inside the ~3.0 GB DXGI budget.
- **F9 HUD Resolution Fallback (`TAAU`):**
  - When `Upscaling = Off (Game default)` is selected, the F9 HUD `Render` line now displays the active swapchain resolution (`WxH (TAAU)`) instead of hiding the resolution row.
- **Compact Log Hygiene (Eliminates Multi-Megabyte Log Bloat):**
  - Throttled default `WARN hitch:` log emission on low-FPS GPUs (`<= 1` line per 3 s for normal hitches, `<= 1` line per 1 s for `>= 150 ms` spikes, with `suppressed` counter; full verbose logging remains active under `LARP_HITCH_MS`, `LARP_STREAM_TIMING=1`, or job profiling; `.ftbin` recording stays 100% lossless).
  - Rate-limited repeated driver `host pipeline: refused` warnings (logs first 10 refusals with full shader hashes, then milestone summaries at `50 / 250 / 1000 / 2500 / 5000+`), preventing 8,000-line boot log spam on non-RT / non-Mesh-Shader cards.

### Launcher (`reMono-Launcher.exe`)
- **Real DirectX 12 Hardware Feature Probing (Mesh Shaders & DXR 1.1) + GPU ReBAR Filtering:**
  - Probes real `ID3D12Device::CheckFeatureSupport` (`D3D12_OPTIONS7::MeshShaderTier`, `D3D_SHADER_MODEL_6_6`, and `D3D12_OPTIONS5::RaytracingTier`) on startup.
  - Displays a clear red hardware compatibility banner on Home, PC Setup, and Local Advisor when a GPU lacks hardware Mesh Shaders (e.g., NVIDIA GTX 1000 Pascal / AMD RX 5000 RDNA 1).
  - Filters BIOS Resizable BAR checks and warnings strictly to ReBAR-capable GPU generations (NVIDIA RTX 3000+, AMD RX 6000+, and Intel Arc — flagging missing BIOS ReBAR as critical on Intel Arc and hiding irrelevant ReBAR warnings on GTX 10/16, RTX 20, and RX 5000).
- **Windows Taskbar Shader Progress & Faster 1-Click Shader Refresh:**
  - Native Windows Taskbar progress bar (`Normal / Indeterminate / Error`) mirrors live shader compilation progress even when minimized.
  - Clicking **Update & Clean Shaders** after a `shader-replace` or GPU driver update now automatically runs the fast observed-pipelines pass (~1–3 min) instead of accidentally launching multi-hour predicted phases (`Complete / Phases 1–10`), which now displays a clear duration warning.
  - Fixed the Shaders **Status** tile live `%` counter and English localization of `+N new this session`, `System RAM`, and `GB free`.
- **1-Click Version Switch / Rollback (Downgrade) & Cleaner Simple Mode:**
  - Added **Switch / Rollback Version** inside **Shaders & Updates** (lists compatible GitHub releases, verifies `SHA256SUMS.txt`, and automatically cleans `shader-replace/no-rt/` when rolling back to `<= 1.2.1` on RT-capable GPUs).
  - Simple Mode now hides unsupported **Ray Tracing** and **DLSS 5 Neural Rendering** rows cleanly on non-RT / non-RTX GPUs (still visible disabled with status pills in Advanced Mode).
  - Renamed Shader Preload labels for clarity (`Off · Essential · Auto · Full · Max` / `Desligado · Essencial · Auto · Completo · Máximo`) and automatically recommends `Essential` (`drawn`) on `<= 8 GB` VRAM GPUs even with 24–32 GB RAM.
  - Added a clear **Frame Generation warning** on Process Priority (`Above Normal / High` may interfere with DLSS/FSR FG pacing), updated the Benchmarks AI export button/guide to **ChatGPT**, and tightened `launcher.log` auto-trim ceiling to `2 MiB`.

## `v1.2.2-beta.1`

Entry-level & 4 GB / non-RT GPU compatibility overhaul, proactive VRAM management, zero-overhead automatic session frametime dashboard (`.ftbin`), live VRAM usage estimator, 1-click Auto Hardware preview modal, `Ctrl+F` Spotlight search, Factory Reset, and official Launcher Guide (`docs/LAUNCHER-GUIDE.md`). Fully shader-cache compatible with `v1.1.0`–`v1.2.1` (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — existing RTX shader caches are preserved).

### Engine (`reMono.exe`)
- **Non-RT GPU Compatibility (`shader-replace/no-rt/` — 64 SM 6.6 Shaders):**
  - Automatically loads clean SM 6.6 non-RT replacement shaders when DXR Tier 1.1 hardware is unavailable (e.g., GTX 1650/1660, RX 5000), stripping residual RTAS bindings and returning clean miss distances so interiors, night scenes, and cutscenes render without black silhouettes or white speckles.
  - Zero impact on DXR 1.1+ GPUs (RTX 20/30/40/50, RX 6000/7000/9000, Intel Arc).
- **Sub-3 GB VRAM Ultra-Tight Mode (`< 5 GiB` GPUs) & Proactive VRAM Management:**
  - Introduces progressive `L0` (PC RAM) spillover for `owned_copy`, streamed textures, and overflow heaps on 4 GB-class GPUs (`ultra_tight_budget`), keeping local VRAM safely under the ~3.0 GB Windows DXGI ceiling (verified at `2.88 GB / 3.00 GB`, `0` budget hits, locked `30.0 FPS`).
  - Automatically lowers the copy-spill threshold (`85% → 70%`) when Frame Generation is active on 4 GB GPUs to reserve extra VRAM headroom, with a live F10 tip recommending restart for maximum headroom.
  - Adds proactive 85% VRAM budget reclaim, direct-upload backoff, and `HIGH` residency priority across all GPUs.
- **Zero-Overhead `.ftbin` Frametime Recorder (`RMFT v1`):**
  - Automatically records compact 4-byte-per-frame presentation timings during normal play sessions (~0% CPU overhead) for the Launcher's **Benchmarks** dashboard.
- **Additional Engine Improvements:**
  - Fixes the F9 `Gameplay` session timer during cutscenes/world draws (`note_world_draws`).
  - Adds opt-in 2× shadow cascade atlas resolution (`LARP_CSM_SCALE=2`, default `1` = 1:1 console fidelity) and diagnostic `LARP_SHADOW_PROBE=1`.

### Launcher (`reMono-Launcher.exe`)
- **Benchmarks & Diagnostics Tab + Local Advisor + AI Tuning Prompt:**
  - Dedicated **Benchmarks** tab showing automatic `.ftbin` session metrics (`AVG`, `1% Low`, `0.1% Low`, `P5/Median/P95`, hitches `>50/100 ms`), interactive SVG frametime graph, **Local Hardware & Session Advisor** (offline, 0% CPU), **1-Click Copy Prompt for ChatGPT/Gemini** (embedding hardware telemetry, Launcher menu map, and direct link to `docs/LAUNCHER-GUIDE.md`), and **Manual do Launcher** button.
- **1-Click Auto Hardware Confirmation Modal & Live VRAM Estimator:**
  - Clicking **Recommended for Your PC** now opens a confirmation modal listing every exact setting that will be applied for your GPU/VRAM/RAM/Monitor plus estimated peak VRAM, with automatic safety config snapshot before applying.
  - Live segmented **Estimated VRAM Usage** bar on Home and Settings, plus automatic hardware warning banners (`≤ 8 GB RAM`, `12 GB RAM`, `4 GB VRAM`, `≤ 4 CPU threads`, and ReBAR Direct `< 12 GB` protection).
  - Automatically disables/locks Ray Tracing toggles on non-RT GPUs (`DXR < 1.1`) with clear SM 6.6 status badges.
- **Cleaner Simple Mode, `Ctrl+F` Spotlight Search, Factory Reset & Mods:**
  - **Simple Mode** hides all `[untested]` engine options (including from `Ctrl+F` search); **Advanced Mode** reveals them cleanly.
  - Global **`Ctrl+F` / `Ctrl+K` Spotlight Search** with instant navigation and pulsing highlight.
  - **Reset to Factory Defaults** in Settings (with automatic config backup first; preserves game folder, saves, mods, keybinds, and shaders).
  - Added **Kerosene** to curated mods and automatic mod update checks.

## `v1.2.1`

High-speed streaming optimization, zero-stall Alt-Tab, visual shader fixes, redesigned Neon Sunset Glass overlays (`F9`, `F10`, and `Compiling Pipelines`), and Launcher Reference 4K Benchmark Mode with 1-click Intel PresentMon 2.6.1. Fully shader-cache compatible with `v1.1.0` and `v1.2.0` (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — only the 3 updated per-hash shaders retranslate automatically).

### Engine (`reMono.exe`)
- **High-Speed Streaming, 1% Low, CPU Contention & VRAM Overhaul:**
  - **Cooperative Parallel `heap_buffers()` & Echo/Registry Contention Fixes:** Replaced the global `WHOLE_PASS` mutex serialization with lock-free cooperative work-stealing (`CoopWork`, 16-slot chunks) so concurrent command-list translator threads help finish heap-buffer passes in parallel instead of stalling for `68–120 ms` bursts; eliminated the `HostHeap::note_buffer` next-frame echo loop (~50% fewer repeated slots), merged duplicate shadow lookups (`mirror_heap_pass`), and added a 1-bit lock-free `shown_registry` bitmap to keep non-registry buffer views off the global `REGISTRY` mutex.
  - **O(1) `HeldBatch` Reference Sharing (`bufobj` / `draw` / `host`):** Unified all ~6,500 `only_held` spans (including uploaded `BufferObject`s with a 1 ns `bufobj::any_lock_open()` fast check) into immutable reference-counted `HeldBatch` snapshots rebuilt only on membership change, eliminating ~25,000 `Arc` clones/drops and ~18,000 hash-map inserts per frame across recording, `Host::submit`, and list cleanup.
  - **Lock-Free Fast Paths (`XMEM_RW_FAST`, `VIEWS: RwLock`, `MIPS.try_lock`, Off-Lock `SettledDrop`):** Added a 32-slot lock-free RW-heap fast cache in `regions`/`safecopy` (cutting `ReadProcessMemory` by ~59× from `286–643` to `~22` calls/frame with 0 faults), switched `descriptor::VIEWS` from `Mutex` to `RwLock` for parallel reads across translator threads, switched `mips::submission()` to non-blocking `try_lock()`, moved WDDM resource teardown (`SettledDrop`) outside `SHADOWS`/`STATE` locks, and refreshed MSVC `x86-64-v3` PGO on the full optimized code paths.
  - **Reusable Producer-Segregated Copy Slabs (`ownedslab`) & Balanced 8C/16T Scaling:** Replaces bump-only owned buffer copy allocations with reusable 4/8 MiB slabs (`-423 MiB` DXGI peak on the 6-zone 4K reference run), adds two-window cold bind scratch trimming (`LARP_BIND_SPARE_TRIM`), fixes DirectStorage worker oversubscription on 13–16T CPUs (`16 → 4 primary + 2 burst`), caps per-submission mip drains (`64` ops), and prioritizes deferred command-list translators on `16T+` CPUs.
  - **Measured Gains (`v1.2.0 → v1.2.1` on Ryzen 7 5700X + RTX 5070 Ti, 6-Zone Reference Track, RT ON, 60 FPS Cap, FG OFF):**
    - **Series X · `1080p` DLSS Quality (`720p → 1080p`):** Overall Avg **`37.00 → 40.50 FPS (+9.5%)`** (`PassAvg 42.94`), 1% Low **`16.19 → 21.17 FPS (+30.8%)`**, P99 **`54.12 → 42.54 ms (-11.6 ms)`**, High-Speed (180 km/h) **`29.28 → 32.97 FPS (+12.6%)`** (`Q4: 25.19 → 29.02 FPS`), frames `≥ 50 ms` **`308 → 36 (-88.3%)`**.
    - **Series X · `4K` DLSS Quality (`1440p → 4K`):** Overall Avg **`34.49 → 36.06 FPS (+4.6%)`** (`PassAvg 37.52`), 1% Low **`15.50 → 19.11 FPS (+23.3%)`**, P99 **`55.08 → 46.24 ms (-8.8 ms)`**, High-Speed (180 km/h) **`29.19 → 31.79 FPS (+8.9%)`** (`Q4: 25.33 → 28.39 FPS`), frames `≥ 50 ms` **`314 → 88 (-72.0%)`**.
    - **Series S · `1080p` DLSS Quality (`720p → 1080p`):** Overall Avg **`44.39 FPS`** (`PassAvg 46.69`), 1% Low **`23.79 FPS`**, P99 **`38.17 ms`**, Downtown **`45.46 FPS`** (`+11.8%` vs pre-Wave-4 `40.65`), High-Speed **`37.00 FPS`** (`1% Low 21.83`), only **`9`** frames `≥ 50 ms` and **`0`** frames `≥ 100 ms` across all 19,940 frames.
- **Zero-Stall Alt-Tab, Intro Splash & Streamline Focus Hygiene:**
  - Stops forwarding focus-loss/regain activation messages (`WM_ACTIVATE` / `WM_SETFOCUS`) to the title's own `WNDPROC` (opt-out `LARP_TITLE_FOCUS_EVENTS=1`), eliminating the `0.8–1.9 s` Alt-Tab return freeze.
  - Fixes intro splash Z-order (`boot.cpp`) using asynchronous non-blocking placement behind the active foreground window when unfocused.
  - Skips idle Streamline DLSS-G hook activation when Frame Generation is Off and excludes unfocused/focus-recovery gaps from F9 rolling `1% Low` / `0.1% Low` / `Longest Frame`.
- **Visual Shader & Naming Fixes:**
  - Tightens volumetric haze temporal reconstruction variance clamping (`±2σ → ±1σ`) and unsampled history share (`1.0 → 0.5`) to reduce moving night headlight streaking.
  - Stabilizes sparse-alpha reflection trace-grid tiles (`TemporalResolve1_Alpha`) to reduce stippled/checkerboard reflections on rough surfaces.
  - Renames the F10 off upscaler option to **`Off (Game Default · TAAU)`** for clear parity with the Launcher.
- **Redesigned Overlays (`F9`, `F10`, and `Compiling Pipelines`):**
  - **`F9` Performance HUD:** Two selectable frametime graph styles (**`Equalizer`** soft gradient bars default + **`Neon Sparkline`** curve), dotted `16.6` / `33.3 ms` guide lines, `Min / Max (60s)` in FPS + ms, `FPS Native AVG Total`, solid neon-pink `VRAM Used` bar with target tick, color-coded stacked VRAM composition bar with proportional pool underlines, and an upgraded **`Limiter`** detector aware of Frame Generation / VSync output caps, `Shared VRAM` spillover (`>= 512 MiB`), and instant stale-CPU decay.
  - **`F10` Dual-Mode Graphics Overlay:** Default **`Simple`** drawer (4 tabs: `Quick`, `Upscaling`, `Display`, `Controls & HUD` including live DualSense/DS4 & F9 Graph Style controls) that automatically docks opposite the active F9 HUD for zero overlap, plus full 9-tab **`Advanced`** mode via one single `[Simple | Advanced]` header toggle (`M` key or click).
  - **`Compiling Pipelines` Banner:** Upgraded top-center notification to a translucent Neon Sunset Glass pill with glowing cyan spinner and thin Cyan→Pink progress bar.

### Launcher (`reMono-Launcher.exe`)
- **Top-Bar `Benchmark & Diagnostics` Modal (Clean Home + 1-Click Support Tools):** Keeps **Home** clean for everyday players while placing standardized testing and support telemetry one click away in the titlebar:
  - **Reference 4K Benchmark Mode + Auto Config Backup/Restore:** 1-click preset (`Series X`, `3840×2160`, stock `6236 MB` stream pool, Quality upscaling / Ultra Quality on Intel XeSS, Hardware RT ON, FG OFF, Detailed F9 HUD ON) automatically saves your previous personal config so you can click **Restore My Config** anytime (manual **Save / Restore Config** also available in Settings), plus official **Intel PresentMon 2.6.1** (SHA-256 verified, ~1 MB auto-install) with parsed post-run summary.
  - **One-Shot Support & Optimization Diagnostics + 7-Day Auto-Cleanup:** **Play with Diagnostics** enforces the shader-readiness gate, keeps the user's own graphics settings, and records `LARP_STREAM_TIMING=1` (`game.log`), `profile.json`, and 1 Hz `metrics.csv` (plus optional PresentMon `frames.csv`) for **that session only**; **Export Logs (.zip)** bundles `hardware.json`, configs, recent sessions, and benchmark CSVs and highlights the `.zip` directly in Windows Explorer. Lightweight gameplay logs auto-prune after 7 days while keeping recent crash logs intact.
- **Stable-Only Updates by Default, Beta Opt-In & Formatted Release Notes:** Auto-updater checks only stable releases by default; users can opt into pre-releases via **Include Beta Updates (Pre-releases)** in **Shaders & Updates**, where GitHub release notes now render formatted Markdown cleanly and last-run shader tiers follow the active language.
- **BIOS Resizable BAR Detection & PC Setup Diagnostics:** Detects live PCIe Large BAR status directly via Windows `CfgMgr32` (`Resizable BAR (BIOS)` check in **PC Setup** + live **`BIOS ReBAR ON / OFF`** badge in **Home** and **Settings → reMono Optimizations**), accurately advising 12 GB+ vs 6–10 GB GPU owners.
- **UI/UX, Hardware Impact Tags & Save Management Polish:** Authentic Windows 11 Fluent titlebar controls with uniform top-bar button heights, smooth hover states across gradient buttons, quick **Save / Restore Config** buttons in the **Settings** header, **Draw Distance & Population (`100% / 100% / 100%`)** quick controls right on **Home**, explicit **`Default (100% / High / Medium / On / Off)`** dropdown labels across Settings, color-coded **GPU / CPU / VRAM / RAM / Latency** impact badges plus **`Experimental · Untested`** tags on untested engine options, fixed Upscaler Quality dropdown width on Series S 4K, cleanly separated **Create Named Backup** vs **Filters & Search**, friendly folder names and toast feedback when browsing local installations, and mandatory automatic **Safety Backup (`Config ✓`)** before importing saves from another installation.
- **F9 Graph Style Selector:** Choose between **Equalizer (Default)** and **Neon Sparkline** directly in Home & Settings (`LARP_PERF_GRAPH_STYLE`).
- Only injects `LARP_MFG_UNLOCKER` when DLSS Frame Generation (`2×`–`4×`) is actually active.
- Bumped to `v1.2.1` for clean auto-updater parity with `reMono-v1.2.1-win64-update.zip`.

## `v1.2.0`

Performance, visual fidelity, and launcher update release. Fully shader-cache compatible with `v1.1.0` (`translator-id: c24bbe5c9a028f2d6c7ce4f5c31475ce` — no full shader rebuild needed).

### Engine (`reMono.exe`)
- **Direct3D 12 Submission & Frame Pacing:**
  - Enabled **Send-as-Prepared (`LARP_SEND_AS_PREPARED=1`)** by default with tuned submission defaults (`min_weight=256`, `max_inflight=0`) and a bounded `2 ms` CPU-gate grace wait at `present()` to suppress late submission spikes (**0 frames > 50 ms** on the 4K reference city run).
  - **Batched Texture SRV Remakes & Mixed Barrier Coalescing:** Reduces D3D12 transition overhead and descriptor churn during heavy draw passes.
  - **Split Pending Upload Lock & Lazy Spare Lists:** Removes lock contention between background upload preparation and active command recording; adds `CUT_READBACK`, burst promotion, and bounded pager backoff.
  - **Targeted VRAM Heap Isolation & Faster Streaming:** Improved texture staging, `fast-bcpack`, async audio, and `dstorage` concurrency with lower frame preparation time (`5.3 ms → 5.0 ms`).
- **Visual Fidelity:** Console-faithful shadow, reflection, and weather rendering improvements with zero visual downgrades.

### Launcher (`reMono-Launcher.exe`)
- **1-Click Shader Update & Auto-Pruning:** When a future engine or driver update modifies translated shaders, a single button in the **Home** banner, footer dock, and **Shaders & Updates** tab automatically clears outdated/invalidated cache entries and compiles only what changed.
- **Smoother Update Experience:** Clicking the top-bar update badge opens a fluid update modal directly, and the **Updates** card now sits prominently at the top of **Shaders & Updates** with smooth transitions.
- **Default Optimization Alignment:** New installations and configs default to `sendAsPrepared: true` for best out-of-the-box frame pacing.
- Bumped to `v1.2.0` for clean auto-updater parity with `reMono-v1.2.0-win64-update.zip`.

## `v1.1.0`

First stable release of the 1.1 line. It includes everything from `v1.1.0-pre.6`, `-pre.7` and `-pre.8`.

### Shader cache
- **Updating from a version before `v1.1.0-pre.7` rebuilds the shader cache once.** The shader translator changed, so cached translations and pipelines from older builds are not reused. Open **Shaders & Updates** and click **Compile** before your first game; files that are still valid are skipped. Compiling in the launcher is much faster than letting the game build pipelines on its loading screen.
- **The launcher now knows when the engine's shader translator changed** (new `reMono.exe translator-id` command) and marks the cache as needing an update instead of showing it as ready. The first launch after this update asks for one compile; on a cache that is already current it finishes quickly.

### Launcher (`reMono-Launcher.exe`)
- **Native (100%) on Series S:** the option is always listed. It is available with DLSS at 1440p output or lower, where the engine enlarges the render buffers it needs; otherwise it is greyed out with the reason, and a saved Native setting shows that Quality is used.
- **Fixed community links:** the Fluxer button always opens the official community page, and the mods registry always follows the update repository. The update repository is still set under **Shaders & Updates**, and the GitHub button opens it.
- **Cache maintenance shows what it is doing:** Verify and Repair show progress while they run, are locked during a compile (with the reason), and report what they found or removed.
- Removed the progress-marker reset from Cache Maintenance; it was a developer tool.
- **Shader compile progress shows the phase** being compiled (for example, Phase 7 of 10) and the overview shows Compiling instead of Ready while it runs. Progress text follows the launcher's language. Fixed pipeline counts that no longer matched the catalog were removed, and the Quick level now says how long a first compile can take.
- Pausing a compile after the shader translation step keeps the cache marked as current, so you can play and finish the rest later.
- Bumped to `v1.1.0` for clean auto-updater parity with `reMono-v1.1.0-win64-update.zip`.

## `v1.1.0-pre.8` (Pre-Release)

### Engine (`reMono.exe`) - F9 Limiter & Advanced HUD
- **`Limiter` in Compact, Summary, Detailed and Advanced:** estimates what limits native FPS and offers a short tip in English or Brazilian Portuguese. It checks recent frame times, the live cap, GPU busy time, CPU and thread load, video memory pressure and shader activity. `Smooth` means recent frames are meeting the target.
- **`Advanced` adds a second column** with CPU and GPU models, driver, submission and GPU wait times, memory, profile, FPS cap, upscaling ratio, Reflex and frame generation. Check the median frame time, frames above 50 ms and the share of time spent meeting 30 and 60 FPS (1% timing tolerance). The HUD refreshes twice per second. On supported single-GPU NVIDIA systems, driver sensors are sampled about once per second while Advanced is visible.
- The cycle is now `Off > Mini LARP > Compact > Summary > Detailed > Advanced`; `LARP_PERF_OVERLAY=advanced` starts on it.
- Keep your existing shader cache. This update does not change the shader translation policy.

### Launcher (`reMono-Launcher.exe`)
- **`Advanced` option** in the F9 HUD mode picker (English and Portuguese) and updated descriptions.
- **First launch:** setup identifies the active package while connecting, downloading, verifying and installing. File-by-file downloads also show the file name.
- **Community link:** the launcher's Fluxer button now opens `https://fluxer.name/vednix`. An old saved default link is migrated; a link you set yourself is kept.
- Bumped to `v1.1.0-pre.8` for clean auto-updater parity with `reMono-v1.1.0-pre.8-win64-update.zip`.

## `v1.1.0-pre.7` (Pre-Release)

### Engine (`reMono.exe`) — Frame-Pacing, 1% Low & D3D12 Submission Wave
- **Coalesced `CopyBatch` Per-Phase Uploads:** Merges `heap_send`, `pieces_send`, and `small_send` into a single open copy command list and one `ExecuteCommandLists` per submission phase, cutting `flush` overhead from `~20–32 µs` down to `~1 µs` and trimming `uploads` by ~35–50%.
- **Scoped Enhanced Buffer Barriers (`card_copy_before` / `card_copy_after`):** Replaces legacy global `NULL` UAV pipeline drains and `SYNC_ALL` flushes on card constant copies with targeted Enhanced Buffer Barriers (`SYNC_ALL_SHADING | SYNC_CLEAR_UAV | SYNC_COPY`), improving GPU overlap and shader stability.
- **Expanded Lock-Free View & Texture Caches (`HeldLately` 128-slot 2-way + `USED_LATELY` 32-slot):** Eliminates recurring `deferred` mutex contention during dense multi-draw passes, reducing command recording CPU by ~15% (`1871 → 1582 ms/s`).
- **Prewarmed Query Chunk Pool (`CHUNK_POOL`) & GPU Detile Pipeline (`detile_gpu::prewarm`):** Reuses up to 32 query chunks off-lock after flight reset and pre-compiles the GPU detile compute pipeline + first scratch arena at startup to prevent first-burst streaming hitches.
- **Zero-Allocation `sendprep` Scratch (`PlanScratch`) & Diagnostics Gating:** Reuses thread-local scratch maps/vectors across submission planning (cutting `plan_check_ms` by ~35%) and gates heavy post-send verification behind the `diagnostics` feature, keeping `min_weight=256` on `> 12T` CPUs for optimal CPU/GPU overlap.
- **Writer Priority Elevation (`list/thin.rs`) & Tighter Mip Slicing (`LARP_REMONO_MIPS_BUDGET=256`):** Elevates active table-rewriting threads cleanly to prevent priority inversion on `thin` descriptor tables and tightens per-submission mip drain slicing (`512 → 256`) to cap streaming spikes.
- **Opt-In Subrender LPT / 4-Way Lighting & Phase-11 Splits (`apps/larp/src/subrender.rs`):** Full `LARP_REMONO_INLINE_TLS` v2 compatibility for 4-way lighting split and dynamic LPT (kept opt-in via `LARP_SUBRENDER_LPT`, `LARP_LIGHTING_SPLIT`, `LARP_P11_SPLIT` while 8C/16T tuning continues, delivering **0 frames > 50 ms**, **`23.71 FPS` 1% low**, **`46.4 ms` max frame**, and **`-247 MB` VRAM** out of the box at `1440p → 4K` DLSS Quality).

### Launcher (`reMono-Launcher.exe`)
- **Downloads name what they install:** progress now reads `Downloading NVIDIA DLSS ... (official archive)`, `Verifying ...`, `Installing ...` instead of a generic message, including in the first-boot wizard.
- **English by default in progress text:** the live download progress no longer overwrites the English screen with Portuguese-only text; `Download cancelled.` is English.
- **Accurate provenance text:** `PROVENANCE.md` and `README.md` now state exactly where the replacement shaders come from instead of describing them as original. The launcher's integrity card is now labelled Game Integrity.
- Bumped to `v1.1.0-pre.7` for clean auto-updater parity with `reMono-v1.1.0-pre.7-win64-update.zip`.

## `v1.1.0-pre.6` (Pre-Release)

### Engine (`reMono.exe`)
- **Larger, Bold `F9` Overlay Typography, `FPS Native AVG Total` & Optically Centered Badges:**
  - Switched metric values to bold `Segoe UI` (~35–45% larger and crisper across 1080p–4K) while preserving the compact card footprint.
  - Added **`FPS Native AVG Total`** in Detailed `F9` mode alongside `FPS Native AVG 60s` so you see both the rolling 60s average and the full gameplay average from second `0` (independent of `F9` toggles).
  - Replaced box-metric pill centering with tight ink bounding-box centering so `NVIDIA` / `AMD` / `INTEL`, `REMONO-X` build badges, and `FG` pills align to the exact pixel horizontally and vertically.
- **Boot Intro & Splash Curtain Reliability (`sunset.rgb`):**
  - Fixed Z-order race where borderless Composed Flip (`monitor_height - 1`) dropped `reMono.Boot` behind the topmost game window (eliminating the initial black screen, disappearing intro artwork before `READY TO PLAY`, and Alt-Tab Z-order flicker).
  - Preloads `sunset.rgb` asynchronously at startup so the animated `reMono` intro appears immediately with zero disk-read stall.

### Launcher (`reMono-Launcher.exe`)
- **100% Native Rust Multi-Phase Shader & PSO Catalog Predictor (Zero Python / Zero Node):**
  - Ported the full 10-phase pipeline catalog predictor (`shaders.rpf` SGD5 + PS09 parser, canonical D3D12 state normalization, and `quad_mask` prediction) natively into Rust inside `reMono-Launcher.exe`.
  - Added newly discovered shader/pipeline patterns (`PS09` exact Mesh-only & Vertex-only passes + `(0,)` Vertex-only transitions) and full standalone clean-install support with zero prior gameplay cache.
  - Instant UI reaction on **Compile** and reliable **Pause (Saves Progress)** at every stage.
- **First-Boot Onboarding Wizard & Hardware-Aware Essential Runtimes:**
  - Fast bounded (`<= 3s`) automatic game directory detection on first launch with one-click confirm or change.
  - Optional one-click essential runtime download tailored to your GPU (`RTX 50`, `RTX 40`, `RTX 20/30`, `GTX`, `AMD`, `Intel Arc`) without forcing unneeded NVIDIA or `MFG-Unlocker` packages.
- **Mods Manager — `VarIable Weather Everywhere` & Individual Per-Mod Configuration Submenu:**
  - Integrated curated support for **`VarIable Weather Everywhere`** (`Adstar123/VarIable-Weather-Everywhere`, GPL-3.0) with automatic conflict prevention (disables internal `LARP_WEATHER_FIX` when installed/enabled).
  - Added a per-mod **`Configure`** submenu inside each installed mod card with comment-preserving `.ini` editing (rich tailored controls for `VarIableWeather.ini` plus a generic `.ini` editor for any mod).
- **Reliable Runtime Download Cancellation & Stale Path Auto-Healing:**
  - Fixed `PC Setup → Runtimes` download cancellation via in-place DOM progress updates and chunked cancellation checks across download, staging, and extraction.
  - Importing saves/settings bundles from another PC now preserves local paths, and stale optional `bindings.ini` / `MFGUnlocker.dll` paths auto-heal on load so Play is never blocked by `"Select an existing .ini file"`.
- **Live Red Missing-Dependency Alerts & Clearer Resolution Labels:**
  - Accurate missing-dependency alerts on Home and **Settings → Upscaling, DLSS 5 & FG** (never falsely demanding `MFG-Unlocker` on RTX 50 or when FG is OFF).
  - Clarified output dropdown labels (`Xbox Series X Output` / `Xbox Series S Output`) and live estimator pill (`Internal W×H → Output W×H`).

## `v1.1.0-pre.5` (First Public Pre-Release)

### Distribution & Auto-Updater
- **Versioned Split Release Packages:** Every release now provides:
  - `reMono-vX.Y.Z-win64-full.zip` (**Full Package for New Users**): self-contained archive with `reMono.exe`, `reMono-Launcher.exe`, required runtime stubs (`WebView2Loader.dll`, `libstdc++-6.dll`, `libgcc_s_seh-1.dll`, `libwinpthread-1.dll`), `sunset.rgb`, `shader-replace/`, and docs — runs cleanly out of the box on any Windows 10/11 PC.
  - `reMono-vX.Y.Z-win64-update.zip` (**Update Package for Auto-Updater / Existing Installs**): lightweight archive containing only modified files.
- **Smart Self-Updating Launcher:** Automatically prefers `-update.zip` packages, verifies `SHA256SUMS.txt`, skips unchanged files, safely swaps locked modules via `.old` rename, and cleans up `.old`/`.new` leftovers on restart.

### Engine (`reMono.exe`)
- **In-Memory CPU & D3D12 Optimizations (`LARP_REMONO_*`):**
  - 15 CPU micro-optimizations (`INLINE_TLS` v2, `NO_CLWB`, `AUDIO_NO_NTSTORE`, `NTSTORE_MEMSET`, `NO_REDUNDANT_MFENCE`, `TTAS_SPINLOCK`, `TEST_BEFORE_LOCK_AND`, `DAG_AVX2_SPARSE`, `INLINE_HELPERS`, `COALESCE_LOCK_BITSET`, `LOCAL_XCHG_MOV`, `SCARLETT_W3`, `SCARLETT_W4`, `SIMD_VIEWFINISH`, `FAST_MATBIND`).
  - 7 D3D12 & anti-stutter optimizations (`DRAW_FAST`, `DRAW_FAST2`, `OBJECT_DIRECT_SLAB`, `BATCH_GPU_DETILE`, `BURST_TEX_PREMAKE`, `MIPS_BUDGET`, `HEAPFEED_FAST`), plus ReBAR Direct Slab acceleration (`LARP_HEAP_DIRECT` + `LARP_OBJECT_DIRECT` + `LARP_REMONO_OBJECT_DIRECT_SLAB`).
  - Moving-shadow compute fixes, DLSS reactive-mask barrier fix, and experimental DLSS 5 Neural Rendering (`dlss-nr` / `dlss-nr-compat`).
- **Redesigned Compact `F9` Performance HUD (Neon Sunset Glass):**
  - Narrow, clean Title-Case layout across Compact, Summary, and Detailed modes with GPU vendor badge (**`NVIDIA`**, **`AMD`**, **`INTEL`**), FG output + colored native FPS readout (`108 FPS (54)`), `CPU: XX% Game | YY% PC`, configurable `GB` / `MB` memory units, and a sleek top-edge **Mini LARP** capsule.
- **Redesigned Compact `F10` Settings Overlay:**
  - Compact ~62% footprint scaling smoothly from 720p to 4K, 15–25× faster zero-lag mouse rasterization, **9 horizontal tabs** including live **`DualSense`** controls (no restart), click-to-open mouse dropdown pickers, and synced EN / PT-BR localization.
- **Boot Splash & Window Polish:**
  - Immediate boot artwork on window creation (eliminating pre-intro black screens), borderless taskbar Z-order fix, 1.2 s post-confirm hold on `"READY TO PLAY"`, and monotonic uppercase shader progress with full counts.

### Launcher (`reMono-Launcher.exe`)
- **Dedicated `reMono Optimizations` Section (`Settings -> reMono Optimizations` + Home shortcut):**
  - **ReBAR Direct Slab Acceleration (`Auto / Force On / Off`):** Auto-enabled on `>= 12 GB VRAM` GPUs with safe fallback on `6–10 GB` cards and non-ReBAR systems.
  - **Simple Mode** 3-card overview + **Advanced Mode** individual toggles for all **22 `LARP_REMONO_*` flags** + 1-click **Restore Defaults**.
- **Neon Sunset Glass Redesign & Saves Manager:**
  - Instant startup (`< 50 ms` first paint), Simple / Advanced modes, auto EN / PT-BR locale detection, 3-tier shader compiler with RAM batch presets, 1-click SHA-256 verified runtimes (including ~745 MB DLSS 5 packages), Series S/X resolution highlights + live `Render: W×H → W×H` estimator, 1-click Ray Tracing selector, inline-renameable checkpoints with dual timestamps, auto-backup on exit (last 20), and safe **`New Save (Reset)`**.

## `reMono 1.0.0` – `1.0.50`
- Initial independent `reMono` runtime and native Tauri v2 Launcher (`v1.0.1` – `v1.0.6`).
- Zero-stutter async shader/PSO compilation (`LARP_ASYNC_BLENDED=1`, LIFO queue, `LARP_PRELOAD_NO_DEPTH`, offline `warm-pipelines --catalog` with RAM batch profiles).
- 4-mode Performance HUD (`F9`), native movement/speed telemetry, and initial in-memory CPU patches.
