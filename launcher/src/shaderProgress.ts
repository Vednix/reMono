import { esc, fmtEta, fmtNum } from './state'
import type { ShaderProgressEvent, ShaderTier } from './types'

type Lang = 'pt-BR' | 'en'

// The ten catalog phases, in the order the compiler writes them (`catalog_predictor.rs`).
const PHASES: [string, string][] = [
  ['Observed gameplay pipelines', 'Pipelines observados na gameplay'],
  ['Quad-mask variants', 'Variantes de quad-mask'],
  ['Mesh-only (geometry and shadows)', 'Mesh-only (geometria e sombras)'],
  ['Mesh + pixel', 'Mesh + pixel'],
  ['Vertex + pixel', 'Vertex + pixel'],
  ['Extra shaders and materials', 'Shaders e materiais extras'],
  ['Predicted quad variants', 'Variantes de quad previstas'],
  ['Unseen shader pairs', 'Pares de shaders não vistos'],
  ['Unseen mesh-only', 'Mesh-only não vistos'],
  ['Remaining combinations', 'Combinações restantes'],
]

export function tierName(tier: ShaderTier, lang: Lang): string {
  const names: Record<ShaderTier, [string, string]> = {
    essential: ['Ultra-Fast (~6k)', 'Ultra-Rápido (~6k)'],
    basic: ['Quick', 'Rápido'],
    recommended: ['Recommended', 'Recomendado'],
    complete: ['Complete', 'Completo'],
  }
  return names[tier][lang === 'en' ? 0 : 1]
}

export function tierPhaseCount(tier: ShaderTier): number {
  switch (tier) {
    case 'essential':
      return 1
    case 'basic':
      return 2
    case 'recommended':
      return 6
    case 'complete':
      return PHASES.length
  }
}

export function progressTitle(sp: ShaderProgressEvent, lang: Lang): string {
  const en = lang === 'en'
  const tier = tierName(sp.tier, lang)
  switch (sp.stage) {
    case 'preparing':
      return en ? 'Checking the local cache...' : 'Verificando o cache local...'
    case 'pack': {
      const isRaw = /render\.raw\.pack/i.test(sp.phaseTitle || '')
      return isRaw
        ? en
          ? 'Step 1 of 3 · Building render.raw.pack (Ray Reconstruction)...'
          : 'Passo 1 de 3 · Gerando render.raw.pack (Ray Reconstruction)...'
        : en
          ? 'Step 1 of 3 · Building native render.pack...'
          : 'Passo 1 de 3 · Gerando render.pack nativo...'
    }
    case 'translate':
      return en ? `Step 1 of 3 · Translating the game's shaders (${tier})` : `Passo 1 de 3 · Traduzindo os shaders do jogo (${tier})`
    case 'catalog':
      return en ? `Step 2 of 3 · Building the pipeline list (${tier})` : `Passo 2 de 3 · Montando a lista de pipelines (${tier})`
    case 'warm': {
      if (sp.phase && sp.phase >= 1 && sp.phase <= PHASES.length) {
        const totalPhases = tierPhaseCount(sp.tier)
        const shownPhase = Math.min(sp.phase, totalPhases)
        const name = PHASES[shownPhase - 1][en ? 0 : 1]
        return en
          ? `Step 2 of 3 · Phase ${shownPhase} of ${totalPhases}: ${name} (${tier})`
          : `Passo 2 de 3 · Fase ${shownPhase} de ${totalPhases}: ${name} (${tier})`
      }
      return en ? `Step 2 of 3 · Preparing pipelines for your GPU (${tier})` : `Passo 2 de 3 · Preparando pipelines para sua GPU (${tier})`
    }
    case 'finalizing':
      return en
        ? 'Step 3 of 3 · Saving cache to disk & finalizing manifest...'
        : 'Passo 3 de 3 · Salvando cache no disco e finalizando manifesto...'
    case 'done':
      return en ? 'Shaders compiled and ready to play!' : 'Shaders compilados e prontos para jogar!'
    case 'paused':
      return en ? 'Compilation paused. Progress is saved; resume any time.' : 'Compilação pausada. O progresso foi salvo; retome quando quiser.'
    case 'error':
      return en ? 'Shader compilation failed' : 'Erro na compilação de shaders'
    default:
      return sp.phaseTitle
  }
}

export function overallProgressText(sp: ShaderProgressEvent, lang: Lang): string {
  const en = lang === 'en'
  const stepPct = sp.total > 0 ? Math.min(100, Math.round((sp.done / sp.total) * 100)) : null
  switch (sp.stage) {
    case 'preparing':
      return en ? 'Step 1/3 · Preparing...' : 'Passo 1/3 · Preparando...'
    case 'pack':
    case 'translate': {
      if (stepPct == null) return en ? 'Step 1/3 · Preparing...' : 'Passo 1/3 · Preparando...'
      const overall = Math.round(stepPct * 0.45)
      return en ? `${overall}% overall · Step 1/3` : `${overall}% geral · Passo 1/3`
    }
    case 'catalog':
      return en ? '46% overall · Step 2/3' : '46% geral · Passo 2/3'
    case 'warm': {
      if (stepPct == null) return en ? '46% overall · Step 2/3' : '46% geral · Passo 2/3'
      const overall = Math.min(97, 46 + Math.round(stepPct * 0.51))
      return en ? `${overall}% overall · Step 2/3` : `${overall}% geral · Passo 2/3`
    }
    case 'finalizing':
      return en ? '98% overall · Step 3/3' : '98% geral · Passo 3/3'
    case 'done':
      return en ? '100% · Ready' : '100% · Pronto'
    default:
      return stepPct != null
        ? `${stepPct}% · ${en ? 'see progress above' : 'veja o progresso acima'}`
        : en
          ? 'Preparing... · see progress above'
          : 'Preparando... · veja o progresso acima'
  }
}

export function dockText(sp: ShaderProgressEvent, lang: Lang): string {
  if (sp.stage === 'finalizing') {
    return progressTitle(sp, lang)
  }
  const pct = sp.total > 0 ? Math.round((sp.done / sp.total) * 100) : 0
  return `${progressTitle(sp, lang)} (${pct}% · ETA ${fmtEta(sp.etaSeconds)})`
}

export function progressMeta(sp: ShaderProgressEvent, lang: Lang, adv: boolean): string {
  const en = lang === 'en'
  const skippedTip = en
    ? 'Predicted combinations the GPU driver does not use. This is normal.'
    : 'Combinações previstas não utilizadas pelo driver da GPU. É normal.'
  return (
    `<span>${en ? 'Progress' : 'Progresso'}: ${fmtNum(sp.done)} / ${fmtNum(sp.total)}</span>` +
    `<span>${en ? 'New' : 'Novos'}: ${fmtNum(sp.made)}</span>` +
    `<span>Cache: ${fmtNum(sp.cached)}</span>` +
    `<span title="${esc(skippedTip)}">${adv ? (en ? 'Failed' : 'Falhas') : en ? 'Skipped' : 'Ignorados'}: ${fmtNum(sp.failed)}</span>` +
    `<span>${en ? 'Speed' : 'Velocidade'}: ${sp.ratePerSec.toFixed(1)}/s</span>` +
    `<span>${en ? 'Remaining (ETA)' : 'Restante (ETA)'}: ${fmtEta(sp.etaSeconds)}</span>`
  )
}
