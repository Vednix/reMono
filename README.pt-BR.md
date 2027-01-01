<p align="center">
  <img src="assets/remono-banner.png" alt="reMono — Camada de Compatibilidade DX12 Dual-Engine & Launcher" width="760">
</p>

<p align="center">
  <a href="README.md"><img src="https://img.shields.io/badge/%F0%9F%87%BA%F0%9F%87%B8_Read_in_English-1d4ed8?style=for-the-badge" alt="Read in English"></a>
  <a href="https://github.com/Vednix/reMono/releases"><img src="https://img.shields.io/github/v/release/Vednix/reMono?include_prereleases&style=for-the-badge&color=38bdf8&label=%C3%9Altima%20Vers%C3%A3o" alt="Última Versão"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Licen%C3%A7a-GPL--3.0--or--later-f472b6?style=for-the-badge" alt="Licença GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/Plataforma-Windows%2010%2F11%20x64-1e293b?style=for-the-badge&logo=windows" alt="Windows x64">
  <img src="https://img.shields.io/badge/Motores-Modern%20D3D12%20%2B%20Legado%20DXIL-0ea5e9?style=for-the-badge" alt="Dual Engine">
</p>

<h1 align="center">reMono</h1>

<p align="center">
  <strong>Muitas origens. Um só núcleo.</strong><br>
  Camada de compatibilidade <strong>Dual-Engine</strong> DirectX 12 para Windows x64 e launcher nativo com foco em <strong>máximo FPS nativo, 1% Low liso, gestão inteligente de VRAM (4 GB até 16 GB+) e fidelidade visual de console</strong>.
</p>

<p align="center">
  <a href="#-arquitetura-dual-engine-v20">Dual-Engine</a> •
  <a href="#-destaques">Destaques</a> •
  <a href="#-benchmarks-reais">Benchmarks</a> •
  <a href="#-instalação-rápida">Instalação</a> •
  <a href="#-suporte-de-hardware-4-gb--16-gb">Hardware</a> •
  <a href="docs/BENCHMARKS.md">Benchmarks Completos</a> •
  <a href="docs/LAUNCHER-GUIDE.md">Guia do Launcher</a>
</p>

> [!NOTE]
> **Aviso Legal:** Este repositório e os pacotes de release **não contêm arquivos originais do jogo, código proprietário, assets, saves, caches de shaders nem DLLs proprietárias de SDK**. Você deve fornecer sua própria cópia legal do jogo. O `reMono` é independente e licenciado sob **GPL-3.0-or-later**. Consulte [PROVENANCE.md](PROVENANCE.md) para detalhes de proveniência clean-room e atribuições open-source.

> [!IMPORTANT]
> **Hospedagem Oficial:** Este projeto é hospedado exclusivamente no GitHub (`Vednix/reMono`). Caso um servidor Git próprio seja aberto no futuro, o novo endereço será anunciado em **[fluxer.name/vednix](https://fluxer.name/vednix)**.

---

## ⚡ Arquitetura Dual-Engine (`v2.0`)

O `reMono v2.0` reúne **dois motores dedicados dentro de um único Launcher**, com caches isolados (`cache-modern/` e `cache-legacy/`), saves/mods/runtimes compartilhados e **overlays Neon Sunset Glass (`F9` / `F10`) 100% idênticos**:

| Motor | Hardware Alvo | Como Funciona | Ideal Para |
|---|---|---|---|
| **🚀 reMono Modern (`v2.0` · Native D3D12)** | **GPUs com Mesh Shaders DX12 em hardware** (`GTX 16xx`, `RTX 20/30/40/50`, `RX 6000/7000/9000`, `Intel Arc`) | Converte estaticamente o executável localmente em programa Windows x64 nativo (`cache-modern/`), compilado com Fat-LTO + PGO real de gameplay, Large Pages de 2 MiB e escalonamento lock-free | **`+19%` a `+26%` mais FPS nativo** em trechos limitados por CPU, **`+38%` a `+61%` no 1% Low**, **`0` engasgos `≥50 ms`** e menor uso de CPU |
| **🛡️ reMono Legado (`v1.4.x` · DXIL Runtime)** | **Todas as GPUs DX12** — incluindo **GPUs sem Mesh Shaders** (`GTX 1060 / 1050 Ti`, `RX 5700 / 5600 XT`, `RX 580 / 590` Wave64 Polaris) | Camada de tradução DXIL em runtime com **Shader Engine 2.0**, emulação de **Mesh Shaders na GPU** (`EWMA` + `Mesh-as-VS` para Polaris/Vega), estabilidade **RDNA 1 `+canon-br`**, **VRS Tier 2 Foveado** e **NVAPI `op98`** | Compatibilidade universal (`4 GB` a `24 GB+`), estabilidade sólida em AMD RDNA 1 e NVIDIA Pascal com `0` TDRs |

> **Detecção Automática:** Deixe **Motor = `Automático`** (padrão). O `reMono Launcher` escolhe **Modern** automaticamente em GPUs com Mesh Shaders e **Legado** em Pascal / RDNA 1 / Polaris — exibindo um banner de segurança com troca em 1 clique caso o modo Modern seja forçado numa GPU sem suporte.

---

## ✨ Destaques

### 🖥️ `reMono Launcher` Nativo (Rust + Tauri v2)
- **🎛️ Auto-Hardware Ciente do Motor (`Recomendado p/ seu PC`):** Detecta GPU, VRAM, Mesh Shaders / RT / DLSS, núcleos da CPU, RAM, resolução nativa do monitor e o motor selecionado (`Modern` vs `Legado`) para aplicar um preset em 1 clique mantendo a **resolução nativa do monitor na saída** (sem borramento nem bordas pretas) enquanto ajusta a resolução interna pelo upscaler. Veja [AUTO-HARDWARE-MATRIX.md](docs/AUTO-HARDWARE-MATRIX.md).
- **🖥️ Suporte Multi-GPU (`LARP_ADAPTER`) & Proteção de Proporção:** Detecta automaticamente notebooks/PCs com 2+ GPUs (ex.: iGPU Radeon + GTX/RTX dedicada) com seletor em 1 clique na **Home**. No Modo Simples, filtra resoluções da proporção do monitor; no Modo Avançado, libera de `960×540` até `5120×2880 (5K)` com alerta inline de bordas pretas.
- **🔥 Pré-Compilador de Shaders em 3 Níveis:** `Ultra-Rápido (~10k)` / `Recomendado` / `Completo` rodam 100% dentro do Launcher **antes** de abrir o jogo (zero janelinhas bloqueando o boot), com limite automático de threads conforme sua RAM, pausar/retomar e detecção de troca de driver.
- **📦 Atualizador Modular SHA-256 (`manifest.json`):** Baixa apenas o componente atualizado (`launcher`, `modern` ou `legacy`) com versionamento e rollback independentes, preservando 100% dos seus saves, mods, runtimes e caches.
- **🛠️ PC Setup Automático:** Verificações e correções em 1 clique para **Large Pages de 2 MiB** (`SeLockMemoryPrivilege`), **exclusões do Windows Defender**, **perfil NVIDIA Shader Cache 2 GB** (Legado e Modern), **Dual-Channel / XMP** (SMBIOS), **armazenamento NVMe/SSD**, **Plano de Energia**, **ReBAR** e **Runtimes SHA-256 em 1 clique** (Agility SDK, SDL3, DLSS, Ray Reconstruction, DLSS 5 Neural Rendering, FSR 3.1.6, XeSS 3.0.2 FG e PresentMon 2.6.1).
- **💾 Saves, 5 Slots de Perfil (`REMONO1:`) & Mods:** Checkpoints instantâneos, backup automático ao sair (últimos 20), importar/exportar `.zip` (save + config), 5 slots de perfil (`profiles/slot-1..5.json`) com **códigos de compartilhamento `REMONO1:`** e Modal de Prévia/Compatibilidade, suporte nativo a **DualSense / DualShock 4 HID** (gatilhos adaptáveis, háptica, barra de luz) e **FasterMP** (remap automático `F9 → Shift+F9` + gerenciador de mods via GitHub).

### 🎮 Overlays In-Game Unificados Neon Sunset Glass (`F9`, `F10` & Pílulas)
- **📊 HUD de Desempenho `F9` (6 Modos):** `Desligado → Mini Barra → Compacto → Resumo → Completo → Avançado (2 Colunas)` com gráfico **Equalizer** ou **Sparkline**, `1% Low` / `0.1% Low`, diagnóstico **Limiter** em tempo real (CPU/GPU/VRAM/Térmico/PCIe/Apps em 2º plano), barra empilhada de **pools de VRAM**, linha do **Motor ativo** e sensores ao vivo (**NVML / CPU / HWiNFO / Afterburner**).
- **⚙️ Menu Gráfico `F10` em Lote (`Simples | Avançado`):** Predefinições em 1 clique, edição em lote **`Aplicar alterações (N)` / `Descartar`**, card ao vivo de FPS/VRAM, busca rápida, ícones dinâmicos **Teclado / PlayStation / Xbox** (`HintDevice`) e 100% em **Português BR / Inglês**.
- **🔔 Pílulas Discretas no Topo-Centro:** Distingue **Ciano `Carregando Pipelines`** (leitura de cache) de **Âmbar `Compilando Pipelines`** (compilação GPU) com spinner animado e barra de progresso, além da **Intro Oficial `reMono`** (`sunset.rgb`).

### 🧠 Engenharia Gráfica, VRAM & CPU (`v1.3.0 → v2.0.0`)
- **💎 Reflexos, Iluminação & Árvores 3D Fiéis ao Console:** **Ray Reconstruction Ultra (`rr_raw`)** + hit-distance real e vetores de movimento especulares (0% efeito borboleta), **Árvores 3D Completas** (`1× / 1,5× / 2×` + transição suave 10 m / 50 m), **Reflexos RT Estáveis na Água** (zero popping de árvores), sombras dinâmicas CSM em resolução cheia (zero flicker sob pontes), **Toksvig** consciente de plano, **anisotropia 16× na água**, **DLSS 5 Color Tone (`0%–100%`)**, **DLSS 4.5 MFG `5×/6×`**, correção da **noite com `RT OFF`** e **Firefly Clamp** sem RT.
- **🧱 Sobrevivência em VRAM Apertada (`4 GB / 6 GB / 8 GB`):** **Governador Proativo de VRAM WDDM**, copy slabs de `1536 B`, **VRS Foveado Tier 2** (`1×1 / 1×2 / 2×2`), **NVAPI `op98`** (`-192 MB` de VRAM em RT), **Drenagem Selada de Mips** e **Spillover Automático 4 GB no Modern** mantendo a VRAM dedicada segura sem OOM.
- **⚙️ Opt-Out Seguro (`LARP_REMONO_*=0`):** Todas as otimizações rodam exclusivamente em memória (nunca alteram arquivos do jogo em disco) e podem ser desativadas individualmente com `=0`.

---

## 📊 Benchmarks Reais

> Metodologia completa, histórico `v1.2.19 → v2.0`, testes na AMD RX 5700 física e auditoria 4 GB VRAM em **[docs/BENCHMARKS.md](docs/BENCHMARKS.md)**.

**PC de Referência:** AMD Ryzen 7 5700X (8C/16T stock) · NVIDIA RTX 5070 Ti 16 GB (ReBAR ON) · 64 GB DDR4 · Voo determinístico `VIrage v0.7.2` 60 s no centro (`12:00` → `22:00`) · **`FG = OFF` (FPS Nativo)** · `0` erros, `0` pipelines compilados.

| Cenário | `Legado v1.3.6` (Média / 1% Low) | `Modern v2.0` (Média / 1% Low) | Ganho do `Modern` | Engasgos `≥50 ms` | Pico VRAM |
|---|---:|---:|---:|---:|---:|
| **1440p Series X · RT Console · DLSS Quality** | `39,06` / `24,44 FPS` | **`50,26` / `37,56 FPS`** | **`+28,7%` FPS · `+53,7%` 1%L** | **`0`** | `7.924 MB` |
| **1080p Series S · Sem RT · DLSS Performance** | `44,81` / `30,81 FPS` | **`55,70` / `42,01 FPS`** | **`+24,3%` FPS · `+36,4%` 1%L** | **`0`** | `5.515 MB` |
| **1440p Series X · Sem RT · DLSS Performance** | `41,54` / `26,47 FPS` | **`53,19` / `40,00 FPS`** | **`+28,0%` FPS · `+51,1%` 1%L** | **`0`** | `6.661 MB` |
| **4K Series X · RT Console · DLSS Quality** | `37,25` / `24,48 FPS` | **`46,25` / `33,32 FPS`** | **`+24,2%` FPS · `+36,1%` 1%L** | `1` | `9.641 MB` |
| **4K PS5 Pro Ultra · RT + RR Ultra + GI Ultra** | `26,99` / `20,22 FPS` | **`29,26` / `22,62 FPS`** | **`+8,4%` FPS · `+11,9%` 1%L** | `4` | `11.087 MB` |
| **Auto-HW Entrada (`1080p → 720p` FSR Quality · `-1` Tex)** | `42,41` / `23,51 FPS` | **`62,52` / `47,71 FPS`** | **`+47,4%` FPS · `+102,9%` 1%L** | **`0`** | `4.966 MB` |

**AMD RX 5700 8 GB Física (RDNA 1 · Motor Legado v1.3.9):** `31,1–32,2 FPS` nativos em direção rápida `1080p` (`0` TDRs, `0` overflows) → **`~57,6–60,5 FPS`** exibidos com **AMD FSR `3.1.6` FG 2×** ou **`52,5 FPS`** ultra-estáveis com **Intel XeSS `3.0.2` FG 2×**.

---

## 💻 Suporte de Hardware (`4 GB → 16 GB+`)

| Faixa de Hardware | Exemplos de GPUs | Motor Recomendado | Alvo Padrão do Auto-Hardware |
|---|---|---|---|
| **4 GB Entrada (Mesh Nativo)** | `GTX 1650 4 GB`, `RTX 3050 4 GB` | **Modern** (ou Legado) | Series S · Saída `1080p` / `720p` FSR Quality · Texturas `-1` · `0` OOM |
| **4 GB Legada (Sem Mesh)** | `GTX 1050 Ti 4 GB`, `RX 560 / 570 4 GB` | **Legado** (Obrigatório) | Series S · Saída `1080p` / `~624p` FSR Balanced · Texturas `-2` · `30 FPS` |
| **6 GB Entrada** | `GTX 1060 6 GB` (Legado) · `GTX 1660 / 1660S` (Modern) | **Automático** | Series S · Saída `1080p` / `720p` FSR Quality · Texturas `-1` · Pool `2,8 GB` |
| **8 GB Intermediária** | `RX 5700` (Legado) · `RTX 5060 / 4060 / 3070`, `RX 6600` (Modern) | **Automático** | Series S · `1080p` DLSS/FSR Quality · Texturas `-1` · `ReBAR Off (<12 GB)` |
| **12–16 GB+ Alta / Topo** | `RTX 4070 / 5070 / 5070 Ti / 5080 / 5090`, `RX 7800 XT / 7900 XTX` | **Modern** (ou Legado) | Series X / PS5 Pro · Nativa `1440p / 4K` · Texturas Full · `ReBAR On` |

- **SO:** Windows 10 ou Windows 11 (64-bit) · **CPU:** x86-64-v3 com AVX2 (6C/12T+ recomendado) · **RAM:** 16 GB mínimo (`Pré-carga = Essencial`), 32 GB recomendado.

---

## 🚀 Instalação Rápida

1. **Baixe** o pacote **`reMono-vX.Y.Z-win64-full.zip`** na página de **[Releases](https://github.com/Vednix/reMono/releases)**.
2. **Extraia** numa pasta gravável **fora** da pasta do jogo (ex.: `C:\Games\reMono`).
3. **Abra `reMono-Launcher.exe`** e selecione sua **Pasta do Jogo** (`MicrosoftGame.config`) no assistente inicial.
4. Vá em **PC Setup → Runtimes** e clique em **Instalar Todos os Faltantes** (baixa DLLs oficiais assinadas com verificação SHA-256).
5. Vá em **Shaders e Atualizações** e prepare os shaders do seu motor (`Ultra-Rápido` ou `Recomendado`).
6. Na **Home**, clique em **Recomendado p/ seu PC (Auto-Hardware)** e clique em **Jogar**!

<details>
<summary><strong>🔄 Como Atualizar (Sem Perder Saves, Mods nem Cache de Shaders)</strong></summary>

- **Automático (Recomendado):** Abra o `reMono-Launcher.exe` → **Shaders e Atualizações → Baixar e Atualizar (SHA-256)**. A partir da `v2.0.0`, o atualizador modular (`manifest.json`) baixa apenas o componente alterado (`launcher`, `modern` ou `legacy`) e valida o `SHA256SUMS.txt`. Suas pastas `data/`, `cache-legacy/`, `cache-modern/`, `mods/`, `profiles/` e `save-slots/` permanecem 100% intactas.
- **Manual:** Feche o jogo e o Launcher e extraia o `-update.zip` (ou `-full.zip`) por cima da sua pasta `reMono`.

</details>

---

## ⌨️ Atalhos In-Game

> **`F1`–`F4` e `F11`–`F12` ficam 100% livres para mods** (`Kerosene`, `VISE`, `ViceHook`). Você também pode exigir **`Shift`** ou **`Insert`** junto com `F5–F10` em **Configurações → Desempenho, HUD & Logs → Modificador de Atalhos** (ou pelo atalho direto dentro da aba **Mods**, via `LARP_HOTKEY_MODIFIER=none|shift|insert`).

| Atalho | Ação |
|---|---|
| **`F10`** | Abrir Menu Gráfico e Controles Unificado (`Simples \| Avançado`, botão `Aplicar alterações`) |
| **`F9`** *(ou **`Shift+F9`** com FasterMP)* | Alternar HUD de Desempenho Neon Sunset Glass (`Off → Mini → Compacto → Resumo → Completo → Avançado`) com toast suave de transição |
| **`Ctrl + F9`** | Ligar / Desligar instantaneamente o Overlay inteiro de desempenho (mantém o modo ativo salvo) |
| **`F8`** | Alternar Auto-Centralização da Câmera de Veículo (`Auto / Ligado / Desligado`) |
| **`F7`** | Alternar Câmera em 1ª Pessoa |
| **`F6`** | Liberar / Capturar Cursor do Mouse |
| **`F5`** | Alternar Direção pelo Teclado (`Ligado / A Pé`) |
| **`[` / `]`** | Ajustar sensibilidade de mira do mouse ao vivo |
| **`Alt + Enter`** | Alternar Tela Cheia Sem Bordas (Direct Flip) / Janela |

> **Autores de Mods — `UniversalToast` ABI v1:** A `remono_modern.dll` exporta [`universal_toast_v1`](docs/UNIVERSAL-TOAST.md) ([header C](docs/universal_toast.h)) para notificações nativas sem dependências (`TopQuick` com pilha vertical de até 3 toasts + animação fade/slide estilo Toastr e `BottomWide` fixo na barra inferior).

---

<details>
<summary><strong>🔨 Compilar a partir do Código-Fonte (Desenvolvedores)</strong></summary>

Requer **Rust** (`x86_64-pc-windows-msvc`), **MSVC Build Tools**, **Node.js 20+** e **`dxc.exe`** x64.

```powershell
# 1. Motor reMono Modern (x86-64-v3 nativo com Fat-LTO)
cd modern
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
cargo build --release -p remono-modern -p remono-pc

# 2. Motor reMono Legado (x86-64-v3 portável com Fat-LTO)
cd ..
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
cargo build --release -p larp

# 3. Launcher nativo de desktop (Rust + Tauri v2)
cd launcher
npm install
npm run build
cd src-tauri
cargo build --release
```

</details>

---

## 📚 Documentação & Licença

- 📈 **[Benchmarks Oficiais (`docs/BENCHMARKS.md`)](docs/BENCHMARKS.md)** — Números reais (`Legado` vs `Modern`, RX 5700, 4 GB VRAM)
- 🎛️ **[Matriz Auto-Hardware (`docs/AUTO-HARDWARE-MATRIX.md`)](docs/AUTO-HARDWARE-MATRIX.md)** — 15 perfis de hardware, arredondamento `floor` e calibração por motor
- 📖 **[Guia Completo do Launcher & IA (`docs/LAUNCHER-GUIDE.md`)](docs/LAUNCHER-GUIDE.md)** — Todas as abas, ajustes, regras de diagnóstico e guia p/ ChatGPT
- 📜 **[Histórico de Mudanças (`CHANGELOG.md`)](CHANGELOG.md)** · **[Proveniência (`PROVENANCE.md`)](PROVENANCE.md)**

O `reMono` é licenciado sob **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — consulte [LICENSE](LICENSE). Agradecemos profundamente a cada contribuidor open-source GPL-3.0 cujo trabalho tornou este projeto possível.
