import remonoBannerUrl from './assets/remono-banner.png'
import remonoIconUrl from './assets/remono-icon.png'
import { ICONS } from './icons'
import { runtimeMessage } from './runtimeProgress'
import { dockText, overallProgressText, progressMeta, progressTitle } from './shaderProgress'
import { buildSpotlightCatalog, filterSpotlightItems } from './spotlight'
import { t } from './i18n'
import { type AppState, esc, fmtBytes, fmtEpoch, fmtEta, fmtNum, getLang } from './state'
import type { AdviceItem, BenchmarkSummary, Hardware, Lang, ModEntry, SetupCheck, ShaderTier, Tab, Values } from './types'

const UPSCALERS = ['default', 'off', 'dlss', 'fsr', 'xess']
const FG_MODES = ['default', 'off', '2x', '3x', '4x', '5x', '6x']
const FG_GENS = ['default', 'dlss', 'fsr', 'xess']
const FPS_CAPS = ['default', '20', '30', '40', '60', '90', '120']

/**
 * High-fidelity PS5 Pro console preset (runs on top of Xbox Series X base profile,
 * adding +~1.05 GB VRAM for Ultra BVH/vehicle textures, High GI/reflections/shadows,
 * unclamped volumetric raymarch, MSAA map, and VRS).
 */
export const PS5_PRO_SETTINGS: Record<string, string> = {
  bvh_quality: 'ultra',
  rt_directional_shadows: 'low',
  rt_lod_light_shadows: 'on',
  rt_dynamic_shadows: 'on',
  global_illumination_quality: 'high',
  reflection_quality: 'high',
  mirror_quality: 'high',
  directional_shadow_quality: 'high',
  local_shadow_quality: 'high',
  shadow_soft_shadows: 'high',
  directional_screen_space_shadow_quality: '2',
  lighting_quality: 'high',
  particle_quality: 'high',
  subsurface_scatter_quality: 'high',
  tessellation: 'high',
  texture_quality: 'high',
  volumetrics_quality: 'medium',
  water_quality: 'high',
  async_compute_enabled: 'on',
  damage_models_enabled: 'on',
  decal_quality: 'high',
  decoration_resolution_shift: '0',
  deepsurface_quality: 'high',
  fur_display_quality: 'high',
  hair_gpu_memory_budget: 'high',
  hair_simulation_quality: 'high',
  texture_streaming_quality: 'medium',
  ped_max_texture_quality: 'high',
  ped_prop_max_texture_quality: 'high',
  pom_quality: 'high',
  shadow_alpha_shadow_quality: 'high',
  shadow_alpha_tinted_shadows: 'on',
  shadow_grass_shadows: 'high',
  shadow_long_shadows: 'on',
  shadow_particle_shadows: 'on',
  tree_tessellation_enabled: 'off',
  vehicle_max_texture_quality: 'ultra',
  vehicle_hd_count: '2',
  volumetrics_lighting_quality: 'medium',
  volumetrics_raymarch_resolution_unclamped: 'on',
  water_lighting_quality: 'high',
  water_simulation_quality: 'high',
  water_surface_wave_sim_quality: 'high',
  weapon_max_texture_quality: 'medium',
  map_msaa: 'on',
  vrs_enabled: 'off',
  timecycle_quality: 'medium',
}

export function effectiveConsoleProfile(s: AppState): 'series-s' | 'series-x' | 'ps5-pro' {
  const base = s.config?.launch.console === 'series-s' ? 'series-s' : 'series-x'
  if (base !== 'series-x') return 'series-s'
  const entries = Object.entries(PS5_PRO_SETTINGS)
  let matched = 0
  for (const [k, v] of entries) {
    if ((s.settings[k] ?? '').trim().toLowerCase() === v) matched++
  }
  return matched >= entries.length - 4 ? 'ps5-pro' : 'series-x'
}

export function fgCapInfo(
  s: AppState,
  lang: Lang,
): { max2x: boolean; maxMult: 2 | 4 | 6; reason: string | null; generator: 'dlss' | 'fsr' | 'xess' | 'anr' } {
  if (s.config?.launch.useAnrOptiscaler) {
    return {
      max2x: false,
      maxMult: 6,
      generator: 'anr',
      reason: null,
    }
  }
  const hw = s.hardware
  const gpu = (hw?.gpu ?? '').toLowerCase()
  const isIntel = /\bintel\b|\barc\b/.test(gpu) && !/\bnvidia\b|\bgeforce\b|\brtx\b|\bradeon\b|\bamd\b/.test(gpu)
  const isRtx50 = /\brtx\s*50\d{2}\b/.test(gpu)
  const supportsDlss = hw ? hw.supportsDlss : /\brtx\b/.test(gpu)
  const rawGen = (s.settings['frame_generator'] ?? 'default').trim().toLowerCase()
  const generator: 'dlss' | 'fsr' | 'xess' =
    rawGen === 'dlss' || rawGen === 'fsr' || rawGen === 'xess'
      ? rawGen
      : supportsDlss
        ? 'dlss'
        : isIntel
          ? 'xess'
          : 'fsr'
  if (generator === 'fsr') {
    return {
      max2x: true,
      maxMult: 2,
      generator,
      reason: lang === 'en' ? 'FSR 3.1: max 2×' : 'FSR 3.1: máx. 2×',
    }
  }
  if (generator === 'xess' && !isIntel) {
    return {
      max2x: true,
      maxMult: 2,
      generator,
      reason: lang === 'en' ? 'XeSS FG: max 2× (non-Arc)' : 'XeSS FG: máx. 2× (não-Arc)',
    }
  }
  if (generator === 'xess') {
    return {
      max2x: false,
      maxMult: 4,
      generator,
      reason: lang === 'en' ? 'XeSS FG (Arc): max 4×' : 'XeSS FG (Arc): máx. 4×',
    }
  }
  if (!isRtx50) {
    return {
      max2x: false,
      maxMult: 4,
      generator,
      reason: lang === 'en' ? '5×/6× requires RTX 50 (DLSS 4.5)' : '5×/6× requer RTX 50 (DLSS 4.5)',
    }
  }
  return { max2x: false, maxMult: 6, generator, reason: null }
}

function threadOptions(logicalCores: number): number[] {
  const max = Math.max(4, logicalCores || 8)
  const base = [2, 4, 6, 8, 10, 12, 16, 20, 24, 32, 48, 64]
  const list = base.filter((n) => n <= max)
  if (!list.includes(max)) list.push(max)
  return list
}
const PRELOAD_MODES: { id: string; labelPt: string; labelEn: string; hintPt: string; hintEn: string }[] = [
  { id: 'off', labelPt: 'Desligado', labelEn: 'Off', hintPt: 'Sem pré-carga — causa travadas e objetos carregando ao entrar no mundo', hintEn: 'No preload — causes world-entry stalls & pop-in while shaders load' },
  { id: 'drawn', labelPt: 'Essenciais (Rec.)', labelEn: 'Essential (Rec.)', hintPt: 'Somente usados em jogo (~200 MB RAM · ideal para ≤8 GB VRAM / 16 GB RAM)', hintEn: 'Gameplay-only shaders (~200 MB RAM · ideal for ≤8 GB VRAM / 16 GB RAM)' },
  { id: 'auto', labelPt: 'Auto', labelEn: 'Auto', hintPt: 'Equilibrado (24–32 GB RAM)', hintEn: 'Balanced (24–32 GB RAM)' },
  { id: 'all', labelPt: 'Completo', labelEn: 'Full', hintPt: 'Zero stutter (32–64 GB RAM)', hintEn: 'Zero stutter (32–64 GB RAM)' },
  { id: 'force', labelPt: 'Máximo', labelEn: 'Max', hintPt: 'Máximo (64 GB+ RAM)', hintEn: 'Maximum (64 GB+ RAM)' },
]

function formatPreloadLabel(id: string, lang: Lang): string {
  const found = PRELOAD_MODES.find((p) => p.id === id)
  if (!found) return id.toUpperCase()
  return lang === 'en' ? found.labelEn : found.labelPt
}
const WARM_RAM_PROFILES: { id: string; labelPt: string; labelEn: string; hintPt: string; hintEn: string }[] = [
  { id: 'auto', labelPt: 'Auto', labelEn: 'Auto', hintPt: 'Ajusta os lotes automaticamente conforme a RAM do PC', hintEn: 'Auto-sizes batches for your RAM' },
  { id: 'conservative', labelPt: '8–16 GB (Lotes 512)', labelEn: '8–16 GB (512 Batches)', hintPt: 'Menor pico de RAM (lotes de 512 PSOs · mantém 4 GB livres)', hintEn: 'Lowest RAM peak (512 batches · 4 GB headroom)' },
  { id: 'balanced', labelPt: '16–32 GB (Lotes 2k)', labelEn: '16–32 GB (2k Batches)', hintPt: 'Equilibrado (lotes de 2.048 PSOs · mantém 3 GB livres)', hintEn: 'Balanced (2,048 batches · 3 GB headroom)' },
  { id: 'aggressive', labelPt: '32–64 GB (Lotes 8k)', labelEn: '32–64 GB (8k Batches)', hintPt: 'Rápido (lotes de 8.192 PSOs · mantém 2 GB livres)', hintEn: 'Fast (8,192 batches · 2 GB headroom)' },
  { id: 'max', labelPt: 'Máximo (64 GB+)', labelEn: 'Max (64 GB+)', hintPt: 'Lote único completo sem fatiamento (máxima velocidade)', hintEn: 'Single full batch (maximum speed)' },
]

export function translateUpdateMessage(msg: string, lang: Lang): string {
  if (lang === 'en') {
    return msg
      .replace(/^Verificando /, 'Verifying ')
      .replace(/^Tempo limite ao verificar SHA256SUMS\.txt — tentando novamente\.\.\.$/, 'Timed out verifying SHA256SUMS.txt — retrying...')
      .replace(/^Baixando /, 'Downloading ')
      .replace(/^Extraindo atualização verificada\.\.\.$/, 'Extracting verified update...')
      .replace(/^Atualização concluída!$/, 'Update complete!')
  }
  return msg
    .replace(/^Verifying /, 'Verificando ')
    .replace(/^Timed out verifying SHA256SUMS\.txt — retrying\.\.\.$/, 'Tempo limite ao verificar SHA256SUMS.txt — tentando novamente...')
    .replace(/^Downloading /, 'Baixando ')
    .replace(/^Extracting verified update\.\.\.$/, 'Extraindo atualização verificada...')
    .replace(/^Update complete!$/, 'Atualização concluída!')
}
const NR_SCALES = ['100%', '75%', '50%', '25%']

const SUPPORTED_RESOLUTIONS: [string, number, number][] = [
  ['5120x2880', 5120, 2880],
  ['3840x2400', 3840, 2400],
  ['3840x2160', 3840, 2160],
  ['3440x1440', 3440, 1440],
  ['2560x1600', 2560, 1600],
  ['2560x1440', 2560, 1440],
  ['1920x1200', 1920, 1200],
  ['1920x1080', 1920, 1080],
  ['1680x1050', 1680, 1050],
  ['1664x936', 1664, 936],
  ['1280x800', 1280, 800],
  ['1280x720', 1280, 720],
  ['1152x648', 1152, 648],
  ['1024x576', 1024, 576],
  ['960x540', 960, 540],
]

function parseResolutionDims(res: string): [number, number] | null {
  const m = /^(\d+)x(\d+)$/i.exec(res.trim())
  if (!m) return null
  const w = Number(m[1])
  const h = Number(m[2])
  return w > 0 && h > 0 ? [w, h] : null
}

function aspectLabel(w: number, h: number): string {
  const r = w / h
  if (Math.abs(r - 16 / 9) < 0.04) return '16:9'
  if (Math.abs(r - 16 / 10) < 0.04) return '16:10'
  if (Math.abs(r - 21 / 9) < 0.08) return '21:9'
  if (Math.abs(r - 32 / 9) < 0.12) return '32:9'
  if (Math.abs(r - 4 / 3) < 0.04) return '4:3'
  return `${r.toFixed(2)}:1`
}

/** Filters resolution choices in Simple mode to the monitor's own aspect ratio (preventing black bars). */
function filterResolutionsForMode(
  all: string[],
  selected: string,
  hw: Hardware | null,
  advanced: boolean,
): string[] {
  if (advanced || !hw?.desktopWidth || !hw?.desktopHeight) return all
  const dw = hw.desktopWidth
  const dh = hw.desktopHeight
  const monAspect = dw / dh
  return all.filter((r) => {
    if (r === 'default' || r === selected) return true
    const dims = parseResolutionDims(r)
    if (!dims) return true
    const [w, h] = dims
    // In Simple mode, avoid black bars (different aspect ratio) and avoid extreme sub-720p / 5K options unless monitor is <720p.
    const sameAspect = Math.abs(w / h - monAspect) / monAspect <= 0.06
    const reasonableBounds = (dh < 720 || h >= 720) && w <= Math.max(dw, 3840)
    return sameAspect && reasonableBounds
  })
}

function aspectMismatchNote(res: string, hw: Hardware | null, lang: 'pt-BR' | 'en'): string | null {
  if (!res || res === 'default' || !hw?.desktopWidth || !hw?.desktopHeight) return null
  const dims = parseResolutionDims(res)
  if (!dims) return null
  const [w, h] = dims
  const monAspect = hw.desktopWidth / hw.desktopHeight
  const resAspect = w / h
  if (Math.abs(resAspect - monAspect) / monAspect <= 0.04) return null
  const resLbl = aspectLabel(w, h)
  const monLbl = aspectLabel(hw.desktopWidth, hw.desktopHeight)
  return lang === 'en'
    ? `Aspect ratio mismatch (${resLbl} on your ${monLbl} monitor) — may show black bars. Use Auto / Monitor or a ${monLbl} resolution to fill the screen.`
    : `Proporção diferente do monitor (${resLbl} em tela ${monLbl}) — pode gerar bordas pretas. Use Auto / Monitor ou uma resolução ${monLbl} para preencher a tela.`
}

function resolveAutoResolution(
  configured: string,
  consoleProfile: string,
  ultrawide: boolean,
  hw: Hardware | null,
): string {
  const trimmed = configured.trim()
  if (trimmed && trimmed !== 'default') return trimmed
  if (ultrawide || !hw?.desktopWidth || !hw?.desktopHeight) return 'default'
  const tw = consoleProfile === 'series-s' ? Math.min(hw.desktopWidth, 2560) : hw.desktopWidth
  const th = consoleProfile === 'series-s' ? Math.min(hw.desktopHeight, 1440) : hw.desktopHeight
  const exact = SUPPORTED_RESOLUTIONS.find(([, w, h]) => w === tw && h === th)
  if (exact) return exact[0]
  const targetAspect = tw / th
  const fitting = SUPPORTED_RESOLUTIONS.filter(([, w, h]) => w <= tw && h <= th)
  const sameAspect = fitting
    .filter(([, w, h]) => Math.abs(w / h - targetAspect) / targetAspect <= 0.06)
    .sort((a, b) => b[1] * b[2] - a[1] * a[2])
  if (sameAspect.length > 0) return sameAspect[0][0]
  const anyFit = fitting.sort((a, b) => b[1] * b[2] - a[1] * a[2])
  return anyFit.length > 0 ? anyFit[0][0] : '1280x720'
}

function formatResolutionOption(r: string, lang: 'pt-BR' | 'en', resolvedAuto?: string): string {
  if (r === 'default') {
    return resolvedAuto && resolvedAuto !== 'default'
      ? `Auto / Monitor (${resolvedAuto.replace('x', '×')})`
      : 'Auto / Monitor'
  }
  if (r === '2560x1440') {
    return lang === 'en'
      ? '2560×1440 · 1440p (Xbox Series S Output)'
      : '2560×1440 · 1440p (Saída Xbox Series S)'
  }
  if (r === '5120x2880') {
    return lang === 'en'
      ? '5120×2880 · 5K (Ultra High-Res · Advanced)'
      : '5120×2880 · 5K (Ultra Alta Resolução · Avançado)'
  }
  if (r === '3840x2160') {
    return lang === 'en'
      ? '3840×2160 · 4K (Xbox Series X Output)'
      : '3840×2160 · 4K (Saída Xbox Series X)'
  }
  if (r === '1920x1080') return '1920×1080 · 1080p Full HD'
  if (r === '1280x720') return '1280×720 · 720p HD'
  if (r === '1152x648') return lang === 'en' ? '1152×648 · 648p (4 GB VRAM)' : '1152×648 · 648p (GPU 4 GB)'
  if (r === '1024x576') return lang === 'en' ? '1024×576 · 576p (4 GB VRAM)' : '1024×576 · 576p (GPU 4 GB)'
  if (r === '960x540') return lang === 'en' ? '960×540 · 540p qHD (4 GB VRAM)' : '960×540 · 540p qHD (GPU 4 GB)'
  return r.replace('x', '×')
}

// `outdatedReason` codes from the backend; other values are already worded.
function outdatedReasonText(reason: string | null | undefined, lang: 'pt-BR' | 'en'): string | null {
  if (reason === 'engine-updated') {
    return lang === 'en'
      ? 'reMono version changed (update or downgrade). Click Update & Clean Shaders once — compatible shaders are checked and reused automatically, while only obsolete ones are replaced.'
      : 'A versão do reMono mudou (atualização ou downgrade). Clique em Atualizar e Limpar Shaders uma vez — shaders compatíveis são verificados e reaproveitados automaticamente, substituindo apenas os incompatíveis.'
  }
  if (reason === 'schema-updated') {
    return lang === 'en'
      ? 'A new reMono shader format is required. Click Update & Clean Shaders once — obsolete cache files are removed automatically while compatible pipelines are checked.'
      : 'Uma atualização do reMono trouxe um novo formato de shaders. Clique em Atualizar e Limpar Shaders uma vez — os arquivos ultrapassados são removidos automaticamente e os compatíveis verificados.'
  }
  if (reason === 'driver-updated') {
    return lang === 'en'
      ? 'GPU driver update (or GPU change) detected. Base DXIL shaders stay valid — 1 click rebuilds GPU pipelines and cleans old driver folders automatically.'
      : 'Atualização do driver da placa de vídeo (ou troca de GPU) detectada. Os shaders base continuam válidos — 1 clique atualiza os pipelines da GPU e limpa pastas antigas do driver automaticamente.'
  }
  if (reason === 'shader-replace-updated') {
    return lang === 'en'
      ? 'Shader replacement fixes were updated. Base DXIL shaders and unchanged pipelines are reused automatically (~1–3 min fast GPU update).'
      : 'As correções visuais (shader-replace) foram atualizadas. Os shaders base e pipelines já prontos são reaproveitados automaticamente (~1–3 min só na GPU).'
  }
  return reason ?? null
}

function formatShaderTierLabel(tier: string, lang: 'pt-BR' | 'en'): string {
  const k = tier.trim().toLowerCase()
  if (k === 'essential' || k === 'ultra' || k === 'ultrafast') {
    return lang === 'en' ? 'Ultra-Fast (~6k)' : 'Ultra-Rápido (~6k)'
  }
  if (k === 'quick' || k === 'basic' || k === 'fast') return lang === 'en' ? 'Quick' : 'Rápido'
  if (k === 'recommended') return lang === 'en' ? 'Recommended' : 'Recomendado'
  if (k === 'complete' || k === 'full') return lang === 'en' ? 'Complete' : 'Completo'
  return tier
}

/** Safe Markdown-to-HTML renderer for GitHub release notes (escapes HTML first). */
function renderReleaseNotesHtml(raw: string): string {
  const inline = (line: string): string => {
    let s = esc(line)
    const codes: string[] = []
    s = s.replace(/`([^`]+)`/g, (_m, g1) => {
      codes.push(`<code>${g1}</code>`)
      return `\u0000CODE${codes.length - 1}\u0000`
    })
    s = s.replace(/\[([^\]]+)\]\((https?:\/\/[^)]+)\)/g, '<strong>$1</strong>')
    s = s.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    s = s.replace(/(^|[^*])\*([^*]+)\*(?!\*)/g, '$1<em>$2</em>')
    s = s.replace(/\u0000CODE(\d+)\u0000/g, (_m, i) => codes[Number(i)] ?? '')
    return s
  }

  const lines = raw.replace(/\r\n/g, '\n').split('\n')
  const out: string[] = []
  let inList = false
  let inTable = false

  const closeList = () => {
    if (inList) {
      out.push('</ul>')
      inList = false
    }
  }
  const closeTable = () => {
    if (inTable) {
      out.push('</tbody></table>')
      inTable = false
    }
  }

  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (!trimmed) {
      closeList()
      closeTable()
      continue
    }
    if (trimmed.startsWith('|') && trimmed.endsWith('|') && trimmed.length > 2) {
      closeList()
      const cells = trimmed
        .slice(1, -1)
        .split('|')
        .map((c) => c.trim())
      const isSep = cells.every((c) => /^:?-{2,}:?$/.test(c))
      if (isSep) continue
      if (!inTable) {
        inTable = true
        out.push(`<table><thead><tr>${cells.map((c) => `<th>${inline(c)}</th>`).join('')}</tr></thead><tbody>`)
      } else {
        out.push(`<tr>${cells.map((c) => `<td>${inline(c)}</td>`).join('')}</tr>`)
      }
      continue
    }
    closeTable()

    if (/^[-*_]{3,}$/.test(trimmed)) {
      closeList()
      out.push('<hr>')
      continue
    }
    const hMatch = trimmed.match(/^(#{1,3})\s+(.+)$/)
    if (hMatch) {
      closeList()
      const lvl = hMatch[1].length
      out.push(`<h${lvl}>${inline(hMatch[2])}</h${lvl}>`)
      continue
    }
    if (trimmed.startsWith('>')) {
      closeList()
      const body = trimmed.replace(/^>\s?/, '')
      if (/^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]$/i.test(body)) continue
      out.push(`<blockquote>${inline(body)}</blockquote>`)
      continue
    }
    const liMatch = trimmed.match(/^[-*•]\s+(.+)$/)
    if (liMatch) {
      if (!inList) {
        out.push('<ul>')
        inList = true
      }
      out.push(`<li>${inline(liMatch[1])}</li>`)
      continue
    }
    closeList()
    out.push(`<p>${inline(trimmed)}</p>`)
  }
  closeList()
  closeTable()
  return out.join('')
}

function outdatedShortLabel(reason: string | null | undefined, lang: 'pt-BR' | 'en'): string {
  if (reason === 'engine-updated' || reason === 'schema-updated') {
    return lang === 'en' ? 'reMono shaders updated' : 'Shaders do reMono atualizados'
  }
  if (reason === 'driver-updated') {
    return lang === 'en' ? 'GPU driver changed' : 'Driver da GPU mudou'
  }
  if (reason === 'shader-replace-updated') {
    return lang === 'en' ? 'Shader fixes updated' : 'Correções de shader atualizadas'
  }
  return lang === 'en' ? 'Driver or version changed' : 'Driver ou versão mudou'
}

// Series S keeps Native (DLAA) only where the engine enlarged the render pools.
const SERIES_S_NATIVE_OUTPUTS = new Set(['1280x720', '1280x800', '1664x936', '1680x1050', '1920x1080', '1920x1200', '2560x1440'])

function nativeBlockedReason(s: AppState, seriesS: boolean, upscaler: string, resolution: string, lang: 'pt-BR' | 'en'): string | null {
  if (!seriesS) return null
  const up = upscaler.trim().toLowerCase()
  const nvidia = /nvidia|geforce|rtx/i.test(s.hardware?.gpu ?? '')
  const dlss = up === 'dlss' || (up === 'default' && nvidia)
  const resolved = resolveAutoResolution(
    resolution,
    seriesS ? 'series-s' : 'series-x',
    Boolean(s.config?.launch.ultrawide),
    s.hardware,
  )
  if (dlss && SERIES_S_NATIVE_OUTPUTS.has(resolved.trim())) return null
  return lang === 'en' ? 'Series S: DLSS ≤1440p only' : 'Series S: DLSS até 1440p'
}

function upscalerModeOptions(modes: string[], upscalerMode: string, blocked: string | null, lang: 'pt-BR' | 'en'): string {
  const shown = blocked && upscalerMode === 'native' ? 'quality' : upscalerMode
  return modes.map((m) => {
    const off = m === 'native' && blocked
    const label = off
      ? (lang === 'en' ? `Native (100% · ${blocked})` : `Native (100% · ${blocked})`)
      : formatUpscalerModeOption(m, lang)
    return `<option value="${esc(m)}" ${shown === m ? 'selected' : ''} ${off ? 'disabled' : ''}>${esc(label)}</option>`
  }).join('')
}

function nativeFallbackPill(upscalerMode: string, blocked: string | null, lang: 'pt-BR' | 'en'): string {
  if (!blocked || upscalerMode !== 'native') return ''
  return `<div class="setting-desc" style="margin-top:6px"><span class="pill warn">${esc(lang === 'en' ? `Using Quality. ${blocked}` : `Usando Quality. ${blocked}`)}</span></div>`
}

function maintButton(
  action: string,
  task: 'verify' | 'repair',
  running: 'verify' | 'repair' | null,
  compiling: boolean,
  label: string,
  busyLabel: string,
  lang: 'pt-BR' | 'en',
  tone = '',
): string {
  const busy = running === task
  const locked = compiling || Boolean(running)
  const title = compiling ? (lang === 'en' ? 'Available after shader compilation' : 'Disponível após a compilação de shaders') : ''
  return `<button type="button" class="btn sm ${tone}" data-action="${action}" ${locked ? 'disabled' : ''} ${title ? `title="${esc(title)}"` : ''} aria-busy="${busy}">${busy ? `<span class="spinner-inline" aria-hidden="true"></span>${esc(busyLabel)}` : esc(label)}</button>`
}

function formatUpscalerModeOption(m: string, lang: 'pt-BR' | 'en'): string {
  const key = m.trim().toLowerCase()
  switch (key) {
    case 'default':
      return lang === 'en' ? 'Auto (50% · Performance)' : 'Auto (50% · Performance)'
    case 'native':
      return lang === 'en' ? 'Native (100% · No Upscale)' : 'Native (100% · Sem Upscale)'
    case 'ultra-quality':
    case 'ultra quality':
      return 'Ultra Quality (77%)'
    case 'quality':
      return 'Quality (67%)'
    case 'balanced':
      return 'Balanced (58%)'
    case 'performance':
      return 'Performance (50%)'
    case 'ultra-performance':
    case 'ultra performance':
      return 'Ultra Performance (33%)'
    default:
      return m
        .split(/[\s-]+/)
        .map((w) => (w ? w[0].toUpperCase() + w.slice(1) : ''))
        .join(' ')
  }
}

function estimateRenderResolution(
  outputRes: string,
  upscaler: string,
  mode: string,
  nativeBlocked: boolean,
  lang: 'pt-BR' | 'en',
): string {
  const effectiveMode = nativeBlocked && mode === 'native' ? 'quality' : mode
  let scale = 0.5
  if (upscaler === 'off') {
    scale = 1.0
  } else {
    switch (effectiveMode.trim().toLowerCase()) {
      case 'native':
        scale = 1.0
        break
      case 'ultra-quality':
      case 'ultra quality':
        scale = 0.77
        break
      case 'quality':
        scale = 2 / 3
        break
      case 'balanced':
        scale = 0.58
        break
      case 'performance':
      case 'default':
        scale = 0.5
        break
      case 'ultra-performance':
      case 'ultra performance':
        scale = 1 / 3
        break
      default:
        scale = 0.67
        break
    }
  }
  const match = /^(\d+)x(\d+)$/i.exec(outputRes.trim())
  if (!match) {
    const pct = Math.round(scale * 100)
    return lang === 'en' ? `Render: ${pct}% → Auto Output` : `Render: ${pct}% → Saída Auto`
  }
  const ow = Number(match[1])
  const oh = Number(match[2])
  const rw = Math.max(16, Math.round((ow * scale) / 16) * 16)
  const rh = Math.max(16, Math.round((oh * scale) / 16) * 16)
  if (scale >= 0.999) {
    return lang === 'en' ? `Internal ${ow}×${oh} (100% Native)` : `Interno ${ow}×${oh} (100% Nativo)`
  }
  return lang === 'en' ? `Internal ${rw}×${rh} → Output ${ow}×${oh}` : `Interno ${rw}×${rh} → Saída ${ow}×${oh}`
}

interface MissingConfigDep {
  runtimeId: string
  area: 'core' | 'upscaler' | 'rt' | 'dlss5' | 'fg'
  title: string
  reason: string
}

export interface RecommendedPresetPlan {
  tier: '4gb' | 'mid' | 'high'
  tierLabel: string
  tierNote: string
  launch: {
    console: 'series-x' | 'series-s'
    resolution: string
    preloadNoDepth: string
    rebarDirectMode: 'auto' | 'off'
    rt: 'hardware' | 'off'
    streamBudget: number | null
    cardBudget: null
    lazyPipelines: false
    lowVramFg: boolean
    frameLatency: number
  }
  settings: Values
  rows: { label: string; value: string; note?: string }[]
  toastMsg: string
}

type GpuComputeTier = 'entry' | 'mid' | 'mid-high' | 'flagship'

export function classifyGpuComputeTier(hw: Hardware | null): GpuComputeTier {
  const vramGb = hw?.vramBytes ? hw.vramBytes / 1073741824 : 12
  const name = (hw?.gpu ?? '').toLowerCase()

  // Entry / legacy compute GPUs: optimized Series S preset (1080p output + ~720p upscaled render,
  // or monitor native if <1080p) with zero-visual-loss GPU trims.
  if (vramGb < 5.5) return 'entry'
  const isEntryGpu =
    /\bgtx\s*(?:7\d{2}|9\d{2}|10[356]0|16[356]0)\b/.test(name) ||
    /\bgt\s*10\d{2}\b|\bmx\s*\d{3}\b|\brtx\s*2050\b/.test(name) ||
    (/\brtx\s*3050\b/.test(name) && vramGb < 7.0) ||
    /\brx\s*(?:4[678]0|5[456789]0|5500|5600|6400|6500)\b|\br[79]\s|\bvega\s*(?:8|11|56)\b/.test(name) ||
    /\barc(?:\(tm\))?\s*a3\d{2}\b|\buhd\b|\biris\b/.test(name)
  if (isEntryGpu) return 'entry'

  // Flagship 12 GB+ compute GPUs: capable of up to 4K output with upscaling.
  if (vramGb >= 11.5) {
    const isFlagship =
      /\brtx\s*(?:3080\s*ti|3090|4070\s*ti|4080|4090|5070\s*ti|5080|5090|6000)\b/.test(name) ||
      /\brx\s*(?:6800\s*xt|6900|6950|7900|9070)\b/.test(name)
    if (isFlagship) return 'flagship'
  }

  // 12–16 GB cards with 1080p-class compute stay capped at 1080p even on 1440p/4K monitors.
  const isMidComputeDespiteVram =
    /\brtx\s*3060\b(?!\s*ti)|\brx\s*7600\b|\barc(?:\(tm\))?\s*a7[57]0\b/.test(name)
  if (isMidComputeDespiteVram || vramGb < 9.5) return 'mid'

  return 'mid-high'
}

function estimateInternalResText(
  resStr: string,
  upscalerDisp: string,
  upMode: string,
  lang: Lang,
): string {
  const m = /^(\d+)x(\d+)$/.exec(resStr)
  if (!m) return ''
  const w = Number(m[1])
  const h = Number(m[2])
  const scale =
    upMode === 'ultra quality'
      ? 0.77
      : upMode === 'quality'
        ? 2 / 3
        : upMode === 'balanced'
          ? 0.58
          : upMode === 'performance'
            ? 0.5
            : upMode === 'ultra performance'
              ? 1 / 3
              : 1.0
  const iw = Math.max(16, Math.round((w * scale) / 16) * 16)
  const ih = Math.max(16, Math.round((h * scale) / 16) * 16)
  const modeLabel =
    upMode === 'ultra quality'
      ? 'Ultra Quality'
      : upMode === 'balanced'
        ? 'Balanced'
        : upMode === 'performance'
          ? 'Performance'
          : upMode === 'ultra performance'
            ? 'Ultra Performance'
            : 'Quality'
  return lang === 'en'
    ? `~${iw}×${ih} internal via ${upscalerDisp} ${modeLabel}`
    : `~${iw}×${ih} interno c/ ${upscalerDisp} ${modeLabel}`
}

/**
 * Empirically verified zero-visual-loss GPU savings for entry/legacy GPUs
 * (-12.8% combined GPU frame time, -542 draws, -63 MiB VRAM on Series S).
 * Explicitly excludes reflection_quality, ssro_sample_count, shadow_soft_shadows,
 * and vrs_enabled (ruled out due to specular speckle, hard shadow edges, or
 * legacy GPU incompatibility).
 */
export const ENTRY_GPU_OPT_SETTINGS: Record<string, string> = {
  pom_quality: 'low',
  tessellation: 'low',
  tree_tessellation_enabled: 'off',
  tree_quality: 'low',
  subsurface_scatter_quality: 'low',
  // Keep alpha_transmission at console default (`high`): `low` causes bright silver-white
  // ghosting/haloing around glass doors & windows when viewing them up close (GTX 1650 report).
  alpha_transmission: 'default',
  deepsurface_quality: 'low',
  decal_quality: 'low',
  particle_quality: 'low',
  imposter_quality: 'low',
  hair_simulation_quality: 'low',
  hair_gpu_memory_budget: 'low',
  fur_display_quality: 'low',
  vehicle_hd_count: '1',
  volumetrics_quality: 'low',
  volumetrics_lighting_quality: 'low',
  volumetrics_raymarch_quality: 'low',
  volumetrics_raymarch_resolution_unclamped: 'off',
  lens_flares_screen_res_div_exponent: '1',
  rt_dynamic_shadows: 'off',
  ped_max_texture_quality: 'medium',
  ped_prop_max_texture_quality: 'medium',
  water_quality: 'low',
  water_lighting_quality: 'low',
  water_tessellation_quality: 'low',
  water_simulation_quality: 'low',
  water_surface_wave_sim_quality: 'low',
  water_reflection_ssr: 'off',
  water_reflection_res_x: '256',
  water_reflection_res_y: '128',
  mirror_quality: 'low',
  depth_of_field: 'off',
  heat_haze: 'off',
}

/** Resets every entry-tier GPU override cleanly back to console defaults. */
export const RESET_ENTRY_GPU_OPT_SETTINGS: Record<string, string> = Object.fromEntries(
  Object.keys(ENTRY_GPU_OPT_SETTINGS).map((k) => [k, 'default']),
)

export function resolveActiveEngineForAuto(
  s: Pick<AppState, 'engines' | 'config' | 'hardware'>,
): 'modern' | 'legacy' {
  if (s.engines?.effective === 'modern' && s.hardware?.supportsMeshShaders !== false) {
    return 'modern'
  }
  if (s.config?.launch.engineMode === 'modern' && s.hardware?.supportsMeshShaders !== false) {
    return 'modern'
  }
  if (
    (!s.config?.launch.engineMode || s.config.launch.engineMode === 'auto') &&
    s.engines?.modern?.installed &&
    s.hardware?.supportsMeshShaders !== false
  ) {
    return 'modern'
  }
  return 'legacy'
}

/**
 * Additional Shadow / GI / Cull optimizations calibrated on physical AMD RX 5700
 * (1920×1080 VIrage fast-drive 150+220 km/h) alongside `ENTRY_GPU_OPT_SETTINGS`
 * and `70% / 50% / 50%` density to lift native FPS to 31–32+ FPS (~57–58 FPS with FSR FG 2×).
 */
export const MESH_EMU_SHADOW_GI_OPT_SETTINGS: Record<string, string> = {
  directional_shadow_quality: 'low',
  local_shadow_quality: 'low',
  directional_screen_space_shadow_quality: '0',
  shadow_grass_shadows: 'low',
  shadow_long_shadows: 'off',
  shadow_particle_shadows: 'off',
  shadow_alpha_shadow_quality: 'low',
  shadow_alpha_tinted_shadows: 'off',
  world_height_shadow_quality: '0',
  global_illumination_quality: 'medium',
  lighting_quality: 'low',
  bvh_quality: 'low',
  rt_directional_shadows: 'low',
  rt_local_shadows: 'low',
  rt_lod_light_shadows: 'off',
  map_msaa: 'off',
  small_cull_threshold: '2',
}

export const RESET_MESH_EMU_SHADOW_GI_OPT_SETTINGS: Record<string, string> = Object.fromEntries(
  Object.keys(MESH_EMU_SHADOW_GI_OPT_SETTINGS).map((k) => [k, 'default']),
)
export function computeRecommendedPresetPlan(
  hw: Hardware | null,
  lang: Lang,
  includeFg = false,
  engine: 'modern' | 'legacy' = 'legacy',
): RecommendedPresetPlan {
  const isModern = engine === 'modern' && hw?.supportsMeshShaders !== false
  const engineRowValue = isModern
    ? 'Modern (D3D12 Native)'
    : lang === 'en'
      ? 'Legacy (DXIL Runtime)'
      : 'Legado (DXIL Runtime)'
  const vramGb = hw?.vramBytes ? hw.vramBytes / 1073741824 : 12
  const ramGb = hw?.totalRamBytes ? hw.totalRamBytes / 1073741824 : 32
  const logicalCores = hw?.logicalCores ?? 16
  const computeTier = classifyGpuComputeTier(hw)
  const gpuLower = (hw?.gpu ?? '').toLowerCase()
  const isNvidia = gpuLower.includes('nvidia') || gpuLower.includes('geforce') || gpuLower.includes('rtx') || gpuLower.includes('gtx')
  const isRtx40 = /\brtx\s*40\d{2}\b|\bada\b/.test(gpuLower)
  const isRtx50 = /\brtx\s*50\d{2}\b|blackwell/.test(gpuLower)
  const isUltraFlagship = /\brtx\s*(?:4090|5090)\b/.test(gpuLower)
  const isLightRtGpu = /\brtx\s*(?:2060|3050)\b/.test(gpuLower)
  const isIntel = gpuLower.includes('intel') && !isNvidia && !gpuLower.includes('radeon') && !gpuLower.includes('amd')
  const supportsDlss = hw ? hw.supportsDlss : gpuLower.includes('rtx')
  const supportsDlssFg = supportsDlss && (isRtx40 || isRtx50)
  const supportsRt = hw ? hw.supportsRt : true
  const upscaler = supportsDlss ? 'dlss' : isIntel ? 'xess' : 'fsr'
  const upscalerDisp = upscaler === 'xess' ? 'XeSS' : upscaler.toUpperCase()
  const defaultUpMode = isIntel ? 'ultra quality' : 'quality'
  const defaultUpModeDisp = isIntel ? 'Ultra Quality (77%)' : 'Quality (67%)'
  // Native DLSS Frame Generation requires RTX 40/50 Optical Flow; RTX 20/30 cards pair DLSS upscaling with FSR 3.1 FG.
  const fgGen = supportsDlssFg ? 'dlss' : isIntel ? 'xess' : 'fsr'
  const fgGenDisp = fgGen === 'xess' ? 'XeSS' : fgGen.toUpperCase()
  const fgMode = includeFg ? '2x' : 'off'
  const fgRowValue = includeFg
    ? `2× (${fgGenDisp})`
    : lang === 'en'
      ? `Off · Native first (Recommended · ${fgGenDisp} ready)`
      : `Desligado · Testar Nativo primeiro (Recomendado · ${fgGenDisp} pronto)`
  const dw = hw?.desktopWidth ?? 1920
  const dh = hw?.desktopHeight ?? 1080
  const en = lang === 'en'

  if (computeTier === 'entry') {
    const is4Gb = vramGb < 5.5
    const isLegacy4Gb = is4Gb && hw?.supportsMeshShaders === false
    const isLegacyEntry = !is4Gb && hw?.supportsMeshShaders === false
    const lowRam16 = ramGb <= 16.5
    const monitorBelow1080 = dw < 1920 || dh < 1080
    const safeAutoRes = resolveAutoResolution('default', 'series-s', false, hw)
    const safeEntryRes =
      safeAutoRes && safeAutoRes !== 'default' ? safeAutoRes : '1280x720'
    const res = monitorBelow1080 ? safeEntryRes : '1920x1080'
    const outW = Number(res.split('x')[0]) || 1920
    // Keep internal render near ~720p on Turing/RDNA2+ entry GPUs, while pre-Mesh-Shader
    // 6 GB GPUs (e.g. GTX 1060 6 GB) use FSR Performance (50%) in 1080p so native FPS stays smooth.
    const entryUpMode =
      outW >= 1920
        ? isLegacyEntry
          ? 'performance'
          : isLegacy4Gb
            ? 'balanced'
            : 'quality'
        : outW >= 1500
          ? isLegacyEntry
            ? 'balanced'
            : 'ultra quality'
          : supportsDlss
            ? 'native'
            : 'ultra quality'
    const entryUpDisp =
      entryUpMode === 'performance'
        ? 'Performance (50%)'
        : entryUpMode === 'balanced'
          ? 'Balanced (58%)'
          : entryUpMode === 'ultra quality'
            ? 'Ultra Quality (77%)'
            : entryUpMode === 'native'
              ? 'Native (100%)'
              : 'Quality (67%)'
    const intHint = estimateInternalResText(res, upscalerDisp, entryUpMode, lang)
    const resLabel = outW >= 1920 ? '1920×1080 (1080p Full HD' : `${res.replace('x', '×')} (${en ? 'Monitor Native' : 'Nativa Monitor'}`
    const resDisp = `${resLabel} · ${intHint})`
    const rtVal: 'hardware' | 'off' = supportsRt ? 'hardware' : 'off'
    const texVal = isLegacy4Gb ? '2 levels down' : '1 level down'
    const texDisp = isLegacy4Gb
      ? en ? '2 levels down (-2) · Fits 4 GB + Mesh Emu' : '2 níveis abaixo (-2) · Cabe em 4 GB + Mesh Emu'
      : is4Gb
        ? en ? '1 level down (-1) · 2.2 GB Pool (Crisp + Low Spill)' : '1 nível abaixo (-1) · Pool 2,2 GB (Nítido + Baixo Spill)'
        : isLegacyEntry && lowRam16
          ? en ? '1 level down (-1) · 2.4 GB Pool (0 Spill)' : '1 nível abaixo (-1) · Pool 2,4 GB (0 Spill)'
          : en ? '1 level down (-1) · 2.8 GB Pool (0 Spill)' : '1 nível abaixo (-1) · Pool 2,8 GB (0 Spill)'
    const entryStreamBudget = is4Gb ? 2200 : isLegacyEntry && lowRam16 ? 2400 : 2800
    const drawVal = isLegacy4Gb || isLegacyEntry ? '60%' : is4Gb ? (isModern ? '70%' : '60%') : (isModern ? '80%' : '70%')
    const trafficVal = isLegacy4Gb ? '40%' : isLegacyEntry ? '50%' : is4Gb ? (isModern ? '65%' : '50%') : (isModern ? '75%' : '65%')
    const crowdVal = isLegacy4Gb ? '40%' : isLegacyEntry ? '50%' : is4Gb ? (isModern ? '65%' : '50%') : (isModern ? '75%' : '65%')
    const densityDisp = `${drawVal} / ${trafficVal} / ${crowdVal}`
    const entryFpsCap = isLegacy4Gb ? '30' : '60'
    const entryLowVramFg = is4Gb && includeFg
    const entryPreload = 'drawn'
    const entryReflex = includeFg ? (isNvidia ? 'on' : 'off') : 'off'
    const entryLatency = includeFg ? 1 : 2
    const entryFgRowValue = entryLowVramFg
      ? `2× (${fgGenDisp} · Low-VRAM FG)`
      : fgRowValue
    return {
      tier: '4gb',
      tierLabel: isLegacy4Gb
        ? en ? 'Entry Legacy GPU (4 GB) · 1080p Balanced (~624p Internal)' : 'GPU Legada de Entrada (4 GB) · 1080p Balanced (~624p Interno)'
        : is4Gb
          ? en ? 'Entry GPU (4 GB) · Crisp 1080p Quality (~720p Internal)' : 'GPU de Entrada (4 GB) · 1080p Quality Nítido (~720p Interno)'
          : en ? 'Entry / Mid-Entry GPU (GTX 1660 / 1060 / RX 580) · 1080p Quality (~720p Internal)' : 'GPU de Entrada (GTX 1660 / 1060 / RX 580) · 1080p Quality (~720p Interno)',
      tierNote: isLegacy4Gb
        ? en
          ? `${res.replace('x', '×')} output with ${entryUpDisp} keeps internal rendering near 720p with sharp UI, Textures -2 + 16 MiB compact heaps keep VRAM inside 4 GB with Mesh Emulation, Draw/Traffic/Crowd ${densityDisp} + safe Entry GPU optimizations keep zero visual loss, and Reflex Off + Frame Latency 2 maximizes native FPS.`
          : `Saída ${res.replace('x', '×')} com ${entryUpDisp} mantém a renderização interna perto de 720p com HUD nítido, Texturas -2 + blocos compactos de 16 MiB cabem em 4 GB com Emulação Mesh, densidade ${densityDisp} + otimizações seguras preservam fidelidade visual e Reflex Off + Frame Latency 2 maximizam o FPS nativo.`
        : is4Gb
          ? en
            ? `${res.replace('x', '×')} output with ${entryUpDisp} (~720p internal) + Sharper Textures & 0.5 sharpening delivers crisp visuals while Textures -1 + 16 MiB compact heaps stay inside 4 GB VRAM, Draw/Traffic/Crowd ${densityDisp} + safe Entry GPU opts save GPU time with zero visual loss, and Reflex Off + Frame Latency 2 maximizes native FPS.`
            : `Saída ${res.replace('x', '×')} com ${entryUpDisp} (~720p interno) + Sharper Textures e nitidez 0,5 mantém imagem limpa, Texturas -1 + blocos de 16 MiB cabem em 4 GB de VRAM, densidade ${densityDisp} + otimizações seguras reduzem carga de GPU sem perda visual e Reflex Off + Frame Latency 2 maximizam o FPS nativo.`
          : en
            ? `${res.replace('x', '×')} output with ${entryUpDisp} (~720p internal) + Sharper Textures (0.5 sharpening), Textures -1 with a 2.8 GB streaming pool cap (0 PCIe spill), Draw/Traffic/Crowd ${densityDisp}, Reflex Off + Frame Latency 2 (60 FPS cap), and zero-visual-loss Entry GPU optimizations maximize fluency and crispness on GTX 1660S / 1060 / RX 580 class GPUs.`
            : `Saída ${res.replace('x', '×')} com ${entryUpDisp} (~720p interno) + Sharper Textures (nitidez 0,5), Texturas -1 com pool de 2,8 GB (0 spill PCIe), densidade ${densityDisp}, Reflex Off + Frame Latency 2 (teto 60 FPS) e otimizações seguras sem perda visual entregam máxima fluidez e nitidez em GPUs classe GTX 1660S / 1060 / RX 580.`,
      launch: {
        console: 'series-s',
        resolution: res,
        preloadNoDepth: entryPreload,
        rebarDirectMode: 'auto',
        rt: rtVal,
        streamBudget: entryStreamBudget,
        cardBudget: null,
        lazyPipelines: false,
        lowVramFg: entryLowVramFg,
        frameLatency: entryLatency,
      },
      settings: {
        upscaler,
        upscaler_mode: entryUpMode,
        upscaler_sharpening: '0.5',
        upscaler_sharpener: 'default',
        scaling_mode: 'default',
        taa: 'default',
        hdr: 'default',
        texture_detail: texVal,
        draw_scale: drawVal,
        traffic_density: trafficVal,
        crowd_density: crowdVal,
        motion_blur: 'off',
        ...ENTRY_GPU_OPT_SETTINGS,
        ...(!isModern ? MESH_EMU_SHADOW_GI_OPT_SETTINGS : {}),
        frame_rate: entryFpsCap,
        frame_generation: fgMode,
        frame_generator: fgGen,
        reflex: entryReflex,
        ray_reconstruction: 'off',
        vrs_enabled: 'off',
        neural_rendering: 'off',
        neural_rendering_scale: '100%',
        frame_warp: 'default',
      },
      rows: [
        { label: en ? 'Active Engine' : 'Motor Selecionado', value: engineRowValue },
        { label: en ? 'Console Profile' : 'Perfil de Console', value: 'Xbox Series S' },
        { label: en ? 'Output Resolution' : 'Resolução de Saída', value: resDisp },
        { label: 'Upscaler', value: `${upscalerDisp} · ${entryUpDisp}` },
        {
          label: 'Ray Tracing',
          value: supportsRt
            ? 'Hardware DXR (Console)'
            : en
              ? 'Off · SM 6.6 Non-RT Fallback'
              : 'Desligado · Shaders SM 6.6 Sem RT',
        },
        { label: en ? 'Texture Detail' : 'Detalhe das Texturas', value: texDisp },
        {
          label: en ? 'Draw / Traffic / Crowd' : 'Distância / Trânsito / Multidão',
          value: densityDisp,
          note: en ? 'Mission-safe' : 'Não afeta missões',
        },
        { label: en ? 'Native FPS Cap' : 'Limite de FPS Nativo', value: `${entryFpsCap} FPS` },
        { label: 'Frame Generation', value: entryFgRowValue },
        {
          label: en ? 'Reflex / Latency' : 'Reflex / Latência',
          value: includeFg
            ? `${entryReflex === 'on' ? 'Reflex On' : 'Reflex Off'} · Frame Latency 1`
            : en
              ? 'Reflex Off · Frame Latency 2 (Max Native FPS)'
              : 'Reflex Off · Frame Latency 2 (Máx. FPS Nativo)',
        },
        { label: en ? 'DLSS 5 / Heavy PostFX' : 'DLSS 5 / Efeitos Pesados', value: en ? 'Off + Entry GPU Opts (Vol/Water/POM/Flares · ~15%+ GPU)' : 'Desligado + Opts GPU Entrada (Vol/Água/POM/Flares · ~15%+ GPU)' },
        { label: en ? 'Shader Preload (RAM) / ReBAR' : 'Pré-carga na RAM / ReBAR', value: `${formatPreloadLabel(entryPreload, lang)} · ReBAR Auto (Off)` },
      ],
      toastMsg: en
        ? `Entry GPU Recommended Preset applied (Series S · ${res.replace('x', '×')} · ${upscalerDisp} ${entryUpMode} · FG ${fgMode.toUpperCase()} · ${densityDisp} · ${entryFpsCap} FPS)!`
        : `Preset Recomendado GPU de Entrada aplicado (Series S · ${res.replace('x', '×')} · ${upscalerDisp} ${entryUpMode} · FG ${fgMode.toUpperCase()} · ${densityDisp} · ${entryFpsCap} FPS)!`,
    }
  }

  if (computeTier === 'mid' || (computeTier === 'mid-high' && vramGb < 11.5)) {
    const is6Gb = vramGb < 6.5
    const is8Gb = vramGb >= 6.5 && vramGb < 9.5
    const is12GbMid = vramGb >= 11.5 // e.g. RTX 3060 12 GB / RX 7600 XT / Arc A770
    const consoleProf: 'series-s' | 'series-x' = is12GbMid ? 'series-x' : 'series-s'
    // 8 GB GPUs with Hardware RT (~900 MB BVH) or Mesh Emulation (~256 MB ring + larger AliasPool)
    // hit VRAM eviction & CPU-detile thrash in dense city driving on Full textures; Textures -1 prevents it.
    const isMeshEmu = hw?.supportsMeshShaders === false
    const isMeshEmuMid = isMeshEmu && !is12GbMid
    const compactTextures = is6Gb || (is8Gb && (supportsRt || isMeshEmu))
    // 6-core CPUs with Hardware RT BVH builds or Mesh Emulation benefit from lighter draw/traffic/crowd.
    // On 8 GB Mesh-Emulated GPUs (RX 5700 class), 70% / 50% / 50% + Shadow/GI Low is the calibrated
    // 31–32+ FPS native sweetspot (preserving full draw fidelity without dropping to 60%).
    // Light-RT GPUs (RTX 3050 8 GB / RTX 2060 6 GB) also trim draw/traffic/crowd to 80/75/75 + Entry GPU opts.
    const trimCpuDensity = logicalCores <= 12 && (supportsRt || isMeshEmu)
    const drawVal = isMeshEmuMid ? '70%' : isLightRtGpu ? (isModern ? '80%' : '70%') : trimCpuDensity ? (isModern ? '90%' : '80%') : 'default'
    const trafficVal = isMeshEmuMid ? '50%' : isLightRtGpu ? (isModern ? '75%' : '65%') : trimCpuDensity ? (isModern ? '85%' : '75%') : 'default'
    const crowdVal = isMeshEmuMid ? '50%' : isLightRtGpu ? (isModern ? '75%' : '65%') : trimCpuDensity ? (isModern ? '85%' : '75%') : 'default'
    const densityDisp = isMeshEmuMid
      ? '70% / 50% / 50%'
      : isLightRtGpu
        ? `${drawVal} / ${trafficVal} / ${crowdVal}`
        : trimCpuDensity
          ? `${drawVal} / ${trafficVal} / ${crowdVal}`
          : '100% / 100% / 100%'
    const res =
      computeTier === 'mid'
        ? dw < 1920 || dh < 1080
          ? 'default'
          : '1920x1080'
        : dw > 2560 || dh > 1440
          ? '2560x1440'
          : 'default'
    const resolvedDefault = resolveAutoResolution('default', consoleProf, false, hw)
    const effectiveRes = res === 'default' ? (resolvedDefault !== 'default' ? resolvedDefault : `${dw}x${dh}`) : res
    const midOutW = Number(effectiveRes.split('x')[0]) || dw
    // On sub-1080p monitors (e.g. 1280x800, 1366x768, 1600x900), raise upscaler mode so
    // internal resolution stays near ~720p instead of dropping to ~480p-540p.
    // On 8 GB Mesh-Emulated GPUs (RX 5700 / 5700 XT) at 1080p, calibrated VIrage fast-drive
    // sweetspot is FSR Performance (50%) + 3 GB Stream Pool + safe Entry GPU opts (28+ FPS native / ~52 FPS FG 2x).
    // On light-RT GPUs (RTX 3050 8 GB / RTX 2060 6 GB), DLSS Balanced (58% ~624p) + Entry GPU opts keeps
    // hardware RT smooth even with 16 GB RAM.
    const midUpMode =
      midOutW < 1920
        ? midOutW <= 1366 && supportsDlss
          ? 'native'
          : 'ultra quality'
        : isMeshEmuMid
          ? 'performance'
          : isLightRtGpu
            ? 'balanced'
            : defaultUpMode
    const midUpModeDisp =
      midUpMode === 'native'
        ? 'Native (100%)'
        : midUpMode === 'ultra quality'
          ? 'Ultra Quality (77%)'
          : midUpMode === 'balanced'
            ? 'Balanced (58%)'
            : midUpMode === 'performance'
              ? 'Performance (50%)'
              : defaultUpModeDisp
    const intHint = estimateInternalResText(effectiveRes, upscalerDisp, midUpMode, lang)
    const baseResDisp =
      res === 'default'
        ? resolvedDefault !== 'default' && resolvedDefault !== `${dw}x${dh}`
          ? `Auto / Monitor (${resolvedDefault.replace('x', '×')})`
          : en
            ? `Native (${dw}×${dh})`
            : `Nativa (${dw}×${dh})`
        : res === '1920x1080'
          ? '1920×1080 (Full HD)'
          : '2560×1440 (1440p)'
    const resDisp = intHint ? `${baseResDisp} · ${intHint}` : baseResDisp
    const preload = vramGb < 9.5 || ramGb <= 16.5 ? 'drawn' : (hw?.recommendedPreload ?? 'auto')
    const midFpsCap =
      logicalCores <= 12
        ? '40'
        : isModern && !isLightRtGpu && !is6Gb && !isMeshEmuMid
          ? '90'
          : '60'
    const midReflex = !includeFg && (is6Gb || isMeshEmuMid || isLightRtGpu || isModern) ? 'off' : isNvidia ? 'on' : 'off'
    const midLatency = !includeFg && (is6Gb || isMeshEmuMid || isLightRtGpu) ? 2 : 1
    const midStreamBudget = isMeshEmuMid ? 3072 : null
    const rtVal: 'hardware' | 'off' = supportsRt ? 'hardware' : 'off'
    // Enable DLSS Ray Reconstruction on RTX 40/50 8 GB+ (e.g. RTX 4060 / 5060) and 10 GB+ RTX cards
    // where ~250–300 MB VRAM fits safely and removes glossy floor / wet-asphalt RT reflection noise.
    // Keep RR off on light-RT cards (RTX 3050 / 2060) and older 6–8 GB RTX 20/30 cards by default.
    const midAutoRr = supportsDlss && supportsRt && !isLightRtGpu && !is6Gb && (isRtx40 || isRtx50 || vramGb >= 9.5)
    const rebarPill = is12GbMid ? 'ReBAR Auto (On)' : 'ReBAR Auto (Off < 12 GB)'
    const tierLabel = is12GbMid
      ? en
        ? 'Mid-Compute (12 GB+) · Series X 1080p Capped'
        : 'GPU Intermediária (12 GB+) · Series X Teto 1080p'
      : isLightRtGpu
        ? en
          ? `Entry-RT GPU (${Math.round(vramGb)} GB · RTX 3050/2060 Class) · Series S 1080p Balanced`
          : `GPU RT de Entrada (${Math.round(vramGb)} GB · Classe RTX 3050/2060) · Series S 1080p Balanced`
      : isMeshEmuMid
        ? en
          ? 'Mid Mesh-Emulated (8 GB · RX 5700 Class) · Series S 1080p Sweetspot'
          : 'GPU Intermediária c/ Emulação Mesh (8 GB · Classe RX 5700) · Sweetspot 1080p'
      : is6Gb
        ? en
          ? 'Compact VRAM (6 GB) · Series S 1080p (-1 Textures)'
          : 'VRAM Compacta (6 GB) · Series S 1080p (Texturas -1)'
        : is8Gb
          ? en
            ? `Mid-VRAM (8 GB) · Series S 1080p${compactTextures ? ' (-1 Textures)' : ' Balanced'}`
            : `VRAM Intermediária (8 GB) · Series S 1080p${compactTextures ? ' (Texturas -1)' : ' Equilibrado'}`
          : en
            ? 'Mid-High VRAM (10 GB) · Series S 1440p Balanced'
            : 'VRAM Média-Alta (10 GB) · Series S 1440p Equilibrado'
    const tierNote = is12GbMid
      ? en
        ? 'Caps output at 1080p even on 1440p/4K displays to match GPU compute tier while keeping Series X fidelity and full textures.'
        : 'Trava a saída em 1080p mesmo em monitores 1440p/4K para acompanhar o poder da GPU, mantendo fidelidade Series X e texturas no máximo.'
      : isLightRtGpu
        ? en
          ? 'Tuned for RTX 3050 8 GB / RTX 2060 class GPUs (including 16 GB RAM PCs): Series S at 1080p with DLSS Balanced (58%), Textures -1, Essential RAM preload, 80/75/75 density, safe Entry GPU opts (-15%+ GPU), VRS Off, and Reflex Off + Latency 2 for smooth native FPS with Hardware RT.'
          : 'Calibrado para GPUs classe RTX 3050 8 GB / RTX 2060 (inclusive PCs com 16 GB de RAM): Series S em 1080p com DLSS Balanced (58%), Texturas -1, pré-carga Essencial na RAM, densidade 80/75/75, otimizações seguras de GPU (-15%+ GPU), VRS Off e Reflex Off + Latency 2 para ótimo FPS nativo com RT por Hardware.'
      : isMeshEmuMid
        ? en
          ? 'Calibrated on physical RX 5700 (1080p VIrage fast-drive): FSR Performance (50%) + 0.5 sharpening, Textures -1, 3.0 GB Stream Pool (0 refusals), 70/50/50 density and safe Shadow/GI GPU opts push native FPS to ~31–32+ FPS (~57–58 FPS with FSR FG 2×) and eliminate flickering background buildings.'
          : 'Calibrado em RX 5700 física (1080p VIrage fast-drive): FSR Performance (50%) + nitidez 0,5, Texturas -1, Pool 3,0 GB (0 recusas), densidade 70/50/50 e otimizações seguras de Sombras/GI elevam o FPS nativo para ~31–32+ FPS (~57–58 FPS com FSR FG 2×) e eliminam prédios piscando ao fundo.'
      : compactTextures && is8Gb
        ? en
          ? 'Series S at 1080p with Textures -1 so Hardware RT + 8 GB VRAM never hits the texture eviction / CPU detile thrash loop.'
          : 'Series S em 1080p com Texturas -1 para que RT por Hardware + 8 GB de VRAM não entrem em loop de evicção e sobrecarga de CPU.'
        : is6Gb
          ? en
            ? 'Series S with Textures -1, Essential shader preload and ReBAR Direct off to stay comfortably below the ~5.0 GB DXGI budget without paging.'
            : 'Series S com Texturas -1, pré-carga Essencial e ReBAR Direct desligado para ficar com folga abaixo do teto DXGI (~5,0 GB) sem paginação.'
          : computeTier === 'mid-high'
            ? en
              ? 'Series S up to 1440p (capped below 4K) with Full textures — avoids the ~10–11 GB Series X paging cliff on 10 GB (~9.1 GB DXGI) cards.'
              : 'Series S até 1440p (teto abaixo de 4K) com texturas no máximo — evita o teto de paginação do Series X (~10–11 GB) em placas de 10 GB (~9,1 GB DXGI).'
            : en
              ? 'Series S capped at 1080p with ReBAR Direct off and Auto CPU workers. Start with Native (FG Off) before enabling Frame Gen.'
              : 'Series S com teto 1080p, ReBAR Direct desligado e workers automáticos. Teste em Nativo (FG Off) primeiro antes de ativar Frame Gen.'
    return {
      tier: is12GbMid ? 'high' : 'mid',
      tierLabel,
      tierNote,
      launch: {
        console: consoleProf,
        resolution: res,
        preloadNoDepth: preload,
        rebarDirectMode: 'auto',
        rt: rtVal,
        streamBudget: midStreamBudget,
        cardBudget: null,
        lazyPipelines: false,
        lowVramFg: false,
        frameLatency: midLatency,
      },
      settings: {
        upscaler,
        upscaler_mode: midUpMode,
        upscaler_sharpening: isMeshEmuMid ? '0.5' : 'default',
        upscaler_sharpener: 'default',
        scaling_mode: 'default',
        taa: 'default',
        hdr: 'default',
        texture_detail: compactTextures ? '1 level down' : 'default',
        draw_scale: drawVal,
        traffic_density: trafficVal,
        crowd_density: crowdVal,
        motion_blur: isMeshEmuMid || isLightRtGpu ? 'off' : 'default',
        ...(isMeshEmuMid || isLightRtGpu ? ENTRY_GPU_OPT_SETTINGS : RESET_ENTRY_GPU_OPT_SETTINGS),
        ...(isMeshEmuMid ? MESH_EMU_SHADOW_GI_OPT_SETTINGS : RESET_MESH_EMU_SHADOW_GI_OPT_SETTINGS),
        frame_rate: midFpsCap,
        frame_generation: fgMode,
        frame_generator: fgGen,
        reflex: midReflex,
        ray_reconstruction: midAutoRr ? 'on' : 'off',
        vrs_enabled: 'off',
        neural_rendering: 'off',
        neural_rendering_scale: '100%',
        frame_warp: 'default',
      },
      rows: [
        { label: en ? 'Active Engine' : 'Motor Selecionado', value: engineRowValue },
        { label: en ? 'Console Profile' : 'Perfil de Console', value: consoleProf === 'series-x' ? 'Xbox Series X' : 'Xbox Series S' },
        { label: en ? 'Output Resolution' : 'Resolução de Saída', value: resDisp },
        { label: 'Upscaler', value: `${upscalerDisp} · ${midUpModeDisp}` },
        {
          label: 'Ray Tracing',
          value: supportsRt ? 'Hardware DXR (Console)' : en ? 'Off · SM 6.6 Non-RT' : 'Desligado · SM 6.6 Sem RT',
        },
        {
          label: 'Ray Reconstruction / VRS',
          value: midAutoRr
            ? en ? 'RR On (Clean Floor/RT Reflections) · VRS Off' : 'RR Ligado (Reflexos RT Limpos) · VRS Off'
            : en ? 'RR Off · VRS Off' : 'RR Desligado · VRS Off',
        },
        { label: en ? 'Texture Detail' : 'Detalhe das Texturas', value: compactTextures ? (en ? '1 level down (-1)' : '1 nível abaixo (-1)') : (en ? 'Default (Full)' : 'Padrão (Máximo)') },
        {
          label: en ? 'Draw / Traffic / Crowd' : 'Distância / Trânsito / Multidão',
          value: densityDisp,
          ...(isLightRtGpu
            ? { note: en ? 'Light-RT GPU + Entry Opts' : 'GPU RT Entrada + Opts' }
            : trimCpuDensity
              ? { note: isMeshEmu ? (en ? '6-core CPU + Mesh Emu' : 'CPU 6 núcleos + Emulação Mesh') : (en ? '6-core CPU + RT' : 'CPU 6 núcleos + RT') }
              : {}),
        },
        { label: en ? 'Native FPS Cap' : 'Limite de FPS Nativo', value: `${midFpsCap} FPS` },
        { label: 'Frame Generation', value: fgRowValue },
        { label: en ? 'DLSS 5 / Overrides' : 'DLSS 5 / Extras', value: en ? 'Off (Clean reset)' : 'Desligado (Reset limpo)' },
        {
          label: en ? 'Shader Preload (RAM) / ReBAR' : 'Pré-carga na RAM / ReBAR',
          value: `${formatPreloadLabel(preload, lang)} · ${rebarPill}`,
        },
      ],
      toastMsg: en
        ? `Recommended Preset applied (${consoleProf === 'series-x' ? 'Series X' : 'Series S'} · ${effectiveRes.replace('x', '×')} · ${upscalerDisp} ${midUpMode} · FG ${fgMode.toUpperCase()} · ${midFpsCap} FPS)!`
        : `Preset Recomendado aplicado (${consoleProf === 'series-x' ? 'Series X' : 'Series S'} · ${effectiveRes.replace('x', '×')} · ${upscalerDisp} ${midUpMode} · FG ${fgMode.toUpperCase()} · ${midFpsCap} FPS)!`,
    }
  }

  const highFpsCap =
    computeTier === 'flagship'
      ? logicalCores >= 16
        ? isModern
          ? '120'
          : '90'
        : '60'
      : logicalCores >= 16 && isModern
        ? '90'
        : '60'
  const preload = hw?.recommendedPreload ?? 'auto'
  const rtVal: 'hardware' | 'off' = supportsRt ? 'hardware' : 'off'
  const highAutoRr = supportsDlss && supportsRt
  const capAt1440p = computeTier === 'mid-high' && (dw > 2560 || dh > 1440)
  const highRes = capAt1440p ? '2560x1440' : 'default'
  const resolvedHighRes = resolveAutoResolution(highRes, 'series-x', false, hw)
  const effectiveHighRes = resolvedHighRes !== 'default' ? resolvedHighRes : `${dw}x${dh}`
  const highOutW = Number(effectiveHighRes.split('x')[0]) || dw
  // Resolution-aware upscaler mode for Flagship / Mid-High targeting near-60 FPS native
  // with crisp RT reflections:
  // - Flagship on 1080p: Ultra Quality (77% ~832p) avoids crushing rays to 720p while staying near 60 FPS
  // - 1440p: Quality (67% ~960p)
  // - Flagship on 4K: Performance (50% = 1080p internal, or Balanced 58% on RTX 4090/5090) — never attempts 4K native!
  const highUpMode =
    computeTier === 'flagship' && highOutW > 2560
      ? isUltraFlagship
        ? 'balanced'
        : 'performance'
      : computeTier === 'flagship' && highOutW <= 1920
        ? 'ultra quality'
        : defaultUpMode
  const highUpModeDisp =
    highUpMode === 'ultra quality'
      ? 'Ultra Quality (77%)'
      : highUpMode === 'balanced'
        ? 'Balanced (58%)'
        : highUpMode === 'performance'
          ? 'Performance (50%)'
          : defaultUpModeDisp
  const highIntHint = estimateInternalResText(effectiveHighRes, upscalerDisp, highUpMode, lang)
  const baseHighDisp = capAt1440p
    ? '2560×1440 (1440p Cap)'
    : resolvedHighRes !== 'default' && resolvedHighRes !== `${dw}x${dh}`
      ? `Auto / Monitor (${resolvedHighRes.replace('x', '×')})`
      : en
        ? `Native (${dw}×${dh})`
        : `Nativa (${dw}×${dh})`
  const highResDisp = highIntHint ? `${baseHighDisp} · ${highIntHint}` : baseHighDisp
  const highTierLabel =
    computeTier === 'flagship'
      ? en ? 'Flagship GPU (12 GB+) · Series X Fidelity' : 'GPU Topo de Linha (12 GB+) · Fidelidade Series X'
      : en ? 'Mid-High GPU (12 GB+) · Series X up to 1440p' : 'GPU Média-Alta (12 GB+) · Series X até 1440p'
  const highTierNote = capAt1440p
    ? en
      ? `Full Xbox Series X fidelity capped at 1440p on your 4K display to keep high native FPS${highAutoRr ? ', with DLSS Ray Reconstruction for spotless reflections, VRS Off,' : ''} automatic RAM preload and ReBAR Direct Slab.`
      : `Fidelidade completa do Xbox Series X limitada em 1440p no seu monitor 4K para manter FPS nativo alto${highAutoRr ? ', com DLSS Ray Reconstruction para reflexos limpos, VRS Off,' : ''} pré-carga automática e ReBAR Direct Slab.`
    : en
      ? `Full 1:1 Xbox Series X fidelity at your monitor native resolution (${upscalerDisp} ${highUpModeDisp} tuned for near-60 FPS native)${highAutoRr ? ', with DLSS Ray Reconstruction ON + VRS Off for crisp floor/asphalt reflections,' : ''} automatic RAM preload and ReBAR Direct Slab.`
      : `Fidelidade máxima 1:1 do Xbox Series X na resolução nativa do seu monitor (${upscalerDisp} ${highUpModeDisp} calibrado para aproximar 60 FPS nativos)${highAutoRr ? ', com DLSS Ray Reconstruction ligado + VRS Off para reflexos limpos no chão/asfalto,' : ''} pré-carga automática e ReBAR Direct Slab.`
  return {
    tier: 'high',
    tierLabel: highTierLabel,
    tierNote: highTierNote,
    launch: {
      console: 'series-x',
      resolution: highRes,
      preloadNoDepth: preload,
      rebarDirectMode: 'auto',
      rt: rtVal,
      streamBudget: null,
      cardBudget: null,
      lazyPipelines: false,
      lowVramFg: false,
      frameLatency: 1,
    },
    settings: {
      upscaler,
      upscaler_mode: highUpMode,
      upscaler_sharpening: 'default',
      upscaler_sharpener: 'default',
      scaling_mode: 'default',
      taa: 'default',
      hdr: 'default',
      texture_detail: 'default',
      draw_scale: 'default',
      traffic_density: 'default',
      crowd_density: 'default',
      motion_blur: 'default',
      ...RESET_ENTRY_GPU_OPT_SETTINGS,
      ...RESET_MESH_EMU_SHADOW_GI_OPT_SETTINGS,
      frame_rate: highFpsCap,
      frame_generation: fgMode,
      frame_generator: fgGen,
      reflex: includeFg ? (isNvidia ? 'on' : 'off') : isModern ? 'off' : 'default',
      ray_reconstruction: highAutoRr ? 'on' : 'off',
      vrs_enabled: 'off',
      neural_rendering: 'off',
      neural_rendering_scale: '100%',
      frame_warp: 'default',
    },
    rows: [
      { label: en ? 'Active Engine' : 'Motor Selecionado', value: engineRowValue },
      { label: en ? 'Console Profile' : 'Perfil de Console', value: 'Xbox Series X' },
      { label: en ? 'Output Resolution' : 'Resolução de Saída', value: highResDisp },
      { label: 'Upscaler', value: `${upscalerDisp} · ${highUpModeDisp}` },
      {
        label: 'Ray Tracing',
        value: supportsRt ? 'Hardware DXR (Console)' : en ? 'Off · SM 6.6 Non-RT' : 'Desligado · SM 6.6 Sem RT',
      },
      {
        label: 'Ray Reconstruction / VRS',
        value: highAutoRr
          ? en ? 'RR On (Clean RT Reflections · RTX) · VRS Off' : 'RR Ligado (Reflexos RT Limpos · RTX) · VRS Off'
          : en ? 'RR Off · VRS Off' : 'RR Desligado · VRS Off',
      },
      { label: en ? 'Texture Detail' : 'Detalhe das Texturas', value: en ? 'Default (Full)' : 'Padrão (Máximo)' },
      { label: en ? 'Draw / Traffic / Crowd' : 'Distância / Trânsito / Multidão', value: '100% / 100% / 100%' },
      { label: en ? 'Native FPS Cap' : 'Limite de FPS Nativo', value: `${highFpsCap} FPS` },
      { label: 'Frame Generation', value: fgRowValue },
      { label: en ? 'DLSS 5 / Overrides' : 'DLSS 5 / Extras', value: en ? 'Off (Clean reset)' : 'Desligado (Reset limpo)' },
      {
        label: en ? 'Shader Preload (RAM) / ReBAR' : 'Pré-carga na RAM / ReBAR',
        value: `${formatPreloadLabel(preload, lang)} · ReBAR Auto (On)`,
      },
    ],
    toastMsg: en
      ? `Recommended Preset applied (Series X · ${effectiveHighRes.replace('x', '×')} · ${upscalerDisp} ${highUpMode} · ${highAutoRr ? 'RR ON · ' : ''}FG ${fgMode.toUpperCase()} · ${highFpsCap} FPS)!`
      : `Preset Recomendado aplicado (Series X · ${effectiveHighRes.replace('x', '×')} · ${upscalerDisp} ${highUpMode} · ${highAutoRr ? 'RR ON · ' : ''}FG ${fgMode.toUpperCase()} · ${highFpsCap} FPS)!`,
  }
}

export function essentialRuntimeIdsForGpu(gpu: string): string[] {
  const isRtx = /\brtx\b|blackwell|\bada\b/i.test(gpu)
  const isRtx50 = /\brtx\s*50\d{2}\b|blackwell/i.test(gpu)
  const isRtx40 = /\brtx\s*40\d{2}\b|\bada\b/i.test(gpu)
  const isIntel = /\bintel\b|\barc\b/i.test(gpu)
  const ids = ['agility', 'sdl']
  if (isRtx) {
    // Auto-Hardware enables DLSS + Ray Reconstruction on compatible RTX GPUs for clean RT reflections.
    ids.push('dlss', 'dlss-rr')
    // Streamline enables native DLSS Frame Generation (2x on RTX 40, 2x/3x/4x on RTX 50) + Reflex.
    // Older RTX 20/30 use DLSS upscaling + universal FSR 2x FG without forcing Streamline/MFG.
    if (isRtx50 || isRtx40) {
      ids.push('streamline')
    } else {
      ids.push('fsr')
    }
  } else if (isIntel) {
    // Intel Arc: XeSS + FSR + ANR (Exp.), plus DLSS/Streamline bridges required for OptiScaler FGInput=nvngxfg
    ids.push('xess', 'fsr', 'anr-optiscaler', 'dlss', 'streamline')
  } else {
    // AMD Radeon, NVIDIA GTX (no Tensor Cores / no DLSS): FSR + ANR (Exp.) + DLSS/Streamline bridges for OptiScaler
    ids.push('fsr', 'anr-optiscaler', 'dlss', 'streamline')
  }
  return ids
}

function collectMissingConfigDeps(s: AppState, lang: 'pt-BR' | 'en'): MissingConfigDep[] {
  if (s.runtimes.length === 0 || !s.config) return []
  const hasRt = (id: string) => s.runtimes.find((r) => r.id === id)?.status === 'Verified'
  const gpu = s.hardware?.gpu ?? ''
  const isRtx = /\brtx\b|blackwell|\bada\b/i.test(gpu)
  const isRtx50 = /\brtx\s*50\d{2}\b|blackwell/i.test(gpu)
  const isRtx40 = /\brtx\s*40\d{2}\b|\bada\b/i.test(gpu)
  const isRtx2030 = /\brtx\s*[23]0\d{2}\b|\brtx\s*a\d{3,4}\b/i.test(gpu)
  const isIntel = /\bintel\b|\barc\b/i.test(gpu)
  const upscaler = (s.settings['upscaler'] ?? 'default').toLowerCase()
  const fg = (s.settings['frame_generation'] ?? 'default').toLowerCase()
  const fgGen = (s.settings['frame_generator'] ?? 'default').toLowerCase()
  const rr = (s.settings['ray_reconstruction'] ?? 'off').toLowerCase()
  const nr = (s.settings['neural_rendering'] ?? 'off').toLowerCase()
  const deps: MissingConfigDep[] = []

  if (!hasRt('agility')) {
    deps.push({
      runtimeId: 'agility',
      area: 'core',
      title: 'Direct3D 12 Agility SDK',
      reason: lang === 'en' ? 'Required core DirectX 12 runtime (D3D12Core.dll).' : 'Runtime DirectX 12 obrigatório para iniciar o jogo (D3D12Core.dll).',
    })
  }
  if (!hasRt('sdl')) {
    deps.push({
      runtimeId: 'sdl',
      area: 'core',
      title: 'SDL3',
      reason: lang === 'en' ? 'Required for game window and controller input (SDL3.dll).' : 'Obrigatório para a janela do jogo e suporte a controles (SDL3.dll).',
    })
  }
  if ((upscaler === 'dlss' || (upscaler === 'default' && isRtx)) && !hasRt('dlss')) {
    deps.push({
      runtimeId: 'dlss',
      area: 'upscaler',
      title: 'NVIDIA DLSS',
      reason: lang === 'en'
        ? 'DLSS upscaling is selected, but nvngx_dlss.dll is missing (game will fall back to default upscaler).'
        : 'DLSS está selecionado, mas nvngx_dlss.dll está ausente (o jogo cairá para o upscaler padrão).',
    })
  }
  if ((upscaler === 'fsr' || (upscaler === 'default' && !isRtx && !isIntel) || ((fg === '2x' || fg === '3x' || fg === '4x') && (fgGen === 'fsr' || (fgGen === 'default' && !isRtx)))) && !hasRt('fsr')) {
    deps.push({
      runtimeId: 'fsr',
      area: upscaler === 'fsr' || (upscaler === 'default' && !isRtx && !isIntel) ? 'upscaler' : 'fg',
      title: 'AMD FidelityFX (FSR)',
      reason: lang === 'en'
        ? 'AMD FSR / FSR Frame Generation is selected (or default for AMD/GTX GPUs), but the FidelityFX runtime is not installed.'
        : 'AMD FSR / Frame Generation FSR selecionado (ou padrão para GPUs AMD/GTX), mas o runtime FidelityFX não está instalado.',
    })
  }
  if ((upscaler === 'xess' || (upscaler === 'default' && isIntel) || ((fg === '2x' || fg === '3x' || fg === '4x') && fgGen === 'xess')) && !hasRt('xess')) {
    deps.push({
      runtimeId: 'xess',
      area: upscaler === 'xess' || (upscaler === 'default' && isIntel) ? 'upscaler' : 'fg',
      title: 'Intel XeSS',
      reason: lang === 'en'
        ? 'Intel XeSS is selected (or default for Intel Arc), but the XeSS runtime is not installed.'
        : 'Intel XeSS selecionado (ou padrão para Intel Arc), mas o runtime XeSS não está instalado.',
    })
  }
  if ((rr === 'on' || rr === 'ultra') && !hasRt('dlss-rr')) {
    deps.push({
      runtimeId: 'dlss-rr',
      area: 'rt',
      title: 'NVIDIA DLSS Ray Reconstruction',
      reason: lang === 'en'
        ? 'Ray Reconstruction is enabled, but nvngx_dlssd.dll is missing.'
        : 'Ray Reconstruction está ativado, mas nvngx_dlssd.dll não está instalado.',
    })
  }
  const nrOk = hasRt('dlss-nr') || hasRt('dlss-nr-compat')
  if (nr === 'on' && !nrOk) {
    const recNr = recommendedNrRuntimeId(gpu)
    deps.push({
      runtimeId: recNr,
      area: 'dlss5',
      title: recNr === 'dlss-nr' ? 'DLSS 5 Neural Rendering (RTX 50)' : 'DLSS 5 Neural Rendering (openNR)',
      reason: lang === 'en'
        ? 'DLSS 5 Neural Rendering is ON, but nvngx_dlssnr.dll is not installed — it will not activate in-game.'
        : 'DLSS 5 Neural Rendering está ativado, mas nvngx_dlssnr.dll não está instalado — ele não será ativado no jogo.',
    })
  }
  const wantsDlssFg = (fg === '2x' || fg === '3x' || fg === '4x') && (fgGen === 'dlss' || (fgGen === 'default' && isRtx))
  if (wantsDlssFg && !hasRt('streamline')) {
    deps.push({
      runtimeId: 'streamline',
      area: 'fg',
      title: 'NVIDIA Streamline',
      reason: lang === 'en'
        ? 'DLSS Frame Generation requires NVIDIA Streamline (sl.interposer.dll / sl.dlss_g.dll). Without it, DLSS FG stays disabled or falls back to FSR.'
        : 'DLSS Frame Generation exige o NVIDIA Streamline (sl.interposer.dll / sl.dlss_g.dll). Sem ele, o DLSS FG não ativa ou cai para FSR.',
    })
  }
  // RTX 50 has native hardware 2x/3x/4x MFG via Streamline and NEVER needs MFG-Unlocker.
  // RTX 40 only needs MFG-Unlocker for 3x/4x; RTX 20/30 needs it only if DLSS FG is actively enabled.
  const wantsMfg = wantsDlssFg && !isRtx50 && (isRtx2030 || (isRtx40 && (fg === '3x' || fg === '4x')))
  if (wantsMfg && !hasRt('mfg')) {
    deps.push({
      runtimeId: 'mfg',
      area: 'fg',
      title: 'Universal MFG-Unlocker',
      reason: lang === 'en'
        ? 'DLSS Multi-Frame Gen (3×/4× on RTX 40, or DLSS FG on RTX 20/30) requires Universal MFG-Unlocker.'
        : 'DLSS Multi-Frame Gen (3×/4× na RTX 40 ou DLSS FG na RTX 20/30) exige o Universal MFG-Unlocker.',
    })
  }
  return deps
}

function renderInlineDepAlerts(s: AppState, deps: MissingConfigDep[], area: MissingConfigDep['area'], lang: 'pt-BR' | 'en'): string {
  const list = deps.filter((d) => d.area === area)
  if (list.length === 0) return ''
  const anyDownloading = Boolean(s.downloadingRuntime)
  return list
    .map((d) => {
      const thisActive = s.downloadingRuntime === d.runtimeId || Boolean(s.runtimeProgress[d.runtimeId])
      const p = s.runtimeProgress[d.runtimeId]
      const pct = p && p.total && p.total > 0 ? Math.min(100, Math.round((p.bytes / p.total) * 100)) : null
      return `
      <div class="dep-alert">
        <div style="min-width:0;flex:1">
          <strong>${lang === 'en' ? 'Missing dependency' : 'Dependência faltando'}: ${esc(d.title)}</strong> — ${esc(d.reason)}
          ${p ? `<div style="margin-top:3px;color:var(--accent);font-family:var(--font-mono)">${esc(p.message)}${pct != null ? ` · ${pct}%` : ''}${p.total ? ` (${fmtBytes(p.bytes)} / ${fmtBytes(p.total)})` : ''}</div>` : ''}
        </div>
        <div style="display:flex;gap:6px;flex-shrink:0">
          ${
            thisActive
              ? `<button type="button" class="btn danger sm" data-action="cancel-runtime-download">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>`
              : `<button type="button" class="btn danger sm" data-action="install-runtime" data-id="${esc(d.runtimeId)}" ${anyDownloading ? 'disabled' : ''}>${lang === 'en' ? `Install ${d.title}` : `Instalar ${d.title}`}</button>`
          }
          <button type="button" class="btn sm" data-action="goto-runtimes">PC Setup → Runtimes</button>
        </div>
      </div>`
    })
    .join('')
}

function recommendedNrRuntimeId(gpuName: string): 'dlss-nr' | 'dlss-nr-compat' {
  return /rtx\s*50\d\d/i.test(gpuName) ? 'dlss-nr' : 'dlss-nr-compat'
}

interface RemonoOptMeta {
  key: string
  group: 'cpu' | 'd3d12'
  titlePt: string
  titleEn: string
  descPt: string
  descEn: string
}

const REMONO_OPT_CATALOG: RemonoOptMeta[] = [
  // CPU In-Memory Micro-Optimizations (15)
  {
    key: 'LARP_REMONO_INLINE_TLS',
    group: 'cpu',
    titlePt: 'TLS Inline 100% (Win32 TEB)',
    titleEn: '100% Static TLS Inlining (Win32 TEB)',
    descPt: 'Elimina chamadas indiretas de TLS alocando slots nativos verificados na TEB do Windows (0 thunks).',
    descEn: 'Eliminates indirect TLS thunks by allocating verified native Win32 TEB slots (0 thunks remaining).',
  },
  {
    key: 'LARP_REMONO_NO_CLWB',
    group: 'cpu',
    titlePt: 'Desativar Flushes CLWB de Console',
    titleEn: 'Bypass Console UMA CLWB Flushes',
    descPt: 'Evita descarte desnecessário de cache L1/L2 para a RAM herdado da memória unificada de console.',
    descEn: 'Avoids redundant CPU cache-line writeback loops inherited from console unified memory.',
  },
  {
    key: 'LARP_REMONO_AUDIO_NO_NTSTORE',
    group: 'cpu',
    titlePt: 'Áudio L1-Cached (Sem NT-Store)',
    titleEn: 'L1-Cached Audio Vector Stores',
    descPt: 'Converte escritas não-temporais do mixer de áudio em lojas vetoriais em cache L1.',
    descEn: 'Converts short non-temporal audio mixer streaming stores into L1-cached vector stores.',
  },
  {
    key: 'LARP_REMONO_NTSTORE_MEMSET',
    group: 'cpu',
    titlePt: 'Memset Vetorial em Cache (Sem sfence)',
    titleEn: 'Cached Vector Memset (No sfence)',
    descPt: 'Troca loops curtos de memset não-temporal + sfence por escritas normais em cache L1.',
    descEn: 'Replaces short non-temporal memset + sfence loops with fast cached vector writes.',
  },
  {
    key: 'LARP_REMONO_NO_REDUNDANT_MFENCE',
    group: 'cpu',
    titlePt: 'Remover Barreiras mfence Redundantes',
    titleEn: 'Remove Redundant x86-64 TSO Fences',
    descPt: 'Remove barreiras mfence/sfence já serializadas por instruções lock adjacentes em x86-64.',
    descEn: 'Removes redundant mfence/sfence instructions already serialized by adjacent atomic locks.',
  },
  {
    key: 'LARP_REMONO_TTAS_SPINLOCK',
    group: 'cpu',
    titlePt: 'Spinlocks TTAS com Pause',
    titleEn: 'Test-and-Test-and-Set Spinlocks',
    descPt: 'Reduz contenção de barramento em locks quentes lendo antes de tentar lock atômico.',
    descEn: 'Reduces multi-core cache-line bouncing on hot spinlocks using read-first TTAS + pause.',
  },
  {
    key: 'LARP_REMONO_TEST_BEFORE_LOCK_AND',
    group: 'cpu',
    titlePt: 'Leitura Prévia em Bitmasks Atômicas',
    titleEn: 'Read-Before-Lock Atomic Bitmasks',
    descPt: 'Pula escritas atômicas globais quando o bit desejado já está no estado final.',
    descEn: 'Skips expensive global atomic writes when the target bitmask state is already satisfied.',
  },
  {
    key: 'LARP_REMONO_COALESCE_LOCK_BITSET',
    group: 'cpu',
    titlePt: 'Coalescência de Bitsets Atômicos',
    titleEn: 'Coalesced Atomic Bitset Updates',
    descPt: 'Agrupa múltiplas atualizações de bits em uma única operação atômica por lote.',
    descEn: 'Combines consecutive atomic bitset updates into fewer locked memory operations.',
  },
  {
    key: 'LARP_REMONO_LOCAL_XCHG_MOV',
    group: 'cpu',
    titlePt: 'Simplificar xchg Local de Pilha',
    titleEn: 'Stack-Local xchg -> mov Simplification',
    descPt: 'Remove prefixos de lock desnecessários em variáveis estritamente locais à thread.',
    descEn: 'Replaces unnecessary locked exchanges on thread-local stack slots with plain moves.',
  },
  {
    key: 'LARP_REMONO_DAG_AVX2_SPARSE',
    group: 'cpu',
    titlePt: 'Escalonador DAG Esparso em AVX2',
    titleEn: 'AVX2 Sparse Job DAG Loop',
    descPt: 'Acelera varredura de dependências esparsas dos job workers usando instruções AVX2.',
    descEn: 'Accelerates sparse dependency scans in job worker queues using AVX2 vector ops.',
  },
  {
    key: 'LARP_REMONO_INLINE_HELPERS',
    group: 'cpu',
    titlePt: 'Inlining de Funções Auxiliares Quentes',
    titleEn: 'Inline Hot Leaf Engine Helpers',
    descPt: 'Faz inline em memória de pequenas funções folha chamadas milhões de vezes por segundo.',
    descEn: 'Inlines tiny frequently-called leaf helpers in memory to eliminate call/ret overhead.',
  },
  {
    key: 'LARP_REMONO_SCARLETT_W3',
    group: 'cpu',
    titlePt: 'Otimizações de Job Workers (Onda 3)',
    titleEn: 'Hot Job Worker Loops (Wave 3)',
    descPt: 'Reduz custo de CPU nos laços mais quentes de geometria e visibilidade em áreas densas.',
    descEn: 'Trims CPU cycles inside dense-city geometry and visibility job worker loops.',
  },
  {
    key: 'LARP_REMONO_SCARLETT_W4',
    group: 'cpu',
    titlePt: 'Otimizações de Job Workers (Onda 4)',
    titleEn: 'Hot Job Worker Loops (Wave 4)',
    descPt: 'Otimizações complementares de despacho e preparação nas threads de trabalho.',
    descEn: 'Additional dispatch and preparation cycle reductions across worker threads.',
  },
  {
    key: 'LARP_REMONO_RECYCLE_BUCKETS',
    group: 'cpu',
    titlePt: 'Reciclador de Buckets Esparsos em AVX2',
    titleEn: 'AVX2 Sparse Bucket Recyclers',
    descPt: 'Varre buckets vazios em leitura pura de 128 bytes/ciclo sem sujar linhas de cache L1/L2.',
    descEn: 'Scans empty hash buckets read-only in 128-byte AVX2 chunks without dirtying cache lines.',
  },
  {
    key: 'LARP_REMONO_SPHERE_SELECT',
    group: 'cpu',
    titlePt: 'Culling de Esferas AVX2+FMA com Zero-Skip',
    titleEn: 'AVX2+FMA Zero-Hit Skip Sphere Culling',
    descPt: 'Mantém ponteiros em registradores e pula escritas/permutações quando um bloco de 8 esferas não tem acertos.',
    descEn: 'Hoists SoA pointers and skips LUT loads, permutes, and stores on zero-hit culling blocks.',
  },
  {
    key: 'LARP_REMONO_AT_POOL_GROW',
    group: 'cpu',
    titlePt: 'Expansão do Pool Fixo de Entidades (20k → 80k)',
    titleEn: 'Expanded Fixed Entity Pool (20k -> 80k)',
    descPt: 'Amplia o pool interno de 48 bytes de 20 mil para 80 mil entradas, evitando crashes em sessões longas e cenas densas.',
    descEn: 'Expands the internal 48-byte entry pool from 20k to 80k slots to prevent dense-scene exhaustion crashes.',
  },
  {
    key: 'LARP_REMONO_SIMD_VIEWFINISH',
    group: 'cpu',
    titlePt: 'Busca de Views em SSE2 (SwissTable)',
    titleEn: 'SSE2 SwissTable View Lookup',
    descPt: 'Acelera finalização e busca de descriptors de view com sondagem SIMD SSE2.',
    descEn: 'Speeds up descriptor view lookups and completion via SSE2 SwissTable probing.',
  },
  {
    key: 'LARP_REMONO_FAST_MATBIND',
    group: 'cpu',
    titlePt: 'Bind Rápido de Materiais',
    titleEn: 'Fast Asymmetric Material Binding',
    descPt: 'Evita locks no caminho quente de vinculação de materiais usando sincronização assimétrica.',
    descEn: 'Eliminates hot-path locks on material binding with asymmetric write-buffer fencing.',
  },
  // D3D12 Draw, Streaming & Anti-Stutter Engine (7)
  {
    key: 'LARP_REMONO_DRAW_FAST',
    group: 'd3d12',
    titlePt: 'Caminho Rápido de Draw (SSE4.2 CRC32C)',
    titleEn: 'Fast Draw Path (SSE4.2 CRC32C)',
    descPt: 'Acelera hashing de estado de pipeline e reduz custo por draw call na CPU.',
    descEn: 'Uses hardware SSE4.2 CRC32C state hashing to cut per-draw CPU preparation cost.',
  },
  {
    key: 'LARP_REMONO_DRAW_FAST2',
    group: 'd3d12',
    titlePt: 'TablePlan Pré-calculado & Sombras Zero-Arc',
    titleEn: 'Precomputed TablePlan & Zero-Arc Shadows',
    descPt: 'Elimina alocações e contagem atômica de referências em sombras indiretas.',
    descEn: 'Eliminates per-draw reference-count bounces and precomputes root table plans.',
  },
  {
    key: 'LARP_REMONO_OBJECT_DIRECT_SLAB',
    group: 'd3d12',
    titlePt: 'Pool Slab 16 MiB GPU_UPLOAD (ReBAR)',
    titleEn: '16 MiB GPU_UPLOAD Direct Slab Pool',
    descPt: 'Sub-aloca objetos diretos em blocos de 16 MiB na VRAM, eliminando travadas de alocação síncrona.',
    descEn: 'Sub-allocates direct GPU_UPLOAD objects in 16 MiB slabs to eliminate synchronous allocation hitches.',
  },
  {
    key: 'LARP_REMONO_BATCH_GPU_DETILE',
    group: 'd3d12',
    titlePt: 'Detile de Texturas em Lote na GPU',
    titleEn: 'Batched GPU Texture Detiling',
    descPt: 'Agrupa conversões de layout de texturas na GPU reduzindo overhead de submissão.',
    descEn: 'Batches texture detiling dispatches on the GPU to lower command submission overhead.',
  },
  {
    key: 'LARP_REMONO_BURST_TEX_PREMAKE',
    group: 'd3d12',
    titlePt: 'Pré-criação em Rajada de Texturas',
    titleEn: 'Burst Texture Pre-Creation',
    descPt: 'Prepara recursos de textura em lotes durante movimentação rápida pela cidade.',
    descEn: 'Pre-creates incoming streaming texture resources in batches during fast travel.',
  },
  {
    key: 'LARP_REMONO_MIPS_BUDGET',
    group: 'd3d12',
    titlePt: 'Orçamento Adaptativo de Mip Streaming',
    titleEn: 'Adaptive Mip Streaming Budget',
    descPt: 'Fatia promoções de mip por submissão para suavizar picos de 1% low ao dirigir rápido.',
    descEn: 'Slices mip promotions per submission to smooth out 1% low spikes during fast driving.',
  },
  {
    key: 'LARP_REMONO_HEAPFEED_FAST',
    group: 'd3d12',
    titlePt: 'HeapFeed Sem Alocações (SmallVec)',
    titleEn: 'Zero-Alloc HeapFeed Intervals',
    descPt: 'Remove alocações de heap na mesclagem de intervalos de upload de memória da GPU.',
    descEn: 'Avoids heap allocations when coalescing GPU memory upload intervals every frame.',
  },
  {
    key: 'LARP_REMONO_MEMORY_GOVERNOR',
    group: 'd3d12',
    titlePt: 'Governador Proativo de VRAM WDDM (Modern)',
    titleEn: 'Proactive WDDM Local-VRAM Governor (Modern)',
    descPt: 'Monitora residência real na GPU via WDDM e libera mips/heaps ociosos antes de o Windows despejar memória para a RAM.',
    descEn: 'Tracks real local GPU residency via WDDM and trims idle mips/heaps before Windows spills memory over PCIe.',
  },
  {
    key: 'LARP_REMONO_NATIVE_SHADERS',
    group: 'd3d12',
    titlePt: '37 Shaders Nativos Otimizados (Modern · BLAKE3)',
    titleEn: '37 Verified Optimized Native Shaders (Modern)',
    descPt: 'Aplica 37 shaders otimizados verificados por assinatura sem exigir recompilação de render.pack.',
    descEn: 'Applies 37 signature-verified optimized shaders at runtime with zero render.pack rebuild.',
  },
  {
    key: 'LARP_REMONO_RT_STEADY_OBJECTS',
    group: 'd3d12',
    titlePt: 'Reflexos RT Estáveis (Anti-Popping na Água)',
    titleEn: 'Steady RT Reflections (Zero Water Popping)',
    descPt: 'Mantém histerese angular nos objetos distantes refletidos na água com RT, eliminando árvores piscando.',
    descEn: 'Adds angular hysteresis to distant RT-reflected objects so trees stay steady in water reflections.',
  },
  {
    key: 'LARP_REMONO_TREE_FADE',
    group: 'd3d12',
    titlePt: 'Árvores 3D Completas & Transição Suave (Modern)',
    titleEn: 'Full 3D Trees & Smooth Crossfade (Modern)',
    descPt: 'Estende a transição 3D de árvores (10 m / 50 m) e escala o alcance conforme Qualidade das Árvores (Alto = 1,5×, Ultra = 2×).',
    descEn: 'Smooths 3D tree crossfades (10 m / 50 m) and scales full 3D reach with Tree Quality (High = 1.5x, Ultra = 2x).',
  },
  {
    key: 'LARP_REMONO_CSM_NO_HALFRES',
    group: 'd3d12',
    titlePt: 'Sombras Dinâmicas CSM em Resolução Cheia (Modern)',
    titleEn: 'Full-Resolution Dynamic CSM Shadows (Modern)',
    descPt: 'Impede rebaixamento dinâmico de sombras CSM sob movimento rápido, evitando quadrados pretos sob pontes/viadutos.',
    descEn: 'Prevents dynamic half-resolution CSM shadow downgrades during fast travel, keeping bridge shadows crisp.',
  },
  {
    key: 'LARP_REMONO_NON_RT_DESPIKE',
    group: 'd3d12',
    titlePt: 'Filtro Anti-Firefly Sem RT (Modern)',
    titleEn: 'Non-RT Pre-Upscaler Firefly Clamp (Modern)',
    descPt: 'Remove pontinhos brancos especulares isolados antes do upscaler quando Ray Tracing está desligado.',
    descEn: 'Removes isolated specular firefly speckles prior to upscaling whenever Ray Tracing is off.',
  },
]

function rebarDirectActive(s: AppState): {
  mode: 'auto' | 'on' | 'off'
  active: boolean
  requested: boolean
  biosEnabled: boolean | null
  barGb: number | null
  vramGb: number
  recommended: boolean
} {
  const raw = s.config?.launch.rebarDirectMode ?? 'auto'
  const mode: 'auto' | 'on' | 'off' = raw === 'on' || raw === 'off' ? raw : 'auto'
  const vramGb = s.hardware?.vramBytes ? Math.round(s.hardware.vramBytes / 1073741824) : 0
  const rec = s.hardware?.rebarRecommended ?? vramGb >= 12
  const biosEnabled = s.hardware?.rebarBiosEnabled ?? null
  const barGb = s.hardware?.rebarBarBytes ? Math.round(s.hardware.rebarBarBytes / 1073741824) : null
  const requested = mode === 'on' || (mode === 'auto' && rec)
  const active = requested && biosEnabled !== false
  return { mode, active, requested, biosEnabled, barGb, vramGb, recommended: rec }
}

function countEnabledRemonoOpts(s: AppState, group?: 'cpu' | 'd3d12'): { on: number; total: number } {
  const overrides = s.config?.launch.remonoOptOverrides ?? {}
  const list = group ? REMONO_OPT_CATALOG.filter((o) => o.group === group) : REMONO_OPT_CATALOG
  const on = list.filter((o) => overrides[o.key] !== false).length
  return { on, total: list.length }
}

function renderFgGeneratorButtons(s: AppState, fgGen: string, lang: Lang): string {
  const hw = s.hardware
  const supportsDlss = !hw || hw.supportsDlss
  const isRtx50 = /\brtx\s*50\d{2}\b/i.test(hw?.gpu ?? '')
  const anrInstalled = s.runtimes.some((r) => r.id === 'anr-optiscaler' && r.status === 'Verified')
  const anrActive = Boolean(s.config?.launch.useAnrOptiscaler)
  const activeVal = anrActive ? 'anr' : fgGen

  const opts: { value: string; label: string; title?: string }[] = [{ value: 'default', label: 'Auto' }]
  if (supportsDlss) {
    opts.push({ value: 'dlss', label: 'DLSS' })
    if (anrInstalled || anrActive || isAdvanced(s)) {
      opts.push({
        value: 'anr',
        label: 'ANR (Exp.)',
        title: isRtx50
          ? lang === 'en'
            ? 'RTX 50 already has native DLSS MFG 4×/6×'
            : 'RTX 50 já possui DLSS MFG 4×/6× nativo'
          : undefined,
      })
    }
  } else {
    // On non-DLSS GPUs (AMD / Intel / GTX), automatically replace the DLSS slot with ANR (Exp.).
    opts.push({
      value: 'anr',
      label: 'ANR (Exp.)',
      title:
        lang === 'en'
          ? 'Universal Multi-Frame Gen 2×–6× via ANR + OptiScaler'
          : 'Multi-Frame Gen universal 2×–6× via ANR + OptiScaler',
    })
  }
  opts.push({ value: 'fsr', label: 'FSR' })
  opts.push({ value: 'xess', label: 'XeSS' })
  return segButtons('setting-frame_generator', activeVal, opts)
}

function renderAnrInlineNote(s: AppState, lang: Lang): string {
  if (!s.config?.launch.useAnrOptiscaler) return ''
  const en = lang === 'en'
  const rt = s.runtimes.find((r) => r.id === 'anr-optiscaler')
  const verified = rt?.status === 'Verified'
  const busy = s.downloadingRuntime === 'anr-optiscaler'
  if (!verified) {
    return `<div style="margin-top:6px;display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:12px;color:var(--warn)">
      <span>${en ? 'ANR + OptiScaler not installed yet (~79 MB).' : 'ANR + OptiScaler ainda não instalado (~79 MB).'}</span>
      <button type="button" class="btn sm primary" data-action="install-runtime" data-id="anr-optiscaler" ${busy ? 'disabled' : ''}>${busy ? (en ? 'Downloading...' : 'Baixando...') : en ? 'Install ANR (79 MB)' : 'Instalar ANR (79 MB)'}</button>
    </div>`
  }
  const slVerified = s.runtimes.some((r) => r.id === 'streamline' && r.status === 'Verified')
  const dlssVerified = s.runtimes.some((r) => r.id === 'dlss' && r.status === 'Verified')
  const slBusy = s.downloadingRuntime === 'streamline' || s.downloadingRuntime === 'dlss'
  if (!slVerified || !dlssVerified) {
    return `<div style="margin-top:6px;display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:12px;color:var(--warn)">
      <span>${en ? 'ANR + OptiScaler requires Streamline & DLSS bridge DLLs to activate Frame Gen.' : 'ANR + OptiScaler precisa das DLLs ponte de Streamline e DLSS para ativar o Frame Gen.'}</span>
      <button type="button" class="btn sm primary" data-action="install-runtime" data-id="anr-optiscaler" ${slBusy ? 'disabled' : ''}>${slBusy ? (en ? 'Downloading...' : 'Baixando...') : en ? 'Install Bridges' : 'Instalar Dependências'}</button>
    </div>`
  }
  const supportsDlss = !s.hardware || s.hardware.supportsDlss
  return `<div style="margin-top:4px;font-size:11.5px;color:var(--fg-muted)">${
    supportsDlss
      ? en
        ? 'ANR + OptiScaler active (overrides native DLSS until switched back).'
        : 'ANR + OptiScaler ativo (substitui o DLSS nativo até você trocar de volta).'
      : en
        ? 'Native DLSS requires RTX · ANR + OptiScaler active (2×–6×).'
        : 'DLSS nativo requer RTX · ANR + OptiScaler ativo (2×–6×).'
  }</div>`
}

function segButtons(
  action: string,
  current: string,
  items: { value: string; label: string; disabled?: boolean; title?: string }[],
): string {
  return `<div class="seg">${items
    .map(
      (i) =>
        `<button type="button" class="${current === i.value ? 'active' : ''}" data-action="${action}" data-value="${esc(i.value)}"${i.disabled ? ' disabled' : ''}${i.title ? ` title="${esc(i.title)}"` : ''}>${esc(i.label)}</button>`,
    )
    .join('')}</div>`
}

function toggleBtn(action: string, on: boolean, key = '', disabled = false): string {
  return `<button type="button" class="toggle ${on ? 'on' : ''}" data-action="${action}" ${key ? `data-key="${esc(key)}"` : ''} aria-pressed="${on}" ${disabled ? 'disabled' : ''}></button>`
}

function isAdvanced(s: AppState): boolean {
  return s.config?.launch.uiMode === 'advanced'
}

type RtPreset = 'off' | 'light' | 'console' | 'rr' | 'custom'
interface RtPresetState {
  activeBtn: 'off' | 'light' | 'console' | 'rr'
  preset: RtPreset
  customized: boolean
}

function detectRtPresetState(s: AppState): RtPresetState {
  const cfg = s.config!
  if (cfg.launch.rt === 'off') return { activeBtn: 'off', preset: 'off', customized: false }
  const bvh = s.settings['bvh_quality'] ?? 'default'
  const rtd = s.settings['rt_directional_shadows'] ?? 'default'
  const rtl = s.settings['rt_local_shadows'] ?? 'default'
  const rtm = s.settings['rt_dynamic_shadows'] ?? 'default'
  const rtf = s.settings['rt_lod_light_shadows'] ?? 'default'
  const gi = s.settings['global_illumination_quality'] ?? 'default'
  const rr = (s.settings['ray_reconstruction'] ?? 'default').toLowerCase()
  const rrActive = rr === 'on' || rr === 'ultra'
  if (bvh === 'low' && rtd === 'low' && rtl === 'low' && gi === 'low' && !rrActive) {
    return { activeBtn: 'light', preset: 'light', customized: false }
  }
  const isPs5Pro = effectiveConsoleProfile(s) === 'ps5-pro'
  const matchesConsole = isPs5Pro
    ? bvh === PS5_PRO_SETTINGS['bvh_quality'] &&
      rtd === PS5_PRO_SETTINGS['rt_directional_shadows'] &&
      rtl === 'default' &&
      rtm === PS5_PRO_SETTINGS['rt_dynamic_shadows'] &&
      rtf === PS5_PRO_SETTINGS['rt_lod_light_shadows'] &&
      gi === PS5_PRO_SETTINGS['global_illumination_quality']
    : [bvh, rtd, rtl, rtm, rtf, gi].every((v) => v === 'default')
  if (rrActive) {
    return { activeBtn: 'rr', preset: matchesConsole ? 'rr' : 'custom', customized: !matchesConsole }
  }
  return { activeBtn: 'console', preset: matchesConsole ? 'console' : 'custom', customized: !matchesConsole }
}

function detectRtPreset(s: AppState): RtPreset {
  return detectRtPresetState(s).preset
}

type ImpactKind = 'gpu' | 'cpu' | 'vram' | 'ram' | 'lat' | 'exp'
type ImpactLevel = 'high' | 'med' | 'low'
interface ImpactTag {
  kind: ImpactKind
  level?: ImpactLevel
}

const EXPLICIT_IMPACTS: Record<string, ImpactTag[]> = {
  console: [{ kind: 'vram', level: 'high' }, { kind: 'gpu', level: 'high' }, { kind: 'cpu', level: 'med' }],
  resolution: [{ kind: 'gpu', level: 'high' }, { kind: 'vram', level: 'high' }],
  display_mode: [{ kind: 'lat' }],
  hdr: [{ kind: 'gpu', level: 'low' }],
  frame_rate: [{ kind: 'cpu', level: 'med' }, { kind: 'gpu', level: 'med' }],
  vsync_group: [{ kind: 'lat' }],
  rt_preset: [{ kind: 'gpu', level: 'high' }, { kind: 'vram', level: 'med' }, { kind: 'cpu', level: 'med' }],
  draw_scale: [{ kind: 'cpu', level: 'high' }, { kind: 'gpu', level: 'med' }, { kind: 'vram', level: 'med' }],
  traffic_density: [{ kind: 'cpu', level: 'high' }, { kind: 'vram', level: 'med' }, { kind: 'ram', level: 'med' }],
  crowd_density: [{ kind: 'cpu', level: 'high' }, { kind: 'ram', level: 'med' }, { kind: 'vram', level: 'low' }],
  texture_detail: [{ kind: 'vram', level: 'high' }, { kind: 'ram', level: 'med' }],
  first_person: [{ kind: 'gpu', level: 'low' }],
  first_person_fov: [{ kind: 'gpu', level: 'low' }],
  depth_of_field: [{ kind: 'gpu', level: 'low' }, { kind: 'exp' }],
  vignette: [{ kind: 'gpu', level: 'low' }, { kind: 'exp' }],
  aim_vignette: [{ kind: 'gpu', level: 'low' }, { kind: 'exp' }],
  dark_edges: [{ kind: 'gpu', level: 'low' }, { kind: 'exp' }],
  heat_haze: [{ kind: 'gpu', level: 'low' }, { kind: 'exp' }],
  scaling_mode: [{ kind: 'gpu', level: 'high' }, { kind: 'vram', level: 'med' }],
  taa: [{ kind: 'gpu', level: 'low' }],
  motion_blur: [{ kind: 'gpu', level: 'low' }],
  motion_blur_limit: [{ kind: 'gpu', level: 'low' }],
  motion_blur_scale: [{ kind: 'gpu', level: 'low' }],
  gamma: [{ kind: 'gpu', level: 'low' }],
  sync_interval: [{ kind: 'lat' }],
  upscaler: [{ kind: 'gpu', level: 'high' }, { kind: 'vram', level: 'med' }],
  dlss_preset: [{ kind: 'gpu', level: 'low' }],
  dlss_int8: [{ kind: 'gpu', level: 'med' }, { kind: 'exp' }],
  upscaler_sharpening: [{ kind: 'gpu', level: 'low' }],
  upscaler_sharpener: [{ kind: 'gpu', level: 'low' }],
  ray_reconstruction: [{ kind: 'gpu', level: 'med' }, { kind: 'vram', level: 'low' }],
  reflex: [{ kind: 'lat' }],
  neural_rendering: [{ kind: 'gpu', level: 'high' }, { kind: 'vram', level: 'med' }, { kind: 'exp' }],
  frame_generation: [{ kind: 'vram', level: 'med' }, { kind: 'gpu', level: 'med' }, { kind: 'lat' }],
  low_vram_fg: [{ kind: 'vram', level: 'high' }, { kind: 'gpu', level: 'low' }],
  preload: [{ kind: 'ram', level: 'high' }, { kind: 'cpu', level: 'low' }],
  lazy_pipelines: [{ kind: 'cpu', level: 'high' }, { kind: 'ram', level: 'low' }],
  process_priority: [{ kind: 'cpu', level: 'low' }, { kind: 'lat' }],
  audio_async: [{ kind: 'cpu', level: 'med' }],
  stream_budget: [{ kind: 'vram', level: 'high' }, { kind: 'ram', level: 'high' }],
}

function inferImpacts(key: string, advanced: boolean): ImpactTag[] {
  const explicit = EXPLICIT_IMPACTS[key]
  if (explicit) return explicit
  const k = key.toLowerCase()
  const tags: ImpactTag[] = []
  if (/(tex_|texture|mip|decoration_res|hair_gpu_memory)/.test(k)) {
    tags.push({ kind: 'vram', level: 'high' })
    if (/upgrade|streaming/.test(k)) tags.push({ kind: 'cpu', level: 'med' })
  } else if (/(rt_|bvh|reflection|mirror|ssro|global_illumination|volumetric)/.test(k)) {
    tags.push({ kind: 'gpu', level: 'high' }, { kind: 'vram', level: 'med' })
    if (/bvh/.test(k)) tags.push({ kind: 'cpu', level: 'med' })
  } else if (/(shadow|lighting|water|particle|tessellation|pom|subsurface|deepsurface|fur|alpha_transmission|vrs|msaa)/.test(k)) {
    tags.push({ kind: 'gpu', level: 'med' })
    if (/(shadow|water_reflection)/.test(k)) tags.push({ kind: 'vram', level: 'low' })
  } else if (/(lod|cull|vehicle_hd|damage|tree|imposter|hair_simulation)/.test(k)) {
    tags.push({ kind: 'cpu', level: 'med' }, { kind: 'gpu', level: 'med' })
    if (/(vehicle_hd|lod)/.test(k)) tags.push({ kind: 'vram', level: 'low' })
  } else if (/(async_compute|transfer_queues)/.test(k)) {
    tags.push({ kind: 'gpu', level: 'low' }, { kind: 'cpu', level: 'low' })
  } else {
    tags.push({ kind: 'gpu', level: 'low' })
  }
  if (advanced) {
    tags.push({ kind: 'exp' })
  }
  return tags
}

function renderImpactBadges(key: string, advanced: boolean, lang: 'pt-BR' | 'en'): string {
  const tags = inferImpacts(key, advanced)
  if (!tags.length) return ''
  const lvlTxt = (l?: ImpactLevel) => {
    if (!l) return ''
    if (lang === 'en') return l === 'high' ? 'High' : l === 'med' ? 'Med' : 'Low'
    return l === 'high' ? 'Alto' : l === 'med' ? 'Médio' : 'Baixo'
  }
  return tags
    .map((t) => {
      if (t.kind === 'exp') {
        const lbl = advanced
          ? lang === 'en'
            ? 'Experimental · Untested'
            : 'Experimental · Não testado'
          : 'Experimental'
        const tip = advanced
          ? lang === 'en'
            ? 'Engine setting not individually tested yet; keep Default for console fidelity.'
            : 'Opção interna do motor ainda não testada individualmente; mantenha em Padrão para fidelidade de console.'
          : lang === 'en'
            ? 'Experimental visual/engine toggle.'
            : 'Opção experimental.'
        return `<span class="impact-pill exp" title="${esc(tip)}">${esc(lbl)}</span>`
      }
      if (t.kind === 'lat') {
        return `<span class="impact-pill lat">${lang === 'en' ? 'Latency' : 'Latência'}</span>`
      }
      const name = t.kind.toUpperCase()
      const lv = lvlTxt(t.level)
      const tip =
        lang === 'en'
          ? `Primary hardware impact: ${name}${lv ? ` (${lv})` : ''}`
          : `Impacto principal no hardware: ${name}${lv ? ` (${lv})` : ''}`
      return `<span class="impact-pill ${t.kind} ${t.level ?? ''}" title="${esc(tip)}">${name}${lv ? ` · ${lv}` : ''}</span>`
    })
    .join('')
}

function renderGpuAdapterSelect(s: AppState, lang: Lang): string {
  const hw = s.hardware
  if (!hw || !hw.gpus || hw.gpus.length === 0) return ''
  const selected = s.config?.launch.gpuAdapter || 'auto'
  const compiling = Boolean(s.shaderProgress?.active)
  const autoGpu = hw.gpus.find((g) => !g.isIntegrated) ?? hw.gpus[0]
  const fmtGpuOption = (g: (typeof hw.gpus)[number]) => {
    const gb = g.vramBytes > 0 ? `${(g.vramBytes / 1073741824).toFixed(g.vramBytes < 2147483648 ? 1 : 0)} GB` : ''
    const tags: string[] = []
    if (gb) tags.push(gb)
    tags.push(g.supportsMeshShaders ? 'Modern OK' : (lang === 'en' ? 'Legacy only' : 'Só Legado'))
    if (g.isIntegrated) tags.push('iGPU')
    return `${g.token} · ${g.name}${tags.length ? ` (${tags.join(' · ')})` : ''}`
  }
  const autoLabel =
    lang === 'en'
      ? `Automatic (${autoGpu ? autoGpu.name : 'Best GPU'})`
      : `Automático (${autoGpu ? autoGpu.name : 'Melhor GPU'})`
  return `
    <select class="input" data-action="set-gpu-adapter" ${compiling ? 'disabled' : ''} style="min-width:260px;max-width:440px">
      <option value="auto" ${selected === 'auto' ? 'selected' : ''}>${esc(autoLabel)}</option>
      ${hw.gpus.map((g) => `<option value="${esc(g.token)}" ${selected === g.token ? 'selected' : ''}>${esc(fmtGpuOption(g))}</option>`).join('')}
    </select>
  `
}

function renderModernUnsupportedBanner(s: AppState, lang: Lang): string {
  const inv = s.engines
  if (!inv?.modernUnsupported) return ''
  const body = lang === 'en' ? inv.modernWarningEn : inv.modernWarningPt
  return `
    <div class="banner danger" style="border-left:3px solid #f87171">
      <div style="min-width:0;flex:1">
        <h3>${lang === 'en' ? 'Unsupported GPU for Modern Engine' : 'GPU não suportada para o Motor Modern'}</h3>
        <p>${esc(body ?? '')}</p>
      </div>
      <div style="display:flex;gap:8px;flex-wrap:wrap">
        <button type="button" class="btn primary sm" data-action="set-engine-mode" data-value="legacy">${lang === 'en' ? 'Switch to Legacy (Recommended)' : 'Usar Legado (Recomendado)'}</button>
        <button type="button" class="btn sm" data-action="set-engine-mode" data-value="auto">${lang === 'en' ? 'Back to Auto' : 'Voltar p/ Automático'}</button>
      </div>
    </div>
  `
}

function renderMultiGpuHomeBanner(s: AppState, lang: Lang): string {
  const hw = s.hardware
  if (!hw?.multiGpu || hw.gpus.length < 2) return ''
  const activeGpu = hw.gpus.find((g) => g.index === hw.activeGpuIndex) ?? hw.gpus[0]
  const isIgpuActive = Boolean(activeGpu?.isIntegrated)
  return `
    <div class="banner ${isIgpuActive ? 'warn' : 'info'}" style="border-left:3px solid ${isIgpuActive ? '#fbbf24' : '#38bdf8'}">
      <div style="min-width:0;flex:1">
        <h3>${
          lang === 'en'
            ? `Multiple GPUs detected (${hw.gpus.length}) — verify your active GPU`
            : `Múltiplas GPUs detectadas (${hw.gpus.length}) — verifique a GPU selecionada`
        }</h3>
        <p>${
          isIgpuActive
            ? lang === 'en'
              ? `An integrated GPU (${esc(hw.gpu ?? '')}) is currently selected. Switch to your dedicated GPU below for full performance and proper engine auto-detection.`
              : `Uma GPU integrada (${esc(hw.gpu ?? '')}) está selecionada no momento. Troque abaixo para sua GPU dedicada para desempenho total e detecção correta do motor.`
            : lang === 'en'
              ? `The Launcher bases Modern/Legacy auto-detection, shader packs, and game launch (LARP_ADAPTER) on the GPU selected here.`
              : `O Launcher baseia a detecção Modern/Legado, compilação de shaders e execução do jogo (LARP_ADAPTER) na GPU escolhida aqui.`
        }</p>
      </div>
      <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
        ${renderGpuAdapterSelect(s, lang)}
      </div>
    </div>
  `
}

function renderImpactLegend(lang: 'pt-BR' | 'en', showUntested = false): string {
  return `
    <div class="impact-legend">
      <span class="impact-legend-title">${lang === 'en' ? 'Hardware impact tags:' : 'Impacto no hardware:'}</span>
      <span class="impact-pill gpu high">GPU</span>
      <span class="impact-pill cpu high">CPU</span>
      <span class="impact-pill vram high">VRAM</span>
      <span class="impact-pill ram high">RAM</span>
      <span class="impact-pill lat">${lang === 'en' ? 'Latency' : 'Latência'}</span>
      ${showUntested ? `<span class="impact-pill exp">${lang === 'en' ? 'Experimental · Untested' : 'Experimental · Não testado'}</span>` : ''}
    </div>
  `
}

interface VramEstimate {
  baseTargetsGb: number
  texturesGb: number
  rtFxGb: number
  fgGb: number
  nrGb: number
  rrGb: number
  hdrGb: number
  totalGb: number
  gpuTotalGb: number | null
  usableBudgetGb: number | null
  status: 'ok' | 'warn' | 'bad'
  l0SpillExpected: boolean
  outResLabel: string
}

function estimateVramUsage(s: AppState): VramEstimate {
  const cfg = s.config!
  const hw = s.hardware
  const seriesS = cfg.launch.console === 'series-s'
  const gpuTotalGb = hw?.vramBytes ? hw.vramBytes / 1073741824 : null
  // Match real Windows DXGI VRAM Target observed in F9 HUD (~3.0 GB on 4 GB, ~4.9 GB on 6 GB,
  // ~7.0 GB on 8 GB, ~14.8 GB on 16 GB).
  const dxgiBudgetGb =
    gpuTotalGb != null
      ? gpuTotalGb * (gpuTotalGb <= 4.5 ? 0.76 : gpuTotalGb <= 6.5 ? 0.82 : gpuTotalGb <= 8.5 ? 0.87 : 0.925)
      : null
  const usableBudgetGb =
    cfg.launch.cardBudget != null
      ? Math.min(cfg.launch.cardBudget / 1024, dxgiBudgetGb ?? cfg.launch.cardBudget / 1024)
      : dxgiBudgetGb
  const ultraTight = usableBudgetGb != null && usableBudgetGb < 5.0

  // Resolve output resolution (pixels in millions)
  let outW = hw?.desktopWidth ?? 1920
  let outH = hw?.desktopHeight ?? 1080
  if (cfg.launch.resolution && cfg.launch.resolution !== 'default') {
    const m = /^(\d+)x(\d+)$/i.exec(cfg.launch.resolution.trim())
    if (m) {
      outW = Number(m[1])
      outH = Number(m[2])
    }
  }
  const outPixelsM = (outW * outH) / 1_000_000
  const upscalerRaw = (s.settings['upscaler'] ?? 'default').toLowerCase()
  const effectiveUp =
    upscalerRaw === 'default'
      ? hw?.supportsDlss
        ? 'dlss'
        : (hw?.gpu ?? '').toLowerCase().includes('intel') &&
            !(hw?.gpu ?? '').toLowerCase().includes('nvidia') &&
            !(hw?.gpu ?? '').toLowerCase().includes('radeon')
          ? 'xess'
          : 'fsr'
      : upscalerRaw
  const upMode = (s.settings['upscaler_mode'] ?? 'default').toLowerCase()
  // Engine default in settings.rs is Performance (50%) when upscaler is active and mode is `default`.
  let scale = 0.5
  if (effectiveUp === 'off') {
    scale = 1.0
  } else {
    if (upMode === 'native') scale = 1.0
    else if (upMode === 'ultra quality' || upMode === 'ultra-quality') scale = 0.77
    else if (upMode === 'quality') scale = 2 / 3
    else if (upMode === 'balanced') scale = 0.58
    else if (upMode === 'performance' || upMode === 'default') scale = 0.5
    else if (upMode === 'ultra performance' || upMode === 'ultra-performance') scale = 1 / 3
  }
  const renderPixelsM = outPixelsM * scale * scale

  const settingVal = (k: string) => (s.settings[k] ?? 'default').toLowerCase()
  const isModernEngine =
    s.engines?.effective === 'modern' ||
    (cfg.launch.engineMode === 'modern' && hw?.supportsMeshShaders !== false)

  // 1. Base engine, geometry, Title Memory Copies, Driver/Unpooled, Heaps Free Space & render targets
  // Calibrated to v1.3.6–v1.3.8 & Modern v2.0 Wave 5 measured peaks (4 GB, RX 5700 8 GB, RTX 5070 Ti 16 GB).
  let baseGb = seriesS ? 2.05 : 2.5
  if (isModernEngine && !ultraTight) {
    // Modern D3D12 Native eliminates DXIL runtime translation & redundant copy slabs (~0.25-0.30 GB leaner)
    baseGb -= seriesS ? 0.22 : 0.28
  }
  if (ultraTight) {
    // 4 GB ultra-tight mode spills Title Memory Copies & overflow geometry/Space heaps to PC RAM (L0)
    baseGb -= 0.95
  }
  let targetsGb = 0.42 + outPixelsM * 0.17 + renderPixelsM * 0.3
  const taaOff = settingVal('taa') === '0' || settingVal('taa') === 'off'
  if (taaOff && effectiveUp === 'off') {
    targetsGb = Math.max(0.2, targetsGb - (0.08 + renderPixelsM * 0.05))
  }
  const hdrOn = settingVal('hdr') === 'on'
  const hdrGb = hdrOn ? 0.1 + outPixelsM * 0.025 : 0
  if (settingVal('map_msaa') === 'on') targetsGb += 0.05
  // Water & shadow-atlas render targets
  const waterQ = settingVal('water_quality')
  if (waterQ === 'low') targetsGb -= 0.05
  else if (waterQ === 'high' && seriesS) targetsGb += 0.05
  else if (waterQ === 'ultra') targetsGb += 0.1
  if (settingVal('water_reflection_ssr') === 'off') targetsGb -= 0.04
  const waterRx = parseInt(s.settings['water_reflection_res_x'] ?? '', 10)
  if (Number.isFinite(waterRx) && waterRx > 0 && waterRx <= 256) targetsGb -= 0.03
  if (settingVal('tessellation') === 'off') targetsGb -= 0.04
  else if (settingVal('tessellation') === 'high' && seriesS) targetsGb += 0.04
  if (settingVal('tree_tessellation_enabled') === 'on') targetsGb += 0.04
  if (settingVal('deepsurface_quality') === 'low') targetsGb -= 0.03
  if (settingVal('fur_display_quality') === 'low') targetsGb -= 0.03
  else if (settingVal('fur_display_quality') === 'high') targetsGb += 0.05
  if (settingVal('hair_simulation_quality') === 'low') targetsGb -= 0.03
  if (settingVal('particle_quality') === 'low') targetsGb -= 0.03
  else if (settingVal('particle_quality') === 'high') targetsGb += 0.04
  if (settingVal('decal_quality') === 'low') targetsGb -= 0.03
  if (settingVal('volumetrics_raymarch_resolution_unclamped') === 'on') targetsGb += 0.08
  if (settingVal('volumetrics_lighting_quality') === 'low') targetsGb -= 0.04
  if (settingVal('lighting_quality') === 'high') targetsGb += 0.04

  const preload = (cfg.launch.preloadNoDepth || hw?.recommendedPreload || 'auto').toLowerCase()
  const psoGb =
    preload === 'off' || preload === 'drawn' || ultraTight
      ? 0.2
      : preload === 'all' || preload === 'force'
        ? 0.45
        : preload === 'essential'
          ? 0.26
          : 0.32
  // ReBAR Direct Slab keeps mapped upload/copy slabs resident in dedicated VRAM (never reduces VRAM).
  const rb = rebarDirectActive(s)
  const rebarDelta = !isModernEngine && rb.active ? (gpuTotalGb != null && gpuTotalGb < 11.5 ? 0.25 : 0.15) : 0
  const meshEmuActive = !isModernEngine && Boolean(cfg.launch.forceMeshEmulation || hw?.supportsMeshShaders === false)
  const meshEmuGb = meshEmuActive ? (ultraTight ? 0.18 : 0.3) : 0
  const baseTargetsGb = Math.max(0.85, baseGb + Math.max(0.2, targetsGb) + hdrGb + psoGb + rebarDelta + meshEmuGb)

  // 2. Streamed textures, warm Texture Objects (sustained driving), individual Ultra/High texture keys & world density
  const defaultStreamMb = seriesS ? 3977 : 6236
  const streamFactor =
    cfg.launch.streamBudget != null
      ? Math.min(1.35, Math.max(0.45, cfg.launch.streamBudget / defaultStreamMb))
      : 1.0
  const texDet = settingVal('texture_detail')
  const texFactor =
    texDet.includes('2') || (ultraTight && texDet === 'default')
      ? 0.42
      : texDet.includes('1')
        ? 0.66
        : 1.0
  let texExtraGb = 0
  const addTexDelta = (k: string, lo: number, hi: number, ul: number) => {
    const v = settingVal(k)
    if (v === 'low') texExtraGb += lo
    else if (v === 'high') texExtraGb += hi
    else if (v === 'ultra') texExtraGb += ul
  }
  addTexDelta('texture_quality', -0.25, 0.1, 0.25)
  addTexDelta('texture_streaming_quality', -0.15, 0.15, 0.3)
  addTexDelta('vehicle_max_texture_quality', -0.08, 0.1, 0.2)
  addTexDelta('ped_max_texture_quality', -0.06, 0.05, 0.1)
  addTexDelta('ped_prop_max_texture_quality', -0.05, 0.05, 0.1)
  addTexDelta('weapon_max_texture_quality', -0.04, 0.04, 0.08)
  addTexDelta('volumetrics_quality', -0.08, 0.08, 0.16)
  if (settingVal('hair_gpu_memory_budget') === 'low') texExtraGb -= 0.06
  else if (settingVal('hair_gpu_memory_budget') === 'high') texExtraGb += 0.08
  const vehHd = parseInt(s.settings['vehicle_hd_count'] ?? '', 10)
  if (Number.isFinite(vehHd)) {
    const baseHd = seriesS ? 0 : 2
    texExtraGb += (vehHd - baseHd) * 0.05
  }

  const parsePct = (k: string) => {
    const raw = s.settings[k]
    if (!raw || raw === 'default') return 100
    const n = parseFloat(raw)
    return Number.isFinite(n) ? n : 100
  }
  const worldScale = (parsePct('draw_scale') + parsePct('traffic_density') + parsePct('crowd_density')) / 300
  let worldDelta = (worldScale - 1.0) * 0.55
  const objDist = parseFloat(s.settings['object_detail_distance'] ?? '')
  if (Number.isFinite(objDist) && objDist > 0) worldDelta += (objDist - 1.0) * 0.2
  const treeQ = settingVal('tree_quality')
  if (treeQ === 'low') worldDelta -= 0.06
  else if (treeQ === 'high' || treeQ === 'ultra') worldDelta += 0.08
  // On 12 GB+ GPUs DXGI grants headroom so Texture Objects stays warmer across city zones (~+12%)
  const residencyFactor = gpuTotalGb != null && gpuTotalGb >= 11.5 && texFactor >= 1.0 ? 1.12 : 1.0
  let texturesGb = ((seriesS ? 2.65 : 3.25) + texExtraGb) * streamFactor * texFactor * residencyFactor + worldDelta
  if (ultraTight) {
    // Overflow streamed textures spill to PC RAM (L0) once VRAM reaches ceiling
    texturesGb = Math.min(texturesGb, texFactor <= 0.45 ? 0.65 : 0.9)
  }
  texturesGb = Math.max(0.42, texturesGb)

  // 3. Ray Tracing, per-setting lighting/reflection/shadow Ultra/High overrides, Upscaler,
  // Ray Reconstruction / RR Ultra, DLSS 5 Neural Rendering & Frame Generation (DLSS-G vs FSR/XeSS).
  const rtPreset = detectRtPreset(s)
  const rtOn = cfg.launch.rt !== 'off' && (hw ? hw.supportsRt : true)
  let rtGb = !rtOn || rtPreset === 'off' ? 0 : rtPreset === 'light' ? 0.5 : seriesS ? 0.65 : 0.9
  const addRtHiUl = (k: string, hi: number, ul: number) => {
    const v = settingVal(k)
    if (v === 'high') rtGb += hi
    else if (v === 'ultra') rtGb += ul
  }
  if (rtOn && rtPreset !== 'off') {
    addRtHiUl('bvh_quality', 0.1, 0.2)
    addRtHiUl('rt_directional_shadows', 0.07, 0.14)
    addRtHiUl('rt_local_shadows', 0.07, 0.14)
    if (settingVal('rt_lod_light_shadows') === 'on') rtGb += 0.08
    if (settingVal('rt_dynamic_shadows') === 'off') rtGb = Math.max(0.25, rtGb - 0.08)
  }
  addRtHiUl('reflection_quality', 0.08, 0.18)
  addRtHiUl('global_illumination_quality', 0.1, 0.2)
  if (settingVal('mirror_quality') === 'low') rtGb = Math.max(0, rtGb - 0.04)
  else if (settingVal('mirror_quality') === 'ultra') rtGb += 0.14
  for (const sk of ['directional_shadow_quality', 'local_shadow_quality']) {
    const sv = settingVal(sk)
    if (sv === 'low') rtGb = Math.max(0, rtGb - 0.04)
    else if (sv === 'ultra') rtGb += 0.12
    else if (sv === 'high' && seriesS) rtGb += 0.06
  }
  if (settingVal('shadow_long_shadows') === 'on') rtGb += 0.05
  if (settingVal('shadow_grass_shadows') === 'high' || settingVal('shadow_grass_shadows') === 'ultra') rtGb += 0.05
  if (settingVal('shadow_alpha_shadow_quality') === 'high' || settingVal('shadow_alpha_shadow_quality') === 'ultra') rtGb += 0.04
  if (settingVal('shadow_soft_shadows') === 'ultra') rtGb += 0.04

  const upGb =
    effectiveUp === 'off'
      ? 0.05
      : effectiveUp === 'dlss'
        ? 0.24 + outPixelsM * 0.015
        : 0.2 + outPixelsM * 0.01
  const rrVal = settingVal('ray_reconstruction')
  const rrUltra =
    rrVal === 'ultra' ||
    rrVal === 'raw' ||
    settingVal('rr_raw') === 'on' ||
    cfg.launch.remonoOptOverrides?.['LARP_REMONO_RR_ULTRA'] === true
  const rrOn = (rrVal === 'on' || rrVal === 'ultra' || rrVal === 'raw') && effectiveUp === 'dlss' && rtOn
  const rrGb = !rrOn
    ? 0
    : rrUltra
      ? 0.56 + outPixelsM * 0.045
      : 0.42 + outPixelsM * 0.03
  const nrVal = settingVal('neural_rendering')
  const nrOn = nrVal === 'on' || nrVal === 'force'
  const nrScaleNum = parseFloat(s.settings['neural_rendering_scale'] ?? '100') / 100 || 1
  const nrGb = nrOn ? 0.95 + 0.65 * nrScaleNum + outPixelsM * 0.06 * nrScaleNum : 0
  const fg = settingVal('frame_generation')
  const fgMult =
    effectiveUp === 'off'
      ? 0
      : fg === '6x'
        ? 6
        : fg === '5x'
          ? 5
          : fg === '4x'
            ? 4
            : fg === '3x'
              ? 3
              : fg === '2x' || fg === 'on'
                ? 2
                : 0
  const fgGen = settingVal('frame_generator')
  const fgDlss = fgGen === 'dlss' || (fgGen === 'default' && Boolean(hw?.supportsDlss))
  const fgXess = fgGen === 'xess'
  const lowVramFgActive = (ultraTight || Boolean(cfg.launch.lowVramFg)) && fgMult > 0
  // Calibrated against live measurements:
  // - DLSS-G Streamline: ~0.80 GB @ 1440p 2x, ~1.25 GB @ 4K 2x, +0.16 GB per extra MFG frame (3x..6x)
  // - AMD FSR 3.1 FG 2x (physical RX 5700 v1.3.8): ~0.12-0.18 GB @ 1080p, ~0.23 GB @ 1440p, ~0.39 GB @ 4K
  // - Intel XeSS FG 2x-4x: ~0.16-0.20 GB @ 1080p + 0.09 GB/extra frame
  const fgGb =
    fgMult > 0
      ? (fgDlss
          ? 0.45 + outPixelsM * 0.095 + (fgMult - 2) * 0.16
          : fgXess
            ? 0.12 + outPixelsM * 0.03 + (fgMult - 2) * 0.09
            : 0.1 + outPixelsM * 0.035) * (lowVramFgActive ? 0.8 : 1.0)
      : 0
  const rtFxGb = rtGb + upGb + rrGb + nrGb + fgGb
  const totalGb = Math.max(0.85, baseTargetsGb - (ultraTight && fgMult > 0 ? 0.1 : 0)) + texturesGb + rtFxGb
  let status: 'ok' | 'warn' | 'bad' = 'ok'
  if (usableBudgetGb != null) {
    if (totalGb > usableBudgetGb * 1.04) status = 'bad'
    else if (totalGb > usableBudgetGb * 0.88) status = 'warn'
  }
  return {
    baseTargetsGb,
    texturesGb,
    rtFxGb,
    fgGb,
    nrGb,
    rrGb,
    hdrGb,
    totalGb,
    gpuTotalGb,
    usableBudgetGb,
    status,
    l0SpillExpected: ultraTight || status !== 'ok',
    outResLabel: `${outW}×${outH}`,
  }
}

function renderVramEstimator(s: AppState, lang: Lang): string {
  const est = estimateVramUsage(s)
  const scaleMax = est.gpuTotalGb ? Math.max(est.gpuTotalGb, est.totalGb * 1.05) : Math.max(12, est.totalGb * 1.15)
  const pct = (v: number) => `${Math.min(100, Math.max(0, (v / scaleMax) * 100)).toFixed(1)}%`
  const budgetPos = est.usableBudgetGb ? pct(est.usableBudgetGb) : null
  const badgeText =
    est.status === 'ok'
      ? lang === 'en'
        ? 'Safe VRAM'
        : 'VRAM Segura'
      : est.status === 'warn'
        ? lang === 'en'
          ? 'Near Limit (L0 RAM Spill)'
          : 'Próximo do Limite (Spill RAM L0)'
        : lang === 'en'
          ? 'Exceeds VRAM Budget'
          : 'Acima da VRAM (Risco de queda de FPS)'
  const tipText =
    est.status === 'bad'
      ? lang === 'en'
        ? 'Lower Output Resolution, switch to Series S, reduce Texture Detail, or turn off Frame Gen / Ray Tracing to stay under your GPU DXGI budget.'
        : 'Reduza a Resolução de Saída, mude para Series S, baixe o Detalhe das Texturas ou desligue Frame Gen / RT para caber no orçamento DXGI da placa.'
      : est.status === 'warn'
        ? lang === 'en'
          ? 'Close to usable Windows DXGI budget; reMono automatically spills overflow textures/copies to PC RAM (L0) to prevent crashes.'
          : 'Perto do limite útil do Windows (DXGI); o reMono move automaticamente o excesso para a RAM do PC (L0) para evitar travamentos.'
        : lang === 'en'
          ? 'Estimated peak VRAM fits comfortably inside your GPU budget for smooth frame pacing.'
          : 'O pico estimado cabe com folga na memória da sua placa de vídeo para manter o 1% Low estável.'

  return `
    <div class="vram-est-card ${est.status}">
      <div class="vram-est-head">
        <div class="vram-est-title">
          <strong>${lang === 'en' ? 'Estimated VRAM Usage' : 'Uso Estimado de VRAM'}</strong>
          <span class="vram-est-nums">${est.totalGb.toFixed(1)} GB${
            est.gpuTotalGb != null
              ? ` / ${est.gpuTotalGb.toFixed(1)} GB <span class="vram-est-dxgi">(VRAM Target ~${est.usableBudgetGb!.toFixed(1)} GB)</span>`
              : ''
          }</span>
        </div>
        <span class="pill ${est.status === 'ok' ? 'ok' : est.status === 'warn' ? 'warn' : 'bad'}">${badgeText}</span>
      </div>
      <div class="vram-est-bar" title="${esc(tipText)}">
        <div class="vram-seg base" data-pct-width="${pct(est.baseTargetsGb)}"></div>
        <div class="vram-seg tex" data-pct-width="${pct(est.texturesGb)}"></div>
        <div class="vram-seg fx" data-pct-width="${pct(est.rtFxGb)}"></div>
        ${
          budgetPos
            ? `<div class="vram-limit-mark" data-pct-left="${budgetPos}" title="${lang === 'en' ? 'Usable DXGI VRAM ceiling' : 'Limite útil DXGI do Windows'}"></div>`
            : ''
        }
      </div>
      <div class="vram-est-foot">
        <div class="vram-est-legend">
          <span><i class="vram-dot base"></i>${lang === 'en' ? 'Engine & Targets' : 'Motor & Alvos'} ${est.baseTargetsGb.toFixed(1)} GB${est.hdrGb > 0 ? ` (HDR +${est.hdrGb.toFixed(2)})` : ''}</span>
          <span><i class="vram-dot tex"></i>${lang === 'en' ? 'Textures' : 'Texturas'} ${est.texturesGb.toFixed(1)} GB</span>
          <span><i class="vram-dot fx"></i>RT / Upscaling / FG ${est.rtFxGb.toFixed(1)} GB${
            [
              est.fgGb > 0 ? `FG +${est.fgGb.toFixed(2)}` : '',
              est.rrGb > 0 ? `RR +${est.rrGb.toFixed(2)}` : '',
              est.nrGb > 0 ? `DLSS 5 +${est.nrGb.toFixed(2)}` : '',
            ]
              .filter(Boolean)
              .length > 0
              ? ` (${[
                  est.fgGb > 0 ? `FG +${est.fgGb.toFixed(2)}` : '',
                  est.rrGb > 0 ? `RR +${est.rrGb.toFixed(2)}` : '',
                  est.nrGb > 0 ? `DLSS 5 +${est.nrGb.toFixed(2)}` : '',
                ]
                  .filter(Boolean)
                  .join(' · ')})`
              : ''
          }</span>
        </div>
        <span class="vram-est-hint">${esc(tipText)}</span>
      </div>
    </div>
  `
}

const KNOWN_TITLE_DEFAULTS: Record<string, { x?: string; s?: string }> = {
  taa: { x: '1', s: '1' },
  motion_blur: { x: 'on', s: 'on' },
  motion_blur_limit: { x: '16', s: '16' },
  motion_blur_scale: { x: '1', s: '1' },
  gamma: { x: '15', s: '15' },
  sync_interval: { x: '1', s: '1' },
  scaling_mode: { x: 'Auto', s: 'Auto' },
  desired_fps: { x: '30', s: '30' },
  // 100% verified from live `first settings apply` logs on Xbox Series X and Xbox Series S:
  reflection_quality: { x: 'low', s: 'low' },
  mirror_quality: { x: 'high', s: 'high' },
  directional_shadow_quality: { x: 'high', s: 'medium' },
  local_shadow_quality: { x: 'high', s: 'low' },
  global_illumination_quality: { x: 'medium', s: 'medium' },
  rt_directional_shadows: { x: 'low', s: 'low' },
  rt_local_shadows: { x: 'low', s: 'low' },
  rt_lod_light_shadows: { x: 'off', s: 'off' },
  rt_dynamic_shadows: { x: 'on', s: 'on' },
  bvh_quality: { x: 'high', s: 'low' },
  lighting_quality: { x: 'medium', s: 'medium' },
  particle_quality: { x: 'medium', s: 'medium' },
  subsurface_scatter_quality: { x: 'medium', s: 'medium' },
  tessellation: { x: 'high', s: 'low' },
  texture_quality: { x: 'high', s: 'medium' },
  texture_streaming_quality: { x: 'medium', s: 'low' },
  timecycle_quality: { x: 'medium', s: 'low' },
  async_compute_enabled: { x: 'on', s: 'on' },
  damage_models_enabled: { x: 'on', s: 'on' },
  alpha_transmission: { x: 'high', s: 'high' },
  decal_quality: { x: 'high', s: 'high' },
  deepsurface_quality: { x: 'high', s: 'high' },
  fur_display_quality: { x: 'medium', s: 'medium' },
  hair_gpu_memory_budget: { x: 'high', s: 'low' },
  hair_simulation_quality: { x: 'high', s: 'low' },
  imposter_quality: { x: 'low', s: 'low' },
  pom_quality: { x: 'medium', s: 'medium' },
  shadow_alpha_shadow_quality: { x: 'medium', s: 'low' },
  shadow_alpha_tinted_shadows: { x: 'on', s: 'off' },
  shadow_grass_shadows: { x: 'medium', s: 'low' },
  shadow_long_shadows: { x: 'off', s: 'off' },
  shadow_particle_shadows: { x: 'on', s: 'on' },
  shadow_soft_shadows: { x: 'high', s: 'high' },
  volumetrics_lighting_quality: { x: 'medium', s: 'low' },
  volumetrics_raymarch_resolution_unclamped: { x: 'off', s: 'off' },
  map_msaa: { x: 'off', s: 'off' },
  vrs_enabled: { x: 'off', s: 'off' },
  tree_quality: { x: 'medium', s: 'low' },
  tree_tessellation_enabled: { x: 'off', s: 'off' },
  vehicle_hd_count: { x: '2', s: '0' },
  water_lighting_quality: { x: 'high', s: 'high' },
  water_reflection_ssr: { x: 'on', s: 'on' },
  water_simulation_quality: { x: 'high', s: 'medium' },
  water_surface_wave_sim_quality: { x: 'high', s: 'medium' },
  water_tessellation_quality: { x: 'low', s: 'low' },
}

function formatSettingChoiceLabel(val: string, lang: 'pt-BR' | 'en'): string {
  const k = val.trim().toLowerCase()
  if (lang === 'en') {
    switch (k) {
      case 'low': return 'Low'
      case 'medium': return 'Medium'
      case 'high': return 'High'
      case 'ultra': return 'Ultra'
      case 'on': return 'On'
      case 'off': return 'Off'
      case 'full': return 'Full'
      case 'rcas': return 'RCAS'
      case 'cas': return 'CAS'
      case 'boost': return 'Boost'
      case 'game': return 'Game'
      case 'borderless': return 'Borderless'
      case 'performance': return 'Performance'
      default: return val
    }
  }
  switch (k) {
    case 'low': return 'Baixo'
    case 'medium': return 'Médio'
    case 'high': return 'Alto'
    case 'ultra': return 'Ultra'
    case 'on': return 'Ligado'
    case 'off': return 'Desligado'
    case 'full': return 'Máximo (Full)'
    case '1 level down': return '1 nível abaixo'
    case '2 levels down': return '2 níveis abaixo'
    case 'rcas': return 'RCAS'
    case 'cas': return 'CAS'
    case 'boost': return 'Boost'
    case 'game': return 'Jogo'
    case 'borderless': return 'Tela Cheia'
    case 'performance': return 'Performance'
    default: return val
  }
}

function defaultOptionLabel(
  d: { key: string; defaultDetail: string | null },
  seriesS: boolean,
  lang: 'pt-BR' | 'en',
): string {
  const base = lang === 'en' ? 'Default' : 'Padrão'
  if (d.defaultDetail) {
    return `${base} (${formatSettingChoiceLabel(d.defaultDetail, lang)})`
  }
  const known = KNOWN_TITLE_DEFAULTS[d.key]
  const raw = known ? (seriesS ? known.s : known.x) : undefined
  if (raw) {
    return `${base} (${formatSettingChoiceLabel(raw, lang)})`
  }
  return `${base} (${seriesS ? 'Series S' : 'Series X'})`
}

function renderWorldDensityRow(s: AppState, lang: 'pt-BR' | 'en'): string {
  const keys: [string, string, string][] = [
    ['draw_scale', 'Draw', 'Distância'],
    ['traffic_density', 'Traffic', 'Trânsito'],
    ['crowd_density', 'Crowd', 'Multidão'],
  ]
  const defs = keys
    .map(([k, en, pt]) => {
      const def = s.definitions.find((d) => d.key === k)
      return def ? { def, label: lang === 'en' ? en : pt, cur: s.settings[k] ?? 'default' } : null
    })
    .filter((x): x is NonNullable<typeof x> => Boolean(x))
  if (defs.length === 0) return ''
  const summary = defs.map((x) => (x.cur === 'default' ? '100%' : x.cur)).join(' / ')
  const isDefaultAll = defs.every((x) => x.cur === 'default' || x.cur === '100%')
  const seriesS = s.config?.launch.console === 'series-s'
  return `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'Draw Distance & Population' : 'Distância de Renderização & População'}
            <span class="pill ${isDefaultAll ? 'ok' : 'info'}">${esc(summary)}</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Draw distance, vehicle traffic, and pedestrian crowd scales (100% / 100% / 100% = console fidelity; live-synced with F10).'
              : 'Escala de distância de renderização, trânsito e multidão (100% / 100% / 100% = padrão do console; sincroniza ao vivo com F10).'
          }</div>
        </div>
        <div class="setting-ctrl world-density-ctrls">
          ${defs
            .map(
              (x) => `
            <label class="inline-select-lbl">
              <span>${esc(x.label)}</span>
              <select data-action="setting-any" data-key="${esc(x.def.key)}">
                <option value="default" ${x.cur === 'default' ? 'selected' : ''}>${esc(defaultOptionLabel(x.def, seriesS, lang))}</option>
                ${x.def.choices.map((c) => `<option value="${esc(c)}" ${x.cur === c ? 'selected' : ''}>${esc(formatSettingChoiceLabel(c, lang))}</option>`).join('')}
              </select>
            </label>
          `,
            )
            .join('')}
        </div>
      </div>
  `
}

function renderFidelityQuickRow(s: AppState, lang: 'pt-BR' | 'en'): string {
  const rtSupported = s.hardware ? s.hardware.supportsRt : true
  const keys: [string, string, string][] = [
    ['reflection_quality', 'Reflections', 'Reflexos'],
    ['mirror_quality', 'Mirrors', 'Espelhos'],
    ['directional_shadow_quality', 'Sun Shadows', 'Sombras Sol'],
    ['local_shadow_quality', 'Local Shadows', 'Sombras Locais'],
    ['global_illumination_quality', 'Global Illum.', 'Iluminação GI'],
  ]
  if (rtSupported) {
    keys.push(['rt_directional_shadows', 'RT Sun Shadows', 'Sombras RT'])
  }
  const defs = keys
    .map(([k, en, pt]) => {
      const def = s.definitions.find((d) => d.key === k)
      return def ? { def, label: lang === 'en' ? en : pt, cur: s.settings[k] ?? 'default' } : null
    })
    .filter((x): x is NonNullable<typeof x> => Boolean(x))
  if (defs.length === 0) return ''
  const seriesS = s.config?.launch.console === 'series-s'
  const isPs5Pro = effectiveConsoleProfile(s) === 'ps5-pro'
  const anyCustom = defs.some((x) => x.cur !== 'default')
  const badgeCls = isPs5Pro ? 'ok' : anyCustom ? 'info' : ''
  const badgeTxt = isPs5Pro
    ? 'PS5 Pro (High)'
    : anyCustom
      ? lang === 'en'
        ? 'Custom'
        : 'Personalizado'
      : lang === 'en'
        ? 'Console Default'
        : 'Padrão Console'
  return `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'Reflections, Shadows & Lighting Quality' : 'Qualidade de Reflexos, Sombras & Iluminação'}
            <span class="pill ${badgeCls}">${esc(badgeTxt)}</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Direct control over reflections, mirrors, sun/local shadows, and global illumination (saved to <code>settings.ini</code>; reflection/mirror/shadow changes apply on next game launch).'
              : 'Controle direto de reflexos, espelhos, sombras do sol/locais e iluminação global (salvo em <code>settings.ini</code>; mudanças em reflexos, espelhos e sombras aplicam ao abrir o jogo).'
          }</div>
        </div>
        <div class="setting-ctrl fidelity-ctrls">
          ${defs
            .map(
              (x) => `
            <label class="inline-select-lbl">
              <span>${esc(x.label)}</span>
              <select data-action="setting-any" data-key="${esc(x.def.key)}">
                <option value="default" ${x.cur === 'default' ? 'selected' : ''}>${esc(defaultOptionLabel(x.def, seriesS, lang))}</option>
                ${x.def.choices.map((c) => `<option value="${esc(c)}" ${x.cur === c ? 'selected' : ''}>${esc(formatSettingChoiceLabel(c, lang))}</option>`).join('')}
              </select>
            </label>
          `,
            )
            .join('')}
          ${
            anyCustom
              ? `<button type="button" class="btn sm" data-action="reset-fidelity-quick" title="${
                  lang === 'en' ? 'Restore reflection, shadow, and GI keys to Console Default' : 'Restaurar reflexos, sombras e GI para o Padrão Console'
                }">${lang === 'en' ? 'Console Default' : 'Padrão Console'}</button>`
              : ''
          }
        </div>
      </div>
  `
}

function renderPostFxQuickRow(s: AppState, lang: 'pt-BR' | 'en'): string {
  const keys: [string, string, string][] = [
    ['depth_of_field', 'Depth of Field', 'Profundidade de Campo (DoF)'],
    ['heat_haze', 'Heat Haze', 'Distorção de Calor (Heat Haze)'],
  ]
  if (!s.hardware || s.hardware.supportsDlss) {
    keys.push(['dlss_preset', 'DLSS Preset', 'Preset DLSS'])
  }
  const defs = keys
    .map(([k, en, pt]) => {
      const def = s.definitions.find((d) => d.key === k)
      return def ? { def, label: lang === 'en' ? en : pt, cur: s.settings[k] ?? 'default' } : null
    })
    .filter((x): x is NonNullable<typeof x> => Boolean(x))
  if (defs.length === 0) return ''
  const seriesS = s.config?.launch.console === 'series-s'
  const anyCustom = defs.some((x) => x.cur !== 'default')
  return `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'Post-Processing & Upscaler Model' : 'Pós-Processamento & Modelo DLSS'}
            <span class="pill ${anyCustom ? 'info' : 'ok'}">${
              anyCustom
                ? lang === 'en'
                  ? 'Custom'
                  : 'Personalizado'
                : lang === 'en'
                  ? 'Default'
                  : 'Padrão'
            }</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Toggle camera Depth of Field, Heat Haze distortion, and live DLSS Transformer model preset (Auto uses Preset K for Quality/Balanced/DLAA, M for Performance, L for Ultra Perf — live-synced with F10).'
              : 'Ative/desative Profundidade de Campo (DoF), Heat Haze e escolha o preset do modelo DLSS ao vivo (Auto usa Preset K em Qualidade/Equilibrado/DLAA, M em Desempenho e L em Ultra Desempenho — sincroniza ao vivo com F10).'
          }</div>
        </div>
        <div class="setting-ctrl fidelity-ctrls">
          ${defs
            .map(
              (x) => `
            <label class="inline-select-lbl">
              <span>${esc(x.label)}</span>
              <select data-action="setting-any" data-key="${esc(x.def.key)}">
                <option value="default" ${x.cur === 'default' ? 'selected' : ''}>${esc(defaultOptionLabel(x.def, seriesS, lang))}</option>
                ${x.def.choices.map((c) => `<option value="${esc(c)}" ${x.cur === c ? 'selected' : ''}>${esc(formatSettingChoiceLabel(c, lang))}</option>`).join('')}
              </select>
            </label>
          `,
            )
            .join('')}
        </div>
      </div>
  `
}

function renderTextureAndReflexRows(s: AppState, lang: 'pt-BR' | 'en'): string {
  const hw = s.hardware
  const gpuLow = (hw?.gpu ?? '').toLowerCase()
  const isNvidia = !hw || gpuLow.includes('nvidia') || gpuLow.includes('geforce') || gpuLow.includes('rtx') || gpuLow.includes('gtx')
  const texCur = s.settings['texture_detail'] ?? 'default'
  const reflexCur = s.settings['reflex'] ?? 'default'
  const fg = (s.settings['frame_generation'] ?? 'default').toLowerCase()
  const fgActive = fg === '2x' || fg === '3x' || fg === '4x'

  const texHtml = `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'Texture Detail (VRAM Saver)' : 'Detalhe das Texturas (VRAM)'}
            <span class="pill ${texCur === 'default' || texCur === 'full' ? 'ok' : 'info'}">${
              texCur === 'default'
                ? lang === 'en' ? 'Auto (Full)' : 'Auto (Full)'
                : texCur === 'full'
                  ? 'Full'
                  : texCur === '1 level down'
                    ? lang === 'en' ? '-1 Level' : '-1 Nível'
                    : lang === 'en' ? '-2 Levels' : '-2 Níveis'
            }</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Keep <strong>Full / Auto</strong> on 12 GB+ GPUs. Lower <strong>-1 or -2 levels</strong> on 4–8 GB GPUs to prevent VRAM overflow and stutters (live-synced with F10).'
              : 'Mantenha <strong>Auto / Full</strong> em GPUs de 12 GB+. Reduza <strong>-1 ou -2 níveis</strong> em GPUs de 4–8 GB para evitar estouro de VRAM e engasgos (sincroniza ao vivo com F10).'
          }</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('setting-texture_detail', texCur, [
            { value: 'default', label: 'Auto' },
            { value: 'full', label: 'Full' },
            { value: '1 level down', label: lang === 'en' ? '-1 Level' : '-1 Nível' },
            { value: '2 levels down', label: lang === 'en' ? '-2 Levels' : '-2 Níveis' },
          ])}
        </div>
      </div>
  `

  const vramGb = hw?.vramBytes ? hw.vramBytes / 1073741824 : 12
  const reflexNoFgWarn =
    !fgActive &&
    (reflexCur === 'on' || reflexCur === 'boost' || (vramGb <= 6.5 && reflexCur === 'default'))
  const reflexFgOffWarn = fgActive && reflexCur === 'off'
  const reflexHtml =
    isNvidia || isAdvanced(s)
      ? `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'NVIDIA Reflex (Low Latency)' : 'NVIDIA Reflex (Baixa Latência)'}
            <span class="pill ${reflexFgOffWarn || reflexNoFgWarn ? 'warn' : reflexCur === 'on' || reflexCur === 'boost' ? 'ok' : ''}">${
              reflexCur === 'default'
                ? 'Auto'
                : reflexCur === 'off'
                  ? 'Off'
                  : reflexCur === 'boost'
                    ? 'On + Boost'
                    : 'On'
            }</span>
            ${
              reflexNoFgWarn
                ? `<span class="pill warn">${
                    lang === 'en'
                      ? 'FG Off: set Off for higher FPS'
                      : 'Sem Frame Gen: deixe Off p/ mais FPS'
                  }</span>`
                : reflexFgOffWarn
                  ? `<span class="pill warn">${
                      lang === 'en'
                        ? 'FG On: set On for lower input delay'
                        : 'Com Frame Gen: recomendado On p/ menor delay'
                    }</span>`
                  : ''
            }
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Reduces mouse/controller input latency — recommended <strong>On</strong> with Frame Generation. Without Frame Gen, <strong>Off</strong> avoids CPU/GPU pacing stalls and improves FPS (especially on 4–6 GB GPUs; live-synced with F10).'
              : 'Reduz o delay de mouse e controle — recomendado <strong>On</strong> com Frame Generation. Sem Frame Gen, deixar em <strong>Off</strong> evita esperas desnecessárias e melhora o FPS e 1% Low (especialmente em GPUs de 4–6 GB; sincroniza ao vivo com F10).'
          }</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('setting-reflex', reflexCur, [
            { value: 'default', label: 'Auto' },
            { value: 'off', label: 'Off' },
            { value: 'on', label: 'On' },
            { value: 'boost', label: 'On + Boost' },
          ])}
        </div>
      </div>
  `
      : ''

  return texHtml + reflexHtml
}

function renderRtPresetRow(s: AppState): string {
  const lang = getLang(s)
  const rtSupported = s.hardware ? s.hardware.supportsRt : true
  if (!rtSupported) {
    // In Simple Mode, hide unsupported hardware Ray Tracing row cleanly to avoid clutter.
    if (!isAdvanced(s)) {
      return ''
    }
    return `
      <div class="setting-row${s.tab === 'settings' && s.highlightKey === 'rt_preset' ? ' spotlight-hit' : ''}" data-setting-key="rt_preset">
        <div class="setting-info">
          <div class="setting-label">
            Ray Tracing (RT)
            <span class="pill warn">${lang === 'en' ? 'Unavailable on this GPU (DXR < 1.1)' : 'Indisponível nesta GPU (DXR < 1.1)'}</span>
            <span class="pill info">SM 6.6 Non-RT</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Hardware Ray Tracing requires DXR Tier 1.1 (RTX 20+, RX 6000+, Intel Arc). Disabled automatically — reMono uses clean SM 6.6 non-RT lighting shaders.'
              : 'Ray Tracing em hardware exige DXR Tier 1.1 (RTX 20+, RX 6000+, Intel Arc). Desativado automaticamente — o reMono usa os shaders SM 6.6 sem RT com iluminação limpa.'
          }</div>
        </div>
        <div class="setting-ctrl">
          <div class="seg-group" title="${
            lang === 'en'
              ? 'Hardware Ray Tracing is not supported by this GPU'
              : 'Ray Tracing em hardware não é suportado por esta placa de vídeo'
          }">
            <button type="button" class="seg active" disabled>${lang === 'en' ? 'Off (Auto)' : 'Desligado (Auto)'}</button>
            <button type="button" class="seg" disabled>${lang === 'en' ? 'RT Console' : 'RT Console'}</button>
            <button type="button" class="seg" disabled>Ray Recon</button>
          </div>
        </div>
      </div>
    `
  }
  const rtState = detectRtPresetState(s)
  const activeBtn = rtState.activeBtn
  const isPs5Pro = effectiveConsoleProfile(s) === 'ps5-pro'
  const rrOk = s.runtimes.find((r) => r.id === 'dlss-rr')?.status === 'Verified'
  const badgeCls = activeBtn === 'off' ? 'warn' : activeBtn === 'rr' && !rrOk ? 'warn' : 'ok'
  const badgeTxt =
    activeBtn === 'off'
      ? 'RT OFF · Experimental'
      : activeBtn === 'light'
        ? lang === 'en' ? 'RT Light · Experimental' : 'RT Leve · Experimental'
        : activeBtn === 'rr'
          ? !rrOk
            ? lang === 'en' ? 'RT ON · Missing nvngx_dlssd.dll' : 'RT ON · Falta nvngx_dlssd.dll'
            : rtState.customized
              ? lang === 'en' ? 'RT ON · Ray Recon (Custom)' : 'RT ON · Ray Recon (Personalizado)'
              : isPs5Pro
                ? 'RT ON · Ray Recon (PS5 Pro)'
                : 'RT ON · Ray Recon'
          : rtState.customized
            ? lang === 'en' ? 'RT ON · Custom' : 'RT ON · Personalizado'
            : isPs5Pro
              ? lang === 'en' ? 'RT ON · PS5 Pro Default' : 'RT ON · Padrão PS5 Pro'
              : lang === 'en' ? 'RT ON · Console Default' : 'RT ON · Padrão Console'
  const hint =
    activeBtn === 'off'
      ? lang === 'en'
        ? '<strong>Experimental (unvalidated):</strong> disables DXR/BVH hardware acceleration (higher FPS on weak GPUs or RT OFF testing, but interiors and global illumination may look darker because the game engine relies on RTGI).'
        : '<strong>Experimental (não validado):</strong> desliga aceleração DXR/BVH (máximo FPS em GPUs fracas ou testes RT OFF, mas interiores e iluminação global ficam mais escuros pois a engine do jogo depende de RTGI).'
      : activeBtn === 'light'
        ? lang === 'en'
          ? '<strong>Experimental (in testing):</strong> keeps DXR global illumination active while lowering BVH, GI, and RT shadows for extra FPS — may need visual tuning.'
          : '<strong>Experimental (em validação):</strong> mantém a iluminação global DXR ativa, mas reduz BVH, GI e sombras RT para tentar ganhar FPS — pode exigir ajustes visuais.'
        : activeBtn === 'rr'
          ? lang === 'en'
            ? 'Console-standard Ray Tracing + NVIDIA DLSS Ray Reconstruction denoiser (cleaner shadows and reflections on GeForce RTX).'
            : 'Ray Tracing padrão do console + denoiser DLSS Ray Reconstruction (NVIDIA RTX — sombras e reflexos mais limpos).'
          : lang === 'en'
            ? '<strong>Recommended default:</strong> original Xbox Series X|S hardware DXR quality (validated 1:1 fidelity).'
            : '<strong>Padrão recomendado:</strong> qualidade original do Xbox Series X|S via Hardware DXR (fidelidade 1:1 testada).'

  const toksvigRaw = (s.config?.launch.rrToksvig ?? '1.0').trim().toLowerCase()
  const toksvigMode =
    toksvigRaw === '0' || toksvigRaw === 'off' || toksvigRaw === 'false' || toksvigRaw === 'no'
      ? 'off'
      : toksvigRaw === '0.5' || toksvigRaw === 'soft' || toksvigRaw === 'suave'
        ? '0.5'
        : '1.0'
  const supportsDlss = s.hardware ? s.hardware.supportsDlss : true
  const showToksvig = supportsDlss && (activeBtn === 'rr' || isAdvanced(s))
  const toksvigPill =
    activeBtn === 'rr'
      ? `<span class="pill ${toksvigMode === 'off' ? 'warn' : 'info'}" title="${
          lang === 'en'
            ? 'Plane-aware Toksvig roughness filter (LARP_RR_TOKSVIG): active by default at 1.0 when Ray Reconstruction is on (0 FPS cost).'
            : 'Filtro Toksvig de rugosidade (LARP_RR_TOKSVIG): já vem ativo por padrão em 1.0 quando Ray Recon está ligado (0 perda de FPS).'
        }">${
          toksvigMode === 'off'
            ? 'Toksvig: Off'
            : toksvigMode === '0.5'
              ? lang === 'en' ? 'Toksvig: 0.5 (Soft)' : 'Toksvig: 0.5 (Suave)'
              : lang === 'en' ? 'Toksvig: 1.0 (Default)' : 'Toksvig: 1.0 (Padrão)'
        }</span>`
      : ''

  return `
    <div class="setting-row${showToksvig ? ' setting-row-stack' : ''}${s.tab === 'settings' && s.highlightKey === 'rt_preset' ? ' spotlight-hit' : ''}" data-setting-key="rt_preset">
      <div class="setting-row-main">
        <div class="setting-info">
          <div class="setting-label">
            Ray Tracing (RT)
            <span class="pill ${badgeCls}">${badgeTxt}</span>
            ${toksvigPill}
            ${s.tab === 'settings' ? renderImpactBadges('rt_preset', false, lang) : ''}
          </div>
          <div class="setting-desc">${hint}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('apply-rt-preset', activeBtn, [
            { value: 'off', label: 'RT Off (Exp.)' },
            { value: 'light', label: lang === 'en' ? 'RT Light (Exp.)' : 'RT Leve (Exp.)' },
            { value: 'console', label: lang === 'en' ? 'RT Console (Default)' : 'RT Console (Padrão)' },
            { value: 'rr', label: 'RT + Ray Recon' },
          ])}
        </div>
      </div>
      ${
        showToksvig
          ? `
      <div class="rt-toksvig-subrow">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'RR Anti-Shimmer Filter (Toksvig)' : 'Filtro Anti-Shimmer do RR (Toksvig)'}
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'ON by default (1.0) with Ray Recon — eliminates glossy floor, road, and car-paint shimmer with zero FPS cost. Use 0.5 for crisper reflections or Off to disable.'
              : 'Já vem ligado por padrão (1.0) com Ray Recon — elimina o micro-brilho/borboleta em pisos, estradas e lataria sem perda de FPS. Use 0.5 para reflexos mais nítidos ou Off para desativar.'
          }</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-rr-toksvig', toksvigMode, [
            { value: 'off', label: 'Off' },
            { value: '0.5', label: lang === 'en' ? '0.5 (Soft)' : '0.5 (Suave)' },
            { value: '1.0', label: lang === 'en' ? '1.0 (Default)' : '1.0 (Padrão)' },
          ])}
        </div>
      </div>
      `
          : ''
      }
    </div>
  `
}

function renderRebarLowVramWarning(s: AppState, lang: 'pt-BR' | 'en'): string {
  const rb = rebarDirectActive(s)
  if (rb.mode !== 'on' || rb.recommended) return ''
  const vramTxt = rb.vramGb ? `${rb.vramGb} GB` : '< 12 GB'
  return `
    <div class="banner danger rebar-danger-inline">
      <div>
        <h3>${
          lang === 'en'
            ? `ReBAR Direct Slab Forced ON on ${vramTxt} VRAM GPU`
            : `ReBAR Direct Slab Forçado Ligado em GPU de ${vramTxt} VRAM`
        }</h3>
        <p>${
          lang === 'en'
            ? `On GPUs with less than 12 GB VRAM, forcing Direct Slab adds ~400 MB of non-evictable GPU memory with no performance benefit and can trigger severe VRAM paging / FPS drops (especially over PCIe 3.0 x8). Keep it on <strong>Auto (Off)</strong>.`
            : `Em GPUs com menos de 12 GB de VRAM, forçar o Direct Slab consome ~400 MB extras não-evictáveis sem trazer ganho e pode causar estouro de VRAM / queda brusca de FPS (especialmente em PCIe 3.0 x8). Mantenha em <strong>Auto (Desligado)</strong>.`
        }</p>
      </div>
      <button type="button" class="btn sm danger" data-action="launch-rebar-direct" data-value="auto">${
        lang === 'en' ? 'Revert to Auto (Off)' : 'Voltar para Auto (Desligado)'
      }</button>
    </div>
  `
}

function renderTitlebar(s: AppState): string {
  const lang = getLang(s)
  const ver = s.boot?.appVersion ?? '1.2.2-dev'
  const busy = Boolean(s.processStatus?.active || s.shaderProgress?.active)
  const adv = isAdvanced(s)
  const upd = s.updateInfo?.updateAvailable ? s.updateInfo : null
  const updErr = !upd && Boolean(s.updateCheckError)
  return `
    <header class="titlebar" data-tauri-drag-region>
      <div class="titlebar-brand">
        <img class="brand-icon-img" src="${remonoIconUrl}" alt="reMono">
        <div class="brand-name">re<span>Mono</span></div>
        <span class="version-pill">v${esc(ver)}</span>
        ${
          upd
            ? `<button type="button" class="update-pill-btn" data-action="open-update-modal" title="${lang === 'en' ? 'Update available — click to view details and install now' : 'Atualização disponível — clique para ver detalhes e atualizar agora'}">&#8593; v${esc(upd.latestVersion)}</button>`
            : updErr
              ? `<button type="button" class="update-pill-btn warn" data-action="tab" data-value="shaders" title="${esc(
                  lang === 'en'
                    ? `Could not check for updates (${s.updateCheckError}) — click to retry`
                    : `Não foi possível verificar atualizações (${s.updateCheckError}) — clique para tentar novamente`,
                )}">&#9888; ${lang === 'en' ? 'Update Offline' : 'Sem Update'}</button>`
              : ''
        }
      </div>
      <div class="titlebar-controls">
        <button type="button" class="win-btn search-toggle ${s.showSpotlight ? 'active' : ''}" data-action="open-spotlight" title="${lang === 'en' ? 'Quick Search across all settings & tabs (Ctrl+F / Ctrl+K)' : 'Busca Rápida em todas as opções e abas (Ctrl+F / Ctrl+K)'}">
          ${ICONS.search}
          <span>${lang === 'en' ? 'Search' : 'Buscar'}</span>
          <span class="search-kbd-chip">Ctrl+F</span>
        </button>
        <div class="mode-switch" title="${adv ? 'Mostrando opções avançadas do motor' : 'Interface simplificada com presets recomendados'}">
          <button type="button" class="${!adv ? 'active' : ''}" data-action="launch-ui-mode" data-value="simple">${lang === 'en' ? 'Simple' : 'Simples'}</button>
          <button type="button" class="${adv ? 'active' : ''}" data-action="launch-ui-mode" data-value="advanced">${lang === 'en' ? 'Advanced' : 'Avançado'}</button>
        </div>
        <button type="button" class="win-btn console-toggle ${s.consoleOpen ? 'active' : ''}" data-action="toggle-console" title="${esc(t(lang, 'title.console'))}">
          ${busy ? '<span class="pulse-dot"></span>' : ''}
          <span>&gt;_</span>
          <span id="console-toggle-label">Console${s.consoleUnread > 0 && !s.consoleOpen ? ` (${s.consoleUnread})` : ''}</span>
        </button>
        <button type="button" class="win-btn credits-toggle ${s.tab === 'credits' ? 'active' : ''}" data-action="tab" data-value="credits" title="${esc(t(lang, 'nav.credits'))}">
          ${ICONS.credits}
        </button>
        <div class="win-caption-group">
          <button type="button" class="win-btn caption" data-action="win-min" title="${lang === 'en' ? 'Minimize' : 'Minimizar'}">${ICONS.min}</button>
          <button type="button" class="win-btn caption" data-action="win-max" title="${lang === 'en' ? 'Maximize' : 'Maximizar'}">${ICONS.max}</button>
          <button type="button" class="win-btn caption close" data-action="win-close" title="${lang === 'en' ? 'Close' : 'Fechar'}">${ICONS.close}</button>
        </div>
      </div>
    </header>
  `
}

function renderTopNav(s: AppState): string {
  const lang = getLang(s)
  const warnCount = s.pcChecks.filter((c) => c.status === 'warn' || c.status === 'bad').length
  const missingRt = collectMissingConfigDeps(s, lang).length
  const setupBadge = warnCount + missingRt
  const needShaders = s.shaderCache != null && (!s.shaderCache.hasMinimumShaders || s.shaderCache.cacheOutdated)
  const updateAvail = Boolean(s.updateInfo?.updateAvailable)
  const updateFailed = !updateAvail && Boolean(s.updateCheckError)
  const modUpdates = s.mods?.curated.filter((m) => m.updateAvailable).length ?? 0

  const nav: { id: Tab; icon: string; label: string; badge?: string; info?: boolean }[] = [
    { id: 'home', icon: ICONS.home, label: t(lang, 'nav.home') },
    { id: 'settings', icon: ICONS.settings, label: t(lang, 'nav.settings') },
    { id: 'controls', icon: ICONS.controls, label: t(lang, 'nav.controls') },
    { id: 'saves', icon: ICONS.saves, label: lang === 'en' ? 'Saves' : 'Saves' },
    {
      id: 'mods',
      icon: ICONS.mods,
      label: t(lang, 'nav.mods'),
      badge: modUpdates > 0 ? String(modUpdates) : undefined,
      info: modUpdates > 0,
    },
    { id: 'benchmarks', icon: ICONS.benchmarks, label: t(lang, 'nav.benchmarks') },
    {
      id: 'shaders',
      icon: ICONS.shaders,
      label: t(lang, 'nav.shaders'),
      badge: needShaders ? '!' : updateAvail ? 'NEW' : updateFailed ? '!' : undefined,
      info: !needShaders && updateAvail,
    },
    {
      id: 'setup',
      icon: ICONS.setup,
      label: lang === 'en' ? 'PC Setup' : 'PC Setup',
      badge: setupBadge > 0 ? String(setupBadge) : undefined,
    },
  ]

  return `
    <nav class="topnav" aria-label="Main navigation">
      <div class="topnav-tabs">
        ${nav
          .map(
            (item) => `
          <button type="button" class="topnav-item ${s.tab === item.id ? 'active' : ''}" data-action="tab" data-value="${item.id}">
            ${item.icon}
            <span>${esc(item.label)}</span>
            ${item.badge ? `<span class="nav-badge ${item.info ? 'info' : ''}">${esc(item.badge)}</span>` : ''}
          </button>
        `,
          )
          .join('')}
      </div>
      <div class="topnav-links">
        <button type="button" class="topnav-link fluxer" data-action="open-fluxer" title="${esc(t(lang, 'nav.fluxer'))}">
          ${ICONS.fluxer}
          <span>Fluxer.Name</span>
        </button>
        <button type="button" class="topnav-link" data-action="open-git" title="${esc(t(lang, 'nav.git'))}">
          ${ICONS.git}
          <span>GitHub</span>
        </button>
      </div>
    </nav>
  `
}

function renderHardwareLimitBanners(s: AppState, lang: Lang): string {
  const hw = s.hardware
  if (!hw) return ''
  const ramGb = hw.totalRamBytes ? hw.totalRamBytes / 1073741824 : null
  const vramGb = hw.vramBytes ? hw.vramBytes / 1073741824 : null
  const banners: string[] = []

  const storageCheck = s.pcChecks.find((c) => c.id === 'storage')
  if (storageCheck && (storageCheck.status === 'bad' || storageCheck.status === 'warn')) {
    const isHdd = storageCheck.status === 'bad'
    banners.push(`
      <div class="banner ${isHdd ? 'warn' : 'info'}">
        <div>
          <h3>${
            isHdd
              ? lang === 'en'
                ? 'Mechanical HDD detected for game/cache storage'
                : 'HD mecânico detectado na pasta do jogo/cache'
              : lang === 'en'
                ? 'External USB drive detected for game/cache storage'
                : 'Drive USB externo detectado na pasta do jogo/cache'
          }</h3>
          <p>${
            isHdd
              ? lang === 'en'
                ? 'Running from a mechanical HDD can cause world-streaming hitches, texture pop-in when driving fast, and slower shader loading. reMono automatically enables up to 2 GB of RAM→VRAM texture caching to help smooth streaming; moving the game to an NVMe or SATA SSD is strongly recommended.'
                : 'Rodar o jogo em um HD mecânico pode causar engasgos (stutter) ao carregar o mapa, demora de texturas em alta velocidade e carregamento lento de shaders. O reMono ativa automaticamente até 2 GB de cache RAM→VRAM para suavizar o streaming; para a melhor fluidez, recomenda-se mover o jogo para um SSD NVMe ou SATA.'
              : lang === 'en'
                ? 'External USB storage has higher latency and lower streaming bandwidth than an internal NVMe/SATA SSD, which may cause brief streaming stutters at high speed.'
                : 'Unidades USB externas têm latência maior e menor banda de streaming que um SSD interno NVMe/SATA, podendo causar breves engasgos ao dirigir em alta velocidade.'
          }</p>
        </div>
      </div>
    `)
  }

  if (hw.gpu && hw.supportsMeshShaders === false) {
    banners.push(`
      <div class="banner info">
        <div>
          <h3>${
            lang === 'en'
              ? `Mesh Shader emulation active (${esc(hw.gpu)})`
              : `Emulação de Mesh Shaders ativa (${esc(hw.gpu)})`
          }</h3>
          <p>${
            lang === 'en'
              ? 'This GPU uses compute shaders to render mesh geometry. This can increase frame time and video memory use.'
              : 'Esta GPU usa shaders de computação para renderizar a geometria. Isso pode aumentar o tempo por quadro e o uso de memória de vídeo.'
          }</p>
        </div>
      </div>
    `)
  }

  if (ramGb != null && ramGb <= 10.5) {
    banners.push(`
      <div class="banner danger">
        <div>
          <h3>${
            lang === 'en'
              ? `Insufficient System RAM (${ramGb.toFixed(0)} GB) — Unplayable Performance`
              : `RAM insuficiente (${ramGb.toFixed(0)} GB) — desempenho não jogável`
          }</h3>
          <p>${
            lang === 'en'
              ? 'This game requires at least <strong>16 GB of system RAM</strong> on Windows (the engine + Windows 11 need ~11–12 GB). With 8 GB RAM, Windows constantly pages to disk causing severe stutters and crashes.'
              : 'Este jogo requer no mínimo <strong>16 GB de RAM</strong> no Windows (o motor + Windows 11 consomem ~11–12 GB). Com 8 GB o sistema pagina constantemente no SSD/HD, causando travamentos severos e fechamentos.'
          }</p>
        </div>
      </div>
    `)
  } else if (ramGb != null && ramGb < 15.0) {
    banners.push(`
      <div class="banner warn">
        <div>
          <h3>${
            lang === 'en'
              ? `Tight System RAM (${ramGb.toFixed(0)} GB detected)`
              : `Memória RAM limitada (${ramGb.toFixed(0)} GB detectados)`
          }</h3>
          <p>${
            lang === 'en'
              ? 'Close browsers and background apps before playing, and keep Shader Preload on <strong>Essential</strong> or <strong>Off</strong> (16 GB+ recommended).'
              : 'Feche navegadores e programas em segundo plano antes de jogar e mantenha a Pré-carga de Shaders em <strong>Essencial</strong> ou <strong>Desligado</strong> (recomendado: 16 GB+).'
          }</p>
        </div>
      </div>
    `)
  }

  const is4GbPresetApplied =
    Boolean(s.config?.launch.lowVramFg) ||
    (s.config?.launch.console === 'series-s' &&
      s.config?.launch.resolution === '1280x720' &&
      (s.settings['texture_detail'] === '2 levels down' ||
        (s.settings['texture_detail'] === '1 level down' && s.settings['mirror_quality'] === 'low')))

  if (vramGb != null && vramGb < 5.5 && !is4GbPresetApplied) {
    const noRtNote = !hw.supportsRt
      ? lang === 'en'
        ? ' Non-RT SM 6.6 shader fallback is enabled automatically (no black silhouettes).'
        : ' O modo compatível sem RT (SM 6.6) é ativado automaticamente (sem partes pretas).'
      : ''
    banners.push(`
      <div class="banner warn">
        <div>
          <h3>${
            lang === 'en'
              ? `Entry-Level VRAM (${vramGb.toFixed(1)} GB) — Ultra-Compact <3 GB Mode Active`
              : `VRAM limitada (${vramGb.toFixed(1)} GB) — Modo Ultra-Compacto (< 3 GB) ativo`
          }</h3>
          <p>${
            hw.supportsMeshShaders === false
              ? lang === 'en'
                ? `GPUs with 4 GB VRAM have ~3.1 GB usable in Windows. reMono uses compact 16 MiB texture blocks and adaptive streaming pressure to stay smooth (and reserves extra headroom automatically if Frame Generation is enabled).${noRtNote} For best playability, use <strong>Series S · 720p · FSR Performance (640×368) · Textures -2 · 30 FPS</strong>.`
                : `Placas de 4 GB têm ~3,1 GB úteis no Windows. O reMono usa blocos compactos de 16 MiB e controle adaptativo de streaming para manter fluidez (reservando folga extra automaticamente se o Frame Generation for ligado).${noRtNote} Recomendamos <strong>Series S · 720p · FSR Performance (640×368) · Texturas -2 · 30 FPS</strong>.`
              : lang === 'en'
                ? `GPUs with 4 GB VRAM have ~3.1 GB usable in Windows. reMono keeps active geometry and crisp Textures -1 in fast local VRAM with compact 16 MiB blocks (and reserves extra headroom automatically if Frame Generation is enabled).${noRtNote} Recommended: <strong>Series S · 720p · FSR Quality (848×480) · Textures -1 · Draw 100% / Traffic 25% · DoF/Heat Haze Off</strong>.`
                : `Placas de 4 GB têm ~3,1 GB úteis no Windows. O reMono mantém geometria e Texturas -1 nítidas na VRAM local rápida com blocos compactos de 16 MiB (reservando folga extra automaticamente se o Frame Generation for ligado).${noRtNote} Recomendamos <strong>Series S · 720p · FSR Quality (848×480) · Texturas -1 · Distância 100% / Trânsito 25% · DoF/Heat Haze Off</strong>.`
          }</p>
        </div>
        <button type="button" class="btn sm primary" data-action="open-preset-preview">${
          lang === 'en' ? 'Review & Apply 4 GB Preset' : 'Ver e Aplicar Preset 4 GB'
        }</button>
      </div>
    `)
  } else if (!hw.supportsRt && hw.supportsMeshShaders) {
    banners.push(`
      <div class="banner info">
        <div>
          <h3>${
            lang === 'en'
              ? 'Non-RT GPU Detected — SM 6.6 Compatibility Active'
              : 'GPU sem Ray Tracing em hardware — Modo SM 6.6 ativo'
          }</h3>
          <p>${
            lang === 'en'
              ? 'Your GPU does not support DXR Tier 1.1. reMono automatically loads clean SM 6.6 non-RT lighting shaders so the game renders without dark/white artifacts.'
              : 'Sua placa não possui DXR Tier 1.1 em hardware. O reMono carrega automaticamente os shaders SM 6.6 sem RT para manter a iluminação limpa sem partes pretas ou tela branca.'
          }</p>
        </div>
      </div>
    `)
  }

  if (hw.logicalCores > 0 && hw.logicalCores <= 4) {
    banners.push(`
      <div class="banner warn">
        <div>
          <h3>${
            lang === 'en'
              ? `Limited CPU (${hw.logicalCores} threads detected)`
              : `Processador limitado (${hw.logicalCores} threads detectadas)`
          }</h3>
          <p>${
            lang === 'en'
              ? 'Heavy CPU bottlenecks and stutters are expected in dense city areas (6 cores / 12 threads recommended). Use <strong>Series S</strong> and lower Traffic/Crowd Density to 50–75%.'
              : 'Podem ocorrer gargalos fortes de CPU em áreas densas (recomendado: 6 núcleos / 12 threads). Use o perfil <strong>Series S</strong> e reduza Trânsito/Multidão para 50–75%.'
          }</p>
        </div>
      </div>
    `)
  }

  return banners.join('')
}

function renderCustomProfilesBar(s: AppState, lang: Lang): string {
  const en = lang === 'en'
  const slots = [1, 2, 3, 4, 5].map((num, idx) => ({
    slot: num,
    info: s.customProfiles[idx] ?? null,
  }))
  const savedCount = slots.filter((x) => x.info != null).length
  const saving = s.savingProfileSlot

  return `
    <div class="custom-profiles-bar">
      <div class="custom-profiles-head">
        <div class="custom-profiles-title">
          <strong>${en ? 'My Quick-Save Profiles (Slots 1–5)' : 'Meus Perfis Rápidos (Slots 1–5)'}</strong>
          <span class="pill ${savedCount > 0 ? 'info' : ''}">${savedCount}/5</span>
          <span class="custom-profiles-sub">${
            en
              ? 'Save & load your own graphics + launcher presets in 1 click'
              : 'Salve e carregue suas próprias combinações gráficas em 1 clique'
          }</span>
        </div>
        <div class="inline-actions-row">
          <button type="button" class="btn sm primary" data-action="open-import-code">${en ? 'Paste Code' : 'Colar código'}</button>
          <button type="button" class="btn sm" data-action="import-profile-json">${en ? 'Import .json' : 'Importar .json'}</button>
          <button type="button" class="btn sm" data-action="open-profiles-dir">${en ? 'profiles\\ Folder' : 'Pasta profiles\\'}</button>
        </div>
      </div>
      ${
        saving != null
          ? `
        <div class="profile-save-inline">
          <span class="profile-slot-num">${saving}</span>
          <input type="text" id="profile-name-input" maxlength="32" value="${esc(s.profileNameDraft)}" placeholder="${
            en ? `Profile ${saving} name (e.g. PS5 Pro 1440p)` : `Nome do Perfil ${saving} (ex: PS5 Pro 1440p)`
          }">
          <button type="button" class="btn sm primary" data-action="commit-save-profile" data-value="${saving}">${
            en ? 'Save Slot' : 'Salvar Slot'
          }</button>
          <button type="button" class="btn sm" data-action="cancel-save-profile">${en ? 'Cancel' : 'Cancelar'}</button>
        </div>
      `
          : ''
      }
      ${
        s.importingCodeOpen
          ? `
        <div class="profile-save-inline">
          <span class="profile-slot-num" title="${
            s.importingCodeSlot
              ? en
                ? `Target Slot ${s.importingCodeSlot}`
                : `Destino: Slot ${s.importingCodeSlot}`
              : en
                ? 'Next free slot'
                : 'Próximo slot livre'
          }">${s.importingCodeSlot ?? '+'}</span>
          <input type="text" id="profile-code-input" value="${esc(s.profileCodeDraft)}" placeholder="${
            en
              ? 'Paste REMONO:... share code here'
              : 'Cole aqui o código REMONO:... recebido'
          }">
          <button type="button" class="btn sm" data-action="paste-clipboard-code">${en ? 'Paste' : 'Colar'}</button>
          <button type="button" class="btn sm primary" data-action="commit-import-code">${
            en ? 'Import' : 'Importar'
          }</button>
          <button type="button" class="btn sm" data-action="cancel-import-code">${en ? 'Cancel' : 'Cancelar'}</button>
        </div>
      `
          : ''
      }
      <div class="profile-slots-grid">
        ${slots
          .map(({ slot, info }) => {
            const isActive = s.activeCustomProfileSlot === slot && info != null
            if (!info) {
              return `
                <div class="profile-slot empty">
                  <button type="button" class="profile-slot-main" data-action="open-save-profile" data-value="${slot}" title="${
                    en ? `Save current graphics & launcher config to Slot ${slot}` : `Salvar configuração atual no Slot ${slot}`
                  }">
                    <span class="profile-slot-top">
                      <span class="profile-slot-num">${slot}</span>
                      <span class="profile-slot-empty-lbl">${en ? 'Empty' : 'Vazio'}</span>
                    </span>
                    <span class="profile-slot-cta">+ ${en ? 'Save current' : 'Salvar atual'}</span>
                  </button>
                  <div class="profile-slot-foot">
                    <button type="button" class="profile-foot-btn" data-action="open-import-code" data-value="${slot}" title="${
                      en ? `Paste REMONO1 code into Slot ${slot}` : `Colar código REMONO1 no Slot ${slot}`
                    }">${en ? 'Paste code' : 'Colar código'}</button>
                    <button type="button" class="profile-foot-btn" data-action="import-profile-json" data-value="${slot}" title="${
                      en ? `Import .json file into Slot ${slot}` : `Importar .json direto no Slot ${slot}`
                    }">.json</button>
                  </div>
                </div>
              `
            }
            const profConsole = info.ps5Pro ? 'PS5 Pro' : info.console === 'series-s' ? 'Series S' : 'Series X'
            const resTxt = info.resolution === 'default' ? 'Auto' : info.resolution.replace('x', '×')
            const spec = `${profConsole} · ${resTxt} · ${info.rt} · ${info.fg}`
            return `
              <div class="profile-slot saved${isActive ? ' active' : ''}">
                <button type="button" class="profile-slot-main" data-action="load-custom-profile" data-value="${slot}" title="${
                  en ? `Load "${info.name}" (${spec})` : `Carregar "${info.name}" (${spec})`
                }">
                  <span class="profile-slot-top">
                    <span class="profile-slot-num">${slot}</span>
                    <strong class="profile-slot-name">${esc(info.name)}</strong>
                  </span>
                  <span class="profile-slot-spec">${esc(spec)}</span>
                </button>
                <div class="profile-slot-foot">
                  <button type="button" class="profile-foot-btn primary" data-action="export-profile-code" data-value="${slot}" title="${
                    en ? 'Copy compact REMONO:... code to clipboard' : 'Copiar código compacto REMONO:... para compartilhar no chat'
                  }">${en ? 'Copy code' : 'Código'}</button>
                  <button type="button" class="profile-foot-btn" data-action="export-profile-json" data-value="${slot}" title="${
                    en ? 'Export profile as .json file' : 'Exportar perfil como arquivo .json'
                  }">JSON</button>
                  <button type="button" class="profile-foot-btn icon" data-action="open-save-profile" data-value="${slot}" title="${
                    en ? 'Overwrite / rename with current config' : 'Sobrescrever / renomear com a config atual'
                  }">&#9998;</button>
                  <button type="button" class="profile-foot-btn icon danger" data-action="delete-custom-profile" data-value="${slot}" title="${
                    en ? 'Clear slot' : 'Limpar slot'
                  }">&times;</button>
                </div>
              </div>
            `
          })
          .join('')}
      </div>
    </div>
  `
}

function renderHome(s: AppState): string {
  const lang = getLang(s)
  const cfg = s.config!
  const hw = s.hardware
  const needShaders = s.shaderCache != null && !s.shaderCache.hasMinimumShaders

  const upscaler = s.settings['upscaler'] ?? 'default'
  const upscalerMode = s.settings['upscaler_mode'] ?? 'default'
  const rawRes = ['default', ...[...(s.definitions.find(d => d.key === 'resolution')?.choices ?? [])].reverse()]
  const RESOLUTIONS = filterResolutionsForMode(rawRes, cfg.launch.resolution, hw, isAdvanced(s))
  const resAspectWarn = aspectMismatchNote(cfg.launch.resolution, hw, lang)
  const UPSCALER_MODES = ['default', ...(s.definitions.find(d => d.key === 'upscaler_mode')?.choices ?? [])]
  const seriesS = cfg.launch.console === 'series-s'
  const fg = s.settings['frame_generation'] ?? 'default'
  const fgGen = s.settings['frame_generator'] ?? 'default'
  const fpsCap = s.settings['frame_rate'] ?? 'default'
  const displayMode = s.settings['display_mode'] ?? 'default'
  const nrMode = s.settings['neural_rendering'] ?? 'off'
  const nrScale = s.settings['neural_rendering_scale'] ?? '100%'
  const nrRuntimeOk = s.runtimes.some((r) => (r.id === 'dlss-nr' || r.id === 'dlss-nr-compat') && r.status === 'Verified')
  const recNrId = recommendedNrRuntimeId(hw?.gpu ?? '')
  const nrProg = s.runtimeProgress[recNrId] ?? s.runtimeProgress['dlss-nr'] ?? s.runtimeProgress['dlss-nr-compat']
  const resolvedAutoRes = resolveAutoResolution('default', cfg.launch.console, cfg.launch.ultrawide, hw)
  const effectiveRes = resolveAutoResolution(cfg.launch.resolution, cfg.launch.console, cfg.launch.ultrawide, hw)
  const nativeBlock = nativeBlockedReason(s, seriesS, upscaler, cfg.launch.resolution, lang)
  const renderEst = estimateRenderResolution(effectiveRes, upscaler, upscalerMode, Boolean(nativeBlock), lang)
  const updateBanner = s.updateInfo?.updateAvailable ? s.updateInfo : null

  const missingDeps = collectMissingConfigDeps(s, lang)
  const anyRtDownloading = Boolean(s.downloadingRuntime)

  const ramTotal = hw?.totalRamBytes ? `${Math.round(hw.totalRamBytes / 1073741824)} GB` : '--'
  const ramAvail = hw?.availRamBytes
    ? `${(hw.availRamBytes / 1073741824).toFixed(1)} ${lang === 'en' ? 'GB free' : 'GB livre'}`
    : ''
  const vram = hw?.vramBytes ? `${Math.round(hw.vramBytes / 1073741824)} GB VRAM` : ''
  const preloadSelected = cfg.launch.preloadNoDepth || 'auto'
  const preloadRec = hw?.recommendedPreload ?? 'auto'
  const preloadInfo = PRELOAD_MODES.find((p) => p.id === preloadSelected)

  return `
    <div class="page-header">
      <div>
        <h1>${esc(t(lang, 'home.title'))}</h1>
        <p>${esc(t(lang, 'home.subtitle'))}</p>
      </div>
      <div class="header-actions">
        <span class="pill ${s.engines?.effective === 'modern' ? 'ok' : 'info'}" title="${esc(lang === 'en' ? (s.engines?.reasonEn ?? '') : (s.engines?.reasonPt ?? ''))}">${
          s.engines?.effective === 'modern'
            ? lang === 'en'
              ? `Engine: Modern${cfg.launch.engineMode === 'auto' || !cfg.launch.engineMode ? ' (Auto)' : ''}`
              : `Motor: Modern${cfg.launch.engineMode === 'auto' || !cfg.launch.engineMode ? ' (Auto)' : ''}`
            : lang === 'en'
              ? `Engine: Legacy${cfg.launch.engineMode === 'auto' || !cfg.launch.engineMode ? ' (Auto)' : ''}`
              : `Motor: Legado${cfg.launch.engineMode === 'auto' || !cfg.launch.engineMode ? ' (Auto)' : ''}`
        }</span>
        <span class="pill info">${(() => {
          const cp = effectiveConsoleProfile(s)
          return cp === 'ps5-pro' ? 'PS5 Pro (Series X+)' : cp === 'series-x' ? 'Xbox Series X' : 'Xbox Series S'
        })()}</span>
        <span class="pill ${hw && !hw.supportsRt ? 'info' : cfg.launch.rt === 'off' ? 'warn' : 'ok'}">${
          hw && !hw.supportsRt
            ? lang === 'en'
              ? 'Non-RT (SM 6.6)'
              : 'Sem RT (SM 6.6)'
            : cfg.launch.rt === 'off'
              ? 'RT: OFF'
              : 'RT: ON'
        }</span>
        <span class="pill ${cfg.launch.keepGameplayLogs ? 'ok' : ''}">${cfg.launch.keepGameplayLogs ? (lang === 'en' ? 'Logs: ON' : 'Logs: Ativados') : (lang === 'en' ? 'Logs: RAM only' : 'Logs: Só RAM')}</span>
      </div>
    </div>

    <div class="hw-grid">
      <div class="hw-chip">
        <div class="k">CPU</div>
        <div class="v" title="${esc(hw?.cpuName ?? '')}">${esc(hw?.cpuName ?? 'Detectando...')}</div>
        <div class="s">${hw ? `${hw.logicalCores} threads` : ''}</div>
      </div>
      <div class="hw-chip">
        <div class="k">GPU${hw?.multiGpu ? ` · ${hw.gpus.length} ${lang === 'en' ? 'detected' : 'detectadas'}` : ''}</div>
        <div class="v" title="${esc(hw?.gpu ?? '')}">${esc(hw?.gpu ?? 'Detectando...')}</div>
        <div class="s">${esc(vram)}${hw?.activeGpuIndex && hw?.multiGpu ? ` · #${hw.activeGpuIndex}` : ''}</div>
      </div>
      <div class="hw-chip">
        <div class="k">${lang === 'en' ? 'System RAM' : 'Memória RAM'}</div>
        <div class="v">${esc(ramTotal)}</div>
        <div class="s">${esc(ramAvail)} · Rec: ${esc(formatPreloadLabel(preloadRec, lang))}</div>
      </div>
      <div class="hw-chip">
        <div class="k">${
          s.engines?.effective === 'modern'
            ? (lang === 'en' ? 'Modern Cache' : 'Cache Modern')
            : isAdvanced(s)
              ? (lang === 'en' ? 'Local Cache' : 'Cache Local')
              : (lang === 'en' ? 'Ready Shaders' : 'Gráficos Prontos')
        }</div>
        <div class="v">${
          s.engines?.effective === 'modern'
            ? s.shaderCache?.modernPackReady
              ? `<span style="color:var(--ok)">render.pack ${lang === 'en' ? 'Ready' : 'Pronto'}</span>`
              : `<span style="color:var(--warn)">${lang === 'en' ? 'Pending' : 'Pendente'}</span>`
            : s.shaderCache && !s.shaderCache.statsExact && s.shaderCache.hasMinimumShaders
              ? `<span style="color:var(--ok)">${lang === 'en' ? 'Ready' : 'Pronto'}</span>`
              : isAdvanced(s)
                ? `${fmtNum(s.shaderCache?.dxilCount)} Shaders · ${fmtNum(s.shaderCache?.blobCount)} PSOs`
                : `${fmtNum(s.shaderCache?.blobCount)} ${lang === 'en' ? 'GPU effects' : 'efeitos GPU'}`
        }</div>
        <div class="s">${
          s.engines?.effective === 'modern'
            ? `${fmtBytes(s.shaderCache?.modernPackBytes ?? 0)}${s.shaderCache?.modernRawPackReady ? ' · +RR raw' : ''}`
            : s.shaderCache && !s.shaderCache.statsExact && s.shaderCache.hasMinimumShaders
              ? (lang === 'en' ? 'Updating count...' : 'Atualizando contagem...')
              : fmtBytes((s.shaderCache?.dxilBytes ?? 0) + (s.shaderCache?.blobBytes ?? 0))
        }</div>
      </div>
    </div>

    ${renderModernUnsupportedBanner(s, lang)}
    ${renderMultiGpuHomeBanner(s, lang)}
    ${renderHardwareLimitBanners(s, lang)}

    ${
      !cfg.paths.gameDir
        ? `
      <div class="banner warn">
        <div>
          <h3>${lang === 'en' ? 'Select the Game Folder to get started' : 'Selecione a pasta do jogo para começar'}</h3>
          <p>${lang === 'en' ? 'Choose the folder containing <code>MicrosoftGame.config</code> and the game executable. You do not need to open Advanced Settings.' : 'Escolha a pasta onde está o arquivo <code>MicrosoftGame.config</code>. Não precisa abrir Configurações Avançadas.'}</p>
        </div>
        <button type="button" class="btn primary" data-action="browse-path" data-key="gameDir" data-dir="1">${lang === 'en' ? 'Select Game Folder' : 'Selecionar Pasta do Jogo'}</button>
      </div>
    `
        : ''
    }

    ${
      updateBanner
        ? `
      <div class="banner info">
        <div>
          <h3>${lang === 'en' ? `New reMono update available: v${esc(updateBanner.latestVersion)}` : `Nova atualização disponível: reMono v${esc(updateBanner.latestVersion)}`}</h3>
          <p>${lang === 'en' ? 'Verified SHA-256 update ready. Your saves, shaders, and settings are preserved automatically.' : 'Atualização verificada por SHA-256 pronta. Seus saves, shaders e configurações são preservados automaticamente.'}</p>
        </div>
        <button type="button" class="btn primary" data-action="open-update-modal">${lang === 'en' ? 'View & Update' : 'Ver e Atualizar'}</button>
      </div>
    `
        : s.updateCheckError
          ? `
      <div class="banner warn">
        <div style="min-width:0;flex:1">
          <h3>${lang === 'en' ? 'Could not check for reMono updates' : 'Não foi possível verificar atualizações do reMono'}</h3>
          <p>${esc(
            lang === 'en'
              ? `GitHub update check failed (${s.updateCheckError}). You can retry or download the latest release manually on GitHub.`
              : `A consulta ao GitHub falhou (${s.updateCheckError}). Você pode tentar novamente ou baixar o update manualmente no GitHub.`,
          )}</p>
        </div>
        <div class="banner-actions">
          <button type="button" class="btn sm" data-action="open-git">GitHub</button>
          <button type="button" class="btn primary sm" data-action="check-update" ${s.checkingUpdate ? 'disabled' : ''}>${
            s.checkingUpdate ? (lang === 'en' ? 'Checking...' : 'Verificando...') : lang === 'en' ? 'Retry' : 'Tentar Novamente'
          }</button>
        </div>
      </div>
    `
          : ''
    }

    ${
      needShaders
        ? `
      <div class="banner warn">
        <div>
          <h3>${esc(t(lang, 'home.shaderGateTitle'))}</h3>
          <p>${esc(t(lang, 'home.shaderGateDesc'))}</p>
        </div>
        <button type="button" class="btn primary" data-action="tab" data-value="shaders">${esc(t(lang, 'home.shaderGateBtn'))}</button>
      </div>
    `
        : s.shaderCache?.cacheOutdated
          ? `
      <div class="banner warn">
        <div style="min-width:0;flex:1">
          <h3>${lang === 'en' ? 'Shader update & cleanup recommended' : 'Atualização e limpeza de shaders recomendada'}</h3>
          <p>${esc(outdatedReasonText(s.shaderCache.outdatedReason, lang) ?? (lang === 'en' ? 'The GPU driver or reMono was updated. Update the shader cache to avoid stutter.' : 'O driver de vídeo ou o reMono foi atualizado. Recomendamos atualizar o cache de shaders para evitar travamentos.'))}</p>
        </div>
        <div class="banner-actions">
          <button type="button" class="btn primary" data-action="update-shaders-now">${
            lang === 'en'
              ? 'Choose Level & Update Shaders'
              : 'Escolher Nível e Atualizar Shaders'
          }</button>
        </div>
      </div>
    `
          : ''
    }

    ${
      missingDeps.length > 0
        ? `
      <div class="banner danger">
        <div style="min-width:0;flex:1">
          <h3>${
            lang === 'en'
              ? `Missing runtime dependenc${missingDeps.length === 1 ? 'y' : 'ies'} for your current settings (${missingDeps.length})`
              : `Dependência${missingDeps.length === 1 ? '' : 's'} faltando para a configuração atual (${missingDeps.length})`
          }</h3>
          <p>${
            lang === 'en'
              ? 'The game may still launch, but features like DLSS, DLSS 5, Ray Reconstruction or Frame Generation will not activate until installed in PC Setup → Runtimes:'
              : 'O jogo até pode abrir, mas recursos configurados como DLSS, DLSS 5, Ray Reconstruction ou Frame Generation não serão ativados sem estas dependências:'
          }</p>
          <ul class="dep-banner-list">
            ${missingDeps.map((d) => `<li><strong>${esc(d.title)}:</strong> ${esc(d.reason)}</li>`).join('')}
          </ul>
        </div>
        <div class="dep-banner-actions">
          ${
            anyRtDownloading
              ? `<button type="button" class="btn danger sm" data-action="cancel-runtime-download">${lang === 'en' ? 'Cancel Download' : 'Cancelar Download'}</button>`
              : missingDeps.length === 1
                ? `<button type="button" class="btn danger sm" data-action="install-runtime" data-id="${esc(missingDeps[0].runtimeId)}">${lang === 'en' ? `Install ${missingDeps[0].title}` : `Instalar ${missingDeps[0].title}`}</button>`
                : `<button type="button" class="btn danger sm" data-action="goto-runtimes">${lang === 'en' ? 'Install in PC Setup → Runtimes' : 'Instalar em PC Setup → Runtimes'}</button>`
          }
          ${missingDeps.length === 1 ? `<button type="button" class="btn sm" data-action="goto-runtimes">PC Setup → Runtimes</button>` : ''}
        </div>
      </div>
    `
        : ''
    }

    ${(() => {
      const vramGb = hw?.vramBytes ? hw.vramBytes / 1073741824 : 12
      const gpuLow = (hw?.gpu ?? '').toLowerCase()
      const isNv = gpuLow.includes('nvidia') || gpuLow.includes('geforce') || gpuLow.includes('rtx')
      const isInt = gpuLow.includes('intel') && !isNv && !gpuLow.includes('radeon') && !gpuLow.includes('amd')
      const autoUp = (hw ? hw.supportsDlss : gpuLow.includes('rtx')) ? 'DLSS' : isInt ? 'XeSS' : 'FSR'
      const autoUpMode = isInt ? 'Ultra Quality' : 'Quality'
      const dw = hw?.desktopWidth ?? 1920
      const dh = hw?.desktopHeight ?? 1080
      const computeTier = classifyGpuComputeTier(hw)
      const isEntry = computeTier === 'entry'
      const is4Gb = vramGb < 5.5
      const isLegacy4Gb = is4Gb && hw?.supportsMeshShaders === false
      const recSummary =
        isLegacy4Gb
          ? lang === 'en'
            ? `Series S · 1080p / ~624p ${autoUp} Balanced · 60/40/40% · Textures -2 · 30 FPS (4 GB).`
            : `Series S · 1080p / ~624p ${autoUp} Balanced · 60/40/40% · Texturas -2 · 30 FPS (4 GB).`
          : is4Gb
            ? lang === 'en'
              ? `Series S · 1080p / 720p ${autoUp} Quality · 60/50/50% · Textures -1 · 60 FPS (4 GB).`
              : `Series S · 1080p / 720p ${autoUp} Quality · 60/50/50% · Texturas -1 · 60 FPS (4 GB).`
            : isEntry
              ? lang === 'en'
                ? `Series S · 1080p / 720p ${autoUp} Quality · 70/65/65% · Textures -1 · 60 FPS.`
                : `Series S · 1080p / 720p ${autoUp} Quality · 70/65/65% · Texturas -1 · 60 FPS.`
              : vramGb < 11.5
                ? lang === 'en'
                  ? `Series S · ${vramGb < 8.5 ? '1080p' : `${Math.min(dw, 2560)}×${Math.min(dh, 1440)}`} · ${autoUp} ${autoUpMode} · 60 FPS (ReBAR Auto Off).`
                  : `Series S · ${vramGb < 8.5 ? '1080p' : `${Math.min(dw, 2560)}×${Math.min(dh, 1440)}`} · ${autoUp} ${autoUpMode} · 60 FPS (ReBAR Auto Off).`
                : lang === 'en'
                  ? `Series X · Native ${dw}×${dh} · ${autoUp} ${autoUpMode} · 60 FPS · Auto RAM Preload.`
                  : `Series X · Nativa ${dw}×${dh} · ${autoUp} ${autoUpMode} · 60 FPS · Preload automático.`
      const maxSummary =
        lang === 'en'
          ? `Console 1:1 Series X · Native ${dw}×${dh} · ${autoUp} ${autoUpMode} · 60 FPS cap.`
          : `Console 1:1 Series X · Nativa ${dw}×${dh} · ${autoUp} ${autoUpMode} · limite 60 FPS.`
      const ultraSummary =
        lang === 'en'
          ? `PS5 Pro High/Ultra · RT${hw?.supportsDlss ? ' + Ray Recon + Toksvig' : ''} · ${autoUp} ${autoUpMode} · 12 GB+ rec.`
          : `PS5 Pro High/Ultra · RT${hw?.supportsDlss ? ' + Ray Recon + Toksvig' : ''} · ${autoUp} ${autoUpMode} · 12 GB+ rec.`
      const fpsResLabel = isEntry ? '720p HD' : dw < 1920 || dh < 1080 ? `${dw}×${dh}` : '1080p Full HD'
      const fpsSummary =
        lang === 'en'
          ? `Series S · ${fpsResLabel} · ${autoUp} ${isLegacy4Gb ? 'Performance · 30 FPS' : isEntry ? 'Quality · 30 FPS' : `${autoUpMode} · 60 FPS`}.`
          : `Series S · ${fpsResLabel} · ${autoUp} ${isLegacy4Gb ? 'Performance · 30 FPS' : isEntry ? 'Quality · 30 FPS' : `${autoUpMode} · 60 FPS`}.`
      return `
    <div class="preset-grid">
      <button type="button" class="preset-card" data-action="open-preset-preview">
        <div class="preset-tag">${lang === 'en' ? '1-Click · Auto Hardware' : '1 Clique · Auto Hardware'}</div>
        <strong>${lang === 'en' ? 'Recommended for Your PC' : 'Recomendado p/ seu PC'}</strong>
        <span>${esc(recSummary)}</span>
      </button>
      <button type="button" class="preset-card" data-action="apply-preset" data-value="series-x">
        <div class="preset-tag">${lang === 'en' ? 'Console 1:1' : 'Console 1:1'}</div>
        <strong>${lang === 'en' ? 'Series X Quality (60 FPS)' : 'Qualidade Series X (60 FPS)'}</strong>
        <span>${esc(maxSummary)}</span>
      </button>
      <button type="button" class="preset-card" data-action="apply-preset" data-value="max-fidelity">
        <div class="preset-tag">${lang === 'en' ? 'Max Fidelity · PS5 Pro' : 'Fidelidade Máxima · PS5 Pro'}</div>
        <strong>${lang === 'en' ? 'PS5 Pro + RT + Ray Recon' : 'PS5 Pro + RT + Ray Recon'}</strong>
        <span>${esc(ultraSummary)}</span>
      </button>
      <button type="button" class="preset-card" data-action="apply-preset" data-value="series-s-fps">
        <div class="preset-tag">${lang === 'en' ? 'Higher Smoothness' : 'Mais Fluidez'}</div>
        <strong>${lang === 'en' ? `More FPS · Series S (${isEntry ? '720p' : '1080p'})` : `Mais FPS · Series S (${isEntry ? '720p' : '1080p'})`}</strong>
        <span>${esc(fpsSummary)}</span>
      </button>
    </div>
      `
    })()}

    ${renderCustomProfilesBar(s, lang)}

    ${renderVramEstimator(s, lang)}

    <div class="card">
      <div class="card-title">
        <span>${esc(t(lang, 'home.quickSettings'))}</span>
        <button type="button" class="btn sm" data-action="tab" data-value="settings">${lang === 'en' ? 'All Settings →' : 'Todas as Configurações →'}</button>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${esc(t(lang, 'home.console'))}</div>
          <div class="setting-desc">${esc(t(lang, 'home.consoleDesc'))}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-console', effectiveConsoleProfile(s), [
            { value: 'series-x', label: 'Series X' },
            {
              value: 'ps5-pro',
              label: 'PS5 Pro',
              title:
                lang === 'en'
                  ? 'Series X base + PS5 Pro Ultra/High preset (+~1.05 GB VRAM, 12 GB+ recommended)'
                  : 'Base Series X + preset PS5 Pro Ultra/High (+~1,05 GB VRAM, recomendado 12 GB+)',
            },
            { value: 'series-s', label: 'Series S' },
          ])}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${lang === 'en' ? 'reMono loading artwork' : 'Tela de carregamento reMono'}</div>
          <div class="setting-desc">${lang === 'en' ? 'Shows local sunset.rgb artwork and shader loading progress while the game starts.' : 'Exibe a arte local sunset.rgb e o progresso de shaders enquanto o jogo inicia.'}</div>
        </div>
        <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.loadingArt, 'loadingArt')}</div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${esc(t(lang, 'home.resolution'))}</div>
          <div class="setting-desc">${esc(t(lang, 'home.resolutionDesc'))}</div>
          ${resAspectWarn ? `<div class="inline-alert warn" style="margin-top:6px">${esc(resAspectWarn)}</div>` : ''}
        </div>
        <div class="setting-ctrl">
          <select data-action="launch-resolution">
            ${RESOLUTIONS.map((r) => `<option value="${r}" ${cfg.launch.resolution === r ? 'selected' : ''}>${esc(formatResolutionOption(r, lang, resolvedAutoRes))}</option>`).join('')}
          </select>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${lang === 'en' ? 'Display Mode' : 'Modo de Tela'}</div>
          <div class="setting-desc">${lang === 'en' ? 'In DirectX 12, Borderless Fullscreen uses Direct Flip (same zero-latency presentation as fullscreen + instant Alt+Tab). Press Alt+Enter in-game to toggle.' : 'No DirectX 12, Tela Cheia sem Bordas usa Direct Flip (mesma latência zero da tela cheia + Alt+Tab instantâneo). Alt+Enter alterna ao vivo no jogo.'}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('setting-display_mode', displayMode, [
            { value: 'default', label: lang === 'en' ? 'Default (Fullscreen)' : 'Padrão (Tela Cheia)' },
            { value: 'borderless', label: lang === 'en' ? 'Borderless Fullscreen' : 'Tela Cheia sem Bordas' },
            { value: 'windowed', label: lang === 'en' ? 'Windowed' : 'Janela' },
          ])}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${esc(t(lang, 'home.upscaler'))}
            <span class="pill info render-est-pill">${esc(renderEst)}</span>
          </div>
          <div class="setting-desc">${esc(t(lang, 'home.upscalerDesc'))}</div>
          ${nativeFallbackPill(upscalerMode, nativeBlock, lang)}
          ${renderInlineDepAlerts(s, missingDeps, 'upscaler', lang)}
          ${
            cfg.launch.useAnrOptiscaler
              ? `<div style="margin-top:4px;font-size:11.5px;color:var(--accent)">${
                  lang === 'en'
                    ? 'Upscaler managed by OptiScaler (ANR) — press Insert in-game to change.'
                    : 'Upscaler gerenciado pelo OptiScaler (ANR) — pressione Insert dentro do jogo para alterar.'
                }</div>`
              : ''
          }
        </div>
        <div class="setting-ctrl">
          <span style="${cfg.launch.useAnrOptiscaler ? 'opacity:0.42;pointer-events:none' : 'display:contents'}" ${
            cfg.launch.useAnrOptiscaler
              ? `title="${esc(lang === 'en' ? 'Managed by OptiScaler (press Insert in-game)' : 'Gerenciado pelo OptiScaler (pressione Insert no jogo)')}"`
              : ''
          }>
          ${segButtons(
            'setting-upscaler',
            upscaler,
            UPSCALERS.filter((u) => u !== 'dlss' || !hw || hw.supportsDlss || isAdvanced(s)).map((u) => ({
              value: u,
              label: u === 'default' ? 'Auto' : u === 'off' ? 'Off' : u === 'xess' ? 'XeSS' : u.toUpperCase(),
            })),
          )}
          </span>
          <select data-action="setting-upscaler_mode">
            ${upscalerModeOptions(UPSCALER_MODES, upscalerMode, nativeBlock, lang)}
          </select>
        </div>
      </div>

      ${renderRtPresetRow(s)}
      ${renderInlineDepAlerts(s, missingDeps, 'rt', lang)}
      ${renderWorldDensityRow(s, lang)}
      ${renderFidelityQuickRow(s, lang)}
      ${renderPostFxQuickRow(s, lang)}
      ${renderTextureAndReflexRows(s, lang)}

      ${
        hw && !hw.supportsDlss
          ? isAdvanced(s)
            ? `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            DLSS 5 · Neural Rendering
            <span class="pill warn">${lang === 'en' ? 'Unavailable on this GPU (requires RTX)' : 'Indisponível nesta GPU (requer RTX)'}</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'DLSS 5 Neural Rendering requires an NVIDIA GeForce RTX GPU (RTX 20/30/40/50).'
              : 'Renderização Neural DLSS 5 exige uma placa NVIDIA GeForce RTX (RTX 20/30/40/50).'
          }</div>
        </div>
        <div class="setting-ctrl">
          <div class="seg-group">
            <button type="button" class="seg active" disabled>Off</button>
            <button type="button" class="seg" disabled>On</button>
          </div>
        </div>
      </div>
      `
            : ''
          : `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            DLSS 5 · Neural Rendering
            <span class="pill ${nrMode === 'on' ? (nrRuntimeOk ? 'ok' : 'bad') : nrRuntimeOk ? 'info' : ''}">${
              nrMode === 'on'
                ? nrRuntimeOk
                  ? `${lang === 'en' ? 'Active' : 'Ativo'} · ${esc(nrScale)}`
                  : lang === 'en' ? 'Dependency Missing' : 'Dependência Faltando'
                : nrRuntimeOk
                  ? lang === 'en' ? 'Ready · Off' : 'Pronto · Off'
                  : lang === 'en' ? 'Optional · Not Installed' : 'Opcional · Não Instalado'
            }</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? `Neural Rendering (DLSS 5) pass over the final frame (live toggle in F10). Uses <strong>dlss-nr</strong> on RTX 50 or <strong>dlss-nr-compat</strong> on RTX 20/30/40.`
              : `Renderização Neural DLSS 5 sobre o quadro final (alternável ao vivo no F10). Usa <strong>dlss-nr</strong> na RTX 50 ou <strong>dlss-nr-compat</strong> nas RTX 20/30/40.`
          }${nrProg ? ` <strong style="color:var(--accent)">${esc(nrProg.message)}${nrProg.total ? ` (${fmtBytes(nrProg.bytes)} / ${fmtBytes(nrProg.total)})` : ''}</strong>` : ''}</div>
          ${renderInlineDepAlerts(s, missingDeps, 'dlss5', lang)}
        </div>
        <div class="setting-ctrl">
          ${segButtons('setting-neural_rendering', nrMode === 'force' ? 'force' : nrMode === 'on' ? 'on' : 'off', [
            { value: 'off', label: 'Off' },
            { value: 'on', label: 'On' },
            { value: 'force', label: 'Force On' },
          ])}
          ${segButtons(
            'setting-neural_rendering_scale',
            nrScale,
            NR_SCALES.map((sc) => ({ value: sc, label: sc })),
          )}
          ${
            !nrRuntimeOk
              ? nrProg || s.downloadingRuntime === recNrId
                ? `<button type="button" class="btn sm danger" data-action="cancel-runtime-download">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>`
                : `<button type="button" class="btn sm primary" data-action="install-runtime" data-id="${esc(recNrId)}" ${anyRtDownloading ? 'disabled' : ''}>${lang === 'en' ? 'Install DLSS 5' : 'Instalar DLSS 5'}</button>`
              : ''
          }
        </div>
      </div>
      `
      }

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${esc(t(lang, 'home.fg'))}
            ${(() => {
              const cap = fgCapInfo(s, lang)
              if (!cap.reason) return ''
              const fgNum = parseInt(fg, 10) || 0
              const clamped = fgNum > cap.maxMult
              return `<span class="pill ${clamped ? 'warn' : 'info'}">${esc(cap.reason)}</span>`
            })()}
          </div>
          <div class="setting-desc">${esc(t(lang, 'home.fgDesc'))}</div>
          ${renderInlineDepAlerts(s, missingDeps, 'fg', lang)}
          ${renderAnrInlineNote(s, lang)}
        </div>
        <div class="setting-ctrl">
          ${(() => {
            const cap = fgCapInfo(s, lang)
            const fgNum = parseInt(fg, 10) || 0
            const shownFg = fgNum > cap.maxMult ? `${cap.maxMult}x` : fg
            return segButtons(
              'setting-frame_generation',
              shownFg,
              FG_MODES.map((m) => {
                const mNum = parseInt(m, 10) || 0
                const blocked = mNum > cap.maxMult
                return {
                  value: m,
                  label: m === 'default' ? 'Auto' : m.toUpperCase(),
                  title: blocked ? (cap.reason ?? undefined) : undefined,
                }
              }),
            )
          })()}
          ${renderFgGeneratorButtons(s, fgGen, lang)}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${esc(t(lang, 'home.fpsCap'))}
            <span class="pill ${fpsCap === '60' || fpsCap === '90' || fpsCap === '120' ? 'ok' : 'warn'}">${lang === 'en' ? 'Cap' : 'Limite'}: ${fpsCap === 'default' ? '30' : esc(fpsCap)} FPS</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? '<strong>Console (30)</strong> keeps the default Xbox 30 FPS cap. Choose <strong>60 / 90 / 120</strong> for high-refresh PC play (live-synced with F10).'
              : '<strong>Console (30)</strong> mantém a trava padrão do Xbox (30 FPS). Escolha <strong>60 / 90 / 120</strong> para jogar com alto FPS no PC (sincroniza com o F10).'
          }</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons(
            'setting-frame_rate',
            fpsCap,
            FPS_CAPS.map((f) => ({ value: f, label: f === 'default' ? 'Console (30)' : f })),
          )}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'reMono Optimizations · ReBAR Direct Slab' : 'reMono Otimizações · ReBAR Direct Slab'}
            ${(() => {
              const rb = rebarDirectActive(s)
              const counts = countEnabledRemonoOpts(s)
              const optCls = counts.on === counts.total ? 'ok' : counts.on > 0 ? 'info' : 'warn'
              const optPill = `<span class="pill ${optCls}">${
                lang === 'en' ? `Engine Opts: ${counts.on}/${counts.total} ON` : `Otimizações: ${counts.on}/${counts.total} ON`
              }</span>`
              const biosPill =
                hw && !hw.supportsRebar
                  ? `<span class="pill">${lang === 'en' ? 'GPU without ReBAR' : 'GPU sem ReBAR'}</span>`
                  : rb.biosEnabled === true
                    ? `<span class="pill ok">BIOS ReBAR ON${rb.barGb ? ` · ${rb.barGb} GB` : ''}</span>`
                    : rb.biosEnabled === false
                      ? `<span class="pill warn">BIOS ReBAR OFF</span>`
                      : ''
              const rebarCls = rb.active ? 'ok' : rb.requested && rb.biosEnabled === false ? 'warn' : ''
              const rebarLbl = rb.active
                ? lang === 'en'
                  ? `ReBAR: ON (${rb.mode === 'auto' ? 'Auto' : 'Forced'})`
                  : `ReBAR: ON (${rb.mode === 'auto' ? 'Auto' : 'Forçado'})`
                : rb.requested && rb.biosEnabled === false
                  ? lang === 'en'
                    ? 'ReBAR: Waiting BIOS'
                    : 'ReBAR: Aguardando BIOS'
                  : rb.mode === 'auto'
                    ? lang === 'en'
                      ? 'ReBAR: Auto (Off)'
                      : 'ReBAR: Auto (Off)'
                    : lang === 'en'
                      ? 'ReBAR: Off (Manual)'
                      : 'ReBAR: Off (Manual)'
              return `${optPill}<span class="pill ${rebarCls}">${rebarLbl}</span>${biosPill}`
            })()}
          </div>
          <div class="setting-desc">${
            hw && !hw.supportsRebar
              ? lang === 'en'
                ? 'Resizable BAR is only supported on NVIDIA RTX 3000+, AMD RX 6000+, and Intel Arc GPUs. Direct Slab stays OFF automatically on this GPU.'
                : 'Resizable BAR existe apenas em placas NVIDIA RTX 3000+, AMD RX 6000+ e Intel Arc. O Direct Slab fica desligado automaticamente nesta GPU.'
              : rebarDirectActive(s).biosEnabled === false
                ? lang === 'en'
                  ? 'Resizable BAR is OFF in your motherboard BIOS (256 MB BAR). Enable "Above 4G Decoding" + "Resizable BAR" in BIOS on 12 GB+ GPUs to unlock Direct Slab acceleration.'
                  : 'Resizable BAR está DESLIGADO na BIOS (BAR 256 MB). Em GPUs de 12 GB+, ative "Above 4G Decoding" + "Resizable BAR" na BIOS para liberar a aceleração Direct Slab.'
                : !rebarDirectActive(s).recommended
                  ? lang === 'en'
                    ? 'On GPUs with less than 12 GB VRAM, ReBAR Direct Slab offers no benefit and stays OFF automatically in Auto mode to protect VRAM headroom.'
                    : 'Em GPUs com menos de 12 GB de VRAM, o ReBAR Direct Slab não traz benefício e fica desligado automaticamente no modo Auto para proteger a folga de VRAM.'
                  : lang === 'en'
                    ? 'Writes GPU buffers directly over Resizable BAR (16 MiB slab pool) for higher FPS, lower CPU load, and lower VRAM usage on 12 GB+ GPUs. Falls back safely if ReBAR is unavailable.'
                    : 'Escreve buffers direto na VRAM via Resizable BAR (pool slab de 16 MiB) para mais FPS, menos uso de CPU e menos VRAM em GPUs de 12 GB+. Faz fallback seguro caso o PC não tenha ReBAR.'
          }</div>
          ${renderRebarLowVramWarning(s, lang)}
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-rebar-direct', rebarDirectActive(s).mode, [
            { value: 'auto', label: 'Auto' },
            { value: 'on', label: 'On' },
            { value: 'off', label: 'Off' },
          ])}
          <button type="button" class="btn sm" data-action="goto-remono-opts">${lang === 'en' ? 'All Optimizations →' : 'Todas Otimizações →'}</button>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${esc(t(lang, 'home.ramPreload'))}
            <span class="pill info">${lang === 'en' ? 'Recommended' : 'Recomendado'}: ${esc(formatPreloadLabel(preloadRec, lang))}</span>
            ${
              preloadSelected === 'off'
                ? `<span class="pill warn">${
                    lang === 'en'
                      ? 'Off causes world-entry stalls & pop-in — Essential recommended'
                      : 'Desligado causa travadas/pop-in ao entrar — use Essenciais'
                  }</span>`
                : hw?.totalRamBytes &&
                    hw.totalRamBytes / 1073741824 <= 16.5 &&
                    (preloadSelected === 'auto' || preloadSelected === 'all')
                  ? `<span class="pill warn">${
                      lang === 'en'
                        ? '16 GB RAM: Essential recommended (~200 MB)'
                        : '16 GB RAM: recomendado Essenciais (~200 MB)'
                    }</span>`
                  : ''
            }
          </div>
          <div class="setting-desc">
            ${esc(t(lang, 'home.ramPreloadDesc'))}
            ${preloadInfo ? ` <strong>(${esc(lang === 'en' ? preloadInfo.hintEn : preloadInfo.hintPt)})</strong>` : ''}
          </div>
        </div>
        <div class="setting-ctrl">
          ${segButtons(
            'launch-preload',
            preloadSelected,
            PRELOAD_MODES.map((p) => ({ value: p.id, label: lang === 'en' ? p.labelEn : p.labelPt })),
          )}
        </div>
      </div>

      ${
        isAdvanced(s) || cfg.launch.lazyPipelines
          ? `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'Quick Start Mode (Lazy Pipelines)' : 'Modo Rápido (Lazy Pipelines)'}
            <span class="pill ${cfg.launch.lazyPipelines ? 'warn' : 'ok'}">${
              cfg.launch.lazyPipelines
                ? lang === 'en'
                  ? 'Active (compiles in-game)'
                  : 'Ativo (compila jogando)'
                : lang === 'en'
                  ? 'Off (Recommended)'
                  : 'Desligado (Recomendado)'
            }</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Legacy fallback to skip initial loading. With <strong>Ultra-Fast (~10k)</strong> or <strong>Recommended</strong> shaders compiled, keep <strong>Off</strong> to avoid driving stutters and unloaded areas.'
              : 'Fallback legado para pular o carregamento inicial. Com os shaders <strong>Ultra-Rápido (~10k)</strong> ou <strong>Recomendado</strong> compilados, deixe <strong>Desligado</strong> para evitar travamentos e áreas sem carregar ao dirigir rápido.'
          }</div>
        </div>
        <div class="setting-ctrl">
          ${toggleBtn('launch-toggle', cfg.launch.lazyPipelines, 'lazyPipelines')}
        </div>
      </div>
      `
          : ''
      }

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${esc(t(lang, 'home.f9Hud'))}</div>
          <div class="setting-desc">${lang === 'en' ? 'F9 cycles through the views. Every view from Compact up names what limits your frame rate, with a short tip. Summary adds memory budgets and pipelines, Detailed adds individual memory pools, and Advanced adds your processor, card sensors and PC memory.' : 'F9 alterna entre os modos. Do Compacto em diante, o HUD mostra o que limita seus quadros, com uma dica curta. Resumo inclui os orçamentos de memória e os pipelines, Detalhado inclui o uso por objeto e Avançado inclui processador, sensores da placa e memória do PC.'}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-perf-mode', cfg.launch.perfOverlayMode === 'mini-reMono' ? 'mini-remono' : cfg.launch.perfOverlayMode, [
            { value: 'off', label: 'Off' },
            { value: 'mini-larp', label: 'Mini' },
            { value: 'mini-remono', label: lang === 'en' ? 'Compact' : 'Compacto' },
            { value: 'summary', label: lang === 'en' ? 'Summary' : 'Resumo' },
            { value: 'full', label: lang === 'en' ? 'Detailed' : 'Detalhado' },
            { value: 'advanced', label: lang === 'en' ? 'Advanced' : 'Avançado' },
          ])}
          ${segButtons('launch-perf-corner', cfg.launch.perfOverlayCorner, [
            { value: 'left', label: lang === 'en' ? 'Left' : 'Esq.' },
            { value: 'right', label: lang === 'en' ? 'Right' : 'Dir.' },
          ])}
          ${segButtons('launch-perf-mem-unit', cfg.launch.perfMemUnit || 'gb', [
            { value: 'gb', label: 'GB' },
            { value: 'mb', label: 'MB' },
          ])}
          ${segButtons('launch-perf-graph-style', cfg.launch.perfGraphStyle || 'equalizer', [
            { value: 'equalizer', label: lang === 'en' ? 'Equalizer' : 'Equalizador' },
            { value: 'sparkline', label: 'Sparkline' },
          ])}
        </div>
      </div>

      ${
        isAdvanced(s)
          ? `
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'Process Priority (Windows)' : 'Prioridade do Processo (Windows)'}
            ${
              (cfg.launch.processPriority || 'normal') !== 'normal' && fg !== 'off' && fg !== 'default'
                ? `<span class="pill warn">${lang === 'en' ? 'May hurt Frame Generation' : 'Pode prejudicar o Frame Generation'}</span>`
                : ''
            }
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Keep <strong>Normal</strong> when using Frame Generation (DLSS/FSR/XeSS), audio capture, or Parsec — raising priority can starve the GPU/FG pacing thread and cause micro-stutters.'
              : 'Mantenha em <strong>Normal</strong> ao usar Frame Generation (DLSS/FSR/XeSS), áudio ou Parsec — elevar a prioridade pode competir com a thread de Frame Gen e causar engasgos.'
          }</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-priority', cfg.launch.processPriority || 'normal', [
            { value: 'normal', label: lang === 'en' ? 'Normal (Default)' : 'Normal (Padrão)' },
            { value: 'above-normal', label: lang === 'en' ? 'Above Normal' : 'Acima do Normal' },
            { value: 'high', label: lang === 'en' ? 'High' : 'Alta' },
          ])}
        </div>
      </div>
      `
          : ''
      }
    </div>
  `
}

function renderShadersTab(s: AppState): string {
  const lang = getLang(s)
  const adv = isAdvanced(s)
  const sc = s.shaderCache
  const prog = s.shaderProgress
  const compiling = Boolean(prog?.active)
  const pct = prog && prog.total > 0 ? Math.min(100, Math.round((prog.done / prog.total) * 100)) : 0

  const tiers: { id: ShaderTier; shortName: string; title: string; count: string; desc: string }[] = [
    {
      id: 'essential',
      shortName: lang === 'en' ? 'Ultra-Fast (~6k)' : 'Ultra-Rápido (~6k)',
      title: lang === 'en' ? 'Ultra-Fast (~6k · Default)' : 'Ultra-Rápido (~6k · Padrão)',
      count: adv
        ? lang === 'en'
          ? 'Essential ~6k · 1st time ~3–7 min'
          : 'Essenciais ~6k · 1ª vez ~3–7 min'
        : lang === 'en'
          ? 'First time: ~3–7 min · Instant Boot'
          : '1ª vez: ~3 a 7 min · Início Rápido',
      desc:
        lang === 'en'
          ? 'Compiles compute, prologue, and core open-world pipelines (~6k) upfront — fastest first boot! Remaining map pipelines compile asynchronously in the background without stalling FPS.'
          : 'Compila antes de jogar compute, prólogo e cidade principal (~6k) — início mais rápido! O restante compila de forma assíncrona em segundo plano sem travar o jogo.',
    },
    {
      id: 'recommended',
      shortName: lang === 'en' ? 'Recommended' : 'Recomendado',
      title: lang === 'en' ? 'Recommended (Balanced)' : 'Recomendado (Equilibrado)',
      count: adv ? (lang === 'en' ? 'Phases 1-6' : 'Fases 1-6') : lang === 'en' ? 'Best Balance · Smooth City' : 'Melhor Equilíbrio · Cidade Lisa',
      desc:
        lang === 'en'
          ? 'Pre-builds most city districts, vehicles, lights, and shadows upfront for smooth high-speed driving.'
          : adv
            ? 'Inclui base, quads, padrões Mesh/Vertex + Pixel e SGD5 previstos, sem atrasar o boot.'
            : 'Prepara a maior parte dos cenários, carros, luzes e sombras antes de jogar. Ideal para dirigir rápido sem engasgos.',
    },
    {
      id: 'complete',
      shortName: lang === 'en' ? 'Complete' : 'Completo',
      title: lang === 'en' ? 'Complete (Max Smoothness)' : 'Completo (Máxima Fluidez)',
      count: adv
        ? lang === 'en'
          ? 'Phases 1-10 · Several hours (optional)'
          : 'Fases 1-10 · Várias horas (opcional)'
        : lang === 'en'
          ? 'Full Map · Takes several hours'
          : 'Mapa Inteiro · Leva várias horas',
      desc:
        lang === 'en'
          ? 'Optional deep pass (~6.8M predicted combos — takes several hours). Only needed if you want to pre-build every rare shader overnight; Ultra-Fast or Recommended is enough to play.'
          : adv
            ? 'Opcional (~6,8 milhões de combinações previstas — pode levar várias horas). Use apenas se quiser deixar rodando de madrugada; Ultra-Rápido ou Recomendado já bastam para jogar.'
            : 'Opcional e demorado (pode levar várias horas). Só use se quiser deixar compilando de madrugada; o nível Ultra-Rápido ou Recomendado já deixa o jogo pronto.',
    },
  ]

  const u = s.updateInfo
  const up = s.updateProgress
  const threadsList = threadOptions(s.hardware?.logicalCores ?? 16)
  const indet = Boolean(prog?.active && (prog.total === 0 || prog.stage === 'finalizing'))
  const vr = s.verifyReport
  const selectedTierObj = tiers.find((x) => x.id === s.shaderTier) ?? tiers[0]
  const needInitial = sc != null && !sc.hasMinimumShaders
  const actionBannerNeeds = needInitial || Boolean(sc?.cacheOutdated)
  const appVer = s.boot?.appVersion ?? '1.2.1'
  const countingNow = Boolean(sc && sc.hasMinimumShaders && !sc.statsExact)

  const actionTitle = compiling
    ? lang === 'en'
      ? 'Compiling shaders...'
      : 'Compilação em andamento...'
    : needInitial
      ? lang === 'en'
        ? 'Initial shader compilation required'
        : 'Compilação inicial obrigatória'
      : sc?.cacheOutdated
        ? lang === 'en'
          ? 'Shader cache update recommended'
          : 'Atualização do cache recomendada'
        : lang === 'en'
          ? 'Shader cache ready'
          : 'Cache pronto para jogar'

  const actionDesc = sc?.cacheOutdated
    ? esc(
        outdatedReasonText(sc.outdatedReason, lang) ??
          (lang === 'en'
            ? 'GPU driver or reMono version changed — compatible files are reused automatically.'
            : 'Driver da GPU ou versão do reMono atualizados — arquivos compatíveis são reaproveitados automaticamente.'),
      )
    : needInitial
      ? lang === 'en'
        ? 'Pick a level below and click Start Compilation. The Play button unlocks automatically once complete.'
        : 'Escolha o nível abaixo e clique no botão ao lado. O botão Jogar libera automaticamente ao concluir.'
      : sc?.checkpoint && !compiling
        ? lang === 'en'
          ? `Last run: <strong>${esc(formatShaderTierLabel(sc.checkpoint.tier, lang))}</strong> (${fmtNum(sc.checkpoint.done)} / ${fmtNum(sc.checkpoint.total)} · ${sc.checkpoint.completed ? 'Completed' : 'Paused'}). Existing files are skipped automatically.`
          : `Último preparo: <strong>${esc(formatShaderTierLabel(sc.checkpoint.tier, lang))}</strong> (${fmtNum(sc.checkpoint.done)} / ${fmtNum(sc.checkpoint.total)} · ${sc.checkpoint.completed ? 'Concluído' : 'Pausado'}). Arquivos já prontos são pulados automaticamente.`
        : lang === 'en'
          ? 'Select a level below to expand your cache anytime. Existing compiled files are skipped automatically.'
          : 'Escolha um nível abaixo para expandir o cache quando quiser. Arquivos já prontos são pulados automaticamente.'

  const compileBtnLabel = sc?.cacheOutdated
    ? lang === 'en'
      ? `Update & Clean · ${selectedTierObj.shortName}`
      : `Atualizar e Limpar · ${selectedTierObj.shortName}`
    : lang === 'en'
      ? `Compile · ${selectedTierObj.shortName}`
      : `Compilar · ${selectedTierObj.shortName}`

  const outdatedModePill = sc?.cacheOutdated
    ? sc.cacheNeedsRetranslate
      ? `<span class="pill warn">${lang === 'en' ? 'Clean & Retranslate' : 'Limpeza + Retradução'}</span>`
      : `<span class="pill info">${lang === 'en' ? 'Fast GPU-only update' : 'Atualização rápida · só GPU'}</span>`
    : ''

  const updateTitle = s.checkingUpdate && !u
    ? lang === 'en'
      ? 'Checking GitHub releases...'
      : 'Consultando releases no GitHub...'
    : !u
      ? s.updateCheckError
        ? lang === 'en'
          ? 'Could not reach GitHub right now'
          : 'Não foi possível consultar o GitHub agora'
        : lang === 'en'
          ? 'Waiting for GitHub check'
          : 'Aguardando consulta ao GitHub'
      : !u.hasPublishedRelease
        ? lang === 'en'
          ? 'No GitHub release published yet'
          : 'Nenhuma release publicada no GitHub ainda'
        : esc(u.releaseName)

  const updateBadge = s.checkingUpdate && !u
    ? `<span class="pill info">${lang === 'en' ? 'Checking...' : 'Verificando...'}</span>`
    : u?.hasPublishedRelease
      ? `<span class="pill ${u.updateAvailable ? 'ok' : 'info'}">GitHub: v${esc(u.latestVersion)}${u.isPrerelease ? ' · Pre-release' : ''}</span>`
      : u
        ? `<span class="pill">${lang === 'en' ? 'No releases' : 'Sem releases'}</span>`
        : s.updateCheckError
          ? `<span class="pill warn">Offline</span>`
          : ''

  const updatePkgInfo = u?.assetName
    ? `${
        u.assetKind === 'update'
          ? lang === 'en'
            ? 'Update package'
            : 'Pacote Update'
          : lang === 'en'
            ? 'Full package'
            : 'Pacote Full'
      }: ${u.assetName}${u.assetSize ? ` (${fmtBytes(u.assetSize)})` : ''}`
    : ''
  const updateSub = u?.updateAvailable
    ? lang === 'en'
      ? `New version available with SHA-256 verification.${updatePkgInfo ? ` ${updatePkgInfo}` : ''}`
      : `Nova versão pronta para download verificado por SHA-256.${updatePkgInfo ? ` ${updatePkgInfo}` : ''}`
    : u?.hasPublishedRelease
      ? lang === 'en'
        ? 'Your local build is up to date with the latest published release.'
        : 'Sua build local já está igual ou mais recente que a última release publicada.'
      : s.updateCheckError
        ? lang === 'en'
          ? `Automatic check failed (${esc(s.updateCheckError)}) — click Check Updates to retry or download manually on GitHub.`
          : `Falha ao verificar atualizações (${esc(s.updateCheckError)}) — clique em Verificar Atualizações para tentar novamente ou baixe no GitHub.`
        : lang === 'en'
          ? 'Checked automatically on startup. You can also check manually or point to a custom fork below.'
          : 'Verificado automaticamente ao abrir o launcher. Você também pode checar manualmente ou trocar o repositório abaixo.'

  const updatePct = up?.total && up.total > 0 ? Math.min(100, Math.round((up.bytes / up.total) * 100)) : null
  const updateCardHtml = (highlighted: boolean) => `
    <div class="card ${highlighted ? 'update-highlight' : ''}">
      <div class="card-title">
        <span>${esc(t(lang, 'shaders.updatesTitle'))}</span>
        <div style="display:flex;align-items:center;gap:6px">
          <span class="pill info">${lang === 'en' ? 'Installed' : 'Instalada'}: v${esc(appVer)}</span>
          ${u?.updateAvailable ? `<span class="pill ok">SHA-256</span>` : ''}
        </div>
      </div>
      <div style="display:flex;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap">
        <div style="min-width:0;flex:1">
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-weight:700">
            <span>${updateTitle}</span>
            ${updateBadge}
          </div>
          <div style="font-size:12px;color:var(--fg-muted);margin-top:3px">${updateSub}</div>
        </div>
        <div style="display:flex;gap:8px;flex-shrink:0">
          <button type="button" class="btn" data-action="check-update" ${s.checkingUpdate ? 'disabled' : ''}>${s.checkingUpdate ? (lang === 'en' ? 'Checking...' : 'Consultando...') : esc(t(lang, 'shaders.checkUpdate'))}</button>
          ${
            u?.updateAvailable
              ? `<button type="button" class="btn primary" data-action="install-update" ${up && up.stage !== 'error' && up.stage !== 'done' ? 'disabled' : ''}>${esc(t(lang, 'shaders.installUpdate'))}</button>`
              : ''
          }
        </div>
      </div>
      ${
        up && up.stage !== 'done'
          ? `
        <div class="update-prog-box" data-update-prog-box>
          <div class="update-prog-head">
            <span data-update-prog-msg>${esc(translateUpdateMessage(up.message, lang))}</span>
            <span class="rt-dl-pct" data-update-prog-pct>${updatePct != null ? `${updatePct}%` : '...'}</span>
          </div>
          <div class="progress-track" style="margin-top:6px"><div class="progress-fill ${updatePct == null ? 'indeterminate' : ''}" data-update-prog-fill style="width:${updatePct ?? 100}%"></div></div>
          <div class="update-prog-meta" data-update-prog-meta>${up.total ? `${fmtBytes(up.bytes)} / ${fmtBytes(up.total)}` : up.bytes ? fmtBytes(up.bytes) : ''}</div>
        </div>
      `
          : ''
      }
      ${
        u?.componentUpdates && u.componentUpdates.length > 0
          ? `
        <div style="margin-top:12px;border-top:1px solid var(--border);padding-top:10px">
          <div style="font-size:11.5px;font-weight:700;color:var(--fg-muted);text-transform:uppercase;letter-spacing:.04em;margin-bottom:6px">
            ${lang === 'en' ? 'Modular Components (manifest.json)' : 'Componentes Modulares (manifest.json)'}${u.scope ? ` · ${esc(u.scope)}` : ''}
          </div>
          ${u.componentUpdates
            .map((c) => {
              const label =
                c.id === 'modern'
                  ? 'reMono Modern'
                  : c.id === 'legacy'
                    ? lang === 'en'
                      ? 'reMono Legacy'
                      : 'reMono Legado'
                    : 'reMono Launcher'
              const busy = s.installingComponent === c.id
              return `
            <div class="setting-row">
              <div class="setting-info">
                <div class="setting-label">
                  ${esc(label)}
                  <span class="pill ${c.updateAvailable ? 'warn' : c.installed ? 'ok' : ''}">${
                    c.installed
                      ? c.updateAvailable
                        ? `v${esc(c.installedVersion ?? '?')} → v${esc(c.latestVersion)}`
                        : `v${esc(c.installedVersion ?? c.latestVersion)} ✓`
                      : lang === 'en'
                        ? `Install v${esc(c.latestVersion)}`
                        : `Instalar v${esc(c.latestVersion)}`
                  }</span>
                </div>
                <div class="setting-desc">${esc(c.assetName)} · ${fmtBytes(c.assetSize)}${!c.requiresRestart ? (lang === 'en' ? ' · No restart required' : ' · Sem reiniciar o Launcher') : ''}</div>
              </div>
              <div class="setting-ctrl">
                ${
                  c.updateAvailable || !c.installed
                    ? `<button type="button" class="btn sm primary" data-action="install-update-component" data-component="${esc(c.id)}" ${busy || Boolean(s.installingComponent) ? 'disabled' : ''}>${
                        busy
                          ? lang === 'en'
                            ? 'Updating...'
                            : 'Atualizando...'
                          : c.installed
                            ? lang === 'en'
                              ? `Update ${label}`
                              : `Atualizar ${label}`
                            : lang === 'en'
                              ? `Install ${label}`
                              : `Instalar ${label}`
                      }</button>`
                    : `<span class="pill ok">${lang === 'en' ? 'Up to date' : 'Atualizado'}</span>`
                }
              </div>
            </div>`
            })
            .join('')}
        </div>
      `
          : ''
      }
      <div class="mod-repo-bar" style="margin-top:12px">
        <span style="font-size:11.5px;color:var(--fg-muted);font-weight:700">${lang === 'en' ? 'Git Repository / Fork:' : 'Repositório / Fork Git:'}</span>
        <input type="text" class="mono" id="remono-git-url-input" value="${esc(s.config?.community.gitUrl ?? '')}" placeholder="https://github.com/Vednix/reMono">
        <button type="button" class="btn sm" data-action="save-remono-repo">${lang === 'en' ? 'Save' : 'Salvar'}</button>
        ${
          s.config?.community.gitUrl && s.config.community.gitUrl !== 'https://github.com/Vednix/reMono'
            ? `<button type="button" class="btn sm warn" data-action="reset-remono-repo">${lang === 'en' ? 'Reset Default' : 'Padrão'}</button>`
            : ''
        }
      </div>
      <div style="margin-top:12px;border-top:1px solid var(--border);padding-top:2px">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Include Beta Updates (Pre-releases)' : 'Receber Atualizações Beta (Pre-releases)'}
              <span class="pill ${s.config?.launch.includePrereleases ? 'warn' : ''}">${
                s.config?.launch.includePrereleases
                  ? lang === 'en'
                    ? 'Beta Channel'
                    : 'Canal Beta'
                  : lang === 'en'
                    ? 'Stable Only (Default)'
                    : 'Somente Estáveis (Padrão)'
              }</span>
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'By default, reMono only notifies about stable releases. Enable this option to test beta pre-release builds early.'
                : 'Por padrão, o launcher busca apenas versões estáveis. Ative esta opção se quiser receber versões beta (pre-releases) antecipadamente.'
            }</div>
          </div>
          <div class="setting-ctrl">${toggleBtn('toggle-prereleases', Boolean(s.config?.launch.includePrereleases), 'includePrereleases')}</div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Switch / Rollback Version' : 'Trocar / Voltar Versão (Downgrade)'}
              <span class="pill info">SHA-256</span>
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Install or roll back to any compatible GitHub release in 1 click (keeps saves, settings, and shader cache; cleans incompatible shader subfolders automatically).'
                : 'Instale ou volte para qualquer versão compatível do GitHub em 1 clique (preserva saves, configs e cache de shaders; limpa arquivos extras incompatíveis automaticamente).'
            }</div>
          </div>
          <div class="setting-ctrl" style="gap:6px;flex-wrap:wrap">
            ${
              s.releasesList == null
                ? `<button type="button" class="btn sm" data-action="load-releases" ${s.loadingReleases ? 'disabled' : ''}>${
                    s.loadingReleases
                      ? lang === 'en'
                        ? 'Loading...'
                        : 'Carregando...'
                      : lang === 'en'
                        ? 'Load Available Versions'
                        : 'Carregar Versões'
                  }</button>`
                : s.releasesList.filter((r) => r.installable).length === 0
                  ? `<span class="pill">${lang === 'en' ? 'No installable releases' : 'Nenhuma versão instalável'}</span>`
                  : `
                  <select data-action="select-release-tag" style="max-width:240px">
                    ${s.releasesList
                      .filter((r) => r.installable)
                      .map(
                        (r) =>
                          `<option value="${esc(r.tag)}" ${s.selectedReleaseTag === r.tag ? 'selected' : ''}>${esc(r.tag)}${
                            r.isCurrent ? (lang === 'en' ? ' (Installed)' : ' (Instalada)') : ''
                          }${r.prerelease ? ' · Beta' : ''}${r.assetSize ? ` · ${fmtBytes(r.assetSize)}` : ''}</option>`,
                      )
                      .join('')}
                  </select>
                  <button type="button" class="btn sm warn" data-action="install-release-tag" ${
                    !s.selectedReleaseTag ||
                    Boolean(s.installingReleaseTag) ||
                    Boolean(up && up.stage !== 'error' && up.stage !== 'done')
                      ? 'disabled'
                      : ''
                  }>${
                    s.installingReleaseTag
                      ? lang === 'en'
                        ? 'Installing...'
                        : 'Instalando...'
                      : lang === 'en'
                        ? 'Install Version'
                        : 'Instalar Versão'
                  }</button>
                `
            }
          </div>
        </div>
      </div>
      ${u?.notes ? `<div class="release-notes-md">${renderReleaseNotesHtml(u.notes)}</div>` : ''}
    </div>
  `

  return `
    <div class="page-header">
      <div>
        <h1>${esc(t(lang, 'shaders.title'))}</h1>
        <p>${adv ? esc(t(lang, 'shaders.subtitle')) : lang === 'en' ? 'Prepare shaders for your GPU once to eliminate in-game stutters.' : 'Prepare os gráficos do jogo para a sua placa de vídeo uma única vez e jogue sem engasgos.'}</p>
      </div>
      <div class="header-actions">
        <button type="button" class="btn sm" data-action="refresh-shaders">${esc(t(lang, 'shaders.refresh'))}</button>
        <button type="button" class="btn sm" data-action="show-faq">FAQ</button>
      </div>
    </div>

    ${
      u?.updateAvailable
        ? `<div class="fluid-update-slot ${s.updateBannerRevealed ? 'open' : ''}" id="fluid-update-slot"><div class="fluid-update-inner">${updateCardHtml(true)}</div></div>`
        : ''
    }

    ${(() => {
      const inv = s.engines
      const mode = s.config?.launch.engineMode || 'auto'
      const eff = inv?.effective ?? 'legacy'
      const modVerLabel = inv?.modern.version ? `v${inv.modern.version}` : 'v2.0.0'
      const legVerLabel = inv?.legacy.version ? `v${inv.legacy.version}` : 'v1.3.9'
      return `
      <div class="card" style="margin-bottom:14px">
        <div class="card-title">
          <span>${lang === 'en' ? `Dual-Engine Selection (Modern ${esc(modVerLabel)} / Legacy ${esc(legVerLabel)})` : `Seleção de Motor (Modern ${esc(modVerLabel)} / Legado ${esc(legVerLabel)})`}</span>
          <div style="display:flex;gap:6px;flex-wrap:wrap">
            <button type="button" class="btn sm ${mode === 'auto' ? 'primary' : ''}" data-action="set-engine-mode" data-value="auto" ${compiling ? 'disabled' : ''}>${lang === 'en' ? 'Auto (GPU)' : 'Automático (GPU)'}</button>
            <button type="button" class="btn sm ${mode === 'modern' ? 'primary' : ''}" data-action="set-engine-mode" data-value="modern" ${compiling || (inv && !inv.modern.installed) ? 'disabled' : ''}>Modern (${esc(modVerLabel)})</button>
            <button type="button" class="btn sm ${mode === 'legacy' ? 'primary' : ''}" data-action="set-engine-mode" data-value="legacy" ${compiling || (inv && !inv.legacy.installed) ? 'disabled' : ''}>${lang === 'en' ? 'Legacy' : 'Legado'} (${esc(legVerLabel)})</button>
          </div>
        </div>
        <div style="font-size:12.5px;color:var(--fg-muted);margin-bottom:10px">${esc(lang === 'en' ? (inv?.reasonEn ?? 'Automatic GPU selection active.') : (inv?.reasonPt ?? 'Seleção automática por GPU ativa.'))}</div>
        ${
          s.hardware && s.hardware.gpus.length >= 2
            ? `
          <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;margin-bottom:10px;padding:8px 10px;border-radius:8px;background:var(--surface);border:1px solid var(--border)">
            <div style="font-size:12.5px"><strong>${lang === 'en' ? 'Target GPU (Multi-GPU):' : 'GPU de referência (Multi-GPU):'}</strong> <span style="color:var(--fg-muted)">${esc(s.hardware.gpu ?? '')}</span></div>
            ${renderGpuAdapterSelect(s, lang)}
          </div>
        `
            : ''
        }
        ${renderModernUnsupportedBanner(s, lang)}
        <div class="hw-grid" style="grid-template-columns:repeat(auto-fit,minmax(260px,1fr));margin-bottom:0">
          <div class="hw-chip" style="${eff === 'modern' ? 'border-left:3px solid #38bdf8' : ''}">
            <div class="k">reMono Modern (${lang === 'en' ? 'Native D3D12' : 'Nativo D3D12'}) · ${eff === 'modern' ? (lang === 'en' ? 'ACTIVE' : 'ATIVO') : (inv?.modern.installed ? (lang === 'en' ? 'Installed' : 'Instalado') : (lang === 'en' ? 'Not installed' : 'Não instalado'))}</div>
            <div class="v">${inv?.modern.installed ? `v${esc(inv.modern.version ?? '2.0.0')}` : (lang === 'en' ? 'Optional download' : 'Download sob demanda')}</div>
            <div class="s">engines\\modern\\ · cache-modern\\ (${s.shaderCache?.engine === 'modern' && s.shaderCache.modernPackReady ? `render.pack OK · ${fmtBytes(s.shaderCache.modernPackBytes ?? 0)}` : 'render.pack'})</div>
          </div>
          <div class="hw-chip" style="${eff === 'legacy' ? 'border-left:3px solid #38bdf8' : ''}">
            <div class="k">reMono ${lang === 'en' ? 'Legacy' : 'Legado'} (D3D12.X + mesh_emu) · ${eff === 'legacy' ? (lang === 'en' ? 'ACTIVE' : 'ATIVO') : (inv?.legacy.installed ? (lang === 'en' ? 'Installed' : 'Instalado') : (lang === 'en' ? 'Not installed' : 'Não instalado'))}</div>
            <div class="v">${inv?.legacy.installed ? `v${esc(inv.legacy.version ?? appVer)}` : (lang === 'en' ? 'Not installed' : 'Não instalado')}</div>
            <div class="s">engines\\legacy\\ · cache-legacy\\ (GTX 10 / RX 5000 / Tier-1)</div>
          </div>
        </div>
      </div>
      `
    })()}

    <div class="shader-action-bar ${actionBannerNeeds || !s.config?.paths.gameDir ? 'needs-action' : ''}">
      <div class="shader-action-top">
        <div style="min-width:0;flex:1">
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <strong style="font-size:15px">${
              !s.config?.paths.gameDir
                ? (lang === 'en' ? 'Game folder not selected yet' : 'Pasta do jogo ainda não selecionada')
                : actionTitle
            }</strong>
            ${!compiling ? outdatedModePill : ''}
          </div>
          <div style="font-size:12.5px;color:var(--fg-muted);margin-top:4px">${
            !s.config?.paths.gameDir
              ? (lang === 'en'
                  ? 'Select the folder containing <code>MicrosoftGame.config</code> first so reMono can read <code>shaders.rpf</code> and compile shaders.'
                  : 'Selecione primeiro a pasta onde está o arquivo <code>MicrosoftGame.config</code> para o reMono localizar <code>shaders.rpf</code> e compilar os shaders.')
              : actionDesc
          }</div>
        </div>
        <div style="display:flex;gap:8px;flex-shrink:0">
          ${
            !s.config?.paths.gameDir
              ? `<button type="button" class="btn primary play-cta" data-action="browse-path" data-key="gameDir" data-dir="1">${lang === 'en' ? 'Select Game Folder' : 'Selecionar Pasta do Jogo'}</button>`
              : compiling
                ? `<button type="button" class="btn danger play-cta" data-action="stop-shaders">${esc(t(lang, 'shaders.pauseCompile'))}</button>`
                : `<button type="button" class="btn primary play-cta" data-action="start-shaders">${esc(compileBtnLabel)}</button>`
          }
        </div>
      </div>

      ${
        prog
          ? `
        <div id="shader-prog-box" style="margin-top:14px;padding-top:12px;border-top:1px solid var(--border)">
          <div style="display:flex;justify-content:space-between;font-weight:700;font-size:13px">
            <span id="shader-prog-title">${esc(progressTitle(prog, lang))}</span>
            <span id="shader-prog-pct" style="font-family:var(--font-mono);color:var(--accent)">${
              prog.stage === 'finalizing'
                ? lang === 'en'
                  ? 'Saving...'
                  : 'Salvando...'
                : indet
                  ? lang === 'en'
                    ? 'Reading...'
                    : 'Lendo...'
                  : `${pct}%`
            }</span>
          </div>
          <div class="progress-track"><div id="shader-prog-fill" class="progress-fill ${indet ? 'indeterminate' : ''}" style="width:${prog.stage === 'finalizing' ? 100 : pct}%"></div></div>
          <div class="progress-meta" id="shader-prog-meta">${progressMeta(prog, lang, adv)}</div>
          <div id="shader-prog-error" style="margin-top:8px;color:var(--danger);font-size:12.5px;display:${prog.error ? 'block' : 'none'}">${prog.error ? esc(prog.error) : ''}</div>
        </div>
      `
          : ''
      }
    </div>

    ${
      sc?.orphanBlobsDetected && !compiling
        ? `
    <div class="banner warn" style="margin-bottom:14px">
      <div>
        <h3>${
          lang === 'en'
            ? `Orphan Shader Blobs Detected (${fmtNum(sc.blobCount)} blobs on disk)`
            : `Blobs de Shaders Órfãos Detectados (${fmtNum(sc.blobCount)} arquivos em disco)`
        }</h3>
        <p>${
          lang === 'en'
            ? `Your cache contains over 2× more GPU blobs (${fmtNum(sc.blobCount)} · ${fmtBytes(sc.blobBytes)}) than the active pipeline catalog (${fmtNum(sc.listedPipelines)}). Cleaning removes obsolete files from older drivers/builds while keeping your saves and drawn-pipelines list.`
            : `Seu cache tem mais de 2× blobs de GPU (${fmtNum(sc.blobCount)} · ${fmtBytes(sc.blobBytes)}) do que o catálogo ativo (${fmtNum(sc.listedPipelines)}). A limpeza remove sobras de drivers/versões antigas preservando seus saves e sua lista de pipelines.`
        }</p>
      </div>
      <button type="button" class="btn sm primary" data-action="clean-orphan-blobs">${
        lang === 'en'
          ? `Clean & Rebuild (${formatShaderTierLabel(s.shaderTier, lang)})`
          : `Limpar e Recompilar (${formatShaderTierLabel(s.shaderTier, lang)})`
      }</button>
    </div>
    `
        : ''
    }

    <div class="hw-grid">
      <div class="hw-chip">
        <div class="k">${adv ? 'Shaders Base (DXIL)' : lang === 'en' ? 'Base Shaders' : 'Gráficos Base'}</div>
        <div class="v">${countingNow ? '...' : fmtNum(sc?.dxilCount)}</div>
        <div class="s">${countingNow ? (lang === 'en' ? 'Counting files...' : 'Contando arquivos...') : fmtBytes(sc?.dxilBytes)}</div>
      </div>
      <div class="hw-chip">
        <div class="k">${adv ? 'Pipelines (.blob)' : lang === 'en' ? 'GPU Effects (.blob)' : 'Efeitos GPU (.blob)'}</div>
        <div class="v" id="live-gpu-effects-count">${countingNow ? '...' : fmtNum(sc?.blobCount)}</div>
        <div class="s" id="live-gpu-effects-sub">${countingNow ? (lang === 'en' ? 'Counting files...' : 'Contando arquivos...') : `${fmtBytes(sc?.blobBytes)} ${lang === 'en' ? 'on disk' : 'em disco'}`}</div>
      </div>
      ${
        adv
          ? `
      <div class="hw-chip">
        <div class="k">${lang === 'en' ? 'Boot Catalog' : 'Catálogo de Boot'}</div>
        <div class="v">${fmtNum(sc?.listedPipelines)}</div>
        <div class="s">${lang === 'en' ? 'Drawn' : 'Jogados'}: ${fmtNum(sc?.drawnPipelines)}</div>
      </div>
      `
          : ''
      }
      <div class="hw-chip">
        <div class="k">${lang === 'en' ? 'Status' : 'Situação'}</div>
        <div class="v">${
          compiling
            ? `<span style="color:var(--accent)">${lang === 'en' ? 'Compiling' : 'Compilando'}</span>`
            : needInitial
            ? `<span style="color:var(--warn)">${lang === 'en' ? 'Pending' : 'Pendente'}</span>`
            : sc?.cacheOutdated
              ? `<span style="color:var(--warn)">${lang === 'en' ? 'Update suggested' : 'Atualizar'}</span>`
              : `<span style="color:var(--ok)">${lang === 'en' ? 'Ready' : 'Pronto'}</span>`
        }</div>
        <div class="s" id="live-shader-status-sub">${
          compiling && prog
            ? esc(overallProgressText(prog, lang))
            : needInitial
            ? (lang === 'en' ? 'Initial build required' : 'Preparo inicial obrigatório')
            : sc?.cacheOutdated
              ? esc(outdatedShortLabel(sc.outdatedReason, lang))
              : (lang === 'en' ? 'Up to date' : 'Atualizado')
        }</div>
      </div>
    </div>

    ${
      s.repairResult && !vr
        ? `
      <div class="banner ${s.repairResult.removed > 0 ? 'warn' : 'ok'}">
        <div>
          <h3>${lang === 'en' ? 'Cache Repair' : 'Reparo do Cache'}</h3>
          <p>${
            s.repairResult.removed > 0
              ? lang === 'en'
                ? `${fmtNum(s.repairResult.removed)} damaged files removed (${fmtBytes(s.repairResult.freedBytes)}). Click Compile to rebuild them.`
                : `${fmtNum(s.repairResult.removed)} arquivos danificados removidos (${fmtBytes(s.repairResult.freedBytes)}). Clique em Compilar para refazê-los.`
              : lang === 'en'
                ? 'No damaged files were found. Nothing was removed.'
                : 'Nenhum arquivo danificado encontrado. Nada foi removido.'
          }</p>
        </div>
      </div>
    `
        : ''
    }
    ${
      vr
        ? `
      <div class="banner ${vr.corruptShaders + vr.corruptBlobs + vr.tempLeftovers > 0 ? 'warn' : 'ok'}">
        <div>
          <h3>${lang === 'en' ? 'Cache Integrity Check' : 'Verificação de Integridade do Cache'}</h3>
          <p>
            <strong>${fmtNum(vr.totalShaders)}</strong> ${lang === 'en' ? 'base shaders' : 'gráficos base'} · <strong>${fmtNum(vr.totalBlobs)}</strong> ${lang === 'en' ? 'GPU effects' : 'efeitos GPU'} (${fmtBytes(vr.totalBytes)}) ·
            ${lang === 'en' ? 'Corrupt' : 'Corrompidos'}: <strong>${vr.corruptShaders + vr.corruptBlobs}</strong> · ${lang === 'en' ? 'Temp (.part/.tmp)' : 'Temporários (.part/.tmp)'}: <strong>${vr.tempLeftovers}</strong>
          </p>
        </div>
        ${
          vr.corruptShaders + vr.corruptBlobs + vr.tempLeftovers > 0
            ? maintButton('repair-cache', 'repair', s.cacheTask, compiling, lang === 'en' ? 'Clean Now' : 'Limpar Agora', lang === 'en' ? 'Repairing...' : 'Reparando...', lang, 'warn')
            : `<span class="pill ok">${lang === 'en' ? '100% Healthy' : '100% Saudável'}</span>`
        }
      </div>
    `
        : ''
    }

    <div class="card" id="shader-tier-card" ${s.promptShaderTierChoice && !compiling ? 'style="border-color:var(--accent);box-shadow:0 0 0 1px var(--accent)"' : ''}>
      <div class="card-title">
        <span>${lang === 'en' ? 'Compilation Depth' : 'Nível de Preparação'}</span>
        ${
          adv
            ? `
        <div style="display:flex;align-items:center;gap:10px;text-transform:none;font-weight:600;flex-wrap:wrap">
          <span>Threads (CPU: ${s.hardware?.logicalCores ?? 8}):</span>
          <select data-action="shader-jobs">
            <option value="" ${s.shaderJobs == null ? 'selected' : ''}>Auto (${s.hardware?.logicalCores ?? 8})</option>
            ${threadsList.map((n) => `<option value="${n}" ${s.shaderJobs === n ? 'selected' : ''}>${n}</option>`).join('')}
          </select>
        </div>
        `
            : ''
        }
      </div>

      ${
        (s.promptShaderTierChoice || Boolean(sc?.cacheOutdated)) && !compiling
          ? `
      <div class="banner info" style="margin-bottom:12px">
        <div>
          <h3>${lang === 'en' ? 'Choose your shader compilation level and start' : 'Escolha o nível de preparação dos shaders e inicie'}</h3>
          <p>${
            lang === 'en'
              ? `Select one of the 3 options below (currently <strong>${esc(selectedTierObj.shortName)}</strong>) and click the blue button in the bottom-right corner to clean obsolete files and compile.`
              : `Selecione uma das 3 opções abaixo (selecionado: <strong>${esc(selectedTierObj.shortName)}</strong>) e clique no botão azul no canto inferior direito para limpar arquivos antigos e compilar.`
          }</p>
        </div>
      </div>
      `
          : compiling
            ? `
      <div style="font-size:12px;color:var(--fg-muted);margin-bottom:10px">
        ${
          lang === 'en'
            ? 'Tip: clicking another level while compiling automatically switches and resumes using already-compiled shaders.'
            : 'Dica: clicar em outro nível durante a compilação reinicia automaticamente no nível escolhido reaproveitando os shaders já prontos.'
        }
      </div>
      `
            : ''
      }

      <div class="tier-grid">
        ${tiers
          .map(
            (tier) => `
          <div class="tier-card ${s.shaderTier === tier.id ? 'selected' : ''}" data-action="select-tier" data-value="${tier.id}">
            <h3>${esc(tier.title)}</h3>
            <div class="tier-count">${esc(tier.count)}</div>
            <p>${esc(tier.desc)}</p>
          </div>
        `,
          )
          .join('')}
      </div>

      ${
        adv
          ? `
      <div class="setting-row" style="margin-top:4px;padding-top:10px;border-top:1px solid var(--border)">
        <div class="setting-info">
          <div class="setting-label">
            <label style="display:inline-flex;align-items:center;gap:8px;cursor:pointer">
              <input type="checkbox" data-action="toggle-force-retranslate" ${s.forceRetranslate ? 'checked' : ''}>
              <span>${lang === 'en' ? 'Rebuild base shaders from scratch (Stage 1 repair)' : 'Reconstruir shaders base do zero (reparo da Etapa 1)'}</span>
            </label>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'Ignores the existing DXIL base cache and retranslates all ~40k shaders from the game archive (even in Ultra-Fast mode). Only enable if you notice shader corruption — reMono automatically re-runs Stage 1 after shader engine updates.'
              : 'Ignora o cache base DXIL já pronto e retraduz todos os ~40 mil shaders do arquivo do jogo (mesmo no modo Ultra-Rápido). Só marque se suspeitar de corrupção — o reMono já refaz a Etapa 1 automaticamente após atualizações do compilador.'
          }</div>
        </div>
      </div>
      `
          : ''
      }

      <div class="setting-row" style="margin-top:12px;padding-top:12px;border-top:1px solid var(--border)">
        <div class="setting-info">
          <div class="setting-label">${lang === 'en' ? 'Pre-compilation RAM / Batch Size' : 'Uso de RAM / Lotes na Pré-Compilação'}</div>
          <div class="setting-desc">
            ${lang === 'en' ? 'Controls batch size during shader pre-compilation to avoid RAM spikes on 16–32 GB systems.' : 'Controla o tamanho de cada lote ao pré-compilar shaders, evitando picos altos de memória em PCs com 16–32 GB de RAM.'}
            <strong>(${esc(lang === 'en' ? (WARM_RAM_PROFILES.find((w) => w.id === (s.config?.launch.shaderWarmProfile || 'auto'))?.hintEn ?? '') : (WARM_RAM_PROFILES.find((w) => w.id === (s.config?.launch.shaderWarmProfile || 'auto'))?.hintPt ?? ''))})</strong>
          </div>
        </div>
        <div class="setting-ctrl">
          ${segButtons(
            'launch-shader-warm-profile',
            s.config?.launch.shaderWarmProfile || 'auto',
            WARM_RAM_PROFILES.map((w) => ({ value: w.id, label: lang === 'en' ? w.labelEn : w.labelPt })),
          )}
        </div>
      </div>
    </div>

    <div class="card">
      <div class="card-title">
        <span>${lang === 'en' ? 'Cache Maintenance & Diagnostics' : 'Manutenção do Cache &amp; Diagnóstico'}</span>
        <button type="button" class="btn sm" data-action="open-cache">${esc(t(lang, 'shaders.openCache'))}</button>
      </div>
      <div class="maint-grid">
        <div class="maint-item">
          <div>
            <h4>${lang === 'en' ? 'Verify Integrity' : 'Verificar Integridade'}</h4>
            <p>${lang === 'en' ? 'Scans the disk cache for corrupt or incomplete files.' : 'Confere se há algum arquivo corrompido ou incompleto no cache salvo em disco.'}</p>
          </div>
          ${maintButton('verify-cache', 'verify', s.cacheTask, compiling, lang === 'en' ? 'Verify Cache' : 'Verificar Cache', lang === 'en' ? 'Checking...' : 'Verificando...', lang)}
        </div>
        <div class="maint-item">
          <div>
            <h4>${lang === 'en' ? 'Repair Corrupt Files' : 'Reparar Corrompidos'}</h4>
            <p>${lang === 'en' ? 'Removes only damaged files while keeping all valid shaders.' : 'Remove apenas arquivos danificados preservando todo o restante já compilado.'}</p>
          </div>
          ${maintButton('repair-cache', 'repair', s.cacheTask, compiling, t(lang, 'shaders.repair'), lang === 'en' ? 'Repairing...' : 'Reparando...', lang)}
        </div>
        <div class="maint-item">
          <div>
            <h4>${lang === 'en' ? 'Pack Logs (.zip)' : 'Compactar Logs (.zip)'}</h4>
            <p>${lang === 'en' ? 'Creates a ZIP archive with recent logs for troubleshooting.' : 'Gera um arquivo ZIP com os logs recentes para compartilhar em caso de suporte.'}</p>
          </div>
          <button type="button" class="btn sm" data-action="zip-logs">${lang === 'en' ? 'Pack Logs' : 'Compactar Logs'}</button>
        </div>
        ${
          adv
            ? `
        <div class="maint-item">
          <div>
            <h4>${lang === 'en' ? '10-Phase Map' : 'Mapa das 10 Fases'}</h4>
            <p>${lang === 'en' ? 'Technical breakdown of all 10 predicted shader catalog phases.' : 'Detalhamento técnico das 10 fases do catálogo previsto (Básico, Recomendado e Completo).'}</p>
          </div>
          <button type="button" class="btn sm" data-action="show-phases">${lang === 'en' ? 'View 10 Phases' : 'Ver 10 Fases'}</button>
        </div>
        `
            : ''
        }
      </div>
    </div>

    ${!u?.updateAvailable ? updateCardHtml(false) : ''}
  `
}

function renderModConfigPanel(s: AppState, mod: ModEntry, lang: 'pt-BR' | 'en'): string {
  const cfg = s.modConfigs[mod.id]
  if (!cfg) {
    return `<div class="mod-guide">${lang === 'en' ? 'Loading mod configuration...' : 'Carregando configurações do mod...'}</div>`
  }
  const val = (section: string, key: string, fb = '') =>
    cfg.entries.find(
      (e) => e.section.toLowerCase() === section.toLowerCase() && e.key.toLowerCase() === key.toLowerCase(),
    )?.value ?? fb

  if (mod.id === 'variable-weather') {
    const enabled = val('weather', 'enabled', '1') === '1'
    const fairShare = val('weather', 'fair_share', '40')
    const minM = val('weather', 'spell_minutes_min', '10')
    const maxM = val('weather', 'spell_minutes_max', '90')
    const variance = val('weather', 'variance', 'high').toLowerCase()
    const hurricanes = val('weather', 'hurricanes', '1') === '1'
    const force = val('weather', 'force', 'none')
    const dev = val('dev', 'dev', '0') === '1'
    const fast = val('dev', 'fast', '1') === '1'
    const forceChoices = [
      'none',
      'Clouds',
      'Overcast',
      'Dark overcast',
      'Drizzle',
      'Shower',
      'Rain',
      'Thunder',
      'Thunderstorm',
      'Tropical storm',
      'Hurricane',
      'Misty',
      'Fog',
    ]
    return `
      <div class="mod-guide" style="margin-top:12px">
        <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:10px">
          <strong>${lang === 'en' ? 'Mod Settings' : 'Configurações do Mod'} · <code>${esc(cfg.fileName)}</code></strong>
          <span class="pill ok">${lang === 'en' ? 'Auto-saved on change ✓' : 'Salvo automaticamente ✓'}</span>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Enable Dynamic Weather (enabled)' : 'Ativar Clima Dinâmico (enabled)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Turns the mod on or off without removing the DLL.' : 'Liga ou desliga o mod sem precisar remover a DLL.'}</div>
          </div>
          <div class="setting-ctrl">
            <select data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="weather" data-key="enabled">
              <option value="1" ${enabled ? 'selected' : ''}>On (1)</option>
              <option value="0" ${!enabled ? 'selected' : ''}>Off (0)</option>
            </select>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Fair Weather Share (%)' : 'Porcentagem de Tempo Bom (fair_share)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Percent of time in clear chapter weather (default 40%). Lower = more rain & storms.' : 'Porcentagem do tempo no clima bom padrão do capítulo (padrão 40%). Menor = mais chuvas e tempestades.'}</div>
          </div>
          <div class="setting-ctrl">
            <input type="number" min="0" max="100" step="5" value="${esc(fairShare)}" style="width:88px" data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="weather" data-key="fair_share">
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Storm Intensity / Variance' : 'Intensidade & Variedade (variance)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'How quickly weather shifts and how often storm systems roll in.' : 'Controla a frequência de tempestades e velocidade das transições climáticas.'}</div>
          </div>
          <div class="setting-ctrl">
            <select data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="weather" data-key="variance">
              ${(['low', 'medium', 'high', 'extreme'] as const)
                .map((v) => `<option value="${v}" ${variance === v ? 'selected' : ''}>${v.toUpperCase()}</option>`)
                .join('')}
            </select>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Spell Duration (real minutes)' : 'Duração dos Ciclos (minutos reais)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Min and max real minutes per fair/unsettled spell (default 10–90 min).' : 'Duração mínima e máxima de cada ciclo climático em minutos reais (padrão 10 a 90 min).'}</div>
          </div>
          <div class="setting-ctrl" style="gap:6px">
            <input type="number" min="1" max="360" value="${esc(minM)}" style="width:74px" title="Min" data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="weather" data-key="spell_minutes_min">
            <span style="color:var(--fg-muted)">–</span>
            <input type="number" min="1" max="360" value="${esc(maxM)}" style="width:74px" title="Max" data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="weather" data-key="spell_minutes_max">
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Rare Hurricanes (hurricanes)' : 'Furacões Raros (hurricanes)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Allow rare hurricanes during severe storm systems.' : 'Permite a ocorrência rara de furacões durante tempestades fortes.'}</div>
          </div>
          <div class="setting-ctrl">
            <select data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="weather" data-key="hurricanes">
              <option value="1" ${hurricanes ? 'selected' : ''}>On (1)</option>
              <option value="0" ${!hurricanes ? 'selected' : ''}>Off (0)</option>
            </select>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Force Fixed Weather (force)' : 'Forçar Clima Fixo (force)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Hold one weather constantly outside story missions, or keep "none" for dynamic cycles.' : 'Mantém um único clima fixo fora de missões, ou deixe "none" para ciclos dinâmicos.'}</div>
          </div>
          <div class="setting-ctrl">
            <select data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="weather" data-key="force">
              ${forceChoices
                .map((w) => `<option value="${esc(w)}" ${force.toLowerCase() === w.toLowerCase() ? 'selected' : ''}>${w === 'none' ? (lang === 'en' ? 'none (Dynamic Cycles)' : 'none (Ciclos Dinâmicos)') : esc(w)}</option>`)
                .join('')}
            </select>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Dev Mode & Fast Clock (PageUp/PageDown hotkeys)' : 'Modo Dev & Relógio Rápido (atalhos PageUp/PageDown)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Enable live weather hotkeys (PageUp next, PageDown storm, Home new spell) and fast 60s/hour clock for testing.' : 'Habilita atalhos ao vivo no jogo (PageUp próximo clima, PageDown tempestade, Home novo ciclo) e relógio rápido para testar.'}</div>
          </div>
          <div class="setting-ctrl" style="gap:6px">
            <select data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="dev" data-key="dev">
              <option value="0" ${!dev ? 'selected' : ''}>Dev: Off</option>
              <option value="1" ${dev ? 'selected' : ''}>Dev: On</option>
            </select>
            <select data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="dev" data-key="fast">
              <option value="1" ${fast ? 'selected' : ''}>Fast: On</option>
              <option value="0" ${!fast ? 'selected' : ''}>Fast: Off</option>
            </select>
          </div>
        </div>
      </div>
    `
  }

  return `
    <div class="mod-guide" style="margin-top:12px">
      <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:10px">
        <strong>${lang === 'en' ? 'Mod Settings' : 'Configurações do Mod'} · <code>${esc(cfg.fileName)}</code></strong>
        <span class="pill ok">${lang === 'en' ? 'Auto-saved on change ✓' : 'Salvo automaticamente ✓'}</span>
      </div>
      ${cfg.entries
        .map(
          (e) => `
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${e.section ? `[${esc(e.section)}] ` : ''}${esc(e.key)}</div>
          </div>
          <div class="setting-ctrl">
            <input type="text" class="mono" style="width:180px" value="${esc(e.value)}" data-action="mod-cfg-field" data-id="${esc(mod.id)}" data-section="${esc(e.section)}" data-key="${esc(e.key)}">
          </div>
        </div>
      `,
        )
        .join('')}
    </div>
  `
}

function renderModCard(s: AppState, mod: ModEntry): string {
  const lang = getLang(s)
  const prog = s.modProgress[mod.id]
  const guideOpen = Boolean(s.expandedGuides[mod.id])
  const cfgOpen = Boolean(s.expandedModConfigs[mod.id])
  const draft = s.repoDrafts[mod.id] ?? mod.effectiveRepo
  const sourceBadge = mod.customRepo
    ? `<span class="pill warn">${lang === 'en' ? 'Custom Fork' : 'Fork Personalizado'}</span>`
    : mod.remoteDefaultRepo && mod.remoteDefaultRepo !== mod.defaultRepo
      ? `<span class="pill info">${lang === 'en' ? 'Registry Synced' : 'Sincronizado do Registry'}</span>`
      : `<span class="pill">${lang === 'en' ? 'Default Source' : 'Fonte Padrão'}</span>`

  return `
    <div class="mod-card">
      <div class="mod-head">
        <div style="min-width:0">
          <div class="mod-title">
            <h3>${esc(mod.name)}</h3>
            <span class="pill info">${esc(mod.category)}</span>
            ${
              mod.installed
                ? `<span class="pill ok">${lang === 'en' ? 'Installed' : 'Instalado'}${mod.installedVersion ? ` · ${esc(mod.installedVersion)}` : ''}</span>`
                : `<span class="pill">${lang === 'en' ? 'Not installed' : 'Não instalado'}</span>`
            }
            ${
              mod.updateAvailable && mod.latestVersion
                ? `<span class="pill warn">${lang === 'en' ? 'Update available' : 'Update disponível'}: ${esc(mod.latestVersion)}</span>`
                : ''
            }
            ${sourceBadge}
          </div>
          <p class="mod-desc">${esc(lang === 'en' ? mod.descriptionEn : mod.descriptionPt)}</p>
        </div>
        <div class="mod-actions">
          ${
            mod.isCoopBundle && mod.coopLauncherReady
              ? `<button type="button" class="btn neon sm" data-action="launch-coop">${ICONS.play} ${esc(t(lang, 'dock.playCoop'))}</button>`
              : ''
          }
          <button type="button" class="btn ${mod.updateAvailable ? 'warn' : mod.installed ? '' : 'primary'} sm" data-action="install-mod" data-id="${esc(mod.id)}" ${prog ? 'disabled' : ''}>
            ${
              prog
                ? esc(
                    prog.stage === 'download'
                      ? lang === 'en'
                        ? 'Downloading...'
                        : 'Baixando...'
                      : prog.stage === 'verify'
                        ? lang === 'en'
                          ? 'Verifying SHA-256...'
                          : 'Verificando SHA-256...'
                        : lang === 'en'
                          ? 'Fetching...'
                          : 'Buscando...',
                  )
                : mod.updateAvailable && mod.latestVersion
                  ? lang === 'en'
                    ? `Update to ${mod.latestVersion}`
                    : `Atualizar p/ ${mod.latestVersion}`
                  : mod.installed
                    ? lang === 'en'
                      ? 'Reinstall'
                      : 'Reinstalar'
                    : lang === 'en'
                      ? 'Install'
                      : 'Instalar'
            }
          </button>
          ${
            mod.installed
              ? `
            ${!mod.isCoopBundle ? toggleBtn('toggle-curated-mod', mod.enabled, mod.id) : ''}
            <button type="button" class="btn danger sm" data-action="uninstall-mod" data-id="${esc(mod.id)}">${lang === 'en' ? 'Remove' : 'Remover'}</button>
          `
              : ''
          }
          ${
            mod.installed && mod.configFile
              ? `<button type="button" class="btn sm ${cfgOpen ? 'primary' : ''}" data-action="toggle-mod-config" data-id="${esc(mod.id)}">${cfgOpen ? (lang === 'en' ? 'Close Settings' : 'Fechar Config') : lang === 'en' ? '⚙ Configure' : '⚙ Configurar'}</button>`
              : ''
          }
          <button type="button" class="btn sm" data-action="toggle-guide" data-id="${esc(mod.id)}">
            ${guideOpen ? (lang === 'en' ? 'Hide Guide' : 'Ocultar Guia') : lang === 'en' ? 'Quick Guide' : 'Guia Rápido'}
          </button>
        </div>
      </div>

      ${prog ? `<div style="margin-top:8px;font-size:12px;color:var(--accent)">${esc(prog.message)}</div>` : ''}

      ${cfgOpen ? renderModConfigPanel(s, mod, lang) : ''}

      <div class="mod-repo-bar">
        <span style="font-size:11.5px;color:var(--fg-muted);font-weight:700">Git / Fork URL:</span>
        <input type="text" class="mono" value="${esc(draft)}" data-action="mod-repo-input" data-id="${esc(mod.id)}" placeholder="${esc(mod.defaultRepo)}">
        <button type="button" class="btn sm" data-action="save-mod-repo" data-id="${esc(mod.id)}">${lang === 'en' ? 'Save Fork' : 'Salvar Fork'}</button>
        ${
          mod.customRepo
            ? `<button type="button" class="btn sm warn" data-action="reset-mod-repo" data-id="${esc(mod.id)}">${lang === 'en' ? 'Reset Default' : 'Voltar ao Padrão'}</button>`
            : ''
        }
        <button type="button" class="btn sm" data-action="open-url" data-value="${esc(mod.effectiveRepo)}">Abrir</button>
      </div>

      ${
        guideOpen
          ? `
        <div class="mod-guide">
          <div class="hotkey">Tecla / Hotkey: ${esc(mod.guide.hotkey)}</div>
          <div>${esc(lang === 'en' ? mod.guide.en : mod.guide.ptBr)}</div>
        </div>
      `
          : ''
      }
    </div>
  `
}

function renderModsTab(s: AppState): string {
  const lang = getLang(s)
  const payload = s.mods
  const cfg = s.config!

  return `
    <div class="page-header">
      <div>
        <h1>${esc(t(lang, 'mods.title'))}</h1>
        <p>${esc(t(lang, 'mods.subtitle'))}</p>
      </div>
      <div class="header-actions">
        <button type="button" class="btn sm primary" data-action="check-mods-updates" ${s.checkingModUpdates ? 'disabled' : ''}>${
          s.checkingModUpdates
            ? lang === 'en'
              ? 'Checking Updates...'
              : 'Verificando Updates...'
            : lang === 'en'
              ? 'Check Mod Updates'
              : 'Verificar Updates de Mods'
        }</button>
        <button type="button" class="btn sm" data-action="sync-mods">${esc(t(lang, 'mods.sync'))}</button>
        <button type="button" class="btn sm" data-action="open-mods-folder">${esc(t(lang, 'mods.openFolder'))}</button>
      </div>
    </div>

    <div class="card">
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${esc(t(lang, 'mods.disableAll'))}</div>
          <div class="setting-desc">${lang === 'en' ? 'Temporarily skips loading all DLL/ASI mods on next launch without uninstalling them.' : 'Pula temporariamente o carregamento de todas as DLLs/ASIs ao iniciar o jogo sem precisar desinstalar.'}</div>
        </div>
        <div class="setting-ctrl">
          ${toggleBtn('launch-toggle', cfg.launch.noMods, 'noMods')}
        </div>
      </div>
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">
            ${lang === 'en' ? 'reMono Hotkeys (F5–F10) · Mod Compatibility' : 'Atalhos do reMono (F5–F10) · Conflitos com Mods'}
            <span class="pill info">${
              cfg.launch.hotkeyModifier === 'shift'
                ? 'Shift + F5–F10'
                : cfg.launch.hotkeyModifier === 'insert'
                  ? 'Insert + F5–F10'
                  : lang === 'en'
                    ? 'Direct (F5–F10)'
                    : 'Direto (F5–F10)'
            }</span>
          </div>
          <div class="setting-desc">${
            lang === 'en'
              ? 'F1–F4 are always free for mods (Kerosene, VISE, ViceHook). Ctrl+F9 toggles the entire overlay ON/OFF. If a mod uses F5–F10, combine reMono hotkeys with Shift or Insert.'
              : 'F1–F4 ficam 100% livres para mods (Kerosene, VISE, ViceHook). Ctrl+F9 liga/desliga o overlay inteiro. Se algum mod usar F5–F10, combine os atalhos do reMono com Shift ou Insert.'
          }</div>
        </div>
        <div class="setting-ctrl">
          <button type="button" class="btn sm" data-action="goto-hotkey-modifier">${lang === 'en' ? 'Configure Hotkeys →' : 'Configurar Atalhos →'}</button>
        </div>
      </div>
    </div>

    ${
      payload?.fastermpDetected
        ? `<div class="banner info">
            <div>
              <h3>${lang === 'en' ? 'FasterMP detected — HUD remapped automatically' : 'FasterMP detectado — HUD remapeado automaticamente'}</h3>
              <p>${lang === 'en' ? '<code>F9</code> stays free for FasterMP console. Press <strong>Shift+F9</strong> to cycle reMono performance HUD.' : 'O <code>F9</code> fica livre para o console do FasterMP. Use <strong>Shift+F9</strong> para alternar o HUD de desempenho do reMono.'}</p>
            </div>
            <span class="pill info">F9 → Shift+F9</span>
          </div>`
        : ''
    }

    ${
      payload?.rootProxyFiles && payload.rootProxyFiles.length > 0
        ? `<div class="banner warn">
            <div>
              <h3>${lang === 'en' ? 'Root-proxy mod files detected outside mods/' : 'Arquivos proxy de mod detectados na raiz (fora de mods/)'}</h3>
              <p>${
                lang === 'en'
                  ? `Found <code>${payload.rootProxyFiles.map((f) => esc(f.relPath)).join(', ')}</code>. Proxy DLLs in the root (like <code>xinput1_4.dll</code> / <code>vise_core.dll</code>) load on <code>F4</code> even when <code>mods/</code> is empty.`
                  : `Encontrados: <code>${payload.rootProxyFiles.map((f) => esc(f.relPath)).join(', ')}</code>. DLLs proxy na raiz (ex.: <code>xinput1_4.dll</code> / <code>vise_core.dll</code>) carregam o menu no <code>F4</code> mesmo com a pasta <code>mods/</code> vazia.`
              }</p>
            </div>
            <button type="button" class="btn sm warn" data-action="disable-root-proxy-mods">${lang === 'en' ? 'Move Proxy to Disabled' : 'Mover Proxy para Desativados'}</button>
          </div>`
        : ''
    }

    ${payload ? payload.curated.map((m) => renderModCard(s, m)).join('') : `<div class="card">${lang === 'en' ? 'Loading mod catalog...' : 'Carregando catálogo de mods...'}</div>`}

    <div class="card">
      <div class="card-title">
        <span>${lang === 'en' ? 'Import Mod from GitHub / Git URL' : 'Importar Mod via Link (GitHub / Git)'}</span>
        <span class="pill info">SHA-256</span>
      </div>
      <div style="font-size:12.5px;color:var(--fg-muted);margin-bottom:8px">${
        lang === 'en'
          ? 'Paste any public GitHub or Forgejo/Gitea repository URL to inspect its latest release, preview release notes, and install safely (DLL/ASI plugins go to mods/; script/companion bundles extract to mods/custom/).'
          : 'Cole o link de qualquer repositório público GitHub ou Forgejo/Gitea para inspecionar a release mais recente, ver notas e instalar com segurança (plugins DLL/ASI vão para mods/; pacotes com script/app vão para mods/custom/).'
      }</div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center">
        <input type="text" class="input" style="flex:1;min-width:240px;font-family:var(--font-mono);font-size:12px" placeholder="https://github.com/owner/repository" value="${esc(s.gitModUrl ?? '')}" data-input="git-mod-url" />
        <button type="button" class="btn sm" data-action="inspect-git-mod">${lang === 'en' ? 'Inspect Release' : 'Inspecionar Release'}</button>
      </div>
      ${
        s.inspectedGitMod
          ? `<div style="margin-top:10px;padding:10px;border:1px solid var(--border);background:var(--bg-elevated)">
              <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap">
                <strong>${esc(s.inspectedGitMod.suggestedName)} <span class="pill ok">${esc(s.inspectedGitMod.tagName)}</span></strong>
                <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap">
                  ${
                    s.inspectedGitMod.assets.length > 0
                      ? `<select class="select" data-select="git-mod-asset">${s.inspectedGitMod.assets
                          .map((a) => `<option value="${esc(a.name)}" ${(s.gitModAsset ?? s.inspectedGitMod?.assets[0]?.name) === a.name ? 'selected' : ''}>${esc(a.name)} (${fmtBytes(a.sizeBytes)})</option>`)
                          .join('')}</select>
                         <button type="button" class="btn sm primary" data-action="install-custom-mod">${lang === 'en' ? 'Install' : 'Instalar'}</button>`
                      : `<span class="pill warn">${lang === 'en' ? 'No installable assets' : 'Sem assets instaláveis'}</span>`
                  }
                </div>
              </div>
              ${s.inspectedGitMod.body ? `<div style="margin-top:6px;font-size:12px;color:var(--fg-muted);max-height:80px;overflow:auto;white-space:pre-wrap">${esc(s.inspectedGitMod.body.slice(0, 600))}</div>` : ''}
            </div>`
          : ''
      }
      ${
        payload?.custom && payload.custom.length > 0
          ? `<div style="margin-top:10px;border-top:1px solid var(--border);padding-top:8px">
              ${payload.custom
                .map(
                  (cm) => `<div class="setting-row">
                    <div class="setting-info">
                      <div class="setting-label">
                        ${esc(cm.name)}
                        <span class="pill ${cm.enabled ? 'ok' : ''}">${esc(cm.version ?? '?')}</span>
                        <span class="pill info">${cm.layout === 'viseBundle' ? 'Bundle / Script' : cm.layout === 'companionFolder' ? 'Companion' : 'DLL / ASI'}</span>
                        ${cm.updateAvailable ? `<span class="pill warn">${lang === 'en' ? 'Update' : 'Atualização'}: ${esc(cm.latestVersion ?? '')}</span>` : ''}
                      </div>
                      <div class="setting-desc" style="font-family:var(--font-mono);font-size:11.5px">${esc(cm.repoUrl)}</div>
                    </div>
                    <div class="setting-ctrl" style="gap:6px;flex-wrap:wrap">
                      ${cm.layout === 'dllAsi' ? toggleBtn('toggle-custom-mod', cm.enabled, cm.id) : ''}
                      ${cm.updateAvailable ? `<button type="button" class="btn sm primary" data-action="update-custom-mod" data-id="${esc(cm.id)}" data-repo="${esc(cm.repoUrl)}" data-asset="${esc(cm.assetName ?? '')}" data-name="${esc(cm.name)}">${lang === 'en' ? 'Update' : 'Atualizar'}</button>` : ''}
                      <button type="button" class="btn sm" data-action="open-custom-mod-dir" data-id="${esc(cm.id)}">${lang === 'en' ? 'Open Folder' : 'Abrir Pasta'}</button>
                      <button type="button" class="btn sm danger" data-action="uninstall-custom-mod" data-id="${esc(cm.id)}">${lang === 'en' ? 'Remove' : 'Remover'}</button>
                    </div>
                  </div>`,
                )
                .join('')}
            </div>`
          : ''
      }
    </div>

    <div class="card">
      <div class="card-title">
        <span>${esc(t(lang, 'mods.localTitle'))}</span>
        <span class="pill">${payload?.localFiles.length ?? 0} arquivo(s)</span>
      </div>
      ${
        payload && payload.localFiles.length > 0
          ? payload.localFiles
              .map(
                (f) => `
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label" style="font-family:var(--font-mono);font-size:12.5px">
                ${esc(f.name)}
                <span class="pill ${f.enabled ? 'ok' : ''}">${f.enabled ? 'Ativo' : 'Desativado'}</span>
              </div>
              <div class="setting-desc">${fmtBytes(f.sizeBytes)}</div>
            </div>
            <div class="setting-ctrl">
              ${toggleBtn('toggle-local-mod', f.enabled, f.name)}
            </div>
          </div>
        `,
              )
              .join('')
          : `<div style="font-size:12.5px;color:var(--fg-muted)">Nenhum arquivo .dll ou .asi encontrado em <span style="font-family:var(--font-mono)">${esc(payload?.modsDir ?? 'mods/')}</span>.</div>`
      }
    </div>
  `
}

function renderCheckRow(c: SetupCheck, lang: 'pt-BR' | 'en', applyingId: string | null): string {
  const pillCls = c.status === 'ok' ? 'ok' : c.status === 'bad' ? 'bad' : c.status === 'warn' ? 'warn' : 'info'
  const pillLbl =
    c.status === 'ok'
      ? 'OK'
      : c.status === 'bad'
        ? lang === 'en'
          ? 'Critical'
          : 'Crítico'
        : c.status === 'warn'
          ? lang === 'en'
            ? 'Warning'
            : 'Atenção'
          : 'Info'
  const isApplying = applyingId === c.id
  return `
    <div class="setting-row">
      <div class="setting-info">
        <div class="setting-label">
          ${esc(c.title)}
          <span class="pill ${pillCls}">${pillLbl}</span>
          ${c.admin && c.fix ? `<span class="pill uac">🛡 ${lang === 'en' ? 'Requires Admin (UAC)' : 'Requer Admin (UAC)'}</span>` : ''}
          ${c.reboot && c.fix ? `<span class="pill">${lang === 'en' ? 'Restart PC' : 'Reiniciar PC'}</span>` : ''}
        </div>
        <div class="setting-desc">${esc(c.detail)}</div>
      </div>
      <div class="setting-ctrl">
        ${
          c.fix
            ? `<button type="button" class="btn sm ${c.admin ? 'warn' : 'primary'}" data-action="pc-fix" data-id="${esc(c.id)}" ${isApplying ? 'disabled' : ''}>${
                isApplying ? (lang === 'en' ? 'Applying...' : 'Aplicando...') : esc(c.fix)
              }</button>`
            : ''
        }
      </div>
    </div>
  `
}

function renderSetupTab(s: AppState): string {
  const lang = getLang(s)
  const pcAlerts = s.pcChecks.filter((c) => c.status === 'warn' || c.status === 'bad').length
  const gpuName = s.hardware?.gpu ?? ''
  const isRtx50 = /\brtx\s*50\d{2}\b|blackwell/i.test(gpuName)
  const isRtxLegacy = /\brtx\s*[234]0\d{2}\b|\brtx\s*a\d{3,4}\b|\bada\b/i.test(gpuName)
  const essentialIds = new Set(essentialRuntimeIdsForGpu(gpuName))
  const configDeps = collectMissingConfigDeps(s, lang)
  const neededIds = new Set([...essentialIds, ...configDeps.map((d) => d.runtimeId)])
  const missingEssential = s.runtimes.filter((r) => neededIds.has(r.id) && r.status !== 'Verified')
  const missingReq = configDeps.length
  const verifiedTotal = s.runtimes.filter((r) => r.status === 'Verified').length

  return `
    <div class="page-header">
      <div>
        <h1>${esc(t(lang, 'setup.title'))}</h1>
        <p>${esc(t(lang, 'setup.subtitle'))}</p>
      </div>
      <div class="header-actions">
        ${
          s.setupSub === 'pc'
            ? `<button type="button" class="btn sm" data-action="recheck-pc" ${s.checkingPc ? 'disabled' : ''}>${s.checkingPc ? 'Verificando...' : esc(t(lang, 'setup.recheck'))}</button>`
            : `
          <button type="button" class="btn sm" data-action="refresh-runtimes" ${s.downloadingRuntime ? 'disabled' : ''}>${esc(t(lang, 'setup.recheck'))}</button>
          ${
            s.downloadingRuntime
              ? `<button type="button" class="btn danger sm" data-action="cancel-runtime-download" ${s.cancellingRuntime ? 'disabled' : ''}>${s.cancellingRuntime ? (lang === 'en' ? 'Cancelling...' : 'Cancelando...') : (lang === 'en' ? 'Cancel Download' : 'Cancelar Download')}</button>`
              : missingEssential.length > 0
                ? `<button type="button" class="btn primary sm" data-action="install-all-runtimes">${lang === 'en' ? `Install Essentials (${missingEssential.length})` : `Instalar Essenciais (${missingEssential.length})`}</button>`
                : ''
          }
        `
        }
      </div>
    </div>

    <div class="subtabs">
      <button type="button" class="subtab ${s.setupSub === 'pc' ? 'active' : ''}" data-action="setup-sub" data-value="pc">
        <span>${esc(t(lang, 'setup.tabPc'))}</span>
        ${pcAlerts > 0 ? `<span class="subtab-badge">${pcAlerts}</span>` : `<span class="subtab-badge ok">OK</span>`}
      </button>
      <button type="button" class="subtab ${s.setupSub === 'runtimes' ? 'active' : ''}" data-action="setup-sub" data-value="runtimes">
        <span>${esc(t(lang, 'setup.tabRuntimes'))}</span>
        ${missingReq > 0 ? `<span class="subtab-badge">${missingReq}</span>` : `<span class="subtab-badge ok">${verifiedTotal} OK</span>`}
      </button>
    </div>

    ${
      s.setupSub === 'pc'
        ? `
      <div class="banner info">
        <div>
          <h3>${lang === 'en' ? 'Permission Transparency (UAC)' : 'Transparência de Permissões (UAC)'}</h3>
          <p>${
            lang === 'en'
              ? 'No system change is ever applied silently. Items marked with <strong>🛡 Requires Admin (UAC)</strong> display a detailed confirmation before requesting Windows elevation.'
              : 'Nenhuma alteração no sistema é feita sem seu aviso. Itens marcados com <strong>🛡 Requer Admin (UAC)</strong> exibem uma confirmação detalhada antes de solicitar elevação do Windows.'
          }</p>
        </div>
      </div>
      <div class="card">
        ${s.pcChecks.length > 0 ? s.pcChecks.map((c) => renderCheckRow(c, lang, s.applyingPcFixId)).join('') : `<div style="color:var(--fg-muted)">${lang === 'en' ? 'Running system diagnostics...' : 'Executando diagnóstico do sistema...'}</div>`}
      </div>
    `
        : `
      <div class="banner info">
        <div>
          <h3>${lang === 'en' ? 'When should I install each runtime?' : 'Quando instalar cada runtime?'}</h3>
          <p>${
            lang === 'en'
              ? `<strong>D3D12 Agility SDK &amp; SDL3</strong> are always required. <strong>NVIDIA DLSS</strong> enables DLSS upscaling; <strong>NVIDIA Streamline</strong> is required for <strong>DLSS Frame Generation (2×/3×/4×) &amp; Reflex</strong> (<strong>MFG-Unlocker</strong> is only for RTX 20/30/40 — never needed on RTX 50). The two optional <strong>DLSS 5 Neural Rendering</strong> packages live in separate folders and never conflict${gpuName ? ` (GPU: <strong>${esc(gpuName)}</strong>)` : ''}.`
              : `<strong>D3D12 Agility SDK e SDL3</strong> são obrigatórios. <strong>NVIDIA DLSS</strong> ativa o upscaling DLSS; <strong>NVIDIA Streamline</strong> é obrigatório para <strong>DLSS Frame Generation (2×/3×/4×) e Reflex</strong> (<strong>MFG-Unlocker</strong> é apenas para RTX 20/30/40 — não precisa na RTX 50). Os dois pacotes opcionais de <strong>DLSS 5 Neural Rendering</strong> ficam em pastas separadas e nunca entram em conflito${gpuName ? ` (GPU: <strong>${esc(gpuName)}</strong>)` : ''}.`
          }</p>
        </div>
      </div>
      <div class="card">
        ${s.runtimes
          .map((rt) => {
            const p = s.runtimeProgress[rt.id]
            const anyDownloading = Boolean(s.downloadingRuntime)
            const isThisDownloading = s.downloadingRuntime === rt.id || Boolean(p)
            const pct = p && p.total && p.total > 0 ? Math.min(100, Math.round((p.bytes / p.total) * 100)) : null
            const isRequiredForThisPc = neededIds.has(rt.id)
            const statusCls = isThisDownloading ? 'info' : rt.status === 'Verified' ? 'ok' : rt.status === 'Installed' ? 'warn' : isRequiredForThisPc ? 'bad' : ''
            const statusLbl = isThisDownloading
              ? (lang === 'en' ? (pct != null ? `Downloading ${pct}%` : 'Downloading...') : (pct != null ? `Baixando ${pct}%` : 'Baixando...'))
              : rt.status === 'Verified'
                ? 'SHA-256 OK'
                : rt.status === 'Installed'
                  ? (lang === 'en' ? 'Hash mismatch' : 'Hash diferente')
                  : isRequiredForThisPc
                    ? (lang === 'en' ? 'Recommended / Missing' : 'Faltando p/ seu PC')
                    : (lang === 'en' ? 'Optional' : 'Opcional')
            let nrHint = ''
            let mutedInstall = !isRequiredForThisPc
            if (rt.id === 'dlss-nr') {
              if (isRtx50) {
                nrHint = `<span class="pill info">${lang === 'en' ? 'Recommended for your RTX 50' : 'Recomendado p/ sua RTX 50'}</span>`
                mutedInstall = false
              } else if (isRtxLegacy) {
                nrHint = `<span class="pill">${lang === 'en' ? 'RTX 50 only (use openNR below)' : 'Só RTX 50 (use openNR abaixo)'}</span>`
                mutedInstall = true
              }
            } else if (rt.id === 'dlss-nr-compat') {
              if (isRtxLegacy) {
                nrHint = `<span class="pill info">${lang === 'en' ? 'Recommended for your RTX 20/30/40' : 'Recomendado p/ sua RTX 20/30/40'}</span>`
                mutedInstall = false
              } else if (isRtx50) {
                nrHint = `<span class="pill">${lang === 'en' ? 'RTX 20/30/40 only (not needed on RTX 50)' : 'Só RTX 20/30/40 (não precisa na RTX 50)'}</span>`
                mutedInstall = true
              }
            } else if (rt.id === 'mfg' && isRtx50) {
              nrHint = `<span class="pill">${lang === 'en' ? 'Not needed on RTX 50 (native MFG)' : 'Não precisa na RTX 50 (FG nativo)'}</span>`
              mutedInstall = true
            } else if (rt.id === 'dlss-int8' && isRtx50) {
              nrHint = `<span class="pill">${lang === 'en' ? 'RTX 20/30 only' : 'Só RTX 20/30'}</span>`
              mutedInstall = true
            } else if (rt.id === 'streamline' && (isRtx50 || isRtxLegacy)) {
              nrHint = `<span class="pill info">${lang === 'en' ? 'Required for DLSS FG' : 'Necessário p/ DLSS FG'}</span>`
            } else if (rt.id === 'presentmon') {
              nrHint = `<span class="pill info">${lang === 'en' ? 'Optional · Benchmarks (~1 MB)' : 'Opcional · Benchmarks (~1 MB)'}</span>`
              mutedInstall = false
            }
            return `
            <div class="setting-row runtime-row ${isThisDownloading ? 'downloading' : ''}">
              <div class="setting-info">
                <div class="setting-label">
                  ${esc(rt.title)}
                  <span class="pill ${statusCls}" data-rt-badge="${esc(rt.id)}">${statusLbl}</span>
                  ${nrHint}
                  <span class="pill" style="font-family:var(--font-mono)">${esc(rt.folder || '.\\')}</span>
                </div>
                <div class="setting-desc">${esc(rt.detail)}</div>
                ${!isThisDownloading && rt.missing.length ? `<div class="setting-desc" style="color:${isRequiredForThisPc ? 'var(--danger)' : 'var(--fg-muted)'}">${lang === 'en' ? 'Missing' : 'Faltando'}: ${esc(rt.missing.join(', '))}</div>` : ''}
                ${!isThisDownloading && rt.mismatched.length ? `<div class="setting-desc" style="color:var(--warn)">${lang === 'en' ? 'Hash mismatch vs official release' : 'Arquivo com hash diferente da versão oficial'}: ${esc(rt.mismatched.join(', '))}</div>` : ''}
                ${
                  isThisDownloading
                    ? `
                  <div class="rt-dl-box">
                    <div class="rt-dl-head">
                      <span data-rt-prog-msg="${esc(rt.id)}">${esc(runtimeMessage(p?.message ?? `Connecting: ${rt.title}`, lang === 'en'))}</span>
                      <span class="rt-dl-pct" data-rt-prog-pct="${esc(rt.id)}">${pct != null ? `${pct}%` : (lang === 'en' ? 'Working...' : 'Em andamento...')}</span>
                    </div>
                    <div class="progress-track" style="margin-top:6px"><div class="progress-fill ${pct == null ? 'indeterminate' : ''}" data-rt-prog-fill="${esc(rt.id)}" style="width:${pct ?? 100}%"></div></div>
                    <div class="rt-dl-meta" data-rt-prog-meta="${esc(rt.id)}">${p && p.total ? `${fmtBytes(p.bytes)} / ${fmtBytes(p.total)}` : p && p.bytes > 0 ? `${fmtBytes(p.bytes)} ${lang === 'en' ? 'downloaded' : 'baixados'}` : (lang === 'en' ? 'Connecting to official server...' : 'Conectando ao servidor oficial...')}</div>
                  </div>
                `
                    : ''
                }
              </div>
              <div class="setting-ctrl">
                ${
                  isThisDownloading
                    ? `<button type="button" class="btn danger sm" data-action="cancel-runtime-download" ${s.cancellingRuntime ? 'disabled' : ''}>${s.cancellingRuntime ? (lang === 'en' ? 'Cancelling...' : 'Cancelando...') : (lang === 'en' ? 'Cancel' : 'Cancelar')}</button>`
                    : rt.status !== 'Verified'
                      ? `<button type="button" class="btn ${mutedInstall ? '' : 'primary'} sm" data-action="install-runtime" data-id="${esc(rt.id)}" ${anyDownloading ? 'disabled' : ''}>${rt.status === 'Installed' ? (lang === 'en' ? 'Update' : 'Atualizar') : (lang === 'en' ? 'Install' : 'Instalar')}</button>`
                      : ''
                }
                <button type="button" class="btn sm" data-action="import-runtime" data-id="${esc(rt.id)}" ${anyDownloading ? 'disabled' : ''}>${lang === 'en' ? 'Import' : 'Importar'}</button>
              </div>
            </div>
          `
          })
          .join('')}
      </div>
    `
    }
  `
}

function renderControlsTab(s: AppState): string {
  const lang = getLang(s)
  const en = lang === 'en'
  const cfg = s.config!
  const b = s.bindings?.bindings

  const keyGroups: { title: string; keys: [string, string][] }[] = [
    {
      title: en ? 'Movement & Camera' : 'Movimento & Câmera',
      keys: [
        ['MoveUp', en ? 'Forward' : 'Frente'],
        ['MoveDown', en ? 'Backward' : 'Trás'],
        ['MoveLeft', en ? 'Left' : 'Esquerda'],
        ['MoveRight', en ? 'Right' : 'Direita'],
        ['Sprint', en ? 'Sprint (extra)' : 'Correr (extra)'],
        ['Dive', en ? 'Dive / Crouch' : 'Mergulhar / Agachar'],
        ['LookUp', en ? 'Look Up' : 'Olhar Cima'],
        ['LookDown', en ? 'Look Down' : 'Olhar Baixo'],
        ['LookLeft', en ? 'Look Left' : 'Olhar Esq.'],
        ['LookRight', en ? 'Look Right' : 'Olhar Dir.'],
      ],
    },
    {
      title: en ? 'Combat & Core Actions' : 'Combate & Ações Principais',
      keys: [
        ['RT', en ? 'Shoot / Accelerate (RT)' : 'Atirar / Acelerar (RT)'],
        ['LT', en ? 'Aim / Brake (LT)' : 'Mirar / Frear (LT)'],
        ['A', en ? 'Sprint / Accept (A/✕)' : 'Correr / Aceitar (A/✕)'],
        ['B', en ? 'Reload / Back (B/○)' : 'Recarregar / Voltar (B/○)'],
        ['X', en ? 'Jump / Climb (X/□)' : 'Pular / Escalar (X/□)'],
        ['Y', en ? 'Enter Vehicle (Y/△)' : 'Entrar Veículo (Y/△)'],
        ['LB', en ? 'Weapon Wheel (LB/L1)' : 'Roda de Armas (LB/L1)'],
        ['RB', en ? 'Cover (RB/R1)' : 'Cobertura (RB/R1)'],
        ['LS', en ? 'Stealth / Horn (L3)' : 'Furtivo / Buzina (L3)'],
        ['RS', en ? 'Look Back (R3)' : 'Olhar Trás (R3)'],
        ['QuickThrow', en ? 'Quick Throw' : 'Arremesso Rápido'],
        ['SwitchShoulder', en ? 'Switch Shoulder' : 'Trocar Ombro'],
        ['Focus', en ? 'Special / Focus' : 'Habilidade / Foco'],
      ],
    },
    {
      title: en ? 'Vehicles & Aircraft' : 'Veículos & Aeronaves',
      keys: [
        ['Handbrake', en ? 'Handbrake' : 'Freio de Mão'],
        ['VehicleAim', en ? 'Vehicle Aim' : 'Mirar no Veículo'],
        ['Headlights', en ? 'Headlights' : 'Faróis'],
        ['AircraftYawLeft', en ? 'Yaw Left (Aircraft)' : 'Leme Esq. (Aeronave)'],
        ['AircraftYawRight', en ? 'Yaw Right (Aircraft)' : 'Leme Dir. (Aeronave)'],
        ['RightStickMouse', en ? 'Right Stick Mouse' : 'Mouse no Analógico Dir.'],
      ],
    },
    {
      title: en ? 'Menus & D-Pad' : 'Menus & D-Pad',
      keys: [
        ['Menu', 'Pause / Menu'],
        ['View', en ? 'Camera / Map (View)' : 'Câmera / Mapa (View)'],
        ['DpadUp', en ? 'D-Pad Up (Phone)' : 'D-Pad Cima (Celular)'],
        ['DpadDown', en ? 'D-Pad Down' : 'D-Pad Baixo'],
        ['DpadLeft', en ? 'D-Pad Left' : 'D-Pad Esquerda'],
        ['DpadRight', en ? 'D-Pad Right / Interact' : 'D-Pad Direita / Interagir'],
      ],
    },
  ]

  return `
    <div class="page-header">
      <div>
        <h1>${en ? 'Controls — Xbox, PS4, PS5 &amp; Keyboard/Mouse' : 'Controles — Xbox, PS4, PS5 &amp; Teclado/Mouse'}</h1>
        <p>${en ? 'Configure native DualSense (PS5), DualShock 4 (PS4), Xbox controllers, and all PC keybindings.' : 'Configure recursos nativos do DualSense (PS5), DualShock 4 (PS4), controles Xbox e todas as teclas do PC.'}</p>
      </div>
      <div class="header-actions">
        <button type="button" class="btn sm" data-action="reset-bindings">${en ? 'Restore Default Keys' : 'Restaurar Teclas Padrão'}</button>
      </div>
    </div>

    <div class="card">
      <div class="card-title"><span>${en ? 'General Profile &amp; On-Screen Button Prompts' : 'Perfil Geral &amp; Ícones de Botões na Tela'}</span></div>
      ${
        b
          ? `
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${en ? 'Button Prompts' : 'Ícones de Botões (Prompts)'}</div>
            <div class="setting-desc">${en ? 'Selects which button icons appear in-game (Auto switches automatically between Keyboard, Xbox, and PlayStation).' : 'Define quais ícones aparecem na interface do jogo (Auto alterna entre Teclado, Xbox e PlayStation automaticamente).'}</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons('bind-prompts', b.prompts, [
              { value: 'auto', label: 'Auto' },
              { value: 'keys', label: en ? 'Keyboard / Mouse' : 'Teclado / Mouse' },
              { value: 'xbox', label: 'Xbox' },
              { value: 'playstation', label: 'PS4 / PS5' },
            ])}
          </div>
        </div>
      `
          : ''
      }
      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${en ? 'PlayStation Input Mode (DualShock 4 / DualSense)' : 'Modo de Leitura PlayStation (DualShock 4 / DualSense)'}</div>
          <div class="setting-desc">${en ? 'Native HID enables adaptive triggers, haptics, touchpad, and lightbar over USB or Bluetooth (Xbox controllers automatically use XInput/SDL).' : 'HID Nativo ativa gatilhos adaptativos, haptics, touchpad e lightbar via USB ou Bluetooth (controles Xbox usam XInput/SDL automaticamente).'}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-ps-driver', cfg.launch.psDriverMode || 'hid', [
            { value: 'hid', label: en ? 'Native HID (Recommended)' : 'HID Nativo (Recomendado)' },
            { value: 'sdl', label: en ? 'Via SDL3' : 'Via SDL3' },
            { value: 'off', label: en ? 'Disable HID (XInput)' : 'Desligar HID (XInput)' },
          ])}
        </div>
      </div>
    </div>

    <div class="card">
      <div class="card-title"><span>PlayStation 5 DualSense &amp; PlayStation 4 DualShock</span></div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${en ? 'Adaptive Triggers (PS5)' : 'Gatilhos Adaptativos (PS5)'}</div>
          <div class="setting-desc">${en ? 'Creates realistic L2/R2 trigger resistance when accelerating vehicles and firing weapons on DualSense. <strong>Auto</strong> activates automatically on PS5 and does not affect Xbox controllers.' : 'Cria resistência realista nos gatilhos L2/R2 ao acelerar carros e disparar armas no DualSense. <strong>Auto</strong> liga sozinho no PS5 e não interfere em controles Xbox.'}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons(
            'launch-ds-triggers',
            cfg.launch.dsTriggersMode || 'auto',
            isAdvanced(s)
              ? [
                  { value: 'auto', label: 'Auto' },
                  { value: 'on', label: en ? 'Force On' : 'Forçar On' },
                  { value: 'off', label: 'Off' },
                  { value: 'test', label: en ? 'Strong Test' : 'Teste Forte' },
                  { value: 'demo', label: 'Demo PS5' },
                ]
              : [
                  { value: 'auto', label: en ? 'Auto (Recommended)' : 'Auto (Recomendado)' },
                  { value: 'on', label: en ? 'Always On' : 'Sempre Ligado' },
                  { value: 'off', label: en ? 'Off' : 'Desligado' },
                ],
          )}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${en ? 'Trigger Strength &amp; Feel' : 'Força &amp; Sensação dos Gatilhos'}</div>
          <div class="setting-desc">${en ? 'How heavy L2/R2 triggers feel on DualSense. <strong>Default Rumble</strong> = progressive resistance + vibration; <strong>Wall</strong> = firm mechanical trigger stop.' : 'Quão pesados os gatilhos L2/R2 ficam no DualSense. <strong>Rumble Padrão</strong> = resistência progressiva + vibração; <strong>Wall</strong> = trava seca firme estilo gatilho mecânico.'}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-ds-strength', cfg.launch.dsTriggerStrength || 'strong', [
            { value: 'off', label: 'Off' },
            { value: 'weak', label: en ? 'Weak' : 'Fraco' },
            { value: 'medium', label: en ? 'Medium' : 'Médio' },
            { value: 'strong', label: en ? 'Strong' : 'Forte' },
          ])}
          ${segButtons('launch-ds-rumble', cfg.launch.dsTriggerRumble || 'default', [
            { value: 'default', label: en ? 'Default Rumble' : 'Rumble Padrão' },
            { value: 'wall', label: en ? 'Wall (Firm Stop)' : 'Wall (Trava)' },
          ])}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${en ? 'HD Vibration / Haptics (PS5 USB)' : 'Vibração HD / Haptics (PS5 USB)'}</div>
          <div class="setting-desc">${en ? 'Streams impacts, engine rumble, and footsteps in high definition through DualSense actuators (requires USB cable with controller audio enabled in Windows).' : 'Transmite impactos, motor do carro e passos em alta definição pelos atuadores do DualSense (requer controle conectado via cabo USB com áudio do controle ativo no Windows).'}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-ds-haptics', cfg.launch.dsHapticsMode || 'auto', [
            { value: 'auto', label: 'Auto' },
            { value: 'on', label: en ? 'Force On' : 'Forçar On' },
            { value: 'off', label: 'Off' },
          ])}
          ${
            isAdvanced(s)
              ? `
          <select data-action="launch-haptics-gain">
            <option value="" ${cfg.launch.hapticsGainDb == null ? 'selected' : ''}>${en ? 'Gain: Auto' : 'Ganho: Auto'}</option>
            ${[-12, -6, -3, 0, 3, 6, 12].map((db) => `<option value="${db}" ${cfg.launch.hapticsGainDb === db ? 'selected' : ''}>${db > 0 ? `+${db}` : db} dB</option>`).join('')}
          </select>
          `
              : ''
          }
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${en ? 'Capacitive Touchpad (PS4 / PS5)' : 'Touchpad Capacitivo (PS4 / PS5)'}</div>
          <div class="setting-desc">${en ? '<strong>Auto</strong> = drag/zoom map + swipe for D-Pad; <strong>Split</strong> = left click opens View/Map and right opens Menu; <strong>Map Only</strong> = map navigation only.' : '<strong>Auto</strong> = arrastar/dar zoom no mapa + deslizar para D-Pad; <strong>Split</strong> = clicar lado esquerdo abre View/Mapa e direito abre Menu; <strong>Só Mapa</strong> = apenas navegação no mapa.'}</div>
        </div>
        <div class="setting-ctrl">
          ${segButtons('launch-ds-touchpad', cfg.launch.dsTouchpad || 'auto', [
            { value: 'auto', label: en ? 'Auto (Map + Swipes)' : 'Auto (Mapa + Swipes)' },
            { value: 'split', label: en ? 'Split (Left/Right)' : 'Split (Esq/Dir)' },
            { value: 'map', label: en ? 'Map Only' : 'Só Mapa' },
            { value: 'off', label: 'Off' },
          ])}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-info">
          <div class="setting-label">${en ? 'Lightbar (PS4 &amp; PS5)' : 'Barra de Luz / Lightbar (PS4 &amp; PS5)'}</div>
          <div class="setting-desc">${en ? 'Controller LED color (<strong>Dynamic</strong> flashes red/blue with police chases and matches the active character).' : 'Cor da LED do controle (<strong>Dinâmica</strong> pisca azul/vermelho com a polícia e acompanha o personagem).'}</div>
        </div>
        <div class="setting-ctrl">
          <select data-action="launch-select" data-key="dsLightbar">
            ${[
              ['dynamic', en ? 'Dynamic (in-game)' : 'Dinâmica (do jogo)'],
              ['off', en ? 'Off' : 'Desligada'],
              ['#38bdf8', 'reMono Cyan'],
              ['#f472b6', 'Neon Magenta'],
              ['blue', en ? 'Blue' : 'Azul'],
              ['red', en ? 'Red' : 'Vermelho'],
              ['green', en ? 'Green' : 'Verde'],
              ['purple', en ? 'Purple' : 'Roxo'],
              ['white', en ? 'White' : 'Branco'],
            ]
              .map(([v, lbl]) => `<option value="${v}" ${cfg.launch.dsLightbar === v ? 'selected' : ''}>${lbl}</option>`)
              .join('')}
          </select>
        </div>
      </div>
    </div>

    ${
      b
        ? `
      <div class="card">
        <div class="card-title">
          <span>${en ? 'Keyboard &amp; Mouse (bindings.ini)' : 'Teclado &amp; Mouse (bindings.ini)'}</span>
          <span class="pill" style="font-family:var(--font-mono)">${esc(s.bindings?.path ?? '')}</span>
        </div>
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">${en ? '1:1 Native Aim (NativeAim)' : 'Mira Nativa 1:1 (NativeAim)'}</div><div class="setting-desc">${en ? 'Direct raw mouse input without analog stick acceleration.' : 'Movimento direto de mouse sem aceleração de analógico.'}</div></div>
          <div class="setting-ctrl">${toggleBtn('bind-toggle', b.nativeAim, 'nativeAim')}</div>
        </div>
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">${en ? 'Sensitivity (Camera / 1:1 Aim)' : 'Sensibilidade (Câmera / Mira 1:1)'}</div><div class="setting-desc">${en ? 'Fine-tuning (in-game, press [ and ] to adjust aim sensitivity live).' : 'Ajuste fino (no jogo, use [ e ] para ajustar a mira ao vivo).'}</div></div>
          <div class="setting-ctrl">
            <span style="font-size:12px;color:var(--fg-muted)">Cam:</span>
            <input type="number" step="0.005" style="width:82px" value="${b.sensitivity}" data-action="bind-num" data-key="sensitivity">
            <span style="font-size:12px;color:var(--fg-muted)">${en ? 'Aim:' : 'Mira:'}</span>
            <input type="number" step="0.0001" style="width:88px" value="${b.aimSensitivity}" data-action="bind-num" data-key="aimSensitivity">
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">${en ? 'Invert Y-Axis / Menu Mouse / Weapon Scroll' : 'Inverter Eixo Y / Mouse nos Menus / Scroll de Armas'}</div><div class="setting-desc">${en ? 'General mouse preferences and native PC actions.' : 'Preferências gerais de mouse e ações nativas PC.'}</div></div>
          <div class="setting-ctrl">
            <span style="font-size:11.5px;color:var(--fg-muted)">Inv Y:</span>${toggleBtn('bind-toggle', b.invertY, 'invertY')}
            <span style="font-size:11.5px;color:var(--fg-muted)">Menus:</span>${toggleBtn('bind-toggle', b.menuMouse, 'menuMouse')}
            <span style="font-size:11.5px;color:var(--fg-muted)">Scroll:</span>${toggleBtn('bind-toggle', b.wheelWeaponSwitch, 'wheelWeaponSwitch')}
            <span style="font-size:11.5px;color:var(--fg-muted)">${en ? 'Native:' : 'Nativo:'}</span>${toggleBtn('bind-toggle', b.nativeActions, 'nativeActions')}
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">${en ? 'Keyboard Steering &amp; Vehicle Auto-Center' : 'Direção por Teclado &amp; Auto-Centro de Veículo'}</div><div class="setting-desc">${en ? 'Smooth WASD steering and automatic camera centering while driving (F8 in-game).' : 'Curva suave no WASD e retorno automático da câmera ao dirigir (F8 no jogo).'}</div></div>
          <div class="setting-ctrl">
            ${toggleBtn('bind-toggle', b.keyboardDriving, 'keyboardDriving')}
            ${segButtons('bind-autocenter', b.vehicleAutoCenter, [
              { value: 'auto', label: 'Auto' },
              { value: 'off', label: 'Off' },
              { value: 'on', label: 'On' },
            ])}
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">${en ? 'Sprint Mode (SprintMode)' : 'Modo de Corrida (SprintMode)'}</div><div class="setting-desc">${en ? 'How the sprint key behaves on keyboard.' : 'Como o botão de correr funciona no teclado.'}</div></div>
          <div class="setting-ctrl">
            ${segButtons('bind-sprint', b.sprintMode, [
              { value: 'tap', label: 'Tap' },
              { value: 'hold', label: 'Hold' },
              { value: 'click', label: 'Click' },
              { value: 'holda', label: 'Hold A' },
            ])}
          </div>
        </div>
      </div>

      ${keyGroups
        .map(
          (grp) => `
        <div class="card">
          <div class="card-title">
            <span>${esc(grp.title)}</span>
            <span style="font-size:11px;text-transform:none;font-weight:500">${en ? 'Click <strong>Capture</strong> (or <strong>+</strong>) and press any key, mouse button (Mouse1–5), or wheel' : 'Clique em <strong>Capturar</strong> (ou <strong>+</strong>) e pressione qualquer tecla, botão do mouse (Mouse1–5) ou scroll'}</span>
          </div>
          <div class="keybind-grid">
            ${grp.keys
              .map(([k, lbl]) => {
                const list = b.keys[k] ?? []
                const isCapReplace = s.capturingBind?.action === k && !s.capturingBind.append
                const isCapAppend = s.capturingBind?.action === k && s.capturingBind.append
                return `
              <div class="keybind-cell">
                <span>${esc(lbl)}</span>
                <div class="keybind-capture">
                  ${list
                    .map(
                      (tok) => `
                    <span class="key-chip">
                      ${esc(tok)}
                      <button type="button" class="key-chip-rm" title="${en ? 'Remove' : 'Remover'} ${esc(tok)}" data-action="remove-bind-token" data-key="${esc(k)}" data-value="${esc(tok)}">&times;</button>
                    </span>
                  `,
                    )
                    .join('')}
                  <button type="button" class="key-capture-btn ${isCapReplace ? 'listening' : ''}" data-action="start-bind-capture" data-key="${esc(k)}" data-append="0">
                    ${isCapReplace ? (en ? 'Press key / mouse... (Esc)' : 'Pressione tecla / mouse... (Esc)') : list.length > 0 ? (en ? 'Change' : 'Trocar') : en ? 'Capture' : 'Capturar'}
                  </button>
                  ${
                    list.length > 0 && !isCapReplace
                      ? `<button type="button" class="key-capture-btn ${isCapAppend ? 'listening' : ''}" data-action="start-bind-capture" data-key="${esc(k)}" data-append="1" title="${en ? 'Add secondary key' : 'Adicionar tecla secundária'}">${isCapAppend ? (en ? 'Press...' : 'Pressione...') : '+'}</button>`
                      : ''
                  }
                </div>
              </div>
            `
              })
              .join('')}
          </div>
        </div>
      `,
        )
        .join('')}
    `
        : '<div class="card">Carregando bindings.ini...</div>'
    }
  `
}

function renderSettingsTab(s: AppState): string {
  const lang = getLang(s)
  const cfg = s.config!
  const hw = s.hardware
  const rawRes = ['default', ...[...(s.definitions.find((d) => d.key === 'resolution')?.choices ?? [])].reverse()]
  const RESOLUTIONS = filterResolutionsForMode(rawRes, cfg.launch.resolution, hw, isAdvanced(s))
  const resAspectWarn = aspectMismatchNote(cfg.launch.resolution, hw, lang)
  const UPSCALER_MODES = ['default', ...(s.definitions.find((d) => d.key === 'upscaler_mode')?.choices ?? [])]
  const seriesS = cfg.launch.console === 'series-s'
  const upscaler = s.settings['upscaler'] ?? 'default'
  const upscalerMode = s.settings['upscaler_mode'] ?? 'default'
  const fg = s.settings['frame_generation'] ?? 'default'
  const fgGen = s.settings['frame_generator'] ?? 'default'
  const fpsCap = s.settings['frame_rate'] ?? 'default'
  const nrMode = s.settings['neural_rendering'] ?? 'off'
  const nrScale = s.settings['neural_rendering_scale'] ?? '100%'
  const displayMode = s.settings['display_mode'] ?? 'default'
  const hdrMode = s.settings['hdr'] ?? 'default'
  const preloadSelected = cfg.launch.preloadNoDepth || 'auto'
  const preloadRec = hw?.recommendedPreload ?? 'auto'

  const defByKey = (k: string) => s.definitions.find((d) => d.key === k)
  const hitCls = (key: string) => (s.highlightKey === key ? ' spotlight-hit' : '')
  const renderDefRow = (d: (typeof s.definitions)[number], customLabel?: string, customDesc?: string) => {
    if (d.advanced && !isAdvanced(s)) return ''
    const cur = s.settings[d.key] ?? 'default'
    const defLabel = defaultOptionLabel(d, seriesS, lang)
    const reflexHint =
      d.key === 'reflex'
        ? lang === 'en'
          ? 'Use Default (On) whenever DLSS Frame Generation is active. With FG OFF or on 8 GB VRAM GPUs, Off yields smoother 1% Low; avoid Boost when VRAM-limited.'
          : 'Use Padrão (Ligado) sempre que o DLSS Frame Generation estiver ativo. Com FG OFF ou em GPU de 8 GB VRAM, Desligado entrega 1% Low mais liso; evite Boost sob limite de VRAM.'
        : undefined
    return `
      <div class="setting-row${hitCls(d.key)}" data-setting-key="${esc(d.key)}">
        <div class="setting-info">
          <div class="setting-label">
            ${esc(customLabel ?? d.label)}
            ${renderImpactBadges(d.key, d.advanced, lang)}
          </div>
          <div class="setting-desc">${esc(customDesc ?? reflexHint ?? d.description)}</div>
        </div>
        <div class="setting-ctrl">
          <select data-action="setting-any" data-key="${esc(d.key)}">
            <option value="default" ${cur === 'default' ? 'selected' : ''}>${esc(defLabel)}</option>
            ${d.choices.map((c) => `<option value="${esc(c)}" ${cur === c ? 'selected' : ''}>${esc(formatSettingChoiceLabel(c, lang))}</option>`).join('')}
          </select>
        </div>
      </div>
    `
  }
  const renderDefList = (defs: typeof s.definitions) => defs.map((d) => renderDefRow(d)).join('')

  let body = ''
  if (s.settingsSub === 'principais') {
    const worldEntries: [string, string, string][] = [
      ['draw_scale', lang === 'en' ? 'Draw Distance (Render Scale)' : 'Distância de Renderização (Draw Distance)', lang === 'en' ? 'Controls object, vegetation, and world LOD distance (100% = console default).' : 'Controla a distância de objetos, vegetação e nível de detalhe do mapa (100% = fiel ao console).'],
      ['traffic_density', lang === 'en' ? 'Traffic Density (Vehicles)' : 'Densidade de Trânsito (Veículos)', lang === 'en' ? 'Live adjustment for street and parked vehicle density (100% = console default).' : 'Ajusta ao vivo a quantidade de carros nas ruas e estacionados (100% = padrão console).'],
      ['crowd_density', lang === 'en' ? 'Crowd Density (Pedestrians)' : 'Densidade de Multidão (Pedestres)', lang === 'en' ? 'Live adjustment for pedestrian population on sidewalks and beaches (100% = console default).' : 'Ajusta ao vivo a população de pedestres nas calçadas e praias (100% = padrão console).'],
      ['texture_detail', lang === 'en' ? 'Texture Detail' : 'Detalhe das Texturas', lang === 'en' ? 'Keep Full for maximum fidelity or reduce 1–2 levels on 6–8 GB GPUs.' : 'Deixe em Full para fidelidade máxima ou reduza 1–2 níveis em placas com 6–8 GB de VRAM.'],
      ['tree_quality', lang === 'en' ? 'Full 3D Trees (Tree Quality)' : 'Árvores 3D Completas (Qualidade das Árvores)', lang === 'en' ? 'Controls 3D foliage detail and zero pop-in reach in Modern (High = 1.5× 3D reach, Ultra = 2× Full 3D Trees).' : 'Controla o detalhe da vegetação 3D e o alcance sem pop-in no Modern (Alto = 1,5× alcance 3D, Ultra = 2× Árvores 3D Completas).'],
      ['first_person', lang === 'en' ? 'First-Person Camera' : 'Câmera em Primeira Pessoa', lang === 'en' ? 'Enables first-person view on foot and driving (press F7 in-game to toggle live).' : 'Ativa visão em primeira pessoa a pé e dirigindo (tecla F7 alterna ao vivo).'],
      ['first_person_fov', lang === 'en' ? 'First-Person Field of View (FOV)' : 'Campo de Visão (FOV 1ª Pessoa)', lang === 'en' ? 'Horizontal angle in degrees for the first-person camera (70° to 120°).' : 'Ângulo horizontal em graus da câmera em primeira pessoa (70° a 120°).'],
    ]
    const worldHtml = worldEntries
      .map(([k, lbl, desc]) => {
        const d = defByKey(k)
        return d ? renderDefRow(d, lbl, desc) : ''
      })
      .join('')

    const handledInOtherTabs = new Set([
      'resolution',
      'display_mode',
      'hdr',
      'frame_rate',
      'upscaler',
      'upscaler_mode',
      'upscaler_sharpening',
      'upscaler_sharpener',
      'ray_reconstruction',
      'neural_rendering',
      'neural_rendering_scale',
      'frame_generation',
      'frame_generator',
      'reflex',
      'frame_warp',
      'panel_scale',
      ...worldEntries.map(([k]) => k),
    ])
    const postDefs = s.definitions.filter((d) => !d.launchOnly && !d.advanced && !handledInOtherTabs.has(d.key))

    body = `
      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Display, Resolution &amp; Console' : 'Tela, Resolução &amp; Console'}</span></div>
        <div class="setting-row${hitCls('console')}" data-setting-key="console">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Console Profile' : 'Perfil de Console'} ${renderImpactBadges('console', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Series X delivers standard quality; PS5 Pro upgrades 48 RT/shadow/texture keys (+~1.05 GB VRAM); Series S reduces VRAM/CPU load.' : 'Series X entrega qualidade padrão; PS5 Pro eleva 48 ajustes de RT/sombras/texturas (+~1,05 GB VRAM); Series S economiza VRAM/CPU.'}</div></div>
          <div class="setting-ctrl">
            ${segButtons('launch-console', effectiveConsoleProfile(s), [
              { value: 'series-x', label: 'Xbox Series X' },
              {
                value: 'ps5-pro',
                label: 'PS5 Pro',
                title:
                  lang === 'en'
                    ? 'Series X base + PS5 Pro Ultra/High preset (+~1.05 GB VRAM, 12 GB+ recommended)'
                    : 'Base Series X + preset PS5 Pro Ultra/High (+~1,05 GB VRAM, recomendado 12 GB+)',
              },
              { value: 'series-s', label: 'Xbox Series S' },
            ])}
          </div>
        </div>
        <div class="setting-row${hitCls('resolution')}" data-setting-key="resolution">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Output Resolution' : 'Resolução de Saída'} ${renderImpactBadges('resolution', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Sets the actual output window/display resolution (LARP_RESOLUTION).' : 'Define a resolução real da janela/tela (LARP_RESOLUTION).'}</div>${resAspectWarn ? `<div class="inline-alert warn" style="margin-top:6px">${esc(resAspectWarn)}</div>` : ''}</div>
          <div class="setting-ctrl">
            <select data-action="launch-resolution">
              ${RESOLUTIONS.map((r) => `<option value="${r}" ${cfg.launch.resolution === r ? 'selected' : ''}>${esc(formatResolutionOption(r, lang, resolveAutoResolution('default', cfg.launch.console, cfg.launch.ultrawide, hw)))}</option>`).join('')}
            </select>
          </div>
        </div>
        <div class="setting-row${hitCls('display_mode')}" data-setting-key="display_mode">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Display Mode (Fullscreen / Windowed)' : 'Modo de Tela (Fullscreen / Janela)'} ${renderImpactBadges('display_mode', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Borderless Fullscreen uses Direct Flip with instant Alt+Tab (Alt+Enter toggles in-game).' : 'Tela Cheia sem Bordas usa Direct Flip com Alt+Tab instantâneo (Alt+Enter alterna no jogo).'}</div></div>
          <div class="setting-ctrl">
            ${segButtons('setting-display_mode', displayMode, [
              { value: 'default', label: lang === 'en' ? 'Default (Fullscreen)' : 'Padrão (Tela Cheia)' },
              { value: 'borderless', label: lang === 'en' ? 'Borderless Fullscreen' : 'Tela Cheia (Borderless)' },
              { value: 'windowed', label: lang === 'en' ? 'Windowed' : 'Janela' },
            ])}
          </div>
        </div>
        <div class="setting-row${hitCls('hdr')}" data-setting-key="hdr">
          <div class="setting-info"><div class="setting-label">HDR10 ${renderImpactBadges('hdr', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'BT.2020 PQ output (requires Windows HDR enabled; falls back to SDR automatically).' : 'Saída BT.2020 PQ (requer HDR ativado no Windows; volta para SDR se o monitor não suportar).'}</div></div>
          <div class="setting-ctrl">
            ${segButtons('setting-hdr', hdrMode, [
              { value: 'default', label: lang === 'en' ? 'Default (Off)' : 'Padrão (Off)' },
              { value: 'off', label: 'Off' },
              { value: 'on', label: 'On (HDR10)' },
            ])}
          </div>
        </div>
        <div class="setting-row${hitCls('frame_rate')}" data-setting-key="frame_rate">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Native FPS Cap' : 'Limite de FPS'} ${renderImpactBadges('frame_rate', false, lang)}</div><div class="setting-desc">${lang === 'en' ? '<strong>Console (30)</strong> matches Xbox pacing; <strong>60 / 90 / 120</strong> unlock high-refresh PC play.' : '<strong>Console (30)</strong> mantém a trava do Xbox; <strong>60 / 90 / 120</strong> destravam alto FPS no PC.'}</div></div>
          <div class="setting-ctrl">
            ${segButtons(
              'setting-frame_rate',
              fpsCap,
              FPS_CAPS.map((f) => ({ value: f, label: f === 'default' ? 'Console (30)' : f })),
            )}
          </div>
        </div>
        <div class="setting-row${hitCls('vsync_group')}" data-setting-key="vsync_group">
          <div class="setting-info"><div class="setting-label">VSync · Allow Tearing (VRR) · Ultrawide ${renderImpactBadges('vsync_group', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Keep VSync OFF + Tearing ON for lowest latency on G-Sync/FreeSync displays.' : 'Deixe VSync OFF + Tearing ON para menor latência em monitores G-Sync/FreeSync.'}</div></div>
          <div class="setting-ctrl">
            <span style="font-size:11.5px;color:var(--fg-muted)">VSync:</span>${toggleBtn('launch-toggle', cfg.launch.vsync, 'vsync')}
            <span style="font-size:11.5px;color:var(--fg-muted)">Tearing:</span>${toggleBtn('launch-toggle', cfg.launch.allowTearing, 'allowTearing')}
            <span style="font-size:11.5px;color:var(--fg-muted)">Ultrawide:</span>${toggleBtn('launch-toggle', cfg.launch.ultrawide, 'ultrawide')}
          </div>
        </div>
      </div>

      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Ray Tracing, World, Draw Distance &amp; Population' : 'Ray Tracing, Mundo, Distância de Renderização &amp; População'}</span></div>
        ${renderRtPresetRow(s)}
        ${worldHtml}
      </div>

      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Camera Effects & Post-Processing' : 'Efeitos de Câmera & Pós-Processamento'}</span></div>
        ${renderDefList(postDefs)}
      </div>

      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Integrations' : 'Integrações'}</span></div>
        <div class="setting-row${hitCls('discord_rpc')}" data-setting-key="discord_rpc">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Discord Rich Presence (Built-in)' : 'Discord Rich Presence (Integrado)'}
              <span class="pill ${cfg.launch.discordRpc ? 'ok' : ''}">${cfg.launch.discordRpc ? (lang === 'en' ? 'On' : 'Ativo') : (lang === 'en' ? 'Off' : 'Desligado')}</span>
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Optional native IPC status showing only generic reMono runtime info (version, profile, resolution, GPU). Paste your own free Discord Application ID below.'
                : 'Status opcional nativo exibindo apenas dados genéricos do reMono (versão, perfil, resolução e GPU). Cole abaixo seu próprio Discord Application ID gratuito.'
            }</div>
            <input type="text" class="input" style="margin-top:8px;max-width:280px;font-family:var(--font-mono);font-size:12px" placeholder="${lang === 'en' ? 'Discord Application ID (digits)' : 'Discord Application ID (dígitos)'}" value="${esc(cfg.launch.discordRpcAppId ?? '')}" data-input="discord-rpc-app-id" />
          </div>
          <div class="setting-ctrl">${toggleBtn('toggle-discord-rpc', Boolean(cfg.launch.discordRpc), 'discordRpc')}</div>
        </div>
      </div>
    `
  } else if (s.settingsSub === 'upscaling') {
    const upExtraKeys = !hw || hw.supportsDlss || isAdvanced(s)
      ? ['upscaler_sharpening', 'upscaler_sharpener', 'ray_reconstruction', 'reflex']
      : ['upscaler_sharpening', 'upscaler_sharpener', 'reflex']
    const upExtra = upExtraKeys
      .map((k) => defByKey(k))
      .filter((d): d is NonNullable<typeof d> => Boolean(d))
    const upDeps = collectMissingConfigDeps(s, lang)
    body = `
      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Super Resolution (DLSS · FSR · XeSS)' : 'Super Resolução (DLSS · FSR · XeSS)'}</span></div>
        <div class="setting-row${hitCls('upscaler')}" data-setting-key="upscaler">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Upscaler & Quality' : 'Upscaler & Qualidade'}
              <span class="pill info render-est-pill">${esc(estimateRenderResolution(resolveAutoResolution(cfg.launch.resolution, cfg.launch.console, cfg.launch.ultrawide, hw), upscaler, upscalerMode, Boolean(nativeBlockedReason(s, seriesS, upscaler, cfg.launch.resolution, lang)), lang))}</span>
              ${renderImpactBadges('upscaler', false, lang)}
            </div>
            <div class="setting-desc">${lang === 'en' ? 'DLSS is recommended on GeForce RTX; Quality balances sharpness and FPS.' : 'DLSS é recomendado em GeForce RTX; Quality oferece a melhor relação entre nitidez e FPS.'}</div>
            ${nativeFallbackPill(upscalerMode, nativeBlockedReason(s, seriesS, upscaler, cfg.launch.resolution, lang), lang)}
            ${renderInlineDepAlerts(s, upDeps, 'upscaler', lang)}
            ${
              cfg.launch.useAnrOptiscaler
                ? `<div style="margin-top:4px;font-size:11.5px;color:var(--accent)">${
                    lang === 'en'
                      ? 'Upscaler managed by OptiScaler (ANR) — press Insert in-game to change.'
                      : 'Upscaler gerenciado pelo OptiScaler (ANR) — pressione Insert dentro do jogo para alterar.'
                  }</div>`
                : ''
            }
          </div>
          <div class="setting-ctrl">
            <span style="${cfg.launch.useAnrOptiscaler ? 'opacity:0.42;pointer-events:none' : 'display:contents'}" ${
              cfg.launch.useAnrOptiscaler
                ? `title="${esc(lang === 'en' ? 'Managed by OptiScaler (press Insert in-game)' : 'Gerenciado pelo OptiScaler (pressione Insert no jogo)')}"`
                : ''
            }>
            ${segButtons(
              'setting-upscaler',
              upscaler,
              UPSCALERS.filter((u) => u !== 'dlss' || !hw || hw.supportsDlss || isAdvanced(s)).map((u) => ({
                value: u,
                label: u === 'default' ? 'Auto' : u === 'off' ? 'Off' : u === 'xess' ? 'XeSS' : u.toUpperCase(),
              })),
            )}
            </span>
            <select data-action="setting-upscaler_mode">
              ${upscalerModeOptions(UPSCALER_MODES, upscalerMode, nativeBlockedReason(s, seriesS, upscaler, cfg.launch.resolution, lang), lang)}
            </select>
          </div>
        </div>
        ${
          !hw || hw.supportsDlss || isAdvanced(s)
            ? `
        <div class="setting-row${hitCls('dlssPreset')}" data-setting-key="dlssPreset">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'DLSS Model Preset' : 'Preset DLSS'} ${
            hw && !hw.supportsDlss
              ? `<span class="pill warn">${lang === 'en' ? 'RTX only' : 'Somente RTX'}</span>`
              : ''
          } ${renderImpactBadges('dlss_preset', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Internal DLSS Transformer model (K = stable reference, M = latest).' : 'Modelo interno do DLSS (K = Transformer estável, M = mais recente).'}</div></div>
          <div class="setting-ctrl">
            <select data-action="launch-select" data-key="dlssPreset" ${hw && !hw.supportsDlss ? 'disabled' : ''}>
              ${['default', 'M', 'L', 'K', 'J', 'E', 'D', 'C', 'B', 'A']
                .map(
                  (p) =>
                    `<option value="${p}" ${cfg.launch.dlssPreset === p ? 'selected' : ''}>${
                      p === 'default' ? (lang === 'en' ? 'Default (Auto)' : 'Padrão (Auto)') : p
                    }</option>`,
                )
                .join('')}
            </select>
          </div>
        </div>
        `
            : ''
        }
        ${renderDefList(upExtra)}
        ${
          isAdvanced(s)
            ? `
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">DLSS INT8 (RTX 20/30) ${renderImpactBadges('dlss_int8', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'INT8 acceleration on Turing/Ampere GPUs via dlssg_for_sm86.' : 'Aceleração INT8 em placas Turing/Ampere via dlssg_for_sm86.'}</div></div>
          <div class="setting-ctrl">
            <select data-action="launch-select" data-key="dlssInt8">
              ${['off', 'auto-precision', 'auto-performance', 'm-int8', 'm-perf', 'l-int8', 'l-perf']
                .map(
                  (p) =>
                    `<option value="${p}" ${cfg.launch.dlssInt8 === p ? 'selected' : ''}>${
                      p === 'off' ? (lang === 'en' ? 'Off (Default)' : 'Desligado (Padrão)') : p
                    }</option>`,
                )
                .join('')}
            </select>
          </div>
        </div>
        `
            : ''
        }
      </div>

      <div class="card">
        <div class="card-title"><span>${
          hw && !hw.supportsDlss && !isAdvanced(s)
            ? 'Frame Generation'
            : 'DLSS 5 Neural Rendering, Frame Generation &amp; Ray Tracing'
        }</span></div>
        ${
          hw && !hw.supportsDlss
            ? isAdvanced(s)
              ? `
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">
              Neural Rendering (DLSS 5)
              <span class="pill warn">${lang === 'en' ? 'Unavailable on this GPU (requires RTX)' : 'Indisponível nesta GPU (requer RTX)'}</span>
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Requires an NVIDIA GeForce RTX GPU (RTX 20/30/40/50).'
                : 'Requer uma placa NVIDIA GeForce RTX (RTX 20/30/40/50).'
            }</div>
          </div>
          <div class="setting-ctrl">
            <div class="seg-group">
              <button type="button" class="seg active" disabled>Off</button>
              <button type="button" class="seg" disabled>On</button>
            </div>
          </div>
        </div>
        `
              : ''
            : `
        <div class="setting-row${hitCls('neural_rendering')}" data-setting-key="neural_rendering">
          <div class="setting-info"><div class="setting-label">Neural Rendering (DLSS 5) ${renderImpactBadges('neural_rendering', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Experimental. RTX 50 uses signed NGX (<code>dlss-nr</code>); RTX 20/30/40 uses openNR (<code>dlss-nr-compat</code>).' : 'Experimental. RTX 50 usa NGX assinado (<code>dlss-nr</code>); RTX 20/30/40 usa openNR (<code>dlss-nr-compat</code>).'}</div>${renderInlineDepAlerts(s, upDeps, 'dlss5', lang)}</div>
          <div class="setting-ctrl">
            ${segButtons('setting-neural_rendering', nrMode === 'force' ? 'force' : nrMode === 'on' ? 'on' : 'off', [
              { value: 'off', label: 'Off' },
              { value: 'on', label: 'On' },
              { value: 'force', label: 'Force On' },
            ])}
            ${segButtons(
              'setting-neural_rendering_scale',
              nrScale,
              NR_SCALES.map((sc) => ({ value: sc, label: sc })),
            )}
          </div>
        </div>
        `
        }
        <div class="setting-row${hitCls('frame_generation')}" data-setting-key="frame_generation">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Frame Generation &amp; Generator' : 'Frame Generation &amp; Gerador'}
              ${(() => {
                const cap = fgCapInfo(s, lang)
                if (!cap.reason) return ''
                const fgNum = parseInt(fg, 10) || 0
                const clamped = fgNum > cap.maxMult
                return `<span class="pill ${clamped ? 'warn' : 'info'}">${esc(cap.reason)}</span>`
              })()}
              ${renderImpactBadges('frame_generation', false, lang)}
            </div>
            <div class="setting-desc">${lang === 'en' ? 'DLSS 2×–6× uses Streamline (5×/6× on RTX 50 DLSS 4.5; + MFG-Unlocker on RTX 20/30/40); FSR 3.1 supports up to 2× on any GPU; XeSS supports 2× on NVIDIA/AMD and up to 4× on Intel Arc.' : 'DLSS 2×–6× usa Streamline (5×/6× em RTX 50 DLSS 4.5; + MFG-Unlocker em RTX 20/30/40); FSR 3.1 suporta até 2× em qualquer GPU; XeSS suporta 2× em NVIDIA/AMD e até 4× em Intel Arc.'}</div>
            ${renderInlineDepAlerts(s, upDeps, 'fg', lang)}
            ${renderAnrInlineNote(s, lang)}
          </div>
          <div class="setting-ctrl">
            ${(() => {
              const cap = fgCapInfo(s, lang)
              const fgNum = parseInt(fg, 10) || 0
              const shownFg = fgNum > cap.maxMult ? `${cap.maxMult}x` : fg
              return segButtons(
                'setting-frame_generation',
                shownFg,
                FG_MODES.map((m) => {
                  const mNum = parseInt(m, 10) || 0
                  const blocked = mNum > cap.maxMult
                  return {
                    value: m,
                    label: m === 'default' ? 'Auto' : m.toUpperCase(),
                    title: blocked ? (cap.reason ?? undefined) : undefined,
                  }
                }),
              )
            })()}
            ${renderFgGeneratorButtons(s, fgGen, lang)}
          </div>
        </div>
        <div class="setting-row${hitCls('lowVramFg')}" data-setting-key="lowVramFg">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Low-VRAM Frame Generation Mode (4 GB)' : 'Modo Frame Generation para 4 GB VRAM'}
              ${(() => {
                const vram = hw?.vramBytes ?? 0
                const is4GbAutoFg = vram > 0 && vram / 1073741824 < 5.5 && fg !== 'off' && fg !== 'default'
                return is4GbAutoFg && !cfg.launch.lowVramFg
                  ? `<span class="pill ok">${lang === 'en' ? 'Auto-active (4 GB)' : 'Ativo auto (4 GB)'}</span>`
                  : ''
              })()}
              <span class="pill ${cfg.launch.lowVramFg ? 'ok' : 'info'}">LARP_LOW_VRAM_FG</span>
              ${renderImpactBadges('low_vram_fg', false, lang)}
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Automatically active on 4 GB GPUs whenever Frame Generation is enabled (reserves VRAM headroom before world load, downsamples 4K UI overlays, caps FG slots to 6). Turn this switch On only if you want VRAM pre-reserved while starting with FG Off.'
                : 'Ativo automaticamente em GPUs de 4 GB sempre que o Frame Generation está ligado (reserva folga de VRAM antes de carregar o mapa, reduz overlays 4K e limita slots FG a 6). Ligue o botão apenas se quiser pré-reservar VRAM iniciando com FG desligado.'
            }</div>
          </div>
          <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.lowVramFg, 'lowVramFg')}</div>
        </div>
        <div class="setting-row${hitCls('vrsMode')}" data-setting-key="vrsMode">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Variable Rate Shading — Foveated (DX12 Tier 2)' : 'VRS Foveado — Sombreamento Variável (DX12 Tier 2)'}
              ${(() => {
                const vm = (cfg.launch.vrsMode ?? 'auto').toLowerCase()
                const is4Gb = Boolean(hw?.vramBytes && hw.vramBytes / 1073741824 < 5.5)
                const active = vm === 'foveated' || (vm === 'auto' && is4Gb)
                return `<span class="pill ${active ? 'ok' : 'info'}">LARP_VRS</span>`
              })()}
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Keeps the screen center razor-sharp (1×1), softens mid-ring (1×2) and outer edges (2×2, zero 4×4) on 3D depth passes only (HUD/menus/text stay 100% 1×1). Auto enables automatically on 4 GB Tier 2 GPUs (GTX 1650/RTX 3050 4 GB/RX 6500 XT); enable Foveated on RTX 20/30/40/50 or RDNA 2/3/4 for extra 4K GPU headroom.'
                : 'Mantém o centro da tela 100% nítido (1×1), suaviza o anel intermediário (1×2) e as bordas (2×2, zero 4×4) apenas nos passes 3D com profundidade (HUD/menus/textos ficam 100% em 1×1). Auto ativa automaticamente em GPUs de 4 GB com Tier 2 (GTX 1650/RTX 3050 4 GB/RX 6500 XT); ligue Foveado em RTX 20/30/40/50 ou RDNA 2/3/4 para folga extra de GPU em 4K.'
            }</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons('launch-vrs-mode', (cfg.launch.vrsMode ?? 'auto').toLowerCase(), [
              { value: 'auto', label: lang === 'en' ? 'Auto (4 GB)' : 'Auto (4 GB)' },
              { value: 'foveated', label: lang === 'en' ? 'Foveated' : 'Foveado' },
              { value: 'off', label: 'Off' },
            ])}
          </div>
        </div>
        ${
          !hw || hw.supportsDlss || isAdvanced(s)
            ? `
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">Built-in MFG-Unlocker ${
            hw && !hw.supportsDlss
              ? `<span class="pill warn">${lang === 'en' ? 'RTX only' : 'Somente RTX'}</span>`
              : ''
          }</div><div class="setting-desc">Desbloqueia DLSS FG 2×–4× via Streamline em GeForce RTX 20/30/40/50.</div></div>
          <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.useMfgUnlocker, 'useMfgUnlocker', Boolean(hw && !hw.supportsDlss))}</div>
        </div>`
            : ''
        }
        ${renderRtPresetRow(s)}
        ${renderInlineDepAlerts(s, upDeps, 'rt', lang)}
      </div>
    `
  } else if (s.settingsSub === 'otimizacoes') {
    const rb = rebarDirectActive(s)
    const cpuCounts = countEnabledRemonoOpts(s, 'cpu')
    const d3dCounts = countEnabledRemonoOpts(s, 'd3d12')
    const allCounts = countEnabledRemonoOpts(s)
    const overrides = cfg.launch.remonoOptOverrides ?? {}
    const gpuLabel = hw?.gpu ? `${hw.gpu}${rb.vramGb ? ` (${rb.vramGb} GB VRAM)` : ''}` : lang === 'en' ? 'GPU not detected' : 'GPU não detectada'

    const renderOptRows = (group: 'cpu' | 'd3d12') =>
      REMONO_OPT_CATALOG.filter((o) => o.group === group)
        .map((o) => {
          const isOn = overrides[o.key] !== false
          return `
            <div class="setting-row">
              <div class="setting-info">
                <div class="setting-label">
                  ${esc(lang === 'en' ? o.titleEn : o.titlePt)}
                  <span class="opt-code">${esc(o.key)}</span>
                </div>
                <div class="setting-desc">${esc(lang === 'en' ? o.descEn : o.descPt)}</div>
              </div>
              <div class="setting-ctrl">${toggleBtn('toggle-remono-opt', isOn, o.key)}</div>
            </div>
          `
        })
        .join('')

    body = `
      <div class="banner info">
        <div>
          <h3>${lang === 'en' ? 'reMono Exclusive Engine Optimizations' : 'Otimizações Exclusivas do Motor reMono'}</h3>
          <p>${
            lang === 'en'
              ? 'Every optimization runs <strong>strictly in memory at launch</strong> (zero game files are ever altered on disk) with 0% visual downgrade. Disable individual flags in Advanced Mode only for troubleshooting or A/B testing.'
              : 'Todas as otimizações rodam <strong>estritamente em memória ao abrir o jogo</strong> (nenhum arquivo do jogo é alterado no disco) com 0% de perda visual. Desative chaves individuais no Modo Avançado apenas para testes ou diagnóstico.'
          }</p>
        </div>
        <button type="button" class="btn sm" data-action="reset-remono-opts">${lang === 'en' ? 'Restore reMono Defaults' : 'Restaurar Padrão reMono'}</button>
      </div>

      <div class="card">
        <div class="card-title">
          <span>${lang === 'en' ? 'ReBAR Direct Slab Acceleration (GPU ≥ 12 GB)' : 'Aceleração ReBAR Direct Slab (GPU ≥ 12 GB)'}</span>
          <div class="card-title-pills">
            ${
              rb.biosEnabled === true
                ? `<span class="pill ok">BIOS ReBAR ON${rb.barGb ? ` · ${rb.barGb} GB` : ''}</span>`
                : rb.biosEnabled === false
                  ? `<span class="pill warn">BIOS ReBAR OFF</span>`
                  : ''
            }
            <span class="pill ${rb.active ? 'ok' : rb.requested && rb.biosEnabled === false ? 'warn' : ''}">${
              rb.active
                ? lang === 'en'
                  ? 'ACTIVE'
                  : 'ATIVO'
                : rb.requested && rb.biosEnabled === false
                  ? lang === 'en'
                    ? 'NEEDS BIOS REBAR'
                    : 'ATIVAR NA BIOS'
                  : lang === 'en'
                    ? 'INACTIVE'
                    : 'DESATIVADO'
            }</span>
          </div>
        </div>
        <div class="setting-row${hitCls('rebar_direct')}" data-setting-key="rebar_direct">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Direct GPU Upload Slab (LARP_HEAP_DIRECT + LARP_OBJECT_DIRECT)' : 'Upload Direto via ReBAR Slab (LARP_HEAP_DIRECT + LARP_OBJECT_DIRECT)'}
              <span class="pill info">+2.3 FPS · -11% CPU · -1.1 GB VRAM</span>
            </div>
            <div class="setting-desc">
              ${
                lang === 'en'
                  ? `Detected hardware: <strong>${esc(gpuLabel)}</strong>. In <strong>Auto</strong>, reMono enables Direct GPU Upload automatically on 12 GB+ GPUs and keeps it off on 6–10 GB cards (where Direct Slab provides no benefit and risks VRAM overflow). If your PC lacks BIOS Resizable BAR or Windows GPU Upload Heaps, the engine automatically falls back to the standard copy queue.`
                  : `Hardware detectado: <strong>${esc(gpuLabel)}</strong>. Em <strong>Auto</strong>, o reMono ativa automaticamente em GPUs de 12 GB+ e mantém desligado em placas de 6–10 GB (onde o Direct Slab não traz benefício e arrisca estourar a VRAM). Se o PC não tiver Resizable BAR na BIOS ou suporte a GPU Upload Heaps no Windows, a engine faz fallback automático sem erros.`
              }
            </div>
            ${renderRebarLowVramWarning(s, lang)}
          </div>
          <div class="setting-ctrl">
            ${segButtons('launch-rebar-direct', rb.mode, [
              { value: 'auto', label: lang === 'en' ? 'Auto (Recommended)' : 'Auto (Recomendado)' },
              { value: 'on', label: lang === 'en' ? 'Force On' : 'Forçar Ligado' },
              { value: 'off', label: lang === 'en' ? 'Off' : 'Desligado' },
            ])}
          </div>
        </div>
      </div>

      <div class="opt-summary-grid">
        <div class="opt-summary-card">
          <div class="opt-summary-head">
            <strong>${lang === 'en' ? 'CPU In-Memory Patches' : 'CPU em Memória'}</strong>
            <span class="pill ${cpuCounts.on === cpuCounts.total ? 'ok' : 'warn'}">${cpuCounts.on}/${cpuCounts.total}</span>
          </div>
          <p>${lang === 'en' ? '100% inline TLS, no UMA CLWB/NT-stores, TTAS spinlocks, AVX2 sparse DAG & hot leaf helpers.' : 'TLS 100% inline, sem flushes CLWB/NT-store de console, spinlocks TTAS, AVX2 DAG e helpers quentes.'}</p>
        </div>
        <div class="opt-summary-card">
          <div class="opt-summary-head">
            <strong>${lang === 'en' ? 'D3D12 & Anti-Stutter' : 'D3D12 & Anti-Stutter'}</strong>
            <span class="pill ${d3dCounts.on === d3dCounts.total ? 'ok' : 'warn'}">${d3dCounts.on}/${d3dCounts.total}</span>
          </div>
          <p>${lang === 'en' ? 'SSE4.2 draw fast-path, 16 MiB GPU_UPLOAD slab, batched GPU detiling, and adaptive mip budgets.' : 'Caminho rápido SSE4.2 de draws, slab 16 MiB GPU_UPLOAD, detile em lote na GPU e orçamento de mips.'}</p>
        </div>
        <div class="opt-summary-card">
          <div class="opt-summary-head">
            <strong>${lang === 'en' ? 'Game Integrity' : 'Integridade do Jogo'}</strong>
            <span class="pill ok">0% Visual Loss</span>
          </div>
          <p>${lang === 'en' ? `${allCounts.on}/${allCounts.total} optimizations active. Original game executable on disk is never modified.` : `${allCounts.on}/${allCounts.total} otimizações ativas. O executável original do jogo no disco nunca é alterado.`}</p>
        </div>
      </div>

      ${
        isAdvanced(s)
          ? `
        <div class="card">
          <div class="card-title">
            <span>${lang === 'en' ? `CPU In-Memory Micro-Optimizations (${cpuCounts.total})` : `Micro-Otimizações de CPU em Memória (${cpuCounts.total})`}</span>
            <span class="pill info">${lang === 'en' ? 'Advanced Mode' : 'Modo Avançado'}</span>
          </div>
          ${renderOptRows('cpu')}
        </div>
        <div class="card">
          <div class="card-title">
            <span>${lang === 'en' ? `D3D12 Draw, Streaming & Anti-Stutter (${d3dCounts.total})` : `Motor D3D12, Streaming & Anti-Stutter (${d3dCounts.total})`}</span>
            <span class="pill info">${lang === 'en' ? 'Advanced Mode' : 'Modo Avançado'}</span>
          </div>
          ${renderOptRows('d3d12')}
        </div>
      `
          : `
        <div class="card">
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label">${lang === 'en' ? `Individual Flag Controls (${allCounts.total} LARP_REMONO_* flags)` : `Controle Individual de Flags (${allCounts.total} chaves LARP_REMONO_*)`}</div>
              <div class="setting-desc">${lang === 'en' ? 'All validated optimizations are already enabled automatically. Switch to Advanced Mode if you want to toggle individual engine optimizations for A/B testing.' : 'Todas as otimizações validadas já vêm ligadas automaticamente. Ative o Modo Avançado se quiser ligar/desligar chaves individualmente para testes A/B.'}</div>
            </div>
            <div class="setting-ctrl">
              <button type="button" class="btn sm primary" data-action="launch-ui-mode" data-value="advanced">${lang === 'en' ? 'Switch to Advanced Mode' : 'Ativar Modo Avançado'}</button>
            </div>
          </div>
        </div>
      `
      }
    `
  } else if (s.settingsSub === 'desempenho') {
    const panelScaleDef = defByKey('panel_scale')
    body = `
      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Memory, Pipelines &amp; F9 HUD' : 'Memória, Pipelines &amp; HUD F9'}</span></div>
        <div class="setting-row${hitCls('preloadNoDepth')}" data-setting-key="preloadNoDepth">
          <div class="setting-info">
            <div class="setting-label">${esc(t(lang, 'home.ramPreload'))} <span class="pill info">${lang === 'en' ? 'Recommended' : 'Recomendado'}: ${esc(formatPreloadLabel(preloadRec, lang))}</span> ${
              preloadSelected === 'off'
                ? `<span class="pill warn">${
                    lang === 'en'
                      ? 'Off causes world-entry stalls & pop-in — Essential recommended'
                      : 'Desligado causa travadas/pop-in ao entrar — use Essenciais'
                  }</span>`
                : hw?.totalRamBytes &&
                    hw.totalRamBytes / 1073741824 <= 16.5 &&
                    (preloadSelected === 'auto' || preloadSelected === 'all')
                  ? `<span class="pill warn">${
                      lang === 'en'
                        ? '16 GB RAM: Essential recommended (~200 MB)'
                        : '16 GB RAM: recomendado Essenciais (~200 MB)'
                    }</span>`
                  : ''
            } ${renderImpactBadges('preload', false, lang)}</div>
            <div class="setting-desc">${esc(t(lang, 'home.ramPreloadDesc'))}</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons(
              'launch-preload',
              preloadSelected,
              PRELOAD_MODES.map((p) => ({ value: p.id, label: lang === 'en' ? p.labelEn : p.labelPt })),
            )}
          </div>
        </div>
        <div class="setting-row${hitCls('forceMeshEmulation')}" data-setting-key="forceMeshEmulation">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Force Mesh Shader emulation' : 'Forçar emulação de Mesh Shaders'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Automatic on unsupported GPUs. Force only for testing.' : 'Automática em GPUs sem suporte nativo. Force apenas para testes.'}</div></div>
          <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.forceMeshEmulation, 'forceMeshEmulation')}</div>
        </div>
        <div class="setting-row${hitCls('meshRingMb')}" data-setting-key="meshRingMb">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Mesh emulation buffer (LARP_MESH_EMU_MB)' : 'Buffer de emulação de Mesh Shaders (LARP_MESH_EMU_MB)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Auto uses 128 MiB on 6 GB GPUs (16 slabs), 192 MiB on 8 GB, and 256 MiB on 12 GB+.' : 'Auto usa 128 MiB em GPUs de 6 GB (16 slabs), 192 MiB em 8 GB e 256 MiB em 12 GB+.'}</div>
          </div>
          <div class="setting-ctrl"><select data-action="launch-mesh-ring">${[0, 32, 64, 96, 128, 160, 192, 256, 512].map(n => `<option value="${n}" ${(cfg.launch.meshRingMb ?? 0) === n ? 'selected' : ''}>${n ? `${n} MiB` : 'Auto'}</option>`).join('')}</select></div>
        </div>
        <div class="setting-row${hitCls('lazyPipelines')}" data-setting-key="lazyPipelines">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Quick Start Mode (Lazy Pipelines)' : 'Modo Rápido (Lazy Pipelines)'} ${renderImpactBadges('lazy_pipelines', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Keep <strong>Off</strong> after pre-compiling shaders to prevent driving stutters and unloaded areas.' : 'Deixe <strong>Desligado</strong> após pré-compilar shaders para evitar travamentos e áreas sem carregar ao dirigir rápido.'}</div></div>
          <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.lazyPipelines, 'lazyPipelines')}</div>
        </div>
        <div class="setting-row${hitCls('processPriority')}" data-setting-key="processPriority">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Process Priority (Windows)' : 'Prioridade do Processo (Windows)'}
              ${
                (cfg.launch.processPriority || 'normal') !== 'normal' && fg !== 'off' && fg !== 'default'
                  ? `<span class="pill warn">${lang === 'en' ? 'May hurt Frame Generation' : 'Pode prejudicar o Frame Generation'}</span>`
                  : ''
              }
              ${renderImpactBadges('process_priority', false, lang)}
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Keep <strong>Normal</strong> when using Frame Generation (DLSS/FSR/XeSS), audio, or Parsec — higher priority can starve Frame Gen pacing and add stutters.'
                : 'Mantenha em <strong>Normal</strong> ao usar Frame Generation (DLSS/FSR/XeSS), áudio ou Parsec — prioridade mais alta pode competir com o Frame Gen e causar engasgos.'
            }</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons('launch-priority', cfg.launch.processPriority || 'normal', [
              { value: 'normal', label: 'Normal' },
              { value: 'above-normal', label: lang === 'en' ? 'Above Normal' : 'Acima do Normal' },
              { value: 'high', label: lang === 'en' ? 'High' : 'Alta' },
            ])}
          </div>
        </div>
        <div class="setting-row${hitCls('perfOverlayMode')}" data-setting-key="perfOverlayMode">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Performance HUD (F9)' : 'HUD de Desempenho (F9)'}</div><div class="setting-desc">${lang === 'en' ? 'Sets the initial mode and screen corner (press F9 in-game to cycle modes).' : 'Define o modo inicial e canto da tela (F9 alterna ao vivo durante o jogo).'}</div></div>
          <div class="setting-ctrl">
            ${segButtons('launch-perf-mode', cfg.launch.perfOverlayMode === 'mini-reMono' ? 'mini-remono' : cfg.launch.perfOverlayMode, [
              { value: 'off', label: 'Off' },
              { value: 'mini-larp', label: 'Mini' },
              { value: 'mini-remono', label: lang === 'en' ? 'Compact' : 'Compacto' },
              { value: 'summary', label: lang === 'en' ? 'Summary' : 'Resumo' },
              { value: 'full', label: lang === 'en' ? 'Detailed' : 'Detalhado' },
            { value: 'advanced', label: lang === 'en' ? 'Advanced' : 'Avançado' },
            ])}
            ${segButtons('launch-perf-corner', cfg.launch.perfOverlayCorner, [
              { value: 'left', label: lang === 'en' ? 'Left' : 'Esq.' },
              { value: 'right', label: lang === 'en' ? 'Right' : 'Dir.' },
            ])}
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'F9 HUD Memory Unit (RAM / VRAM)' : 'Unidade de Memória no HUD F9 (RAM / VRAM)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'GB (Default) displays values ≥ 1024 MB as 1.0 GB; MB shows exact megabytes (e.g. 1024 MB).' : 'GB (Padrão) exibe valores ≥ 1024 MB como 1.0 GB; MB exibe em megabytes totais (ex.: 1024 MB).'}</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons('launch-perf-mem-unit', cfg.launch.perfMemUnit || 'gb', [
              { value: 'gb', label: lang === 'en' ? 'GB (Default · ≥1024 MB)' : 'GB (Padrão · ≥1024 MB)' },
              { value: 'mb', label: lang === 'en' ? 'MB (Total Megabytes)' : 'MB (Megabytes Totais)' },
            ])}
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'F9 HUD Frametime Graph Style' : 'Estilo do Gráfico de Frametime no HUD F9'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Equalizer (Default) renders sleek cyan-to-amber vertical gradient bars; Neon Sparkline draws a continuous illuminated curve. Also switchable live in F10 → Controls & HUD.' : 'Equalizador (Padrão) exibe barras suaves em gradiente ciano/âmbar; Linha Neon desenha uma curva contínua com brilho. Também trocável ao vivo no F10 → Controles e HUD.'}</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons('launch-perf-graph-style', cfg.launch.perfGraphStyle || 'equalizer', [
              { value: 'equalizer', label: lang === 'en' ? 'Equalizer (Default)' : 'Equalizador (Padrão)' },
              { value: 'sparkline', label: lang === 'en' ? 'Neon Sparkline' : 'Linha Neon' },
            ])}
          </div>
        </div>
        ${panelScaleDef ? renderDefRow(panelScaleDef, lang === 'en' ? 'F9 HUD Scale' : 'Tamanho do HUD F9', lang === 'en' ? 'Scales F9 overlay text and panel size (75% to 200%).' : 'Escala o texto e o painel de métricas do F9 (75% a 200%).') : ''}
        <div class="setting-row${hitCls('hotkeyModifier')}" data-setting-key="hotkeyModifier">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'reMono In-Game Hotkey Modifier (F5–F10)' : 'Modificador de Atalhos do reMono (F5–F10)'}</div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Choose whether F5–F10 trigger directly or require holding Shift or Insert (avoids conflicts with mods like Kerosene/VISE). F1–F4 are always free for mods; Ctrl+F9 toggles the whole overlay ON/OFF.'
                : 'Define se F5–F10 funcionam direto ou exigem segurar Shift ou Insert (evita conflito com mods como Kerosene/VISE). F1–F4 ficam sempre livres para mods; Ctrl+F9 liga/desliga o overlay inteiro.'
            }</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons('launch-hotkey-modifier', cfg.launch.hotkeyModifier || 'none', [
              { value: 'none', label: lang === 'en' ? 'None (F5–F10)' : 'Nenhum (F5–F10)' },
              { value: 'shift', label: 'Shift + F5–F10' },
              { value: 'insert', label: 'Insert + F5–F10' },
            ])}
          </div>
        </div>
        <div class="setting-row${hitCls('audioAsync')}" data-setting-key="audioAsync">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Async Audio DSP Threading (LARP_AUDIO_ASYNC)' : 'Áudio DSP Assíncrono (LARP_AUDIO_ASYNC)'} ${renderImpactBadges('audio_async', false, lang)}</div><div class="setting-desc">${lang === 'en' ? 'Keeps Opus decoding and DSP/Reverb on dedicated threads off the main game thread.' : 'Mantém decodificação Opus e DSP/Reverb em threads dedicadas fora da thread principal.'}</div></div>
          <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.audioAsync, 'audioAsync')}</div>
        </div>
      </div>

      <div class="card">
        <div class="card-title">
          <span>${lang === 'en' ? 'Personal Config Backup, Factory Reset & Logs' : 'Backup da Configuração, Padrão de Fábrica & Logs'}</span>
          <div class="inline-actions-row">
            <button type="button" class="btn sm" data-action="tab" data-value="benchmarks">${lang === 'en' ? 'Open Benchmarks Tab' : 'Abrir Aba Benchmarks'}</button>
            <button type="button" class="btn sm" data-action="zip-logs">${lang === 'en' ? 'Export Logs (.zip)' : 'Exportar Logs (.zip)'}</button>
            <button type="button" class="btn sm" data-action="open-logs">${lang === 'en' ? 'Open Logs Folder' : 'Abrir Pasta Logs'}</button>
          </div>
        </div>
        <div class="setting-row${hitCls('config-snapshot')}" data-setting-key="config-snapshot">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'My Saved Configuration Snapshot' : 'Backup da Minha Configuração Atual'}
              ${
                s.configSnapshot
                  ? `<span class="pill ok">${lang === 'en' ? 'Saved' : 'Salva'}: ${esc(s.configSnapshot.console === 'series-s' ? 'Series S' : 'Series X')} · ${esc(s.configSnapshot.resolution)}</span>`
                  : `<span class="pill">${lang === 'en' ? 'Not saved yet' : 'Nenhum backup salvo'}</span>`
              }
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Save your current graphics & launcher setup before experimenting (or before applying Reference 4K / Factory Reset) so you can restore it anytime in 1 click.'
                : 'Salve suas configurações gráficas e do launcher antes de testar ajustes (também salvo automaticamente ao aplicar o 4K Referência ou Padrão de Fábrica) para restaurar em 1 clique.'
            }</div>
          </div>
          <div class="setting-ctrl setting-ctrl-gap">
            <button type="button" class="btn sm" data-action="save-config-snapshot">${lang === 'en' ? 'Save Current Config' : 'Salvar Config Atual'}</button>
            ${
              s.configSnapshot
                ? `<button type="button" class="btn sm primary" data-action="restore-config-snapshot">${lang === 'en' ? 'Restore Saved Config' : 'Restaurar Config Salva'}</button>`
                : ''
            }
            <button type="button" class="btn sm warn" data-action="open-factory-reset-modal">${lang === 'en' ? 'Factory Defaults' : 'Padrão de Fábrica'}</button>
          </div>
        </div>
        <div class="setting-row setting-row-noborder${hitCls('keepGameplayLogs')}" data-setting-key="keepGameplayLogs">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Keep lightweight gameplay logs' : 'Manter logs leves de gameplay'}
              <span class="pill ok">${lang === 'en' ? '~0% impact · Auto-cleaned after 7 days' : '~0% impacto · Auto-limpeza em 7 dias'}</span>
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Saves lightweight 5s FPS/draw summaries for crash troubleshooting (oldest sessions are auto-pruned after 7 days; crash details in <code>crashes.log</code> are always captured automatically). For deep CPU/GPU optimization telemetry, use <strong>Benchmark & Diagnostics → Play with Diagnostics</strong>.'
                : 'Salva logs leves com resumo a cada 5s para investigar crashes (sessões com mais de 7 dias são apagadas automaticamente; erros fatais em <code>crashes.log</code> são sempre registrados). Para telemetria profunda de CPU/GPU, use <strong>Benchmark & Diagnósticos → Jogar c/ Diagnóstico</strong>.'
            }</div>
          </div>
          <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.keepGameplayLogs, 'keepGameplayLogs')}</div>
        </div>
      </div>

      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Startup &amp; Language' : 'Inicialização &amp; Idioma'}</span></div>
        <div class="setting-row${hitCls('language')}" data-setting-key="language">
          <div class="setting-info"><div class="setting-label">Idioma / Language</div><div class="setting-desc">${lang === 'en' ? 'Interface language for reMono Launcher and LARP_LANGUAGE.' : 'Idioma da interface do reMono Launcher e LARP_LANGUAGE.'}</div></div>
          <div class="setting-ctrl">
            ${segButtons('launch-lang', cfg.launch.language, [
              { value: 'pt-BR', label: 'Português (BR)' },
              { value: 'en', label: 'English' },
            ])}
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'reMono loading artwork (sunset.rgb)' : 'Tela de carregamento reMono (sunset.rgb)'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Displays the local sunset.rgb artwork and shader loading progress during startup.' : 'Exibe a arte local sunset.rgb e o progresso de carregamento de shaders ao abrir o jogo.'}</div>
          </div>
          <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.loadingArt, 'loadingArt')}</div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Automatic save backup on game exit' : 'Backup automático do save ao fechar o jogo'}</div>
            <div class="setting-desc">${lang === 'en' ? 'Automatically saves a backup (plus settings/controls) whenever the game closes and your save changed. Manual and renamed checkpoints are never deleted.' : 'Cria backup automático (junto com suas configurações/controles) sempre que o jogo fecha e o save mudou. Checkpoints manuais ou renomeados nunca são apagados.'}</div>
          </div>
          <div class="setting-ctrl">
            <select data-action="launch-auto-backup-count">
              ${[0, 5, 10, 20, 50]
                .map((n) => {
                  const lbl =
                    n === 0
                      ? lang === 'en'
                        ? 'Off'
                        : 'Desativado'
                      : n === 20
                        ? lang === 'en'
                          ? 'Keep last 20 (Default)'
                          : 'Manter últimos 20 (Padrão)'
                        : lang === 'en'
                          ? `Keep last ${n}`
                          : `Manter últimos ${n}`
                  return `<option value="${n}" ${(cfg.launch.autoSaveBackupCount ?? 20) === n ? 'selected' : ''}>${lbl}</option>`
                })
                .join('')}
            </select>
          </div>
        </div>
      </div>
    `
  } else {
    const extraDefs = s.definitions.filter((d) => !d.launchOnly && d.advanced)
    body = `
      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'reMono Engine &amp; Memory Budgets' : 'Motor reMono &amp; Orçamentos de Memória'}</span></div>
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'D3D12 Engine: One Queue · Heap Scatter · Send As Prepared' : 'Motor D3D12: One Queue · Heap Scatter · Send As Prepared'}</div><div class="setting-desc">${lang === 'en' ? 'Internal D3D12 submission optimizations (recommended default: OneQ ON, Scatter ON).' : 'Otimizações internas de submissão D3D12 (padrão recomendado: OneQ ON, Scatter ON).'}</div></div>
          <div class="setting-ctrl">
            <span style="font-size:11.5px;color:var(--fg-muted)">OneQ:</span>${toggleBtn('launch-toggle', cfg.launch.oneQueue, 'oneQueue')}
            <span style="font-size:11.5px;color:var(--fg-muted)">Scatter:</span>${toggleBtn('launch-toggle', cfg.launch.heapScatter, 'heapScatter')}
            <span style="font-size:11.5px;color:var(--fg-muted)">SendPrep:</span>${toggleBtn('launch-toggle', cfg.launch.sendAsPrepared, 'sendAsPrepared')}
          </div>
        </div>
        ${
          isAdvanced(s)
            ? (() => {
                const physCap = Math.max(5, Math.min(8, Math.floor((s.hardware?.logicalCores ?? 16) / 2)))
                const autoWorkers = Math.max(6, Math.min(8, Math.floor((s.hardware?.logicalCores ?? 16) / 2)))
                const workerChoices = [5, 6, 7, 8].filter((n) => n <= physCap || n === cfg.launch.subrenderWorkers)
                return `
        <div class="setting-row${hitCls('subrenderWorkers')}" data-setting-key="subrenderWorkers">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Subrender Recording Workers' : 'Subrender Workers (Threads de Gravação)'} <span class="pill info">${lang === 'en' ? 'Advanced Mode' : 'Modo Avançado'}</span></div>
            <div class="setting-desc">${
              lang === 'en'
                ? `Auto scales safely to your CPU (6 on <=12T / 6-core, 7 on 14T, 8 on >=16T / 8+ cores; capped at 8 by the engine's 8-bit context mask). Detected Auto: <strong>${autoWorkers} workers</strong>.`
                : `O modo Auto ajusta ao seu CPU (6 em <=12T / 6 cores, 7 em 14T, 8 em >=16T / 8+ cores; teto técnico de 8 pela máscara de 8 bits do motor). Auto detectado: <strong>${autoWorkers} workers</strong>.`
            }</div>
          </div>
          <div class="setting-ctrl">
            <select data-action="launch-subrender">
              <option value="0" ${(cfg.launch.subrenderWorkers ?? 0) === 0 ? 'selected' : ''}>${lang === 'en' ? `Auto (Recommended — ${autoWorkers})` : `Auto (Recomendado — ${autoWorkers})`}</option>
              ${workerChoices.map((n) => `<option value="${n}" ${cfg.launch.subrenderWorkers === n ? 'selected' : ''}>${n} workers</option>`).join('')}
            </select>
          </div>
        </div>
        <div class="setting-row${hitCls('frameLatency')}" data-setting-key="frameLatency">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Swap-Chain Frame Latency' : 'Latência de Quadros (Swap-Chain)'} <span class="pill info">LARP_FRAME_LATENCY</span></div>
            <div class="setting-desc">${
              lang === 'en'
                ? '<strong>1 (Default · 2 buffers):</strong> lowest input lag (required for RTX 50 flip metering with DLSS FG). <strong>2 (3 buffers):</strong> lets the GPU overlap one extra frame when FG is off for slightly smoother pacing on some setups.'
                : '<strong>1 (Padrão · 2 buffers):</strong> menor atraso de entrada (necessário para flip metering na RTX 50 com DLSS FG). <strong>2 (3 buffers):</strong> permite à GPU sobrepor 1 quadro extra quando o FG está desligado.'
            }</div>
          </div>
          <div class="setting-ctrl">
            ${segButtons('launch-frame-latency', String(cfg.launch.frameLatency === 2 ? 2 : 1), [
              { value: '1', label: lang === 'en' ? '1 · Low Latency (Default)' : '1 · Menor Latência (Padrão)' },
              { value: '2', label: lang === 'en' ? '2 · 3 Buffers (Overlap)' : '2 · 3 Buffers (Sobreposição)' },
            ])}
          </div>
        </div>`
              })()
            : ''
        }
        <div class="setting-row${hitCls('streamBudget')}" data-setting-key="streamBudget">
          <div class="setting-info"><div class="setting-label">Stream Budget (MB) ${renderImpactBadges('stream_budget', false, lang)}</div><div class="setting-desc">${lang === 'en' ? `Blank = automatic (${cfg.launch.console === 'series-s' ? 3977 : 6236} MB native).` : `Em branco = automático (${cfg.launch.console === 'series-s' ? 3977 : 6236} MB nativo).`}</div></div>
          <div class="setting-ctrl">
            <input type="number" style="width:110px" placeholder="Auto" min="1" value="${cfg.launch.streamBudget ?? ''}" data-action="launch-stream-budget">
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info"><div class="setting-label">${lang === 'en' ? 'VRAM Card Budget (MiB) &amp; Private RAM Target (MiB)' : 'Orçamento de VRAM (MiB) &amp; Meta de RAM privada (MiB)'}</div><div class="setting-desc">${lang === 'en' ? 'VRAM guides streaming/L0 spill; RAM Target highlights yellow in F9 HUD for monitoring.' : 'VRAM orienta o streaming; Meta de RAM apenas destaca em amarelo no F9 (monitoramento).'}</div></div>
          <div class="setting-ctrl">
            <span style="font-size:11.5px;color:var(--fg-muted)">VRAM:</span>
            <input type="number" style="width:96px" placeholder="Auto" min="1" value="${cfg.launch.cardBudget ?? ''}" data-action="launch-card-budget">
            <span style="font-size:11.5px;color:var(--fg-muted)">RAM:</span>
            <input type="number" style="width:96px" placeholder="—" min="1" value="${cfg.launch.ramTargetMb ?? ''}" data-action="launch-ram-target">
          </div>
        </div>
      </div>

      <div class="card${hitCls('paths')}" data-setting-key="paths">
        <div class="card-title"><span>${lang === 'en' ? 'Game &amp; Cache Paths' : 'Caminhos do Jogo e Cache'}</span></div>
        ${(
          [
            ['gameDir', lang === 'en' ? 'Game Folder (MicrosoftGame.config)' : 'Pasta do Jogo (MicrosoftGame.config)', true],
            ['larpExe', lang === 'en' ? 'Primary Executable (reMono.exe)' : 'Executável Principal (reMono.exe)', false],
            ['dataDir', lang === 'en' ? 'Data & Saves Folder (data/)' : 'Pasta de Dados & Saves (data/)', true],
            ['cacheDir', lang === 'en' ? 'Shader Cache Folder (cache/)' : 'Pasta de Cache de Shaders (cache/)', true],
            ['shaderReplace', lang === 'en' ? 'shader-replace Folder (optional)' : 'Pasta shader-replace (opcional)', true],
          ] as const
        )
          .map(
            ([key, label, isDir]) => `
          <div class="setting-row">
            <div class="setting-info"><div class="setting-label">${esc(label)}</div></div>
            <div class="path-row">
              <input type="text" class="mono" value="${esc(cfg.paths[key])}" data-action="path-input" data-key="${key}">
              <button type="button" class="btn sm" data-action="browse-path" data-key="${key}" data-dir="${isDir ? '1' : '0'}">${lang === 'en' ? 'Browse' : 'Procurar'}</button>
            </div>
          </div>
        `,
          )
          .join('')}
      </div>

      ${
        isAdvanced(s) && extraDefs.length
          ? `<div class="card"><div class="card-title"><span>${lang === 'en' ? 'Experimental Engine Options ([untested])' : 'Opções Experimentais do Motor ([untested])'}</span><span class="pill warn">${lang === 'en' ? 'Advanced Mode' : 'Modo Avançado'}</span></div>${renderDefList(extraDefs)}</div>`
          : ''
      }
    `
  }

  return `
    <div class="page-header">
      <div>
        <h1>${esc(t(lang, 'settings.title'))}</h1>
        <p>${esc(t(lang, 'settings.subtitle'))}</p>
      </div>
      <div class="header-actions">
        <button type="button" class="btn sm" data-action="save-config-snapshot" title="${lang === 'en' ? 'Save a snapshot of your current graphics and launcher settings' : 'Salva um ponto das suas configurações gráficas e do launcher atuais'}">${lang === 'en' ? 'Save Current Config' : 'Salvar Config Atual'}</button>
        ${
          s.configSnapshot
            ? `<button type="button" class="btn sm primary" data-action="restore-config-snapshot" title="${esc(s.configSnapshot.console === 'series-s' ? 'Series S' : 'Series X')} · ${esc(s.configSnapshot.resolution)}">${lang === 'en' ? 'Restore Saved Config' : 'Restaurar Config Salva'}</button>`
            : ''
        }
        <button type="button" class="btn sm warn" data-action="open-factory-reset-modal" title="${lang === 'en' ? 'Reset launcher and game settings back to factory defaults (keeps saves, mods, paths & cache)' : 'Redefine configurações do launcher e do jogo para o padrão de fábrica (preserva saves, mods, caminhos e cache)'}">${lang === 'en' ? 'Factory Defaults' : 'Padrão de Fábrica'}</button>
        <button type="button" class="btn sm" data-action="tab" data-value="saves">${lang === 'en' ? 'Saves & Export →' : 'Saves & Exportar →'}</button>
      </div>
    </div>
    <div class="subtabs">
      <button type="button" class="subtab ${s.settingsSub === 'principais' ? 'active' : ''}" data-action="settings-sub" data-value="principais">${lang === 'en' ? 'Main (Video & World)' : 'Principais (Vídeo & Mundo)'}</button>
      <button type="button" class="subtab ${s.settingsSub === 'upscaling' ? 'active' : ''}" data-action="settings-sub" data-value="upscaling">${lang === 'en' ? 'Upscaling, DLSS 5 & FG' : 'Upscaling, DLSS 5 & FG'}</button>
      <button type="button" class="subtab ${s.settingsSub === 'otimizacoes' ? 'active' : ''}" data-action="settings-sub" data-value="otimizacoes">
        <span>${lang === 'en' ? 'reMono Optimizations' : 'reMono Otimizações'}</span>
        <span class="subtab-badge ok">${rebarDirectActive(s).active ? 'ReBAR' : `${countEnabledRemonoOpts(s).on}/${countEnabledRemonoOpts(s).total}`}</span>
      </button>
      <button type="button" class="subtab ${s.settingsSub === 'desempenho' ? 'active' : ''}" data-action="settings-sub" data-value="desempenho">${lang === 'en' ? 'Performance, HUD & Logs' : 'Desempenho, HUD & Logs'}</button>
      <button type="button" class="subtab ${s.settingsSub === 'avancado' ? 'active' : ''}" data-action="settings-sub" data-value="avancado">${lang === 'en' ? 'Advanced & Paths' : 'Avançado & Caminhos'}</button>
    </div>

    ${renderVramEstimator(s, lang)}
    ${s.settingsSub !== 'otimizacoes' ? renderImpactLegend(lang, isAdvanced(s)) : ''}
    ${body}
  `
}

export function renderSaveCardsHtml(s: AppState): string {
  const lang = getLang(s)
  const slots = s.saveSlots?.slots ?? []
  const query = s.saveSearch.trim().toLowerCase()
  const filtered = slots.filter((slot) => {
    if (s.saveFilter === 'pinned') {
      if (!slot.pinned) return false
    } else if (s.saveFilter === 'manual') {
      if (slot.kind === 'checkpoint' || slot.kind === 'auto') return false
    } else if (s.saveFilter !== 'all' && slot.kind !== s.saveFilter) {
      return false
    }
    if (query && !slot.name.toLowerCase().includes(query)) return false
    return true
  })

  if (slots.length === 0) {
    return `<div class="save-empty">${
      lang === 'en'
        ? 'No saved backups yet. Click <strong>+ Save Checkpoint Now</strong> above to create your first snapshot.'
        : 'Nenhum backup salvo ainda. Clique em <strong>+ Salvar Checkpoint Agora</strong> acima para criar seu primeiro ponto.'
    }</div>`
  }

  if (filtered.length === 0) {
    return `<div class="save-empty">${
      lang === 'en'
        ? 'No backups match the current filter or search term.'
        : 'Nenhum backup corresponde ao filtro ou termo de busca atual.'
    }</div>`
  }

  return `<div class="save-cards-grid">${filtered
    .map((slot) => {
      const kind = slot.kind === 'checkpoint' || slot.kind === 'auto' ? slot.kind : 'manual'
      const kindLabel =
        kind === 'checkpoint'
          ? 'Checkpoint'
          : kind === 'auto'
            ? slot.name.startsWith('_auto_backup')
              ? lang === 'en'
                ? 'Safety Backup'
                : 'Backup de Segurança'
              : lang === 'en'
                ? 'Auto · On Exit'
                : 'Auto · Ao Fechar'
            : 'Manual'
      const kindTitle =
        kind === 'checkpoint'
          ? lang === 'en'
            ? 'Manual instant checkpoint (never auto-deleted)'
            : 'Checkpoint manual (nunca apagado automaticamente)'
          : kind === 'auto'
            ? slot.name.startsWith('_auto_backup')
              ? lang === 'en'
                ? 'Automatic safety backup created before restoring or resetting your save'
                : 'Backup automático de segurança criado antes de restaurar ou zerar seu save'
              : lang === 'en'
                ? 'Automatic backup created when you closed the game'
                : 'Backup automático salvo automaticamente ao fechar o jogo'
            : lang === 'en'
              ? 'Named manual backup (never auto-deleted)'
              : 'Backup manual nomeado (nunca apagado automaticamente)'
      const kindPillClass = kind === 'checkpoint' ? 'info' : kind === 'auto' ? 'warn' : 'ok'
      const isRenaming = s.renamingSlot === slot.name
      const createdStr = fmtEpoch(slot.createdEpoch || slot.modifiedEpoch)
      const gameSaveStr = fmtEpoch(slot.gameSaveEpoch || slot.modifiedEpoch)

      return `
      <div class="save-card kind-${kind}${slot.pinned ? ' is-pinned' : ''}">
        <div class="save-card-top">
          <div class="save-card-badges">
            ${
              slot.pinned
                ? `<span class="pill pin-badge" title="${
                    lang === 'en'
                      ? 'Pinned to top for quick restore (protected from automatic pruning)'
                      : 'Fixado no topo para restauração rápida (protegido contra exclusão automática)'
                  }">&#9733; ${lang === 'en' ? 'Pinned' : 'Fixado'}</span>`
                : ''
            }
            <span class="pill ${kindPillClass}" title="${esc(kindTitle)}">${kindLabel}</span>
            ${slot.hasConfig ? `<span class="pill ok" title="${lang === 'en' ? 'Includes settings.ini, bindings.ini & launcher config' : 'Inclui settings.ini, bindings.ini e config do launcher'}">Config ✓</span>` : ''}
          </div>
          <span class="save-card-size" title="${slot.files} ${lang === 'en' ? 'files' : 'arquivos'}">${fmtBytes(slot.sizeBytes)}</span>
        </div>

        ${
          isRenaming
            ? `
          <div class="save-rename-block">
            <input type="text" id="rename-slot-input" value="${esc(s.renameDraft)}" maxlength="64" placeholder="${lang === 'en' ? 'New slot name' : 'Novo nome do checkpoint'}">
            <div class="save-rename-btns">
              <button type="button" class="btn sm primary" data-action="commit-rename-slot" data-id="${esc(slot.name)}">${lang === 'en' ? 'Save' : 'Salvar'}</button>
              <button type="button" class="btn sm" data-action="cancel-rename-slot">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>
            </div>
          </div>
        `
            : `
          <div class="save-card-title-row">
            <div class="save-card-title">${esc(slot.name)}</div>
            <div class="save-card-title-actions">
              <button type="button" class="save-pin-btn${slot.pinned ? ' active' : ''}" data-action="toggle-pin-slot" data-id="${esc(slot.name)}" title="${
                slot.pinned
                  ? lang === 'en' ? 'Unpin from top' : 'Desafixar do topo'
                  : lang === 'en' ? 'Pin to top (quick restore point)' : 'Fixar no topo (ponto de restauração rápida)'
              }">${slot.pinned ? '&#9733;' : '&#9734;'}</button>
              <button type="button" class="save-edit-btn" data-action="start-rename-slot" data-id="${esc(slot.name)}" title="${lang === 'en' ? 'Rename' : 'Renomear'}">&#9998;</button>
            </div>
          </div>
        `
        }

        <div class="save-dates-stack">
          <div class="save-date-line primary">
            <span>${lang === 'en' ? 'Checkpoint:' : 'Checkpoint:'}</span>
            <strong>${esc(createdStr)}</strong>
          </div>
          <div class="save-date-line muted">
            <span>${lang === 'en' ? 'Game save:' : 'Save do jogo:'}</span>
            <span>${esc(gameSaveStr)}</span>
          </div>
        </div>

        <div class="save-card-actions-bar">
          <button type="button" class="btn sm save-restore-btn" data-action="restore-slot" data-id="${esc(slot.name)}">${lang === 'en' ? 'Restore' : 'Restaurar'}</button>
          <button type="button" class="btn sm save-zip-btn" data-action="export-save-zip" data-id="${esc(slot.name)}">ZIP</button>
          <button type="button" class="btn sm save-del-btn" data-action="delete-slot" data-id="${esc(slot.name)}" title="${lang === 'en' ? 'Delete backup' : 'Excluir backup'}">&#10005;</button>
        </div>
      </div>
    `
    })
    .join('')}</div>`
}

function renderSavesTab(s: AppState): string {
  const lang = getLang(s)
  const cfg = s.config!
  const ss = s.saveSlots
  const slots = ss?.slots ?? []
  const latestManual = slots.find((slot) => !slot.name.startsWith('_auto_backup')) ?? slots[0]
  const autoCount = cfg.launch.autoSaveBackupCount ?? 20

  const countAll = slots.length
  const countPinned = slots.filter((sl) => sl.pinned).length
  const countCk = slots.filter((sl) => sl.kind === 'checkpoint').length
  const countAuto = slots.filter((sl) => sl.kind === 'auto').length
  const countManual = slots.filter((sl) => sl.kind !== 'checkpoint' && sl.kind !== 'auto').length

  return `
    <div class="save-hero-split">
      <div class="save-active-card">
        <div class="save-active-head">
          <span class="save-kicker">${lang === 'en' ? 'ACTIVE SAVE · IN USE' : 'SAVE ATIVO · EM USO'}</span>
          <span class="pill ok">${fmtNum(ss?.activeFiles)} ${lang === 'en' ? 'files' : 'arquivos'} · ${fmtBytes(ss?.activeBytes)}</span>
        </div>
        <div class="save-active-body">
          <div class="save-active-title">${lang === 'en' ? 'Current Game Progress' : 'Progresso Atual do Jogo'}</div>
          <div class="save-active-sub">
            ${lang === 'en' ? 'Latest in-game save:' : 'Último save gravado no jogo:'}
            <strong>${ss?.activeModifiedEpoch ? esc(fmtEpoch(ss.activeModifiedEpoch)) : '—'}</strong>
          </div>
          <div class="save-autobackup-inline">
            <span>${lang === 'en' ? 'Auto-backup on game close:' : 'Auto-backup ao fechar o jogo:'}</span>
            <select data-action="launch-auto-backup-count">
              ${[0, 5, 10, 20, 50]
                .map((n) => {
                  const lbl = n === 0 ? (lang === 'en' ? 'Off' : 'Desligado') : `${lang === 'en' ? 'Last' : 'Últimos'} ${n}`
                  return `<option value="${n}" ${autoCount === n ? 'selected' : ''}>${lbl}</option>`
                })
                .join('')}
            </select>
          </div>
        </div>
        <div class="save-hero-actions">
          <button type="button" class="btn sunset" data-action="quick-checkpoint">
            + ${lang === 'en' ? 'Save Checkpoint Now' : 'Salvar Checkpoint Agora'}
          </button>
          <button type="button" class="btn glass" data-action="restore-latest-checkpoint" ${latestManual ? '' : 'disabled'}>
            ${lang === 'en' ? 'Restore Latest' : 'Restaurar Último'}
          </button>
          <button type="button" class="btn danger-ghost" data-action="reset-active-save" ${(ss?.activeFiles ?? 0) > 0 ? '' : 'disabled'}>
            ${lang === 'en' ? 'New Save (Reset)' : 'Novo Save (Zerar)'}
          </button>
        </div>
      </div>

      <div class="save-export-card">
        <div class="save-export-head">
          <span class="save-export-kicker">${lang === 'en' ? 'EXPORT & MIGRATE' : 'EXPORTAR & MIGRAR'}</span>
          <button type="button" class="save-link-btn" data-action="import-settings-bundle">${lang === 'en' ? 'Restore Configs' : 'Restaurar Configs'}</button>
        </div>
        <div class="save-tile-grid">
          <button type="button" class="save-tile" data-action="export-save-zip">
            <strong>${lang === 'en' ? 'Export Save' : 'Exportar Save'}</strong>
            <span>${lang === 'en' ? '.zip archive (+ configs)' : 'Arquivo .zip (+ configs)'}</span>
          </button>
          <button type="button" class="save-tile" data-action="import-save-zip">
            <strong>${lang === 'en' ? 'Import Save' : 'Importar Save'}</strong>
            <span>${lang === 'en' ? 'ZIP archive' : 'Arquivo .zip'}</span>
          </button>
          <button type="button" class="save-tile" data-action="export-settings-bundle">
            <strong>${lang === 'en' ? 'Backup Configs' : 'Backup Configs'}</strong>
            <span>settings + binds</span>
          </button>
          <button type="button" class="save-tile" data-action="open-saves-folder">
            <strong>${lang === 'en' ? 'Open Folder' : 'Abrir Pasta'}</strong>
            <span>Explorer</span>
          </button>
        </div>
      </div>
    </div>

    <div class="save-create-strip">
      <div class="save-create-label">
        <strong>${lang === 'en' ? 'Create Named Backup' : 'Criar Novo Backup Nomeado'}</strong>
        <span>${lang === 'en' ? 'Never deleted automatically — ideal before big missions or experiments.' : 'Nunca apagado automaticamente — ideal antes de missões ou testes.'}</span>
      </div>
      <div class="save-named-inline">
        <input type="text" id="new-slot-name" placeholder="${lang === 'en' ? 'Name (e.g. Before mission)...' : 'Nome do backup (ex.: Antes da missão)...'}">
        <button type="button" class="btn sm primary" data-action="backup-slot">+ ${lang === 'en' ? 'Create Backup' : 'Criar Backup'}</button>
      </div>
    </div>

    <div class="save-toolbar-bar">
      <div class="save-filter-pills">
        ${(
          [
            ['all', lang === 'en' ? `All (${countAll})` : `Todos (${countAll})`],
            ...(countPinned > 0 || s.saveFilter === 'pinned'
              ? ([['pinned', `★ ${lang === 'en' ? 'Pinned' : 'Fixados'} (${countPinned})`]] as const)
              : []),
            ['checkpoint', `Checkpoints (${countCk})`],
            ['auto', lang === 'en' ? `Automatic (${countAuto})` : `Automáticos (${countAuto})`],
            ['manual', lang === 'en' ? `Manual (${countManual})` : `Manuais (${countManual})`],
          ] as const
        )
          .map(
            ([val, label]) =>
              `<button type="button" class="save-filter-pill${val === 'pinned' ? ' pinned-pill' : ''} ${s.saveFilter === val ? 'active' : ''}" data-action="save-filter" data-value="${val}">${label}</button>`,
          )
          .join('')}
      </div>
      <div class="save-toolbar-right">
        <input type="text" id="save-search-input" class="save-search-input" data-action="save-search" value="${esc(s.saveSearch)}" placeholder="${lang === 'en' ? 'Search backups by name...' : 'Filtrar backups por nome...'}">
      </div>
    </div>

    <div id="save-cards-list">
      ${renderSaveCardsHtml(s)}
    </div>

    <div class="card save-import-card">
      <div class="card-title">
        <span>${lang === 'en' ? 'Import From Other Local Installations' : 'Importar de Outras Instalações Locais'}</span>
        <button type="button" class="btn sm" data-action="browse-import-saves">${lang === 'en' ? 'Browse Folder...' : 'Procurar Pasta...'}</button>
      </div>
      ${
        s.importableSaves.length > 0
          ? s.importableSaves
              .map(
                (src) => `
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label">${esc(src.label)} <span class="pill ok">${src.slots} ${lang === 'en' ? 'file(s)' : 'arquivo(s)'}</span></div>
              <div class="setting-desc" style="font-family:var(--font-mono)">${esc(src.dataDir)}</div>
            </div>
            <div class="setting-ctrl">
              <button type="button" class="btn sm" data-action="import-saves" data-value="${esc(src.dataDir)}">${lang === 'en' ? 'Import' : 'Importar'}</button>
            </div>
          </div>
        `,
              )
              .join('')
          : `<div style="font-size:12.5px;color:var(--fg-muted)">${
              lang === 'en'
                ? 'No other local save folders detected automatically. Click "Browse Folder..." to choose any data/ directory.'
                : 'Nenhuma outra instalação com saves encontrada automaticamente. Clique em "Procurar Pasta..." para escolher qualquer pasta data/.'
            }</div>`
      }
    </div>
  `
}

function renderCreditsTab(s: AppState): string {
  const lang = getLang(s)
  return `
    <div class="page-header">
      <div>
        <h1>${esc(t(lang, 'credits.title'))}</h1>
        <p>${esc(t(lang, 'credits.subtitle'))}</p>
      </div>
    </div>

    <div class="credits-hero">
      <img src="${remonoBannerUrl}" alt="reMono — High-FPS DX12 Engine & Launcher">
    </div>

    <div class="card">
      <div class="card-title"><span>reMono Project · GPL-3.0-or-later</span></div>
      <p style="margin:0 0 10px;color:#cbd5e1">
        ${
          lang === 'en'
            ? '<strong>reMono</strong> is an independent, high-performance DirectX 12 translation runtime and launcher designed to run The Game on PC at console-faithful visual quality while pushing toward native 60 FPS — combining in-memory CPU optimizations, stutter-free shader pre-compilation, shadow fixes, and a standalone Rust + Tauri v2 launcher.'
            : '<strong>reMono</strong> é uma distribuição independente de alta performance em DirectX 12 focada em rodar O Jogo no PC em qualidade fiel de console rumo aos 60 FPS nativos — unindo otimizações de CPU em memória, compilação assíncrona sem stuttering, correções de sombras e um launcher nativo independente em Rust + Tauri v2.'
        }
      </p>
      <p style="margin:0;color:var(--fg-muted);font-size:12.5px">
        ${
          lang === 'en'
            ? 'Zero game binaries, proprietary assets, cryptographic keys, or copyrighted material from Lost are distributed by this project. Full source code and attribution are maintained under GNU GPL-3.0-or-later (see <code>PROVENANCE.md</code>).'
            : 'Nenhum binário de jogo, ativo proprietário, chave ou conteúdo protegido da Perdi é distribuído por este projeto. Todo o código-fonte e atribuição são mantidos sob GNU GPL-3.0-or-later (veja <code>PROVENANCE.md</code>).'
        }
      </p>
      <div class="hosting-notice">
        ${
          lang === 'en'
            ? '<strong>Official Hosting Notice:</strong> At this time there is no self-hosted Git server yet — this project is hosted exclusively on GitHub. If a self-hosted Git server is launched in the future to continue maintaining the project outside GitHub, users will be informed via <strong>Fluxer.Name (fluxer.name/vednix)</strong>.'
            : '<strong>Aviso de Hospedagem Oficial:</strong> No momento ainda não há um servidor Git próprio hospedado — este projeto está hospedado exclusivamente no GitHub. Caso um servidor Git próprio seja aberto no futuro para continuar mantendo o projeto fora da plataforma atual, todos serão informados através do <strong>Fluxer.Name (fluxer.name/vednix)</strong>.'
        }
      </div>
    </div>

    <div class="grid-2">
      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Open-Source Foundations & Attribution' : 'Bases Open-Source & Atribuição'}</span></div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">${lang === 'en' ? 'Prior Community Open-Source Contributors (GPL-3.0)' : 'Contribuidores Open-Source Anteriores da Comunidade (GPL-3.0)'}</div>
            <div class="setting-desc">
              ${
                lang === 'en'
                  ? 'reMono builds upon the hard work of earlier open-source DirectX 12 translation layers, shader translator improvements, and async pipeline forks. We sincerely apologize for omitting direct repository names and URLs here — this precaution is strictly to keep the repository safe and compliant while honoring GPL-3.0 provenance.'
                  : 'O reMono combina e evolui o trabalho de projetos open-source anteriores da comunidade (camada DX12, tradutor de shaders e pipelines assíncronos). Pedimos sinceras desculpas por omitir nomes e links diretos de repositórios anteriores — fazemos isso estritamente por segurança do repositório, preservando o crédito comunitário sob GPL-3.0.'
              }
            </div>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label">reMono (Vednix)</div>
            <div class="setting-desc">
              ${
                lang === 'en'
            ? 'In-memory CPU performance optimizations, 3-tier shader pre-compiler, 5-mode F9 HUD, Save & Config Checkpoint Manager, and native Tauri v2 Launcher.'
            : 'Otimizações de CPU em memória, compilador de shaders em 3 níveis, HUD F9 em 5 modos, Gerenciador de Saves & Configs e Launcher nativo em Tauri v2.'
              }
            </div>
          </div>
        </div>
      </div>

      <div class="card">
        <div class="card-title"><span>${lang === 'en' ? 'Community Mods & SDKs' : 'Mods & SDKs da Comunidade'}</span></div>
        <div class="setting-row"><div class="setting-info"><div class="setting-label">VISE (letilav0) &amp; ViceHook (0x000NULL)</div><div class="setting-desc">${lang === 'en' ? 'Community mod menus and coordinate / teleport utilities.' : 'Mod menus da comunidade e utilitários de teleporte / coordenadas.'}</div></div></div>
        <div class="setting-row"><div class="setting-info"><div class="setting-label">Kerosene (ACDevkit · MIT)</div><div class="setting-desc">${lang === 'en' ? 'Open-source modding and scripting runtime compatible with reMono.' : 'Runtime open-source de modding e scripting compatível com o reMono.'}</div></div></div>
        <div class="setting-row"><div class="setting-info"><div class="setting-label">VarIable Weather Everywhere (Adstar123)</div><div class="setting-desc">${lang === 'en' ? 'Dynamic realistic weather spells, storms, and seasonal cycles.' : 'Ciclos climáticos dinâmicos realistas, tempestades e estações.'}</div></div></div>
        <div class="setting-row"><div class="setting-info"><div class="setting-label">4PlayersCoop (vyksav)</div><div class="setting-desc">${lang === 'en' ? '2–4 player cooperative mode with Dynamic Shared Camera.' : 'Modo cooperativo para 2–4 jogadores com Câmera Dinâmica Compartilhada.'}</div></div></div>
        <div class="setting-row"><div class="setting-info"><div class="setting-label">${lang === 'en' ? 'Runtimes & Frameworks' : 'SDKs & Ferramentas'}</div><div class="setting-desc">Rust, Tauri v2, SDL3, Direct3D 12 Agility SDK, NVIDIA DLSS/Streamline, MFG-Unlocker (dashdogy), dlssg_for_sm86 (sdli1995), AMD FidelityFX, Intel XeSS, Intel PresentMon 2.6.1.</div></div></div>
      </div>
    </div>
  `
}

function renderFrametimeSvg(summary: BenchmarkSummary, lang: Lang): string {
  const buckets = summary.buckets ?? []
  if (buckets.length < 2) return ''
  const W = 680
  const H = 156
  const padL = 38
  const padR = 12
  const padT = 14
  const padB = 22
  const plotW = W - padL - padR
  const plotH = H - padT - padB
  const maxObserved = Math.max(...buckets.map((b) => Math.max(b.p95Ms, b.meanMs)), 40)
  const yMax = Math.min(Math.max(Math.ceil(maxObserved / 10) * 10, 50), 140)
  const xAt = (i: number) => padL + (i / (buckets.length - 1)) * plotW
  const yAt = (ms: number) => padT + plotH - (Math.min(Math.max(ms, 0), yMax) / yMax) * plotH

  const upperPts = buckets.map((b, i) => `${xAt(i).toFixed(1)},${yAt(b.p95Ms).toFixed(1)}`)
  const lowerPts = [...buckets]
    .reverse()
    .map((b, r) => `${xAt(buckets.length - 1 - r).toFixed(1)},${yAt(b.p5Ms).toFixed(1)}`)
  const bandPoly = `${upperPts.join(' ')} ${lowerPts.join(' ')}`
  const meanLine = buckets.map((b, i) => `${xAt(i).toFixed(1)},${yAt(b.meanMs).toFixed(1)}`).join(' ')

  const refLines = [
    { ms: 16.67, label: '60 FPS', color: 'rgba(52, 211, 153, 0.45)' },
    { ms: 33.33, label: '30 FPS', color: 'rgba(251, 191, 36, 0.45)' },
    ...(yMax >= 55 ? [{ ms: 50, label: '50 ms', color: 'rgba(251, 113, 133, 0.38)' }] : []),
  ]
    .filter((r) => r.ms <= yMax)
    .map((r) => {
      const y = yAt(r.ms).toFixed(1)
      return `
        <line x1="${padL}" y1="${y}" x2="${W - padR}" y2="${y}" stroke="${r.color}" stroke-dasharray="4 4" stroke-width="1" />
        <text x="${padL - 5}" y="${(Number(y) + 3).toFixed(1)}" text-anchor="end" font-size="9.5" fill="rgba(203, 213, 225, 0.72)">${r.label}</text>
      `
    })
    .join('')

  const spikes = buckets
    .map((b, i) => {
      if (b.hitches <= 0) return ''
      const x = xAt(i).toFixed(1)
      const yTop = yAt(Math.min(b.maxMs, yMax)).toFixed(1)
      const stroke = b.maxMs >= 100 ? '#fb7185' : '#fbbf24'
      return `<line x1="${x}" y1="${(padT + plotH).toFixed(1)}" x2="${x}" y2="${yTop}" stroke="${stroke}" stroke-width="2" stroke-opacity="0.72" />`
    })
    .join('')

  const midT = (summary.durationSecs / 2).toFixed(0)
  const endT = summary.durationSecs.toFixed(0)

  return `
    <div class="ft-chart-wrap">
      <svg class="ft-chart-svg" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Frametime graph">
        <rect x="${padL}" y="${padT}" width="${plotW}" height="${plotH}" rx="4" fill="rgba(2, 6, 23, 0.55)" stroke="rgba(148, 163, 184, 0.14)" />
        ${refLines}
        ${spikes}
        <polygon points="${bandPoly}" fill="rgba(56, 189, 248, 0.18)" />
        <polyline points="${meanLine}" fill="none" stroke="#38bdf8" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" />
        <text x="${padL}" y="${H - 5}" font-size="9.5" fill="rgba(148, 163, 184, 0.8)">0s</text>
        <text x="${(padL + plotW / 2).toFixed(1)}" y="${H - 5}" text-anchor="middle" font-size="9.5" fill="rgba(148, 163, 184, 0.8)">${midT}s</text>
        <text x="${W - padR}" y="${H - 5}" text-anchor="end" font-size="9.5" fill="rgba(148, 163, 184, 0.8)">${endT}s</text>
      </svg>
      <div class="ft-legend">
        <span><i class="ft-dot mean"></i>${lang === 'en' ? 'Mean frametime' : 'Frametime médio'}</span>
        <span><i class="ft-dot band"></i>${lang === 'en' ? 'P5–P95 spread' : 'Faixa P5–P95'}</span>
        <span><i class="ft-dot spike"></i>${lang === 'en' ? 'Hitches ≥50 ms' : 'Travadas ≥50 ms'}</span>
        <span class="ft-legend-right">P5 ${summary.p5Ms.toFixed(1)} ms · Med ${summary.medianMs.toFixed(1)} ms · P95 ${summary.p95Ms.toFixed(1)} ms · Max ${summary.maxMs.toFixed(1)} ms</span>
      </div>
    </div>
  `
}

function renderAdviceCard(s: AppState, advice: AdviceItem[], lang: Lang): string {
  if (!advice || advice.length === 0) return ''
  const iconFor = (sev: string) =>
    sev === 'critical' ? '⚠' : sev === 'warn' ? '!' : sev === 'ok' ? '✓' : 'ℹ'
  const gitBase = (s.config?.community.gitUrl || 'https://github.com/Vednix/reMono').replace(/\/+$/, '')
  const appVer = s.boot?.appVersion ?? '1.2.2-beta.2'
  const guideUrl = `${gitBase}/blob/v${appVer}/docs/LAUNCHER-GUIDE.md`
  return `
    <div class="card">
      <div class="bench-sec-head">
        <div class="modal-head-text">
          <div class="bench-sec-title">
            <span>${lang === 'en' ? 'Local Hardware & Session Advisor' : 'Consultor Técnico Local (Hardware & Sessão)'}</span>
            <span class="pill ok">${lang === 'en' ? 'Offline · Zero CPU' : 'Offline · 0% CPU'}</span>
          </div>
          <div class="bench-sec-desc">${
            lang === 'en'
              ? 'Automatic analysis of your GPU/VRAM/RAM, active settings, and last gameplay frametimes — plus 1-click prompt export for ChatGPT.'
              : 'Análise automática da sua GPU/VRAM/RAM, configurações ativas e frametimes da última partida — além de prompt pronto em 1 clique para o ChatGPT.'
          }</div>
        </div>
        <div class="inline-actions-row">
          <button type="button" class="btn primary sm" data-action="copy-ai-prompt">${
            lang === 'en' ? 'Copy Prompt for ChatGPT' : 'Copiar Prompt p/ ChatGPT'
          }</button>
          <button type="button" class="btn sm" data-action="zip-logs">${
            lang === 'en' ? 'Export Logs (.zip)' : 'Exportar Logs (.zip)'
          }</button>
          <button type="button" class="btn sm" data-action="open-url" data-value="${esc(guideUrl)}">${
            lang === 'en' ? 'Launcher Guide' : 'Manual do Launcher'
          }</button>
        </div>
      </div>
      <div class="ai-steps-strip">
        <span class="ai-step-chip"><strong>1.</strong> ${lang === 'en' ? 'Export Logs (.zip)' : 'Exportar Logs (.zip)'}</span>
        <span class="ai-step-arrow">→</span>
        <span class="ai-step-chip"><strong>2.</strong> ${lang === 'en' ? 'Copy Prompt' : 'Copiar Prompt'}</span>
        <span class="ai-step-arrow">→</span>
        <span class="ai-step-chip"><strong>3.</strong> ${
          lang === 'en'
            ? 'Paste in ChatGPT + attach the .zip (menu map & Launcher Guide are already included)'
            : 'Colar no ChatGPT + anexar o .zip (o mapa de menus e o Manual já vão junto)'
        }</span>
      </div>
      <div class="advisor-grid">
        ${advice
          .map(
            (a) => `
          <div class="advisor-item ${esc(a.severity)}">
            <div class="advisor-badge">${iconFor(a.severity)}</div>
            <div class="advisor-body">
              <div class="advisor-title">${esc(lang === 'en' ? a.titleEn : a.titlePt)}</div>
              <div class="advisor-text">${esc(lang === 'en' ? a.bodyEn : a.bodyPt)}</div>
            </div>
          </div>
        `,
          )
          .join('')}
      </div>
    </div>
  `
}

function renderBenchmarksTab(s: AppState): string {
  const lang = getLang(s)
  const cfg = s.config!
  const hw = s.hardware
  const gpuLower = (hw?.gpu ?? '').toLowerCase()
  const isIntelGpu = gpuLower.includes('intel') && !gpuLower.includes('nvidia') && !gpuLower.includes('radeon')
  const expectedUpMode = isIntelGpu ? 'ultra quality' : 'quality'
  const fg = (s.settings.frame_generation ?? 'default').toLowerCase()
  const upscalerMode = (s.settings.upscaler_mode ?? 'quality').toLowerCase()
  const refActive =
    cfg.launch.console === 'series-x' &&
    cfg.launch.resolution === '3840x2160' &&
    cfg.launch.streamBudget == null &&
    cfg.launch.rt !== 'off' &&
    (fg === 'off' || fg === 'default') &&
    upscalerMode === expectedUpMode
  const pmReady =
    Boolean(s.benchmarkStatus?.presentmonInstalled) ||
    s.runtimes.some((r) => r.id === 'presentmon' && r.status === 'Verified')
  const pmDownloading = s.downloadingRuntime === 'presentmon'
  const latest = s.benchmarkStatus?.latest ?? null
  const lastSession = s.benchmarkStatus?.lastSession ?? null
  const telemetry = s.benchmarkStatus?.telemetry ?? null
  const advice = s.benchmarkStatus?.advice ?? []
  const gameRunning = Boolean(s.processStatus?.active && s.processStatus.kind === 'play')
  const busyAny = Boolean(s.processStatus?.active || s.shaderProgress?.active)
  const snap = s.configSnapshot

  return `
    <div class="page-header">
      <div>
        <h1>${lang === 'en' ? 'Benchmarks & Diagnostics' : 'Benchmarks & Diagnósticos'}</h1>
        <p>${
          lang === 'en'
            ? 'Automatic zero-overhead session frametime dashboard (.ftbin), local hardware advisor, PresentMon captures, and 1-click AI diagnostic export.'
            : 'Painel automático de frametime da última partida (.ftbin, zero overhead), consultor técnico local, capturas PresentMon e exportação para IA em 1 clique.'
        }</p>
      </div>
      <div class="header-actions">
        <button type="button" class="btn sm" data-action="refresh-benchmark">${lang === 'en' ? 'Refresh' : 'Atualizar'}</button>
        <button type="button" class="btn sm" data-action="open-benchmarks-folder">${lang === 'en' ? 'Open Benchmarks Folder' : 'Abrir Pasta Benchmarks'}</button>
      </div>
    </div>

    ${
      s.benchmarkNotice
        ? `<div class="bench-inline-notice ${s.benchmarkNotice.tone}"><span>${s.benchmarkNotice.tone === 'ok' ? '✓' : 'ℹ'}</span><span>${esc(s.benchmarkNotice.text)}</span></div>`
        : ''
    }

    <div class="bench-page-grid">
      <div class="card">
        <div class="bench-sec-head">
          <div class="modal-head-text">
            <div class="bench-sec-title">
              <span>${lang === 'en' ? 'Last Gameplay Session (Automatic · Zero Overhead)' : 'Última Partida (Automático · Zero Impacto de CPU)'}</span>
              <span class="pill ${lastSession ? 'ok' : 'info'}">${lastSession ? `${fmtNum(lastSession.frames)} frames · ${lastSession.durationSecs.toFixed(0)}s` : '.ftbin'}</span>
            </div>
            <div class="bench-sec-desc">${
              lang === 'en'
                ? 'Every normal Play session automatically logs per-frame presentation timings in a tiny binary buffer (~4 bytes/frame) with zero CPU overhead.'
                : 'Toda sessão normal de jogo grava automaticamente os frametimes em um arquivo binário ultraleve (~4 bytes/quadro) sem nenhum impacto de CPU.'
            }</div>
          </div>
          ${
            telemetry
              ? `<div class="telemetry-pills">
                  ${
                    telemetry.vramPeakMb != null
                      ? `<span class="pill ${
                          telemetry.vramBudgetMb != null && telemetry.vramPeakMb > telemetry.vramBudgetMb
                            ? 'warn'
                            : 'info'
                        }">VRAM ${telemetry.vramPeakMb} / ${telemetry.vramBudgetMb ?? '?'} MB</span>`
                      : ''
                  }
                  ${telemetry.l0SpillActive ? `<span class="pill info">RAM L0 Spill</span>` : ''}
                  ${telemetry.noRtActive ? `<span class="pill info">Non-RT SM 6.6</span>` : ''}
                  ${telemetry.pipelinesLoaded != null ? `<span class="pill info">${fmtNum(telemetry.pipelinesLoaded)} PSOs</span>` : ''}
                </div>`
              : ''
          }
        </div>
        ${
          lastSession
            ? `
          <div class="ref-bench-summary">
            <div class="ref-bench-summary-head">
              <span><code>${esc(lastSession.fileName)}</code> · reMono v${esc(lastSession.appVersion)} · ${esc(lastSession.console)} · ${esc(lastSession.resolution)} · ${esc(lastSession.upscaler)}</span>
            </div>
            <div class="ref-bench-metrics">
              <div class="ref-bench-metric"><div class="k">AVG FPS</div><div class="v accent">${lastSession.avgFps.toFixed(1)}</div></div>
              <div class="ref-bench-metric"><div class="k">1% Low</div><div class="v ok">${lastSession.low1Fps.toFixed(1)}</div></div>
              <div class="ref-bench-metric"><div class="k">0.1% Low</div><div class="v">${lastSession.low01Fps.toFixed(1)}</div></div>
              <div class="ref-bench-metric"><div class="k">Min / Max</div><div class="v">${lastSession.minFps.toFixed(0)} / ${lastSession.maxFps.toFixed(0)}</div></div>
              <div class="ref-bench-metric"><div class="k">${lang === 'en' ? 'Median / P95' : 'Mediana / P95'}</div><div class="v">${lastSession.medianMs.toFixed(1)} / ${lastSession.p95Ms.toFixed(1)} ms</div></div>
              <div class="ref-bench-metric"><div class="k">&gt;50 / &gt;100 ms</div><div class="v">${lastSession.hitches50ms} / ${lastSession.hitches100ms}</div></div>
            </div>
            ${renderFrametimeSvg(lastSession, lang)}
          </div>
        `
            : `<div class="bench-empty-hint">${
                lang === 'en'
                  ? 'No recorded session yet. Play normally once and reopen this tab to inspect your frametime graph, 1% Low stability, and hardware recommendations.'
                  : 'Nenhuma partida gravada ainda. Jogue normalmente uma vez e volte aqui para ver o gráfico de frametime, 1% Low e diagnóstico automático.'
              }</div>`
        }
      </div>

      ${renderAdviceCard(s, advice, lang)}

      <div class="card">
        <div class="bench-sec-head">
          <div class="modal-head-text">
            <div class="bench-sec-title">
              <span>${lang === 'en' ? 'Frametime Capture (PresentMon · Any Resolution / Console)' : 'Captura de Frametime (PresentMon · Qualquer Resolução / Console)'}</span>
              <span class="pill ${pmReady ? 'ok' : 'info'}">PresentMon: ${pmReady ? 'OK' : (lang === 'en' ? 'Auto-install (~1 MB)' : 'Auto-instalar (~1 MB)')}</span>
            </div>
            <div class="bench-sec-desc">${
              lang === 'en'
                ? 'Records 65 seconds of per-frame GPU/CPU telemetry on your <strong>current</strong> profile (works on Series S 1080p, 1440p, or Series X 4K).'
                : 'Grava 65 segundos de telemetria quadro-a-quadro usando o seu perfil <strong>atual</strong> (funciona em Series S 1080p, 1440p ou Series X 4K).'
            }</div>
          </div>
          <div class="inline-actions-row">
            <button type="button" class="btn primary sm" data-action="record-reference-test" ${s.benchmarkBusy || pmDownloading ? 'disabled' : ''}>${
              pmDownloading
                ? lang === 'en'
                  ? 'Installing PresentMon...'
                  : 'Instalando PresentMon...'
                : gameRunning
                  ? lang === 'en'
                    ? 'Capture 65s PresentMon CSV'
                    : 'Capturar 65s PresentMon CSV'
                  : lang === 'en'
                    ? 'Launch & Record (65s PresentMon)'
                    : 'Iniciar e Gravar (65s PresentMon)'
            }</button>
          </div>
        </div>
        ${
          latest
            ? `
          <div class="ref-bench-summary">
            <div class="ref-bench-summary-head">
              <span><strong>${lang === 'en' ? 'Last PresentMon Capture:' : 'Última Captura PresentMon:'}</strong> <code>${esc(latest.fileName)}</code> · reMono v${esc(latest.appVersion)} · ${esc(latest.resolution)} · ${esc(latest.upscaler)}</span>
              <div class="inline-actions-row">
                <button type="button" class="btn sm" data-action="open-benchmarks-folder">${lang === 'en' ? 'Open Folder' : 'Abrir Pasta'}</button>
              </div>
            </div>
            <div class="ref-bench-metrics">
              <div class="ref-bench-metric"><div class="k">AVG FPS</div><div class="v accent">${latest.avgFps.toFixed(1)}</div></div>
              <div class="ref-bench-metric"><div class="k">1% Low</div><div class="v ok">${latest.low1Fps.toFixed(1)}</div></div>
              <div class="ref-bench-metric"><div class="k">0.1% Low</div><div class="v">${latest.low01Fps.toFixed(1)}</div></div>
              <div class="ref-bench-metric"><div class="k">Min / Max</div><div class="v">${latest.minFps.toFixed(0)} / ${latest.maxFps.toFixed(0)}</div></div>
              <div class="ref-bench-metric"><div class="k">${lang === 'en' ? 'Duration' : 'Duração'}</div><div class="v">${latest.durationSecs.toFixed(1)}s</div></div>
              ${
                latest.peakRamGb != null
                  ? `<div class="ref-bench-metric"><div class="k">RAM Peak</div><div class="v">${latest.peakRamGb.toFixed(1)} GB</div></div>`
                  : `<div class="ref-bench-metric"><div class="k">&gt;50 ms</div><div class="v">${latest.hitches50ms}</div></div>`
              }
            </div>
            ${renderFrametimeSvg(latest, lang)}
          </div>
        `
            : ''
        }
      </div>

      <div class="card">
        <div class="bench-sec-head">
          <div class="modal-head-text">
            <div class="bench-sec-title">
              <span>${lang === 'en' ? 'Reference 4K Comparison Preset' : 'Preset Padrão 4K de Comparação'}</span>
              ${refActive ? `<span class="pill ok">✓ ${lang === 'en' ? 'Active Profile' : 'Perfil 4K Ativo'}</span>` : `<span class="pill info">Series X · 4K · RT ON · FG OFF</span>`}
            </div>
            <div class="bench-sec-desc">${
              lang === 'en'
                ? 'Applies the standard comparison preset (Series X, 3840×2160, 6236 MB stream pool, Quality upscaling, Hardware RT ON, FG OFF, Detailed F9 HUD). Your current settings are backed up automatically so you can restore them anytime.'
                : 'Aplica o preset padrão de comparação (Series X, 3840×2160, stream pool 6236 MB, upscaling Quality, RT Hardware ON, FG OFF, HUD F9 Detalhado). Suas configs atuais são salvas automaticamente para restaurar quando quiser.'
            }</div>
          </div>
          <div class="inline-actions-row">
            <button type="button" class="btn sm" data-action="apply-preset" data-value="ref-4k" ${s.benchmarkBusy ? 'disabled' : ''}>${
              refActive
                ? lang === 'en'
                  ? '✓ 4K Active'
                  : '✓ 4K Ativo'
                : lang === 'en'
                  ? 'Apply Reference 4K'
                  : 'Aplicar 4K Referência'
            }</button>
            ${
              snap
                ? `<button type="button" class="btn sm primary" data-action="restore-config-snapshot" ${s.benchmarkBusy ? 'disabled' : ''}>${
                    lang === 'en' ? 'Restore My Config' : 'Restaurar Minha Config'
                  }</button>`
                : ''
            }
          </div>
        </div>
      </div>

      <div class="card">
        <div class="bench-sec-head">
          <div class="bench-sec-title">
            <span>${lang === 'en' ? 'Diagnostic & Support Logs (CPU/GPU Tuning)' : 'Logs de Diagnóstico (Otimização & Suporte)'}</span>
          </div>
          <div class="inline-actions-row">
            <button type="button" class="btn primary sm" data-action="play-with-diagnostics" ${busyAny ? 'disabled' : ''} title="${
              gameRunning
                ? lang === 'en'
                  ? 'Close the running game first to start a new session with Diagnostics'
                  : 'Feche o jogo atual antes de iniciar uma sessão com diagnóstico'
                : ''
            }">${lang === 'en' ? 'Play with Diagnostics' : 'Jogar c/ Diagnóstico'}</button>
            <button type="button" class="btn sm" data-action="zip-logs">${lang === 'en' ? 'Export Logs (.zip)' : 'Exportar Logs (.zip)'}</button>
            <button type="button" class="btn sm" data-action="open-logs">${lang === 'en' ? 'Open Logs Folder' : 'Abrir Pasta Logs'}</button>
          </div>
        </div>
        ${
          gameRunning
            ? `<div class="bench-running-hint">${
                lang === 'en'
                  ? 'The game is currently running — close it first if you want to launch a fresh session via <strong>Play with Diagnostics</strong>, or click <strong>Capture 65s PresentMon CSV</strong> above right now.'
                  : 'O jogo já está em execução — feche-o primeiro para iniciar uma nova sessão em <strong>Jogar c/ Diagnóstico</strong>, ou clique em <strong>Capturar 65s PresentMon CSV</strong> acima agora mesmo.'
              }</div>`
            : ''
        }
        <ol class="bench-steps">
          <li>${
            lang === 'en'
              ? 'Click <strong>Play with Diagnostics</strong> — runs <em>only this session</em> with detailed CPU/streaming/RAM telemetry while keeping your own graphics settings (works on Series S, 1080p, 1440p, or 4K).'
              : 'Clique em <strong>Jogar c/ Diagnóstico</strong> — grava telemetria detalhada de CPU/streaming/RAM <em>somente nesta sessão</em> mantendo suas configs atuais (funciona em Series S, 1080p, 1440p ou 4K).'
          }</li>
          <li>${
            lang === 'en'
              ? 'Play for <strong>at least 5 minutes</strong> in the area where FPS drops or stutters occur, then close the game.'
              : 'Jogue por <strong>pelo menos 5 minutos</strong> no trecho com queda de FPS ou travamentos e depois feche o jogo.'
          }</li>
          <li>${
            lang === 'en'
              ? 'Click <strong>Export Logs (.zip)</strong> — Windows Explorer opens directly with the ready-to-share <code>.zip</code> selected.'
              : 'Clique em <strong>Exportar Logs (.zip)</strong> — o Windows Explorer abre direto na pasta com o <code>.zip</code> selecionado pronto para enviar.'
          }</li>
        </ol>
        <div class="setting-row setting-row-noborder">
          <div class="setting-info">
            <div class="setting-label">
              ${lang === 'en' ? 'Include per-frame PresentMon CSV (Optional)' : 'Incluir frametime quadro-a-quadro PresentMon (Opcional)'}
              <span class="pill uac">Admin (UAC)</span>
            </div>
            <div class="setting-desc">${
              lang === 'en'
                ? 'Applies only when launching via <strong>Play with Diagnostics</strong>. Auto-installs official Intel PresentMon 2.6.1 (~1 MB) if missing.'
                : 'Usado apenas ao clicar em <strong>Jogar c/ Diagnóstico</strong>. Instala automaticamente o Intel PresentMon 2.6.1 (~1 MB) se necessário.'
            }</div>
          </div>
          <div class="setting-ctrl">${toggleBtn('toggle-diag-presentmon', s.diagIncludePresentmon, 'diagIncludePresentmon')}</div>
        </div>
        ${
          cfg.launch.uiMode === 'advanced'
            ? `<div class="setting-row setting-row-noborder">
                <div class="setting-info">
                  <div class="setting-label">
                    ${lang === 'en' ? 'Capture per-pass GPU frametimes (LARP_CARD_TIMES)' : 'Capturar Frametimes GPU por Pass (LARP_CARD_TIMES)'}
                    <span class="pill warn">${lang === 'en' ? '~1–2 ms overhead' : '~1–2 ms impacto'}</span>
                  </div>
                  <div class="setting-desc">${
                    lang === 'en'
                      ? 'Logs exact <code>ms/f</code> for every shader and render pass during gameplay for diagnostics/sharing. Keep OFF for normal play.'
                      : 'Grava o <code>ms/f</code> exato de cada shader e pass no log durante a gameplay para diagnóstico e análise. Deixe DESLIGADO no uso normal.'
                  }</div>
                </div>
                <div class="setting-ctrl">
                  ${toggleBtn('launch-toggle', Boolean(cfg.launch.cardTimes), 'cardTimes')}
                  <button type="button" class="btn sm" data-action="zip-logs">${lang === 'en' ? 'Zip Logs (.zip)' : 'Compactar Logs (.zip)'}</button>
                </div>
              </div>`
            : ''
        }
      </div>
    </div>
  `
}

export function renderSpotlightListHtml(s: AppState): string {
  const lang = getLang(s)
  const catalog = buildSpotlightCatalog(s)
  const matches = filterSpotlightItems(catalog, s.spotlightQuery, 12)
  if (matches.length === 0) {
    return `<div class="spotlight-empty">${
      lang === 'en'
        ? `No settings or tabs matched "${esc(s.spotlightQuery)}". Try terms like ReBAR, DLSS, VRAM, Reflex, Kerosene, or Factory Reset.`
        : `Nenhuma opção encontrada para "${esc(s.spotlightQuery)}". Tente termos como ReBAR, DLSS, VRAM, Reflex, Kerosene ou Padrão de Fábrica.`
    }</div>`
  }
  const activeIdx = Math.min(Math.max(s.spotlightIndex, 0), matches.length - 1)
  return matches
    .map(
      (item, idx) => `
      <button type="button" class="spotlight-item ${idx === activeIdx ? 'active' : ''}" data-action="spotlight-pick" data-id="${esc(item.id)}">
        <div class="spotlight-item-main">
          <div class="spotlight-item-title">${esc(item.title)}</div>
          <div class="spotlight-item-sub">${esc(item.subtitle)}</div>
          ${
            item.tags && item.tags.length > 0
              ? `<div class="spotlight-tags">${item.tags.map((tg) => `<span class="spotlight-tag">${esc(tg)}</span>`).join('')}</div>`
              : ''
          }
        </div>
        <span class="pill info">${esc(item.category)}</span>
      </button>
    `,
    )
    .join('')
}

function renderConsoleDrawer(s: AppState): string {
  const lang = getLang(s)
  const en = lang === 'en'
  const filtered = s.logs.filter((l) => {
    if (s.consoleFilter === 'all') return true
    return l.category === s.consoleFilter
  })
  return `
    <section class="console-drawer ${s.consoleOpen ? '' : 'hidden'}">
      <div class="console-bar">
        <div style="display:flex;align-items:center;gap:8px">
          <strong style="font-size:12px;font-family:var(--font-mono);color:var(--accent)">&gt;_ ${en ? 'Live Console' : 'Console ao Vivo'}</strong>
          ${segButtons('console-filter', s.consoleFilter, [
            { value: 'all', label: en ? 'All' : 'Todos' },
            { value: 'game', label: en ? 'Game' : 'Jogo' },
            { value: 'shaders', label: 'Shaders' },
          ])}
        </div>
        <div style="display:flex;align-items:center;gap:6px">
          <button type="button" class="btn sm" data-action="zip-logs">ZIP Logs</button>
          <button type="button" class="btn sm" data-action="copy-logs">${en ? 'Copy' : 'Copiar'}</button>
          <button type="button" class="btn sm" data-action="clear-logs">${en ? 'Clear' : 'Limpar'}</button>
          <button type="button" class="btn sm" data-action="open-logs">${en ? 'Open Logs Folder' : 'Abrir Pasta Logs'}</button>
          <button type="button" class="btn sm" data-action="toggle-console">${en ? 'Hide' : 'Ocultar'}</button>
        </div>
      </div>
      <div class="console-body" id="console-body">
        ${
          filtered.length > 0
            ? filtered
                .slice(-500)
                .map(
                  (l) => `<div class="log-line"><span class="log-ts">${esc(l.timestamp)}</span><span class="log-src ${esc(l.source)}">[${esc(l.source)}]</span><span>${esc(l.text)}</span></div>`,
                )
                .join('')
            : `<div style="color:var(--fg-subtle)">${lang === 'en' ? 'No output yet. Launch the game or start shader compilation to watch live logs here.' : 'Nenhuma saída ainda. Inicie o jogo ou a compilação de shaders para acompanhar os logs ao vivo aqui.'}</div>`
        }
      </div>
    </section>
  `
}

function renderDock(s: AppState): string {
  const lang = getLang(s)
  const gameRunning = Boolean(s.processStatus?.active)
  const compiling = Boolean(s.shaderProgress?.active)
  const checkingCache = s.shaderCache == null
  const needInitialShaders = s.shaderCache != null && !s.shaderCache.hasMinimumShaders && !s.allowBypassShaderGate
  const needOutdatedShaders = s.shaderCache != null && s.shaderCache.hasMinimumShaders && s.shaderCache.cacheOutdated && !s.allowBypassShaderGate
  const needShaders = needInitialShaders || needOutdatedShaders
  const coopReady = Boolean(s.mods?.curated.find((m) => m.id === '4playerscoop')?.coopLauncherReady)

  let dotCls = ''
  let statusText = t(lang, 'dock.ready')
  if (gameRunning) {
    dotCls = 'busy'
    statusText = s.processStatus?.message || t(lang, 'dock.running')
  } else if (compiling) {
    dotCls = 'busy'
    const sp = s.shaderProgress!
    const pct = sp.total > 0 ? Math.round((sp.done / sp.total) * 100) : 0
    statusText = dockText(sp, lang)
  } else if (s.processStatus?.failed) {
    dotCls = 'bad'
    statusText = s.processStatus.message
  } else if (checkingCache) {
    dotCls = 'busy'
    statusText = lang === 'en' ? 'Checking shader cache...' : 'Verificando cache de shaders...'
  } else if (needInitialShaders) {
    dotCls = 'warn'
    statusText = lang === 'en' ? 'Compile at least Ultra-Fast shaders before first launch' : 'Compile pelo menos os shaders Ultra-Rápidos antes de jogar'
  } else if (needOutdatedShaders) {
    dotCls = 'warn'
    statusText = lang === 'en' ? 'Shader update ready — 1 click to clean and recompile' : 'Atualização de shaders pronta — 1 clique para limpar e recompilar'
  } else if (s.shaderCache) {
    statusText = !s.shaderCache.statsExact
      ? t(lang, 'dock.ready')
      : isAdvanced(s)
        ? `${t(lang, 'dock.ready')} · ${fmtNum(s.shaderCache.dxilCount)} Shaders · ${fmtNum(s.shaderCache.blobCount)} PSOs`
        : `${t(lang, 'dock.ready')} · ${fmtNum(s.shaderCache.blobCount)} ${lang === 'en' ? 'GPU effects ready' : 'efeitos GPU prontos'}`
  }

  return `
    <footer class="dock">
      <div class="dock-status">
        <span class="status-dot ${dotCls}"></span>
        <span id="dock-status-text" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap" title="${esc(statusText)}">${esc(statusText)}</span>
      </div>
      <div class="dock-actions">
        ${
          coopReady && !gameRunning && !compiling && !needShaders && !checkingCache
            ? `<button type="button" class="btn neon" data-action="launch-coop">${ICONS.play} ${esc(t(lang, 'dock.playCoop'))}</button>`
            : ''
        }
        ${
          gameRunning
            ? `<button type="button" class="btn danger play-cta" data-action="stop-game">${ICONS.stop} ${esc(t(lang, 'dock.stop'))}</button>`
            : compiling
              ? `<button type="button" class="btn warn play-cta" data-action="tab" data-value="shaders">${lang === 'en' ? 'Compiling Shaders...' : 'Compilando Shaders...'}</button>`
              : needInitialShaders
                ? s.tab === 'shaders'
                  ? `<button type="button" class="btn primary play-cta" data-action="start-shaders">${
                      s.engines?.effective === 'modern'
                        ? lang === 'en' ? 'Prepare Shaders · Modern' : 'Preparar Shaders · Modern'
                        : (() => {
                            const tn =
                              s.shaderTier === 'complete'
                                ? lang === 'en' ? 'Complete' : 'Completo'
                                : s.shaderTier === 'recommended'
                                  ? lang === 'en' ? 'Recommended' : 'Recomendado'
                                  : lang === 'en' ? 'Ultra-Fast (~10k)' : 'Ultra-Rápido (~10k)'
                            return lang === 'en' ? `Compile · ${tn}` : `Compilar · ${tn}`
                          })()
                    }</button>`
                  : `<button type="button" class="btn warn play-cta" data-action="tab" data-value="shaders">${esc(t(lang, 'dock.needShaders'))}</button>`
                : needOutdatedShaders
                  ? s.tab === 'shaders'
                    ? `<button type="button" class="btn primary play-cta" data-action="start-shaders">${
                        (() => {
                          const tn =
                            s.shaderTier === 'complete'
                              ? lang === 'en' ? 'Complete' : 'Completo'
                              : s.shaderTier === 'recommended'
                                ? lang === 'en' ? 'Recommended' : 'Recomendado'
                                : lang === 'en' ? 'Ultra-Fast (~10k)' : 'Ultra-Rápido (~10k)'
                          return lang === 'en' ? `Clean & Rebuild · ${tn}` : `Atualizar e Limpar · ${tn}`
                        })()
                      }</button>`
                    : `<button type="button" class="btn warn play-cta" data-action="update-shaders-now">${
                        lang === 'en'
                          ? 'Choose Level & Update Shaders'
                          : 'Escolher Nível e Atualizar Shaders'
                      }</button>`
                  : `<button type="button" class="btn sunset play-cta" data-action="play-game" ${checkingCache ? 'disabled' : ''}>${ICONS.play} ${checkingCache ? (lang === 'en' ? 'Checking...' : 'Verificando...') : esc(t(lang, 'dock.play'))}</button>`
        }
      </div>
    </footer>
  `
}

function renderModals(s: AppState): string {
  const lang = getLang(s)

  if (s.showSpotlight && s.config) {
    return `
      <div class="spotlight-backdrop" data-action="close-modals">
        <div class="spotlight-palette" data-action="modal-surface">
          <div class="spotlight-input-row">
            ${ICONS.search}
            <input
              type="text"
              id="spotlight-search-input"
              class="spotlight-input"
              value="${esc(s.spotlightQuery)}"
              placeholder="${
                lang === 'en'
                  ? 'Search any setting, tab, mod, or action (e.g. ReBAR, Reflex, 100%, Kerosene, Factory Reset)...'
                  : 'Pesquisar qualquer opção, aba, mod ou ação (ex: ReBAR, Reflex, 100%, Kerosene, Padrão de Fábrica)...'
              }"
              autocomplete="off"
              spellcheck="false"
            >
            <button type="button" class="btn sm" data-action="close-modals" title="Esc">${ICONS.close}</button>
          </div>
          <div class="spotlight-list" id="spotlight-results">
            ${renderSpotlightListHtml(s)}
          </div>
          <div class="spotlight-footer">
            <span>${lang === 'en' ? '↑↓ Navigate · Enter Open · Esc Close' : '↑↓ Navegar · Enter Abrir · Esc Fechar'}</span>
            <span>Ctrl+F / Ctrl+K</span>
          </div>
        </div>
      </div>
    `
  }

  if (s.showPresetPreviewModal && s.config) {
    const hw = s.hardware
    const plan = computeRecommendedPresetPlan(hw, lang, s.presetPreviewFg, resolveActiveEngineForAuto(s))
    const vramGbNum = hw?.vramBytes ? hw.vramBytes / 1073741824 : 12
    const tightVramForFg = vramGbNum < 9.5
    const previewSettings: Values = { ...s.settings }
    for (const [k, v] of Object.entries(plan.settings)) {
      if (v === 'default') delete previewSettings[k]
      else previewSettings[k] = v
    }
    const previewState: AppState = {
      ...s,
      config: {
        ...s.config,
        launch: {
          ...s.config.launch,
          ...plan.launch,
        },
      },
      settings: previewSettings,
    }
    const vramEst = estimateVramUsage(previewState)
    const gpuLine = hw?.gpu ?? (lang === 'en' ? 'Detected GPU' : 'GPU detectada')
    const vramStr = hw?.vramBytes ? `${(hw.vramBytes / 1073741824).toFixed(1)} GB VRAM` : ''
    const ramStr = hw?.totalRamBytes ? `${Math.round(hw.totalRamBytes / 1073741824)} GB RAM` : ''
    const monStr = hw?.desktopWidth && hw?.desktopHeight ? `${hw.desktopWidth}×${hw.desktopHeight}` : ''
    return `
      <div class="modal-backdrop" data-action="close-modals">
        <div class="modal wide" data-action="modal-surface">
          <div class="modal-head">
            <div class="modal-head-text">
              <h2 class="modal-title">${lang === 'en' ? 'Recommended Settings for Your PC' : 'Configuração Recomendada para o seu PC'}</h2>
              <p class="modal-sub-tight">${esc(plan.tierLabel)}</p>
            </div>
            <button type="button" class="btn sm" data-action="close-modals" title="${lang === 'en' ? 'Close' : 'Fechar'}">${ICONS.close}</button>
          </div>

          <div class="modal-body">
            <div class="preset-hw-summary">
              <span class="pill info">${esc(gpuLine)}${vramStr ? ` · ${esc(vramStr)}` : ''}</span>
              ${hw ? `<span class="pill">${hw.logicalCores} threads</span>` : ''}
              ${ramStr ? `<span class="pill">${esc(ramStr)}</span>` : ''}
              ${monStr ? `<span class="pill">${esc(monStr)}</span>` : ''}
              <span class="pill ${vramEst.status === 'ok' ? 'ok' : vramEst.status === 'warn' ? 'warn' : 'bad'}">${
                lang === 'en' ? 'Est. VRAM' : 'VRAM Est.'
              }: ${vramEst.totalGb.toFixed(1)} GB${vramEst.usableBudgetGb ? ` / ~${vramEst.usableBudgetGb.toFixed(1)} GB DXGI` : ''}</span>
            </div>

            <div class="preset-preview-table">
              ${plan.rows
                .map(
                  (r) => `
                <div class="preset-preview-row">
                  <span class="preset-preview-k">${esc(r.label)}</span>
                  <span class="preset-preview-v">${esc(r.value)}${r.note ? ` <em class="preset-preview-note">(${esc(r.note)})</em>` : ''}</span>
                </div>
              `,
                )
                .join('')}
            </div>

            <div class="banner ${s.presetPreviewFg && tightVramForFg ? 'warn' : 'info'} modal-card-flush" style="margin-bottom:10px">
              <div>
                <h3>${lang === 'en' ? 'Frame Generation (Optional)' : 'Frame Generation (Opcional)'}</h3>
                <p>${
                  vramGbNum < 5.5
                    ? lang === 'en'
                      ? 'We recommend testing <strong>Native (FG Off)</strong> first on 4 GB GPUs. If you enable <strong>FG 2×</strong> here, reMono automatically turns on <strong>Low-VRAM FG Mode</strong> (<code>LARP_LOW_VRAM_FG=1</code>) to reserve VRAM headroom and downsample 4K UI overlays.'
                      : 'Recomendamos testar em <strong>Nativo (FG Desligado)</strong> primeiro em GPUs de 4 GB. Se você ligar <strong>FG 2×</strong> aqui, o reMono ativa automaticamente o <strong>Modo Low-VRAM FG</strong> (<code>LARP_LOW_VRAM_FG=1</code>) para reservar folga de VRAM e reduzir overlays 4K.'
                    : tightVramForFg
                      ? lang === 'en'
                        ? 'We recommend testing <strong>Native (FG Off)</strong> first on <= 8 GB GPUs — Frame Generation uses ~400–600 MB extra VRAM and can hurt 1% Low if VRAM is near the limit.'
                        : 'Recomendamos testar em <strong>Nativo (FG Desligado)</strong> primeiro em GPUs de <= 8 GB — o Frame Generation usa ~400–600 MB extras de VRAM e pode piorar o 1% Low se a VRAM estiver no limite.'
                      : lang === 'en'
                        ? 'Test <strong>Native (FG Off)</strong> first for cleanest baseline pacing, or enable 2× Frame Generation right away.'
                        : 'Teste em <strong>Nativo (FG Desligado)</strong> primeiro para validar o desempenho base, ou já ative o Frame Generation 2× agora.'
                }</p>
              </div>
              <button type="button" class="btn sm ${s.presetPreviewFg ? 'primary' : ''}" data-action="toggle-preset-preview-fg">${
                s.presetPreviewFg
                  ? lang === 'en'
                    ? 'FG 2× Enabled'
                    : 'FG 2× Ligado'
                  : lang === 'en'
                    ? 'Native First (FG Off)'
                    : 'Nativo Primeiro (FG Off)'
              }</button>
            </div>

            <div class="banner ok modal-card-flush">
              <div>
                <h3>${lang === 'en' ? 'Automatic Safety Snapshot' : 'Backup Automático de Segurança'}</h3>
                <p>${esc(plan.tierNote)} ${
                  lang === 'en'
                    ? 'Your current settings will be saved automatically before applying — you can undo anytime via <strong>Restore Saved Config</strong>.'
                    : 'Suas configurações atuais serão salvas automaticamente antes de aplicar — você pode desfazer em 1 clique em <strong>Restaurar Config Salva</strong>.'
                }</p>
              </div>
            </div>
          </div>

          <div class="modal-footer-split">
            <span class="modal-check-desc">${
              lang === 'en'
                ? 'Nothing is changed until you confirm.'
                : 'Nada é alterado até você confirmar.'
            }</span>
            <div class="modal-actions-row">
              <button type="button" class="btn" data-action="close-modals">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>
              <button type="button" class="btn primary play-cta" data-action="confirm-apply-recommended">${
                lang === 'en' ? 'Apply Recommended Settings' : 'Aplicar Configurações'
              }</button>
            </div>
          </div>
        </div>
      </div>
    `
  }

  if (s.showFactoryResetModal && s.config) {
    return `
      <div class="modal-backdrop" data-action="close-modals">
        <div class="modal factory-modal" data-action="modal-surface">
          <div class="modal-head">
            <div class="modal-head-text">
              <h2 class="modal-title">${lang === 'en' ? 'Reset to Factory Defaults?' : 'Redefinir para Padrão de Fábrica?'}</h2>
              <p class="modal-sub-tight">${
                lang === 'en'
                  ? 'Restores clean default launcher configuration matched to your PC hardware.'
                  : 'Restaura as configurações limpas de fábrica do launcher ajustadas ao seu hardware.'
              }</p>
            </div>
            <button type="button" class="btn sm" data-action="close-modals" title="${lang === 'en' ? 'Close' : 'Fechar'}">${ICONS.close}</button>
          </div>

          <div class="modal-body">
            <div class="banner ok">
              <div>
                <h3>${lang === 'en' ? 'Safe Reset · Automatic Backup & Data Preserved' : 'Reset Seguro · Backup Automático e Arquivos Preservados'}</h3>
                <p>${
                  lang === 'en'
                    ? 'A safety backup of your current config is saved automatically before resetting (click <strong>Restore Saved Config</strong> anytime to undo). Your <strong>game folders, saves, installed mods, keybindings, and compiled shader cache</strong> are never touched.'
                    : 'Um backup de segurança da sua config atual é salvo automaticamente antes de redefinir (clique em <strong>Restaurar Config Salva</strong> quando quiser desfazer). Suas <strong>pastas do jogo, saves, mods instalados, controles e cache de shaders</strong> não são alterados.'
                }</p>
              </div>
            </div>

            <label class="save-config-check ${s.factoryResetIncludeGame ? 'selected' : ''}" data-action="toggle-factory-reset-game">
              <input type="checkbox" ${s.factoryResetIncludeGame ? 'checked' : ''} tabindex="-1" class="modal-check-hidden">
              <div>
                <div class="modal-check-title">${
                  lang === 'en'
                    ? 'Also reset in-game graphics settings (settings.ini) to 1:1 console defaults'
                    : 'Também redefinir ajustes gráficos do jogo (settings.ini) para padrão 1:1 de console'
                }</div>
                <div class="modal-check-desc">${
                  lang === 'en'
                    ? 'Clears all [picture] and [untested] overrides (texture detail, BVH, RT shadows, upscaler, etc.) so the game starts clean.'
                    : 'Limpa todos os overrides de [picture] e [untested] (detalhe de texturas, BVH, sombras RT, upscaler, etc.) para começar limpo.'
                }</div>
              </div>
            </label>
          </div>

          <div class="modal-footer-split">
            <span class="modal-check-desc">${lang === 'en' ? 'Undo anytime via Restore Saved Config' : 'Desfaça quando quiser em Restaurar Config Salva'}</span>
            <div class="modal-actions-row">
              <button type="button" class="btn" data-action="close-modals">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>
              <button type="button" class="btn warn" data-action="confirm-factory-reset">${lang === 'en' ? 'Backup & Reset to Defaults' : 'Fazer Backup e Redefinir'}</button>
            </div>
          </div>
        </div>
      </div>
    `
  }

  if (s.showUpdateModal && s.updateInfo) {
    const u = s.updateInfo
    const up = s.updateProgress
    const appVer = s.boot?.appVersion ?? u.currentVersion
    const installing = Boolean(up && up.stage !== 'error' && up.stage !== 'done')
    const pct = up?.total && up.total > 0 ? Math.min(100, Math.round((up.bytes / up.total) * 100)) : null
    const pkgLabel = u.assetName
      ? `${u.assetKind === 'update' ? (lang === 'en' ? 'Update Package' : 'Pacote Update') : lang === 'en' ? 'Full Package' : 'Pacote Full'}${u.assetSize ? ` · ${fmtBytes(u.assetSize)}` : ''}`
      : ''
    return `
      <div class="modal-backdrop" ${installing ? '' : 'data-action="close-modals"'}>
        <div class="modal update-modal" data-action="modal-surface">
          <div class="modal-head">
            <div class="modal-head-text">
              <h2 class="modal-title">${lang === 'en' ? 'reMono Update Available' : 'Atualização do reMono Disponível'}</h2>
              <p class="modal-sub-tight">${esc(u.releaseName || `v${u.latestVersion}`)}</p>
            </div>
            ${installing ? '' : `<button type="button" class="btn sm" data-action="close-modals" title="${lang === 'en' ? 'Close' : 'Fechar'}">${ICONS.close}</button>`}
          </div>

          <div class="modal-body">
            <div class="update-version-row">
              ${(() => {
                const pendingComps = (u.componentUpdates ?? []).filter((c) => c.updateAvailable && c.id !== 'launcher')
                if (appVer === u.latestVersion && pendingComps.length > 0) {
                  return pendingComps
                    .map(
                      (c) =>
                        `<span class="pill">${esc(c.id === 'modern' ? 'Modern' : 'Legacy')} v${esc(c.installedVersion ?? '?')}</span><span class="update-version-arrow">&#8594;</span><span class="pill ok">v${esc(c.latestVersion)}</span>`,
                    )
                    .join(' ')
                }
                return `<span class="pill">v${esc(appVer)}</span><span class="update-version-arrow">&#8594;</span><span class="pill ok">v${esc(u.latestVersion)}${u.isPrerelease ? ' · Pre-release' : ''}</span>`
              })()}
              <span class="pill info">SHA-256 ${lang === 'en' ? 'Verified' : 'Verificado'}</span>
              ${pkgLabel ? `<span class="pill">${esc(pkgLabel)}</span>` : ''}
            </div>

            <div class="update-preserve-note">
              <span>&#10003;</span>
              <span>${
                lang === 'en'
                  ? 'Updates in place: your saves, settings, mods, and warm GPU shader cache are preserved automatically.'
                  : 'Atualização direta no mesmo local: seus saves, configurações, mods e cache quente de shaders são preservados automaticamente.'
              }</span>
            </div>

            ${
              u.notes
                ? `<div class="release-notes-md modal-notes-scroll">${renderReleaseNotesHtml(u.notes)}</div>`
                : `<div class="mod-guide">${
                    lang === 'en'
                      ? 'Ready to download and verify the latest release directly from GitHub.'
                      : 'Pronto para baixar e verificar a última release diretamente do GitHub.'
                  }</div>`
            }

            ${
              up
                ? `
              <div class="update-prog-box" data-update-prog-box>
                <div class="update-prog-head">
                  <span data-update-prog-msg>${esc(translateUpdateMessage(up.message, lang))}</span>
                  <span class="rt-dl-pct" data-update-prog-pct>${pct != null ? `${pct}%` : '...'}</span>
                </div>
                <div class="progress-track modal-progress-track"><div class="progress-fill ${pct == null ? 'indeterminate' : ''}" data-update-prog-fill></div></div>
                <div class="update-prog-meta" data-update-prog-meta>${up.total ? `${fmtBytes(up.bytes)} / ${fmtBytes(up.total)}` : up.bytes ? fmtBytes(up.bytes) : ''}</div>
              </div>
            `
                : ''
            }
          </div>

          <div class="modal-footer-split">
            <button type="button" class="btn sm" data-action="tab-shaders-from-update" ${installing ? 'disabled' : ''}>${lang === 'en' ? 'Open Shaders & Updates' : 'Abrir Shaders & Updates'}</button>
            <div class="modal-actions-row">
              <button type="button" class="btn" data-action="close-modals" ${installing ? 'disabled' : ''}>${lang === 'en' ? 'Later' : 'Depois'}</button>
              <button type="button" class="btn primary play-cta" data-action="install-update" ${installing ? 'disabled' : ''}>${
                installing
                  ? lang === 'en'
                    ? 'Updating...'
                    : 'Atualizando...'
                  : lang === 'en'
                    ? 'Download & Update Now'
                    : 'Baixar e Atualizar Agora'
              }</button>
            </div>
          </div>
        </div>
      </div>
    `
  }

  if (s.pendingSaveAction) {
    const act = s.pendingSaveAction
    const isImport = act.kind === 'import-zip'
    const cfgList = act.configFiles.length > 0 ? act.configFiles.join(', ') : 'settings.ini, bindings.ini, launcher-config.json'
    return `
      <div class="modal-backdrop">
        <div class="modal">
          <h2 class="modal-title">${esc(act.title)}</h2>
          <p class="modal-sub">
            ${
              lang === 'en'
                ? 'This backup also contains saved graphics/launcher settings. Choose what you would like to restore (an automatic safety backup of your current save is always created first).'
                : 'Este backup também contém configurações salvas junto com o progresso. Escolha o que deseja restaurar (um backup automático de segurança do seu save atual é sempre criado antes).'
            }
          </p>

          <label class="save-config-check locked">
            <input type="checkbox" checked disabled>
            <div>
              <div class="modal-check-title">${
                isImport
                  ? lang === 'en'
                    ? `Restore Save Files (${act.saveFiles ?? 1} file(s))`
                    : `Restaurar Arquivos do Save (${act.saveFiles ?? 1} arquivo(s))`
                  : lang === 'en'
                    ? `Restore Save Slot "${esc(act.slotName ?? '')}"`
                    : `Restaurar Slot de Save "${esc(act.slotName ?? '')}"`
              }</div>
              <div class="modal-check-desc">${
                lang === 'en'
                  ? 'Replaces active in-game saves safely after backing up your current progress.'
                  : 'Substitui os saves ativos do jogo com segurança após fazer backup do progresso atual.'
              }</div>
            </div>
          </label>

          <label class="save-config-check ${act.includeConfig ? 'selected' : ''}" data-action="toggle-pending-save-config">
            <input type="checkbox" ${act.includeConfig ? 'checked' : ''} tabindex="-1" class="modal-check-hidden">
            <div>
              <div class="modal-check-title">${
                lang === 'en'
                  ? 'Also restore bundled settings & controls'
                  : 'Também restaurar configurações e controles salvos junto'
              }</div>
              <div class="modal-check-desc">
                ${lang === 'en' ? 'Includes:' : 'Inclui:'} <code>${esc(cfgList)}</code>
                ${lang === 'en' ? '(local PC folder paths are preserved automatically).' : '(os caminhos locais do seu PC são preservados automaticamente).'}
              </div>
            </div>
          </label>

          <div class="modal-footer">
            <button type="button" class="btn" data-action="cancel-pending-save">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>
            <button type="button" class="btn primary" data-action="confirm-pending-save">
              ${isImport ? (lang === 'en' ? 'Confirm Import' : 'Confirmar Importação') : lang === 'en' ? 'Confirm Restore' : 'Confirmar Restauração'}
            </button>
          </div>
        </div>
      </div>
    `
  }

  if (s.pendingUac) {
    const u = s.pendingUac
    return `
      <div class="modal-backdrop">
        <div class="modal">
          <div class="modal-uac-head">
            <span class="modal-uac-icon">${ICONS.shield}</span>
            <h2 class="modal-title">${esc(t(lang, 'uac.title'))}</h2>
          </div>
          <p class="modal-sub">${lang === 'en' ? 'This PC Setup action will open a Windows User Account Control (UAC) prompt to apply a system setting.' : 'Esta ação do PC Setup abrirá o prompt do Controle de Conta de Usuário (UAC) do Windows para aplicar uma configuração do sistema.'}</p>
          <div class="card modal-card-flush">
            <div class="modal-check-title">${esc(u.title)}</div>
            <div class="modal-check-desc">${esc(u.detail)}</div>
            ${u.reboot ? `<div class="bench-running-hint">${lang === 'en' ? 'Note: This change requires restarting Windows to take effect.' : 'Aviso: Esta alteração exige reiniciar o Windows para entrar em vigor.'}</div>` : ''}
          </div>
          <div class="modal-footer">
            <button type="button" class="btn" data-action="uac-cancel">${esc(t(lang, 'uac.cancel'))}</button>
            <button type="button" class="btn warn" data-action="uac-confirm">${esc(t(lang, 'uac.confirm'))}</button>
          </div>
        </div>
      </div>
    `
  }

  if (s.showResetSaveModal) {
    return `
      <div class="modal-backdrop" data-action="close-modals">
        <div class="modal" data-action="modal-surface">
          <div class="modal-head">
            <div class="modal-head-text">
              <h2 class="modal-title">${lang === 'en' ? 'Start a New Save from Scratch?' : 'Começar um Novo Save do Zero?'}</h2>
              <p class="modal-sub-tight">${
                lang === 'en'
                  ? 'This will clear the active save folder so the game begins a brand-new playthrough.'
                  : 'Isso limpará a pasta de save ativo para que o jogo comece uma nova campanha do zero.'
              }</p>
            </div>
            <button type="button" class="btn sm" data-action="close-modals" title="${lang === 'en' ? 'Close' : 'Fechar'}">${ICONS.close}</button>
          </div>
          <div class="banner ok modal-card-flush">
            <div>
              <h3>${lang === 'en' ? 'Automatic Safety Backup Guaranteed' : 'Backup Automático de Segurança Garantido'}</h3>
              <p>${
                lang === 'en'
                  ? 'Before clearing anything, reMono will automatically save your current progress as a checkpoint (<code>before-reset-...</code>). You can restore your old save anytime in 1 click.'
                  : 'Antes de limpar qualquer arquivo, o reMono criará automaticamente um checkpoint de segurança (<code>before-reset-...</code>) com seu progresso atual. Você poderá restaurar seu save antigo em 1 clique quando quiser.'
              }</p>
            </div>
          </div>
          <div class="modal-footer">
            <button type="button" class="btn" data-action="close-modals">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>
            <button type="button" class="btn warn" data-action="confirm-reset-active-save">${lang === 'en' ? 'Backup & Start New Save' : 'Fazer Backup e Zerar Save'}</button>
          </div>
        </div>
      </div>
    `
  }

  if (s.showPhasesModal) {
    const enPhases: Record<number, { tier: string; title: string; desc: string }> = {
      0: { tier: 'Quick', title: 'Observed Gameplay Base', desc: 'Real pipelines captured during gameplay (city, streets, interiors, lighting).' },
      1: { tier: 'Quick', title: 'Quad-Mask Variants', desc: 'Quad-mask variations across the 25 observed render passes.' },
      2: { tier: 'Recommended', title: 'Mesh-Only (Geometry / Shadows)', desc: 'All predicted Mesh-only pairs derived from game shaders.' },
      3: { tier: 'Recommended', title: 'Mesh + Pixel (Primary)', desc: 'Primary canonical Mesh + Pixel shader combinations.' },
      4: { tier: 'Recommended', title: 'Vertex + Pixel (Primary)', desc: 'Classic Vertex + Pixel passes for UI, vehicles, and world effects.' },
      5: { tier: 'Recommended', title: 'Extra SGD5 & Materials', desc: 'Additional shaders discovered inside SGD5 containers.' },
      6: { tier: 'Complete', title: 'Expanded Mesh + Pixel', desc: 'Secondary blend/depth variations for new map areas.' },
      7: { tier: 'Complete', title: 'Expanded Vertex + Pixel', desc: 'Rare weather, water, and post-processing effect variants.' },
      8: { tier: 'Complete', title: 'Extra Compute & Ray Tracing', desc: 'Global illumination, RT shadows, and compute dispatches.' },
      9: { tier: 'Complete', title: 'Full Map Coverage', desc: 'Residual patterns for maximum map coverage with minimal live compiles.' },
    }
    return `
      <div class="modal-backdrop" data-action="close-modals">
        <div class="modal wide" data-action="modal-surface">
          <div class="modal-head">
            <div class="modal-head-text">
              <h2 class="modal-title">${lang === 'en' ? 'The 10 Compilation Phases' : 'Mapa das 10 Fases de Compilação'}</h2>
              <p class="modal-sub-tight">${lang === 'en' ? 'Each tier in Shaders &amp; Updates covers a cumulative set of catalog phases.' : 'Cada nível na aba Shaders &amp; Updates cobre um conjunto cumulativo de fases do catálogo.'}</p>
            </div>
            <button type="button" class="btn sm" data-action="close-modals" title="${lang === 'en' ? 'Close' : 'Fechar'}">${ICONS.close}</button>
          </div>
          <div class="modal-body">
            <div class="card modal-card-flush">
              ${s.phasesInfo
                .map((p) => {
                  const ep = lang === 'en' ? enPhases[p.phase] : undefined
                  const tierTxt = ep ? ep.tier : p.tier
                  const titleTxt = ep ? ep.title : p.title
                  const descTxt = ep ? ep.desc : p.description
                  return `
                <div class="setting-row">
                  <div class="setting-info">
                    <div class="setting-label">
                      ${lang === 'en' ? 'Phase' : 'Fase'} ${p.phase} — ${esc(titleTxt)}
                      <span class="pill ${p.tier === 'Básico' ? 'ok' : p.tier === 'Recomendado' ? 'info' : 'warn'}">${esc(tierTxt)}</span>
                      <span class="pill mono">${esc(p.approxCount)}</span>
                    </div>
                    <div class="setting-desc">${esc(descTxt)}</div>
                  </div>
                </div>
              `
                })
                .join('')}
            </div>
          </div>
          <div class="modal-footer">
            <button type="button" class="btn primary" data-action="close-modals">${lang === 'en' ? 'Close' : 'Fechar'}</button>
          </div>
        </div>
      </div>
    `
  }

  if (s.showFaqModal) {
    const en = lang === 'en'
    return `
      <div class="modal-backdrop" data-action="close-modals">
        <div class="modal wide" data-action="modal-surface">
          <div class="modal-head">
            <div class="modal-head-text">
              <h2 class="modal-title">${en ? 'Frequently Asked Questions — Shaders &amp; Updates' : 'Dúvidas Frequentes — Shaders &amp; Atualizações'}</h2>
              <p class="modal-sub-tight">${en ? 'Everything you need to know about graphics preparation and reMono updates.' : 'Tudo o que você precisa saber sobre a preparação gráfica e atualizações do reMono.'}</p>
            </div>
            <button type="button" class="btn sm" data-action="close-modals" title="${en ? 'Close' : 'Fechar'}">${ICONS.close}</button>
          </div>
          <div class="modal-body">
            <div class="card modal-card-flush">
              <div class="setting-row"><div class="setting-info"><div class="setting-label">${en ? 'When do I need to prepare shaders again?' : 'Quando é preciso preparar os shaders novamente?'}</div><div class="setting-desc">${en ? 'Only when you update your GPU driver, swap GPUs, or when a new reMono release improves graphics pipelines. Whenever that happens, the launcher detects it automatically and shows a 1-click update prompt (compatible files are reused).' : 'Apenas quando você atualiza o driver da placa de vídeo, troca de GPU ou quando uma nova versão do reMono traz melhorias nos gráficos. Sempre que isso acontecer, o launcher detecta automaticamente e exibe um aviso aqui para você atualizar em 1 clique (arquivos compatíveis são reaproveitados).'}</div></div></div>
              <div class="setting-row"><div class="setting-info"><div class="setting-label">${en ? 'Which tier should I pick: Ultra-Fast, Recommended, or Complete?' : 'Qual nível devo escolher: Ultra-Rápido, Recomendado ou Completo?'}</div><div class="setting-desc">${en ? '<strong>Ultra-Fast (~6k)</strong> prepares the essential opening &amp; city pipelines so you can play right away; <strong>Recommended</strong> covers most of the city, vehicles, and lighting with the best time/smoothness balance; <strong>Complete</strong> pre-compiles the entire catalog once for maximum stability.' : '<strong>Ultra-Rápido (~6k)</strong> prepara os pipelines essenciais de abertura e cidade para jogar logo; <strong>Recomendado</strong> cobre a maior parte da cidade, carros e luzes com ótimo equilíbrio entre tempo e fluidez; <strong>Completo</strong> prepara o mapa inteiro uma única vez para máxima estabilidade.'}</div></div></div>
              <div class="setting-row"><div class="setting-info"><div class="setting-label">${en ? 'Can I pause compilation and resume another day?' : 'Posso pausar a compilação e continuar outro dia?'}</div><div class="setting-desc">${en ? 'Yes! Everything already compiled is saved to disk. Next time you click Compile, the launcher automatically skips finished pipelines and resumes right where it left off.' : 'Sim! Tudo o que já foi preparado fica salvo em disco. Na próxima vez que clicar em Iniciar Compilação, o launcher pula automaticamente o que já está pronto e continua de onde parou.'}</div></div></div>
              <div class="setting-row"><div class="setting-info"><div class="setting-label">${en ? 'What if I delete the cache folder or change repositories?' : 'E se eu apagar a pasta de cache ou mudar de repositório?'}</div><div class="setting-desc">${en ? 'If the cache folder is deleted, the launcher detects it automatically and prompts for initial preparation before launching. In the Updates card you can also point reMono to any official or custom Git fork.' : 'Se a pasta de cache for apagada, o launcher detecta automaticamente e pede o preparo inicial antes de abrir o jogo. No card de Atualizações você também pode apontar o reMono para qualquer fork Git oficial ou personalizado.'}</div></div></div>
            </div>
          </div>
          <div class="modal-footer">
            <button type="button" class="btn primary" data-action="close-modals">${en ? 'Close' : 'Fechar'}</button>
          </div>
        </div>
      </div>
    `
  }

  if (s.config && !s.config.launch.firstBootDone) {
    const cfg = s.config
    const gpuName = s.hardware?.gpu ?? ''
    const essentialIds = essentialRuntimeIdsForGpu(gpuName)
    const missingEss = s.runtimes.filter((r) => essentialIds.includes(r.id) && r.status !== 'Verified')
    const activeProg = s.downloadingRuntime ? s.runtimeProgress[s.downloadingRuntime] : undefined
    const activePct = activeProg && activeProg.total && activeProg.total > 0 ? Math.min(100, Math.round((activeProg.bytes / activeProg.total) * 100)) : null
    const hasGameDir = Boolean(cfg.paths.gameDir)
    return `
      <div class="modal-backdrop">
        <div class="modal" style="max-width:600px">
          <div style="display:flex;align-items:center;gap:12px;margin-bottom:8px">
            <img class="welcome-icon-img" src="${remonoIconUrl}" alt="reMono">
            <div>
              <h2 style="margin:0">${esc(t(lang, 'welcome.title'))} <span style="color:var(--accent)">v${esc(s.boot?.appVersion ?? '1.2.1')}</span></h2>
              <p class="modal-sub" style="margin:2px 0 0">${
                lang === 'en'
                  ? 'Quick automatic setup so everything is ready before you play.'
                  : 'Configuração rápida e automática para deixar tudo pronto antes de jogar.'
              }</p>
            </div>
          </div>

          <div class="setting-row">
            <div class="setting-info"><div class="setting-label">Idioma / Language</div></div>
            <div class="setting-ctrl">
              ${segButtons('launch-lang', cfg.launch.language, [
                { value: 'pt-BR', label: 'Português (BR)' },
                { value: 'en', label: 'English' },
              ])}
            </div>
          </div>

          <div class="setting-row" style="${!hasGameDir && !s.detectingGameDir ? 'border:1px solid rgba(251,191,36,0.45);border-radius:10px;padding:10px 12px;margin:4px 0;background:rgba(251,191,36,0.06)' : ''}">
            <div class="setting-info">
              <div class="setting-label">
                ${lang === 'en' ? '1. Game Folder (MicrosoftGame.config)' : '1. Pasta do Jogo (MicrosoftGame.config)'}
                ${
                  s.detectingGameDir
                    ? `<span class="pill info">${lang === 'en' ? 'Auto-detecting...' : 'Procurando...'}</span>`
                    : hasGameDir
                      ? `<span class="pill ok">${s.detectedGameDir === cfg.paths.gameDir ? (lang === 'en' ? 'Auto-detected ✓' : 'Detectada ✓') : 'OK ✓'}</span>`
                      : `<span class="pill warn">${lang === 'en' ? 'Required' : 'Obrigatório'}</span>`
                }
              </div>
              <div class="setting-desc" style="font-family:var(--font-mono);word-break:break-all">${
                s.detectingGameDir
                  ? (lang === 'en' ? 'Quick scan across local drives (up to 3s)...' : 'Varredura rápida nos discos locais (até 3s)...')
                  : hasGameDir
                    ? esc(cfg.paths.gameDir)
                    : (lang === 'en' ? 'Not found automatically — click Select Folder to point to your game folder.' : 'Não encontrada automaticamente — clique em Selecionar Pasta para apontar a pasta do jogo.')
              }</div>
            </div>
            <div class="setting-ctrl">
              <button type="button" class="btn ${hasGameDir ? 'sm' : 'primary sm'}" data-action="browse-path" data-key="gameDir" data-dir="1" ${s.welcomeInstalling ? 'disabled' : ''}>${
                hasGameDir ? (lang === 'en' ? 'Change' : 'Trocar') : (lang === 'en' ? 'Select Folder' : 'Selecionar Pasta')
              }</button>
            </div>
          </div>

          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label">
                ${lang === 'en' ? '2. Essential Dependencies (GPU + DLSS/FG)' : '2. Dependências Essenciais (GPU + DLSS/FG)'}
                ${
                  missingEss.length === 0 && s.runtimes.length > 0
                    ? `<span class="pill ok">${lang === 'en' ? 'All Ready ✓' : 'Tudo Pronto ✓'}</span>`
                    : `<span class="pill info">${missingEss.length || essentialIds.length} ${lang === 'en' ? 'packages' : 'pacotes'}</span>`
                }
              </div>
              <div class="setting-desc">${
                missingEss.length === 0 && s.runtimes.length > 0
                  ? (lang === 'en' ? 'All essential runtimes for your GPU are already installed and verified (SHA-256).' : 'Todas as dependências essenciais para sua GPU já estão instaladas e verificadas (SHA-256).')
                  : (lang === 'en'
                      ? `Download & verify automatically: <strong>${esc(missingEss.length > 0 ? missingEss.map((r) => r.title).join(', ') : essentialIds.join(', '))}</strong>.`
                      : `Baixar e verificar automaticamente: <strong>${esc(missingEss.length > 0 ? missingEss.map((r) => r.title).join(', ') : essentialIds.join(', '))}</strong>.`)
              }</div>
            </div>
            <div class="setting-ctrl">
              ${
                missingEss.length > 0 || s.runtimes.length === 0
                  ? toggleBtn('toggle-welcome-deps', s.welcomeAutoInstallDeps, 'welcomeAutoInstallDeps')
                  : ''
              }
            </div>
          </div>

          ${
            s.welcomeInstalling
              ? `
            <div class="rt-dl-box" style="margin:8px 0">
              <div class="rt-dl-head">
                <span data-welcome-prog-msg>${esc(runtimeMessage(activeProg?.message ?? `Connecting: ${missingEss[0]?.title ?? s.downloadingRuntime ?? ''}`, lang === 'en'))}</span>
                <span class="rt-dl-pct" data-welcome-prog-pct>${activePct != null ? `${activePct}%` : '...'}</span>
              </div>
              <div class="progress-track" style="margin-top:6px"><div class="progress-fill ${activePct == null ? 'indeterminate' : ''}" data-welcome-prog-fill style="width:${activePct ?? 100}%"></div></div>
              <div class="rt-dl-meta" data-welcome-prog-meta>${activeProg?.total ? `${fmtBytes(activeProg.bytes)} / ${fmtBytes(activeProg.total)}` : activeProg?.bytes ? fmtBytes(activeProg.bytes) : ''}</div>
            </div>
          `
              : ''
          }

          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label">${lang === 'en' ? '3. Keep gameplay .log files?' : '3. Manter arquivos .log das gameplays?'} <span class="pill ok">~0% impacto</span></div>
              <div class="setting-desc">${lang === 'en' ? 'Saves FPS summary and errors in logs/sessions/.' : 'Salva resumo de FPS e erros em logs/sessions/.'}</div>
            </div>
            <div class="setting-ctrl">${toggleBtn('launch-toggle', cfg.launch.keepGameplayLogs, 'keepGameplayLogs')}</div>
          </div>

          <div class="modal-footer" style="justify-content:space-between;align-items:center">
            <span style="font-size:12px;color:var(--fg-muted)">${
              !hasGameDir && !s.detectingGameDir
                ? (lang === 'en' ? 'Tip: select your game folder above before continuing.' : 'Dica: selecione a pasta do jogo acima antes de continuar.')
                : (lang === 'en' ? 'After setup, you can customize any option anytime.' : 'Depois daqui você só mexe em configurações se quiser.')
            }</span>
            <div style="display:flex;gap:8px">
              ${
                s.welcomeInstalling
                  ? `<button type="button" class="btn danger" data-action="cancel-runtime-download" ${s.cancellingRuntime ? 'disabled' : ''}>${s.cancellingRuntime ? (lang === 'en' ? 'Cancelling...' : 'Cancelando...') : (lang === 'en' ? 'Cancel' : 'Cancelar')}</button>`
                  : `<button type="button" class="btn primary" data-action="finish-welcome" ${s.detectingGameDir ? 'disabled' : ''}>${
                      s.welcomeAutoInstallDeps && missingEss.length > 0
                        ? (lang === 'en' ? 'Install Essentials & Continue' : 'Instalar Essenciais e Continuar')
                        : esc(t(lang, 'welcome.save'))
                    }</button>`
              }
            </div>
          </div>
        </div>
      </div>
    `
  }

  if (s.pendingProfileImport) {
    const imp = s.pendingProfileImport
    const { preview } = imp
    const en = lang === 'en'
    const isStep2 = imp.step === 2
    const cleanName = (imp.nameDraft.trim() || preview.profileName || (en ? 'Imported Profile' : 'Perfil Importado')).slice(0, 32)
    const targetInfo =
      imp.mode === 'slot' && imp.targetSlot != null
        ? s.customProfiles[imp.targetSlot - 1] ?? null
        : null
    const willOverwrite = imp.mode === 'slot' && imp.targetSlot != null && targetInfo != null
    const willApply = imp.mode === 'apply-only' || imp.applyNow

    // Estimate VRAM using the exact unified Auto-Hardware estimator on the imported config
    const virtualState: AppState = {
      ...s,
      config: s.config ? { ...s.config, launch: preview.launch } : s.config,
      settings: preview.settings,
    }
    const vramEst = s.config ? estimateVramUsage(virtualState) : null

    const getVal = (k: string): string => {
      const v = preview.settings[k]
      return v && v !== 'default' ? v : ''
    }
    const profConsole = preview.info.ps5Pro
      ? 'PS5 Pro (Series X + Ultra)'
      : preview.launch.console === 'series-s'
        ? 'Xbox Series S'
        : 'Xbox Series X'
    const resVal =
      preview.launch.resolution === 'default'
        ? en
          ? 'Auto / Monitor'
          : 'Auto / Monitor'
        : preview.launch.resolution.replace('x', '×')
    const rtVal =
      preview.launch.rt === 'off'
        ? en
          ? 'Off (Raster / Non-RT)'
          : 'Desligado (Sem RT)'
        : preview.info.rt === 'RT+RR'
          ? 'Hardware RT + Ray Reconstruction'
          : 'Hardware Ray Tracing'
    const upVal = preview.info.upscaler
    const sharp = getVal('upscaler_sharpening')
    const fgVal =
      preview.info.fg === 'FG Off'
        ? en
          ? 'Off (Native)'
          : 'Desligado (Nativo)'
        : `${preview.info.fg}${getVal('frame_generator') ? ` (${getVal('frame_generator').toUpperCase()})` : ''}`
    const reflexVal = getVal('reflex')
    const texVal = getVal('texture_detail') || (en ? 'Default (Full)' : 'Padrão (Máximo)')
    const drawVal = getVal('draw_scale') || '100%'
    const trafVal = getVal('traffic_density') || '100%'
    const crowdVal = getVal('crowd_density') || '100%'
    const giVal = getVal('global_illumination_quality')
    const reflVal = getVal('reflection_quality')
    const shadVal = getVal('shadow_quality') || getVal('directional_shadow_quality')
    const optOverrides = Object.entries(preview.launch.remonoOptOverrides ?? {})

    const rows: { label: string; value: string; note?: string }[] = [
      { label: en ? 'Console Profile' : 'Perfil de Console', value: profConsole },
      { label: en ? 'Resolution' : 'Resolução', value: resVal },
      { label: 'Ray Tracing', value: rtVal },
      {
        label: en ? 'Upscaler' : 'Upscaler',
        value: upVal,
        note: sharp ? `${en ? 'Sharp' : 'Nitidez'} ${sharp}` : undefined,
      },
      {
        label: 'Frame Generation',
        value: fgVal,
        note: reflexVal ? `Reflex: ${reflexVal.toUpperCase()}` : undefined,
      },
      { label: en ? 'FPS Limit' : 'Limite de FPS', value: preview.info.fpsCap },
      { label: en ? 'Texture Detail' : 'Texturas', value: texVal },
      {
        label: en ? 'Draw / Traffic / Crowd' : 'Distância / Tráfego / Multidão',
        value: `${drawVal} / ${trafVal} / ${crowdVal}`,
      },
    ]
    if (giVal || reflVal || shadVal) {
      rows.push({
        label: en ? 'GI / Reflections / Shadows' : 'GI / Reflexos / Sombras',
        value: `${giVal || 'default'} / ${reflVal || 'default'} / ${shadVal || 'default'}`,
      })
    }
    if (preview.launch.streamBudget != null) {
      rows.push({
        label: 'Stream Pool Budget',
        value: `${preview.launch.streamBudget} MB`,
      })
    }
    rows.push({
      label: en ? 'Shaders Preload & ReBAR' : 'Pré-carga Shaders & ReBAR',
      value: `${formatPreloadLabel(preview.launch.preloadNoDepth || 'drawn', lang)} · ReBAR ${preview.launch.rebarDirectMode.toUpperCase()}`,
    })
    if (optOverrides.length > 0) {
      const enabledCount = optOverrides.filter(([, on]) => on).length
      const disabledCount = optOverrides.length - enabledCount
      rows.push({
        label: en ? 'reMono Engine Flags' : 'Flags do Motor reMono',
        value: `${optOverrides.length} ${en ? 'custom' : 'personalizada(s)'}`,
        note: `${enabledCount} ON · ${disabledCount} OFF`,
      })
    }

    const rawEntries = Object.entries(preview.settings).sort(([a], [b]) => a.localeCompare(b))

    const badgeFor = (kind: string): [string, string] => {
      switch (kind) {
        case 'newer_version':
          return ['warn', en ? 'Newer version' : 'Versão mais nova']
        case 'unknown':
          return ['warn', en ? 'Unsupported / Ignored' : 'Não aplicada / Ignorada']
        case 'reset_default':
          return ['bad', en ? 'Reset to default' : 'Voltou p/ padrão']
        case 'hardware_adjusted':
          return ['info', en ? 'Adjusted for your PC' : 'Ajustada p/ seu PC']
        default:
          return ['info', en ? 'Adjusted' : 'Ajustada']
      }
    }

    const canProceed = imp.mode === 'apply-only' || (imp.targetSlot != null && imp.targetSlot >= 1 && imp.targetSlot <= 5)

    return `
      <div class="modal-backdrop" data-action="cancel-profile-import">
        <div class="modal wide" style="max-width:680px" onclick="event.stopPropagation()">
          <div class="modal-head">
            <div class="modal-head-text">
              <h2 class="modal-title">${
                isStep2
                  ? en
                    ? 'Final Confirmation — Import Profile'
                    : 'Confirmação Final — Importar Perfil'
                  : en
                    ? 'Import Profile Preview'
                    : 'Prévia do Perfil Importado'
              }</h2>
              <p class="modal-sub-tight">${
                isStep2
                  ? en
                    ? 'Second check: review destination and confirm below.'
                    : 'Segunda verificação: confira o destino e confirme abaixo.'
                  : en
                    ? 'Review all settings and compatibility adjustments before saving or applying.'
                    : 'Confira todas as configurações e avisos de compatibilidade antes de salvar ou aplicar.'
              }</p>
            </div>
            <button type="button" class="btn sm" data-action="cancel-profile-import" title="${en ? 'Close' : 'Fechar'}">${ICONS.close}</button>
          </div>

          <div class="modal-body" style="max-height:70vh;overflow-y:auto">
            <div class="preset-hw-summary" style="margin-bottom:10px">
              <span class="pill info">${esc(cleanName)}</span>
              ${
                preview.sourceVersion
                  ? `<span class="pill ${preview.newerVersion ? 'warn' : ''}">${en ? 'From' : 'Origem'} v${esc(preview.sourceVersion)}</span>`
                  : `<span class="pill">${en ? 'External / Older JSON' : 'JSON externo / antigo'}</span>`
              }
              <span class="pill">${rawEntries.length} ${en ? 'graphics keys' : 'chaves gráficas'}</span>
              ${
                vramEst
                  ? `<span class="pill ${vramEst.status === 'ok' ? 'ok' : vramEst.status === 'warn' ? 'warn' : 'bad'}">${
                      en ? 'Est. VRAM' : 'VRAM Est.'
                    }: ${vramEst.totalGb.toFixed(1)} GB${vramEst.usableBudgetGb ? ` / ~${vramEst.usableBudgetGb.toFixed(1)} GB DXGI` : ''}</span>`
                  : ''
              }
              ${
                preview.issues.length === 0
                  ? `<span class="pill ok">${en ? '100% compatible' : '100% compatível'}</span>`
                  : `<span class="pill warn">${preview.issues.length} ${en ? 'compat note(s)' : 'aviso(s) compat.'}</span>`
              }
            </div>

            ${
              !isStep2
                ? `
              <div class="preset-preview-table" style="margin-bottom:10px">
                ${rows
                  .map(
                    (r) => `
                  <div class="preset-preview-row">
                    <span class="preset-preview-k">${esc(r.label)}</span>
                    <span class="preset-preview-v">${esc(r.value)}${r.note ? ` <em class="preset-preview-note">(${esc(r.note)})</em>` : ''}</span>
                  </div>
                `,
                  )
                  .join('')}
              </div>

              ${
                rawEntries.length > 0
                  ? `
                <div style="margin-bottom:10px">
                  <button type="button" class="btn sm" data-action="toggle-import-all-settings">
                    ${
                      imp.showAllSettings
                        ? en
                          ? `Hide raw graphics keys (${rawEntries.length})`
                          : `Ocultar chaves gráficas detalhadas (${rawEntries.length})`
                        : en
                          ? `Show all ${rawEntries.length} graphics keys in this profile`
                          : `Ver todas as ${rawEntries.length} chaves gráficas deste perfil`
                    }
                  </button>
                  ${
                    imp.showAllSettings
                      ? `
                    <div class="preset-preview-table" style="margin-top:8px;max-height:170px;overflow-y:auto">
                      ${rawEntries
                        .map(
                          ([k, v]) => `
                        <div class="preset-preview-row">
                          <span class="preset-preview-k"><code>${esc(k)}</code></span>
                          <span class="preset-preview-v"><code>${esc(v)}</code></span>
                        </div>
                      `,
                        )
                        .join('')}
                    </div>
                  `
                      : ''
                  }
                </div>
              `
                  : ''
              }

              ${
                preview.issues.length > 0
                  ? `
                <div class="banner warn modal-card-flush" style="margin-bottom:10px">
                  <div style="width:100%">
                    <h3>${
                      en
                        ? `Compatibility Adjustments (${preview.issues.length})`
                        : `Ajustes de Compatibilidade (${preview.issues.length})`
                    }</h3>
                    <p style="margin-bottom:6px">${
                      en
                        ? 'Options unsupported by this version or incompatible with your GPU/monitor were safely ignored, adjusted, or reset to default:'
                        : 'Opções não suportadas nesta versão ou incompatíveis com sua GPU/monitor foram ignoradas, ajustadas ou resetadas para o padrão com segurança:'
                    }</p>
                    <div class="compat-issues-list" style="max-height:180px;margin-top:6px">
                      ${preview.issues
                        .map((it) => {
                          const [tone, lbl] = badgeFor(it.kind)
                          const diff =
                            it.from != null && it.to != null
                              ? `<code>${esc(it.from)}</code> &rarr; <code>${esc(it.to)}</code>`
                              : it.from != null
                                ? `<code>${esc(it.from)}</code>`
                                : ''
                          return `
                            <div class="compat-issue-row">
                              <div class="compat-issue-top">
                                <span class="pill ${tone}">${esc(lbl)}</span>
                                <strong class="compat-issue-key">${esc(it.key)}</strong>
                                ${diff ? `<span class="compat-issue-diff">${diff}</span>` : ''}
                              </div>
                              <div class="compat-issue-reason">${esc(it.reason)}</div>
                            </div>
                          `
                        })
                        .join('')}
                    </div>
                  </div>
                </div>
              `
                  : ''
              }

              <div class="import-dest-box">
                <div class="import-dest-head">
                  <strong>${en ? 'Where should this profile go?' : 'Onde deseja salvar / aplicar este perfil?'}</strong>
                  ${
                    preview.allSlotsFull
                      ? `<span class="pill warn">${en ? 'All 5 slots full' : 'Todos os 5 slots cheios'}</span>`
                      : ''
                  }
                </div>
                ${
                  preview.allSlotsFull
                    ? `<p class="import-dest-hint">${
                        en
                          ? 'All 5 quick-save slots are occupied. Choose a slot below to replace, or choose <strong>Apply directly without saving to a slot</strong> (your current config gets an automatic safety snapshot).'
                          : 'Todos os 5 slots rápidos estão ocupados. Escolha qual slot substituir abaixo OU selecione <strong>Aplicar direto sem salvar em slot</strong> (sua config atual recebe backup automático de segurança).'
                      }</p>`
                    : `<p class="import-dest-hint">${
                        en
                          ? 'Pick an empty slot, replace an existing slot, or apply directly without occupying a slot.'
                          : 'Escolha um slot livre, substitua um slot existente ou aplique direto sem ocupar nenhum slot.'
                      }</p>`
                }

                <div class="import-slot-picker">
                  ${[1, 2, 3, 4, 5]
                    .map((slotNum) => {
                      const ex = s.customProfiles[slotNum - 1] ?? null
                      const selected = imp.mode === 'slot' && imp.targetSlot === slotNum
                      return `
                        <button type="button" class="import-slot-chip${selected ? ' active' : ''}${ex ? ' occupied' : ' empty'}" data-action="select-import-slot" data-value="${slotNum}">
                          <span class="import-slot-chip-num">Slot ${slotNum}</span>
                          <span class="import-slot-chip-lbl">${
                            ex
                              ? esc(ex.name)
                              : en
                                ? 'Empty'
                                : 'Livre'
                          }</span>
                          <span class="import-slot-chip-tag">${
                            ex
                              ? en
                                ? 'Replace'
                                : 'Substituir'
                              : en
                                ? 'Free'
                                : 'Livre'
                          }</span>
                        </button>
                      `
                    })
                    .join('')}
                  <button type="button" class="import-slot-chip apply-only${imp.mode === 'apply-only' ? ' active' : ''}" data-action="select-import-apply-only">
                    <span class="import-slot-chip-num">${en ? 'No slot' : 'Sem slot'}</span>
                    <span class="import-slot-chip-lbl">${en ? 'Apply directly only' : 'Aplicar direto sem slot'}</span>
                    <span class="import-slot-chip-tag">${en ? 'Safe backup' : 'Backup auto'}</span>
                  </button>
                </div>

                ${
                  imp.mode === 'slot'
                    ? `
                  <div class="import-dest-extra">
                    <label class="import-name-field">
                      <span>${en ? 'Profile name' : 'Nome do perfil'}:</span>
                      <input type="text" id="import-profile-name-input" maxlength="32" value="${esc(imp.nameDraft)}" placeholder="${esc(preview.profileName)}">
                    </label>
                    <button type="button" class="btn sm ${imp.applyNow ? 'primary' : ''}" data-action="toggle-import-apply-now">
                      ${
                        imp.applyNow
                          ? en
                            ? '✓ Also apply to game now'
                            : '✓ Também aplicar no jogo agora'
                          : en
                            ? 'Save to slot only (apply later)'
                            : 'Só salvar no slot (aplicar depois)'
                      }
                    </button>
                  </div>
                `
                    : ''
                }
              </div>
            `
                : `
              <div class="banner ${willOverwrite ? 'danger' : 'warn'} modal-card-flush" style="margin-bottom:10px">
                <div>
                  <h3>${
                    willOverwrite
                      ? en
                        ? `Second Check: Overwrite Slot ${imp.targetSlot} ("${targetInfo!.name}")?`
                        : `Segunda Verificação: Substituir o Slot ${imp.targetSlot} ("${targetInfo!.name}")?`
                      : imp.mode === 'apply-only'
                        ? en
                          ? `Second Check: Apply "${cleanName}" directly without saving to a slot?`
                          : `Segunda Verificação: Aplicar "${cleanName}" direto sem salvar em slot?`
                        : en
                          ? `Second Check: Save "${cleanName}" to Slot ${imp.targetSlot}?`
                          : `Segunda Verificação: Salvar "${cleanName}" no Slot ${imp.targetSlot}?`
                  }</h3>
                  <p>${
                    willOverwrite
                      ? en
                        ? `The previous profile saved in Slot ${imp.targetSlot} ("${targetInfo!.name}") will be replaced by "${cleanName}".`
                        : `O perfil anterior salvo no Slot ${imp.targetSlot} ("${targetInfo!.name}") será substituído por "${cleanName}".`
                      : imp.mode === 'apply-only'
                        ? en
                          ? 'Your 5 saved slots will remain untouched. Your active game settings will be backed up automatically before applying.'
                          : 'Seus 5 slots salvos continuam intactos. Suas configurações ativas recebem um backup automático de segurança antes de aplicar.'
                        : en
                          ? `Slot ${imp.targetSlot} is currently empty and will store "${cleanName}".`
                          : `O Slot ${imp.targetSlot} está vazio e passará a guardar "${cleanName}".`
                  }</p>
                  ${
                    willApply && imp.mode === 'slot'
                      ? `<p style="margin-top:6px"><strong>${
                          en
                            ? 'Active config will also be updated immediately (automatic safety snapshot saved first).'
                            : 'A configuração ativa do jogo também será atualizada agora (backup automático salvo antes).'
                        }</strong></p>`
                      : ''
                  }
                  ${
                    preview.issues.length > 0
                      ? `<p style="margin-top:6px">${
                          en
                            ? `${preview.issues.length} compatibility adjustment(s) reviewed on the previous step will be applied safely.`
                            : `Os ${preview.issues.length} ajuste(s) de compatibilidade revisados no passo anterior serão aplicados com segurança.`
                        }</p>`
                      : ''
                  }
                </div>
              </div>

              <div class="preset-preview-table">
                ${rows
                  .slice(0, 8)
                  .map(
                    (r) => `
                  <div class="preset-preview-row">
                    <span class="preset-preview-k">${esc(r.label)}</span>
                    <span class="preset-preview-v">${esc(r.value)}</span>
                  </div>
                `,
                  )
                  .join('')}
              </div>
            `
            }
          </div>

          <div class="modal-footer-split">
            <span class="modal-check-desc">${
              isStep2
                ? en
                  ? 'Final step — click Confirm to execute.'
                  : 'Último passo — clique em Confirmar para concluir.'
                : en
                  ? 'Nothing is changed until the second confirmation.'
                  : 'Nada é salvo ou alterado até a segunda confirmação.'
            }</span>
            <div class="modal-actions-row">
              ${
                isStep2
                  ? `<button type="button" class="btn" data-action="back-profile-import">${en ? 'Back' : 'Voltar'}</button>
                     <button type="button" class="btn ${willOverwrite ? 'danger' : 'primary play-cta'}" data-action="confirm-profile-import">${
                       willOverwrite
                         ? en
                           ? `Confirm & Replace Slot ${imp.targetSlot}`
                           : `Confirmar e Substituir Slot ${imp.targetSlot}`
                         : imp.mode === 'apply-only'
                           ? en
                             ? 'Confirm & Apply Now'
                             : 'Confirmar e Aplicar Agora'
                           : willApply
                             ? en
                               ? `Confirm Save Slot ${imp.targetSlot} & Apply`
                               : `Confirmar Slot ${imp.targetSlot} e Aplicar`
                             : en
                               ? `Confirm Save to Slot ${imp.targetSlot}`
                               : `Confirmar e Salvar no Slot ${imp.targetSlot}`
                     }</button>`
                  : `<button type="button" class="btn" data-action="cancel-profile-import">${en ? 'Cancel' : 'Cancelar'}</button>
                     <button type="button" class="btn primary play-cta" data-action="advance-profile-import" ${canProceed ? '' : 'disabled'}>${
                       canProceed
                         ? en
                           ? 'Continue to Confirm'
                           : 'Continuar para Confirmar'
                         : en
                           ? 'Select a Slot or Apply Directly'
                           : 'Escolha um Slot ou Aplicar Direto'
                     }</button>`
              }
            </div>
          </div>
        </div>
      </div>
    `
  }

  if (s.profileCompatReport) {
    const { context, report } = s.profileCompatReport
    const en = lang === 'en'
    const badgeFor = (kind: string): [string, string] => {
      switch (kind) {
        case 'newer_version':
          return ['warn', en ? 'Newer version' : 'Versão mais nova']
        case 'unknown':
          return ['warn', en ? 'Unsupported / Ignored' : 'Não aplicada / Ignorada']
        case 'reset_default':
          return ['bad', en ? 'Reset to default' : 'Voltou p/ padrão']
        case 'hardware_adjusted':
          return ['info', en ? 'Adjusted for your PC' : 'Ajustada p/ seu PC']
        default:
          return ['info', en ? 'Adjusted' : 'Ajustada']
      }
    }
    const title =
      context === 'import'
        ? en
          ? `Profile Imported to Slot ${report.slot} — Compatibility Notes`
          : `Perfil importado no Slot ${report.slot} — Avisos de Compatibilidade`
        : en
          ? `Profile Loaded (Slot ${report.slot}) — Compatibility Notes`
          : `Perfil carregado (Slot ${report.slot}) — Avisos de Compatibilidade`
    const sub = en
      ? `"${report.profileName}" applied ${report.appliedSettings} graphics option(s), with ${report.issues.length} compatibility adjustment(s) so nothing breaks on this version or GPU:`
      : `"${report.profileName}" aplicou ${report.appliedSettings} opção(ões) gráfica(s), com ${report.issues.length} ajuste(s) de compatibilidade para não quebrar nesta versão ou GPU:`
    return `
      <div class="modal-backdrop" data-action="close-profile-compat-modal">
        <div class="modal" style="max-width:620px" onclick="event.stopPropagation()">
          <div class="modal-head-text">
            <h2>${esc(title)}</h2>
            <p style="margin-top:6px;font-size:12.5px;color:var(--fg-muted)">${esc(sub)}</p>
          </div>
          <div class="compat-issues-list">
            ${report.issues
              .map((it) => {
                const [tone, lbl] = badgeFor(it.kind)
                const diff =
                  it.from != null && it.to != null
                    ? `<code>${esc(it.from)}</code> &rarr; <code>${esc(it.to)}</code>`
                    : it.from != null
                      ? `<code>${esc(it.from)}</code>`
                      : ''
                return `
                  <div class="compat-issue-row">
                    <div class="compat-issue-top">
                      <span class="pill ${tone}">${esc(lbl)}</span>
                      <strong class="compat-issue-key">${esc(it.key)}</strong>
                      ${diff ? `<span class="compat-issue-diff">${diff}</span>` : ''}
                    </div>
                    <div class="compat-issue-reason">${esc(it.reason)}</div>
                  </div>
                `
              })
              .join('')}
          </div>
          <div class="modal-actions" style="margin-top:14px">
            <button type="button" class="btn primary" data-action="close-profile-compat-modal">${en ? 'Got it' : 'Entendi'}</button>
          </div>
        </div>
      </div>
    `
  }

  if (s.pendingDeleteConfirm) {
    const d = s.pendingDeleteConfirm
    const isStep2 = d.step === 2
    return `
      <div class="modal-backdrop" data-action="cancel-delete-confirm">
        <div class="modal" style="max-width:480px" onclick="event.stopPropagation()">
          <div class="modal-head-text">
            <h2 style="color:var(--danger)">${
              isStep2
                ? lang === 'en'
                  ? 'Final Confirmation — Permanent Deletion'
                  : 'Confirmação Final — Exclusão Definitiva'
                : lang === 'en'
                  ? 'Delete Slot?'
                  : 'Apagar Slot?'
            }</h2>
            <p style="margin-top:6px"><strong>${esc(d.title)}</strong></p>
            <p style="font-size:12.5px;color:var(--fg-muted);margin-top:4px">${esc(d.detail)}</p>
          </div>
          <div class="banner danger" style="margin:14px 0">
            <div>
              <p>${
                isStep2
                  ? lang === 'en'
                    ? 'Second check: this action cannot be undone. Click below only if you are sure you want to permanently remove this slot.'
                    : 'Segunda verificação: esta ação não pode ser desfeita. Clique abaixo apenas se tiver certeza de que deseja apagar definitivamente.'
                  : lang === 'en'
                    ? 'This will permanently delete the selected slot. You will be asked to confirm one more time.'
                    : 'Isto irá remover permanentemente o slot selecionado. Será pedida uma segunda confirmação.'
              }</p>
            </div>
          </div>
          <div class="modal-footer" style="justify-content:flex-end;gap:8px">
            <button type="button" class="btn primary" data-action="cancel-delete-confirm">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>
            <button type="button" class="btn danger" data-action="advance-delete-confirm">${
              isStep2
                ? lang === 'en'
                  ? 'Confirm Permanent Delete'
                  : 'Confirmar exclusão definitiva'
                : lang === 'en'
                  ? 'Continue to delete'
                  : 'Continuar para apagar'
            }</button>
          </div>
        </div>
      </div>
    `
  }

  if (s.pendingModUpdate) {
    const mu = s.pendingModUpdate
    return `
      <div class="modal-backdrop" data-action="cancel-mod-update">
        <div class="modal" style="max-width:580px" onclick="event.stopPropagation()">
          <div class="modal-head-text">
            <h2>${lang === 'en' ? `Update ${mu.name}` : `Atualizar ${mu.name}`}</h2>
            <p style="margin-top:4px">${esc(mu.currentVersion || '—')} → <strong style="color:var(--accent)">${esc(mu.latestVersion)}</strong></p>
          </div>
          <div style="margin:12px 0;max-height:260px;overflow:auto;padding:12px;border-radius:10px;background:rgba(8,12,20,0.72);border:1px solid var(--border);font-size:12.5px;white-space:pre-wrap">
            ${
              mu.loading
                ? lang === 'en'
                  ? 'Fetching release notes...'
                  : 'Buscando notas da atualização...'
                : mu.error
                  ? `<span style="color:var(--warn)">${esc(mu.error)}</span>`
                  : mu.notes.trim()
                    ? esc(mu.notes)
                    : lang === 'en'
                      ? 'No release notes provided for this version.'
                      : 'Nenhuma nota de atualização publicada para esta versão.'
            }
          </div>
          <div class="modal-footer" style="justify-content:space-between;align-items:center">
            <div>
              ${
                mu.htmlUrl
                  ? `<button type="button" class="btn sm" data-action="open-custom-url" data-value="${esc(mu.htmlUrl)}">${lang === 'en' ? 'Open Release Page' : 'Ver Release no GitHub'}</button>`
                  : ''
              }
            </div>
            <div style="display:flex;gap:8px">
              <button type="button" class="btn" data-action="cancel-mod-update">${lang === 'en' ? 'Cancel' : 'Cancelar'}</button>
              <button type="button" class="btn primary" data-action="confirm-mod-update">${lang === 'en' ? 'Confirm Update' : 'Confirmar Atualização'}</button>
            </div>
          </div>
        </div>
      </div>
    `
  }

  return ''
}

export function renderApp(s: AppState): string {
  if (!s.config) {
    return `<div style="display:grid;place-items:center;height:100%;color:var(--fg-muted)">Iniciando reMono Launcher...</div>`
  }

  let page = ''
  switch (s.tab) {
    case 'home':
      page = renderHome(s)
      break
    case 'shaders':
      page = renderShadersTab(s)
      break
    case 'controls':
      page = renderControlsTab(s)
      break
    case 'mods':
      page = renderModsTab(s)
      break
    case 'setup':
      page = renderSetupTab(s)
      break
    case 'settings':
      page = renderSettingsTab(s)
      break
    case 'saves':
      page = renderSavesTab(s)
      break
    case 'benchmarks':
      page = renderBenchmarksTab(s)
      break
    case 'credits':
      page = renderCreditsTab(s)
      break
  }

  return `
    ${renderTitlebar(s)}
    ${renderTopNav(s)}
    <div class="workspace">
      <main class="main-scroll">
        <div class="page-wrap">${page}</div>
      </main>
      ${renderConsoleDrawer(s)}
      ${renderDock(s)}
    </div>
    ${renderModals(s)}
    ${s.toast ? `<div class="toast ${s.toast.error ? 'error' : ''}">${esc(s.toast.text)}</div>` : ''}
  `
}
