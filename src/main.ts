import "@fontsource/ibm-plex-sans/400.css";
import "@fontsource/ibm-plex-sans/500.css";
import "@fontsource/ibm-plex-sans/600.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "@fontsource/instrument-serif/400.css";
import "../tokens.css";
import "./styles/app.css";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { icon } from "./icons";
import type {
  AccountColorId,
  AccountSummary,
  ContextTimelinePoint,
  DashboardState,
  EinkDeviceInfo,
  EinkPreviewPayload,
  EinkScanResult,
  OrcaLiveAgent,
  OrcaSearchHit,
  OrcaTabAuthSession,
  QuotaBucket,
  QuotaSnapshot,
  SessionAnalyticsReport,
  SessionStat,
  SessionStepPoint,
  SignInFlowState,
  TelemetrySummary,
  ToneId,
} from "./types";

type TabId = "quota" | "tokens" | "remote" | "settings";

const TONE_OPTIONS: { id: ToneId; name: string; desc: string }[] = [
  { id: "technical", name: "Technical", desc: "Obsidian slate · Matte steel" },
  { id: "austere", name: "Austere", desc: "Graphite carbon · Static 0ms" },
  { id: "utilitarian", name: "Utilitarian", desc: "Mineral pine · High density" },
  { id: "luxury", name: "Luxury", desc: "Charcoal foundry · Brushed brass" },
  { id: "eink", name: "E-Ink Color", desc: "Light mode · Giấy trắng ngà & màu E-Ink" },
  { id: "analytics", name: "Session Analytics", desc: "Telemetry dark · Biểu đồ trực quan 6 màu" },
];

const ACCOUNT_COLORS: { id: AccountColorId; label: string }[] = [
  { id: "cobalt", label: "Slate Blue" },
  { id: "emerald", label: "Sage" },
  { id: "amber", label: "Ochre" },
  { id: "violet", label: "Mauve" },
  { id: "coral", label: "Clay" },
  { id: "cyan", label: "Teal" },
  { id: "magenta", label: "Dusty Rose" },
  { id: "lime", label: "Olive" },
];

const FONT_SCALE_PRESETS = [
  { value: 0.9, label: "90%" },
  { value: 1.0, label: "100%" },
  { value: 1.15, label: "115%" },
  { value: 1.3, label: "130%" },
  { value: 1.45, label: "145%" },
];

let state: DashboardState | null = null;
let signInState: SignInFlowState = { active: false, phase: "idle", authUrl: null, message: null };
let activeTab: TabId = "quota";
let toastMessage: string | null = null;
let toastIsOk = false;
let toastTimer: number | null = null;
let switchingAccountId: string | null = null;
let isDraggingAccount = false;
let pendingState: DashboardState | null = null;
const tabScrollTop: Record<TabId, number> = { quota: 0, tokens: 0, remote: 0, settings: 0 };

let modalOpen = false;
let modalMode: "add" | "rename" | "orca" | "resume" | "analytics" = "add";
let renameTargetId = "";
let renameValue = "";
let renameColor: AccountColorId = "cobalt";
let orcaTargetId = "";
let orcaTargetEmail = "";
let orcaTargetLabel = "";
let orcaTabSession: OrcaTabAuthSession | null = null;
let orcaCodeValue = "";
let reauthTargetEmail = "";
let modalCodeValue = "";
let modalCodeError = "";
let modalBusy = false;
let analyticsReport: SessionAnalyticsReport | null = null;
let analyticsLoading = false;
let analyticsError = "";
let analyticsSubTab: "steps" | "models" = "steps";
let analyticsHighlightStep: number | null = null;
let analyticsExpandedStep: number | null = null;
let analyticsTrendOpen = false;
let analyticsHeroOpen = false;
let einkScanBusy = false;
let einkClockBusy = false;
let einkFoundDevices: EinkDeviceInfo[] = [];
let einkPreview: EinkPreviewPayload | null = null;
let einkTargetQuery = "";
let einkIncludeAllBle = false;
let einkScanDiagnostic = "";
const dismissedContextAlerts = new Set<string>();

async function runEinkScan(targetQuery: string | null, autoSelectMatched: boolean) {
  einkScanBusy = true;
  render();
  try {
    const res = await invoke<EinkScanResult>("eink_scan_devices_cmd", {
      targetQuery: targetQuery && targetQuery.trim() ? targetQuery.trim() : null,
      includeAllBle: einkIncludeAllBle,
    });
    einkFoundDevices = res.devices;
    einkScanDiagnostic = res.diagnostic;

    const matched = autoSelectMatched ? res.devices.find((d) => d.matchedTarget) : undefined;
    if (matched) {
      state = await invoke<DashboardState>("update_settings", {
        patch: {
          einkDeviceId: matched.id,
          einkDeviceName: matched.name,
          einkEnabled: true,
        },
      });
      showToast(`Đã tìm thấy & chọn đích danh ${matched.name}`, true);
    } else if (res.devices.length === 0) {
      showToast(res.diagnostic || "Không thấy thiết bị DIY-2_13C nào — kiểm tra pin & ngắt kết nối trên trình duyệt.");
    } else {
      showToast(`Tìm thấy ${res.devices.length} thiết bị BLE`, true);
    }
  } catch (err) {
    einkScanDiagnostic = String(err);
    showToast(String(err));
  } finally {
    einkScanBusy = false;
    render();
  }
}

function paintEinkPreviewCanvas(payload: EinkPreviewPayload | null) {
  const cvs = document.getElementById("eink-preview-canvas") as HTMLCanvasElement | null;
  if (!cvs || !payload) return;
  cvs.width = payload.width;
  cvs.height = payload.height;
  cvs.classList.toggle("eink-canvas--portrait", payload.height > payload.width);
  const ctx = cvs.getContext("2d");
  if (!ctx) return;
  try {
    const bin = atob(payload.pixelsB64);
    const imgData = ctx.createImageData(payload.width, payload.height);
    const out = imgData.data;
    const len = Math.min(bin.length, payload.width * payload.height);
    for (let i = 0; i < len; i++) {
      const code = bin.charCodeAt(i);
      const off = i * 4;
      if (code === 1) {
        // E-Ink Black
        out[off] = 21;
        out[off + 1] = 21;
        out[off + 2] = 21;
      } else if (code === 2) {
        // E-Ink Red
        out[off] = 200;
        out[off + 1] = 40;
        out[off + 2] = 32;
      } else {
        // E-Ink Paper White
        out[off] = 246;
        out[off + 1] = 244;
        out[off + 2] = 236;
      }
      out[off + 3] = 255;
    }
    ctx.putImageData(imgData, 0, 0);
  } catch {
    // Ignore preview decode errors
  }
}

async function refreshEinkPreview() {
  try {
    einkPreview = await invoke<EinkPreviewPayload>("eink_preview_cmd");
    paintEinkPreviewCanvas(einkPreview);
  } catch {
    // Ignore preview invoke failure
  }
}

function isAuthQuotaError(quota: QuotaSnapshot | null | undefined): boolean {
  if (!quota || quota.status !== "error") return false;
  const msg = (quota.error || "").toLowerCase();
  if (msg.includes("eligibility check failed") || msg.includes("not eligible")) {
    return false;
  }
  return (
    msg.includes("authentication") ||
    msg.includes("not signed in") ||
    msg.includes("invalid_grant") ||
    msg.includes("revoked") ||
    msg.includes("oauth") ||
    msg.includes("hết hạn xác thực") ||
    msg.includes("token trong vault") ||
    msg.includes("xác thực lại") ||
    msg.includes("không đọc được /usage")
  );
}

function extractGoogleVerifyUrl(errorText: string): { cleanMessage: string; url: string | null } {
  const m = errorText.match(/https:\/\/(?:accounts|developers|support)\.google\.com\/[^\s"'<>)]+/i);
  if (!m) {
    return { cleanMessage: errorText.trim(), url: null };
  }
  const rawUrl = m[0].replace(/[.,;]+$/, "");
  const cleanMessage = errorText
    .replace(m[0], "")
    .replace(/(?:please\s+verify\s+your\s+account\s+in\s+your\s+browser\s+to\s+continue:\s*)+$/i, "Please verify your account in your browser to continue.")
    .replace(/:\s*$/, "")
    .replace(/\s{2,}/g, " ")
    .trim();
  return { cleanMessage, url: rawUrl };
}

function isTailscaleIp(ip: string): boolean {
  const parts = ip.trim().split(".").map((p) => Number(p));
  return parts.length === 4 && parts[0] === 100 && parts[1] >= 64 && parts[1] <= 127;
}

let resumeSessionId = "";
let resumeSessionTitle = "";
let resumeSessionSource = "agy-cli";
let resumeSelectedEnv = "";

let localSearchQuery = "";
let localSearchHits: OrcaSearchHit[] = [];
let remoteSearchQuery = "";
let remoteSearchHits: OrcaSearchHit[] = [];
let searchBusy = false;
let otaInstalling = false;

const rootEl = document.getElementById("shell-root") as HTMLDivElement;

function renderSwitch(action: string, checked: boolean, label: string): string {
  return `<button type="button" role="switch" class="switch" data-action="${action}" aria-checked="${checked}" aria-label="${esc(label)}"><span class="switch__thumb" aria-hidden="true"></span></button>`;
}

function esc(raw: unknown): string {
  return String(raw ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function fmtTokens(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`;
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return String(Math.round(n));
}

function fmtUsd(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return "$0.00";
  if (v >= 1) return `$${v.toFixed(2)}`;
  if (v >= 0.01) return `$${v.toFixed(3)}`;
  return `$${v.toFixed(4)}`;
}

function fmtVnd(v: number, rate = 25_500): string {
  if (!Number.isFinite(v) || v <= 0) return "0 ₫";
  return `${Math.round(v * rate).toLocaleString("vi-VN")} ₫`;
}

function fmtResetCountdown(iso: string | null): string {
  if (!iso) return "—";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "—";
  const diffSec = Math.floor((ms - Date.now()) / 1000);
  if (diffSec <= 0) return "Reset now";
  const d = Math.floor(diffSec / 86400);
  const h = Math.floor((diffSec % 86400) / 3600);
  const m = Math.floor((diffSec % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${Math.max(1, m)}m`;
}

function fmtAge(ms: number): string {
  if (!ms) return "chưa đồng bộ";
  const sec = Math.max(0, Math.floor((Date.now() - ms) / 1000));
  if (sec < 10) return "vừa xong";
  if (sec < 60) return `${sec}s trước`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}m trước`;
  return `${Math.floor(min / 60)}h trước`;
}

function shortGroupLabel(name: string): string {
  const lower = name.toLowerCase();
  if (lower.includes("gemini")) return "Gemini";
  if (lower.includes("claude") || lower.includes("3p") || lower.includes("anthropic")) {
    return "Claude / 3P";
  }
  return name;
}

function shortBucketWindow(b: QuotaBucket): string {
  if (b.window === "5h") return "5H";
  if (b.window === "weekly") return "7D";
  return b.window.toUpperCase();
}

function getAccountColorCss(colorId: string | undefined): string {
  const valid = ACCOUNT_COLORS.some((c) => c.id === colorId);
  return `var(--acc-${valid ? colorId : "cobalt"})`;
}

function getQuotaColorCss(groupName: string, bucket: QuotaBucket, rowIndex: number): string {
  const g = groupName.toLowerCase();
  const win = bucket.window.toLowerCase();
  const bid = bucket.id.toLowerCase();
  const is5h = win === "5h" || bid.includes("5h");
  const is7d = win === "weekly" || bid.includes("week") || bid.includes("7d");

  if (g.includes("gemini") || bid.includes("gemini")) {
    return is5h ? "var(--quota-gem-5h)" : "var(--quota-gem-7d)";
  }
  if (g.includes("claude") || g.includes("3p") || g.includes("anthropic") || bid.includes("claude")) {
    return is5h ? "var(--quota-cld-5h)" : "var(--quota-cld-7d)";
  }
  if (is5h) return "var(--quota-other-1)";
  if (is7d) return "var(--quota-other-2)";
  return rowIndex % 2 === 0 ? "var(--quota-other-1)" : "var(--quota-other-2)";
}

function pctAlertLevel(pct: number): "ok" | "warn" | "danger" {
  if (pct <= 15) return "danger";
  if (pct <= 35) return "warn";
  return "ok";
}

function getSessionStepBeacon(s: SessionStat, limit: number): {
  level: "ok" | "warn" | "danger";
  text: string;
} {
  const warnAt = Math.round(limit * 0.65);
  if (s.stepCount >= limit) {
    return { level: "danger", text: "Quá tải — nên mở phiên mới" };
  }
  if (s.stepCount >= warnAt) {
    return { level: "warn", text: "Sắp đầy — nên /compact" };
  }
  return { level: "ok", text: "Tối ưu" };
}

function computeQuotaTokenEstimate(acc: AccountSummary, b: QuotaBucket): string {
  if (!state || !acc.isActive) return "";
  const t = state.telemetry;
  const is5h = b.window.toLowerCase() === "5h";
  const isWeekly = b.window.toLowerCase() === "weekly";
  if (!is5h && !isWeekly) return "";

  const windowTokens = is5h
    ? t.fiveHourInputTokens + t.fiveHourCacheReadTokens + t.fiveHourOutputTokens
    : t.weekInputTokens + t.weekCacheReadTokens + t.weekOutputTokens;
  const windowLabel = is5h ? "5h" : "7d";
  const usedFraction = Math.max(0, 1 - b.remainingFraction);

  if (windowTokens > 0 && usedFraction >= 0.02) {
    const estTotal = windowTokens / usedFraction;
    const estRemaining = estTotal * b.remainingFraction;
    return `~Còn ${fmtTokens(estRemaining)} / ~${fmtTokens(estTotal)} tok · Đã dùng ${windowLabel}: ${fmtTokens(windowTokens)}`;
  }
  if (windowTokens > 0) {
    return `Đã dùng ${windowLabel}: ${fmtTokens(windowTokens)} tok`;
  }
  return "";
}

function showToast(msg: string, isOk = false) {
  toastMessage = msg;
  toastIsOk = isOk;
  if (toastTimer !== null) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toastMessage = null;
    renderToast();
  }, 5000);
  renderToast();
}

function renderToast() {
  const slot = document.getElementById("toast-slot");
  if (!slot) return;
  if (!toastMessage) {
    slot.innerHTML = "";
    return;
  }
  const prefix = toastIsOk ? "" : "Lỗi: ";
  const borderStyle = toastIsOk ? 'style="border-color: var(--color-ok)"' : "";
  slot.innerHTML = `<div class="toast" role="alert" ${borderStyle}><span>${esc(prefix + toastMessage)}</span><button type="button" class="icon-btn" id="toast-close" aria-label="Đóng thông báo">${icon("x")}</button></div>`;
  document.getElementById("toast-close")?.addEventListener("click", () => {
    toastMessage = null;
    renderToast();
  });
}

function applyAppearance(tone: ToneId, fontScale: number) {
  document.documentElement.setAttribute("data-tone", tone);
  const clamped = Math.min(1.6, Math.max(0.85, Number(fontScale) || 1.0));
  document.documentElement.style.setProperty("--ui-scale", String(clamped));
}

function sortActiveFirst(accounts: AccountSummary[]): AccountSummary[] {
  const active = accounts.filter((a) => a.isActive);
  const rest = accounts.filter((a) => !a.isActive);
  return [...active, ...rest];
}

function getOrcaResolvedEmail(): { email: string | null; mode: "active" | "selected" | "system" | "none" } {
  if (!state) return { email: null, mode: "none" };
  const o = state.orcaStatus;
  if (o.antigravityActiveEmail) return { email: o.antigravityActiveEmail, mode: "active" };
  if (o.antigravitySelectedEmail) return { email: o.antigravitySelectedEmail, mode: "selected" };
  if (o.antigravitySystemEmail) return { email: o.antigravitySystemEmail, mode: "system" };
  const sysActive = state.accounts.find((a) => a.isActive)?.email || state.nativeLogin.email;
  if (o.connected && sysActive) return { email: sysActive, mode: "system" };
  return { email: null, mode: "none" };
}

function renderOrcaBanner(): string {
  if (!state || (!state.orcaDetected && !state.orcaStatus.connected)) return "";
  const o = state.orcaStatus;
  const resolved = getOrcaResolvedEmail();
  const modeLabel =
    resolved.mode === "active"
      ? "ORCA đang chạy"
      : resolved.mode === "selected"
        ? "ORCA đã chọn"
        : resolved.mode === "system"
          ? "ORCA theo hệ thống"
          : o.connected
            ? "ORCA đã kết nối"
            : "Phát hiện ORCA";
  const matchedAcc = resolved.email
    ? state.accounts.find((a) => a.email.toLowerCase() === resolved.email!.toLowerCase())
    : null;
  const accSwatch = matchedAcc
    ? `<span class="acc-dot" style="--acc-color: ${getAccountColorCss(matchedAcc.color)}" aria-hidden="true"></span>`
    : `<span class="beacon ${o.connected ? "beacon--ok" : "beacon--warn"}" aria-hidden="true"></span>`;

  return `
    <div class="orca-banner">
      <div class="orca-banner__left">
        ${accSwatch}
        <span>${esc(modeLabel)}:</span>
        <span class="orca-banner__email">${esc(resolved.email || "Chưa gán tài khoản")}</span>
      </div>
      <span class="pill ${o.connected ? "pill--orca" : ""}">${icon("terminal2")} ${o.connected ? "ORCA Live" : "ORCA CLI"}</span>
    </div>
  `;
}

function renderQuotaCard(acc: AccountSummary): string {
  const quota = acc.lastQuota;
  const accColor = getAccountColorCss(acc.color);
  let bodyHtml = "";

  if (!quota) {
    bodyHtml = `<p class="quota-note">Chưa lấy dữ liệu quota. Nhấn Sync để cập nhật.</p>`;
  } else if (quota.status === "error") {
    const authErr = isAuthQuotaError(quota);
    const { cleanMessage, url: verifyUrl } = extractGoogleVerifyUrl(quota.error || "");
    if (authErr) {
      bodyHtml = `
        <div class="quota-err-row">
          <p class="quota-note quota-note--error">Lỗi: ${esc(quota.error || "Hết hạn xác thực Google")}</p>
          <button type="button" class="btn btn--primary" data-action="reauth-account" data-email="${esc(acc.email)}">${icon("login")} Xác thực lại Google (dán mã)</button>
        </div>
      `;
    } else if (verifyUrl) {
      bodyHtml = `
        <div class="quota-err-row">
          <p class="quota-note quota-note--error">${esc(cleanMessage || "Tài khoản Google cần xác minh trên trình duyệt để sử dụng Antigravity.")}</p>
          <div class="row-actions row-actions--tight">
            <button type="button" class="btn btn--primary" data-action="open-external-url" data-url="${esc(verifyUrl)}">${icon("login")} Mở trang xác minh Google</button>
            <button type="button" class="btn" data-action="copy-text" data-copy="${esc(verifyUrl)}" data-label="link xác minh">${icon("copy")} Copy link</button>
          </div>
        </div>
      `;
    } else {
      bodyHtml = `<p class="quota-note quota-note--error">Lỗi: ${esc(quota.error || "Không thể đọc /usage")}</p>`;
    }
  } else if (quota.groups.length === 0) {
    bodyHtml = `<p class="quota-note">Không có nhóm quota nào được trả về.</p>`;
  } else {
    let rowIdx = 0;
    const rows = quota.groups
      .flatMap((g) =>
        g.buckets.map((b) => {
          const qColor = getQuotaColorCss(g.name, b, rowIdx++);
          const pct = Math.max(0, Math.min(100, Math.round(b.remainingPct)));
          const level = pctAlertLevel(pct);
          const pctCls = level === "ok" ? "" : `quota-row__pct--${level}`;
          const alertPill =
            level === "danger"
              ? `<span class="pill pill--danger">${icon("alertTriangle")} Cạn</span>`
              : level === "warn"
                ? `<span class="pill pill--warn">${icon("alertTriangle")} Thấp</span>`
                : "";
          const resetLabel = fmtResetCountdown(b.resetTime);
          const estLine = computeQuotaTokenEstimate(acc, b);
          const groupTitle = g.description ? `title="${esc(g.description)}"` : "";
          const resetTitle =
            resetLabel === "Reset now" ? 'title="Đã tới mốc reset trên server"' : "";

          return `
            <div class="quota-row" style="--quota-color: ${qColor}">
              <div class="quota-row__label" ${groupTitle}>
                <span class="quota-dot" aria-hidden="true"></span>
                <span class="quota-row__pool">${esc(shortGroupLabel(g.name))}</span>
                <span class="quota-row__window">${esc(shortBucketWindow(b))}</span>
                ${alertPill}
              </div>
              <div class="quota-row__metrics">
                <span class="quota-row__reset" data-reset-iso="${esc(b.resetTime || "")}" ${resetTitle}>${esc(resetLabel)}</span>
                <span class="quota-row__pct ${pctCls}">${pct}%</span>
              </div>
              <progress class="quota-bar" value="${pct}" max="100" aria-label="${esc(g.name)} ${esc(b.name)}"></progress>
              ${estLine ? `<div class="quota-row__sub"><span>${esc(estLine)}</span></div>` : ""}
            </div>
          `;
        })
      )
      .join("");
    bodyHtml = `<div class="quota-list">${rows}</div>`;
  }

  const isSwitching = switchingAccountId === acc.id;
  const switchBtn = acc.isActive
    ? `<span class="pill pill--active">${icon("check")} Active</span>`
    : `<button type="button" class="btn" data-action="switch-account" data-id="${esc(acc.id)}" ${isSwitching ? 'data-state="loading" disabled' : ""}>${isSwitching ? "Đang kích hoạt…" : "Active"}</button>`;

  const orcaResolved = getOrcaResolvedEmail();
  const isOrcaDirect =
    (orcaResolved.mode === "active" || orcaResolved.mode === "selected") &&
    orcaResolved.email?.toLowerCase() === acc.email.toLowerCase();
  const isOrcaSystem =
    orcaResolved.mode === "system" &&
    orcaResolved.email?.toLowerCase() === acc.email.toLowerCase();

  const orcaPill = isOrcaDirect
    ? `<span class="pill pill--orca" title="Tài khoản đang chọn/chạy trên ORCA">${icon("bolt")} ORCA</span>`
    : isOrcaSystem
      ? `<span class="pill pill--orca" title="ORCA đang dùng tài khoản agy hệ thống này">ORCA Sys</span>`
      : "";

  const orcaQuickBtn =
    state?.orcaDetected || state?.orcaStatus.connected
      ? `<button type="button" class="icon-btn" data-action="open-orca-quick" data-id="${esc(acc.id)}" data-email="${esc(acc.email)}" data-label="${esc(acc.label)}" aria-label="Đăng nhập nhanh qua ORCA cho ${esc(acc.label)}" title="Đăng nhập nhanh trên tab ORCA đang mở">${icon("terminal2")}</button>`
      : "";

  const dragBtn = acc.isActive
    ? `<span class="drag-handle" title="Tài khoản Active luôn ghim ở đầu bảng" aria-hidden="true">${icon("pinned")}</span>`
    : `<button type="button" class="drag-handle" data-drag-handle aria-label="Kéo thả sắp xếp ${esc(acc.label)}" title="Kéo để đổi vị trí">${icon("gripVertical")}</button>`;

  return `
    <article
      class="account-card ${acc.isActive ? "account-card--active" : ""}"
      style="--acc-color: ${accColor}"
      ${acc.isActive ? "" : `data-reorder-item="quota-card" data-account-id="${esc(acc.id)}"`}
    >
      <div class="account-card__head">
        <div class="account-card__left">
          ${dragBtn}
          <span class="acc-dot" aria-hidden="true"></span>
          <div class="account-card__id">
            <div class="account-card__name-row">
              <span class="account-card__label">${esc(acc.label)}</span>
              ${orcaPill}
            </div>
            <span class="account-card__email">${esc(acc.email)}</span>
          </div>
        </div>
        <div class="account-card__actions">
          ${switchBtn}
          ${orcaQuickBtn}
          <button type="button" class="icon-btn" data-action="refresh-one" data-id="${esc(acc.id)}" aria-label="Cập nhật ${esc(acc.label)}" ${state?.refreshing ? "disabled" : ""}>${icon("refresh")}</button>
        </div>
      </div>
      ${bodyHtml}
    </article>
  `;
}

function renderCompactQuotaView(accounts: AccountSummary[]): string {
  if (accounts.length === 0) {
    return renderEmptyAccounts();
  }
  const ordered = sortActiveFirst(accounts);
  const orcaResolved = getOrcaResolvedEmail();
  const rows = ordered
    .map((acc) => {
      const accColor = getAccountColorCss(acc.color);
      const isOrcaHere = orcaResolved.email?.toLowerCase() === acc.email.toLowerCase();
      let rowIdx = 0;
      const chips =
        acc.lastQuota?.groups.flatMap((g) =>
          g.buckets.map((b) => {
            const qColor = getQuotaColorCss(g.name, b, rowIdx++);
            const tag = `${shortGroupLabel(g.name).slice(0, 3)} ${shortBucketWindow(b)}`;
            return `<span class="quota-chip" style="--quota-color: ${qColor}">${esc(tag)} ${Math.round(b.remainingPct)}%</span>`;
          })
        ) ?? [];
      const nextIso = acc.lastQuota?.groups[0]?.buckets[0]?.resetTime ?? null;
      const resetTxt = nextIso
        ? `<span class="quota-row__reset" data-reset-iso="${esc(nextIso)}">${esc(fmtResetCountdown(nextIso))}</span>`
        : "";

      return `
        <div
          class="compact-row ${acc.isActive ? "compact-row--active" : ""}"
          style="--acc-color: ${accColor}"
          ${acc.isActive ? "" : `data-reorder-item="compact-row" data-account-id="${esc(acc.id)}"`}
        >
          ${acc.isActive ? `<span class="drag-handle" aria-hidden="true">${icon("pinned")}</span>` : `<button type="button" class="drag-handle" data-drag-handle aria-label="Kéo thả ${esc(acc.label)}">${icon("gripVertical")}</button>`}
          <span class="compact-row__name"><span class="acc-dot" aria-hidden="true"></span>${esc(acc.label)}${isOrcaHere ? ` ${icon("terminal2")}` : ""}</span>
          <span class="compact-row__pools">${chips.length > 0 ? chips.join("") : acc.lastQuota?.status === "error" ? "Lỗi" : "—"}${resetTxt}</span>
          ${
            acc.isActive
              ? `<span class="pill pill--active">Active</span>`
              : `<button type="button" class="btn" data-action="switch-account" data-id="${esc(acc.id)}">Active</button>`
          }
        </div>
      `;
    })
    .join("");
  const gridCls = state?.settings.gridView ? "compact-grid--grid" : "";
  return `<div class="compact-grid ${gridCls}" data-reorder-container="compact">${renderOrcaBanner()}${renderContextAlertStrip(true)}${rows}</div>`;
}

function renderEmptyAccounts(): string {
  const native = state?.nativeLogin;
  return `
    <section class="empty-state">
      <h2 class="empty-state__title">Chưa có tài khoản trong Vault</h2>
      <p class="empty-state__desc">
        ${
          native?.signedIn
            ? `Phát hiện phiên <code>agy</code> hiện tại (${esc(native.email || "đã đăng nhập")}). Lưu vào Vault trong 1 lần đầu để theo dõi đa tài khoản.`
            : "Đăng nhập Google qua <code>agy</code> để bắt đầu theo dõi dung lượng và thời gian reset."
        }
      </p>
      <div class="row-actions">
        ${
          native?.signedIn
            ? `<button type="button" class="btn btn--primary" data-action="capture-current">Lưu tài khoản hiện tại</button>`
            : ""
        }
        <button type="button" class="btn" data-action="open-add-dialog">${icon("plus")} Thêm tài khoản Google</button>
      </div>
    </section>
  `;
}

function renderQuotaPanel(): string {
  if (!state) return `<p class="quota-note">Đang tải…</p>`;
  if (state.settings.compactMode) {
    return renderCompactQuotaView(state.accounts);
  }
  if (state.accounts.length === 0) {
    return renderEmptyAccounts();
  }
  const ordered = sortActiveFirst(state.accounts);
  const cards = ordered.map(renderQuotaCard).join("");
  const layoutCls = state.settings.gridView ? "quota-grid" : "panel-stack";
  return `
    <div class="${layoutCls}" data-reorder-container="quota">
      ${renderOrcaBanner()}
      ${cards}
      <div class="row-between">
        <button type="button" class="btn" data-action="open-add-dialog">${icon("plus")} Thêm tài khoản</button>
        <button type="button" class="btn" data-action="refresh-all" ${state.refreshing ? 'data-state="loading" disabled' : ""}>${icon("refresh")} ${state.refreshing ? "Đang đồng bộ…" : "Đồng bộ tất cả"}</button>
      </div>
    </div>
  `;
}

function resolveSessionAction(s: SessionStat): string {
  if (s.recommendedAction) return s.recommendedAction;
  if (s.optimumState === "new") return "new_session";
  if (s.optimumState === "near") return "compact";
  if (s.optimumState === "wait") return "wait";
  return "continue";
}

function getSessionActionMeta(action: string): {
  badgeCls: string;
  label: string;
  shortLabel: string;
  colorVar: string;
} {
  if (action === "new_session") {
    return {
      badgeCls: "action-pill--new_session",
      label: "Nên đổi phiên",
      shortLabel: "Đổi phiên",
      colorVar: "var(--chart-rose)",
    };
  }
  if (action === "compact") {
    return {
      badgeCls: "action-pill--compact",
      label: "Nên /compact",
      shortLabel: "/compact",
      colorVar: "var(--chart-amber)",
    };
  }
  if (action === "wait") {
    return {
      badgeCls: "action-pill--wait",
      label: "Mới bắt đầu",
      shortLabel: "Mới",
      colorVar: "var(--color-muted)",
    };
  }
  return {
    badgeCls: "action-pill--continue",
    label: "Tối ưu",
    shortLabel: "Tối ưu",
    colorVar: "var(--chart-blue)",
  };
}

function isRecentlyActiveSession(s: SessionStat): boolean {
  if (s.isBusy) return true;
  const ms = Date.parse(s.lastModified || "");
  return Number.isFinite(ms) && Date.now() - ms <= 6 * 3600 * 1000;
}

function getAlertableSessions(sessions: SessionStat[]): SessionStat[] {
  return sessions
    .filter((s) => {
      const act = resolveSessionAction(s);
      return isRecentlyActiveSession(s) && (act === "new_session" || act === "compact");
    })
    .sort((a, b) => {
      const pa = resolveSessionAction(a) === "new_session" ? 0 : 1;
      const pb = resolveSessionAction(b) === "new_session" ? 0 : 1;
      if (pa !== pb) return pa - pb;
      if (a.isBusy !== b.isBusy) return a.isBusy ? -1 : 1;
      return (b.currentContext || 0) - (a.currentContext || 0);
    });
}

function agentFamilyMatches(agentName: string, source: string): boolean {
  const low = agentName.toLowerCase();
  if (source === "claude-code") {
    return low.includes("claude");
  }
  return low.includes("antigravity") || low.includes("agy") || low.includes("gemini");
}

function findMatchingOrcaAgent(s: { source: string; workspace?: string }): OrcaLiveAgent | null {
  if (!state || !s.workspace) return null;
  const wsLow = s.workspace.trim().toLowerCase();
  if (!wsLow) return null;
  const matches = state.orcaLiveAgents.filter((ag) => {
    if (!ag.terminalHandle || !agentFamilyMatches(ag.agent, s.source)) return false;
    const repoLow = (ag.repo || "").trim().toLowerCase();
    const agWsLow = (ag.workspace || "").trim().toLowerCase();
    return repoLow === wsLow || agWsLow === wsLow;
  });
  if (matches.length === 0) return null;
  matches.sort((a, b) => {
    if (a.state === "working" && b.state !== "working") return -1;
    if (b.state === "working" && a.state !== "working") return 1;
    return (b.updatedAt || 0) - (a.updatedAt || 0);
  });
  return matches[0];
}

function findMatchingSessionForOrcaAgent(ag: OrcaLiveAgent): SessionStat | null {
  if (!state) return null;
  const repoLow = (ag.repo || "").trim().toLowerCase();
  const wsLow = (ag.workspace || "").trim().toLowerCase();
  if (!repoLow && !wsLow) return null;
  const matches = state.telemetry.recentSessions.filter((s) => {
    if (!agentFamilyMatches(ag.agent, s.source)) return false;
    const sWs = (s.workspace || "").trim().toLowerCase();
    return Boolean(sWs) && (sWs === repoLow || sWs === wsLow);
  });
  if (matches.length === 0) return null;
  matches.sort((a, b) => {
    if (a.isBusy !== b.isBusy) return a.isBusy ? -1 : 1;
    return (b.lastModified || "").localeCompare(a.lastModified || "");
  });
  return matches[0];
}

function buildHandoffPrompt(title: string, currentCtx = 0, compactions = 0): string {
  const ctxInfo =
    currentCtx > 0
      ? ` (ngữ cảnh trước: ${fmtTokens(currentCtx)}${compactions > 0 ? `, đã compact ${compactions} lần` : ""})`
      : "";
  return `Hãy tóm tắt bàn giao ngắn gọn để mở phiên mới${ctxInfo} cho tác vụ "${title}":\n1) Mục tiêu & trạng thái hiện tại đã hoàn thành.\n2) Các file vừa sửa / đường dẫn quan trọng & quyết định kỹ thuật đã chốt.\n3) Lỗi còn tồn tại, lệnh test cần chạy và bước tiếp theo ngay lập tức.`;
}

async function copyToClipboard(text: string, label: string) {
  if (!navigator.clipboard) {
    showToast("Trình duyệt/WebView không hỗ trợ clipboard");
    return;
  }
  await navigator.clipboard.writeText(text);
  showToast(`Đã copy ${label}`, true);
}

function renderContextSparklineSvg(s: SessionStat): string {
  const pts = s.contextSparkline || [];
  if (pts.length < 2) {
    return `<span class="ctx-sparkline-empty" title="Chưa đủ bước để vẽ xu hướng">—</span>`;
  }
  const w = 84;
  const h = 26;
  const padX = 2;
  const padY = 3;
  const plotW = w - padX * 2;
  const plotH = h - padY * 2;
  const cmpAt = s.contextCompactAt || 150_000;
  const newAt = s.contextNewSessionAt || 300_000;
  const maxV = Math.max(newAt * 1.12, ...pts, 1);
  const act = resolveSessionAction(s);
  const strokeCol = getSessionActionMeta(act).colorVar;

  const yOf = (val: number) => padY + plotH - Math.min(1, Math.max(0, val / maxV)) * plotH;
  const coords = pts.map((v, idx) => {
    const x = padX + (idx / Math.max(1, pts.length - 1)) * plotW;
    return { x, y: yOf(v) };
  });
  const polyPts = coords.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");
  const areaPts = `${coords[0].x.toFixed(1)},${(padY + plotH).toFixed(1)} ${polyPts} ${coords[coords.length - 1].x.toFixed(1)},${(padY + plotH).toFixed(1)}`;
  const lastPt = coords[coords.length - 1];
  const yCmp = yOf(cmpAt);
  const yNew = yOf(newAt);

  const svg = `
    <svg class="ctx-sparkline" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" aria-hidden="true">
      <line x1="${padX}" y1="${yNew.toFixed(1)}" x2="${w - padX}" y2="${yNew.toFixed(1)}" stroke="var(--chart-rose)" stroke-width="0.8" stroke-dasharray="2,2" opacity="0.55" />
      <line x1="${padX}" y1="${yCmp.toFixed(1)}" x2="${w - padX}" y2="${yCmp.toFixed(1)}" stroke="var(--chart-amber)" stroke-width="0.8" stroke-dasharray="2,2" opacity="0.55" />
      <polygon points="${areaPts}" fill="${strokeCol}" fill-opacity="0.14" />
      <polyline fill="none" stroke="${strokeCol}" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" points="${polyPts}" />
      <circle cx="${lastPt.x.toFixed(1)}" cy="${lastPt.y.toFixed(1)}" r="2.2" fill="${strokeCol}" />
    </svg>
  `;
  return `<button type="button" class="ctx-sparkline-btn" data-action="open-session-analytics" data-sid="${esc(s.conversationId)}" aria-label="Xem biểu đồ Context Window ${esc(s.title)}" title="Bấm xem biểu đồ Context Window chi tiết">${svg}</button>`;
}

function renderContextAlertStrip(compact = false): string {
  if (!state) return "";
  const list = getAlertableSessions(state.telemetry.recentSessions).filter(
    (s) => !dismissedContextAlerts.has(`${s.conversationId}:${resolveSessionAction(s)}`)
  );
  if (list.length === 0) return "";
  const top = list[0];
  const act = resolveSessionAction(top);
  const meta = getSessionActionMeta(act);
  const isDanger = act === "new_session";
  const matched = findMatchingOrcaAgent(top);
  const alertKey = `${top.conversationId}:${act}`;
  const winLim = top.contextWindowLimit || 1_000_000;
  const pctTxt = (top.contextWindowPct || (top.currentContext / winLim) * 100).toFixed(1);

  if (compact) {
    const quickAction =
      act === "compact"
        ? matched?.terminalHandle
          ? `<button type="button" class="btn btn--warn" data-action="send-orca-compact" data-handle="${esc(matched.terminalHandle)}" data-env="${esc(state.settings.remoteOrcaEnv || "")}">/compact</button>`
          : `<button type="button" class="btn btn--warn" data-action="copy-compact-cmd">/compact</button>`
        : `<button type="button" class="btn btn--danger-soft" data-action="copy-handoff-prompt" data-title="${esc(top.title)}" data-ctx="${top.currentContext}" data-compactions="${top.compactionCount || 0}">Bàn giao</button>`;
    return `
      <div class="ctx-alert-strip ctx-alert-strip--compact ${isDanger ? "ctx-alert-strip--danger" : "ctx-alert-strip--warn"}">
        <div class="ctx-alert-strip__head">
          ${icon("alertTriangle")}
          <span class="action-pill ${meta.badgeCls}">${esc(meta.shortLabel)}</span>
          <span class="ctx-alert-strip__title">${esc(top.title)}</span>
          <span class="ctx-alert-strip__stat">${fmtTokens(top.currentContext)}</span>
        </div>
        <div class="row-actions row-actions--tight">
          <button type="button" class="icon-btn" data-action="open-session-analytics" data-sid="${esc(top.conversationId)}" title="Xem biểu đồ Context Window">${icon("chartBar")}</button>
          ${quickAction}
          <button type="button" class="icon-btn" data-action="dismiss-ctx-alert" data-key="${esc(alertKey)}" aria-label="Ẩn thông báo">${icon("x")}</button>
        </div>
      </div>
    `;
  }

  const moreBtn =
    list.length > 1
      ? `<button type="button" class="pill" data-action="go-tokens-tab" title="Xem tất cả phiên ở tab Tokens">+${list.length - 1} phiên khác</button>`
      : "";
  const primaryActions =
    act === "compact"
      ? matched?.terminalHandle
        ? `<button type="button" class="btn btn--warn" data-action="send-orca-compact" data-handle="${esc(matched.terminalHandle)}" data-env="${esc(state.settings.remoteOrcaEnv || "")}">${icon("terminal2")} Gửi /compact</button>`
        : `<button type="button" class="btn btn--warn" data-action="copy-compact-cmd">${icon("copy")} Copy /compact</button>`
      : `
          <button type="button" class="btn btn--danger-soft" data-action="copy-handoff-prompt" data-title="${esc(top.title)}" data-ctx="${top.currentContext}" data-compactions="${top.compactionCount || 0}">${icon("copy")} Prompt bàn giao</button>
          ${
            state.activeAccountId && (state.orcaDetected || state.orcaStatus.connected)
              ? `<button type="button" class="btn" data-action="open-new-session-orca">${icon("plus")} Phiên mới</button>`
              : ""
          }
        `;

  return `
    <div class="ctx-alert-strip ${isDanger ? "ctx-alert-strip--danger" : "ctx-alert-strip--warn"}">
      <div class="ctx-alert-strip__top">
        <div class="ctx-alert-strip__head">
          ${icon("alertTriangle")}
          <span class="action-pill ${meta.badgeCls}">${esc(meta.label)}</span>
          <span class="ctx-alert-strip__title">${esc(top.title)}</span>
          ${moreBtn}
        </div>
        <button type="button" class="icon-btn" data-action="dismiss-ctx-alert" data-key="${esc(alertKey)}" aria-label="Ẩn cảnh báo này">${icon("x")}</button>
      </div>
      <div class="ctx-alert-strip__sub">
        ${fmtTokens(top.currentContext)} / ${fmtTokens(winLim)} (${pctTxt}%) · ${top.compactionCount || 0} compact${top.actionReason ? ` · ${esc(top.actionReason)}` : ""}
      </div>
      <div class="ctx-alert-strip__actions">
        <button type="button" class="btn" data-action="open-session-analytics" data-sid="${esc(top.conversationId)}">${icon("chartBar")} Biểu đồ</button>
        ${primaryActions}
      </div>
    </div>
  `;
}

function getOptimumColorVar(optState: string): string {
  if (optState === "ok") return "var(--chart-green)";
  if (optState === "near") return "var(--chart-amber)";
  if (optState === "new") return "var(--chart-rose)";
  return "var(--color-muted)";
}

function renderMiniOptimumRing(score: number, optState: string): string {
  const safeScore = Math.max(0, Math.min(100, Math.round(score)));
  const r = 8.5;
  const circ = 2 * Math.PI * r;
  const dash = circ * (1 - safeScore / 100);
  const strokeColor = getOptimumColorVar(optState);
  return `
    <span class="mini-ring">
      <svg width="22" height="22" viewBox="0 0 22 22" aria-hidden="true">
        <circle cx="11" cy="11" r="${r}" fill="none" stroke="var(--color-rule)" stroke-width="2.4" />
        <circle cx="11" cy="11" r="${r}" fill="none" stroke="${strokeColor}" stroke-width="2.4"
          stroke-dasharray="${circ.toFixed(1)}" stroke-dashoffset="${dash.toFixed(1)}" stroke-linecap="round" />
      </svg>
      <span class="mini-ring__val" style="color: ${strokeColor}">${safeScore}</span>
    </span>
  `;
}

function renderSharedTelemetryBlocks(
  t: TelemetrySummary,
  stepLimit: number,
  defaultEnv: string
): string {
  const fiveHTotal = t.fiveHourInputTokens + t.fiveHourCacheReadTokens + t.fiveHourOutputTokens;
  const weekTotal = t.weekInputTokens + t.weekCacheReadTokens + t.weekOutputTokens;
  const maxModelTotal = Math.max(
    1,
    ...t.models.map((m) => m.inputTokens + m.cacheReadTokens + m.outputTokens)
  );

  const modelRows =
    t.models.length > 0
      ? t.models
          .map((m) => {
            const srcBadge =
              m.source === "claude-code"
                ? `<span class="pill pill--source pill--claude">Claude</span>`
                : `<span class="pill pill--source pill--agy">AGY</span>`;
            const title = m.displayName || m.model;
            const modTot = m.inputTokens + m.cacheReadTokens + m.outputTokens;
            const scaleW = Math.max(6, Math.min(100, (modTot / maxModelTotal) * 100));
            const pIn = modTot > 0 ? (m.inputTokens / modTot) * 100 : 0;
            const pCa = modTot > 0 ? (m.cacheReadTokens / modTot) * 100 : 0;
            const pOut = modTot > 0 ? (m.outputTokens / modTot) * 100 : 0;
            return `
              <tr>
                <td>
                  <div class="row-actions row-actions--tight">
                    ${srcBadge}
                    <span>${esc(title)}</span>
                  </div>
                  <span class="model-sub-id">${esc(m.model)}</span>
                  <div class="tokbar" title="Tỷ lệ Input Mới / Cache / Output (${fmtTokens(modTot)} tok)">
                    <div class="tokbar__track" style="width: ${scaleW.toFixed(1)}%">
                      ${pIn > 0.2 ? `<i class="tokbar__in" style="width: ${pIn.toFixed(1)}%"></i>` : ""}
                      ${pCa > 0.2 ? `<i class="tokbar__cache" style="width: ${pCa.toFixed(1)}%"></i>` : ""}
                      ${pOut > 0.2 ? `<i class="tokbar__out" style="width: ${pOut.toFixed(1)}%"></i>` : ""}
                    </div>
                  </div>
                </td>
                <td class="num">${m.turns}</td>
                <td class="num">${fmtTokens(m.inputTokens)}</td>
                <td class="num">${fmtTokens(m.cacheReadTokens)}</td>
                <td class="num">${fmtTokens(m.outputTokens)}</td>
              </tr>
            `;
          })
          .join("")
      : `<tr><td colspan="5" class="quota-note">Chưa có dữ liệu model trong 7 ngày gần đây.</td></tr>`;

  let newCount = 0;
  let compactCount = 0;
  const isLocalScope = !defaultEnv;
  const sessionRows =
    t.recentSessions.length > 0
      ? t.recentSessions
          .map((s) => {
            const act = resolveSessionAction(s);
            if (act === "new_session") newCount++;
            else if (act === "compact") compactCount++;
            const meta = getSessionActionMeta(act);
            const beacon = getSessionStepBeacon(s, stepLimit);
            const beaconLevel =
              act === "new_session" ? "danger" : act === "compact" ? "warn" : beacon.level;
            const srcTag = s.source === "claude-code" ? "Claude" : "AGY";
            const wsTag = s.workspace ? `${s.workspace} · ` : "";
            const modelInfo = s.primaryModel && s.primaryModel !== "—" ? ` · ${s.primaryModel}` : "";
            const optState = s.optimumState || "wait";
            const optScore = Number.isFinite(s.optimumScore) ? s.optimumScore : 100;
            const costTag = s.estimatedCostUsd > 0 ? ` · ${fmtUsd(s.estimatedCostUsd)}` : "";

            const winLimit = s.contextWindowLimit || 1_000_000;
            const cmpAt = s.contextCompactAt || 150_000;
            const newAt = s.contextNewSessionAt || 300_000;
            const scaleMax = Math.max(newAt * 1.25, s.peakContext || 0, s.currentContext || 0, 1);
            const currPctBar = Math.min(100, ((s.currentContext || 0) / scaleMax) * 100);
            const peakPctBar =
              s.peakContext > s.currentContext * 1.05
                ? Math.min(100, (s.peakContext / scaleMax) * 100)
                : 0;
            const cmpTickPct = Math.min(98, (cmpAt / scaleMax) * 100);
            const newTickPct = Math.min(98, (newAt / scaleMax) * 100);
            const winPctTxt = (
              s.contextWindowPct || (winLimit > 0 ? ((s.currentContext || 0) / winLimit) * 100 : 0)
            ).toFixed(1);
            const matchedAgent = isLocalScope ? findMatchingOrcaAgent(s) : null;

            const compactBtn =
              matchedAgent?.terminalHandle
                ? `<button type="button" class="btn ${act === "compact" ? "btn--warn" : ""}" data-action="send-orca-compact" data-handle="${esc(matchedAgent.terminalHandle)}" data-env="${esc(defaultEnv)}" title="Gửi /compact lên tab ORCA đang chạy">/compact</button>`
                : act === "compact"
                  ? `<button type="button" class="btn btn--warn" data-action="copy-compact-cmd" title="Copy lệnh /compact để dán vào CLI">/compact</button>`
                  : "";
            const handoffBtn =
              act === "new_session"
                ? `<button type="button" class="btn btn--danger-soft" data-action="copy-handoff-prompt" data-title="${esc(s.title)}" data-ctx="${s.currentContext}" data-compactions="${s.compactionCount || 0}" title="Copy prompt tóm tắt bàn giao sang phiên mới">Bàn giao</button>`
                : "";
            const compactCountPill =
              (s.compactionCount || 0) > 0
                ? `<span class="pill ${s.compactionCount >= 2 ? "pill--danger" : "pill--warn"}" title="Số lần phiên đã compact / nén lịch sử">×${s.compactionCount} compact</span>`
                : "";
            const adviceHtml =
              (act === "compact" || act === "new_session") && s.actionReason
                ? `<div class="session-ctx-row__advice">${esc(s.actionReason)}</div>`
                : "";

            return `
              <div class="session-ctx-row">
                <div class="session-ctx-row__top">
                  <div class="session-ctx-row__id">
                    <div class="session-ctx-row__title-line">
                      <span class="beacon beacon--${beaconLevel}" aria-label="${esc(meta.label)}"></span>
                      ${s.isBusy ? `<span class="pill pill--orca">LIVE</span>` : ""}
                      <button type="button" class="session-title-btn" data-action="open-session-analytics" data-sid="${esc(s.conversationId)}" title="${esc(s.title)}">${esc(s.title)}</button>
                    </div>
                    <span class="model-sub-id">${esc(wsTag + srcTag + modelInfo + costTag)}</span>
                  </div>
                  <div class="row-actions row-actions--tight">
                    <span class="action-pill ${meta.badgeCls}">${esc(meta.label)}</span>
                    ${compactCountPill}
                    <button
                      type="button"
                      class="mini-ring-btn"
                      data-action="open-session-analytics"
                      data-sid="${esc(s.conversationId)}"
                      aria-label="Optimum ${optScore}/100 · Mở biểu đồ Context Window ${esc(s.title)}"
                      title="Optimum ${optScore}/100 · Bấm xem biểu đồ chi tiết"
                    >${renderMiniOptimumRing(optScore, optState)}</button>
                  </div>
                </div>

                <div class="session-ctx-row__visual">
                  <div class="ctx-meter" title="Ngữ cảnh ${fmtTokens(s.currentContext)} / ${fmtTokens(winLimit)} · Mốc /compact ${fmtTokens(cmpAt)} · Mốc đổi phiên ${fmtTokens(newAt)}">
                    <div class="ctx-meter__fill" style="width: ${currPctBar.toFixed(1)}%; background-color: ${meta.colorVar}"></div>
                    ${peakPctBar > 0 ? `<span class="ctx-meter__peak" style="left: ${peakPctBar.toFixed(1)}%" title="Đỉnh trước compact: ${fmtTokens(s.peakContext)}"></span>` : ""}
                    <span class="ctx-meter__tick ctx-meter__tick--warn" style="left: ${cmpTickPct.toFixed(1)}%" title="Mốc nên /compact (${fmtTokens(cmpAt)})"></span>
                    <span class="ctx-meter__tick ctx-meter__tick--danger" style="left: ${newTickPct.toFixed(1)}%" title="Mốc nên đổi phiên (${fmtTokens(newAt)})"></span>
                  </div>
                  ${renderContextSparklineSvg(s)}
                </div>

                <div class="session-ctx-row__meta">
                  <span class="session-ctx-row__nums">
                    <strong>${fmtTokens(s.currentContext)}</strong> / ${fmtTokens(winLimit)} (${winPctTxt}%)${peakPctBar > 0 ? ` · Đỉnh ${fmtTokens(s.peakContext)}` : ""} · Cache ${(s.recentCachePct || 0).toFixed(0)}% · ${s.stepCount} steps · Σ ${fmtTokens(s.inputTokens + s.cacheReadTokens + s.outputTokens)}
                  </span>
                  <div class="row-actions row-actions--tight">
                    <button
                      type="button"
                      class="icon-btn"
                      data-action="open-session-analytics"
                      data-sid="${esc(s.conversationId)}"
                      aria-label="Biểu đồ Context Window ${esc(s.title)}"
                      title="Biểu đồ Context Window, Optimum & Chi phí"
                    >${icon("chartBar")}</button>
                    ${compactBtn}
                    ${handoffBtn}
                    <button
                      type="button"
                      class="icon-btn"
                      data-action="open-resume-modal"
                      data-sid="${esc(s.conversationId)}"
                      data-title="${esc(s.title)}"
                      data-source="${esc(s.source || "agy-cli")}"
                      data-env="${esc(defaultEnv)}"
                      aria-label="Mở phiên ${esc(s.title)} lên tab ORCA"
                      title="Mở /resume lên tab ORCA"
                    >${icon("playerPlay")}</button>
                  </div>
                </div>
                ${adviceHtml}
              </div>
            `;
          })
          .join("")
      : `<p class="quota-note" style="padding: 0.65rem">Chưa ghi nhận phiên chạy nào.</p>`;

  const stepSummaryBadges: string[] = [];
  if (newCount > 0) {
    stepSummaryBadges.push(`<span class="pill pill--danger">${icon("alertTriangle")} ${newCount} nên đổi phiên</span>`);
  }
  if (compactCount > 0) {
    stepSummaryBadges.push(`<span class="pill pill--warn">${icon("alertTriangle")} ${compactCount} nên /compact</span>`);
  }
  if (stepSummaryBadges.length === 0) {
    stepSummaryBadges.push(`<span class="pill pill--active">${icon("check")} Context tối ưu</span>`);
  }
  const stepSummaryBadge = `<div class="row-actions row-actions--tight">${stepSummaryBadges.join("")}</div>`;

  const pWeekIn = weekTotal > 0 ? (t.weekInputTokens / weekTotal) * 100 : 0;
  const pWeekCa = weekTotal > 0 ? (t.weekCacheReadTokens / weekTotal) * 100 : 0;
  const pWeekOut = weekTotal > 0 ? (t.weekOutputTokens / weekTotal) * 100 : 0;
  const compositionHtml =
    weekTotal > 0
      ? `
        <div class="comp-card">
          <div class="comp-card__hdr">
            <span class="comp-card__title">Cơ cấu Token 7 ngày</span>
            <span class="comp-card__save">Tiết kiệm ${fmtUsd(t.weekCacheSavedUsd || 0)} nhờ Cache</span>
          </div>
          <div class="comp-track">
            ${pWeekIn > 0.2 ? `<i class="comp-seg comp-seg--in" style="width: ${pWeekIn.toFixed(1)}%"></i>` : ""}
            ${pWeekCa > 0.2 ? `<i class="comp-seg comp-seg--cache" style="width: ${pWeekCa.toFixed(1)}%"></i>` : ""}
            ${pWeekOut > 0.2 ? `<i class="comp-seg comp-seg--out" style="width: ${pWeekOut.toFixed(1)}%"></i>` : ""}
          </div>
          <div class="comp-legend num">
            <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-blue)"></i>Mới ${fmtTokens(t.weekInputTokens)} · ${Math.round(pWeekIn)}%</span>
            <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-cyan)"></i>Cache ${fmtTokens(t.weekCacheReadTokens)} · ${Math.round(pWeekCa)}%</span>
            <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-purple)"></i>Out ${fmtTokens(t.weekOutputTokens)} · ${Math.round(pWeekOut)}%</span>
          </div>
        </div>
      `
      : "";

  return `
    <div class="model-strip">
      <div class="model-chip">
        <span class="model-chip__k">Claude Code Model</span>
        <span class="model-chip__v" title="${esc(t.claudeActiveModel || "—")}">${esc(t.claudeActiveModel || "Chưa thiết lập")}</span>
      </div>
      <div class="model-chip">
        <span class="model-chip__k">AGY CLI Model</span>
        <span class="model-chip__v" title="${esc(t.agyActiveModel || "—")}">${esc(t.agyActiveModel || "Chưa thiết lập")}</span>
      </div>
    </div>

    <div class="kpi-strip">
      <div class="kpi-cell kpi-cell--green">
        <span class="kpi-cell__label">Cửa sổ 5 Giờ</span>
        <span class="kpi-cell__val">${fmtTokens(fiveHTotal)}</span>
        <span class="kpi-cell__sub">${t.fiveHourTurns} turns · ${fmtUsd(t.fiveHourCostUsd || 0)}</span>
      </div>
      <div class="kpi-cell kpi-cell--blue">
        <span class="kpi-cell__label">Cửa sổ 7 Ngày</span>
        <span class="kpi-cell__val">${fmtTokens(weekTotal)}</span>
        <span class="kpi-cell__sub">${t.weekTurns} turns · ${fmtUsd(t.weekCostUsd || 0)}</span>
      </div>
      <div class="kpi-cell kpi-cell--cyan">
        <span class="kpi-cell__label">Cache Hit</span>
        <span class="kpi-cell__val">${t.cacheHitPct.toFixed(1)}%</span>
        <span class="kpi-cell__sub">Tiết kiệm ${fmtUsd(t.weekCacheSavedUsd || 0)}</span>
      </div>
    </div>

    ${compositionHtml}

    <section class="section-block">
      <h2 class="section-block__title">Phân bổ theo model (7 ngày)</h2>
      <table class="spec-table">
        <thead>
          <tr>
            <th>Model</th>
            <th class="num">Turns</th>
            <th class="num">In</th>
            <th class="num">Cache</th>
            <th class="num">Out</th>
          </tr>
        </thead>
        <tbody>${modelRows}</tbody>
      </table>
    </section>

    <section class="section-block">
      <div class="row-between">
        <h2 class="section-block__title">Context Window từng phiên</h2>
        ${stepSummaryBadge}
      </div>
      <div class="session-ctx-legend">Xanh: Tối ưu · Vàng: Nên /compact · Đỏ: Đổi phiên · Vạch đứng: mốc hiệu quả</div>
      <div class="session-ctx-list">${sessionRows}</div>
    </section>
  `;
}

function renderOrcaFleetBlock(envSelector: string): string {
  if (!state) return "";
  const agents = state.orcaLiveAgents;
  const rows =
    agents.length > 0
      ? agents
          .map((ag) => {
            const stCls = ag.state === "working" ? "beacon--warn" : "beacon--ok";
            const stTxt = ag.state === "working" ? "Running" : "Idle";
            const handle = ag.terminalHandle || "";
            const matchedSess = findMatchingSessionForOrcaAgent(ag);
            const sessAct = matchedSess ? resolveSessionAction(matchedSess) : "";
            const sessMeta = matchedSess ? getSessionActionMeta(sessAct) : null;
            const ctxBadge =
              matchedSess && matchedSess.currentContext > 0 && sessMeta
                ? `<button type="button" class="action-pill ${sessMeta.badgeCls}" data-action="open-session-analytics" data-sid="${esc(matchedSess.conversationId)}" title="Ngữ cảnh phiên · Bấm xem biểu đồ Context Window">${fmtTokens(matchedSess.currentContext)} · ${esc(sessMeta.shortLabel)}</button>`
                : "";
            const actions = handle
              ? `
                <div class="row-actions row-actions--tight">
                  <button type="button" class="icon-btn" data-action="focus-orca-tab" data-handle="${esc(handle)}" data-env="${esc(envSelector)}" aria-label="Focus tab" title="Focus tab trong ORCA">${icon("focus2")}</button>
                  <button type="button" class="btn ${sessAct === "compact" ? "btn--warn" : ""}" data-action="send-orca-compact" data-handle="${esc(handle)}" data-env="${esc(envSelector)}" title="Gửi /compact lên tab này">/compact</button>
                  <button type="button" class="icon-btn" data-action="smart-handoff-tab" data-handle="${esc(handle)}" data-env="${esc(envSelector)}" aria-label="Đổi sang tài khoản nhiều quota nhất" title="Đổi sang TK dư nhiều % nhất & continue">${icon("bolt")}</button>
                </div>
              `
              : `<span class="pill">No PTY</span>`;

            return `
              <div class="fleet-row">
                <div class="fleet-row__info">
                  <div class="fleet-row__title">
                    <span class="beacon ${stCls}" aria-hidden="true"></span>
                    <span>${esc(ag.repo || ag.agent)}</span>
                    <span class="pill">${esc(ag.agent)} · ${esc(stTxt)}</span>
                    ${ctxBadge}
                  </div>
                  <span class="fleet-row__sub">${esc(ag.workspace || ag.title || "ORCA tab")}</span>
                </div>
                ${actions}
              </div>
            `;
          })
          .join("")
      : `<p class="quota-note">Không có agent ORCA nào đang mở.</p>`;

  return `
    <section class="section-block">
      <div class="row-between">
        <h2 class="section-block__title">ORCA Agents Live (${agents.length})</h2>
        <button type="button" class="btn" data-action="refresh-remote">${icon("refresh")} Làm mới</button>
      </div>
      ${rows}
    </section>
  `;
}

function renderSearchBlock(
  scope: "local" | "remote",
  query: string,
  hits: OrcaSearchHit[],
  envSelector: string
): string {
  const inputId = scope === "local" ? "local-search-input" : "remote-search-input";
  const rows =
    hits.length > 0
      ? hits
          .map(
            (h) => `
          <div class="fleet-row">
            <div class="fleet-row__info">
              <div class="fleet-row__title">
                <span class="pill pill--source">${esc(h.agent)}</span>
                <span>${esc(h.title)}</span>
              </div>
              <span class="fleet-row__sub">${esc(h.snippet || h.workspace)}</span>
            </div>
            ${
              h.sessionId
                ? `<button type="button" class="icon-btn" data-action="open-resume-modal" data-sid="${esc(h.sessionId)}" data-title="${esc(h.title)}" data-source="${esc(h.agent === "claude" ? "claude-code" : "agy-cli")}" data-env="${esc(envSelector)}" title="Mở trên ORCA">${icon("playerPlay")}</button>`
                : ""
            }
          </div>
        `
          )
          .join("")
      : "";

  return `
    <section class="section-block">
      <h2 class="section-block__title">Tìm kiếm phiên ORCA${envSelector ? ` (${esc(envSelector)})` : ""}</h2>
      <div class="search-bar">
        <input type="text" class="text-input" id="${inputId}" placeholder="Nhập từ khoá trong hội thoại…" value="${esc(query)}" />
        <button type="button" class="btn" data-action="run-orca-search" data-scope="${scope}" data-env="${esc(envSelector)}" ${searchBusy ? 'data-state="loading" disabled' : ""}>
          ${icon("search")} Tìm
        </button>
      </div>
      ${rows}
    </section>
  `;
}

function renderTokensPanel(): string {
  if (!state) return "";
  const stepLimit = state.settings.sessionStepLimit || 800;
  return `
    <div class="panel-stack">
      ${renderSharedTelemetryBlocks(state.telemetry, stepLimit, "")}
      ${renderOrcaFleetBlock(state.settings.remoteOrcaEnv || "")}
      ${renderSearchBlock("local", localSearchQuery, localSearchHits, "")}
    </div>
  `;
}

function renderRemoteHostPanel(): string {
  if (!state) return "";
  const s = state.settings;
  const r = state.remoteHost;
  const hostTitle = s.remoteHostName || "Host";
  const stepLimit = s.sessionStepLimit || 800;

  if (!s.remoteHostUrl.trim()) {
    return `
      <section class="empty-state">
        <h2 class="empty-state__title">Chưa kết nối Client - Host qua Tailscale</h2>
        <p class="empty-state__desc">
          Trên máy <strong>Host</strong> (ví dụ Tailscale <code>100.99.204.17</code>), mở <strong>zSD → Cài đặt → Đồng bộ Client - Host</strong> và bật <strong>Chế độ Host</strong>. Sau đó nhập URL Tailscale + Pairing Token vào <strong>Chế độ Client</strong> trên máy này để đọc model, token và phiên của Host.
        </p>
        <button type="button" class="btn btn--primary" data-action="go-settings-remote">${icon("plugConnected")} Cấu hình kết nối ngay</button>
      </section>
    `;
  }

  const statusBanner = `
    <div class="orca-banner">
      <div class="orca-banner__left">
        <span class="beacon ${r.connected ? "beacon--ok" : "beacon--danger"}" aria-hidden="true"></span>
        <span>${esc(hostTitle)}${r.hostName ? ` (${esc(r.hostName)})` : ""}:</span>
        <span class="orca-banner__email">${esc(r.connected ? `Connected · ${fmtAge(r.fetchedAtMs)}` : r.error || "Offline")}</span>
      </div>
      <button type="button" class="btn" data-action="refresh-remote">${icon("refresh")} Sync</button>
    </div>
  `;

  if (!r.telemetry) {
    return `
      <div class="panel-stack">
        ${statusBanner}
        <p class="quota-note">${esc(r.error || "Đang thử kết nối qua Tailscale… Kiểm tra Firewall / Token trên máy Host.")}</p>
        ${renderSearchBlock("remote", remoteSearchQuery, remoteSearchHits, s.remoteOrcaEnv || "")}
      </div>
    `;
  }

  return `
    <div class="panel-stack">
      ${statusBanner}
      ${renderSharedTelemetryBlocks(r.telemetry, stepLimit, s.remoteOrcaEnv || "")}
      ${renderSearchBlock("remote", remoteSearchQuery, remoteSearchHits, s.remoteOrcaEnv || "")}
    </div>
  `;
}

function renderSettingsPanel(): string {
  if (!state) return "";
  const s = state.settings;
  const ota = state.otaInfo;
  const mcp = state.mcpStatus;

  const toneOptions = TONE_OPTIONS.map(
    (t) =>
      `<option value="${t.id}" ${s.tone === t.id ? "selected" : ""}>${esc(t.name)} · ${esc(t.desc)}</option>`
  ).join("");

  const scaleOptions = FONT_SCALE_PRESETS.map((p) => {
    const active = Math.abs((s.fontScale || 1.0) - p.value) < 0.03;
    return `<option value="${p.value}" ${active ? "selected" : ""}>${esc(p.label)}</option>`;
  }).join("");

  const accountRows = state.accounts
    .map((a, idx) => {
      const accColor = getAccountColorCss(a.color);
      return `
        <div
          class="settings-item setting-account-row"
          style="--acc-color: ${accColor}"
          data-reorder-item="setting-row"
          data-account-id="${esc(a.id)}"
        >
          <div class="account-card__left">
            <button type="button" class="drag-handle" data-drag-handle aria-label="Kéo thả ${esc(a.label)}">${icon("gripVertical")}</button>
            <span class="acc-dot" aria-hidden="true"></span>
            <div class="setting-row__info">
              <span class="setting-row__label">${esc(a.label)}${a.isActive ? " · Active" : ""}</span>
              <span class="setting-row__hint">${esc(a.email)}</span>
            </div>
          </div>
          <div class="row-actions row-actions--tight">
            <button type="button" class="icon-btn" data-action="move-account" data-id="${esc(a.id)}" data-dir="up" aria-label="Đưa lên" ${idx === 0 ? "disabled" : ""}>${icon("arrowUp")}</button>
            <button type="button" class="icon-btn" data-action="move-account" data-id="${esc(a.id)}" data-dir="down" aria-label="Đưa xuống" ${idx === state!.accounts.length - 1 ? "disabled" : ""}>${icon("arrowDown")}</button>
            <button type="button" class="icon-btn" data-action="rename-account" data-id="${esc(a.id)}" data-current="${esc(a.label)}" data-color="${esc(a.color || "cobalt")}" aria-label="Sửa ${esc(a.label)}">${icon("pencil")}</button>
            <button type="button" class="icon-btn btn--danger" data-action="remove-account" data-id="${esc(a.id)}" aria-label="Xoá ${esc(a.label)}">${icon("trash")}</button>
          </div>
        </div>
      `;
    })
    .join("");

  const hostCandidates = state.localIps.map((ip) => ({
    ip,
    url: `http://${ip}:${s.hostServerPort}`,
    isTailscale: isTailscaleIp(ip),
  }));
  const hostIpHint =
    hostCandidates.length > 0
      ? hostCandidates[0].url
      : `http://<IP-Tailscale>:${s.hostServerPort}`;
  const hostCandidateButtons = hostCandidates
    .map(
      (c) =>
        `<button type="button" class="btn ${c.isTailscale ? "btn--primary" : ""}" data-action="copy-text" data-copy="${esc(c.url)}" data-label="${c.isTailscale ? "Tailscale URL" : "LAN URL"}">${icon("copy")} ${c.isTailscale ? "Tailscale" : "LAN"}: ${esc(c.ip)}</button>`
    )
    .join("");

  const envOptions = [
    `<option value="" ${!s.remoteOrcaEnv ? "selected" : ""}>ORCA Local</option>`,
    ...state.orcaEnvironments.map(
      (e) =>
        `<option value="${esc(e.id)}" ${s.remoteOrcaEnv === e.id || s.remoteOrcaEnv === e.name ? "selected" : ""}>${esc(e.name)}</option>`
    ),
  ].join("");

  const es = state.einkStatus;
  const hasEinkTarget = Boolean(s.einkDeviceId.trim() || s.einkDeviceName.trim());
  const selectedDevLabel = s.einkDeviceName || s.einkDeviceId || "Chưa chọn thiết bị";
  const selectedMacHint = s.einkDeviceId && s.einkDeviceId !== s.einkDeviceName ? ` · ID/MAC: ${s.einkDeviceId}` : "";
  const envTelemetry =
    es.lastBattMv != null && es.lastBattMv > 0
      ? ` · Pin ${(es.lastBattMv / 1000).toFixed(1)}v${es.lastTempC != null ? ` · ${es.lastTempC}°C` : ""}`
      : es.lastTempC != null
        ? ` · ${es.lastTempC}°C`
        : "";
  const einkLastLine = es.busy
    ? "Đang gửi dữ liệu BLE tới DIY-2_13C…"
    : es.lastError
      ? `Lỗi BLE: ${es.lastError}`
      : es.lastPushMs > 0
        ? `Đã đẩy lúc ${fmtAge(es.lastPushMs)}${es.lastFw ? ` · FW ${es.lastFw}` : ""}${es.lastMtu ? ` · MTU ${es.lastMtu}` : ""}${envTelemetry}${es.lastDurationMs ? ` · ${(es.lastDurationMs / 1000).toFixed(1)}s` : ""}`
        : "Sẵn sàng · Kết nối trực tiếp qua Bluetooth LE (không cần elink-config).";
  const isPortraitLayout = s.einkLayout !== "landscape_dashboard";

  const einkDeviceRows =
    einkFoundDevices.length > 0
      ? `<div class="eink-device-list">${einkFoundDevices
          .map((d) => {
            const isSel =
              (s.einkDeviceId && d.id === s.einkDeviceId) ||
              (s.einkDeviceName && d.name === s.einkDeviceName);
            const rssiTxt = d.rssi != null ? ` · ${d.rssi} dBm` : "";
            const addrTxt = d.address ? ` · ${d.address}` : "";
            const matchTag = d.matchedTarget ? ` <span class="optimum-badge optimum-badge--ok">Đích danh</span>` : "";
            return `
              <div class="eink-device-row${isSel ? " eink-device-row--selected" : ""}">
                <div class="setting-row__info">
                  <span class="setting-row__label">${esc(d.name)}${matchTag}</span>
                  <span class="setting-row__hint">${esc(d.deviceKind)}${esc(addrTxt)}${esc(rssiTxt)}</span>
                </div>
                <button type="button" class="btn ${isSel ? "btn--active" : ""}" data-action="eink-select-device" data-id="${esc(d.id)}" data-name="${esc(d.name)}">
                  ${isSel ? "Đang chọn" : "Chọn"}
                </button>
              </div>
            `;
          })
          .join("")}</div>`
      : "";
  const einkTargetInputVal = einkTargetQuery || s.einkDeviceName || "";

  const otaStatusText = ota.error
    ? ota.error
    : ota.updateAvailable
      ? `Có bản mới ${ota.latestVersion || ""}`
      : ota.latestVersion
        ? `Mới nhất (${ota.latestVersion})`
        : `v${state.appVersion}`;

  return `
    <div class="panel-stack">
      <section class="section-block">
        <h2 class="section-block__title">Hiển thị</h2>
        <div class="settings-group">
          <div class="settings-item">
            <label class="setting-row__label" for="tone-select">Giao diện (Tone)</label>
            <select class="select-input" id="tone-select">${toneOptions}</select>
          </div>
          <div class="settings-item">
            <label class="setting-row__label" for="font-scale-select">Cỡ chữ</label>
            <select class="select-input" id="font-scale-select">${scaleOptions}</select>
          </div>
          <div class="settings-item">
            <label class="setting-row__label" for="step-limit-select">Ngưỡng Step / phiên</label>
            <select class="select-input" id="step-limit-select">
              <option value="600" ${s.sessionStepLimit === 600 ? "selected" : ""}>600 steps</option>
              <option value="800" ${s.sessionStepLimit === 800 ? "selected" : ""}>800 steps (Chuẩn)</option>
              <option value="1200" ${s.sessionStepLimit === 1200 ? "selected" : ""}>1.200 steps</option>
              <option value="1600" ${s.sessionStepLimit === 1600 ? "selected" : ""}>1.600 steps</option>
            </select>
          </div>
        </div>
      </section>

      <section class="section-block">
        <h2 class="section-block__title">ORCA &amp; Đồng bộ an toàn</h2>
        <div class="settings-group">
          <div class="settings-item">
            <div class="setting-row__info">
              <span class="setting-row__label">${icon("shieldCheck")} An toàn Chính sách Google (Policy-Safe)</span>
              <span class="setting-row__hint">Khóa sync nền acc phụ, nghỉ ≥90s/turn, tự lùi khi gặp 429 — 0% tự xoay acc</span>
            </div>
            ${renderSwitch("toggle-policy-safe", s.policySafeMode, "An toàn Chính sách Google")}
          </div>
          <div class="settings-item">
            <div class="setting-row__info">
              <label class="setting-row__label" for="inactive-interval-select">Đồng bộ nền</label>
              <span class="setting-row__hint">${s.policySafeMode ? "Đã khóa ở chế độ Chỉ Active (do bật Policy-Safe)" : "Giữ token tài khoản phụ nằm im, tránh OAuth flag"}</span>
            </div>
            <select class="select-input" id="inactive-interval-select" ${s.policySafeMode ? "disabled" : ""}>
              <option value="0" ${s.inactiveSyncMinutes === 0 ? "selected" : ""}>Chỉ Active (An toàn)</option>
              <option value="30" ${s.inactiveSyncMinutes === 30 ? "selected" : ""}>30 phút</option>
              <option value="60" ${s.inactiveSyncMinutes === 60 ? "selected" : ""}>60 phút</option>
              <option value="120" ${s.inactiveSyncMinutes === 120 ? "selected" : ""}>120 phút</option>
            </select>
          </div>
          <div class="settings-item">
            <span class="setting-row__label">Tự sync Active sau turn</span>
            ${renderSwitch("toggle-autoturn", s.autoRefreshOnTurn, "Tự sync Active sau turn")}
          </div>
          <div class="settings-item">
            <span class="setting-row__label">Đồng bộ chuyển TK sang ORCA</span>
            ${renderSwitch("toggle-sync-orca", s.syncOrcaOnSwitch, "Đồng bộ chuyển tài khoản sang ORCA")}
          </div>
          <div class="settings-item">
            <div class="setting-row__info">
              <span class="setting-row__label">StatusLine trong terminal ORCA</span>
              <span class="setting-row__hint">Thay thế dòng mặc định của agy CLI (thông tin model, tips). Tắt để hiển thị mặc định của agy.</span>
            </div>
            ${renderSwitch("toggle-statusline", s.orcaStatuslineEnabled, "StatusLine trong terminal ORCA")}
          </div>
          <div class="settings-item">
            <div class="setting-row__info">
              <span class="setting-row__label">zSD MCP Server (<code>--mcp</code>)</span>
              <span class="setting-row__hint">AGY: ${mcp.agyInstalled ? "OK" : "—"} · Claude: ${mcp.claudeInstalled ? "OK" : "—"}</span>
            </div>
            <button type="button" class="btn ${(mcp.agyInstalled || mcp.claudeInstalled) ? "" : "btn--primary"}" data-action="install-mcp">
              ${icon("plugConnected")} ${(mcp.agyInstalled && mcp.claudeInstalled) ? "Cập nhật" : "Cài MCP"}
            </button>
          </div>
          <div class="settings-item settings-item--stack">
            <div class="setting-row__info">
              <label class="field__label" for="custom-ca-input">Chứng chỉ CA công ty / Proxy TLS (tùy chọn)</label>
              <span class="setting-row__hint">Tự nạp Mozilla + OS Root CA; nếu mạng công ty có proxy HTTPS riêng, dán đường dẫn file <code>.pem</code> / <code>.crt</code> / <code>.cer</code></span>
            </div>
            <div class="search-bar">
              <input type="text" id="custom-ca-input" class="text-input" value="${esc(s.customCaCertPath)}" placeholder="C:\\certs\\company-ca.crt hoặc /path/to/ca.pem" />
              <button type="button" class="btn" id="save-custom-ca-btn">Lưu CA</button>
            </div>
          </div>
        </div>
      </section>

      <section class="section-block" id="settings-remote-section">
        <h2 class="section-block__title">Client - Host (Tailscale / LAN)</h2>
        <div class="settings-group">
          <div class="settings-item">
            <div class="setting-row__info">
              <span class="setting-row__label">${icon("server")} Chế độ Host</span>
              <span class="setting-row__hint">Chia sẻ telemetry non-secret cho Client</span>
            </div>
            ${renderSwitch("toggle-host-server", s.hostServerEnabled, "Chế độ Host")}
          </div>
          ${
            s.hostServerEnabled
              ? `
                <div class="settings-item settings-item--stack">
                  <div class="mono-box">${esc(hostIpHint)} · Token: ${esc(s.hostServerToken)}</div>
                  <div class="url-chip-list">
                    ${hostCandidateButtons || `<button type="button" class="btn" data-action="copy-text" data-copy="${esc(hostIpHint)}" data-label="URL">${icon("copy")} URL</button>`}
                    <button type="button" class="btn" data-action="copy-text" data-copy="${esc(s.hostServerToken)}" data-label="Token">${icon("copy")} Token</button>
                    <button type="button" class="btn" data-action="regen-host-token">${icon("refresh")} Đổi Token</button>
                  </div>
                </div>
              `
              : ""
          }
          <div class="settings-item settings-item--stack">
            <span class="setting-row__label">${icon("plugConnected")} Chế độ Client (Kết nối tới Host)</span>
            <div class="form-grid-2">
              <div class="field">
                <label class="field__label" for="remote-name-input">Tên tab Host</label>
                <input type="text" id="remote-name-input" class="text-input" value="${esc(s.remoteHostName)}" placeholder="Host" />
              </div>
              <div class="field">
                <label class="field__label" for="remote-orca-env-select">ORCA Environment</label>
                <select id="remote-orca-env-select" class="select-input">${envOptions}</select>
              </div>
            </div>
            <div class="form-grid-2">
              <div class="field">
                <label class="field__label" for="remote-url-input">URL Tailscale Host</label>
                <input type="text" id="remote-url-input" class="text-input" value="${esc(s.remoteHostUrl)}" placeholder="http://100.99.204.17:39471" />
              </div>
              <div class="field">
                <label class="field__label" for="remote-token-input">Pairing Token</label>
                <input type="password" id="remote-token-input" class="text-input" value="${esc(s.remoteHostToken)}" placeholder="Token Host" />
              </div>
            </div>
            <div class="row-between">
              <span class="setting-row__hint">${state.remoteHost.connected ? "Đã kết nối" : s.remoteHostUrl ? esc(state.remoteHost.error || "Chưa kết nối") : "Chưa cấu hình"}</span>
              <button type="button" class="btn btn--primary" id="save-remote-btn">Lưu &amp; Kết nối</button>
            </div>
          </div>
        </div>
      </section>

      <section class="section-block" data-reorder-container="settings">
        <div class="row-between">
          <h2 class="section-block__title">Tài khoản cố định (${state.accounts.length})</h2>
          <button type="button" class="btn" data-action="open-add-dialog">${icon("plus")} Thêm</button>
        </div>
        <div class="settings-group">
          ${accountRows || `<div class="settings-item"><span class="setting-row__hint">Chưa có tài khoản đã lưu.</span></div>`}
        </div>
      </section>

      <section class="section-block" id="settings-eink-section">
        <div class="row-between">
          <h2 class="section-block__title">${icon("bluetooth")} Màn hình E-Ink Bluetooth (DIY-2_13C · 252×120)</h2>
          <button type="button" class="btn" data-action="open-external-url" data-url="https://elink-config.github.io/" title="Mở elink-config để nâng cấp FW v0.9 (OTA)">elink-config OTA</button>
        </div>
        <div class="settings-group">
          <div class="settings-item settings-item--stack">
            <div class="row-between">
              <span class="setting-row__label">${icon("einkDisplay")} Xem trước hiển thị (3 màu Đen / Trắng / Đỏ)</span>
              <button type="button" class="btn" data-action="eink-refresh-preview">${icon("refresh")} Cập nhật ảnh</button>
            </div>
            <div class="eink-preview-frame">
              <canvas id="eink-preview-canvas" class="eink-canvas${isPortraitLayout ? " eink-canvas--portrait" : ""}" width="${isPortraitLayout ? 120 : 252}" height="${isPortraitLayout ? 252 : 120}" aria-label="Xem trước màn hình E-Ink DIY-2_13C"></canvas>
            </div>
            <span class="setting-row__hint${es.lastError ? " quota-note--error" : ""}">${esc(einkLastLine)}</span>
          </div>

          <div class="settings-item">
            <label class="setting-row__label" for="eink-layout-select">Kiểu hiển thị E-Ink</label>
            <select class="select-input" id="eink-layout-select">
              <option value="portrait_calendar" ${isPortraitLayout ? "selected" : ""}>Dọc: Lịch tháng + AI (120×252 · Khuyên dùng)</option>
              <option value="landscape_dashboard" ${!isPortraitLayout ? "selected" : ""}>Ngang: Bảng 3 cột AI (252×120)</option>
            </select>
          </div>

          <div class="settings-item settings-item--stack">
            <div class="row-between">
              <div class="setting-row__info">
                <span class="setting-row__label">Thiết bị: <strong>${esc(selectedDevLabel)}</strong></span>
                <span class="setting-row__hint">Tương thích chuẩn BLE DIY-2_13C (FW v0.8 / v0.9)${esc(selectedMacHint)} · Ngắt elink-config trên web trước khi quét</span>
              </div>
              <div class="row-actions row-actions--tight">
                <button type="button" class="btn" data-action="eink-scan" ${einkScanBusy ? 'data-state="loading" disabled' : ""}>
                  ${icon("bluetooth")} ${einkScanBusy ? "Đang quét…" : "Quét E-Ink"}
                </button>
                <button type="button" class="btn" data-action="eink-open-web-bridge" title="Mở cầu nối Chrome/Edge Web Bluetooth để quét &amp; đẩy trực tiếp rồi lưu MAC về zSD">
                  Cầu nối Chrome/Edge (Web BLE)
                </button>
              </div>
            </div>
            <div class="search-bar">
              <input type="text" id="eink-target-input" class="text-input" maxlength="40" value="${esc(einkTargetInputVal)}" placeholder="Nhập tên hoặc MAC, VD: DIY-2_13C-2ABF hoặc 18BC5A7C2ABF" />
              <button type="button" class="btn" data-action="eink-scan-target" ${einkScanBusy ? 'data-state="loading" disabled' : ""}>
                ${icon("bluetooth")} ${einkScanBusy ? "Đang tìm…" : "Tìm đích danh"}
              </button>
              <button type="button" class="btn" data-action="eink-save-manual-target" title="Lưu thẳng mã thiết bị hoặc MAC 12 ký tự để đẩy ngay">Lưu mã</button>
            </div>
            <div class="row-between">
              <span class="setting-row__hint">Hiện tất cả thiết bị BLE xung quanh (chẩn đoán)</span>
              ${renderSwitch("toggle-eink-show-all-ble", einkIncludeAllBle, "Hiện tất cả BLE xung quanh")}
            </div>
            ${einkScanDiagnostic ? `<span class="setting-row__hint">${esc(einkScanDiagnostic)}</span>` : ""}
            ${einkDeviceRows}
            <div class="row-actions row-actions--tight">
              <button type="button" class="btn btn--primary" data-action="eink-push-now" ${es.busy || !hasEinkTarget ? "disabled" : ""} ${es.busy ? 'data-state="loading"' : ""}>
                ${icon("einkDisplay")} ${es.busy ? "Đang đẩy ảnh…" : "Đẩy ngay lên E-Ink"}
              </button>
              <button type="button" class="btn" data-action="eink-sync-clock" ${einkClockBusy || es.busy || !hasEinkTarget ? "disabled" : ""}>
                ${einkClockBusy ? "Đang đồng bộ…" : isPortraitLayout ? "Về lịch gốc (Mode 16)" : "Về đồng hồ"}
              </button>
              <button type="button" class="btn" data-action="eink-open-web-bridge">
                Cầu nối Chrome/Edge (Web BLE)
              </button>
            </div>
          </div>

          <div class="settings-item">
            <div class="setting-row__info">
              <span class="setting-row__label">Tự động đẩy khi quota / usage thay đổi</span>
              <span class="setting-row__hint">Chỉ đẩy khi số liệu đổi thật sự để tiết kiệm pin CR2450/Li-ion</span>
            </div>
            ${renderSwitch("toggle-eink-enabled", s.einkEnabled, "Tự động đồng bộ E-Ink")}
          </div>

          <div class="settings-item">
            <label class="setting-row__label" for="eink-interval-select">Chu kỳ kiểm tra đẩy E-Ink</label>
            <select class="select-input" id="eink-interval-select">
              <option value="0" ${s.einkAutoSyncMinutes === 0 ? "selected" : ""}>Chỉ đẩy thủ công</option>
              <option value="10" ${s.einkAutoSyncMinutes === 10 ? "selected" : ""}>10 phút (giống AJS)</option>
              <option value="15" ${s.einkAutoSyncMinutes === 15 ? "selected" : ""}>15 phút (Khuyên dùng)</option>
              <option value="30" ${s.einkAutoSyncMinutes === 30 ? "selected" : ""}>30 phút</option>
              <option value="60" ${s.einkAutoSyncMinutes === 60 ? "selected" : ""}>60 phút</option>
            </select>
          </div>

          <div class="settings-item">
            <label class="setting-row__label" for="eink-warn-select">Báo ĐỎ trên E-Ink khi còn ≤</label>
            <select class="select-input" id="eink-warn-select">
              <option value="15" ${s.einkWarnPct === 15 ? "selected" : ""}>15%</option>
              <option value="20" ${s.einkWarnPct === 20 ? "selected" : ""}>20%</option>
              <option value="25" ${s.einkWarnPct === 25 ? "selected" : ""}>25% (Khuyên dùng)</option>
              <option value="35" ${s.einkWarnPct === 35 ? "selected" : ""}>35%</option>
            </select>
          </div>

          <div class="settings-item">
            <span class="setting-row__label">Xoay ngược màn hình 180°</span>
            ${renderSwitch("toggle-eink-flip", s.einkFlip180, "Xoay ngược E-Ink 180 độ")}
          </div>

          <div class="settings-item">
            <div class="setting-row__info">
              <span class="setting-row__label">Lưu vào khe ảnh Flash (chỉ FW ≥ 1.5)</span>
              <span class="setting-row__hint">Tắt (mặc định) cho DIY-2_13C v0.8/v0.9 để tránh mòn flash</span>
            </div>
            ${renderSwitch("toggle-eink-slot", s.einkUseFlashSlot, "Lưu khe ảnh Flash")}
          </div>

          <div class="settings-item settings-item--stack">
            <label class="field__label" for="eink-footer-input">Chữ chân trang E-Ink (tùy chọn)</label>
            <div class="search-bar">
              <input type="text" id="eink-footer-input" class="text-input" maxlength="26" value="${esc(s.einkFooterText)}" placeholder="Ví dụ: MEOMEO WORKSTATION (bỏ trống để hiện model)" />
              <button type="button" class="btn" id="eink-footer-save-btn">Lưu</button>
            </div>
          </div>
        </div>
      </section>

      <section class="section-block">
        <h2 class="section-block__title">Ứng dụng &amp; OTA</h2>
        <div class="settings-group">
          <div class="settings-item">
            <div class="setting-row__info">
              <span class="setting-row__label">zSD v${esc(state.appVersion)}</span>
              <span class="setting-row__hint">${esc(otaStatusText)}</span>
            </div>
            <div class="row-actions row-actions--tight">
              <button type="button" class="btn" data-action="check-ota">${icon("refresh")} Kiểm tra</button>
              ${
                ota.updateAvailable && ota.downloadUrl && ota.assetName
                  ? `<button type="button" class="btn btn--primary" data-action="install-ota" data-url="${esc(ota.downloadUrl)}" data-asset="${esc(ota.assetName)}" ${otaInstalling ? 'data-state="loading" disabled' : ""}>${icon("download")} ${otaInstalling ? "Đang tải…" : "Cập nhật"}</button>`
                  : ""
              }
            </div>
          </div>
        </div>
      </section>

      <div class="row-between">
        <button type="button" class="btn" data-action="capture-current">Lưu login hiện tại</button>
        <button type="button" class="btn btn--danger" data-action="quit-app">Thoát app</button>
      </div>
    </div>
  `;
}

interface EnrichedSessionStep extends SessionStepPoint {
  cumCost: number;
  avgSoFar: number;
}

function buildAnalyticsStepSeries(r: SessionAnalyticsReport): EnrichedSessionStep[] {
  let runCost = 0;
  return r.steps.map((s, idx) => {
    runCost += Number(s.totalCost || 0);
    return {
      ...s,
      cumCost: runCost,
      avgSoFar: runCost / (idx + 1),
    };
  });
}

function renderStepCostChartSvg(steps: EnrichedSessionStep[], highlightStep: number | null): string {
  if (!steps.length) {
    return `<p class="quota-note">Chưa có dữ liệu chi phí từng bước.</p>`;
  }
  const w = 320;
  const h = 156;
  const padL = 48;
  const padR = 10;
  const padT = 14;
  const padB = 22;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;
  const maxStep = Math.max(...steps.map((s) => Number(s.totalCost || 0)), 0.0001);
  const maxCum = Math.max(Number(steps[steps.length - 1]?.cumCost || 0), 0.0001);

  const parts: string[] = [];
  for (let i = 0; i <= 4; i++) {
    const r = i / 4;
    const y = padT + plotH - r * plotH;
    parts.push(
      `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="var(--color-rule)" stroke-dasharray="3,3" />`
    );
    parts.push(
      `<text x="${padL - 5}" y="${(y + 3.5).toFixed(1)}" text-anchor="end" fill="var(--color-muted)" font-size="9.5" font-family="var(--font-mono)" font-weight="600">${esc(fmtUsd(maxStep * r))}</text>`
    );
  }

  const n = steps.length;
  const slotW = plotW / Math.max(n, 1);
  const barW = Math.max(3, Math.min(20, slotW * 0.62));
  const lblStep = Math.max(1, Math.ceil(n / 5));
  const cumPts: string[] = [];
  const avgPts: string[] = [];
  let lastAvgPt: { x: number; y: number } | null = null;

  steps.forEach((s, idx) => {
    const cx = padL + idx * slotW + slotW / 2;
    let curY = padT + plotH;
    const segs: [number, string][] = [
      [Number(s.inputCost || 0), "var(--chart-blue)"],
      [Number(s.cacheCost || 0), "var(--chart-cyan)"],
      [Number(s.outputCost || 0), "var(--chart-purple)"],
    ];
    let hasBar = false;
    segs.forEach(([val, col]) => {
      if (val <= 0) return;
      hasBar = true;
      const barH = Math.max(1.2, (val / maxStep) * plotH);
      curY -= barH;
      parts.push(
        `<rect x="${(cx - barW / 2).toFixed(1)}" y="${curY.toFixed(1)}" width="${barW.toFixed(1)}" height="${barH.toFixed(1)}" fill="${col}" rx="1.2" />`
      );
    });
    if (highlightStep === s.stepIndex && hasBar) {
      const totH = padT + plotH - curY;
      parts.push(
        `<rect x="${(cx - barW / 2 - 1.5).toFixed(1)}" y="${(curY - 1.5).toFixed(1)}" width="${(barW + 3).toFixed(1)}" height="${(totH + 3).toFixed(1)}" rx="2.5" fill="none" stroke="var(--color-ink)" stroke-width="1.4" />`
      );
    }
    if (maxStep > 0 && Number(s.totalCost || 0) >= maxStep - 1e-12) {
      parts.push(
        `<circle cx="${cx.toFixed(1)}" cy="${Math.max(padT + 3, curY - 5).toFixed(1)}" r="3.2" fill="var(--chart-rose)" />`
      );
    }
    const cyCum = padT + plotH - (Number(s.cumCost || 0) / maxCum) * plotH;
    cumPts.push(`${cx.toFixed(1)},${cyCum.toFixed(1)}`);

    const cyAvg = padT + plotH - Math.min(1, Number(s.avgSoFar || 0) / maxStep) * plotH;
    avgPts.push(`${cx.toFixed(1)},${cyAvg.toFixed(1)}`);
    if (s.avgSoFar > 0) lastAvgPt = { x: cx, y: cyAvg };

    if (idx === 0 || idx === n - 1 || (idx % lblStep === 0 && n - 1 - idx >= Math.ceil(lblStep * 0.6))) {
      parts.push(
        `<text x="${cx.toFixed(1)}" y="${h - 5}" text-anchor="middle" fill="var(--color-muted)" font-size="9.5" font-family="var(--font-mono)" font-weight="600">#${s.stepIndex}</text>`
      );
    }
    parts.push(
      `<rect class="chart-hit" data-step="${s.stepIndex}" x="${(padL + idx * slotW).toFixed(1)}" y="${padT}" width="${Math.max(4, slotW).toFixed(1)}" height="${plotH}" fill="transparent" style="cursor: pointer" />`
    );
  });

  if (cumPts.length > 1) {
    parts.push(
      `<polyline fill="none" stroke="var(--chart-green)" stroke-width="2" stroke-dasharray="4,2" stroke-linejoin="round" points="${cumPts.join(" ")}" pointer-events="none" />`
    );
  }
  if (avgPts.length > 1 && lastAvgPt) {
    parts.push(
      `<polyline fill="none" stroke="var(--chart-amber)" stroke-width="2.2" stroke-linejoin="round" stroke-linecap="round" points="${avgPts.join(" ")}" pointer-events="none" />`
    );
  }
  const avgEnd = lastAvgPt as { x: number; y: number } | null;
  if (avgEnd) {
    parts.push(
      `<circle cx="${avgEnd.x.toFixed(1)}" cy="${avgEnd.y.toFixed(1)}" r="3.1" fill="var(--chart-amber)" stroke="var(--color-paper)" stroke-width="1.1" pointer-events="none" />`
    );
  }

  return `<svg class="analytics-svg" viewBox="0 0 ${w} ${h}" role="img" aria-label="Biểu đồ chi phí từng bước">${parts.join("")}</svg>`;
}

function renderContextGaugeBar(r: SessionAnalyticsReport): string {
  const winLimit = r.contextWindowLimit || 1_000_000;
  const cmpAt = r.ctxCompactThreshold || 150_000;
  const newAt = r.ctxNewSessionThreshold || 300_000;
  const autoAt = r.autoCompactAt || 500_000;
  const scaleMax = Math.max(winLimit, r.peakContext || 0, r.currentContext || 0, 1);
  const act = r.optimum?.recommendedAction || "continue";
  const meta = getSessionActionMeta(act);
  const zOkW = Math.min(100, (cmpAt / scaleMax) * 100);
  const zWarnW = Math.max(0, Math.min(100, (newAt / scaleMax) * 100) - zOkW);
  const currW = Math.min(100, ((r.currentContext || 0) / scaleMax) * 100);
  const peakLeft =
    r.peakContext > r.currentContext * 1.04
      ? Math.min(99, (r.peakContext / scaleMax) * 100)
      : 0;
  const autoLeft = Math.min(99, (autoAt / scaleMax) * 100);

  return `
    <div class="ctx-gauge">
      <div class="ctx-gauge__track" title="Hiện tại ${fmtTokens(r.currentContext)} / ${fmtTokens(winLimit)} (${(r.optimum?.windowPct || 0).toFixed(1)}%)">
        <div class="ctx-gauge__zones" aria-hidden="true">
          <span class="ctx-gauge__zone ctx-gauge__zone--ok" style="width: ${zOkW.toFixed(1)}%"></span>
          <span class="ctx-gauge__zone ctx-gauge__zone--warn" style="width: ${zWarnW.toFixed(1)}%"></span>
          <span class="ctx-gauge__zone ctx-gauge__zone--danger" style="flex: 1"></span>
        </div>
        <div class="ctx-gauge__fill" style="width: ${currW.toFixed(1)}%; background-color: ${meta.colorVar}"></div>
        ${peakLeft > 0 ? `<span class="ctx-gauge__marker ctx-gauge__marker--peak" style="left: ${peakLeft.toFixed(1)}%" title="Đỉnh phiên: ${fmtTokens(r.peakContext)}"></span>` : ""}
        <span class="ctx-gauge__marker ctx-gauge__marker--auto" style="left: ${autoLeft.toFixed(1)}%" title="Mốc tự nén (Auto-compact): ${fmtTokens(autoAt)}"></span>
      </div>
      <div class="ctx-gauge__legend">
        <span>Hiện tại <strong>${fmtTokens(r.currentContext)}</strong></span>
        <span style="color: var(--chart-amber)">/compact ${fmtTokens(cmpAt)}</span>
        <span style="color: var(--chart-rose)">Đổi phiên ${fmtTokens(newAt)}</span>
        <span>Auto ${fmtTokens(autoAt)}</span>
        <span>Window ${fmtTokens(winLimit)}</span>
      </div>
    </div>
  `;
}

function renderContextWindowTrajectorySvg(
  r: SessionAnalyticsReport,
  highlightStep: number | null
): string {
  const tl: ContextTimelinePoint[] = r.contextTimeline || [];
  if (!tl.length) {
    return `<p class="quota-note">Chưa có dữ liệu lịch sử Context Window.</p>`;
  }
  const w = 660;
  const h = 196;
  const padL = 52;
  const padR = 14;
  const padT = 18;
  const padB = 24;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;

  const cmpAt = Number(r.ctxCompactThreshold || 150_000);
  const newAt = Number(r.ctxNewSessionThreshold || 300_000);
  const autoAt = Number(r.autoCompactAt || 500_000);
  const peakInTl = Math.max(...tl.map((p) => Number(p.totalInputTokens || 0)), 1);
  const maxY = Math.max(newAt * 1.18, peakInTl * 1.08, 1);

  const yOf = (val: number) =>
    padT + plotH - Math.min(1, Math.max(0, val / maxY)) * plotH;

  const parts: string[] = [];

  // Subtle zone background bands: amber [cmpAt..newAt], rose [newAt..maxY]
  const yCmp = yOf(cmpAt);
  const yNew = yOf(newAt);
  if (cmpAt < maxY) {
    const bandTop = newAt < maxY ? yNew : padT;
    const bandH = Math.max(0, yCmp - bandTop);
    if (bandH > 0) {
      parts.push(
        `<rect x="${padL}" y="${bandTop.toFixed(1)}" width="${plotW}" height="${bandH.toFixed(1)}" fill="var(--chart-amber)" fill-opacity="0.06" />`
      );
    }
  }
  if (newAt < maxY) {
    const bandH = Math.max(0, yNew - padT);
    if (bandH > 0) {
      parts.push(
        `<rect x="${padL}" y="${padT}" width="${plotW}" height="${bandH.toFixed(1)}" fill="var(--chart-rose)" fill-opacity="0.06" />`
      );
    }
  }

  for (let i = 0; i <= 4; i++) {
    const frac = i / 4;
    const y = padT + plotH - frac * plotH;
    parts.push(
      `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="var(--color-rule)" stroke-dasharray="3,3" />`
    );
    parts.push(
      `<text x="${padL - 6}" y="${(y + 3.5).toFixed(1)}" text-anchor="end" fill="var(--color-muted)" font-size="9.5" font-family="var(--font-mono)" font-weight="600">${esc(fmtTokens(maxY * frac))}</text>`
    );
  }

  const thresholds: [number, string, string][] = [
    [cmpAt, "var(--chart-amber)", `/compact ${fmtTokens(cmpAt)}`],
    [newAt, "var(--chart-rose)", `Đổi phiên ${fmtTokens(newAt)}`],
  ];
  if (autoAt <= maxY * 1.05 && peakInTl >= autoAt * 0.7) {
    thresholds.push([autoAt, "var(--chart-purple)", `Auto ${fmtTokens(autoAt)}`]);
  }
  thresholds.forEach(([lvl, col, lbl]) => {
    if (lvl <= maxY * 1.02) {
      const y = yOf(lvl);
      parts.push(
        `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="${col}" stroke-width="1.2" stroke-dasharray="5,3" opacity="0.9" />`
      );
      parts.push(
        `<text x="${w - padR - 4}" y="${Math.max(padT + 9, y - 3).toFixed(1)}" text-anchor="end" fill="${col}" font-size="9" font-family="var(--font-mono)" font-weight="700">${esc(lbl)}</text>`
      );
    }
  });

  const n = tl.length;
  const xOf = (idx: number) =>
    n === 1 ? padL + plotW / 2 : padL + (idx / (n - 1)) * plotW;
  const lblStep = Math.max(1, Math.ceil(n / 7));

  const coords = tl.map((p, idx) => ({
    x: xOf(idx),
    y: yOf(Number(p.totalInputTokens || 0)),
    p,
    idx,
  }));

  const linePts = coords.map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(" ");
  if (coords.length > 1) {
    const areaPts = `${coords[0].x.toFixed(1)},${(padT + plotH).toFixed(1)} ${linePts} ${coords[coords.length - 1].x.toFixed(1)},${(padT + plotH).toFixed(1)}`;
    parts.push(
      `<polygon points="${areaPts}" fill="var(--chart-blue)" fill-opacity="0.12" pointer-events="none" />`
    );
    parts.push(
      `<polyline fill="none" stroke="var(--chart-blue)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" points="${linePts}" pointer-events="none" />`
    );
  } else {
    parts.push(
      `<circle cx="${coords[0].x.toFixed(1)}" cy="${coords[0].y.toFixed(1)}" r="4" fill="var(--chart-blue)" pointer-events="none" />`
    );
  }

  let compactCounter = 0;
  coords.forEach(({ x, y, p, idx }) => {
    if (p.isCompaction) {
      compactCounter++;
      parts.push(
        `<line x1="${x.toFixed(1)}" y1="${padT}" x2="${x.toFixed(1)}" y2="${padT + plotH}" stroke="var(--chart-cyan)" stroke-width="1.3" stroke-dasharray="3,2" opacity="0.85" pointer-events="none" />`
      );
      parts.push(
        `<circle cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="4" fill="var(--chart-cyan)" stroke="var(--color-paper)" stroke-width="1.3" pointer-events="none" />`
      );
      const tagY = Math.max(padT + 10, y - 8);
      parts.push(
        `<text x="${x.toFixed(1)}" y="${tagY.toFixed(1)}" text-anchor="middle" fill="var(--chart-cyan)" font-size="9" font-family="var(--font-mono)" font-weight="700">C${compactCounter}</text>`
      );
    } else if (p.isCacheReset) {
      parts.push(
        `<circle cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="3.6" fill="var(--color-paper)" stroke="var(--chart-rose)" stroke-width="1.8" pointer-events="none" />`
      );
    }

    if (highlightStep === p.stepIndex) {
      parts.push(
        `<line x1="${x.toFixed(1)}" y1="${padT}" x2="${x.toFixed(1)}" y2="${padT + plotH}" stroke="var(--color-ink)" stroke-width="1.2" opacity="0.65" pointer-events="none" />`
      );
      parts.push(
        `<circle cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="4.6" fill="none" stroke="var(--color-ink)" stroke-width="1.6" pointer-events="none" />`
      );
    }

    if (idx === 0 || idx === n - 1 || (idx % lblStep === 0 && n - 1 - idx >= Math.ceil(lblStep * 0.6))) {
      parts.push(
        `<text x="${x.toFixed(1)}" y="${h - 5}" text-anchor="middle" fill="var(--color-muted)" font-size="9.5" font-family="var(--font-mono)" font-weight="600">#${p.stepIndex}</text>`
      );
    }

    const hitW = n > 1 ? plotW / n : plotW;
    const hitX = n > 1 ? Math.max(padL, x - hitW / 2) : padL;
    parts.push(
      `<rect class="ctx-chart-hit" data-tidx="${idx}" data-step="${p.stepIndex}" x="${hitX.toFixed(1)}" y="${padT}" width="${Math.max(5, hitW).toFixed(1)}" height="${plotH}" fill="transparent" style="cursor: pointer" />`
    );
  });

  return `<svg class="analytics-svg analytics-svg--wide" viewBox="0 0 ${w} ${h}" role="img" aria-label="Biểu đồ Context Window toàn phiên">${parts.join("")}</svg>`;
}

function renderStepContextChartSvg(
  steps: EnrichedSessionStep[],
  ctxCrit: number,
  highlightStep: number | null,
  ctxCompactAt?: number,
  ctxNewSessionAt?: number
): string {
  if (!steps.length) {
    return `<p class="quota-note">Chưa có dữ liệu ngữ cảnh từng bước.</p>`;
  }
  const w = 320;
  const h = 156;
  const padL = 46;
  const padR = 10;
  const padT = 14;
  const padB = 22;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;
  const totals = steps.map(
    (s) => Number(s.cachedTokens || 0) + Number(s.uncachedInputTokens || 0) + Number(s.outputTokens || 0)
  );
  const maxV = Math.max(...totals, 1);
  const crit = Number(ctxNewSessionAt || ctxCrit || 200_000);
  const warn = Number(ctxCompactAt || Math.round(crit * 0.75));

  const parts: string[] = [];
  for (let i = 0; i <= 4; i++) {
    const r = i / 4;
    const y = padT + plotH - r * plotH;
    parts.push(
      `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="var(--color-rule)" stroke-dasharray="3,3" />`
    );
    parts.push(
      `<text x="${padL - 5}" y="${(y + 3.5).toFixed(1)}" text-anchor="end" fill="var(--color-muted)" font-size="9.5" font-family="var(--font-mono)" font-weight="600">${esc(fmtTokens(maxV * r))}</text>`
    );
  }

  if (maxV >= warn * 0.7) {
    const thresholds: [number, string, string][] = [
      [warn, "var(--chart-amber)", fmtTokens(warn)],
      [crit, "var(--chart-rose)", fmtTokens(crit)],
    ];
    thresholds.forEach(([lvl, col, lbl]) => {
      if (lvl <= maxV * 1.05) {
        const y = padT + plotH - Math.min(1, lvl / maxV) * plotH;
        parts.push(
          `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="${col}" stroke-width="1.3" stroke-dasharray="4,3" opacity="0.9" />`
        );
        parts.push(
          `<text x="${w - padR - 2}" y="${(y - 3).toFixed(1)}" text-anchor="end" fill="${col}" font-size="9" font-family="var(--font-mono)" font-weight="700">${esc(lbl)}</text>`
        );
      }
    });
  }

  const n = steps.length;
  const slotW = plotW / Math.max(n, 1);
  const barW = Math.max(3, Math.min(20, slotW * 0.62));
  const lblStep = Math.max(1, Math.ceil(n / 5));

  steps.forEach((s, idx) => {
    const cx = padL + idx * slotW + slotW / 2;
    let curY = padT + plotH;
    const segs: [number, string][] = [
      [Number(s.cachedTokens || 0), "var(--chart-cyan)"],
      [Number(s.uncachedInputTokens || 0), "var(--chart-blue)"],
      [Number(s.outputTokens || 0), "var(--chart-purple)"],
    ];
    let hasBar = false;
    segs.forEach(([val, col]) => {
      if (val <= 0) return;
      hasBar = true;
      const barH = Math.max(1.2, (val / maxV) * plotH);
      curY -= barH;
      parts.push(
        `<rect x="${(cx - barW / 2).toFixed(1)}" y="${curY.toFixed(1)}" width="${barW.toFixed(1)}" height="${barH.toFixed(1)}" fill="${col}" rx="1.2" />`
      );
    });
    if (highlightStep === s.stepIndex && hasBar) {
      const totH = padT + plotH - curY;
      parts.push(
        `<rect x="${(cx - barW / 2 - 1.5).toFixed(1)}" y="${(curY - 1.5).toFixed(1)}" width="${(barW + 3).toFixed(1)}" height="${(totH + 3).toFixed(1)}" rx="2.5" fill="none" stroke="var(--color-ink)" stroke-width="1.4" />`
      );
    }
    if (idx === 0 || idx === n - 1 || (idx % lblStep === 0 && n - 1 - idx >= Math.ceil(lblStep * 0.6))) {
      parts.push(
        `<text x="${cx.toFixed(1)}" y="${h - 5}" text-anchor="middle" fill="var(--color-muted)" font-size="9.5" font-family="var(--font-mono)" font-weight="600">#${s.stepIndex}</text>`
      );
    }
    parts.push(
      `<rect class="chart-hit" data-step="${s.stepIndex}" x="${(padL + idx * slotW).toFixed(1)}" y="${padT}" width="${Math.max(4, slotW).toFixed(1)}" height="${plotH}" fill="transparent" style="cursor: pointer" />`
    );
  });

  return `<svg class="analytics-svg" viewBox="0 0 ${w} ${h}" role="img" aria-label="Biểu đồ tăng trưởng ngữ cảnh theo bước">${parts.join("")}</svg>`;
}

function fmtDurShort(sec: number): string {
  const s = Math.max(0, Math.floor(sec || 0));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  const rem = s % 60;
  if (m < 60) return `${m}p ${rem}s`;
  return `${Math.floor(m / 60)}g ${m % 60}p`;
}

function buildAnalyticsCsv(r: SessionAnalyticsReport): string {
  const header = "step_index,model,uncached_in,cached_in,output,total_in,delta_ctx,cache_hit_pct,total_cost_usd,cache_saved_usd";
  const rows = r.steps.map(
    (s) =>
      `${s.stepIndex},"${s.model.replaceAll('"', '""')}",${s.uncachedInputTokens},${s.cachedTokens},${s.outputTokens},${s.totalInputTokens},${s.deltaContext},${s.cacheHitPct},${s.totalCost.toFixed(6)},${s.cacheSaved.toFixed(6)}`
  );
  return [header, ...rows].join("\n");
}

function renderModalContent(): string {
  if (modalMode === "analytics") {
    if (analyticsLoading) {
      return `
        <div class="modal__head">
          <h2 class="modal__title">Phân tích phiên (Optimum &amp; Chi phí)</h2>
          <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
        </div>
        <div class="modal__body"><p class="quota-note">Đang phân tích transcript cục bộ…</p></div>
      `;
    }
    if (analyticsError || !analyticsReport) {
      return `
        <div class="modal__head">
          <h2 class="modal__title">Phân tích phiên</h2>
          <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
        </div>
        <div class="modal__body">
          <p class="quota-note quota-note--error">${esc(analyticsError || "Không đọc được dữ liệu phiên.")}</p>
        </div>
      `;
    }
    const r = analyticsReport;
    const o = r.optimum;
    const ct = r.costTrend;
    const stepsSeries = buildAnalyticsStepSeries(r);
    const scoreColor = getOptimumColorVar(o.state);
    const ringRadius = 24;
    const ringCirc = 2 * Math.PI * ringRadius;
    const ringDash = ringCirc * (1 - Math.max(0, Math.min(100, o.score)) / 100);

    const reasonParts = String(o.reason || "")
      .replace(/\.$/, "")
      .split("; ")
      .filter(Boolean);
    const reasonLead = reasonParts[0] ? `${reasonParts[0]}.` : o.label;
    const reasonRest = reasonParts.slice(1);
    const reasonDetailsHtml =
      reasonRest.length > 0
        ? `<details class="opt-more"${analyticsHeroOpen ? " open" : ""}><summary>Chi tiết chẩn đoán</summary><div class="opt-hero__reason">${reasonRest.map(esc).join("<br>")}</div></details>`
        : "";

    const totalCostSafe = Math.max(r.totalCost, 1e-9);
    const pInCost = (r.inputCost / totalCostSafe) * 100;
    const pCacheCost = (r.cacheCost / totalCostSafe) * 100;
    const pOutCost = (r.outputCost / totalCostSafe) * 100;

    const ctxPct = Math.max(0, Math.min(100, o.ctxPct || 0));
    const ctxBarCol =
      ctxPct >= 90 ? "var(--chart-rose)" : ctxPct >= 75 ? "var(--chart-amber)" : "var(--chart-blue)";

    const tColor =
      ct.trendState === "up_fast"
        ? "var(--chart-rose)"
        : ct.trendState === "up"
          ? "var(--chart-amber)"
          : ct.trendState === "down"
            ? "var(--chart-green)"
            : "var(--color-muted)";
    const tArrow =
      ct.trendState === "up_fast"
        ? "↑"
        : ct.trendState === "up"
          ? "↗"
          : ct.trendState === "down"
            ? "↘"
            : "→";
    const slSign = ct.slopePerStep >= 0 ? "+" : "-";
    const pctSign = ct.halfChangePct >= 0 ? "+" : "";
    const trendHtml =
      stepsSeries.length > 0
        ? `
          <details class="trend-fold"${analyticsTrendOpen ? " open" : ""}>
            <summary style="color: ${tColor}">${tArrow} ${esc(ct.trendLabel)} <strong>${pctSign}${ct.halfChangePct}%</strong> · TB ${esc(fmtUsd(ct.meanCost))}/bước · ${esc(ct.volatilityLabel)}</summary>
            <div class="trend-grid">
              <div class="trend-cell trend-cell--main" style="--tc: ${tColor}">
                <div class="trend-cell__lbl"><span>Xu hướng</span><span class="trend-pill">${pctSign}${ct.halfChangePct}%</span></div>
                <div class="trend-cell__val">${tArrow} ${esc(ct.trendLabel)}</div>
                <div class="trend-cell__sub">${esc(ct.volatilityLabel)} · CV ${ct.cvPct}%</div>
              </div>
              <div class="trend-cell" style="--tc: var(--chart-blue)">
                <div class="trend-cell__lbl"><span>Tốc độ / bước</span></div>
                <div class="trend-cell__val">${slSign}${esc(fmtUsd(Math.abs(ct.slopePerStep)))}</div>
                <div class="trend-cell__sub">${slSign}${esc(fmtVnd(Math.abs(ct.slopePerStep) * 10, r.usdToVnd))}/10b</div>
              </div>
              <div class="trend-cell" style="--tc: var(--chart-purple)">
                <div class="trend-cell__lbl"><span>Biên độ bước</span></div>
                <div class="trend-cell__val">${esc(fmtUsd(ct.minCost))}–${esc(fmtUsd(ct.maxCost))}</div>
                <div class="trend-cell__sub">TB ${esc(fmtUsd(ct.meanCost))}/bước</div>
              </div>
              <div class="trend-cell" style="--tc: var(--chart-amber)">
                <div class="trend-cell__lbl"><span>Nửa đầu → sau</span></div>
                <div class="trend-cell__val">${esc(fmtUsd(ct.firstHalfAvg))} → ${esc(fmtUsd(ct.secondHalfAvg))}</div>
                <div class="trend-cell__sub">Chi phí/lượt ${esc(fmtUsd(r.costPerTurn))}</div>
              </div>
            </div>
          </details>
        `
        : "";

    let subTabHtml = "";
    if (analyticsSubTab === "steps") {
      const reversedSteps = [...stepsSeries].reverse();
      const maxCostStep = Math.max(0.0001, ...stepsSeries.map((s) => Number(s.totalCost || 0)));
      subTabHtml =
        reversedSteps.length > 0
          ? `<div class="step-list">${reversedSteps
              .map((s) => {
                const isOpen = analyticsExpandedStep === s.stepIndex;
                const isHl = analyticsHighlightStep === s.stepIndex;
                const isLost = s.totalInputTokens > 20_000 && s.cacheHitPct < 30;
                const deltaStr = s.deltaContext >= 0 ? `+${fmtTokens(s.deltaContext)}` : fmtTokens(s.deltaContext);
                const cacheCls = isLost
                  ? "step-chip--cache-lost"
                  : s.cacheHitPct < 75
                    ? "step-chip--cache-warn"
                    : "step-chip--cache";
                const totTok = Math.max(1, s.uncachedInputTokens + s.cachedTokens + s.outputTokens);
                const wBar = Math.max(8, Math.min(100, (s.totalCost / maxCostStep) * 100));
                const bIn = (s.uncachedInputTokens / totTok) * 100;
                const bCa = (s.cachedTokens / totTok) * 100;
                const bOut = (s.outputTokens / totTok) * 100;
                const toolCounts = s.tools.reduce<Record<string, number>>((acc, name) => {
                  acc[name] = (acc[name] || 0) + 1;
                  return acc;
                }, {});
                const toolTags = Object.entries(toolCounts)
                  .slice(0, 6)
                  .map(
                    ([name, count]) =>
                      `<span class="pill">${esc(name.replace(/^mcp_[^_]+_[^_]+_/, ""))}${count > 1 ? ` ×${count}` : ""}</span>`
                  )
                  .join("");
                const detailHtml = isOpen
                  ? `
                    <div class="step-detail">
                      <div>Hóa đơn bước #${s.stepIndex} (${esc(s.model)})</div>
                      <div class="step-bill-grid">
                        <div>Input mới<br><strong>${fmtTokens(s.uncachedInputTokens)}</strong> (${fmtUsd(s.inputCost)})</div>
                        <div>Cache đọc<br><strong>${fmtTokens(s.cachedTokens)}</strong> (${fmtUsd(s.cacheCost)})</div>
                        <div>Output<br><strong>${fmtTokens(s.outputTokens)}</strong> (${fmtUsd(s.outputCost)})</div>
                      </div>
                      <div style="margin-top: 0.35rem">
                        Lũy kế: <strong>${fmtUsd(s.cumCost)}</strong> (${esc(fmtVnd(s.cumCost, r.usdToVnd))}) · Tiết kiệm cache: <strong style="color: var(--chart-green)">+${fmtUsd(s.cacheSaved)}</strong>
                      </div>
                    </div>
                  `
                  : "";
                return `
                  <div class="step-row${isHl ? " step-row--hl" : ""}${isLost ? " step-row--lost" : ""}" data-step="${s.stepIndex}">
                    <div class="step-row__top">
                      <span class="step-row__id">#${s.stepIndex} · ${esc(s.model)}</span>
                      <span class="step-row__cost">${fmtUsd(s.totalCost)} <span style="color: var(--color-muted); font-weight: 500">Σ ${fmtUsd(s.cumCost)}</span></span>
                    </div>
                    <div class="step-chips">
                      <span class="step-chip step-chip--in">In ${fmtTokens(s.uncachedInputTokens)}</span>
                      <span class="step-chip ${cacheCls}">${isLost ? "Mất cache · " : "Cache "}${fmtTokens(s.cachedTokens)} · ${s.cacheHitPct.toFixed(0)}%</span>
                      <span class="step-chip step-chip--out">Out ${fmtTokens(s.outputTokens)}</span>
                    </div>
                    <div class="tokbar">
                      <div class="tokbar__track" style="width: ${wBar.toFixed(1)}%">
                        ${bIn > 0.2 ? `<i class="tokbar__in" style="width: ${bIn.toFixed(1)}%"></i>` : ""}
                        ${bCa > 0.2 ? `<i class="tokbar__cache" style="width: ${bCa.toFixed(1)}%"></i>` : ""}
                        ${bOut > 0.2 ? `<i class="tokbar__out" style="width: ${bOut.toFixed(1)}%"></i>` : ""}
                      </div>
                    </div>
                    <div class="step-row__meta">
                      <span>Ngữ cảnh ${fmtTokens(s.totalInputTokens)} (${deltaStr})</span>
                      ${toolTags}
                    </div>
                    ${detailHtml}
                  </div>
                `;
              })
              .join("")}</div>`
          : `<p class="quota-note">Chưa có bước gọi model nào có token usage.</p>`;
    } else {
      const modelRows = r.models
        .map(
          (m) => `
            <tr>
              <td>${esc(m.displayName || m.model)}</td>
              <td class="num">${m.steps}</td>
              <td class="num">${fmtTokens(m.inputTokens + m.outputTokens)}</td>
              <td class="num">${fmtTokens(m.cachedTokens)}</td>
              <td class="num">${fmtUsd(m.cost)}</td>
            </tr>
          `
        )
        .join("");
      const toolPills =
        r.tools.length > 0
          ? r.tools.slice(0, 14).map((tl) => `<span class="pill">${esc(tl.name)} ×${tl.count}</span>`).join("")
          : `<span class="quota-note">Không có tool call.</span>`;
      subTabHtml = `
        <section class="section-block">
          <h3 class="section-block__title">Models (${r.models.length})</h3>
          <table class="spec-table">
            <thead><tr><th>Model</th><th class="num">Steps</th><th class="num">Tokens</th><th class="num">Cache</th><th class="num">USD</th></tr></thead>
            <tbody>${modelRows}</tbody>
          </table>
        </section>
        <section class="section-block">
          <h3 class="section-block__title">Tools (${r.toolCalls} calls · ${r.userTurns} turns · ${r.errorCount} errs)</h3>
          <div class="tool-pill-list">${toolPills}</div>
        </section>
      `;
    }

    const winLimit = r.contextWindowLimit || o.contextWindowLimit || 1_000_000;
    const winPct = o.windowPct || (winLimit > 0 ? (r.currentContext / winLimit) * 100 : 0);
    const matchedSessionRow = state?.telemetry.recentSessions.find((s) => s.conversationId === r.sessionId);
    const matchedOrcaAgent = matchedSessionRow ? findMatchingOrcaAgent(matchedSessionRow) : null;
    const forecastTxt =
      o.recommendedAction === "new_session"
        ? "Đã qua mốc Đổi phiên"
        : o.recommendedAction === "compact"
          ? "Đang ở vùng /compact"
          : o.estStepsToCompact
            ? `~${o.estStepsToCompact} bước → /compact`
            : "Ổn định";
    const growthTxt =
      o.avgCtxGrowthPerStep !== 0
        ? `${o.avgCtxGrowthPerStep > 0 ? "+" : ""}${fmtTokens(o.avgCtxGrowthPerStep)}/bước`
        : "Chưa đủ mẫu";
    const compactCountCol =
      (r.compactionCount || 0) >= 2
        ? "var(--chart-rose)"
        : (r.compactionCount || 0) === 1
          ? "var(--chart-amber)"
          : "var(--color-ink)";
    const compHistoryHtml =
      r.compactions && r.compactions.length > 0
        ? `<div class="ctx-compaction-strip">Lịch sử nén: ${r.compactions
            .map(
              (c, i) =>
                `<span class="pill">C${i + 1} #${c.stepIndex}: ${fmtTokens(c.beforeTokens)} → ${fmtTokens(c.afterTokens)} (-${c.reductionPct.toFixed(0)}%)</span>`
            )
            .join("")}</div>`
        : "";

    return `
      <div class="modal__head">
        <div style="min-width: 0; flex: 1">
          <h2 class="modal__title">${esc(r.title)}</h2>
          <div class="analytics-meta-row">
            <span class="pill pill--active">${esc(r.primaryModel)}</span>
            <span class="pill">${esc(r.sessionId.slice(0, 8))}</span>
            <span>${r.userTurns} lượt · ${r.tokenSteps} bước · ${r.toolCalls} tool${r.durationSeconds ? ` · ${fmtDurShort(r.durationSeconds)}` : ""}</span>
          </div>
        </div>
        <div class="row-actions row-actions--tight">
          <button type="button" class="btn" id="analytics-export-csv-btn">${icon("download")} CSV</button>
          <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
        </div>
      </div>
      <div class="modal__body">
        <div class="opt-hero" style="--hero-c: ${scoreColor}">
          <div class="ring-wrap">
            <svg width="58" height="58" viewBox="0 0 58 58" aria-hidden="true">
              <circle cx="29" cy="29" r="${ringRadius}" fill="none" stroke="var(--color-rule)" stroke-width="5.5" />
              <circle cx="29" cy="29" r="${ringRadius}" fill="none" stroke="${scoreColor}" stroke-width="5.5"
                stroke-dasharray="${ringCirc.toFixed(1)}" stroke-dashoffset="${ringDash.toFixed(1)}" stroke-linecap="round" />
            </svg>
            <div class="ring-val" style="color: ${scoreColor}">${o.score}</div>
          </div>
          <div style="min-width: 0">
            <div class="opt-hero__top">
              <span class="optimum-badge optimum-badge--${esc(o.state)}">${esc(o.actionTitle || o.label)}</span>
              <span class="setting-row__hint">Biên ${esc(fmtUsd(o.marginalCost))}/bước · TB ${esc(fmtUsd(o.meanCost))}/bước</span>
            </div>
            <div class="opt-hero__reason">${esc(reasonLead)}</div>
            ${o.actionGuide ? `<div class="opt-guide">${esc(o.actionGuide)}</div>` : ""}
            ${reasonDetailsHtml}
            <div class="opt-signals">
              <div class="opt-sig">
                <span class="opt-sig__k">Context Window</span>
                <strong class="opt-sig__v">${fmtTokens(r.currentContext)} / ${fmtTokens(winLimit)}</strong>
                <span class="opt-sig__sub">${winPct.toFixed(1)}% cửa sổ</span>
              </div>
              <div class="opt-sig">
                <span class="opt-sig__k">Số lần Compact</span>
                <strong class="opt-sig__v" style="color: ${compactCountCol}">${r.compactionCount || 0} lần</strong>
                <span class="opt-sig__sub">${(r.compactionCount || 0) >= 2 ? "Nên mở phiên mới" : (r.compactionCount || 0) === 1 ? "Đã nén 1 lần" : "Chưa nén"}</span>
              </div>
              <div class="opt-sig">
                <span class="opt-sig__k">Dự báo mốc</span>
                <strong class="opt-sig__v">${esc(forecastTxt)}</strong>
                <span class="opt-sig__sub">${esc(growthTxt)}</span>
              </div>
              <div class="opt-sig">
                <span class="opt-sig__k">Cache gần đây</span>
                <strong class="opt-sig__v" style="color: var(--chart-cyan)">${(o.recentCachePct || 0).toFixed(0)}%</strong>
                <span class="opt-sig__sub">${o.cacheResetStep ? `Mất cache #${o.cacheResetStep}` : "Cache ổn định"}</span>
              </div>
            </div>
            <div class="opt-actions">
              ${
                matchedOrcaAgent?.terminalHandle
                  ? `<button type="button" class="btn btn--warn" data-action="modal-send-compact" data-handle="${esc(matchedOrcaAgent.terminalHandle)}" data-env="${esc(state?.settings.remoteOrcaEnv || "")}">${icon("terminal2")} Gửi /compact tới ORCA</button>`
                  : ""
              }
              <button type="button" class="btn" data-action="copy-compact-cmd">${icon("copy")} Copy /compact</button>
              <button type="button" class="btn ${o.recommendedAction === "new_session" ? "btn--danger-soft" : ""}" data-action="copy-handoff-prompt" data-title="${esc(r.title)}" data-ctx="${r.currentContext}" data-compactions="${r.compactionCount || 0}">${icon("copy")} Copy prompt bàn giao</button>
              ${
                state?.activeAccountId && (state.orcaDetected || state.orcaStatus.connected)
                  ? `<button type="button" class="btn" data-action="open-new-session-orca">${icon("plus")} Mở phiên mới (ORCA)</button>`
                  : ""
              }
            </div>
          </div>
        </div>

        <div class="analytics-kpilist">
          <div class="analytics-krow">
            <span class="analytics-krow__label">Chi phí</span>
            <strong class="analytics-krow__val" style="color: var(--chart-green)">${fmtUsd(r.totalCost)}</strong>
            <span class="analytics-krow__sub">≈ ${esc(fmtVnd(r.totalCost, r.usdToVnd))} · <strong style="color: var(--chart-green)">+${fmtUsd(r.cacheSaved)} cache</strong></span>
          </div>
          <div class="comp-track" style="height: 7px">
            ${pInCost > 0.2 ? `<i class="comp-seg comp-seg--in" style="width: ${pInCost.toFixed(1)}%"></i>` : ""}
            ${pCacheCost > 0.2 ? `<i class="comp-seg comp-seg--cache" style="width: ${pCacheCost.toFixed(1)}%"></i>` : ""}
            ${pOutCost > 0.2 ? `<i class="comp-seg comp-seg--out" style="width: ${pOutCost.toFixed(1)}%"></i>` : ""}
          </div>
          <div class="comp-legend num" style="margin-bottom: 0.2rem">
            <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-blue)"></i>Mới ${fmtUsd(r.inputCost)} · ${Math.round(pInCost)}%</span>
            <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-cyan)"></i>Cache ${fmtUsd(r.cacheCost)} · ${Math.round(pCacheCost)}%</span>
            <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-purple)"></i>Out ${fmtUsd(r.outputCost)} · ${Math.round(pOutCost)}%</span>
          </div>
          <div class="analytics-krow">
            <span class="analytics-krow__label">Ngữ cảnh</span>
            <strong class="analytics-krow__val" style="color: var(--chart-blue)">${fmtTokens(r.currentContext)}</strong>
            <span class="analytics-krow__sub">${o.ctxPct.toFixed(1)}% / ${fmtTokens(r.ctxNewSessionThreshold || r.ctxCrit)}${r.peakContext > r.currentContext ? ` · đỉnh ${fmtTokens(r.peakContext)}` : ""}</span>
          </div>
          <div class="ctx-mini" style="margin: 0 0 0.2rem">
            <i class="ctx-mini__fill" style="width: ${ctxPct.toFixed(1)}%; background-color: ${ctxBarCol}"></i>
          </div>
          <div class="analytics-krow">
            <span class="analytics-krow__label">Token</span>
            <strong class="analytics-krow__val">${fmtTokens(r.totalTokens)}</strong>
            <span class="analytics-krow__sub">Cache <strong style="color: var(--chart-cyan)">${r.cacheHitPct.toFixed(1)}%</strong> · Ra ${fmtTokens(r.outputTokens)} · ${fmtUsd(ct.meanCost)}/bước</span>
          </div>
        </div>

        <div class="analytics-box ctx-window-box">
          <div class="analytics-box__hdr">
            <span class="analytics-box__title">${icon("chartBar")} Biểu đồ Context Window toàn phiên</span>
            <span class="pill">${fmtTokens(winLimit)} window · Auto ${fmtTokens(r.autoCompactAt || 500_000)}</span>
          </div>
          ${renderContextGaugeBar(r)}
          ${renderContextWindowTrajectorySvg(r, analyticsHighlightStep)}
          <div class="analytics-chart-note">Đường xanh: tổng input/lượt · C1/C2 (cyan): điểm compact/tự nén · Vòng đỏ: mất cache · Di chuột hoặc bấm điểm để soi bước.</div>
          ${compHistoryHtml}
        </div>

        <div class="analytics-charts-grid">
          <div class="analytics-box">
            <div class="analytics-box__hdr">
              <span class="analytics-box__title">${icon("chartBar")} Chi phí từng bước</span>
              <div class="comp-legend num">
                <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-blue)"></i>Mới</span>
                <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-cyan)"></i>Cache</span>
                <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-purple)"></i>Out</span>
              </div>
            </div>
            ${renderStepCostChartSvg(stepsSeries, analyticsHighlightStep)}
            <div class="analytics-chart-note">Đường xanh đứt: chi phí lũy kế · Đường vàng: trung bình/bước · Di chuột hoặc bấm cột để soi step.</div>
            ${trendHtml}
          </div>

          <div class="analytics-box">
            <div class="analytics-box__hdr">
              <span class="analytics-box__title">${icon("chartBar")} Tăng trưởng Ngữ cảnh</span>
              <div class="comp-legend num">
                <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-cyan)"></i>Cached</span>
                <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-blue)"></i>Mới</span>
                <span class="comp-legend__item"><i class="comp-dot" style="background-color: var(--chart-purple)"></i>Out</span>
              </div>
            </div>
            ${renderStepContextChartSvg(stepsSeries, r.ctxCrit, analyticsHighlightStep, r.ctxCompactThreshold, r.ctxNewSessionThreshold)}
            <div class="analytics-chart-note">Vạch đứt ${fmtTokens(r.ctxCompactThreshold || 150_000)} / ${fmtTokens(r.ctxNewSessionThreshold || r.ctxCrit)} cảnh báo khi ngữ cảnh phình to làm chậm &amp; tăng chi phí mỗi lượt.</div>
          </div>
        </div>

        <div class="modal-tabs" role="tablist" aria-label="Chi tiết phiên">
          <button type="button" role="tab" class="modal-tab${analyticsSubTab === "steps" ? " modal-tab--active" : ""}" data-analytics-tab="steps" aria-selected="${analyticsSubTab === "steps"}">Từng bước (${stepsSeries.length})</button>
          <button type="button" role="tab" class="modal-tab${analyticsSubTab === "models" ? " modal-tab--active" : ""}" data-analytics-tab="models" aria-selected="${analyticsSubTab === "models"}">Model &amp; Tool</button>
        </div>

        ${subTabHtml}

        <div class="row-between">
          <span class="setting-row__hint">Dữ liệu đọc trực tiếp từ transcript cục bộ.</span>
          <button type="button" class="btn" id="modal-close-secondary">Đóng</button>
        </div>
      </div>
      <div id="analytics-chart-tooltip" class="analytics-tooltip" aria-hidden="true"></div>
    `;
  }

  if (modalMode === "rename") {
    const swatches = ACCOUNT_COLORS.map(
      (c) => `
        <button
          type="button"
          class="swatch-btn"
          style="--acc-color: var(--acc-${c.id})"
          data-color-choice="${c.id}"
          aria-label="${esc(c.label)}"
          aria-pressed="${renameColor === c.id ? "true" : "false"}"
        ></button>
      `
    ).join("");

    return `
      <div class="modal__head">
        <h2 class="modal__title">Sửa tài khoản</h2>
        <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
      </div>
      <div class="modal__body">
        <div class="field">
          <label class="field__label" for="rename-account-input">Tên gợi nhớ</label>
          <input
            type="text"
            id="rename-account-input"
            class="text-input"
            placeholder="Ví dụ: Work Pro"
            value="${esc(renameValue)}"
            aria-invalid="${modalCodeError ? "true" : "false"}"
          />
          <span class="field__helper ${modalCodeError ? "field__helper--error" : ""}">
            ${esc(modalCodeError || "Dùng để phân biệt nhanh khi chuyển tài khoản.")}
          </span>
        </div>
        <div class="field">
          <span class="field__label">Màu nhận dạng tài khoản</span>
          <div class="swatch-row">${swatches}</div>
        </div>
        <div class="row-between">
          <button type="button" class="btn" id="modal-close-secondary">Huỷ</button>
          <button type="button" class="btn btn--primary" id="modal-save-rename-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
            ${modalBusy ? "Đang lưu…" : "Lưu thay đổi"}
          </button>
        </div>
      </div>
    `;
  }

  if (modalMode === "resume") {
    const envs = state?.orcaEnvironments || [];
    const envOptions = [
      `<option value="" ${!resumeSelectedEnv ? "selected" : ""}>ORCA Local (tab đang mở hiện tại)</option>`,
      ...envs.map(
        (e) =>
          `<option value="${esc(e.id)}" ${resumeSelectedEnv === e.id || resumeSelectedEnv === e.name ? "selected" : ""}>Environment: ${esc(e.name)}</option>`
      ),
    ].join("");
    const isClaude = resumeSessionSource === "claude-code";

    return `
      <div class="modal__head">
        <h2 class="modal__title">Mở phiên lên tab ORCA</h2>
        <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
      </div>
      <div class="modal__body">
        <p class="quota-note"><strong>${esc(resumeSessionTitle)}</strong></p>
        <div class="mono-box">ID: ${esc(resumeSessionId)} · Source: ${esc(resumeSessionSource)}</div>
        <div class="field">
          <label class="field__label" for="resume-env-select">Đích ORCA Runtime</label>
          <select id="resume-env-select" class="select-input">${envOptions}</select>
        </div>

        ${
          !isClaude
            ? `
          <div class="orca-action-card">
            <span class="orca-action-card__title">${icon("terminal2")} Gửi <code>/resume</code> lên tab agy đang mở</span>
            <span class="orca-action-card__desc">Gửi trực tiếp lệnh <code>/resume ${esc(resumeSessionId.slice(0, 12))}…</code> vào tab Antigravity CLI đang mở sẵn trên ORCA.</span>
            <button type="button" class="btn btn--primary" id="resume-slash-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
              ${modalBusy ? "Đang gửi…" : "Gửi /resume vào tab hiện hữu"}
            </button>
          </div>
          `
            : ""
        }

        <div class="orca-action-card">
          <span class="orca-action-card__title">${icon("playerPlay")} Nạp thẳng bằng CLI (<code>${isClaude ? "claude --resume" : "agy --conversation"}</code>)</span>
          <span class="orca-action-card__desc">Đóng prompt hiện tại trên tab ORCA và mở thẳng đúng phiên này ngay lập tức, không qua menu chọn.</span>
          <button type="button" class="btn ${isClaude ? "btn--primary" : ""}" id="resume-relaunch-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
            ${modalBusy ? "Đang mở…" : `Chạy ${isClaude ? "claude --resume" : "agy --conversation"}`}
          </button>
        </div>
        ${modalCodeError ? `<span class="field__helper field__helper--error">${esc(modalCodeError)}</span>` : ""}
      </div>
    `;
  }

  if (modalMode === "orca") {
    if (!orcaTabSession) {
      return `
        <div class="modal__head">
          <h2 class="modal__title">Đăng nhập nhanh qua ORCA</h2>
          <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
        </div>
        <div class="modal__body">
          <p class="quota-note">Tài khoản: <strong>${esc(orcaTargetLabel)}</strong> (${esc(orcaTargetEmail)})</p>

          <div class="orca-action-card">
            <span class="orca-action-card__title">${icon("bolt")} Chuyển nhanh &amp; Mở lại agy trên tab ORCA</span>
            <span class="orca-action-card__desc">Cập nhật credential từ Vault, đồng bộ ORCA sang tài khoản này, thoát phiên hiện tại và chạy <code>agy --continue --dangerously-skip-permissions</code> trên tab đang mở.</span>
            <button type="button" class="btn btn--primary" id="orca-quick-switch-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
              ${modalBusy ? "Đang chuyển tab ORCA…" : "Chuyển ngay trên tab ORCA"}
            </button>
          </div>

          <div class="orca-action-card">
            <span class="orca-action-card__title">${icon("plus")} Mở tab ORCA mới cho tài khoản này</span>
            <span class="orca-action-card__desc">Kích hoạt tài khoản này và tạo tab terminal ORCA mới với <code>agy --dangerously-skip-permissions</code> (tự bỏ qua prompt quyền).</span>
            <button type="button" class="btn" id="orca-new-tab-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
              ${modalBusy ? "Đang mở tab ORCA mới…" : "Mở tab ORCA mới (--dangerously-skip-permissions)"}
            </button>
          </div>

          <div class="orca-action-card">
            <span class="orca-action-card__title">${icon("login")} Chạy /logout &amp; Auth Google trên tab ORCA</span>
            <span class="orca-action-card__desc">Gửi lệnh <code>/logout</code> trực tiếp vào tab ORCA hiện tại, tự mở trang xác thực Google và hỗ trợ nạp mã callback lên chính tab đó.</span>
            <button type="button" class="btn" id="orca-logout-auth-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
              ${modalBusy ? "Đang gửi /logout…" : "Chạy /logout &amp; Auth Google"}
            </button>
          </div>
          ${modalCodeError ? `<span class="field__helper field__helper--error">${esc(modalCodeError)}</span>` : ""}
        </div>
      `;
    }

    return `
      <div class="modal__head">
        <h2 class="modal__title">Xác thực Google trên tab ORCA</h2>
        <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
      </div>
      <div class="modal__body">
        <p class="quota-note">${esc(orcaTabSession.message)}</p>
        <div class="field">
          <label class="field__label" for="orca-code-input">Mã xác thực hoặc URL callback (tab ${esc(orcaTabSession.terminalTitle)})</label>
          <input
            type="text"
            id="orca-code-input"
            class="text-input"
            placeholder="https://antigravity.google/oauth-callback?code=…"
            value="${esc(orcaCodeValue)}"
            aria-invalid="${modalCodeError ? "true" : "false"}"
          />
          <span class="field__helper ${modalCodeError ? "field__helper--error" : ""}">
            ${esc(modalCodeError || "Sau khi chọn tài khoản Google trên trình duyệt, dán mã/URL vào đây để gửi thẳng lên tab ORCA.")}
          </span>
        </div>
        <div class="row-between">
          <button type="button" class="btn" id="modal-close-secondary">Đóng</button>
          <button type="button" class="btn btn--primary" id="orca-submit-code-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
            ${modalBusy ? "Đang gửi vào ORCA…" : "Gửi Auth lên tab ORCA"}
          </button>
        </div>
      </div>
    `;
  }

  const native = state?.nativeLogin;
  const waiting = signInState.active;
  const modalHeading = reauthTargetEmail ? "Xác thực lại tài khoản Google" : "Thiết lập tài khoản Google";
  const isTlsErr = /x509|tls|certificate|chứng chỉ/i.test(modalCodeError);
  return `
    <div class="modal__head">
      <h2 class="modal__title">${modalHeading}</h2>
      <button type="button" class="icon-btn" id="modal-close-btn" aria-label="Đóng">${icon("x")}</button>
    </div>
    <div class="modal__body">
      ${
        reauthTargetEmail
          ? `<div class="mono-box">Tài khoản cần xác thực lại: ${esc(reauthTargetEmail)}</div>`
          : ""
      }
      ${
        native?.signedIn && !waiting
          ? `
            <div class="setting-row">
              <div class="setting-row__info">
                <span class="setting-row__label">Phiên agy hiện tại</span>
                <span class="setting-row__hint">${esc(native.email || "Đã đăng nhập")} (${esc(native.source)})</span>
              </div>
              <button type="button" class="btn btn--primary" id="modal-capture-btn" ${modalBusy ? "disabled" : ""}>Lưu vào Vault</button>
            </div>
          `
          : ""
      }

      ${
        !waiting
          ? `
            <div class="field">
              <span class="field__label">Đăng nhập tài khoản bằng Google Auth chính thức của <code>agy</code></span>
              <span class="field__helper">Nhấn nút bên dưới để mở trình duyệt 1 lần; sau khi chọn tài khoản Google, copy đoạn mã ("code into your application") rồi dán vào zSD.</span>
            </div>
            ${modalCodeError ? `<span class="field__helper field__helper--error">${esc(modalCodeError)}</span>` : ""}
            ${
              isTlsErr
                ? `
                  <div class="field">
                    <label class="field__label" for="modal-custom-ca-input">Đường dẫn chứng chỉ CA công ty (.pem / .crt / .cer)</label>
                    <div class="search-bar">
                      <input type="text" id="modal-custom-ca-input" class="text-input" value="${esc(state?.settings.customCaCertPath || "")}" placeholder="C:\\certs\\company-ca.crt hoặc /path/to/ca.pem" />
                      <button type="button" class="btn btn--primary" id="modal-save-ca-retry-btn" ${modalBusy ? "disabled" : ""}>Lưu CA &amp; Thử lại</button>
                    </div>
                  </div>
                `
                : ""
            }
            <button type="button" class="btn btn--primary" id="modal-start-signin-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
              ${modalBusy ? "Đang khởi tạo…" : reauthTargetEmail ? "Mở trình duyệt xác thực lại" : "Đăng nhập Google qua agy"}
            </button>
          `
          : `
            <div class="field">
              <label class="field__label" for="oauth-code-input">Dán mã xác thực ("code") hoặc URL callback từ trình duyệt</label>
              <input
                type="text"
                id="oauth-code-input"
                class="text-input"
                placeholder="4/0A... hoặc https://antigravity.google/oauth-callback?code=…"
                value="${esc(modalCodeValue)}"
                aria-invalid="${modalCodeError ? "true" : "false"}"
              />
              <span class="field__helper ${modalCodeError ? "field__helper--error" : ""}">
                ${esc(modalCodeError || signInState.message || "Sau khi chọn Google trên trình duyệt, copy đoạn code và dán vào đây rồi bấm Xác nhận & Lưu.")}
              </span>
            </div>
            ${
              signInState.authUrl
                ? `
                  <div class="row-actions row-actions--tight">
                    <button type="button" class="btn" id="modal-reopen-url-btn">${icon("login")} Mở lại trình duyệt</button>
                    <button type="button" class="btn" id="modal-copy-url-btn">${icon("copy")} Copy link</button>
                  </div>
                `
                : ""
            }
            <div class="row-between">
              <button type="button" class="btn" id="modal-cancel-signin-btn" ${modalBusy ? "disabled" : ""}>Huỷ</button>
              <button type="button" class="btn btn--primary" id="modal-submit-code-btn" ${modalBusy ? 'data-state="loading" disabled' : ""}>
                ${modalBusy ? "Đang xác nhận…" : "Xác nhận &amp; Lưu"}
              </button>
            </div>
          `
      }
    </div>
  `;
}

function isUserEditingInput(): boolean {
  const active = document.activeElement;
  if (!active) return false;
  const tag = active.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
}

function render() {
  if (!state) return;

  const existingContent = rootEl.querySelector<HTMLElement>(".content");
  if (existingContent) {
    tabScrollTop[activeTab] = existingContent.scrollTop;
  }

  const s = state.settings;
  applyAppearance(s.tone, s.fontScale || 1.0);

  const dotCls = state.refreshing
    ? "brand__dot--syncing"
    : state.agyVersion
      ? ""
      : "brand__dot--offline";

  const remoteLabel = s.remoteHostName || "Host";

  const mainHtml =
    activeTab === "quota"
      ? renderQuotaPanel()
      : activeTab === "tokens"
        ? renderTokensPanel()
        : activeTab === "remote"
          ? renderRemoteHostPanel()
          : renderSettingsPanel();

  const agyLabel = state.agyVersion ? `agy ${state.agyVersion}` : "agy N/A";
  const syncLabel = state.refreshing ? "syncing…" : `sync ${fmtAge(state.lastSyncMs)}`;
  const policyTag = s.policySafeMode ? "policy-safe" : "custom";
  const otaBadge = state.otaInfo.updateAvailable
    ? ` · Update ${state.otaInfo.latestVersion || ""}`
    : "";
  const hasEinkQuick = s.einkEnabled && Boolean(s.einkDeviceId.trim() || s.einkDeviceName.trim());
  const alertCount = getAlertableSessions(state.telemetry.recentSessions).length;
  const topAlertHtml =
    !s.compactMode && (activeTab === "quota" || activeTab === "tokens")
      ? renderContextAlertStrip(false)
      : "";

  rootEl.innerHTML = `
    <div class="shell">
      <header class="topbar" data-tauri-drag-region>
        <div class="brand" data-tauri-drag-region>
          <span class="brand__dot ${dotCls}" aria-hidden="true"></span>
          <h1 class="brand__title" data-tauri-drag-region>zSD</h1>
          <span class="brand__badge">${esc(state.orcaDetected ? "ORCA" : "CLI")}</span>
        </div>
        <div class="topbar__actions">
          ${
            hasEinkQuick
              ? `<button type="button" class="icon-btn" data-action="eink-push-now" ${state.einkStatus.busy ? 'data-state="loading" disabled' : ""} aria-label="Đẩy usage lên màn E-Ink" title="Đẩy usage lên ${esc(s.einkDeviceName || "E-Ink")}">${icon("einkDisplay")}</button>`
              : ""
          }
          <button type="button" class="icon-btn ${s.pinned ? "icon-btn--active" : ""}" data-action="toggle-pin" aria-pressed="${s.pinned}" aria-label="Ghim luôn nổi trên desktop" title="Ghim trên desktop">
            ${icon(s.pinned ? "pinned" : "pin")}
          </button>
          <button type="button" class="icon-btn ${s.gridView ? "icon-btn--active" : ""}" data-action="toggle-grid" aria-pressed="${s.gridView}" aria-label="Hiển thị dạng lưới theo kích thước cửa sổ" title="${s.gridView ? "Dạng danh sách (1 cột)" : "Dạng lưới tự động cột"}">
            ${icon("layoutGrid")}
          </button>
          <button type="button" class="icon-btn ${s.compactMode ? "icon-btn--active" : ""}" data-action="toggle-compact" aria-pressed="${s.compactMode}" aria-label="Chuyển chế độ gọn / đầy đủ" title="${s.compactMode ? "Chế độ đầy đủ" : "Chế độ gọn"}">
            ${icon(s.compactMode ? "maximize" : "layoutList")}
          </button>
          <button type="button" class="icon-btn" data-action="refresh-active" ${state.refreshing ? 'data-state="loading" disabled' : ""} aria-label="Cập nhật ngay" title="Cập nhật ngay">${icon("refresh")}</button>
          <button type="button" class="icon-btn" data-action="hide-window" aria-label="Thu gọn xuống Dock / Khay hệ thống" title="Thu gọn">${icon("minus")}</button>
        </div>
      </header>

      <div class="tabs-bar">
        <div class="tablist" role="tablist" aria-label="Chế độ xem zSD">
          <button type="button" role="tab" class="tab" id="tab-quota" aria-selected="${activeTab === "quota"}" data-tab="quota">Quota (${state.accounts.length})</button>
          <button type="button" role="tab" class="tab" id="tab-tokens" aria-selected="${activeTab === "tokens"}" data-tab="tokens">Tokens${alertCount > 0 ? ` <span class="tab-alert-badge" aria-label="${alertCount} phiên cần xử lý">${alertCount}</span>` : ""}</button>
          <button type="button" role="tab" class="tab" id="tab-remote" aria-selected="${activeTab === "remote"}" data-tab="remote">${esc(remoteLabel)}</button>
          <button type="button" role="tab" class="tab" id="tab-settings" aria-selected="${activeTab === "settings"}" data-tab="settings">Cài đặt</button>
        </div>
        <span class="tabs-bar__meta">${esc(syncLabel)}</span>
      </div>

      <main class="content">
        <div role="tabpanel" aria-labelledby="tab-${activeTab}">
          ${topAlertHtml}
          ${mainHtml}
        </div>
      </main>

      <footer class="foot-line">
        <span class="foot-line__left">${esc(agyLabel)} · v${esc(state.appVersion)} · ${esc(policyTag)}${esc(otaBadge)}</span>
        <span class="foot-line__right">${esc(s.tone)} · ${Math.round((s.fontScale || 1) * 100)}%</span>
      </footer>
    </div>
  `;

  bindEvents();
  if (activeTab === "settings") {
    if (einkPreview) {
      paintEinkPreviewCanvas(einkPreview);
    } else {
      void refreshEinkPreview();
    }
  }
  const nextContent = rootEl.querySelector<HTMLElement>(".content");
  if (nextContent) {
    nextContent.scrollTop = tabScrollTop[activeTab] || 0;
    nextContent.addEventListener(
      "scroll",
      () => {
        tabScrollTop[activeTab] = nextContent.scrollTop;
      },
      { passive: true }
    );
  }
}

async function beginReauthFlow(email: string) {
  reauthTargetEmail = email;
  modalMode = "add";
  modalCodeValue = "";
  modalCodeError = "";
  modalBusy = true;
  modalOpen = true;
  syncModal();
  try {
    signInState = await invoke<SignInFlowState>("start_google_sign_in");
  } catch (err) {
    modalCodeError = String(err);
  } finally {
    modalBusy = false;
    syncModal();
  }
}

function syncModal() {
  const dlg = document.getElementById("account-modal") as HTMLDialogElement | null;
  if (!dlg) return;
  if (!modalOpen) {
    dlg.classList.remove("modal--wide");
    if (dlg.open) dlg.close();
    return;
  }
  const prevScroll = dlg.open && modalMode === "analytics" ? dlg.scrollTop : 0;
  dlg.classList.toggle("modal--wide", modalMode === "analytics");
  dlg.innerHTML = renderModalContent();
  if (!dlg.open) dlg.showModal();
  if (prevScroll > 0) dlg.scrollTop = prevScroll;

  if (modalMode === "analytics" && analyticsReport) {
    const r = analyticsReport;
    const stepsSeries = buildAnalyticsStepSeries(r);
    const stepMap = new Map(stepsSeries.map((s) => [s.stepIndex, s]));
    const maxCostStep = Math.max(...stepsSeries.map((s) => Number(s.totalCost || 0)), 0);
    const tooltipEl = document.getElementById("analytics-chart-tooltip");

    dlg.querySelectorAll<HTMLButtonElement>("[data-analytics-tab]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextTab = btn.dataset.analyticsTab === "models" ? "models" : "steps";
        if (nextTab !== analyticsSubTab) {
          analyticsSubTab = nextTab;
          syncModal();
        }
      });
    });

    dlg.querySelectorAll<HTMLElement>(".step-row[data-step]").forEach((row) => {
      row.addEventListener("click", () => {
        const idx = Number(row.dataset.step);
        if (!Number.isFinite(idx)) return;
        analyticsExpandedStep = analyticsExpandedStep === idx ? null : idx;
        analyticsHighlightStep = analyticsExpandedStep;
        syncModal();
      });
    });

    dlg.querySelector(".trend-fold")?.addEventListener("toggle", (evt) => {
      analyticsTrendOpen = (evt.currentTarget as HTMLDetailsElement).open;
    });
    dlg.querySelector(".opt-more")?.addEventListener("toggle", (evt) => {
      analyticsHeroOpen = (evt.currentTarget as HTMLDetailsElement).open;
    });

    dlg.querySelectorAll<SVGRectElement>(".chart-hit[data-step]").forEach((rect) => {
      rect.addEventListener("mousemove", (evt) => {
        if (!tooltipEl) return;
        const idx = Number(rect.dataset.step);
        const s = stepMap.get(idx);
        if (!s) return;
        const isTop = maxCostStep > 0 && Number(s.totalCost || 0) >= maxCostStep - 1e-12;
        const tools = s.tools.slice(0, 4).map((n) => n.replace(/^mcp_[^_]+_[^_]+_/, ""));
        tooltipEl.innerHTML = `
          <div class="analytics-tooltip__head">Bước #${s.stepIndex}${isTop ? " · Đỉnh chi phí" : ""}</div>
          <div class="analytics-tooltip__model">${esc(s.model)}</div>
          <div class="analytics-tooltip__row"><span>Chi phí bước:</span><strong style="color: var(--chart-green)">${fmtUsd(s.totalCost)} (${esc(fmtVnd(s.totalCost, r.usdToVnd))})</strong></div>
          <div class="analytics-tooltip__row" style="color: var(--color-muted)"><span>Mới / Cache / Out:</span><span>${fmtUsd(s.inputCost)} / ${fmtUsd(s.cacheCost)} / ${fmtUsd(s.outputCost)}</span></div>
          <div class="analytics-tooltip__row"><span>Lũy kế:</span><strong>${fmtUsd(s.cumCost)}</strong></div>
          <div class="analytics-tooltip__row"><span>TB lũy kế:</span><strong style="color: var(--chart-amber)">${fmtUsd(s.avgSoFar)}/bước</strong></div>
          <div class="analytics-tooltip__row"><span>Ngữ cảnh / Cache:</span><span>${fmtTokens(s.totalInputTokens)} (${s.cacheHitPct.toFixed(0)}%)</span></div>
          ${tools.length > 0 ? `<div class="analytics-tooltip__row" style="margin-top: 0.2rem; color: var(--color-muted)"><span>Tools:</span><span>${esc(tools.join(", "))}</span></div>` : ""}
        `;
        tooltipEl.style.display = "block";
        const ttW = tooltipEl.offsetWidth || 220;
        const ttH = tooltipEl.offsetHeight || 130;
        const left = Math.min(window.innerWidth - ttW - 10, Math.max(8, evt.clientX + 12));
        const top = Math.min(window.innerHeight - ttH - 10, Math.max(8, evt.clientY + 12));
        tooltipEl.style.left = `${left}px`;
        tooltipEl.style.top = `${top}px`;
      });

      rect.addEventListener("mouseleave", () => {
        if (tooltipEl) tooltipEl.style.display = "none";
      });

      rect.addEventListener("click", () => {
        const idx = Number(rect.dataset.step);
        if (!Number.isFinite(idx)) return;
        analyticsHighlightStep = idx;
        analyticsExpandedStep = idx;
        analyticsSubTab = "steps";
        syncModal();
        dlg.querySelector(`.step-row[data-step="${idx}"]`)?.scrollIntoView({ behavior: "smooth", block: "nearest" });
      });
    });

    const timelinePts = r.contextTimeline || [];
    const compMap = new Map((r.compactions || []).map((c) => [c.stepIndex, c]));
    dlg.querySelectorAll<SVGRectElement>(".ctx-chart-hit[data-tidx]").forEach((rect) => {
      rect.addEventListener("mousemove", (evt) => {
        if (!tooltipEl) return;
        const tidx = Number(rect.dataset.tidx);
        const pt = timelinePts[tidx];
        if (!pt) return;
        const compEv = compMap.get(pt.stepIndex);
        const cmpAt = r.ctxCompactThreshold || 150_000;
        const cmpPct = cmpAt > 0 ? (pt.totalInputTokens / cmpAt) * 100 : 0;
        const winLimit = r.contextWindowLimit || 1_000_000;
        tooltipEl.innerHTML = `
          <div class="analytics-tooltip__head">Bước #${pt.stepIndex}${pt.isCompaction ? " · Compact / Nén" : pt.isCacheReset ? " · Mất Cache" : ""}</div>
          <div class="analytics-tooltip__row"><span>Context Window:</span><strong style="color: var(--chart-blue)">${fmtTokens(pt.totalInputTokens)} (${pt.windowPct.toFixed(1)}% / ${fmtTokens(winLimit)})</strong></div>
          <div class="analytics-tooltip__row"><span>So với mốc /compact:</span><span>${cmpPct.toFixed(0)}% (${fmtTokens(cmpAt)})</span></div>
          <div class="analytics-tooltip__row" style="color: var(--color-muted)"><span>Cached / Mới / Out:</span><span>${fmtTokens(pt.cachedTokens)} / ${fmtTokens(pt.uncachedInputTokens)} / ${fmtTokens(pt.outputTokens)}</span></div>
          <div class="analytics-tooltip__row"><span>Cache Hit:</span><strong style="color: var(--chart-cyan)">${pt.cacheHitPct.toFixed(1)}%</strong></div>
          ${compEv ? `<div class="analytics-tooltip__row" style="color: var(--chart-cyan); margin-top: 0.2rem"><span>Nén ngữ cảnh:</span><strong>${fmtTokens(compEv.beforeTokens)} → ${fmtTokens(compEv.afterTokens)} (-${compEv.reductionPct.toFixed(0)}%)</strong></div>` : ""}
          ${pt.isCacheReset ? `<div class="analytics-tooltip__row" style="color: var(--chart-rose); margin-top: 0.2rem"><span>Cảnh báo:</span><strong>Cache hit tụt dưới 20%</strong></div>` : ""}
        `;
        tooltipEl.style.display = "block";
        const ttW = tooltipEl.offsetWidth || 230;
        const ttH = tooltipEl.offsetHeight || 135;
        const left = Math.min(window.innerWidth - ttW - 10, Math.max(8, evt.clientX + 12));
        const top = Math.min(window.innerHeight - ttH - 10, Math.max(8, evt.clientY + 12));
        tooltipEl.style.left = `${left}px`;
        tooltipEl.style.top = `${top}px`;
      });

      rect.addEventListener("mouseleave", () => {
        if (tooltipEl) tooltipEl.style.display = "none";
      });

      rect.addEventListener("click", () => {
        const tidx = Number(rect.dataset.tidx);
        const pt = timelinePts[tidx];
        if (!pt) return;
        analyticsHighlightStep = pt.stepIndex;
        if (stepMap.has(pt.stepIndex)) {
          analyticsExpandedStep = pt.stepIndex;
          analyticsSubTab = "steps";
          syncModal();
          dlg.querySelector(`.step-row[data-step="${pt.stepIndex}"]`)?.scrollIntoView({ behavior: "smooth", block: "nearest" });
        } else {
          syncModal();
          showToast(`Bước #${pt.stepIndex} nằm trước 80 bước gần nhất trong tab Từng bước`, true);
        }
      });
    });

    dlg.querySelectorAll<HTMLElement>("[data-action]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const act = btn.dataset.action;
        try {
          if (act === "modal-send-compact" && btn.dataset.handle) {
            await invoke("send_orca_tab_command", {
              terminalHandle: btn.dataset.handle,
              commandText: "/compact",
              orcaEnv: btn.dataset.env || null,
            });
            showToast("Đã gửi /compact tới tab ORCA", true);
          } else if (act === "copy-compact-cmd") {
            await copyToClipboard("/compact", "lệnh /compact");
          } else if (act === "copy-handoff-prompt") {
            const p = buildHandoffPrompt(
              btn.dataset.title || r.title,
              Number(btn.dataset.ctx || 0),
              Number(btn.dataset.compactions || 0)
            );
            await copyToClipboard(p, "prompt bàn giao sang phiên mới");
          } else if (act === "open-new-session-orca") {
            const accId = state?.activeAccountId || state?.accounts[0]?.id;
            if (!accId) {
              showToast("Chưa có tài khoản Active để mở phiên mới");
              return;
            }
            state = await invoke<DashboardState>("orca_open_new_tab", { accountId: accId });
            modalOpen = false;
            syncModal();
            showToast("Đã mở tab phiên mới trên ORCA", true);
            render();
          }
        } catch (err) {
          showToast(String(err));
        }
      });
    });
  }

  document.getElementById("analytics-export-csv-btn")?.addEventListener("click", async () => {
    if (!analyticsReport) return;
    const csv = buildAnalyticsCsv(analyticsReport);
    try {
      const blob = new Blob([csv], { type: "text/csv;charset=utf-8;" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `zsd-session-${analyticsReport.sessionId.slice(0, 8)}.csv`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
      showToast("Đã xuất file CSV phân tích phiên", true);
    } catch {
      if (navigator.clipboard) {
        await navigator.clipboard.writeText(csv);
        showToast("Đã copy CSV vào clipboard", true);
      }
    }
  });

  const closeModalCleanly = () => {
    modalOpen = false;
    orcaTabSession = null;
    reauthTargetEmail = "";
    if (signInState.active) {
      signInState = { active: false, phase: "idle", authUrl: null, message: null };
      void invoke("cancel_google_sign_in");
    }
    syncModal();
    if (pendingState) {
      state = pendingState;
      pendingState = null;
      render();
    }
  };

  dlg.oncancel = (evt) => {
    evt.preventDefault();
    closeModalCleanly();
  };

  document.getElementById("modal-close-btn")?.addEventListener("click", closeModalCleanly);
  document.getElementById("modal-close-secondary")?.addEventListener("click", closeModalCleanly);

  const renameInput = document.getElementById("rename-account-input") as HTMLInputElement | null;
  renameInput?.addEventListener("input", () => {
    renameValue = renameInput.value;
    if (modalCodeError) modalCodeError = "";
  });

  document.querySelectorAll<HTMLButtonElement>("[data-color-choice]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const c = btn.dataset.colorChoice as AccountColorId;
      if (c) {
        renameColor = c;
        syncModal();
      }
    });
  });

  document.getElementById("modal-save-rename-btn")?.addEventListener("click", async () => {
    if (!renameValue.trim()) {
      modalCodeError = "Tên gợi nhớ không được để trống.";
      syncModal();
      return;
    }
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      state = await invoke<DashboardState>("rename_account", {
        accountId: renameTargetId,
        label: renameValue.trim(),
        color: renameColor,
      });
      modalOpen = false;
      render();
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  const resumeEnvSel = document.getElementById("resume-env-select") as HTMLSelectElement | null;
  resumeEnvSel?.addEventListener("change", () => {
    resumeSelectedEnv = resumeEnvSel.value;
  });

  const triggerResume = async (mode: "slash" | "relaunch") => {
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      const msg = await invoke<string>("resume_session_in_orca", {
        sessionId: resumeSessionId,
        source: resumeSessionSource,
        mode,
        orcaEnv: resumeSelectedEnv || null,
        terminalHandle: null,
      });
      modalOpen = false;
      showToast(msg, true);
      render();
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  };

  document.getElementById("resume-slash-btn")?.addEventListener("click", () => void triggerResume("slash"));
  document.getElementById("resume-relaunch-btn")?.addEventListener("click", () => void triggerResume("relaunch"));

  document.getElementById("orca-quick-switch-btn")?.addEventListener("click", async () => {
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      state = await invoke<DashboardState>("orca_quick_switch_tab", {
        accountId: orcaTargetId,
      });
      modalOpen = false;
      orcaTabSession = null;
      tabScrollTop.quota = 0;
      render();
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  document.getElementById("orca-new-tab-btn")?.addEventListener("click", async () => {
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      state = await invoke<DashboardState>("orca_open_new_tab", {
        accountId: orcaTargetId,
      });
      modalOpen = false;
      orcaTabSession = null;
      tabScrollTop.quota = 0;
      render();
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  document.getElementById("orca-logout-auth-btn")?.addEventListener("click", async () => {
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      orcaTabSession = await invoke<OrcaTabAuthSession>("orca_tab_logout_auth", {
        accountId: orcaTargetId,
      });
      orcaCodeValue = "";
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  const orcaCodeInput = document.getElementById("orca-code-input") as HTMLInputElement | null;
  orcaCodeInput?.addEventListener("input", () => {
    orcaCodeValue = orcaCodeInput.value;
    if (modalCodeError) modalCodeError = "";
  });
  orcaCodeInput?.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !modalBusy) {
      e.preventDefault();
      document.getElementById("orca-submit-code-btn")?.click();
    }
  });

  document.getElementById("orca-submit-code-btn")?.addEventListener("click", async () => {
    if (!orcaCodeValue.trim()) {
      modalCodeError = "Vui lòng dán mã xác thực hoặc URL callback.";
      syncModal();
      return;
    }
    if (!orcaTabSession) return;
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      state = await invoke<DashboardState>("orca_tab_submit_code", {
        terminalHandle: orcaTabSession.terminalHandle,
        orcaEnv: orcaTabSession.orcaEnv ?? null,
        codeOrUrl: orcaCodeValue,
      });
      modalOpen = false;
      orcaTabSession = null;
      orcaCodeValue = "";
      render();
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  document.getElementById("modal-capture-btn")?.addEventListener("click", async () => {
    modalBusy = true;
    syncModal();
    try {
      state = await invoke<DashboardState>("capture_current_account", { label: null });
      modalOpen = false;
      render();
    } catch (err) {
      showToast(String(err));
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  document.getElementById("modal-save-ca-retry-btn")?.addEventListener("click", async () => {
    const caPath = (document.getElementById("modal-custom-ca-input") as HTMLInputElement | null)?.value.trim() || "";
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { customCaCertPath: caPath },
      });
      const flowRes = await invoke<SignInFlowState>("start_google_sign_in");
      if (!(signInState.active && signInState.authUrl && !flowRes.authUrl)) {
        signInState = flowRes;
      }
      showToast(caPath ? "Đã lưu chứng chỉ CA & mở lại đăng nhập" : "Đã thử lại với bộ CA chuẩn", true);
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  document.getElementById("modal-start-signin-btn")?.addEventListener("click", async () => {
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    const watchdog = window.setTimeout(() => {
      if (modalBusy && modalOpen) {
        modalBusy = false;
        modalCodeError = "Quá thời gian chờ `agy acp --login`. Thử lại hoặc kiểm tra `agy` CLI.";
        syncModal();
      }
    }, 12_000);
    try {
      const flowRes = await invoke<SignInFlowState>("start_google_sign_in");
      if (!(signInState.active && signInState.authUrl && !flowRes.authUrl)) {
        signInState = flowRes;
      }
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      window.clearTimeout(watchdog);
      modalBusy = false;
      syncModal();
    }
  });

  const codeInput = document.getElementById("oauth-code-input") as HTMLInputElement | null;
  codeInput?.addEventListener("input", () => {
    modalCodeValue = codeInput.value;
    if (modalCodeError) modalCodeError = "";
  });
  codeInput?.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !modalBusy) {
      e.preventDefault();
      document.getElementById("modal-submit-code-btn")?.click();
    }
  });

  document.getElementById("modal-reopen-url-btn")?.addEventListener("click", async () => {
    if (signInState.authUrl) {
      try {
        await invoke("open_auth_url", { url: signInState.authUrl });
      } catch (err) {
        modalCodeError = String(err);
        syncModal();
      }
    }
  });

  document.getElementById("modal-copy-url-btn")?.addEventListener("click", async () => {
    if (signInState.authUrl && navigator.clipboard) {
      await navigator.clipboard.writeText(signInState.authUrl);
      showToast("Đã copy Link Google Auth", true);
    }
  });

  document.getElementById("modal-cancel-signin-btn")?.addEventListener("click", async () => {
    modalBusy = true;
    syncModal();
    try {
      signInState = await invoke<SignInFlowState>("cancel_google_sign_in");
      modalCodeValue = "";
      modalCodeError = "";
    } finally {
      modalBusy = false;
      syncModal();
    }
  });

  document.getElementById("modal-submit-code-btn")?.addEventListener("click", async () => {
    if (!modalCodeValue.trim()) {
      modalCodeError = "Vui lòng dán mã hoặc URL callback Google.";
      syncModal();
      return;
    }
    modalBusy = true;
    modalCodeError = "";
    syncModal();
    try {
      state = await invoke<DashboardState>("submit_google_sign_in_code", {
        codeOrUrl: modalCodeValue,
      });
      signInState = { active: false, phase: "idle", authUrl: null, message: null };
      modalCodeValue = "";
      modalOpen = false;
      render();
    } catch (err) {
      modalCodeError = String(err);
    } finally {
      modalBusy = false;
      syncModal();
    }
  });
}

async function commitAccountOrder(accountIds: string[]) {
  if (!state || accountIds.length === 0) return;
  const active = state.accounts.find((a) => a.isActive);
  const fullOrder = active
    ? [active.id, ...accountIds.filter((id) => id !== active.id)]
    : accountIds;
  try {
    state = await invoke<DashboardState>("reorder_accounts", { accountIds: fullOrder });
    render();
  } catch (err) {
    showToast(String(err));
  }
}

function bindPointerDragReorder() {
  document.querySelectorAll<HTMLElement>("[data-reorder-container]").forEach((container) => {
    const handles = container.querySelectorAll<HTMLElement>("[data-drag-handle]");
    handles.forEach((handle) => {
      handle.addEventListener("pointerdown", (startEvt) => {
        if (startEvt.button !== 0) return;
        const sourceItem = handle.closest<HTMLElement>("[data-account-id]");
        const draggedId = sourceItem?.dataset.accountId;
        if (!sourceItem || !draggedId) return;

        startEvt.preventDefault();
        isDraggingAccount = true;
        sourceItem.classList.add("is-dragging");

        let targetId: string | null = null;
        let dropPos: "before" | "after" = "before";

        const clearMarkers = () => {
          container.querySelectorAll<HTMLElement>("[data-drop-pos]").forEach((el) => {
            el.removeAttribute("data-drop-pos");
          });
        };

        const onMove = (moveEvt: PointerEvent) => {
          clearMarkers();
          targetId = null;
          const items = Array.from(container.querySelectorAll<HTMLElement>("[data-account-id]"));
          for (const item of items) {
            if (item === sourceItem) continue;
            const rect = item.getBoundingClientRect();
            if (moveEvt.clientY >= rect.top - 10 && moveEvt.clientY <= rect.bottom + 10) {
              dropPos = moveEvt.clientY < rect.top + rect.height / 2 ? "before" : "after";
              item.setAttribute("data-drop-pos", dropPos);
              targetId = item.dataset.accountId || null;
              break;
            }
          }
        };

        const onUp = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
          window.removeEventListener("pointercancel", onUp);
          isDraggingAccount = false;
          sourceItem.classList.remove("is-dragging");
          clearMarkers();

          if (targetId && targetId !== draggedId && state) {
            const ids = state.accounts.map((a) => a.id);
            const fromIdx = ids.indexOf(draggedId);
            if (fromIdx >= 0) {
              ids.splice(fromIdx, 1);
              let toIdx = ids.indexOf(targetId);
              if (toIdx >= 0) {
                if (dropPos === "after") toIdx += 1;
                ids.splice(toIdx, 0, draggedId);
                pendingState = null;
                void commitAccountOrder(ids);
                return;
              }
            }
          }
          if (pendingState) {
            state = pendingState;
            pendingState = null;
            render();
          }
        };

        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
        window.addEventListener("pointercancel", onUp);
      });
    });
  });
}

function bindEvents() {
  document.querySelectorAll<HTMLButtonElement>("[role='tab']").forEach((tabEl) => {
    tabEl.addEventListener("click", () => {
      const next = tabEl.dataset.tab as TabId;
      if (next && next !== activeTab) {
        activeTab = next;
        render();
        if (next === "settings") {
          void refreshEinkPreview();
        }
      }
    });
    tabEl.addEventListener("keydown", (e) => {
      const order: TabId[] = ["quota", "tokens", "remote", "settings"];
      const idx = order.indexOf(activeTab);
      if (e.key === "ArrowRight") {
        activeTab = order[(idx + 1) % order.length];
        render();
        document.getElementById(`tab-${activeTab}`)?.focus();
      } else if (e.key === "ArrowLeft") {
        activeTab = order[(idx - 1 + order.length) % order.length];
        render();
        document.getElementById(`tab-${activeTab}`)?.focus();
      }
    });
  });

  bindPointerDragReorder();

  document.querySelectorAll<HTMLElement>("[data-action]").forEach((el) => {
    el.addEventListener("click", async () => {
      const action = el.dataset.action;
      try {
        switch (action) {
          case "toggle-pin":
            state = await invoke<DashboardState>("toggle_pin");
            render();
            break;
          case "toggle-grid":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { gridView: !state.settings.gridView },
              });
              render();
            }
            break;
          case "toggle-compact":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { compactMode: !state.settings.compactMode },
              });
              render();
            }
            break;
          case "refresh-active":
            state = await invoke<DashboardState>("refresh_quota", { scope: "active" });
            render();
            break;
          case "refresh-all":
            state = await invoke<DashboardState>("refresh_quota", { scope: "all" });
            render();
            break;
          case "refresh-one":
            if (el.dataset.id) {
              const targetId = el.dataset.id;
              const wasAuthError = isAuthQuotaError(
                state?.accounts.find((a) => a.id === targetId)?.lastQuota
              );
              state = await invoke<DashboardState>("refresh_quota", { scope: targetId });
              render();
              const updatedAcc = state.accounts.find((a) => a.id === targetId);
              if (wasAuthError && updatedAcc && isAuthQuotaError(updatedAcc.lastQuota)) {
                await beginReauthFlow(updatedAcc.email);
              }
            }
            break;
          case "refresh-remote":
            state = await invoke<DashboardState>("refresh_remote_host");
            render();
            break;
          case "switch-account":
            if (el.dataset.id) {
              const targetId = el.dataset.id;
              switchingAccountId = targetId;
              render();
              state = await invoke<DashboardState>("switch_account", { accountId: targetId });
              switchingAccountId = null;
              tabScrollTop.quota = 0;
              render();
            }
            break;
          case "reauth-account":
            await beginReauthFlow(el.dataset.email || "");
            break;
          case "open-external-url":
            if (el.dataset.url) {
              await invoke("open_auth_url", { url: el.dataset.url });
              const isGoogle = /^https:\/\/(?:accounts|developers|support)\.google\.com\//i.test(el.dataset.url);
              showToast(
                isGoogle ? "Đã mở trang xác minh Google trên trình duyệt" : "Đã mở liên kết trên trình duyệt",
                true,
              );
            }
            break;
          case "open-orca-quick":
            if (el.dataset.id) {
              modalMode = "orca";
              orcaTargetId = el.dataset.id;
              orcaTargetEmail = el.dataset.email || "";
              orcaTargetLabel = el.dataset.label || "";
              orcaTabSession = null;
              orcaCodeValue = "";
              modalCodeError = "";
              modalOpen = true;
              syncModal();
            }
            break;
          case "open-session-analytics":
            if (el.dataset.sid) {
              modalMode = "analytics";
              analyticsReport = null;
              analyticsError = "";
              analyticsLoading = true;
              analyticsSubTab = "steps";
              analyticsHighlightStep = null;
              analyticsExpandedStep = null;
              modalOpen = true;
              syncModal();
              try {
                analyticsReport = await invoke<SessionAnalyticsReport>("analyze_session_cmd", {
                  conversationId: el.dataset.sid,
                });
              } catch (err) {
                analyticsError = String(err);
              } finally {
                analyticsLoading = false;
                if (modalOpen && modalMode === "analytics") {
                  syncModal();
                }
              }
            }
            break;
          case "open-resume-modal":
            if (el.dataset.sid) {
              modalMode = "resume";
              resumeSessionId = el.dataset.sid;
              resumeSessionTitle = el.dataset.title || el.dataset.sid;
              resumeSessionSource = el.dataset.source || "agy-cli";
              resumeSelectedEnv = el.dataset.env || "";
              modalCodeError = "";
              modalOpen = true;
              syncModal();
            }
            break;
          case "focus-orca-tab":
            if (el.dataset.handle) {
              await invoke("focus_orca_agent_tab", {
                terminalHandle: el.dataset.handle,
                orcaEnv: el.dataset.env || null,
              });
              showToast("Đã chuyển focus sang tab ORCA", true);
            }
            break;
          case "send-orca-compact":
            if (el.dataset.handle) {
              await invoke("send_orca_tab_command", {
                terminalHandle: el.dataset.handle,
                commandText: "/compact",
                orcaEnv: el.dataset.env || null,
              });
              showToast("Đã gửi /compact tới tab ORCA", true);
            }
            break;
          case "smart-handoff-tab":
            if (el.dataset.handle) {
              state = await invoke<DashboardState>("orca_smart_handoff_tab", {
                terminalHandle: el.dataset.handle,
                orcaEnv: el.dataset.env || null,
              });
              showToast("Đã handoff sang tài khoản dư nhiều quota nhất", true);
              render();
            }
            break;
          case "run-orca-search": {
            const scope = el.dataset.scope as "local" | "remote";
            const env = el.dataset.env || null;
            const q = scope === "remote" ? remoteSearchQuery : localSearchQuery;
            if (!q.trim()) break;
            searchBusy = true;
            render();
            const hits = await invoke<OrcaSearchHit[]>("search_orca_sessions_cmd", {
              query: q.trim(),
              orcaEnv: env,
            });
            if (scope === "remote") {
              remoteSearchHits = hits;
            } else {
              localSearchHits = hits;
            }
            searchBusy = false;
            render();
            break;
          }
          case "go-settings-remote":
            activeTab = "settings";
            render();
            document.getElementById("settings-remote-section")?.scrollIntoView();
            break;
          case "move-account":
            if (el.dataset.id && el.dataset.dir && state) {
              const ids = state.accounts.map((a) => a.id);
              const idx = ids.indexOf(el.dataset.id);
              const swap = el.dataset.dir === "up" ? idx - 1 : idx + 1;
              if (idx >= 0 && swap >= 0 && swap < ids.length) {
                [ids[idx], ids[swap]] = [ids[swap], ids[idx]];
                await commitAccountOrder(ids);
              }
            }
            break;
          case "capture-current":
            state = await invoke<DashboardState>("capture_current_account", { label: null });
            render();
            break;
          case "open-add-dialog":
            reauthTargetEmail = "";
            modalMode = "add";
            modalCodeValue = "";
            modalCodeError = "";
            if (!signInState.active) {
              signInState = { active: false, phase: "idle", authUrl: null, message: null };
            }
            modalOpen = true;
            syncModal();
            break;
          case "toggle-statusline":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { orcaStatuslineEnabled: !state.settings.orcaStatuslineEnabled },
              });
              render();
            }
            break;
          case "toggle-policy-safe":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { policySafeMode: !state.settings.policySafeMode },
              });
              render();
            }
            break;
          case "toggle-sync-orca":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { syncOrcaOnSwitch: !state.settings.syncOrcaOnSwitch },
              });
              render();
            }
            break;
          case "toggle-autoturn":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { autoRefreshOnTurn: !state.settings.autoRefreshOnTurn },
              });
              render();
            }
            break;
          case "toggle-host-server":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { hostServerEnabled: !state.settings.hostServerEnabled },
              });
              render();
            }
            break;
          case "regen-host-token":
            state = await invoke<DashboardState>("regenerate_host_token");
            showToast("Đã tạo Pairing Token mới", true);
            render();
            break;
          case "eink-refresh-preview":
            await refreshEinkPreview();
            showToast("Đã cập nhật ảnh xem trước E-Ink", true);
            break;
          case "eink-scan": {
            const q =
              (document.getElementById("eink-target-input") as HTMLInputElement | null)?.value.trim() ||
              einkTargetQuery.trim() ||
              null;
            await runEinkScan(q, false);
            break;
          }
          case "eink-scan-target": {
            const q =
              (document.getElementById("eink-target-input") as HTMLInputElement | null)?.value.trim() ||
              einkTargetQuery.trim() ||
              state?.settings.einkDeviceName?.trim() ||
              "";
            if (!q) {
              showToast("Hãy nhập mã thiết bị (VD: DIY-2_13C-2ABF)");
              break;
            }
            einkTargetQuery = q;
            await runEinkScan(q, true);
            break;
          }
          case "eink-save-manual-target": {
            const val =
              (document.getElementById("eink-target-input") as HTMLInputElement | null)?.value.trim() ||
              einkTargetQuery.trim();
            if (!val) {
              showToast("Hãy nhập mã thiết bị hoặc MAC (VD: DIY-2_13C-2ABF hoặc 18BC5A7C2ABF)");
              break;
            }
            const hexOnly = val.replace(/[^0-9a-fA-F]/g, "").toUpperCase();
            const isFullMac = /^[0-9A-Fa-f:-]+$/.test(val) && hexOnly.length === 12 && hexOnly !== "000000000000";
            if (isFullMac) {
              const formattedMac = hexOnly.match(/.{2}/g)?.join(":") || hexOnly;
              const fallbackName =
                state?.settings.einkDeviceName?.trim() &&
                !/^[0-9A-Fa-f:-]{12,17}$/.test(state.settings.einkDeviceName.trim())
                  ? state.settings.einkDeviceName.trim()
                  : `DIY-2_13C-${hexOnly.slice(-4)}`;
              einkTargetQuery = fallbackName;
              state = await invoke<DashboardState>("update_settings", {
                patch: {
                  einkDeviceId: formattedMac,
                  einkDeviceName: fallbackName,
                  einkEnabled: true,
                },
              });
              showToast(`Đã lưu MAC ${formattedMac} (${fallbackName}) — bấm Đẩy ngay lên E-Ink để kết nối`, true);
            } else {
              einkTargetQuery = val;
              state = await invoke<DashboardState>("update_settings", {
                patch: {
                  einkDeviceId: "",
                  einkDeviceName: val,
                  einkEnabled: true,
                },
              });
              showToast(`Đã lưu mã thiết bị ${val} — bấm Đẩy ngay lên E-Ink để kết nối`, true);
            }
            render();
            break;
          }
          case "eink-open-web-bridge": {
            await invoke<string>("eink_open_web_bridge_cmd");
            showToast("Đã mở cầu nối Chrome/Edge (Web BLE) — chọn DIY-2_13C trên trình duyệt để đẩy & lưu MAC về zSD", true);
            break;
          }
          case "toggle-eink-show-all-ble":
            einkIncludeAllBle = !einkIncludeAllBle;
            render();
            break;
          case "eink-select-device":
            if (el.dataset.id || el.dataset.name) {
              state = await invoke<DashboardState>("update_settings", {
                patch: {
                  einkDeviceId: el.dataset.id || "",
                  einkDeviceName: el.dataset.name || "",
                  einkEnabled: true,
                },
              });
              showToast(`Đã chọn màn ${el.dataset.name || el.dataset.id}`, true);
              render();
            }
            break;
          case "eink-push-now":
            state = await invoke<DashboardState>("eink_push_now_cmd");
            await refreshEinkPreview();
            showToast(`Đã đẩy thông số AGY lên ${state.einkStatus.lastDeviceName || "E-Ink"}`, true);
            render();
            break;
          case "eink-sync-clock":
            einkClockBusy = true;
            render();
            try {
              const msg = await invoke<string>("eink_sync_clock_cmd");
              showToast(msg, true);
            } finally {
              einkClockBusy = false;
              render();
            }
            break;
          case "toggle-eink-enabled":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { einkEnabled: !state.settings.einkEnabled },
              });
              render();
            }
            break;
          case "toggle-eink-flip":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { einkFlip180: !state.settings.einkFlip180 },
              });
              await refreshEinkPreview();
              render();
            }
            break;
          case "toggle-eink-slot":
            if (state) {
              state = await invoke<DashboardState>("update_settings", {
                patch: { einkUseFlashSlot: !state.settings.einkUseFlashSlot },
              });
              render();
            }
            break;
          case "copy-text":
            if (el.dataset.copy && navigator.clipboard) {
              await navigator.clipboard.writeText(el.dataset.copy);
              showToast(`Đã copy ${el.dataset.label || ""}`, true);
            }
            break;
          case "copy-compact-cmd":
            await copyToClipboard("/compact", "lệnh /compact");
            break;
          case "copy-handoff-prompt": {
            const prompt = buildHandoffPrompt(
              el.dataset.title || "phiên làm việc",
              Number(el.dataset.ctx || 0),
              Number(el.dataset.compactions || 0)
            );
            await copyToClipboard(prompt, "prompt bàn giao sang phiên mới");
            break;
          }
          case "dismiss-ctx-alert":
            if (el.dataset.key) {
              dismissedContextAlerts.add(el.dataset.key);
              render();
            }
            break;
          case "go-tokens-tab":
            activeTab = "tokens";
            render();
            break;
          case "open-new-session-orca": {
            const accId = state?.activeAccountId || state?.accounts[0]?.id;
            if (!accId) {
              showToast("Chưa có tài khoản Active để mở phiên mới");
              break;
            }
            state = await invoke<DashboardState>("orca_open_new_tab", { accountId: accId });
            showToast("Đã mở tab phiên mới trên ORCA", true);
            render();
            break;
          }
          case "install-mcp":
            state = await invoke<DashboardState>("install_zsd_mcp_cmd");
            showToast("Đã cài đặt zSD MCP Server", true);
            render();
            break;
          case "check-ota":
            state = await invoke<DashboardState>("check_ota_update_cmd");
            if (state.otaInfo.error) {
              showToast(state.otaInfo.error);
            } else if (state.otaInfo.updateAvailable) {
              showToast(`Có bản mới ${state.otaInfo.latestVersion || ""}`, true);
            } else {
              showToast("Bạn đang dùng phiên bản mới nhất", true);
            }
            render();
            break;
          case "install-ota":
            if (el.dataset.url && el.dataset.asset) {
              otaInstalling = true;
              render();
              await invoke("install_ota_update_cmd", {
                downloadUrl: el.dataset.url,
                assetName: el.dataset.asset,
              });
              otaInstalling = false;
              showToast("Đang mở bộ cài cập nhật OTA…", true);
              render();
            }
            break;
          case "rename-account":
            if (el.dataset.id) {
              modalMode = "rename";
              renameTargetId = el.dataset.id;
              renameValue = el.dataset.current || "";
              renameColor = (el.dataset.color as AccountColorId) || "cobalt";
              modalCodeError = "";
              modalOpen = true;
              syncModal();
            }
            break;
          case "remove-account":
            if (el.dataset.id) {
              state = await invoke<DashboardState>("remove_account", { accountId: el.dataset.id });
              render();
            }
            break;
          case "hide-window":
            await invoke("hide_window");
            break;
          case "quit-app":
            await invoke("quit_app");
            break;
        }
      } catch (err) {
        switchingAccountId = null;
        searchBusy = false;
        otaInstalling = false;
        showToast(String(err));
        render();
      }
    });
  });

  const localSearchEl = document.getElementById("local-search-input") as HTMLInputElement | null;
  localSearchEl?.addEventListener("input", () => {
    localSearchQuery = localSearchEl.value;
  });

  const remoteSearchEl = document.getElementById("remote-search-input") as HTMLInputElement | null;
  remoteSearchEl?.addEventListener("input", () => {
    remoteSearchQuery = remoteSearchEl.value;
  });

  const einkTargetEl = document.getElementById("eink-target-input") as HTMLInputElement | null;
  einkTargetEl?.addEventListener("input", () => {
    einkTargetQuery = einkTargetEl.value;
  });

  const toneSelect = document.getElementById("tone-select") as HTMLSelectElement | null;
  toneSelect?.addEventListener("change", async () => {
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { tone: toneSelect.value },
      });
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  const fontScaleSelect = document.getElementById("font-scale-select") as HTMLSelectElement | null;
  fontScaleSelect?.addEventListener("change", async () => {
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { fontScale: Number(fontScaleSelect.value) },
      });
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  const intervalSelect = document.getElementById("inactive-interval-select") as HTMLSelectElement | null;
  intervalSelect?.addEventListener("change", async () => {
    try {
      const mins = Number(intervalSelect.value);
      state = await invoke<DashboardState>("update_settings", {
        patch: { inactiveSyncMinutes: mins },
      });
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  const stepLimitSelect = document.getElementById("step-limit-select") as HTMLSelectElement | null;
  stepLimitSelect?.addEventListener("change", async () => {
    try {
      const stepLimit = Number(stepLimitSelect.value);
      state = await invoke<DashboardState>("update_settings", {
        patch: { sessionStepLimit: stepLimit },
      });
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  const einkLayoutSelect = document.getElementById("eink-layout-select") as HTMLSelectElement | null;
  einkLayoutSelect?.addEventListener("change", async () => {
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { einkLayout: einkLayoutSelect.value },
      });
      await refreshEinkPreview();
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  const einkIntervalSelect = document.getElementById("eink-interval-select") as HTMLSelectElement | null;
  einkIntervalSelect?.addEventListener("change", async () => {
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { einkAutoSyncMinutes: Number(einkIntervalSelect.value) },
      });
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  const einkWarnSelect = document.getElementById("eink-warn-select") as HTMLSelectElement | null;
  einkWarnSelect?.addEventListener("change", async () => {
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { einkWarnPct: Number(einkWarnSelect.value) },
      });
      await refreshEinkPreview();
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  document.getElementById("eink-footer-save-btn")?.addEventListener("click", async () => {
    const val = (document.getElementById("eink-footer-input") as HTMLInputElement | null)?.value || "";
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { einkFooterText: val },
      });
      await refreshEinkPreview();
      showToast("Đã lưu chữ chân trang E-Ink", true);
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  document.getElementById("save-custom-ca-btn")?.addEventListener("click", async () => {
    const caPath = (document.getElementById("custom-ca-input") as HTMLInputElement | null)?.value.trim() || "";
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: { customCaCertPath: caPath },
      });
      const caStatus = await invoke<string>("get_tls_ca_status");
      showToast(caPath ? `Đã lưu chứng chỉ CA · ${caStatus}` : `Đã dùng bộ CA chuẩn · ${caStatus}`, true);
      render();
    } catch (err) {
      showToast(String(err));
    }
  });

  document.getElementById("save-remote-btn")?.addEventListener("click", async () => {
    const rName = (document.getElementById("remote-name-input") as HTMLInputElement | null)?.value || "Host";
    const rUrl = (document.getElementById("remote-url-input") as HTMLInputElement | null)?.value || "";
    const rTok = (document.getElementById("remote-token-input") as HTMLInputElement | null)?.value || "";
    const rEnv = (document.getElementById("remote-orca-env-select") as HTMLSelectElement | null)?.value || "";
    try {
      state = await invoke<DashboardState>("update_settings", {
        patch: {
          remoteHostName: rName,
          remoteHostUrl: rUrl,
          remoteHostToken: rTok,
          remoteOrcaEnv: rEnv,
        },
      });
      if (rUrl.trim()) {
        state = await invoke<DashboardState>("refresh_remote_host");
      }
      showToast("Đã lưu cấu hình Host từ xa", true);
      render();
    } catch (err) {
      showToast(String(err));
    }
  });
}

async function boot() {
  state = await invoke<DashboardState>("get_dashboard_state");
  render();

  await listen<DashboardState>("zsd://state", (event) => {
    if (isDraggingAccount || isUserEditingInput() || modalOpen) {
      pendingState = event.payload;
      return;
    }
    state = event.payload;
    render();
  });

  await listen<SignInFlowState>("zsd://signin", (event) => {
    signInState = event.payload;
    if (signInState.phase !== "starting") {
      modalBusy = false;
    }
    if (modalOpen) syncModal();
  });

  window.setInterval(() => {
    if (pendingState && !isDraggingAccount && !isUserEditingInput() && !modalOpen) {
      state = pendingState;
      pendingState = null;
      render();
      return;
    }
    document.querySelectorAll<HTMLElement>("[data-reset-iso]").forEach((el) => {
      const iso = el.dataset.resetIso || null;
      if (iso) {
        el.textContent = fmtResetCountdown(iso);
      }
    });
  }, 15_000);
}

void boot();
