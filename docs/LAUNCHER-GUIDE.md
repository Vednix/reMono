# reMono Launcher — Complete User & AI Optimization Guide

This guide documents every tab, setting, hardware preset, diagnostic tool, and recommended tuning rule in **reMono Launcher** (`v1.2.6+`).
It is designed both for **players** who want a clear map of where every option lives and for **AI assistants (ChatGPT)** analyzing a player's diagnostic `.zip` bundle.

---

## 1. Quick Navigation Map (Where Every Setting Lives)

Press **`Ctrl+F`** (or **`Ctrl+K`**) anywhere in reMono Launcher to open Spotlight Quick Search and jump directly to any option.
Use the top-right **`Simple / Advanced`** switch to toggle between everyday graphics controls (`Simple`) and internal engine `[untested]` / per-flag tuning (`Advanced`).

| Launcher Tab | Sub-tab / Section | What You Can Configure Here |
|---|---|---|
| **Home (`Início`)** | **1-Click Presets** | **Recommended for Your PC (Auto Hardware)** (opens a confirmation preview before applying), **Series X Quality (60 FPS)**, **More FPS · Series S (1080p)** |
| **Home (`Início`)** | **Estimated VRAM Bar** | Real-time VRAM estimate vs. your GPU's usable Windows DXGI ceiling |
| **Home (`Início`)** | **Quick Settings** | Console Profile (`Series X` / `Series S`), Output Resolution, Upscaler & Quality, Ray Tracing preset, World Draw/Traffic/Crowd %, DLSS 5 Neural Rendering, Frame Generation, FPS Cap, Shader Preload |
| **Settings (`Configurações`)** | **Main (`Principais`)** | Console Profile, Output Resolution (`LARP_RESOLUTION`), Display Mode (`Borderless` / `Windowed`), HDR10, FPS Cap (`20 / 30 / 40 / 60`), VSync / Allow Tearing (VRR) / Ultrawide, Ray Tracing, Draw Distance (`20%–125%`), Traffic & Crowd Density (`0%–125%`), Texture Detail (`Full`, `1 level down`, `2 levels down`), 1st-Person Camera & FOV, Camera Post-Effects |
| **Settings (`Configurações`)** | **Upscaling, DLSS 5 & FG** | Upscaler (`Auto / Off / DLSS / FSR / XeSS`), Upscaler Mode (`Native / Ultra Quality / Quality / Balanced / Performance / Ultra Performance`), DLSS Preset (`M / K / ...`), Sharpening (`RCAS / CAS`), DLSS Ray Reconstruction, NVIDIA Reflex (`Off / On / Boost`), Neural Rendering (DLSS 5), Frame Generation (`Off / 2x / 3x / 4x`), Frame Generator (`DLSS / FSR / XeSS`), **Low-VRAM Frame Generation Mode (`LARP_LOW_VRAM_FG`)**, Built-in MFG-Unlocker |
| **Settings (`Configurações`)** | **reMono Optimizations** | **ReBAR Direct Slab (`Auto / Force On / Off`)**, CPU & D3D12 in-memory micro-optimizations (per-flag toggles visible in **Advanced Mode**) |
| **Settings (`Configurações`)** | **Performance, HUD & Logs** | Shader PSO Preload (`Off / Essential / Auto / Full / Max`), Lazy Pipelines (`Off` recommended after compiling shaders), Process Priority (`Normal` safest — avoid raising with Frame Generation), F9 HUD Mode/Corner/Memory Unit/Graph Style, Async Audio DSP, **Save / Restore My Config**, **Factory Defaults**, Lightweight Gameplay Logs (7-day auto-cleanup) |
| **Settings (`Configurações`)** | **Advanced & Paths** | D3D12 Queue flags, Subrender Workers (`5–8`), Manual Stream / VRAM / RAM Target overrides, Game / Executable / Data / Cache / `shader-replace` Paths, and internal `[untested]` engine options (**Advanced Mode only**) |
| **Controls (`Controles`)** | Keybinds & DualSense | Rebind keyboard/mouse controls, DualSense Adaptive Triggers, Haptics, Lightbar, and Touchpad |
| **Saves** | Backups & Transfer | 1-click Checkpoints, automatic exit backups (with settings/keybinds), Export/Import `.zip` |
| **Mods** | Mod Manager | Install/update community mods, toggle active mods, edit per-mod `.ini` configuration |
| **Benchmarks (`Benchmarks & Diagnósticos`)** | Last Session (`.ftbin`) | Automatic zero-overhead per-frame graph (Mean, P5–P95 band, hitches `>= 50 ms`), AVG / 1% Low / 0.1% Low, VRAM & pipeline pills |
| **Benchmarks (`Benchmarks & Diagnósticos`)** | Local Advisor + AI Export | Automatic offline hardware diagnosis + **Copy Prompt for ChatGPT** + **Export Logs (.zip)** |
| **Benchmarks (`Benchmarks & Diagnósticos`)** | PresentMon & Reference 4K | Timed 65s PresentMon ETW capture on any profile, Reference 4K comparison preset (with automatic backup/restore), and **Play with Diagnostics** |
| **Shaders & Updates** | Compilation & Updater | Quick / Recommended / Complete shader preparation (Windows Taskbar progress), 1-click shader refresh, Stable / Beta channel, and 1-click **Switch / Rollback Version** |
| **PC Setup** | Health & Runtimes | System readiness checks + 1-click installer for DLSS, DLSS-D (Ray Reconstruction), Streamline FG, XeSS, FSR, PresentMon |

---

## 2. In-Game Shortcuts (`F9` / `F10`)

- **`F9`**: Cycles the live performance HUD (`Off → Mini → Compact → Summary → Detailed → Advanced`).
  - Check **Limiter** (`GPU`, `CPU`, `VRAM`, `Cap`), **VRAM Used / Budget**, **Shared VRAM**, **1% Low**, and **Frames > 50 ms**.
- **`F10`**: Opens the in-game Graphics & Controls menu (`Quick` and `Advanced` modes).
  - Changes marked **Live** apply immediately; changes marked **Restart** take effect on next launch.
  - On **4 GB GPUs**, enable **Low-VRAM Frame Generation Mode (`LARP_LOW_VRAM_FG`)** in the Launcher before launching so `Copies` and UI overlay headroom (~325+ MiB) are reserved before the world loads, allowing FSR Frame Generation (`2x`) to run without VRAM overflows.

---

## 3. Recommended Hardware Tiers & Tuning Rules

### Hardware Feature Minimums (DirectX 12)
- **Mesh Shaders (DX12 Tier 1 + SM 6.6) & Emulation (`v1.2.3+`):** Native hardware Mesh Shaders are supported on **NVIDIA GTX 1650/1660 (Turing) / RTX 20–50**, **AMD RX 6000/7000/9000 (RDNA 2+)**, and **Intel Arc**. Older GPUs without hardware Mesh Shaders (**NVIDIA GTX 1000 Pascal**, **AMD RX 5000 RDNA 1**) are automatically supported via built-in DirectX 12 compute Mesh Shader emulation (`LARP_MESH_EMU`, `128 MiB` ring on 6 GB / `192 MiB` on 8 GB).
- **Resizable BAR / SAM (BIOS):** Supported on **NVIDIA RTX 3000+**, **AMD RX 6000+**, and **Intel Arc** (critical on Intel Arc; optional on 8 GB GPUs; recommended on 12 GB+ GPUs). GTX 10/16, RTX 20, and RX 5000 do not support ReBAR.

### System RAM Requirements
- **8 GB RAM:** **Not playable.** Windows 11 + the engine require ~11–12 GB minimum; 8 GB causes severe disk paging stalls and crashes. Upgrade to **16 GB+** RAM.
- **16 GB RAM:** Playable and stable. Keep **Shader Preload = `Essential` (`drawn`)** (or `Off`), close heavy browsers, and use **Series S** on GPUs under 12 GB.
- **24–32 GB+ RAM:** Optimal. Use **Shader Preload = `Essential` (`drawn`)** on `<= 8 GB` VRAM GPUs, **`Auto`** on `>= 10 GB` VRAM + 24–32 GB RAM, or **`Full` (`all`)** on `>= 10 GB` VRAM + 32–64 GB RAM.

### GPU & VRAM Tiers
| GPU Tier | Profile | Output Resolution | Upscaler & Mode | Textures | World (`Draw / Traffic / Crowd`) | RT | ReBAR Direct | Preload | Frame Gen |
|---|---|---|---|---|---|---|---|---|---|
| **4 GB / Non-RT** (e.g., GTX 1650) | **Series S** | `1280×720` | **FSR Performance** (`640×368` internal) | `2 levels down` | `70% / 50% / 50%` (mission-safe) | Auto **Off** (SM 6.6 Non-RT shaders) | **Off** | `Essential` | Off (30 FPS cap) or **FSR 2× + Low-VRAM FG** |
| **6 GB Entry** (e.g., GTX 1060 6GB) | **Series S** | `1280×720` | **FSR Quality** (`848×480` internal) | `1 level down` | `80% / 65% / 65%` | Auto **Off** (Mesh Emu `128 MiB` ring) | **Off** | `Essential` | Off (30 FPS cap) |
| **8 GB Mid** (e.g., RX 5700, RTX 4060, RTX 5060, RX 6600) | **Series S** | `1920×1080` (or native if `< 1080p`) | **DLSS / FSR Quality** | `1 level down` (RT) / `Full` (Non-RT) | `100%` (or `85/70/70%` on 6C + RT) | **RT Console** (RTX/RDNA2+) or Auto **Off** (RX 5700) | **Off** (never force On under 12 GB) | `Essential` | Off or `2x` (check VRAM headroom) |
| **10–12 GB VRAM** (e.g., RTX 3060 12GB, RTX 4070, RX 6700 XT) | **Series X** (12 GB) or **Series S** (10 GB) | `2560×1440` (or native) | **DLSS / FSR Quality** | `Full` | `100% / 100% / 100%` | **RT Console** (+ `Ray Recon` on RTX) | `Auto` (On >= 12 GB with BIOS ReBAR) | `Auto` | `2x` optional |
| **16 GB+ VRAM** (e.g., RTX 4070 Ti Super, RTX 5070 Ti, RTX 5080, RX 7800 XT+) | **Series X** | Native (`1440p` / `4K`) | **DLSS / FSR Quality** | `Full` | `100% / 100% / 100%` | **RT Console** + **Ray Recon** (RTX) | `Auto` (ensure BIOS ReBAR is On) | `Auto` / `Full` | `2x–4x` optional |

---

## 4. Diagnostic Rules for AI Assistants (ChatGPT)

When a user pastes the reMono diagnostic prompt and attaches their `reMono-logs-*.zip`, follow these verified engineering rules:

1. **VRAM Paging Cliff (`Peak VRAM >= DXGI Budget` or `Shared VRAM > 1.5 GB` on >= 6 GB GPU):**
   - First check if **`ReBAR Direct Slab`** is forced `On` on a GPU with `< 12 GB` VRAM → instruct user to go to **Settings → reMono Optimizations → ReBAR Direct Slab → `Auto` or `Off`**.
   - Switch **Profile** to **Series S** (**Settings → Main → Console Profile**).
   - Lower **Texture Detail** to `1 level down` or `2 levels down` (**Settings → Main → Texture Detail**).
   - Lower **Output Resolution** or change **Upscaler Mode** from `Native/Quality` to `Balanced/Performance` (**Settings → Upscaling**).
   - Note: On **4 GB GPUs**, ~2 GB of Shared VRAM (`L0 RAM Spill`) is **expected and intentional** when Local VRAM stays `<= 3.0 GB`.
2. **Non-RT / GTX / Pre-DXR 1.1 GPUs (`RT=false` / `DLSS=false`):**
   - Never recommend `DLSS`, `DLSS Ray Reconstruction`, or `DLSS Frame Generation` on GTX 10/16 or AMD/Intel GPUs.
   - Recommend **FSR** for Upscaling and (optionally) **FSR 2×** for Frame Generation.
   - Confirm that Ray Tracing is automatically locked to **Off (SM 6.6 Non-RT)** — no manual shader tweaks needed.
3. **CPU Bottleneck / Low 1% Low with GPU < 90% (`<= 6 cores` or `<= 8 threads`):**
   - Keep **Lazy Pipelines = `Off`** after compiling shaders (**Settings → Performance, HUD & Logs**).
   - Set **NVIDIA Reflex = `Off`** when Frame Generation is `Off` and GPU is VRAM-limited (keep `On` whenever DLSS FG is active).
   - Lower **Draw Distance** (`70–80%`) and **Traffic / Crowd Density** (`50–75%`) in **Settings → Main** (100% safe for story missions).
   - Ensure **Shaders & Updates** compiled at least the **Recommended** tier so gameplay does not stall compiling PSOs.
4. **Hitches (`>= 50 ms` / `>= 100 ms`) & RAM Pressure:**
   - If RAM `<= 10 GB`: inform the user that **16 GB RAM is the minimum** for playable performance on Windows.
   - If RAM `<= 16 GB` or VRAM `<= 8 GB` and `Preload = Full/Max`: switch to **Settings → Performance, HUD & Logs → Shader Preload → `Essential` (`drawn`)**.
   - If `MeshShaders=false`: verify built-in Mesh Shader emulation is active (`128 MiB` ring on 6 GB, `192 MiB` on 8 GB) and keep `Output Resolution` capped at `720p` (GTX 1060) or `1080p` (RX 5700).
   - If `BIOS ReBAR = Disabled` on an **Intel Arc** or `12 GB+` RTX 30+/RX 6000+ GPU: recommend enabling **Above 4G Decoding + Resizable BAR** in motherboard BIOS (do NOT recommend BIOS ReBAR on GTX 10/16, RTX 20, or RX 5000).
   - Keep **Process Priority = `Normal`** whenever Frame Generation is active.
5. **Valid Exact Settings Values (`settings.ini`):**
   - `upscaler`: `off`, `dlss`, `fsr`, `xess`
   - `upscaler_mode`: `native`, `ultra quality`, `quality`, `balanced`, `performance`, `ultra performance`
   - `texture_detail`: `full`, `1 level down`, `2 levels down`
   - `draw_scale`: `20%`..`100%` (10% steps), `125%`
   - `traffic_density` / `crowd_density`: `0%`, `10%`, `25%`, `40%`, `50%`, `65%`, `75%`, `85%`, `100%`, `125%`
   - `frame_rate`: `20`, `30`, `40`, `60`
   - `frame_generation`: `off`, `2x`, `3x`, `4x` | `frame_generator`: `dlss`, `fsr`, `xess`
