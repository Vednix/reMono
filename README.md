<p align="center">
  <img src="assets/remono-banner.png" alt="reMono — Dual-Engine High-FPS DX12 Compatibility Layer & Launcher" width="760">
</p>

<p align="center">
  <a href="README.pt-BR.md"><img src="https://img.shields.io/badge/%F0%9F%87%A7%F0%9F%87%B7_Ler_em_Portugu%C3%AAs_(BR)-009c3b?style=for-the-badge" alt="Ler em Português (BR)"></a>
  <a href="https://github.com/Vednix/reMono/releases"><img src="https://img.shields.io/github/v/release/Vednix/reMono?include_prereleases&style=for-the-badge&color=38bdf8&label=Latest%20Release" alt="Latest Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--or--later-f472b6?style=for-the-badge" alt="License GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-1e293b?style=for-the-badge&logo=windows" alt="Windows x64">
  <img src="https://img.shields.io/badge/Engines-Modern%20D3D12%20%2B%20Legacy%20DXIL-0ea5e9?style=for-the-badge" alt="Dual Engine">
</p>

<h1 align="center">reMono</h1>

<p align="center">
  <strong>Many origins. One core.</strong><br>
  High-performance <strong>Dual-Engine</strong> Windows x64 DirectX 12 compatibility layer &amp; native desktop launcher focused on <strong>maximum native FPS, rock-solid 1% lows, smart VRAM management (4 GB to 16 GB+), and console-faithful visuals</strong>.
</p>

<p align="center">
  <a href="#-dual-engine-architecture-v20">Dual-Engine</a> •
  <a href="#-highlights">Highlights</a> •
  <a href="#-benchmarks">Benchmarks</a> •
  <a href="#-quick-installation">Installation</a> •
  <a href="#-hardware-support-4-gb--16-gb">Hardware Matrix</a> •
  <a href="docs/BENCHMARKS.md">Full Benchmarks</a> •
  <a href="docs/LAUNCHER-GUIDE.md">Launcher Guide</a>
</p>

> [!NOTE]
> **Legal Notice:** This repository and its release packages contain **no original game files, game code, assets, saves, shader caches, or proprietary SDK DLLs**. You must supply your own legal copy of The Game. `reMono` is completely independent and licensed under **GPL-3.0-or-later**. See [PROVENANCE.md](PROVENANCE.md) for clean-room provenance and open-source attributions.

> [!IMPORTANT]
> **Official Hosting:** This project is hosted exclusively on GitHub (`Vednix/reMono`). If a self-hosted mirror is ever launched in the future, it will be announced via **[fluxer.name/vednix](https://fluxer.name/vednix)**.

---

## ⚡ Dual-Engine Architecture (`v2.0`)

`reMono v2.0` ships **two dedicated engines inside one unified Launcher** with isolated caches (`cache-modern/` and `cache-legacy/`), shared saves/mods/runtimes, and **100% identical Neon Sunset Glass overlays (`F9` / `F10`)**:

| Engine | Target Hardware | How It Works | Best For |
|---|---|---|---|
| **🚀 reMono Modern (`v2.0` · Native D3D12)** | **DX12 Hardware Mesh Shader GPUs** (`GTX 16xx`, `RTX 20/30/40/50`, `RX 6000/7000/9000`, `Intel Arc`) | Statically converts the executable locally into a native Windows x64 PC program (`cache-modern/`), paired with Fat-LTO + real gameplay PGO, 2 MiB Large Pages, and lock-free worker scheduling | **`+19%` to `+26%` higher native FPS** in CPU-bound areas, **`+38%` to `+61%` higher 1% Low**, **`0` hitches `≥50 ms`**, lower CPU overhead |
| **🛡️ reMono Legacy (`v1.4.x` · DXIL Runtime)** | **All DX12 GPUs** — including **Non-Mesh GPUs** (`GTX 1060 / 1050 Ti`, `RX 5700 / 5600 XT`, `RX 580 / 590` Wave64 Polaris) | Runtime DXIL compatibility layer with **Shader Engine 2.0**, built-in GPU-packed **Mesh Shader Emulation** (`EWMA` + `Mesh-as-VS` for Polaris/Vega), **RDNA 1 `+canon-br`** stability, **VRS Tier 2 Foveated**, and **NVAPI `op98`** | Universal GPU compatibility (`4 GB` to `24 GB+`), rock-solid AMD RDNA 1 & Pascal support, `0` TDRs |

> **Automatic Detection:** Set **Engine = `Auto`** (default). `reMono Launcher` automatically picks **Modern** on Mesh-capable GPUs and **Legacy** on Pascal / RDNA 1 / Polaris — and shows a safety banner with 1-click fallback if Modern is forced on an unsupported GPU.

---

## ✨ Highlights

### 🖥️ Native `reMono Launcher` (Rust + Tauri v2)
- **🎛️ Engine-Aware Auto-Hardware (`Recommended for your PC`):** Detects your GPU, VRAM, Mesh Shader / RT / DLSS support, CPU cores/threads, RAM, monitor native resolution, and active engine (`Modern` vs `Legacy`) to apply a tailored 1-click preset that keeps **monitor-native output resolution** (avoiding blur and black bars) while tuning internal upscaling. See [AUTO-HARDWARE-MATRIX.md](docs/AUTO-HARDWARE-MATRIX.md).
- **🖥️ Multi-GPU Support (`LARP_ADAPTER`) & Aspect-Ratio Guard:** Automatically detects laptops/PCs with 2+ GPUs (e.g., Ryzen APU iGPU + dedicated GTX/RTX/RX) with a 1-click adapter picker on **Home**. Simple Mode filters resolutions to your display's native aspect ratio; Advanced Mode unlocks everything from `960×540` up to `5120×2880 (5K)` with an inline black-bar warning.
- **🔥 3-Tier Shader & Pipeline Pre-Compiler:** `Ultra-Fast (~10k)` / `Recommended` / `Complete` compiled cleanly inside the Launcher **before** launch (zero blocking in-game popup windows), with RAM-aware thread capping, pause/resume, and automatic driver/engine update detection.
- **📦 Modular SHA-256 Updater (`manifest.json`):** Downloads only the component that changed (`launcher`, `modern`, or `legacy`) with independent version tracking and rollback, while preserving 100% of saves, mods, runtimes, and shader caches.
- **🛠️ Automated PC Setup:** One-click diagnostics & fixes for **2 MiB Large Pages** (`SeLockMemoryPrivilege`), **Windows Defender exclusions**, **NVIDIA 2 GB Shader Cache Heap** (for both Legacy & Modern), **RAM Dual-Channel / XMP** (SMBIOS), **NVMe/SSD storage**, **Power Plan**, **ReBAR**, and **1-click SHA-256 Runtimes** (Agility SDK, SDL3, DLSS, Ray Reconstruction, DLSS 5 Neural Rendering, FSR 3.1.6, XeSS 3.0.2 FG, PresentMon 2.6.1).
- **💾 Saves, 5 Profile Slots (`REMONO1:` Share Codes) & Mods:** Instant checkpoints, automatic exit backups (last 20), portable `.zip` save+config import/export, 5 custom Quick-Save profile slots (`profiles/slot-1..5.json`) with **1-click `REMONO1:` share codes** & Import Preview Modal, native **DualSense / DualShock 4 HID** (adaptive triggers, haptics, light bar), and **FasterMP** support (automatic `F9 → Shift+F9` remap + GitHub mod manager).

### 🎮 Unified Neon Sunset Glass In-Game UI (`F9`, `F10` & Toasts)
- **📊 `F9` Performance HUD (6 Modes):** `Off → Mini Top Strip → Compact → Summary → Full → Advanced (2-Column)` with **Equalizer** or **Sparkline** frametime graph, `1% Low` / `0.1% Low`, real-time **Limiter** diagnosis (CPU/GPU/VRAM/Thermal/PCIe/BG CPU), color-coded **VRAM pool breakdown**, active **Engine** readout, and live **NVML / CPU / HWiNFO / Afterburner** sensors.
- **⚙️ `F10` Batch Graphics Menu (`Simple | Advanced`):** 1-click presets, **`Apply Changes (N)` / `Discard`** batch editing, live FPS/VRAM preview card, quick search, dynamic **Keyboard / PlayStation / Xbox** button hints (`HintDevice`), and full **PT-BR / EN** localization.
- **🔔 Clean Top-Center Pills:** Non-intrusive **Cyan `Loading Pipelines`** and **Amber `Compiling Pipelines`** pills with animated circular spinner + progress bar, plus **reMono Boot Intro** (`sunset.rgb`).

### 🧠 Graphics, VRAM & CPU Engineering (`v1.3.0 → v2.0.0`)
- **💎 Console-Faithful Reflections, Lighting & Full 3D Trees:** **Ray Reconstruction Ultra (`rr_raw`)** + real hit-distance & specular reflection motion vectors (0% butterfly shimmer in motion), **Full 3D Trees** (`1× / 1.5× / 2×` reach + smooth 10 m / 50 m crossfades), **Steady RT Water Reflections** (zero distant tree popping), full-res dynamic CSM shadows (zero bridge flicker), plane-aware **Toksvig** roughness broadening, **16× static water anisotropy**, **DLSS 5 Color Tone (`0%–100%`)**, **DLSS 4.5 MFG `5×/6×`**, fixed **RT OFF night lighting**, and wet-surface **Non-RT Firefly Clamp**.
- **🧱 Tight-VRAM Survival (`4 GB / 6 GB / 8 GB`):** Proactive **WDDM Local-VRAM Governor**, `1536 B` copy slabs, **Foveated VRS Tier 2** (`1×1 / 1×2 / 2×2`), **NVAPI `op98`** (`-192 MB` RT VRAM), **Sealed Scene-Cut Mip Drain**, and **Modern 4 GB Overflow Spillover** keeping dedicated VRAM safely within budget with `0` OOM crashes.
- **⚙️ Safe Opt-Out Everywhere (`LARP_REMONO_*=0`):** Every micro-optimization is in-memory only (never modifies game files on disk) and can be toggled individually with `=0`.

---

## 📊 Benchmarks

> Full methodology, historical progression (`v1.2.19 → v2.0`), physical AMD RX 5700 tests, and 4 GB VRAM audits live in **[docs/BENCHMARKS.md](docs/BENCHMARKS.md)**.

**Test PC:** AMD Ryzen 7 5700X (8C/16T stock) · NVIDIA RTX 5070 Ti 16 GB (ReBAR ON) · 64 GB DDR4 · `VIrage v0.7.2` deterministic 60 s downtown flight (`12:00` → `22:00`) · **`FG = OFF` (Native FPS)** · `errors = 0`, `pipelines_made = 0`.

| Scenario | `Legado v1.3.6` (Avg / 1% Low) | `Modern v2.0` (Avg / 1% Low) | `Modern` Gain | Hitches `≥50 ms` | Peak VRAM |
|---|---:|---:|---:|---:|---:|
| **1440p Series X · RT Console · DLSS Quality** | `39.06` / `24.44 FPS` | **`50.26` / `37.56 FPS`** | **`+28.7%` FPS · `+53.7%` 1%L** | **`0`** | `7,924 MB` |
| **1080p Series S · Non-RT · DLSS Performance** | `44.81` / `30.81 FPS` | **`55.70` / `42.01 FPS`** | **`+24.3%` FPS · `+36.4%` 1%L** | **`0`** | `5,515 MB` |
| **1440p Series X · Non-RT · DLSS Performance** | `41.54` / `26.47 FPS` | **`53.19` / `40.00 FPS`** | **`+28.0%` FPS · `+51.1%` 1%L** | **`0`** | `6,661 MB` |
| **4K Series X · RT Console · DLSS Quality** | `37.25` / `24.48 FPS` | **`46.25` / `33.32 FPS`** | **`+24.2%` FPS · `+36.1%` 1%L** | `1` | `9,641 MB` |
| **4K PS5 Pro Ultra · RT + RR Ultra + GI Ultra** | `26.99` / `20.22 FPS` | **`29.26` / `22.62 FPS`** | **`+8.4%` FPS · `+11.9%` 1%L** | `4` | `11,087 MB` |
| **Entry Auto-HW (`1080p → 720p` FSR Quality · `-1` Tex)** | `42.41` / `23.51 FPS` | **`62.52` / `47.71 FPS`** | **`+47.4%` FPS · `+102.9%` 1%L** | **`0`** | `4,966 MB` |

**Physical AMD RX 5700 8 GB (RDNA 1 · Legado v1.3.9):** `31.1–32.2 FPS` native on `1080p` high-speed driving (`0` TDRs, `0` overflows) → **`~57.6–60.5 FPS`** displayed with **AMD FSR `3.1.6` FG 2×** or **`52.5 FPS`** ultra-smooth with **Intel XeSS `3.0.2` FG 2×**.

---

## 💻 Hardware Support (`4 GB → 16 GB+`)

| Hardware Class | Example GPUs | Recommended Engine | Default Auto-Hardware Target |
|---|---|---|---|
| **4 GB Entry (Native Mesh)** | `GTX 1650 4 GB`, `RTX 3050 4 GB` | **Modern** (or Legacy) | Series S · `1080p` output / `720p` FSR Quality · Textures `-1` · `0` OOM |
| **4 GB Legacy (Non-Mesh)** | `GTX 1050 Ti 4 GB`, `RX 560 / 570 4 GB` | **Legacy** (Required) | Series S · `1080p` output / `~624p` FSR Balanced · Textures `-2` · `30 FPS` |
| **6 GB Entry** | `GTX 1060 6 GB` (Legacy) · `GTX 1660 / 1660S` (Modern) | **Auto** | Series S · `1080p` output / `720p` FSR Quality · Textures `-1` · `2.8 GB` pool |
| **8 GB Mid-Range** | `RX 5700` (Legacy) · `RTX 5060 / 4060 / 3070`, `RX 6600` (Modern) | **Auto** | Series S · `1080p` DLSS/FSR Quality · Textures `-1` · `ReBAR Off (<12 GB)` |
| **12–16 GB+ High / Flagship** | `RTX 4070 / 5070 / 5070 Ti / 5080 / 5090`, `RX 7800 XT / 7900 XTX` | **Modern** (or Legacy) | Series X / PS5 Pro · Native `1440p / 4K` · Full Textures · `ReBAR On` |

- **OS:** Windows 10 or Windows 11 (64-bit) · **CPU:** x86-64-v3 with AVX2 (6C/12T+ recommended) · **RAM:** 16 GB minimum (`Preload = Essential`), 32 GB recommended.

---

## 🚀 Quick Installation

1. **Download** the latest **`reMono-vX.Y.Z-win64-full.zip`** from **[Releases](https://github.com/Vednix/reMono/releases)**.
2. **Extract** into a writable folder **outside** your game directory (e.g. `C:\Games\reMono`).
3. **Run `reMono-Launcher.exe`** and pick your **Game Folder** (`MicrosoftGame.config`) in the welcome wizard.
4. Open **PC Setup → Runtimes** and click **Install All Missing** (downloads signed official SDK DLLs with SHA-256 verification).
5. Open **Shaders & Updates** and prepare shaders for your active engine (`Ultra-Fast` or `Recommended`).
6. Go to **Home**, click **Recommended for your PC (Auto-Hardware)**, and hit **Play**!

<details>
<summary><strong>🔄 How to Update (Zero Loss of Saves, Mods or Shader Caches)</strong></summary>

- **Automatic (Recommended):** Open `reMono-Launcher.exe` → **Shaders & Updates → Download & Update (SHA-256)**. Starting in `v2.0.0`, the modular updater (`manifest.json`) downloads only the changed component (`launcher`, `modern`, or `legacy`) and verifies `SHA256SUMS.txt`. Your `data/`, `cache-legacy/`, `cache-modern/`, `mods/`, `profiles/`, and `save-slots/` stay 100% untouched.
- **Manual:** Close the game and Launcher, then extract the `-update.zip` (or `-full.zip`) archive over your existing `reMono` folder.

</details>

---

## ⌨️ In-Game Hotkeys

> **`F1`–`F4` & `F11`–`F12` are 100% free for mods** (`Kerosene`, `VISE`, `ViceHook`). You can also require **`Shift`** or **`Insert`** alongside `F5–F10` via **Settings → Performance, HUD & Logs → Hotkey Modifier** (or the quick link in the **Mods** tab, `LARP_HOTKEY_MODIFIER=none|shift|insert`).

| Hotkey | Action |
|---|---|
| **`F10`** | Open Unified Graphics & Controls Overlay (`Simple \| Advanced`, batch `Apply Changes`) |
| **`F9`** *(or **`Shift+F9`** with FasterMP)* | Cycle Neon Sunset Glass Performance HUD (`Off → Mini → Compact → Summary → Full → Advanced`) with smooth mode toast |
| **`Ctrl + F9`** | Toggle the entire Performance Overlay **ON / OFF** instantly (remembers your active mode) |
| **`F8`** | Cycle Vehicle Camera Auto-Center (`Auto / On / Off`) |
| **`F7`** | Toggle First-Person Camera |
| **`F6`** | Release / Capture Mouse Cursor |
| **`F5`** | Toggle Keyboard Driving (`On / On-Foot`) |
| **`[` / `]`** | Adjust Mouse Aim Sensitivity live |
| **`Alt + Enter`** | Toggle Borderless Fullscreen (Direct Flip) / Windowed |

> **Mod Authors — `UniversalToast` ABI v1:** `remono_modern.dll` exports [`universal_toast_v1`](docs/UNIVERSAL-TOAST.md) ([C header](docs/universal_toast.h)) for zero-dependency native toasts (`TopQuick` 3-toast vertical stack with Toastr fade/slide + `BottomWide` pinned bar).

---

<details>
<summary><strong>🔨 Build from Source (Developers)</strong></summary>

Requires **Rust** (`x86_64-pc-windows-msvc`), **MSVC Build Tools**, **Node.js 20+**, and x64 **`dxc.exe`**.

```powershell
# 1. reMono Modern engine (native x86-64-v3 Fat-LTO)
cd modern
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
cargo build --release -p remono-modern -p remono-pc

# 2. reMono Legacy engine (portable x86-64-v3 Fat-LTO)
cd ..
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
cargo build --release -p larp

# 3. Native desktop Launcher (Rust + Tauri v2)
cd launcher
npm install
npm run build
cd src-tauri
cargo build --release
```

</details>

---

## 📚 Documentation & License

- 📈 **[Official Benchmarks (`docs/BENCHMARKS.md`)](docs/BENCHMARKS.md)** — Full real-world numbers (`Legado` vs `Modern`, RX 5700, 4 GB VRAM)
- 🎛️ **[Auto-Hardware Matrix (`docs/AUTO-HARDWARE-MATRIX.md`)](docs/AUTO-HARDWARE-MATRIX.md)** — All 15 hardware tiers, `floor` rounding & engine-specific tuning
- 📖 **[Complete Launcher & AI Optimization Guide (`docs/LAUNCHER-GUIDE.md`)](docs/LAUNCHER-GUIDE.md)** — Every tab, setting, diagnostic rule & ChatGPT log analysis guide
- 📜 **[Changelog (`CHANGELOG.md`)](CHANGELOG.md)** · **[Provenance (`PROVENANCE.md`)](PROVENANCE.md)**

`reMono` is licensed under **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — see [LICENSE](LICENSE). We deeply appreciate every open-source GPL-3.0 contributor whose foundational work made this project possible.
