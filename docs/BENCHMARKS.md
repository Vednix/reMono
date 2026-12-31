# reMono — Official Real-World Benchmarks (`Legado v1.2–v1.3.x` & `Modern v2.0`)

> **Methodology & Transparency:** Every number below was measured on real physical hardware under strict anti-contamination rules: `CPU idle < 8%` before every run, zero background compilers/apps, in-process `nvml.dll` telemetry (zero `nvidia-smi` subprocess stalls), warm shader cache (`pipelines_made = 0`, `errors = 0`, `evictions = 0`), PNG visual captures strictly separated into a `--visual` pass (zero disk writes during `--measure`), `Reflex = Off` whenever `FG = Off`, and both **True 1% Low** (`1000 / mean(worst 1% frames)`) and **P99 FPS** (`1000 / P99 ms`) reported.

---

## 1. Reference Hardware Profiles Tested

| System | GPU (VRAM · Features) | CPU · RAM | Displays / Test Modes |
|---|---|---|---|
| **Primary Dev PC** | **NVIDIA RTX 5070 Ti 16 GB** (`DXR`, `DLSS`, `Mesh Shaders`, `ReBAR ON`) | AMD Ryzen 7 5700X (8C/16T stock) · 64 GB DDR4-3200 | `1080p` / `1440p` / `4K` (VIrage `vice-city-downtown-1.toml` 60 s deterministic flight, day `12:00` → night `22:00`) |
| **Secondary AMD Lab PC (Physical)** | **AMD Radeon RX 5700 8 GB** (RDNA 1 · Non-RT, Non-Mesh) | AMD Ryzen 5 5500 (6C/12T) · 32 GB DDR4 | Physical AMD RDNA 1 validation (`Legado` engine, `mesh_emu`, `+canon-br`, FSR 3.1.6 FG 2× vs XeSS 3.0.2 FG 2×, `0` TDR) |
| **Tight-VRAM 4 GB & 6 GB Validation** | **Simulated DXGI Budget (`3,250 MiB` 4 GB / `2,800 MiB` pool 6 GB)** + Community Field Validation (`GTX 1650 4 GB`, `GTX 1060 6 GB`, `GTX 1660S 6 GB`, `RTX 5060 8 GB`) | 6C/12T – 8C/16T · 16–32 GB RAM | `1920×1080` output / `1280×720` internal (`FSR Quality`) Auto-Hardware presets |

---

## 2. Historical Progression — `reMono` on Deterministic 60 s Downtown Route

**Route:** `VIrage v0.7.2` · `vice-city-downtown-1.toml` (60 s, `12:00` → `22:00`) · **RTX 5070 Ti 16 GB + Ryzen 7 5700X** · Xbox Series X (`6236 MiB`), `2560×1440`, `DLSS Quality (Preset K)`, Hardware RT ON, `FG = OFF`, `100%` Draw / Traffic / Crowd.

| Version / Engine | Avg Native FPS | Gain vs `v1.2.19` | True 1% Low | P99 FPS | P50 / P99 (ms) | Hitches `≥50 ms` | Peak VRAM |
|---|---:|---:|---:|---:|---:|---:|---:|
| `reMono Legado v1.2.19` | `35.40 FPS` | — | — | `25.47 FPS` | `28.21 / 39.26 ms` | — | — |
| `reMono Legado v1.2.20` | `36.54 FPS` | `+3.2%` | — | `26.16 FPS` | `27.24 / 38.23 ms` | — | — |
| `reMono Legado v1.2.26` | `38.26 FPS` | `+8.1%` | — | `29.22 FPS` | `26.15 / 34.22 ms` | — | — |
| `reMono Legado v1.3.0` *(Shader Engine 2.0 + NVAPI op98)* | `38.50 FPS` | `+8.8%` | — | `29.06 FPS` | `25.86 / 34.42 ms` | — | `-192 MB RT` |
| `reMono Legado v1.3.1` *(1-pass present + fast readable)* | `38.46 FPS` | `+8.6%` | — | `29.32 FPS` | `25.88 / 34.12 ms` | — | — |
| `reMono Legado v1.3.6` *(RR Ultra + Sealed Drain)* | `39.06 FPS` | **`+10.3%`** | `24.44 FPS` | `30.23 FPS` | `25.47 / 33.08 ms` | `2` | `7,936 MB` |
| `reMono Modern v2.0` *(Wave 6 · Multi-Zone PGO + VRAM Governor)* | `49.87 FPS` | `+40.9%` | `39.02 FPS` | `40.96 FPS` | `19.90 / 24.41 ms` | `0` | `7,921 MB` |
| **`reMono Modern v2.0` *(Wave 7 · PGO 156.8B + Balanced Priority + Full 3D Trees)*** | **`50.26 FPS`** *(49.41 full)* | **`+42.0%`** | **`37.56 FPS`** | **`40.57 FPS`** | **`19.71 / 24.65 ms`** | **`0`** | **`7,960 MB`** |

> From `v1.2.19` to **`reMono Modern v2.0` (Wave 7)**, native FPS in the exact same 1440p Series X RT downtown route rose by **`+14.86 FPS` (`+42.0%`)**, True `1% Low` jumped by **`+53.7%`** (`24.44 → 37.56 FPS` vs `v1.3.6`), `P99` frametime dropped by **`-14.61 ms`** (`39.26 → 24.65 ms`), CPU work per frame fell by **`-132.9 ms/f`**, and `≥ 50 ms` hitches dropped to **`0`** — all with Full 3D Trees, Steady RT Reflections, and 37 verified native shader optimizations active.

---

## 3. Dual-Engine Side-by-Side: `reMono Modern v2.0` vs `reMono Legado v1.3.6`

**Test System:** RTX 5070 Ti 16 GB + Ryzen 7 5700X (8C/16T) · `VIrage` 60 s deterministic flight · **`FG = OFF` (Native FPS)** · `errors = 0`, `pipelines_made = 0`.

| Scenario | Settings | `Legado v1.3.6` Avg / 1%L / P99 | `Modern v2.0` Avg / 1%L / P99 | `Modern` vs `Legado` Gain | Hitches `≥50 ms` (Leg → Mod) | Peak VRAM (Leg → Mod) | Bottleneck |
|---|---|---|---|---:|---:|---:|---|
| **(A) VIrage Downtown 1440p RT** | Series X · `2560×1440` · DLSS Q (K) · RT Console | `39.06` / `24.44` / `33.08 ms` | **`50.26`** / **`37.56`** / **`24.65 ms`** *(49.41 in full pass)* | **`+28.7%` FPS · `+53.7%` 1%L** | `2 → 0` | `7,936 → 7,924 MB` | CPU-bound (`GPU 70.1% @ 118 W`) |
| **(B1) Max Fluency · Series S** | Series S · `1920×1080` · DLSS Perf (K) · RT Off | `44.81` / `30.81` / `29.45 ms` | **`55.70`** / **`42.01`** / **`22.73 ms`** | **`+24.3%` FPS · `+36.4%` 1%L** | `1 → 0` | `5,760 → 5,515 MB` | CPU-bound (`GPU 55.4% @ 86 W`) |
| **(B2) Max Fluency · Series X** | Series X · `2560×1440` · DLSS Perf (K) · RT Off | `41.54` / `26.47` / `34.71 ms` | **`53.19`** / **`40.00`** / **`23.48 ms`** | **`+28.0%` FPS · `+51.1%` 1%L** | `1 → 0` | `6,935 → 6,661 MB` | CPU-bound (`GPU 61.9% @ 104 W`) |
| **(C) PortWatch 4K RT** | Series X · `3840×2160` · DLSS Q (K) · RT Console | `37.25` / `24.48` / `36.64 ms` | **`46.25`** / **`33.32`** / **`27.23 ms`** *(Shared `-62%`)* | **`+24.2%` FPS · `+36.1%` 1%L** | `1 → 1` | `9,581 → 9,641 MB` | Balanced (`CPU 94.2% · GPU 86.4% @ 170 W`) |
| **(D) 4K PS5 Pro Ultra + RR Ultra + GI Ultra** | Series X + 47 PS5 Pro keys · `3840×2160` · DLSS Q · RT + RR Ultra (`rr_raw`) + GI Ultra | `26.99` / `20.22` / `45.81 ms` | **`29.26`** / **`22.62`** / **`40.40 ms`** | **`+8.4%` FPS · `+11.9%` 1%L** | `3 → 4` | `10,861 → 11,087 MB` | GPU-bound (`GPU 95.6% @ 209 W`) |
| **(E) Auto-Hardware Entry 6 GB (`1080p / 720p`)** | Series S · `1920×1080` → `1280×720` FSR Q · Tex `-1` · `2800 MiB` pool · Entry Opts | `42.41` / `23.51` / `35.92 ms` | **`62.52`** / **`47.71`** / **`19.75 ms`** | **`+47.4%` FPS · `+102.9%` 1%L** | `2 → 0` | `5,596 → 4,966 MB` | CPU-bound on 5070 Ti (`GPU 58.9% @ 95 W`) |
| **(FG) 1440p SX RT + DLSS Frame Gen `2×`** | Series X · `2560×1440` · DLSS Q (K) · RT Console · DLSS-G `2×` + Reflex ON | — | **`86.24` out (`48.40` nat)** / `36.95` 1%L / **`+11.74 ms` FG lag** | **`+72.9%` displayed FPS** | `0` | `8,254 MB` (`+333 MB`) | CPU-bound (`GPU 72.6% @ 127 W`) |

> **Why Modern v2.0 is `+19%` to `+26%` faster in CPU-bound scenarios (and `+9.3%` even in GPU-bound 4K Ultra):** eliminating runtime DXIL translation overhead, pairing a statically converted native PC binary with real gameplay Fat-LTO+PGO (`85B–136B` block counts), 2 MiB Large Pages (`2,200 MiB`), lock-free `WaitOnAddress` worker sync, and AVX2/SSE4.2 hot-path optimizations.

---

## 4. Physical AMD RX 5700 8 GB Validation (`Legado v1.3.6` & `v1.3.7` · Zero TDR)

**Test System:** Physical AMD Radeon RX 5700 8 GB (RDNA 1, Non-RT, Non-Mesh) + AMD Ryzen 5 5500 (6C/12T) + 32 GB RAM · **Legado Engine** (`mesh_emu` EWMA + `+canon-br` + `!host_is_rdna1()`, `0` TDRs, `0` errors, `0` evictions).

| Mode (`Series S` · `FSR 3.1.6 Quality`) | Native FPS | Displayed FPS | P50 / P99 (ms) | Peak VRAM / Budget | Notes |
|---|---:|---:|---:|---:|---|
| **Native (`FG = OFF`)** | `31.81 – 33.92 FPS` | `31.81 – 33.92 FPS` | `29.3 – 31.5 / 38.8 – 46.8 ms` | `6,494 / 7,383 MB` (`+656 MB` free) | `0` ring overflows (`ring = 0`), `Copies = 498 MB` |
| **AMD FSR `3.1.6` Frame Gen `2×`** | `30.23 FPS` (`-5.0%`) | **`~60.5 FPS`** | `32.2 / 41.1 – 44.2 ms` | `6,560 / 7,383 MB` (`+641 MB` free) | **Recommended 60 FPS mode on RDNA 1** (`FG = 60–77 MB`) |
| **Intel XeSS `3.0.2` Frame Gen `2×` + XeLL** | `26.63 FPS` (`-16.3%`) | **`52.3 – 52.6 FPS`** | `38.3 / 40.7 ms` | `6,463 / 7,338 MB` (`+764 MB` free) | Ultra-flat frametime pacing (`P99 - P50 = 2.4 ms`), `-97 MB` VRAM vs FSR |

- **`LARP_REMONO_MESH_VS` (`v1.3.7` A-B-B-A on Physical RX 5700):** cut `mesh compute` GPU time by `-61.5%` (`2.57 → 0.99 ms`), but added `+0.44 ms` CPU `prep_ms` on 6C/12T (`34.11` vs `33.92 FPS`, P99 `41.67` vs `38.78 ms`). Therefore `auto` enables `Mesh-as-VS` exclusively on **Polaris / Vega Wave64-only GPUs** (`RX 400/500`, `Vega`) while keeping RDNA 1 & Pascal on the faster Classic path (opt-in `=1` available).

---

## 5. Tight 4 GB VRAM Validation (`--card-budget 3250` · GTX 1650 4 GB Target)

| Engine & Configuration | Avg Native FPS | True 1% Low | P99 (ms) | Hitches `≥50 ms` | Peak Dedicated VRAM / Budget | Status |
|---|---:|---:|---:|---:|---:|---|
| **`reMono Legado v1.3.6`** (`720p` Series S, `tex=-1`, RT Off, VRS Auto) | `45.30 FPS` | — | `47.65 ms` | `0` | **`3,024 / 3,250 MB`** (`+224 MB` free) | Verified `<= 3.15 GB`, `0` evictions |
| **`reMono Modern v2.0` (Wave 3, `set_beside` OFF)** (`1080p/720p` FSR Q, `tex=-1`, `60/50/50%`) | `63.61 FPS` | `48.21 FPS` | `19.39 ms` | `0` | `4,400 / 3,250 MB` | Exceeded 4 GB budget (`0 MiB` beside) |
| **`reMono Modern v2.0` (Wave 4, `set_beside` ON)** (`1080p/720p` FSR Q, `tex=-1`, `60/50/50%`) | `51.76 FPS` | `33.46 FPS` | `26.52 ms` | `0` | **`3,574 / 3,250 MB`** (`-826 MB` vs W3!) | `808 MiB` file textures spilled beside card |
| **`reMono Modern v2.0` (Wave 5, `set_beside` + `Space` L0 512 MiB)** (`1080p/720p` FSR Q, `tex=-1`, `60/50/50%`) | `44.13 FPS` *(PCIe Gen3 x16 spillover)* | `30.80 FPS` | `30.13 ms` | **`0`** | **`3,088 / 3,250 MB`** *(mean `2,902 MB`, `-1,312 MB` vs W3!)* | **TARGET HIT (`<= 3,150 MB`, `+162 MB` headroom, `0` errors)** |
| **`reMono Modern v2.0` (Wave 6, `Space` L0 320 MiB + PGO 632.8B)** (`1080p/720p` FSR Q, `tex=-1`, `60/50/50%`) | **`47.56 FPS`** *(`+7.8%` vs W5)* | `30.12 FPS` | `30.71 ms` | `1` | **`3,212 / 3,250 MB`** *(mean `3,096 MB`, `+38 MB` headroom)* | **Within 4 GB DXGI budget (`0` errors)** |
| **`reMono Modern v2.0` (Wave 7, WDDM Governor + PGO 156.8B)** (`1080p/720p` FSR Q, `tex=-1`, `60/50/50%`) | `42.93 FPS` *(proportional `<=4 GiB` reserve tuned post-W7)* | `28.45 FPS` | `32.18 ms` | **`0`** | **`3,008 / 3,250 MB`** *(mean `2,886 MB`, `+242 MB` free, `0` demoted)* | **Zero hitches & `+242 MB` headroom (`0` errors)** |

---

## 6. Full 6-Zone `VIrage v1.1.1` Reference Track (`virage-reference.toml` · 7 Passes)

**System:** RTX 5070 Ti 16 GB + Ryzen 7 5700X · `reMono Modern v2.0` (Wave 5 PGO) · `2560×1440` Series X RT DLSS Quality · **32,471 frames / 623 s** · **`fps_mean = 52.11 FPS` · `fps_mean_of_passes = 55.86 FPS`** · `errors = 0`.

| Pass / Zone | Duration | Avg Native FPS | True 1% Low | P50 / P99 (ms) | Hitches `≥50 ms` |
|---|---:|---:|---:|---:|---:|
| 1. `abismo-key-road` (day → night) | `60 s` | **`69.45 FPS`** | `39.13 FPS` | `14.12 / 19.89 ms` | `0` |
| 2. `vice-city-downtown-1` (day → night, `motion=camera`) | `60 s` | **`55.81 FPS`** | `45.04 FPS` | `17.87 / 21.26 ms` | `0` |
| 3. `atlantic-coast` (day → night) | `60 s` | **`59.57 FPS`** | `34.65 FPS` | `16.40 / 21.94 ms` | `0` |
| 4. `port-gellhorn-road` (day → night) | `51 s` | **`59.80 FPS`** | `37.08 FPS` | `16.48 / 20.74 ms` | `0` |
| 5. `jason-house` (walkthrough, day → night) | `46 s` | **`55.56 FPS`** | `15.39 FPS` | `17.34 / 24.36 ms` | `7` *(cold interior stream)* |
| 6. `fast-drive` (`150 km/h`, Jason's House → Vice City) | `206 s` | **`46.32 FPS`** | `27.64 FPS` | `21.78 / 30.27 ms` | `6` *(cold cross-map stream)* |
| 7. `fast-drive` (`220 km/h`, Jason's House → Vice City, warm) | `140 s` | **`44.51 FPS`** | `30.38 FPS` | `22.79 / 30.98 ms` | **`0`** |

---

*See also: [AUTO-HARDWARE-MATRIX.md](AUTO-HARDWARE-MATRIX.md) (exact hardware tiers & Modern vs Legado calibration) and [LAUNCHER-GUIDE.md](LAUNCHER-GUIDE.md) (full user & AI tuning manual).*
