export type ToneId = "technical" | "austere" | "utilitarian" | "luxury";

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
  lastModified: string;
  stepCount: number;
  isBusy: boolean;
  inputTokens: number;
  cacheReadTokens: number;
  outputTokens: number;
  primaryModel: string;
}

export interface TelemetrySummary {
  scannedAtMs: number;
  fiveHourTurns: number;
  fiveHourInputTokens: number;
  fiveHourCacheReadTokens: number;
  fiveHourOutputTokens: number;
  todayTurns: number;
  todayInputTokens: number;
  todayCacheReadTokens: number;
  todayOutputTokens: number;
  weekTurns: number;
  weekInputTokens: number;
  weekCacheReadTokens: number;
  weekOutputTokens: number;
  cacheHitPct: number;
  activeSessions: number;
  claudeActiveModel: string | null;
  agyActiveModel: string | null;
  models: ModelTokenStat[];
  recentSessions: SessionStat[];
}

export interface AppSettings {
  tone: ToneId;
  pinned: boolean;
  compactMode: boolean;
  autoRefreshOnTurn: boolean;
  inactiveSyncMinutes: number;
  orcaStatuslineEnabled: boolean;
  fontScale: number;
  sessionStepLimit: number;
  syncOrcaOnSwitch: boolean;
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

export interface DashboardState {
  accounts: AccountSummary[];
  activeAccountId: string | null;
  nativeLogin: NativeLoginStatus;
  telemetry: TelemetrySummary;
  settings: AppSettings;
  agyVersion: string | null;
  orcaDetected: boolean;
  orcaStatus: OrcaAccountStatus;
  refreshing: boolean;
  lastSyncMs: number;
}
