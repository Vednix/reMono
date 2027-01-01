import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog'

import { createInitialState, esc, fmtBytes, fmtEta, fmtNum, getLang, nowTime } from './state'
import './style.css'
import type {
  BenchmarkStatus,
  BindingsPayload,
  Bootstrap,
  CacheRepairReport,
  CacheVerifyReport,
  CommittedImportProfile,
  Config,
  ConfigSnapshotInfo,
  CustomProfileInfo,
  EngineInventory,
  ExportZipReply,
  Hardware,
  InspectedGitMod,
  ImportZipReply,
  LoadedCustomProfile,
  LogFilter,
  LogLine,
  ModConfigPayload,
  ModProgress,
  ModReleaseNotes,
  ModsPayload,
  PhaseInfo,
  ProcessStatus,
  ProfileImportPreview,
  ProfileImportReport,
  QuickSaveReply,
  RestoreSlotReply,
  RuntimePackage,
  RuntimeProgress,
  SaveKindFilter,
  SaveSlotsPayload,
  SaveSource,
  SaveZipInfo,
  SettingsSubTab,
  SetupCheck,
  SetupSubTab,
  ShaderCacheStatus,
  ShaderProgressEvent,
  ShaderTier,
  Tab,
  TogglePinReply,
  UpdateInfo,
  UpdateProgress,
  Values,
} from './types'
import { buildSpotlightCatalog, filterSpotlightItems, type SpotlightItem } from './spotlight'
import {
  classifyGpuComputeTier,
  computeRecommendedPresetPlan,
  resolveActiveEngineForAuto,
  effectiveConsoleProfile,
  ENTRY_GPU_OPT_SETTINGS,
  essentialRuntimeIdsForGpu,
  fgCapInfo,
  PS5_PRO_SETTINGS,
  renderApp,
  renderSaveCardsHtml,
  renderSpotlightListHtml,
  RESET_ENTRY_GPU_OPT_SETTINGS,
  translateUpdateMessage,
} from './views'
import { runtimeMessage, currentRuntime } from './runtimeProgress'
import { dockText, overallProgressText, progressMeta, progressTitle } from './shaderProgress'

const state = createInitialState()
const tr = (pt: string, en: string): string => (getLang(state) === 'en' ? en : pt)
const root = document.getElementById('app')!
root.removeAttribute('style')
document.body.removeAttribute('style')
const appWindow = getCurrentWindow()

let toastTimer: number | null = null
let saveConfigTimer: number | null = null
let highlightTimer: number | null = null
let modsUpdatesAutoChecked = false
let lastRenderedViewKey = ''
let pendingRenderFrame: number | null = null

function scheduleRender(): void {
  if (pendingRenderFrame != null) return
  pendingRenderFrame = requestAnimationFrame(() => {
    pendingRenderFrame = null
    render()
  })
}

function openSpotlight(): void {
  if (!state.config || !state.config.launch.firstBootDone) return
  state.showSpotlight = true
  state.spotlightQuery = ''
  state.spotlightIndex = 0
  render()
  requestAnimationFrame(() => {
    const inp = document.getElementById('spotlight-search-input') as HTMLInputElement | null
    inp?.focus()
    inp?.select()
  })
}

function activateSpotlightItem(item: SpotlightItem): void {
  state.showSpotlight = false
  state.spotlightQuery = ''
  state.spotlightIndex = 0

  if (item.action === 'open-factory-reset-modal') {
    state.tab = 'settings'
    state.settingsSub = 'desempenho'
    state.factoryResetIncludeGame = true
    state.showFactoryResetModal = true
    render()
    return
  }

  state.tab = item.tab
  if (item.settingsSub) state.settingsSub = item.settingsSub
  if (item.setupSub) state.setupSub = item.setupSub
  if (item.requireAdvanced && state.config && state.config.launch.uiMode !== 'advanced') {
    state.config.launch.uiMode = 'advanced'
    scheduleSaveConfig()
  }
  state.highlightKey = item.targetKey ?? null
  render()

  if (item.tab === 'shaders') void refreshShaderCacheQuick()
  if (item.tab === 'controls') void refreshBindings()
  if (item.tab === 'mods') void refreshMods()
  if (item.tab === 'benchmarks') {
    void refreshBenchmarkStatus(false)
    void refreshConfigSnapshot()
  }
  if (item.tab === 'setup') {
    void refreshPcChecks()
    void refreshRuntimes()
  }
  if (item.tab === 'saves') void refreshSaves()

  if (item.targetKey) {
    if (highlightTimer) window.clearTimeout(highlightTimer)
    requestAnimationFrame(() => {
      const row = root.querySelector<HTMLElement>(
        `[data-setting-key="${CSS.escape(item.targetKey!)}"]`,
      )
      row?.scrollIntoView({ behavior: 'smooth', block: 'center' })
    })
    highlightTimer = window.setTimeout(() => {
      state.highlightKey = null
      root.querySelectorAll('.spotlight-hit').forEach((n) => n.classList.remove('spotlight-hit'))
    }, 2000)
  }
}

async function checkModsUpdates(silent = false): Promise<void> {
  if (!state.config || state.checkingModUpdates) return
  state.checkingModUpdates = true
  if (!silent) render()
  try {
    state.mods = await invoke<ModsPayload>('check_mods_updates', { config: state.config })
    const count = state.mods.curated.filter((m) => m.updateAvailable).length
    if (!silent) {
      const en = getLang(state) === 'en'
      showToast(
        count > 0
          ? en
            ? `${count} mod update(s) available!`
            : `${count} atualização(ões) de mod disponível(is)!`
          : en
            ? 'All installed mods are up to date.'
            : 'Todos os mods instalados estão atualizados.',
      )
    }
  } catch (err) {
    if (!silent) showToast(String(err), true)
  } finally {
    state.checkingModUpdates = false
    render()
  }
}

function runtimeError(msg: string) {
  const en = getLang(state) === 'en'
  const cancelled = /cancelado|cancelled/i.test(msg)
  const detail = en ? `Runtime installation failed: ${msg}` : `Erro ao instalar: ${msg}`
  showToast(cancelled ? (en ? 'Download cancelled.' : 'Download cancelado.') : detail, !cancelled)
}

function patchRuntimeProgressDom(p: RuntimeProgress): boolean {
  const pct = p.total && p.total > 0 ? Math.min(100, Math.round((p.bytes / p.total) * 100)) : null
  const en = getLang(state) === 'en'
  const metaText = p.total ? `${fmtBytes(p.bytes)} / ${fmtBytes(p.total)}` : p.bytes > 0 ? `${fmtBytes(p.bytes)} ${en ? 'downloaded' : 'baixados'}` : en ? 'Connecting...' : 'Conectando...'
  let patched = false

  const idSel = CSS.escape(p.id)
  const msgEl = document.querySelector(`[data-rt-prog-msg="${idSel}"]`)
  const pctEl = document.querySelector(`[data-rt-prog-pct="${idSel}"]`)
  const fillEl = document.querySelector(`[data-rt-prog-fill="${idSel}"]`) as HTMLElement | null
  const metaEl = document.querySelector(`[data-rt-prog-meta="${idSel}"]`)
  const badgeEl = document.querySelector(`[data-rt-badge="${idSel}"]`)
  if (msgEl && pctEl && fillEl && metaEl) {
    msgEl.textContent = runtimeMessage(p.message, en)
    pctEl.textContent = pct != null ? `${pct}%` : en ? 'Working...' : 'Em andamento...'
    fillEl.style.width = `${pct ?? 100}%`
    fillEl.classList.toggle('indeterminate', pct == null)
    metaEl.textContent = metaText
    if (badgeEl) {
      badgeEl.textContent = en ? (pct != null ? `Downloading ${pct}%` : 'Downloading...') : (pct != null ? `Baixando ${pct}%` : 'Baixando...')
    }
    patched = true
  }

  const wMsg = document.querySelector('[data-welcome-prog-msg]')
  const wPct = document.querySelector('[data-welcome-prog-pct]')
  const wFill = document.querySelector('[data-welcome-prog-fill]') as HTMLElement | null
  const wMeta = document.querySelector('[data-welcome-prog-meta]')
  if (wMsg && wPct && wFill && wMeta) {
    wMsg.textContent = runtimeMessage(p.message, en)
    wPct.textContent = pct != null ? `${pct}%` : '...'
    wFill.style.width = `${pct ?? 100}%`
    wFill.classList.toggle('indeterminate', pct == null)
    wMeta.textContent = p.total || p.bytes ? metaText : ''
    patched = true
  }
  return patched
}

function patchShaderProgressDom(sp: ShaderProgressEvent): boolean {
  // Update bottom dock status in-place (zero DOM rebuild on every tab!)
  const dockEl = document.getElementById('dock-status-text')
  if (dockEl && sp.active) {
    const txt = dockText(sp, getLang(state))
    dockEl.textContent = txt
    dockEl.title = txt
  }
  // If user is on another tab, we already patched the dock cleanly — no full re-render needed!
  if (state.tab !== 'shaders') return true
  const box = document.getElementById('shader-prog-box')
  if (!box) return false
  const adv = state.config?.launch.uiMode === 'advanced'
  const pct = sp.total > 0 ? Math.min(100, Math.round((sp.done / sp.total) * 100)) : 0
  const indet = Boolean(sp.active && (sp.total === 0 || sp.stage === 'finalizing'))
  const titleEl = document.getElementById('shader-prog-title')
  const pctEl = document.getElementById('shader-prog-pct')
  const fillEl = document.getElementById('shader-prog-fill')
  const metaEl = document.getElementById('shader-prog-meta')
  const errEl = document.getElementById('shader-prog-error')
  const lang = getLang(state)
  if (titleEl) titleEl.textContent = progressTitle(sp, lang)
  if (pctEl) {
    pctEl.textContent =
      sp.stage === 'finalizing'
        ? lang === 'en'
          ? 'Saving...'
          : 'Salvando...'
        : indet
          ? lang === 'en'
            ? 'Reading...'
            : 'Lendo...'
          : `${pct}%`
  }
  if (fillEl) {
    fillEl.style.width = `${sp.stage === 'finalizing' ? 100 : pct}%`
    fillEl.classList.toggle('indeterminate', indet)
  }
  if (metaEl) {
    metaEl.innerHTML = progressMeta(sp, lang, adv)
  }
  if (errEl) {
    errEl.textContent = sp.error ?? ''
    errEl.style.display = sp.error ? 'block' : 'none'
  }
  // Live-update "Efeitos Prontos p/ GPU" and Status tile without rescanning disk or rebuilding the page!
  const gpuCountEl = document.getElementById('live-gpu-effects-count')
  const gpuSubEl = document.getElementById('live-gpu-effects-sub')
  if (gpuCountEl && sp.stage === 'warm') {
    const base = state.shaderBaseBlobs ?? state.shaderCache?.blobCount ?? 0
    const liveEst = Math.max(base + sp.made, sp.cached + sp.made)
    gpuCountEl.textContent = fmtNum(liveEst)
    if (gpuSubEl && sp.made > 0) {
      gpuSubEl.textContent = `+${fmtNum(sp.made)} ${lang === 'en' ? 'new this session' : 'novos nesta sessão'}`
    }
  }
  const statusSubEl = document.getElementById('live-shader-status-sub')
  if (statusSubEl && sp.active) {
    statusSubEl.textContent = overallProgressText(sp, lang)
  }
  return true
}

function patchUpdateProgressDom(up: UpdateProgress): boolean {
  const boxes = document.querySelectorAll<HTMLElement>('[data-update-prog-box]')
  if (boxes.length === 0) return false
  const pct = up.total && up.total > 0 ? Math.min(100, Math.round((up.bytes / up.total) * 100)) : null
  const meta = up.total ? `${fmtBytes(up.bytes)} / ${fmtBytes(up.total)}` : up.bytes ? fmtBytes(up.bytes) : ''
  boxes.forEach((box) => {
    const msgEl = box.querySelector<HTMLElement>('[data-update-prog-msg]')
    const pctEl = box.querySelector<HTMLElement>('[data-update-prog-pct]')
    const fillEl = box.querySelector<HTMLElement>('[data-update-prog-fill]')
    const metaEl = box.querySelector<HTMLElement>('[data-update-prog-meta]')
    if (msgEl) msgEl.textContent = translateUpdateMessage(up.message, getLang(state))
    if (pctEl) pctEl.textContent = pct != null ? `${pct}%` : '...'
    if (fillEl) {
      fillEl.style.width = `${pct ?? 100}%`
      fillEl.classList.toggle('indeterminate', pct == null)
    }
    if (metaEl) metaEl.textContent = meta
  })
  return true
}

function triggerFluidUpdateReveal(): void {
  if (!state.updateInfo?.updateAvailable) {
    state.updateBannerRevealed = false
    return
  }
  state.updateBannerRevealed = false
  render()
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      state.updateBannerRevealed = true
      const slot = document.getElementById('fluid-update-slot')
      if (slot) slot.classList.add('open')
    })
  })
}

let switchingShaderTier = false

async function startShadersCompilation(forceClean = false): Promise<void> {
  if (!state.config || state.shaderProgress?.active) return
  state.promptShaderTierChoice = false
  state.shaderProgress = {
    active: true,
    tier: state.shaderTier,
    stage: 'preparing',
    phaseTitle: forceClean
      ? tr('Limpando blobs órfãos e reiniciando compilação...', 'Cleaning orphan blobs and restarting compilation...')
      : tr('Iniciando compilação de shaders...', 'Starting shader compilation...'),
    done: 0,
    total: 0,
    made: 0,
    cached: 0,
    failed: 0,
    ratePerSec: 0,
    etaSeconds: null,
    finished: false,
    error: null,
  }
  render()
  try {
    await persistConfigNow()
    await invoke('start_shader_compile', {
      config: state.config,
      tier: state.shaderTier,
      jobs: state.shaderJobs,
      forceRetranslate: forceClean || state.forceRetranslate,
    })
  } catch (err) {
    state.shaderProgress = null
    render()
    showToast(String(err), true)
  }
}

function patchConsoleLogsDom(added: { source: string; text: string; category: 'game' | 'shaders'; timestamp: string }[]): void {
  if (!state.consoleOpen) {
    const lbl = document.getElementById('console-toggle-label')
    if (lbl) lbl.textContent = `Console${state.consoleUnread > 0 ? ` (${state.consoleUnread})` : ''}`
    return
  }
  const body = document.getElementById('console-body')
  if (!body) return
  const frag = document.createDocumentFragment()
  for (const l of added) {
    if (state.consoleFilter !== 'all' && l.category !== state.consoleFilter) continue
    const div = document.createElement('div')
    div.className = 'log-line'
    div.innerHTML = `<span class="log-ts">${esc(l.timestamp)}</span><span class="log-src ${esc(l.source)}">[${esc(l.source)}]</span><span>${esc(l.text)}</span>`
    frag.appendChild(div)
  }
  if (frag.childNodes.length > 0) {
    body.appendChild(frag)
    while (body.childNodes.length > 500 && body.firstChild) {
      body.removeChild(body.firstChild)
    }
    if (state.consoleAutoScroll) {
      body.scrollTop = body.scrollHeight
    }
  }
}

function render(): void {
  if (pendingRenderFrame != null) {
    cancelAnimationFrame(pendingRenderFrame)
    pendingRenderFrame = null
  }
  const viewKey = `${state.config?.launch.firstBootDone ? 'main' : 'welcome'}:${state.tab}:${state.settingsSub}:${state.setupSub}`
  const sameView = lastRenderedViewKey !== '' && viewKey === lastRenderedViewKey
  lastRenderedViewKey = viewKey
  const main = root.querySelector('.main-scroll')
  const prevScroll = main ? main.scrollTop : 0
  const hadModal = Boolean(root.querySelector('.modal-backdrop'))
  const prevModalBody = root.querySelector('.bench-modal-body')
  const prevModalScroll = prevModalBody ? prevModalBody.scrollTop : 0
  root.innerHTML = renderApp(state)
  if (sameView) {
    const pw = root.querySelector('.page-wrap')
    if (pw) pw.classList.add('no-anim')
  }
  root.querySelectorAll<HTMLElement>('[data-pct-width]').forEach((el) => {
    if (el.dataset.pctWidth) el.style.width = el.dataset.pctWidth
  })
  root.querySelectorAll<HTMLElement>('[data-pct-left]').forEach((el) => {
    if (el.dataset.pctLeft) el.style.left = el.dataset.pctLeft
  })
  const newMain = root.querySelector('.main-scroll')
  if (newMain && prevScroll > 0) {
    newMain.scrollTop = prevScroll
  }
  if (hadModal) {
    const bd = root.querySelector('.modal-backdrop')
    const md = root.querySelector('.modal')
    if (bd) bd.classList.add('no-anim')
    if (md) md.classList.add('no-anim')
    const newModalBody = root.querySelector('.bench-modal-body')
    if (newModalBody && prevModalScroll > 0) {
      newModalBody.scrollTop = prevModalScroll
    }
  }
  if (state.consoleOpen && state.consoleAutoScroll) {
    const body = document.getElementById('console-body')
    if (body) body.scrollTop = body.scrollHeight
  }
}

function showToast(text: string, error = false): void {
  state.toast = { text, error }
  render()
  if (toastTimer != null) window.clearTimeout(toastTimer)
  toastTimer = window.setTimeout(() => {
    state.toast = null
    render()
  }, 4500)
}

function scheduleSaveConfig(): void {
  if (!state.config) return
  if (saveConfigTimer != null) window.clearTimeout(saveConfigTimer)
  saveConfigTimer = window.setTimeout(() => {
    if (!state.config) return
    void invoke('save_config', { config: state.config }).catch((err) => {
      showToast(tr(`Erro ao salvar configuração: ${err}`, `Failed to save configuration: ${err}`), true)
    })
  }, 120)
}

async function persistConfigNow(): Promise<void> {
  if (!state.config) return
  if (saveConfigTimer != null) {
    window.clearTimeout(saveConfigTimer)
    saveConfigTimer = null
  }
  await invoke('save_config', { config: state.config })
}

async function syncSettingsFromDisk(notify = false): Promise<void> {
  if (!state.config) return
  try {
    const mtime = await invoke<number>('settings_mtime', { dataDir: state.config.paths.dataDir })
    if (mtime === 0 || mtime === state.lastSettingsMtime) return
    const loaded = await invoke<Values>('load_settings', { dataDir: state.config.paths.dataDir })
    const changed = JSON.stringify(loaded) !== JSON.stringify(state.settings)
    state.lastSettingsMtime = mtime
    if (changed) {
      state.settings = loaded
      if (notify) showToast(tr('Configurações sincronizadas com settings.ini (F10).', 'Settings synced with settings.ini (F10).'))
      render()
    }
  } catch {
    // Ignore transient reads while file is being written
  }
}

async function saveSetting(key: string, value: string): Promise<void> {
  if (!state.config) return
  const previous = state.settings
  const next: Values = { ...state.settings }
  if (value === 'default') {
    delete next[key]
  } else {
    next[key] = value
  }
  state.settings = next
  render()
  try {
    state.settings = await invoke<Values>('save_settings', {
      dataDir: state.config.paths.dataDir,
      changes: { [key]: value },
    })
    state.lastSettingsMtime = await invoke<number>('settings_mtime', {
      dataDir: state.config.paths.dataDir,
    }).catch(() => state.lastSettingsMtime)
  } catch (err) {
    if (state.settings === next) state.settings = previous
    showToast(tr(`Erro ao gravar settings.ini: ${err}`, `Failed to write settings.ini: ${err}`), true)
  }
  render()
}

async function saveSettingsBatch(changes: Values): Promise<boolean> {
  if (!state.config) return false
  try {
    state.settings = await invoke<Values>('save_settings', {
      dataDir: state.config.paths.dataDir,
      changes,
    })
    state.lastSettingsMtime = await invoke<number>('settings_mtime', {
      dataDir: state.config.paths.dataDir,
    }).catch(() => state.lastSettingsMtime)
    render()
    return true
  } catch (err) {
    showToast(tr(`Erro ao gravar settings.ini: ${err}`, `Failed to write settings.ini: ${err}`), true)
    render()
    return false
  }
}

function mapKeyboardCodeToToken(ev: KeyboardEvent): string | null {
  const code = ev.code
  if (code === 'Escape') return 'Esc'
  if (code === 'Space') return 'Space'
  if (code === 'Enter' || code === 'NumpadEnter') return 'Enter'
  if (code === 'Backspace') return 'Backspace'
  if (code === 'Tab') return 'Tab'
  if (code === 'CapsLock') return 'CapsLock'
  if (code === 'ShiftLeft') return 'LShift'
  if (code === 'ShiftRight') return 'RShift'
  if (code === 'ControlLeft') return 'LCtrl'
  if (code === 'ControlRight') return 'RCtrl'
  if (code === 'AltLeft') return 'LAlt'
  if (code === 'AltRight') return 'RAlt'
  if (code === 'ArrowUp') return 'Up'
  if (code === 'ArrowDown') return 'Down'
  if (code === 'ArrowLeft') return 'Left'
  if (code === 'ArrowRight') return 'Right'
  if (code === 'PageUp') return 'PageUp'
  if (code === 'PageDown') return 'PageDown'
  if (code === 'Home') return 'Home'
  if (code === 'End') return 'End'
  if (code === 'Insert') return 'Insert'
  if (code === 'Delete') return 'Delete'
  if (/^Key[A-Z]$/.test(code)) return code.slice(3)
  if (/^Digit[0-9]$/.test(code)) return code.slice(5)
  if (/^Numpad[0-9]$/.test(code)) return `Num${code.slice(6)}`
  if (/^F([1-9]|1[0-2])$/.test(code)) return code
  return null
}

function mapMouseButtonToToken(button: number): string | null {
  switch (button) {
    case 0: return 'Mouse1'
    case 2: return 'Mouse2'
    case 1: return 'Mouse3'
    case 3: return 'Mouse4'
    case 4: return 'Mouse5'
    default: return null
  }
}

async function commitCapturedToken(token: string): Promise<void> {
  const cap = state.capturingBind
  state.capturingBind = null
  if (!cap || !state.bindings || !state.config) {
    render()
    return
  }
  const existing = state.bindings.bindings.keys[cap.action] ?? []
  const next = cap.append
    ? existing.includes(token)
      ? existing
      : [...existing, token]
    : [token]
  state.bindings.bindings.keys[cap.action] = next
  try {
    state.bindings = await invoke<BindingsPayload>('save_bindings', {
      bindingsPath: state.config.paths.bindings,
      gameDir: state.config.paths.gameDir,
      bindings: state.bindings.bindings,
    })
    showToast(`Tecla "${token}" vinculada a ${cap.action}.`)
  } catch (err) {
    showToast(tr(`Tecla não suportada: ${err}`, `Unsupported key: ${err}`), true)
  }
  render()
}

async function refreshEngineInventory(): Promise<void> {
  if (!state.config) return
  try {
    state.engines = await invoke<EngineInventory>('engine_inventory', {
      config: state.config,
    })
  } catch {
    // Keep existing inventory on transient error
  }
}

async function refreshShaderCache(silent = false): Promise<void> {
  if (!state.config) return
  try {
    state.shaderCache = await invoke<ShaderCacheStatus>('shader_cache_status', {
      cacheDir: state.config.paths.cacheDir,
      config: state.config,
    })
  } catch (err) {
    if (!silent) showToast(tr(`Erro ao ler cache de shaders: ${err}`, `Failed to read shader cache: ${err}`), true)
  }
  if (silent) scheduleRender()
  else render()
}

async function refreshShaderCacheQuick(): Promise<void> {
  if (!state.config) return
  try {
    state.shaderCache = await invoke<ShaderCacheStatus>('shader_cache_quick', {
      cacheDir: state.config.paths.cacheDir,
      config: state.config,
    })
  } catch {
    // Keep existing snapshot on transient error
  }
  scheduleRender()
}

async function refreshRuntimes(silent = false): Promise<void> {
  if (!state.config) return
  try {
    state.runtimes = await invoke<RuntimePackage[]>('runtime_status', {
      larpExe: state.config.paths.larpExe,
    })
  } catch (err) {
    if (!silent) showToast(tr(`Erro ao verificar runtimes: ${err}`, `Failed to check runtimes: ${err}`), true)
  }
  if (silent) scheduleRender()
  else render()
}

async function refreshPcChecks(silent = false): Promise<void> {
  if (!state.config) return
  state.checkingPc = true
  if (!silent) render()
  try {
    state.pcChecks = await invoke<SetupCheck[]>('pc_checks', {
      config: state.config,
      console: state.config.launch.console,
      texture: state.settings['texture_detail'] ?? 'default',
    })
  } catch (err) {
    if (!silent) showToast(tr(`Erro ao verificar PC Setup: ${err}`, `Failed to check PC Setup: ${err}`), true)
  } finally {
    state.checkingPc = false
    if (silent) scheduleRender()
    else render()
  }
}

async function refreshBenchmarkStatus(refreshHw = false, silent = false): Promise<void> {
  if (!state.config) return
  try {
    if (refreshHw) {
      state.hardware = await invoke<Hardware>('hardware_info', {
        gpuAdapter: state.config.launch.gpuAdapter ?? 'auto',
      })
    }
    state.benchmarkStatus = await invoke<BenchmarkStatus>('benchmark_status', {
      config: state.config,
      settings: state.settings,
    })
  } catch {
    // non-fatal
  }
  if (silent) scheduleRender()
  else render()
}

async function refreshConfigSnapshot(silent = false): Promise<void> {
  try {
    state.configSnapshot = await invoke<ConfigSnapshotInfo | null>('config_snapshot_info')
  } catch {
    // non-fatal
  }
  if (silent) scheduleRender()
  else render()
}

function isReference4kActive(): boolean {
  if (!state.config) return false
  const gpuLower = (state.hardware?.gpu ?? '').toLowerCase()
  const isIntel = gpuLower.includes('intel') && !gpuLower.includes('nvidia') && !gpuLower.includes('radeon')
  const expectedUpMode = isIntel ? 'ultra quality' : 'quality'
  const fg = (state.settings.frame_generation ?? 'default').toLowerCase()
  const upMode = (state.settings.upscaler_mode ?? 'quality').toLowerCase()
  return (
    state.config.launch.console === 'series-x' &&
    state.config.launch.resolution === '3840x2160' &&
    state.config.launch.streamBudget == null &&
    state.config.launch.rt !== 'off' &&
    (fg === 'off' || fg === 'default') &&
    upMode === expectedUpMode
  )
}

function ensureShadersReadyForPlay(): boolean {
  if (!state.shaderCache) return true
  const en = getLang(state) === 'en'
  if (state.shaderCache.engine === 'modern' && state.shaderCache.cacheNeedsRetranslate && !state.allowBypassShaderGate) {
    state.showBenchmarkModal = false
    state.tab = 'shaders'
    render()
    showToast(
      en
        ? 'The Modern engine or selected GPU changed — update shaders in Shaders & Updates before launching.'
        : 'O motor Modern ou a GPU selecionada mudou — atualize os shaders em Shaders & Updates antes de iniciar.',
      true,
    )
    return false
  }
  if (!state.shaderCache.hasMinimumShaders && !state.allowBypassShaderGate) {
    state.showBenchmarkModal = false
    state.tab = 'shaders'
    render()
    showToast(
      en
        ? 'Compile at least the Ultra-Fast tier in Shaders & Updates before launching the game.'
        : 'Compile pelo menos o nível Ultra-Rápido em Shaders & Updates antes de iniciar o jogo.',
      true,
    )
    return false
  }
  return true
}

async function applyReference4kProfile(): Promise<{ backedUp: boolean }> {
  if (!state.config) return { backedUp: false }
  let backedUp = false
  if (!isReference4kActive()) {
    try {
      state.configSnapshot = await invoke<ConfigSnapshotInfo>('save_config_snapshot', {
        config: state.config,
        settings: state.settings,
        reason: 'auto-pre-benchmark',
      })
      backedUp = true
    } catch {
      // non-fatal
    }
  }
  const hw = await invoke<Hardware>('hardware_info', {
    gpuAdapter: state.config.launch.gpuAdapter ?? 'auto',
  }).catch(() => state.hardware)
  if (hw) state.hardware = hw
  const gpuLower = (hw?.gpu ?? '').toLowerCase()
  const isNvidia = gpuLower.includes('nvidia') || gpuLower.includes('geforce') || gpuLower.includes('rtx')
  const isIntel = gpuLower.includes('intel') && !isNvidia && !gpuLower.includes('radeon') && !gpuLower.includes('amd')
  const supportsDlss = hw ? hw.supportsDlss : gpuLower.includes('rtx')
  const upscaler = supportsDlss ? 'dlss' : isIntel ? 'xess' : 'fsr'
  const upscalerMode = isIntel ? 'ultra quality' : 'quality'

  state.config.launch.console = 'series-x'
  state.config.launch.resolution = '3840x2160'
  state.config.launch.streamBudget = null
  state.config.launch.cardBudget = null
  state.config.launch.rt = hw && !hw.supportsRt ? 'off' : 'hardware'
  state.config.launch.lazyPipelines = false
  state.config.launch.perfOverlay = true
  state.config.launch.perfOverlayMode = 'full'
  await persistConfigNow()
  await saveSettingsBatch({
    upscaler,
    upscaler_mode: upscalerMode,
    texture_detail: 'default',
    draw_scale: 'default',
    traffic_density: 'default',
    crowd_density: 'default',
    frame_generation: 'off',
    frame_rate: '60',
    ray_reconstruction: 'default',
  })
  return { backedUp }
}

async function ensurePresentmonInstalled(): Promise<boolean> {
  if (!state.config) return false
  const already =
    Boolean(state.benchmarkStatus?.presentmonInstalled) ||
    state.runtimes.some((r) => r.id === 'presentmon' && r.status === 'Verified')
  if (already) return true
  if (state.downloadingRuntime) {
    showToast(
      getLang(state) === 'en'
        ? 'Wait for the active runtime download to finish first.'
        : 'Aguarde o download de runtime atual terminar primeiro.',
      true,
    )
    return false
  }
  state.downloadingRuntime = 'presentmon'
  state.cancellingRuntime = false
  state.runtimeProgress['presentmon'] = {
    id: 'presentmon',
    message: getLang(state) === 'en' ? 'Downloading Intel PresentMon 2.6.1...' : 'Baixando Intel PresentMon 2.6.1...',
    bytes: 0,
    total: null,
  }
  render()
  try {
    state.runtimes = await invoke<RuntimePackage[]>('install_runtimes', {
      larpExe: state.config.paths.larpExe,
      id: 'presentmon',
    })
    await refreshBenchmarkStatus()
    return true
  } catch (err) {
    showToast(String(err), true)
    await refreshRuntimes()
    return false
  } finally {
    state.downloadingRuntime = null
    state.cancellingRuntime = false
    delete state.runtimeProgress['presentmon']
    render()
  }
}

async function refreshMods(silent = false): Promise<void> {
  if (!state.config) return
  try {
    state.mods = await invoke<ModsPayload>('list_mods', { config: state.config })
  } catch (err) {
    if (!silent) showToast(tr(`Erro ao listar mods: ${err}`, `Failed to list mods: ${err}`), true)
  }
  if (silent) scheduleRender()
  else render()
}

async function refreshBindings(): Promise<void> {
  if (!state.config) return
  try {
    state.bindings = await invoke<BindingsPayload>('load_bindings', {
      bindingsPath: state.config.paths.bindings,
      gameDir: state.config.paths.gameDir,
    })
  } catch (err) {
    showToast(tr(`Erro ao ler bindings.ini: ${err}`, `Failed to read bindings.ini: ${err}`), true)
  }
  render()
}

async function refreshSaves(extra?: string): Promise<void> {
  if (!state.config) return
  try {
    state.saveSlots = await invoke<SaveSlotsPayload>('list_save_slots', {
      dataDir: state.config.paths.dataDir,
    })
    state.importableSaves = await invoke<SaveSource[]>('find_saves', {
      dataDir: state.config.paths.dataDir,
      extra: extra ?? null,
    })
  } catch (err) {
    showToast(tr(`Erro ao listar saves: ${err}`, `Failed to list saves: ${err}`), true)
  }
  render()
}

async function checkUpdates(silent = false): Promise<void> {
  if (!state.config || state.checkingUpdate) return
  const hadUpdate = Boolean(state.updateInfo?.updateAvailable)
  state.checkingUpdate = true
  state.updateCheckError = null
  if (!silent) render()
  try {
    state.updateInfo = await invoke<UpdateInfo>('check_update', {
      gitUrl: state.config.community.gitUrl,
      includePrereleases: Boolean(state.config.launch.includePrereleases),
    })
    state.updateCheckError = null
  } catch (err) {
    state.updateCheckError = String(err)
    if (!silent) {
      showToast(tr(`Falha ao verificar atualizações: ${err}`, `Failed to check for updates: ${err}`), true)
    }
  } finally {
    state.checkingUpdate = false
    if (!hadUpdate && state.updateInfo?.updateAvailable && state.tab === 'shaders') {
      triggerFluidUpdateReveal()
    } else {
      if (state.updateInfo?.updateAvailable && hadUpdate) {
        state.updateBannerRevealed = true
      } else if (!state.updateInfo?.updateAvailable) {
        state.updateBannerRevealed = false
      }
      if (silent) scheduleRender()
      else render()
    }
  }
}

async function applyPcFix(checkId: string): Promise<void> {
  if (!state.config || state.applyingPcFixId) return
  if (checkId === 'driver') {
    await invoke('open_link', { name: 'nvidia-driver' }).catch(() => {})
    return
  }
  if (checkId === 'preset') {
    state.config.launch.console = 'series-s'
    await persistConfigNow()
    const vram = state.hardware?.vramBytes ?? 0
    if (vram > 0 && vram < 5 * 1073741824) {
      await saveSetting('texture_detail', '2 levels down')
      if (state.settings['texture_detail'] !== '2 levels down') return
    } else if (vram >= 5 * 1073741824 && vram < 7 * 1073741824) {
      await saveSetting('texture_detail', '1 level down')
      if (state.settings['texture_detail'] !== '1 level down') return
    }
    showToast(tr('Perfil ajustado para Series S conforme recomendado para sua VRAM.', 'Profile adjusted to Series S as recommended for your VRAM.'))
    await refreshPcChecks()
    return
  }
  state.applyingPcFixId = checkId
  render()
  try {
    const msg = await invoke<string>('pc_fix', { config: state.config, id: checkId })
    showToast(msg)
    await refreshPcChecks()
  } catch (err) {
    showToast(String(err), true)
  } finally {
    state.applyingPcFixId = null
    render()
  }
}

async function handleClick(el: HTMLElement): Promise<void> {
  const action = el.dataset.action
  if (!action || !state.config) return
  const value = el.dataset.value ?? ''
  const id = el.dataset.id ?? ''
  const key = el.dataset.key ?? ''

  switch (action) {
    case 'win-min':
      await appWindow.minimize()
      return
    case 'win-max':
      await appWindow.toggleMaximize()
      return
    case 'win-close':
      await appWindow.close()
      return
    case 'toggle-console':
      state.consoleOpen = !state.consoleOpen
      if (state.consoleOpen) state.consoleUnread = 0
      render()
      return
    case 'console-filter':
      state.consoleFilter = value as LogFilter
      render()
      return
    case 'copy-logs':
      try {
        const text = state.logs.map((l) => `${l.timestamp} [${l.source}] ${l.text}`).join('\n')
        await navigator.clipboard.writeText(text)
        showToast(tr('Logs copiados para a área de transferência.', 'Logs copied to clipboard.'))
      } catch {
        showToast(tr('Não foi possível copiar os logs.', 'Could not copy logs.'), true)
      }
      return
    case 'clear-logs':
      state.logs = []
      state.consoleUnread = 0
      render()
      return
    case 'open-logs':
      await invoke('open_logs').catch((e) => showToast(String(e), true))
      return

    case 'tab':
      state.tab = value as Tab
      if (state.tab === 'shaders' && state.updateInfo?.updateAvailable) {
        triggerFluidUpdateReveal()
      } else {
        render()
      }
      if (state.tab === 'shaders') void refreshShaderCacheQuick()
      if (state.tab === 'controls') void refreshBindings()
      if (state.tab === 'mods') {
        void refreshMods().then(() => {
          if (!modsUpdatesAutoChecked && state.mods?.curated.some((m) => m.installed)) {
            modsUpdatesAutoChecked = true
            void checkModsUpdates(true)
          }
        })
      }
      if (state.tab === 'benchmarks') {
        void refreshBenchmarkStatus(false)
        void refreshConfigSnapshot()
      }
      if (state.tab === 'setup') {
        void refreshPcChecks()
        void refreshRuntimes()
      }
      if (state.tab === 'saves') {
        void refreshSaves()
      }
      return
    case 'goto-runtimes':
      state.tab = 'setup'
      state.setupSub = 'runtimes'
      render()
      void refreshRuntimes()
      return
    case 'goto-remono-opts':
      state.tab = 'settings'
      state.settingsSub = 'otimizacoes'
      render()
      return
    case 'setup-sub':
      state.setupSub = value as SetupSubTab
      render()
      return
    case 'settings-sub':
      state.settingsSub = value as SettingsSubTab
      render()
      return

    case 'open-fluxer':
      await invoke('open_link', { name: 'fluxer' }).catch((e) => showToast(String(e), true))
      return
    case 'open-git':
      await invoke('open_custom_url', { url: state.config.community.gitUrl }).catch((e) =>
        showToast(String(e), true),
      )
      return
    case 'open-url':
      await invoke('open_custom_url', { url: value }).catch((e) => showToast(String(e), true))
      return

    case 'toggle-welcome-deps':
      state.welcomeAutoInstallDeps = !state.welcomeAutoInstallDeps
      render()
      return
    case 'finish-welcome': {
      const essentialIds = essentialRuntimeIdsForGpu(state.hardware?.gpu ?? '')
      const missingIds = state.runtimes
        .filter((r) => essentialIds.includes(r.id) && r.status !== 'Verified')
        .map((r) => r.id)
      if (state.welcomeAutoInstallDeps && missingIds.length > 0 && state.config.paths.larpExe) {
        state.welcomeInstalling = true
        state.downloadingRuntime = missingIds[0]
        const first = state.runtimes.find(r => r.id === missingIds[0])!
        state.runtimeProgress = currentRuntime({ id: first.id, message: `Connecting: ${first.title}`, bytes: 0, total: null })
        state.cancellingRuntime = false
        render()
        try {
          state.runtimes = await invoke<RuntimePackage[]>('install_runtime_list', {
            larpExe: state.config.paths.larpExe,
            ids: missingIds,
          })
          showToast(getLang(state) === 'en' ? 'Essential runtimes installed and verified (SHA-256).' : 'Dependências essenciais instaladas e verificadas (SHA-256)!')
        } catch (err) {
          const msg = String(err)
          runtimeError(msg)
          await refreshRuntimes()
        }
        state.welcomeInstalling = false
        state.downloadingRuntime = null
        state.cancellingRuntime = false
        state.runtimeProgress = {}
      }
      state.config.launch.firstBootDone = true
      // On a clean install with no user graphics overrides yet, apply Auto-Hardware
      // immediately so the game never boots at 30 FPS console default / DLSS 100%.
      if (!state.settings['frame_rate'] && !state.settings['upscaler']) {
        const lang = getLang(state)
        const activeEngine = resolveActiveEngineForAuto(state)
        const plan = computeRecommendedPresetPlan(state.hardware, lang, false, activeEngine)
        Object.assign(state.config.launch, plan.launch)
        await saveSettingsBatch(plan.settings)
      }
      await persistConfigNow()
      if (!state.shaderCache) {
        await refreshShaderCache()
      }
      if (state.shaderCache && !state.shaderCache.hasMinimumShaders) {
        state.tab = 'shaders'
        render()
        showToast(
          state.config.paths.gameDir
            ? tr('Passo obrigatório: clique em "Compilar" no topo para preparar os shaders antes de jogar.', 'Required step: click "Compile" at the top to prepare shaders before playing.')
            : tr('Selecione a pasta do jogo no topo e depois clique em "Compilar" para preparar os shaders.', 'Select your game folder at the top and then click "Compile" to prepare shaders.'),
        )
      } else {
        render()
        showToast(tr('Configuração inicial concluída!', 'Initial setup complete!'))
      }
      return
    }

    case 'launch-console': {
      const lang = getLang(state)
      const prevProfile = effectiveConsoleProfile(state)
      const BACKUP_KEY = 'remono_ps5_pro_backup_v1'
      if (value === 'ps5-pro') {
        if (prevProfile !== 'ps5-pro') {
          const backup: Record<string, string | null> = {}
          for (const k of [...Object.keys(PS5_PRO_SETTINGS), 'ray_reconstruction', 'reflex']) {
            backup[k] = state.settings[k] ?? null
          }
          try {
            localStorage.setItem(BACKUP_KEY, JSON.stringify(backup))
          } catch {
            // Ignore storage quota errors
          }
        }
        state.config.launch.console = 'series-x'
        await persistConfigNow()
        const hw = state.hardware
        const vramGb = hw?.vramBytes ? hw.vramBytes / 1073741824 : 12
        const nvidiaRt = Boolean((hw ? hw.supportsDlss && hw.supportsRt : false) && state.config.launch.rt !== 'off')
        const patch: Record<string, string> = { ...PS5_PRO_SETTINGS }
        if (nvidiaRt) {
          patch.ray_reconstruction = 'on'
          patch.reflex = vramGb >= 11.5 ? 'boost' : 'on'
        }
        await saveSettingsBatch(patch)
        showToast(
          lang === 'en'
            ? 'PS5 Pro preset applied (Series X base + 48 Ultra/High keys · +~1.05 GB VRAM).'
            : 'Perfil PS5 Pro aplicado (base Series X + 48 ajustes Ultra/High · +~1,05 GB VRAM).',
        )
        render()
        return
      }
      state.config.launch.console = value === 'series-s' ? 'series-s' : 'series-x'
      if (prevProfile === 'ps5-pro') {
        let restore: Record<string, string> = Object.fromEntries(
          Object.keys(PS5_PRO_SETTINGS).map((k) => [k, 'default']),
        )
        try {
          const raw = localStorage.getItem(BACKUP_KEY)
          if (raw) {
            const parsed = JSON.parse(raw) as Record<string, string | null>
            restore = Object.fromEntries(
              Object.entries(parsed).map(([k, v]) => [k, v == null ? 'default' : v]),
            )
          }
          localStorage.removeItem(BACKUP_KEY)
        } catch {
          // Fallback to default reset
        }
        await persistConfigNow()
        await saveSettingsBatch(restore)
        showToast(
          lang === 'en'
            ? `Switched to ${value === 'series-s' ? 'Xbox Series S' : 'Xbox Series X'} (restored pre-PS5 Pro settings).`
            : `Alterado para ${value === 'series-s' ? 'Xbox Series S' : 'Xbox Series X'} (ajustes anteriores ao PS5 Pro restaurados).`,
        )
        render()
        return
      }
      scheduleSaveConfig()
      render()
      return
    }
    case 'launch-preload':
      state.config.launch.preloadNoDepth = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-shader-warm-profile':
      state.config.launch.shaderWarmProfile = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-priority':
      state.config.launch.processPriority = value
      state.config.launch.highPriority = value === 'high'
      scheduleSaveConfig()
      render()
      return
    case 'launch-frame-latency':
      state.config.launch.frameLatency = value === '2' ? 2 : 1
      scheduleSaveConfig()
      render()
      return
    case 'launch-ps-driver':
      state.config.launch.psDriverMode = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-ds-triggers':
      state.config.launch.dsTriggersMode = value
      state.config.launch.dsTriggers = value !== 'off'
      scheduleSaveConfig()
      render()
      return
    case 'launch-ds-strength':
      state.config.launch.dsTriggerStrength = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-ds-rumble':
      state.config.launch.dsTriggerRumble = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-ds-haptics':
      state.config.launch.dsHapticsMode = value
      state.config.launch.dsHaptics = value !== 'off'
      scheduleSaveConfig()
      render()
      return
    case 'launch-ds-touchpad':
      state.config.launch.dsTouchpad = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-perf-mode':
      state.config.launch.perfOverlayMode = value
      state.config.launch.perfOverlay = value !== 'off'
      scheduleSaveConfig()
      render()
      return
    case 'launch-perf-corner':
      state.config.launch.perfOverlayCorner = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-perf-mem-unit':
      state.config.launch.perfMemUnit = value === 'mb' ? 'mb' : 'gb'
      scheduleSaveConfig()
      render()
      return
    case 'launch-perf-graph-style':
      state.config.launch.perfGraphStyle = value === 'sparkline' ? 'sparkline' : 'equalizer'
      scheduleSaveConfig()
      render()
      return
    case 'launch-hotkey-modifier':
      state.config.launch.hotkeyModifier = value === 'shift' || value === 'insert' ? value : 'none'
      scheduleSaveConfig()
      render()
      return
    case 'goto-hotkey-modifier': {
      state.tab = 'settings'
      state.settingsSub = 'desempenho'
      state.highlightKey = 'hotkeyModifier'
      render()
      window.requestAnimationFrame(() => {
        const target = root.querySelector<HTMLElement>('[data-setting-key="hotkeyModifier"]')
        target?.scrollIntoView({ behavior: 'smooth', block: 'center' })
      })
      window.setTimeout(() => {
        if (state.highlightKey === 'hotkeyModifier') {
          state.highlightKey = null
          root.querySelectorAll('.spotlight-hit').forEach((n) => n.classList.remove('spotlight-hit'))
        }
      }, 2600)
      return
    }
    case 'launch-rebar-direct':
      state.config.launch.rebarDirectMode = value === 'on' || value === 'off' ? value : 'auto'
      scheduleSaveConfig()
      render()
      return
    case 'toggle-remono-opt': {
      const overrides = (state.config.launch.remonoOptOverrides ??= {})
      const currentlyOn = overrides[key] !== false
      if (currentlyOn) {
        overrides[key] = false
      } else {
        delete overrides[key]
      }
      scheduleSaveConfig()
      render()
      return
    }
    case 'reset-remono-opts':
      state.config.launch.rebarDirectMode = 'auto'
      state.config.launch.remonoOptOverrides = {}
      scheduleSaveConfig()
      showToast(
        state.config.launch.language?.toLowerCase().startsWith('en')
          ? 'reMono Optimizations restored to defaults (ReBAR Auto + 22/22 active).'
          : 'reMono Otimizações restauradas para o padrão (ReBAR Auto + 22/22 ativas).',
      )
      render()
      return
    case 'launch-rt':
      state.config.launch.rt = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-rr-toksvig':
      state.config.launch.rrToksvig = value === 'off' || value === '0.5' ? value : '1.0'
      scheduleSaveConfig()
      render()
      return
    case 'launch-vrs-mode':
      state.config.launch.vrsMode = value === 'foveated' || value === 'off' ? value : 'auto'
      scheduleSaveConfig()
      render()
      return
    case 'reset-fidelity-quick': {
      await saveSettingsBatch({
        reflection_quality: 'default',
        mirror_quality: 'default',
        directional_shadow_quality: 'default',
        local_shadow_quality: 'default',
        global_illumination_quality: 'default',
        rt_directional_shadows: 'default',
      })
      showToast(
        getLang(state) === 'en'
          ? 'Reflections, shadows, and lighting restored to Console Default.'
          : 'Reflexos, sombras e iluminação restaurados para o Padrão Console.',
      )
      return
    }
    case 'apply-rt-preset': {
      if (state.hardware && !state.hardware.supportsRt && value !== 'off') {
        showToast(
          getLang(state) === 'en'
            ? 'Hardware Ray Tracing is not supported on this GPU (DXR < 1.1). Keeping SM 6.6 Non-RT mode active.'
            : 'Ray Tracing em hardware não é suportado nesta GPU (DXR < 1.1). Mantendo o modo SM 6.6 sem RT ativo.',
          true,
        )
        return
      }
      if (value === 'off') {
        state.config.launch.rt = 'off'
        await persistConfigNow()
        showToast(tr('Ray Tracing DESATIVADO (RT OFF · Máximo FPS). Interiores e iluminação global ficarão mais escuros.', 'Ray Tracing DISABLED (RT OFF · Max FPS). Interiors and global illumination will be darker.'))
      } else if (value === 'light') {
        state.config.launch.rt = 'hardware'
        await persistConfigNow()
        await saveSettingsBatch({
          ray_reconstruction: 'off',
          bvh_quality: 'low',
          rt_directional_shadows: 'low',
          rt_local_shadows: 'low',
          rt_dynamic_shadows: 'off',
          rt_lod_light_shadows: 'off',
          global_illumination_quality: 'low',
        })
        showToast(tr('Ray Tracing LEVE (Performance) aplicado — mantém iluminação global DXR com menor custo na GPU.', 'LIGHT Ray Tracing (Performance) applied — keeps DXR global illumination at lower GPU cost.'))
      } else if (value === 'rr') {
        state.config.launch.rt = 'hardware'
        await persistConfigNow()
        const isPs5Pro = effectiveConsoleProfile(state) === 'ps5-pro'
        await saveSettingsBatch({
          ray_reconstruction: 'on',
          bvh_quality: isPs5Pro ? PS5_PRO_SETTINGS['bvh_quality'] : 'default',
          rt_directional_shadows: isPs5Pro ? PS5_PRO_SETTINGS['rt_directional_shadows'] : 'default',
          rt_local_shadows: 'default',
          rt_dynamic_shadows: isPs5Pro ? PS5_PRO_SETTINGS['rt_dynamic_shadows'] : 'default',
          rt_lod_light_shadows: isPs5Pro ? PS5_PRO_SETTINGS['rt_lod_light_shadows'] : 'default',
          global_illumination_quality: isPs5Pro ? PS5_PRO_SETTINGS['global_illumination_quality'] : 'default',
        })
        const rrOk = state.runtimes.find((r) => r.id === 'dlss-rr')?.status === 'Verified'
        showToast(
          rrOk
            ? isPs5Pro
              ? tr('Ray Tracing PS5 Pro + DLSS Ray Reconstruction aplicado!', 'PS5 Pro Ray Tracing + DLSS Ray Reconstruction applied!')
              : tr('Ray Tracing Console + DLSS Ray Reconstruction aplicado!', 'Console Ray Tracing + DLSS Ray Reconstruction applied!')
            : tr('Ray Tracing + Ray Reconstruction ativado (instale NVIDIA DLSS Ray Reconstruction em PC Setup → Runtimes).', 'Ray Tracing + Ray Reconstruction enabled (install NVIDIA DLSS Ray Reconstruction in PC Setup → Runtimes).'),
        )
      } else {
        state.config.launch.rt = 'hardware'
        await persistConfigNow()
        const isPs5Pro = effectiveConsoleProfile(state) === 'ps5-pro'
        await saveSettingsBatch({
          ray_reconstruction: 'default',
          bvh_quality: isPs5Pro ? PS5_PRO_SETTINGS['bvh_quality'] : 'default',
          rt_directional_shadows: isPs5Pro ? PS5_PRO_SETTINGS['rt_directional_shadows'] : 'default',
          rt_local_shadows: 'default',
          rt_dynamic_shadows: isPs5Pro ? PS5_PRO_SETTINGS['rt_dynamic_shadows'] : 'default',
          rt_lod_light_shadows: isPs5Pro ? PS5_PRO_SETTINGS['rt_lod_light_shadows'] : 'default',
          global_illumination_quality: isPs5Pro ? PS5_PRO_SETTINGS['global_illumination_quality'] : 'default',
        })
        showToast(
          isPs5Pro
            ? tr('Ray Tracing PADRÃO (PS5 Pro) aplicado!', 'DEFAULT Ray Tracing (PS5 Pro) applied!')
            : tr('Ray Tracing PADRÃO (Console · Recomendado) aplicado!', 'DEFAULT Ray Tracing (Console · Recommended) applied!'),
        )
      }
      render()
      return
    }
    case 'launch-lang':
      state.config.launch.language = value
      scheduleSaveConfig()
      render()
      return
    case 'launch-ui-mode':
      state.config.launch.uiMode = value === 'advanced' ? 'advanced' : 'simple'
      scheduleSaveConfig()
      render()
      return
    case 'open-save-profile': {
      const slot = Number(value)
      if (!Number.isInteger(slot) || slot < 1 || slot > 5) return
      const existing = state.customProfiles[slot - 1]
      state.savingProfileSlot = slot
      state.profileNameDraft =
        existing?.name ?? (getLang(state) === 'en' ? `Profile ${slot}` : `Perfil ${slot}`)
      render()
      requestAnimationFrame(() => {
        const inp = document.getElementById('profile-name-input') as HTMLInputElement | null
        inp?.focus()
        inp?.select()
      })
      return
    }
    case 'cancel-save-profile':
      state.savingProfileSlot = null
      state.profileNameDraft = ''
      render()
      return
    case 'commit-save-profile': {
      const slot = Number(value)
      if (!Number.isInteger(slot) || slot < 1 || slot > 5) return
      const lang = getLang(state)
      const name = state.profileNameDraft.trim() || (lang === 'en' ? `Profile ${slot}` : `Perfil ${slot}`)
      try {
        await persistConfigNow()
        state.customProfiles = await invoke<(CustomProfileInfo | null)[]>('save_custom_profile', {
          slot,
          name,
          config: state.config,
          settings: state.settings,
        })
        state.activeCustomProfileSlot = slot
        state.savingProfileSlot = null
        state.profileNameDraft = ''
        showToast(
          lang === 'en'
            ? `Saved "${name}" to Quick-Save Slot ${slot}!`
            : `Perfil "${name}" salvo no Slot ${slot}!`,
        )
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'load-custom-profile': {
      const slot = Number(value)
      if (!Number.isInteger(slot) || slot < 1 || slot > 5) return
      const lang = getLang(state)
      try {
        const res = await invoke<LoadedCustomProfile>('load_custom_profile', {
          slot,
          config: state.config,
        })
        state.config = res.config
        state.settings = res.settings
        state.shaderTier = normalizeShaderTier(res.config.launch.shaderTier)
        state.activeCustomProfileSlot = slot
        state.savingProfileSlot = null
        state.lastSettingsMtime = await invoke<number>('settings_mtime', {
          dataDir: state.config.paths.dataDir,
        }).catch(() => state.lastSettingsMtime)
        if (res.report && res.report.issues.length > 0) {
          state.profileCompatReport = { context: 'load', report: res.report }
        }
        showToast(
          lang === 'en'
            ? `Loaded "${res.profile.name}" (Slot ${slot})!`
            : `Perfil "${res.profile.name}" (Slot ${slot}) carregado!`,
        )
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'open-profiles-dir': {
      await invoke('open_profiles_dir').catch((e) => showToast(String(e), true))
      return
    }
    case 'open-import-code': {
      const slotNum = value ? Number(value) : NaN
      state.savingProfileSlot = null
      state.importingCodeOpen = true
      state.importingCodeSlot =
        Number.isInteger(slotNum) && slotNum >= 1 && slotNum <= 5 ? slotNum : null
      state.profileCodeDraft = ''
      render()
      requestAnimationFrame(() => {
        const inp = document.getElementById('profile-code-input') as HTMLInputElement | null
        inp?.focus()
      })
      return
    }
    case 'cancel-import-code': {
      state.importingCodeOpen = false
      state.importingCodeSlot = null
      state.profileCodeDraft = ''
      render()
      return
    }
    case 'paste-clipboard-code': {
      const lang = getLang(state)
      try {
        const clip = await navigator.clipboard.readText()
        if (clip && clip.trim()) {
          state.profileCodeDraft = clip.trim()
          render()
        } else {
          showToast(
            lang === 'en' ? 'Clipboard is empty — paste manually with Ctrl+V.' : 'Área de transferência vazia — cole com Ctrl+V.',
            true,
          )
        }
      } catch {
        showToast(
          lang === 'en' ? 'Click the box and press Ctrl+V to paste.' : 'Clique na caixa e pressione Ctrl+V para colar.',
          true,
        )
      }
      return
    }
    case 'commit-import-code': {
      const lang = getLang(state)
      const code = state.profileCodeDraft.trim()
      if (!code) {
        showToast(
          lang === 'en' ? 'Paste a REMONO:... code first.' : 'Cole um código REMONO:... primeiro.',
          true,
        )
        return
      }
      try {
        const preview = await invoke<ProfileImportPreview>('preview_custom_profile_code', {
          code,
          targetSlot: state.importingCodeSlot,
        })
        state.importingCodeOpen = false
        state.importingCodeSlot = null
        state.profileCodeDraft = ''
        state.pendingProfileImport = {
          preview,
          targetSlot: preview.suggestedSlot,
          mode: preview.suggestedSlot != null ? 'slot' : 'apply-only',
          applyNow: false,
          nameDraft: preview.profileName,
          step: 1,
          showAllSettings: false,
        }
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'export-profile-code': {
      const slot = Number(value)
      if (!Number.isInteger(slot) || slot < 1 || slot > 5) return
      const lang = getLang(state)
      try {
        const code = await invoke<string>('export_custom_profile_code', { slot })
        try {
          await navigator.clipboard.writeText(code)
        } catch {
          const ta = document.createElement('textarea')
          ta.value = code
          ta.style.position = 'fixed'
          ta.style.opacity = '0'
          document.body.appendChild(ta)
          ta.select()
          document.execCommand('copy')
          document.body.removeChild(ta)
        }
        showToast(
          lang === 'en'
            ? `Slot ${slot} share code copied! Paste in Discord/chat to share.`
            : `Código do Slot ${slot} copiado! Cole no Discord/chat para compartilhar.`,
        )
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'import-profile-json': {
      const slotNum = value ? Number(value) : NaN
      const targetSlot =
        Number.isInteger(slotNum) && slotNum >= 1 && slotNum <= 5 ? slotNum : null
      const picked = await openDialog({
        filters: [{ name: 'reMono Profile JSON', extensions: ['json'] }],
      })
      if (typeof picked !== 'string') return
      try {
        const preview = await invoke<ProfileImportPreview>('preview_custom_profile_json', {
          srcPath: picked,
          targetSlot,
        })
        state.pendingProfileImport = {
          preview,
          targetSlot: preview.suggestedSlot,
          mode: preview.suggestedSlot != null ? 'slot' : 'apply-only',
          applyNow: false,
          nameDraft: preview.profileName,
          step: 1,
          showAllSettings: false,
        }
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'select-import-slot': {
      const slotNum = Number(value)
      if (!state.pendingProfileImport || !Number.isInteger(slotNum) || slotNum < 1 || slotNum > 5) return
      state.pendingProfileImport.mode = 'slot'
      state.pendingProfileImport.targetSlot = slotNum
      state.pendingProfileImport.step = 1
      render()
      return
    }
    case 'select-import-apply-only': {
      if (!state.pendingProfileImport) return
      state.pendingProfileImport.mode = 'apply-only'
      state.pendingProfileImport.targetSlot = null
      state.pendingProfileImport.step = 1
      render()
      return
    }
    case 'toggle-import-apply-now': {
      if (!state.pendingProfileImport) return
      state.pendingProfileImport.applyNow = !state.pendingProfileImport.applyNow
      render()
      return
    }
    case 'toggle-import-all-settings': {
      if (!state.pendingProfileImport) return
      state.pendingProfileImport.showAllSettings = !state.pendingProfileImport.showAllSettings
      render()
      return
    }
    case 'advance-profile-import': {
      if (!state.pendingProfileImport) return
      if (state.pendingProfileImport.mode === 'slot' && state.pendingProfileImport.targetSlot == null) return
      state.pendingProfileImport.step = 2
      render()
      return
    }
    case 'back-profile-import': {
      if (!state.pendingProfileImport) return
      state.pendingProfileImport.step = 1
      render()
      return
    }
    case 'cancel-profile-import': {
      state.pendingProfileImport = null
      render()
      return
    }
    case 'confirm-profile-import': {
      const imp = state.pendingProfileImport
      if (!imp || !state.config) return
      const lang = getLang(state)
      const finalName = (imp.nameDraft.trim() || imp.preview.profileName || 'Imported Profile').slice(0, 32)
      const targetSlot = imp.mode === 'slot' ? imp.targetSlot : null
      const applyNow = imp.mode === 'apply-only' || imp.applyNow
      try {
        const res = await invoke<CommittedImportProfile>('commit_imported_profile', {
          name: finalName,
          launch: imp.preview.launch,
          settingsMap: imp.preview.settings,
          targetSlot,
          applyNow,
          config: state.config,
        })
        state.customProfiles = res.customProfiles
        if (res.snapshot) state.configSnapshot = res.snapshot
        if (res.applied && res.config && res.settings) {
          state.config = res.config
          state.settings = res.settings
          state.activeCustomProfileSlot = res.savedSlot
        }
        state.pendingProfileImport = null
        showToast(
          res.savedSlot != null
            ? res.applied
              ? lang === 'en'
                ? `Imported "${finalName}" into Slot ${res.savedSlot} and applied!`
                : `Perfil "${finalName}" importado no Slot ${res.savedSlot} e aplicado!`
              : lang === 'en'
                ? `Imported "${finalName}" into Slot ${res.savedSlot}.`
                : `Perfil "${finalName}" importado no Slot ${res.savedSlot}.`
            : lang === 'en'
              ? `Applied "${finalName}" directly (your previous config was backed up).`
              : `Perfil "${finalName}" aplicado direto (backup automático da config anterior salvo).`,
        )
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'close-profile-compat-modal': {
      state.profileCompatReport = null
      render()
      return
    }
    case 'export-profile-json': {
      const slot = Number(value)
      if (!Number.isInteger(slot) || slot < 1 || slot > 5) return
      const lang = getLang(state)
      const dst = await saveDialog({
        defaultPath: `slot-${slot}.json`,
        filters: [{ name: 'reMono Profile JSON', extensions: ['json'] }],
      })
      if (!dst) return
      try {
        await invoke('export_custom_profile_json', { slot, dstPath: dst })
        showToast(lang === 'en' ? `Slot ${slot} exported to JSON.` : `Slot ${slot} exportado para JSON.`)
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'delete-custom-profile': {
      const slot = Number(value)
      if (!Number.isInteger(slot) || slot < 1 || slot > 5) return
      const info = state.customProfiles[slot - 1]
      const lang = getLang(state)
      state.pendingDeleteConfirm = {
        kind: 'custom-profile',
        id: String(slot),
        slot,
        title: info ? `Slot ${slot}: ${info.name}` : `Slot ${slot}`,
        detail: info
          ? `${info.ps5Pro ? 'PS5 Pro' : info.console} · ${info.resolution} · ${info.rt} · ${info.fg}`
          : lang === 'en'
            ? 'Custom profile slot'
            : 'Slot de perfil personalizado',
        step: 1,
      }
      render()
      return
    }
    case 'cancel-delete-confirm': {
      state.pendingDeleteConfirm = null
      render()
      return
    }
    case 'advance-delete-confirm': {
      const pending = state.pendingDeleteConfirm
      if (!pending) return
      if (pending.step === 1) {
        state.pendingDeleteConfirm = { ...pending, step: 2 }
        render()
        return
      }
      state.pendingDeleteConfirm = null
      const lang = getLang(state)
      try {
        if (pending.kind === 'custom-profile' && pending.slot != null) {
          state.customProfiles = await invoke<(CustomProfileInfo | null)[]>('delete_custom_profile', {
            slot: pending.slot,
          })
          if (state.activeCustomProfileSlot === pending.slot) state.activeCustomProfileSlot = null
          if (state.savingProfileSlot === pending.slot) state.savingProfileSlot = null
          showToast(lang === 'en' ? `Slot ${pending.slot} cleared.` : `Slot ${pending.slot} limpo.`)
        } else if (pending.kind === 'save-slot') {
          state.saveSlots = await invoke<SaveSlotsPayload>('delete_save_slot', {
            dataDir: state.config.paths.dataDir,
            name: pending.id,
          })
          showToast(lang === 'en' ? `Save slot "${pending.id}" deleted.` : `Slot de save "${pending.id}" excluído.`)
        }
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'open-preset-preview':
      state.presetPreviewFg = false
      state.showPresetPreviewModal = true
      render()
      return
    case 'toggle-preset-preview-fg':
      state.presetPreviewFg = !state.presetPreviewFg
      render()
      return
    case 'confirm-apply-recommended': {
      state.showPresetPreviewModal = false
      const lang = getLang(state)
      const prevEngineMode = state.config.launch.engineMode || 'auto'
      state.config.launch.engineMode = 'auto'
      const plan = computeRecommendedPresetPlan(
        state.hardware,
        lang,
        state.presetPreviewFg,
        resolveActiveEngineForAuto(state),
      )
      try {
        state.configSnapshot = await invoke<ConfigSnapshotInfo>('save_config_snapshot', {
          config: state.config,
          settings: state.settings,
          reason: 'auto-pre-recommended',
        })
      } catch {
        // non-fatal
      }
      state.config.launch.console = plan.launch.console
      state.config.launch.resolution = plan.launch.resolution
      state.config.launch.preloadNoDepth = plan.launch.preloadNoDepth
      state.config.launch.rebarDirectMode = plan.launch.rebarDirectMode
      state.config.launch.rt = plan.launch.rt
      state.config.launch.rrToksvig = '1.0'
      state.config.launch.streamBudget = plan.launch.streamBudget
      state.config.launch.cardBudget = plan.launch.cardBudget
      state.config.launch.lazyPipelines = plan.launch.lazyPipelines
      state.config.launch.lowVramFg = plan.launch.lowVramFg
      state.config.launch.subrenderWorkers = 0
      state.config.launch.frameLatency = plan.launch.frameLatency
      // Reset manual/experimental overrides so old settings never leak into Auto-Hardware
      state.config.launch.dlssPreset = 'default'
      state.config.launch.dlssInt8 = 'off'
      state.config.launch.mipBias = null
      state.config.launch.ramTargetMb = null
      state.config.launch.forceMeshEmulation = false
      state.config.launch.meshRingMb = null
      state.config.launch.oneQueue = true
      state.config.launch.heapScatter = true
      state.config.launch.sendAsPrepared = true
      state.config.launch.asyncCompute = true
      state.config.launch.audioAsync = true
      state.config.launch.vsync = false
      state.config.launch.allowTearing = true
      state.config.launch.diagnosticCapture = false
      state.config.launch.useAnrOptiscaler = false
      state.config.launch.remonoOptOverrides = {}
      await persistConfigNow()
      const savedOk = await saveSettingsBatch(plan.settings)
      if (prevEngineMode !== 'auto') {
        await refreshEngineInventory()
        await refreshShaderCacheQuick()
      }
      if (savedOk) showToast(plan.toastMsg)
      render()
      return
    }
    case 'apply-preset': {
      const hw = state.hardware
      const vramGb = hw?.vramBytes ? hw.vramBytes / 1073741824 : 12
      const gpuLower = (hw?.gpu ?? '').toLowerCase()
      const isNvidia = gpuLower.includes('nvidia') || gpuLower.includes('geforce') || gpuLower.includes('rtx')
      const isIntel = gpuLower.includes('intel') && !isNvidia && !gpuLower.includes('radeon') && !gpuLower.includes('amd')
      const supportsDlss = hw ? hw.supportsDlss : gpuLower.includes('rtx')
      const supportsRt = hw ? hw.supportsRt : true
      const upscaler = supportsDlss ? 'dlss' : isIntel ? 'xess' : 'fsr'
      const defaultUpMode = isIntel ? 'ultra quality' : 'quality'
      const dw = hw?.desktopWidth ?? 1920
      const dh = hw?.desktopHeight ?? 1080
      const lang = getLang(state)
      if (hw?.supportsMeshShaders === false && state.config.launch.engineMode === 'modern') {
        state.config.launch.engineMode = 'auto'
      }
      if (value === 'recommended') {
        state.presetPreviewFg = false
        state.showPresetPreviewModal = true
        render()
        return
      } else if (value === 'series-x') {
        state.config.launch.console = 'series-x'
        state.config.launch.resolution = 'default'
        state.config.launch.streamBudget = null
        state.config.launch.cardBudget = null
        state.config.launch.rt = supportsRt ? 'hardware' : 'off'
        state.config.launch.rrToksvig = '1.0'
        state.config.launch.rebarDirectMode = 'auto'
        state.config.launch.preloadNoDepth = hw?.recommendedPreload ?? 'auto'
        state.config.launch.lazyPipelines = false
        state.config.launch.lowVramFg = false
        state.config.launch.subrenderWorkers = 0
        state.config.launch.dlssPreset = 'default'
        state.config.launch.dlssInt8 = 'off'
        state.config.launch.forceMeshEmulation = false
        state.config.launch.remonoOptOverrides = {}
        const resetPs5Pro: Record<string, string> = {}
        for (const k of Object.keys(PS5_PRO_SETTINGS)) resetPs5Pro[k] = 'default'
        await persistConfigNow()
        await saveSettingsBatch({
          ...resetPs5Pro,
          upscaler,
          upscaler_mode: defaultUpMode,
          texture_detail: 'default',
          draw_scale: 'default',
          traffic_density: 'default',
          crowd_density: 'default',
          motion_blur: 'default',
          ...RESET_ENTRY_GPU_OPT_SETTINGS,
          frame_rate: '60',
          ray_reconstruction: 'off',
          neural_rendering: 'off',
          neural_rendering_scale: '100%',
          frame_warp: 'default',
        })
        showToast(
          lang === 'en'
            ? `Console 1:1 — Series X applied (Native ${dw}×${dh} · ${upscaler.toUpperCase()} ${defaultUpMode} · 60 FPS)!`
            : `Console 1:1 — Series X aplicado (Nativa ${dw}×${dh} · ${upscaler.toUpperCase()} ${defaultUpMode} · 60 FPS)!`,
        )
      } else if (value === 'max-fidelity') {
        const rrOk = state.runtimes.find((r) => r.id === 'dlss-rr')?.status === 'Verified'
        state.config.launch.console = 'series-x'
        state.config.launch.resolution = 'default'
        state.config.launch.streamBudget = null
        state.config.launch.cardBudget = null
        state.config.launch.rt = supportsRt ? 'hardware' : 'off'
        state.config.launch.rrToksvig = '1.0'
        state.config.launch.rebarDirectMode = 'auto'
        state.config.launch.preloadNoDepth = hw?.recommendedPreload ?? 'auto'
        state.config.launch.lazyPipelines = false
        state.config.launch.lowVramFg = false
        state.config.launch.subrenderWorkers = 0
        state.config.launch.dlssPreset = 'default'
        state.config.launch.dlssInt8 = 'off'
        state.config.launch.forceMeshEmulation = false
        state.config.launch.remonoOptOverrides = {}
        await persistConfigNow()
        await saveSettingsBatch({
          ...RESET_ENTRY_GPU_OPT_SETTINGS,
          ...PS5_PRO_SETTINGS,
          rt_local_shadows: 'default',
          upscaler,
          upscaler_mode: defaultUpMode,
          texture_detail: 'full',
          draw_scale: 'default',
          traffic_density: 'default',
          crowd_density: 'default',
          motion_blur: 'default',
          frame_rate: '60',
          reflex: isNvidia ? 'on' : 'default',
          ray_reconstruction: supportsRt && supportsDlss ? 'on' : 'off',
          neural_rendering: 'off',
          neural_rendering_scale: '100%',
          frame_warp: 'default',
        })
        const vramNote =
          vramGb < 11.5
            ? lang === 'en'
              ? ' (Note: <12 GB VRAM — lower Texture Detail if VRAM fills)'
              : ' (Aviso: <12 GB VRAM — reduza Detalhe das Texturas se a VRAM encher)'
            : ''
        const rrNote =
          supportsRt && supportsDlss && !rrOk
            ? lang === 'en'
              ? ' · Install DLSS Ray Recon in PC Setup → Runtimes'
              : ' · Instale DLSS Ray Recon em PC Setup → Runtimes'
            : ''
        showToast(
          lang === 'en'
            ? `Max Fidelity (PS5 Pro + RT${supportsRt && supportsDlss ? ' + Ray Recon + Toksvig 1.0' : ''}) applied!${rrNote}${vramNote}`
            : `Fidelidade Máxima (PS5 Pro + RT${supportsRt && supportsDlss ? ' + Ray Recon + Toksvig 1.0' : ''}) aplicado!${rrNote}${vramNote}`,
        )
      } else if (value === 'ref-4k') {
        const { backedUp } = await applyReference4kProfile()
        const msg =
          lang === 'en'
            ? backedUp
              ? 'Reference 4K Benchmark Mode applied! Your previous settings were saved — click "Restore My Config" anytime to go back.'
              : 'Reference 4K Benchmark Mode applied (Series X · 3840×2160 · RT ON · FG OFF · F9 Detailed)!'
            : backedUp
              ? 'Modo Benchmark 4K aplicado! Sua configuração anterior foi salva — clique em "Restaurar Minha Config" quando quiser voltar.'
              : 'Modo Benchmark 4K aplicado (Series X · 3840×2160 · RT ON · FG OFF · HUD F9 Detalhado)!'
        state.benchmarkNotice = { text: msg, tone: 'ok' }
        showToast(msg)
      } else if (value === 'series-s-fps') {
        const isEntry = classifyGpuComputeTier(hw) === 'entry'
        const is4Gb = vramGb < 5.5
        const isLegacy4Gb = is4Gb && hw?.supportsMeshShaders === false
        const ramGb = hw?.totalRamBytes ? hw.totalRamBytes / 1073741824 : 32
        const tightRamVram = ramGb <= 16.5 && vramGb < 6.5
        state.config.launch.console = 'series-s'
        state.config.launch.resolution = isEntry
          ? '1280x720'
          : dw < 1920 || dh < 1080
            ? 'default'
            : '1920x1080'
        state.config.launch.streamBudget = vramGb >= 10 ? 8000 : isEntry && !is4Gb ? 2800 : null
        state.config.launch.cardBudget = null
        state.config.launch.rebarDirectMode = 'auto'
        state.config.launch.preloadNoDepth = tightRamVram ? 'off' : vramGb < 9.5 ? 'drawn' : (hw?.recommendedPreload ?? 'auto')
        state.config.launch.rt = supportsRt ? state.config.launch.rt : 'off'
        state.config.launch.lazyPipelines = false
        state.config.launch.lowVramFg = false
        state.config.launch.subrenderWorkers = 0
        state.config.launch.frameLatency = isEntry ? 2 : 1
        state.config.launch.dlssPreset = 'default'
        state.config.launch.dlssInt8 = 'off'
        state.config.launch.forceMeshEmulation = false
        state.config.launch.remonoOptOverrides = {}
        const upMode = isLegacy4Gb ? 'performance' : defaultUpMode
        const fps = isEntry ? '30' : '60'
        await persistConfigNow()
        const gpuL = (hw?.gpu ?? '').toLowerCase()
        const isNv = gpuL.includes('nvidia') || gpuL.includes('geforce') || gpuL.includes('rtx') || gpuL.includes('gtx')
        await saveSettingsBatch({
          upscaler,
          upscaler_mode: upMode,
          texture_detail: isLegacy4Gb ? '2 levels down' : isEntry ? '1 level down' : 'default',
          draw_scale: isLegacy4Gb ? '50%' : is4Gb ? 'default' : isEntry ? '50%' : 'default',
          traffic_density: isLegacy4Gb ? '40%' : is4Gb ? '25%' : isEntry ? '40%' : 'default',
          crowd_density: isLegacy4Gb ? '40%' : is4Gb ? '25%' : isEntry ? '40%' : 'default',
          motion_blur: 'off',
          ...(isEntry ? ENTRY_GPU_OPT_SETTINGS : RESET_ENTRY_GPU_OPT_SETTINGS),
          water_reflection_ssr: 'off',
          frame_generator: supportsDlss ? 'dlss' : 'fsr',
          frame_rate: fps,
          reflex: isEntry ? 'off' : isNv ? 'on' : 'off',
          ray_reconstruction: 'off',
          neural_rendering: 'off',
          neural_rendering_scale: '100%',
          frame_warp: 'default',
        })
        const resTxt = state.config.launch.resolution === 'default' ? `${dw}×${dh}` : state.config.launch.resolution.replace('x', '×')
        showToast(
          lang === 'en'
            ? `Higher Smoothness — Series S applied (${resTxt} · ${upscaler.toUpperCase()} ${upMode} · ${fps} FPS)!`
            : `Mais Fluidez — Series S aplicado (${resTxt} · ${upscaler.toUpperCase()} ${upMode} · ${fps} FPS)!`,
        )
      }
      render()
      return
    }
    case 'copy-ai-prompt': {
      const lang = getLang(state)
      try {
        const prompt = await invoke<string>('build_ai_prompt', {
          config: state.config,
          settings: state.settings,
          lang,
        })
        await navigator.clipboard.writeText(prompt)
        const msg =
          lang === 'en'
            ? 'AI diagnostic prompt copied! Paste it into ChatGPT and attach the .zip from "Export Logs (.zip)".'
            : 'Prompt técnico copiado! Cole no ChatGPT e anexe o .zip gerado em "Exportar Logs (.zip)".'
        state.benchmarkNotice = { text: msg, tone: 'ok' }
        showToast(msg)
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'start-bind-capture': {
      const append = el.dataset.append === '1'
      if (state.capturingBind?.action === key && state.capturingBind.append === append) {
        state.capturingBind = null
      } else {
        state.capturingBind = { action: key, append }
      }
      render()
      return
    }
    case 'remove-bind-token': {
      if (!state.bindings) return
      const cur = state.bindings.bindings.keys[key] ?? []
      state.bindings.bindings.keys[key] = cur.filter((tok) => tok !== value)
      try {
        state.bindings = await invoke<BindingsPayload>('save_bindings', {
          bindingsPath: state.config.paths.bindings,
          gameDir: state.config.paths.gameDir,
          bindings: state.bindings.bindings,
        })
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'launch-toggle': {
      const launch = state.config.launch as unknown as Record<string, unknown>
      if (typeof launch[key] === 'boolean') {
        launch[key] = !launch[key]
        if (key === 'diagnosticCapture' && !state.config.launch.diagnosticCapture) {
          state.config.launch.diagnosticPresentmon = false
        }
        scheduleSaveConfig()
        render()
      }
      return
    }
    case 'record-reference-test': {
      if (state.benchmarkBusy) return
      const gameRunning = Boolean(state.processStatus?.active && state.processStatus.kind === 'play')
      if (!gameRunning && !ensureShadersReadyForPlay()) return
      state.benchmarkBusy = true
      render()
      try {
        const pmOk = await ensurePresentmonInstalled()
        if (!pmOk) return
        if (gameRunning) {
          const outCsv = await invoke<string>('start_benchmark_capture', {
            config: state.config,
            durationSecs: 65,
          })
          showToast(
            getLang(state) === 'en'
              ? `PresentMon 65s capture started (approve Admin/UAC) -> ${outCsv}`
              : `Captura PresentMon de 65s iniciada (aceite o UAC/Admin) -> ${outCsv}`,
          )
          window.setTimeout(() => {
            void refreshBenchmarkStatus()
          }, 70_000)
        } else {
          await applyReference4kProfile()
          state.showBenchmarkModal = false
          render()
          const oneShotConfig: Config = {
            ...state.config,
            launch: {
              ...state.config.launch,
              keepGameplayLogs: true,
              diagnosticCapture: true,
              diagnosticPresentmon: true,
            },
          }
          await invoke('start_process', {
            config: oneShotConfig,
            kind: 'play',
            changes: state.settings,
          })
          showToast(
            getLang(state) === 'en'
              ? 'Reference 4K Benchmark launched (one-shot PresentMon ETW recording). Play 60s+ and close for summary!'
              : 'Teste Benchmark 4K iniciado (gravação PresentMon ETW só nesta sessão). Jogue 60s+ e feche para ver o resumo!',
          )
        }
      } catch (err) {
        showToast(String(err), true)
      } finally {
        state.benchmarkBusy = false
        render()
      }
      return
    }
    case 'refresh-benchmark':
      await refreshBenchmarkStatus(true)
      return
    case 'open-benchmarks-folder':
      try {
        await invoke('open_benchmarks_folder', { config: state.config })
      } catch (err) {
        showToast(String(err), true)
      }
      return
    case 'toggle-presentmon': {
      const next = !state.config.launch.diagnosticPresentmon
      if (next) {
        const pmOk = await ensurePresentmonInstalled()
        if (!pmOk) return
        state.config.launch.diagnosticCapture = true
        state.config.launch.diagnosticPresentmon = true
        scheduleSaveConfig()
        render()
        showToast(
          getLang(state) === 'en'
            ? 'PresentMon ETW enabled: launching the game will request Admin (UAC) with ~1–2% CPU overhead.'
            : 'PresentMon ETW ativado: ao clicar em Jogar será solicitada permissão de Administrador (UAC), com impacto estimado de ~1–2% CPU.',
        )
      } else {
        state.config.launch.diagnosticPresentmon = false
        scheduleSaveConfig()
        render()
      }
      return
    }

    case 'setting-display_mode':
      await saveSetting('display_mode', value)
      return
    case 'setting-hdr':
      await saveSetting('hdr', value)
      return
    case 'setting-upscaler':
      await saveSetting('upscaler', value)
      return
    case 'setting-neural_rendering':
      await saveSetting('neural_rendering', value)
      return
    case 'setting-neural_rendering_scale':
      await saveSetting('neural_rendering_scale', value)
      return
    case 'setting-frame_generation': {
      const lang = getLang(state)
      const cap = fgCapInfo(state, lang)
      const valNum = parseInt(value, 10) || 0
      if (valNum > cap.maxMult) {
        const clamped = `${cap.maxMult}x`
        await saveSetting('frame_generation', clamped)
        showToast(
          lang === 'en'
            ? `${cap.reason ?? `Active generator maxes at ${cap.maxMult}×`}. For 3×–6×, select ANR (Exp.) next to it.`
            : `${cap.reason ?? `O gerador ativo limita a ${cap.maxMult}×`}. Para 3×–6×, selecione ANR (Exp.) ao lado.`,
        )
        return
      }
      await saveSetting('frame_generation', value)
      return
    }
    case 'setting-frame_generator': {
      const lang = getLang(state)
      if (value === 'anr') {
        state.config.launch.useAnrOptiscaler = true
        await persistConfigNow()
        const verified = state.runtimes.some((r) => r.id === 'anr-optiscaler' && r.status === 'Verified')
        const isRtx50 = /\brtx\s*50\d{2}\b/i.test(state.hardware?.gpu ?? '')
        if (!verified) {
          showToast(
            lang === 'en'
              ? 'ANR (Exp.) selected — click "Install ANR (79 MB)" below to enable 2×–6×.'
              : 'ANR (Exp.) selecionado — clique em "Instalar ANR (79 MB)" abaixo para ativar 2×–6×.',
          )
        } else if (isRtx50) {
          showToast(
            lang === 'en'
              ? 'ANR + OptiScaler active (note: your RTX 50 already has native DLSS MFG 4×/6×).'
              : 'ANR + OptiScaler ativo (sua RTX 50 já possui DLSS MFG 4×/6× nativo).',
          )
        }
        render()
        return
      }
      if (state.config.launch.useAnrOptiscaler) {
        state.config.launch.useAnrOptiscaler = false
        await persistConfigNow()
      }
      const previewState = {
        ...state,
        config: { ...state.config, launch: { ...state.config.launch, useAnrOptiscaler: false } },
        settings: { ...state.settings, frame_generator: value },
      }
      const cap = fgCapInfo(previewState, lang)
      const curFg = (state.settings['frame_generation'] ?? 'default').toLowerCase()
      const curNum = parseInt(curFg, 10) || 0
      if (curNum > cap.maxMult) {
        const clamped = `${cap.maxMult}x`
        await saveSettingsBatch({ frame_generator: value, frame_generation: clamped })
        showToast(
          lang === 'en'
            ? `${cap.reason ?? `Max ${cap.maxMult}×`} — Frame Generation clamped to ${cap.maxMult}×.`
            : `${cap.reason ?? `Máx. ${cap.maxMult}×`} — Frame Generation ajustado para ${cap.maxMult}×.`,
        )
        return
      }
      await saveSetting('frame_generator', value)
      return
    }
    case 'setting-frame_rate':
      await saveSetting('frame_rate', value)
      return
    case 'setting-texture_detail':
      await saveSetting('texture_detail', value)
      return
    case 'setting-reflex':
      await saveSetting('reflex', value)
      return

    case 'play-game':
      if (!ensureShadersReadyForPlay()) return
      if (state.config.launch.useAnrOptiscaler) {
        const anrOk = state.runtimes.some((r) => r.id === 'anr-optiscaler' && r.status === 'Verified')
        const slOk = state.runtimes.some((r) => r.id === 'streamline' && r.status === 'Verified')
        const isLegacy = state.engines?.effective === 'legacy'
        if (!anrOk) {
          showToast(
            tr(
              'ANR (Exp.) está ativo mas não instalado — instale em PC Setup → Runtimes ou abaixo do seletor de Frame Gen.',
              'ANR (Exp.) is enabled but not installed — install it in PC Setup → Runtimes or under Frame Gen.',
            ),
            true,
          )
        } else if (isLegacy && !slOk) {
          showToast(
            tr(
              'ANR no Motor Legado requer NVIDIA Streamline — instale em PC Setup → Runtimes para ativar o Frame Gen.',
              'ANR on Legacy Engine requires NVIDIA Streamline — install it in PC Setup → Runtimes for Frame Gen.',
            ),
            true,
          )
        }
      }
      try {
        await persistConfigNow()
        const cleanPlayConfig: Config = {
          ...state.config,
          launch: {
            ...state.config.launch,
            diagnosticCapture: false,
            diagnosticPresentmon: false,
          },
        }
        await invoke('start_process', {
          config: cleanPlayConfig,
          kind: 'play',
          changes: state.settings,
        })
      } catch (err) {
        showToast(String(err), true)
      }
      return
    case 'stop-game':
      await invoke('stop_process').catch((e) => showToast(String(e), true))
      return
    case 'launch-coop':
      try {
        await invoke('launch_coop', { config: state.config })
        showToast('Iniciando 4PlayersCoop (larp-coop.exe)...')
      } catch (err) {
        showToast(String(err), true)
      }
      return

    case 'select-tier': {
      const nextTier: ShaderTier =
        value === 'essential' || value === 'recommended' || value === 'complete'
          ? value
          : 'essential'
      const prevTier = state.shaderTier
      const wasCompiling = Boolean(state.shaderProgress?.active)
      if (wasCompiling && nextTier === prevTier) return
      if (switchingShaderTier) return
      state.shaderTier = nextTier
      if (state.config) {
        state.config.launch.shaderTier = nextTier
        if (!wasCompiling) {
          scheduleSaveConfig()
        }
      }
      render()
      if (wasCompiling) {
        switchingShaderTier = true
        const en = getLang(state) === 'en'
        const tierLbl =
          nextTier === 'essential'
            ? en ? 'Ultra-Fast (~10k)' : 'Ultra-Rápido (~10k)'
            : nextTier === 'recommended'
              ? en ? 'Recommended' : 'Recomendado'
              : en ? 'Complete' : 'Completo'
        showToast(
          en
            ? `Switching shader level to ${tierLbl} (reusing compiled cache)...`
            : `Trocando nível para ${tierLbl} (reaproveitando cache já pronto)...`,
        )
        try {
          if (state.shaderProgress?.active) {
            state.shaderProgress = {
              ...state.shaderProgress,
              phaseTitle: en
                ? `Switching compilation level to ${tierLbl}...`
                : `Trocando compilação para ${tierLbl}...`,
            }
            if (!patchShaderProgressDom(state.shaderProgress)) render()
          }
          await invoke('stop_shader_compile').catch(() => {})
          for (let i = 0; i < 60 && state.shaderProgress?.active; i++) {
            await new Promise((resolve) => window.setTimeout(resolve, 250))
          }
          if (!state.shaderProgress?.active) {
            await persistConfigNow()
            await startShadersCompilation(false)
          } else {
            showToast(
              en
                ? 'Previous compilation is still stopping — click Compile once paused.'
                : 'A compilação anterior ainda está pausando — clique em Compilar assim que parar.',
              true,
            )
          }
        } finally {
          switchingShaderTier = false
        }
      }
      return
    }
    case 'refresh-shaders':
      await refreshShaderCache()
      showToast('Status do cache atualizado.')
      return
    case 'open-cache': {
      const effectiveDir =
        state.engines?.effective === 'modern'
          ? state.engines.modern.cacheDir
          : state.engines?.legacy.cacheDir || state.config.paths.cacheDir
      await invoke('open_folder', { path: effectiveDir }).catch((e) =>
        showToast(String(e), true),
      )
      return
    }
    case 'verify-cache': {
      if (state.cacheTask) return
      const en = getLang(state) === 'en'
      state.cacheTask = 'verify'
      state.repairResult = null
      render()
      try {
        const rep = await invoke<CacheVerifyReport>('verify_shader_cache', {
          cacheDir: state.config.paths.cacheDir,
          config: state.config,
        })
        state.verifyReport = rep
        const bad = rep.corruptShaders + rep.corruptBlobs + rep.tempLeftovers
        showToast(
          bad > 0
            ? en ? `Check finished: ${bad} damaged or leftover files found.` : `Verificação concluída: ${bad} arquivos danificados ou temporários encontrados.`
            : en ? 'Check finished: no damaged files.' : 'Verificação concluída: nenhum arquivo danificado.',
          bad > 0,
        )
      } catch (err) {
        showToast(String(err), true)
      }
      state.cacheTask = null
      render()
      return
    }
    case 'repair-cache': {
      if (state.cacheTask) return
      const en = getLang(state) === 'en'
      state.cacheTask = 'repair'
      render()
      try {
        const rep = await invoke<CacheRepairReport>('repair_shader_cache', {
          cacheDir: state.config.paths.cacheDir,
          config: state.config,
        })
        const removed = rep.removedCorruptDxils + rep.removedCorruptBlobs
        state.verifyReport = null
        state.repairResult = { removed, freedBytes: rep.freedBytes }
        showToast(
          removed > 0
            ? en
              ? `Repair finished: ${removed} damaged files removed. Compile to rebuild them.`
              : `Reparo concluído: ${removed} arquivos danificados removidos. Compile para refazê-los.`
            : en ? 'Repair finished: nothing needed fixing.' : 'Reparo concluído: nada precisava ser corrigido.',
        )
        await refreshShaderCache()
      } catch (err) {
        showToast(String(err), true)
      }
      state.cacheTask = null
      render()
      return
    }
    case 'show-phases':
      if (state.phasesInfo.length === 0) {
        state.phasesInfo = await invoke<PhaseInfo[]>('shader_phases_info').catch(() => [])
      }
      state.showPhasesModal = true
      render()
      return
    case 'show-faq':
      state.showFaqModal = true
      render()
      return
    case 'modal-surface':
      return
    case 'open-benchmark-modal':
      state.benchmarkNotice = null
      state.showBenchmarkModal = false
      state.tab = 'benchmarks'
      render()
      void refreshBenchmarkStatus(false)
      void refreshConfigSnapshot()
      return
    case 'open-spotlight':
      openSpotlight()
      return
    case 'spotlight-pick': {
      const catalog = buildSpotlightCatalog(state)
      const picked = catalog.find((i) => i.id === id)
      if (picked) activateSpotlightItem(picked)
      return
    }
    case 'open-factory-reset-modal':
      state.factoryResetIncludeGame = true
      state.showFactoryResetModal = true
      render()
      return
    case 'toggle-factory-reset-game':
      state.factoryResetIncludeGame = !state.factoryResetIncludeGame
      render()
      return
    case 'confirm-factory-reset': {
      state.showFactoryResetModal = false
      try {
        await persistConfigNow()
        const res = await invoke<{
          config: Config
          settings: Values
          backupInfo: ConfigSnapshotInfo
        }>('reset_factory_config', {
          config: state.config,
          resetGameSettings: state.factoryResetIncludeGame,
        })
        state.config = res.config
        state.settings = res.settings
        state.configSnapshot = res.backupInfo
        const en = getLang(state) === 'en'
        showToast(
          en
            ? 'Factory defaults restored! Your previous setup was backed up (click "Restore Saved Config" anytime to undo).'
            : 'Padrão de fábrica restaurado! Sua config anterior foi salva em backup (clique em "Restaurar Config Salva" para desfazer quando quiser).',
        )
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'toggle-diag-presentmon': {
      const next = !state.diagIncludePresentmon
      if (next) {
        const pmOk = await ensurePresentmonInstalled()
        if (!pmOk) return
        state.diagIncludePresentmon = true
        state.benchmarkNotice = {
          text:
            getLang(state) === 'en'
              ? 'PresentMon enabled for the next "Play with Diagnostics" session (will prompt Admin/UAC).'
              : 'PresentMon ativado para a próxima sessão em "Jogar c/ Diagnóstico" (vai pedir permissão Admin/UAC).',
          tone: 'info',
        }
      } else {
        state.diagIncludePresentmon = false
        state.benchmarkNotice = null
      }
      render()
      return
    }
    case 'save-config-snapshot': {
      try {
        await persistConfigNow()
        state.configSnapshot = await invoke<ConfigSnapshotInfo>('save_config_snapshot', {
          config: state.config,
          settings: state.settings,
          reason: 'manual',
        })
        const msg =
          getLang(state) === 'en'
            ? 'Current configuration saved! You can restore it anytime in 1 click.'
            : 'Configuração atual salva com sucesso! Você pode restaurá-la quando quiser em 1 clique.'
        state.benchmarkNotice = { text: msg, tone: 'ok' }
        showToast(msg)
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'restore-config-snapshot': {
      try {
        const res = await invoke<{ config: Config; settings: Values; info: ConfigSnapshotInfo }>(
          'restore_config_snapshot',
          { config: state.config },
        )
        state.config = res.config
        state.settings = res.settings
        state.configSnapshot = res.info
        const msg =
          getLang(state) === 'en'
            ? `Your saved configuration (${res.info.console === 'series-s' ? 'Series S' : 'Series X'} · ${res.info.resolution}) was restored!`
            : `Sua configuração salva (${res.info.console === 'series-s' ? 'Series S' : 'Series X'} · ${res.info.resolution}) foi restaurada!`
        state.benchmarkNotice = { text: msg, tone: 'ok' }
        showToast(msg)
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'toggle-prereleases': {
      state.config.launch.includePrereleases = !state.config.launch.includePrereleases
      await persistConfigNow()
      state.updateInfo = null
      render()
      showToast(
        state.config.launch.includePrereleases
          ? getLang(state) === 'en'
            ? 'Beta updates enabled — checking pre-releases...'
            : 'Atualizações Beta ativadas — consultando pre-releases...'
          : getLang(state) === 'en'
            ? 'Switched to Stable releases only — checking...'
            : 'Voltou para apenas versões Estáveis — consultando...',
      )
      void checkUpdates(false)
      return
    }
    case 'play-with-diagnostics': {
      if (state.processStatus?.active || state.shaderProgress?.active) return
      if (!ensureShadersReadyForPlay()) return
      try {
        if (state.diagIncludePresentmon) {
          const pmOk = await ensurePresentmonInstalled()
          if (!pmOk) return
        }
        await persistConfigNow()
        state.showBenchmarkModal = false
        render()
        const oneShotConfig: Config = {
          ...state.config,
          launch: {
            ...state.config.launch,
            keepGameplayLogs: true,
            diagnosticCapture: true,
            diagnosticPresentmon: state.diagIncludePresentmon,
          },
        }
        await invoke('start_process', {
          config: oneShotConfig,
          kind: 'play',
          changes: state.settings,
        })
        showToast(
          getLang(state) === 'en'
            ? 'Launched with one-shot Diagnostics ON (your settings preserved). Play at least 5 min, close, then click Benchmark & Diagnostics → Export Logs (.zip).'
            : 'Jogo iniciado com Diagnóstico só nesta sessão (suas configs mantidas). Jogue pelo menos 5 min, feche e clique em Benchmark & Diagnósticos → Exportar Logs (.zip).',
        )
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'open-update-modal':
      if (state.updateInfo) {
        state.showUpdateModal = true
        render()
      } else {
        state.tab = 'shaders'
        render()
        void checkUpdates(false)
      }
      return
    case 'tab-shaders-from-update':
      state.showUpdateModal = false
      state.tab = 'shaders'
      if (state.updateInfo?.updateAvailable) {
        triggerFluidUpdateReveal()
      } else {
        render()
      }
      void refreshShaderCacheQuick()
      return
    case 'update-shaders-now': {
      // Navigate to the Shaders tab first and highlight the 3 compilation depth cards
      // so the user consciously chooses Ultra-Fast / Recommended / Complete before compiling.
      state.tab = 'shaders'
      state.promptShaderTierChoice = true
      render()
      window.requestAnimationFrame(() => {
        document.getElementById('shader-tier-card')?.scrollIntoView({ behavior: 'smooth', block: 'center' })
      })
      return
    }
    case 'close-modals':
      state.showPhasesModal = false
      state.showFaqModal = false
      state.showResetSaveModal = false
      state.showFactoryResetModal = false
      state.showPresetPreviewModal = false
      state.showUpdateModal = false
      state.showBenchmarkModal = false
      state.showSpotlight = false
      render()
      return
    case 'zip-logs':
      try {
        const zipPath = await invoke<string>('zip_logs', { config: state.config })
        showToast(tr(`Logs compactados em ${zipPath}`, `Logs packaged into ${zipPath}`))
      } catch (err) {
        showToast(tr(`Erro ao compactar logs: ${err}`, `Failed to package logs: ${err}`), true)
      }
      return
    case 'start-shaders':
      await startShadersCompilation(false)
      return
    case 'clean-orphan-blobs':
      await startShadersCompilation(true)
      return
    case 'stop-shaders':
      if (state.shaderProgress?.active) {
        state.shaderProgress = {
          ...state.shaderProgress,
          phaseTitle: tr('Pausando compilação (salvando progresso em disco)...', 'Pausing compilation (saving progress to disk)...'),
        }
        if (!patchShaderProgressDom(state.shaderProgress)) render()
      }
      await invoke('stop_shader_compile').catch((e) => showToast(String(e), true))
      return

    case 'check-update':
      await checkUpdates(false)
      return
    case 'save-remono-repo': {
      const inp = document.getElementById('remono-git-url-input') as HTMLInputElement | null
      const url = (inp?.value ?? '').trim()
      if (!url || (!url.startsWith('https://') && !url.startsWith('http://'))) {
        showToast(tr('Informe uma URL válida começando com https:// (ex: https://github.com/usuario/reMono).', 'Enter a valid URL starting with https:// (e.g. https://github.com/user/reMono).'), true)
        return
      }
      state.config.community.gitUrl = url
      await persistConfigNow()
      state.updateInfo = null
      showToast(tr('Repositório Git salvo — consultando releases...', 'Git repository saved — checking releases...'))
      void checkUpdates(false)
      return
    }
    case 'reset-remono-repo':
      state.config.community.gitUrl = 'https://github.com/Vednix/reMono'
      await persistConfigNow()
      state.updateInfo = null
      showToast(tr('Repositório restaurado para o padrão — consultando releases...', 'Repository restored to default — checking releases...'))
      void checkUpdates(false)
      return
    case 'set-engine-mode': {
      const mode = value === 'modern' || value === 'legacy' ? value : 'auto'
      state.config.launch.engineMode = mode
      await persistConfigNow()
      await refreshEngineInventory()
      await refreshShaderCacheQuick()
      const eff = state.engines?.effective === 'modern' ? 'Modern' : 'Legado'
      const lang = getLang(state)
      if (state.engines?.modernUnsupported) {
        showToast(
          lang === 'en'
            ? 'Warning: Modern Engine forced on a GPU without hardware Mesh Shaders! Legacy Engine is strongly recommended.'
            : 'Aviso: Motor Modern forçado em uma GPU sem Mesh Shaders em hardware! Recomendamos o Motor Legado.',
          true,
        )
      } else {
        showToast(
          lang === 'en'
            ? `Active engine: ${eff} (${mode === 'auto' ? 'Auto' : 'Manual'})`
            : `Motor ativo: ${eff} (${mode === 'auto' ? 'Automático' : 'Manual'})`,
        )
      }
      render()
      return
    }
    case 'install-update-component': {
      const compId = el.dataset.component || value
      if (!compId || state.installingComponent) return
      const lang = getLang(state)
      state.installingComponent = compId
      render()
      try {
        const updated = await invoke<UpdateInfo>('install_update_component', {
          larpExe: state.config.paths.larpExe,
          gitUrl: state.config.community.gitUrl,
          includePrereleases: Boolean(state.config.launch.includePrereleases),
          tag: null,
          component: compId,
        })
        state.updateInfo = updated
        await refreshEngineInventory()
        await refreshShaderCacheQuick()
        showToast(
          lang === 'en'
            ? `Component "${compId}" updated without restarting the Launcher!`
            : `Componente "${compId}" atualizado sem reiniciar o Launcher!`,
        )
      } catch (err) {
        showToast(
          lang === 'en' ? `Component update failed: ${err}` : `Erro ao atualizar componente: ${err}`,
          true,
        )
      } finally {
        state.installingComponent = null
        if (state.updateProgress?.stage === 'done') {
          state.updateProgress = null
        }
        render()
      }
      return
    }
    case 'install-update':
      try {
        const updated = await invoke<UpdateInfo>('install_update', {
          larpExe: state.config.paths.larpExe,
          gitUrl: state.config.community.gitUrl,
          includePrereleases: Boolean(state.config.launch.includePrereleases),
        })
        if (updated) {
          state.updateInfo = updated
        }
        if (state.updateProgress?.stage === 'done') {
          state.updateProgress = null
        }
        state.showUpdateModal = false
        await refreshEngineInventory()
        await refreshShaderCacheQuick()
        showToast(tr('Atualização aplicada com sucesso!', 'Update applied successfully!'))
        render()
      } catch (err) {
        showToast(tr(`Erro na atualização: ${err}`, `Update failed: ${err}`), true)
      }
      return
    case 'load-releases': {
      if (state.loadingReleases) return
      state.loadingReleases = true
      render()
      try {
        const list = await invoke<import('./types').ReleaseEntry[]>('list_releases', {
          gitUrl: state.config.community.gitUrl,
          includePrereleases: true,
        })
        state.releasesList = list
        const firstOther = list.find((r) => r.installable && !r.isCurrent) ?? list.find((r) => r.installable)
        if (!state.selectedReleaseTag && firstOther) {
          state.selectedReleaseTag = firstOther.tag
        }
      } catch (err) {
        showToast(tr(`Falha ao listar versões no GitHub: ${err}`, `Failed to list GitHub releases: ${err}`), true)
      } finally {
        state.loadingReleases = false
        render()
      }
      return
    }
    case 'select-release-tag':
      state.selectedReleaseTag = value
      render()
      return
    case 'install-release-tag': {
      const tag = state.selectedReleaseTag
      if (!tag) return
      const lang = getLang(state)
      state.installingReleaseTag = tag
      render()
      try {
        await invoke('install_release_tag', {
          larpExe: state.config.paths.larpExe,
          gitUrl: state.config.community.gitUrl,
          tag,
        })
      } catch (err) {
        showToast(
          lang === 'en' ? `Version switch failed: ${err}` : `Erro ao trocar versão: ${err}`,
          true,
        )
      } finally {
        state.installingReleaseTag = null
        render()
      }
      return
    }

    case 'check-mods-updates':
      await checkModsUpdates(false)
      return
    case 'sync-mods':
      try {
        state.mods = await invoke<ModsPayload>('sync_mods_registry', { config: state.config })
        showToast(tr('Fontes remotas sincronizadas com sucesso!', 'Remote sources synced successfully!'))
        render()
      } catch (err) {
        showToast(tr(`Não foi possível sincronizar registry remoto: ${err}`, `Failed to sync remote registry: ${err}`), true)
      }
      return
    case 'open-mods-folder':
      if (state.mods) {
        await invoke('open_folder', { path: state.mods.modsDir }).catch((e) =>
          showToast(String(e), true),
        )
      }
      return
    case 'toggle-guide':
      state.expandedGuides[id] = !state.expandedGuides[id]
      render()
      return
    case 'toggle-mod-config': {
      const next = !state.expandedModConfigs[id]
      state.expandedModConfigs[id] = next
      if (next && !state.modConfigs[id]) {
        try {
          state.modConfigs[id] = await invoke<ModConfigPayload>('load_mod_config', {
            config: state.config,
            id,
          })
        } catch (err) {
          state.expandedModConfigs[id] = false
          showToast(String(err), true)
        }
      }
      render()
      return
    }
    case 'save-mod-config': {
      const cfg = state.modConfigs[id]
      if (!cfg) return
      try {
        state.modConfigs[id] = await invoke<ModConfigPayload>('save_mod_config', {
          config: state.config,
          id,
          entries: cfg.entries,
        })
        showToast(tr(`Configurações de ${cfg.fileName} salvas com sucesso!`, `${cfg.fileName} settings saved successfully!`))
      } catch (err) {
        showToast(`Erro ao salvar config do mod: ${err}`, true)
      }
      render()
      return
    }
    case 'toggle-discord-rpc': {
      state.config.launch.discordRpc = !state.config.launch.discordRpc
      await persistConfigNow()
      render()
      return
    }
    case 'inspect-git-mod': {
      const lang = getLang(state)
      const url = (state.gitModUrl ?? '').trim()
      if (!url) {
        showToast(lang === 'en' ? 'Paste a repository URL first.' : 'Cole a URL do repositório primeiro.', true)
        return
      }
      try {
        const res = await invoke<InspectedGitMod>('inspect_git_mod', { repoUrl: url })
        state.inspectedGitMod = res
        state.gitModAsset = res.assets[0]?.name ?? ''
        render()
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'install-custom-mod': {
      const info = state.inspectedGitMod
      if (!info) return
      try {
        state.mods = await invoke<ModsPayload>('install_custom_mod', {
          config: state.config,
          repoUrl: info.repoUrl,
          assetName: state.gitModAsset || null,
          customName: info.suggestedName,
        })
        state.inspectedGitMod = null
        showToast(`${info.suggestedName} ${info.tagName} instalado!`)
        render()
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'update-custom-mod': {
      const repoUrl = el.dataset.repo ?? ''
      const assetName = el.dataset.asset || null
      const customName = el.dataset.name || null
      try {
        state.mods = await invoke<ModsPayload>('install_custom_mod', {
          config: state.config,
          repoUrl,
          assetName,
          customName,
        })
        showToast(`${customName ?? 'Mod'} atualizado!`)
        render()
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'toggle-custom-mod': {
      const id = el.dataset.value ?? el.dataset.id ?? ''
      const cur = state.mods?.custom?.find((m) => m.id === id)
      if (!cur) return
      try {
        state.mods = await invoke<ModsPayload>('toggle_custom_mod', {
          config: state.config,
          id,
          enable: !cur.enabled,
        })
        render()
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'uninstall-custom-mod': {
      const id = el.dataset.id ?? ''
      try {
        state.mods = await invoke<ModsPayload>('uninstall_custom_mod', {
          config: state.config,
          id,
        })
        render()
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'open-custom-mod-dir': {
      const id = el.dataset.id ?? ''
      try {
        await invoke('open_custom_mod_dir', { id })
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'disable-root-proxy-mods': {
      const lang = getLang(state)
      try {
        state.mods = await invoke<ModsPayload>('disable_root_proxy_mods', { config: state.config })
        showToast(
          lang === 'en'
            ? 'Root-proxy mod files moved to mods-disabled/root-proxy/.'
            : 'Arquivos proxy da raiz movidos para mods-disabled/root-proxy/.',
        )
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'cancel-mod-update': {
      state.pendingModUpdate = null
      render()
      return
    }
    case 'confirm-mod-update': {
      const pending = state.pendingModUpdate
      state.pendingModUpdate = null
      if (!pending) {
        render()
        return
      }
      try {
        state.modProgress[pending.id] = {
          id: pending.id,
          stage: 'fetch',
          message: getLang(state) === 'en' ? 'Checking repository...' : 'Consultando repositório...',
        }
        render()
        state.mods = await invoke<ModsPayload>('install_mod', { config: state.config, id: pending.id })
        delete state.modProgress[pending.id]
        delete state.modConfigs[pending.id]
        showToast(getLang(state) === 'en' ? 'Mod updated!' : 'Mod atualizado com sucesso!')
      } catch (err) {
        delete state.modProgress[pending.id]
        showToast(`Erro ao atualizar mod: ${err}`, true)
      }
      render()
      return
    }
    case 'install-mod': {
      const existingMod = state.mods?.curated.find((m) => m.id === id)
      if (existingMod?.installed && existingMod.updateAvailable && existingMod.latestVersion) {
        state.pendingModUpdate = {
          id,
          name: existingMod.name,
          currentVersion: existingMod.installedVersion ?? '',
          latestVersion: existingMod.latestVersion,
          loading: true,
          notes: '',
          htmlUrl: null,
          error: null,
        }
        render()
        try {
          const notes = await invoke<ModReleaseNotes>('fetch_mod_release_notes', { config: state.config, id })
          if (state.pendingModUpdate?.id === id) {
            state.pendingModUpdate = {
              ...state.pendingModUpdate,
              loading: false,
              notes: notes.body,
              htmlUrl: notes.htmlUrl,
            }
            render()
          }
        } catch (err) {
          if (state.pendingModUpdate?.id === id) {
            state.pendingModUpdate = {
              ...state.pendingModUpdate,
              loading: false,
              error: String(err),
            }
            render()
          }
        }
        return
      }
      try {
        state.modProgress[id] = { id, stage: 'fetch', message: getLang(state) === 'en' ? 'Checking repository...' : 'Consultando repositório...' }
        render()
        state.mods = await invoke<ModsPayload>('install_mod', { config: state.config, id })
        delete state.modProgress[id]
        delete state.modConfigs[id]
        if (id === 'variable-weather' && state.config.launch.weatherFix) {
          state.config.launch.weatherFix = false
          await persistConfigNow()
          showToast(tr('VarIable Weather instalado! O Weather Fix interno foi desligado automaticamente para evitar conflito.', 'VarIable Weather installed! Built-in Weather Fix was turned off automatically to avoid conflicts.'))
        } else {
          showToast(tr('Mod instalado com sucesso!', 'Mod installed successfully!'))
        }
      } catch (err) {
        delete state.modProgress[id]
        showToast(tr(`Erro ao instalar mod: ${err}`, `Failed to install mod: ${err}`), true)
      }
      render()
      return
    }
    case 'toggle-curated-mod': {
      const mod = state.mods?.curated.find((m) => m.id === key)
      if (!mod) return
      try {
        const enabling = !mod.enabled
        state.mods = await invoke<ModsPayload>('toggle_curated_mod', {
          config: state.config,
          id: key,
          enable: enabling,
        })
        if (key === 'variable-weather' && enabling && state.config.launch.weatherFix) {
          state.config.launch.weatherFix = false
          await persistConfigNow()
          showToast(tr('VarIable Weather ativado (Weather Fix interno desligado automaticamente).', 'VarIable Weather enabled (built-in Weather Fix turned off automatically).'))
        }
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'toggle-local-mod': {
      const f = state.mods?.localFiles.find((x) => x.name === key)
      if (!f) return
      try {
        state.mods = await invoke<ModsPayload>('toggle_local_mod', {
          config: state.config,
          filename: key,
          enable: !f.enabled,
        })
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'uninstall-mod':
      try {
        state.mods = await invoke<ModsPayload>('uninstall_mod', { config: state.config, id })
        showToast(tr('Mod removido.', 'Mod uninstalled.'))
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    case 'save-mod-repo': {
      const draft = (state.repoDrafts[id] ?? '').trim()
      if (!draft) return
      state.config.modRepoOverrides[id] = draft
      await persistConfigNow()
      await refreshMods()
      showToast(tr('Fork personalizado salvo!', 'Custom fork saved!'))
      return
    }
    case 'reset-mod-repo':
      delete state.config.modRepoOverrides[id]
      delete state.repoDrafts[id]
      await persistConfigNow()
      await refreshMods()
      showToast(tr('Repositório restaurado para o padrão.', 'Repository restored to default.'))
      return

    case 'recheck-pc':
      await refreshPcChecks()
      return
    case 'pc-fix': {
      const check = state.pcChecks.find((c) => c.id === id)
      if (!check) return
      if (check.admin) {
        state.pendingUac = {
          checkId: check.id,
          title: check.title,
          detail: check.detail,
          reboot: check.reboot,
        }
        render()
      } else {
        await applyPcFix(check.id)
      }
      return
    }
    case 'uac-cancel':
      state.pendingUac = null
      render()
      return
    case 'uac-confirm': {
      const pending = state.pendingUac
      state.pendingUac = null
      render()
      if (pending) await applyPcFix(pending.checkId)
      return
    }

    case 'refresh-runtimes':
      await refreshRuntimes()
      return
    case 'cancel-runtime-download':
      if (state.cancellingRuntime) return
      state.cancellingRuntime = true
      render()
      try {
        await invoke('cancel_runtime_download')
        showToast(tr('Cancelando download...', 'Cancelling download...'))
      } catch (err) {
        state.cancellingRuntime = false
        render()
        showToast(String(err), true)
      }
      return
    case 'install-all-runtimes': {
      if (state.downloadingRuntime) return
      const essentialIds = essentialRuntimeIdsForGpu(state.hardware?.gpu ?? '')
      const idsToInstall = state.runtimes
        .filter((r) => essentialIds.includes(r.id) && r.status !== 'Verified')
        .map((r) => r.id)
      if (idsToInstall.length === 0) {
        showToast(tr('Todas as dependências essenciais já estão instaladas e verificadas!', 'All essential runtimes are already installed and verified!'))
        return
      }
      state.downloadingRuntime = idsToInstall[0]
      state.cancellingRuntime = false
      state.runtimeProgress[idsToInstall[0]] = { id: idsToInstall[0], message: getLang(state) === 'en' ? 'Connecting...' : 'Conectando...', bytes: 0, total: null }
      render()
      try {
        state.runtimes = await invoke<RuntimePackage[]>('install_runtime_list', {
          larpExe: state.config.paths.larpExe,
          ids: idsToInstall,
        })
        showToast(tr('Dependências essenciais instaladas e verificadas (SHA-256)!', 'Essential runtimes installed and verified (SHA-256)!'))
      } catch (err) {
        const msg = String(err)
        runtimeError(msg)
        await refreshRuntimes()
      }
      state.downloadingRuntime = null
      state.cancellingRuntime = false
      state.runtimeProgress = {}
      render()
      return
    }
    case 'install-runtime':
      if (state.downloadingRuntime) return
      if (state.tab !== 'setup' || state.setupSub !== 'runtimes') {
        state.tab = 'setup'
        state.setupSub = 'runtimes'
      }
      state.downloadingRuntime = id
      state.cancellingRuntime = false
      state.runtimeProgress[id] = { id, message: getLang(state) === 'en' ? 'Connecting...' : 'Conectando...', bytes: 0, total: null }
      render()
      requestAnimationFrame(() => {
        document.querySelector(`[data-rt-card="${CSS.escape(id)}"]`)?.scrollIntoView({ behavior: 'smooth', block: 'center' })
      })
      try {
        if (id === 'anr-optiscaler') {
          const needed = ['anr-optiscaler', 'dlss', 'streamline'].filter(
            (pkgId) => !state.runtimes.some((r) => r.id === pkgId && r.status === 'Verified'),
          )
          state.runtimes = await invoke<RuntimePackage[]>('install_runtime_list', {
            larpExe: state.config.paths.larpExe,
            ids: needed.length > 0 ? needed : ['anr-optiscaler'],
          })
        } else {
          state.runtimes = await invoke<RuntimePackage[]>('install_runtimes', {
            larpExe: state.config.paths.larpExe,
            id,
          })
        }
        showToast(tr('Runtime instalado e verificado (SHA-256)!', 'Runtime installed and verified (SHA-256)!'))
        if (id === 'presentmon') {
          void refreshBenchmarkStatus()
        }
      } catch (err) {
        const msg = String(err)
        runtimeError(msg)
        await refreshRuntimes()
      }
      state.downloadingRuntime = null
      state.cancellingRuntime = false
      delete state.runtimeProgress[id]
      render()
      return
    case 'import-runtime': {
      const picked = await openDialog({ multiple: true })
      if (!picked) return
      const files = Array.isArray(picked) ? picked : [picked]
      try {
        state.runtimes = await invoke<RuntimePackage[]>('import_runtime', {
          larpExe: state.config.paths.larpExe,
          id,
          files,
        })
        showToast('Arquivos importados e verificados!')
      } catch (err) {
        showToast(String(err), true)
      }
      delete state.runtimeProgress[id]
      render()
      return
    }

    case 'bind-prompts':
      if (!state.bindings) return
      state.bindings.bindings.prompts = value
      state.bindings = await invoke<BindingsPayload>('save_bindings', {
        bindingsPath: state.config.paths.bindings,
        gameDir: state.config.paths.gameDir,
        bindings: state.bindings.bindings,
      })
      render()
      return
    case 'bind-autocenter':
      if (!state.bindings) return
      state.bindings.bindings.vehicleAutoCenter = value
      state.bindings = await invoke<BindingsPayload>('save_bindings', {
        bindingsPath: state.config.paths.bindings,
        gameDir: state.config.paths.gameDir,
        bindings: state.bindings.bindings,
      })
      render()
      return
    case 'bind-sprint':
      if (!state.bindings) return
      state.bindings.bindings.sprintMode = value
      state.bindings = await invoke<BindingsPayload>('save_bindings', {
        bindingsPath: state.config.paths.bindings,
        gameDir: state.config.paths.gameDir,
        bindings: state.bindings.bindings,
      })
      render()
      return
    case 'bind-toggle': {
      if (!state.bindings) return
      const b = state.bindings.bindings as unknown as Record<string, unknown>
      if (typeof b[key] === 'boolean') {
        b[key] = !b[key]
        state.bindings = await invoke<BindingsPayload>('save_bindings', {
          bindingsPath: state.config.paths.bindings,
          gameDir: state.config.paths.gameDir,
          bindings: state.bindings.bindings,
        })
        render()
      }
      return
    }
    case 'reset-bindings':
      state.bindings = await invoke<BindingsPayload>('reset_bindings', {
        bindingsPath: state.config.paths.bindings,
        gameDir: state.config.paths.gameDir,
      })
      showToast(tr('Controles restaurados para o padrão.', 'Controls restored to defaults.'))
      render()
      return

    case 'quick-checkpoint':
      try {
        await persistConfigNow()
        const res = await invoke<QuickSaveReply>('quick_checkpoint_save', {
          config: state.config,
        })
        state.saveSlots = res.payload
        showToast(tr(`Checkpoint "${res.slotName}" salvo (save + configurações)!`, `Checkpoint "${res.slotName}" saved (save + settings)!`))
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    case 'reset-active-save':
      state.showResetSaveModal = true
      render()
      return
    case 'confirm-reset-active-save':
      state.showResetSaveModal = false
      try {
        await persistConfigNow()
        const res = await invoke<QuickSaveReply>('reset_active_save', {
          config: state.config,
        })
        state.saveSlots = res.payload
        showToast(
          res.slotName
            ? tr(`Save ativo zerado! Backup automático salvo em "${res.slotName}".`, `Active save cleared! Automatic backup saved to "${res.slotName}".`)
            : tr('Save ativo zerado para iniciar do zero!', 'Active save cleared to start fresh!'),
        )
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    case 'restore-latest-checkpoint': {
      const latest =
        state.saveSlots?.slots.find((slot) => !slot.name.startsWith('_auto_backup')) ??
        state.saveSlots?.slots[0]
      if (!latest) {
        showToast(tr('Nenhum checkpoint encontrado ainda.', 'No checkpoint found yet.'), true)
        return
      }
      if (latest.hasConfig) {
        state.pendingSaveAction = {
          kind: 'restore-latest',
          title: tr(`Restaurar "${latest.name}"`, `Restore "${latest.name}"`),
          slotName: latest.name,
          configFiles: ['settings.ini', 'bindings.ini', 'launcher-config.json'],
          includeConfig: false,
        }
        render()
        return
      }
      try {
        const res = await invoke<QuickSaveReply>('restore_latest_checkpoint', {
          config: state.config,
          restoreConfig: false,
        })
        state.saveSlots = res.payload
        showToast(tr(`Checkpoint "${res.slotName}" restaurado (backup automático salvo).`, `Checkpoint "${res.slotName}" restored (automatic backup saved).`))
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'export-save-zip': {
      const slotName = id || null
      const defaultName = slotName ? `reMono-save-${slotName}.zip` : 'reMono-save-current.zip'
      const outZip = await saveDialog({
        defaultPath: defaultName,
        filters: [{ name: tr('Arquivo ZIP', 'ZIP Archive'), extensions: ['zip'] }],
      })
      if (!outZip) return
      try {
        await persistConfigNow()
        const rep = await invoke<ExportZipReply>('export_save_zip', {
          config: state.config,
          slotName,
          outZip,
        })
        const cfgNote =
          rep.configFiles.length > 0 ? ` + config (${rep.configFiles.join(', ')})` : ''
        showToast(tr(`Save exportado (${rep.saveFiles} arq${cfgNote}) em ${outZip}`, `Save exported (${rep.saveFiles} file(s)${cfgNote}) to ${outZip}`))
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'import-save-zip': {
      const picked = await openDialog({
        multiple: false,
        filters: [{ name: tr('Arquivo ZIP de Save', 'Save ZIP Archive'), extensions: ['zip'] }],
      })
      if (typeof picked !== 'string') return
      try {
        const info = await invoke<SaveZipInfo>('inspect_save_zip', { zipPath: picked })
        if (info.hasConfig) {
          state.pendingSaveAction = {
            kind: 'import-zip',
            title: tr('Importar Save + Configurações (.zip)', 'Import Save + Settings (.zip)'),
            zipPath: picked,
            saveFiles: info.saveFiles,
            configFiles: info.configFiles,
            includeConfig: false,
          }
          render()
          return
        }
        const res = await invoke<ImportZipReply>('import_save_zip', {
          config: state.config,
          zipPath: picked,
          restoreConfig: false,
        })
        state.saveSlots = res.payload
        showToast(tr(`Save importado (${res.files} arquivo(s)) com backup automático do save anterior!`, `Save imported (${res.files} file(s)) with automatic backup of previous save!`))
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'toggle-pending-save-config':
      if (state.pendingSaveAction) {
        state.pendingSaveAction.includeConfig = !state.pendingSaveAction.includeConfig
        render()
      }
      return
    case 'cancel-pending-save':
      state.pendingSaveAction = null
      render()
      return
    case 'confirm-pending-save': {
      const act = state.pendingSaveAction
      state.pendingSaveAction = null
      if (!act) {
        render()
        return
      }
      try {
        let restoredConfigs: string[] = []
        if (act.kind === 'restore-slot' && act.slotName) {
          const res = await invoke<RestoreSlotReply>('restore_save_slot', {
            config: state.config,
            name: act.slotName,
            restoreConfig: act.includeConfig,
          })
          state.saveSlots = res.payload
          restoredConfigs = res.restoredConfigs
          const cfgMsg = restoredConfigs.length > 0 ? ` + configs (${restoredConfigs.join(', ')})` : ''
          showToast(`Slot "${act.slotName}" restaurado${cfgMsg}!`)
        } else if (act.kind === 'restore-latest') {
          const res = await invoke<QuickSaveReply>('restore_latest_checkpoint', {
            config: state.config,
            restoreConfig: act.includeConfig,
          })
          state.saveSlots = res.payload
          restoredConfigs = res.restoredConfigs
          const cfgMsg = restoredConfigs.length > 0 ? ` + configs (${restoredConfigs.join(', ')})` : ''
          showToast(`Checkpoint "${res.slotName}" restaurado${cfgMsg}!`)
        } else if (act.kind === 'import-zip' && act.zipPath) {
          const res = await invoke<ImportZipReply>('import_save_zip', {
            config: state.config,
            zipPath: act.zipPath,
            restoreConfig: act.includeConfig,
          })
          state.saveSlots = res.payload
          restoredConfigs = res.restoredConfigs
          const cfgMsg = restoredConfigs.length > 0 ? ` + configs (${restoredConfigs.join(', ')})` : ''
          showToast(`Save importado (${res.files} arq${cfgMsg})!`)
        }
        if (restoredConfigs.length > 0) {
          const boot = await invoke<Bootstrap>('bootstrap')
          state.config = boot.config
          state.settings = await invoke<Values>('load_settings', {
            dataDir: state.config.paths.dataDir,
          }).catch(() => state.settings)
          if (state.bindings) {
            state.bindings = await invoke<BindingsPayload>('load_bindings', {
              bindingsPath: state.config.paths.bindings,
              gameDir: state.config.paths.gameDir,
            }).catch(() => state.bindings)
          }
        }
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'save-filter':
      state.saveFilter = value as SaveKindFilter
      render()
      return
    case 'toggle-pin-slot':
      try {
        const res = await invoke<TogglePinReply>('toggle_pin_save_slot', {
          dataDir: state.config.paths.dataDir,
          name: id,
        })
        state.saveSlots = res.payload
        const lang = getLang(state)
        showToast(
          res.pinned
            ? lang === 'en'
              ? `Pinned "${id}" to the top (protected from auto-pruning).`
              : `Save "${id}" fixado no topo (protegido contra exclusão automática).`
            : lang === 'en'
              ? `Unpinned "${id}".`
              : `Save "${id}" desafixado.`,
        )
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    case 'start-rename-slot':
      state.renamingSlot = id
      state.renameDraft = id
      render()
      window.setTimeout(() => {
        const inp = document.getElementById('rename-slot-input') as HTMLInputElement | null
        if (inp) {
          inp.focus()
          inp.select()
        }
      }, 0)
      return
    case 'cancel-rename-slot':
      state.renamingSlot = null
      state.renameDraft = ''
      render()
      return
    case 'commit-rename-slot': {
      const inp = document.getElementById('rename-slot-input') as HTMLInputElement | null
      const newName = (inp?.value ?? state.renameDraft).trim()
      if (!newName || newName === id) {
        state.renamingSlot = null
        state.renameDraft = ''
        render()
        return
      }
      try {
        state.saveSlots = await invoke<SaveSlotsPayload>('rename_save_slot', {
          dataDir: state.config.paths.dataDir,
          oldName: id,
          newName,
        })
        state.renamingSlot = null
        state.renameDraft = ''
        showToast(`Slot renomeado para "${newName}".`)
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'export-settings-bundle': {
      const outZip = await saveDialog({
        defaultPath: 'reMono-settings.zip',
        filters: [{ name: tr('Pacote de Configurações ZIP', 'Settings ZIP Bundle'), extensions: ['zip'] }],
      })
      if (!outZip) return
      try {
        await persistConfigNow()
        const files = await invoke<string[]>('export_settings_bundle', {
          config: state.config,
          outZip,
        })
        showToast(tr(`Configurações exportadas (${files.join(', ')}) em ${outZip}`, `Settings exported (${files.join(', ')}) to ${outZip}`))
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'import-settings-bundle': {
      const picked = await openDialog({
        multiple: false,
        filters: [{ name: tr('Configurações reMono', 'reMono Settings'), extensions: ['zip', 'ini', 'json'] }],
      })
      if (typeof picked !== 'string') return
      try {
        const applied = await invoke<string[]>('import_settings_bundle', {
          config: state.config,
          inputPath: picked,
        })
        const boot = await invoke<Bootstrap>('bootstrap')
        state.config = boot.config
        state.settings = await invoke<Values>('load_settings', {
          dataDir: state.config.paths.dataDir,
        }).catch(() => state.settings)
        showToast(tr(`Configurações importadas (${applied.join(', ')}) com sucesso!`, `Settings imported (${applied.join(', ')}) successfully!`))
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'backup-slot': {
      const input = document.getElementById('new-slot-name') as HTMLInputElement | null
      const name = input?.value.trim() || `backup-${new Date().toISOString().slice(0, 10)}`
      try {
        await persistConfigNow()
        state.saveSlots = await invoke<SaveSlotsPayload>('backup_save_slot', {
          config: state.config,
          name,
        })
        if (input) input.value = ''
        showToast(tr(`Backup "${name}" criado (save + configurações)!`, `Backup "${name}" created (save + settings)!`))
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'restore-slot': {
      const slot = state.saveSlots?.slots.find((sl) => sl.name === id)
      if (slot?.hasConfig) {
        state.pendingSaveAction = {
          kind: 'restore-slot',
          title: tr(`Restaurar "${id}"`, `Restore "${id}"`),
          slotName: id,
          configFiles: ['settings.ini', 'bindings.ini', 'launcher-config.json'],
          includeConfig: false,
        }
        render()
        return
      }
      try {
        const res = await invoke<RestoreSlotReply>('restore_save_slot', {
          config: state.config,
          name: id,
          restoreConfig: false,
        })
        state.saveSlots = res.payload
        showToast(tr(`Slot "${id}" restaurado (backup automático do anterior salvo).`, `Slot "${id}" restored (automatic backup of previous save created).`))
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'delete-slot': {
      const slot = state.saveSlots?.slots.find((sl) => sl.name === id)
      const lang = getLang(state)
      state.pendingDeleteConfirm = {
        kind: 'save-slot',
        id,
        title: `Save: ${id}`,
        detail: slot
          ? `${slot.kind} · ${fmtNum(slot.files)} ${lang === 'en' ? 'file(s)' : 'arquivo(s)'} · ${fmtBytes(slot.sizeBytes)}`
          : lang === 'en'
            ? 'Save backup slot'
            : 'Slot de backup de save',
        step: 1,
      }
      render()
      return
    }
    case 'open-saves-folder':
      if (state.saveSlots) {
        await invoke('open_folder', { path: state.saveSlots.activeSavesDir }).catch((e) =>
          showToast(String(e), true),
        )
      }
      return
    case 'browse-import-saves': {
      const picked = await openDialog({ directory: true })
      if (typeof picked === 'string') {
        const beforePaths = new Set(state.importableSaves.map((s) => s.dataDir.toLowerCase()))
        await refreshSaves(picked)
        const normPicked = picked.replace(/[\\/]+$/, '').toLowerCase()
        const matched = state.importableSaves.find((s) => {
          const d = s.dataDir.replace(/[\\/]+$/, '').toLowerCase()
          return d === normPicked || d.startsWith(`${normPicked}\\`) || normPicked.startsWith(`${d}\\`) || !beforePaths.has(d)
        })
        if (matched) {
          showToast(
            getLang(state) === 'en'
              ? `Save found in "${matched.label}" (${matched.slots} file(s))! Click Import in the list below.`
              : `Save encontrado em "${matched.label}" (${matched.slots} arquivo(s))! Clique em Importar na lista abaixo.`,
          )
        } else {
          showToast(
            getLang(state) === 'en'
              ? 'No saves found in the selected folder. Choose an installation folder or its data/ directory.'
              : 'Nenhum save encontrado na pasta selecionada. Escolha a pasta da instalação ou a pasta data/ que contém os saves.',
            true,
          )
        }
      }
      return
    }
    case 'import-saves':
      try {
        await persistConfigNow()
        await invoke<string>('import_saves', {
          config: state.config,
          source: value,
        })
        showToast(
          getLang(state) === 'en'
            ? 'Save imported! Your previous save & settings were backed up automatically as a Safety Backup.'
            : 'Save importado com sucesso! Seu save e configs anteriores foram salvos em "Backup de Segurança".',
        )
        await refreshSaves()
      } catch (err) {
        showToast(String(err), true)
      }
      return

    case 'browse-path': {
      const isDir = el.dataset.dir === '1'
      const picked = await openDialog({
        directory: isDir,
        filters: isDir ? undefined : [{ name: 'Executable', extensions: ['exe'] }],
      })
      if (typeof picked === 'string') {
        const paths = state.config.paths as unknown as Record<string, string>
        paths[key] = picked
        await persistConfigNow()
        render()
        if (key === 'cacheDir') void refreshShaderCache()
        if (key === 'larpExe') void refreshRuntimes()
      }
      return
    }
  }
}

async function handleChange(el: HTMLInputElement | HTMLSelectElement): Promise<void> {
  const action = el.dataset.action
  if (!action || !state.config) return
  const key = el.dataset.key ?? ''
  const id = el.dataset.id ?? ''

  switch (action) {
    case 'launch-resolution':
      state.config.launch.resolution = el.value
      scheduleSaveConfig()
      render()
      return
    case 'set-gpu-adapter': {
      const token = el.value || 'auto'
      state.config.launch.gpuAdapter = token
      await persistConfigNow()
      try {
        state.hardware = await invoke<Hardware>('hardware_info', { gpuAdapter: token })
      } catch {
        // non-fatal
      }
      await refreshEngineInventory()
      await refreshShaderCacheQuick()
      const lang = getLang(state)
      const gpuName = state.hardware?.gpu ?? token
      if (state.engines?.modernUnsupported) {
        showToast(
          lang === 'en'
            ? `GPU set to ${gpuName} — Warning: Modern Engine is unsupported on this GPU (no hardware Mesh Shaders).`
            : `GPU definida para ${gpuName} — Aviso: Motor Modern não é suportado nesta GPU (sem Mesh Shaders em hardware).`,
          true,
        )
      } else {
        showToast(
          lang === 'en'
            ? `Active GPU: ${gpuName}${token === 'auto' ? ' (Auto)' : ''}`
            : `GPU ativa: ${gpuName}${token === 'auto' ? ' (Automático)' : ''}`,
        )
      }
      render()
      return
    }
    case 'launch-select': {
      const launch = state.config.launch as unknown as Record<string, unknown>
      launch[key] = el.value
      scheduleSaveConfig()
      return
    }
    case 'launch-mesh-ring':
      state.config.launch.meshRingMb = Number(el.value) || null
      scheduleSaveConfig()
      return
    case 'launch-subrender': {
      const parsed = Number(el.value)
      state.config.launch.subrenderWorkers =
        Number.isFinite(parsed) && parsed === 0
          ? 0
          : Math.min(8, Math.max(5, Math.trunc(parsed) || 0))
      scheduleSaveConfig()
      return
    }
    case 'launch-auto-backup-count': {
      const n = Math.max(0, Math.min(100, Number(el.value) || 0))
      state.config.launch.autoSaveBackupCount = n
      scheduleSaveConfig()
      showToast(
        n === 0
          ? tr('Backup automático ao fechar o jogo desativado.', 'Automatic backup on game exit disabled.')
          : tr(`Backup automático configurado para manter os últimos ${n} saves.`, `Automatic backup set to keep the last ${n} saves.`),
      )
      render()
      return
    }
    case 'launch-stream-budget':
    case 'launch-card-budget':
    case 'launch-ram-target': {
      const field = action === 'launch-card-budget' ? 'cardBudget' : action === 'launch-ram-target' ? 'ramTargetMb' : 'streamBudget'
      const n = el.value.trim() === '' ? null : Number(el.value)
      if ((el instanceof HTMLInputElement && !el.validity.valid) || (n !== null && (!Number.isSafeInteger(n) || n <= 0))) {
        el.value = String(state.config.launch[field] ?? '')
        showToast(tr('Informe um número inteiro positivo em MiB ou deixe em branco.', 'Enter a positive integer in MiB or leave blank.'), true)
        return
      }
      state.config.launch[field] = n
      scheduleSaveConfig()
      return
    }
    case 'shader-jobs':
      state.shaderJobs = el.value ? Number(el.value) : null
      return
    case 'select-release-tag':
      state.selectedReleaseTag = el.value
      render()
      return
    case 'mod-cfg-field': {
      const modId = el.dataset.id ?? ''
      const section = el.dataset.section ?? ''
      const fieldKey = el.dataset.key ?? ''
      const cfg = state.modConfigs[modId]
      if (!cfg) return
      const found = cfg.entries.find(
        (e) => e.section.toLowerCase() === section.toLowerCase() && e.key.toLowerCase() === fieldKey.toLowerCase(),
      )
      if (found) {
        found.value = el.value
      } else {
        cfg.entries.push({ section, key: fieldKey, value: el.value })
      }
      // Instant auto-save to the mod's .ini file so users never have to hunt for a Save button.
      if (state.config) {
        const snapshot = cfg.entries.map((e) => ({ ...e }))
        void invoke<ModConfigPayload>('save_mod_config', {
          config: state.config,
          id: modId,
          entries: snapshot,
        })
          .then((saved) => {
            state.modConfigs[modId] = saved
            showToast(tr(`Salvo em ${saved.fileName} ✓`, `Saved to ${saved.fileName} ✓`))
          })
          .catch((err) => {
            showToast(tr(`Erro ao salvar ${cfg.fileName}: ${err}`, `Failed to save ${cfg.fileName}: ${err}`), true)
          })
      }
      return
    }
    case 'toggle-force-retranslate':
      if (el instanceof HTMLInputElement) {
        state.forceRetranslate = el.checked
      }
      return
    case 'launch-haptics-gain':
      state.config.launch.hapticsGainDb = el.value === '' ? null : Number(el.value)
      scheduleSaveConfig()
      return
    case 'bind-num': {
      if (!state.bindings) return
      const n = Number(el.value)
      if (!Number.isFinite(n) || n <= 0) return
      const b = state.bindings.bindings as unknown as Record<string, unknown>
      b[key] = n
      try {
        state.bindings = await invoke<BindingsPayload>('save_bindings', {
          bindingsPath: state.config.paths.bindings,
          gameDir: state.config.paths.gameDir,
          bindings: state.bindings.bindings,
        })
      } catch (err) {
        showToast(String(err), true)
      }
      return
    }
    case 'bind-key': {
      if (!state.bindings) return
      const tokens = el.value
        .split(',')
        .map((s) => s.trim())
        .filter((s) => s.length > 0 && s.toLowerCase() !== 'none')
      state.bindings.bindings.keys[key] = tokens
      try {
        state.bindings = await invoke<BindingsPayload>('save_bindings', {
          bindingsPath: state.config.paths.bindings,
          gameDir: state.config.paths.gameDir,
          bindings: state.bindings.bindings,
        })
      } catch (err) {
        showToast(String(err), true)
      }
      render()
      return
    }
    case 'setting-upscaler_mode':
      await saveSetting('upscaler_mode', el.value)
      return
    case 'setting-any':
      await saveSetting(key, el.value)
      return
    case 'mod-repo-input':
      state.repoDrafts[id] = el.value
      return
    case 'path-input': {
      const paths = state.config.paths as unknown as Record<string, string>
      paths[key] = el.value.trim()
      scheduleSaveConfig()
      return
    }
  }
}

root.addEventListener('click', (ev) => {
  if (state.capturingBind) return
  const target = (ev.target as HTMLElement | null)?.closest<HTMLElement>('[data-action]')
  if (!target) return
  if (target.tagName === 'SELECT' || target.tagName === 'INPUT') return
  void handleClick(target)
})

// Global interactive keybind capture listeners (Keyboard + Mouse1..5 + Scroll Wheel).
window.addEventListener(
  'keydown',
  (ev) => {
    if (!state.capturingBind) {
      if ((ev.ctrlKey || ev.metaKey) && (ev.key.toLowerCase() === 'f' || ev.key.toLowerCase() === 'k')) {
        ev.preventDefault()
        if (state.showSpotlight) {
          state.showSpotlight = false
          render()
        } else {
          openSpotlight()
        }
        return
      }
      if (state.showSpotlight) {
        const matches = filterSpotlightItems(buildSpotlightCatalog(state), state.spotlightQuery, 12)
        if (ev.key === 'Escape') {
          ev.preventDefault()
          state.showSpotlight = false
          render()
          return
        }
        if (ev.key === 'ArrowDown' && matches.length > 0) {
          ev.preventDefault()
          state.spotlightIndex = (state.spotlightIndex + 1) % matches.length
          const listEl = document.getElementById('spotlight-results')
          if (listEl) listEl.innerHTML = renderSpotlightListHtml(state)
          return
        }
        if (ev.key === 'ArrowUp' && matches.length > 0) {
          ev.preventDefault()
          state.spotlightIndex = (state.spotlightIndex - 1 + matches.length) % matches.length
          const listEl = document.getElementById('spotlight-results')
          if (listEl) listEl.innerHTML = renderSpotlightListHtml(state)
          return
        }
        if (ev.key === 'Enter' && matches.length > 0) {
          ev.preventDefault()
          const idx = Math.min(Math.max(state.spotlightIndex, 0), matches.length - 1)
          activateSpotlightItem(matches[idx])
          return
        }
        return
      }
      if (
        ev.key === 'Escape' &&
        (state.showUpdateModal ||
          state.showFaqModal ||
          state.showPhasesModal ||
          state.showResetSaveModal ||
          state.showFactoryResetModal ||
          state.showPresetPreviewModal ||
          state.showBenchmarkModal)
      ) {
        const installing = Boolean(
          state.updateProgress && state.updateProgress.stage !== 'error' && state.updateProgress.stage !== 'done',
        )
        if (!installing) {
          state.showUpdateModal = false
          state.showFaqModal = false
          state.showPhasesModal = false
          state.showResetSaveModal = false
          state.showFactoryResetModal = false
          state.showPresetPreviewModal = false
          state.showBenchmarkModal = false
          render()
        }
      }
      return
    }
    ev.preventDefault()
    ev.stopPropagation()
    if (ev.code === 'Escape') {
      state.capturingBind = null
      render()
      showToast('Captura de tecla cancelada.')
      return
    }
    const token = mapKeyboardCodeToToken(ev)
    if (token) {
      void commitCapturedToken(token)
    } else {
      showToast(tr(`Tecla "${ev.code}" não suportada pelo jogo.`, `Key "${ev.code}" is not supported by the game.`), true)
    }
  },
  true,
)

window.addEventListener(
  'mousedown',
  (ev) => {
    if (!state.capturingBind) return
    const target = ev.target as HTMLElement | null
    // Clicking the active capture button itself cancels capture cleanly
    if (target?.closest('[data-action="start-bind-capture"]')) {
      ev.preventDefault()
      ev.stopPropagation()
      state.capturingBind = null
      render()
      return
    }
    ev.preventDefault()
    ev.stopPropagation()
    const token = mapMouseButtonToToken(ev.button)
    if (token) {
      void commitCapturedToken(token)
    }
  },
  true,
)

window.addEventListener(
  'contextmenu',
  (ev) => {
    if (state.capturingBind) {
      ev.preventDefault()
      ev.stopPropagation()
    }
  },
  true,
)

window.addEventListener(
  'wheel',
  (ev) => {
    if (!state.capturingBind) return
    ev.preventDefault()
    ev.stopPropagation()
    if (ev.deltaY === 0) return
    void commitCapturedToken(ev.deltaY < 0 ? 'WheelUp' : 'WheelDown')
  },
  { capture: true, passive: false },
)

root.addEventListener('change', (ev) => {
  const target = ev.target as HTMLElement | null
  if (target instanceof HTMLSelectElement && target.dataset.select === 'git-mod-asset') {
    state.gitModAsset = target.value
    return
  }
  if (target instanceof HTMLInputElement && target.dataset.input === 'discord-rpc-app-id' && state.config) {
    state.config.launch.discordRpcAppId = target.value.trim()
    void persistConfigNow()
    return
  }
  if (target instanceof HTMLInputElement || target instanceof HTMLSelectElement) {
    void handleChange(target)
  }
})

root.addEventListener('input', (ev) => {
  const target = ev.target as HTMLElement | null
  if (!(target instanceof HTMLInputElement)) return
  if (target.dataset.action === 'mod-repo-input') {
    const id = target.dataset.id ?? ''
    if (id) state.repoDrafts[id] = target.value
  } else if (target.dataset.input === 'git-mod-url') {
    state.gitModUrl = target.value
  } else if (target.dataset.input === 'discord-rpc-app-id' && state.config) {
    state.config.launch.discordRpcAppId = target.value.trim()
  } else if (target.dataset.action === 'save-search') {
    state.saveSearch = target.value
    const listEl = document.getElementById('save-cards-list')
    if (listEl) listEl.innerHTML = renderSaveCardsHtml(state)
  } else if (target.id === 'rename-slot-input') {
    state.renameDraft = target.value
  } else if (target.id === 'profile-name-input') {
    state.profileNameDraft = target.value
  } else if (target.id === 'profile-code-input') {
    state.profileCodeDraft = target.value
  } else if (target.id === 'import-profile-name-input') {
    if (state.pendingProfileImport) state.pendingProfileImport.nameDraft = target.value
  } else if (target.id === 'spotlight-search-input') {
    state.spotlightQuery = target.value
    state.spotlightIndex = 0
    const listEl = document.getElementById('spotlight-results')
    if (listEl) listEl.innerHTML = renderSpotlightListHtml(state)
  }
})

root.addEventListener('keydown', (ev) => {
  const target = ev.target as HTMLElement | null
  if (target instanceof HTMLInputElement && target.id === 'rename-slot-input') {
    if (ev.key === 'Enter' && state.renamingSlot) {
      ev.preventDefault()
      const btn = root.querySelector<HTMLElement>(
        `[data-action="commit-rename-slot"][data-id="${CSS.escape(state.renamingSlot)}"]`,
      )
      if (btn) void handleClick(btn)
    } else if (ev.key === 'Escape') {
      ev.preventDefault()
      state.renamingSlot = null
      state.renameDraft = ''
      render()
    }
  } else if (target instanceof HTMLInputElement && target.id === 'profile-name-input') {
    if (ev.key === 'Enter' && state.savingProfileSlot != null) {
      ev.preventDefault()
      const btn = root.querySelector<HTMLElement>(
        `[data-action="commit-save-profile"][data-value="${state.savingProfileSlot}"]`,
      )
      if (btn) void handleClick(btn)
    } else if (ev.key === 'Escape') {
      ev.preventDefault()
      state.savingProfileSlot = null
      state.profileNameDraft = ''
      render()
    }
  }
})

function normalizeShaderTier(raw?: string | null): ShaderTier {
  if (raw === 'essential' || raw === 'recommended' || raw === 'complete') return raw
  return 'essential'
}

async function init(): Promise<void> {
  const boot = await invoke<Bootstrap>('bootstrap')
  state.boot = boot
  state.config = boot.config
  state.shaderTier = normalizeShaderTier(boot.config?.launch?.shaderTier)
  state.definitions = boot.definitions
  state.hardware = boot.hardware
  state.engines = boot.engines ?? null
  state.settings = boot.settings
  state.lastSettingsMtime = boot.settingsMtime
  state.shaderCache = boot.shaderCache
  state.customProfiles =
    Array.isArray(boot.customProfiles) && boot.customProfiles.length === 5
      ? boot.customProfiles
      : [null, null, null, null, null]

  // First paint immediately shows hardware, settings, and live shader gate (< 50 ms).
  render()
  void refreshConfigSnapshot(true)

  await listen<ProcessStatus>('process-status', (ev) => {
    const wasActive = Boolean(state.processStatus?.active)
    state.processStatus = ev.payload
    render()
    if (wasActive && !ev.payload.active) {
      // Immediately pull any changes made in-game via F10 when the game closes!
      void syncSettingsFromDisk(true)
      void refreshShaderCache(true)
      void refreshBenchmarkStatus()
    }
  })

  // Lightweight idle settings.ini auto-sync every 15s (single stat() call = ~0% CPU, paused while playing)
  window.setInterval(() => {
    if (!state.config || state.processStatus?.active || state.shaderProgress?.active || state.capturingBind) {
      return
    }
    void syncSettingsFromDisk(true)
  }, 15_000)

  await listen<LogLine[]>('process-log', (ev) => {
    const ts = nowTime()
    const added: { source: string; text: string; category: 'game' | 'shaders'; timestamp: string }[] = []
    for (const line of ev.payload) {
      const item = {
        source: line.source,
        text: line.text,
        category: (line.source === 'shaders' ? 'shaders' : 'game') as 'game' | 'shaders',
        timestamp: ts,
      }
      state.logs.push(item)
      added.push(item)
    }
    if (state.logs.length > 1500) {
      state.logs = state.logs.slice(-1000)
    }
    if (!state.consoleOpen) {
      state.consoleUnread += ev.payload.length
    }
    patchConsoleLogsDom(added)
  })

  await listen<ShaderProgressEvent>('shader-progress', (ev) => {
    const wasActive = Boolean(state.shaderProgress?.active)
    if (!wasActive && ev.payload.active) {
      state.shaderBaseBlobs = state.shaderCache?.blobCount ?? 0
    }
    state.shaderProgress = ev.payload
    if (!ev.payload.active) {
      state.shaderBaseBlobs = null
      void refreshShaderCache(true)
      render()
      return
    }
    // Only do a full DOM render when compilation starts/transitions cleanly;
    // every progress tick patches the DOM in-place so scroll/hover/clicks stay 60 FPS smooth!
    if (!wasActive || !patchShaderProgressDom(ev.payload)) {
      render()
    }
  })

  await listen<RuntimeProgress>('runtime-progress', (ev) => {
    const prevId = state.downloadingRuntime
    const alreadyHadRow = Boolean(state.runtimeProgress[ev.payload.id])
    if (prevId && prevId !== ev.payload.id) {
      state.runtimeProgress = currentRuntime(ev.payload)
      state.downloadingRuntime = ev.payload.id
    } else {
      state.runtimeProgress[ev.payload.id] = ev.payload
    }
    // Patch progress DOM in-place so the Cancel button is NEVER destroyed mid-click!
    if ((!state.welcomeInstalling && !alreadyHadRow) || !patchRuntimeProgressDom(ev.payload)) {
      render()
    }
  })

  await listen<ModProgress>('mod-progress', (ev) => {
    state.modProgress[ev.payload.id] = ev.payload
    render()
  })

  await listen<UpdateProgress>('update-progress', (ev) => {
    const hadProg = Boolean(state.updateProgress)
    const stageChanged = state.updateProgress?.stage !== ev.payload.stage
    state.updateProgress = ev.payload
    if (!hadProg || stageChanged || !patchUpdateProgressDom(ev.payload)) {
      render()
    }
    if (ev.payload.stage === 'done') {
      const doneMsg = ev.payload.message
      window.setTimeout(() => {
        if (state.updateProgress?.stage === 'done' && state.updateProgress.message === doneMsg) {
          state.updateProgress = null
          render()
        }
      }, 3000)
    }
  })

  await listen<string>('saves-updated', () => {
    void refreshSaves()
  })

  // Non-blocking background hydration: exact shader stats (if needed or silent refresh),
  // runtimes, mods, PC Setup checks, automatic GitHub release check, and fast (<=3s) gameDir auto-detect on first boot.
  if (state.config && !state.config.launch.firstBootDone && !state.config.paths.gameDir) {
    state.detectingGameDir = true
    render()
    void invoke<string | null>('auto_detect_game_dir')
      .then((found) => {
        state.detectingGameDir = false
        if (found && state.config && !state.config.paths.gameDir) {
          state.config.paths.gameDir = found
          state.detectedGameDir = found
        }
        render()
      })
      .catch(() => {
        state.detectingGameDir = false
        render()
      })
  }
  void refreshShaderCache(true)
  void refreshRuntimes(true)
  void refreshBenchmarkStatus(false, true)
  void refreshMods(true)
  void refreshPcChecks(true)
  void checkUpdates(true)

  // Gentle background update check every 30 minutes while the launcher stays open & idle.
  window.setInterval(() => {
    if (
      state.processStatus?.active ||
      state.shaderProgress?.active ||
      state.updateProgress ||
      state.checkingUpdate ||
      state.updateInfo?.updateAvailable
    ) {
      return
    }
    void checkUpdates(true)
  }, 30 * 60 * 1000)
}

void init().catch((err) => {
  root.innerHTML = `<div style="padding:24px;color:#fb7185;font-family:monospace">Fatal error starting reMono Launcher: ${String(err)}</div>`
})
