<p align="center">
  <img src="assets/remono-banner.png" alt="reMono — High-FPS DX12 Compatibility Layer & Launcher" width="760">
</p>

# reMono

**Many origins. One core.**

**reMono** is an independent, high-performance Windows x64 DirectX 12 compatibility layer and native desktop launcher for running Xbox Series titles on PC — focused on **high native FPS, smooth 1% lows, lean CPU usage, and console-faithful visuals** with zero visual downgrades.

> [!NOTE]
> **Legal Notice:** This repository and its release packages contain **no original game files, game code, assets, saves, shader caches, or proprietary SDK DLLs**. You must supply your own legal copy of The Game. `reMono` is independent of Lost and its publishers and is licensed under **GPL-3.0-or-later**. Replacement shaders, their origin and the other inherited components are described in [PROVENANCE.md](PROVENANCE.md).

> [!IMPORTANT]
> **Official Hosting Notice:** At this time, **there is no self-hosted Git server yet** — this project is hosted exclusively on GitHub. If a self-hosted Git server is launched in the future to keep the project maintained outside GitHub, the new address will be announced via **Fluxer.Name ([fluxer.name/vednix](https://fluxer.name/vednix))**.

---

## Highlights

- **Native `reMono Launcher` (Rust + Tauri v2):**
  - Clean desktop UI with **Simple / Advanced** modes, automatic OS language detection (**English** default worldwide, **Português BR** on Portuguese Windows), and live auto-sync with the in-game `F10` menu.
  - **3-Tier Shader & PSO Pre-Compiler** (`Basic` / `Recommended` / `Complete`, up to ~349k PSOs) with pause/resume, RAM batch-size profiles (`8–16 GB` up to `64 GB+`), and automatic driver/build update detection.
  - **1-Click SHA-256 Verified Runtimes:** Direct3D 12 Agility SDK, SDL3, NVIDIA DLSS / Ray Reconstruction / DLSS 5 Neural Rendering (`dlss-nr` for RTX 50 and `dlss-nr-compat` for RTX 20/30/40), Streamline, MFG-Unlocker, AMD FidelityFX, Intel XeSS, and **Intel PresentMon 2.6.1** (accessible from the top-bar **Benchmark** modal alongside **Reference 4K Benchmark Mode** and 1-click **Diagnostic Log Bundles**).
  - **Saves & Checkpoints Manager:** Instant checkpoints with inline renaming, separate Checkpoint & Game Save timestamps, automatic exit backups (last 20), safe "New Save (Reset)" with mandatory backup, and portable `.zip` import/export (save + configs).
  - **Controls & Mods:** Native PS5 DualSense / PS4 DualShock 4 HID support (adaptive triggers, USB haptics, light bar, touchpad), Xbox/PC keyboard+mouse remapping, and GitHub-backed Mod Manager with fork override support.
- **Redesigned In-Game Overlays (`F9`, `F10` & `Compiling Pipelines`):**
  - **`F9` Performance HUD** (`Off → Mini Top Strip → Compact → Summary → Detailed → Advanced`): Selectable **Equalizer** (default) or **Neon Sparkline** frametime graph, `Min / Max (60s)` FPS + ms, `FPS Native AVG Total`, Alt-Tab spike filtering, GPU vendor badge (`NVIDIA` / `AMD` / `INTEL`), Frame Generation output + native FPS readout (`108 FPS (54)`), `CPU Game | PC` clarity, configurable `GB` / `MB` memory units, solid neon-pink `VRAM Used` bar, and color-coded stacked VRAM composition bar with proportional pool underlines.
  - **`F10` Dual-Mode Graphics Overlay:** Default **`Simple`** drawer (`Quick`, `Upscaling`, `Display`, `Controls & HUD` with live DualSense/DS4 & F9 Graph Style controls; auto-docks opposite F9 for zero overlap) + full 9-tab **`Advanced`** panel via one header `[Simple | Advanced]` toggle (`M` key or click), fast mouse dropdowns, and Launcher language sync.
- **In-Memory CPU & D3D12 Optimizations (`LARP_REMONO_*`):**
  - Never modifies any executable on disk. Includes verified TEB TLS inlining, UMA cache-flush/NT-store removal, TTAS lock upgrades, AVX2 sparse job helpers, async blended pipeline compilation, configurable RAM PSO preloading, and console-faithful shadow & reflection fixes.

---

## Quick Installation (New Users)

1. **Download** the **Full package** (`reMono-vX.Y.Z-win64-full.zip`) from the latest **[Releases](https://github.com/Vednix/reMono/releases)** page.
   - The **`-full.zip`** archive includes everything needed to launch cleanly on any Windows 10/11 PC (`reMono.exe` built natively with MSVC Fat-LTO + PGO, `reMono-Launcher.exe`, `WebView2Loader.dll`, Visual C++ & launcher runtime DLLs, `sunset.rgb`, `shader-replace/`, and documentation).
2. **Extract** it into a new writable folder **outside** your game folder (example: `C:\Games\reMono`).
3. **Run `reMono-Launcher.exe`**.
4. In the welcome wizard, select your **Game Folder** (the folder containing `MicrosoftGame.config`).
5. Open **PC Setup → Runtimes** and click **Install All Missing** (downloads official signed SDK DLLs such as Direct3D 12 Agility SDK, SDL3, and DLSS/FSR/XeSS with SHA-256 verification).
6. Open **Shaders & Updates** and compile at least **Basic** (fast, ~3–8 min) or **Recommended** (best smoothness across the city).
7. Go to **Home**, choose your preset (or click **Recommended for your PC**), and hit **Play**!

### How to Update reMono
- **Automatic (Recommended):** Open `reMono-Launcher.exe`. When a new release is published, a banner appears on **Home** and a badge appears in the titlebar. Open **Shaders & Updates → Download & Update (SHA-256)** — the launcher automatically downloads the lightweight **`-update.zip`** package (`reMono-vX.Y.Z-win64-update.zip`, containing only modified files), verifies `SHA256SUMS.txt`, updates itself and `reMono.exe`, and restarts automatically. Your **saves, shader cache, mods, and settings are preserved**.
- **Manual:** Download `reMono-vX.Y.Z-win64-update.zip` (or `-full.zip` if migrating from an older folder) and extract it over your existing reMono folder while the game and launcher are closed. Your `data/`, `cache/`, `mods/`, `dlss/`, `save-slots/`, and `launcher-config.json` remain untouched.

---

## Benchmarks (Reference PC — Console-Faithful 100% Quality)

**Test System:** AMD Ryzen 7 5700X (8C/16T stock, no OC/PBO) · NVIDIA GeForce RTX 5070 Ti 16 GB (ReBAR ON) · 64 GB DDR4-3200 · Windows 11.  
**Settings:** Xbox Series X profile (`6236 MB` streaming), Hardware Ray Tracing ON, **Frame Generation OFF**, **100% Draw / Crowd / Traffic**, live post-load PresentMon ETW gameplay capture.

### Open-World Gameplay (PresentMon ETW — Native FPS, FG OFF)

| Build | Resolution & Upscaling | Avg FPS | 1% Low | P99 Frame Time | Frames >50 ms | CPU Avg |
|---|---|---:|---:|---:|---:|---:|
| Prior Community Ref | `1440p` DLSS Quality (`960p → 1440p`) | `28.16 FPS` | `14.63 FPS` | `60.6 ms` | `4.36%` | — |
| `reMono v1.1.0` (ReBAR Direct Slab) | `4K` DLSS Quality (`1440p → 4K`) | `31.15 FPS` | `15.26 FPS` | `56.1 ms` | `2.31%` | `79.9%` |
| **`reMono v1.2.0`** | **`4K` DLSS Quality (`1440p → 4K`)** | **`33.86 FPS`** | **`24.75 FPS`** | **`38.5 ms`** | **`0`** | **`81.3%`** |

### Standardized 6-Zone Reference Track (`v1.2.0 → v1.2.1` — RT ON, 60 FPS Cap, FG OFF)

| Version & Profile | Overall Avg | 1% Low | P99 Frame Time | Frames `≥50 ms` | High-Speed (180 km/h) | Downtown | Interior |
|---|---:|---:|---:|---:|---:|---:|---:|
| `v1.2.0` · Series X · `1080p` DLSS Quality (`720p → 1080p`) | `37.00 FPS` | `16.2 FPS` | `54.1 ms` | `308` (`7 ≥100ms`) | `29.28 FPS` | `33.61 FPS` | `35.80 FPS` |
| **`v1.2.1` · Series X · `1080p` DLSS Quality (`720p → 1080p`)** | **`40.50 FPS` (+9.5%)** | **`21.2 FPS` (+30.8%)** | **`42.5 ms` (-11.6 ms)** | **`36` (-88.3%)** | **`32.97 FPS` (+12.6%)** | **`36.56 FPS` (+8.8%)** | **`40.41 FPS` (+12.9%)** |
| `v1.2.0` · Series X · `4K` DLSS Quality (`1440p → 4K`) | `34.49 FPS` | `15.5 FPS` | `55.1 ms` | `314` (`4 ≥100ms`) | `29.19 FPS` | `33.03 FPS` | `35.15 FPS` |
| **`v1.2.1` · Series X · `4K` DLSS Quality (`1440p → 4K`)** | **`36.06 FPS` (+4.6%)** | **`19.1 FPS` (+23.3%)** | **`46.2 ms` (-8.8 ms)** | **`88` (-72.0%)** | **`31.79 FPS` (+8.9%)** | **`35.35 FPS` (+7.0%)** | **`37.23 FPS` (+5.9%)** |
| **`v1.2.1` · Series S · `1080p` DLSS Quality (`720p → 1080p`)** | **`44.39 FPS`** (`46.69` pass avg) | **`23.8 FPS`** | **`38.2 ms`** | **`9` (`0 ≥100ms`)** | **`37.00 FPS`** | **`45.46 FPS`** | **`42.63 FPS`** |

*Every non-high-speed zone on Series X `1080p` Quality sustains `≥ 29.6 FPS` P99 (`29.6–43.7 FPS`), while cooperative `heap_buffers()` work-stealing, O(1) `HeldBatch` reference sharing, and lock-free memory/descriptor fast paths slash `≥ 50 ms` hitches by `88.3%` at `1080p` and `72.0%` at `4K` with full shader-cache compatibility with `v1.1.0` / `v1.2.0`.*

---

## Requirements

- **OS:** Windows 10 or Windows 11 (64-bit).
- **CPU:** x86-64-v3 with AVX2 (6+ cores / 12+ threads recommended).
- **GPU:** Direct3D 12 Shader Model 6.6 + DXR GPU (NVIDIA GeForce RTX 12–16 GB recommended for Series X 1440p/4K; 8 GB+ for Series S).
- **RAM:** 32 GB recommended (16 GB supported using *Conservative* shader batch size and *Drawn* RAM PSO preload).

## In-Game Hotkeys

| Hotkey | Action |
|---|---|
| `F10` | Open compact Settings, Live DualSense & Keyboard/Mouse Overlay |
| `F9` | Cycle Performance HUD (`Off → Mini Top Strip → Compact → Summary → Detailed → Advanced`) |
| `F7` | Toggle First-Person Camera (with live Neon Sunset Glass toast notification) |
| `[` / `]` | Adjust Mouse Aim Sensitivity Live (with live Neon Sunset Glass toast notification) |
| `Alt + Enter` | Toggle Borderless Fullscreen (Direct Flip) / Windowed (with live toast notification) |

> Legacy diagnostic keys (`F5`, `F6`, `F8`) are disabled by default to prevent accidental presses during play (opt in via `LARP_DEBUG_HOTKEYS=1`; vehicle camera auto-center remains configurable in `F10 → Controls` and `Launcher → Controls`).

---

## Build from Source

Requires Rust (`x86_64-pc-windows-gnu` or MSVC), Node.js 20+, and x64 `dxc.exe`.

```powershell
# Portable x86-64-v3 Fat-LTO engine build (runs on any AVX2 CPU)
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
cargo build --release -p larp

# Native desktop launcher
cd launcher
npm install
npm run build
cd src-tauri
cargo build --release
```

---

## License & Attribution

`reMono` is licensed under **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — see [LICENSE](LICENSE).

For repository safety and compliance, direct names and URLs of prior community compatibility layers are intentionally omitted here. We sincerely apologize to those authors and deeply appreciate every open-source GPL-3.0 contributor whose foundational work made this project possible. See [PROVENANCE.md](PROVENANCE.md) for provenance details.
