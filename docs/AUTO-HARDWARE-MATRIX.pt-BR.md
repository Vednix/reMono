# reMono — Matriz Oficial do Auto-Hardware (`v1.3.8` Legado & `v2.0` Modern)

<p>
  <a href="AUTO-HARDWARE-MATRIX.md"><img src="https://img.shields.io/badge/%F0%9F%87%BA%F0%9F%87%B8_Read_in_English-1d4ed8?style=flat-square" alt="Read in English"></a>
</p>

Este documento mapeia **todas as combinações de GPU, VRAM, CPU, RAM, Monitor e Motor (`Modern` vs `Legado`)** avaliadas pelo botão **Recomendado para seu PC (`Auto-Hardware`)** no **reMono Launcher**, os parâmetros exatos aplicados em cada perfil, a regra de **arredondamento seguro para baixo (`floor`)** de porcentagens e o **histórico vivo de calibrações**.

> **Referência de código (`v2.0` Dual-Engine):** `launcher/src/views.ts` (`resolveActiveEngineForAuto`, `classifyGpuComputeTier`, `computeRecommendedPresetPlan`, `ENTRY_GPU_OPT_SETTINGS`, `resolveAutoResolution`), `launcher/src-tauri/src/settings.rs` (`floor_percent_choice`, `views_ts_preset_tables_and_auto_hardware_keys_are_all_valid`) e `modern/crates/remono-pc/src/settings/mod.rs` (`floor_percent_choice`).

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
- No **Modo Simples**, o seletor de resolução filtra automaticamente opções compatíveis com a proporção do monitor; no **Modo Avançado**, libera todas (`960×540` até `5120×2880` 5K) com alerta inline caso a proporção divirja `> 4%`.
- **Exceção de teste controlado (Slot 4 GTX 1650):** o perfil `Slot 4` (`720p` nativo sem upscaler) é um preset manual isolado para comparação 1:1 — **nunca** é misturado nem sobrescrito pelo `Auto-Hardware`.

### 1.3 Regra de Pré-Carga de Shaders (`Preload`), RAM & ReBAR Direct Slab
| Condição de Hardware | `Preload` | `ReBAR Direct Slab` | `Deferred Drain` |
|---|---|---|---|
| `VRAM < 9.5 GB` **OU** `RAM <= 16 GB` | **`drawn` (Essencial · ~200 MB RAM)** | `Auto` (**Off** em `< 12 GB`) | `Off` em `< 16T` ou `< 20 GB RAM` |
| `VRAM >= 10 GB` e `RAM 24–32 GB` | `auto` (Equilibrado) | `Auto` (**On** em `>= 12 GB` c/ ReBAR BIOS) | `Auto` (`On` em `>= 16T` e `>= 20 GB RAM`) |
| `VRAM >= 12 GB` e `RAM >= 64 GB` | `all` / `auto` (Zero stutter) | `Auto` (**On** c/ ReBAR BIOS) | `Auto` (`On`) |

### 1.4 Regra de Arredondamento Seguro para Baixo (`floor`) em `settings.ini`
Caso o usuário edite `settings.ini` manualmente com uma porcentagem intermediária inválida, tanto o **Launcher** quanto **ambos os motores (`Legado` + `Modern`)** arredondam automaticamente **para a porcentagem válida mais próxima para baixo (`floor`)** (ou para o piso mínimo se estiver abaixo), sem nunca rejeitar o arquivo nem reverter para `100%`:

| Chave (`settings.ini`) | Passos Válidos Oficiais | Exemplo de Entrada Intermediária → Resultado Aplicado |
|---|---|---|
| `draw_scale` / `draw_distance` | `20%, 30%, 40%, 50%, 60%, 65%, 70%, 75%, 80%, 85%, 90%, 100%, 125%, 150%` | `72%` → **`70%`** · `15%` → **`20%`** · `140%` → **`125%`** |
| `traffic_density` / `crowd_density` | `0%, 10%, 25%, 40%, 45%, 50%, 60%, 65%, 70%, 75%, 85%, 100%, 125%, 150%` | `62%` → **`60%`** · `95%` → **`85%`** |
| `panel_scale` | `75%, 100%, 125%, 150%, 200%` *(Modern aceita `50%..250%`)* | `90%` → **`75%`** · `110%` → **`100%`** |

---

## 2. Matriz Completa do Auto-Hardware (`Legado v1.3.8` vs `Modern v2.0`)

> **Motor Ativo (`resolveActiveEngineForAuto`):** o `Auto-Hardware` lê qual motor está selecionado (`Modern` vs `Legado`) e aplica a calibração específica do motor. **Frame Generation** começa sempre em **`Off`** (nativo primeiro), com checkbox opcional de `FG 2×` no modal de confirmação (`Low-VRAM FG` automático em 4 GB).

| # | Perfil de Hardware (GPU · VRAM · Mesh/RT · CPU · RAM · Monitor) | Tier | Motor Recomendado | Console · Saída → Interno | Upscaler · RT · Texturas | Draw / Traf / Mult (**Legado** → **Modern**) | Reflex / Lat. (**Legado** → **Modern**) | Preload · Pool · Extras |
|---|---|---|---|---|---|---|---|---|
| **1** | **GTX 1050 Ti / RX 560** · `4 GB` · Sem Mesh, Sem RT · `4C–6C` · `16 GB` · `1080p` | `entry` (Legacy 4 GB) | **Legado obrigatório** | Series S · `1920×1080` → `~1120×624` | FSR Balanced (`58%`) · RT Off · **`-2`** | `60% / 40% / 40%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` (33 chaves) · `16 MiB` heaps · `30 FPS` |
| **2** | **GTX 1650** · `4 GB` · **Mesh Nativo**, Sem RT · `R5 5600GT 6C/12T` (Multi-GPU) · `32 GB` · `1080p` | `entry` (4 GB) | **Modern** (prioritário) ou Legado | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | **`60% / 50% / 50%`** → **`70% / 65% / 65%`** | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` · `LARP_ADAPTER` · Modern: `set_beside` + `Space` L0 spillover (`<= 3,15 GB` VRAM alvo) |
| **3** | **RTX 3050 4 GB / 2050 4 GB** · `4 GB` · Mesh + RT + DLSS · `6C/12T` · `16 GB` · `1080p` | `entry` (4 GB) | **Modern** ou Legado | Series S · `1920×1080` → `~1280×720` | DLSS Quality (`67%`) + Sharp `0.5` · RT DXR* · **`-1`** | **`60% / 50% / 50%`** → **`70% / 65% / 65%`** | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` · Modern `set_beside` + `Space` L0 *(ver #C1)* |
| **4** | **GTX 1060** · `6 GB` · **Sem Mesh** (Tier 1), Sem RT · `R5 4500 6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | **Legado obrigatório** | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | `70% / 65% / 65%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · **`streamBudget = 2800 MB`** · `ring 192 MiB` · `ENTRY_GPU_OPT` |
| **5** | **GTX 1660 / 1660 Super** · `6 GB` · **Mesh Nativo**, Sem RT · `6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | **Modern** (prioritário) ou Legado | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | **`70% / 65% / 65%`** → **`80% / 75% / 75%`** | Off / Lat `2` | `drawn` · **`streamBudget = 2800 MB`** · `ENTRY_GPU_OPT` |
| **6** | **RX 580 / RX 590** · `8 GB` · **Sem Mesh (Wave64)**, Sem RT · `6C/12T` · `16 GB` · `1080p` | `entry` (Polaris) | **Legado obrigatório** | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | `70% / 65% / 65%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · `streamBudget = 2800 MB` · **`LARP_REMONO_MESH_VS=auto (ON)`** |
| **7** | **RX 5600 XT** · `6 GB` · **Sem Mesh (RDNA 1)**, Sem RT · `6C/12T` · `16 GB` · `1080p` | `entry` (6 GB) | **Legado obrigatório** | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) + Sharp `0.5` · RT Off · **`-1`** | `70% / 65% / 65%` · *(N/A Modern)* | Off / Lat `2` | `drawn` · `streamBudget = 2800 MB` · `MESH_VS=auto (OFF)` |
| **8** | **RTX 2060 6 GB / RTX 3050 8 GB** · `6–8 GB` · Mesh + RT + DLSS · `i5-14400 / 6C–10C` · `16 GB` · `1080p` | `mid` (RT Entrada) | **Modern** ou Legado | Series S · `1920×1080` → `~1120×624` | DLSS Balanced (`58%`) · RT DXR · **`-1`** · RR Off · VRS Off | **`80% / 75% / 75%`** | Off / Lat `2` | `drawn` · `ENTRY_GPU_OPT` (33 chaves) · `ReBAR Off (<12 GB)` |
| **9** | **RX 5700 / 5700 XT** · `8 GB` · **Sem Mesh (RDNA 1)**, Sem RT · `R5 5500 6C/12T` · `32 GB` · `1080p` | `mid` (8 GB Mesh-Emu) | **Legado obrigatório** | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) · RT Off · **`-1`** | `80% / 75% / 75%` · *(N/A Modern)* | Off / Lat `1` | `drawn` · **`ring 256 MiB` (mesmo c/ FG)** · **`WET_FIREFLY_CLAMP=1`** · `ReBAR Off` |
| **10** | **RX 6600 / 6650 XT / 7600** · `8 GB` · Mesh + RT · `6C/12T` · `16–32 GB` · `1080p` | `mid` (8 GB RT) | **Modern** ou Legado | Series S · `1920×1080` → `~1280×720` | FSR Quality (`67%`) · RT DXR · **`-1`** | **`80% / 75% / 75%`** → **`90% / 85% / 85%`** *(100% em 16T+)* | Off / Lat `1` | `drawn` · `ReBAR Off (<12 GB)` |
| **11** | **RTX 5060 / 4060 / 3070** · `8 GB` · Mesh + RT + DLSS · `i5-10400F 6C/12T` ou `R7 5700 8C/16T` · `24 GB` · `1440p` | `mid` (8 GB RT) | **Modern** (prioritário) ou Legado | Series S · **`1920×1080`** (teto) → `~1280×720` | DLSS Quality (`67%`) · RT DXR · **`-1`** · **RR On** *(RTX 40/50)* · VRS Off | `<=12T`: **`80/75/75%`** → **`90/85/85%`** · `16T+`: `100%` | On → **Off** (FG Off) / Lat `1` | `drawn` · `ReBAR Off (<12 GB)` *(ver #C2 p/ 1440p Modern)* |
| **12** | **RTX 3060 12 GB / RX 7600 XT 16 GB / Arc A770 16 GB** · `12–16 GB` · `6C–8C` · `32 GB` · `1440p` | `mid` (`12 GB+`) | **Modern** ou Legado | **Series X** · **`1920×1080`** (teto) | DLSS/FSR Q · XeSS UQ · RT DXR · **Full** · **RR On** *(RTX)* · VRS Off | `<=12T`: **`80/75/75%`** → **`90/85/85%`** · `16T+`: `100%` | On → **Off** (FG Off) / Lat `1` | `auto` (`drawn` se `RAM <= 16 GB`) · **`ReBAR On`** |
| **13** | **RTX 3080 10 GB** · `10 GB` · Mesh + RT + DLSS · `8C/16T` · `32 GB` · `1440p/4K` | `mid-high` (10 GB) | **Modern** ou Legado | Series S · Até `2560×1440` | DLSS Quality (`67%`) · RT DXR · **Full** · **RR On** · VRS Off | `100% / 100% / 100%` | On → **Off** (FG Off) / Lat `1` | `auto` · `ReBAR Off (<12 GB)` |
| **14** | **RTX 4070 / 5070 12 GB · RX 7800 XT 16 GB** · `12–16 GB` · `8C/16T` · `32 GB` · `1440p/4K` | `mid-high` (`12 GB+`) | **Modern** ou Legado | **Series X** · Até `2560×1440` (teto em 4K) | DLSS/FSR Q · RT DXR · **Full** · **RR On** *(RTX)* · VRS Off | `100% / 100% / 100%` | Default → **Off** (FG Off) / Lat `1` | `auto` · **`ReBAR On`** |
| **15** | **RTX 5070 Ti 16 GB / 4080/4090/5080/5090 · RX 7900 XTX / 9070 XT** · `16–32 GB` · `8C/16T+` · `32–64 GB` · `1080p/1440p/4K` | `flagship` | **Modern** (+24–28% FPS CPU) ou Legado | **Series X** · **Nativa** (`1080p`/`1440p`/`4K`) | `1080p`: **UQ (77%)** · `1440p`: **Q (67%)** · `4K`: **Perf (50%)** *(Bal 58% em 4090/5090)* · **RR On** *(RTX)* · VRS Off · **Full** | `100% / 100% / 100%` | Default → **Off** (FG Off) / Lat `1` | `auto/all` · **`ReBAR On`** *(1-clique PS5 Pro / RR Ultra disponível)* |

---

## 3. Histórico de Calibrações & Backlog Futuro (`#C1`–`#C5`)

- **`v1.3.7` (2026-12-30):** Passos `%` alinhados (`60%/70%/80%`, `40%/50%/65%/75%`), regra de saída nativa `1080p` + `FSR Quality` (~720p interno) nas GPUs `entry`, 5 chaves seguras de economia GPU.
- **`v1.3.8` / `v2.0.0` (2026-12-31):**
  - Corrigidas chaves inválidas em `ENTRY_GPU_OPT_SETTINGS` (`ped_max_texture_quality`, `ped_prop_max_texture_quality`, removido `sharper_textures`) + trava booleana em `saveSettingsBatch()` + teste unitário estrito de validação de `views.ts` contra `SETTINGS`.
  - Arredondamento `floor` de porcentagens intermediárias no Launcher e em ambos os motores (`Legado` + `Modern`).
  - `computeRecommendedPresetPlan` agora é **ciente do motor selecionado** (`Modern` vs `Legado`), calibrando densidades e `Reflex` de acordo com a menor carga de CPU e o gerenciamento de VRAM nativo do Modern.
- **Calibrações planejadas em campo:** `#C1` (RT off padrão em 4 GB DXR como RTX 3050 4 GB), `#C2` (RTX 5060 8 GB `1080p Q` vs `1440p Balanced/Perf` no Modern), `#C3` (validação `Reflex Off` com `FG Off` em `mid/high` Legado), `#C4` (GTX 1650 4 GB + `R5 5600GT` Multi-GPU no Modern após `Space` L0 spillover `<= 3.150 MB`), `#C5` (RX 5700 física `v1.3.8` em `1920×1080` FG Off / 2× + chuva).
