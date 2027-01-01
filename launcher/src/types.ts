export type Values = Record<string, string>
export type Lang = 'pt-BR' | 'en'
export type Tab = 'home' | 'settings' | 'controls' | 'saves' | 'mods' | 'benchmarks' | 'shaders' | 'setup' | 'credits'
export type SetupSubTab = 'pc' | 'runtimes'
export type SettingsSubTab = 'principais' | 'upscaling' | 'otimizacoes' | 'desempenho' | 'avancado'
export type ProcessKind = 'play' | 'shaders' | 'profile'
export type ShaderTier = 'essential' | 'basic' | 'recommended' | 'complete'
export type LogFilter = 'all' | 'game' | 'shaders'
export type SaveKindFilter = 'all' | 'pinned' | 'checkpoint' | 'auto' | 'manual'

export interface Paths {
  gameDir: string
  larpExe: string
  dataDir: string
  cacheDir: string
  bindings: string
  shaderReplace: string
}

export interface CommunityConfig {
  fluxerUrl: string
  gitUrl: string
  modsRegistryUrl: string
}

export type EngineKind = 'modern' | 'legacy'
export type EngineMode = 'auto' | 'modern' | 'legacy'

export interface EngineSlotInfo {
  kind: EngineKind
  installed: boolean
  exePath: string | null
  dllPresent: boolean
  cacheDir: string
  version: string | null
  buildId: string | null
  translatorId: string | null
  packAbi: string | null
}

export interface EngineInventory {
  mode: EngineMode | string
  recommended: EngineKind
  effective: EngineKind
  reasonPt: string
  reasonEn: string
  modernUnsupported: boolean
  modernWarningPt: string | null
  modernWarningEn: string | null
  modern: EngineSlotInfo
  legacy: EngineSlotInfo
}

export interface ComponentUpdateStatus {
  id: 'launcher' | 'modern' | 'legacy' | string
  installedVersion: string | null
  latestVersion: string
  installed: boolean
  updateAvailable: boolean
  requiresRestart: boolean
  assetName: string
  assetUrl: string
  assetSize: number
  sha256: string
  translatorId: string | null
  packAbi: string | null
}

export interface LaunchOptions {
  engineMode?: EngineMode | string
  gpuAdapter?: string
  console: string
  resolution: string
  skipIntro: boolean
  loadingArt: boolean
  streamBudget: number | null
  cardBudget: number | null
  ramTargetMb: number | null
  dlssPreset: string
  dlssInt8: string
  rt: string
  rrToksvig: string
  vrsMode?: string
  mipBias: number | null
  subrenderWorkers: number
  lazyPipelines: boolean
  lowVramFg: boolean
  forceMeshEmulation: boolean
  meshRingMb: number | null
  preloadNoDepth: string
  shaderTier: ShaderTier | string
  shaderWarmProfile: string
  highPriority: boolean
  processPriority: string
  perfOverlay: boolean
  perfOverlayMode: string
  perfOverlayCorner: string
  perfMemUnit: string
  perfGraphStyle: string
  overlayTheme: string
  hotkeyModifier?: string
  oneQueue: boolean
  heapScatter: boolean
  sendAsPrepared: boolean
  frameLatency: number
  rebarDirectMode: 'auto' | 'on' | 'off' | string
  remonoOptOverrides: Record<string, boolean>
  noMods: boolean
  ultrawide: boolean
  allowTearing: boolean
  vsync: boolean
  asyncCompute: boolean
  audioAsync: boolean
  weatherFix: boolean
  psDriverMode: string
  dsTriggersMode: string
  dsTriggers: boolean
  dsTriggerStrength: string
  dsTriggerRumble: string
  dsLightbar: string
  dsHapticsMode: string
  dsHaptics: boolean
  hapticsGainDb: number | null
  dsTouchpad: string
  dstorageCacheGb: number | null
  useMfgUnlocker: boolean
  useAnrOptiscaler?: boolean
  mfgUnlocker: string
  keepGameplayLogs: boolean
  diagnosticCapture: boolean
  cardTimes?: boolean
  diagnosticPresentmon: boolean
  firstBootDone: boolean
  language: string
  uiMode: 'simple' | 'advanced' | string
  autoSaveBackupCount: number
  includePrereleases: boolean
  discordRpc?: boolean
  discordRpcAppId?: string
}

export interface Theme {
  preset: string
  colors: Values
}

export interface Config {
  paths: Paths
  launch: LaunchOptions
  theme: Theme
  community: CommunityConfig
  modRepoOverrides: Record<string, string>
}

export interface Definition {
  key: string
  label: string
  description: string
  choices: string[]
  defaultDetail: string | null
  advanced: boolean
  launchOnly: boolean
}

export interface CustomProfileInfo {
  slot: number
  name: string
  savedAt: number
  console: string
  ps5Pro: boolean
  resolution: string
  rt: string
  upscaler: string
  fg: string
  fpsCap: string
}

export interface ProfileCompatIssue {
  key: string
  kind: 'newer_version' | 'unknown' | 'reset_default' | 'adjusted' | 'hardware_adjusted' | string
  from: string | null
  to: string | null
  reason: string
}

export interface ProfileImportReport {
  slot: number
  profileName: string
  sourceVersion: string | null
  newerVersion: boolean
  appliedSettings: number
  issues: ProfileCompatIssue[]
}

export interface ProfileImportPreview {
  profileName: string
  sourceVersion: string | null
  newerVersion: boolean
  suggestedSlot: number | null
  allSlotsFull: boolean
  info: CustomProfileInfo
  launch: LaunchOptions
  settings: Values
  issues: ProfileCompatIssue[]
}

export interface CommittedImportProfile {
  savedSlot: number | null
  customProfiles: (CustomProfileInfo | null)[]
  applied: boolean
  config: Config | null
  settings: Values | null
  snapshot: ConfigSnapshotInfo | null
}

export interface LoadedCustomProfile {
  config: Config
  settings: Values
  profile: CustomProfileInfo
  report: ProfileImportReport
}

export interface Bootstrap {
  appVersion: string
  baseDir: string
  config: Config
  configPath: string
  defaultLaunch: LaunchOptions
  definitions: Definition[]
  notice: string | null
  hardware: Hardware
  settings: Values
  settingsMtime: number
  shaderCache: ShaderCacheStatus
  engines?: EngineInventory
  customProfiles: (CustomProfileInfo | null)[]
}

export interface GpuAdapter {
  index: number
  token: string
  name: string
  vramBytes: number
  vendorId: number
  deviceId: number
  supportsRt: boolean
  supportsDlss: boolean
  supportsMeshShaders: boolean
  supportsBarycentrics: boolean | null
  supportsRebar: boolean
  isIntelArc: boolean
  rebarBiosEnabled: boolean | null
  rebarBarBytes: number | null
  isIntegrated: boolean
}

export interface Hardware {
  gpu: string | null
  vramBytes: number | null
  gpus: GpuAdapter[]
  selectedGpuToken: string
  activeGpuIndex: number | null
  multiGpu: boolean
  cpuName: string | null
  logicalCores: number
  totalRamBytes: number | null
  availRamBytes: number | null
  os: string
  osBuild: number
  recommendedPreload: string
  rebarRecommended: boolean
  rebarBiosEnabled: boolean | null
  rebarBarBytes: number | null
  desktopWidth: number | null
  desktopHeight: number | null
  supportsRt: boolean
  supportsDlss: boolean
  supportsMeshShaders: boolean
  supportsBarycentrics: boolean | null
  supportsRebar: boolean
  isIntelArc: boolean
}

export interface FrametimeBucket {
  tSec: number
  meanMs: number
  p5Ms: number
  p95Ms: number
  maxMs: number
  hitches: number
}

export interface SessionTelemetry {
  vramPeakMb: number | null
  vramBudgetMb: number | null
  l0SpillActive: boolean
  noRtActive: boolean
  pipelinesLoaded: number | null
  logFile: string | null
}

export interface AdviceItem {
  severity: 'ok' | 'info' | 'warn' | 'critical' | string
  titlePt: string
  titleEn: string
  bodyPt: string
  bodyEn: string
  actionHint: string | null
}

export interface BenchmarkSummary {
  csvPath: string
  fileName: string
  source: 'presentmon' | 'ftbin' | string
  createdAtMs: number
  frames: number
  durationSecs: number
  avgFps: number
  low1Fps: number
  low01Fps: number
  minFps: number
  maxFps: number
  p5Ms: number
  medianMs: number
  p95Ms: number
  maxMs: number
  hitches50ms: number
  hitches100ms: number
  appVersion: string
  gpu: string | null
  resolution: string
  upscaler: string
  console: string
  peakRamGb: number | null
  buckets: FrametimeBucket[]
}

export interface BenchmarkStatus {
  presentmonInstalled: boolean
  presentmonPath: string | null
  benchmarksDir: string
  latest: BenchmarkSummary | null
  lastSession: BenchmarkSummary | null
  telemetry: SessionTelemetry | null
  advice: AdviceItem[]
}

export interface ConfigSnapshotInfo {
  savedAt: number
  reason: string
  console: string
  resolution: string
}

export interface ProcessStatus {
  kind: ProcessKind
  active: boolean
  message: string
  done: number | null
  total: number | null
  failed: boolean
}

export interface LogLine {
  source: string
  text: string
}

export interface StoredLogLine extends LogLine {
  category: 'game' | 'shaders'
  timestamp: string
}

export interface RuntimePackage {
  id: string
  title: string
  detail: string
  folder: string
  status: 'Verified' | 'Installed' | 'Missing'
  missing: string[]
  mismatched: string[]
}

export interface RuntimeProgress {
  id: string
  message: string
  bytes: number
  total: number | null
}

export interface ReleaseEntry {
  tag: string
  version: string
  name: string
  prerelease: boolean
  publishedAt: string
  assetName: string | null
  assetKind: string
  assetSize: number | null
  isCurrent: boolean
  installable: boolean
}

export interface UpdateInfo {
  currentVersion: string
  latestVersion: string
  hasPublishedRelease: boolean
  isPrerelease: boolean
  updateAvailable: boolean
  releaseName: string
  releaseUrl: string
  notes: string
  assetName: string | null
  assetKind: string
  assetUrl: string | null
  assetSize: number | null
  checksumsUrl: string | null
  source: string
  scope?: string | null
  componentUpdates?: ComponentUpdateStatus[]
}

export interface UpdateProgress {
  stage: string
  message: string
  bytes: number
  total: number | null
}

export interface CompilerCheckpoint {
  tier: ShaderTier
  stage: string
  done: number
  total: number
  made: number
  cached: number
  failed: number
  completed: boolean
}

export interface ShaderCacheStatus {
  engine?: EngineKind | string
  dxilCount: number
  dxilBytes: number
  blobCount: number
  blobBytes: number
  listedPipelines: number
  drawnPipelines: number
  hasMinimumShaders: boolean
  stage1Ready: boolean
  predictorAvailable: boolean
  cacheOutdated: boolean
  outdatedReason: string | null
  cacheNeedsRetranslate?: boolean
  orphanBlobsDetected?: boolean
  checkpoint: CompilerCheckpoint | null
  statsExact: boolean
  modernPackReady?: boolean
  modernRawPackReady?: boolean
  modernPackBytes?: number
  modernPackAbiOk?: boolean
}

export interface ShaderProgressEvent {
  active: boolean
  tier: ShaderTier
  stage: string
  phaseTitle: string
  phase?: number | null
  done: number
  total: number
  made: number
  cached: number
  failed: number
  ratePerSec: number
  etaSeconds: number | null
  finished: boolean
  error: string | null
}

export interface CacheRepairReport {
  scannedDxils: number
  removedCorruptDxils: number
  scannedBlobs: number
  removedCorruptBlobs: number
  freedBytes: number
}

export interface CacheVerifyReport {
  totalShaders: number
  corruptShaders: number
  totalBlobs: number
  corruptBlobs: number
  listedPipelines: number
  drawnPipelines: number
  totalBytes: number
  tempLeftovers: number
}

export interface PhaseInfo {
  phase: number
  tier: string
  title: string
  approxCount: string
  description: string
}

export interface ModGuide {
  hotkey: string
  ptBr: string
  en: string
}

export interface ModEntry {
  id: string
  name: string
  category: string
  descriptionPt: string
  descriptionEn: string
  defaultRepo: string
  remoteDefaultRepo: string | null
  customRepo: string | null
  effectiveRepo: string
  installed: boolean
  enabled: boolean
  installedVersion: string | null
  latestVersion: string | null
  updateAvailable: boolean
  installedFiles: string[]
  isCoopBundle: boolean
  coopLauncherReady: boolean
  configFile: string | null
  guide: ModGuide
}

export interface ModConfigEntry {
  section: string
  key: string
  value: string
}

export interface ModConfigPayload {
  modId: string
  fileName: string
  path: string
  entries: ModConfigEntry[]
}

export interface LocalModFile {
  name: string
  enabled: boolean
  sizeBytes: number
}

export interface RootProxyMod {
  name: string
  relPath: string
  sizeBytes: number
}

export interface ModReleaseNotes {
  id: string
  tagName: string
  body: string
  htmlUrl: string | null
}

export interface CustomModEntry {
  id: string
  name: string
  repoUrl: string
  layout: 'dllAsi' | 'viseBundle' | 'companionFolder'
  version: string | null
  latestVersion: string | null
  updateAvailable: boolean
  enabled: boolean
  files: string[]
  folder: string | null
  assetName: string | null
}

export interface InspectedGitAsset {
  name: string
  sizeBytes: number
}

export interface InspectedGitMod {
  slug: string
  suggestedName: string
  repoUrl: string
  tagName: string
  body: string
  htmlUrl: string | null
  assets: InspectedGitAsset[]
}

export interface ModsPayload {
  modsDir: string
  curated: ModEntry[]
  custom?: CustomModEntry[]
  localFiles: LocalModFile[]
  rootProxyFiles?: RootProxyMod[]
  fastermpDetected?: boolean
  registrySynced: boolean
}

export interface ModProgress {
  id: string
  stage: string
  message: string
}

export interface SetupCheck {
  id: string
  title: string
  status: 'ok' | 'warn' | 'bad' | 'info'
  detail: string
  fix: string | null
  admin: boolean
  reboot: boolean
}

export interface SaveSource {
  dataDir: string
  label: string
  slots: number
  newest: number
}

export interface SaveSlot {
  name: string
  path: string
  files: number
  sizeBytes: number
  modifiedEpoch: number
  createdEpoch: number
  gameSaveEpoch: number
  kind: 'checkpoint' | 'auto' | 'manual' | string
  hasConfig: boolean
  pinned: boolean
}

export interface TogglePinReply {
  pinned: boolean
  payload: SaveSlotsPayload
}

export interface SaveSlotsPayload {
  activeSavesDir: string
  activeFiles: number
  activeBytes: number
  activeModifiedEpoch: number
  slots: SaveSlot[]
}

export interface RestoreSlotReply {
  restoredConfigs: string[]
  payload: SaveSlotsPayload
}

export interface QuickSaveReply {
  slotName: string
  restoredConfigs: string[]
  payload: SaveSlotsPayload
}

export interface ExportZipReply {
  saveFiles: number
  configFiles: string[]
}

export interface SaveZipInfo {
  saveFiles: number
  hasConfig: boolean
  configFiles: string[]
}

export interface ImportZipReply {
  files: number
  restoredConfigs: string[]
  payload: SaveSlotsPayload
}

export interface Bindings {
  sensitivity: number
  nativeAim: boolean
  aimSensitivity: number
  invertY: boolean
  menuMouse: boolean
  prompts: string
  keyboardDriving: boolean
  vehicleAutoCenter: string
  nativeActions: boolean
  wheelWeaponSwitch: boolean
  sprintMode: string
  keys: Record<string, string[]>
}

export interface BindingsPayload {
  path: string
  exists: boolean
  bindings: Bindings
}
