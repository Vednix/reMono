# reMono Launcher — Complete User & AI Optimization Guide

This guide documents every tab, setting, hardware preset, diagnostic tool, and recommended tuning rule in **reMono Launcher** (`v1.3.1+`).
It is designed both for **players** who want a clear map of where every option lives and for **AI assistants (ChatGPT)** analyzing a player's diagnostic `.zip` bundle.

---

## 1. Quick Navigation Map (Where Every Setting Lives)

Press **`Ctrl+F`** (or **`Ctrl+K`**) anywhere in reMono Launcher to open Spotlight Quick Search and jump directly to any option.
Use the top-right **`Simple / Advanced`** switch to toggle between everyday graphics controls (`Simple`) and internal engine `[untested]` / per-flag tuning (`Advanced`).

| Launcher Tab | Sub-tab / Section | What You Can Configure Here |
|---|---|---|
| **Home (`Início`)** | **1-Click Presets & Custom Slots (1–5)** | **Recommended for Your PC (Auto Hardware)** (confirmation preview with optional Frame Generation toggle), **Series X Quality (60 FPS)**, **Max Fidelity · PS5 Pro + RT + Ray Recon**, **More FPS · Series S (720p / 1080p)**, plus **5 Custom Quick-Save Profile Slots** (`custom-profiles.json`) to save/name/load your own complete Launcher + `settings.ini` presets in 1 click |
| **Home (`Início`)** | **Estimated VRAM Bar** | Real-time VRAM estimate vs. your GPU's usable Windows DXGI ceiling |
| **Home (`Início`)** | **Quick Settings** | Console Profile (`Series X` / `PS5 Pro` / `Series S`), Output Resolution, **Display Mode** (`Default` / `Borderless Direct Flip` / `Windowed`), Upscaler & Quality, Ray Tracing preset + **Toksvig Anti-Shimmer (`LARP_RR_TOKSVIG`, ON at `1.0` by default)**, World Draw/Traffic/Crowd %, **Reflections / Mirrors / Sun & Local Shadows / GI / RT Shadows**, **Post-Processing & Upscaler Model** (`Depth of Field`, `Heat Haze`, live **`DLSS Preset`**), **Texture Detail (VRAM)**, **NVIDIA Reflex**, DLSS 5 Neural Rendering, Frame Generation (**DLSS / FSR / live Intel XeSS 3.0.2 FG**), FPS Cap, Shader Preload |
| **Settings (`Configurações`)** | **Main (`Principais`)** | Console Profile (`Series X` / `PS5 Pro` / `Series S`), Output Resolution (`LARP_RESOLUTION`), Display Mode (`Borderless` / `Windowed`), HDR10, FPS Cap (`20 / 30 / 40 / 60 / 90 / 120`), VSync / Allow Tearing (VRR) / Ultrawide, Ray Tracing (`RT Off / RT Light / RT Console / RT + Ray Recon`), Draw Distance (`20%–125%`), Traffic & Crowd Density (`0%–125%`), Texture Detail (`Full`, `1 level down`, `2 levels down`), 1st-Person Camera & FOV, Camera Post-Effects |
| **Settings (`Configurações`)** | **Upscaling, DLSS 5 & FG** | Upscaler (`Auto / Off / DLSS / FSR / XeSS`), Upscaler Mode (`Native / Ultra Quality / Quality / Balanced / Performance / Ultra Performance`), DLSS Preset (`M / K / ...`), Sharpening (`RCAS / CAS`), DLSS Ray Reconstruction, NVIDIA Reflex (`Off / On / Boost`), Neural Rendering (DLSS 5), Frame Generation (`Off / 2x / 3x / 4x`), Frame Generator (`DLSS / FSR / XeSS`), **Low-VRAM Frame Generation Mode (4 GB) (`Modo Frame Generation para 4 GB VRAM` · `LARP_LOW_VRAM_FG`)**, Built-in MFG-Unlocker |
| **Settings (`Configurações`)** | **reMono Optimizations** | **ReBAR Direct Slab (`Auto / Force On / Off`)**, CPU & D3D12 in-memory micro-optimizations (`LARP_OPT_VIEW_MIRROR`, `LARP_OPT_USER_EVENTS`, `LARP_LARGE_PAGES`, `LARP_THIN_TAIL_BOOST`, etc. — per-flag toggles visible in **Advanced Mode**) |
| **Settings (`Configurações`)** | **Performance, HUD & Logs** | Shader PSO Preload (`Off / Essential / Auto / Full / Max`), Lazy Pipelines (`Off` recommended after compiling shaders), Process Priority (`Normal` safest — avoid raising with Frame Generation), F9 HUD Mode/Corner/Memory Unit/Graph Style, Async Audio DSP, **Save / Restore My Config**, **Factory Defaults**, Lightweight Gameplay Logs (7-day auto-cleanup) |
| **Settings (`Configurações`)** | **Advanced & Paths** | D3D12 Queue flags, Subrender Workers (`5–8`), Manual Stream / VRAM / RAM Target overrides, Mesh Emulation ring override, Game / Executable / Data / Cache / `shader-replace` Paths, and internal `[untested]` engine options (**Advanced Mode only**) |
| **Controls (`Controles`)** | Keybinds & DualSense | Rebind keyboard/mouse controls, DualSense Adaptive Triggers, Haptics, Lightbar, and Touchpad |
| **Saves** | Backups & Transfer | 1-click Checkpoints, **Pin / Favorite saves to top** (protected from auto-pruning, with `★ Pinned` filter), automatic exit backups (with settings/keybinds), Export/Import `.zip` |
| **Mods** | Mod Manager | Install/update community mods, toggle active mods, edit per-mod `.ini` configuration |
| **Benchmarks (`Benchmarks & Diagnósticos`)** | Last Session (`.ftbin`) | Automatic zero-overhead per-frame graph (Mean, P5–P95 band, hitches `>= 50 ms`), AVG / 1% Low / 0.1% Low, VRAM & pipeline pills |
| **Benchmarks (`Benchmarks & Diagnósticos`)** | Local Advisor + AI Export | Automatic offline hardware diagnosis + **Copy Prompt for ChatGPT** + **Export Logs (.zip)** |
| **Benchmarks (`Benchmarks & Diagnósticos`)** | PresentMon & Reference 4K | Timed 65s PresentMon ETW capture on any profile, Reference 4K comparison preset (with automatic backup/restore), and **Play with Diagnostics** |
| **Shaders & Updates** | Compilation & Updater | Persisted **Ultra-Fast (~10k · New Default, ~2–6 min + silent background drain)** / **Quick (2 phases)** / **Recommended (6 phases)** / **Complete (10 phases)** 3-step shader preparation (`Step 1/3 Translate → Step 2/3 Warm GPU → Step 3/3 Finalize & Clean`, Windows Taskbar progress, instant clean exit), **Orphan Blob Detector & 1-Click Clean**, automatic full purge of legacy DXIL/blobs on translator/driver upgrades (preserving `drawn-pipelines.txt`, `quad-pipelines.txt`, saves, and settings), Stable / Beta channel, and 1-click **Switch / Rollback Version** |
| **PC Setup** | Health & Runtimes | System readiness checks (**Large Pages** with 1-click SID-safe grant, SMBIOS **Dual-Channel & XMP/DOCP/EXPO RAM**, **NVMe/SSD/HDD/USB Storage**, 1-click **Power Plan**, **Windows Energy Saver** detection even on AC power with 1-click Power Settings jump, **VBS/HVCI**, automatic `shader-replace/` hygiene, overlay check) + 1-click installer for DLSS, DLSS-D (Ray Reconstruction), Streamline FG, **Intel XeSS 3.0.2 (SR + FG + XeLL)**, FSR, PresentMon |

---

## 2. In-Game Shortcuts (`F9` / `F10`)

- **`F9`**: Cycles the live performance HUD (`Off → Mini → Compact → Summary → Detailed → Advanced`).
  - Check **Limiter** (`Smooth`, `GPU`, `CPU`, `VRAM`, `FG / VSync Cap`, plus **red critical alerts** added in `v1.2.15`: `GPU THROTTLE`, `CPU THROTTLE`, `RAM FULL (Pagefile)`, `VRAM SPILL (PCIe)`, `BATTERY MODE` / `POWER SAVER`, `PCIe xN (max x16)`, `GPU POWER`, and `BG CPU`), **Min / Max (60s)** + **`Min / Max FG (60s)`** side-by-side (`v1.2.26+`), **VRAM Used / Budget**, **Shared VRAM**, **1% Low**, and **Frames > 50 ms**.
  - In **Advanced** mode (`v1.2.24+`), the `HARDWARE` section shows **CPU Clock** (real live MHz; turns red on sustained thermal/power throttling below base clock even without external tools), live **CPU Temp** (automatically read via zero-driver Shared Memory chain **`HWiNFO64 → MSI Afterburner (MAHMSharedMemory) → Core Temp`** — zero Ring-0 driver, no fake ACPI readings), **Power Plan** (when on Battery or Power Saver), **GPU Temp / Clock / Power / PCIe Link**, **Clock limit** (software power limit gated at `>= 90%` TDP draw to prevent transient false alarms), **PC RAM**, and **Commit Charge** — while **`CONFIGURATION`** displays the active profile (**`PS5 Pro`** / `Series X` / `Series S` + FPS cap), `Upscaling`, `Ray Tracing` (with `Ray Recon` + `Toksvig`), `DLSS 5 Neural`, `Frame Gen` (DLSS / FSR / live XeSS 3.0.2), `Reflex`, `Textures`, `Draw / Traf / Crowd`, `Refl / Mir / GI`, `Shadows (S/L/RT)`, and `Engine / RAM` (**`ReBAR Direct`**, `Preload`, `Lazy`, `4GB FG`), all live-synced with `F10` at **0% FPS cost**.
- **`F10`**: Opens the in-game Graphics & Controls menu (`Quick` and `Advanced` modes).
  - Changes marked **Live** apply immediately; changes marked **Restart** take effect on next launch.
- **`F7` / `[` `]` / `Alt + Enter`** (`v1.2.24+`): Toggle First-Person Camera, adjust live mouse aim sensitivity, and switch Borderless Fullscreen (Direct Flip) / Windowed — each displays a persistent (~3.5 s) top-center **Neon Sunset Glass** confirmation pill on both enable and disable. Legacy diagnostic keys (`F5`, `F6`, `F8`) are disabled by default (`LARP_DEBUG_HOTKEYS=1` to re-enable).
  - On **4 GB GPUs (`v1.2.16+`)**, simply enabling **FSR Frame Generation (`2x`)** in Settings or `F10` (and restarting if toggling from Off) **automatically activates Low-VRAM FG headroom before world load** (`Copies <= 384 MiB`, `Geometry <= 192 MiB`, `Streamed <= 224 MiB`, 6 FG copy slots, 4K UI downsample — shown as an **`Auto-active (4 GB)`** badge in Settings → Upscaling), keeping total VRAM comfortably below the ~3.0–3.25 GiB DXGI ceiling (`+340–470 MiB` free, `over_budget = 0`) without needing to separately flip `LARP_LOW_VRAM_FG`. Turn **NVIDIA Reflex = `On`** on NVIDIA GPUs (enabled by default in `Auto-Hardware` since `v1.2.16`, `0 MiB` VRAM) to eliminate queued-frame mouse latency!

---

## 3. Recommended Hardware Tiers & Tuning Rules

### Hardware Feature Minimums (DirectX 12)
- **Mesh Shaders (DX12 Tier 1 + SM 6.6) & GPU-Packed Emulation (`v1.2.10`–`v1.2.16`):** Native hardware Mesh Shaders are supported on **NVIDIA GTX 1650/1660 (Turing) / RTX 20–50**, **AMD RX 6000/7000/9000 (RDNA 2+)**, and **Intel Arc**. Older GPUs without hardware Mesh Shaders (**NVIDIA GTX 1000 Pascal**, **AMD RX 5000 RDNA 1**) are automatically supported via built-in single-argument GPU-packed DirectX 12 compute Mesh Shader emulation (`LARP_MESH_EMU`, 256-draw waves, `3 × 64 MiB = 192 MiB` ping-pong ring on 6 GB & 8 GB with gradual 30 s overflow decay, plus 3-heap tiled AliasPool on ResourceHeapTier 1 Pascal).
- **Resizable BAR / SAM (BIOS):** Supported on **NVIDIA RTX 3000+**, **AMD RX 6000+**, and **Intel Arc** (critical on Intel Arc; optional on 8 GB GPUs; recommended on 12 GB+ GPUs). GTX 10/16, RTX 20, and RX 5000 do not support ReBAR.
- **Frame Generation Limits:** FSR `3.1.6` Frame Generation physically caps at **`2x`** (`3x` / `4x` require DLSS Multi-Frame Generation on RTX 50-series or MFG-Unlocker).

### System RAM Requirements
- **8 GB RAM:** **Not playable.** Windows 11 + the engine require ~11–12 GB minimum; 8 GB causes severe disk paging stalls and crashes. Upgrade to **16 GB+** RAM.
- **16 GB RAM:** Playable and stable (`v1.2.17+` automatically uses a `10 ms` `mimalloc` purge delay on `<= 20 GiB` systems without Large Pages, and `v1.2.18+` adds a `96 MiB` `inflate_cache` working-set cap plus automatic `LARP_RAM_RELIEF` background cache/allocator purging when free RAM drops `< 1.5 GiB` or commit reaches `>= 88–94%`). Keep **Shader Preload = `Essential` (`drawn`)** (~200 MB RAM with automatic 2 GiB free-RAM cutoff — avoid `Off`, which causes world-entry stalls and pop-in), close heavy browsers, and use **Series S** on GPUs under 12 GB.
- **24–32 GB+ RAM:** Optimal. Grant **Large Pages (`SeLockMemoryPrivilege`)** in **PC Setup** (1-click, takes effect after next sign-in/reboot) for extra CPU TLB efficiency. Use **Shader Preload = `Essential` (`drawn`)** on `<= 8 GB` VRAM GPUs, **`Auto`** on `>= 10 GB` VRAM + 24–32 GB RAM, or **`Full` (`all`)** on `>= 10 GB` VRAM + 32–64 GB RAM.

### Built-In `v1.3.0`–`v1.3.1` Shader Engine 2.0 & Engine Enhancements (Always On, Zero Tuning Needed)
- **Shader Engine 2.0 (`v1.3.0`, `translator-id: 6cadb3d8a3153d27e441bc0eaa9df634` — preserved across `v1.3.x`, zero second rebuild):** Modernized DXIL translator with root CBV promotion (`LARP_PROMO_CBV` + per-list `PromoCbvCache` `LARP_PROMO_CBV_CACHE`), 16-byte vector loads (`field_rows`), heap raw buffer views (`heap_views`), zero-safe fused multiplies (`host_multiplies`), shared address limits (`roomy_addresses`), and parallel shadow-classifier clears — speeding up hot GPU pixel/compute passes by **`-12%` to `-37%`** and lifting 4K PS5 Pro RT+RR 1% Low by **`+10.9%`** (plus **`+3.8%` native FPS / `+5.6%` 1% Low** at 1440p Series X RT) with a single automatic cache upgrade that purges obsolete `v1.2.x` DXIL/blobs while keeping `drawn-pipelines.txt`, `quad-pipelines.txt`, saves, and settings intact.
- **CPU, Present-Path & Visual Refinements (`v1.3.1`, `0` shader rebuild):** Adds `+2.29%` native FPS / `+3.02%` 1% Low (`-2.00%` CPU/frame) at 1440p Series X RT via buffer-view `readable()` short-circuiting (`LARP_FAST_READABLE`), cached active RT position checks (`LARP_FAST_RT_POS_CACHE`), non-blocking Lighting Part C subrender scheduling, **1-pass combined scene+UI present blit** (`LARP_ONE_PASS_BLIT`, eliminating a full-screen copy + barrier per frame), **30 FPS hair palette capture** (`LARP_HAIR_AT_RECORD`), and **distant night window barrier** (`LARP_DISTANT_WINDOWS_BARRIER`).
- **NVAPI `op98` Native RT Vertex Fetch (`v1.3.0`, NVIDIA DXR GPUs):** Reads BLAS triangle vertices directly via `shader-replace/nvapi/*.dxil` with a 0-ULP boot self-test, saving **`~180–215 MB` of Ray Tracing VRAM** at `0%` CPU overhead (`LARP_NVAPI_OP98=0` opt-out).
- **Clear `Loading` vs `Compiling` Pipeline Pill & Silent Deferred Drain (`v1.3.0`):** In-game top-center notifications distinguish **Cyan `Loading Pipelines`** (fast disk cache read) from **Amber `Compiling Pipelines`** (active GPU compilation), while Ultra-Fast (`~8k–10k`) background warming trickles silently on the last 2 logical cores.
- **AMD RDNA 1 / 2 / 3 / 4 Compatibility (`v1.2.18`–`v1.3.0`):** Combines RDNA 1 negated-branch canonicalization (`+canon-br` — fixes outdoor sunlight, `16×16` flashing blocks, and window flicker on RX 5700) with RDNA 2/3 `waveReadLaneFirst` + `nonUniformIndex` preservation, coherent UAV flags, 1M descriptor heap support (preventing `0x887A0006` GPU page faults), `amd_strict_fp` NaN safety, FSR `3.1.x` default on non-RDNA4, and persistent per-driver `faulted-pipelines.txt`.
- **Host RAM, Save & Input Reliability (`v1.2.18`):** Automatic background host RAM/commit relief (`LARP_RAM_RELIEF`) on 16 GB systems, session-only Windows 5×-Shift Sticky Keys popup suppression (`LARP_ALLOW_STICKY_KEYS=1` opts out; preserves active accessibility Sticky Keys), atomic save transient lock-retry (`LARP_SAVE_RETRY_MS`, up to `1000 ms`) against antivirus/sync handles, and Launcher active-session save-race protection.
- **VRAM Efficiency (`v1.2.17`–`v1.3.0`):** `1536`-byte sub-allocated `4 MiB` copy slabs (`LARP_DIRECT_SLAB`, ReBAR CPU-mapped + non-ReBAR GPU-zeroed `DEFAULT` slabs), adaptive `16/32/64 MiB` texture blocks, bounded `5 ms` mip drain & `2 ms` compaction, dynamic VRAM-following streaming pool, age-gated proactive `remono-vram-trim` (`LARP_VRAM_TRIM` + `LARP_VRAM_TRIM_AGE`), and headroom-aware 6–8 GB streaming (`LARP_DETILE_HEADROOM_ARENAS`, `LARP_KEPT_ADAPTIVE_8GB`, `LARP_REMONO_EARLY_MAKERS`) cut `Title Memory Copies`, heap slack (`-84%`), texture eviction churn, and CPU detile overhead across 4 GB, 6 GB, 8 GB, and 16 GB GPUs.
- **Visual Quality (`v1.2.17`–`v1.3.0`):** Fixed interior **bathroom mirror reflections** (`mirror_cbv=true`), preserved **underwater glass** (`LARP_WATER_GLASS`), upgraded indoor **specular disocclusion GI** (`34fb51b8a0312e82.compute.dxil`) to smooth sunlit wooden floors even with Ray Reconstruction OFF, refined **plane-aware Toksvig roughness broadening** (`LARP_RR_TOKSVIG`) + finite/non-negative `albedo`/`specular` sanitization when Ray Reconstruction is ON, and added optional **Night Windows** (`LARP_NIGHT_WINDOWS=1`).
- **CPU Throughput (`v1.2.17`–`v1.3.0`):** Native AVX2+FMA / AVX-512 **software occlusion rasterization** (`LARP_OCCLUSION_RECOMP`), 44 `CAS → LOCK ADD/XADD` patches, lock-free per-thread PSO L1 cache, 64-way sharded table locks, `StageExtras` + `PromoCbvCache` + persistent descriptor prefetching, fast Padé `tanf`, AVX2 sparse scanning, and paced 256-reset command-allocator retirement.

### GPU & VRAM Tiers (`Auto-Hardware` v1.3.1)
| GPU Tier | Profile | Output Resolution | Upscaler & Mode | Textures | World (`Draw / Traffic / Crowd`) | RT | ReBAR Direct | Preload | Frame Gen / Reflex |
|---|---|---|---|---|---|---|---|---|---|
| **4 GB Native Mesh** (e.g., GTX 1650 Turing) | **Series S** | `1280×720` | **FSR Quality** (`848×480` internal) | `1 level down` (`-1`) | **`50% / 40% / 40%`** (mission-safe) | Auto **Off** (SM 6.6 Non-RT) | **Off** | **`Essential`** (`drawn`) | Off (30 FPS + **Reflex Off**, Latency 2) or **FSR 2× (Auto Low-VRAM FG + Reflex On)** |
| **4 GB Legacy Non-Mesh** (e.g., GTX 1050 Ti / RX 570 4GB) | **Series S** | `1280×720` | **FSR Performance** (`640×368` internal) | `2 levels down` (`-2`) | `70% / 50% / 50%` (mission-safe) | Auto **Off** (Mesh Emu EWMA) | **Off** | **`Essential`** (`drawn`) | Off (30 FPS + **Reflex Off**, Latency 2) or **FSR 2× (Auto Low-VRAM FG + Reflex On)** |
| **6 GB Entry** (e.g., GTX 1060 6GB) | **Series S** | `1280×720` | **FSR Quality** (`848×480` internal) | `1 level down` (`-1`) | **`50% / 40% / 40%`** (mission-safe) | Auto **Off** (`192 MiB` EWMA Mesh Emu + Tier-1 AliasPool) | **Off** | **`Essential`** (`drawn`) | Off (30 FPS + **Reflex Off**, Latency 2) or FSR 2× (**Reflex On**) |
| **8 GB Mid** (e.g., RX 5700, RTX 4060, RTX 5060, RX 6600) | **Series S** | `1920×1080` (or native if `< 1080p`) | **DLSS / FSR Quality** | `1 level down` (RT) / `Full` (Non-RT) | `100%` (or `85/70/70%` on 6C + RT) | **RT Console** (RTX/RDNA2+) or Auto **Off** (RX 5700) | **Off** (never force On under 12 GB) | `Essential` | Off or `2x` (check VRAM headroom) |
| **10–12 GB VRAM** (e.g., RTX 3060 12GB, RTX 4070, RX 6700 XT) | **Series X** (12 GB) or **Series S** (10 GB) | `2560×1440` (or native) | **DLSS / FSR Quality** | `Full` | `100% / 100% / 100%` | **RT Console** (+ optional `Ray Recon` on RTX) | `Auto` (On >= 12 GB with BIOS ReBAR) | `Auto` | `2x` optional |
| **16 GB+ VRAM** (e.g., RTX 4070 Ti Super, RTX 5070 Ti, RTX 5080, RX 7800 XT+) | **Series X** / **PS5 Pro** | Native (`1440p` / `4K`) | **DLSS / FSR Quality** | `Full` | `100% / 100% / 100%` | **RT Console** (Auto) or **RT + Ray Recon** (cleanest glossy floor reflections, `~-7%` FPS) | `Auto` (ensure BIOS ReBAR is On) | `Auto` / `Full` | `2x–4x` optional |

---

## 4. Diagnostic Rules for AI Assistants (ChatGPT)

When a user pastes the reMono diagnostic prompt and attaches their `reMono-logs-*.zip`, follow these verified engineering rules:

1. **VRAM Paging Cliff (`Peak VRAM >= DXGI Budget` or `Shared VRAM > 1.5 GB` on >= 6 GB GPU):**
   - First check if **`ReBAR Direct Slab`** is forced `On` on a GPU with `< 12 GB` VRAM → instruct user to go to **Settings → reMono Optimizations → ReBAR Direct Slab → `Auto` or `Off`**.
   - Switch **Profile** to **Series S** (**Settings → Main → Console Profile**).
   - Lower **Texture Detail** to `1 level down` or `2 levels down` (**Settings → Main → Texture Detail**).
   - Lower **Output Resolution** or change **Upscaler Mode** from `Native/Quality` to `Balanced/Performance` (**Settings → Upscaling**).
   - On **4 GB GPUs (`v1.2.14+`)**: with FG OFF, hot `Copies` (`~630 MiB`), up to `224 MiB` of `Geometry`, and up to `416 MiB` (`< 90%` budget) of `Streamed` stay in fast local VRAM (`L1`) while overflow spills cleanly to `L0` (`~2.9–3.1 GiB` local, `at_budget = 0`). When `frame_generation != off` is requested (e.g. FSR `2x`), prospective Low-VRAM FG headroom activates **automatically** before world load (`~2.59 / 3.25 GiB`, `+658 MiB` free, `level = 0`).
2. **Non-RT / GTX / Pre-DXR 1.1 GPUs (`RT=false` / `DLSS=false`):**
   - Never recommend `DLSS`, `DLSS Ray Reconstruction`, or `DLSS Frame Generation` on GTX 10/16 or AMD/Intel GPUs.
   - Recommend **FSR** for Upscaling (faster than XeSS DP4a on GTX 10-series Pascal) and (optionally) **FSR 2×** for Frame Generation.
   - Confirm that Ray Tracing is automatically locked to **Off (SM 6.6 Non-RT)** — no manual shader tweaks needed.
3. **CPU Bottleneck / Low 1% Low with GPU < 90% (`<= 6 cores` or `<= 8 threads`, or CPU Thermal/RAM Bottleneck):**
   - Check the **`F9` Limiter** and **Advanced → `CPU Clock` / `CPU Temp` / `Power Plan` / `BG CPU`** (`v1.2.15+`) first: red `CPU THROTTLE`, `POWER SAVER`, `BG CPU`, or `PCIe` alerts pinpoint thermal throttling (`95–100 °C`), power-plan caps, background CPU hogs, or degraded PCIe lanes immediately. Single-Channel RAM or disabled XMP/DOCP/EXPO also drastically cuts FPS on low-L3 CPUs (e.g., Ryzen 5 4500 / 5600G / 5700).
   - Keep **Lazy Pipelines = `Off`** after compiling shaders (**Settings → Performance, HUD & Logs**).
   - Keep **NVIDIA Reflex = `On`** on NVIDIA GPUs (including GTX 10/16 via native NVAPI driver sleep — `0 MiB` VRAM cost, cuts 1–2 frames of mouse latency; leave `Off` on AMD/Intel).
   - Lower **Draw Distance** (`50–80%`) and **Traffic / Crowd Density** (`40–75%`) in **Settings → Main** (100% safe for story missions).
   - Ensure **Shaders & Updates** compiled at least the **Recommended** tier so gameplay does not stall compiling PSOs.
4. **Hitches (`>= 50 ms` / `>= 100 ms`) & RAM Pressure:**
   - If RAM `<= 10 GB`: inform the user that **16 GB RAM is the minimum** for playable performance on Windows.
   - If RAM `<= 16 GB` or VRAM `<= 8 GB` and `Preload = Full/Max`: switch to **Settings → Performance, HUD & Logs → Shader Preload → `Essential` (`drawn`)**.
   - If `MeshShaders=false`: verify built-in GPU-packed Mesh Shader emulation is active (`192 MiB` `3×64` ring on 6 GB & 8 GB) and keep `Output Resolution` capped at `720p` (GTX 1060) or `1080p` (RX 5700).
   - If `BIOS ReBAR = Disabled` on an **Intel Arc** or `12 GB+` RTX 30+/RX 6000+ GPU: recommend enabling **Above 4G Decoding + Resizable BAR** in motherboard BIOS (do NOT recommend BIOS ReBAR on GTX 10/16, RTX 20, or RX 5000).
   - Keep **Process Priority = `Normal`** whenever Frame Generation is active.
5. **Valid Exact Settings Values (`settings.ini`):**
   - `upscaler`: `off`, `dlss`, `fsr`, `xess`
   - `upscaler_mode`: `native`, `ultra quality`, `quality`, `balanced`, `performance`, `ultra performance`
   - `texture_detail`: `full`, `1 level down`, `2 levels down`
   - `draw_scale`: `20%`..`100%` (5%–10% steps), `125%`
   - `traffic_density` / `crowd_density`: `0%`, `10%`, `25%`, `40%`, `50%`, `65%`, `75%`, `85%`, `100%`, `125%`
   - `frame_rate`: `20`, `30`, `40`, `60`, `90`, `120`
   - `frame_generation`: `off`, `2x`, `3x`, `4x` | `frame_generator`: `dlss`, `fsr`, `xess`
