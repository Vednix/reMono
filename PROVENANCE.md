# reMono — Code Provenance & Attribution

This document provides a technical breakdown of **original `reMono` engineering** versus **inherited and adapted GPL-3.0-or-later community contributions**.

> [!NOTE]
> **Attribution & Repository Safety Notice:**
> `reMono` builds upon and incorporates fixes licensed under **GPL-3.0-or-later** from prior open-source community compatibility-layer projects (including the founding compatibility layer, performance/streaming forks, shader translation fixes, and built-in ultrawide modules).
>
> For privacy and repository safety reasons, **we do not directly name or link specific prior community repositories here**. We sincerely apologize to every original project, author, and maintainer for omitting direct project names — this precaution is taken strictly to protect the continuity and safety of this repository while fully honoring the **GPL-3.0-or-later** license and keeping all source code open and auditable.
>
> **Hosting Notice:** At this time, `reMono` has no self-hosted Git server yet and is hosted exclusively on GitHub. If a self-hosted Git server is launched in the future to keep the project maintained outside GitHub, users will be notified via **Fluxer.Name ([fluxer.name/vednix](https://fluxer.name/vednix))**.

---

## 1. Content Statement

- **No game files:** This repository and its release packages contain **no original game executables, game DLLs, game data/archives, encrypted keys, proprietary SDK binaries, saves, or shader caches**. You supply your own copy of the title.
- **No disk modification of game binaries:** Every runtime optimization `reMono` applies is performed strictly **in memory at load time**. Original files of The Game on disk are never altered or redistributed.
- **Replacement shaders:** `shaders/replace/` holds replacement HLSL (with `.views` and `.interface` files) for title programs whose translation is the wrong shape. As the folder's own `README.md` says, some were written by hand and others were made from the layer's own shader translation output and then edited. They are inherited from earlier community work and extended here, and are distributed under GPL-3.0-or-later. Release packages include them compiled, in a `shader-replace/` folder, built from this source. This project does not claim they are independently authored.
- **Third-party runtimes:** Microsoft D3D12 Agility SDK, NVIDIA DLSS / Streamline, AMD FidelityFX, Intel XeSS, SDL3, and optional unlockers are **never committed** to this repository or bundled in release ZIPs; users fetch them directly from official/verified sources with pinned SHA-256 verification. Full release packages (`-win64-full.zip`) bundle only the minimal open-source/redistributable build-runtime stubs required to launch the executables (`WebView2Loader.dll` under the MIT license, and MinGW GCC runtime libraries `libstdc++-6.dll`, `libgcc_s_seh-1.dll`, `libwinpthread-1.dll` under the GPL-3.0 GCC Runtime Library Exception).

---

## 2. Inherited & Adapted Community Components (GPL-3.0-or-later)

To respect the license and remain transparent about what was adapted versus written from scratch:

- **Core HLE, D3D12.X translation, RDNA2→DXIL shader translator & loader:** Inherited from the founding open-source community compatibility layer and subsequent community maintenance branches (`crates/larp-hle`, `crates/larp-gpu`, `crates/larp-shader`, `crates/larp-loader`, `crates/larp-formats`, `crates/larp-game`).
- **Async worker scheduling, memory/streaming & shadow/upscaler improvements:** Selected runtime improvements adapted from community performance branches under GPL-3.0-or-later — including `LARP_DEFER_LISTS=1`, demand-driven translator scheduling, GPU detile scratch reuse + startup prewarm, coalesced per-phase `CopyBatch` uploads, 2-way `HeldLately` / expanded `USED_LATELY` list caches, pooled `query::CHUNK_POOL`, scoped Enhanced Buffer Barriers on card constant copies, `PlanScratch` submission planning, `Rewriting` writer priority elevation, opt-in Dynamic LPT / 4-way lighting & phase-11 subrender splits, sharded heap pools, off-lock `VirtualFree` + `WarmPool` pager, AVX2/FMA XMA FFT, lock-free APU slots, event-driven DSP `Condvar`, batched DirectStorage writes, non-POT Series S shadow fixes, moving-shadow compute shader reconstruction, reactive-mask barrier transitions (`dlss/bias_mask.rs`), and experimental DLSS 5 Neural Rendering (`dlss/nr*`).
- **Built-in Ultrawide Module (`crates/larp-ultrawide`):** Adapted under GPL-3.0-or-later for 21:9 / 32:9 aspect-ratio and HUD scaling.
- **Third-party Opus (`third-party/opus-1.5.2`):** Retains its original BSD-3-Clause license.

---

## 3. Original `reMono` Engineering & Optimizations (by Vednix)

All items below were researched, implemented, and A/B validated directly in `reMono` (individually toggleable via `LARP_REMONO_*` environment variables where applicable):

### A. Exclusive In-Memory CPU Micro-Optimizations (`apps/larp/src/hooks.rs`, `apps/larp/src/heap_events.rs`, `crates/larp-loader/src/tls.rs`)
1. **`LARP_REMONO_INLINE_TLS` v2:** Allocates verified Win32 TEB `TlsSlots` (`< 64`, live canary validated) to inline **100% of static TLS thunks** (`thunked = 0 / 53,246`).
2. **`LARP_REMONO_NO_CLWB`:** Bypasses console UMA `CLWB` cache-writeback loops that needlessly flush warm CPU caches to DRAM on discrete-GPU PCs.
3. **`LARP_REMONO_AUDIO_NO_NTSTORE` & `LARP_REMONO_NTSTORE_MEMSET`:** Converts short non-temporal streaming stores (`vmovntps`/`vmovntdq` + `sfence`) into L1-cached `vmovaps`/`vmovdqa`.
4. **`LARP_REMONO_NO_REDUNDANT_MFENCE`:** Removes 17 redundant `mfence` + 3 `sfence` barriers already serialized under x86-64 TSO.
5. **`LARP_REMONO_TTAS_SPINLOCK` & `LARP_REMONO_TEST_BEFORE_LOCK_AND`:** Upgrades global spinlocks to Test-and-Test-and-Set (`pause`) and adds read-before-write fast paths before atomic bitmask writes to eliminate multi-core cache-line bouncing.
6. **`LARP_REMONO_DAG_AVX2_SPARSE`, `LARP_REMONO_INLINE_HELPERS`, `LARP_REMONO_COALESCE_LOCK_BITSET`, `LARP_REMONO_LOCAL_XCHG_MOV`, `LARP_REMONO_SCARLETT_W3`, `LARP_REMONO_SCARLETT_W4`:** Targeted AVX2 sparse bit-sliced loops, hot leaf helper inlining, coalesced atomic bitsets, and stack-local store simplification.
7. **`LARP_REMONO_SIMD_VIEWFINISH` & `LARP_REMONO_FAST_MATBIND`:** SSE2 SwissTable lookup + asymmetric `FlushProcessWriteBuffers` material binding.

### B. D3D12 Translation, Anti-Stutter Streaming & Async Pipeline Engine (`crates/larp-gpu/src/`)
1. **`LARP_REMONO_DRAW_FAST` & `LARP_REMONO_DRAW_FAST2`:** Dual-lane SSE4.2 CRC32C `shape_hash`, hoisted `table_lists` / `user_data`, precomputed `TablePlan` / `HostPipeline` metadata, and zero-`Arc`-bounce indirect shadows.
2. **`LARP_REMONO_OBJECT_DIRECT_SLAB`:** 16 MiB `GPU_UPLOAD` slab pool (`ownedslab.rs`) eliminating synchronous `CreateCommittedResource` hitches during streaming.
3. **`LARP_REMONO_BATCH_GPU_DETILE`, `LARP_REMONO_BURST_TEX_PREMAKE`, `LARP_REMONO_MIPS_BUDGET`, `LARP_REMONO_HEAPFEED_FAST`:** Batched GPU detiling, per-submission mip slicing (`Op::Shows`), and zero-alloc `SmallVec` heapfeed intervals.
4. **Zero-Stutter Async Compilation & Splash Polish:** `LARP_ASYNC_BLENDED=1`, LIFO priority queue for on-screen PSOs, lock-free disk-blob checks, NVIDIA background compiler affinity pinning (`LARP_NV_COMPILER_PIN`), non-blocking background logger (`larp-log`), monotonic startup shader progress with full counts, borderless taskbar Z-order fix, post-confirm splash hold, and high-contrast floating glass badge shader.

### C. Independent Native `reMono Launcher`, Offline `warm-pipelines` & HUD (`launcher/`, `crates/larp-gpu/src/overlay/`)
1. **Offline `reMono.exe warm-pipelines --catalog`:** Builds D3D12 PSO blobs offline with RAM-capped batch slicing (`LARP_REMONO_WARM_BATCH`, `LARP_REMONO_WARM_RAM_FLOOR_GB`) without opening a game window or bloating startup catalogs.
2. **Independent Native Tauri v2 + Rust `reMono-Launcher.exe`:** Instant pre-warmed startup (< 50 ms), automatic GitHub release check + customizable Git/fork URL, auto OS locale detection (`en` default / `pt-BR`), 1-click Ray Tracing selector, 3-tier shader compiler, interactive click-to-capture keybind remapper, fork-resilient mod manager, explicit UAC confirmation dialogs, dedicated **Saves & Auto-Backup Manager** (inline rename, dual checkpoint/game-save timestamps, bundled config snapshots with optional restore, and configurable auto-backup on exit), and custom `reMono` branding/icons.
3. **4-Mode Performance HUD (`F9`) & Telemetry:** Transparent floating Mini HUD, rolling 60s average FPS, CPU process/system/busiest-thread readouts, live world coordinates & movement speed logging, and structured per-session diagnostics (`session-*/` with `game.log`, `profile.json`, `metrics.csv`, optional `frames.csv`).
