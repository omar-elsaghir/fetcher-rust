import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";

interface ToolStatus {
  available: boolean;
  path: string;
  version: string;
}

interface ToolBundleStatus {
  ytDlp: ToolStatus;
  ffmpeg: ToolStatus;
  ffprobe: ToolStatus;
  aria2c: ToolStatus;
  jsRuntimes: string[];
  toolsDir: string;
}

interface VideoInfo {
  title: string;
  channel: string;
  durationSeconds: number;
  resolution: string;
  approxSizeBytes: number;
  thumbnailUrl: string;
  estimatedSizes: Record<string, number>;
}

interface DownloadResult {
  exitCode: number;
  outputFile: string | null;
  errorSummary: string | null;
}

interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  releaseUrl: string;
  exeDownloadUrl: string | null;
  notes: string;
  updateAvailable: boolean;
  ytdlpLatest: string | null;
}

const FORMATS = [
  { id: "best_mp4", label: "Best Video + Audio (MP4)" },
  { id: "mp4_2160p", label: "4K / 2160p Video + Audio (MP4)" },
  { id: "mp4_1440p", label: "1440p Video + Audio (MP4)" },
  { id: "mp4_1080p", label: "1080p Video + Audio (MP4)" },
  { id: "mp4_720p", label: "720p Video + Audio (MP4)" },
  { id: "mp4_480p", label: "480p Video + Audio (MP4)" },
  { id: "mp4_360p", label: "360p Video + Audio (MP4)" },
  { id: "mp4_240p", label: "240p Video + Audio (MP4)" },
  { id: "mp4_144p", label: "144p Video + Audio (MP4)" },
  { id: "best_mkv", label: "Best Video + Audio (MKV)" },
  { id: "single_stream_mp4", label: "Single Stream (No Merge, MP4)" },
  { id: "audio_mp3", label: "Audio Only (MP3)" },
  { id: "audio_m4a", label: "Audio Only (M4A / AAC)" },
  { id: "audio_flac", label: "Audio Only (FLAC Lossless)" },
  { id: "audio_wav", label: "Audio Only (WAV Uncompressed)" },
] as const;

const el = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const urlInput = el<HTMLInputElement>("url-input");
const platformBadge = el<HTMLSpanElement>("platform-badge");
const pasteBtn = el<HTMLButtonElement>("paste-btn");
const inspectBtn = el<HTMLButtonElement>("inspect-btn");
const linksBtn = el<HTMLButtonElement>("links-btn");
const discordBtn = el<HTMLButtonElement>("discord-btn");
const thumbImg = el<HTMLImageElement>("thumb-img");
const thumbPlaceholder = el<HTMLSpanElement>("thumb-placeholder");
const mediaTitle = el<HTMLDivElement>("media-title");
const mediaMeta = el<HTMLDivElement>("media-meta");
const outputDirInput = el<HTMLInputElement>("output-dir");
const browseDirBtn = el<HTMLButtonElement>("browse-dir-btn");
const openDirBtn = el<HTMLButtonElement>("open-dir-btn");
const formatSelect = el<HTMLSelectElement>("format-select");
const clipStartInput = el<HTMLInputElement>("clip-start");
const clipEndInput = el<HTMLInputElement>("clip-end");
const resetClipBtn = el<HTMLButtonElement>("reset-clip-btn");
const clipSlider = el<HTMLDivElement>("clip-slider");
const rangeFill = el<HTMLDivElement>("range-fill");
const thumbStart = el<HTMLButtonElement>("thumb-start");
const thumbEnd = el<HTMLButtonElement>("thumb-end");
const clipRangeLabel = el<HTMLSpanElement>("clip-range-label");
const chkMeta = el<HTMLInputElement>("chk-meta");
const chkSubs = el<HTMLInputElement>("chk-subs");
const subLang = el<HTMLSelectElement>("sub-lang");
const chkPlaylist = el<HTMLInputElement>("chk-playlist");
const chkSpeed = el<HTMLInputElement>("chk-speed");
const chkIpv4 = el<HTMLInputElement>("chk-ipv4");
const cookiesSelect = el<HTMLSelectElement>("cookies-select");
const bitrateSelect = el<HTMLSelectElement>("bitrate-select");
const logOutput = el<HTMLPreElement>("log-output");
const openLastBtn = el<HTMLButtonElement>("open-last-btn");
const recentBtn = el<HTMLButtonElement>("recent-btn");
const copyLogBtn = el<HTMLButtonElement>("copy-log-btn");
const clearLogBtn = el<HTMLButtonElement>("clear-log-btn");
const progressFill = el<HTMLDivElement>("progress-fill");
const stageLabel = el<HTMLSpanElement>("stage-label");
const detailLabel = el<HTMLSpanElement>("detail-label");
const enqueueBtn = el<HTMLButtonElement>("enqueue-btn");
const queueBtn = el<HTMLButtonElement>("queue-btn");
const downloadBtn = el<HTMLButtonElement>("download-btn");
const cancelBtn = el<HTMLButtonElement>("cancel-btn");
const ytdlpBadge = el<HTMLSpanElement>("ytdlp-badge");
const ffmpegBadge = el<HTMLSpanElement>("ffmpeg-badge");
const themeBtn = el<HTMLButtonElement>("theme-btn");
const updatesBtn = el<HTMLButtonElement>("updates-btn");
const settingsBtn = el<HTMLButtonElement>("settings-btn");
const bootstrapBanner = el<HTMLDivElement>("bootstrap-banner");
const bootstrapStage = el<HTMLSpanElement>("bootstrap-stage");
const bootstrapPct = el<HTMLSpanElement>("bootstrap-pct");
const bootstrapFill = el<HTMLDivElement>("bootstrap-fill");
const modalDialog = el<HTMLDialogElement>("modal-dialog");
const modalTitle = el<HTMLHeadingElement>("modal-title");
const modalBody = el<HTMLDivElement>("modal-body");
const modalFoot = el<HTMLDivElement>("modal-foot");
const modalClose = el<HTMLButtonElement>("modal-close");

let toolStatus: ToolBundleStatus | null = null;
let customYtDlp = localStorage.getItem("customYtDlp") || "";
let customFfmpeg = localStorage.getItem("customFfmpeg") || "";
let lastDownloadedFile = localStorage.getItem("lastDownloadedFile") || "";
function loadRecentFiles(): string[] {
  try {
    const parsed = JSON.parse(localStorage.getItem("recentFiles") || "[]");
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

let recentFiles: string[] = loadRecentFiles();
let currentDuration = -1;
let currentSizes: Record<string, number> = {};
let sliderStart = 0;
let sliderEnd = 0;
let syncingClip = false;
let isDownloading = false;
let downloadCancelled = false;
let inspectSeq = 0;
let autoInspectTimer: number | undefined;
let lastInspectedUrl = "";
const queue: Array<Record<string, unknown>> = [];
const logLines: string[] = [];

async function copyToClipboard(text: string, label = "Copied to clipboard") {
  try {
    await navigator.clipboard.writeText(text);
    stageLabel.textContent = label;
  } catch (err) {
    appendLog(`Clipboard error: ${err}`);
  }
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "Unknown";
  const units = ["B", "KiB", "MiB", "GiB"];
  let val = bytes;
  let i = 0;
  while (val >= 1024 && i < units.length - 1) {
    val /= 1024;
    i++;
  }
  return `${val.toFixed(2)} ${units[i]}`;
}

function formatDuration(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "00:00";
  const total = Math.round(sec);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${pad(h)}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

function parseTime(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const parts = trimmed.split(":").map((p) => Number(p.trim()));
  if (parts.some((n) => !Number.isFinite(n) || n < 0)) return null;
  return parts.reduce((acc, v) => acc * 60 + v, 0);
}

function isValidHttpUrl(url: string): boolean {
  try {
    const u = new URL(url.trim());
    return u.protocol === "http:" || u.protocol === "https:";
  } catch {
    return false;
  }
}

function appendLog(line: string) {
  logLines.push(line);
  if (logLines.length > 500) {
    logLines.splice(0, logLines.length - 500);
  }
  logOutput.textContent = `${logLines.join("\n")}\n`;
  logOutput.scrollTop = logOutput.scrollHeight;
}

function clearLog() {
  logLines.length = 0;
  logOutput.textContent = "";
}

function getClipScale(): number {
  if (currentDuration <= 1 || (sliderStart <= 0 && sliderEnd >= currentDuration)) {
    return 1;
  }
  return Math.max(0.01, Math.min(1, (sliderEnd - sliderStart) / currentDuration));
}

function renderFormatOptions() {
  const prev = formatSelect.value || localStorage.getItem("format") || "best_mp4";
  const scale = getClipScale();
  formatSelect.innerHTML = "";
  for (const f of FORMATS) {
    const opt = document.createElement("option");
    opt.value = f.id;
    const rawSize = currentSizes[f.id];
    if (rawSize && rawSize > 0) {
      opt.textContent = `${f.label}  (~${formatBytes(Math.round(rawSize * scale))})`;
    } else {
      opt.textContent = f.label;
    }
    formatSelect.appendChild(opt);
  }
  formatSelect.value = prev;
}

function syncSliderVisuals() {
  if (currentDuration <= 1) {
    clipSlider.classList.add("disabled");
    rangeFill.style.left = "0%";
    rangeFill.style.width = "100%";
    thumbStart.style.left = "0%";
    thumbEnd.style.left = "100%";
    clipRangeLabel.textContent = "Inspect a video to enable slider";
    resetClipBtn.disabled = true;
    return;
  }
  clipSlider.classList.remove("disabled");
  resetClipBtn.disabled = isDownloading;
  const p1 = Math.max(0, Math.min(100, (sliderStart / currentDuration) * 100));
  const p2 = Math.max(0, Math.min(100, (sliderEnd / currentDuration) * 100));
  rangeFill.style.left = `${p1}%`;
  rangeFill.style.width = `${Math.max(0, p2 - p1)}%`;
  thumbStart.style.left = `${p1}%`;
  thumbEnd.style.left = `${p2}%`;

  if (sliderStart <= 0 && sliderEnd >= currentDuration) {
    clipRangeLabel.textContent = `Full video (${formatDuration(currentDuration)})`;
  } else {
    const len = Math.max(1, sliderEnd - sliderStart);
    const rawSize = currentSizes[formatSelect.value];
    const sizeText = rawSize > 0 ? ` • ~${formatBytes(Math.round(rawSize * getClipScale()))}` : "";
    clipRangeLabel.textContent = `${formatDuration(sliderStart)} – ${formatDuration(sliderEnd)} (${formatDuration(len)}${sizeText})`;
  }
}

function applyToolStatus(status: ToolBundleStatus) {
  toolStatus = status;
  ytdlpBadge.textContent = status.ytDlp.available ? `yt-dlp: ${status.ytDlp.version}` : "yt-dlp: missing";
  ytdlpBadge.className = `status-pill ${status.ytDlp.available ? "ok" : "warn"}`;
  ffmpegBadge.textContent = status.ffmpeg.available ? "ffmpeg: ready" : "ffmpeg: missing";
  ffmpegBadge.className = `status-pill ${status.ffmpeg.available ? "ok" : "warn"}`;
}

function showModal(title: string, bodyNode: HTMLElement, actions: Array<{ label: string; cls?: string; onClick: () => void }>) {
  modalTitle.textContent = title;
  modalBody.innerHTML = "";
  modalBody.appendChild(bodyNode);
  modalFoot.innerHTML = "";
  for (const a of actions) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `btn ${a.cls || "secondary"}`;
    btn.textContent = a.label;
    btn.onclick = a.onClick;
    modalFoot.appendChild(btn);
  }
  modalDialog.showModal();
}

function setBusy(busy: boolean) {
  isDownloading = busy;
  downloadBtn.disabled = busy;
  cancelBtn.disabled = !busy;
  inspectBtn.disabled = busy;
  linksBtn.disabled = busy;
  discordBtn.disabled = busy;
  urlInput.disabled = busy;
  formatSelect.disabled = busy;
  resetClipBtn.disabled = busy || currentDuration <= 1;
}

async function runInspect(urlOverride?: string) {
  const url = (urlOverride ?? urlInput.value).trim();
  if (!isValidHttpUrl(url) || !toolStatus?.ytDlp.available) return;
  const seq = ++inspectSeq;
  lastInspectedUrl = url;
  stageLabel.textContent = "Inspecting URL...";
  mediaTitle.textContent = "Inspecting...";
  mediaMeta.textContent = "Fetching metadata and format sizes...";
  thumbImg.classList.add("hidden");
  thumbPlaceholder.classList.remove("hidden");

  try {
    const info = await invoke<VideoInfo>("inspect_media", {
      ytDlpExe: toolStatus.ytDlp.path,
      ffmpegPath: toolStatus.ffmpeg.path,
      jsRuntimes: toolStatus.jsRuntimes,
      cookiesBrowser: cookiesSelect.value,
      url,
    });
    if (seq !== inspectSeq) return;
    currentDuration = info.durationSeconds > 1 ? Math.round(info.durationSeconds) : info.durationSeconds;
    currentSizes = info.estimatedSizes || {};
    sliderStart = 0;
    sliderEnd = currentDuration > 1 ? currentDuration : 0;
    syncingClip = true;
    clipStartInput.value = "";
    clipEndInput.value = "";
    syncingClip = false;
    renderFormatOptions();
    syncSliderVisuals();

    mediaTitle.textContent = info.title;
    const dur = info.durationSeconds > 0 ? formatDuration(info.durationSeconds) : info.resolution === "Photo" ? "Image" : "Live";
    mediaMeta.textContent = `${info.channel} • Duration: ${dur} • Source: ${info.resolution} • Est: ${formatBytes(info.approxSizeBytes)}`;
    if (info.thumbnailUrl) {
      thumbImg.src = info.thumbnailUrl;
      thumbImg.classList.remove("hidden");
      thumbPlaceholder.classList.add("hidden");
    }
    stageLabel.textContent = "Ready";
  } catch (err) {
    if (seq !== inspectSeq) return;
    stageLabel.textContent = "Inspect failed";
    mediaTitle.textContent = "Could not inspect media";
    mediaMeta.textContent = String(err);
    appendLog(`Inspect error: ${err}`);
  }
}

function buildOptions(overrideUrl?: string): Record<string, unknown> | null {
  const url = (overrideUrl ?? urlInput.value).trim();
  if (!isValidHttpUrl(url)) {
    stageLabel.textContent = "Enter a valid http:// or https:// URL";
    return null;
  }
  if (!toolStatus?.ytDlp.available) {
    stageLabel.textContent = "yt-dlp is still setting up or missing";
    return null;
  }
  return {
    url,
    outputDir: outputDirInput.value.trim(),
    format: formatSelect.value,
    downloadPlaylist: chkPlaylist.checked,
    embedMetadata: chkMeta.checked,
    embedSubtitles: chkSubs.checked,
    clipStart: clipStartInput.value.trim(),
    clipEnd: clipEndInput.value.trim(),
    ffmpegPath: toolStatus.ffmpeg.path,
    jsRuntimes: toolStatus.jsRuntimes,
    speedBoost: chkSpeed.checked,
    forceIpv4: chkIpv4.checked,
    aria2cPath: toolStatus.aria2c.path,
    cookiesBrowser: cookiesSelect.value,
    audioBitrate: bitrateSelect.value,
    subtitleLang: subLang.value,
  };
}

async function runDownload(options: Record<string, unknown>, isQueuedNext = false) {
  if (!toolStatus?.ytDlp.available) return;
  setBusy(true);
  downloadCancelled = false;
  progressFill.style.width = "0%";
  stageLabel.textContent = "Starting download...";
  detailLabel.textContent = "";
  if (!isQueuedNext) clearLog();

  try {
    const res = await invoke<DownloadResult>("start_download", {
      ytDlpExe: toolStatus.ytDlp.path,
      options,
    });
    if (res.exitCode === 0) {
      progressFill.style.width = "100%";
      stageLabel.textContent = "Download complete!";
      appendLog("--- Finished successfully ---");
      if (res.outputFile) {
        lastDownloadedFile = res.outputFile;
        localStorage.setItem("lastDownloadedFile", res.outputFile);
        recentFiles = [res.outputFile, ...recentFiles.filter((f) => f !== res.outputFile)].slice(0, 10);
        localStorage.setItem("recentFiles", JSON.stringify(recentFiles));
        openLastBtn.disabled = false;
        detailLabel.textContent = res.outputFile.split(/[\\/]/).pop() || res.outputFile;
      }
    } else if (res.exitCode === -1) {
      downloadCancelled = true;
      stageLabel.textContent = "Download cancelled";
      appendLog("--- Cancelled ---");
    } else {
      stageLabel.textContent = `Failed (exit code ${res.exitCode})`;
      detailLabel.textContent = res.errorSummary || "";
      appendLog(`ERROR: ${res.errorSummary || "Download failed"}`);
    }
  } catch (err) {
    stageLabel.textContent = "Download error";
    detailLabel.textContent = String(err);
    appendLog(`ERROR: ${err}`);
  } finally {
    setBusy(false);
    if (queue.length > 0 && !downloadCancelled) {
      const next = queue.shift();
      queueBtn.textContent = `Queue (${queue.length})`;
      if (next) void runDownload(next, true);
    }
  }
}

function wireSlider() {
  let activeHandle: "start" | "end" | null = null;
  const updateFromClientX = (clientX: number) => {
    if (!activeHandle || currentDuration <= 1) return;
    const rect = clipSlider.getBoundingClientRect();
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
    const sec = Math.round(ratio * currentDuration);
    if (activeHandle === "start") {
      sliderStart = Math.min(sec, sliderEnd - 1);
    } else {
      sliderEnd = Math.max(sec, sliderStart + 1);
    }
    syncingClip = true;
    if (sliderStart <= 0 && sliderEnd >= currentDuration) {
      clipStartInput.value = "";
      clipEndInput.value = "";
    } else {
      clipStartInput.value = formatDuration(sliderStart);
      clipEndInput.value = formatDuration(sliderEnd);
    }
    syncingClip = false;
    renderFormatOptions();
    syncSliderVisuals();
  };

  thumbStart.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    e.stopPropagation();
    activeHandle = "start";
  });
  thumbEnd.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    e.stopPropagation();
    activeHandle = "end";
  });
  clipSlider.addEventListener("pointerdown", (e) => {
    if (currentDuration <= 1) return;
    const rect = clipSlider.getBoundingClientRect();
    const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
    const sec = Math.round(ratio * currentDuration);
    activeHandle = Math.abs(sec - sliderStart) <= Math.abs(sec - sliderEnd) ? "start" : "end";
    updateFromClientX(e.clientX);
  });
  window.addEventListener("pointermove", (e) => updateFromClientX(e.clientX));
  window.addEventListener("pointerup", () => { activeHandle = null; });
  window.addEventListener("pointercancel", () => { activeHandle = null; });
}

async function init() {
  renderFormatOptions();
  syncSliderVisuals();
  wireSlider();

  const savedTheme = localStorage.getItem("theme") || "dark";
  document.documentElement.setAttribute("data-theme", savedTheme);
  themeBtn.textContent = savedTheme === "dark" ? "Light Mode" : "Dark Mode";
  if (lastDownloadedFile) openLastBtn.disabled = false;

  outputDirInput.value = localStorage.getItem("outputDir") || (await invoke<string>("get_default_output_dir"));

  await listen<{ stage: string; percent: number }>("tool-bootstrap", (ev) => {
    bootstrapBanner.classList.remove("hidden");
    bootstrapStage.textContent = ev.payload.stage;
    bootstrapPct.textContent = `${ev.payload.percent}%`;
    bootstrapFill.style.width = `${ev.payload.percent}%`;
  });
  await listen<string>("download-log", (ev) => appendLog(ev.payload));
  await listen<{ percent: number; stage: string; detail: string }>("download-progress", (ev) => {
    progressFill.style.width = `${ev.payload.percent}%`;
    stageLabel.textContent = ev.payload.stage;
    detailLabel.textContent = ev.payload.detail;
  });

  const initial = await invoke<ToolBundleStatus>("detect_tools", {
    customYtDlp: customYtDlp || null,
    customFfmpeg: customFfmpeg || null,
  });
  applyToolStatus(initial);

  if (!initial.ytDlp.available || !initial.ffmpeg.available) {
    appendLog("Missing yt-dlp or ffmpeg — auto-downloading on first launch...");
    bootstrapBanner.classList.remove("hidden");
    try {
      const updated = await invoke<ToolBundleStatus>("bootstrap_missing_tools", {
        customYtDlp: customYtDlp || null,
        customFfmpeg: customFfmpeg || null,
      });
      applyToolStatus(updated);
      appendLog("Auto-download complete — tools ready.");
    } catch (err) {
      appendLog(`Tool auto-download warning: ${err}`);
      try {
        const refreshed = await invoke<ToolBundleStatus>("detect_tools", {
          customYtDlp: customYtDlp || null,
          customFfmpeg: customFfmpeg || null,
        });
        applyToolStatus(refreshed);
      } catch {
        // Keep previous status if re-detection fails
      }
    } finally {
      setTimeout(() => bootstrapBanner.classList.add("hidden"), 1500);
    }
  }
}

modalClose.onclick = () => modalDialog.close();

themeBtn.onclick = () => {
  const next = document.documentElement.getAttribute("data-theme") === "dark" ? "light" : "dark";
  document.documentElement.setAttribute("data-theme", next);
  localStorage.setItem("theme", next);
  themeBtn.textContent = next === "dark" ? "Light Mode" : "Dark Mode";
};

urlInput.addEventListener("input", () => {
  const v = urlInput.value.trim();
  const lower = v.toLowerCase();
  platformBadge.textContent = !v
    ? "All yt-dlp sites"
    : lower.includes("youtube.com") || lower.includes("youtu.be")
      ? "YouTube"
      : lower.includes("instagram.com")
        ? "Instagram"
        : lower.includes("reddit.com") || lower.includes("redd.it")
          ? "Reddit"
          : lower.includes("tiktok.com")
            ? "TikTok"
            : "Web Media";
  window.clearTimeout(autoInspectTimer);
  if (!isDownloading && isValidHttpUrl(v) && v !== lastInspectedUrl) {
    autoInspectTimer = window.setTimeout(() => void runInspect(v), 500);
  }
});

pasteBtn.onclick = async () => {
  try {
    const txt = (await navigator.clipboard.readText()).trim();
    urlInput.value = txt;
    urlInput.dispatchEvent(new Event("input"));
  } catch (err) {
    appendLog(`Clipboard read error: ${err}`);
  }
};
inspectBtn.onclick = () => void runInspect();

linksBtn.onclick = async () => {
  const url = urlInput.value.trim();
  if (!isValidHttpUrl(url) || !toolStatus?.ytDlp.available) return;
  stageLabel.textContent = "Extracting direct links...";
  try {
    const urls = await invoke<string[]>("get_direct_links", {
      ytDlpExe: toolStatus.ytDlp.path,
      ffmpegPath: toolStatus.ffmpeg.path,
      jsRuntimes: toolStatus.jsRuntimes,
      cookiesBrowser: cookiesSelect.value,
      format: formatSelect.value,
      url,
    });
    const box = document.createElement("textarea");
    box.className = "modal-textarea";
    box.readOnly = true;
    box.value = urls.join("\n");
    showModal("Direct Stream URLs", box, [
      { label: "Copy All", cls: "primary", onClick: () => void copyToClipboard(box.value, "Links copied to clipboard!") },
      { label: "Close", onClick: () => modalDialog.close() },
    ]);
    stageLabel.textContent = `Extracted ${urls.length} link(s)`;
  } catch (err) {
    stageLabel.textContent = "Link extraction failed";
    appendLog(`Get Links error: ${err}`);
  }
};

discordBtn.onclick = async () => {
  const url = urlInput.value.trim();
  if (!isValidHttpUrl(url) || !toolStatus?.ytDlp.available) return;
  stageLabel.textContent = "Extracting Discord link...";
  try {
    const link = await invoke<string>("get_discord_link", {
      ytDlpExe: toolStatus.ytDlp.path,
      ffmpegPath: toolStatus.ffmpeg.path,
      jsRuntimes: toolStatus.jsRuntimes,
      cookiesBrowser: cookiesSelect.value,
      url,
    });
    await copyToClipboard(link, "Discord link copied to clipboard!");
    const box = document.createElement("textarea");
    box.className = "modal-textarea";
    box.readOnly = true;
    box.value = link;
    showModal("Discord Shareable Link (Copied)", box, [
      { label: "Copy Again", cls: "primary", onClick: () => void copyToClipboard(link, "Discord link copied to clipboard!") },
      { label: "Open in Browser", onClick: () => void openUrl(link) },
      { label: "Close", onClick: () => modalDialog.close() },
    ]);
  } catch (err) {
    stageLabel.textContent = "Discord link failed";
    appendLog(`Discord Link error: ${err}`);
  }
};

browseDirBtn.onclick = async () => {
  const chosen = await openDialog({ directory: true, defaultPath: outputDirInput.value });
  if (typeof chosen === "string") {
    outputDirInput.value = chosen;
    localStorage.setItem("outputDir", chosen);
  }
};
openDirBtn.onclick = () => void invoke("open_in_output", { path: outputDirInput.value, outputDir: outputDirInput.value });
openLastBtn.onclick = () => { if (lastDownloadedFile) void invoke("open_in_output", { path: lastDownloadedFile, outputDir: outputDirInput.value }); };
copyLogBtn.onclick = () => void copyToClipboard(logOutput.textContent || "", "Log copied to clipboard!");
clearLogBtn.onclick = () => clearLog();

formatSelect.onchange = () => {
  localStorage.setItem("format", formatSelect.value);
  syncSliderVisuals();
};

resetClipBtn.onclick = () => {
  sliderStart = 0;
  sliderEnd = currentDuration > 1 ? Math.round(currentDuration) : 0;
  clipStartInput.value = "";
  clipEndInput.value = "";
  renderFormatOptions();
  syncSliderVisuals();
};

const syncTextToSlider = () => {
  if (syncingClip || currentDuration <= 1) return;
  const s = parseTime(clipStartInput.value) ?? 0;
  const e = parseTime(clipEndInput.value) ?? currentDuration;
  sliderStart = Math.max(0, Math.min(currentDuration - 1, Math.round(s)));
  sliderEnd = Math.max(sliderStart + 1, Math.min(currentDuration, Math.round(e)));
  renderFormatOptions();
  syncSliderVisuals();
};
clipStartInput.addEventListener("input", syncTextToSlider);
clipEndInput.addEventListener("input", syncTextToSlider);

downloadBtn.onclick = () => {
  const opts = buildOptions();
  if (opts) void runDownload(opts);
};

enqueueBtn.onclick = () => {
  const opts = buildOptions();
  if (!opts) return;
  queue.push(opts);
  queueBtn.textContent = `Queue (${queue.length})`;
  appendLog(`Queued: ${opts.url}`);
  if (!isDownloading) {
    const next = queue.shift();
    queueBtn.textContent = `Queue (${queue.length})`;
    if (next) void runDownload(next);
  }
};

queueBtn.onclick = () => {
  const area = document.createElement("textarea");
  area.className = "modal-textarea";
  area.placeholder = "Paste one URL per line to add to queue...";
  showModal(`Download Queue (${queue.length} pending)`, area, [
    {
      label: "Add URLs & Start",
      cls: "primary",
      onClick: () => {
        for (const line of area.value.split(/\r?\n/)) {
          const opts = buildOptions(line.trim());
          if (opts) {
            opts.clipStart = "";
            opts.clipEnd = "";
            queue.push(opts);
          }
        }
        queueBtn.textContent = `Queue (${queue.length})`;
        modalDialog.close();
        if (!isDownloading && queue.length > 0) {
          const next = queue.shift();
          queueBtn.textContent = `Queue (${queue.length})`;
          if (next) void runDownload(next);
        }
      },
    },
    {
      label: "Clear Queue",
      onClick: () => {
        queue.length = 0;
        queueBtn.textContent = "Queue (0)";
        modalDialog.close();
      },
    },
    { label: "Close", onClick: () => modalDialog.close() },
  ]);
};

recentBtn.onclick = () => {
  const list = document.createElement("div");
  if (recentFiles.length === 0) {
    list.textContent = "No recent downloads yet.";
  } else {
    for (const f of recentFiles) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn secondary";
      btn.textContent = f.split(/[\\/]/).pop() || f;
      btn.title = f;
      btn.onclick = () => { void invoke("open_in_output", { path: f, outputDir: outputDirInput.value }); modalDialog.close(); };
      list.appendChild(btn);
    }
  }
  showModal("Recent Downloads", list, [{ label: "Close", onClick: () => modalDialog.close() }]);
};

cancelBtn.onclick = () => {
  queue.length = 0;
  queueBtn.textContent = "Queue (0)";
  void invoke("cancel_download");
  stageLabel.textContent = "Cancelling...";
};

updatesBtn.onclick = async () => {
  updatesBtn.disabled = true;
  updatesBtn.textContent = "Checking...";
  try {
    const info = await invoke<UpdateInfo>("check_updates", { repo: null });
    const currentYt = toolStatus?.ytDlp.available ? toolStatus.ytDlp.version : "Not installed";
    const latestYt = info.ytdlpLatest || "Unknown";
    const ytNeedsUpdate = !toolStatus?.ytDlp.available
      || (info.ytdlpLatest != null && currentYt !== info.ytdlpLatest);

    const wrap = document.createElement("div");
    wrap.className = "modal-body";
    const appLine = document.createElement("div");
    appLine.textContent = info.updateAvailable
      ? `Fetcher App: Update available v${info.latestVersion} (current: v${info.currentVersion})`
      : `Fetcher App: Up to date (v${info.currentVersion})`;
    const ytLine = document.createElement("div");
    ytLine.textContent = ytNeedsUpdate
      ? `yt-dlp: Update available (${currentYt} → ${latestYt})`
      : `yt-dlp: Up to date (${currentYt})`;
    const ffLine = document.createElement("div");
    ffLine.textContent = toolStatus?.ffmpeg.available
      ? `FFmpeg: Ready (${toolStatus.ffmpeg.version.slice(0, 32)})`
      : "FFmpeg: Not installed";
    wrap.append(appLine, ytLine, ffLine);

    const actions: Array<{ label: string; cls?: string; onClick: () => void }> = [];
    if (info.updateAvailable && info.exeDownloadUrl) {
      const exeUrl = info.exeDownloadUrl;
      actions.push({
        label: `Update Fetcher to v${info.latestVersion}`,
        cls: "primary",
        onClick: async () => {
          modalDialog.close();
          bootstrapBanner.classList.remove("hidden");
          bootstrapStage.textContent = `Downloading Fetcher v${info.latestVersion}...`;
          bootstrapPct.textContent = "50%";
          bootstrapFill.style.width = "50%";
          try {
            await invoke("apply_app_update", { exeUrl });
          } catch (err) {
            bootstrapBanner.classList.add("hidden");
            appendLog(`App self-update error: ${err}`);
          }
        },
      });
    } else if (info.updateAvailable) {
      actions.push({
        label: "Open Release Page",
        cls: "primary",
        onClick: () => void openUrl(info.releaseUrl),
      });
    }

    actions.push({
      label: ytNeedsUpdate ? "Update yt-dlp" : "Re-check / Update yt-dlp",
      cls: info.updateAvailable ? "secondary" : "primary",
      onClick: async () => {
        modalDialog.close();
        bootstrapBanner.classList.remove("hidden");
        try {
          const updated = await invoke<ToolBundleStatus>("update_tools", {
            customYtDlp: customYtDlp || null,
            customFfmpeg: customFfmpeg || null,
            updateFfmpeg: false,
          });
          applyToolStatus(updated);
          appendLog(`yt-dlp updated: ${updated.ytDlp.version}`);
        } catch (err) {
          appendLog(`yt-dlp update error: ${err}`);
        } finally {
          setTimeout(() => bootstrapBanner.classList.add("hidden"), 1500);
        }
      },
    });

    actions.push({
      label: "Update FFmpeg",
      onClick: async () => {
        modalDialog.close();
        bootstrapBanner.classList.remove("hidden");
        try {
          const updated = await invoke<ToolBundleStatus>("update_tools", {
            customYtDlp: customYtDlp || null,
            customFfmpeg: customFfmpeg || null,
            updateFfmpeg: true,
          });
          applyToolStatus(updated);
          appendLog("FFmpeg updated.");
        } catch (err) {
          appendLog(`FFmpeg update error: ${err}`);
        } finally {
          setTimeout(() => bootstrapBanner.classList.add("hidden"), 1500);
        }
      },
    });

    actions.push({ label: "Close", onClick: () => modalDialog.close() });
    showModal("Check for Updates", wrap, actions);
  } catch (err) {
    appendLog(`Update check error: ${err}`);
  } finally {
    updatesBtn.disabled = false;
    updatesBtn.textContent = "Check Updates";
  }
};

settingsBtn.onclick = () => {
  const wrap = document.createElement("div");
  wrap.className = "modal-body";
  const ytIn = document.createElement("input");
  ytIn.className = "text-input";
  ytIn.placeholder = "Custom yt-dlp path (blank = auto)";
  ytIn.value = customYtDlp;
  const ffIn = document.createElement("input");
  ffIn.className = "text-input";
  ffIn.placeholder = "Custom ffmpeg path (blank = auto)";
  ffIn.value = customFfmpeg;
  const info = document.createElement("div");
  info.className = "muted-label";
  info.textContent = `Tools dir: ${toolStatus?.toolsDir || ""}`;
  wrap.append(ytIn, ffIn, info);

  showModal("Tool Settings", wrap, [
    {
      label: "Re-download Missing Tools",
      onClick: async () => {
        modalDialog.close();
        bootstrapBanner.classList.remove("hidden");
        try {
          const updated = await invoke<ToolBundleStatus>("bootstrap_missing_tools", {
            customYtDlp: customYtDlp || null,
            customFfmpeg: customFfmpeg || null,
          });
          applyToolStatus(updated);
        } catch (err) {
          appendLog(`Tool re-download failed: ${err}`);
          stageLabel.textContent = "Tool re-download failed";
          try {
            const refreshed = await invoke<ToolBundleStatus>("detect_tools", {
              customYtDlp: customYtDlp || null,
              customFfmpeg: customFfmpeg || null,
            });
            applyToolStatus(refreshed);
          } catch {
            // Keep previous status if re-detection fails
          }
        } finally {
          setTimeout(() => bootstrapBanner.classList.add("hidden"), 1500);
        }
      },
    },
    {
      label: "Save",
      cls: "primary",
      onClick: async () => {
        customYtDlp = ytIn.value.trim();
        customFfmpeg = ffIn.value.trim();
        localStorage.setItem("customYtDlp", customYtDlp);
        localStorage.setItem("customFfmpeg", customFfmpeg);
        const updated = await invoke<ToolBundleStatus>("detect_tools", {
          customYtDlp: customYtDlp || null,
          customFfmpeg: customFfmpeg || null,
        });
        applyToolStatus(updated);
        modalDialog.close();
      },
    },
  ]);
};

void init().catch((err) => {
  appendLog(`Initialization error: ${err}`);
  stageLabel.textContent = "Initialization failed";
});
