import { getLang, type AppState } from './state'
import type { SettingsSubTab, SetupSubTab, Tab } from './types'

export interface SpotlightItem {
  id: string
  title: string
  subtitle: string
  category: string
  keywords: string
  tags?: string[]
  tab: Tab
  settingsSub?: SettingsSubTab
  setupSub?: SetupSubTab
  targetKey?: string
  requireAdvanced?: boolean
  action?: string
}

function norm(s: string): string {
  return s
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .trim()
}

export function buildSpotlightCatalog(s: AppState): SpotlightItem[] {
  const en = getLang(s) === 'en'
  const items: SpotlightItem[] = [
    // Quick Actions & Navigation
    {
      id: 'act-factory-reset',
      title: en ? 'Reset Launcher to Factory Defaults' : 'Redefinir Launcher para Padrão de Fábrica',
      subtitle: en
        ? 'Restores clean launcher & console 1:1 settings (creates automatic backup first; keeps saves & mods)'
        : 'Restaura configurações limpas de fábrica e console 1:1 (cria backup automático antes; mantém saves e mods)',
      category: en ? 'Action' : 'Ação',
      keywords: 'factory reset padrao fabrica restaurar zerar limpar config settings.ini default',
      tab: 'settings',
      settingsSub: 'desempenho',
      action: 'open-factory-reset-modal',
    },
    {
      id: 'act-save-snapshot',
      title: en ? 'Save Current Config Snapshot' : 'Salvar Backup da Configuração Atual',
      subtitle: en ? 'Saves a 1-click restore point of launcher and game settings' : 'Salva um ponto de restauração em 1 clique das suas configs atuais',
      category: en ? 'Action' : 'Ação',
      keywords: 'backup snapshot salvar config restaurar perfil',
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'config-snapshot',
    },
    {
      id: 'nav-benchmarks',
      title: en ? 'Benchmarks & Diagnostics' : 'Benchmarks & Diagnósticos',
      subtitle: en ? 'Reference 4K benchmark mode, PresentMon 65s capture, Play with Diagnostics & Export Logs (.zip)' : 'Modo 4K referência, captura PresentMon 65s, Jogar c/ Diagnóstico e Exportar Logs (.zip)',
      category: en ? 'Tab' : 'Aba',
      keywords: 'benchmark diagnostico logs zip presentmon 4k referencia fps frametime',
      tab: 'benchmarks',
    },
    {
      id: 'nav-home',
      title: en ? 'Home Dashboard, 1-Click Presets & Quick-Save Profiles (1–5)' : 'Início, Presets em 1 Clique & Perfis Rápidos (1–5)',
      subtitle: en ? 'Recommended for your PC, Series X Quality, PS5 Pro Max Fidelity, Series S More FPS, and 5 custom quick-save slots' : 'Recomendado p/ seu PC, Qualidade Series X, PS5 Pro Fidelidade Máxima, Mais FPS Series S e 5 slots de perfis rápidos',
      category: en ? 'Tab' : 'Aba',
      keywords: 'inicio home presets recomendado series x series s ps5 pro 1080p 4k perfil rapido slot salvar carregar custom profile',
      tab: 'home',
    },
    {
      id: 'nav-shaders',
      title: en ? 'Shaders, Pipelines & reMono Updates' : 'Shaders, Pipelines & Atualizações',
      subtitle: en ? 'Compile shaders (Quick / Recommended / Complete), verify/repair cache, Beta updates toggle' : 'Compilar shaders (Rápido / Recomendado / Completo), verificar/reparar cache e updates Beta',
      category: en ? 'Tab' : 'Aba',
      keywords: 'shaders pipelines compilar cache reparar update atualizacao beta pre-release',
      tab: 'shaders',
    },
    {
      id: 'nav-saves',
      title: en ? 'Saves, Checkpoints & Import' : 'Saves, Checkpoints & Importar',
      subtitle: en ? 'Create checkpoints, auto-backups on exit, export/import .zip, import from other installations' : 'Criar checkpoints, backups automáticos ao sair, exportar/importar .zip e outras instalações',
      category: en ? 'Tab' : 'Aba',
      keywords: 'saves backups checkpoint importar zip restaurar zerar save',
      tab: 'saves',
    },
    {
      id: 'nav-controls',
      title: en ? 'Controls (Keyboard/Mouse & DualSense)' : 'Controles (Teclado/Mouse & DualSense)',
      subtitle: en ? 'Mouse sensitivity, keybindings, PS5 DualSense adaptive triggers, haptics & lightbar' : 'Sensibilidade mouse, teclas, gatilhos adaptativos DualSense PS5, hápticos e barra de luz',
      category: en ? 'Tab' : 'Aba',
      keywords: 'controles teclado mouse bindings dualsense ps5 ps4 gatilhos haptics sensibilidade',
      tab: 'controls',
    },
    {
      id: 'set-tree-quality',
      title: en ? 'Full 3D Trees (Tree Quality)' : 'Árvores 3D Completas (Qualidade das Árvores)',
      subtitle: en ? 'Modern zero pop-in 3D tree reach (High = 1.5×, Ultra = 2× Full 3D Trees)' : 'Alcance de árvores 3D sem pop-in no Modern (Alto = 1,5×, Ultra = 2× Árvores 3D)',
      category: en ? 'Graphics' : 'Gráficos',
      keywords: 'tree trees arvores 3d full pop-in vegetacao folhagem reach tree_quality',
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'tree_quality',
    },
    {
      id: 'set-discord-rpc',
      title: en ? 'Discord Rich Presence (Built-in)' : 'Discord Rich Presence (Integrado)',
      subtitle: en ? 'Optional native Discord IPC status showing version, profile, resolution and GPU' : 'Status opcional nativo no Discord exibindo versão, perfil, resolução e GPU',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'discord rich presence rpc status integracao app id',
      tags: ['Discord', 'IPC'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'discord_rpc',
    },
    {
      id: 'nav-mods',
      title: en ? 'Mod Manager (VISE, ViceHook, Kerosene, VarIableWeather, Co-op)' : 'Gerenciador de Mods (VISE, ViceHook, Kerosene, VarIableWeather, Co-op)',
      subtitle: en ? 'Install, update, toggle, and configure community mods directly from GitHub' : 'Instalar, atualizar, ativar e configurar mods da comunidade direto do GitHub',
      category: en ? 'Tab' : 'Aba',
      keywords: 'mods vise vicehook kerosene variableweather clima coop 4playerscoop update atualizar',
      tab: 'mods',
    },
    {
      id: 'nav-setup-pc',
      title: en ? 'PC Setup · Hardware, Large Pages, RAM XMP/Dual-Channel & ReBAR' : 'PC Setup · Diagnóstico do PC, Large Pages, RAM XMP/Dual-Channel & ReBAR',
      subtitle: en
        ? 'Check 2 MiB Large Pages, Dual-Channel & XMP/EXPO RAM, NVMe/SSD storage, BIOS ReBAR, HAGS, Power Plan & VBS'
        : 'Verificar Large Pages 2 MiB, RAM Dual-Channel/XMP/EXPO, SSD/NVMe, ReBAR na BIOS, HAGS, plano de energia e VBS',
      category: 'PC Setup',
      keywords: 'pc setup diagnostico rebar bios hags large pages selockmemoryprivilege ram dual channel single channel xmp docp expo ssd nvme hdd usb power plan energia vbs hvci driver gpu',
      tags: ['Large Pages', 'XMP/Dual Channel', 'ReBAR', 'NVMe/SSD'],
      tab: 'setup',
      setupSub: 'pc',
    },
    {
      id: 'nav-setup-f9-sensors',
      title: en ? 'F9 Overlay · Live CPU Temperature & Sensors (Afterburner / Core Temp / HWiNFO64)' : 'Overlay F9 · Temperatura da CPU & Sensores ao Vivo (Afterburner / Core Temp / HWiNFO64)',
      subtitle: en
        ? 'Zero-driver shared-memory telemetry: automatically reads CPU temp/clock from HWiNFO64, MSI Afterburner, or Core Temp'
        : 'Telemetria zero-driver por memória compartilhada: lê temperatura/clock da CPU direto do HWiNFO64, MSI Afterburner ou Core Temp',
      category: 'PC Setup',
      keywords: 'f9 overlay hud cpu temp temperatura sensores msi afterburner core temp hwinfo64 clock throttling',
      tags: ['F9 HUD', 'Afterburner', 'Core Temp', 'HWiNFO64'],
      tab: 'setup',
      setupSub: 'pc',
    },
    {
      id: 'nav-setup-rt',
      title: en ? 'PC Setup · Runtimes (DLSS, Streamline, Ray Recon, PresentMon)' : 'PC Setup · Runtimes (DLSS, Streamline, Ray Recon, PresentMon)',
      subtitle: en ? 'Install SHA-256 verified D3D12 Agility SDK, SDL3, DLSS, Streamline, MFG-Unlocker, FSR, XeSS' : 'Instalar D3D12 Agility SDK, SDL3, DLSS, Streamline, MFG-Unlocker, FSR, XeSS verificados por SHA-256',
      category: 'PC Setup',
      keywords: 'runtimes dlss streamline mfg unlocker ray reconstruction dlss5 neural fsr xess sdl3 agility presentmon',
      tab: 'setup',
      setupSub: 'runtimes',
    },
    {
      id: 'nav-credits',
      title: en ? 'Credits & Open-Source Licenses' : 'Créditos & Licenças Open-Source',
      subtitle: en ? 'reMono GPL-3.0 provenance, Kerosene, VarIableWeather, VISE, ViceHook, 4PlayersCoop' : 'Proveniência GPL-3.0 do reMono, Kerosene, VarIableWeather, VISE, ViceHook e 4PlayersCoop',
      category: en ? 'Info' : 'Info',
      keywords: 'creditos licenca gpl kerosene variableweather vise vicehook coop vednix',
      tab: 'credits',
    },

    // Key Settings
    {
      id: 'set-console',
      title: en ? 'Console Profile (Xbox Series X / PS5 Pro / Series S)' : 'Perfil de Console (Xbox Series X / PS5 Pro / Series S)',
      subtitle: en ? 'Series X standard; PS5 Pro upgrades 48 Ultra/High keys (+~1.05 GB VRAM); Series S saves VRAM/CPU' : 'Series X padrão; PS5 Pro eleva 48 ajustes Ultra/High (+~1,05 GB VRAM); Series S economiza VRAM/CPU',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'console series x series s ps5 pro playstation perfil vram stream budget 4gb 6gb 8gb 12gb 16gb ultra',
      tags: ['Series X/S', 'PS5 Pro', 'VRAM'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'console',
    },
    {
      id: 'set-resolution',
      title: en ? 'Output Resolution (720p / 1080p / 1440p / 4K)' : 'Resolução de Saída (720p / 1080p / 1440p / 4K)',
      subtitle: en ? 'Sets LARP_RESOLUTION for sharp native presentation' : 'Define LARP_RESOLUTION para nitidez nativa sem borrado',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'resolucao resolution 720p 1080p 1440p 4k 2160p monitor larp_resolution auto',
      tags: ['LARP_RESOLUTION', '720p–4K'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'resolution',
    },
    {
      id: 'set-display-mode',
      title: en ? 'Display Mode (Borderless Fullscreen / Windowed)' : 'Modo de Tela (Fullscreen / Janela)',
      subtitle: en ? 'Borderless uses Direct Flip with instant Alt+Tab (Alt+Enter toggles in-game)' : 'Tela Cheia sem Bordas usa Direct Flip com Alt+Tab instantâneo (Alt+Enter alterna no jogo)',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'display_mode fullscreen borderless windowed tela cheia janela alt+enter direct flip',
      tags: ['Fullscreen', 'Alt+Enter'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'display_mode',
    },
    {
      id: 'set-hdr',
      title: en ? 'HDR10 Output (BT.2020 PQ)' : 'Saída HDR10 (BT.2020 PQ)',
      subtitle: en ? 'Requires Windows HDR enabled; falls back to SDR automatically' : 'Requer HDR ativado no Windows; volta para SDR se o monitor não suportar',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'hdr hdr10 pq bt2020 sdr brilho cores monitor',
      tags: ['HDR10'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'hdr',
    },
    {
      id: 'set-fps-cap',
      title: en ? 'Native FPS Cap (30 / 60 / 90 / 120 FPS)' : 'Limite de FPS Nativo (30 / 60 / 90 / 120 FPS)',
      subtitle: en ? 'Console (30) matches Xbox pacing; 60 / 90 / 120 unlock high-refresh PC play' : 'Console (30) mantém a trava do Xbox; 60 / 90 / 120 destravam alto FPS no PC',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'frame_rate fps cap limite trava 30 40 60 90 120 144 quadros',
      tags: ['30/60/90/120 FPS', 'frame_rate'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'frame_rate',
    },
    {
      id: 'set-vsync-group',
      title: en ? 'VSync · Allow Tearing (VRR) · Ultrawide' : 'VSync · Allow Tearing (VRR) · Ultrawide',
      subtitle: en ? 'Keep VSync OFF + Tearing ON for lowest latency on G-Sync/FreeSync; Ultrawide enables 21:9/32:9' : 'Deixe VSync OFF + Tearing ON para menor latência em G-Sync/FreeSync; Ultrawide ativa 21:9/32:9',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'vsync tearing vrr gsync freesync ultrawide 21:9 32:9 larp_vsync larp_ultrawide',
      tags: ['VRR', 'Ultrawide', 'VSync'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'vsync_group',
    },
    {
      id: 'set-density',
      title: en ? 'Draw Distance, Traffic & Crowd Density (100/100/100)' : 'Distância de Renderização, Trânsito & Multidão (100/100/100)',
      subtitle: en ? '100% = console default; lower values free CPU, VRAM and RAM' : '100% = padrão console; reduzir alivia CPU, VRAM e RAM',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'distancia renderizacao draw_scale traffic_density crowd_density 100% transito multidao pedestres cpu 6-core',
      tags: ['CPU', 'Draw/Traffic'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'draw_scale',
    },
    {
      id: 'set-texture-detail',
      title: en ? 'Texture Detail (Full / -1 / -2 Levels Down)' : 'Detalhe das Texturas (Full / -1 / -2 Níveis)',
      subtitle: en ? 'Reduce 1–2 levels on 4–8 GB GPUs to prevent VRAM eviction and stutters' : 'Reduza 1–2 níveis em GPUs de 4–8 GB para evitar paginação de VRAM e engasgos',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'texture_detail texturas vram 4gb 6gb 8gb -1 -2 full mip detail gtx 1650 gtx 1060',
      tags: ['VRAM', '4–8 GB'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'texture_detail',
    },
    {
      id: 'set-discord-rpc',
      title: en ? 'Discord Rich Presence (Built-in)' : 'Discord Rich Presence (Integrado)',
      subtitle: en ? 'Optional native IPC status showing generic reMono runtime info' : 'Status opcional nativo exibindo dados genéricos do reMono',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'discord rpc rich presence integracao status app id',
      tags: ['Discord', 'IPC'],
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'discord_rpc',
    },
    {
      id: 'set-upscaler',
      title: en ? 'Upscaler, DLSS / FSR / XeSS & Quality Mode' : 'Upscaler, DLSS / FSR / XeSS & Modo de Qualidade',
      subtitle: en ? 'Choose Off (TAAU), DLSS, FSR, XeSS and Native / Quality / Balanced / Performance / Ultra Performance' : 'Escolher Off (TAAU), DLSS, FSR, XeSS e Native / Quality / Balanced / Performance / Ultra Performance',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'upscaler dlss fsr xess quality balanced performance ultra performance native dlaa taau preset escala 480p 368p',
      tags: ['DLSS/FSR/XeSS', 'Ultra Perf'],
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'upscaler',
    },
    {
      id: 'set-dlss-preset',
      title: en ? 'DLSS Model Preset (K / M / J / Auto)' : 'Preset de Modelo DLSS (K / M / J / Auto)',
      subtitle: en ? 'Select DLSS Transformer model preset (K = stable reference, M = latest)' : 'Modelo interno do DLSS (K = Transformer estável, M = mais recente)',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'dlss preset k m j larp_dlss_preset transformer rtx nitidez ghosting',
      tags: ['LARP_DLSS_PRESET', 'RTX'],
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'dlssPreset',
    },
    {
      id: 'set-dlss5',
      title: en ? 'Neural Rendering (DLSS 5 · Experimental)' : 'Neural Rendering (DLSS 5 · Experimental)',
      subtitle: en ? 'RTX 50 uses signed NGX (dlss-nr); RTX 20/30/40 uses openNR (dlss-nr-compat)' : 'RTX 50 usa NGX assinado (dlss-nr); RTX 20/30/40 usa openNR (dlss-nr-compat)',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'dlss5 dlss 5 neural rendering opennr rtx experimental',
      tags: ['DLSS 5', 'RTX'],
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'neural_rendering',
    },
    {
      id: 'set-fg',
      title: en ? 'Frame Generation (2× / 3× / 4× · FSR Max 2×) & MFG-Unlocker' : 'Frame Generation (2× / 3× / 4× · FSR Máx. 2×) & MFG-Unlocker',
      subtitle: en ? 'DLSS FG 2x–4x via Streamline; FSR 3.1 up to 2x on any GPU; XeSS 2x (4x on Arc)' : 'DLSS FG 2x–4x via Streamline; FSR 3.1 até 2x em qualquer GPU; XeSS 2x (4x em Arc)',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'frame generation fg 2x 3x 4x mfg unlocker streamline gerador quadros fsr xess dlss limite',
      tags: ['FG 2×–4×', 'FSR 2×'],
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'frame_generation',
    },
    {
      id: 'set-low-vram-fg',
      title: en ? 'Low-VRAM Frame Generation Mode (4 GB · LARP_LOW_VRAM_FG)' : 'Modo Frame Generation para 4 GB VRAM (LARP_LOW_VRAM_FG)',
      subtitle: en ? 'Reserves VRAM headroom before world load, downsamples 4K UI overlays & caps FG copy slots to 6 on 4 GB GPUs' : 'Reserva folga de VRAM antes de carregar o mapa, reduz overlays 4K e limita slots FG a 6 em GPUs de 4 GB',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'low vram fg 4gb gtx 1650 larp_low_vram_fg frame generation headroom reserva memoria estouro',
      tags: ['4 GB VRAM', 'LARP_LOW_VRAM_FG'],
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'lowVramFg',
    },
    {
      id: 'set-rt',
      title: en ? 'Ray Tracing, DLSS Ray Reconstruction & Toksvig Anti-Shimmer' : 'Ray Tracing, DLSS Ray Reconstruction & Filtro Toksvig Anti-Shimmer',
      subtitle: en ? 'RT Console Default, RT + Ray Recon (Toksvig 1.0 ON by default, 0 FPS cost), RT Light, or RT Off (Non-RT SM 6.6)' : 'RT Padrão Console, RT + Ray Recon (Toksvig 1.0 ativo por padrão, 0 perda de FPS), RT Leve ou RT Off (SM 6.6 Sem RT)',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'ray tracing rt dxr ray reconstruction rr toksvig shimmer borboleta piso reflexo sombras iluminacao global larp_rt larp_rr_toksvig no-rt',
      tags: ['LARP_RT', 'LARP_RR_TOKSVIG', 'RR'],
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'rt_preset',
    },
    {
      id: 'home-fidelity',
      title: en ? 'Home Quick Controls · Reflections, Mirrors, Shadows, GI & Max Fidelity (PS5 Pro)' : 'Início · Reflexos, Espelhos, Sombras, Iluminação GI & Fidelidade Máxima (PS5 Pro)',
      subtitle: en ? 'Direct quality dropdowns on Home plus 1-click PS5 Pro + RT + Ray Recon preset' : 'Seletores rápidos na Tela Inicial + preset em 1 clique PS5 Pro + RT + Ray Recon',
      category: en ? 'Home · Fidelity' : 'Início · Fidelidade',
      keywords: 'inicio home reflexos reflection_quality espelhos mirror_quality sombras directional_shadow_quality local_shadow_quality iluminacao global_illumination_quality ps5 pro fidelidade maxima',
      tags: ['Reflexos', 'Sombras', 'PS5 Pro'],
      tab: 'home',
    },
    {
      id: 'set-reflex',
      title: en ? 'NVIDIA Reflex Low Latency (On / Off / Boost)' : 'NVIDIA Reflex Baixa Latência (Ligado / Desligado / Boost)',
      subtitle: en ? 'Use On with FG; Off for best 1% Low with FG Off; avoid Boost on 8 GB VRAM' : 'Use Ligado com FG; Desligado p/ melhor 1% Low sem FG; evite Boost em 8 GB VRAM',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'nvidia reflex latencia latency boost on off input lag',
      tags: ['Reflex', 'Latency'],
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'reflex',
    },
    {
      id: 'set-rebar',
      title: en ? 'ReBAR Direct Slab Acceleration (GPU ≥ 12 GB)' : 'Aceleração ReBAR Direct Slab (GPU ≥ 12 GB)',
      subtitle: en ? 'Auto enables on 12 GB+ GPUs and stays off on 6–10 GB cards to prevent VRAM overflow' : 'Auto ativa em 12 GB+ e desliga em placas de 6–10 GB para evitar estouro de VRAM',
      category: en ? 'Settings · Optimizations' : 'Configurações · Otimizações',
      keywords: 'rebar resizable bar direct slab vram 8gb 12gb pcie heap direct larp_heap_direct larp_object_direct',
      tags: ['ReBAR', 'LARP_HEAP_DIRECT'],
      tab: 'settings',
      settingsSub: 'otimizacoes',
      targetKey: 'rebar_direct',
    },
    {
      id: 'set-preload',
      title: en ? 'Shader Pipeline Preload in RAM (LARP_PRELOAD_NO_DEPTH)' : 'Pré-carregamento de Shaders/PSOs na RAM (LARP_PRELOAD_NO_DEPTH)',
      subtitle: en ? 'Off / Essential (Drawn) / Auto / All / Force — controls RAM PSO preloading to prevent shadow stutters' : 'Desligado / Essencial (Drawn) / Auto / Tudo / Forçar — controla a pré-carga de PSOs na RAM contra engasgos',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'preload pre-carga precarga pre-carregamento pso shader ram drawn essencial essential auto all force larp_preload_no_depth no_depth stutter vram 16gb',
      tags: ['Pré-carga', 'LARP_PRELOAD_NO_DEPTH', 'PSOs'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'preloadNoDepth',
    },
    {
      id: 'set-lazy-pipelines',
      title: en ? 'Quick Start Mode (Lazy Pipelines · LARP_LAZY_PIPELINES)' : 'Modo Rápido (Lazy Pipelines · LARP_LAZY_PIPELINES)',
      subtitle: en ? 'Keep OFF after pre-compiling shaders to prevent driving stutters and unloaded map areas' : 'Deixe Desligado após pré-compilar shaders para evitar travamentos e áreas sem carregar ao dirigir rápido',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'lazy pipelines modo rapido quick start compilar jogando stutter travamento larp_lazy_pipelines shaders',
      tags: ['Lazy Pipelines', 'LARP_LAZY_PIPELINES'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'lazyPipelines',
    },
    {
      id: 'set-force-mesh',
      title: en ? 'Force Mesh Shader Emulation (LARP_MESH_EMU)' : 'Forçar Emulação de Mesh Shaders (LARP_MESH_EMU)',
      subtitle: en ? 'Automatic on Pascal (GTX 10) & RDNA 1 (RX 5000); force only for testing' : 'Automática em Pascal (GTX 10) e RDNA 1 (RX 5000); force apenas para testes',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'force mesh shader emulation emulacao forcar gtx 1060 rx 5700 pascal rdna1 larp_mesh_emu',
      tags: ['Mesh Emu', 'LARP_MESH_EMU'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'forceMeshEmulation',
    },
    {
      id: 'set-mesh-ring',
      title: en ? 'Mesh Shader Emulation Buffer (LARP_MESH_EMU_MB)' : 'Buffer de Emulação de Mesh Shaders (LARP_MESH_EMU_MB)',
      subtitle: en ? 'VRAM ring buffer for GTX 10 / RX 5000 GPUs (Auto = 128 MiB on 6 GB, 192 MiB on 8 GB)' : 'Buffer de VRAM para GPUs GTX 10 / RX 5000 (Auto = 128 MiB em 6 GB, 192 MiB em 8 GB)',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'mesh emu buffer ring mb slabs gtx 1060 rx 5700 larp_mesh_emu_mb 128 192',
      tags: ['LARP_MESH_EMU_MB', '6–8 GB'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'meshRingMb',
    },
    {
      id: 'set-priority',
      title: en ? 'Windows Process Priority (Normal / Above Normal / High)' : 'Prioridade do Processo no Windows (Normal / Acima / Alta)',
      subtitle: en ? 'Keep Normal when using Frame Generation, audio, or Parsec to avoid pacing stutters' : 'Mantenha Normal com Frame Generation, áudio ou Parsec para evitar competição de CPU',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'prioridade priority processo windows normal high alta above normal parsec fg stutter cpu',
      tags: ['CPU', 'Priority'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'processPriority',
    },
    {
      id: 'set-f9',
      title: en ? 'F9 Performance HUD & Graph Style (Equalizer / Sparkline)' : 'HUD de Desempenho (F9) & Estilo do Gráfico (Equalizer / Linha Neon)',
      subtitle: en ? 'Configure F9 mode, corner, GB/MB memory unit, and frametime graph style' : 'Configurar modo do F9, canto da tela, unidade GB/MB e estilo Equalizador/Linha Neon',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'f9 hud overlay fps frametime equalizer sparkline grafico vram limiter unidade gb mb larp_perf_overlay',
      tags: ['F9 HUD', 'LARP_PERF_OVERLAY'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'perfOverlayMode',
    },
    {
      id: 'set-audio-async',
      title: en ? 'Async Audio DSP Threading (LARP_AUDIO_ASYNC)' : 'Áudio DSP Assíncrono (LARP_AUDIO_ASYNC)',
      subtitle: en ? 'Keeps Opus decoding and DSP/Reverb off the main game thread' : 'Mantém decodificação Opus e DSP/Reverb em threads dedicadas fora da thread principal',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'audio som dsp reverb opus async thread cpu larp_audio_async',
      tags: ['LARP_AUDIO_ASYNC', 'Audio'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'audioAsync',
    },
    {
      id: 'set-logs',
      title: en ? 'Keep Lightweight Gameplay Logs & Auto-Prune (7 Days)' : 'Manter Logs Leves de Gameplay & Auto-Limpeza (7 Dias)',
      subtitle: en ? 'Saves lightweight 5s FPS summaries (~0% overhead) for crash/support troubleshooting' : 'Salva logs leves com resumo a cada 5s (~0% impacto) para diagnóstico e suporte',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'logs log gameplay crash suporte exportar zip auto limpeza 7 dias',
      tags: ['Logs', 'Suporte'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'keepGameplayLogs',
    },
    {
      id: 'set-language',
      title: en ? 'Launcher Language (Português BR / English)' : 'Idioma do Launcher (Português BR / English)',
      subtitle: en ? 'Switch interface language and LARP_LANGUAGE immediately' : 'Troca o idioma da interface e LARP_LANGUAGE na hora',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'idioma language portugues english pt-br en traducao',
      tags: ['PT-BR / EN'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'language',
    },
    {
      id: 'set-subrender',
      title: en ? 'Subrender Recording Workers (LARP_SUBRENDER_WORKERS)' : 'Subrender Workers · Threads de Gravação (LARP_SUBRENDER_WORKERS)',
      subtitle: en ? 'Auto scales safely (6 on 6-core/12T, 8 on 8+ cores)' : 'Modo Auto ajusta ao CPU (6 em 6-core/12T, 8 em 8+ cores)',
      category: en ? 'Settings · Advanced' : 'Configurações · Avançado',
      keywords: 'subrender workers threads cpu 6-core 8-core gravacao larp_subrender_workers',
      tags: ['LARP_SUBRENDER_WORKERS', 'CPU'],
      tab: 'settings',
      settingsSub: 'avancado',
      targetKey: 'subrenderWorkers',
      requireAdvanced: true,
    },
    {
      id: 'set-frame-latency',
      title: en ? 'Swap-Chain Frame Latency (LARP_FRAME_LATENCY)' : 'Latência de Quadros · Swap-Chain (LARP_FRAME_LATENCY)',
      subtitle: en ? '1 (2 buffers, lowest lag / RTX 50 FG) vs 2 (3 buffers, extra GPU overlap with FG off)' : '1 (2 buffers, menor lag / RTX 50 FG) vs 2 (3 buffers, sobreposição extra sem FG)',
      category: en ? 'Settings · Advanced' : 'Configurações · Avançado',
      keywords: 'frame latency swapchain buffers latencia input lag larp_frame_latency',
      tags: ['LARP_FRAME_LATENCY'],
      tab: 'settings',
      settingsSub: 'avancado',
      targetKey: 'frameLatency',
      requireAdvanced: true,
    },
    {
      id: 'set-budgets',
      title: en ? 'Stream Budget, VRAM Card Budget & RAM Target (MB)' : 'Stream Budget, Orçamento de VRAM & Meta de RAM (MB)',
      subtitle: en ? 'Manual overrides for --stream-budget, --card-budget, and LARP_RAM_TARGET_MB' : 'Ajustes manuais para --stream-budget, --card-budget e LARP_RAM_TARGET_MB',
      category: en ? 'Settings · Advanced' : 'Configurações · Avançado',
      keywords: 'stream budget card budget vram target ram mb 3977 6236 memoria',
      tags: ['--card-budget', '--stream-budget'],
      tab: 'settings',
      settingsSub: 'avancado',
      targetKey: 'streamBudget',
    },
    {
      id: 'set-hotkey-modifier',
      title: en ? 'reMono In-Game Hotkey Modifier (F5–F10 / Shift / Insert)' : 'Modificador de Atalhos do reMono (F5–F10 / Shift / Insert)',
      subtitle: en ? 'Avoid mod hotkey conflicts (Kerosene/VISE): require Shift or Insert alongside F5–F10. Ctrl+F9 toggles overlay.' : 'Evite conflitos com mods (Kerosene/VISE): exija Shift ou Insert junto com F5–F10. Ctrl+F9 alterna o overlay.',
      category: en ? 'Settings · Performance & HUD' : 'Configurações · Desempenho & HUD',
      keywords: 'hotkey hotkeys atalho atalhos tecla teclas f5 f6 f7 f8 f9 f10 ctrl+f9 shift insert kerosene conflito mod overlay LARP_HOTKEY_MODIFIER',
      tags: ['F5–F10', 'Ctrl+F9', 'Shift', 'Insert'],
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'hotkeyModifier',
    },
    {
      id: 'set-paths',
      title: en ? 'Game Folder, Executable, Cache & Shader-Replace Paths' : 'Diretórios do Jogo, Executável, Cache e Shader-Replace',
      subtitle: en ? 'Configure gameDir, reMono.exe, data/, cache/ and shader-replace/' : 'Configurar pasta do jogo, reMono.exe, data/, cache/ e shader-replace/',
      category: en ? 'Settings · Advanced' : 'Configurações · Avançado',
      keywords: 'caminhos pastas diretorios gamedir cache data shader-replace paths',
      tags: ['Paths', 'shader-replace'],
      tab: 'settings',
      settingsSub: 'avancado',
      targetKey: 'paths',
    },
  ]

  // Dynamically index game settings definitions; hide [untested] (`def.advanced`)
  // entries completely while the launcher is in Simple Mode.
  const isAdv = s.config?.launch.uiMode === 'advanced'
  const existingKeys = new Set(items.map((i) => i.targetKey).filter(Boolean))
  const extraKeywordsByKey: Record<string, string> = {
    probe_light: 'probe_light probes luz iluminacao vidro janela halo rt off non-rt',
    reflection_estimate: 'reflection_estimate reflexo reflexos moto vidro mancha preta rt off non-rt',
    light_estimate: 'light_estimate luz iluminacao ambiente interior escuro rt off non-rt',
    neutral_probe: 'neutral_probe luz neutra cinza probe rt off non-rt',
    fog_cap: 'fog_cap neblina brilho glow nevoa rt off non-rt',
    mirror_light: 'mirror_light espelho espelhos luz interior rt off non-rt',
    shadow_lift: 'shadow_lift sombra sombras cinza contraste brilho',
    distant_rt_shadows: 'distant_rt_shadows sombras distantes rt ray tracing',
    water_light: 'water_light agua luz volumetrica',
    sharper_textures: 'sharper_textures texturas nitidas mip vram',
    car_detail_distance: 'car_detail_distance carros veiculos lod distancia',
    lens_flare: 'lens_flare brilho lente sol lampada',
    screen_overlay: 'screen_overlay sobreposicao tela efeito',
    darkening_strength: 'darkening_strength escurecimento bordas vinheta',
    color_temperature: 'color_temperature temperatura cor quente frio azul amarelo',
    exposure: 'exposure exposicao brilho ev claro escuro',
    hud_placement: 'hud_placement radar ultrawide posicao bordas',
    hud_scale: 'hud_scale radar tamanho escala minimapa',
    third_person_fov: 'third_person_fov fov camera terceira pessoa pe',
    third_person_vehicle_fov: 'third_person_vehicle_fov fov camera terceira pessoa carro veiculo',
    first_person_vehicle_fov: 'first_person_vehicle_fov fov camera primeira pessoa carro veiculo',
    first_person_prompt: 'first_person_prompt botao primeira pessoa hud',
    stay_under_screen: 'stay_under_screen vrr gsync freesync taxa atualizacao hz',
    rr_preset: 'rr_preset ray reconstruction dlss preset d e',
    rr_raw: 'rr_raw ray reconstruction reflexos brutos ultra',
    fsr4_int8: 'fsr4_int8 fsr4 modelo int8 upscaler',
    frame_warp_reach: 'frame_warp_reach frame warp latencia angulo',
    nvapi_cvv: 'nvapi_cvv rebar cpu visible vram nvidia',
  }
  for (const def of s.definitions) {
    if (def.launchOnly || existingKeys.has(def.key)) continue
    if (def.advanced && !isAdv) continue
    const sub: SettingsSubTab = def.advanced
      ? 'avancado'
      : ['upscaler_sharpening', 'upscaler_sharpener', 'ray_reconstruction', 'reflex', 'neural_rendering', 'neural_rendering_scale', 'frame_generation', 'frame_generator'].includes(def.key)
        ? 'upscaling'
        : 'principais'
    const extraKw = extraKeywordsByKey[def.key] ?? ''
    items.push({
      id: `def-${def.key}`,
      title: def.label,
      subtitle: def.description,
      category: def.advanced
        ? en
          ? 'Settings · Experimental'
          : 'Configurações · Experimental'
        : en
          ? 'Settings · Game'
          : 'Configurações · Jogo',
      keywords: `${def.key} ${def.label} ${def.description} ${def.choices.join(' ')} ${extraKw}`,
      tab: 'settings',
      settingsSub: sub,
      targetKey: def.key,
      requireAdvanced: def.advanced,
    })
  }

  return items
}

export function filterSpotlightItems(catalog: SpotlightItem[], query: string, limit = 10): SpotlightItem[] {
  const q = norm(query)
  if (!q) return catalog.slice(0, limit)
  const terms = q.split(/\s+/).filter(Boolean)
  const scored: { item: SpotlightItem; score: number }[] = []

  for (const item of catalog) {
    const tNorm = norm(item.title)
    const tagsStr = item.tags ? item.tags.join(' ') : ''
    const kNorm = norm(`${item.title} ${item.subtitle} ${item.category} ${tagsStr} ${item.keywords}`)
    if (!terms.every((term) => kNorm.includes(term))) continue
    let score = 0
    if (tNorm === q) score += 120
    else if (tNorm.startsWith(q)) score += 80
    else if (tNorm.includes(q)) score += 50
    for (const term of terms) {
      if (tNorm.includes(term)) score += 20
      else if (norm(tagsStr).includes(term)) score += 18
      else if (norm(item.targetKey ?? '').includes(term)) score += 15
      else score += 5
    }
    scored.push({ item, score })
  }

  scored.sort((a, b) => b.score - a.score || a.item.title.localeCompare(b.item.title))
  return scored.slice(0, limit).map((x) => x.item)
}
