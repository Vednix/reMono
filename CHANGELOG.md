# Changelog

All notable changes to **reMono** and **reMono Launcher** are documented in this file.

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
