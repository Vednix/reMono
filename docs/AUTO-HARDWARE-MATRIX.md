# reMono — Official Auto-Hardware Matrix (`v1.3.9` Legacy & `v2.0` Modern)

<p>
  <a href="AUTO-HARDWARE-MATRIX.pt-BR.md"><img src="https://img.shields.io/badge/%F0%9F%87%A7%F0%9F%87%B7_Ler_em_Portugu%C3%AAs_(BR)-009c3b?style=flat-square" alt="Ler em Português (BR)"></a>
</p>

This document maps **every GPU, VRAM, CPU, RAM, Display, and Engine (`Modern` vs `Legacy`) combination** evaluated by the **Recommended for your PC (`Auto-Hardware`)** button in **reMono Launcher**, the exact settings applied to each tier, the safe **`floor` percentage-rounding rule**, and the living calibration backlog.

> **Code Reference (`v2.0` Dual-Engine):** `launcher/src/views.ts` (`resolveActiveEngineForAuto`, `classifyGpuComputeTier`, `computeRecommendedPresetPlan`, `ENTRY_GPU_OPT_SETTINGS`, `MESH_EMU_SHADOW_GI_OPT_SETTINGS`, `resolveAutoResolution`), `launcher/src-tauri/src/settings.rs` (`floor_percent_choice`, `views_ts_preset_tables_and_auto_hardware_keys_are_all_valid`), and `modern/crates/remono-pc/src/settings/mod.rs` (`floor_percent_choice`).

---

## 1. Classification & Safety Rules

### 1.1 GPU Compute Tier Classification (`classifyGpuComputeTier`)
| Tier | Detection Criteria | Real-World Examples |
|---|---|---|
| **`entry`** | `VRAM < 5.5 GB` **OR** GTX `7xx/9xx/1030/1050/1060/1630/1650/1660`, GT 10xx, MX, RTX 2050, RTX 3050 4–6 GB, RX `460–590 / 5500 / 5600 / 6400 / 6500`, Vega 8/11/56, Arc A3xx, UHD/Iris iGPU | GTX 1650 4 GB, GTX 1060 6 GB, GTX 1660 / 1660S 6 GB, RX 580 8 GB, RX 5600 XT 6 GB, RTX 3050 6 GB |
| **`mid`** | Not `entry` and (`VRAM < 9.5 GB` **OR** RTX 3060 12 GB non-Ti / RX 7600 / Arc A750 / A770) | RX 5700 / 5700 XT 8 GB, RTX 2060S/2070/3060 Ti/3070/4060/4060 Ti 8 GB, RTX 5060 8 GB, RTX 3060 12 GB, RX 6600/6650/7600, Arc A770 |
| **`mid-high`** | `VRAM >= 9.5 GB` and not `entry`, `mid`, or `flagship` | RTX 3080 10 GB, RTX 4070 / 4070S 12 GB, RTX 5070 12 GB, RX 6700 XT / 6800 / 7700 XT / 7800 XT |
| **`flagship`** | `VRAM >= 11.5 GB` and RTX `3080 Ti / 3090 / 4070 Ti / 4080 / 4090 / 5070 Ti / 5080 / 5090 / 6000` or RX `6800 XT / 6900 / 6950 / 7900 / 9070` | RTX 5070 Ti 16 GB, RTX 4080/4090/5080/5090, RX 7900 XTX, RX 9070 XT |

### 1.2 Monitor-Native Output & Aspect-Ratio Rule
- `Auto-Hardware` always prioritizes the **monitor's native resolution / aspect ratio as output** (e.g., `1920×1080` on 1080p displays) while using the **Upscaler (`DLSS / FSR / XeSS`)** to set the internal render resolution (e.g., `1280×720` internal via `1080p Quality`) — keeping HUD, subtitles, and UI razor-sharp with zero display scaling blur or black bars.
- In **Simple Mode**, the resolution picker automatically filters options matching your display's native aspect ratio; **Advanced Mode** unlocks all resolutions (`960×540` up to `5120×2880` 5K) with an inline black-bar warning whenever aspect ratio differs by `> 4%`.
- **Isolated Benchmark Exception (GTX 1650 Slot 4):** Custom profile `Slot 4` (`1280×720` native with upscaler off) is a manual 1:1 comparison preset — it is **never** mixed into or overwritten by `Auto-Hardware`.

### 1.3 Shader Preload (`Preload`), RAM & ReBAR Direct Slab Policy
| Hardware Condition | `Preload` | `ReBAR Direct Slab` | `Deferred Drain` |
|---|---|---|---|
| `VRAM < 9.5 GB` **OR** `RAM <= 16 GB` | **`drawn` (Essential · ~200 MB RAM)** | `Auto` (**Off** under `12 GB`) | `Off` on `< 16T` or `< 20 GB RAM` |
| `VRAM >= 10 GB` & `RAM 24–32 GB` | `auto` (Balanced) | `Auto` (**On** at `>= 12 GB` w/ BIOS ReBAR) | `Auto` (`On` at `>= 16T` & `>= 20 GB RAM`) |
| `VRAM >= 12 GB` & `RAM >= 64 GB` | `all` / `auto` (Zero stutter) | `Auto` (**On** w/ BIOS ReBAR) | `Auto` (`On`) |

### 1.4 Safe Downward Percentage Rounding (`floor`) in `settings.ini`
If a player manually edits `settings.ini` with an intermediate percentage step, both **reMono Launcher** and **both engines (`Legacy` + `Modern`)** safely round **down (`floor`) to the nearest valid percentage step** (or the lowest valid step if below min) instead of rejecting the file or silently reverting to `100%`:

| Key (`settings.ini`) | Valid Steps | Example Intermediate Input → Applied Result |
|---|---|---|
| `draw_scale` / `draw_distance` | `20%, 30%, 40%, 50%, 60%, 70%, 80%, 90%, 100%, 125%, 150%` | `75%` → **`70%`** · `15%` → **`20%`** · `140%` → **`125%`** |
| `traffic_density` / `crowd_density` | `0%, 10%, 25%, 40%, 50%, 65%, 75%, 85%, 100%, 125%, 150%` | `60%` → **`50%`** · `45%` → **`40%`** · `70%` → **`65%`** |
| `panel_scale` | `75%, 100%, 125%, 150%, 200%` *(Modern accepts `50%..250%`)* | `90%` → **`75%`** · `110%` → **`100%`** |

---

## 2. Full Auto-Hardware Matrix (`Legacy v1.3.9` vs `Modern v2.0`)

> **Engine-Aware Selection (`resolveActiveEngineForAuto`):** `Auto-Hardware` checks the active engine (`Modern` vs `Legacy`) and tunes world density and Reflex accordingly. **Frame Generation** defaults to **`Off`** (test native fluidity first), with an optional `FG 2×` checkbox in the confirmation modal (`Low-VRAM FG` auto-enabled on 4 GB cards).

| # | Hardware Profile (GPU · VRAM · Mesh/RT · CPU · RAM · Display) | Tier | Recommended Engine | Console · Output → Internal | Upscaler · RT · Textures | Draw / Traffic / Crowd (**Legacy** → **Modern**) | Reflex / Lat. (**Legacy** → **Modern**) | Preload · Pool · Extras |
|---|---|---|---|---|---|---|---|---|
| **1** | **GTX 1050 Ti / RX 560** · `4 GB` · Non-Mesh, Non-RT · `4C–6C` · `16 GB` · `1080p` | `entry` (Legacy 4 GB) | **Legacy required** | Series S · `1920×1080` → `~1120×624` | FSR Balanced (`58%`) · RT Off · **`-2`** | `60% / 40% / 40%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` (33 keys) · `16 MiB` heaps · `30 FPS` |
| **2** | **GTX 1650** · `4 GB` · **Native Mesh**, Non-RT · `R5 5600GT 6C/12T` (Multi-GPU) · `32 GB` · `1080p` | `entry` (4 GB) | **Modern** (priority) or Legacy | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | **`60% / 50% / 50%`** → **`70% / 65% / 65%`** | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` · `LARP_ADAPTER` · Modern: WDDM governor + L0 spillover (`<= 3.15 GB` target) |
| **3** | **RTX 3050 4 GB / 2050 4 GB** · `4 GB` · Mesh + RT + DLSS · `6C/12T` · `16 GB` · `1080p` | `entry` (4 GB) | **Modern** or Legacy | Series S · `1920×1080` → `~1280×720` | DLSS Quality (`67%`) + Sharp `0.5` · RT DXR* · **`-1`** | **`60% / 50% / 50%`** → **`70% / 65% / 65%`** | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` · Modern WDDM governor *(see #C1)* |
| **4** | **GTX 1060** · `6 GB` · **Non-Mesh** (Tier 1), Non-RT · `R5 4500 6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | **Legacy required** | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | `70% / 65% / 65%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · **`streamBudget = 2800 MB`** · `ring 192 MiB` · `ENTRY_GPU_OPT` |
| **5** | **GTX 1660 / 1660 Super** · `6 GB` · **Native Mesh**, Non-RT · `6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | **Modern** (priority) or Legacy | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | **`70% / 65% / 65%`** → **`80% / 75% / 75%`** | Off / Lat `2` | `drawn` · **`streamBudget = 2800 MB`** · `ENTRY_GPU_OPT` |
| **6** | **RX 580 / RX 590** · `8 GB` · **Non-Mesh (Wave64)**, Non-RT · `6C/12T` · `16 GB` · `1080p` | `entry` (Polaris) | **Legacy required** | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | `70% / 65% / 65%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · `streamBudget = 2800 MB` · **`LARP_REMONO_MESH_VS=auto (ON)`** |
| **7** | **RX 5600 XT** · `6 GB` · **Non-Mesh (RDNA 1)**, Non-RT · `6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | **Legacy required** | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | `70% / 65% / 65%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · `streamBudget = 2800 MB` · `MESH_VS=auto (OFF)` |
| **8** | **RTX 2060 6 GB / RTX 3050 8 GB** · `6–8 GB` · Mesh + RT + DLSS · `i5-14400 / 6C–10C` · `16 GB` · `1080p` | `mid` (Entry-RT) | **Modern** or Legacy | Series S · `1920×1080` → `~1120×624` | DLSS Balanced (`58%`) · RT DXR · **`-1`** · RR Off · VRS Off | **`80% / 75% / 75%`** | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` (33 keys) · `ReBAR Off (<12 GB)` |
| **9** | **RX 5700 / 5700 XT** · `8 GB` · **Non-Mesh (RDNA 1)**, Non-RT · `R5 5500 6C/12T` · `32 GB` · `1080p` | `mid` (8 GB Mesh-Emu) | **Legacy required** | Series S · `1920×1080` → `~960×544` | FSR Performance (`50%`) + Sharp `0.5` · RT Off · **`-1`** | **`70% / 50% / 50%`** · *(N/A Modern)* | Off / Lat `2` | `drawn` · **`streamBudget = 3072 MB`** · `ENTRY_GPU_OPT` + `MESH_EMU_SHADOW_GI_OPT` · `WAVE_512` · `MESH_NO_OVERFLOW` · `WET_FIREFLY_CLAMP` |
| **10** | **RX 6600 / 6650 XT / 7600** · `8 GB` · Mesh + RT · `6C/12T` · `16–32 GB` · `1080p` | `mid` (8 GB RT) | **Modern** or Legacy | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) · RT DXR · **`-1`** | **`80% / 75% / 75%`** → **`90% / 85% / 85%`** *(100% on 16T+)* | Off / Lat `1` | `drawn` · `ReBAR Off (<12 GB)` |
| **11** | **RTX 5060 / 4060 / 3070** · `8 GB` · Mesh + RT + DLSS · `i5-10400F 6C/12T` or `R7 5700 8C/16T` · `24 GB` · `1440p` | `mid` (8 GB RT) | **Modern** (priority) or Legacy | Series S · **`1920×1080`** (cap) → `~1280×720` | DLSS Quality (`67%`) · RT DXR · **`-1`** · **RR On** *(RTX 40/50)* · VRS Off | `<=12T`: **`80/75/75%`** → **`90/85/85%`** · `16T+`: `100%` | On → **Off** (FG Off) / Lat `1` | `drawn` · `ReBAR Off (<12 GB)` *(see #C2 for 1440p Modern)* |
| **12** | **RTX 3060 12 GB / RX 7600 XT 16 GB / Arc A770 16 GB** · `12–16 GB` · `6C–8C` · `32 GB` · `1440p` | `mid` (`12 GB+`) | **Modern** or Legacy | **Series X** · **`1920×1080`** (cap) | DLSS/FSR Q · XeSS UQ · RT DXR · **Full** · **RR On** *(RTX)* · VRS Off | `<=12T`: **`80/75/75%`** → **`90/85/85%`** · `16T+`: `100%` | On → **Off** (FG Off) / Lat `1` | `auto` (`drawn` if `RAM <= 16 GB`) · **`ReBAR On`** |
| **13** | **RTX 3080 10 GB** · `10 GB` · Mesh + RT + DLSS · `8C/16T` · `32 GB` · `1440p/4K` | `mid-high` (10 GB) | **Modern** or Legacy | Series S · Up to `2560×1440` | DLSS Quality (`67%`) · RT DXR · **Full** · **RR On** · VRS Off | `100% / 100% / 100%` | On → **Off** (FG Off) / Lat `1` | `auto` · `ReBAR Off (<12 GB)` |
| **14** | **RTX 4070 / 5070 12 GB · RX 7800 XT 16 GB** · `12–16 GB` · `8C/16T` · `32 GB` · `1440p/4K` | `mid-high` (`12 GB+`) | **Modern** or Legacy | **Series X** · Up to `2560×1440` (capped on 4K) | DLSS/FSR Q · RT DXR · **Full** · **RR On** *(RTX)* · VRS Off | `100% / 100% / 100%` | Default → **Off** (FG Off) / Lat `1` | `auto` · **`ReBAR On`** |
| **15** | **RTX 5070 Ti 16 GB / 4080/4090/5080/5090 · RX 7900 XTX / 9070 XT** · `16–32 GB` · `8C/16T+` · `32–64 GB` · `1080p/1440p/4K` | `flagship` | **Modern** (+24–28% CPU FPS) or Legacy | **Series X** · **Native** (`1080p`/`1440p`/`4K`) | `1080p`: **UQ (77%)** · `1440p`: **Q (67%)** · `4K`: **Perf (50%)** *(Bal 58% on 4090/5090)* · **RR On** *(RTX)* · VRS Off · **Full** | `100% / 100% / 100%` | Default → **Off** (FG Off) / Lat `1` | `auto/all` · **`ReBAR On`** *(1-click PS5 Pro / RR Ultra available)* |

---

## 3. Calibration History & Upcoming Field Calibrations (`#C1`–`#C5`)

- **`v1.3.7` (2026-12-30):** Fixed invalid `%` steps, adopted monitor-native `1080p` + `FSR Quality` (~720p internal) on `entry` GPUs, added 5 safe GPU trim keys.
- **`v1.3.8` / `v1.3.9` (2026-12-31):**
  - Fixed invalid keys in `ENTRY_GPU_OPT_SETTINGS` + boolean `saveSettingsBatch()` guard + strict Rust unit test validating `PS5_PRO_SETTINGS`, `ENTRY_GPU_OPT_SETTINGS`, and `MESH_EMU_SHADOW_GI_OPT_SETTINGS`.
  - Added downward `floor` rounding for intermediate `%` values in Launcher and both engines (`Legacy` + `Modern`).
  - Calibrated physical RX 5700 (`1080p` `70%/50%/50%` + `MESH_EMU_SHADOW_GI_OPT_SETTINGS` + `3.0 GB` Stream Pool + `FSR Perf 50%` + `WAVE_512` + `MESH_NO_OVERFLOW` → `31.07–32.16 FPS` native, `~57.6 FPS` FSR FG `2×`).
- **`v2.0.0` (Modern Dual-Engine):**
  - Made `computeRecommendedPresetPlan` **engine-aware (`Modern` vs `Legacy`)**, scaling density and Reflex cleanly for Modern's lower CPU overhead and proactive WDDM VRAM governor.
- **Planned Field Calibrations:** `#C1` (RT off default on 4 GB DXR GPUs such as RTX 3050 4 GB), `#C2` (RTX 5060 8 GB `1080p Q` vs `1440p Balanced/Perf` in Modern), `#C3` (`Reflex Off` when `FG Off` on Legacy `mid/high`), `#C4` (GTX 1650 4 GB + `R5 5600GT` Multi-GPU in Modern with proportional WDDM governor headroom).
