# reMono — Matriz Oficial do Auto-Hardware (`v1.3.8+` · Legado & Modern)

Este documento mapeia **todas as combinações de GPU, VRAM, CPU, RAM e Monitor** avaliadas pelo botão **Recomendado para seu PC (`Auto-Hardware`)** no **reMono Launcher**, os parâmetros exatos aplicados hoje em cada perfil, as **diferenças obrigatórias entre o motor Legado (`v1.3.x`) e o motor Modern (`v2.0+`)**, a regra de **arredondamento seguro de porcentagens** e o **histórico vivo de calibrações futuras**.

> **Referência de código (Legado `v1.3.8`):** `launcher/src/views.ts` (`classifyGpuComputeTier`, `computeRecommendedPresetPlan`, `ENTRY_GPU_OPT_SETTINGS`, `resolveAutoResolution`) e `launcher/src-tauri/src/settings.rs` (`views_ts_preset_tables_and_auto_hardware_keys_are_all_valid`).

---

## 1. Regras Gerais de Classificação & Segurança

### 1.1 Classificação do Poder de GPU (`classifyGpuComputeTier`)
| Tier | Critério de Detecção | Exemplos Reais |
|---|---|---|
| **`entry`** | `VRAM < 5.5 GB` **OU** GTX `7xx/9xx/1030/1050/1060/1630/1650/1660`, GT 10xx, MX, RTX 2050, RTX 3050 4–6 GB, RX `460–590 / 5500 / 5600 / 6400 / 6500`, Vega 8/11/56, Arc A3xx, iGPU UHD/Iris | GTX 1650 4 GB, GTX 1060 6 GB, GTX 1660 / 1660S 6 GB, RX 580 8 GB, RX 5600 XT 6 GB, RTX 3050 6 GB |
| **`mid`** | Não é `entry` e (`VRAM < 9.5 GB` **OU** RTX 3060 12 GB não-Ti / RX 7600 / Arc A750 / A770) | RX 5700 / 5700 XT 8 GB, RTX 2060S/2070/3060 Ti/3070/4060/4060 Ti 8 GB, RTX 5060 8 GB, RTX 3060 12 GB, RX 6600/6650/7600, Arc A770 |
| **`mid-high`** | `VRAM >= 9.5 GB` e não está em `entry`, `mid` ou `flagship` | RTX 3080 10 GB, RTX 4070 / 4070S 12 GB, RTX 5070 12 GB, RX 6700 XT / 6800 / 7700 XT / 7800 XT |
| **`flagship`** | `VRAM >= 11.5 GB` e RTX `3080 Ti / 3090 / 4070 Ti / 4080 / 4090 / 5070 Ti / 5080 / 5090 / 6000` ou RX `6800 XT / 6900 / 6950 / 7900 / 9070` | RTX 5070 Ti 16 GB, RTX 4080/4090/5080/5090, RX 7900 XTX, RX 9070 XT |

### 1.2 Regra de Resolução Nativa & Proporção (Aspect Ratio)
- O `Auto-Hardware` sempre prioriza a **resolução nativa do monitor** como saída (ex.: `1920×1080` em monitor 1080p) usando o **Upscaler (`DLSS / FSR / XeSS`)** para reduzir a resolução interna (ex.: `1280×720` interno em `1080p Quality`) — mantendo HUD, legendas e interface 100% nítidos sem borramento nem bordas pretas.
- Em monitores **menores que `1080p`** (ex.: `1680×1050`, `1600×900`, `1366×768`, `1280×800`, `1280×720`):
  - A saída respeita a **resolução nativa / proporção do monitor** (`resolveAutoResolution`, evitando bordas pretas em telas 16:10 como `1280×800` e `1680×1050`).
  - O **upscaler sobe automaticamente** para manter a resolução interna perto de **`~720p`** (nunca derrubando para `480p`/`540p`), evitando ao mesmo tempo o bug de `FSR/XeSS Native` bloqueado no Series S:
    - Monitores `~900p–1050p` (`1664×936`, `1680×1050`): **`Ultra Quality (77%)`** → `~1280×720` interno (`1296×800` em 16:10).
    - Monitores `720p–800p` (`1280×720`, `1280×800`, `1366×768`): **`DLSS Native (100% DLAA)`** em RTX (suportado em `SERIES_S_NATIVE_OUTPUTS`) ou **`FSR / XeSS Ultra Quality (77%)`** (`~992×560` / `~992×624` interno) em AMD/GTX/Intel.
- Em monitores `1440p` ou `4K` com GPUs `entry` ou `mid`, a saída é limitada a `1920×1080` (`mid-high` limita em `2560×1440` em monitores 4K; `flagship` libera `4K` nativo).
- **Exceção de teste controlado (Slot 4 GTX 1650):** o perfil `Slot 4` (`720p` nativo sem upscaler) é um preset manual de comparação 1:1 — **nunca** é sobrescrito pelo `Auto-Hardware`.

### 1.3 Regra de Pré-Carga de Shaders (`Preload`), RAM & ReBAR Direct Slab
| Condição de Hardware | `Preload` | `ReBAR Direct Slab` | `Deferred Drain` |
|---|---|---|---|
| `VRAM < 9.5 GB` **OU** `RAM <= 16 GB` | **`drawn` (Essencial · ~200 MB RAM)** | `Auto` (**Off** em `< 12 GB`) | `Off` em `< 16T` ou `< 20 GB RAM` |
| `VRAM >= 10 GB` e `RAM 24–32 GB` | `auto` (Equilibrado) | `Auto` (**On** em `>= 12 GB` c/ ReBAR BIOS) | `Auto` (`On` em `>= 16T` e `>= 20 GB RAM`) |
| `VRAM >= 12 GB` e `RAM >= 64 GB` | `all` / `auto` (Zero stutter) | `Auto` (**On** c/ ReBAR BIOS) | `Auto` (`On`) |

### 1.4 Regra de Arredondamento Seguro de Porcentagens (`v1.3.8+`)
Caso o usuário edite `settings.ini` manualmente ou informe um valor intermediário inválido em qualquer opção percentual, tanto o **Launcher** quanto o **Engine** arredondam automaticamente **para a porcentagem válida mais próxima para baixo (`floor`)** (ou para o mínimo válido se estiver abaixo do piso), sem nunca rejeitar o arquivo inteiro nem voltar silenciosamente para `100%`:

| Chave (`settings.ini`) | Passos Válidos Oficiais | Exemplo de Entrada Inválida → Resultado Aplicado |
|---|---|---|
| `draw_scale` | `20%, 30%, 40%, 50%, 60%, 70%, 80%, 90%, 100%, 125%, 150%` | `75%` → **`70%`** · `85%` → **`80%`** · `15%` → **`20%`** · `140%` → **`125%`** |
| `traffic_density` | `0%, 10%, 25%, 40%, 50%, 65%, 75%, 85%, 100%, 125%, 150%` | `60%` → **`50%`** · `45%` → **`40%`** · `70%` → **`65%`** |
| `crowd_density` | `0%, 10%, 25%, 40%, 50%, 65%, 75%, 85%, 100%, 125%, 150%` | `60%` → **`50%`** · `45%` → **`40%`** · `70%` → **`65%`** |

---

## 2. Matriz Completa do Auto-Hardware (`v1.3.8` · Legado)

> **Padrão de Frame Generation:** o Auto-Hardware sempre recomenda **`FG = Off`** primeiro (testar fluidez nativa), oferecendo checkbox opcional no modal de confirmação para já aplicar **`FG = 2×`** (`DLSS` em RTX, `XeSS` em Intel Arc, `FSR` em AMD/GTX; `Low-VRAM FG` ativado automaticamente em GPUs `4 GB` se `FG = 2×` for marcado).

| # | Perfil de Hardware (GPU · VRAM · Mesh/RT · CPU · RAM · Monitor) | Tier | Console | Saída → Interno | Upscaler | RT | Texturas | Draw / Traf / Mult | FPS Cap | Reflex / Lat. | Preload · Pool · Extras |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **1** | **GTX 1050 Ti / RX 560** · `4 GB` · Sem Mesh, Sem RT · `4C–6C` · `16 GB` · `1080p` | `entry` (Legacy 4 GB) | Series S | `1920×1080` → `~1120×624` | FSR Balanced (`58%`) | Off (SM 6.6) | **`-2`** | `60% / 40% / 40%` | `30` | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` (33 chaves) · `16 MiB` heaps · `VRS Auto` |
| **2** | **GTX 1650** · `4 GB` · **Mesh Nativo**, Sem RT · `R5 5600GT 6C/12T` (Multi-GPU) · `32 GB` · `1080p` | `entry` (4 GB) | Series S | `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` | Off (SM 6.6) | **`-1`** | `60% / 50% / 50%` | `60` | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` · `VRS Foveated` · `Copies <= 448 MiB` · `LARP_ADAPTER` |
| **3** | **RTX 3050 4 GB / 2050 4 GB** · `4 GB` · Mesh + RT + DLSS · `6C/12T` · `16 GB` · `1080p` | `entry` (4 GB) | Series S | `1920×1080` → `~1280×720` | DLSS Quality (`67%`) + Sharp `0.5` | Hardware DXR* | **`-1`** | `60% / 50% / 50%` | `60` | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` (*ver calibração futura #C1: RT em 4 GB) |
| **4** | **GTX 1060** · `6 GB` · **Sem Mesh** (Tier 1), Sem RT · `R5 4500 6C/12T` · `16 GB` · `1080p` | `entry` (Legacy 6 GB) | Series S | `1920×1080` → `~960×544` | FSR Performance (`50%`) + Sharp `0.5` | Off (SM 6.6) | **`-1`** | `60% / 50% / 50%` | `60` | Off / Lat `2` | `drawn` · **`streamBudget = 2400 MB`** (`<=16 GB` RAM) · `ENTRY_GPU_OPT` + `MESH_EMU_SHADOW_GI_OPT` (`GI=medium`, `DSSQ=0`) · WDDM Governor + faixa 6 GB (`Geom 448 / Stream 768 / Copies 384`) |
| **5** | **GTX 1660 / 1660 Super** · `6 GB` · **Mesh Nativo**, Sem RT · `6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | Series S | `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` | Off (SM 6.6) | **`-1`** | `70% / 65% / 65%` | `60` | Off / Lat `2` | `drawn` · **`streamBudget = 2800 MB`** · `ENTRY_GPU_OPT` |
| **6** | **RX 580 / RX 590** · `8 GB` · **Sem Mesh (Wave64)**, Sem RT · `6C/12T` · `16 GB` · `1080p` | `entry` (Polaris) | Series S | `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` | Off (SM 6.6) | **`-1`** | `70% / 65% / 65%` | `60` | Off / Lat `2` | `drawn` · `streamBudget = 2800 MB` · `ENTRY_GPU_OPT` · **`MESH_VS = auto (ON)`** |
| **7** | **RX 5600 XT** · `6 GB` · **Sem Mesh (RDNA 1)**, Sem RT · `6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | Series S | `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` | Off (SM 6.6) | **`-1`** | `70% / 65% / 65%` | `60` | Off / Lat `2` | `drawn` · `streamBudget = 2800 MB` · `ENTRY_GPU_OPT` · `MESH_VS = auto (OFF)` |
| **8** | **RTX 2060 6 GB / 3050 6 GB** · `6 GB` · Mesh + RT + DLSS · `6C/12T` · `16 GB` · `1080p` | `mid` (6 GB) | Series S | `1920×1080` → `~1280×720` | DLSS Quality (`67%`) | Hardware DXR | **`-1`** | `80% / 75% / 75%` | `60` | Off / Lat `2` | `drawn` · Reset limpo de `[untested]` · `ReBAR Off` |
| **9** | **RX 5700 / 5700 XT** · `8 GB` · **Sem Mesh (RDNA 1)**, Sem RT · `R5 5500 6C/12T` · `32 GB` · `1080p` | `mid` (8 GB Mesh-Emu) | Series S | `1920×1080` → `~960×544` | FSR Performance (`50%`) + Sharp `0.5` | Off (SM 6.6) | **`-1`** | **`70% / 50% / 50%`** | `60` | Off / Lat `2` *(Lat `1` c/ FG)* | `drawn` · **`streamBudget = 3072 MB`** · **`ENTRY_GPU_OPT` + `MESH_EMU_SHADOW_GI_OPT`** · `ring 256 MiB` · `WAVE_512` · `MESH_NO_OVERFLOW` · `HEAP_SCATTER=auto(off)` · `ANISO_16X=auto(off)` · `WET_FIREFLY_CLAMP` |
| **10** | **RX 6600 / 6650 XT / 7600** · `8 GB` · Mesh + RT · `6C/12T` · `16–32 GB` · `1080p` | `mid` (8 GB RT) | Series S | `1920×1080` → `~1280×720` | FSR Quality (`67%`) | Hardware DXR | **`-1`** | `80% / 75% / 75%` *(100% em 16T+)* | `60` | Off / Lat `1` | `drawn` · `ReBAR Off (<12 GB)` |
| **11** | **RTX 5060 / 4060 / 3070** · `8 GB` · Mesh + RT + DLSS · `i5-10400F 6C/12T` ou `R7 5700 8C/16T` · `24 GB` · `1440p` | `mid` (8 GB RT) | Series S | **`1920×1080`** (teto) → `~1280×720` | DLSS Quality (`67%`) | Hardware DXR | **`-1`** | `80%/75%/75%` (`<=12T`) · `100%` (`16T+`) | `60` | On / Lat `1` | `drawn` · `ReBAR Off (<12 GB)` · Reset limpo de `[untested]` |
| **12** | **RTX 3060 12 GB / RX 7600 XT 16 GB / Arc A770 16 GB** · `12–16 GB` · Mesh + RT · `6C–8C` · `32 GB` · `1440p` | `mid` (`12 GB+`) | **Series X** | **`1920×1080`** (teto) → `~1280×720` *(XeSS 77% em Arc)* | DLSS/FSR Q · XeSS UQ | Hardware DXR | **Full** | `80%/75%/75%` (`<=12T`) · `100%` (`16T+`) | `60` | On (NV) / Lat `1` | `auto` (`drawn` se `RAM <= 16 GB`) · **`ReBAR On`** |
| **13** | **RTX 3080 10 GB** · `10 GB` · Mesh + RT + DLSS · `8C/16T` · `32 GB` · `1440p/4K` | `mid-high` (10 GB) | Series S | Até `2560×1440` → `~1712×960` | DLSS Quality (`67%`) | Hardware DXR | **Full** | `100% / 100% / 100%` | `60` | On / Lat `1` | `auto` (`drawn` se `RAM <= 16 GB`) · `ReBAR Off (<12 GB)` |
| **14** | **RTX 4070 / 5070 12 GB · RX 7800 XT 16 GB** · `12–16 GB` · Mesh + RT · `8C/16T` · `32 GB` · `1440p/4K` | `mid-high` (`12 GB+`) | **Series X** | Até `2560×1440` (teto em 4K) | DLSS/FSR Quality (`67%`) | Hardware DXR | **Full** | `100% / 100% / 100%` | `60` | On (NV) / Lat `1` | `auto` · **`ReBAR On`** |
| **15** | **RTX 5070 Ti 16 GB / 4080 / 4090 / 5080 / 5090 · RX 7900 XTX / 9070 XT** · `16–32 GB` · `8C/16T+` · `32–64 GB` · `1440p/4K` | `flagship` | **Series X** | **Nativa** (`1440p` ou `4K`) | DLSS/FSR Quality (`67%`) | Hardware DXR | **Full** | `100% / 100% / 100%` | `60` | On (NV) / Lat `1` | `auto/all` · **`ReBAR On`** *(usuário pode subir para PS5 Pro / 120 FPS / RR Ultra no 1-clique)* |

---

## 3. Diferenças Obrigatórias no Auto-Hardware: Motor Legado (`v1.3.x`) vs Motor Modern (`v2.0+`)

No reMono Dual-Engine (`v2.0+`), o mesmo PC pode receber **parâmetros diferentes** no `Auto-Hardware` dependendo do motor escolhido pelo usuário (`Automático / Modern / Legado`):

| Classe de Hardware | Motor Recomendado | Comportamento no **Legado (`v1.3.x`)** | Comportamento no **Modern (`v2.0+`)** |
|---|---|---|---|
| **Sem Mesh Shaders DX12** (`GTX 1060 6 GB`, `RX 5700 8 GB`, `RX 580 8 GB`, `RX 5600 XT`) | **Legado obrigatório** *(Modern exibe alerta `modernUnsupported`)* | Ativa `mesh_emu` (`256 MiB` em 8 GB mesmo c/ FG; `192 MiB` em 6 GB; `32 MiB` em 4 GB), `LARP_REMONO_MESH_VS=auto` (ON só em Polaris/Vega Wave64), `Textures -1` em 8 GB Mesh-Emu + `80%/75%/75%` em `<=12T`, `LARP_REMONO_WET_FIREFLY_CLAMP=1` | Não suportado (requer Mesh Shaders Tier 1 em hardware); botão 1-clique redireciona para Legado |
| **4 GB com Mesh Shaders Nativo** (`GTX 1650 4 GB`, `RTX 3050 4 GB`) | **Modern (prioritário)** ou Legado | `Series S`, `1080p FSR Quality` (`~720p`), `Textures -1`, `60%/50%/50%`, `VRS Foveated`, `Pool::Copies <= 448 MiB`, `16 MiB` heaps, `ENTRY_GPU_OPT_SETTINGS` | **Modern libera `~826 MB` extras de VRAM dedicada** via `set_beside` + zero tradução DXIL em runtime + menor overhead de CPU em 6C/12T — pode calibrar `draw/traffic/crowd` menos agressivo e `stream_budget` próprio do Modern (`<= 3.150 MB` VRAM alvo) |
| **6 GB com Mesh Shaders Nativo** (`GTX 1660 / 1660S`, `RTX 2060 6 GB`) | **Modern (prioritário)** ou Legado | `Series S`, `1080p Quality`, `Textures -1`, `streamBudget = 2800 MB`, `70%/65%/65%` | Menor pressão de CPU e memória (`render.pack` nativo); pode testar `draw/traffic/crowd` mais alto (`80–100%`) mantendo `Textures -1` para zero spill abaixo de `~5,2 GB` DXGI |
| **8 GB com RT + Monitor 1440p** (`RTX 5060 8 GB`, `RTX 4060 / 3070 8 GB`) | **Modern (prioritário)** ou Legado | `Series S`, teto `1080p` (`DLSS Q`), `Textures -1`, `80%/75%/75%` em `<=12T`, `ReBAR Off`, `Preload = drawn` | Menor pegada de VRAM/CPU no Modern pode permitir avaliar `1440p DLSS Performance/Balanced` em futuros testes de campo (manter `Textures -1` e `ReBAR Off` até validar `< 7,2 GB` sem spill) |
| **12–16+ GB Flagship** (`RTX 5070 Ti`, `4080/4090`, `5080/5090`, `RX 7900 XTX`) | **Modern** (maior FPS nativo CPU-bound) ou **Legado** (paridade consolidada) | `Series X`, nativa (`1440p`/`4K`), `DLSS Q`, `Textures Full`, `ReBAR On`, `Preload = auto` | Mesma qualidade visual 1:1 com `+20–30%` de FPS nativo em cenários CPU-bound; usar `reflex = off` sempre que `FG = off` para evitar `reflex_ms` desnecessário |

---

## 4. Histórico de Calibrações & Backlog de Futuras Calibrações

### Calibrações Já Aplicadas
- **`v1.3.7` (2026-12-30):** corrigidos passos `%` inválidos (`65%/75%/85%` em `draw_scale` → `60%/70%/80%`; `45%/60%/70%` em `traffic/crowd` → `40%/50%/65%/75%`); adotada regra de resolução nativa do monitor `1080p` + `FSR Quality` (~720p interno) nas GPUs `entry`; adicionadas 5 chaves seguras de economia de GPU (`volumetrics_raymarch_quality`, `water_reflection_ssr`, etc.).
- **`v1.3.8` (2026-12-31):**
  - Corrigido bug crítico de aborto silencioso em `ENTRY_GPU_OPT_SETTINGS` (`people_texture_limit`, `people_props_texture_limit`, `sharper_textures`) + trava em `saveSettingsBatch()`.
  - **RX 5700 / 8 GB Mesh-Emu (`<= 12T`):** calibrado para `Textures -1` + `80% / 75% / 75%` + `ring 256 MiB` mesmo com FG ativo (corrigindo `shared_mb = 2.034 MB`, `dropped = 1.865`, `cpu_detiled = 108 MB/s` e `1.667` overflows de ring em `1080p`).
  - Adicionado arredondamento seguro para baixo (`floor`) de porcentagens em `settings.ini` (Engine + Launcher).
- **`v1.3.9` (2026-12-31):**
  - **Calibração física RX 5700 (`1920×1080` · VIrage `fast-drive` `150 + 220 km/h`):** promovido o sweetspot validado (`FSR Performance 50%` + `sharpening 0.5` + `Textures -1` + `streamBudget = 3072 MB` + `ENTRY_GPU_OPT_SETTINGS` + `MESH_EMU_SHADOW_GI_OPT_SETTINGS` + `70% / 50% / 50%` + `Frame Latency 2` sem FG) somado às otimizações de motor (`LARP_REMONO_MESH_WAVE_512`, `LARP_REMONO_MESH_NO_OVERFLOW`, auto-off de `HEAP_SCATTER` e `ANISO_16X` em GPUs `mesh_emulated`) — elevou FPS nativo em alta velocidade de **`24,16` → `31,07 FPS` (`+28,6%`, Classic) / `32,16 FPS` (`+33,1%`, com `MESH_VS=1`, `220 km/h: 32,63 FPS`, `0` overflows)**, derrubou hitches `>50 ms` em **`-89,8%` a `-94,1%` (`354 → 21–36`)**, reduziu VRAM média em **`-218 MB`** (`0` recusas) e elevou **FSR FG 2× para `28,78` nativos (`~57,6 FPS` exibidos, `+20,64 ms` input lag extra)**.
  - Adicionados `LARP_REMONO_MESH_NO_OVERFLOW` (elimina prédios piscando), `LARP_REMONO_MESH_WAVE_512` (ondas 512 draws + rotação de slab cross-list), `WET_FIREFLY_CLAMP` 3×3 `top4` mediana exata e sidecar opt-in `LARP_REMONO_SOFT_SUN_SHADOWS=1` (PCF 5-tap preservando PCSS original, default OFF).

### Próximas Calibrações Planejadas (A Medir em Campo)
| ID | Hardware Alvo | Hipótese / Ajuste a Validar | Métrica de Aprovação |
|---|---|---|---|
| **#C1** | **RTX 3050 4 GB / RTX 2050 4 GB** | Avaliar se `rt = 'off'` deve ser o padrão no `Auto-Hardware` em GPUs `4 GB` mesmo com suporte DXR (BVH de RT consome `~800–950 MB` de VRAM, estourando facilmente `3,25 GB` DXGI). | Zero spill / zero crash em 1080p Quality com `Textures -1` |
| **#C2** | **RTX 5060 8 GB em monitor 1440p (`i5-10400F` / `R7 5700`)** | Comparar `1080p DLSS Q` vs `1440p DLSS Balanced/Performance` com `Textures -1` (em Legado e Modern) para decidir se o teto 1080p pode subir para 1440p no Modern sem spill PCIe. | `VRAM < 7,1 GB`, `Shared < 1,2 GB`, `1% Low >= 30 FPS`, imagem mais nítida em monitor 1440p |
| **#C3** | **Reflex Off com FG Off em `mid` / `high`** | Hoje `entry` já aplica `reflex = off` + `frameLatency = 2` quando `FG = off`, mas `mid (8 GB+)` e `high` ainda deixam `reflex = on` em NVIDIA. Validar ganho de FPS/1% Low desligando Reflex automaticamente quando `FG = off` (e reativando quando `FG = 2×/3×/4×`). | Ganho consistente de FPS nativo e 1% Low sem aumento perceptível de input lag |
| **#C4** | **GTX 1650 4 GB (Modern vs Legado)** | Comparar `Auto-Hardware` do Legado vs Modern na GTX 1650 4 GB (com `R5 5600GT` Multi-GPU) após o ajuste `set_beside` (`<= 3.150 MB` VRAM) para calibrar `draw/traffic/crowd` específicos por motor. | `>= 30 FPS` nativos estáveis em `1080p FSR Q` (`~720p` interno) com `0` OOM |
| **#C5** | **RX 5700 8 GB (`v1.3.8` em `1920×1080`)** | Medir ao vivo na RX 5700 física o ganho do novo Auto-Hardware (`Textures -1` + `80%/75%/75%` + `ring 256 MiB` + `WET_FIREFLY_CLAMP`) em `1920×1080` FG OFF e FG 2× (incluindo chuva). | Queda drástica em `shared_mb` e `cpu_detiled`, `0` overflows, `0` fireflies brancos na chuva |
