import type {
  BenchmarkStatus,
  BindingsPayload,
  Bootstrap,
  CacheVerifyReport,
  Config,
  ConfigSnapshotInfo,
  CustomProfileInfo,
  Definition,
  EngineInventory,
  Hardware,
  InspectedGitMod,
  Lang,
  LogFilter,
  ModConfigPayload,
  ModProgress,
  ModsPayload,
  PhaseInfo,
  ProcessStatus,
  ProfileImportPreview,
  ProfileImportReport,
  ReleaseEntry,
  RuntimePackage,
  RuntimeProgress,
  SaveKindFilter,
  SaveSlotsPayload,
  SaveSource,
  SettingsSubTab,
  SetupCheck,
  SetupSubTab,
  ShaderCacheStatus,
  ShaderProgressEvent,
  ShaderTier,
  StoredLogLine,
  Tab,
  UpdateInfo,
  UpdateProgress,
  Values,
} from './types'

export interface PendingUac {
  checkId: string
  title: string
  detail: string
  reboot: boolean
}

export interface PendingSaveAction {
  kind: 'restore-slot' | 'restore-latest' | 'import-zip'
  title: string
  slotName?: string
  zipPath?: string
  saveFiles?: number
  configFiles: string[]
  includeConfig: boolean
}

export interface PendingDeleteConfirm {
  kind: 'save-slot' | 'custom-profile'
  id: string
  slot?: number
  title: string
  detail: string
  step: 1 | 2
}

export interface PendingModUpdate {
  id: string
  name: string
  currentVersion: string
  latestVersion: string
  loading: boolean
  notes: string
  htmlUrl: string | null
  error: string | null
}

export interface AppState {
  boot: Bootstrap | null
  config: Config | null
  settings: Values
  definitions: Definition[]
  hardware: Hardware | null
  engines: EngineInventory | null
  installingComponent: string | null
  tab: Tab
  setupSub: SetupSubTab
  settingsSub: SettingsSubTab
  consoleOpen: boolean
  consoleFilter: LogFilter
  consoleAutoScroll: boolean
  consoleUnread: number
  logs: StoredLogLine[]
  processStatus: ProcessStatus | null
  shaderCache: ShaderCacheStatus | null
  shaderBaseBlobs: number | null
  shaderTier: ShaderTier
  shaderJobs: number | null
  forceRetranslate: boolean
  promptShaderTierChoice: boolean
  shaderProgress: ShaderProgressEvent | null
  gitModUrl?: string
  gitModAsset?: string
  inspectedGitMod?: InspectedGitMod | null
  verifyReport: CacheVerifyReport | null
  /** Cache maintenance running now; its button shows progress and both are locked. */
  cacheTask: 'verify' | 'repair' | null
  /** Result of the last repair, shown with the integrity report. */
  repairResult: { removed: number; freedBytes: number } | null
  phasesInfo: PhaseInfo[]
  showPhasesModal: boolean
  showFaqModal: boolean
  showResetSaveModal: boolean
  showFactoryResetModal: boolean
  factoryResetIncludeGame: boolean
  showPresetPreviewModal: boolean
  presetPreviewFg: boolean
  showUpdateModal: boolean
  showBenchmarkModal: boolean
  showSpotlight: boolean
  spotlightQuery: string
  spotlightIndex: number
  highlightKey: string | null
  checkingModUpdates: boolean
  updateBannerRevealed: boolean
  updateInfo: UpdateInfo | null
  updateProgress: UpdateProgress | null
  updateCheckError: string | null
  checkingUpdate: boolean
  releasesList: ReleaseEntry[] | null
  loadingReleases: boolean
  selectedReleaseTag: string
  installingReleaseTag: string | null
  mods: ModsPayload | null
  modProgress: Record<string, ModProgress>
  expandedGuides: Record<string, boolean>
  expandedModConfigs: Record<string, boolean>
  modConfigs: Record<string, ModConfigPayload>
  repoDrafts: Record<string, string>
  pcChecks: SetupCheck[]
  checkingPc: boolean
  applyingPcFixId: string | null
  runtimes: RuntimePackage[]
  runtimeProgress: Record<string, RuntimeProgress>
  downloadingRuntime: string | null
  cancellingRuntime: boolean
  detectingGameDir: boolean
  detectedGameDir: string | null
  welcomeAutoInstallDeps: boolean
  welcomeInstalling: boolean
  bindings: BindingsPayload | null
  saveSlots: SaveSlotsPayload | null
  importableSaves: SaveSource[]
  saveSearch: string
  saveFilter: SaveKindFilter
  renamingSlot: string | null
  renameDraft: string
  pendingSaveAction: PendingSaveAction | null
  pendingDeleteConfirm: PendingDeleteConfirm | null
  pendingModUpdate: PendingModUpdate | null
  pendingUac: PendingUac | null
  toast: { text: string; error: boolean } | null
  busyAction: string | null
  allowBypassShaderGate: boolean
  /** Active interactive keybind capture target (`{ action, mode }`) when listening for keyboard/mouse/wheel. */
  capturingBind: { action: string; append: boolean } | null
  lastSettingsMtime: number
  benchmarkStatus: BenchmarkStatus | null
  benchmarkBusy: boolean
  diagIncludePresentmon: boolean
  benchmarkNotice: { text: string; tone: 'ok' | 'info' } | null
  configSnapshot: ConfigSnapshotInfo | null
  customProfiles: (CustomProfileInfo | null)[]
  savingProfileSlot: number | null
  profileNameDraft: string
  importingCodeOpen: boolean
  importingCodeSlot: number | null
  profileCodeDraft: string
  pendingProfileImport: {
    preview: ProfileImportPreview
    targetSlot: number | null
    /** `'slot'` saves into `targetSlot` (1..5), `'apply-only'` applies directly without overwriting any slot. */
    mode: 'slot' | 'apply-only'
    /** Also apply immediately after saving to a slot. */
    applyNow: boolean
    /** Editable profile name (max 32 chars). */
    nameDraft: string
    /** 1 = review list & compatibility; 2 = double confirmation step. */
    step: 1 | 2
    /** Show all raw changed keys toggle inside the preview list. */
    showAllSettings: boolean
  } | null
  profileCompatReport: { context: 'import' | 'load'; report: ProfileImportReport } | null
  activeCustomProfileSlot: number | null
}

export function createInitialState(): AppState {
  return {
    boot: null,
    config: null,
    settings: {},
    definitions: [],
    hardware: null,
    engines: null,
    installingComponent: null,
    tab: 'home',
    setupSub: 'pc',
    settingsSub: 'principais',
    consoleOpen: false,
    consoleFilter: 'all',
    consoleAutoScroll: true,
    consoleUnread: 0,
    logs: [],
    processStatus: null,
    shaderCache: null,
    shaderBaseBlobs: null,
    shaderTier: 'essential',
    shaderJobs: null,
    forceRetranslate: false,
    promptShaderTierChoice: false,
    shaderProgress: null,
    verifyReport: null,
    cacheTask: null,
    repairResult: null,
    phasesInfo: [],
    showPhasesModal: false,
    showFaqModal: false,
    showResetSaveModal: false,
    showFactoryResetModal: false,
    factoryResetIncludeGame: true,
    showPresetPreviewModal: false,
    presetPreviewFg: false,
    showUpdateModal: false,
    showBenchmarkModal: false,
    showSpotlight: false,
    spotlightQuery: '',
    spotlightIndex: 0,
    highlightKey: null,
    checkingModUpdates: false,
    updateBannerRevealed: false,
    updateInfo: null,
    updateProgress: null,
    updateCheckError: null,
    checkingUpdate: false,
    releasesList: null,
    loadingReleases: false,
    selectedReleaseTag: '',
    installingReleaseTag: null,
    mods: null,
    modProgress: {},
    expandedGuides: {},
    expandedModConfigs: {},
    modConfigs: {},
    repoDrafts: {},
    pcChecks: [],
    checkingPc: false,
    applyingPcFixId: null,
    runtimes: [],
    runtimeProgress: {},
    downloadingRuntime: null,
    cancellingRuntime: false,
    detectingGameDir: false,
    detectedGameDir: null,
    welcomeAutoInstallDeps: true,
    welcomeInstalling: false,
    bindings: null,
    saveSlots: null,
    importableSaves: [],
    saveSearch: '',
    saveFilter: 'all',
    renamingSlot: null,
    renameDraft: '',
    pendingSaveAction: null,
    pendingDeleteConfirm: null,
    pendingModUpdate: null,
    pendingUac: null,
    toast: null,
    busyAction: null,
    allowBypassShaderGate: false,
    capturingBind: null,
    lastSettingsMtime: 0,
    benchmarkStatus: null,
    benchmarkBusy: false,
    diagIncludePresentmon: false,
    benchmarkNotice: null,
    configSnapshot: null,
    customProfiles: [null, null, null, null, null],
    savingProfileSlot: null,
    profileNameDraft: '',
    importingCodeOpen: false,
    importingCodeSlot: null,
    profileCodeDraft: '',
    pendingProfileImport: null,
    profileCompatReport: null,
    activeCustomProfileSlot: null,
  }
}

export function getLang(s: AppState): Lang {
  const raw = s.config?.launch.language?.toLowerCase() ?? ''
  if (raw.startsWith('pt')) return 'pt-BR'
  if (raw.startsWith('en')) return 'en'
  return typeof navigator !== 'undefined' && navigator.language?.toLowerCase().startsWith('pt') ? 'pt-BR' : 'en'
}

export function esc(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

export function fmtBytes(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let v = bytes
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v >= 100 ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2)} ${units[i]}`
}

export function fmtNum(n: number | null | undefined): string {
  if (n == null) return '0'
  return n.toLocaleString()
}

export function fmtEta(sec: number | null | undefined): string {
  if (sec == null || !Number.isFinite(sec) || sec <= 0) return '--'
  const h = Math.floor(sec / 3600)
  const m = Math.floor((sec % 3600) / 60)
  const s = Math.floor(sec % 60)
  if (h > 0) return `${h}h ${String(m).padStart(2, '0')}m`
  if (m > 0) return `${m}m ${String(s).padStart(2, '0')}s`
  return `${s}s`
}

export function fmtEpoch(epoch: number): string {
  if (!epoch) return '--'
  try {
    return new Date(epoch * 1000).toLocaleString()
  } catch {
    return String(epoch)
  }
}

export function nowTime(): string {
  const d = new Date()
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}:${String(d.getSeconds()).padStart(2, '0')}`
}
