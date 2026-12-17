export type ToneId = "technical" | "austere" | "utilitarian" | "luxury" | "eink" | "analytics";

export type AccountColorId =
  | "cobalt"
  | "emerald"
  | "amber"
  | "violet"
  | "coral"
  | "cyan"
  | "magenta"
  | "lime";

export interface QuotaBucket {
  id: string;
  name: string;
  window: string;
  remainingFraction: number;
  remainingPct: number;
  resetTime: string | null;
  description: string | null;
}

export interface QuotaGroup {
  name: string;
  description: string | null;
  buckets: QuotaBucket[];
}

export interface QuotaSnapshot {
  fetchedAtMs: number;
  status: string;
  error: string | null;
  description: string | null;
  groups: QuotaGroup[];
}

export interface AccountSummary {
  id: string;
  email: string;
  label: string;
  authMethod: string;
  color: AccountColorId | string;
  isActive: boolean;
  createdAtMs: number;
  updatedAtMs: number;
  lastQuota: QuotaSnapshot | null;
}

export interface NativeLoginStatus {
  signedIn: boolean;
  email: string | null;
  authMethod: string | null;
  source: string;
  savedAccountId: string | null;
}

export interface ModelTokenStat {
  model: string;
  displayName: string;
  source: string;
  turns: number;
  inputTokens: number;
  cacheReadTokens: number;
  outputTokens: number;
}

export interface SessionStat {
  conversationId: string;
  title: string;
  source: string;
  workspace: string;
  lastModified: string;
  stepCount: number;
  isBusy: boolean;
  inputTokens: number;
  cacheReadTokens: number;
  outputTokens: number;
  primaryModel: string;
  estimatedCostUsd: number;
  cacheSavedUsd: number;
  currentContext: number;
  peakContext: number;
  contextWindowLimit: number;
  contextCompactAt: number;
  contextNewSessionAt: number;
  contextWindowPct: number;
  compactionCount: number;
  recentCachePct: number;
  optimumScore: number;
  optimumState: string;
  recommendedAction: string;
  actionReason: string;
  contextSparkline: number[];
}

export interface TelemetrySummary {
  scannedAtMs: number;
  fiveHourTurns: number;
  fiveHourInputTokens: number;
  fiveHourCacheReadTokens: number;
  fiveHourOutputTokens: number;
  fiveHourCostUsd: number;
  todayTurns: number;
  todayInputTokens: number;
  todayCacheReadTokens: number;
  todayOutputTokens: number;
  todayCostUsd: number;
  weekTurns: number;
  weekInputTokens: number;
  weekCacheReadTokens: number;
  weekOutputTokens: number;
  weekCostUsd: number;
  weekCacheSavedUsd: number;
  cacheHitPct: number;
  activeSessions: number;
  claudeActiveModel: string | null;
  agyActiveModel: string | null;
  models: ModelTokenStat[];
  recentSessions: SessionStat[];
}

export interface CompactionEvent {
  stepIndex: number;
  beforeTokens: number;
  afterTokens: number;
  reductionPct: number;
  explicit: boolean;
}

export interface ContextTimelinePoint {
  stepIndex: number;
  totalInputTokens: number;
  cachedTokens: number;
  uncachedInputTokens: number;
  outputTokens: number;
  windowPct: number;
  cacheHitPct: number;
  isCompaction: boolean;
  isCacheReset: boolean;
}

export interface OptimumSummary {
  state: string;
  label: string;
  score: number;
  currentContext: number;
  ctxPct: number;
  windowPct: number;
  recommendedAction: string;
  actionTitle: string;
  actionGuide: string;
  contextWindowLimit: number;
  autoCompactAt: number;
  ctxCompactThreshold: number;
  ctxNewSessionThreshold: number;
  compactionCount: number;
  avgCtxGrowthPerStep: number;
  estStepsToCompact: number | null;
  estStepsToNewSession: number | null;
  estStepsToAutoCompact: number | null;
  cacheResetStep: number | null;
  marginalCost: number;
  meanCost: number;
  recentCachePct: number;
  deltaUncached: number;
  reason: string;
}

export interface CostTrendSummary {
  minCost: number;
  maxCost: number;
  meanCost: number;
  cvPct: number;
  volatilityLabel: string;
  slopePerStep: number;
  firstHalfAvg: number;
  secondHalfAvg: number;
  halfChangePct: number;
  trendState: string;
  trendLabel: string;
  summary: string;
}

export interface SessionStepPoint {
  stepIndex: number;
  model: string;
  uncachedInputTokens: number;
  cachedTokens: number;
  outputTokens: number;
  totalInputTokens: number;
  deltaContext: number;
  cacheHitPct: number;
  inputCost: number;
  cacheCost: number;
  outputCost: number;
  totalCost: number;
  cacheSaved: number;
  tools: string[];
}

export interface SessionModelBreakdown {
  model: string;
  displayName: string;
  steps: number;
  inputTokens: number;
  cachedTokens: number;
  outputTokens: number;
  cost: number;
}

export interface SessionToolStat {
  name: string;
  count: number;
}

export interface SessionAnalyticsReport {
  sessionId: string;
  title: string;
  source: string;
  primaryModel: string;
  userTurns: number;
  tokenSteps: number;
  toolCalls: number;
  errorCount: number;
  durationSeconds: number;
  usdToVnd: number;
  inputTokens: number;
  uncachedInputTokens: number;
  cachedTokens: number;
  outputTokens: number;
  totalTokens: number;
  cacheHitPct: number;
  peakContext: number;
  currentContext: number;
  ctxCrit: number;
  contextWindowLimit: number;
  autoCompactAt: number;
  ctxCompactThreshold: number;
  ctxNewSessionThreshold: number;
  compactionCount: number;
  compactions: CompactionEvent[];
  contextTimeline: ContextTimelinePoint[];
  totalCost: number;
  inputCost: number;
  cacheCost: number;
  outputCost: number;
  cacheSaved: number;
  costPerTurn: number;
  optimum: OptimumSummary;
  costTrend: CostTrendSummary;
  models: SessionModelBreakdown[];
  tools: SessionToolStat[];
  steps: SessionStepPoint[];
}

export interface AppSettings {
  tone: ToneId;
  pinned: boolean;
  compactMode: boolean;
  gridView: boolean;
  autoRefreshOnTurn: boolean;
  inactiveSyncMinutes: number;
  orcaStatuslineEnabled: boolean;
  fontScale: number;
  sessionStepLimit: number;
  syncOrcaOnSwitch: boolean;
  policySafeMode: boolean;
  einkEnabled: boolean;
  einkDeviceId: string;
  einkDeviceName: string;
  einkAutoSyncMinutes: number;
  einkWarnPct: number;
  einkFlip180: boolean;
  einkUseFlashSlot: boolean;
  einkFooterText: string;
  einkLayout: "portrait_calendar" | "landscape_dashboard";
  customCaCertPath: string;
  windowWidth: number | null;
  windowHeight: number | null;
  hostServerEnabled: boolean;
  hostServerPort: number;
  hostServerToken: string;
  remoteHostName: string;
  remoteHostUrl: string;
  remoteHostToken: string;
  remoteOrcaEnv: string;
}

export interface OrcaEnvInfo {
  id: string;
  name: string;
}

export interface OrcaLiveAgent {
  orcaSessionId: string | null;
  terminalHandle: string | null;
  kind: string;
  agent: string;
  state: string;
  workspace: string;
  repo: string;
  title: string | null;
  lastMessage: string | null;
  updatedAt: number;
}

export interface OrcaSearchHit {
  sessionId: string;
  agent: string;
  title: string;
  snippet: string;
  updatedAt: string;
  workspace: string;
}

export interface RemoteHostSnapshot {
  configured: boolean;
  connected: boolean;
  hostName: string | null;
  hostOs: string | null;
  fetchedAtMs: number;
  error: string | null;
  telemetry: TelemetrySummary | null;
}

export interface McpIntegrationStatus {
  agyInstalled: boolean;
  claudeInstalled: boolean;
  executablePath: string;
}

export interface OtaUpdateInfo {
  checkedAtMs: number;
  currentVersion: string;
  latestVersion: string | null;
  updateAvailable: boolean;
  releaseUrl: string | null;
  assetName: string | null;
  assetSize: number | null;
  downloadUrl: string | null;
  releaseNotes: string | null;
  error: string | null;
}

export interface OrcaAccountStatus {
  connected: boolean;
  runtimeId: string | null;
  antigravityActiveEmail: string | null;
  antigravitySelectedEmail: string | null;
  antigravitySystemEmail: string | null;
  claudeActiveLabel: string | null;
  knownAntigravityEmails: string[];
  error: string | null;
}

export interface OrcaTabAuthSession {
  terminalHandle: string;
  terminalTitle: string;
  orcaEnv: string | null;
  email: string;
  authUrl: string | null;
  message: string;
}

export interface SignInFlowState {
  active: boolean;
  phase: string;
  authUrl: string | null;
  message: string | null;
}

export interface EinkDeviceInfo {
  id: string;
  name: string;
  rssi: number | null;
  deviceKind: string;
  address: string;
  matchedTarget: boolean;
}

export interface EinkScanResult {
  adapterState: string;
  totalBleSeen: number;
  devices: EinkDeviceInfo[];
  diagnostic: string;
}

export interface EinkSyncStatus {
  busy: boolean;
  lastPushMs: number;
  lastDeviceName: string | null;
  lastFw: string | null;
  lastMtu: number | null;
  lastBattMv: number | null;
  lastTempC: number | null;
  lastDurationMs: number | null;
  lastSignature: string;
  lastError: string | null;
}

export interface EinkPreviewPayload {
  width: number;
  height: number;
  signature: string;
  pixelsB64: string;
}

export interface DashboardState {
  accounts: AccountSummary[];
  activeAccountId: string | null;
  nativeLogin: NativeLoginStatus;
  telemetry: TelemetrySummary;
  settings: AppSettings;
  agyVersion: string | null;
  orcaDetected: boolean;
  orcaStatus: OrcaAccountStatus;
  orcaEnvironments: OrcaEnvInfo[];
  orcaLiveAgents: OrcaLiveAgent[];
  localIps: string[];
  remoteHost: RemoteHostSnapshot;
  mcpStatus: McpIntegrationStatus;
  otaInfo: OtaUpdateInfo;
  einkStatus: EinkSyncStatus;
  appVersion: string;
  refreshing: boolean;
  lastSyncMs: number;
}
