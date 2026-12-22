import { getLang, type AppState } from './state'
import type { SettingsSubTab, SetupSubTab, Tab } from './types'

export interface SpotlightItem {
  id: string
  title: string
  subtitle: string
  category: string
  keywords: string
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
      title: en ? 'Home Dashboard & 1-Click Presets' : 'Início & Presets em 1 Clique',
      subtitle: en ? 'Recommended for your PC, Series X Quality, Series S More FPS, quick graphics toggles' : 'Recomendado p/ seu PC, Qualidade Series X, Mais FPS Series S e atalhos rápidos',
      category: en ? 'Tab' : 'Aba',
      keywords: 'inicio home presets recomendado series x series s 1080p 4k',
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
      id: 'nav-mods',
      title: en ? 'Mod Manager (VISE, ViceHook, Kerosene, VarIableWeather, Co-op)' : 'Gerenciador de Mods (VISE, ViceHook, Kerosene, VarIableWeather, Co-op)',
      subtitle: en ? 'Install, update, toggle, and configure community mods directly from GitHub' : 'Instalar, atualizar, ativar e configurar mods da comunidade direto do GitHub',
      category: en ? 'Tab' : 'Aba',
      keywords: 'mods vise vicehook kerosene variableweather clima coop 4playerscoop update atualizar',
      tab: 'mods',
    },
    {
      id: 'nav-setup-pc',
      title: en ? 'PC Setup · Hardware & BIOS ReBAR Check' : 'PC Setup · Diagnóstico do PC & BIOS ReBAR',
      subtitle: en ? 'Check BIOS Resizable BAR, Game Mode, Hardware Scheduling, power plan & driver health' : 'Verificar Resizable BAR na BIOS, Modo de Jogo, HAGS, plano de energia e driver',
      category: 'PC Setup',
      keywords: 'pc setup diagnostico rebar bios hags game mode energia driver gpu',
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
      title: en ? 'Console Profile (Xbox Series X / Series S)' : 'Perfil de Console (Xbox Series X / Series S)',
      subtitle: en ? 'Series X for full console visuals (6236 MB pool); Series S for lower VRAM/CPU load (3977 MB)' : 'Series X qualidade máxima (6236 MB); Series S economiza VRAM/CPU (3977 MB)',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'console series x series s perfil vram stream budget',
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'console',
    },
    {
      id: 'set-resolution',
      title: en ? 'Output Resolution (1080p / 1440p / 4K)' : 'Resolução de Saída (1080p / 1440p / 4K)',
      subtitle: en ? 'Sets LARP_RESOLUTION for sharp native presentation' : 'Define LARP_RESOLUTION para nitidez nativa sem borrado',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'resolucao resolution 720p 1080p 1440p 4k 2160p monitor',
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'resolution',
    },
    {
      id: 'set-density',
      title: en ? 'Draw Distance, Traffic & Crowd Density (100/100/100)' : 'Distância de Renderização, Trânsito & Multidão (100/100/100)',
      subtitle: en ? '100% = console default; lower values free CPU, VRAM and RAM' : '100% = padrão console; reduzir alivia CPU, VRAM e RAM',
      category: en ? 'Settings · Main' : 'Configurações · Principais',
      keywords: 'distancia renderizacao draw_scale traffic_density crowd_density 100% transito multidao pedestres cpu',
      tab: 'settings',
      settingsSub: 'principais',
      targetKey: 'draw_scale',
    },
    {
      id: 'set-upscaler',
      title: en ? 'Upscaler, DLSS / FSR / XeSS & Quality Mode' : 'Upscaler, DLSS / FSR / XeSS & Modo de Qualidade',
      subtitle: en ? 'Choose Off (TAAU), DLSS, FSR, XeSS and Native / Quality / Balanced / Performance' : 'Escolher Off (TAAU), DLSS, FSR, XeSS e Native / Quality / Balanced / Performance',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'upscaler dlss fsr xess quality balanced performance native dlaa taau preset',
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'upscaler',
    },
    {
      id: 'set-fg',
      title: en ? 'Frame Generation (2× / 3× / 4×) & MFG-Unlocker' : 'Frame Generation (2× / 3× / 4×) & MFG-Unlocker',
      subtitle: en ? 'DLSS FG 2x–4x via Streamline or universal FSR / XeSS FG' : 'DLSS FG 2x–4x via Streamline ou FSR / XeSS FG universal',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'frame generation fg 2x 3x 4x mfg unlocker streamline gerador quadros',
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'frame_generation',
    },
    {
      id: 'set-rt',
      title: en ? 'Ray Tracing & DLSS Ray Reconstruction' : 'Ray Tracing & DLSS Ray Reconstruction',
      subtitle: en ? 'RT Console Default, RT + Ray Recon, RT Light, or RT Off (Experimental)' : 'RT Padrão Console, RT + Ray Recon, RT Leve ou RT Off (Experimental)',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'ray tracing rt dxr ray reconstruction rr sombras reflexos iluminacao global',
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'rt_preset',
    },
    {
      id: 'set-reflex',
      title: en ? 'NVIDIA Reflex Low Latency (On / Off / Boost)' : 'NVIDIA Reflex Baixa Latência (Ligado / Desligado / Boost)',
      subtitle: en ? 'Use On with FG; Off for best 1% Low with FG Off; avoid Boost on 8 GB VRAM' : 'Use Ligado com FG; Desligado p/ melhor 1% Low sem FG; evite Boost em 8 GB VRAM',
      category: en ? 'Settings · Upscaling' : 'Configurações · Upscaling',
      keywords: 'nvidia reflex latencia latency boost on off input lag',
      tab: 'settings',
      settingsSub: 'upscaling',
      targetKey: 'reflex',
    },
    {
      id: 'set-rebar',
      title: en ? 'ReBAR Direct Slab Acceleration (GPU ≥ 12 GB)' : 'Aceleração ReBAR Direct Slab (GPU ≥ 12 GB)',
      subtitle: en ? 'Auto enables on 12 GB+ GPUs and stays off on 6–10 GB cards to prevent VRAM overflow' : 'Auto ativa em 12 GB+ e desliga em placas de 6–10 GB para evitar estouro de VRAM',
      category: en ? 'Settings · Optimizations' : 'Configurações · Otimizações',
      keywords: 'rebar resizable bar direct slab vram 8gb 12gb pcie heap direct',
      tab: 'settings',
      settingsSub: 'otimizacoes',
      targetKey: 'rebar_direct',
    },
    {
      id: 'set-f9',
      title: en ? 'F9 Performance HUD & Graph Style (Equalizer / Sparkline)' : 'HUD de Desempenho (F9) & Estilo do Gráfico (Equalizer / Sparkline)',
      subtitle: en ? 'Configure F9 mode, corner, GB/MB memory unit, and frametime graph style' : 'Configurar modo do F9, canto da tela, unidade GB/MB e estilo Equalizer/Sparkline',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'f9 hud overlay fps frametime equalizer sparkline grafico vram limiter',
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'perfOverlayMode',
    },
    {
      id: 'set-mesh-ring',
      title: en ? 'Mesh Shader Emulation Buffer (LARP_MESH_EMU_MB)' : 'Buffer de Emulação de Mesh Shaders (LARP_MESH_EMU_MB)',
      subtitle: en ? 'VRAM ring buffer for GTX 10 / RX 5000 GPUs (Auto = 128 MiB on 6 GB, 192 MiB on 8 GB)' : 'Buffer de VRAM para GPUs GTX 10 / RX 5000 (Auto = 128 MiB em 6 GB, 192 MiB em 8 GB)',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'mesh emu buffer ring mb slabs gtx 1060 rx 5700 larp_mesh_emu_mb',
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'meshRingMb',
    },
    {
      id: 'set-preload',
      title: en ? 'RAM PSO Preload Budget & Windows Priority' : 'Pré-carregamento de PSOs na RAM & Prioridade',
      subtitle: en ? 'Off / Drawn / Auto / All / Force depending on 16–64 GB RAM' : 'Off / Drawn / Auto / All / Force conforme RAM de 16–64 GB',
      category: en ? 'Settings · Performance' : 'Configurações · Desempenho',
      keywords: 'preload pso ram drawn auto all force prioridade priority stutter',
      tab: 'settings',
      settingsSub: 'desempenho',
      targetKey: 'preloadNoDepth',
    },
    {
      id: 'set-paths',
      title: en ? 'Game Folder, Executable, Cache & Shader-Replace Paths' : 'Diretórios do Jogo, Executável, Cache e Shader-Replace',
      subtitle: en ? 'Configure gameDir, reMono.exe, data/, cache/ and shader-replace/' : 'Configurar pasta do jogo, reMono.exe, data/, cache/ e shader-replace/',
      category: en ? 'Settings · Advanced' : 'Configurações · Avançado',
      keywords: 'caminhos pastas diretorios gamedir cache data shader-replace paths',
      tab: 'settings',
      settingsSub: 'avancado',
      targetKey: 'paths',
    },
  ]

  // Dynamically index game settings definitions; hide [untested] (`def.advanced`)
  // entries completely while the launcher is in Simple Mode.
  const isAdv = s.config?.launch.uiMode === 'advanced'
  const existingKeys = new Set(items.map((i) => i.targetKey).filter(Boolean))
  for (const def of s.definitions) {
    if (def.launchOnly || existingKeys.has(def.key)) continue
    if (def.advanced && !isAdv) continue
    const sub: SettingsSubTab = def.advanced
      ? 'avancado'
      : ['upscaler_sharpening', 'upscaler_sharpener', 'ray_reconstruction', 'reflex', 'neural_rendering', 'neural_rendering_scale', 'frame_generation', 'frame_generator'].includes(def.key)
        ? 'upscaling'
        : 'principais'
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
      keywords: `${def.key} ${def.label} ${def.description} ${def.choices.join(' ')}`,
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
    const kNorm = norm(`${item.title} ${item.subtitle} ${item.category} ${item.keywords}`)
    if (!terms.every((term) => kNorm.includes(term))) continue
    let score = 0
    if (tNorm === q) score += 120
    else if (tNorm.startsWith(q)) score += 80
    else if (tNorm.includes(q)) score += 50
    for (const term of terms) {
      if (tNorm.includes(term)) score += 20
      else if (norm(item.targetKey ?? '').includes(term)) score += 15
      else score += 5
    }
    scored.push({ item, score })
  }

  scored.sort((a, b) => b.score - a.score || a.item.title.localeCompare(b.item.title))
  return scored.slice(0, limit).map((x) => x.item)
}
