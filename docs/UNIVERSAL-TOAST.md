# UniversalToast ABI v1 (`universal_toast_v1`)

**UniversalToast** is a lightweight, zero-dependency C ABI that lets any mod (`VarIableWeather`, `Kerosene`, `VISE`, `ViceHook`, custom plugins) render native-looking, smooth Toastr-style notifications through the active host/emulator (`reMono Modern`, `reMono Legacy`, or any compatible build) — without linking against host libraries or drawing conflicting overlays.

## Discovery (Zero Link Dependency)

At runtime, a mod probes loaded modules in the current process for the exported symbol `universal_toast_v1`:

```c
#include "universal_toast.h"
// Use GetProcAddress(hMod, "universal_toast_v1") across EnumProcessModules().
// If NULL, the host does not support UniversalToast — fall back silently.
```

## Slots & Behavior

| Slot | Value | Position | Stacking / Pinned Behavior |
| :--- | :---: | :--- | :--- |
| **`TopQuick`** | `0` | Top-center | Compact pill with Toastr fade-in/slide-in + fade-out. Stacks up to **3 simultaneous toasts** vertically; a 4th replaces the oldest. Use `FLAG_REPLACE_BY_TAG` + `tag_id` to update in-place (e.g. `PageUp`/`PageDown` weather changes). |
| **`BottomWide`** | `1` | Bottom-center | Wide sleek status/controls bar (ideal for Freecam / tool hotkeys). Supports **pinned mode** (`duration_ms = 0`) until dismissed with `FLAG_CLEAR_TAG`. |

## Quick Example (Mod -> reMono)

```c
UniversalToastV1 toast = {
    .abi_version = UNIVERSAL_TOAST_ABI_V1,
    .size        = sizeof(UniversalToastV1),
    .slot        = UNIVERSAL_TOAST_SLOT_TOP_QUICK,
    .tone        = UNIVERSAL_TOAST_TONE_INFO,
    .flags       = UNIVERSAL_TOAST_FLAG_REPLACE_BY_TAG,
    .duration_ms = 3200,
    .tag_id      = 0x5657_544F_4153_5401ULL,
    .keycap_ptr  = "WEATHER",
    .keycap_len  = 7,
    .label_ptr   = "Thunderstorm (Dev)",
    .label_len   = 18,
    .status_ptr  = "ACTIVE",
    .status_len  = 6,
};
fn_universal_toast_v1(&toast);
```
