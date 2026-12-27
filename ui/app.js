import {
  BLOCK_ICON_SPECS,
  DEFAULT_SKIN_SPECS,
  extractPlayerHeadDataUrl,
  getBlockIconUrl,
  renderCapeFrontThumbnail,
  renderDefaultFullSkinDataUrl,
  renderFallbackPlayerHead,
  renderFullBodySkinPortrait,
  resolveInstanceIconSrc,
} from "./block_icons.js";
import { LANGUAGE_LIST, t } from "./locales.js";

const LOADER_ICON_MAP = {
  vanilla: "assets/block-icons/grass_block.png",
  fabric: "assets/loaders/fabric.png",
  forge: "assets/loaders/forge.png",
  neoforge: "assets/loaders/neoforge.png",
  quilt: "assets/loaders/quilt.svg",
};

function renderLoaderBadgeHtml(loader, loaderVersion = "") {
  const key = String(loader || "vanilla").toLowerCase();
  const icon = LOADER_ICON_MAP[key];
  const label = loaderVersion ? `${loader} ${loaderVersion}` : loader;
  return `<span class="badge">${icon ? `<img class="badge-loader-icon" src="${icon}" alt="" />` : ""}${escapeHtml(label)}</span>`;
}

function tabForModhubType(projType) {
  if (projType === "shader") return "shaderpacks";
  if (projType === "resourcepack") return "resourcepacks";
  if (projType === "datapack") return "datapacks";
  return "mods";
}

const tauriCore = window.__TAURI__?.core;
const tauriEvent = window.__TAURI__?.event;

async function invoke(cmd, args = {}) {
  if (!tauriCore?.invoke) {
    throw new Error("Tauri runtime unavailable. Run inside Conquest Launcher desktop.");
  }
  return tauriCore.invoke(cmd, args);
}

const MODHUB_CATEGORY_MAP = {
  mod: [
    "adventure", "cursed", "decoration", "economy", "equipment", "food",
    "game-mechanics", "library", "magic", "management", "minigame", "mobs",
    "optimization", "social", "storage", "technology", "transportation", "utility", "worldgen",
  ],
  modpack: [
    "adventure", "challenging", "combat", "kitchen-sink", "lightweight",
    "magic", "multiplayer", "optimization", "quests", "technology",
  ],
  resourcepack: [
    "audio", "blocks", "combat", "core-shaders", "cursed", "decoration",
    "entities", "environment", "equipment", "fonts", "gui", "items",
    "modded", "models", "realistic", "simplistic", "themed", "tweaks",
    "utility", "vanilla-like", "16x", "32x", "64x", "128x",
  ],
  shader: [
    "atmosphere", "bloom", "cartoon", "colored-lighting", "cursed", "fantasy",
    "foliage", "high", "low", "medium", "path-tracing", "pbr", "potato",
    "realistic", "reflections", "screenshot", "semi-realistic", "shadows", "vanilla-like",
  ],
  datapack: [
    "adventure", "cursed", "decoration", "economy", "equipment", "food",
    "game-mechanics", "library", "magic", "management", "minigame", "mobs",
    "optimization", "social", "storage", "technology", "transportation", "utility", "worldgen",
  ],
};

const IGNORED_LOADER_CATS = new Set([
  "fabric", "forge", "neoforge", "quilt", "babric", "liteloader", "modloader",
  "ornithe", "rift", "bukkit", "spigot", "paper", "purpur", "folia",
  "bungeecord", "velocity", "waterfall", "sponge", "datapack", "iris",
  "optifine", "canvas", "minecraft", "vanilla",
]);

function pickDisplayCategory(hit) {
  const pool = hit.displayCategories?.length ? hit.displayCategories : hit.categories || [];
  return pool.find((c) => c && !IGNORED_LOADER_CATS.has(String(c).toLowerCase())) || "";
}

const MODHUB_PAGE_SIZE = 24;
const PROJ_VER_PAGE_SIZE = 12;
const PROJ_CL_PAGE_SIZE = 8;
const CONTENT_PAGE_SIZE = 15;
const WORLDS_PAGE_SIZE = 15;

const state = {
  lang: "en",
  settings: null,
  hardware: null,
  gpus: [],
  accounts: [],
  instances: [],
  runtimes: [],
  statuses: {},
  hub: null,
  featuredContent: [],
  news: [],
  playtime: null,
  skins: [],
  headCache: new Map(),
  activeTasks: new Map(),
  failedTasks: new Map(), // taskId -> { taskId, stage, error, rawError, percent, canRetry, failedAt }
  taskRetryActions: new Map(), // taskId -> { label, retryFn }
  installingProjects: new Map(), // projectId -> { taskId, title, percent, stage }
  loadingProjectId: null,
  launchingIds: new Set(),
  sessionStartedAt: {}, // instId -> epoch ms
  deckForceFront: false,
  deckEnergizingId: null,
  railScrollY: 0,
  hoveredRailIdx: null,
  customBgInfo: null,
  customBgBlobUrl: null,
  bgParallaxDraft: true,
  bgDimDraft: 56,
  bgBlurDraft: 0,
  dockAutoHideDraft: false,
  railHoldEnabledDraft: true,
  railHoldMsDraft: 1800,
  bgPresetDraft: "",
  spotify: {
    active: false,
    visible: false,
    playing: false,
    track: "",
    artist: "",
  },
  activeView: "play",
  playShelfTab: "modpacks",
  commandProfileId: null,
  selectedInstanceId: null,
  previousModHubView: "modhub",
  workshopReturnInstanceId: null,
  workshopReturnTab: "mods",
  dpWorldTarget: "",
  detailTab: "mods",
  contentItems: [],
  contentPage: 1,
  worldsItems: [],
  worldsPage: 1,
  instanceCounts: {}, // { [instId]: { mods, worlds, fetchedAt } }
  commandDeckWorlds: {}, // { [instId]: WorldInfo[] }

  // Workshop state (Modrinth & CurseForge)
  modhubPlatform: "modrinth", // "modrinth" | "curseforge"
  modhubType: "mod",
  modhubLoader: "",
  modhubCategories: [],
  modhubSort: "downloads",
  modhubViewMode: "grid", // "grid" | "list"
  modhubPage: 1,
  modhubTotalHits: 0,
  modhubHits: [],
  modhubDebounceTimer: null,
  workshopReqSeq: 0,
  installedProjectIds: new Set(),
  mcReleasesLoaded: false,

  // Project Detail state (6 separated tabs)
  currentProject: null,
  currentProjectVersions: [],
  projTab: "overview",
  projVerViewMode: "table", // "table" | "list"
  projVerPage: 1,
  projClPage: 1,
  discussionsLoadedKey: null,

  // Misc modals / skin wardrobe / cached icon grid / theme & storage
  importPath: null,
  importTab: "archive",
  sklauncherDir: "",
  sklauncherInstances: [],
  exportTargetId: null,
  logsByInstance: {},
  newInstIcon: "block:conquest",
  newInstLoader: "vanilla",
  newInstEngine: "java",
  browserUrl: "https://modrinth.com",
  browserMounted: false,
  updateInfo: null,
  horizonStatus: null,
  iconPickerCallback: null,
  iconPickerBuilt: false,
  iconPickerCurrent: "",
  iconPickerPackIcon: null,
  confirmResolve: null,
  selectedDefaultSkinId: null,
  defaultSkinPortraits: new Map(),
  skinPortraitCache: new Map(),
  skinDataUrlCache: new Map(),
  storageStats: null,
  storageDrives: [],
  selectedStorageKeys: new Set(),
  themeDraft: "dark",
  accentDraft: "#dc263d",
  bgColorDraft: "",
  pixelWaveColorDraft: "",
  bgEffectDraft: "ascii",
  cardAnimDraft: "both",
  javaSourceDraft: "temurin",
  friendsData: null,
  blockedModsDir: "",
  contextMenuInstId: null,
  introPlayed: false,
  skinViewer: null,
  skinLobby: null,
  selectedSkinId: null,
  selectedDefaultSkinId: null,
  skinVariant: "classic",
  skinAnim: "idle",
  skinSyncSeq: 0,
  wardrobeTab: "skins",
  pendingCapeId: undefined,
  lastEnabledCapeId: null,
  skinSearchQuery: "",
  capeSearchQuery: "",
  msaCapes: [],
  activeCapeId: null,
  capeOwnerAccountId: null,
  capeBackMode: "cape",
  skinViewerFacingBack: false,
  capeThumbCache: new Map(),
};

const el = (id) => document.getElementById(id);

function showToast(message, kind = "ok") {
  if (window.ConquestUX?.showToast) {
    window.ConquestUX.showToast(message, kind);
    return;
  }
  const stack = el("toast-stack");
  if (!stack) return;
  const text = String(message ?? "").trim() || "Done";
  const isErr = kind === "err";
  const ttlMs = isErr ? 9500 : 4400;
  const node = document.createElement("div");
  node.className = `toast ${isErr ? "err" : "ok"}`;
  node.style.setProperty("--toast-ms", `${ttlMs}ms`);
  node.innerHTML = `
    <div class="toast-top-row">
      <span class="toast-kind-label">${isErr ? "Error" : "Notice"}</span>
      <div class="toast-actions">
        ${isErr ? `<button type="button" class="toast-action-btn" data-toast-copy>Copy</button>` : ""}
        <button type="button" class="toast-action-btn" data-toast-close aria-label="Close">✕</button>
      </div>
    </div>
    <div class="toast-msg">${escapeHtml(text)}</div>
    <div class="toast-progress-track" aria-hidden="true"><div class="toast-progress-fill"></div></div>`;
  stack.appendChild(node);

  let timer = null;
  const dismiss = () => {
    clearTimeout(timer);
    if (!node.isConnected) return;
    node.classList.add("toast-leaving");
    setTimeout(() => node.remove(), 210);
  };
  const armTimer = () => {
    clearTimeout(timer);
    timer = setTimeout(dismiss, ttlMs);
  };
  node.addEventListener("mouseenter", () => clearTimeout(timer));
  node.addEventListener("mouseleave", armTimer);
  node.querySelector("[data-toast-close]")?.addEventListener("click", dismiss);
  node.querySelector("[data-toast-copy]")?.addEventListener("click", () => {
    navigator.clipboard?.writeText(text).catch(() => {});
    const b = node.querySelector("[data-toast-copy]");
    if (b) b.textContent = "Copied";
  });
  armTimer();
}

function formatBytes(bytes) {
  const n = Number(bytes || 0);
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatDuration(secs) {
  const s = Math.max(0, Math.round(Number(secs || 0)));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  const h = Math.floor(m / 60);
  if (h === 0) return `${m}m`;
  return `${h}h ${m % 60}m`;
}

function formatCount(n) {
  const v = Number(n || 0);
  if (v >= 1_000_000) return `${(v / 1_000_000).toFixed(1)}M`;
  if (v >= 1_000) return `${(v / 1_000).toFixed(1)}K`;
  return String(v);
}

function formatDateShort(iso) {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return String(iso).slice(0, 10);
  return d.toISOString().slice(0, 10);
}

function escapeHtml(s) {
  return String(s ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function makeTaskId(prefix) {
  return `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

function formatCategoryLabel(slug) {
  return String(slug || "")
    .split("-")
    .map((w) => w.charAt(0).toUpperCase() + w.slice(1))
    .join(" ");
}

// =========================================================
// Translations (8 Languages, English Default + Safe Fallback)
// =========================================================

function tr(key, fallback = "", vars = {}) {
  const res = t(state.lang, key, vars);
  if (res === key && fallback) {
    let out = String(fallback);
    for (const [k, v] of Object.entries(vars)) {
      out = out.replaceAll(`{${k}}`, String(v));
    }
    return out;
  }
  return res;
}

function applyTranslations() {
  document.documentElement.lang = state.lang;
  for (const node of document.querySelectorAll("[data-i18n]")) {
    const key = node.getAttribute("data-i18n");
    const val = t(state.lang, key);
    if (val && val !== key) {
      node.textContent = val;
    }
  }
  if (el("inst-search-input")) el("inst-search-input").placeholder = tr("filterProfilesPh", "Search profiles...");
  if (el("content-filter-input")) el("content-filter-input").placeholder = tr("filterFilesPh", "Filter files...");
  if (el("worlds-filter-input")) el("worlds-filter-input").placeholder = tr("filterWorldsPh", "Filter worlds...");
  if (el("discover-query")) el("discover-query").placeholder = tr("searchModsPh", "Search Sodium, Iris, Fabulously Optimized...");
  if (el("new-inst-name")) el("new-inst-name").placeholder = tr("profileNamePh", "Enter profile name or leave blank for auto");
  if (el("icon-search-input")) el("icon-search-input").placeholder = tr("searchIconsPh", "Search Minecraft block icons...");
  if (el("skin-lookup-input")) el("skin-lookup-input").placeholder = tr("skinLookupPh", "Minecraft username...");
  if (el("offline-username-input")) el("offline-username-input").placeholder = tr("offlineUserPh", "Player username...");
  for (const navBtn of document.querySelectorAll(".nav-item[data-view]")) {
    const label = navBtn.querySelector("span")?.textContent?.trim();
    if (label) navBtn.title = label;
  }
}

function openModal(id) {
  if (state.browserMounted || state.activeView === "browser") unmountEmbeddedBrowser();
  if (state.spotify?.visible) hideSpotifyDrawer(false);
  if (id === "add-account-modal") {
    const preview = el("offline-preview-head");
    if (preview) preview.src = renderFallbackPlayerHead(el("offline-username-input")?.value || "Player");
  }
  el(id)?.classList.remove("hidden");
}

function closeModal(id) {
  el(id)?.classList.add("hidden");
  if (state.activeView === "browser" && !document.querySelector(".modal-backdrop:not(.hidden)")) {
    requestAnimationFrame(() => mountEmbeddedBrowser(state.browserUrl));
  }
}

function confirmDestructive({ title, message, confirmLabel, allowDontAskAgain = false }) {
  if (allowDontAskAgain && state.settings?.skipDeleteConfirmation) {
    return Promise.resolve(true);
  }
  return new Promise((resolve) => {
    el("confirm-modal-title").textContent = title || t(state.lang, "confirmDeleteTitle");
    el("confirm-modal-msg").textContent = message;
    el("confirm-ok-btn").textContent = confirmLabel || t(state.lang, "btnDelete");
    el("confirm-dont-ask-chk").checked = false;
    el("confirm-dont-ask-wrap").classList.toggle("hidden", !allowDontAskAgain);
    state.confirmResolve = resolve;
    openModal("confirm-modal");
  });
}

// =========================================================
// Theme, Accent & Collapsible Sidebar Engine
// =========================================================

function shiftHexColor(hex, delta) {
  const m = /^#([0-9a-f]{6})$/i.exec(String(hex || "").trim());
  const clean = m ? m[1] : "dc263d";
  const r = Math.min(255, Math.max(0, parseInt(clean.slice(0, 2), 16) + delta));
  const g = Math.min(255, Math.max(0, parseInt(clean.slice(2, 4), 16) + delta));
  const b = Math.min(255, Math.max(0, parseInt(clean.slice(4, 6), 16) + delta));
  return {
    hex: `#${r.toString(16).padStart(2, "0")}${g.toString(16).padStart(2, "0")}${b.toString(16).padStart(2, "0")}`,
    r,
    g,
    b,
  };
}

function applyAppearance(cfg = {}) {
  const mode = cfg.themeMode || "dark";
  const resolved =
    mode === "system"
      ? window.matchMedia?.("(prefers-color-scheme: light)")?.matches
        ? "light"
        : "dark"
      : mode;
  document.documentElement.dataset.theme = resolved;
  document.body.dataset.theme = resolved;

  const base = shiftHexColor(cfg.accentColor || "#dc2626", 0);
  const dark = shiftHexColor(base.hex, -36);
  const hover = shiftHexColor(base.hex, 20);
  const rootStyle = document.documentElement.style;
  rootStyle.setProperty("--accent", base.hex);
  rootStyle.setProperty("--accent-deep", dark.hex);
  rootStyle.setProperty("--accent-hover", hover.hex);
  rootStyle.setProperty("--accent-soft", `rgba(${base.r}, ${base.g}, ${base.b}, 0.14)`);
  rootStyle.setProperty("--accent-border", `rgba(${base.r}, ${base.g}, ${base.b}, 0.48)`);

  const friendsEnabled = cfg.friendsEnabled !== false;
  el("nav-friends-btn")?.classList.toggle("hidden", !friendsEnabled);
  if (!friendsEnabled && state.activeView === "friends") {
    setView("play");
  }

  const spotifyEnabled = cfg.spotifyEnabled !== false;
  el("spotify-titlebar-wrap")?.classList.toggle("hidden", !spotifyEnabled);
  if (!spotifyEnabled) {
    stopExternalSpotifyPolling();
    applySpotifyState({ active: false, visible: false, playing: false, track: "", artist: "" });
  } else {
    startExternalSpotifyPolling();
  }

  const dimPct = Math.min(88, Math.max(10, Number(cfg.bgDim ?? 56)));
  const blurPx = Math.min(18, Math.max(0, Number(cfg.bgBlur ?? 0)));
  const parallaxOn = cfg.bgParallaxEnabled !== false;
  const dockAutoHide = Boolean(cfg.dockAutoHide);
  const holdMs = Math.min(3000, Math.max(400, Number(cfg.railHoldMs ?? 1800)));
  rootStyle.setProperty("--bg-dim-alpha", (dimPct / 100).toFixed(2));
  rootStyle.setProperty("--bg-blur-px", `${blurPx}px`);
  rootStyle.setProperty("--bg-px-scale", parallaxOn ? "1.08" : "1");
  rootStyle.setProperty("--rail-hold-ms", `${holdMs}ms`);
  document.body.classList.toggle("bg-parallax-on", parallaxOn);
  document.body.classList.toggle("dock-auto-hide", dockAutoHide);
  if (!dockAutoHide) {
    el("command-dock")?.classList.remove("is-dock-revealed");
    el("dock-hover-zone")?.classList.remove("is-dock-revealed");
  }
  if (!parallaxOn) {
    rootStyle.setProperty("--bg-px-x", "0px");
    rootStyle.setProperty("--bg-px-y", "0px");
  }
}

function previewAppearanceFromModal() {
  applyAppearance({
    themeMode: state.themeDraft,
    accentColor: state.accentDraft,
    friendsEnabled: el("set-friends-enabled") ? el("set-friends-enabled").checked : state.settings?.friendsEnabled !== false,
    bgParallaxEnabled: el("set-bg-parallax") ? el("set-bg-parallax").checked : state.bgParallaxDraft,
    bgDim: el("set-bg-dim") ? Number(el("set-bg-dim").value) : state.bgDimDraft,
    bgBlur: el("set-bg-blur") ? Number(el("set-bg-blur").value) : state.bgBlurDraft,
    dockAutoHide: el("set-dock-auto-hide") ? el("set-dock-auto-hide").checked : state.dockAutoHideDraft,
    railHoldMs: el("set-rail-hold-ms") ? Number(el("set-rail-hold-ms").value) : state.railHoldMsDraft,
  });
}

const BUILTIN_BG_PRESETS = {
  "preset:ascii-prism": { kind: "ascii", palette: "prism", title: "ASCII Prism", isGif: false },
  "preset:ascii-crimson": { kind: "ascii", palette: "crimson", title: "ASCII Crimson", isGif: false },
};

// =========================================================
// Low-CPU Obsidian-Prism ASCII Matrix Background Engine
// =========================================================

const ASCII_CELL_W = 14;
const ASCII_CELL_H = 18;
const ASCII_FRAME_MS = 52; // ~19 FPS ambient motion
const ASCII_PALETTE_BUCKETS = {
  prism: [
    "rgba(148,163,194,0.10)",
    "rgba(148,163,194,0.16)",
    "rgba(148,163,194,0.22)",
    "rgba(88,128,196,0.28)",
    "rgba(96,144,220,0.36)",
    "rgba(104,160,240,0.44)",
    "rgba(116,174,250,0.52)",
    "rgba(128,184,255,0.60)",
    "rgba(150,198,255,0.70)",
    "rgba(176,214,255,0.78)",
    "rgba(202,228,255,0.86)",
    "rgba(232,243,255,0.94)",
  ],
  crimson: [
    "rgba(176,148,158,0.10)",
    "rgba(176,148,158,0.16)",
    "rgba(176,148,158,0.22)",
    "rgba(164,58,68,0.28)",
    "rgba(188,64,74,0.36)",
    "rgba(212,72,82,0.44)",
    "rgba(230,82,88,0.52)",
    "rgba(239,96,96,0.60)",
    "rgba(244,126,126,0.70)",
    "rgba(248,158,158,0.78)",
    "rgba(252,192,192,0.86)",
    "rgba(255,228,228,0.94)",
  ],
};

const asciiBgState = {
  raf: 0,
  palette: null,
  paused: false,
  windowFocused: true,
  lastFrameTs: 0,
  cols: 0,
  rows: 0,
  chars: [],
  seeds: new Float32Array(0),
  crestY: new Float32Array(0),
  baseLift: new Float32Array(0),
  buckets: Array.from({ length: 12 }, () => []),
  ctx: null,
  mouseX: 0.5,
  mouseY: 0.82,
  boundResize: false,
  reducedMotion: Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches),
};

const ASCII_GLYPHS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

function resizeAsciiMatrixGrid(canvas) {
  const w = Math.max(320, Math.round(canvas.clientWidth || window.innerWidth));
  const h = Math.max(240, Math.round(canvas.clientHeight || window.innerHeight));
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d", { alpha: false });
  if (ctx) {
    ctx.font = '500 11px "JetBrains Mono", Consolas, monospace';
    ctx.textBaseline = "top";
    asciiBgState.ctx = ctx;
  }
  const cols = Math.ceil(w / ASCII_CELL_W) + 1;
  const rows = Math.ceil(h / ASCII_CELL_H) + 1;
  const total = cols * rows;
  if (total !== asciiBgState.chars.length) {
    const chars = new Array(total);
    const seeds = new Float32Array(total);
    for (let i = 0; i < total; i++) {
      chars[i] = ASCII_GLYPHS[(Math.random() * ASCII_GLYPHS.length) | 0];
      seeds[i] = Math.random() * Math.PI * 2;
    }
    asciiBgState.chars = chars;
    asciiBgState.seeds = seeds;
  }
  asciiBgState.crestY = new Float32Array(cols);
  const baseLift = new Float32Array(rows);
  const rDenom = Math.max(1, rows - 1);
  for (let r = 0; r < rows; r++) {
    const ny = r / rDenom;
    baseLift[r] = Math.pow(Math.max(0, (ny - 0.48) / 0.52), 1.85) * 0.85;
  }
  asciiBgState.baseLift = baseLift;
  asciiBgState.cols = cols;
  asciiBgState.rows = rows;
  return { w, h };
}

function stopAsciiMatrixLoopOnly() {
  if (asciiBgState.raf) {
    cancelAnimationFrame(asciiBgState.raf);
    asciiBgState.raf = 0;
  }
}

function resumeAsciiMatrixLoop() {
  if (
    !asciiBgState.palette ||
    asciiBgState.reducedMotion ||
    asciiBgState.paused ||
    !asciiBgState.windowFocused ||
    document.hidden ||
    asciiBgState.raf
  ) {
    return;
  }
  asciiBgState.lastFrameTs = 0;
  asciiBgState.raf = requestAnimationFrame(drawAsciiMatrixFrame);
}

function drawAsciiMatrixFrame(ts) {
  if (
    !asciiBgState.palette ||
    asciiBgState.paused ||
    !asciiBgState.windowFocused ||
    document.hidden
  ) {
    asciiBgState.raf = 0;
    return;
  }
  if (!asciiBgState.reducedMotion) {
    asciiBgState.raf = requestAnimationFrame(drawAsciiMatrixFrame);
  } else {
    asciiBgState.raf = 0;
  }
  if (ts - asciiBgState.lastFrameTs < ASCII_FRAME_MS) return;
  asciiBgState.lastFrameTs = ts;

  const canvas = el("conquest-ascii-canvas");
  if (!canvas || canvas.classList.contains("hidden")) return;
  const ctx = asciiBgState.ctx || canvas.getContext("2d", { alpha: false });
  if (!ctx) return;

  const w = canvas.width;
  const h = canvas.height;
  if (w < 100 || h < 100) return;

  const cols = asciiBgState.cols;
  const rows = asciiBgState.rows;
  const chars = asciiBgState.chars;
  const seeds = asciiBgState.seeds;
  const crestY = asciiBgState.crestY;
  const baseLift = asciiBgState.baseLift;
  const buckets = asciiBgState.buckets;
  const paletteKey = asciiBgState.palette === "crimson" ? "crimson" : "prism";
  const paletteColors = ASCII_PALETTE_BUCKETS[paletteKey];
  const t = ts * 0.001;

  // Flat solid obsidian base (glows are GPU CSS layers underneath/around canvas)
  ctx.fillStyle = paletteKey === "crimson" ? "#090609" : "#070910";
  ctx.fillRect(0, 0, w, h);

  // Subtle ambient character mutation (~1% cells per frame)
  const mutateCount = Math.max(8, (chars.length * 0.01) | 0);
  for (let m = 0; m < mutateCount; m++) {
    const idx = (Math.random() * chars.length) | 0;
    chars[idx] = ASCII_GLYPHS[(Math.random() * ASCII_GLYPHS.length) | 0];
  }

  for (let b = 0; b < 12; b++) buckets[b].length = 0;

  const cDenom = Math.max(1, cols - 1);
  const rDenom = Math.max(1, rows - 1);
  for (let c = 0; c < cols; c++) {
    const nx = c / cDenom;
    crestY[c] =
      0.74 +
      0.08 * Math.sin(nx * 6.4 + t * 0.72) +
      0.045 * Math.cos(nx * 11.2 - t * 0.54) +
      0.028 * Math.sin(nx * 18.0 + t * 1.15);
  }

  const mx = asciiBgState.mouseX * cols;
  const my = asciiBgState.mouseY * rows;
  const parallaxActive = document.body.classList.contains("bg-parallax-on");

  for (let r = 0; r < rows; r++) {
    const ny = r / rDenom;
    const bLift = baseLift[r];
    const rowOff = r * cols;
    const inMouseY = parallaxActive && Math.abs(r - my) < 16;
    const dyNorm = inMouseY ? (r - my) / 10 : 0;
    const dy2 = dyNorm * dyNorm;
    for (let c = 0; c < cols; c++) {
      const idx = rowOff + c;
      const d = (ny - crestY[c]) / 0.11;
      const crestEnergy = Math.abs(d) < 3 ? Math.exp(-d * d) * 0.92 : 0;
      const shimmer = 0.06 + 0.06 * Math.sin(c * 0.21 + r * 0.14 - t * 0.55 + seeds[idx]);
      let cursorLift = 0;
      if (inMouseY && Math.abs(c - mx) < 22) {
        const dxNorm = (c - mx) / 14;
        cursorLift = 0.28 * Math.exp(-(dxNorm * dxNorm + dy2));
      }
      const energy = bLift + crestEnergy + shimmer + cursorLift;
      const bucketIdx = energy >= 1 ? 11 : energy <= 0 ? 0 : (energy * 11.99) | 0;
      buckets[bucketIdx].push(idx);
    }
  }

  // Pass 2: draw grouped by bucket (only 12 fillStyle writes per frame instead of ~15,000)
  for (let b = 0; b < 12; b++) {
    const list = buckets[b];
    if (list.length === 0) continue;
    ctx.fillStyle = paletteColors[b];
    for (let i = 0; i < list.length; i++) {
      const idx = list[i];
      const r = (idx / cols) | 0;
      const c = idx - r * cols;
      ctx.fillText(chars[idx], c * ASCII_CELL_W, r * ASCII_CELL_H);
    }
  }
}

function startAsciiMatrixBg(palette = "prism") {
  const canvas = el("conquest-ascii-canvas");
  if (!canvas) return;
  const pal = palette === "crimson" ? "crimson" : "prism";
  asciiBgState.palette = pal;
  document.body.classList.add("bg-ascii-active");
  document.body.classList.toggle("bg-ascii-prism", pal === "prism");
  document.body.classList.toggle("bg-ascii-crimson", pal === "crimson");
  canvas.classList.remove("hidden");
  resizeAsciiMatrixGrid(canvas);
  if (!asciiBgState.boundResize) {
    asciiBgState.boundResize = true;
    window.addEventListener("resize", () => {
      if (asciiBgState.palette) {
        const c = el("conquest-ascii-canvas");
        if (c) resizeAsciiMatrixGrid(c);
      }
    });
    window.addEventListener("blur", () => {
      asciiBgState.windowFocused = false;
      stopAsciiMatrixLoopOnly();
      stopExternalSpotifyPolling();
    });
    window.addEventListener("focus", () => {
      asciiBgState.windowFocused = true;
      resumeAsciiMatrixLoop();
      startExternalSpotifyPolling();
      if (state.activeView === "instance-detail" && state.detailTab === "console") {
        refreshInstanceConsoleFromBackend().then(renderConsole).catch(() => {});
      }
    });
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        stopAsciiMatrixLoopOnly();
        stopExternalSpotifyPolling();
      } else {
        resumeAsciiMatrixLoop();
        startExternalSpotifyPolling();
      }
    });
    window.addEventListener(
      "pointermove",
      (ev) => {
        if (!asciiBgState.palette || asciiBgState.paused || !asciiBgState.windowFocused) return;
        asciiBgState.mouseX = Math.max(0, Math.min(1, ev.clientX / Math.max(1, window.innerWidth)));
        asciiBgState.mouseY = Math.max(0, Math.min(1, ev.clientY / Math.max(1, window.innerHeight)));
      },
      { passive: true }
    );
  }
  asciiBgState.lastFrameTs = 0;
  if (asciiBgState.reducedMotion) {
    drawAsciiMatrixFrame(performance.now());
  } else if (!asciiBgState.raf) {
    asciiBgState.raf = requestAnimationFrame(drawAsciiMatrixFrame);
  }
}

function stopAsciiMatrixBg() {
  asciiBgState.palette = null;
  document.body.classList.remove("bg-ascii-active", "bg-ascii-prism", "bg-ascii-crimson");
  if (asciiBgState.raf) {
    cancelAnimationFrame(asciiBgState.raf);
    asciiBgState.raf = 0;
  }
  el("conquest-ascii-canvas")?.classList.add("hidden");
}

function syncPresetBgCards(activeKey) {
  for (const btn of document.querySelectorAll("#bg-presets-grid [data-bg-preset]")) {
    btn.classList.toggle("active", (btn.getAttribute("data-bg-preset") || "") === (activeKey || ""));
  }
}

function applyBuiltInPresetBackground(presetKey) {
  const spec = BUILTIN_BG_PRESETS[presetKey];
  if (!spec) {
    stopAsciiMatrixBg();
    applyCustomBackgroundMedia(null);
    syncPresetBgCards("");
    return;
  }
  const mediaEl = el("conquest-bg-media");
  if (!mediaEl) return;
  if (state.customBgBlobUrl && state.customBgBlobUrl.startsWith("blob:")) {
    try { URL.revokeObjectURL(state.customBgBlobUrl); } catch {}
  }

  if (spec.kind === "ascii") {
    state.customBgBlobUrl = null;
    mediaEl.classList.add("hidden");
    mediaEl.classList.remove("is-upscaled-smooth");
    mediaEl.removeAttribute("src");
    state.customBgInfo = {
      fileName: presetKey,
      isGif: false,
      isAscii: true,
      palette: spec.palette,
      sizeBytes: 0,
      naturalWidth: 0,
      naturalHeight: 0,
      presetTitle: spec.title,
      qualityNote: "Live Obsidian Prism ASCII wave canvas",
    };
    startAsciiMatrixBg(spec.palette);
    document.body.classList.add("has-custom-bg");
    syncPresetBgCards(presetKey);
    updateCustomBgPreviewCard();
    return;
  }

  stopAsciiMatrixBg();
  state.customBgBlobUrl = spec.src;
  state.customBgInfo = {
    fileName: presetKey,
    isGif: spec.isGif,
    sizeBytes: 0,
    naturalWidth: 0,
    naturalHeight: 0,
    presetTitle: spec.title,
    qualityNote: spec.isGif ? "Built in animated GIF" : "Built in Conquest preset",
  };
  mediaEl.onload = () => {
    if (state.customBgInfo) {
      state.customBgInfo.naturalWidth = mediaEl.naturalWidth || 0;
      state.customBgInfo.naturalHeight = mediaEl.naturalHeight || 0;
    }
    mediaEl.classList.toggle(
      "is-upscaled-smooth",
      mediaEl.naturalWidth > 0 && (mediaEl.naturalWidth < 720 || mediaEl.naturalHeight < 480)
    );
    updateCustomBgPreviewCard();
  };
  mediaEl.classList.remove("hidden");
  mediaEl.src = spec.src;
  document.body.classList.add("has-custom-bg");
  syncPresetBgCards(presetKey);
  updateCustomBgPreviewCard();
}

function updateCustomBgPreviewCard() {
  const img = el("set-bg-preview-img");
  const clearBtn = el("set-bg-clear-btn");
  const titleEl = el("set-bg-meta-title");
  const subEl = el("set-bg-meta-sub");
  if (!titleEl || !subEl) return;
  const info = state.customBgInfo;
  if (info && info.isAscii) {
    if (img) {
      img.removeAttribute("src");
      img.classList.add("hidden");
    }
    clearBtn?.classList.remove("hidden");
    titleEl.textContent = info.presetTitle || "ASCII Prism";
    subEl.textContent = info.qualityNote || "Live animated ASCII wave backdrop";
    syncPresetBgCards(info.fileName);
  } else if (info && state.customBgBlobUrl) {
    if (img) {
      img.src = state.customBgBlobUrl;
      img.classList.remove("hidden");
    }
    clearBtn?.classList.remove("hidden");
    titleEl.textContent =
      info.presetTitle || (info.isGif ? "Animated GIF Wallpaper" : "Custom Image Wallpaper");
    const dims = info.naturalWidth && info.naturalHeight ? `${info.naturalWidth} × ${info.naturalHeight}` : "";
    const parts = [dims, info.sizeBytes ? formatBytes(info.sizeBytes) : "", info.qualityNote || ""].filter(Boolean);
    subEl.textContent = parts.join(" · ") || "Active custom backdrop";
    syncPresetBgCards(info.fileName?.startsWith("preset:") ? info.fileName : "__custom__");
  } else {
    if (img) {
      img.removeAttribute("src");
      img.classList.add("hidden");
    }
    clearBtn?.classList.add("hidden");
    titleEl.textContent = "Default Obsidian Grid";
    subEl.textContent = "Supports PNG, JPG, WebP, animated GIF and live ASCII matrix";
    syncPresetBgCards("");
  }
}

async function applyCustomBackgroundMedia(payload) {
  const mediaEl = el("conquest-bg-media");
  if (!mediaEl) return;
  stopAsciiMatrixBg();

  if (state.customBgBlobUrl && state.customBgBlobUrl.startsWith("blob:")) {
    try { URL.revokeObjectURL(state.customBgBlobUrl); } catch {}
  }
  state.customBgBlobUrl = null;

  if (!payload || !payload.dataUrl) {
    state.customBgInfo = null;
    mediaEl.classList.add("hidden");
    mediaEl.classList.remove("is-upscaled-smooth");
    mediaEl.removeAttribute("src");
    document.body.classList.remove("has-custom-bg");
    updateCustomBgPreviewCard();
    return;
  }

  let objectUrl = payload.dataUrl;
  try {
    const blob = await (await fetch(payload.dataUrl)).blob();
    objectUrl = URL.createObjectURL(blob);
  } catch {}

  const info = {
    fileName: payload.fileName || "active_bg",
    mime: payload.mime || "image/png",
    isGif: Boolean(payload.isGif),
    sizeBytes: payload.sizeBytes || 0,
    naturalWidth: 0,
    naturalHeight: 0,
    qualityNote: payload.isGif ? "Animated GIF" : "",
  };

  if (info.isGif) {
    state.customBgBlobUrl = objectUrl;
    state.customBgInfo = info;
    mediaEl.classList.remove("hidden", "is-upscaled-smooth");
    mediaEl.onload = () => {
      info.naturalWidth = mediaEl.naturalWidth || 0;
      info.naturalHeight = mediaEl.naturalHeight || 0;
      if (info.naturalWidth > 0 && (info.naturalWidth < 640 || info.naturalHeight < 360)) {
        mediaEl.classList.add("is-upscaled-smooth");
        info.qualityNote = "Animated GIF · Smooth upscale";
      }
      updateCustomBgPreviewCard();
    };
    mediaEl.src = objectUrl;
    document.body.classList.add("has-custom-bg");
    updateCustomBgPreviewCard();
    return;
  }

  // Static image: inspect native dimensions, smoothly downscale oversized >2560px images with high-quality filter,
  // and enable soft upscale smoothing for tiny images so every image looks sharp and balanced
  const probe = new Image();
  probe.decoding = "async";
  probe.onload = () => {
    const nw = probe.naturalWidth || 0;
    const nh = probe.naturalHeight || 0;
    info.naturalWidth = nw;
    info.naturalHeight = nh;

    const MAX_W = 2560;
    const MAX_H = 1440;
    const isTiny = nw > 0 && (nw < 720 || nh < 480);
    const isGiant = nw > MAX_W || nh > MAX_H;

    const finalize = (finalUrl) => {
      state.customBgBlobUrl = finalUrl;
      state.customBgInfo = info;
      mediaEl.onload = null;
      mediaEl.classList.remove("hidden");
      mediaEl.classList.toggle("is-upscaled-smooth", isTiny);
      mediaEl.src = finalUrl;
      document.body.classList.add("has-custom-bg");
      updateCustomBgPreviewCard();
    };

    if (isGiant) {
      try {
        const scale = Math.min(MAX_W / nw, MAX_H / nh);
        const cw = Math.max(1, Math.round(nw * scale));
        const ch = Math.max(1, Math.round(nh * scale));
        const canvas = document.createElement("canvas");
        canvas.width = cw;
        canvas.height = ch;
        const ctx = canvas.getContext("2d");
        ctx.imageSmoothingEnabled = true;
        ctx.imageSmoothingQuality = "high";
        ctx.drawImage(probe, 0, 0, cw, ch);
        canvas.toBlob(
          (scaledBlob) => {
            if (scaledBlob) {
              try { URL.revokeObjectURL(objectUrl); } catch {}
              info.qualityNote = `Optimized to ${cw} × ${ch}`;
              finalize(URL.createObjectURL(scaledBlob));
            } else {
              finalize(objectUrl);
            }
          },
          "image/webp",
          0.92
        );
        return;
      } catch {}
    }
    if (isTiny) info.qualityNote = "Auto smooth upscale";
    finalize(objectUrl);
  };
  probe.onerror = () => {
    state.customBgBlobUrl = objectUrl;
    state.customBgInfo = info;
    mediaEl.classList.remove("hidden");
    mediaEl.src = objectUrl;
    document.body.classList.add("has-custom-bg");
    updateCustomBgPreviewCard();
  };
  probe.src = objectUrl;
}

function initBgParallax() {
  if (window.__conquestBgParallaxInit) return;
  window.__conquestBgParallaxInit = true;
  if (window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches) return;

  let targetX = 0;
  let targetY = 0;
  let curX = 0;
  let curY = 0;
  let rafId = 0;

  const applyTransform = (x, y) => {
    const grid = el("conquest-grid-layer");
    const media = el("conquest-bg-media");
    const tx = x.toFixed(2);
    const ty = y.toFixed(2);
    if (grid) grid.style.transform = `translate3d(${tx}px, ${ty}px, 0)`;
    if (media && !media.classList.contains("hidden")) {
      media.style.transform = `translate3d(${tx}px, ${ty}px, 0) scale(1.04)`;
    }
  };

  const tick = () => {
    rafId = 0;
    if (!document.body.classList.contains("bg-parallax-on") || document.body.classList.contains("bg-paused")) {
      curX = 0;
      curY = 0;
      applyTransform(0, 0);
      return;
    }
    curX += (targetX - curX) * 0.085;
    curY += (targetY - curY) * 0.085;
    applyTransform(curX, curY);
    if (Math.abs(targetX - curX) > 0.08 || Math.abs(targetY - curY) > 0.08) {
      rafId = requestAnimationFrame(tick);
    }
  };

  window.addEventListener(
    "pointermove",
    (e) => {
      if (
        !document.body.classList.contains("bg-parallax-on") ||
        document.body.classList.contains("bg-paused") ||
        document.body.classList.contains("bg-ascii-active")
      ) {
        return;
      }
      const w = Math.max(1, window.innerWidth);
      const h = Math.max(1, window.innerHeight);
      const nx = (e.clientX / w - 0.5) * 2;
      const ny = (e.clientY / h - 0.5) * 2;
      const ampX = document.body.classList.contains("has-custom-bg") ? 20 : 12;
      const ampY = document.body.classList.contains("has-custom-bg") ? 14 : 8;
      targetX = -nx * ampX;
      targetY = -ny * ampY;
      if (!rafId) rafId = requestAnimationFrame(tick);
    },
    { passive: true }
  );

  window.addEventListener("pointerleave", () => {
    targetX = 0;
    targetY = 0;
    if (!rafId && document.body.classList.contains("bg-parallax-on")) {
      rafId = requestAnimationFrame(tick);
    }
  });
}

function playStartupIntro() {
  if (state.introPlayed) return;
  state.introPlayed = true;
  const overlay = el("conquest-intro-overlay");
  const triggerStagger = () => {
    const targets = [
      document.querySelector(".sidebar"),
      document.querySelector(".main-pane"),
      el("play-command-deck"),
    ].filter(Boolean);
    for (const node of targets) {
      node.classList.remove("conquest-stagger-in");
      void node.offsetWidth;
      node.classList.add("conquest-stagger-in");
    }
  };
  if (state.settings?.startupAnimationEnabled === false || !overlay) {
    overlay?.classList.add("hidden");
    return;
  }
  overlay.classList.remove("hidden", "conquest-intro-hidden");
  let dismissed = false;
  const dismiss = () => {
    if (dismissed) return;
    dismissed = true;
    overlay.classList.add("conquest-intro-hidden");
    triggerStagger();
    setTimeout(() => overlay.classList.add("hidden"), 340);
  };
  overlay.addEventListener("click", dismiss, { once: true });
  setTimeout(dismiss, 800);
}

function deterministicDefaultSkin(seed = "") {
  const s = String(seed || "Steve");
  let h = 0;
  for (let i = 0; i < s.length; i++) {
    h = (Math.imul(31, h) + s.charCodeAt(i)) | 0;
  }
  return DEFAULT_SKIN_SPECS[Math.abs(h) % DEFAULT_SKIN_SPECS.length];
}

// =========================================================
// Player Head Avatar Loader & Account Popover
// =========================================================

async function resolveAccountHead(acc) {
  if (!acc) return renderFallbackPlayerHead("Steve");
  const cached = state.headCache.get(acc.id);
  if (cached) return cached;

  const fallback = renderFallbackPlayerHead(acc.username);
  state.headCache.set(acc.id, fallback);

  try {
    const skinUrl = await invoke("get_account_skin_data_url", { accountId: acc.id });
    if (skinUrl) {
      const head = await extractPlayerHeadDataUrl(skinUrl, acc.username);
      state.headCache.set(acc.id, head);
      refreshAllAccountHeadImgs(acc.id, head);
      return head;
    }
    const defSpec = deterministicDefaultSkin(acc.uuid || acc.username);
    const defHead = await extractPlayerHeadDataUrl(defSpec.src, acc.username);
    state.headCache.set(acc.id, defHead);
    refreshAllAccountHeadImgs(acc.id, defHead);
    return defHead;
  } catch {
    // keep crisp deterministic fallback
  }
  return fallback;
}

function refreshAllAccountHeadImgs(accountId, headUrl) {
  const active = state.accounts.find((a) => a.active) || state.accounts[0];
  if (active && active.id === accountId && el("sidebar-account-head")) {
    el("sidebar-account-head").src = headUrl;
  }
  for (const img of document.querySelectorAll(`[data-acc-head="${accountId}"]`)) {
    img.src = headUrl;
  }
}

function renderAccountUI() {
  const preview = el("offline-preview-head");
  if (preview && !preview.getAttribute("src")) {
    preview.src = renderFallbackPlayerHead(el("offline-username-input")?.value || "Player");
  }
  const active = state.accounts.find((a) => a.active) || state.accounts[0] || null;

  if (active) {
    el("sidebar-account-name").textContent = active.username;
    el("sidebar-account-kind").textContent =
      active.kind === "msa" ? t(state.lang, "accountMsa") : t(state.lang, "accountOffline");
    el("sidebar-account-dot").classList.remove("hidden");
    const head = state.headCache.get(active.id) || renderFallbackPlayerHead(active.username);
    el("sidebar-account-head").src = head;
    resolveAccountHead(active);
  } else {
    el("sidebar-account-name").textContent = t(state.lang, "noAccount");
    el("sidebar-account-kind").textContent = t(state.lang, "clickToSignIn");
    el("sidebar-account-dot").classList.add("hidden");
    el("sidebar-account-head").src = renderFallbackPlayerHead("Conquest");
  }

  state.skinLobby?.setNametag?.(active?.username || "Player");
  if (el("wardrobe-account-sub")) {
    el("wardrobe-account-sub").textContent = active
      ? `${active.username} · ${active.kind === "msa" ? "Microsoft Account" : "Offline Account"}`
      : "Skins and Official Capes";
  }

  if (window.ConquestUX?.renderAccountSwitcherMenu) {
    window.ConquestUX.renderAccountSwitcherMenu(
      state.accounts,
      state.headCache,
      renderFallbackPlayerHead,
      resolveAccountHead
    );
  } else {
    const activeArea = el("popover-active-area");
    if (activeArea) {
      if (active) {
        const head = state.headCache.get(active.id) || renderFallbackPlayerHead(active.username);
        activeArea.innerHTML = `
          <div class="popover-active-row">
            <span class="head-wrap">
              <img class="player-head head-md" data-acc-head="${escapeHtml(active.id)}" src="${head}" alt="${escapeHtml(active.username)}" />
              <span class="status-dot-online"></span>
            </span>
            <div style="min-width: 0; flex: 1;">
              <strong style="display: block; font-size: 14.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">${escapeHtml(active.username)}</strong>
              <span style="font-size: 12px; color: var(--text-muted);">${escapeHtml(active.kind === "msa" ? t(state.lang, "accountMsa") : t(state.lang, "accountOffline"))}</span>
            </div>
          </div>`;
      } else {
        activeArea.innerHTML = `<div class="subtext" style="padding: 6px 8px;">${escapeHtml(t(state.lang, "noAccount"))}</div>`;
      }
    }
  }

  const manageList = el("manage-accounts-list");
  if (state.accounts.length === 0) {
    manageList.innerHTML = `<div class="subtext" style="text-align: center; padding: 24px 12px;">${escapeHtml(t(state.lang, "noAccount"))}</div>`;
  } else {
    manageList.innerHTML = state.accounts
      .map((acc) => {
        const head = state.headCache.get(acc.id) || renderFallbackPlayerHead(acc.username);
        resolveAccountHead(acc);
        const isMsa = acc.kind === "msa";
        const kindLabel = isMsa ? t(state.lang, "accountMsa") : t(state.lang, "accountOffline");
        const cleanUuid = String(acc.uuid || "");
        const shortUuid =
          cleanUuid.length > 14 ? `${cleanUuid.slice(0, 8)}···${cleanUuid.slice(-4)}` : cleanUuid;
        return `
          <div class="account-manage-row ${acc.active ? "is-active" : ""}">
            <div class="account-manage-left">
              <span class="head-wrap">
                <img class="player-head account-manage-head" data-acc-head="${escapeHtml(acc.id)}" src="${head}" alt="${escapeHtml(acc.username)}" />
                ${acc.active ? `<span class="status-dot-online"></span>` : ""}
              </span>
              <div class="account-manage-info">
                <div class="account-manage-name-row">
                  <strong class="account-manage-name">${escapeHtml(acc.username)}</strong>
                  ${acc.active ? `<span class="badge badge-emerald badge-pulse">Active</span>` : ""}
                </div>
                <div class="account-manage-meta">
                  <span class="badge ${isMsa ? "badge-crimson" : ""}" style="font-size: 10.5px; padding: 1px 7px;">${escapeHtml(kindLabel)}</span>
                  <span class="mono" title="${escapeHtml(cleanUuid)}">${escapeHtml(shortUuid)}</span>
                </div>
              </div>
            </div>
            <div class="actions-row" style="flex-shrink: 0;">
              ${!acc.active ? `<button type="button" class="btn btn-secondary btn-sm" data-switch-acc="${escapeHtml(acc.id)}">Switch</button>` : ""}
              <button type="button" class="btn btn-danger btn-icon" data-del-acc="${escapeHtml(acc.id)}" title="Remove Account" aria-label="Remove Account">
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
              </button>
            </div>
          </div>`;
      })
      .join("");
  }
}

// =========================================================
// Active & Failed Download Tasks (Strictly Bounded — Zero Silent Drops)
// =========================================================

function formatFriendlyDownloadError(rawErr) {
  const txt = String(rawErr || "Download interrupted").trim();
  const lower = txt.toLowerCase();
  if (
    lower.includes("error decoding response body") ||
    lower.includes("incomplete download") ||
    lower.includes("unexpected eof") ||
    lower.includes("connection reset") ||
    lower.includes("broken pipe") ||
    lower.includes("short range read")
  ) {
    return "Connection dropped mid-download. Click Retry to resume from saved progress.";
  }
  if (lower.includes("timed out") || lower.includes("timeout")) {
    return "Download timed out on slow connection. Click Retry to resume.";
  }
  return txt.length > 180 ? `${txt.slice(0, 177)}...` : txt;
}

function registerTaskRetry(taskId, label, retryFn) {
  if (!taskId) return;
  state.taskRetryActions.set(taskId, {
    label: String(label || "Download"),
    retryFn: typeof retryFn === "function" ? retryFn : null,
  });
  while (state.taskRetryActions.size > 20) {
    const oldest = state.taskRetryActions.keys().next().value;
    if (!oldest || state.failedTasks.has(oldest) || state.activeTasks.has(oldest)) break;
    state.taskRetryActions.delete(oldest);
  }
}

function recordFailedTask(taskId, fallbackLabel, rawErr) {
  if (!taskId) return;
  const errStr = String(rawErr || "").trim();
  if (errStr.toLowerCase().includes("cancelled")) return;
  const prev = state.activeTasks.get(taskId);
  state.activeTasks.delete(taskId);
  const retryMeta = state.taskRetryActions.get(taskId);
  const existing = state.failedTasks.get(taskId);
  const bestRaw = errStr || existing?.rawError || "Download interrupted";
  state.failedTasks.set(taskId, {
    taskId,
    stage: retryMeta?.label || prev?.stage || existing?.stage || fallbackLabel || "Download failed",
    error: formatFriendlyDownloadError(bestRaw),
    rawError: bestRaw,
    percent: prev?.percent ?? existing?.percent ?? 0,
    canRetry: typeof retryMeta?.retryFn === "function",
    failedAt: Date.now(),
  });
  while (state.failedTasks.size > 6) {
    const oldest = state.failedTasks.keys().next().value;
    if (!oldest) break;
    state.failedTasks.delete(oldest);
    state.taskRetryActions.delete(oldest);
  }
  scheduleRenderActiveTasks();
}

function clearTaskOnSuccess(taskId) {
  if (!taskId) return;
  const changed =
    state.activeTasks.delete(taskId) |
    state.failedTasks.delete(taskId);
  state.taskRetryActions.delete(taskId);
  if (changed) renderActiveTasks();
}

function renderActiveTasks() {
  const box = el("sidebar-tasks-box");
  const triggerBtn = el("downloads-trigger-btn");
  const triggerDot = el("downloads-active-dot");
  const triggerLbl = el("downloads-trigger-label");
  const emptyNote = el("downloads-empty-note");
  if (!box) return;
  const tasks = Array.from(state.activeTasks.values());
  const failed = Array.from(state.failedTasks.values()).sort(
    (a, b) => (b.failedAt || 0) - (a.failedAt || 0)
  );
  if (tasks.length === 0 && failed.length === 0) {
    box.classList.add("hidden");
    box.innerHTML = "";
    emptyNote?.classList.remove("hidden");
    triggerBtn?.classList.remove("has-active", "has-error");
    triggerDot?.classList.add("hidden");
    if (triggerLbl) triggerLbl.textContent = "Downloads";
    return;
  }
  if (tasks.length > 0) {
    const avgPct = Math.round(
      tasks.reduce((acc, ev) => acc + Math.min(100, Math.max(0, Number(ev.percent || 0))), 0) / tasks.length
    );
    triggerBtn?.classList.add("has-active");
    triggerBtn?.classList.remove("has-error");
    triggerDot?.classList.remove("hidden");
    if (triggerLbl) {
      const base = tasks.length === 1 ? `${avgPct}%` : `${tasks.length} active · ${avgPct}%`;
      triggerLbl.textContent = failed.length > 0 ? `${base} · ${failed.length} failed` : base;
    }
  } else {
    triggerBtn?.classList.remove("has-active");
    triggerBtn?.classList.add("has-error");
    triggerDot?.classList.remove("hidden");
    if (triggerLbl) {
      triggerLbl.textContent = failed.length === 1 ? "1 failed" : `${failed.length} failed`;
    }
  }
  emptyNote?.classList.add("hidden");
  box.classList.remove("hidden");
  const activeHtml = tasks
    .map((ev) => {
      const pct = Math.min(100, Math.max(0, Number(ev.percent || 0))).toFixed(0);
      const fileTxt = ev.currentFile ? String(ev.currentFile) : `${pct}%`;
      return `
        <div class="progress-card">
          <div class="progress-head">
            <span class="progress-stage" title="${escapeHtml(ev.stage)}">${escapeHtml(ev.stage)}</span>
            <span class="mono" style="font-size: 11px; color: var(--text-muted); flex-shrink: 0;">${pct}%</span>
            <button type="button" class="btn-cancel-mini" style="flex-shrink: 0;" data-cancel-task="${escapeHtml(ev.taskId)}" title="${escapeHtml(tr("btnCancel", "Cancel"))}">✕</button>
          </div>
          <div class="progress-bar"><div class="progress-fill" style="width: ${pct}%"></div></div>
          <div class="progress-file mono" title="${escapeHtml(fileTxt)}">${escapeHtml(fileTxt)}</div>
        </div>`;
    })
    .join("");
  const failedHtml = failed
    .map((ev) => `
      <div class="progress-card progress-card-error">
        <div class="progress-head">
          <span class="progress-stage" title="${escapeHtml(ev.stage)}">${escapeHtml(ev.stage)}</span>
          <span class="progress-badge-error">Failed</span>
        </div>
        <div class="progress-error-msg" title="${escapeHtml(ev.rawError)}">${escapeHtml(ev.error)}</div>
        <div class="progress-error-actions">
          ${ev.canRetry ? `<button type="button" class="btn btn-primary btn-xs" data-retry-task="${escapeHtml(ev.taskId)}">Retry</button>` : ""}
          <button type="button" class="btn btn-ghost btn-xs" data-dismiss-failed-task="${escapeHtml(ev.taskId)}">Dismiss</button>
        </div>
      </div>`)
    .join("");
  box.innerHTML = activeHtml + failedHtml;
}

function clearActiveTask(taskId) {
  if (!taskId) return;
  if (state.activeTasks.delete(taskId)) {
    renderActiveTasks();
  }
}

async function syncEmbeddedBrowserBounds() {}
async function mountEmbeddedBrowser() {}
async function unmountEmbeddedBrowser() {}

async function openUrlInBrowser(url) {
  const target = String(url || "").trim();
  if (!target) return;
  try {
    await invoke("open_in_external_browser", {
      url: target,
      preferred: null,
      appMode: false,
    });
  } catch (err) {
    showToast(err, "err");
  }
}

// =========================================================
// Zero-RAM External Spotify Now Playing Hook & Titlebar Mini Player
// =========================================================

let spotifyPollTimer = null;

function isAnyGameRunningForSpotifyPoll() {
  return (
    (state.launchingIds && state.launchingIds.size > 0) ||
    Object.values(state.statuses || {}).some((st) => st === "preparing" || st === "running")
  );
}

function applySpotifyState(next) {
  if (!next || typeof next !== "object") return;
  state.spotify = {
    active: Boolean(next.active),
    visible: false,
    playing: Boolean(next.playing),
    track: String(next.track || ""),
    artist: String(next.artist || ""),
  };
  const s = state.spotify;
  const launchBtn = el("spotify-launch-btn");
  const miniBar = el("spotify-mini-bar");
  const trackEl = el("spotify-mini-track");
  const toggleBtn = el("spotify-mini-toggle-btn");
  const playIcon = el("spotify-icon-play");
  const pauseIcon = el("spotify-icon-pause");
  const playPauseBtn = el("spotify-mini-playpause");

  const showMini = s.active && state.settings?.spotifyEnabled !== false;
  launchBtn?.classList.toggle("hidden", showMini || state.settings?.spotifyEnabled === false);
  miniBar?.classList.toggle("hidden", !showMini);
  miniBar?.classList.toggle("is-playing", s.playing);

  const label = s.track
    ? s.artist
      ? `${s.track} · ${s.artist}`
      : s.track
    : s.playing
    ? "Playing Spotify"
    : "Spotify Paused";

  if (trackEl) trackEl.textContent = label;
  if (toggleBtn) toggleBtn.title = `Open Spotify · ${label}`;

  playIcon?.classList.toggle("hidden", s.playing);
  pauseIcon?.classList.toggle("hidden", !s.playing);
  if (playPauseBtn) {
    playPauseBtn.title = s.playing ? "Pause" : "Play";
    playPauseBtn.setAttribute("aria-label", s.playing ? "Pause" : "Play");
  }
}

async function pollExternalSpotifyOnce() {
  if (state.settings?.spotifyEnabled === false) {
    applySpotifyState({ active: false, visible: false, playing: false, track: "", artist: "" });
    return;
  }
  try {
    const snap = await invoke("get_spotify_state");
    if (snap) applySpotifyState(snap);
  } catch {}
}

function stopExternalSpotifyPolling() {
  if (spotifyPollTimer) {
    clearInterval(spotifyPollTimer);
    spotifyPollTimer = null;
  }
}

function startExternalSpotifyPolling() {
  stopExternalSpotifyPolling();
  if (
    state.settings?.spotifyEnabled === false ||
    document.hidden ||
    !asciiBgState.windowFocused ||
    isAnyGameRunningForSpotifyPoll()
  ) {
    return;
  }
  pollExternalSpotifyOnce();
  spotifyPollTimer = setInterval(() => {
    if (document.hidden || !asciiBgState.windowFocused || isAnyGameRunningForSpotifyPoll()) {
      stopExternalSpotifyPolling();
      return;
    }
    pollExternalSpotifyOnce();
  }, 2500);
}

async function syncSpotifyBounds() {}

async function openSpotifyDrawer() {
  if (state.settings?.spotifyEnabled === false) {
    showToast("Enable Spotify Music in Settings first", "err");
    return;
  }
  try {
    const target = await invoke("open_spotify_external");
    showToast(`Opened ${target}`, "ok");
    setTimeout(() => pollExternalSpotifyOnce(), 1500);
  } catch (err) {
    showToast(err, "err");
  }
}

async function hideSpotifyDrawer() {}

async function powerOffSpotify() {}

async function sendSpotifyControl(action) {
  if (!state.spotify?.active) {
    await openSpotifyDrawer();
    return;
  }
  try {
    const snap = await invoke("spotify_control", { action });
    if (snap) applySpotifyState(snap);
  } catch (err) {
    showToast(err, "err");
  }
}

// =========================================================
// Sidebar Recent Profiles, Right-Click Context Menu & View Routing
// =========================================================

function closeInstanceContextMenu() {
  state.contextMenuInstId = null;
  const menu = el("conquest-context-menu");
  if (menu) {
    menu.classList.add("hidden");
    menu.innerHTML = "";
  }
}

function openInstanceContextMenu(instId, clientX, clientY) {
  const inst = state.instances.find((i) => i.id === instId);
  const menu = el("conquest-context-menu");
  if (!inst || !menu) return;

  state.contextMenuInstId = inst.id;
  const st = state.statuses[inst.id] || "idle";
  const isBusy = st === "running" || st === "preparing";
  const showQuickPlay = state.settings?.quickPlayEnabled !== false && Boolean(inst.quickPlayServer);

  const ctxSvg = {
    play: `<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="6,4 20,12 6,20"/></svg>`,
    stop: `<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><rect x="5" y="5" width="14" height="14" rx="2.5"/></svg>`,
    pin: `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/></svg>`,
    settings: `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.6a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9c.26.6.85 1 1.51 1H21a2 2 0 0 1 0 4h-.09c-.66 0-1.25.4-1.51 1z"/></svg>`,
    folder: `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>`,
    duplicate: `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>`,
    export: `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/></svg>`,
    del: `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>`,
  };

  menu.innerHTML = `
    <div class="conquest-context-header">${escapeHtml(inst.name)}</div>
    <button type="button" class="conquest-context-item" data-ctx-action="play">
      <span class="conquest-context-icon">${isBusy ? ctxSvg.stop : ctxSvg.play}</span>
      <span>${escapeHtml(isBusy ? tr("btnStop", "Stop") : tr("ctxPlay", "Play"))}</span>
    </button>
    <button type="button" class="conquest-context-item" data-ctx-action="pin">
      <span class="conquest-context-icon">${ctxSvg.pin}</span>
      <span>${escapeHtml(inst.pinned ? tr("ctxUnpin", "Unpin") : tr("ctxPin", "Pin"))}</span>
    </button>
    <div class="conquest-context-divider"></div>
    <button type="button" class="conquest-context-item" data-ctx-action="settings">
      <span class="conquest-context-icon">${ctxSvg.settings}</span>
      <span>${escapeHtml(tr("ctxSettings", "Settings"))}</span>
    </button>
    <button type="button" class="conquest-context-item" data-ctx-action="folder">
      <span class="conquest-context-icon">${ctxSvg.folder}</span>
      <span>${escapeHtml(tr("ctxOpenFolder", "Open Folder"))}</span>
    </button>
    <button type="button" class="conquest-context-item" data-ctx-action="duplicate">
      <span class="conquest-context-icon">${ctxSvg.duplicate}</span>
      <span>${escapeHtml(tr("ctxDuplicate", "Duplicate"))}</span>
    </button>
    <button type="button" class="conquest-context-item" data-ctx-action="export">
      <span class="conquest-context-icon">${ctxSvg.export}</span>
      <span>${escapeHtml(tr("ctxExport", "Export"))}</span>
    </button>
    <div class="conquest-context-divider"></div>
    <button type="button" class="conquest-context-item conquest-context-danger" data-ctx-action="delete">
      <span class="conquest-context-icon">${ctxSvg.del}</span>
      <span>${escapeHtml(tr("ctxDelete", "Delete"))}</span>
    </button>`;

  menu.classList.remove("hidden");
  menu.style.left = `${clientX}px`;
  menu.style.top = `${clientY}px`;
  const rect = menu.getBoundingClientRect();
  const maxX = Math.max(8, window.innerWidth - rect.width - 10);
  const maxY = Math.max(8, window.innerHeight - rect.height - 10);
  menu.style.left = `${Math.min(clientX, maxX)}px`;
  menu.style.top = `${Math.min(clientY, maxY)}px`;
}

function renderSidebarRecents() {
  const list = el("sidebar-recent-list");
  if (!list) return;
  if (state.instances.length === 0) {
    list.innerHTML = `<div class="subtext" style="font-size: 12.5px; padding: 6px 8px;">${escapeHtml(t(state.lang, "noRecentProfiles"))}</div>`;
    return;
  }
  const sorted = [...state.instances].sort((a, b) => Number(Boolean(b.pinned)) - Number(Boolean(a.pinned)));
  list.innerHTML = sorted
    .slice(0, 14)
    .map((inst) => {
      const isActive = state.activeView === "instance-detail" && state.selectedInstanceId === inst.id;
      const st = state.statuses[inst.id] || "idle";
      return `
        <div class="recent-row ${isActive ? "active" : ""} ${inst.pinned ? "is-pinned" : ""}" data-recent-open="${escapeHtml(inst.id)}" title="${escapeHtml(inst.name)} (${escapeHtml(inst.mcVersion)} · ${escapeHtml(inst.loader)})">
          <img class="recent-icon" src="${resolveInstanceIconSrc(inst.icon)}" alt="" />
          <div class="recent-meta">
            <strong>${inst.pinned ? '<span class="recent-pin-badge pin-badge" title="Pinned">📌</span> ' : ""}${escapeHtml(inst.name)}</strong>
            <span>${escapeHtml(inst.mcVersion)} · ${escapeHtml(inst.loader)}</span>
          </div>
          <button type="button" class="recent-play-dot" data-quick-play="${escapeHtml(inst.id)}" title="${st === "running" ? "Running" : "Play"}">${st === "running" ? "■" : "▶"}</button>
        </div>`;
    })
    .join("");
}

function setView(viewName) {
  if (viewName === "browser") viewName = "play";
  state.activeView = viewName;
  el("main-pane")?.classList.toggle("skins-active", viewName === "skins");
  for (const sec of ["view-play", "view-profiles", "view-instance-detail", "view-modhub", "view-project-detail", "view-skins", "view-friends"]) {
    el(sec)?.classList.toggle("hidden", sec !== `view-${viewName}`);
  }
  for (const btn of document.querySelectorAll(".nav-item[data-view]")) {
    btn.classList.toggle("active", btn.getAttribute("data-view") === viewName);
  }
  if (viewName !== "skins" && state.skinViewer) {
    disposeSkinViewer();
  }
  syncSkinViewerPauseState();
  renderSidebarRecents();
  if (viewName === "play") renderCommandDeck();
  if (viewName === "profiles") renderProfilesLibrary();
  if (viewName === "modhub") {
    ensureModHubInitialized();
  }
  if (viewName === "skins") initOrRefreshSkinStudio();
  if (viewName === "friends") refreshFriendsView();
}

// =========================================================
// Conquest Command Deck (#view-play — Greeting, Cockpit, Playtime & News Feed)
// =========================================================

function switchPlayShelfTab() {
  // Legacy no-op preserved for compatibility
}

function getTimeOfDayGreeting(username) {
  const hr = new Date().getHours();
  let titleKey = "greetNight";
  let promptKey = "greetPromptNight";
  if (hr >= 5 && hr < 11) {
    titleKey = "greetMorning";
    promptKey = "greetPromptMorning";
  } else if (hr >= 11 && hr < 14) {
    titleKey = "greetNoon";
    promptKey = "greetPromptNoon";
  } else if (hr >= 14 && hr < 18) {
    titleKey = "greetAfternoon";
    promptKey = "greetPromptAfternoon";
  } else if (hr >= 18 && hr < 22) {
    titleKey = "greetEvening";
    promptKey = "greetPromptEvening";
  }
  return {
    title: tr(titleKey, `Welcome back, ${username}`, { name: username }),
    prompt: tr(promptKey, "What are we playing today?"),
  };
}

function renderPlayGreetingBar() {
  const bar = el("play-greeting-bar");
  if (!bar) return;
  const active = state.accounts.find((a) => a.active) || state.accounts[0] || null;
  const username = active?.username || (state.lang === "vi" ? "Chiến Binh" : "Adventurer");
  const headUrl = active
    ? state.headCache.get(active.id) || renderFallbackPlayerHead(active.username)
    : "assets/server-icon.png";
  if (active) resolveAccountHead(active);
  const { title, prompt } = getTimeOfDayGreeting(username);
  let clockText = "";
  try {
    clockText = new Intl.DateTimeFormat(state.lang || "en", {
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
    }).format(new Date());
  } catch {
    clockText = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  }

  bar.innerHTML = `
    <div class="play-greeting-id">
      <img class="play-greeting-head" ${active ? `data-acc-head="${escapeHtml(active.id)}"` : ""} src="${headUrl}" alt="${escapeHtml(username)}" />
      <div class="play-greeting-copy">
        <div class="play-greeting-top">
          <h2 class="play-greeting-title">${escapeHtml(title)}</h2>
          <span class="play-greeting-clock">${escapeHtml(clockText)}</span>
        </div>
        <p class="play-greeting-sub">${escapeHtml(prompt)}</p>
      </div>
    </div>
    <div class="play-greeting-actions">
      <button type="button" id="qa-new-profile-btn" class="btn btn-primary btn-sm">+ ${escapeHtml(tr("qaNewProfile", "New Profile"))}</button>
      <button type="button" id="qa-import-pack-btn" class="btn btn-secondary btn-sm">${escapeHtml(tr("qaImportPack", "Import Modpack"))}</button>
      <button type="button" id="qa-workshop-btn" class="btn btn-secondary btn-sm">${escapeHtml(tr("qaWorkshop", "Workshop"))}</button>
    </div>`;
}

function renderPlayWorldsStrip() {
  const box = el("play-recent-worlds");
  if (!box) return;
  const inst = getCommandDeckInstance();
  if (!inst) {
    box.innerHTML = `<div class="subtext">${escapeHtml(tr("playRecentWorldsEmpty", "No saved worlds in this profile yet"))}</div>`;
    return;
  }
  const worlds = state.commandDeckWorlds[inst.id];
  if (!Array.isArray(worlds)) {
    box.innerHTML = `<div class="subtext">Loading worlds...</div>`;
    return;
  }
  if (worlds.length === 0) {
    box.innerHTML = `<div class="subtext">${escapeHtml(tr("playRecentWorldsEmpty", "No saved worlds in this profile yet"))}</div>`;
    return;
  }
  box.innerHTML = worlds
    .slice(0, 4)
    .map((w) => {
      const iconSrc = w.iconDataUrl || resolveInstanceIconSrc(inst.icon);
      const subtitle = [w.gameMode || "Survival", formatBytes(w.sizeBytes || 0)].filter(Boolean).join(" · ");
      return `
        <button type="button" class="play-world-chip" data-quick-launch-world="${escapeHtml(inst.id)}|${escapeHtml(w.folderName)}" title="${escapeHtml(tr("playLaunchWorld", "Enter World"))}: ${escapeHtml(w.displayName)}">
          <img src="${escapeHtml(iconSrc)}" alt="" />
          <div class="play-world-chip-meta">
            <strong>${escapeHtml(w.displayName || w.folderName)}</strong>
            <span>${escapeHtml(subtitle)}</span>
          </div>
          <span class="badge badge-emerald" style="flex-shrink: 0;">▶</span>
        </button>`;
    })
    .join("");
}

function getCommandDeckInstance() {
  if (state.instances.length === 0) return null;
  if (state.commandProfileId) {
    const found = state.instances.find((i) => i.id === state.commandProfileId);
    if (found) return found;
  }
  const pinned = state.instances.find((i) => i.pinned);
  const chosen = pinned || state.instances[0];
  state.commandProfileId = chosen.id;
  return chosen;
}

async function hydrateInstanceCounts(instId) {
  if (!instId) return;
  const st = state.statuses[instId] || "idle";
  if (st === "preparing" || st === "running" || state.launchingIds.has(instId)) return;
  invoke("warm_instance_launch_cache", { instanceId: instId }).catch(() => {});
  const cached = state.instanceCounts[instId];
  if (cached && Date.now() - cached.fetchedAt < 120000) return;
  state.instanceCounts[instId] = {
    mods: cached?.mods ?? "…",
    worlds: cached?.worlds ?? "…",
    fetchedAt: Date.now(),
  };
  try {
    const [countsRes, worldsRes] = await Promise.allSettled([
      invoke("get_instance_quick_counts", { instanceId: instId }),
      invoke("list_instance_worlds", { instanceId: instId, includeSize: false }),
    ]);
    const worldsArr = worldsRes.status === "fulfilled" && Array.isArray(worldsRes.value) ? worldsRes.value : [];
    state.commandDeckWorlds[instId] = worldsArr;
    const quick = countsRes.status === "fulfilled" && countsRes.value ? countsRes.value : null;
    state.instanceCounts[instId] = {
      mods: quick ? quick.modCount : 0,
      worlds: quick ? quick.worldCount : worldsArr.length,
      fetchedAt: Date.now(),
    };
    if (state.activeView === "play" && state.commandProfileId === instId) {
      renderCommandDeckHeroOnly();
      renderPlayWorldsStrip();
    }
  } catch {}
}

function formatLiveClock(ms) {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  const pad = (n) => String(n).padStart(2, "0");
  return `${pad(h)}:${pad(m)}:${pad(s)}`;
}

function renderDeckLiveLogLines(instId) {
  const logs = state.logsByInstance[instId] || [];
  if (logs.length === 0) {
    const st = state.statuses[instId] || "preparing";
    return `<div class="play-deck-log-line">${escapeHtml(
      st === "preparing" ? "Initializing runtime and game files..." : "Session active. Listening for live logs..."
    )}</div>`;
  }
  return logs
    .slice(-5)
    .map((ev) => {
      const txt = String(ev.line || ev.message || "").trim();
      const lower = txt.toLowerCase();
      const cls =
        ev.stream === "stderr" || lower.includes("error") || lower.includes("exception")
          ? "is-err"
          : lower.includes("warn")
          ? "is-warn"
          : "";
      return `<div class="play-deck-log-line ${cls}" title="${escapeHtml(txt)}">${escapeHtml(txt)}</div>`;
    })
    .join("");
}

function updateDeckLiveLogAndTimer() {
  if (state.activeView !== "play") return;
  const inst = getCommandDeckInstance();
  if (!inst) return;
  const timerEl = el("play-deck-timer-val");
  if (timerEl) {
    const started = state.sessionStartedAt[inst.id] || Date.now();
    timerEl.textContent = formatLiveClock(Date.now() - started);
  }
  const logEl = el("play-deck-live-log");
  if (logEl) {
    logEl.innerHTML = renderDeckLiveLogLines(inst.id);
    logEl.scrollTop = logEl.scrollHeight;
  }
}

setInterval(() => {
  if (state.activeView === "play" && el("play-deck-timer-val")) {
    const inst = getCommandDeckInstance();
    if (inst) {
      const st = state.statuses[inst.id] || "idle";
      if (st === "running" || st === "preparing") {
        const started = state.sessionStartedAt[inst.id] || Date.now();
        el("play-deck-timer-val").textContent = formatLiveClock(Date.now() - started);
      }
    }
  }
}, 1000);

let heroFlipTimer = null;
function triggerHeroEmeraldFlip(instId) {
  if (!state.sessionStartedAt[instId]) {
    state.sessionStartedAt[instId] = Date.now();
  }
  state.deckForceFront = false;
  if (state.activeView !== "play" || state.commandProfileId !== instId) return;
  state.deckEnergizingId = instId;
  renderCommandDeckHeroOnly();
  if (heroFlipTimer) clearTimeout(heroFlipTimer);
  heroFlipTimer = setTimeout(() => {
    state.deckEnergizingId = null;
    const flipper = document.querySelector("#play-command-deck .play-deck-flipper");
    if (flipper) {
      flipper.classList.remove("is-energizing");
      const st = state.statuses[instId] || "idle";
      if (st === "preparing" || st === "running") {
        flipper.classList.add("is-flipped");
      }
    }
  }, 460);
}

function renderCommandDeckHeroOnly(forceRebuild = false) {
  const deckEl = el("play-command-deck");
  if (!deckEl) return;

  const inst = getCommandDeckInstance();
  if (el("pt-profile-total")) {
    el("pt-profile-total").textContent = inst ? formatDuration(inst.playtimeSeconds) : "0m";
  }

  if (!inst) {
    deckEl.dataset.instId = "";
    deckEl.dataset.busy = "0";
    deckEl.innerHTML = `
      <div class="play-deck-face play-deck-front" style="justify-content: center;">
        <div class="play-deck-hero" style="display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 16px;">
          <div style="display: flex; align-items: center; gap: 14px;">
            <img class="instance-icon" style="width: 60px; height: 60px;" src="assets/server-icon.png" alt="ConquestMC" />
            <div>
              <h2 style="margin: 0 0 4px;">${escapeHtml(tr("cmdNoProfileTitle", "Create Your First Minecraft Profile"))}</h2>
              <p class="subtext" style="margin: 0;">${escapeHtml(tr("cmdNoProfileDesc", "Launch Minecraft 26.3, Fabric, NeoForge or install a Modrinth or CurseForge modpack in one click."))}</p>
            </div>
          </div>
          <div class="play-deck-actions actions-row">
            <button type="button" id="cmd-new-profile-btn" class="btn btn-primary">${escapeHtml(tr("btnNewProfile", "New Profile"))}</button>
            <button type="button" id="cmd-browse-modpacks-btn" class="btn btn-secondary">${escapeHtml(tr("typeModpack", "Modpacks"))}</button>
          </div>
        </div>
      </div>`;
    return;
  }

  hydrateInstanceCounts(inst.id);
  const st = state.statuses[inst.id] || "idle";
  const isBusy = st === "running" || st === "preparing";
  if (isBusy && !state.sessionStartedAt[inst.id]) {
    state.sessionStartedAt[inst.id] = Date.now();
  }
  const counts = state.instanceCounts[inst.id] || { mods: "…", worlds: "…" };
  const s = state.settings || {};
  const useDedGpu = s.useDedicatedGpu !== false;
  const discreteGpu = (state.gpus || []).find((g) => g.kind === "discrete");
  const gpuLabel = useDedGpu
    ? discreteGpu?.name
      ? discreteGpu.name.replace(/NVIDIA GeForce |AMD Radeon /i, "")
      : tr("playDeckGpuDedicated", "Dedicated GPU")
    : tr("playDeckGpuAuto", "Auto GPU");
  const lastPlayedLabel = inst.lastPlayed ? formatDateShort(inst.lastPlayed) : tr("statusNeverPlayed", "Never played");

  const isHorizon = inst.engine === "horizon";
  const horizonUpdate = isHorizon && Boolean(state.horizonStatus?.updateAvailable);
  const horizonLabel =
    state.horizonStatus?.installedName ||
    state.horizonStatus?.installedTag ||
    "Not Installed";

  const isEnergizing = state.deckEnergizingId === inst.id;
  const showBack = isBusy && !state.deckForceFront && !isEnergizing;
  // Avoid rebuilding DOM (which causes flip/wave jitter on fast-launching Horizon!) when same profile stays busy
  if (
    !forceRebuild &&
    deckEl.dataset.instId === inst.id &&
    deckEl.dataset.busy === (isBusy ? "1" : "0") &&
    isBusy
  ) {
    const flipper = deckEl.querySelector(".play-deck-flipper");
    if (flipper) {
      flipper.classList.toggle("is-energizing", isEnergizing);
      flipper.classList.toggle("is-flipped", showBack);
      updateDeckLiveLogAndTimer();
      return;
    }
  }
  deckEl.dataset.instId = inst.id;
  deckEl.dataset.busy = isBusy ? "1" : "0";
  const elapsedStr = formatLiveClock(Date.now() - (state.sessionStartedAt[inst.id] || Date.now()));

  deckEl.innerHTML = `
    <div class="play-deck-flipper ${isEnergizing ? "is-energizing" : ""} ${showBack ? "is-flipped" : ""}">
      <div class="play-deck-face play-deck-front">
        <div class="play-deck-emerald-wave" aria-hidden="true"></div>
        ${
          window.ConquestUX?.renderProfilePanelsFrontHtml
            ? window.ConquestUX.renderProfilePanelsFrontHtml(inst, resolveInstanceIconSrc)
            : `<div class="tm-empty">${escapeHtml(inst.name)}</div>`
        }
      </div>

      <div class="play-deck-face play-deck-back">
        <div class="play-deck-back-head">
          <div class="play-deck-back-id">
            <img class="play-deck-back-icon" src="${resolveInstanceIconSrc(inst.icon)}" alt="${escapeHtml(inst.name)}" />
            <div style="min-width: 0;">
              <h2 class="play-deck-back-title">${escapeHtml(inst.name)}</h2>
              <span class="subtext" style="font-size: 11.5px;">${escapeHtml(inst.mcVersion)} · ${escapeHtml(isHorizon ? "Horizon Rust" : inst.loader)}</span>
            </div>
          </div>
          <div class="play-deck-session-timer" title="Active Session Time">
            <span class="play-deck-timer-dot"></span>
            <span id="play-deck-timer-val">${elapsedStr}</span>
          </div>
        </div>

        <div id="play-deck-live-log" class="play-deck-live-log">${renderDeckLiveLogLines(inst.id)}</div>

        <div class="play-deck-back-footer">
          <div class="play-deck-back-tools">
            <button type="button" class="btn btn-danger btn-sm" data-quick-play="${escapeHtml(inst.id)}">■ ${escapeHtml(tr("btnStop", "Stop"))}</button>
            <button type="button" class="btn btn-secondary btn-sm" data-open-inst-console="${escapeHtml(inst.id)}">${escapeHtml(tr("tabConsole", "Console"))}</button>
            <button type="button" class="btn btn-secondary btn-sm" data-open-inst-settings="${escapeHtml(inst.id)}">${escapeHtml(tr("ctxSettings", "Options"))}</button>
          </div>
          <button type="button" class="btn btn-ghost btn-sm" data-deck-flip-front="1">Overview</button>
        </div>
      </div>
    </div>`;
  window.ConquestUX?.bindProfilePanels?.();
}

const RAIL_SLOT_PITCH = 72; // 64px height + 8px gap
const RAIL_HOLD_MS = 1800;

function getRailViewportHeight() {
  const vp = el("play-rail-viewport");
  return vp && vp.clientHeight > 120 ? vp.clientHeight : 480;
}

function updateRailArcGeometry() {
  const listEl = el("play-profiles-strip");
  const upBtn = el("play-rail-up-btn");
  const downBtn = el("play-rail-down-btn");
  if (!listEl) return;
  const slots = Array.from(listEl.querySelectorAll(".play-rail-slot"));
  const viewportH = getRailViewportHeight();
  const totalH = slots.length > 0 ? slots.length * RAIL_SLOT_PITCH + 8 : 0;
  const maxScroll = Math.max(0, totalH - viewportH);
  state.railScrollY = Math.min(maxScroll, Math.max(0, state.railScrollY || 0));
  listEl.style.transform = `translate3d(0, ${-state.railScrollY}px, 0)`;

  const peakIdx = state.hoveredRailIdx;
  slots.forEach((slot, idx) => {
    if (peakIdx === null || peakIdx === undefined) {
      // Straight vertical line at rest (no curve until pointer enters!)
      slot.style.setProperty("--arc-x", "0px");
      slot.style.setProperty("--arc-scale", "1");
    } else {
      const dist = Math.abs(idx - peakIdx);
      let arcX = 0;
      let arcScale = 0.96;
      if (dist === 0) {
        arcX = 44;
        arcScale = 1.05;
      } else if (dist === 1) {
        arcX = 25;
        arcScale = 1.01;
      } else if (dist === 2) {
        arcX = 10;
        arcScale = 0.98;
      }
      slot.style.setProperty("--arc-x", `${arcX}px`);
      slot.style.setProperty("--arc-scale", arcScale.toFixed(3));
    }
  });

  if (upBtn) upBtn.classList.toggle("hidden", maxScroll <= 4 || state.railScrollY <= 2);
  if (downBtn) downBtn.classList.toggle("hidden", maxScroll <= 4 || state.railScrollY >= maxScroll - 2);
}

function scrollProfilesRailBy(deltaY) {
  state.railScrollY = (state.railScrollY || 0) + deltaY;
  updateRailArcGeometry();
}

function getRailHoldConfig() {
  const s = state.settings || {};
  return {
    enabled: s.railHoldEnabled !== false,
    ms: Math.min(3000, Math.max(400, Number(s.railHoldMs ?? 1800))),
  };
}

function formatRailPillLabel(isBusy, holdEnabled) {
  if (!holdEnabled) return "";
  return isBusy ? "■ Hold" : "▶ Hold";
}

function syncPlayProfilesRailStates() {
  const stripEl = el("play-profiles-strip");
  if (!stripEl) return;
  const { enabled: holdEnabled } = getRailHoldConfig();
  for (const node of stripEl.querySelectorAll(".play-rail-node[data-rail-inst]")) {
    const id = node.getAttribute("data-rail-inst");
    const st = state.statuses[id] || "idle";
    const isBusy = st === "running" || st === "preparing";
    node.classList.toggle("is-selected", id === state.commandProfileId);
    node.classList.toggle("is-running", isBusy);
    const pill = node.querySelector(".play-rail-play-pill");
    if (pill && !node.classList.contains("is-holding")) {
      pill.classList.toggle("hidden", !holdEnabled);
      pill.textContent = formatRailPillLabel(isBusy, holdEnabled);
    }
  }
}

function renderPlayProfilesRail() {
  const stripEl = el("play-profiles-strip");
  if (!stripEl) return;
  if (state.instances.length === 0) {
    stripEl.dataset.railKey = "";
    stripEl.innerHTML = "";
    updateRailArcGeometry();
    return;
  }
  const sorted = [...state.instances].sort((a, b) => Number(Boolean(b.pinned)) - Number(Boolean(a.pinned)));
  const { enabled: holdEnabled } = getRailHoldConfig();
  const railKey = sorted.map((i) => `${i.id}:${i.name}:${i.icon || ""}:${i.playtimeSeconds}`).join("|");
  // Keep live DOM intact while hovering/holding/launching so fast Horizon launches NEVER jitter!
  if (stripEl.dataset.railKey === railKey && stripEl.children.length === sorted.length) {
    syncPlayProfilesRailStates();
    updateRailArcGeometry();
    return;
  }
  stripEl.dataset.railKey = railKey;
  stripEl.innerHTML = sorted
    .map((inst, idx) => {
      const st = state.statuses[inst.id] || "idle";
      const isBusy = st === "running" || st === "preparing";
      const engLbl = inst.engine === "horizon" ? "Horizon Rust" : inst.loader;
      const isSelected = inst.id === state.commandProfileId;
      return `
        <div class="play-rail-slot" data-rail-idx="${idx}">
          <div class="play-rail-node ${isSelected ? "is-selected" : ""} ${isBusy ? "is-running" : ""}" data-rail-inst="${escapeHtml(inst.id)}" data-open-inst="${escapeHtml(inst.id)}" title="${escapeHtml(inst.name)}">
            <span class="play-rail-hold-fill" aria-hidden="true"></span>
            <span class="play-rail-dot" aria-hidden="true"></span>
            <span class="play-rail-icon-wrap">
              <img src="${resolveInstanceIconSrc(inst.icon)}" alt="${escapeHtml(inst.name)}" />
            </span>
            <div class="play-rail-drawer">
              <div class="play-rail-info">
                <strong class="play-rail-name" title="${escapeHtml(inst.name)}">${escapeHtml(inst.name)}</strong>
                <span class="play-rail-sub">${escapeHtml(inst.mcVersion)} · ${escapeHtml(engLbl)} · ${formatDuration(inst.playtimeSeconds)}</span>
              </div>
              <div class="play-rail-actions">
                <span class="play-rail-play-pill ${holdEnabled ? "" : "hidden"}">${formatRailPillLabel(isBusy, holdEnabled)}</span>
                <button type="button" class="play-rail-open-btn" data-rail-open-detail="${escapeHtml(inst.id)}" title="${escapeHtml(tr("cmdOpenProfile", "Open Profile"))}" aria-label="Open Profile">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/></svg>
                </button>
              </div>
            </div>
          </div>
        </div>`;
    })
    .join("");
  updateRailArcGeometry();
}

function updateCommandDeckStatuses() {
  if (state.activeView !== "play") return;
  if (!state.deckEnergizingId || state.deckEnergizingId !== state.commandProfileId) {
    renderCommandDeckHeroOnly();
  }
  syncPlayProfilesRailStates();
}

function renderRadialPlaytimeChart(pt) {
  const chartEl = el("home-playtime-chart");
  if (!chartEl || !pt || !Array.isArray(pt.daily) || pt.daily.length === 0) return;

  el("pt-total-badge").textContent = formatDuration(pt.totalSeconds7d);
  el("pt-avg").textContent = formatDuration(pt.averageSessionSeconds);
  el("pt-longest").textContent = formatDuration(pt.longestSessionSeconds);
  el("pt-days").textContent = t(state.lang, "daysOf7", { n: pt.daysPlayed7d });

  const fmt = new Intl.DateTimeFormat(state.lang, { weekday: "short" });
  const days = pt.daily.map((d) => {
    const dt = new Date(`${d.date}T12:00:00`);
    const lbl = Number.isNaN(dt.getTime()) ? d.date.slice(5) : fmt.format(dt);
    return { ...d, label: lbl };
  });

  const totalSec = days.reduce((acc, d) => acc + (d.seconds || 0), 0);
  const r = 58;
  const C = 2 * Math.PI * r;
  const supportsColorMix =
    typeof CSS !== "undefined" &&
    typeof CSS.supports === "function" &&
    CSS.supports("color", "color-mix(in srgb, #000 50%, #fff)");
  const ringPalette = supportsColorMix
    ? [
        "color-mix(in srgb, var(--accent) 48%, #94a3b8)",
        "color-mix(in srgb, var(--accent) 62%, #cbd5e1)",
        "color-mix(in srgb, var(--accent) 76%, #e2e8f0)",
        "color-mix(in srgb, var(--accent) 88%, #ffffff)",
        "var(--accent)",
        "var(--accent-hover)",
        "#22c55e",
      ]
    : [
        "#b66673",
        "#d66a70",
        "#dd5356",
        "#e04040",
        "var(--accent)",
        "var(--accent-hover)",
        "#22c55e",
      ];

  let segSvg = "";
  if (totalSec > 0) {
    const activeDays = days.filter((d) => d.seconds > 0);
    const gapLen = activeDays.length > 1 ? 5 : 0;
    const usable = Math.max(10, C - gapLen * activeDays.length);
    let offset = 0;
    days.forEach((d, idx) => {
      if (!d.seconds) return;
      const len = Math.max(8, (d.seconds / totalSec) * usable);
      const col = ringPalette[idx % ringPalette.length];
      segSvg += `<circle class="pt-donut-seg" data-pt-day-idx="${idx}" cx="80" cy="80" r="${r}" stroke="${col}" stroke-dasharray="${len.toFixed(2)} ${(C - len).toFixed(2)}" stroke-dashoffset="${(-offset).toFixed(2)}" />`;
      offset += len + gapLen;
    });
  } else {
    segSvg = `<circle class="pt-donut-track" cx="80" cy="80" r="${r}" stroke-dasharray="6 8" />`;
  }

  const totalLabel = formatDuration(pt.totalSeconds7d);
  const defaultSub = tr("last7Days", "Last 7 days");
  const legendHtml = days
    .map((d, idx) => {
      const col = d.seconds > 0 ? ringPalette[idx % ringPalette.length] : "#3f3f46";
      return `
        <div class="pt-legend-item ${d.seconds > 0 ? "" : "is-empty"}" data-pt-day-idx="${idx}" data-pt-val="${escapeHtml(formatDuration(d.seconds))}" data-pt-lbl="${escapeHtml(d.label)}">
          <span class="pt-legend-day">
            <span class="pt-legend-swatch" style="background: ${col};"></span>
            ${escapeHtml(d.label)}
          </span>
          <span class="pt-legend-val">${escapeHtml(d.seconds > 0 ? formatDuration(d.seconds) : "0m")}</span>
        </div>`;
    })
    .join("");

  chartEl.innerHTML = `
    <div class="pt-donut-wrap">
      <svg class="pt-donut-svg" viewBox="0 0 160 160" aria-label="Playtime breakdown">
        <circle class="pt-donut-track" cx="80" cy="80" r="${r}" />
        ${segSvg}
      </svg>
      <div class="pt-donut-center">
        <strong id="pt-donut-main">${escapeHtml(totalLabel)}</strong>
        <span id="pt-donut-sub">${escapeHtml(defaultSub)}</span>
      </div>
    </div>
    <div class="pt-radial-legend">${legendHtml}</div>`;

  const setFocusDay = (idx) => {
    const mainEl = el("pt-donut-main");
    const subEl = el("pt-donut-sub");
    if (!mainEl || !subEl) return;
    for (const n of chartEl.querySelectorAll("[data-pt-day-idx]")) {
      n.classList.toggle("is-active", idx !== null && Number(n.getAttribute("data-pt-day-idx")) === idx);
    }
    if (idx === null || !days[idx]) {
      mainEl.textContent = totalLabel;
      subEl.textContent = defaultSub;
    } else {
      const pct = totalSec > 0 ? Math.round((days[idx].seconds / totalSec) * 100) : 0;
      mainEl.textContent = formatDuration(days[idx].seconds);
      subEl.textContent = totalSec > 0 ? `${days[idx].label} · ${pct}%` : days[idx].label;
    }
  };
  for (const node of chartEl.querySelectorAll("[data-pt-day-idx]")) {
    const i = Number(node.getAttribute("data-pt-day-idx"));
    node.addEventListener("mouseenter", () => setFocusDay(i));
    node.addEventListener("mouseleave", () => setFocusDay(null));
  }
  window.ConquestUX?.enhancePlaytimeDonut?.(chartEl, days, ringPalette, formatDuration, totalSec, defaultSub);
  window.ConquestUX?.renderInsightsRow?.();
}

function renderCommandDeck() {
  renderPlayGreetingBar();
  renderCommandDeckHeroOnly();
  renderPlayWorldsStrip();
  renderPlayProfilesRail();
  renderRadialPlaytimeChart(state.playtime);
  window.ConquestUX?.renderInsightsRow?.();

  // Full-Width Minecraft Patch Notes Drill-Down Treemap (#152)
  const newsBox = el("home-news-list");
  if (newsBox) {
    if (window.ConquestUX?.renderPatchNotesTreemap) {
      window.ConquestUX.renderPatchNotesTreemap(newsBox, state.news);
    } else if (state.news.length === 0) {
      newsBox.innerHTML = `<div class="subtext">Loading Mojang patch notes...</div>`;
    }
  }
}

// =========================================================
// Profiles Library (3D Card Flip + Waving Heraldic Banner)
// =========================================================

function renderProfilesLibrary() {
  const filter = el("inst-search-input").value.trim().toLowerCase();
  const filtered = state.instances
    .filter(
      (i) =>
        i.name.toLowerCase().includes(filter) ||
        i.mcVersion.toLowerCase().includes(filter) ||
        i.loader.toLowerCase().includes(filter)
    )
    .sort((a, b) => Number(Boolean(b.pinned)) - Number(Boolean(a.pinned)));
  const grid = el("instances-grid");
  const empty = el("instances-empty");

  if (filtered.length === 0) {
    grid.innerHTML = "";
    empty.classList.remove("hidden");
    return;
  }
  empty.classList.add("hidden");

  grid.innerHTML = filtered
    .map((inst, idx) => {
      const status = state.statuses[inst.id] || "idle";
      const running = status === "running";
      const preparing = status === "preparing";
      const isHorizon = inst.engine === "horizon";
      const statusBadge = running
        ? `<span class="badge badge-emerald badge-pulse">${escapeHtml(t(state.lang, "statusRunning"))}</span>`
        : preparing
        ? `<span class="badge badge-amber badge-pulse">${escapeHtml(t(state.lang, "statusPreparing"))}</span>`
        : status === "crashed"
        ? `<span class="badge badge-crimson">${escapeHtml(t(state.lang, "statusCrashed"))}</span>`
        : isHorizon && state.horizonStatus?.updateAvailable
        ? `<span class="badge badge-crimson badge-pulse">Update</span>`
        : "";
      const lastPlayedText = inst.lastPlayed ? formatDateShort(inst.lastPlayed) : tr("statusNeverPlayed", "Never played");
      const engineStatVal = isHorizon ? `Horizon Rust ${inst.mcVersion}` : `${inst.loader} ${inst.mcVersion}`;

      return `
        <article class="conquest-flip-card instance-flip-card card-stagger ${inst.pinned ? "is-pinned" : ""}" style="--stagger: ${Math.min(idx, 10)};" data-inst-card="${escapeHtml(inst.id)}">
          <div class="conquest-flip-inner">
            <div class="conquest-flip-front card instance-card" data-open-inst="${escapeHtml(inst.id)}">
              <div class="instance-card-top">
                <div class="instance-card-head">
                  <img class="instance-icon" src="${resolveInstanceIconSrc(inst.icon)}" alt="" />
                  <div style="min-width: 0;">
                    <h3 class="instance-title" title="${escapeHtml(inst.name)}">${escapeHtml(inst.name)}</h3>
                    <div class="instance-meta">
                      <span class="badge badge-crimson">${escapeHtml(inst.mcVersion)}</span>
                      ${isHorizon ? `<span class="badge badge-horizon">Horizon Rust</span>` : renderLoaderBadgeHtml(inst.loader)}
                      ${statusBadge}
                    </div>
                  </div>
                </div>
                <div style="display: flex; align-items: center; gap: 6px; flex-shrink: 0;">
                  <button type="button" class="ux-bookmark-btn ${inst.pinned ? "is-pinned" : ""}" data-card-pin="${escapeHtml(inst.id)}" title="${inst.pinned ? "Unpin" : "Pin"}" aria-label="${inst.pinned ? "Unpin" : "Pin"}">
                    <span class="ux-bookmark-ring" aria-hidden="true"></span>
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="${inst.pinned ? "currentColor" : "none"}" stroke="currentColor" stroke-width="2"><path d="M19 21l-7-5-7 5V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"/></svg>
                  </button>
                  <button type="button" class="btn btn-ghost btn-sm conquest-flip-btn" data-flip-card title="${escapeHtml(tr("btnFlipCard", "Flip Card"))}">↻ ${escapeHtml(tr("flipBtnLabel", "Flip"))}</button>
                  <button type="button" class="btn ${running ? "btn-primary" : "btn-emerald"} btn-icon" data-card-play="${escapeHtml(inst.id)}" title="${running ? t(state.lang, "btnStop") : t(state.lang, "btnPlay")}">
                    ${running ? "■" : "▶"}
                  </button>
                </div>
              </div>
              <div style="display: flex; align-items: center; justify-content: space-between; gap: 8px; font-size: 12.5px; color: var(--text-dim); margin-top: auto; padding-top: 10px; border-top: 1px solid var(--border);">
                <div style="display: inline-flex; align-items: center; gap: 8px;">
                  ${inst.pinned ? `<span class="card-pin-chip" title="Pinned"><svg viewBox="0 0 24 24" fill="currentColor"><path d="M16 3l5 5-4 4 1 6-5-5-6 6-1-1 6-6-5-5 6 1 3-5z"/></svg>Pinned</span>` : ""}
                  <span>${formatDuration(inst.playtimeSeconds)}</span>
                </div>
                <span>${escapeHtml(lastPlayedText)}</span>
              </div>
            </div>

            <div class="conquest-flip-back card instance-card-back">
              <div class="conquest-flip-back-head">
                <strong style="white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">${escapeHtml(inst.name)}</strong>
                <button type="button" class="btn btn-ghost btn-sm conquest-flip-btn" data-flip-card title="${escapeHtml(tr("btnFlipBack", "Flip Back"))}">↺ ${escapeHtml(tr("flipBackLabel", "Front"))}</button>
              </div>
              <div class="conquest-flip-stats">
                <div class="conquest-flip-stat"><span>${escapeHtml(tr("playDeckTotalPlaytime", "Playtime"))}</span><strong>${formatDuration(inst.playtimeSeconds)}</strong></div>
                <div class="conquest-flip-stat"><span>${escapeHtml(tr("playDeckLastPlayed", "Last Played"))}</span><strong>${escapeHtml(lastPlayedText)}</strong></div>
                <div class="conquest-flip-stat"><span>Engine</span><strong>${escapeHtml(engineStatVal)}</strong></div>
                <div class="conquest-flip-stat"><span>${isHorizon ? "Runtime" : "RAM"}</span><strong class="mono">${isHorizon ? "Native Rust" : `${inst.ramMb} MB`}</strong></div>
              </div>
              <div class="conquest-flip-actions actions-row" style="margin-top: auto; padding-top: 4px; justify-content: space-between;">
                <button type="button" class="btn ${running ? "btn-primary" : "btn-emerald"} btn-sm" data-card-play="${escapeHtml(inst.id)}">${running ? "■" : "▶"} ${escapeHtml(running ? tr("btnStop", "Stop") : tr("btnPlay", "Play"))}</button>
                <div class="actions-row">
                  <button type="button" class="btn btn-secondary btn-sm" data-open-inst="${escapeHtml(inst.id)}">${escapeHtml(tr("cmdOpenProfile", "Open"))}</button>
                  <button type="button" class="btn btn-secondary btn-sm" data-open-inst-settings="${escapeHtml(inst.id)}">⚙</button>
                </div>
              </div>
            </div>
          </div>
        </article>`;
    })
    .join("");
}

function getSelectedInstance() {
  return state.instances.find((i) => i.id === state.selectedInstanceId) || null;
}

async function openInstanceDetail(id, initialTab = null) {
  if (state.selectedInstanceId !== id) {
    state.dpWorldTarget = "";
  }
  state.selectedInstanceId = id;
  const inst = getSelectedInstance();
  const isHorizon = inst?.engine === "horizon";
  if (initialTab) {
    state.detailTab = initialTab;
  } else if (isHorizon) {
    state.detailTab = "horizon";
  }
  if (isHorizon && ["mods", "shaderpacks", "datapacks"].includes(state.detailTab)) {
    state.detailTab = "horizon";
  } else if (!isHorizon && state.detailTab === "horizon") {
    state.detailTab = "mods";
  }
  syncDiscoverTargets(id);
  setView("instance-detail");
  renderInstanceHeader();
  populateDetailJavaAndSettings();
  await switchDetailTab(state.detailTab);
}

function renderInstanceHeader() {
  const inst = getSelectedInstance();
  if (!inst) return;
  const isHorizon = inst.engine === "horizon";

  el("detail-icon-img").src = resolveInstanceIconSrc(inst.icon);
  el("detail-title").textContent = inst.name;
  el("detail-badges").innerHTML = `
    <span class="badge badge-crimson">${escapeHtml(inst.mcVersion)}</span>
    ${isHorizon ? `<span class="badge badge-horizon">Horizon Rust</span>` : renderLoaderBadgeHtml(inst.loader, inst.loaderVersion || "")}
    ${isHorizon ? "" : `<span class="badge">${inst.ramMb} MB</span>`}
    <span class="badge">${formatDuration(inst.playtimeSeconds)}</span>`;

  // Show Nightly Builds tab for Horizon Rust and hide Java-only mod tabs
  el("tab-horizon-nightly-btn")?.classList.toggle("hidden", !isHorizon);
  el("tab-detail-mods-btn")?.classList.toggle("hidden", isHorizon);
  el("tab-detail-shaders-btn")?.classList.toggle("hidden", isHorizon);
  el("tab-detail-dp-btn")?.classList.toggle("hidden", isHorizon);
  const horTab = el("tab-horizon-nightly-btn");
  if (horTab && isHorizon) {
    horTab.innerHTML = state.horizonStatus?.updateAvailable
      ? `Nightly Builds <span class="badge badge-crimson" style="margin-left: 4px; padding: 1px 6px; font-size: 10px;">New</span>`
      : "Nightly Builds";
  }

  const st = state.statuses[inst.id] || "idle";
  const isActive = st === "running" || st === "preparing";
  el("detail-play-btn").classList.toggle("hidden", isActive);
  el("detail-stop-btn").classList.toggle("hidden", !isActive);

  const badge = el("detail-status-badge");
  badge.className = "badge";
  if (st === "running") {
    badge.classList.add("badge-emerald", "badge-pulse");
    badge.textContent = t(state.lang, "statusRunning");
  } else if (st === "preparing") {
    badge.classList.add("badge-amber", "badge-pulse");
    badge.textContent = t(state.lang, "statusPreparing");
  } else if (st === "crashed") {
    badge.classList.add("badge-crimson");
    badge.textContent = t(state.lang, "statusCrashed");
  } else {
    badge.textContent = t(state.lang, "statusReady");
  }
}

function populateDetailJavaAndSettings() {
  const inst = getSelectedInstance();
  if (!inst) return;
  const isHorizon = inst.engine === "horizon";
  el("inst-edit-name").value = inst.name;
  el("inst-edit-quickplay").value = inst.quickPlayServer || "";
  if (el("inst-edit-engine")) el("inst-edit-engine").value = isHorizon ? "horizon" : "java";
  el("inst-edit-java-fields")?.classList.toggle("hidden", isHorizon);
  el("inst-edit-jvm-args-wrap")?.classList.toggle("hidden", isHorizon);
  el("inst-edit-ram").value = String(inst.ramMb);
  el("inst-edit-ram-val").textContent = `${inst.ramMb} MB`;
  el("inst-edit-preset").value = inst.jvmPreset || "modpack_g1gc";
  el("inst-edit-gpu").value = inst.gpuPreference || "inherit";
  el("inst-edit-width").value = inst.windowWidth ? String(inst.windowWidth) : "";
  el("inst-edit-height").value = inst.windowHeight ? String(inst.windowHeight) : "";
  el("inst-edit-fullscreen").checked = Boolean(inst.fullscreen);
  el("inst-edit-jvm-args").value = inst.jvmArgs || "";

  const sel = el("inst-edit-java");
  sel.innerHTML =
    `<option value="">${escapeHtml(t(state.lang, "javaAutoMatch"))}</option>` +
    state.runtimes
      .map(
        (rt) =>
          `<option value="${escapeHtml(rt.path)}">Java ${rt.majorVersion} ${escapeHtml(rt.vendor)} ${escapeHtml(rt.fullVersion)}</option>`
      )
      .join("");
  sel.value = inst.javaPath || "";
}

async function populateDatapackWorldSelect(instId) {
  const sel = el("datapack-world-select");
  if (!sel) return;
  try {
    const worlds = await invoke("list_instance_worlds", { instanceId: instId });
    const opts = [`<option value="">${escapeHtml(t(state.lang, "dpTargetGlobal"))}</option>`];
    for (const w of worlds || []) {
      opts.push(`<option value="${escapeHtml(w.folderName)}">${escapeHtml(w.folderName)}</option>`);
    }
    sel.innerHTML = opts.join("");
    const stillValid = (worlds || []).some((w) => w.folderName === state.dpWorldTarget);
    if (!stillValid) state.dpWorldTarget = "";
    sel.value = state.dpWorldTarget;
  } catch {
    sel.innerHTML = `<option value="">${escapeHtml(t(state.lang, "dpTargetGlobal"))}</option>`;
    state.dpWorldTarget = "";
    sel.value = "";
  }
}

async function switchDetailTab(tab) {
  const inst = getSelectedInstance();
  if (inst?.engine === "horizon" && ["mods", "shaderpacks", "datapacks"].includes(tab)) {
    tab = "horizon";
  }
  state.detailTab = tab;
  state.contentPage = 1;
  state.worldsPage = 1;
  for (const b of document.querySelectorAll("[data-detail-tab]")) {
    b.classList.toggle("active", b.getAttribute("data-detail-tab") === tab);
  }
  const isContent = ["mods", "resourcepacks", "shaderpacks", "datapacks"].includes(tab);
  el("detail-horizon-panel")?.classList.toggle("hidden", tab !== "horizon");
  el("detail-content-panel").classList.toggle("hidden", !isContent);
  el("datapack-world-wrap")?.classList.toggle("hidden", tab !== "datapacks");
  el("detail-worlds-panel").classList.toggle("hidden", tab !== "worlds");
  el("detail-screenshots-panel").classList.toggle("hidden", tab !== "screenshots");
  el("detail-console-panel").classList.toggle("hidden", tab !== "console");
  el("detail-settings-panel").classList.toggle("hidden", tab !== "settings");

  if (tab === "horizon") {
    renderHorizonNightlyPanel();
    await refreshHorizonStatus(false);
  } else if (isContent && inst) {
    if (tab === "datapacks") {
      await populateDatapackWorldSelect(inst.id);
    }
    await refreshInstanceContentList();
  } else if (tab === "worlds") {
    await refreshInstanceWorlds();
  } else if (tab === "screenshots") {
    await refreshInstanceScreenshots();
  } else if (tab === "console") {
    await refreshInstanceConsoleFromBackend();
    renderConsole();
  }
}

function fallbackIconForContentTab(kind) {
  if (kind === "resourcepacks") return getBlockIconUrl("crafting_table");
  if (kind === "shaderpacks") return getBlockIconUrl("glowstone");
  if (kind === "datapacks") return getBlockIconUrl("command_block");
  return getBlockIconUrl("chest");
}

function contentTabToModhubType(tab) {
  if (tab === "shaderpacks") return "shader";
  if (tab === "resourcepacks") return "resourcepack";
  if (tab === "datapacks") return "datapack";
  return "mod";
}

function getCurrentWorldTarget() {
  return state.detailTab === "datapacks" ? state.dpWorldTarget || null : null;
}

function renderInstanceContentPage() {
  const filter = (el("content-filter-input")?.value || "").trim().toLowerCase();
  const visible = (state.contentItems || []).filter((it) => {
    if (!filter) return true;
    return (
      String(it.filename || "").toLowerCase().includes(filter) ||
      String(it.displayName || "").toLowerCase().includes(filter) ||
      String(it.author || "").toLowerCase().includes(filter)
    );
  });
  const list = el("detail-content-list");
  if (!list) return;
  if (visible.length === 0) {
    list.innerHTML = `<div class="subtext" style="padding: 20px; text-align: center;">${escapeHtml(t(state.lang, "emptyContent"))}</div>`;
    renderPaginationBar("detail-content-pagination-top", 1, 1, "data-content-page");
    renderPaginationBar("detail-content-pagination-bottom", 1, 1, "data-content-page");
    return;
  }

  const totalPages = Math.max(1, Math.ceil(visible.length / CONTENT_PAGE_SIZE));
  state.contentPage = Math.min(Math.max(1, state.contentPage), totalPages);
  const start = (state.contentPage - 1) * CONTENT_PAGE_SIZE;
  const pageItems = visible.slice(start, start + CONTENT_PAGE_SIZE);

  const fallbackIcon = fallbackIconForContentTab(state.detailTab);
  const workshopType = contentTabToModhubType(state.detailTab);
  list.innerHTML = pageItems
    .map((it) => {
      const title = it.displayName || it.filename;
      const iconSrc = it.iconDataUrl || fallbackIcon;
      const parentDir = it.fullPath ? String(it.fullPath).replace(/[\\/][^\\/]+$/, "") : "";
      const subParts = [it.filename, formatBytes(it.sizeBytes)];
      if (it.sourcePlatform) subParts.push(it.sourcePlatform);
      const menuItems = [];
      if (it.projectUrl) {
        menuItems.push(`<button type="button" class="dropdown-item" data-open-ext="${escapeHtml(it.projectUrl)}">${escapeHtml(t(state.lang, "btnOpenModLink"))}</button>`);
      }
      if (it.projectId) {
        menuItems.push(`<button type="button" class="dropdown-item" data-view-in-workshop="${escapeHtml(it.projectId)}" data-view-in-workshop-plat="${escapeHtml(it.sourcePlatform || "modrinth")}" data-view-in-workshop-type="${escapeHtml(workshopType)}">${escapeHtml(t(state.lang, "btnViewInWorkshop"))}</button>`);
      }
      if (parentDir) {
        menuItems.push(`<button type="button" class="dropdown-item" data-open-file-dir="${escapeHtml(parentDir)}">${escapeHtml(t(state.lang, "btnShowInFolder"))}</button>`);
      }
      if (menuItems.length > 0) menuItems.push(`<div class="dropdown-divider"></div>`);
      menuItems.push(`<button type="button" class="dropdown-item dropdown-item-danger" data-del-file="${escapeHtml(it.filename)}">${escapeHtml(t(state.lang, "btnDelete"))}</button>`);

      return `
        <div class="list-row content-item-row">
          <div class="list-row-main">
            <img class="content-item-icon" src="${escapeHtml(iconSrc)}" loading="lazy" alt="" style="${it.enabled ? "" : "opacity: 0.45;"}" onerror="this.src='${escapeHtml(fallbackIcon)}'" />
            <div class="list-row-text">
              <div class="content-item-meta">
                <strong style="${it.enabled ? "" : "opacity: 0.48; text-decoration: line-through;"}">${escapeHtml(title)}</strong>
                ${it.version ? `<span class="badge">${escapeHtml(it.version)}</span>` : ""}
                ${it.author ? `<span style="font-size: 12px; color: var(--text-dim);">by ${escapeHtml(it.author)}</span>` : ""}
              </div>
              <p class="content-item-sub" title="${escapeHtml(it.description || it.filename)}">${escapeHtml(subParts.join(" · "))}</p>
            </div>
          </div>
          <div class="actions-row" style="flex-shrink: 0;">
            <label class="toggle-switch" title="${it.enabled ? "Disable" : "Enable"}">
              <input type="checkbox" data-toggle-file="${escapeHtml(it.filename)}" ${it.enabled ? "checked" : ""} />
              <span class="toggle-slider"></span>
            </label>
            <div class="dropdown-wrap">
              <button type="button" class="content-kebab-btn" data-content-kebab="${escapeHtml(it.filename)}" title="More">⋮</button>
              <div class="dropdown-menu content-kebab-menu hidden">
                ${menuItems.join("")}
              </div>
            </div>
          </div>
        </div>`;
    })
    .join("");

  renderPaginationBar("detail-content-pagination-top", state.contentPage, totalPages, "data-content-page", visible.length);
  renderPaginationBar("detail-content-pagination-bottom", state.contentPage, totalPages, "data-content-page", visible.length);
}

async function refreshInstanceContentList() {
  const inst = getSelectedInstance();
  if (!inst) return;
  try {
    const items = await invoke("list_instance_content", {
      instanceId: inst.id,
      kind: state.detailTab,
      worldName: getCurrentWorldTarget(),
    });
    state.contentItems = Array.isArray(items) ? items : [];
    if (state.detailTab === "mods") {
      state.instanceCounts[inst.id] = {
        ...(state.instanceCounts[inst.id] || { worlds: 0 }),
        mods: state.contentItems.length,
        fetchedAt: Date.now(),
      };
    }
    renderInstanceContentPage();
  } catch (err) {
    showToast(err, "err");
  }
}

function formatWorldLastPlayed(w) {
  if (w.lastPlayed) {
    const num = Number(w.lastPlayed);
    const d = Number.isFinite(num) && num > 100000 ? new Date(num) : new Date(w.lastPlayed);
    if (!Number.isNaN(d.getTime())) return d.toISOString().slice(0, 10);
  }
  if (w.modifiedAt) return String(w.modifiedAt).slice(0, 10);
  return tr("statusNeverPlayed", "Never played");
}

function renderInstanceWorldsPage() {
  const filter = (el("worlds-filter-input")?.value || "").trim().toLowerCase();
  const visible = (state.worldsItems || []).filter((w) => {
    if (!filter) return true;
    return (
      String(w.displayName || "").toLowerCase().includes(filter) ||
      String(w.folderName || "").toLowerCase().includes(filter) ||
      String(w.gameMode || "").toLowerCase().includes(filter) ||
      String(w.mcVersion || "").toLowerCase().includes(filter)
    );
  });
  const list = el("detail-worlds-list");
  if (!list) return;
  if (visible.length === 0) {
    list.innerHTML = `<div class="subtext" style="padding: 20px; text-align: center;">${escapeHtml(t(state.lang, "emptyWorlds"))}</div>`;
    renderPaginationBar("detail-worlds-pagination-top", 1, 1, "data-worlds-page");
    renderPaginationBar("detail-worlds-pagination-bottom", 1, 1, "data-worlds-page");
    return;
  }

  const totalPages = Math.max(1, Math.ceil(visible.length / WORLDS_PAGE_SIZE));
  state.worldsPage = Math.min(Math.max(1, state.worldsPage), totalPages);
  const start = (state.worldsPage - 1) * WORLDS_PAGE_SIZE;
  const pageItems = visible.slice(start, start + WORLDS_PAGE_SIZE);

  list.innerHTML = pageItems
    .map((w) => {
      const displayName = w.displayName || w.folderName;
      const dpCount = Number(w.datapackCount || 0);
      const lastPlayed = formatWorldLastPlayed(w);
      return `
        <div class="world-card list-row">
          <div class="world-card-main list-row-main">
            <img class="world-card-icon mod-icon" src="${escapeHtml(w.iconDataUrl || getBlockIconUrl("grass_block"))}" alt="" />
            <div class="world-card-body list-row-text">
              <div class="world-card-title content-item-meta">
                <strong>${escapeHtml(displayName)}</strong>
                ${w.hardcore ? `<span class="badge badge-crimson">Hardcore</span>` : w.gameMode ? `<span class="badge">${escapeHtml(w.gameMode)}</span>` : ""}
                ${w.mcVersion ? `<span class="badge badge-crimson">${escapeHtml(w.mcVersion)}</span>` : ""}
                <span class="badge">${escapeHtml(tr("worldDatapacksCount", `${dpCount} datapacks`, { n: dpCount }))}</span>
              </div>
              <p class="world-card-meta content-item-sub">
                ${escapeHtml(w.folderName)} · ${formatBytes(w.sizeBytes)} · ${escapeHtml(lastPlayed)}
              </p>
            </div>
          </div>
          <div class="world-card-actions actions-row" style="flex-shrink: 0;">
            <button type="button" class="btn btn-emerald btn-sm" data-launch-world="${escapeHtml(w.folderName)}" title="${escapeHtml(tr("worldLaunchBtn", "Launch World"))}">▶ ${escapeHtml(tr("worldLaunchBtn", "Launch World"))}</button>
            <button type="button" class="btn btn-secondary btn-sm" data-backup-world="${escapeHtml(w.folderName)}" title="${escapeHtml(tr("worldBackupBtn", "Backup ZIP"))}">${escapeHtml(tr("worldBackupBtn", "Backup ZIP"))}</button>
            <button type="button" class="btn btn-secondary btn-sm" data-open-world-folder="${escapeHtml(w.folderName)}" title="${escapeHtml(tr("worldOpenFolderBtn", "Open Folder"))}">📁</button>
            <button type="button" class="btn btn-danger btn-sm" data-del-world="${escapeHtml(w.folderName)}" title="${escapeHtml(tr("worldDeleteBtn", "Delete"))}">✕</button>
          </div>
        </div>`;
    })
    .join("");

  renderPaginationBar("detail-worlds-pagination-top", state.worldsPage, totalPages, "data-worlds-page", visible.length);
  renderPaginationBar("detail-worlds-pagination-bottom", state.worldsPage, totalPages, "data-worlds-page", visible.length);
}

async function refreshInstanceWorlds() {
  const inst = getSelectedInstance();
  if (!inst) return;
  try {
    const worlds = await invoke("list_instance_worlds", { instanceId: inst.id });
    state.worldsItems = Array.isArray(worlds) ? worlds : [];
    state.instanceCounts[inst.id] = {
      ...(state.instanceCounts[inst.id] || { mods: 0 }),
      worlds: state.worldsItems.length,
      fetchedAt: Date.now(),
    };
    renderInstanceWorldsPage();
  } catch (err) {
    showToast(err, "err");
  }
}

async function refreshInstanceScreenshots() {
  const inst = getSelectedInstance();
  if (!inst) return;
  try {
    const shots = await invoke("list_instance_screenshots", { instanceId: inst.id });
    const grid = el("detail-screenshots-grid");
    if (shots.length === 0) {
      grid.innerHTML = `<div class="subtext" style="grid-column: 1 / -1; padding: 20px; text-align: center;">${escapeHtml(t(state.lang, "emptyScreenshots"))}</div>`;
      return;
    }
    grid.innerHTML = shots
      .map(
        (s) => `
          <figure class="gallery-thumb" style="margin: 0;">
            <img src="${s.dataUrl}" data-lightbox-src="${s.dataUrl}" data-lightbox-cap="${escapeHtml(s.filename)}" alt="${escapeHtml(s.filename)}" />
            <figcaption style="display: flex; align-items: center; justify-content: space-between; gap: 6px;">
              <span style="white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">${escapeHtml(s.filename)}</span>
              <button type="button" class="btn btn-danger btn-sm" style="padding: 2px 7px;" data-del-shot="${escapeHtml(s.filename)}">✕</button>
            </figcaption>
          </figure>`
      )
      .join("");
  } catch (err) {
    showToast(err, "err");
  }
}

const MAX_UI_CONSOLE_LINES = 800;
let activeTasksRafId = 0;
let consoleRenderTimer = null;

function disposeSkinViewer() {
  const viewer = state.skinViewer;
  const lobby = state.skinLobby;
  state.skinViewer = null;
  state.skinLobby = null;
  if (lobby) {
    try { lobby.dispose?.(); } catch {}
  }
  if (viewer) {
    try { viewer.renderPaused = true; } catch {}
    // Never call forceContextLoss() — WebView2 flags lost contexts with a white sad-face box.
    try { viewer.renderer?.dispose?.(); } catch {}
    try { viewer.dispose?.(); } catch {}
    const oldCanvas = el("skin-3d-canvas");
    if (oldCanvas && oldCanvas.parentNode) {
      const fresh = oldCanvas.cloneNode(false);
      fresh.removeAttribute("style");
      fresh.width = 1;
      fresh.height = 1;
      oldCanvas.parentNode.replaceChild(fresh, oldCanvas);
    }
    invoke("trim_launcher_memory").catch(() => {});
  }
}

function clearTransientUiMemory() {
  const activeIds = new Set(
    Object.entries(state.statuses || {})
      .filter(([, st]) => st === "preparing" || st === "running")
      .map(([id]) => id)
  );
  if (state.selectedInstanceId) activeIds.add(state.selectedInstanceId);
  for (const id of Object.keys(state.logsByInstance || {})) {
    if (!activeIds.has(id)) delete state.logsByInstance[id];
  }
  while (state.skinPortraitCache && state.skinPortraitCache.size > 16) {
    const firstKey = state.skinPortraitCache.keys().next().value;
    if (firstKey === undefined) break;
    state.skinPortraitCache.delete(firstKey);
  }
}

function syncBackgroundPauseState() {
  const gameActive =
    (state.launchingIds && state.launchingIds.size > 0) ||
    Object.values(state.statuses || {}).some((st) => st === "preparing" || st === "running");
  asciiBgState.paused = gameActive;
  document.body.classList.toggle("bg-paused", gameActive);
  if (gameActive) {
    stopAsciiMatrixLoopOnly();
    stopExternalSpotifyPolling();
    if (state.skinViewer) disposeSkinViewer();
    clearTransientUiMemory();
  } else {
    resumeAsciiMatrixLoop();
    startExternalSpotifyPolling();
  }
  window.ConquestBg?.setPaused?.(gameActive);
  window.ConquestBg?.setLowPower?.(gameActive);
}

function syncSkinViewerPauseState() {
  if (state.skinViewer) {
    state.skinViewer.renderPaused = document.hidden || state.activeView !== "skins";
  }
}

document.addEventListener("visibilitychange", syncSkinViewerPauseState);

function scheduleRenderActiveTasks() {
  if (activeTasksRafId) return;
  activeTasksRafId = requestAnimationFrame(() => {
    activeTasksRafId = 0;
    renderActiveTasks();
  });
}

function scheduleConsoleRender() {
  if (consoleRenderTimer) return;
  consoleRenderTimer = setTimeout(() => {
    consoleRenderTimer = null;
    if (state.activeView === "instance-detail" && state.detailTab === "console") {
      renderConsole();
    }
  }, 100);
}

function pushBufferedGameLogs(events) {
  const list = Array.isArray(events) ? events : events ? [events] : [];
  if (list.length === 0) return;
  let touchesVisibleConsole = false;
  for (const ev of list) {
    if (!ev || !ev.instanceId) continue;
    let buf = state.logsByInstance[ev.instanceId];
    if (!buf) {
      buf = [];
      state.logsByInstance[ev.instanceId] = buf;
    }
    buf.push(ev);
    if (ev.instanceId === state.selectedInstanceId) {
      touchesVisibleConsole = true;
    }
  }
  for (const id of Object.keys(state.logsByInstance)) {
    const buf = state.logsByInstance[id];
    if (buf && buf.length > MAX_UI_CONSOLE_LINES) {
      state.logsByInstance[id] = buf.slice(-MAX_UI_CONSOLE_LINES);
    }
  }
  if (
    touchesVisibleConsole &&
    state.activeView === "instance-detail" &&
    state.detailTab === "console"
  ) {
    scheduleConsoleRender();
  }
  if (state.activeView === "play" && list.some((ev) => ev?.instanceId === state.commandProfileId)) {
    updateDeckLiveLogAndTimer();
  }
}

async function refreshInstanceConsoleFromBackend() {
  const inst = getSelectedInstance();
  if (!inst) return;
  try {
    const logs = await invoke("get_instance_logs", { instanceId: inst.id });
    state.logsByInstance[inst.id] = Array.isArray(logs) ? logs.slice(-MAX_UI_CONSOLE_LINES) : [];
  } catch {}
}

function renderConsole() {
  const inst = getSelectedInstance();
  if (!inst) return;
  const out = el("console-output");
  const errOnly = el("console-errors-only").checked;
  const lines = (state.logsByInstance[inst.id] || []).filter(
    (l) => !errOnly || l.level === "error" || l.level === "warn" || l.level === "launcher"
  );
  out.innerHTML = lines
    .map((l) => `<div class="log-line log-${escapeHtml(l.level)}">${escapeHtml(l.line)}</div>`)
    .join("");
  out.scrollTop = out.scrollHeight;
}

// =========================================================
// Mod Hub v2 (100% Modrinth, Grid/List, Right Filters, Pagination)
// =========================================================

async function ensureModHubMcVersions() {
  if (state.mcReleasesLoaded) return;
  state.mcReleasesLoaded = true;
  const sel = el("discover-mc-ver");
  const fallbackVers = ["26.3", "1.21.5", "1.21.4", "1.21.1", "1.20.1", "1.19.2", "1.18.2", "1.16.5"];
  const current = sel.value;
  try {
    const list = await invoke("list_mc_versions", { includeSnapshots: false });
    const ids = list.slice(0, 45).map((v) => v.id);
    sel.innerHTML =
      `<option value="">${escapeHtml(t(state.lang, "anyVersion"))}</option>` +
      ids.map((id) => `<option value="${escapeHtml(id)}">${escapeHtml(id)}</option>`).join("");
  } catch {
    sel.innerHTML =
      `<option value="">${escapeHtml(t(state.lang, "anyVersion"))}</option>` +
      fallbackVers.map((id) => `<option value="${escapeHtml(id)}">${escapeHtml(id)}</option>`).join("");
  }
  if (current) {
    if (!Array.from(sel.options).some((o) => o.value === current)) {
      const opt = document.createElement("option");
      opt.value = current;
      opt.textContent = current;
      sel.appendChild(opt);
    }
    sel.value = current;
  }
}

async function refreshInstalledProjectIds() {
  const targetId = el("proj-target-inst")?.value || el("discover-target-inst")?.value || "";
  if (!targetId) {
    state.installedProjectIds = new Set();
    return;
  }
  try {
    const ids = await invoke("get_installed_project_ids", { instanceId: targetId });
    state.installedProjectIds = new Set(ids || []);
  } catch {
    state.installedProjectIds = new Set();
  }
}

function isJavaOnlyContentType(type) {
  return ["mod", "modpack", "shader", "datapack"].includes(String(type || "mod"));
}

function getEligibleWorkshopInstances(contentType = state.modhubType) {
  if (isJavaOnlyContentType(contentType)) {
    return state.instances.filter((i) => i.engine !== "horizon");
  }
  return state.instances;
}

function syncDiscoverTargets(preferredId = null) {
  const eligible = getEligibleWorkshopInstances(state.modhubType);
  const opts = eligible
    .map(
      (i) =>
        `<option value="${escapeHtml(i.id)}">${escapeHtml(i.name)} · ${escapeHtml(i.mcVersion)} · ${escapeHtml(i.engine === "horizon" ? "Horizon Rust" : i.loader)}</option>`
    )
    .join("");
  const empty = `<option value="">${escapeHtml(
    isJavaOnlyContentType(state.modhubType)
      ? "No Java Profile"
      : t(state.lang, "noProfileOption")
  )}</option>`;
  for (const selId of ["discover-target-inst", "proj-target-inst"]) {
    const sel = el(selId);
    if (!sel) continue;
    const prev = sel.value;
    sel.innerHTML = opts || empty;
    if (preferredId && eligible.some((i) => i.id === preferredId)) {
      sel.value = preferredId;
    } else if (prev && eligible.some((i) => i.id === prev)) {
      sel.value = prev;
    } else if (state.selectedInstanceId && eligible.some((i) => i.id === state.selectedInstanceId)) {
      sel.value = state.selectedInstanceId;
    } else if (eligible[0]) {
      sel.value = eligible[0].id;
    }
  }
  const openBtn = el("modhub-open-target-btn");
  if (openBtn) openBtn.disabled = !(el("discover-target-inst")?.value);
}

function applyTargetInstanceToModHubFilters() {
  const inst = state.instances.find((i) => i.id === el("discover-target-inst").value);
  if (inst && state.modhubType !== "modpack") {
    const mcSel = el("discover-mc-ver");
    if (inst.mcVersion && !Array.from(mcSel.options).some((o) => o.value === inst.mcVersion)) {
      const opt = document.createElement("option");
      opt.value = inst.mcVersion;
      opt.textContent = inst.mcVersion;
      mcSel.appendChild(opt);
    }
    mcSel.value = inst.mcVersion || "";
    state.modhubLoader = inst.loader === "vanilla" ? "" : inst.loader;
  }
  renderModHubFilterUI();
  refreshInstalledProjectIds().then(() => {
    if (state.activeView === "modhub") renderModHubHits();
  });
}

function renderModHubFilterUI() {
  syncDiscoverTargets();
  const isModpack = state.modhubType === "modpack";
  el("modhub-target-wrap").classList.toggle("hidden", isModpack);
  el("modhub-loader-group").classList.toggle(
    "hidden",
    state.modhubType !== "mod" && !isModpack
  );

  const backBtn = el("modhub-back-inst-btn");
  const backInst = state.workshopReturnInstanceId
    ? state.instances.find((i) => i.id === state.workshopReturnInstanceId)
    : null;
  if (backBtn) {
    if (backInst) {
      backBtn.classList.remove("hidden");
      backBtn.textContent = `← ${backInst.name}`;
    } else {
      backBtn.classList.add("hidden");
    }
  }
  const openTargetBtn = el("modhub-open-target-btn");
  if (openTargetBtn) {
    openTargetBtn.disabled = !(el("discover-target-inst")?.value);
  }

  for (const btn of document.querySelectorAll("#modhub-source-pills [data-search-platform]")) {
    btn.classList.toggle("active", btn.getAttribute("data-search-platform") === state.modhubPlatform);
  }
  for (const btn of document.querySelectorAll("#modhub-type-pills [data-search-type]")) {
    btn.classList.toggle("active", btn.getAttribute("data-search-type") === state.modhubType);
  }
  for (const btn of document.querySelectorAll("#modhub-loader-pills [data-filter-loader]")) {
    btn.classList.toggle("active", btn.getAttribute("data-filter-loader") === state.modhubLoader);
  }

  const cats = MODHUB_CATEGORY_MAP[state.modhubType] || MODHUB_CATEGORY_MAP.mod;
  el("modhub-category-pills").innerHTML = cats
    .map(
      (c) => `
        <button type="button" class="filter-pill ${state.modhubCategories.includes(c) ? "active" : ""}" data-filter-cat="${escapeHtml(c)}">
          ${escapeHtml(formatCategoryLabel(c))}
        </button>`
    )
    .join("");

  if (window.ConquestUX?.syncModhubToggle) {
    window.ConquestUX.syncModhubToggle(state.modhubViewMode);
  } else {
    el("modhub-view-grid").className = `btn btn-sm ${state.modhubViewMode === "grid" ? "btn-primary" : "btn-secondary"}`;
    el("modhub-view-list").className = `btn btn-sm ${state.modhubViewMode === "list" ? "btn-primary" : "btn-secondary"}`;
  }
}

async function ensureModHubInitialized() {
  ensureModHubMcVersions();
  renderModHubFilterUI();
  await refreshInstalledProjectIds();
  if (state.modhubHits.length === 0) {
    await runModHubSearch();
  } else {
    renderModHubHits();
  }
}

async function runModHubSearch() {
  const seq = ++state.workshopReqSeq;
  const resBox = el("discover-results");
  resBox.className = state.modhubViewMode === "grid" ? "modhub-grid" : "modhub-list";
  resBox.innerHTML = Array.from({ length: 6 }, () => `<div class="mh-skeleton"></div>`).join("");
  if (el("modhub-pagination-top")) el("modhub-pagination-top").innerHTML = "";
  if (el("modhub-pagination")) el("modhub-pagination").innerHTML = "";

  const offset = (state.modhubPage - 1) * MODHUB_PAGE_SIZE;
  try {
    const resp = await invoke("search_content", {
      platform: state.modhubPlatform || "modrinth",
      query: el("discover-query").value.trim(),
      projectType: state.modhubType,
      mcVersion: el("discover-mc-ver").value.trim() || null,
      loader:
        state.modhubType === "mod" || state.modhubType === "modpack"
          ? state.modhubLoader || null
          : null,
      categories: state.modhubCategories.length > 0 ? state.modhubCategories : null,
      sort: state.modhubSort || "downloads",
      offset,
      limit: MODHUB_PAGE_SIZE,
    });
    if (seq !== state.workshopReqSeq) return;
    state.modhubTotalHits = Number(resp.totalHits || 0);
    state.modhubHits = resp.hits || [];
    renderModHubHits();
  } catch (err) {
    if (seq !== state.workshopReqSeq) return;
    resBox.className = "item-list";
    resBox.innerHTML = `<div class="notice-box notice-error">${escapeHtml(err)}</div>`;
  }
}

function showBlockedModsIfAny(res, instanceId = null) {
  const blocked = res?.blockedMods || [];
  if (!Array.isArray(blocked) || blocked.length === 0) return;
  const inst = state.instances.find((i) => i.id === (instanceId || res.instanceId));
  state.blockedModsDir = inst?.dirPath || "";
  const list = el("blocked-mods-list");
  if (!list) return;
  list.innerHTML = blocked
    .map(
      (b) => `
        <div class="list-row">
          <div class="list-row-text">
            <strong>${escapeHtml(b.name || b.fileName || "Mod")}</strong>
            <p class="mono">${escapeHtml(b.fileName || b.manualUrl || "")}</p>
          </div>
          ${b.manualUrl ? `<button type="button" class="btn btn-primary btn-sm" data-open-ext="${escapeHtml(b.manualUrl)}">Download ↗</button>` : ""}
        </div>`
    )
    .join("");
  openModal("blocked-mods-modal");
}

function parseCurseForgeNumericId(rawId, part = "last") {
  const parts = String(rawId ?? "").trim().split(":").filter(Boolean);
  const segment = part === "first" ? parts[0] : parts[parts.length - 1];
  const n = Number(segment);
  return Number.isFinite(n) && n > 0 ? n : 0;
}

function formatInstallingButtonText(entry) {
  const pct = Number(entry?.percent);
  const base = tr("btnInstalling", "Installing");
  if (Number.isFinite(pct) && pct > 0 && pct < 100) {
    return `${base.replace(/\.+$/, "")} ${Math.round(pct)}%`;
  }
  return base;
}

function syncProjectInstallUI(projectId) {
  if (!projectId) return;
  const entry = state.installingProjects.get(projectId) || null;
  const label = entry ? formatInstallingButtonText(entry) : null;

  for (const btn of document.querySelectorAll(`[data-quick-install-proj="${CSS.escape(projectId)}"]`)) {
    if (entry) {
      btn.disabled = true;
      btn.classList.add("is-installing");
      btn.textContent = label;
    } else {
      btn.disabled = false;
      btn.classList.remove("is-installing");
      const pType = btn.getAttribute("data-quick-install-type") || "mod";
      btn.textContent = t(state.lang, pType === "modpack" ? "btnQuickInstallPack" : "btnQuickInstall");
    }
  }

  const activeProjId = state.currentProject?.id || state.loadingProjectId;
  const detailBtn = el("proj-quick-install-btn");
  if (detailBtn && activeProjId === projectId) {
    const isPack = (state.currentProject?.projectType || state.modhubType) === "modpack";
    if (entry) {
      detailBtn.disabled = true;
      detailBtn.classList.add("is-installing");
      detailBtn.textContent = label;
    } else {
      detailBtn.disabled = false;
      detailBtn.classList.remove("is-installing");
      detailBtn.textContent = isPack ? t(state.lang, "btnInstallModpack") : t(state.lang, "btnInstallVersion");
    }
  }
}

async function handleQuickInstallProject(btn) {
  const platform = btn.getAttribute("data-quick-install-plat") || state.modhubPlatform || "modrinth";
  const projectId = btn.getAttribute("data-quick-install-proj");
  const projectType = btn.getAttribute("data-quick-install-type") || "mod";
  const title = btn.getAttribute("data-quick-install-title") || projectId;
  const iconUrl = btn.getAttribute("data-quick-install-icon") || null;

  const isPack = projectType === "modpack";
  const targetId = isPack ? "" : el("discover-target-inst").value;
  if (!isPack && !targetId) {
    showToast("Select a target profile first.", "err");
    return;
  }
  const inst = state.instances.find((i) => i.id === targetId);
  if (!isPack && inst?.engine === "horizon" && isJavaOnlyContentType(projectType)) {
    showToast("Horizon Rust does not load Java mods. Use Nightly Builds inside your Horizon profile instead.", "err");
    return;
  }
  const mcVersion = isPack ? null : el("discover-mc-ver").value.trim() || inst?.mcVersion || null;
  const loader = isPack
    ? null
    : projectType === "mod"
    ? state.modhubLoader || (inst?.loader && inst.loader !== "vanilla" ? inst.loader : null)
    : null;
  const worldName =
    projectType === "datapack" && targetId && targetId === state.workshopReturnInstanceId
      ? state.dpWorldTarget || null
      : null;

  await runQuickInstallProject({
    platform,
    projectId,
    projectType,
    title,
    iconUrl,
    targetId,
    mcVersion,
    loader,
    worldName,
  });
}

async function runQuickInstallProject(opts) {
  const { platform, projectId, projectType, title, iconUrl, targetId, mcVersion, loader, worldName } = opts;
  if (state.installingProjects.has(projectId)) return;
  const isPack = projectType === "modpack";
  const inst = state.instances.find((i) => i.id === targetId);

  const taskId = makeTaskId("quick-install");
  registerTaskRetry(taskId, title, () => runQuickInstallProject(opts));
  state.installingProjects.set(projectId, { taskId, title, percent: 0, stage: "downloading" });
  syncProjectInstallUI(projectId);

  try {
    let res;
    const isWorld = projectType === "world";
    if (isWorld) {
      if (!targetId) {
        throw new Error("Select an Install Target profile first to install a world.");
      }
      const worldRes = await invoke("install_world_from_project", {
        instanceId: targetId,
        platform,
        projectId,
        versionId: null,
        worldName: title,
      });
      state.installedProjectIds.add(projectId);
      renderModHubHits();
      showToast(`Installed world ${worldRes?.displayName || title}`, "ok");
      return;
    }
    if (platform === "curseforge") {
      let versions = await invoke("get_content_versions", {
        platform: "curseforge",
        projectId,
        mcVersion,
        loader,
      });
      if ((!versions || versions.length === 0) && (mcVersion || loader)) {
        versions = await invoke("get_content_versions", {
          platform: "curseforge",
          projectId,
          mcVersion: null,
          loader: null,
        });
      }
      const best = (versions || []).find((v) => v.downloadUrl || v.id) || (versions || [])[0];
      if (!best) {
        throw new Error(`No downloadable CurseForge build found for ${title}`);
      }
      const modId = parseCurseForgeNumericId(projectId, "first");
      const fileId = parseCurseForgeNumericId(best.id, "last");
      if (isPack) {
        if (modId) {
          // Uses Rust ForgeCDN fallback + concurrent Modrinth SHA1 mirror rescue (fixes Chocolate Edition & opted-out packs!)
          res = await invoke("install_curseforge_modpack", {
            modId,
            fileId: fileId || null,
            mcVersion: mcVersion || null,
            loader: loader || null,
            customName: title,
            iconUrl: iconUrl || null,
            taskId,
          });
        } else if (best.downloadUrl) {
          res = await invoke("install_remote_modpack", {
            downloadUrl: best.downloadUrl,
            packName: title,
            iconUrl,
            taskId,
          });
        } else {
          if (best.manualUrl) await openUrlInBrowser(best.manualUrl);
          throw new Error("Unable to resolve CurseForge modpack archive.");
        }
      } else {
        if (!modId || !fileId) {
          throw new Error(`Invalid CurseForge file identifier for ${title}`);
        }
        res = await invoke("install_curseforge_content", {
          instanceId: targetId,
          modId,
          fileId,
          kind: tabForModhubType(projectType),
          installDeps: true,
          taskId,
        });
      }
    } else {
      res = await invoke("quick_install_modrinth_project", {
        projectId,
        projectType,
        instanceId: targetId || null,
        mcVersion,
        loader,
        worldName,
        title,
        iconUrl,
        taskId,
      });
    }

    if (isPack) {
      await reloadCoreState();
      const count = res?.installedFiles?.length || 0;
      showToast(`Installed modpack ${title} (${count} file${count === 1 ? "" : "s"})!`, "ok");
      showBlockedModsIfAny(res, res?.instanceId);
      if (res?.instanceId) await openInstanceDetail(res.instanceId);
    } else {
      state.installedProjectIds.add(projectId);
      renderModHubHits();
      const targetLabel = inst?.name || targetId;
      const count = res?.installedFiles?.length || 0;
      showToast(`Installed ${title} → ${targetLabel} (${count} file${count === 1 ? "" : "s"})`, "ok");
      showBlockedModsIfAny(res, targetId);
    }
    clearTaskOnSuccess(taskId);
  } catch (err) {
    if (!String(err).toLowerCase().includes("cancelled")) {
      recordFailedTask(taskId, title, err);
      showToast(formatFriendlyDownloadError(err), "err");
    } else {
      clearTaskOnSuccess(taskId);
    }
  } finally {
    state.installingProjects.delete(projectId);
    syncProjectInstallUI(projectId);
    clearActiveTask(taskId);
  }
}

function renderPaginationBar(containerId, currentPage, totalPages, attrName, totalItems = null) {
  if (window.ConquestUX?.renderPagination) {
    window.ConquestUX.renderPagination(containerId, currentPage, totalPages, attrName, totalItems);
    return;
  }
  const container = el(containerId);
  if (!container) return;
  if (totalPages <= 1) {
    container.innerHTML = "";
    return;
  }
  // Fixed 7-slot capsule (#449) so pagination width stays steady across page changes
  const pages = [];
  if (totalPages <= 7) {
    for (let p = 1; p <= totalPages; p++) pages.push(p);
  } else if (currentPage <= 4) {
    pages.push(1, 2, 3, 4, 5, "...", totalPages);
  } else if (currentPage >= totalPages - 3) {
    pages.push(1, "...", totalPages - 4, totalPages - 3, totalPages - 2, totalPages - 1, totalPages);
  } else {
    pages.push(1, "...", currentPage - 1, currentPage, currentPage + 1, "...", totalPages);
  }
  const pageInfo = `${currentPage} of ${totalPages}`;
  container.innerHTML =
    `<button type="button" class="pagination-btn btn btn-secondary btn-sm" ${currentPage <= 1 ? "disabled" : ""} ${attrName}="${currentPage - 1}" aria-label="Previous">‹</button>` +
    pages
      .map((p) =>
        p === "..."
          ? `<span class="pagination-ellipsis subtext" style="padding: 0 6px; margin: 0;">…</span>`
          : `<button type="button" class="pagination-page btn btn-sm ${p === currentPage ? "active btn-primary" : "btn-secondary"}" ${attrName}="${p}">${p}</button>`
      )
      .join("") +
    `<button type="button" class="pagination-btn btn btn-secondary btn-sm" ${currentPage >= totalPages ? "disabled" : ""} ${attrName}="${currentPage + 1}" aria-label="Next">›</button>` +
    `<span class="pagination-info">${escapeHtml(pageInfo)}${totalItems !== null ? ` · ${formatCount(totalItems)}` : ""}</span>`;
}

const MOD_THEME_FALLBACK_PALETTE = [
  "#dc2626",
  "#ea580c",
  "#d97706",
  "#16a34a",
  "#0d9488",
  "#2563eb",
  "#7c3aed",
  "#db2777",
];

function resolveModThemeColor(hit) {
  if (hit?.themeColor && /^#[0-9a-f]{6}$/i.test(hit.themeColor)) {
    return hit.themeColor;
  }
  const seed = String(hit?.slug || hit?.id || hit?.title || "mod");
  let hash = 0;
  for (let i = 0; i < seed.length; i++) {
    hash = (hash * 31 + seed.charCodeAt(i)) >>> 0;
  }
  return MOD_THEME_FALLBACK_PALETTE[hash % MOD_THEME_FALLBACK_PALETTE.length];
}

function renderModHubHits() {
  const box = el("discover-results");
  el("modhub-result-count").textContent = t(state.lang, "lblResultsCount", {
    n: formatCount(state.modhubTotalHits),
  });

  if (state.modhubHits.length === 0) {
    box.className = "item-list";
    box.innerHTML = `<div class="card subtext" style="text-align: center; padding: 32px;">${escapeHtml(t(state.lang, "noResults"))}</div>`;
    renderPaginationBar("modhub-pagination-top", 1, 1, "data-modhub-page");
    renderPaginationBar("modhub-pagination", 1, 1, "data-modhub-page");
    return;
  }

  const showInstalledCheck = state.modhubType !== "modpack";
  if (state.modhubViewMode === "grid") {
    box.className = "modhub-grid";
    box.innerHTML = state.modhubHits
      .map((h, idx) => {
        const plat = h.platform || state.modhubPlatform || "modrinth";
        const isInstalled = showInstalledCheck && state.installedProjectIds.has(h.id);
        const activeInstall = state.installingProjects.get(h.id);
        const topCat = pickDisplayCategory(h);
        const themeHex = resolveModThemeColor(h);
        const iconSrc = h.iconUrl || "assets/server-icon.png";
        const actionHtml = isInstalled
          ? `<span class="badge badge-emerald" style="font-size: 11px;">${escapeHtml(t(state.lang, "badgeInstalled"))}</span>`
          : `<button type="button" class="btn btn-primary btn-sm mh-install-btn ${activeInstall ? "is-installing" : ""}" ${activeInstall ? "disabled" : ""} data-quick-install-plat="${escapeHtml(plat)}" data-quick-install-proj="${escapeHtml(h.id)}" data-quick-install-type="${escapeHtml(h.projectType)}" data-quick-install-title="${escapeHtml(h.title)}" data-quick-install-icon="${escapeHtml(h.iconUrl || "")}">${escapeHtml(activeInstall ? formatInstallingButtonText(activeInstall) : t(state.lang, h.projectType === "modpack" ? "btnQuickInstallPack" : "btnQuickInstall"))}</button>`;
        return `
          <article class="mh-card card-stagger" style="--stagger: ${Math.min(idx, 12)};" data-open-project-plat="${escapeHtml(plat)}" data-open-project-id="${escapeHtml(h.id)}" data-open-project-type="${escapeHtml(h.projectType)}">
            <div class="mh-banner">
              <div class="mh-banner-forge" style="--mod-theme: ${escapeHtml(themeHex)};">
                ${h.iconUrl ? `<img class="mh-banner-emblem" src="${escapeHtml(iconSrc)}" loading="lazy" alt="" onerror="this.remove()" />` : ""}
              </div>
              <div class="mh-banner-accent-strip" style="--mod-theme: ${escapeHtml(themeHex)};"></div>
              ${h.bannerUrl ? `<img class="mh-banner-img" src="${escapeHtml(h.bannerUrl)}" loading="lazy" alt="" onerror="this.remove()" />` : ""}
              <div class="mh-banner-scrim"></div>
              <img class="mh-card-icon" src="${escapeHtml(iconSrc)}" loading="lazy" alt="" />
              ${topCat ? `<span class="mh-card-cat">${escapeHtml(formatCategoryLabel(topCat))}</span>` : `<span class="mh-card-cat">${escapeHtml(plat === "curseforge" ? "CurseForge" : "Modrinth")}</span>`}
            </div>
            <div class="mh-card-body">
              <div class="mh-title-row">
                <strong title="${escapeHtml(h.title)}">${escapeHtml(h.title)}</strong>
                <span class="mh-dl">↓ ${formatCount(h.downloads)}</span>
              </div>
              <p class="mh-desc">${escapeHtml(h.description)}</p>
              <div class="mh-foot">
                <span style="white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">by ${escapeHtml(h.author)}</span>
                ${actionHtml}
              </div>
            </div>
          </article>`;
      })
      .join("");
  } else {
    box.className = "modhub-list";
    box.innerHTML = state.modhubHits
      .map((h) => {
        const plat = h.platform || state.modhubPlatform || "modrinth";
        const isInstalled = showInstalledCheck && state.installedProjectIds.has(h.id);
        const activeInstall = state.installingProjects.get(h.id);
        const cats = (h.displayCategories?.length ? h.displayCategories : h.categories || [])
          .filter((c) => c && !IGNORED_LOADER_CATS.has(String(c).toLowerCase()))
          .slice(0, 3);
        const actionHtml = isInstalled
          ? `<span class="badge badge-emerald">${escapeHtml(t(state.lang, "badgeInstalled"))}</span>`
          : `<button type="button" class="btn btn-primary btn-sm mh-install-btn ${activeInstall ? "is-installing" : ""}" ${activeInstall ? "disabled" : ""} data-quick-install-plat="${escapeHtml(plat)}" data-quick-install-proj="${escapeHtml(h.id)}" data-quick-install-type="${escapeHtml(h.projectType)}" data-quick-install-title="${escapeHtml(h.title)}" data-quick-install-icon="${escapeHtml(h.iconUrl || "")}">${escapeHtml(activeInstall ? formatInstallingButtonText(activeInstall) : t(state.lang, h.projectType === "modpack" ? "btnQuickInstallPack" : "btnQuickInstall"))}</button>`;
        return `
          <div class="list-row clickable" data-open-project-plat="${escapeHtml(plat)}" data-open-project-id="${escapeHtml(h.id)}" data-open-project-type="${escapeHtml(h.projectType)}">
            <div class="list-row-main">
              <img class="mod-icon" src="${escapeHtml(h.iconUrl || "assets/server-icon.png")}" loading="lazy" alt="" />
              <div class="list-row-text">
                <strong>${escapeHtml(h.title)} <span style="font-weight: 500; font-size: 12.5px; color: var(--text-dim);">by ${escapeHtml(h.author)} · ↓ ${formatCount(h.downloads)}</span></strong>
                <p>${escapeHtml(h.description)}</p>
              </div>
            </div>
            <div class="actions-row" style="flex-shrink: 0;">
              ${cats.map((c) => `<span class="badge">${escapeHtml(formatCategoryLabel(c))}</span>`).join("")}
              ${actionHtml}
            </div>
          </div>`;
      })
      .join("");
  }

  const totalPages = Math.min(50, Math.max(1, Math.ceil(state.modhubTotalHits / MODHUB_PAGE_SIZE)));
  renderPaginationBar("modhub-pagination-top", state.modhubPage, totalPages, "data-modhub-page", state.modhubTotalHits);
  renderPaginationBar("modhub-pagination", state.modhubPage, totalPages, "data-modhub-page", state.modhubTotalHits);
}

// =========================================================
// Project Detail View (6 Separated Tabs + Author Icon on Modpack)
// =========================================================

function sanitizeAndRenderProse(raw, format) {
  let html = "";
  if (format === "html") {
    html = raw || "";
  } else {
    const lines = String(raw || "").replaceAll("\r\n", "\n").split("\n");
    const out = [];
    let inCode = false;
    for (const line of lines) {
      if (line.trim().startsWith("```")) {
        out.push(inCode ? "</code></pre>" : "<pre><code>");
        inCode = !inCode;
        continue;
      }
      if (inCode) {
        out.push(`${escapeHtml(line)}\n`);
        continue;
      }
      if (/^###\s+/.test(line)) out.push(`<h3>${inlineMd(line.replace(/^###\s+/, ""))}</h3>`);
      else if (/^##\s+/.test(line)) out.push(`<h2>${inlineMd(line.replace(/^##\s+/, ""))}</h2>`);
      else if (/^#\s+/.test(line)) out.push(`<h1>${inlineMd(line.replace(/^#\s+/, ""))}</h1>`);
      else if (/^>\s+/.test(line)) out.push(`<blockquote>${inlineMd(line.replace(/^>\s+/, ""))}</blockquote>`);
      else if (/^[-*]\s+/.test(line)) out.push(`<div style="padding-left:14px;">• ${inlineMd(line.replace(/^[-*]\s+/, ""))}</div>`);
      else if (line.trim() === "") out.push("<br />");
      else out.push(`<p>${inlineMd(line)}</p>`);
    }
    if (inCode) out.push("</code></pre>");
    html = out.join("");
  }

  const doc = new DOMParser().parseFromString(html, "text/html");
  for (const node of doc.querySelectorAll("script, style, iframe, object, embed, form, input, button, link, meta")) {
    node.remove();
  }
  for (const elNode of doc.body.querySelectorAll("*")) {
    for (const attr of Array.from(elNode.attributes)) {
      const name = attr.name.toLowerCase();
      const val = attr.value.trim().toLowerCase();
      if (
        name.startsWith("on") ||
        ((name === "href" || name === "src") && !val.startsWith("https://") && !val.startsWith("http://"))
      ) {
        elNode.removeAttribute(attr.name);
      }
    }
    if (elNode.tagName === "A") {
      elNode.setAttribute("data-ext-href", elNode.getAttribute("href") || "");
      elNode.setAttribute("href", "#");
    }
  }
  return doc.body.innerHTML;
}

function inlineMd(text) {
  let s = escapeHtml(text);
  s = s.replace(/!\[([^\]]*)\]\((https?:\/\/[^\s)]+)\)/g, '<img src="$2" alt="$1" />');
  s = s.replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, '<a href="$2">$1</a>');
  s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  s = s.replace(/`([^`]+)`/g, "<code>$1</code>");
  return s;
}

async function openProjectDetail(platform, projectId, projectType, returnView = "modhub") {
  state.previousModHubView = returnView;
  state.loadingProjectId = projectId;
  state.projVerPage = 1;
  state.projClPage = 1;
  state.discussionsLoadedKey = null;
  setView("project-detail");
  syncDiscoverTargets(el("discover-target-inst")?.value || state.selectedInstanceId || null);

  const isKnownPack = projectType === "modpack";
  el("proj-target-wrap").classList.toggle("hidden", isKnownPack);
  el("proj-quick-install-btn").disabled = false;
  el("proj-quick-install-btn").classList.remove("is-installing");
  el("proj-quick-install-btn").textContent = isKnownPack
    ? t(state.lang, "btnInstallModpack")
    : t(state.lang, "btnInstallVersion");
  syncProjectInstallUI(projectId);

    el("proj-title").textContent = "Loading project...";
    el("proj-summary").textContent = "";
    el("proj-stats-badges").innerHTML = "";
    el("proj-body-html").innerHTML = `<div class="subtext">Loading project details...</div>`;
  el("proj-gallery-grid").innerHTML = "";
  el("proj-versions-list").innerHTML = "";
  el("proj-changelogs-list").innerHTML = "";
  el("proj-links-list").innerHTML = "";
  el("proj-discussions-wrap").innerHTML = "";
  switchProjectTab("overview");

  try {
    const [detail, versions] = await Promise.all([
      invoke("get_project_detail", { platform, projectId }),
      invoke("get_content_versions", {
        platform,
        projectId,
        mcVersion: null,
        loader: null,
      }),
    ]);
    state.currentProject = detail;
    state.currentProjectVersions = versions || [];

    // Strictly hide Target Profile picker for Modpacks!
    const isModpack = detail.projectType === "modpack";
    el("proj-target-wrap").classList.toggle("hidden", isModpack);
    el("proj-quick-install-btn").textContent = isModpack
      ? t(state.lang, "btnInstallModpack")
      : t(state.lang, "btnInstallVersion");
    syncProjectInstallUI(detail.id);

    el("proj-icon").src = detail.iconUrl || "assets/server-icon.png";
    el("proj-title").textContent = detail.title;
    el("proj-summary").textContent = detail.summary;
    el("proj-stats-badges").innerHTML = `
      <span class="badge badge-crimson">${escapeHtml(detail.projectType)}</span>
      <span class="badge">↓ ${formatCount(detail.downloads)} ${escapeHtml(t(state.lang, "lblDownloads"))}</span>
      ${detail.followers ? `<span class="badge">★ ${formatCount(detail.followers)} ${escapeHtml(t(state.lang, "lblFollowers"))}</span>` : ""}
      ${detail.licenseName ? `<span class="badge">${escapeHtml(detail.licenseName)}</span>` : ""}
      ${detail.authors.length ? `<span class="badge">by ${escapeHtml(detail.authors.slice(0, 3).join(", "))}</span>` : ""}`;

    el("proj-body-html").innerHTML = sanitizeAndRenderProse(detail.body, detail.bodyFormat);

    // Gallery tab
    const gal = el("proj-gallery-grid");
    if (!detail.gallery || detail.gallery.length === 0) {
      gal.innerHTML = `<div class="subtext">No gallery screenshots provided by author.</div>`;
    } else {
      gal.innerHTML = detail.gallery
        .map(
          (g) => `
            <figure class="gallery-thumb" style="margin: 0;" data-lightbox-src="${escapeHtml(g.url)}" data-lightbox-cap="${escapeHtml(g.title || g.description || "")}">
              <img src="${escapeHtml(g.url)}" loading="lazy" alt="${escapeHtml(g.title || "")}" />
              ${g.title || g.description ? `<figcaption>${escapeHtml(g.title || g.description)}</figcaption>` : ""}
            </figure>`
        )
        .join("");
    }

    // Populate Version Filters & render separated Versions + Changelogs tabs
    populateProjectVersionFilters();
    renderProjectVersions();
    renderProjectChangelogs();

    // Links tab (pure external links, separated cleanly from Discussions)
    const primaryLabel =
      detail.platform === "curseforge" ? "CurseForge Project Page" : "Modrinth Project Page";
    const links = [
      { label: primaryLabel, url: detail.webUrl, primary: true },
      detail.sourceUrl ? { label: "Source Code Repository", url: detail.sourceUrl } : null,
      detail.issuesUrl ? { label: "Issue Tracker", url: detail.issuesUrl } : null,
      detail.wikiUrl ? { label: "Documentation / Wiki", url: detail.wikiUrl } : null,
      detail.discordUrl ? { label: "Discord Community", url: detail.discordUrl } : null,
    ].filter(Boolean);

    el("proj-links-list").innerHTML = links
      .map(
        (lnk) => `
          <div class="list-row">
            <div class="list-row-text">
              <strong>${escapeHtml(lnk.label)}</strong>
              <p class="mono">${escapeHtml(lnk.url)}</p>
            </div>
            <button type="button" class="btn ${lnk.primary ? "btn-primary" : "btn-secondary"} btn-sm" data-open-ext="${escapeHtml(lnk.url)}">Open ↗</button>
          </div>`
      )
      .join("");
  } catch (err) {
    el("proj-body-html").innerHTML = `<div class="notice-box notice-error">${escapeHtml(err)}</div>`;
  }
}

function switchProjectTab(tab) {
  state.projTab = tab;
  for (const b of document.querySelectorAll("[data-proj-tab]")) {
    b.classList.toggle("active", b.getAttribute("data-proj-tab") === tab);
  }
  for (const k of ["overview", "gallery", "versions", "changelogs", "links", "discussions"]) {
    el(`proj-tab-${k}`)?.classList.toggle("hidden", k !== tab);
  }
  if (tab === "discussions" && state.currentProject) {
    loadProjectDiscussions();
  }
}

function populateProjectVersionFilters() {
  const mcSet = new Set();
  const ldrSet = new Set();
  for (const v of state.currentProjectVersions) {
    for (const g of v.gameVersions || []) mcSet.add(g);
    for (const l of v.loaders || []) ldrSet.add(l);
  }
  const mcSel = el("proj-ver-mc-filter");
  mcSel.innerHTML =
    `<option value="">${escapeHtml(t(state.lang, "lblAllMcVersions"))}</option>` +
    Array.from(mcSet)
      .slice(0, 40)
      .map((m) => `<option value="${escapeHtml(m)}">${escapeHtml(m)}</option>`)
      .join("");

  const ldrSel = el("proj-ver-loader-filter");
  const loaders = Array.from(ldrSet);
  ldrSel.classList.toggle("hidden", loaders.length === 0);
  ldrSel.innerHTML =
    `<option value="">${escapeHtml(t(state.lang, "lblAllLoaders"))}</option>` +
    loaders.map((l) => `<option value="${escapeHtml(l)}">${escapeHtml(formatCategoryLabel(l))}</option>`).join("");
}

function getFilteredProjectVersions() {
  const mc = el("proj-ver-mc-filter").value;
  const ldr = el("proj-ver-loader-filter").value;
  return state.currentProjectVersions.filter((v) => {
    if (mc && !(v.gameVersions || []).includes(mc)) return false;
    if (ldr && !(v.loaders || []).includes(ldr)) return false;
    return true;
  });
}

function renderProjectVersions() {
  el("proj-ver-view-table").className = `btn btn-sm ${state.projVerViewMode === "table" ? "btn-primary" : "btn-secondary"}`;
  el("proj-ver-view-list").className = `btn btn-sm ${state.projVerViewMode === "list" ? "btn-primary" : "btn-secondary"}`;

  const list = el("proj-versions-list");
  const filtered = getFilteredProjectVersions();
  if (filtered.length === 0) {
    list.innerHTML = `<div class="subtext" style="padding: 18px; text-align: center;">No matching versions found.</div>`;
    el("proj-ver-pagination").innerHTML = "";
    return;
  }

  const totalPages = Math.max(1, Math.ceil(filtered.length / PROJ_VER_PAGE_SIZE));
  state.projVerPage = Math.min(Math.max(1, state.projVerPage), totalPages);
  const start = (state.projVerPage - 1) * PROJ_VER_PAGE_SIZE;
  const pageItems = filtered.slice(start, start + PROJ_VER_PAGE_SIZE);
  const btnLabel =
    state.currentProject?.projectType === "modpack"
      ? t(state.lang, "btnInstallModpack")
      : t(state.lang, "btnInstallVersion");
  const title = state.currentProject?.title || "Project";

  if (state.projVerViewMode === "table") {
    list.className = "";
    list.innerHTML = `
      <div style="overflow-x: auto;">
        <table class="ver-table">
          <thead>
            <tr>
              <th>${escapeHtml(t(state.lang, "colVersion"))}</th>
              <th>${escapeHtml(t(state.lang, "colMcVer"))}</th>
              <th>${escapeHtml(t(state.lang, "colLoader"))}</th>
              <th>${escapeHtml(t(state.lang, "colDate"))}</th>
              <th>${escapeHtml(t(state.lang, "colSize"))}</th>
              <th style="text-align: right;">${escapeHtml(t(state.lang, "colAction"))}</th>
            </tr>
          </thead>
          <tbody>
            ${pageItems
              .map(
                (v) => `
                  <tr>
                    <td>
                      <strong style="display: block;">${escapeHtml(v.name || v.versionNumber)}</strong>
                      <span class="mono" style="font-size: 11.5px; color: var(--text-dim);">${escapeHtml(v.versionNumber)}</span>
                    </td>
                    <td>${escapeHtml((v.gameVersions || []).slice(0, 3).join(", "))}${(v.gameVersions || []).length > 3 ? ` +${v.gameVersions.length - 3}` : ""}</td>
                    <td>${escapeHtml((v.loaders || []).join(", ") || "None")}</td>
                    <td class="mono" style="font-size: 12.5px; color: var(--text-muted);">${escapeHtml(formatDateShort(v.datePublished))}</td>
                    <td class="mono" style="font-size: 12.5px; color: var(--text-muted);">${formatBytes(v.fileSize)}</td>
                    <td style="text-align: right;">
                      <button type="button" class="btn btn-primary btn-sm"
                        data-install-ver="${escapeHtml(v.id)}"
                        data-install-plat="${escapeHtml(v.platform)}"
                        data-install-url="${escapeHtml(v.downloadUrl || "")}"
                        data-install-manual="${escapeHtml(v.manualUrl || "")}"
                        data-install-name="${escapeHtml(title)}">${escapeHtml(btnLabel)}</button>
                    </td>
                  </tr>`
              )
              .join("")}
          </tbody>
        </table>
      </div>`;
  } else {
    list.className = "item-list";
    list.innerHTML = pageItems
      .map(
        (v) => `
          <div class="list-row">
            <div class="list-row-text">
              <strong>${escapeHtml(v.name || v.versionNumber)} <span class="mono" style="font-size: 12px; color: var(--text-dim);">${escapeHtml(v.versionNumber)}</span></strong>
              <p>${escapeHtml((v.gameVersions || []).slice(0, 6).join(", "))}${v.loaders?.length ? ` · ${escapeHtml(v.loaders.join(", "))}` : ""} · ${escapeHtml(formatDateShort(v.datePublished))} · ${formatBytes(v.fileSize)}</p>
            </div>
            <button type="button" class="btn btn-primary btn-sm"
              data-install-ver="${escapeHtml(v.id)}"
              data-install-plat="${escapeHtml(v.platform)}"
              data-install-url="${escapeHtml(v.downloadUrl || "")}"
              data-install-manual="${escapeHtml(v.manualUrl || "")}"
              data-install-name="${escapeHtml(title)}">${escapeHtml(btnLabel)}</button>
          </div>`
      )
      .join("");
  }

  renderPaginationBar("proj-ver-pagination", state.projVerPage, totalPages, "data-proj-ver-page");
}

function renderProjectChangelogs() {
  const list = el("proj-changelogs-list");
  const withLogs = state.currentProjectVersions.filter((v) => v.changelog && v.changelog.trim().length > 0);
  if (withLogs.length === 0) {
    list.innerHTML = `<div class="subtext" style="padding: 18px; text-align: center;">${escapeHtml(t(state.lang, "noChangelogs"))}</div>`;
    el("proj-cl-pagination").innerHTML = "";
    return;
  }

  const totalPages = Math.max(1, Math.ceil(withLogs.length / PROJ_CL_PAGE_SIZE));
  state.projClPage = Math.min(Math.max(1, state.projClPage), totalPages);
  const start = (state.projClPage - 1) * PROJ_CL_PAGE_SIZE;
  const pageItems = withLogs.slice(start, start + PROJ_CL_PAGE_SIZE);

  list.innerHTML = pageItems
    .map(
      (v) => `
        <article class="card" style="background: var(--bg-1); padding: 15px;">
          <div style="display: flex; flex-wrap: wrap; justify-content: space-between; gap: 8px; margin-bottom: 8px; padding-bottom: 8px; border-bottom: 1px solid var(--border);">
            <div>
              <strong style="font-size: 15px;">${escapeHtml(v.name || v.versionNumber)}</strong>
              <span class="mono badge" style="margin-left: 8px;">${escapeHtml(v.versionNumber)}</span>
            </div>
            <div class="actions-row">
              ${(v.gameVersions || []).slice(0, 3).map((g) => `<span class="badge badge-crimson">${escapeHtml(g)}</span>`).join("")}
              <span class="mono" style="font-size: 12px; color: var(--text-dim);">${escapeHtml(formatDateShort(v.datePublished))}</span>
            </div>
          </div>
          <div class="markdown-prose" style="font-size: 13.5px;">${sanitizeAndRenderProse(v.changelog, "markdown")}</div>
        </article>`
    )
    .join("");

  renderPaginationBar("proj-cl-pagination", state.projClPage, totalPages, "data-proj-cl-page");
}

async function loadProjectDiscussions() {
  const detail = state.currentProject;
  if (!detail) return;
  const key = `${detail.id}|${detail.issuesUrl || ""}|${detail.sourceUrl || ""}`;
  if (state.discussionsLoadedKey === key) return;

  const wrap = el("proj-discussions-wrap");
  wrap.innerHTML = `<div class="subtext">Loading real discussions &amp; issues from GitHub...</div>`;
  try {
    const resp = await invoke("get_project_discussions", {
      issuesUrl: detail.issuesUrl || null,
      sourceUrl: detail.sourceUrl || null,
    });
    state.discussionsLoadedKey = key;

    if (resp.note === "no_github") {
      wrap.innerHTML = `
        <div class="notice-box">
          <p style="margin: 0 0 10px;">${escapeHtml(t(state.lang, "discNoGitHub"))}</p>
          <div class="actions-row">
            <button type="button" class="btn btn-primary btn-sm" data-open-ext="${escapeHtml(detail.webUrl)}">Modrinth Page ↗</button>
            ${detail.discordUrl ? `<button type="button" class="btn btn-secondary btn-sm" data-open-ext="${escapeHtml(detail.discordUrl)}">Discord ↗</button>` : ""}
          </div>
        </div>`;
      return;
    }

    if (resp.note === "rate_limited") {
      wrap.innerHTML = `
        <div class="notice-box">
          <p style="margin: 0 0 10px;">${escapeHtml(t(state.lang, "discRateLimited"))}</p>
          ${resp.repoUrl ? `<button type="button" class="btn btn-primary btn-sm" data-open-ext="${escapeHtml(resp.repoUrl)}">${escapeHtml(t(state.lang, "discOpenGitHub"))}</button>` : ""}
        </div>`;
      return;
    }

    const headerHtml = resp.repoSlug
      ? `<div class="toolbar-row" style="margin-bottom: 12px;">
           <strong class="mono" style="font-size: 13.5px;">github.com/${escapeHtml(resp.repoSlug)}</strong>
           <button type="button" class="btn btn-secondary btn-sm" data-open-ext="${escapeHtml(resp.repoUrl)}">${escapeHtml(t(state.lang, "discOpenGitHub"))}</button>
         </div>`
      : "";

    if (!resp.items || resp.items.length === 0) {
      wrap.innerHTML = `${headerHtml}<div class="subtext">${escapeHtml(t(state.lang, "discEmpty"))}</div>`;
      return;
    }

    wrap.innerHTML =
      headerHtml +
      `<div class="item-list">
        ${resp.items
          .map(
            (it) => `
              <div class="list-row clickable" data-open-ext="${escapeHtml(it.htmlUrl)}" style="align-items: flex-start;">
                <div class="list-row-main" style="align-items: flex-start;">
                  ${it.authorAvatar ? `<img class="player-head head-md" src="${escapeHtml(it.authorAvatar)}" loading="lazy" alt="" style="border-radius: 50%;" />` : ""}
                  <div class="list-row-text" style="white-space: normal;">
                    <div style="display: flex; flex-wrap: wrap; align-items: center; gap: 7px;">
                      <span class="badge ${it.state === "open" ? "badge-emerald" : "badge-crimson"}">${escapeHtml(it.state === "open" ? t(state.lang, "discOpen") : t(state.lang, "discClosed"))}</span>
                      <span class="mono" style="font-size: 12px; color: var(--text-dim);">#${it.number}</span>
                      <strong style="white-space: normal;">${escapeHtml(it.title)}</strong>
                    </div>
                    ${it.bodyExcerpt ? `<p style="white-space: normal; margin-top: 5px; color: var(--text-muted);">${escapeHtml(it.bodyExcerpt)}</p>` : ""}
                    <div style="display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 6px; font-size: 12px; color: var(--text-dim);">
                      <span>${escapeHtml(it.author)}</span>
                      <span>· ${escapeHtml(formatDateShort(it.updatedAt))}</span>
                      <span>· ${escapeHtml(t(state.lang, "discCommentsCount", { n: it.commentsCount }))}</span>
                      ${(it.labels || []).map((lb) => `<span class="badge">${escapeHtml(lb)}</span>`).join("")}
                    </div>
                  </div>
                </div>
              </div>`
          )
          .join("")}
      </div>`;
  } catch (err) {
    wrap.innerHTML = `<div class="notice-box notice-error">${escapeHtml(err)}</div>`;
  }
}

async function installVersionAction({ platform, versionId, downloadUrl, manualUrl, title }) {
  const projId = state.currentProject?.id || null;
  if (projId && state.installingProjects.has(projId)) return;
  const projType = state.currentProject?.projectType || state.modhubType || "mod";
  const taskId = makeTaskId("install");
  registerTaskRetry(taskId, title, () =>
    installVersionAction({ platform, versionId, downloadUrl, manualUrl, title })
  );
  if (projId) {
    state.installingProjects.set(projId, { taskId, title, percent: 0, stage: "downloading" });
    syncProjectInstallUI(projId);
  }

  if (projType === "modpack") {
    if (!downloadUrl) {
      if (projId) {
        state.installingProjects.delete(projId);
        syncProjectInstallUI(projId);
      }
      clearTaskOnSuccess(taskId);
      if (manualUrl) await openUrlInBrowser(manualUrl);
      return;
    }
    try {
      const res = await invoke("install_remote_modpack", {
        downloadUrl,
        packName: title,
        iconUrl: state.currentProject?.iconUrl || null,
        taskId,
      });
      await reloadCoreState();
      const count = res?.installedFiles?.length || 0;
      clearTaskOnSuccess(taskId);
      showToast(`Installed modpack ${title} (${count} file${count === 1 ? "" : "s"})`, "ok");
      showBlockedModsIfAny(res, res?.instanceId);
      if (res.instanceId) await openInstanceDetail(res.instanceId);
    } catch (err) {
      if (String(err).toLowerCase().includes("cancelled")) {
        clearTaskOnSuccess(taskId);
        showToast("Download cancelled", "ok");
      } else {
        recordFailedTask(taskId, title, err);
        showToast(formatFriendlyDownloadError(err), "err");
      }
    } finally {
      if (projId) {
        state.installingProjects.delete(projId);
        syncProjectInstallUI(projId);
      }
      clearActiveTask(taskId);
    }
    return;
  }

  const instId = el("proj-target-inst").value || el("discover-target-inst").value;
  if (!instId) {
    if (projId) {
      state.installingProjects.delete(projId);
      syncProjectInstallUI(projId);
    }
    showToast("Create a profile first before installing mods.", "err");
    return;
  }
  const kind =
    projType === "shader"
      ? "shaderpacks"
      : projType === "resourcepack"
      ? "resourcepacks"
      : projType === "datapack"
      ? "datapacks"
      : "mods";

  const worldName =
    projType === "datapack" && instId === state.workshopReturnInstanceId
      ? state.dpWorldTarget || null
      : null;

  try {
    let res;
    if (platform === "curseforge") {
      const modId = parseCurseForgeNumericId(state.currentProject?.id, "first") || parseCurseForgeNumericId(versionId, "first");
      const fileId = parseCurseForgeNumericId(versionId, "last");
      if (!modId || !fileId) {
        throw new Error("Invalid CurseForge project/file identifier.");
      }
      res = await invoke("install_curseforge_content", {
        instanceId: instId,
        modId,
        fileId,
        kind,
        installDeps: true,
        taskId,
      });
    } else {
      res = await invoke("install_modrinth_content", {
        instanceId: instId,
        versionId,
        kind,
        worldName,
        installDeps: true,
        taskId,
      });
    }
    await refreshInstalledProjectIds();
    const inst = state.instances.find((i) => i.id === instId);
    const targetLabel = inst?.name || instId;
    clearTaskOnSuccess(taskId);
    showToast(`Installed ${(res?.installedFiles || []).join(", ")} → ${targetLabel}`, "ok");
    showBlockedModsIfAny(res, instId);
  } catch (err) {
    if (String(err).toLowerCase().includes("cancelled")) {
      clearTaskOnSuccess(taskId);
      showToast("Download cancelled", "ok");
    } else {
      recordFailedTask(taskId, title, err);
      showToast(formatFriendlyDownloadError(err), "err");
    }
  } finally {
    if (projId) {
      state.installingProjects.delete(projId);
      syncProjectInstallUI(projId);
    }
    clearActiveTask(taskId);
  }
}

// =========================================================
// Skins & Capes Studio (MC Launcher Sync + Visual Cape Wardrobe)
// =========================================================

function applySkinOuterLayer() {
  const show = el("skin-outer-layer-chk") ? el("skin-outer-layer-chk").checked : true;
  const sk = state.skinViewer?.playerObject?.skin;
  if (sk) {
    for (const part of ["head", "body", "leftArm", "rightArm", "leftLeg", "rightLeg"]) {
      if (sk[part]?.outerLayer) sk[part].outerLayer.visible = show;
    }
  }
}

function applySkinViewerFacing() {
  // Camera orbits smoothly around the player in the 3D lobby; keep player facing forward
  const p = state.skinViewer?.playerObject;
  if (p) {
    p.rotation.y = 0;
  }
}

function getEffectiveCapeId() {
  return state.pendingCapeId !== undefined ? state.pendingCapeId || null : state.activeCapeId || null;
}

function hasWardrobePendingChanges() {
  const active = state.accounts.find((a) => a.active) || state.accounts[0];
  const skinChanged = Boolean(state.selectedSkinId || state.selectedDefaultSkinId);
  const capeChanged =
    state.pendingCapeId !== undefined && (state.pendingCapeId || null) !== (state.activeCapeId || null);
  const variantChanged = Boolean(active && state.skinVariant && active.skinVariant && state.skinVariant !== active.skinVariant);
  return skinChanged || capeChanged || variantChanged;
}

function syncWardrobeHeaderAndSave() {
  const active = state.accounts.find((a) => a.active) || state.accounts[0];
  const isMsa = active?.kind === "msa";
  const effCapeId = getEffectiveCapeId();
  const effCape = state.msaCapes.find((c) => c.id === effCapeId);
  if (effCapeId) state.lastEnabledCapeId = effCapeId;

  const capeSw = el("wardrobe-cape-switch");
  const capeSub = el("wardrobe-cape-sub");
  if (capeSw) {
    capeSw.setAttribute("aria-checked", String(Boolean(effCapeId)));
    capeSw.disabled = !isMsa || state.msaCapes.length === 0;
  }
  if (capeSub) {
    capeSub.textContent = effCape ? effCape.alias || effCape.id : isMsa ? "None" : "Microsoft only";
  }

  const elySw = el("wardrobe-elytra-switch");
  const elySub = el("wardrobe-elytra-sub");
  const isEly = state.capeBackMode === "elytra";
  if (elySw) {
    elySw.setAttribute("aria-checked", String(isEly));
    elySw.disabled = !effCapeId;
  }
  if (elySub) elySub.textContent = isEly ? "Elytra" : "Cape";

  const previewBar = el("wardrobe-preview-bar");
  const previewTxt = el("wardrobe-preview-text");
  const saveBtn = el("wardrobe-save-btn");
  const dirty = hasWardrobePendingChanges();
  if (saveBtn) saveBtn.disabled = !dirty;

  if (previewBar && previewTxt) {
    if (!dirty) {
      previewBar.classList.add("hidden");
    } else {
      const parts = [];
      if (state.selectedDefaultSkinId) {
        const spec = DEFAULT_SKIN_SPECS.find((s) => s.id === state.selectedDefaultSkinId);
        if (spec) parts.push(spec.name);
      } else if (state.selectedSkinId) {
        const sk = state.skins.find((s) => s.id === state.selectedSkinId);
        if (sk) parts.push(sk.name);
      }
      if (state.pendingCapeId !== undefined && (state.pendingCapeId || null) !== (state.activeCapeId || null)) {
        parts.push(effCape ? `${effCape.alias || effCape.id} Cape` : "No Cape");
      }
      if (parts.length === 0) {
        parts.push(`${state.skinVariant === "slim" ? "Slim" : "Classic"} model`);
      }
      previewTxt.textContent = `Previewing ${parts.join(", ")} · Click Save`;
      previewBar.classList.remove("hidden");
    }
  }

  const footCnt = el("wardrobe-footer-count");
  if (footCnt) {
    if (state.wardrobeTab === "capes") {
      footCnt.textContent = `${state.msaCapes.length} Official ${state.msaCapes.length === 1 ? "Cape" : "Capes"}`;
    } else {
      const total = state.skins.length + DEFAULT_SKIN_SPECS.length;
      footCnt.textContent = `${total} Skins`;
    }
  }
}

function setWardrobeTab(tab, moveCamera = true) {
  const next = tab === "capes" ? "capes" : "skins";
  state.wardrobeTab = next;
  for (const b of document.querySelectorAll("[data-wardrobe-tab]")) {
    const on = b.getAttribute("data-wardrobe-tab") === next;
    b.classList.toggle("active", on);
    b.setAttribute("aria-selected", String(on));
  }
  el("wardrobe-panel-skins")?.classList.toggle("hidden", next !== "skins");
  el("wardrobe-panel-capes")?.classList.toggle("hidden", next !== "capes");
  syncWardrobeHeaderAndSave();
  if (moveCamera) {
    state.skinLobby?.moveToPreset?.(next);
  }
}

function updateCapeBackModeButtons() {
  syncWardrobeHeaderAndSave();
}

async function loadCapeSafely(capeDataUrl) {
  if (!state.skinViewer) return;
  try {
    if (capeDataUrl) {
      await state.skinViewer.loadCape(capeDataUrl, {
        backEquipment: state.capeBackMode || "cape",
      });
    } else {
      state.skinViewer.resetCape();
    }
  } catch (err) {
    console.warn("Failed to load cape texture:", err);
    try {
      state.skinViewer.resetCape();
    } catch {}
  }
}

async function renderCapesSection(capes = [], activeCapeId = null, warning = null, isMsa = false) {
  const countEl = el("skin-capes-count");
  const noteEl = el("skin-capes-note");
  const gridEl = el("skin-capes-grid");

  if (!isMsa) {
    if (countEl) countEl.textContent = "0";
    if (noteEl) {
      noteEl.textContent = t(state.lang, "capesMsaOnlyHint");
      noteEl.classList.remove("hidden");
    }
    if (gridEl) {
      gridEl.innerHTML = `<div class="wardrobe-empty">Sign in with a Microsoft Account to equip official Minecraft capes.</div>`;
    }
    syncWardrobeHeaderAndSave();
    return;
  }

  if (countEl) countEl.textContent = String(capes.length);

  if (capes.length === 0) {
    if (noteEl) {
      noteEl.textContent = warning || t(state.lang, "capesEmptyHint");
      noteEl.classList.remove("hidden");
    }
    if (gridEl) gridEl.innerHTML = `<div class="wardrobe-empty">No official capes unlocked on this account yet.</div>`;
    syncWardrobeHeaderAndSave();
    return;
  }

  if (noteEl) {
    if (warning) {
      noteEl.textContent = warning;
      noteEl.classList.remove("hidden");
    } else {
      noteEl.classList.add("hidden");
    }
  }

  if (!gridEl) return;
  const q = (state.capeSearchQuery || "").trim().toLowerCase();
  const filtered = q
    ? capes.filter((c) => `${c.alias || ""} ${c.id || ""}`.toLowerCase().includes(q))
    : capes;

  const thumbs = await Promise.all(
    filtered.map(async (c) => {
      if (!c.dataUrl) return "";
      let th = state.capeThumbCache.get(c.dataUrl);
      if (!th) {
        th = await renderCapeFrontThumbnail(c.dataUrl);
        if (th) state.capeThumbCache.set(c.dataUrl, th);
      }
      return th;
    })
  );

  const effCapeId = getEffectiveCapeId();
  const noneActive = !activeCapeId;
  const nonePreview = state.pendingCapeId === "" && Boolean(activeCapeId);
  const noneCard = !q
    ? `
      <button type="button" class="wardrobe-card ${nonePreview ? "is-preview" : !effCapeId ? "is-active" : ""}" data-equip-cape="">
        <div class="wardrobe-card-thumb">
          <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="rgba(255,255,255,0.45)" stroke-width="2"><circle cx="12" cy="12" r="9"/><line x1="5.6" y1="5.6" x2="18.4" y2="18.4"/></svg>
        </div>
        <div class="wardrobe-card-name">${escapeHtml(t(state.lang, "capeNone"))}</div>
        <div class="wardrobe-card-meta">
          <span class="wardrobe-pill-tag ${nonePreview ? "is-preview" : noneActive ? "is-active" : ""}">${nonePreview ? "Preview" : noneActive ? "Active" : "Hide"}</span>
        </div>
      </button>`
    : "";

  gridEl.innerHTML =
    noneCard +
    filtered
      .map((c, idx) => {
        const isEquipped = activeCapeId === c.id;
        const isPreview = state.pendingCapeId !== undefined && state.pendingCapeId === c.id && !isEquipped;
        const isSelected = effCapeId === c.id;
        const thumb = thumbs[idx];
        const tagText = isPreview ? "Preview" : isEquipped ? "Active" : "Owned";
        const tagCls = isPreview ? "is-preview" : isEquipped ? "is-active" : "";
        return `
          <button type="button" class="wardrobe-card ${isPreview ? "is-preview" : isSelected ? "is-active" : ""}" data-equip-cape="${escapeHtml(c.id)}" title="${escapeHtml(c.alias || c.id)}">
            <div class="wardrobe-card-thumb">
              ${thumb ? `<img src="${thumb}" alt="${escapeHtml(c.alias || c.id)}" />` : `<span class="subtext" style="margin:0;">?</span>`}
            </div>
            <div class="wardrobe-card-name">${escapeHtml(c.alias || c.id)}</div>
            <div class="wardrobe-card-meta">
              <span class="wardrobe-pill-tag ${tagCls}">${tagText}</span>
            </div>
          </button>`;
      })
      .join("");
  syncWardrobeHeaderAndSave();
}

async function applyMsaProfileToWardrobe(prof, active, { updateSkin = true } = {}) {
  const isMsa = active?.kind === "msa";
  state.capeOwnerAccountId = active?.id || null;
  state.msaCapes = prof.capes || [];
  state.activeCapeId = prof.activeCapeId || null;
  if (state.activeCapeId) state.lastEnabledCapeId = state.activeCapeId;
  if (active) {
    active.capeId = prof.activeCapeId || null;
    if (prof.variant) active.skinVariant = prof.variant;
  }

  await renderCapesSection(state.msaCapes, state.activeCapeId, prof.warning || null, isMsa);
  const effCapeId = getEffectiveCapeId();
  const effCape = state.msaCapes.find((c) => c.id === effCapeId);
  await loadCapeSafely(effCape?.dataUrl || prof.activeCapeDataUrl || null);

  if (updateSkin && state.skinViewer) {
    state.skinVariant = prof.variant || state.skinVariant || "classic";
    updateSkinVariantButtons();
    const targetSrc = prof.skinDataUrl || deterministicDefaultSkin(active?.uuid || active?.username).src;
    await state.skinViewer.loadSkin(targetSrc, {
      model: state.skinVariant === "slim" ? "slim" : "default",
    });
    applySkinOuterLayer();
  }

  if (prof.skinDataUrl && active) {
    const head = await extractPlayerHeadDataUrl(prof.skinDataUrl, active.username);
    state.headCache.set(active.id, head);
    refreshAllAccountHeadImgs(active.id, head);
  }
  syncWardrobeHeaderAndSave();
}

async function previewMsaCape(capeId) {
  const active = state.accounts.find((a) => a.active);
  if (!active || active.kind !== "msa") {
    showToast("Sign in with a Microsoft Account to preview official capes.", "err");
    return;
  }
  const targetCapeId = capeId || "";
  state.pendingCapeId = targetCapeId === (state.activeCapeId || "") ? undefined : targetCapeId;
  const chosen = state.msaCapes.find((c) => c.id === targetCapeId);
  await loadCapeSafely(chosen?.dataUrl || null);
  state.skinLobby?.moveToPreset?.("capes");
  await renderCapesSection(state.msaCapes, state.activeCapeId, null, true);
}

async function equipMsaCape(capeId) {
  await previewMsaCape(capeId);
}

async function resetWardrobePending() {
  state.selectedSkinId = null;
  state.selectedDefaultSkinId = null;
  state.pendingCapeId = undefined;
  const active = state.accounts.find((a) => a.active) || state.accounts[0];
  if (active) {
    state.skinVariant = active.skinVariant || "classic";
    updateSkinVariantButtons();
    const fallbackSrc = deterministicDefaultSkin(active.uuid || active.username).src;
    try {
      const cachedUrl = await invoke("get_account_skin_data_url", { accountId: active.id });
      if (state.skinViewer) {
        await state.skinViewer.loadSkin(cachedUrl || fallbackSrc, {
          model: state.skinVariant === "slim" ? "slim" : "default",
        });
      }
    } catch {
      if (state.skinViewer) {
        await state.skinViewer.loadSkin(fallbackSrc, {
          model: state.skinVariant === "slim" ? "slim" : "default",
        });
      }
    }
    applySkinOuterLayer();
    const activeCape = state.msaCapes.find((c) => c.id === state.activeCapeId);
    await loadCapeSafely(activeCape?.dataUrl || null);
  }
  await Promise.all([
    renderSkinLibrary(),
    renderDefaultSkinGrid(),
    renderCapesSection(state.msaCapes, state.activeCapeId, null, active?.kind === "msa"),
  ]);
  syncWardrobeHeaderAndSave();
}

async function saveWardrobePending() {
  const active = state.accounts.find((a) => a.active) || state.accounts[0];
  if (!active) {
    showToast("Sign in or add an account first.", "err");
    return;
  }
  const saveBtn = el("wardrobe-save-btn");
  const runSave = async () => {
    let savedAny = false;
    let skinToasted = false;
    // 1. Save pending skin (default or saved)
    if (state.selectedDefaultSkinId) {
      await equipDefaultSkin(state.selectedDefaultSkinId, null);
      savedAny = true;
      skinToasted = true;
    } else if (state.selectedSkinId) {
      await applySavedSkinById(state.selectedSkinId, state.skinVariant, null);
      savedAny = true;
      skinToasted = true;
    } else if (active.skinVariant && state.skinVariant !== active.skinVariant) {
      const fallback = state.skins[0];
      if (fallback) {
        await applySavedSkinById(fallback.id, state.skinVariant, null);
        savedAny = true;
        skinToasted = true;
      }
    }

    // 2. Save pending Mojang official cape
    if (state.pendingCapeId !== undefined && active.kind === "msa") {
      const targetCapeId = state.pendingCapeId || null;
      const prof = await invoke("set_msa_cape", {
        accountId: active.id,
        capeId: targetCapeId,
      });
      state.pendingCapeId = undefined;
      await applyMsaProfileToWardrobe(prof, active, { updateSkin: false });
      savedAny = true;
    }

    state.selectedSkinId = null;
    state.selectedDefaultSkinId = null;
    state.pendingCapeId = undefined;
    await Promise.all([
      renderSkinLibrary(),
      renderDefaultSkinGrid(),
      renderCapesSection(state.msaCapes, state.activeCapeId, null, active.kind === "msa"),
    ]);
    syncWardrobeHeaderAndSave();
    if (savedAny) {
      state.skinLobby?.triggerWave?.(1.8);
      if (!skinToasted) showToast("Wardrobe saved to account", "ok");
    }
  };

  try {
    if (window.ConquestUX?.runMorphButton && saveBtn) {
      await window.ConquestUX.runMorphButton(saveBtn, runSave, {
        loadingLabel: "Saving",
        doneLabel: "Saved",
        resetMs: 1200,
      });
    } else {
      await runSave();
    }
  } catch (err) {
    showToast(err, "err");
  }
}

let skin3dScriptsPromise = null;
function loadClassicScriptOnce(src) {
  return new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = src;
    s.onload = () => resolve();
    s.onerror = () => reject(new Error(`Failed to load ${src}`));
    document.head.appendChild(s);
  });
}

function ensureSkin3dScriptsLoaded() {
  if (window.skinview3d && window.ConquestSkinLobby) return Promise.resolve();
  if (!skin3dScriptsPromise) {
    skin3dScriptsPromise = loadClassicScriptOnce("vendor/skinview3d.bundle.js")
      .then(() => loadClassicScriptOnce("skin_lobby3d.js"))
      .catch((err) => {
        skin3dScriptsPromise = null;
        throw err;
      });
  }
  return skin3dScriptsPromise;
}

async function initOrRefreshSkinStudio(forceNetwork = false) {
  const seq = ++state.skinSyncSeq;
  try {
    await ensureSkin3dScriptsLoaded();
  } catch {}
  if (seq !== state.skinSyncSeq) return;
  const canvas = el("skin-3d-canvas");
  const stage = el("skin-3d-stage");
  const active = state.accounts.find((a) => a.active) || state.accounts[0];

  if (!state.skinViewer && window.skinview3d && canvas) {
    state.selectedSkinId = null;
    state.selectedDefaultSkinId = null;
    canvas.addEventListener(
      "webglcontextlost",
      (ev) => {
        ev.preventDefault();
        if (state.activeView === "skins") {
          disposeSkinViewer();
          setTimeout(() => {
            if (state.activeView === "skins" && !state.skinViewer) {
              initOrRefreshSkinStudio(false);
            }
          }, 260);
        }
      },
      { once: true }
    );
    const rect = stage?.getBoundingClientRect();
    state.skinViewer = new window.skinview3d.SkinViewer({
      canvas,
      width: Math.max(320, Math.round(rect?.width || 960)),
      height: Math.max(320, Math.round(rect?.height || 640)),
    });
    if (window.ConquestSkinLobby?.attachLobby) {
      const texPromise = invoke("get_minecraft_lobby_textures").catch(() => null);
      state.skinLobby = window.ConquestSkinLobby.attachLobby(
        state.skinViewer,
        stage,
        active?.username || "Player",
        texPromise
      );
    }
    applySkinAnimation(state.skinAnim || "idle");
  }
  state.skinLobby?.setNametag?.(active?.username || "Player");
  requestAnimationFrame(() => state.skinLobby?.syncSize?.());
  syncSkinViewerPauseState();
  applySkinViewerFacing();
  setWardrobeTab(state.wardrobeTab || "skins", false);

  const isMsa = active?.kind === "msa";
  const sameOwner = active && state.capeOwnerAccountId === active.id;
  if (!sameOwner) {
    state.selectedSkinId = null;
    state.selectedDefaultSkinId = null;
    state.pendingCapeId = undefined;
  }
  if (!sameOwner || !isMsa) {
    state.msaCapes = [];
    state.activeCapeId = null;
    state.pendingCapeId = undefined;
    await renderCapesSection([], null, null, isMsa);
  } else {
    await renderCapesSection(state.msaCapes, state.activeCapeId, null, true);
  }

  await invoke("sync_minecraft_launcher_skins", { autoOnce: true }).catch(() => null);
  if (seq !== state.skinSyncSeq) return;

  // Instant first paint from local disk/memory cache while portraits & network load
  if (active && state.skinViewer && !state.selectedSkinId && !state.selectedDefaultSkinId) {
    state.skinVariant = active.skinVariant || "classic";
    updateSkinVariantButtons();
    const fallbackSrc = deterministicDefaultSkin(active.uuid || active.username).src;
    try {
      const cachedUrl = await invoke("get_account_skin_data_url", { accountId: active.id });
      if (seq !== state.skinSyncSeq) return;
      await state.skinViewer.loadSkin(cachedUrl || fallbackSrc, {
        model: state.skinVariant === "slim" ? "slim" : "default",
      });
      applySkinOuterLayer();
    } catch {
      await state.skinViewer.loadSkin(fallbackSrc, {
        model: state.skinVariant === "slim" ? "slim" : "default",
      });
      applySkinOuterLayer();
    }
  } else if (!active && state.skinViewer) {
    await state.skinViewer.loadSkin(DEFAULT_SKIN_SPECS[0].src, { model: "default" });
    applySkinOuterLayer();
  }

  try {
    state.skins = await invoke("list_skins");
  } catch {
    state.skins = [];
  }
  await Promise.all([renderSkinLibrary(), renderDefaultSkinGrid()]);
  syncWardrobeHeaderAndSave();

  // Refresh official Mojang skin & capes asynchronously without blocking UI render
  if (active) {
    const syncMojang = async () => {
      try {
        const prof = await invoke("get_msa_skin_profile", { accountId: active.id });
        if (seq !== state.skinSyncSeq) return;
        const userPickedAnother = Boolean(state.selectedSkinId || state.selectedDefaultSkinId);
        await applyMsaProfileToWardrobe(prof, active, { updateSkin: !userPickedAnother });
        if (seq !== state.skinSyncSeq) return;
        try {
          state.skins = await invoke("list_skins");
          await renderSkinLibrary();
        } catch {}
      } catch (err) {
        console.warn("Mojang skin profile sync warning:", err);
      }
    };
    if (forceNetwork) await syncMojang();
    else syncMojang();
  }
}

function resetPlayerPose(playerObj) {
  if (!playerObj) return;
  playerObj.resetJoints?.();
  playerObj.position.set(0, 0, 0);
  playerObj.rotation.set(0, 0, 0);
}

function applySkinAnimation(mode) {
  state.skinAnim = mode;
  for (const b of document.querySelectorAll(".skin-anim-btn")) {
    const active = b.getAttribute("data-anim") === mode;
    b.classList.toggle("active", active);
  }
  const v = state.skinViewer;
  if (!v || !window.skinview3d) return;

  resetPlayerPose(v.playerObject);

  if (mode === "pause") {
    v.animation = null;
  } else if (mode === "wave") {
    v.animation =
      window.ConquestSkinLobby?.createWaveAnimation?.() ||
      new window.skinview3d.IdleAnimation();
  } else if (mode === "walk") {
    v.animation = new window.skinview3d.WalkingAnimation();
  } else if (mode === "run") {
    class ConquestRunAnimation extends window.skinview3d.PlayerAnimation {
      animate(player) {
        const tVal = 8.5 * this.progress;
        player.skin.leftLeg.rotation.x = 0.82 * Math.cos(tVal + Math.PI);
        player.skin.rightLeg.rotation.x = 0.82 * Math.cos(tVal);
        player.skin.leftArm.rotation.x = 0.78 * Math.cos(tVal);
        player.skin.rightArm.rotation.x = 0.78 * Math.cos(tVal + Math.PI);
        player.skin.leftArm.rotation.z = 0.08;
        player.skin.rightArm.rotation.z = -0.08;
        player.rotation.y = state.skinLobby?.getPlayerYaw?.() ?? 0;
        player.rotation.x = 0.08;
        player.position.y = 0.22 * Math.abs(Math.sin(tVal));
        if (player.cape) {
          player.cape.rotation.x = 0.24 * Math.PI + 0.06 * Math.sin(tVal * 2);
        }
      }
    }
    v.animation = new ConquestRunAnimation();
  } else {
    v.animation = new window.skinview3d.IdleAnimation();
  }
}

function updateSkinVariantButtons() {
  const isSlim = state.skinVariant === "slim";
  el("skin-variant-classic")?.classList.toggle("active", !isSlim);
  el("skin-variant-slim")?.classList.toggle("active", isSlim);
  syncWardrobeHeaderAndSave();
}

async function fetchUrlAsDataUrl(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const blob = await res.blob();
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(new Error("Failed to read skin bytes"));
    reader.readAsDataURL(blob);
  });
}

function updateWardrobeActiveCards() {
  for (const card of document.querySelectorAll("#skin-saved-items [data-preview-skin]")) {
    const on = card.getAttribute("data-preview-skin") === state.selectedSkinId;
    card.classList.toggle("is-preview", on);
    const pill = card.querySelector(".wardrobe-pill-tag");
    if (pill) {
      pill.textContent = on ? "Preview" : card.getAttribute("data-model-label") || "Classic";
      pill.classList.toggle("is-preview", on);
    }
  }
  for (const card of document.querySelectorAll("#skin-default-grid [data-preview-default-skin]")) {
    const on = card.getAttribute("data-preview-default-skin") === state.selectedDefaultSkinId;
    card.classList.toggle("is-preview", on);
    const pill = card.querySelector(".wardrobe-pill-tag");
    if (pill) {
      pill.textContent = on ? "Preview" : "Official";
      pill.classList.toggle("is-preview", on);
    }
  }
  syncWardrobeHeaderAndSave();
}

async function getCachedSkinDataUrl(skinId) {
  if (state.skinDataUrlCache.has(skinId)) return state.skinDataUrlCache.get(skinId);
  const url = await invoke("read_skin_data_url", { id: skinId });
  state.skinDataUrlCache.set(skinId, url);
  return url;
}

async function applySavedSkinById(skinId, variant = state.skinVariant, triggerBtn = null) {
  const active = state.accounts.find((a) => a.active) || state.accounts[0];
  if (!active) {
    showToast("Sign in or add an account first.", "err");
    return;
  }
  const origText = triggerBtn?.textContent;
  if (triggerBtn) {
    triggerBtn.disabled = true;
    triggerBtn.textContent = t(state.lang, "skinApplyingBtn");
  }
  try {
    state.selectedSkinId = skinId;
    state.selectedDefaultSkinId = null;
    updateWardrobeActiveCards();

    const dataUrl = await getCachedSkinDataUrl(skinId).catch(() => "");
    if (dataUrl && state.skinViewer) {
      await state.skinViewer.loadSkin(dataUrl, { model: variant === "slim" ? "slim" : "default" });
      applySkinOuterLayer();
    }

    const updatedAcc = await invoke("apply_skin_to_account", {
      accountId: active.id,
      skinId,
      variant,
    });
    const idx = state.accounts.findIndex((a) => a.id === active.id);
    if (idx >= 0) state.accounts[idx] = updatedAcc;
    if (active.kind === "msa") {
      state.skins = await invoke("list_skins").catch(() => state.skins);
      renderSkinLibrary();
    }

    if (dataUrl) {
      const head = await extractPlayerHeadDataUrl(dataUrl, active.username);
      state.headCache.set(active.id, head);
      refreshAllAccountHeadImgs(active.id, head);
    } else {
      state.headCache.delete(active.id);
      resolveAccountHead(updatedAcc);
    }
    showToast("Skin applied successfully!", "ok");
  } catch (err) {
    showToast(err, "err");
  } finally {
    if (triggerBtn) {
      triggerBtn.disabled = false;
      triggerBtn.textContent = origText;
    }
  }
}

async function equipDefaultSkin(defaultId, triggerBtn = null) {
  const spec = DEFAULT_SKIN_SPECS.find((s) => s.id === defaultId);
  if (!spec) return;
  const active = state.accounts.find((a) => a.active) || state.accounts[0];
  if (!active) {
    showToast("Sign in or add an account first.", "err");
    return;
  }
  const origText = triggerBtn?.textContent;
  if (triggerBtn) {
    triggerBtn.disabled = true;
    triggerBtn.textContent = t(state.lang, "skinApplyingBtn");
  }
  try {
    const variant = state.skinVariant || spec.variant || "classic";
    state.selectedDefaultSkinId = spec.id;
    state.selectedSkinId = null;
    updateWardrobeActiveCards();
    if (state.skinViewer) {
      await state.skinViewer.loadSkin(spec.src, { model: variant === "slim" ? "slim" : "default" });
      applySkinOuterLayer();
    }

    const dataUrl = await fetchUrlAsDataUrl(spec.src);
    const imported = await invoke("import_skin_from_data_url", {
      dataUrl,
      name: spec.name,
      variant,
    });
    state.skinDataUrlCache.set(imported.id, dataUrl);

    const updatedAcc = await invoke("apply_skin_to_account", {
      accountId: active.id,
      skinId: imported.id,
      variant,
    });
    const idx = state.accounts.findIndex((a) => a.id === active.id);
    if (idx >= 0) state.accounts[idx] = updatedAcc;

    state.selectedSkinId = imported.id;
    state.selectedDefaultSkinId = null;
    state.skinVariant = variant;
    updateSkinVariantButtons();

    const head = await extractPlayerHeadDataUrl(dataUrl, active.username);
    state.headCache.set(active.id, head);
    refreshAllAccountHeadImgs(active.id, head);

    state.skins = await invoke("list_skins");
    await Promise.all([renderSkinLibrary(), renderDefaultSkinGrid()]);
    showToast(`Equipped ${spec.name}!`, "ok");
  } catch (err) {
    showToast(err, "err");
  } finally {
    if (triggerBtn) {
      triggerBtn.disabled = false;
      triggerBtn.textContent = origText;
    }
  }
}

async function renderSkinLibrary() {
  const box = el("skin-saved-items");
  const cntEl = el("wardrobe-saved-count");
  if (!box) return;
  const q = (state.skinSearchQuery || "").trim().toLowerCase();
  const list = q
    ? state.skins.filter((s) => `${s.name || ""} ${s.sourceUsername || ""}`.toLowerCase().includes(q))
    : state.skins;
  if (cntEl) cntEl.textContent = String(state.skins.length);
  if (list.length === 0) {
    box.innerHTML = `<div class="wardrobe-empty">${escapeHtml(q ? "No matching saved skins" : t(state.lang, "emptySkins"))}</div>`;
    syncWardrobeHeaderAndSave();
    return;
  }
  const items = await Promise.all(
    list.map(async (s) => {
      const cacheKey = `${s.id}:${s.variant}`;
      let portrait = state.skinPortraitCache.get(cacheKey);
      if (!portrait) {
        let dataUrl = "";
        try {
          dataUrl = await getCachedSkinDataUrl(s.id);
        } catch {}
        portrait = await renderFullBodySkinPortrait(dataUrl, s.variant);
        if (state.skinPortraitCache.size >= 24) {
          const oldestKey = state.skinPortraitCache.keys().next().value;
          if (oldestKey !== undefined) state.skinPortraitCache.delete(oldestKey);
        }
        state.skinPortraitCache.set(cacheKey, portrait);
      }
      return { ...s, portrait };
    })
  );
  box.innerHTML = items
    .map((s) => {
      const modelLabel = s.variant === "slim" ? tr("skinVariantSlim", "Slim") : tr("skinVariantClassic", "Classic");
      const isPrev = state.selectedSkinId === s.id;
      return `
        <div class="wardrobe-card ${isPrev ? "is-preview" : ""}" role="button" tabindex="0" data-preview-skin="${escapeHtml(s.id)}" data-model-label="${escapeHtml(modelLabel)}">
          <button type="button" class="wardrobe-del-btn" data-del-skin="${escapeHtml(s.id)}" data-del-skin-name="${escapeHtml(s.name)}" title="${escapeHtml(t(state.lang, "btnDelete"))}" aria-label="Delete skin">✕</button>
          <div class="wardrobe-card-thumb">
            <img src="${s.portrait}" alt="${escapeHtml(s.name)}" />
          </div>
          <div class="wardrobe-card-name" title="${escapeHtml(s.name)}">${escapeHtml(s.name)}</div>
          <div class="wardrobe-card-meta">
            <span class="wardrobe-pill-tag ${isPrev ? "is-preview" : ""}">${escapeHtml(isPrev ? "Preview" : modelLabel)}</span>
          </div>
        </div>`;
    })
    .join("");
  syncWardrobeHeaderAndSave();
}

async function renderDefaultSkinGrid() {
  const box = el("skin-default-grid");
  if (!box) return;
  const q = (state.skinSearchQuery || "").trim().toLowerCase();
  const list = q
    ? DEFAULT_SKIN_SPECS.filter((s) => s.name.toLowerCase().includes(q))
    : DEFAULT_SKIN_SPECS;
  if (list.length === 0) {
    box.innerHTML = `<div class="wardrobe-empty">No matching default skins</div>`;
    return;
  }
  const items = await Promise.all(
    list.map(async (spec) => {
      let portrait = state.defaultSkinPortraits.get(spec.id);
      if (!portrait) {
        portrait = await renderFullBodySkinPortrait(spec.src, spec.variant);
        state.defaultSkinPortraits.set(spec.id, portrait);
      }
      return { ...spec, portrait };
    })
  );
  box.innerHTML = items
    .map((spec) => {
      const isPrev = state.selectedDefaultSkinId === spec.id;
      return `
        <div class="wardrobe-card ${isPrev ? "is-preview" : ""}" role="button" tabindex="0" data-preview-default-skin="${escapeHtml(spec.id)}">
          <div class="wardrobe-card-thumb">
            <img src="${spec.portrait}" alt="${escapeHtml(spec.name)}" />
          </div>
          <div class="wardrobe-card-name" title="${escapeHtml(spec.name)}">${escapeHtml(spec.name)}</div>
          <div class="wardrobe-card-meta">
            <span class="wardrobe-pill-tag ${isPrev ? "is-preview" : ""}">${isPrev ? "Preview" : "Official"}</span>
          </div>
        </div>`;
    })
    .join("");
}

// =========================================================
// New Profile Modal & Authentic 81 Block Icons Picker (Cached DOM)
// =========================================================

function ensureIconPickerBuilt() {
  if (state.iconPickerBuilt) return;
  const grid = el("icon-picker-grid");
  grid.innerHTML = BLOCK_ICON_SPECS.map(
    (b) => `
      <button type="button" class="icon-tile" data-pick-icon="block:${escapeHtml(b.id)}" data-icon-search="${escapeHtml(`${b.name} ${b.id}`.toLowerCase())}" title="${escapeHtml(b.name)}">
        <img src="${getBlockIconUrl(b.id)}" loading="eager" decoding="async" alt="${escapeHtml(b.name)}" />
      </button>`
  ).join("");
  state.iconPickerBuilt = true;
}

function applyNewInstEngineUI(eng) {
  const isHorizon = eng === "horizon";
  state.newInstEngine = isHorizon ? "horizon" : "java";
  for (const p of document.querySelectorAll("#new-inst-engine-pills [data-engine]")) {
    p.classList.toggle("active", p.getAttribute("data-engine") === state.newInstEngine);
  }
  el("new-inst-loader-field")?.classList.toggle("hidden", isHorizon);
  el("new-inst-snapshots-wrap")?.classList.toggle("hidden", isHorizon);
  el("new-inst-horizon-note")?.classList.toggle("hidden", !isHorizon);
  if (isHorizon) {
    el("new-inst-loader-ver-wrap")?.classList.add("hidden");
    state.newInstLoader = "horizon";
    const verSel = el("new-inst-mc-ver");
    if (verSel) {
      let opt26 = [...verSel.options].find((o) => o.value === "26.3" || o.value.startsWith("26.3"));
      if (!opt26) {
        opt26 = document.createElement("option");
        opt26.value = "26.3";
        opt26.textContent = "26.3";
        verSel.prepend(opt26);
      }
      verSel.value = opt26.value;
      verSel.disabled = true;
    }
  } else {
    const verSel = el("new-inst-mc-ver");
    if (verSel) verSel.disabled = false;
    if (state.newInstLoader === "horizon") {
      selectNewInstLoader("vanilla");
    }
  }
}

async function openNewProfileModal() {
  state.newInstIcon = "block:conquest";
  el("new-inst-icon-preview").src = resolveInstanceIconSrc(state.newInstIcon);
  el("new-inst-name").value = "";
  el("new-inst-snapshots").checked = false;
  el("new-inst-launch-after").checked = Boolean(state.settings?.launchAfterInstall);
  applyNewInstEngineUI("java");
  selectNewInstLoader("vanilla");
  openModal("new-inst-modal");
  await populateNewInstMcVersions();
}

async function populateNewInstMcVersions() {
  const sel = el("new-inst-mc-ver");
  sel.innerHTML = "<option>Loading...</option>";
  try {
    const versions = await invoke("list_mc_versions", {
      includeSnapshots: el("new-inst-snapshots").checked,
    });
    sel.innerHTML = versions
      .slice(0, 120)
      .map((v) => `<option value="${escapeHtml(v.id)}">${escapeHtml(v.id)} (${escapeHtml(v.kind)})</option>`)
      .join("");
    await populateNewInstLoaderVersions();
  } catch (err) {
    sel.innerHTML = `<option value="26.3">26.3</option>`;
    showToast(err, "err");
  }
}

function selectNewInstLoader(loader) {
  state.newInstLoader = loader;
  for (const p of document.querySelectorAll("#new-inst-loader-pills .loader-pill")) {
    p.classList.toggle("active", p.getAttribute("data-loader") === loader);
  }
  el("new-inst-loader-ver-wrap").classList.toggle("hidden", loader === "vanilla");
  populateNewInstLoaderVersions();
}

async function populateNewInstLoaderVersions() {
  if (state.newInstLoader === "vanilla") return;
  const mc = el("new-inst-mc-ver").value;
  if (!mc || mc === "Loading...") return;
  const sel = el("new-inst-loader-ver");
  sel.innerHTML = "<option>Loading...</option>";
  try {
    const vers = await invoke("list_loader_versions", {
      loader: state.newInstLoader,
      mcVersion: mc,
    });
    sel.innerHTML =
      vers.length > 0
        ? vers.slice(0, 35).map((v) => `<option value="${escapeHtml(v.version)}">${escapeHtml(v.version)}${v.stable ? "" : " (beta)"}</option>`).join("")
        : `<option value="">None available</option>`;
  } catch {
    sel.innerHTML = `<option value="">Auto</option>`;
  }
}

function openIconPicker(currentIcon, onSelect, { packIcon = null } = {}) {
  state.iconPickerCallback = onSelect;
  state.iconPickerCurrent = currentIcon || "";
  state.iconPickerPackIcon = packIcon || null;
  el("icon-search-input").value = "";
  renderIconPickerGrid(state.iconPickerCurrent);
  openModal("icon-picker-modal");
}

function renderIconPickerGrid(currentIcon = state.iconPickerCurrent) {
  ensureIconPickerBuilt();
  const grid = el("icon-picker-grid");
  const existingPackTile = grid.querySelector(".icon-tile-pack-origin");
  if (existingPackTile) existingPackTile.remove();

  if (state.iconPickerPackIcon) {
    const packTile = document.createElement("button");
    packTile.type = "button";
    packTile.className = "icon-tile icon-tile-pack-origin";
    packTile.setAttribute("data-pick-icon", state.iconPickerPackIcon);
    packTile.setAttribute("data-icon-search", "modpack original pack icon default");
    const label = tr("iconPackOriginal", "Modpack Original Icon");
    packTile.title = label;
    packTile.setAttribute("aria-label", label);
    packTile.innerHTML = `<img src="${escapeHtml(state.iconPickerPackIcon)}" loading="eager" decoding="async" alt="${escapeHtml(label)}" />`;
    grid.prepend(packTile);
  }

  const filter = el("icon-search-input").value.trim().toLowerCase();
  const tiles = grid.children;
  let visible = 0;
  for (const tile of tiles) {
    const searchStr = tile.getAttribute("data-icon-search") || "";
    const match = !filter || searchStr.includes(filter);
    tile.classList.toggle("hidden", !match);
    tile.classList.toggle("selected", Boolean(currentIcon) && tile.getAttribute("data-pick-icon") === currentIcon);
    if (match) visible++;
  }
  el("icon-count-label").textContent = t(state.lang, "iconCountText", { n: visible });
}

// =========================================================
// Settings Modal (Storage Switcher, Java Kebab, GPU Boost, Privacy)
// =========================================================

function openSettingsModal(cat = "general") {
  populateSettingsModal();
  switchSettingsCategory(cat);
  openModal("settings-modal");
}

function switchSettingsCategory(cat) {
  for (const btn of document.querySelectorAll(".settings-nav-btn")) {
    const active = btn.getAttribute("data-settings-cat") === cat;
    btn.classList.toggle("active", active);
    if (active) el("settings-cat-title").textContent = btn.textContent;
  }
  for (const pane of document.querySelectorAll(".settings-pane")) {
    pane.classList.toggle("hidden", pane.getAttribute("data-settings-pane") !== cat);
  }
  if (cat === "storage") {
    refreshStorageBreakdown();
    refreshStorageDrives();
  }
  if (cat === "gpu") {
    renderGpuList();
    populateFpsModsInstanceSelect();
  }
  if (cat === "java") {
    renderJavaList();
    refreshHorizonStatus(false);
  }
  if (cat === "about") {
    renderLauncherUpdateStatus();
  }
}

function syncAppearanceModalSelections() {
  for (const btn of document.querySelectorAll("[data-theme-opt]")) {
    btn.classList.toggle("active", btn.getAttribute("data-theme-opt") === state.themeDraft);
  }
  const lowerAccent = (state.accentDraft || "#dc263d").toLowerCase();
  for (const dot of document.querySelectorAll("[data-accent-hex]")) {
    dot.classList.toggle("active", dot.getAttribute("data-accent-hex").toLowerCase() === lowerAccent);
  }
  if (el("set-accent-custom")) el("set-accent-custom").value = lowerAccent;

  const lowerBg = (state.bgColorDraft || "").toLowerCase();
  for (const btn of document.querySelectorAll("[data-bg-hex]")) {
    btn.classList.toggle("active", (btn.getAttribute("data-bg-hex") || "").toLowerCase() === lowerBg);
  }
  if (el("set-bg-custom") && /^#[0-9a-f]{6}$/i.test(lowerBg)) {
    el("set-bg-custom").value = lowerBg;
  }

  const lowerWave = (state.pixelWaveColorDraft || "").toLowerCase();
  for (const btn of document.querySelectorAll("[data-wave-hex]")) {
    btn.classList.toggle("active", (btn.getAttribute("data-wave-hex") || "").toLowerCase() === lowerWave);
  }
  if (el("set-wave-custom")) {
    el("set-wave-custom").value = /^#[0-9a-f]{6}$/i.test(lowerWave) ? lowerWave : lowerAccent;
  }

  for (const btn of document.querySelectorAll("[data-bg-effect]")) {
    btn.classList.toggle("active", btn.getAttribute("data-bg-effect") === (state.bgEffectDraft || "ascii"));
  }
  for (const btn of document.querySelectorAll("[data-card-anim]")) {
    btn.classList.toggle("active", btn.getAttribute("data-card-anim") === (state.cardAnimDraft || "both"));
  }
  for (const btn of document.querySelectorAll("[data-java-source]")) {
    btn.classList.toggle("active", btn.getAttribute("data-java-source") === state.javaSourceDraft);
  }
}

function populateSettingsModal() {
  const s = state.settings;
  if (!s) return;

  el("set-language").innerHTML = LANGUAGE_LIST.map(
    (l) => `<option value="${escapeHtml(l.code)}">${escapeHtml(l.nativeName)}</option>`
  ).join("");
  el("set-language").value = s.language || "en";

  el("set-startup").checked = Boolean(s.openOnStartup);
  el("set-min-tray").checked = Boolean(s.minimizeToTray);
  el("set-min-launch").checked = Boolean(s.minimizeOnLaunch);
  el("set-dbl-click").checked = Boolean(s.doubleClickToLaunch);
  el("set-open-console").checked = Boolean(s.alwaysOpenConsole);
  el("set-disable-playtime").checked = Boolean(s.disablePlaytimeTracking);
  el("set-skip-delete").checked = Boolean(s.skipDeleteConfirmation);
  if (el("set-quick-play-enabled")) el("set-quick-play-enabled").checked = s.quickPlayEnabled !== false;
  if (el("set-auto-track-server")) el("set-auto-track-server").checked = s.autoTrackLastServer !== false;

  state.themeDraft = s.themeMode || "dark";
  state.accentDraft = s.accentColor || "#dc2626";
  state.javaSourceDraft = s.javaSource || "temurin";
  state.bgParallaxDraft = s.bgParallaxEnabled !== false;
  state.bgDimDraft = Number(s.bgDim ?? 56);
  state.bgBlurDraft = Number(s.bgBlur ?? 0);
  state.dockAutoHideDraft = Boolean(s.dockAutoHide);
  state.railHoldEnabledDraft = s.railHoldEnabled !== false;
  state.railHoldMsDraft = Number(s.railHoldMs ?? 1800);
  state.bgPresetDraft = s.customBgFile || "";

  if (el("set-bg-parallax")) el("set-bg-parallax").checked = state.bgParallaxDraft;
  if (el("set-dock-auto-hide")) el("set-dock-auto-hide").checked = state.dockAutoHideDraft;
  if (el("set-rail-hold-enabled")) el("set-rail-hold-enabled").checked = state.railHoldEnabledDraft;
  if (el("set-rail-hold-ms")) el("set-rail-hold-ms").value = String(state.railHoldMsDraft);
  if (el("set-rail-hold-val")) el("set-rail-hold-val").textContent = `${(state.railHoldMsDraft / 1000).toFixed(1)}s`;
  el("set-rail-hold-slider-wrap")?.classList.toggle("is-disabled", !state.railHoldEnabledDraft);
  if (el("set-bg-dim")) el("set-bg-dim").value = String(state.bgDimDraft);
  if (el("set-bg-dim-val")) el("set-bg-dim-val").textContent = `${state.bgDimDraft}%`;
  if (el("set-bg-blur")) el("set-bg-blur").value = String(state.bgBlurDraft);
  if (el("set-bg-blur-val")) el("set-bg-blur-val").textContent = `${state.bgBlurDraft}px`;
  updateCustomBgPreviewCard();

  if (el("set-startup-anim")) el("set-startup-anim").checked = s.startupAnimationEnabled !== false;
  if (el("set-use-dedicated-gpu")) el("set-use-dedicated-gpu").checked = s.useDedicatedGpu !== false;
  if (el("set-discord-rpc")) el("set-discord-rpc").checked = s.discordRpcEnabled !== false;
  if (el("set-friends-enabled")) el("set-friends-enabled").checked = s.friendsEnabled !== false;
  if (el("set-privacy-share-server")) el("set-privacy-share-server").checked = s.privacyShareServer !== false;
  if (el("set-preferred-browser")) el("set-preferred-browser").value = s.preferredBrowser || "auto";
  if (el("set-auto-check-updates")) el("set-auto-check-updates").checked = s.launcherAutoCheckUpdates !== false;
  if (el("set-spotify-enabled")) el("set-spotify-enabled").checked = s.spotifyEnabled !== false;
  if (el("set-social-api-url")) el("set-social-api-url").value = s.socialApiUrl || "";

  syncAppearanceModalSelections();

  el("set-ram").value = String(s.defaultRamMb || 4096);
  el("set-ram-val").textContent = `${s.defaultRamMb || 4096} MB`;
  el("set-preset").value = s.defaultJvmPreset || "modpack_g1gc";
  el("set-concurrency").value = String(s.maxConcurrentDownloads || 12);
  el("set-default-jvm-args").value = s.defaultJvmArgs || "";
  el("set-gpu-pref").value = s.gpuPreference || "auto";
  el("set-win-w").value = String(s.windowWidth || 1280);
  el("set-win-h").value = String(s.windowHeight || 720);
  el("set-fullscreen").checked = Boolean(s.fullscreen);
  el("set-data-dir").value = s.dataDir || "";
  if (el("set-storage-new-root") && !el("set-storage-new-root").value) {
    el("set-storage-new-root").placeholder = s.dataDir || "D:\\ConquestLauncher";
  }

  renderJavaList();
  renderGpuList();
}

function renderJavaRuntimeCardHtml(rt, slotMajor = null) {
  const major = slotMajor || rt.majorVersion;
  const isDefault = Boolean(state.settings?.defaultJavaPath && state.settings.defaultJavaPath === rt.path);
  const parentDir = rt.path ? String(rt.path).replace(/[\\/][^\\/]+$/, "") : "";
  return `
    <div class="java-card ${isDefault ? "is-default" : ""}">
      <div class="java-card-main">
        <span class="java-slot-badge installed">${major}</span>
        <div class="java-card-meta">
          <div style="display: flex; align-items: center; gap: 7px; flex-wrap: wrap;">
            <strong>Java ${major} · ${escapeHtml(rt.vendor)}</strong>
            ${isDefault ? `<span class="badge badge-emerald">${escapeHtml(tr("javaDefaultBadge", "Default"))}</span>` : ""}
            <span class="badge">${escapeHtml(rt.fullVersion)}</span>
          </div>
          <p class="java-card-path mono" title="${escapeHtml(rt.path)}">${escapeHtml(rt.path)}</p>
        </div>
      </div>
      <div class="java-card-actions">
        <label class="java-toggle toggle-switch" title="${escapeHtml(tr("javaSetDefault", "Set as Default"))}">
          <input type="checkbox" data-java-default-toggle="${escapeHtml(rt.path)}" ${isDefault ? "checked" : ""} />
          <span class="toggle-slider"></span>
        </label>
        <div class="java-kebab-wrap dropdown-wrap">
          <button type="button" class="java-kebab-btn" data-java-kebab="${escapeHtml(rt.id)}" title="More options" aria-label="Java runtime options">⋮</button>
          <div class="java-kebab-menu dropdown-menu hidden">
            <button type="button" class="java-kebab-item dropdown-item" data-java-set-default="${escapeHtml(rt.path)}">${escapeHtml(tr("javaSetDefault", "Set as Default"))}</button>
            <button type="button" class="java-kebab-item dropdown-item" data-java-inspect="${escapeHtml(rt.id)}">${escapeHtml(tr("javaInspectDetails", "Inspect Details"))} / ${escapeHtml(tr("javaCopyPath", "Copy Path"))}</button>
            ${parentDir ? `<button type="button" class="java-kebab-item dropdown-item" data-java-open-dir="${escapeHtml(parentDir)}">${escapeHtml(tr("javaOpenFolder", "Open Folder"))}</button>` : ""}
            <button type="button" class="java-kebab-item dropdown-item" data-test-java="${escapeHtml(rt.path)}">${escapeHtml(tr("javaVerify", "Verify Java"))}</button>
            <div class="dropdown-divider"></div>
            <button type="button" class="java-kebab-item java-kebab-item-danger dropdown-item dropdown-item-danger" data-remove-java="${escapeHtml(rt.id)}">${escapeHtml(tr("javaRemove", "Remove Runtime"))}</button>
          </div>
        </div>
      </div>
    </div>`;
}

function renderJavaList() {
  const sel = el("set-default-java");
  sel.innerHTML =
    `<option value="">${escapeHtml(t(state.lang, "javaAutoMatch"))}</option>` +
    state.runtimes
      .map(
        (r) =>
          `<option value="${escapeHtml(r.path)}">Java ${r.majorVersion} · ${escapeHtml(r.vendor)} ${escapeHtml(r.fullVersion)}</option>`
      )
      .join("");
  sel.value = state.settings?.defaultJavaPath || "";

  const SLOTS = [25, 21, 17, 16, 8];
  const srcLabel =
    state.javaSourceDraft === "mojang"
      ? "Mojang"
      : state.javaSourceDraft === "zulu"
      ? "Zulu"
      : "Temurin";
  const usedIds = new Set();

  el("set-java-slots").innerHTML = SLOTS.map((major) => {
    const rt = state.runtimes.find((r) => r.majorVersion === major);
    if (rt) {
      usedIds.add(rt.id);
      return renderJavaRuntimeCardHtml(rt, major);
    }
    return `
      <div class="java-card">
        <div class="java-card-main">
          <span class="java-slot-badge">${major}</span>
          <div class="java-card-meta">
            <strong>Java ${major}</strong>
            <p class="java-card-path">${escapeHtml(t(state.lang, "javaNotInstalled"))} · ${escapeHtml(srcLabel)}</p>
          </div>
        </div>
        <div class="java-card-actions">
          <button type="button" class="btn btn-primary btn-sm" data-install-java-major="${major}">${escapeHtml(t(state.lang, "btnInstallJava"))}</button>
        </div>
      </div>`;
  }).join("");

  const extra = state.runtimes.filter((r) => !usedIds.has(r.id));
  el("set-java-list").innerHTML = extra.map((r) => renderJavaRuntimeCardHtml(r)).join("");

  const plat = state.hardware ? `${state.hardware.osName} (${state.hardware.arch})` : "Windows x64";
  el("set-java-footer").textContent = `${plat} · ${state.runtimes.length} runtime(s) available`;
}

async function refreshStorageDrives() {
  const grid = el("set-storage-drives");
  if (!grid) return;
  try {
    const drives = await invoke("list_storage_drives");
    state.storageDrives = Array.isArray(drives) ? drives : [];
    if (state.storageDrives.length === 0) {
      grid.innerHTML = `<div class="subtext">No logical drives reported.</div>`;
      return;
    }
    grid.innerHTML = state.storageDrives
      .map((d) => {
        const total = Math.max(1, Number(d.totalBytes || 0));
        const free = Number(d.freeBytes || 0);
        const usedPct = Math.min(100, Math.max(2, Math.round(((total - free) / total) * 100)));
        const rawPath = String(d.path || "");
        const sep = rawPath.includes("/") ? "/" : "\\";
        const cleanRoot = rawPath.replace(/[\\/]+$/, "");
        const suggestedPath = cleanRoot ? `${cleanRoot}${sep}ConquestLauncher` : "/ConquestLauncher";
        return `
          <button type="button" class="drive-card ${d.isCurrent ? "active is-current" : ""}" data-select-drive-root="${escapeHtml(suggestedPath)}" title="${escapeHtml(suggestedPath)}">
            <div class="drive-card-head">
              <strong class="drive-letter">${escapeHtml(d.path)}</strong>
              ${d.isCurrent ? `<span class="badge badge-emerald">${escapeHtml(tr("storageDriveCurrent", "Current"))}</span>` : `<span class="subtext" style="margin:0;font-size:11.5px;">${escapeHtml(d.label || "Local Disk")}</span>`}
            </div>
            <div class="drive-bar"><div class="drive-bar-fill" style="width: ${usedPct}%;"></div></div>
            <div class="drive-card-meta">
              <span>${escapeHtml(tr("storageDriveFree", `${formatBytes(free)} free`, { free: formatBytes(free) }))}</span>
              <span>${formatBytes(total)}</span>
            </div>
          </button>`;
      })
      .join("");
  } catch {
    grid.innerHTML = `<div class="subtext">Enter any target path below to switch storage location.</div>`;
  }
}

// =========================================================
// Friends List (Strictly Microsoft Accounts Only)
// =========================================================

async function refreshFriendsView() {
  const active = state.accounts.find((a) => a.active) || state.accounts[0] || null;
  const lockedEl = el("friends-locked-banner");
  const activeContentEl = el("friends-active-content");
  const headerActionsEl = el("friends-header-actions");
  const listEl = el("friends-list");
  const emptyEl = el("friends-empty");
  if (!lockedEl || !activeContentEl) return;

  if (!active) {
    lockedEl.classList.remove("hidden");
    activeContentEl.classList.add("hidden");
    headerActionsEl?.classList.add("hidden");
    return;
  }

  lockedEl.classList.add("hidden");
  activeContentEl.classList.remove("hidden");
  headerActionsEl?.classList.remove("hidden");
  if (el("friends-sync-xbox-btn")) {
    el("friends-sync-xbox-btn").classList.toggle("hidden", active.kind !== "msa");
  }
  if (listEl) listEl.innerHTML = `<div class="subtext">Loading friends...</div>`;

  try {
    const resp = await invoke("list_friends", { accountId: active.id });
    state.friendsData = resp;
    const noteEl = el("friends-status-note");
    if (noteEl) {
      if (resp?.statusNote) {
        noteEl.textContent = resp.statusNote;
        noteEl.classList.remove("hidden");
      } else {
        noteEl.classList.add("hidden");
      }
    }
    renderFriendRequests(resp?.requests || []);
    renderFriendsList(resp?.friends || []);
  } catch (err) {
    if (listEl) listEl.innerHTML = `<div class="notice-box notice-error">${escapeHtml(err)}</div>`;
    emptyEl?.classList.add("hidden");
  }
}

function renderFriendRequests(requests = []) {
  const wrap = el("friends-requests-wrap");
  const listEl = el("friends-requests-list");
  if (!wrap || !listEl) return;
  if (!requests || requests.length === 0) {
    wrap.classList.add("hidden");
    listEl.innerHTML = "";
    return;
  }
  wrap.classList.remove("hidden");
  listEl.innerHTML = requests
    .map((req) => {
      const incoming = req.direction === "incoming";
      const label = incoming ? req.fromUsername : req.toUsername;
      const sub = incoming ? "Incoming friend request" : "Pending outgoing request";
      const fallbackAvatar = renderFallbackPlayerHead(label || "Player");
      const avatar = req.avatarUrl || fallbackAvatar;
      return `
        <div class="list-row">
          <div class="list-row-main">
            <img class="player-head head-sm" src="${escapeHtml(avatar)}" alt="${escapeHtml(label)}" onerror="this.onerror=null;this.src='${fallbackAvatar}'" />
            <div class="list-row-text">
              <strong>${escapeHtml(label)}</strong>
              <p>${escapeHtml(sub)}</p>
            </div>
          </div>
          <div class="actions-row">
            ${
              incoming
                ? `<button type="button" class="btn btn-emerald btn-sm" data-friend-req-act="accept" data-friend-req-id="${escapeHtml(req.id)}">Accept</button>
                   <button type="button" class="btn btn-secondary btn-sm" data-friend-req-act="decline" data-friend-req-id="${escapeHtml(req.id)}">Decline</button>`
                : `<span class="badge">Pending</span>
                   <button type="button" class="btn btn-danger btn-sm" data-friend-req-cancel="${escapeHtml(req.toUsername)}">Cancel</button>`
            }
          </div>
        </div>`;
    })
    .join("");
}

function renderFriendsList(friends = []) {
  const listEl = el("friends-list");
  const emptyEl = el("friends-empty");
  if (!listEl) return;
  if (!friends || friends.length === 0) {
    listEl.innerHTML = "";
    emptyEl?.classList.remove("hidden");
    return;
  }
  emptyEl?.classList.add("hidden");
  listEl.className = "friends-grid grid-3";
  listEl.innerHTML = friends
    .map((f) => {
      const avatar = f.avatarUrl || (f.uuid ? `https://mc-heads.net/avatar/${encodeURIComponent(f.uuid)}/64` : renderFallbackPlayerHead(f.username));
      const fallbackAvatar = renderFallbackPlayerHead(f.username);
      const statusLine = f.online
        ? f.playingInstance
          ? `Playing ${f.playingInstance}`
          : "Online"
        : f.note || (f.source === "xbox" ? "Xbox Live" : "Offline");
      return `
        <article class="friend-card card">
          <div class="friend-card-head">
            <img class="friend-avatar player-head head-md" src="${escapeHtml(avatar)}" alt="${escapeHtml(f.username)}" onerror="this.src='${fallbackAvatar}'" />
            <div class="friend-info" style="min-width: 0; flex: 1;">
              <strong style="display: flex; align-items: center; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;"><span class="friend-status-dot ${f.online ? "online" : ""}"></span>${escapeHtml(f.username)}</strong>
              <span class="subtext" style="font-size: 12px; display: block; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">${escapeHtml(statusLine)}</span>
            </div>
          </div>
          ${
            f.lastServer
              ? `<div class="badge mono" style="margin-top: 8px; max-width: 100%; overflow: hidden; text-overflow: ellipsis;">${escapeHtml(f.lastServer)}</div>`
              : ""
          }
          <div class="friend-actions actions-row" style="margin-top: 10px; justify-content: flex-end;">
            ${
              f.lastServer
                ? `<button type="button" class="btn btn-emerald btn-sm" data-friend-join="${escapeHtml(f.lastServer)}">Join Server</button>`
                : ""
            }
            <button type="button" class="btn btn-danger btn-sm" data-friend-remove="${escapeHtml(f.id)}" data-friend-name="${escapeHtml(f.username)}">${escapeHtml(tr("btnDelete", "Remove"))}</button>
          </div>
        </article>`;
    })
    .join("");
}

function renderGpuList() {
  const box = el("set-gpu-list");
  if (!state.gpus || state.gpus.length === 0) {
    box.innerHTML = `<div class="subtext">No dedicated display adapter metadata returned by Windows CIM; Windows Auto still applies.</div>`;
    return;
  }
  box.innerHTML = state.gpus
    .map(
      (g) => `
        <div class="list-row">
          <div class="list-row-text">
            <strong>${escapeHtml(g.name)}</strong>
            <p>${escapeHtml(g.vendor)} · ${g.kind === "discrete" ? "Discrete High-Performance GPU" : "Integrated Graphics"}${g.vramMb ? ` · ${g.vramMb} MB VRAM` : ""}</p>
          </div>
          <span class="badge ${g.kind === "discrete" ? "badge-crimson" : ""}">${escapeHtml(g.kind)}</span>
        </div>`
    )
    .join("");
}

function renderStorageItems() {
  const st = state.storageStats;
  if (!st) return;

  const sortMode = el("set-storage-sort")?.value || "size";
  const items = [...(st.items || [])];
  items.sort((a, b) => {
    if (sortMode === "name") return a.name.localeCompare(b.name);
    if (sortMode === "played") return (b.lastPlayed || "").localeCompare(a.lastPlayed || "");
    return Number(b.sizeBytes || 0) - Number(a.sizeBytes || 0);
  });

  el("set-storage-count").textContent = String(items.length);
  el("set-storage-uninstall-btn").disabled = state.selectedStorageKeys.size === 0;

  el("set-storage-breakdown").innerHTML = items
    .map((item) => {
      const key = `${item.kind}:${item.id}`;
      const checked = state.selectedStorageKeys.has(key);
      const iconHtml =
        item.kind === "instance" || item.kind === "horizon"
          ? `<span class="storage-item-icon"><img src="${resolveInstanceIconSrc(item.icon)}" alt="" /></span>`
          : `<span class="storage-item-icon"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/></svg></span>`;
      const metaSub = item.lastPlayed
        ? `${item.subtitle} · ${formatDateShort(item.lastPlayed)}`
        : item.subtitle;
      return `
        <div class="list-row">
          <div class="list-row-main">
            ${iconHtml}
            <div class="list-row-text">
              <strong style="display: flex; align-items: center; gap: 7px;">
                <span>${escapeHtml(item.name)}</span>
                ${item.required ? `<span class="badge" style="font-size: 10px; padding: 1px 6px;">${escapeHtml(t(state.lang, "badgeRequired"))}</span>` : ""}
              </strong>
              <p class="mono" title="${escapeHtml(item.subtitle)}">${escapeHtml(metaSub)}</p>
            </div>
          </div>
          <div class="actions-row" style="flex-shrink: 0;">
            <strong class="mono" style="font-size: 13px;">${formatBytes(item.sizeBytes)}</strong>
            ${
              item.required
                ? `<span style="width: 18px; display: inline-block;"></span>`
                : `<input type="checkbox" data-storage-sel="${escapeHtml(key)}" ${checked ? "checked" : ""} />`
            }
          </div>
        </div>`;
    })
    .join("");
}

async function refreshStorageBreakdown() {
  try {
    const st = await invoke("get_storage_stats");
    state.storageStats = st;
    state.selectedStorageKeys.clear();

    const freeEl = el("set-storage-free-lbl");
    if (freeEl && st.diskTotalBytes > 0) {
      freeEl.textContent = t(state.lang, "storageFreeOf", {
        free: formatBytes(st.diskFreeBytes),
        total: formatBytes(st.diskTotalBytes),
      });
    } else if (freeEl) {
      freeEl.textContent = "";
    }

    const totalRef = Math.max(
      st.diskTotalBytes || 0,
      Number(st.instancesBytes || 0) + Number(st.metaBytes || 0) + Number(st.runtimesBytes || 0) + 1
    );
    const pct = (val) => (val > 0 ? Math.max(1.5, Math.min(100, (val / totalRef) * 100)).toFixed(2) : "0");
    const sharedBytes = Number(st.metaBytes || 0) + Number(st.skinsBytes || 0);
    el("set-storage-bar").innerHTML = `
      <div class="storage-seg-inst" style="width: ${pct(st.instancesBytes)}%;"></div>
      <div class="storage-seg-shared" style="width: ${pct(sharedBytes)}%;"></div>
      <div class="storage-seg-rt" style="width: ${pct(st.runtimesBytes)}%;"></div>`;

    el("set-storage-legend").innerHTML = `
      <span><span class="storage-dot" style="background: #3b82f6;"></span>${escapeHtml(t(state.lang, "storageInstancesLbl"))} ${formatBytes(st.instancesBytes)}</span>
      <span><span class="storage-dot" style="background: #f59e0b;"></span>${escapeHtml(t(state.lang, "storageSharedLbl"))} ${formatBytes(sharedBytes)}</span>
      <span><span class="storage-dot" style="background: #10b981;"></span>Java ${formatBytes(st.runtimesBytes)}</span>
      ${st.diskFreeBytes ? `<span><span class="storage-dot" style="background: var(--text-dim);"></span>${escapeHtml(t(state.lang, "storageFreeLbl"))} ${formatBytes(st.diskFreeBytes)}</span>` : ""}`;

    renderStorageItems();
  } catch {}
}

// =========================================================
// SKLauncher Importer Modal Controller
// =========================================================

function openImportModal(tab = "archive") {
  switchImportTab(tab);
  openModal("import-pack-modal");
  if (tab === "sklauncher" && state.sklauncherInstances.length === 0) {
    scanSklauncherInstances("");
  }
}

function switchImportTab(tab = "archive") {
  state.importTab = tab;
  for (const b of document.querySelectorAll("[data-import-tab]")) {
    b.classList.toggle("active", b.getAttribute("data-import-tab") === tab);
  }
  el("import-pane-archive")?.classList.toggle("hidden", tab !== "archive");
  el("import-pane-sklauncher")?.classList.toggle("hidden", tab !== "sklauncher");
}

async function scanSklauncherInstances(customDir = "") {
  const box = el("sk-instances-list");
  if (!box) return;
  box.innerHTML = `<div class="subtext" style="padding: 14px;">Scanning...</div>`;
  try {
    const res = await invoke("scan_sklauncher_instances", {
      directory: customDir.trim() || null,
    });
    state.sklauncherDir = res.directory || "";
    if (el("sk-dir-input")) el("sk-dir-input").value = state.sklauncherDir;
    state.sklauncherInstances = res.instances || [];
    if (state.sklauncherInstances.length === 0) {
      box.innerHTML = `<div class="card subtext" style="text-align: center; padding: 24px;">${escapeHtml(t(state.lang, "skNoInstances"))}</div>`;
      return;
    }
    box.innerHTML = state.sklauncherInstances
      .map(
        (inst) => `
          <div class="list-row">
            <div class="list-row-main">
              <img class="mod-icon" src="${resolveInstanceIconSrc(inst.iconDataUrl)}" alt="" />
              <div class="list-row-text">
                <strong>${escapeHtml(inst.name)}</strong>
                <p>${escapeHtml(inst.mcVersion)} · ${escapeHtml(inst.loader)}${inst.loaderVersion ? ` ${escapeHtml(inst.loaderVersion)}` : ""} · ${inst.modCount} mod(s)</p>
              </div>
            </div>
            <button type="button" class="btn btn-primary btn-sm" data-sk-import="${escapeHtml(inst.id)}">${escapeHtml(t(state.lang, "skImportBtn"))}</button>
          </div>`
      )
      .join("");
  } catch (err) {
    box.innerHTML = `<div class="notice-box notice-error">${escapeHtml(err)}</div>`;
  }
}

// =========================================================
// Launch / Reload Orchestration & Event Wiring
// =========================================================

async function triggerPlayInstance(instId) {
  const inst = state.instances.find((i) => i.id === instId);
  if (!inst) return;
  const st = state.statuses[instId] || "idle";
  if (st === "running" || st === "preparing") {
    try {
      await invoke("stop_instance", { instanceId: instId });
    } catch (err) {
      showToast(err, "err");
    }
    return;
  }
  if (state.launchingIds.has(instId)) {
    return;
  }

  state.launchingIds.add(instId);
  state.statuses[instId] = "preparing";
  state.sessionStartedAt[instId] = Date.now();
  syncBackgroundPauseState();
  if (state.settings?.alwaysOpenConsole) {
    state.detailTab = "console";
    await openInstanceDetail(instId);
  } else {
    if (state.activeView === "profiles") renderProfilesLibrary();
    renderSidebarRecents();
    if (state.activeView === "play") {
      if (state.commandProfileId === instId) {
        triggerHeroEmeraldFlip(instId);
        renderPlayProfilesRail();
      } else {
        updateCommandDeckStatuses();
      }
    }
    if (state.selectedInstanceId === instId) renderInstanceHeader();
  }

  const taskId = makeTaskId("launch");
  const launchLabel = `Launch ${inst?.name || "Minecraft"}`;
  registerTaskRetry(taskId, launchLabel, () => triggerPlayInstance(instId));
  try {
    await invoke("launch_instance", { instanceId: instId, taskId });
    clearTaskOnSuccess(taskId);
  } catch (err) {
    if (state.statuses[instId] === "preparing") state.statuses[instId] = "idle";
    if (String(err).includes("[HORIZON_WIN7_INCOMPAT]")) {
      window.ConquestUX?.showHorizonWin7Notice?.(String(err));
    } else if (String(err).toLowerCase().includes("cancelled")) {
      clearTaskOnSuccess(taskId);
      showToast("Launch cancelled", "ok");
    } else {
      recordFailedTask(taskId, launchLabel, err);
      showToast(formatFriendlyDownloadError(err), "err");
    }
  } finally {
    state.launchingIds.delete(instId);
    clearActiveTask(taskId);
    syncBackgroundPauseState();
    renderSidebarRecents();
    if (state.activeView === "profiles") renderProfilesLibrary();
    if (state.activeView === "play") updateCommandDeckStatuses();
    if (state.selectedInstanceId === instId) renderInstanceHeader();
  }
}

async function triggerQuickPlayInstance(instId, serverOverride = null) {
  const inst = state.instances.find((i) => i.id === instId);
  if (!inst) return;
  const st = state.statuses[instId] || "idle";
  if (state.launchingIds.has(instId) || st === "preparing" || st === "running") {
    showToast(tr("quickPlayBusy", "Launching / Running..."), "err");
    return;
  }
  const targetServer = serverOverride || inst.quickPlayServer || "";
  if (!targetServer) {
    showToast(tr("quickPlayNoServer", "No Quick Play server tracked yet. Join a server once or set it in Profile Settings."), "err");
    return;
  }
  state.launchingIds.add(instId);
  const activeAcc = state.accounts.find((a) => a.active) || state.accounts[0] || null;
  state.statuses[instId] = "preparing";
  syncBackgroundPauseState();
  renderSidebarRecents();
  if (state.activeView === "profiles") renderProfilesLibrary();
  if (state.activeView === "play") updateCommandDeckStatuses();
  if (state.selectedInstanceId === instId) renderInstanceHeader();
  const taskId = makeTaskId("quickplay");
  const qpLabel = `Quick Play ${inst.name}`;
  registerTaskRetry(taskId, qpLabel, () => triggerQuickPlayInstance(instId, serverOverride));
  try {
    if (serverOverride && serverOverride !== inst.quickPlayServer) {
      await invoke("update_instance", {
        req: {
          id: inst.id,
          name: inst.name,
          javaPath: inst.javaPath,
          ramMb: inst.ramMb,
          jvmPreset: inst.jvmPreset,
          jvmArgs: inst.jvmArgs,
          quickPlayServer: serverOverride,
          icon: inst.icon,
          gpuPreference: inst.gpuPreference,
          windowWidth: inst.windowWidth,
          windowHeight: inst.windowHeight,
          fullscreen: inst.fullscreen,
        },
      });
      inst.quickPlayServer = serverOverride;
    }
    await invoke("launch_quick_play", {
      instanceId: instId,
      accountId: activeAcc?.id || null,
      taskId,
    });
    clearTaskOnSuccess(taskId);
    showToast(`Quick Play → ${targetServer}`, "ok");
  } catch (err) {
    if (state.statuses[instId] === "preparing") state.statuses[instId] = "idle";
    if (String(err).includes("[HORIZON_WIN7_INCOMPAT]")) {
      window.ConquestUX?.showHorizonWin7Notice?.(String(err));
    } else if (String(err).toLowerCase().includes("cancelled")) {
      clearTaskOnSuccess(taskId);
      showToast("Launch cancelled", "ok");
    } else {
      recordFailedTask(taskId, qpLabel, err);
      showToast(formatFriendlyDownloadError(err), "err");
    }
  } finally {
    state.launchingIds.delete(instId);
    clearActiveTask(taskId);
    syncBackgroundPauseState();
    renderSidebarRecents();
    if (state.activeView === "profiles") renderProfilesLibrary();
    if (state.activeView === "play") updateCommandDeckStatuses();
    if (state.selectedInstanceId === instId) renderInstanceHeader();
  }
}

async function triggerLaunchWorld(instId, folderName) {
  const inst = state.instances.find((i) => i.id === instId);
  if (!inst || !folderName) return;
  const st = state.statuses[instId] || "idle";
  if (state.launchingIds.has(instId) || st === "preparing" || st === "running") {
    showToast(tr("quickPlayBusy", "Launching / Running..."), "err");
    return;
  }
  state.launchingIds.add(instId);
  const activeAcc = state.accounts.find((a) => a.active) || state.accounts[0] || null;
  state.statuses[instId] = "preparing";
  syncBackgroundPauseState();
  renderSidebarRecents();
  if (state.activeView === "profiles") renderProfilesLibrary();
  if (state.activeView === "play") updateCommandDeckStatuses();
  if (state.selectedInstanceId === instId) renderInstanceHeader();
  const taskId = makeTaskId("world");
  const wLabel = `Launch ${folderName}`;
  registerTaskRetry(taskId, wLabel, () => triggerLaunchWorld(instId, folderName));
  try {
    await invoke("launch_instance_world", {
      instanceId: instId,
      folderName,
      accountId: activeAcc?.id || null,
      taskId,
    });
    clearTaskOnSuccess(taskId);
    const isHorizon = String(inst.engine || "").toLowerCase() === "horizon";
    const verMatch = String(inst.mcVersion || "").match(/^(\d+)\.(\d+)/);
    const supportsDirect =
      isHorizon ||
      (verMatch && (Number(verMatch[1]) >= 26 || (Number(verMatch[1]) === 1 && Number(verMatch[2]) >= 20))) ||
      /^2[3-9]w\d+/i.test(String(inst.mcVersion || ""));
    showToast(
      supportsDirect
        ? `Entering world "${folderName}"...`
        : `Launching Minecraft ${inst.mcVersion} (direct world jump requires 1.20 or newer)`,
      "ok"
    );
  } catch (err) {
    if (state.statuses[instId] === "preparing") state.statuses[instId] = "idle";
    if (String(err).includes("[HORIZON_WIN7_INCOMPAT]")) {
      window.ConquestUX?.showHorizonWin7Notice?.(String(err));
    } else if (String(err).toLowerCase().includes("cancelled")) {
      clearTaskOnSuccess(taskId);
      showToast("Launch cancelled", "ok");
    } else {
      recordFailedTask(taskId, wLabel, err);
      showToast(formatFriendlyDownloadError(err), "err");
    }
  } finally {
    state.launchingIds.delete(instId);
    clearActiveTask(taskId);
    syncBackgroundPauseState();
    renderSidebarRecents();
    if (state.activeView === "profiles") renderProfilesLibrary();
    if (state.activeView === "play") updateCommandDeckStatuses();
    if (state.selectedInstanceId === instId) renderInstanceHeader();
  }
}

async function reloadCoreState() {
  const boot = await invoke("get_bootstrap_state");
  state.settings = boot.settings;
  state.lang = boot.settings.language || "en";
  state.hardware = boot.hardware;
  state.gpus = boot.gpus || [];
  state.accounts = boot.accounts || [];
  state.instances = boot.instances || [];
  state.runtimes = boot.runtimes || [];
  state.statuses = boot.statuses || {};
  state.spotifyEmbeddedSupported = boot.spotifyEmbeddedSupported !== false;
  state.autoUpdateInPlaceSupported = boot.autoUpdateInPlaceSupported !== false;
  syncBackgroundPauseState();

  applyAppearance(state.settings);
  if (el("sidebar-collapse-btn")) {
    el("sidebar-collapse-btn").title = t(state.lang, "tooltipCollapseSidebar");
  }

  applyTranslations();
  renderAccountUI();
  renderSidebarRecents();
  syncDiscoverTargets();
  await refreshInstalledProjectIds();

  if (state.activeView === "play") renderCommandDeck();
  if (state.activeView === "profiles") renderProfilesLibrary();
  if (state.activeView === "modhub") renderModHubHits();
  if (state.activeView === "instance-detail") renderInstanceHeader();
  if (state.activeView === "skins") initOrRefreshSkinStudio(true);
  if (state.activeView === "friends") refreshFriendsView();
}

async function boot() {
  // Global Brand Logo Expanding Spotlight Search
  initGlobalBrandSearch();

  // Downloads Popover toggle and outside-click close
  el("downloads-trigger-btn")?.addEventListener("click", (e) => {
    e.stopPropagation();
    const pop = el("downloads-popover");
    const wasHidden = pop?.classList.contains("hidden");
    if (wasHidden && state.spotify?.visible) hideSpotifyDrawer(false);
    el("account-popover")?.classList.add("hidden");
    pop?.classList.toggle("hidden", !wasHidden);
  });
  el("downloads-popover-close")?.addEventListener("click", () => {
    el("downloads-popover")?.classList.add("hidden");
  });
  document.addEventListener("click", (e) => {
    const pop = el("downloads-popover");
    if (pop && !pop.classList.contains("hidden") && !e.target.closest(".downloads-trigger-wrap")) {
      pop.classList.add("hidden");
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      el("downloads-popover")?.classList.add("hidden");
      el("account-popover")?.classList.add("hidden");
      if (state.spotify?.visible) hideSpotifyDrawer();
    }
  });

  if (tauriEvent?.listen) {
    await tauriEvent.listen("download-progress", (e) => {
      const ev = e.payload;
      if (!ev || !ev.taskId) return;
      if (ev.stage === "error") {
        recordFailedTask(ev.taskId, ev.stage, ev.currentFile || "Network download interrupted");
      } else if (ev.stage === "cancelled" || ev.stage === "done" || ev.percent >= 100) {
        state.activeTasks.delete(ev.taskId);
        state.failedTasks.delete(ev.taskId);
        state.taskRetryActions.delete(ev.taskId);
      } else {
        state.failedTasks.delete(ev.taskId);
        state.activeTasks.set(ev.taskId, ev);
      }
      for (const [pid, entry] of state.installingProjects.entries()) {
        if (entry.taskId === ev.taskId) {
          entry.percent = ev.percent ?? entry.percent;
          entry.stage = ev.stage ?? entry.stage;
          syncProjectInstallUI(pid);
          break;
        }
      }
      if (String(ev.taskId).startsWith("upd_")) {
        const progWrap = el("update-card-progress");
        const progFill = el("update-card-progress-fill");
        const cardBtn = el("update-card-action-btn");
        if (ev.stage === "error" || ev.stage === "cancelled") {
          progWrap?.classList.add("hidden");
          if (cardBtn) {
            cardBtn.disabled = false;
            cardBtn.textContent = "Retry Update";
          }
        } else {
          const pct = Math.max(8, Math.min(100, Math.round(ev.percent || 0)));
          if (progWrap && progFill) {
            progWrap.classList.remove("hidden");
            progFill.style.width = `${pct}%`;
          }
          if (cardBtn) {
            cardBtn.disabled = true;
            cardBtn.textContent = pct >= 100 ? "Restarting..." : `Downloading ${pct}%`;
          }
        }
      }
      scheduleRenderActiveTasks();
    });

    await tauriEvent.listen("game-log-batch", (e) => {
      pushBufferedGameLogs(e.payload);
    });

    await tauriEvent.listen("game-log", (e) => {
      pushBufferedGameLogs(e.payload);
    });

    await tauriEvent.listen("instance-quickplay-updated", (e) => {
      const ev = e.payload;
      if (!ev?.instanceId) return;
      const inst = state.instances.find((i) => i.id === ev.instanceId);
      if (inst) {
        inst.quickPlayServer = ev.quickPlayServer || ev.server || inst.quickPlayServer;
        if (state.activeView === "play") renderCommandDeckHeroOnly();
        if (state.activeView === "profiles") renderProfilesLibrary();
        if (state.selectedInstanceId === inst.id && el("inst-edit-quickplay")) {
          el("inst-edit-quickplay").value = inst.quickPlayServer || "";
        }
      }
    });

    await tauriEvent.listen("instance-status", async (e) => {
      const ev = e.payload;
      const prevStatus = state.statuses[ev.instanceId] || "idle";
      state.statuses[ev.instanceId] = ev.status;
      if ((ev.status === "preparing" || ev.status === "running") && !state.sessionStartedAt[ev.instanceId]) {
        state.sessionStartedAt[ev.instanceId] = Date.now();
      }
      if (ev.status === "idle" || ev.status === "crashed") {
        delete state.sessionStartedAt[ev.instanceId];
        if (state.commandProfileId === ev.instanceId) {
          state.deckForceFront = false;
          state.deckEnergizingId = null;
        }
      }
      syncBackgroundPauseState();
      renderSidebarRecents();
      if (state.activeView === "profiles") renderProfilesLibrary();
      if (state.activeView === "play") {
        if (prevStatus === "idle" && (ev.status === "preparing" || ev.status === "running") && state.commandProfileId === ev.instanceId) {
          triggerHeroEmeraldFlip(ev.instanceId);
          renderPlayProfilesRail();
        } else {
          updateCommandDeckStatuses();
        }
      }
      if (state.selectedInstanceId === ev.instanceId) {
        renderInstanceHeader();
        if (ev.crashHint) {
          el("console-crash-banner").textContent = ev.crashHint;
          el("console-crash-banner").classList.remove("hidden");
        } else {
          el("console-crash-banner").classList.add("hidden");
        }
      }
      if (ev.status === "idle" || ev.status === "crashed") {
        try {
          state.playtime = await invoke("get_playtime_summary");
          state.instances = await invoke("list_instances");
          renderSidebarRecents();
          if (state.activeView === "play") renderCommandDeck();
        } catch {}
      }
    });

    await tauriEvent.listen("msa-login-result", async (e) => {
      el("msa-webview-status").classList.add("hidden");
      const p = e.payload;
      if (p?.ok && p.account) {
        closeModal("add-account-modal");
        invoke("sync_minecraft_launcher_skins", { autoOnce: false }).catch(() => null);
        await reloadCoreState();
        showToast(`Signed in as ${p.account.username}!`, "ok");
      } else if (!p?.cancelled && p?.error) {
        showToast(p.error, "err");
      }
    });
  }

  // Sidebar Auto-Expand Hover Tracking
  const sidebarEl = document.querySelector(".sidebar");
  if (sidebarEl) {
    sidebarEl.addEventListener("mouseenter", () => {
      if (sidebarEl.classList.contains("auto-collapse")) {
        sidebarEl.classList.add("sidebar-hover-open");
      }
    });
    sidebarEl.addEventListener("mouseleave", () => {
      if (sidebarEl.classList.contains("auto-collapse") && !state.contextMenuInstId) {
        sidebarEl.classList.remove("sidebar-hover-open");
      }
    });
  }

  // Right-Click Context Menu on Profile Cards & Suppress Native WebView Browser Menu
  document.addEventListener("contextmenu", (e) => {
    const row = e.target.closest("[data-recent-open], [data-inst-card], .play-quick-card[data-open-inst], .play-rail-node[data-open-inst]");
    if (row) {
      const instId =
        row.getAttribute("data-recent-open") ||
        row.getAttribute("data-inst-card") ||
        row.getAttribute("data-open-inst");
      if (instId) {
        e.preventDefault();
        openInstanceContextMenu(instId, e.clientX, e.clientY);
        return;
      }
    }
    // Keep text selection copy/paste menu inside inputs, console, and error toasts; block native browser menu everywhere else
    const allowNative = e.target.closest("input, textarea, .console-box, .toast-msg, .markdown-prose");
    if (!allowNative) {
      e.preventDefault();
      closeInstanceContextMenu();
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      closeInstanceContextMenu();
      const openModals = document.querySelectorAll(".modal-backdrop:not(.hidden)");
      const searchOpen = el("brand-search-shell")?.classList.contains("is-open");
      const lbOpen = document.querySelector(".u061-overlay.is-open");
      if (state.activeView === "browser" && openModals.length === 0 && !searchOpen && !lbOpen) {
        setView(state.prevNonBrowserView || "play");
      }
    }
  });
  window.addEventListener("scroll", closeInstanceContextMenu, true);

  document.addEventListener("click", async (e) => {
    const ctxMenu = el("conquest-context-menu");
    if (ctxMenu && !ctxMenu.classList.contains("hidden") && !ctxMenu.contains(e.target)) {
      closeInstanceContextMenu();
    }
    const pop = el("account-popover");
    if (!pop.classList.contains("hidden") && !pop.contains(e.target) && !el("sidebar-account-btn").contains(e.target)) {
      pop.classList.add("hidden");
      el("sidebar-account-btn")?.setAttribute("aria-expanded", "false");
      document.querySelector(".sidebar")?.classList.remove("popover-open");
      if (state.activeView === "browser" && !document.querySelector(".modal-backdrop:not(.hidden)")) {
        requestAnimationFrame(() => mountEmbeddedBrowser(state.browserUrl));
      }
    }
    const moreWrap = el("detail-more-wrap");
    if (moreWrap && !moreWrap.contains(e.target)) {
      el("detail-more-menu")?.classList.add("hidden");
    }
    const clickedKebabWrap = e.target.closest(".dropdown-wrap");
    for (const menu of document.querySelectorAll(".content-kebab-menu:not(.hidden), .java-kebab-menu:not(.hidden)")) {
      if (!clickedKebabWrap || !clickedKebabWrap.contains(menu)) {
        menu.classList.add("hidden");
      }
    }

    // Context menu action dispatch
    const cardPinBtn = e.target.closest("[data-card-pin]");
    if (cardPinBtn) {
      e.stopPropagation();
      const pid = cardPinBtn.getAttribute("data-card-pin");
      const target = state.instances.find((i) => i.id === pid);
      if (target) {
        window.ConquestUX?.triggerBookmarkBurst?.(cardPinBtn);
        try {
          await invoke("toggle_pin_instance", { instanceId: target.id, pinned: !target.pinned });
          await reloadCoreState();
          showToast(target.pinned ? `Unpinned ${target.name}` : `Pinned ${target.name}`, "ok");
        } catch (err) {
          showToast(err, "err");
        }
      }
      return;
    }

    const ctxActionBtn = e.target.closest("[data-ctx-action]");
    if (ctxActionBtn) {
      const action = ctxActionBtn.getAttribute("data-ctx-action");
      const instId = state.contextMenuInstId;
      closeInstanceContextMenu();
      const inst = state.instances.find((i) => i.id === instId);
      if (!inst) return;
      if (action === "play") {
        await triggerPlayInstance(inst.id);
      } else if (action === "quickplay") {
        await triggerQuickPlayInstance(inst.id);
      } else if (action === "pin") {
        try {
          await invoke("toggle_pin_instance", { instanceId: inst.id, pinned: !inst.pinned });
          await reloadCoreState();
          showToast(inst.pinned ? `Unpinned ${inst.name}` : `Pinned ${inst.name}`, "ok");
        } catch (err) {
          showToast(err, "err");
        }
      } else if (action === "settings") {
        await openInstanceDetail(inst.id, "settings");
      } else if (action === "folder") {
        invoke("open_folder_in_os", { path: inst.dirPath }).catch((err) => showToast(err, "err"));
      } else if (action === "duplicate") {
        try {
          const cloned = await invoke("duplicate_instance", { id: inst.id });
          await reloadCoreState();
          await openInstanceDetail(cloned.id);
          showToast(`Created copy: ${cloned.name}`, "ok");
        } catch (err) {
          showToast(err, "err");
        }
      } else if (action === "export") {
        state.exportTargetId = inst.id;
        openModal("export-pack-modal");
      } else if (action === "delete") {
        const ok = await confirmDestructive({
          message: t(state.lang, "confirmDeleteProfileMsg", { name: inst.name }),
          allowDontAskAgain: true,
        });
        if (!ok) return;
        await invoke("delete_instance", { id: inst.id });
        if (state.selectedInstanceId === inst.id) state.selectedInstanceId = null;
        await reloadCoreState();
        if (state.activeView === "instance-detail" && !state.selectedInstanceId) setView("profiles");
      }
      return;
    }

    // 3D Card Flip button on Instance & Skin cards
    const flipBtn = e.target.closest("[data-flip-card]");
    if (flipBtn) {
      e.stopPropagation();
      const card = flipBtn.closest(".conquest-flip-card");
      card?.classList.toggle("is-flipped");
      return;
    }

    // Play Command-Deck & Greeting actions
    if (e.target.closest("#qa-new-profile-btn")) {
      await openNewProfileModal();
      return;
    }
    if (e.target.closest("#qa-import-pack-btn")) {
      openImportModal("archive");
      return;
    }
    if (e.target.closest("#qa-workshop-btn")) {
      setView("modhub");
      return;
    }
    if (e.target.closest("#play-manage-worlds-btn")) {
      const cmdInst = getCommandDeckInstance();
      if (cmdInst) await openInstanceDetail(cmdInst.id, "worlds");
      else setView("profiles");
      return;
    }
    const quickWorldBtn = e.target.closest("[data-quick-launch-world]");
    if (quickWorldBtn) {
      const raw = quickWorldBtn.getAttribute("data-quick-launch-world") || "";
      const sep = raw.indexOf("|");
      if (sep > 0) {
        const wInstId = raw.slice(0, sep);
        const wFolder = raw.slice(sep + 1);
        await triggerLaunchWorld(wInstId, wFolder);
      }
      return;
    }

    const selectCmdInst = e.target.closest("[data-select-cmd-inst]");
    if (selectCmdInst) {
      state.commandProfileId = selectCmdInst.getAttribute("data-select-cmd-inst");
      renderCommandDeck();
      return;
    }

    const launchQuickPlayBtn = e.target.closest("[data-launch-quick-play]");
    if (launchQuickPlayBtn) {
      e.stopPropagation();
      await triggerQuickPlayInstance(launchQuickPlayBtn.getAttribute("data-launch-quick-play"));
      return;
    }

    const openInstSettingsBtn = e.target.closest("[data-open-inst-settings]");
    if (openInstSettingsBtn) {
      e.stopPropagation();
      await openInstanceDetail(openInstSettingsBtn.getAttribute("data-open-inst-settings"), "settings");
      return;
    }

    const openInstConsoleBtn = e.target.closest("[data-open-inst-console]");
    if (openInstConsoleBtn) {
      e.stopPropagation();
      await openInstanceDetail(openInstConsoleBtn.getAttribute("data-open-inst-console"), "console");
      return;
    }

    if (e.target.closest("[data-deck-flip-front]")) {
      e.stopPropagation();
      state.deckForceFront = true;
      renderCommandDeckHeroOnly();
      return;
    }
    if (e.target.closest("[data-deck-flip-back]")) {
      e.stopPropagation();
      state.deckForceFront = false;
      renderCommandDeckHeroOnly();
      return;
    }

    const railOpenDetail = e.target.closest("[data-rail-open-detail]");
    if (railOpenDetail) {
      e.stopPropagation();
      await openInstanceDetail(railOpenDetail.getAttribute("data-rail-open-detail"));
      return;
    }

    const railNode = e.target.closest("[data-rail-inst]");
    if (railNode) {
      // Handled via dedicated pointerdown/pointerup (short click selects Active Launch Profile, 1.8s hold plays!)
      e.stopPropagation();
      return;
    }

    const nav = e.target.closest(".nav-item[data-view]");
    if (nav) {
      setView(nav.getAttribute("data-view"));
      return;
    }

    const closeMod = e.target.closest("[data-close-modal]");
    if (closeMod) {
      const mId = closeMod.getAttribute("data-close-modal");
      closeModal(mId);
      if (mId === "settings-modal" && state.settings) {
        applyAppearance(state.settings);
      }
      return;
    }

    const extBtn = e.target.closest("[data-open-ext], a[data-ext-href]");
    if (extBtn) {
      e.preventDefault();
      const url = extBtn.getAttribute("data-open-ext") || extBtn.getAttribute("data-ext-href");
      if (url) openUrlInBrowser(url);
      return;
    }

    const cancelBtn = e.target.closest("[data-cancel-task]");
    if (cancelBtn) {
      const tid = cancelBtn.getAttribute("data-cancel-task");
      await invoke("cancel_download_task", { taskId: tid });
      clearTaskOnSuccess(tid);
      return;
    }

    const retryTaskBtn = e.target.closest("[data-retry-task]");
    if (retryTaskBtn) {
      const tid = retryTaskBtn.getAttribute("data-retry-task");
      const meta = state.taskRetryActions.get(tid);
      state.failedTasks.delete(tid);
      state.taskRetryActions.delete(tid);
      renderActiveTasks();
      if (typeof meta?.retryFn === "function") {
        meta.retryFn();
      }
      return;
    }

    const dismissFailedBtn = e.target.closest("[data-dismiss-failed-task]");
    if (dismissFailedBtn) {
      const tid = dismissFailedBtn.getAttribute("data-dismiss-failed-task");
      state.failedTasks.delete(tid);
      state.taskRetryActions.delete(tid);
      renderActiveTasks();
      return;
    }

    const equipCapeBtn = e.target.closest("[data-equip-cape]");
    if (equipCapeBtn) {
      await equipMsaCape(equipCapeBtn.getAttribute("data-equip-cape") || "");
      return;
    }

    const switchAcc = e.target.closest("[data-switch-acc]");
    if (switchAcc) {
      const id = switchAcc.getAttribute("data-switch-acc");
      state.selectedSkinId = null;
      state.selectedDefaultSkinId = null;
      state.msaCapes = [];
      state.activeCapeId = null;
      state.capeOwnerAccountId = null;
      await invoke("set_active_account", { id });
      el("account-popover").classList.add("hidden");
      invoke("sync_minecraft_launcher_skins", { autoOnce: false }).catch(() => null);
      await reloadCoreState();
      return;
    }

    const delAcc = e.target.closest("[data-del-acc]");
    if (delAcc) {
      const id = delAcc.getAttribute("data-del-acc");
      const acc = state.accounts.find((a) => a.id === id);
      const ok = await confirmDestructive({
        message: t(state.lang, "confirmDeleteGenericMsg", { name: acc?.username || id }),
      });
      if (!ok) return;
      await invoke("delete_account", { id });
      await reloadCoreState();
      return;
    }

    const playShelfBtn = e.target.closest("[data-play-shelf]");
    if (playShelfBtn) {
      switchPlayShelfTab(playShelfBtn.getAttribute("data-play-shelf"));
      return;
    }

    const themeOpt = e.target.closest("[data-theme-opt]");
    if (themeOpt) {
      state.themeDraft = themeOpt.getAttribute("data-theme-opt");
      syncAppearanceModalSelections();
      previewAppearanceFromModal();
      return;
    }

    const accentDot = e.target.closest("[data-accent-hex]");
    if (accentDot) {
      state.accentDraft = accentDot.getAttribute("data-accent-hex");
      syncAppearanceModalSelections();
      previewAppearanceFromModal();
      return;
    }

    const bgOpt = e.target.closest("[data-bg-hex]");
    if (bgOpt) {
      state.bgColorDraft = bgOpt.getAttribute("data-bg-hex") || "";
      syncAppearanceModalSelections();
      previewAppearanceFromModal();
      return;
    }

    const waveOpt = e.target.closest("[data-wave-hex]");
    if (waveOpt) {
      state.pixelWaveColorDraft = waveOpt.getAttribute("data-wave-hex") || "";
      syncAppearanceModalSelections();
      previewAppearanceFromModal();
      return;
    }

    const bgEffectBtn = e.target.closest("[data-bg-effect]");
    if (bgEffectBtn) {
      state.bgEffectDraft = bgEffectBtn.getAttribute("data-bg-effect") || "ascii";
      syncAppearanceModalSelections();
      previewAppearanceFromModal();
      return;
    }

    const cardAnimBtn = e.target.closest("[data-card-anim]");
    if (cardAnimBtn) {
      state.cardAnimDraft = cardAnimBtn.getAttribute("data-card-anim") || "both";
      syncAppearanceModalSelections();
      previewAppearanceFromModal();
      return;
    }


    const driveCard = e.target.closest("[data-select-drive-root]");
    if (driveCard) {
      const targetRoot = driveCard.getAttribute("data-select-drive-root");
      if (el("set-storage-new-root") && targetRoot) {
        el("set-storage-new-root").value = targetRoot;
      }
      for (const dc of document.querySelectorAll("#set-storage-drives .drive-card")) {
        dc.classList.toggle("active", dc === driveCard);
      }
      return;
    }

    const javaSrcBtn = e.target.closest("[data-java-source]");
    if (javaSrcBtn) {
      state.javaSourceDraft = javaSrcBtn.getAttribute("data-java-source");
      syncAppearanceModalSelections();
      renderJavaList();
      if (state.settings) {
        state.settings.javaSource = state.javaSourceDraft;
        invoke("update_settings", { settings: state.settings }).catch(() => {});
      }
      return;
    }

    const importTabBtn = e.target.closest("[data-import-tab]");
    if (importTabBtn) {
      const tab = importTabBtn.getAttribute("data-import-tab");
      switchImportTab(tab);
      if (tab === "sklauncher" && state.sklauncherInstances.length === 0) {
        await scanSklauncherInstances(el("sk-dir-input")?.value || "");
      }
      return;
    }

    const skImpBtn = e.target.closest("[data-sk-import]");
    if (skImpBtn) {
      const id = skImpBtn.getAttribute("data-sk-import");
      const taskId = makeTaskId(`sk-${id}`);
      const prevTxt = skImpBtn.textContent;
      skImpBtn.disabled = true;
      skImpBtn.textContent = t(state.lang, "btnInstalling");
      closeModal("import-pack-modal");
      try {
        const res = await invoke("import_sklauncher_instance", {
          directory: state.sklauncherDir || el("sk-dir-input")?.value || null,
          instanceId: id,
          customName: null,
          taskId,
        });
        await reloadCoreState();
        if (res.instanceId) await openInstanceDetail(res.instanceId);
        showToast(`Imported ${res.installedFiles.length} file(s) from SKlauncher`, "ok");
      } catch (err) {
        skImpBtn.disabled = false;
        skImpBtn.textContent = prevTxt;
        if (!String(err).toLowerCase().includes("cancelled")) showToast(err, "err");
      } finally {
        clearActiveTask(taskId);
      }
      return;
    }

    if (e.target.closest("#cmd-new-profile-btn")) {
      await openNewProfileModal();
      return;
    }

    if (e.target.closest("#cmd-browse-modpacks-btn")) {
      state.modhubType = "modpack";
      state.modhubPage = 1;
      state.modhubCategories = [];
      state.modhubHits = [];
      setView("modhub");
      return;
    }

    const qPlay = e.target.closest("[data-quick-play], [data-card-play]");
    if (qPlay) {
      e.stopPropagation();
      const id = qPlay.getAttribute("data-quick-play") || qPlay.getAttribute("data-card-play");
      await triggerPlayInstance(id);
      return;
    }

    const openInst = e.target.closest("[data-open-inst], [data-recent-open]");
    if (openInst) {
      const id = openInst.getAttribute("data-open-inst") || openInst.getAttribute("data-recent-open");
      await openInstanceDetail(id);
      return;
    }

    const quickInstBtn = e.target.closest("[data-quick-install-proj]");
    if (quickInstBtn) {
      e.stopPropagation();
      await handleQuickInstallProject(quickInstBtn);
      return;
    }

    const openProj = e.target.closest("[data-open-project-id]");
    if (openProj) {
      await openProjectDetail(
        openProj.getAttribute("data-open-project-plat"),
        openProj.getAttribute("data-open-project-id"),
        openProj.getAttribute("data-open-project-type"),
        state.activeView === "play" ? "play" : "modhub"
      );
      return;
    }

    // Mod Hub filters & pagination clicks
    const sourcePill = e.target.closest("#modhub-source-pills [data-search-platform]");
    if (sourcePill) {
      const plat = sourcePill.getAttribute("data-search-platform") || "modrinth";
      if (state.modhubPlatform !== plat) {
        state.modhubPlatform = plat;
        state.modhubPage = 1;
        state.modhubCategories = [];
        renderModHubFilterUI();
        await runModHubSearch();
      }
      return;
    }

    const typePill = e.target.closest("#modhub-type-pills [data-search-type]");
    if (typePill) {
      state.modhubType = typePill.getAttribute("data-search-type");
      state.modhubPage = 1;
      state.modhubCategories = [];
      renderModHubFilterUI();
      await runModHubSearch();
      return;
    }

    const loaderPill = e.target.closest("[data-filter-loader]");
    if (loaderPill) {
      const val = loaderPill.getAttribute("data-filter-loader");
      state.modhubLoader = state.modhubLoader === val ? "" : val;
      state.modhubPage = 1;
      renderModHubFilterUI();
      await runModHubSearch();
      return;
    }

    const catPill = e.target.closest("[data-filter-cat]");
    if (catPill) {
      const val = catPill.getAttribute("data-filter-cat");
      if (state.modhubCategories.includes(val)) {
        state.modhubCategories = state.modhubCategories.filter((c) => c !== val);
      } else {
        state.modhubCategories = [...state.modhubCategories, val];
      }
      state.modhubPage = 1;
      renderModHubFilterUI();
      await runModHubSearch();
      return;
    }

    const mhPageBtn = e.target.closest("[data-modhub-page]");
    if (mhPageBtn && !mhPageBtn.disabled) {
      state.modhubPage = Number(mhPageBtn.getAttribute("data-modhub-page"));
      await runModHubSearch();
      document.querySelector(".main-pane")?.scrollTo?.(0, 0);
      return;
    }

    const contentPageBtn = e.target.closest("[data-content-page]");
    if (contentPageBtn && !contentPageBtn.disabled) {
      state.contentPage = Number(contentPageBtn.getAttribute("data-content-page"));
      renderInstanceContentPage();
      el("detail-content-panel")?.scrollIntoView?.({ behavior: "smooth", block: "start" });
      return;
    }

    const worldsPageBtn = e.target.closest("[data-worlds-page]");
    if (worldsPageBtn && !worldsPageBtn.disabled) {
      state.worldsPage = Number(worldsPageBtn.getAttribute("data-worlds-page"));
      renderInstanceWorldsPage();
      el("detail-worlds-panel")?.scrollIntoView?.({ behavior: "smooth", block: "start" });
      return;
    }

    const verPageBtn = e.target.closest("[data-proj-ver-page]");
    if (verPageBtn && !verPageBtn.disabled) {
      state.projVerPage = Number(verPageBtn.getAttribute("data-proj-ver-page"));
      renderProjectVersions();
      return;
    }

    const clPageBtn = e.target.closest("[data-proj-cl-page]");
    if (clPageBtn && !clPageBtn.disabled) {
      state.projClPage = Number(clPageBtn.getAttribute("data-proj-cl-page"));
      renderProjectChangelogs();
      return;
    }

    const lightboxTrigger = e.target.closest("[data-lightbox-src]");
    if (lightboxTrigger) {
      if (window.ConquestUX?.openLightboxFrom) {
        window.ConquestUX.openLightboxFrom(lightboxTrigger);
      } else {
        el("lightbox-img").src = lightboxTrigger.getAttribute("data-lightbox-src");
        el("lightbox-caption").textContent = lightboxTrigger.getAttribute("data-lightbox-cap") || "";
        openModal("lightbox-modal");
      }
      return;
    }

    const instVer = e.target.closest("[data-install-ver]");
    if (instVer) {
      await installVersionAction({
        platform: instVer.getAttribute("data-install-plat"),
        versionId: instVer.getAttribute("data-install-ver"),
        downloadUrl: instVer.getAttribute("data-install-url"),
        manualUrl: instVer.getAttribute("data-install-manual"),
        title: instVer.getAttribute("data-install-name"),
      });
      return;
    }

    const kebabBtn = e.target.closest("[data-content-kebab]");
    if (kebabBtn) {
      e.stopPropagation();
      const wrap = kebabBtn.closest(".dropdown-wrap");
      const menu = wrap?.querySelector(".content-kebab-menu");
      const willOpen = menu?.classList.contains("hidden");
      for (const m of document.querySelectorAll(".content-kebab-menu:not(.hidden), .java-kebab-menu:not(.hidden)")) {
        m.classList.add("hidden");
      }
      if (menu && willOpen) menu.classList.remove("hidden");
      return;
    }

    const javaKebabBtn = e.target.closest("[data-java-kebab]");
    if (javaKebabBtn) {
      e.stopPropagation();
      const wrap = javaKebabBtn.closest(".dropdown-wrap");
      const menu = wrap?.querySelector(".java-kebab-menu");
      const willOpen = menu?.classList.contains("hidden");
      for (const m of document.querySelectorAll(".content-kebab-menu:not(.hidden), .java-kebab-menu:not(.hidden)")) {
        m.classList.add("hidden");
      }
      if (menu && willOpen) menu.classList.remove("hidden");
      return;
    }

    const javaSetDefBtn = e.target.closest("[data-java-set-default]");
    if (javaSetDefBtn) {
      const jPath = javaSetDefBtn.getAttribute("data-java-set-default") || "";
      javaSetDefBtn.closest(".java-kebab-menu")?.classList.add("hidden");
      if (state.settings) {
        state.settings.defaultJavaPath = jPath;
        if (el("set-default-java")) el("set-default-java").value = jPath;
        renderJavaList();
        invoke("update_settings", { settings: state.settings }).catch(() => {});
        showToast("Default Java runtime updated", "ok");
      }
      return;
    }

    const javaInspectBtn = e.target.closest("[data-java-inspect]");
    if (javaInspectBtn) {
      const rtId = javaInspectBtn.getAttribute("data-java-inspect");
      javaInspectBtn.closest(".java-kebab-menu")?.classList.add("hidden");
      const rt = state.runtimes.find((r) => r.id === rtId);
      if (rt) {
        navigator.clipboard?.writeText(rt.path).catch(() => {});
        showToast(`Java ${rt.majorVersion} ${rt.vendor} ${rt.fullVersion} · ${tr("javaCopiedPathToast", "Path copied")}`, "ok");
      }
      return;
    }

    const javaOpenDirBtn = e.target.closest("[data-java-open-dir]");
    if (javaOpenDirBtn) {
      const dirPath = javaOpenDirBtn.getAttribute("data-java-open-dir");
      javaOpenDirBtn.closest(".java-kebab-menu")?.classList.add("hidden");
      if (dirPath) invoke("open_folder_in_os", { path: dirPath }).catch((err) => showToast(err, "err"));
      return;
    }

    const viewWorkshopBtn = e.target.closest("[data-view-in-workshop]");
    if (viewWorkshopBtn) {
      const projectId = viewWorkshopBtn.getAttribute("data-view-in-workshop");
      const projectPlat = viewWorkshopBtn.getAttribute("data-view-in-workshop-plat") || "modrinth";
      const projectType = viewWorkshopBtn.getAttribute("data-view-in-workshop-type") || "mod";
      viewWorkshopBtn.closest(".content-kebab-menu")?.classList.add("hidden");
      if (projectId) {
        await openProjectDetail(projectPlat, projectId, projectType, "instance-detail");
      }
      return;
    }

    const openFileDirBtn = e.target.closest("[data-open-file-dir]");
    if (openFileDirBtn) {
      const dirPath = openFileDirBtn.getAttribute("data-open-file-dir");
      openFileDirBtn.closest(".content-kebab-menu")?.classList.add("hidden");
      if (dirPath) {
        await invoke("open_folder_in_os", { path: dirPath });
      }
      return;
    }

    const delF = e.target.closest("[data-del-file]");
    if (delF) {
      const filename = delF.getAttribute("data-del-file");
      delF.closest(".content-kebab-menu")?.classList.add("hidden");
      const ok = await confirmDestructive({
        message: t(state.lang, "confirmDeleteGenericMsg", { name: filename }),
        allowDontAskAgain: true,
      });
      if (!ok) return;
      await invoke("delete_content_file", {
        instanceId: state.selectedInstanceId,
        kind: state.detailTab,
        worldName: getCurrentWorldTarget(),
        filename,
      });
      await refreshInstanceContentList();
      return;
    }

    const launchWorldBtn = e.target.closest("[data-launch-world]");
    if (launchWorldBtn) {
      const folderName = launchWorldBtn.getAttribute("data-launch-world");
      await triggerLaunchWorld(state.selectedInstanceId, folderName);
      return;
    }

    const backupWorldBtn = e.target.closest("[data-backup-world]");
    if (backupWorldBtn) {
      const folderName = backupWorldBtn.getAttribute("data-backup-world");
      const prevTxt = backupWorldBtn.textContent;
      backupWorldBtn.disabled = true;
      backupWorldBtn.textContent = "...";
      try {
        const outPath = await invoke("backup_instance_world", {
          instanceId: state.selectedInstanceId,
          folderName,
        });
        showToast(tr("worldBackedUpToast", `World backed up to ${outPath}`, { path: outPath }), "ok");
      } catch (err) {
        showToast(err, "err");
      } finally {
        backupWorldBtn.disabled = false;
        backupWorldBtn.textContent = prevTxt;
      }
      return;
    }

    const openWorldDirBtn = e.target.closest("[data-open-world-folder]");
    if (openWorldDirBtn) {
      const folderName = openWorldDirBtn.getAttribute("data-open-world-folder");
      try {
        await invoke("open_world_folder", {
          instanceId: state.selectedInstanceId,
          folderName,
        });
      } catch (err) {
        showToast(err, "err");
      }
      return;
    }

    const delW = e.target.closest("[data-del-world]");
    if (delW) {
      const folderName = delW.getAttribute("data-del-world");
      const ok = await confirmDestructive({
        message: tr("worldConfirmDelete", `Permanently delete world "${folderName}"?`, { name: folderName }),
      });
      if (!ok) return;
      await invoke("delete_instance_world", { instanceId: state.selectedInstanceId, folderName });
      await refreshInstanceWorlds();
      return;
    }

    const friendJoinBtn = e.target.closest("[data-friend-join]");
    if (friendJoinBtn) {
      const srv = friendJoinBtn.getAttribute("data-friend-join");
      const targetInst = getCommandDeckInstance();
      if (!targetInst) {
        showToast("Create a profile first to join a friend's server.", "err");
        return;
      }
      await triggerQuickPlayInstance(targetInst.id, srv);
      return;
    }

    const friendRemoveBtn = e.target.closest("[data-friend-remove]");
    if (friendRemoveBtn) {
      const friendId = friendRemoveBtn.getAttribute("data-friend-remove");
      const fname = friendRemoveBtn.getAttribute("data-friend-name") || friendId;
      const active = state.accounts.find((a) => a.active);
      if (!active) return;
      const ok = await confirmDestructive({
        message: t(state.lang, "confirmDeleteGenericMsg", { name: fname }),
      });
      if (!ok) return;
      try {
        await invoke("remove_friend", { accountId: active.id, friendId });
        await refreshFriendsView();
        showToast(`Removed ${fname}`, "ok");
      } catch (err) {
        showToast(err, "err");
      }
      return;
    }

    const delShot = e.target.closest("[data-del-shot]");
    if (delShot) {
      e.stopPropagation();
      const filename = delShot.getAttribute("data-del-shot");
      await invoke("delete_instance_screenshot", { instanceId: state.selectedInstanceId, filename });
      await refreshInstanceScreenshots();
      return;
    }

    const javaBtn = e.target.closest("[data-install-java-major]");
    if (javaBtn) {
      const major = Number(javaBtn.getAttribute("data-install-java-major"));
      const src = state.javaSourceDraft || state.settings?.javaSource || "temurin";
      const runJavaInstall = async (btnRef) => {
        const taskId = makeTaskId(`java-${major}`);
        registerTaskRetry(taskId, `Java ${major} (${src})`, () => runJavaInstall(null));
        const prev = btnRef?.textContent;
        if (btnRef) {
          btnRef.disabled = true;
          btnRef.textContent = t(state.lang, "btnInstalling");
        }
        try {
          await invoke("install_java_runtime", { major, source: src, taskId });
          state.runtimes = await invoke("scan_java_runtimes");
          renderJavaList();
          clearTaskOnSuccess(taskId);
          showToast(`Java ${major} (${src}) installed`, "ok");
        } catch (err) {
          if (btnRef) {
            btnRef.disabled = false;
            btnRef.textContent = prev;
          }
          if (!String(err).toLowerCase().includes("cancelled")) {
            recordFailedTask(taskId, `Java ${major} (${src})`, err);
            showToast(formatFriendlyDownloadError(err), "err");
          } else {
            clearTaskOnSuccess(taskId);
          }
        } finally {
          clearActiveTask(taskId);
        }
      };
      await runJavaInstall(javaBtn);
      return;
    }

    const testJava = e.target.closest("[data-test-java]");
    if (testJava) {
      testJava.closest(".java-kebab-menu")?.classList.add("hidden");
      try {
        const rt = await invoke("test_java_runtime", { path: testJava.getAttribute("data-test-java") });
        showToast(`Java ${rt.majorVersion} OK (${rt.vendor} ${rt.fullVersion})`, "ok");
      } catch (err) {
        showToast(err, "err");
      }
      return;
    }

    const rmJava = e.target.closest("[data-remove-java]");
    if (rmJava) {
      rmJava.closest(".java-kebab-menu")?.classList.add("hidden");
      const rtId = rmJava.getAttribute("data-remove-java");
      const rt = state.runtimes.find((r) => r.id === rtId);
      const ok = await confirmDestructive({
        message: t(state.lang, "confirmDeleteGenericMsg", { name: rt ? `Java ${rt.majorVersion} (${rt.vendor})` : rtId }),
      });
      if (!ok) return;
      await invoke("remove_java_runtime", { id: rtId });
      state.runtimes = await invoke("scan_java_runtimes");
      renderJavaList();
      return;
    }

    const delSkin = e.target.closest("[data-del-skin]");
    if (delSkin) {
      e.stopPropagation();
      const id = delSkin.getAttribute("data-del-skin");
      const name = delSkin.getAttribute("data-del-skin-name");
      const ok = await confirmDestructive({
        message: t(state.lang, "confirmDeleteGenericMsg", { name }),
      });
      if (!ok) return;
      try {
        await invoke("delete_skin", { id });
        state.skinPortraitCache.delete(`${id}:classic`);
        state.skinPortraitCache.delete(`${id}:slim`);
        if (state.selectedSkinId === id) state.selectedSkinId = null;
        state.skins = await invoke("list_skins");
        await renderSkinLibrary();
        showToast(`Deleted skin ${name}`, "ok");
      } catch (err) {
        showToast(err, "err");
      }
      return;
    }

    const appSkin = e.target.closest("[data-apply-skin]");
    if (appSkin) {
      e.stopPropagation();
      await applySavedSkinById(appSkin.getAttribute("data-apply-skin"), state.skinVariant, appSkin);
      return;
    }

    const equipDef = e.target.closest("[data-equip-default-skin]");
    if (equipDef) {
      e.stopPropagation();
      await equipDefaultSkin(equipDef.getAttribute("data-equip-default-skin"), equipDef);
      return;
    }

    const prevSkin = e.target.closest("[data-preview-skin]");
    if (prevSkin && !e.target.closest("[data-del-skin]")) {
      const id = prevSkin.getAttribute("data-preview-skin");
      state.selectedSkinId = id;
      state.selectedDefaultSkinId = null;
      const sk = state.skins.find((s) => s.id === id);
      if (sk) {
        state.skinVariant = sk.variant;
        updateSkinVariantButtons();
      }
      updateWardrobeActiveCards();
      const dataUrl = await getCachedSkinDataUrl(id);
      if (state.skinViewer) {
        await state.skinViewer.loadSkin(dataUrl, {
          model: state.skinVariant === "slim" ? "slim" : "default",
        });
        applySkinOuterLayer();
        state.skinLobby?.triggerWave?.(1.3);
      }
      return;
    }

    const prevDefSkin = e.target.closest("[data-preview-default-skin]");
    if (prevDefSkin) {
      const defId = prevDefSkin.getAttribute("data-preview-default-skin");
      const spec = DEFAULT_SKIN_SPECS.find((s) => s.id === defId);
      if (!spec) return;
      state.selectedDefaultSkinId = spec.id;
      state.selectedSkinId = null;
      state.skinVariant = spec.variant;
      updateSkinVariantButtons();
      updateWardrobeActiveCards();
      if (state.skinViewer) {
        await state.skinViewer.loadSkin(spec.src, {
          model: state.skinVariant === "slim" ? "slim" : "default",
        });
        applySkinOuterLayer();
        state.skinLobby?.triggerWave?.(1.3);
      }
      return;
    }

    const expFmt = e.target.closest("[data-export-format]");
    if (expFmt) {
      const inst = state.instances.find((i) => i.id === state.exportTargetId);
      if (!inst) return;
      const format = expFmt.getAttribute("data-export-format");
      const ext = format === "mrpack" ? "mrpack" : "zip";
      const safeName = inst.name.replaceAll(/[^a-zA-Z0-9_-]+/g, "-");
      const destPath = await invoke("pick_export_destination", {
        defaultName: `${safeName}-${format}.${ext}`,
        ext,
      });
      if (!destPath) return;
      closeModal("export-pack-modal");
      try {
        const out = await invoke("export_pack_file", { instanceId: inst.id, format, destPath });
        showToast(`Exported: ${out}`, "ok");
      } catch (err) {
        showToast(err, "err");
      }
    }
  });

  el("sidebar-recent-list").addEventListener("dblclick", async (e) => {
    if (!state.settings?.doubleClickToLaunch) return;
    const row = e.target.closest("[data-recent-open]");
    if (row) await triggerPlayInstance(row.getAttribute("data-recent-open"));
  });

  // Account Switcher & Popover (#037)
  el("sidebar-account-btn").addEventListener("click", () => {
    const pop = el("account-popover");
    const isNowHidden = pop.classList.toggle("hidden");
    el("sidebar-account-btn")?.setAttribute("aria-expanded", String(!isNowHidden));
    if (!isNowHidden) {
      if (state.spotify?.visible) hideSpotifyDrawer(false);
      if (state.activeView === "browser") unmountEmbeddedBrowser();
    } else if (state.activeView === "browser" && !document.querySelector(".modal-backdrop:not(.hidden)")) {
      requestAnimationFrame(() => mountEmbeddedBrowser(state.browserUrl));
    }
    document.querySelector(".sidebar")?.classList.toggle("popover-open", !isNowHidden);
  });
  el("popover-add-account-btn")?.addEventListener("click", () => {
    el("account-popover").classList.add("hidden");
    el("sidebar-account-btn")?.setAttribute("aria-expanded", "false");
    document.querySelector(".sidebar")?.classList.remove("popover-open");
    el("offline-preview-head").src = renderFallbackPlayerHead(el("offline-username-input").value || "Player");
    openModal("add-account-modal");
  });
  el("popover-manage-accounts-btn")?.addEventListener("click", () => {
    el("account-popover").classList.add("hidden");
    el("sidebar-account-btn")?.setAttribute("aria-expanded", "false");
    document.querySelector(".sidebar")?.classList.remove("popover-open");
    openModal("manage-accounts-modal");
  });
  el("manage-open-add-account-btn").addEventListener("click", () => {
    closeModal("manage-accounts-modal");
    el("offline-preview-head").src = renderFallbackPlayerHead(el("offline-username-input").value || "Player");
    openModal("add-account-modal");
  });

  // Confirm Dialog
  el("confirm-cancel-btn").addEventListener("click", () => {
    closeModal("confirm-modal");
    if (state.confirmResolve) state.confirmResolve(false);
    state.confirmResolve = null;
  });
  el("confirm-ok-btn").addEventListener("click", async () => {
    const dontAsk = el("confirm-dont-ask-chk").checked && !el("confirm-dont-ask-wrap").classList.contains("hidden");
    closeModal("confirm-modal");
    if (dontAsk && state.settings) {
      state.settings.skipDeleteConfirmation = true;
      state.settings = await invoke("update_settings", { settings: state.settings });
    }
    if (state.confirmResolve) state.confirmResolve(true);
    state.confirmResolve = null;
  });

  // Account Auth (Clean Microsoft Account + Offline Account)
  el("btn-msa-webview-login").addEventListener("click", async () => {
    const btn = el("btn-msa-webview-login");
    el("msa-webview-status").classList.remove("hidden");
    btn.classList.add("ux-morph-btn");
    try {
      await window.ConquestUX?.runMorphButton?.(
        btn,
        () => invoke("start_msa_webview_login"),
        { loadingLabel: "Opening Microsoft", doneLabel: "Window open", resetMs: 2200 }
      );
    } catch (err) {
      el("msa-webview-status").classList.add("hidden");
      showToast(err, "err");
    }
  });
  el("offline-username-input").addEventListener("input", (e) => {
    el("offline-preview-head").src = renderFallbackPlayerHead(e.target.value || "Player");
  });
  el("offline-account-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    try {
      const acc = await invoke("add_offline_account", {
        username: el("offline-username-input").value,
      });
      el("offline-username-input").value = "";
      closeModal("add-account-modal");
      await reloadCoreState();
      showToast(`Added ${acc.username}`, "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });

  // Action Hub & Ecosystem buttons
  el("play-all-profiles-btn")?.addEventListener("click", () => setView("profiles"));
  el("sidebar-collapse-btn")?.addEventListener("click", () => {
    const autoOn = state.settings?.sidebarAutoCollapse !== false && !Boolean(state.settings?.sidebarCollapsed);
    if (autoOn && state.settings) {
      state.settings.sidebarAutoCollapse = false;
      state.settings.sidebarCollapsed = false;
    } else if (state.settings) {
      state.settings.sidebarCollapsed = !Boolean(state.settings.sidebarCollapsed);
      state.settings.sidebarAutoCollapse = false;
    }
    if (state.settings) {
      applyAppearance(state.settings);
      if (el("set-compact-sidebar")) el("set-compact-sidebar").checked = Boolean(state.settings.sidebarCollapsed);
      if (el("set-sidebar-auto-collapse")) el("set-sidebar-auto-collapse").checked = Boolean(state.settings.sidebarAutoCollapse);
      invoke("update_settings", { settings: state.settings }).catch(() => {});
    }
  });
  el("home-explore-all-btn")?.addEventListener("click", () => {
    state.modhubType = "modpack";
    state.modhubPage = 1;
    state.modhubCategories = [];
    state.modhubHits = [];
    setView("modhub");
  });
  el("about-open-site-btn")?.addEventListener("click", () =>
    openUrlInBrowser("https://www.conquestmc.top")
  );
  el("home-refresh-news-btn").addEventListener("click", async () => {
    try {
      state.news = await invoke("get_minecraft_news");
      renderCommandDeck();
    } catch (err) {
      showToast(err, "err");
    }
  });

  // Profiles & Detail Controls
  el("inst-search-input").addEventListener("input", renderProfilesLibrary);
  el("open-new-inst-btn").addEventListener("click", openNewProfileModal);
  el("empty-new-inst-btn").addEventListener("click", openNewProfileModal);
  el("open-import-pack-btn").addEventListener("click", () => openImportModal("archive"));
  el("empty-import-btn").addEventListener("click", () => openImportModal("archive"));
  el("back-to-library-btn").addEventListener("click", () => setView("profiles"));

  el("detail-play-btn").addEventListener("click", () => triggerPlayInstance(state.selectedInstanceId));
  el("detail-stop-btn").addEventListener("click", () => triggerPlayInstance(state.selectedInstanceId));
  el("detail-more-btn").addEventListener("click", (e) => {
    e.stopPropagation();
    el("detail-more-menu")?.classList.toggle("hidden");
  });
  el("detail-folder-btn").addEventListener("click", () => {
    el("detail-more-menu")?.classList.add("hidden");
    const inst = getSelectedInstance();
    if (inst) invoke("open_folder_in_os", { path: inst.dirPath });
  });
  el("detail-export-btn").addEventListener("click", () => {
    el("detail-more-menu")?.classList.add("hidden");
    state.exportTargetId = state.selectedInstanceId;
    openModal("export-pack-modal");
  });
  el("detail-duplicate-btn").addEventListener("click", async () => {
    el("detail-more-menu")?.classList.add("hidden");
    try {
      const cloned = await invoke("duplicate_instance", { id: state.selectedInstanceId });
      await reloadCoreState();
      await openInstanceDetail(cloned.id);
      showToast(`Created copy: ${cloned.name}`, "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });
  async function runRepairInstance(instId) {
    if (!instId) return;
    const inst = state.instances.find((i) => i.id === instId);
    const taskId = makeTaskId("repair");
    const label = `Repair ${inst?.name || "Profile"}`;
    registerTaskRetry(taskId, label, () => runRepairInstance(instId));
    try {
      await invoke("repair_instance", { id: instId, taskId });
      clearTaskOnSuccess(taskId);
      showToast("Profile files verified & repaired!", "ok");
    } catch (err) {
      if (!String(err).toLowerCase().includes("cancelled")) {
        recordFailedTask(taskId, label, err);
        showToast(formatFriendlyDownloadError(err), "err");
      } else {
        clearTaskOnSuccess(taskId);
      }
    } finally {
      clearActiveTask(taskId);
    }
  }
  el("detail-repair-btn").addEventListener("click", async () => {
    el("detail-more-menu")?.classList.add("hidden");
    await runRepairInstance(state.selectedInstanceId);
  });
  el("detail-delete-btn").addEventListener("click", async () => {
    el("detail-more-menu")?.classList.add("hidden");
    const inst = getSelectedInstance();
    if (!inst) return;
    const ok = await confirmDestructive({
      message: t(state.lang, "confirmDeleteProfileMsg", { name: inst.name }),
      allowDontAskAgain: true,
    });
    if (!ok) return;
    await invoke("delete_instance", { id: inst.id });
    state.selectedInstanceId = null;
    await reloadCoreState();
    setView("profiles");
  });

  el("detail-icon-change-btn").addEventListener("click", async () => {
    const inst = getSelectedInstance();
    if (!inst) return;
    let packIcon =
      inst.packIcon ||
      (inst.icon && (inst.icon.startsWith("data:") || inst.icon.startsWith("https://")) ? inst.icon : null);
    try {
      const fetched = await invoke("get_instance_pack_icon", { instanceId: inst.id });
      if (fetched) {
        packIcon = fetched;
        inst.packIcon = fetched;
      }
    } catch {}
    openIconPicker(
      inst.icon || "",
      async (newIcon) => {
        inst.icon = newIcon;
        el("detail-icon-img").src = resolveInstanceIconSrc(newIcon);
        renderSidebarRecents();
        renderProfilesLibrary();
        renderCommandDeck();
        try {
          await invoke("update_instance", {
            req: {
              id: inst.id,
              name: inst.name,
              javaPath: inst.javaPath,
              ramMb: inst.ramMb,
              jvmPreset: inst.jvmPreset,
              jvmArgs: inst.jvmArgs,
              quickPlayServer: inst.quickPlayServer,
              icon: newIcon,
              gpuPreference: inst.gpuPreference,
              windowWidth: inst.windowWidth,
              windowHeight: inst.windowHeight,
              fullscreen: inst.fullscreen,
            },
          });
          await reloadCoreState();
          renderInstanceHeader();
        } catch (err) {
          showToast(err, "err");
          await reloadCoreState();
        }
      },
      { packIcon }
    );
  });

  for (const btn of document.querySelectorAll("[data-detail-tab]")) {
    btn.addEventListener("click", () => switchDetailTab(btn.getAttribute("data-detail-tab")));
  }
  el("content-filter-input").addEventListener("input", () => {
    state.contentPage = 1;
    renderInstanceContentPage();
  });
  el("worlds-filter-input")?.addEventListener("input", () => {
    state.worldsPage = 1;
    renderInstanceWorldsPage();
  });
  el("detail-worlds-refresh-btn")?.addEventListener("click", refreshInstanceWorlds);
  el("datapack-world-select").addEventListener("change", async (e) => {
    state.dpWorldTarget = e.target.value || "";
    await refreshInstanceContentList();
  });
  el("detail-content-list").addEventListener("change", async (e) => {
    const chk = e.target.closest("input[data-toggle-file]");
    if (!chk || !state.selectedInstanceId) return;
    const filename = chk.getAttribute("data-toggle-file");
    chk.disabled = true;
    try {
      await invoke("toggle_content_file", {
        instanceId: state.selectedInstanceId,
        kind: state.detailTab,
        worldName: getCurrentWorldTarget(),
        filename,
      });
    } catch (err) {
      showToast(err, "err");
    }
    await refreshInstanceContentList();
  });
  el("detail-add-local-btn").addEventListener("click", async () => {
    try {
      const added = await invoke("add_local_content_files", {
        instanceId: state.selectedInstanceId,
        kind: state.detailTab,
        worldName: getCurrentWorldTarget(),
      });
      if (added?.length) showToast(`Added ${added.length} file(s)`, "ok");
      await refreshInstanceContentList();
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("detail-browse-btn").addEventListener("click", () => {
    const tType = contentTabToModhubType(state.detailTab);
    state.modhubType = tType;
    state.modhubPage = 1;
    state.modhubCategories = [];
    state.workshopReturnInstanceId = state.selectedInstanceId;
    state.workshopReturnTab = state.detailTab;
    syncDiscoverTargets(state.selectedInstanceId);
    applyTargetInstanceToModHubFilters();
    state.modhubHits = [];
    setView("modhub");
  });
  el("console-errors-only").addEventListener("change", renderConsole);
  el("console-clear-btn").addEventListener("click", () => {
    if (state.selectedInstanceId) state.logsByInstance[state.selectedInstanceId] = [];
    renderConsole();
  });
  el("console-copy-btn").addEventListener("click", () => {
    const text = el("console-output").innerText;
    navigator.clipboard?.writeText(text);
    showToast("Logs copied to clipboard", "ok");
  });

  el("inst-edit-ram").addEventListener("input", (e) => {
    el("inst-edit-ram-val").textContent = `${e.target.value} MB`;
  });
  el("inst-settings-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const inst = getSelectedInstance();
    if (!inst) return;
    const w = parseInt(el("inst-edit-width").value, 10);
    const h = parseInt(el("inst-edit-height").value, 10);
    try {
      await invoke("update_instance", {
        req: {
          id: inst.id,
          name: el("inst-edit-name").value,
          javaPath: el("inst-edit-java").value || null,
          ramMb: Number(el("inst-edit-ram").value),
          jvmPreset: el("inst-edit-preset").value,
          jvmArgs: el("inst-edit-jvm-args").value,
          quickPlayServer: el("inst-edit-quickplay").value || null,
          icon: inst.icon,
          gpuPreference: el("inst-edit-gpu").value,
          windowWidth: Number.isFinite(w) && w >= 640 ? w : null,
          windowHeight: Number.isFinite(h) && h >= 480 ? h : null,
          fullscreen: el("inst-edit-fullscreen").checked,
          engine: el("inst-edit-engine")?.value || inst.engine || "java",
        },
      });
      await reloadCoreState();
      renderInstanceHeader();
      showToast("Profile settings saved", "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });

  // New Profile & Block Icon Picker
  el("new-inst-icon-btn").addEventListener("click", () => {
    openIconPicker(state.newInstIcon, (chosen) => {
      state.newInstIcon = chosen;
      el("new-inst-icon-preview").src = resolveInstanceIconSrc(chosen);
    });
  });
  el("icon-search-input").addEventListener("input", () => renderIconPickerGrid(state.iconPickerCurrent));
  el("icon-picker-grid").addEventListener("click", (e) => {
    const tile = e.target.closest("[data-pick-icon]");
    if (!tile) return;
    const chosen = tile.getAttribute("data-pick-icon");
    closeModal("icon-picker-modal");
    if (state.iconPickerCallback) state.iconPickerCallback(chosen);
  });
  el("icon-upload-custom-btn").addEventListener("click", async () => {
    try {
      const dataUrl = await invoke("pick_custom_icon_file");
      if (!dataUrl) return;
      closeModal("icon-picker-modal");
      if (state.iconPickerCallback) state.iconPickerCallback(dataUrl);
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("new-inst-snapshots").addEventListener("change", populateNewInstMcVersions);
  el("new-inst-mc-ver").addEventListener("change", populateNewInstLoaderVersions);
  el("new-inst-loader-pills").addEventListener("click", (e) => {
    const p = e.target.closest("[data-loader]");
    if (p) selectNewInstLoader(p.getAttribute("data-loader"));
  });
  el("new-inst-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const isHorizon = state.newInstEngine === "horizon";
    const mc = isHorizon ? "26.3" : el("new-inst-mc-ver").value;
    const ldr = isHorizon ? "horizon" : state.newInstLoader;
    const rawName = el("new-inst-name").value.trim();
    const autoName = rawName || (isHorizon ? "Horizon Rust 26.3" : `Minecraft ${mc}${ldr !== "vanilla" ? ` ${ldr}` : ""}`);
    try {
      const created = await invoke("create_instance", {
        req: {
          name: autoName,
          mcVersion: mc,
          loader: ldr,
          loaderVersion: isHorizon || ldr === "vanilla" ? null : el("new-inst-loader-ver").value || null,
          ramMb: state.settings?.defaultRamMb || 4096,
          jvmPreset: state.settings?.defaultJvmPreset || "modpack_g1gc",
          quickPlayServer: null,
          icon: state.newInstIcon,
          engine: state.newInstEngine || "java",
        },
      });
      closeModal("new-inst-modal");
      const shouldLaunch = el("new-inst-launch-after").checked;
      state.commandProfileId = created.id;
      await reloadCoreState();
      syncDiscoverTargets(created.id);
      await openInstanceDetail(created.id, isHorizon ? "horizon" : "mods");
      if (shouldLaunch) await triggerPlayInstance(created.id);
    } catch (err) {
      showToast(err, "err");
    }
  });

  // Mod Hub v2 Controls
  el("modhub-back-inst-btn").addEventListener("click", async () => {
    const targetId = state.workshopReturnInstanceId || el("discover-target-inst").value || state.selectedInstanceId;
    if (targetId && state.instances.some((i) => i.id === targetId)) {
      await openInstanceDetail(targetId, state.workshopReturnTab || tabForModhubType(state.modhubType));
    } else {
      setView("profiles");
    }
  });
  el("modhub-open-target-btn").addEventListener("click", async () => {
    const targetId = el("discover-target-inst").value;
    if (!targetId) {
      showToast("Select a target profile first.", "err");
      return;
    }
    await openInstanceDetail(targetId, tabForModhubType(state.modhubType));
  });
  el("discover-target-inst").addEventListener("change", () => {
    state.modhubPage = 1;
    if (el("modhub-open-target-btn")) {
      el("modhub-open-target-btn").disabled = !(el("discover-target-inst")?.value);
    }
    applyTargetInstanceToModHubFilters();
    if (state.activeView === "modhub") runModHubSearch();
  });
  el("discover-mc-ver").addEventListener("change", () => {
    state.modhubPage = 1;
    runModHubSearch();
  });
  el("modhub-sort").addEventListener("change", (e) => {
    state.modhubSort = e.target.value;
    state.modhubPage = 1;
    runModHubSearch();
  });
  el("modhub-view-grid").addEventListener("click", () => {
    if (state.modhubViewMode === "grid") return;
    state.modhubViewMode = "grid";
    window.ConquestUX?.flipMorphContainer?.(
      el("discover-results"),
      () => {
        renderModHubFilterUI();
        renderModHubHits();
      },
      false
    );
  });
  el("modhub-view-list").addEventListener("click", () => {
    if (state.modhubViewMode === "list") return;
    state.modhubViewMode = "list";
    window.ConquestUX?.flipMorphContainer?.(
      el("discover-results"),
      () => {
        renderModHubFilterUI();
        renderModHubHits();
      },
      true
    );
  });
  el("modhub-clear-filters").addEventListener("click", () => {
    el("discover-query").value = "";
    el("discover-mc-ver").value = "";
    state.modhubLoader = "";
    state.modhubCategories = [];
    state.modhubSort = "downloads";
    el("modhub-sort").value = "downloads";
    state.modhubPage = 1;
    renderModHubFilterUI();
    runModHubSearch();
  });
  el("discover-query").addEventListener("input", () => {
    clearTimeout(state.modhubDebounceTimer);
    state.modhubPage = 1;
    state.modhubDebounceTimer = setTimeout(() => runModHubSearch(), 280);
  });
  el("discover-search-form").addEventListener("submit", (e) => {
    e.preventDefault();
    clearTimeout(state.modhubDebounceTimer);
    state.modhubPage = 1;
    runModHubSearch();
  });

  // Project Detail View Controls
  el("proj-back-btn").addEventListener("click", () => setView(state.previousModHubView || "modhub"));
  for (const b of document.querySelectorAll("[data-proj-tab]")) {
    b.addEventListener("click", () => switchProjectTab(b.getAttribute("data-proj-tab")));
  }
  el("proj-open-web-btn").addEventListener("click", () => {
    if (state.currentProject?.webUrl) {
      openUrlInBrowser(state.currentProject.webUrl);
    }
  });
  el("proj-ver-mc-filter").addEventListener("change", () => {
    state.projVerPage = 1;
    renderProjectVersions();
  });
  el("proj-ver-loader-filter").addEventListener("change", () => {
    state.projVerPage = 1;
    renderProjectVersions();
  });
  el("proj-ver-view-table").addEventListener("click", () => {
    state.projVerViewMode = "table";
    renderProjectVersions();
  });
  el("proj-ver-view-list").addEventListener("click", () => {
    state.projVerViewMode = "list";
    renderProjectVersions();
  });
  el("proj-quick-install-btn").addEventListener("click", async () => {
    const isPack = state.currentProject?.projectType === "modpack";
    const inst = state.instances.find((i) => i.id === el("proj-target-inst").value);
    let target = null;
    if (!isPack && inst) {
      const manualMc = el("proj-ver-mc-filter").value;
      const manualLdr = el("proj-ver-loader-filter").value;
      if (!manualMc && !manualLdr) {
        target = state.currentProjectVersions.find((v) => {
          const mcOk = !inst.mcVersion || (v.gameVersions || []).includes(inst.mcVersion);
          const ldrOk =
            state.currentProject?.projectType !== "mod" ||
            !inst.loader ||
            inst.loader === "vanilla" ||
            (v.loaders || []).includes(inst.loader);
          return mcOk && ldrOk;
        });
      }
    }
    const filtered = getFilteredProjectVersions();
    target = target || filtered[0] || state.currentProjectVersions[0];
    if (!target) {
      showToast("No downloadable version available.", "err");
      return;
    }
    await installVersionAction({
      platform: target.platform,
      versionId: target.id,
      downloadUrl: target.downloadUrl,
      manualUrl: target.manualUrl,
      title: state.currentProject?.title || target.fileName,
    });
  });

  // Skins Wardrobe Controls
  async function reloadSkinViewerModel(model) {
    if (!state.skinViewer) return;
    state.skinViewer.playerObject.skin.modelType = model;
    if (state.selectedDefaultSkinId) {
      const spec = DEFAULT_SKIN_SPECS.find((s) => s.id === state.selectedDefaultSkinId);
      if (spec) await state.skinViewer.loadSkin(spec.src, { model });
    } else if (state.selectedSkinId) {
      const dataUrl = await getCachedSkinDataUrl(state.selectedSkinId);
      await state.skinViewer.loadSkin(dataUrl, { model });
    } else {
      const active = state.accounts.find((a) => a.active);
      if (active) {
        const fallback = deterministicDefaultSkin(active.uuid || active.username).src;
        try {
          const cached = await invoke("get_account_skin_data_url", { accountId: active.id });
          await state.skinViewer.loadSkin(cached || fallback, { model });
        } catch {
          await state.skinViewer.loadSkin(fallback, { model });
        }
      }
    }
    applySkinOuterLayer();
  }

  el("skin-refresh-btn")?.addEventListener("click", async () => {
    state.selectedSkinId = null;
    state.selectedDefaultSkinId = null;
    state.pendingCapeId = undefined;
    state.headCache.clear();
    renderAccountUI();
    await invoke("sync_minecraft_launcher_skins", { autoOnce: false }).catch(() => null);
    await initOrRefreshSkinStudio(true);
  });

  for (const tabBtn of document.querySelectorAll("[data-wardrobe-tab]")) {
    tabBtn.addEventListener("click", () => setWardrobeTab(tabBtn.getAttribute("data-wardrobe-tab"), true));
  }

  el("wardrobe-cape-switch")?.addEventListener("click", async () => {
    const cur = getEffectiveCapeId();
    if (cur) {
      await previewMsaCape("");
    } else {
      const fallback = state.lastEnabledCapeId || state.msaCapes[0]?.id || "";
      if (fallback) await previewMsaCape(fallback);
    }
  });

  el("wardrobe-elytra-switch")?.addEventListener("click", async () => {
    state.capeBackMode = state.capeBackMode === "elytra" ? "cape" : "elytra";
    syncWardrobeHeaderAndSave();
    state.skinLobby?.moveToPreset?.("capes");
    const effId = getEffectiveCapeId();
    const chosen = state.msaCapes.find((c) => c.id === effId);
    if (chosen?.dataUrl) await loadCapeSafely(chosen.dataUrl);
  });

  el("wardrobe-save-btn")?.addEventListener("click", () => saveWardrobePending());
  el("wardrobe-reset-btn")?.addEventListener("click", () => resetWardrobePending());
  el("wardrobe-reset-cam-btn")?.addEventListener("click", () => {
    state.skinLobby?.moveToPreset?.(state.wardrobeTab || "skins");
  });

  el("skin-lookup-input")?.addEventListener("input", (e) => {
    state.skinSearchQuery = e.target.value || "";
    renderSkinLibrary();
    renderDefaultSkinGrid();
  });
  el("wardrobe-cape-search")?.addEventListener("input", (e) => {
    state.capeSearchQuery = e.target.value || "";
    const active = state.accounts.find((a) => a.active);
    renderCapesSection(state.msaCapes, state.activeCapeId, null, active?.kind === "msa");
  });

  for (const b of document.querySelectorAll(".skin-anim-btn")) {
    b.addEventListener("click", () => applySkinAnimation(b.getAttribute("data-anim")));
  }
  el("skin-variant-classic")?.addEventListener("click", async () => {
    state.skinVariant = "classic";
    updateSkinVariantButtons();
    await reloadSkinViewerModel("default");
  });
  el("skin-variant-slim")?.addEventListener("click", async () => {
    state.skinVariant = "slim";
    updateSkinVariantButtons();
    await reloadSkinViewerModel("slim");
  });
  el("skin-outer-layer-chk")?.addEventListener("change", (e) => {
    const show = e.target.checked;
    const sk = state.skinViewer?.playerObject?.skin;
    if (sk) {
      for (const part of ["head", "body", "leftArm", "rightArm", "leftLeg", "rightLeg"]) {
        if (sk[part]?.outerLayer) sk[part].outerLayer.visible = show;
      }
    }
  });

  el("skin-upload-btn")?.addEventListener("click", async () => {
    try {
      const added = await invoke("pick_and_import_skin", { variant: state.skinVariant });
      if (added) {
        state.selectedSkinId = added.id;
        state.selectedDefaultSkinId = null;
        state.skins = await invoke("list_skins");
        await renderSkinLibrary();
        updateWardrobeActiveCards();
        const dataUrl = await getCachedSkinDataUrl(added.id);
        if (state.skinViewer) {
          await state.skinViewer.loadSkin(dataUrl, { model: added.variant === "slim" ? "slim" : "default" });
          applySkinOuterLayer();
          state.skinLobby?.triggerWave?.(1.4);
        }
        showToast(`Imported skin: ${added.name}`, "ok");
      }
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("skin-lookup-form")?.addEventListener("submit", async (e) => {
    e.preventDefault();
    const rawUser = (el("skin-lookup-input")?.value || "").trim();
    if (!rawUser) return;
    try {
      const added = await invoke("lookup_skin_by_username", { username: rawUser });
      state.selectedSkinId = added.id;
      state.selectedDefaultSkinId = null;
      state.skinVariant = added.variant || state.skinVariant;
      state.skinSearchQuery = "";
      updateSkinVariantButtons();
      el("skin-lookup-input").value = "";
      state.skins = await invoke("list_skins");
      await Promise.all([renderSkinLibrary(), renderDefaultSkinGrid()]);
      const dataUrl = await getCachedSkinDataUrl(added.id);
      if (state.skinViewer) {
        await state.skinViewer.loadSkin(dataUrl, { model: added.variant === "slim" ? "slim" : "default" });
        applySkinOuterLayer();
        state.skinLobby?.triggerWave?.(1.4);
      }
      showToast(`Fetched skin of ${added.name}`, "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });

  // Settings Modal Controls
  el("open-settings-modal-btn")?.addEventListener("click", () => openSettingsModal("general"));
  for (const b of document.querySelectorAll(".settings-nav-btn")) {
    b.addEventListener("click", () => switchSettingsCategory(b.getAttribute("data-settings-cat")));
  }
  el("set-ram").addEventListener("input", (e) => {
    el("set-ram-val").textContent = `${e.target.value} MB`;
  });
  el("set-browse-java-btn").addEventListener("click", async () => {
    try {
      const picked = await invoke("pick_java_executable");
      if (!picked) return;
      const rt = await invoke("add_custom_java_runtime", { path: picked });
      state.runtimes = await invoke("scan_java_runtimes");
      renderJavaList();
      el("set-default-java").value = rt.path;
      showToast(`Added Java ${rt.majorVersion} ${rt.vendor}`, "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("set-scan-java-btn").addEventListener("click", async () => {
    state.runtimes = await invoke("scan_java_runtimes");
    renderJavaList();
    showToast(`Found ${state.runtimes.length} Java runtimes`, "ok");
  });
  el("set-refresh-gpu-btn").addEventListener("click", async () => {
    state.gpus = await invoke("detect_gpus");
    renderGpuList();
  });
  el("set-open-data-btn").addEventListener("click", () => {
    if (state.settings?.dataDir) invoke("open_folder_in_os", { path: state.settings.dataDir });
  });
  el("set-clear-cache-btn").addEventListener("click", async () => {
    const freed = await invoke("clear_launcher_cache");
    await refreshStorageBreakdown();
    showToast(`Cleared ${formatBytes(freed)} cache`, "ok");
  });
  el("set-storage-sort").addEventListener("change", renderStorageItems);
  el("set-storage-breakdown").addEventListener("change", (e) => {
    const chk = e.target.closest("[data-storage-sel]");
    if (!chk) return;
    const key = chk.getAttribute("data-storage-sel");
    if (chk.checked) state.selectedStorageKeys.add(key);
    else state.selectedStorageKeys.delete(key);
    el("set-storage-uninstall-btn").disabled = state.selectedStorageKeys.size === 0;
  });
  el("set-storage-uninstall-btn").addEventListener("click", async () => {
    if (state.selectedStorageKeys.size === 0) return;
    const targets = [...state.selectedStorageKeys].map((key) => {
      const idx = key.indexOf(":");
      return { kind: key.slice(0, idx), id: key.slice(idx + 1) };
    });
    const ok = await confirmDestructive({
      message: t(state.lang, "confirmDeleteGenericMsg", { name: `${targets.length} items` }),
    });
    if (!ok) return;
    try {
      const freed = await invoke("delete_storage_items", { targets });
      await reloadCoreState();
      await refreshStorageBreakdown();
      renderJavaList();
      showToast(`Freed ${formatBytes(freed)}`, "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });

  // Live Appearance Preview Controls
  el("set-accent-custom")?.addEventListener("input", (e) => {
    state.accentDraft = e.target.value;
    syncAppearanceModalSelections();
    previewAppearanceFromModal();
  });
  el("set-friends-enabled")?.addEventListener("change", () => {
    previewAppearanceFromModal();
  });

  // Java Default Toggle Switch
  for (const listId of ["set-java-slots", "set-java-list"]) {
    el(listId)?.addEventListener("change", (e) => {
      const chk = e.target.closest("input[data-java-default-toggle]");
      if (!chk) return;
      const path = chk.checked ? chk.getAttribute("data-java-default-toggle") : "";
      if (state.settings) {
        state.settings.defaultJavaPath = path;
        if (el("set-default-java")) el("set-default-java").value = path;
        renderJavaList();
        invoke("update_settings", { settings: state.settings }).catch(() => {});
        showToast(path ? "Set as default Java runtime" : "Java runtime set to Auto-Match", "ok");
      }
    });
  }

  // Storage Drive Switcher Controls
  el("set-storage-browse-btn")?.addEventListener("click", async () => {
    try {
      let dir = null;
      try {
        dir = await invoke("pick_storage_folder");
      } catch {
        dir = await invoke("pick_sklauncher_folder");
      }
      if (dir && el("set-storage-new-root")) {
        el("set-storage-new-root").value = dir;
      }
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("set-storage-switch-btn")?.addEventListener("click", async () => {
    const newRoot = (el("set-storage-new-root")?.value || "").trim();
    if (!newRoot) {
      showToast("Select a drive or enter a target storage folder path first.", "err");
      return;
    }
    const migrateExisting = Boolean(el("set-storage-migrate-chk")?.checked);
    const btn = el("set-storage-switch-btn");
    const prev = btn.textContent;
    btn.disabled = true;
    btn.textContent = "...";
    try {
      const res = await invoke("set_storage_location", { newRoot, migrateExisting });
      const activeRoot = res?.activeRoot || newRoot;
      if (el("set-data-dir")) el("set-data-dir").value = activeRoot;
      await reloadCoreState();
      await refreshStorageBreakdown();
      await refreshStorageDrives();
      const extra = res?.restartRecommended ? " Restart launcher to complete full move." : "";
      showToast(`Storage switched to ${activeRoot}.${extra}`, "ok");
    } catch (err) {
      showToast(err, "err");
    } finally {
      btn.disabled = false;
      btn.textContent = prev;
    }
  });


  // Friends View Controls (Strictly Microsoft Accounts Only)
  el("friends-signin-msa-btn")?.addEventListener("click", () => {
    openModal("add-account-modal");
  });
  el("friends-refresh-btn")?.addEventListener("click", refreshFriendsView);
  el("friends-sync-xbox-btn")?.addEventListener("click", async () => {
    const active = state.accounts.find((a) => a.active);
    if (!active || active.kind !== "msa") {
      showToast(tr("friendsMsaOnlyTitle", "Microsoft account required"), "err");
      return;
    }
    const btn = el("friends-sync-xbox-btn");
    const prev = btn.textContent;
    btn.disabled = true;
    btn.textContent = "...";
    try {
      const res = await invoke("sync_xbox_friends", { accountId: active.id });
      await refreshFriendsView();
      showToast(res?.message || "Xbox friends synced!", "ok");
    } catch (err) {
      showToast(err, "err");
    } finally {
      btn.disabled = false;
      btn.textContent = prev;
    }
  });
  el("friend-add-form")?.addEventListener("submit", async (e) => {
    e.preventDefault();
    const active = state.accounts.find((a) => a.active);
    if (!active) {
      showToast("Create or select an account first", "err");
      return;
    }
    const username = (el("friend-username-input")?.value || "").trim();
    const note = (el("friend-note-input")?.value || "").trim();
    if (!username) return;
    const btn = el("friend-add-submit-btn");
    try {
      await (window.ConquestUX?.runMorphButton
        ? window.ConquestUX.runMorphButton(
            btn,
            async () => {
              const added = await invoke("add_friend", {
                accountId: active.id,
                username,
                note,
              });
              if (el("friend-username-input")) el("friend-username-input").value = "";
              if (el("friend-note-input")) el("friend-note-input").value = "";
              await refreshFriendsView();
              showToast(`Added friend ${added?.username || username}!`, "ok");
            },
            { loadingLabel: "Adding", doneLabel: "Added" }
          )
        : (async () => {
            const added = await invoke("add_friend", { accountId: active.id, username, note });
            if (el("friend-username-input")) el("friend-username-input").value = "";
            if (el("friend-note-input")) el("friend-note-input").value = "";
            await refreshFriendsView();
            showToast(`Added friend ${added?.username || username}!`, "ok");
          })());
    } catch (err) {
      showToast(err, "err");
    }
  });

  el("blocked-mods-open-folder-btn")?.addEventListener("click", () => {
    if (state.blockedModsDir) {
      invoke("open_folder_in_os", { path: state.blockedModsDir }).catch((err) => showToast(err, "err"));
    }
  });

  window.matchMedia?.("(prefers-color-scheme: light)")?.addEventListener?.("change", () => {
    if (state.settings?.themeMode === "system") applyAppearance(state.settings);
  });

  el("settings-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const minLaunch = el("set-min-launch").checked;
    const payload = {
      ...state.settings,
      language: el("set-language").value,
      openOnStartup: el("set-startup").checked,
      minimizeToTray: el("set-min-tray").checked,
      minimizeOnLaunch: minLaunch,
      closeLauncherOnPlay: minLaunch,
      doubleClickToLaunch: el("set-dbl-click").checked,
      alwaysOpenConsole: el("set-open-console").checked,
      disablePlaytimeTracking: el("set-disable-playtime").checked,
      skipDeleteConfirmation: el("set-skip-delete").checked,
      quickPlayEnabled: el("set-quick-play-enabled") ? el("set-quick-play-enabled").checked : true,
      autoTrackLastServer: el("set-auto-track-server") ? el("set-auto-track-server").checked : true,
      pixelBgEnabled: false,
      themeMode: state.themeDraft || "dark",
      accentColor: state.accentDraft || "#dc2626",
      bgParallaxEnabled: el("set-bg-parallax") ? el("set-bg-parallax").checked : true,
      bgDim: el("set-bg-dim") ? Number(el("set-bg-dim").value) : 56,
      bgBlur: el("set-bg-blur") ? Number(el("set-bg-blur").value) : 0,
      dockAutoHide: el("set-dock-auto-hide") ? el("set-dock-auto-hide").checked : false,
      railHoldEnabled: el("set-rail-hold-enabled") ? el("set-rail-hold-enabled").checked : true,
      railHoldMs: el("set-rail-hold-ms") ? Number(el("set-rail-hold-ms").value) : 1800,
      customBgFile: state.bgPresetDraft !== undefined ? state.bgPresetDraft : (state.settings?.customBgFile || ""),
      startupAnimationEnabled: el("set-startup-anim") ? el("set-startup-anim").checked : true,
      glassEffects: false,
      javaSource: state.javaSourceDraft || "temurin",
      defaultJavaPath: el("set-default-java").value || "",
      useDedicatedGpu: el("set-use-dedicated-gpu") ? el("set-use-dedicated-gpu").checked : true,
      gpuPreference: el("set-gpu-pref").value,
      discordRpcEnabled: el("set-discord-rpc") ? el("set-discord-rpc").checked : true,
      friendsEnabled: el("set-friends-enabled") ? el("set-friends-enabled").checked : true,
      privacyShareServer: el("set-privacy-share-server") ? el("set-privacy-share-server").checked : true,
      windowWidth: Number(el("set-win-w").value) || 1280,
      windowHeight: Number(el("set-win-h").value) || 720,
      fullscreen: el("set-fullscreen").checked,
      defaultRamMb: Number(el("set-ram").value),
      defaultJvmPreset: el("set-preset").value,
      defaultJvmArgs: el("set-default-jvm-args").value,
      maxConcurrentDownloads: Number(el("set-concurrency").value) || 12,
      preferredBrowser: el("set-preferred-browser")?.value || "auto",
      launcherAutoCheckUpdates: el("set-auto-check-updates") ? el("set-auto-check-updates").checked : true,
      spotifyEnabled: el("set-spotify-enabled") ? el("set-spotify-enabled").checked : true,
      socialApiUrl: (el("set-social-api-url")?.value || "").trim(),
    };
    try {
      state.settings = await invoke("update_settings", { settings: payload });
      closeModal("settings-modal");
      await reloadCoreState();
      showToast("Settings saved!", "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });

  // Import Pack & SKLauncher Importer Modal
  el("sk-browse-btn").addEventListener("click", async () => {
    const dir = await invoke("pick_sklauncher_folder");
    if (dir) {
      el("sk-dir-input").value = dir;
      await scanSklauncherInstances(dir);
    }
  });
  el("sk-scan-btn").addEventListener("click", () => {
    scanSklauncherInstances(el("sk-dir-input").value || "");
  });

  // Import Pack Modal
  el("pick-import-file-btn").addEventListener("click", async () => {
    const path = await invoke("pick_modpack_archive");
    if (!path) return;
    state.importPath = path;
    el("import-path-input").value = path;
    try {
      const preview = await invoke("inspect_pack_file", { path });
      el("import-preview-box").innerHTML = `
        <strong>[${escapeHtml(preview.format.toUpperCase())}] ${escapeHtml(preview.name)}</strong>
        <div class="subtext">${escapeHtml(preview.mcVersion)} · ${escapeHtml(preview.loader)}${preview.loaderVersion ? ` ${escapeHtml(preview.loaderVersion)}` : ""} · ${preview.fileCount} files</div>`;
      el("import-preview-box").classList.remove("hidden");
      el("import-custom-name").value = preview.name;
      el("start-import-btn").disabled = false;
    } catch (err) {
      showToast(err, "err");
      el("start-import-btn").disabled = true;
    }
  });
  async function runImportPackFile(importPath, customName) {
    const taskId = makeTaskId("import");
    const label = customName || importPath.split(/[\\/]/).pop() || "Modpack Import";
    registerTaskRetry(taskId, label, () => runImportPackFile(importPath, customName));
    try {
      const res = await invoke("import_pack_file", {
        path: importPath,
        customName: customName || null,
        taskId,
      });
      await reloadCoreState();
      const count = res?.installedFiles?.length || 0;
      clearTaskOnSuccess(taskId);
      showToast(`Imported ${count} file(s)`, "ok");
      showBlockedModsIfAny(res, res?.instanceId);
      if (res.instanceId) await openInstanceDetail(res.instanceId);
    } catch (err) {
      if (!String(err).toLowerCase().includes("cancelled")) {
        recordFailedTask(taskId, label, err);
        showToast(formatFriendlyDownloadError(err), "err");
      } else {
        clearTaskOnSuccess(taskId);
      }
    } finally {
      clearActiveTask(taskId);
    }
  }
  el("start-import-btn").addEventListener("click", async () => {
    if (!state.importPath) return;
    const path = state.importPath;
    const customName = el("import-custom-name").value.trim() || null;
    closeModal("import-pack-modal");
    await runImportPackFile(path, customName);
  });

  // Custom Frameless Titlebar Controls & Quick Actions
  function syncWindowMaxIcon(isMax) {
    el("win-max-icon").classList.toggle("hidden", Boolean(isMax));
    el("win-restore-icon").classList.toggle("hidden", !Boolean(isMax));
    document.body.classList.toggle("win-maximized", Boolean(isMax));
  }

  el("app-titlebar")?.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || e.detail !== 1) return;
    if (e.target.closest("button, a, input, select, textarea, .account-popover, .downloads-popover, .brand-search-bar, .brand-search-dropdown, .spotify-titlebar-wrap")) {
      return;
    }
    invoke("window_start_dragging").catch(() => {});
  });
  el("win-min-btn").addEventListener("click", () => {
    invoke("window_minimize").catch(() => {});
  });
  el("win-max-btn").addEventListener("click", async () => {
    try {
      const max = await invoke("window_toggle_maximize");
      syncWindowMaxIcon(max);
      requestAnimationFrame(() => {
        syncEmbeddedBrowserBounds();
        syncSpotifyBounds();
      });
      setTimeout(() => {
        syncEmbeddedBrowserBounds();
        syncSpotifyBounds();
      }, 120);
    } catch {}
  });
  el("win-close-btn").addEventListener("click", () => {
    invoke("window_close").catch(() => {});
  });
  el("titlebar-support-btn")?.addEventListener("click", () => {
    openUrlInBrowser("https://www.conquestmc.top/#donate");
  });
  el("titlebar-settings-btn").addEventListener("click", () => openSettingsModal("general"));

  // Native OS Drag-and-Drop for Content Tabs (Mods, Resource Packs, Shaders, Data Packs)
  const setContentDropHighlight = (on) => {
    const isContent =
      state.activeView === "instance-detail" &&
      ["mods", "resourcepacks", "shaderpacks", "datapacks"].includes(state.detailTab);
    const active = Boolean(on && isContent && state.selectedInstanceId);
    el("detail-content-panel")?.classList.toggle("drag-over", active);
    el("content-drop-overlay")?.classList.toggle("hidden", !active);
    el("content-drop-overlay")?.classList.toggle("visible", active);
  };
  const handleDroppedFilePaths = async (paths) => {
    setContentDropHighlight(false);
    const isContent =
      state.activeView === "instance-detail" &&
      ["mods", "resourcepacks", "shaderpacks", "datapacks"].includes(state.detailTab);
    if (!isContent || !state.selectedInstanceId || !Array.isArray(paths) || paths.length === 0) {
      return;
    }
    try {
      const added = await invoke("import_dropped_content_files", {
        instanceId: state.selectedInstanceId,
        kind: state.detailTab,
        worldName: getCurrentWorldTarget(),
        paths,
      });
      if (added?.length) {
        showToast(`Added ${added.length} file(s)`, "ok");
        await refreshInstanceContentList();
      }
    } catch (err) {
      showToast(err, "err");
    }
  };
  if (typeof window.__TAURI__?.webview?.getCurrentWebview === "function") {
    try {
      await window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(async (event) => {
        const kind = event?.payload?.type;
        if (kind === "enter" || kind === "over") {
          setContentDropHighlight(true);
        } else if (kind === "drop") {
          await handleDroppedFilePaths(event.payload.paths);
        } else {
          setContentDropHighlight(false);
        }
      });
    } catch {}
  } else if (tauriEvent?.listen) {
    try {
      await tauriEvent.listen("tauri://drag-enter", () => setContentDropHighlight(true));
      await tauriEvent.listen("tauri://drag-leave", () => setContentDropHighlight(false));
      await tauriEvent.listen("tauri://drag-drop", async (e) => {
        await handleDroppedFilePaths(e?.payload?.paths || []);
      });
    } catch {}
  }

  invoke("window_is_maximized").then(syncWindowMaxIcon).catch(() => {});
  let resizeSyncTimer = null;
  window.addEventListener("resize", () => {
    syncEmbeddedBrowserBounds();
    syncSpotifyBounds();
    clearTimeout(resizeSyncTimer);
    resizeSyncTimer = setTimeout(() => {
      invoke("window_is_maximized").then(syncWindowMaxIcon).catch(() => {});
      syncEmbeddedBrowserBounds();
      syncSpotifyBounds();
    }, 100);
  });

  // Single-Window Embedded Browser Toolbar + Brave / Chrome External Opener
  if (tauriEvent?.listen) {
    tauriEvent.listen("browser-url-changed", (e) => {
      const nextUrl = String(e?.payload || "").trim();
      if (nextUrl) {
        state.browserUrl = nextUrl;
        if (el("eb-url-input")) el("eb-url-input").value = nextUrl;
      }
    }).catch(() => {});
    tauriEvent.listen("spotify-state-changed", (e) => {
      if (e?.payload) applySpotifyState(e.payload);
    }).catch(() => {});
  }

  // External Spotify Now Playing Hook & Mini Player Controls (0 MB embedded WebView)
  el("spotify-launch-btn")?.addEventListener("click", () => openSpotifyDrawer());
  el("spotify-mini-toggle-btn")?.addEventListener("click", () => openSpotifyDrawer());
  el("spotify-mini-prev")?.addEventListener("click", (e) => {
    e.stopPropagation();
    sendSpotifyControl("prev");
  });
  el("spotify-mini-playpause")?.addEventListener("click", (e) => {
    e.stopPropagation();
    sendSpotifyControl("playpause");
  });
  el("spotify-mini-next")?.addEventListener("click", (e) => {
    e.stopPropagation();
    sendSpotifyControl("next");
  });
  startExternalSpotifyPolling();

  // Horizon Rust Engine Pills, Nightly Builds & Official Minecraft Hook
  el("new-inst-engine-pills")?.addEventListener("click", (e) => {
    const pill = e.target.closest("[data-engine]");
    if (!pill) return;
    applyNewInstEngineUI(pill.getAttribute("data-engine") || "java");
  });
  el("inst-edit-engine")?.addEventListener("change", (e) => {
    const isH = e.target.value === "horizon";
    el("inst-edit-java-fields")?.classList.toggle("hidden", isH);
    el("inst-edit-jvm-args-wrap")?.classList.toggle("hidden", isH);
  });
  async function installHorizonBuild(tag = null, triggerBtn = null) {
    const taskId = makeTaskId("horizon");
    const label = tag ? `Horizon ${tag}` : "Horizon Rust Nightly";
    registerTaskRetry(taskId, label, () => installHorizonBuild(tag, null));
    const prev = triggerBtn?.textContent;
    if (triggerBtn) {
      triggerBtn.disabled = true;
      triggerBtn.classList.add("btn-loading");
      triggerBtn.textContent = "Installing...";
    }
    try {
      const st = await invoke("install_horizon_runtime", { tag: tag || null, taskId });
      state.horizonStatus = st;
      renderHorizonStatusUI(st);
      renderHorizonNightlyPanel();
      renderInstanceHeader();
      if (state.activeView === "play") renderCommandDeck();
      if (state.activeView === "profiles") renderProfilesLibrary();
      clearTaskOnSuccess(taskId);
      showToast(`Horizon Rust ${st?.installedName || st?.installedTag || ""} ready`, "ok");
    } catch (err) {
      if (!String(err).toLowerCase().includes("cancelled")) {
        recordFailedTask(taskId, label, err);
        showToast(formatFriendlyDownloadError(err), "err");
      } else {
        clearTaskOnSuccess(taskId);
      }
    } finally {
      clearActiveTask(taskId);
      if (triggerBtn) {
        triggerBtn.disabled = false;
        triggerBtn.classList.remove("btn-loading");
        triggerBtn.textContent = prev;
      }
    }
  }
  async function prepareHorizonNow(triggerBtn = null) {
    const taskId = makeTaskId("horizon-prep");
    registerTaskRetry(taskId, "Horizon Resources", () => prepareHorizonNow(null));
    const prev = triggerBtn?.textContent;
    if (triggerBtn) {
      triggerBtn.disabled = true;
      triggerBtn.classList.add("btn-loading");
      triggerBtn.textContent = "Preparing...";
    }
    try {
      const st = await invoke("prepare_horizon_resources", { taskId });
      state.horizonStatus = st;
      renderHorizonStatusUI(st);
      renderHorizonNightlyPanel();
      clearTaskOnSuccess(taskId);
      showToast("Horizon Rust resources prepared and ready to play", "ok");
    } catch (err) {
      if (String(err).includes("[HORIZON_WIN7_INCOMPAT]")) {
        window.ConquestUX?.showHorizonWin7Notice?.(String(err));
      } else if (!String(err).toLowerCase().includes("cancelled")) {
        recordFailedTask(taskId, "Horizon Resources", err);
        showToast(formatFriendlyDownloadError(err), "err");
      } else {
        clearTaskOnSuccess(taskId);
      }
    } finally {
      clearActiveTask(taskId);
      if (triggerBtn) {
        triggerBtn.disabled = false;
        triggerBtn.classList.remove("btn-loading");
        triggerBtn.textContent = prev;
      }
    }
  }
  el("horizon-install-btn")?.addEventListener("click", () => {
    const btn = el("horizon-install-btn");
    if (window.ConquestUX?.runMorphButton) {
      window.ConquestUX.runMorphButton(btn, () => installHorizonBuild(null, btn), {
        loadingLabel: "Installing",
        doneLabel: "Ready",
      }).catch(() => {});
    } else {
      installHorizonBuild(null, btn);
    }
  });
  el("horizon-update-latest-btn")?.addEventListener("click", () => installHorizonBuild(null, el("horizon-update-latest-btn")));
  el("horizon-prepare-btn")?.addEventListener("click", () => prepareHorizonNow(el("horizon-prepare-btn")));
  el("horizon-settings-prepare-btn")?.addEventListener("click", () => prepareHorizonNow(el("horizon-settings-prepare-btn")));
  el("horizon-refresh-releases-btn")?.addEventListener("click", async () => {
    const btn = el("horizon-refresh-releases-btn");
    btn?.classList.add("btn-loading");
    await refreshHorizonStatus(true);
    btn?.classList.remove("btn-loading");
    showToast(
      state.horizonStatus?.updateAvailable
        ? `New Horizon Nightly ${state.horizonStatus?.latestRelease?.name || ""} available`
        : "Horizon Nightly builds are up to date",
      "ok"
    );
  });
  el("horizon-pick-mc-btn")?.addEventListener("click", async () => {
    try {
      const st = await invoke("pick_official_minecraft_dir");
      state.horizonStatus = st;
      renderHorizonStatusUI(st);
      renderHorizonNightlyPanel();
      if (st?.officialMinecraftDir) {
        showToast(`Linked Official Minecraft folder: ${st.officialMinecraftDir}`, "ok");
      }
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("horizon-nightly-list")?.addEventListener("click", async (e) => {
    const btn = e.target.closest("[data-install-horizon-tag]");
    if (!btn) return;
    await installHorizonBuild(btn.getAttribute("data-install-horizon-tag"), btn);
  });

  // World Downloader & Local World ZIP Importer
  el("detail-worlds-import-btn")?.addEventListener("click", async () => {
    if (!state.selectedInstanceId) return;
    try {
      const zipPath = await invoke("pick_world_archive");
      if (!zipPath) return;
      const res = await invoke("install_world_from_local_zip", {
        instanceId: state.selectedInstanceId,
        zipPath,
        customName: null,
      });
      showToast(`Imported world ${res?.displayName || res?.folderName || ""}`, "ok");
      if (state.detailTab === "worlds") await refreshInstanceWorldsList();
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("detail-worlds-browse-btn")?.addEventListener("click", () => {
    state.workshopReturnInstanceId = state.selectedInstanceId;
    state.workshopReturnTab = "worlds";
    state.modhubPlatform = "curseforge";
    state.modhubType = "world";
    state.modhubPage = 1;
    setView("modhub");
    renderModHubFilterUI();
    runModHubSearch();
  });

  // Friends Cloud Setup + Friend Requests Accept/Decline
  el("friends-cloud-setup-btn")?.addEventListener("click", () => openSettingsModal("privacy"));
  el("friends-requests-list")?.addEventListener("click", async (e) => {
    const cancelBtn = e.target.closest("[data-friend-req-cancel]");
    if (cancelBtn) {
      const targetUser = cancelBtn.getAttribute("data-friend-req-cancel");
      const active = state.accounts.find((a) => a.active);
      if (!active || !targetUser) return;
      cancelBtn.disabled = true;
      try {
        await invoke("remove_friend", { accountId: active.id, friendId: `mongo_${targetUser}` });
        await refreshFriendsView();
        showToast(`Cancelled friend request to ${targetUser}`, "ok");
      } catch (err) {
        showToast(err, "err");
        cancelBtn.disabled = false;
      }
      return;
    }
    const btn = e.target.closest("[data-friend-req-act]");
    if (!btn) return;
    const active = state.accounts.find((a) => a.active);
    if (!active) return;
    const accept = btn.getAttribute("data-friend-req-act") === "accept";
    const requestId = btn.getAttribute("data-friend-req-id");
    btn.disabled = true;
    try {
      await invoke("respond_friend_request", { accountId: active.id, requestId, accept });
      await refreshFriendsView();
      showToast(accept ? "Friend request accepted" : "Friend request declined", "ok");
    } catch (err) {
      showToast(err, "err");
      btn.disabled = false;
    }
  });

  // Magnetic Dynamic Arc Wave + Wheel Scroll + 1.8s Hold-to-Play / Short-Click-to-Select on Profile Rail
  const railViewport = el("play-rail-viewport");
  const railStrip = el("play-profiles-strip");
  railViewport?.addEventListener(
    "wheel",
    (e) => {
      const vpH = getRailViewportHeight();
      const totalH = state.instances.length * RAIL_SLOT_PITCH + 8;
      if (totalH <= vpH) return;
      e.preventDefault();
      scrollProfilesRailBy(e.deltaY * 0.72);
    },
    { passive: false }
  );
  railStrip?.addEventListener("pointerover", (e) => {
    const slot = e.target.closest(".play-rail-slot[data-rail-idx]");
    if (!slot) return;
    const idx = Number(slot.getAttribute("data-rail-idx"));
    if (Number.isFinite(idx) && state.hoveredRailIdx !== idx) {
      state.hoveredRailIdx = idx;
      updateRailArcGeometry();
    }
  });
  railViewport?.addEventListener("pointerleave", () => {
    if (state.hoveredRailIdx !== null) {
      state.hoveredRailIdx = null;
      updateRailArcGeometry();
    }
  });
  window.addEventListener("resize", () => {
    if (state.activeView === "play") updateRailArcGeometry();
  });

  let railHoldTimer = null;
  let railHoldNode = null;
  let railHoldInstId = null;
  let railHoldTriggered = false;
  const cancelRailHold = () => {
    if (railHoldTimer) {
      clearTimeout(railHoldTimer);
      railHoldTimer = null;
    }
    if (railHoldNode) {
      railHoldNode.classList.remove("is-holding");
      const pill = railHoldNode.querySelector(".play-rail-play-pill");
      if (pill && railHoldInstId) {
        const { enabled: holdEnabled } = getRailHoldConfig();
        const st = state.statuses[railHoldInstId] || "idle";
        pill.classList.toggle("hidden", !holdEnabled);
        pill.textContent = formatRailPillLabel(st === "running" || st === "preparing", holdEnabled);
      }
    }
    railHoldNode = null;
    railHoldInstId = null;
  };
  railStrip?.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    if (e.target.closest("[data-rail-open-detail]")) return;
    const node = e.target.closest(".play-rail-node[data-rail-inst]");
    if (!node) return;
    cancelRailHold();
    railHoldNode = node;
    railHoldInstId = node.getAttribute("data-rail-inst");
    railHoldTriggered = false;
    const { enabled: holdEnabled, ms: holdMs } = getRailHoldConfig();
    if (!holdEnabled) return;
    node.classList.add("is-holding");
    const pill = node.querySelector(".play-rail-play-pill");
    if (pill) pill.textContent = "Charging...";
    const targetId = railHoldInstId;
    railHoldTimer = setTimeout(async () => {
      railHoldTriggered = true;
      cancelRailHold();
      if (!targetId) return;
      state.commandProfileId = targetId;
      state.deckForceFront = false;
      syncPlayProfilesRailStates();
      renderPlayWorldsStrip();
      await triggerPlayInstance(targetId);
    }, holdMs);
  });
  railStrip?.addEventListener("pointerup", (e) => {
    if (e.button !== 0) return;
    const releasedId = railHoldInstId;
    const wasTriggered = railHoldTriggered;
    const releasedNode = e.target.closest(".play-rail-node[data-rail-inst]");
    cancelRailHold();
    if (!wasTriggered && releasedId && releasedNode && releasedNode.getAttribute("data-rail-inst") === releasedId) {
      // Short click: switch Active Launch Profile hero card without launching!
      state.commandProfileId = releasedId;
      state.deckForceFront = false;
      renderCommandDeckHeroOnly(true);
      renderPlayWorldsStrip();
      syncPlayProfilesRailStates();
    }
  });
  railStrip?.addEventListener("pointerleave", cancelRailHold);
  railStrip?.addEventListener("pointercancel", cancelRailHold);
  window.addEventListener("pointerup", cancelRailHold);

  el("play-rail-up-btn")?.addEventListener("click", () => scrollProfilesRailBy(-RAIL_SLOT_PITCH * 2));
  el("play-rail-down-btn")?.addEventListener("click", () => scrollProfilesRailBy(RAIL_SLOT_PITCH * 2));

  // Auto-Hide Bottom Command Dock (Spring Bounce-Up on Hover)
  {
    const hoverZone = el("dock-hover-zone");
    const dockEl = el("command-dock");
    let dockHideTimer = null;
    const showDock = () => {
      if (!document.body.classList.contains("dock-auto-hide")) return;
      if (dockHideTimer) {
        clearTimeout(dockHideTimer);
        dockHideTimer = null;
      }
      dockEl?.classList.add("is-dock-revealed");
      hoverZone?.classList.add("is-dock-revealed");
    };
    const scheduleHideDock = () => {
      if (!document.body.classList.contains("dock-auto-hide")) return;
      if (dockHideTimer) clearTimeout(dockHideTimer);
      dockHideTimer = setTimeout(() => {
        if (hoverZone?.matches(":hover") || dockEl?.matches(":hover")) return;
        dockEl?.classList.remove("is-dock-revealed");
        hoverZone?.classList.remove("is-dock-revealed");
      }, 340);
    };
    hoverZone?.addEventListener("pointerenter", showDock);
    dockEl?.addEventListener("pointerenter", showDock);
    dockEl?.addEventListener("focusin", showDock);
    hoverZone?.addEventListener("pointerleave", scheduleHideDock);
    dockEl?.addEventListener("pointerleave", scheduleHideDock);
    dockEl?.addEventListener("focusout", scheduleHideDock);
  }

  // Custom Background Picker, Presets, Reset & Live Parallax / Dim / Blur / Hold Sliders
  el("bg-presets-grid")?.addEventListener("click", async (e) => {
    const card = e.target.closest("[data-bg-preset]");
    if (!card) return;
    const key = card.getAttribute("data-bg-preset") || "";
    state.bgPresetDraft = key;
    if (state.settings) {
      state.settings.customBgFile = key;
      invoke("update_settings", { settings: state.settings }).catch(() => {});
    }
    if (!key) {
      await applyCustomBackgroundMedia(null);
      showToast("Restored default background", "ok");
    } else {
      applyBuiltInPresetBackground(key);
      showToast(`Applied ${BUILTIN_BG_PRESETS[key]?.title || "preset"}`, "ok");
    }
  });
  el("set-bg-pick-btn")?.addEventListener("click", async () => {
    const btn = el("set-bg-pick-btn");
    btn.disabled = true;
    try {
      const payload = await invoke("pick_custom_background");
      if (payload) {
        state.bgPresetDraft = payload.fileName;
        if (state.settings) state.settings.customBgFile = payload.fileName;
        await applyCustomBackgroundMedia(payload);
        showToast(payload.isGif ? "Animated GIF background applied" : "Custom background applied", "ok");
      }
    } catch (err) {
      showToast(err, "err");
    } finally {
      btn.disabled = false;
    }
  });
  el("set-bg-clear-btn")?.addEventListener("click", async () => {
    try {
      await invoke("clear_custom_background");
      state.bgPresetDraft = "";
      if (state.settings) state.settings.customBgFile = "";
      await applyCustomBackgroundMedia(null);
      showToast("Restored default background", "ok");
    } catch (err) {
      showToast(err, "err");
    }
  });
  el("set-bg-parallax")?.addEventListener("change", (e) => {
    state.bgParallaxDraft = e.target.checked;
    previewAppearanceFromModal();
  });
  el("set-dock-auto-hide")?.addEventListener("change", (e) => {
    state.dockAutoHideDraft = e.target.checked;
    previewAppearanceFromModal();
  });
  el("set-rail-hold-enabled")?.addEventListener("change", (e) => {
    state.railHoldEnabledDraft = e.target.checked;
    el("set-rail-hold-slider-wrap")?.classList.toggle("is-disabled", !state.railHoldEnabledDraft);
  });
  el("set-rail-hold-ms")?.addEventListener("input", (e) => {
    state.railHoldMsDraft = Number(e.target.value);
    if (el("set-rail-hold-val")) el("set-rail-hold-val").textContent = `${(state.railHoldMsDraft / 1000).toFixed(1)}s`;
    previewAppearanceFromModal();
  });
  el("set-bg-dim")?.addEventListener("input", (e) => {
    state.bgDimDraft = Number(e.target.value);
    if (el("set-bg-dim-val")) el("set-bg-dim-val").textContent = `${state.bgDimDraft}%`;
    previewAppearanceFromModal();
  });
  el("set-bg-blur")?.addEventListener("input", (e) => {
    state.bgBlurDraft = Number(e.target.value);
    if (el("set-bg-blur-val")) el("set-bg-blur-val").textContent = `${state.bgBlurDraft}px`;
    previewAppearanceFromModal();
  });
  initBgParallax();

  // Launcher Auto-Update Controls
  el("about-check-update-btn")?.addEventListener("click", () => {
    const btn = el("about-check-update-btn");
    if (window.ConquestUX?.runMorphButton) {
      window.ConquestUX.runMorphButton(btn, () => checkLauncherUpdates(false), {
        loadingLabel: "Checking",
        doneLabel: "Checked",
      }).catch(() => {});
    } else {
      checkLauncherUpdates(false);
    }
  });
  el("about-install-update-btn")?.addEventListener("click", () => installLauncherUpdate(false));
  el("update-card-action-btn")?.addEventListener("click", () => installLauncherUpdate(false));
  el("titlebar-update-btn")?.addEventListener("click", () => openSettingsModal("about"));

  // Initial Load, Startup Intro & Non-blocking Command Deck Fetch + Auto MC Launcher Skin Sync
  try {
    await reloadCoreState();
    setView("play");
    playStartupIntro();
    if (state.settings?.customBgFile?.startsWith("preset:")) {
      applyBuiltInPresetBackground(state.settings.customBgFile);
    } else {
      invoke("get_custom_background")
        .then((bg) => {
          if (bg) applyCustomBackgroundMedia(bg);
        })
        .catch(() => null);
    }

    // Auto-sync Minecraft Launcher skins & check for launcher updates quietly on startup
    invoke("sync_minecraft_launcher_skins", { autoOnce: true }).catch(() => null);
    if (state.settings?.launcherAutoCheckUpdates !== false) {
      checkLauncherUpdates(true);
    }

    // Periodic MongoDB Cloud Friends presence heartbeat
    const sendPresenceHeartbeat = () => {
      const active = state.accounts.find((a) => a.active);
      if (!active || state.settings?.friendsEnabled === false) return;
      const runningId = Object.keys(state.statuses || {}).find((id) => state.statuses[id] === "running");
      const runningInst = runningId ? state.instances.find((i) => i.id === runningId) : null;
      invoke("update_friend_presence", {
        accountId: active.id,
        online: true,
        playingInstance: runningInst?.name || null,
        serverAddress: state.settings?.privacyShareServer !== false ? runningInst?.quickPlayServer || null : null,
        statusText: runningInst?.mcVersion || null,
      }).catch(() => {});
    };
    sendPresenceHeartbeat();
    setInterval(sendPresenceHeartbeat, 60000);

    Promise.allSettled([
      invoke("fetch_conquest_hub"),
      invoke("get_featured_content_hub"),
      invoke("get_minecraft_news"),
      invoke("get_playtime_summary"),
      invoke("get_horizon_status", { forceRefresh: false }),
    ]).then(([hubRes, featRes, newsRes, ptRes, horRes]) => {
      if (hubRes.status === "fulfilled") {
        state.hub = hubRes.value;
        if (el("hub-ver-badge")) {
          el("hub-ver-badge").textContent = state.hub.releaseVersion || "26.3-r8";
        }
        if (el("hub-changelog")) {
          el("hub-changelog").textContent =
            (state.lang === "vi" ? state.hub.changelogVi : state.hub.changelogEn) ||
            state.hub.changelogEn ||
            "ConquestMC 26.3 server core ecosystem.";
        }
      }
      if (featRes.status === "fulfilled") state.featuredContent = featRes.value || [];
      if (newsRes.status === "fulfilled") state.news = newsRes.value || [];
      if (ptRes.status === "fulfilled") state.playtime = ptRes.value;
      if (horRes.status === "fulfilled" && horRes.value) {
        state.horizonStatus = horRes.value;
        renderHorizonStatusUI(horRes.value);
        renderHorizonNightlyPanel();
        if (state.activeView === "profiles") renderProfilesLibrary();
        if (state.activeView === "instance-detail") renderInstanceHeader();
      }
      if (state.activeView === "play") renderCommandDeck();
    });
  } catch (err) {
    showToast(err, "err");
  }
}

function renderHorizonStatusUI(st) {
  const txt = el("horizon-status-text");
  const btn = el("horizon-install-btn");
  if (!txt || !btn || !st) return;
  const label = st.installedName || st.installedTag || "Horizon Rust";
  if (st.installed) {
    const prepLabel = st.resourcesReady ? "Resources Ready" : "Resources Pending";
    const mcLabel = st.officialMcFound ? "Official .minecraft Linked" : "Managed Assets";
    txt.textContent = `${label} · ${prepLabel} · ${mcLabel}`;
    btn.textContent = st.updateAvailable ? "Update Nightly" : "Reinstall Nightly";
  } else if (st.latestRelease) {
    txt.textContent = `Latest ${st.latestRelease.name} for Minecraft ${st.supportedMcVersion}`;
    btn.textContent = "Install Nightly";
  } else {
    txt.textContent = `Native Rust client for Minecraft ${st.supportedMcVersion}`;
    btn.textContent = "Install Nightly";
  }
}

function renderHorizonNightlyPanel() {
  const listEl = el("horizon-nightly-list");
  if (!listEl) return;
  const st = state.horizonStatus;
  if (!st) {
    listEl.innerHTML = `<div class="mh-skeleton" style="height: 68px;"></div><div class="mh-skeleton" style="height: 68px;"></div>`;
    return;
  }

  const statusLine = el("horizon-detail-status-line");
  const updatePill = el("horizon-update-pill");
  const updateBtn = el("horizon-update-latest-btn");
  const mcBadge = el("horizon-mc-hook-badge");
  const mcPath = el("horizon-mc-hook-path");
  const prepBtn = el("horizon-prepare-btn");

  if (statusLine) {
    if (st.installed) {
      statusLine.textContent = `Installed ${st.installedName || st.installedTag} for Minecraft ${st.supportedMcVersion} · ${st.resourcesReady ? "Resources Prepared" : "Resources Need Preparation"}`;
    } else {
      statusLine.textContent = `Not installed yet. Install the latest Nightly build for Minecraft ${st.supportedMcVersion}.`;
    }
  }
  updatePill?.classList.toggle("hidden", !st.updateAvailable);
  if (updatePill && st.updateAvailable) {
    updatePill.classList.add("badge-pulse");
    updatePill.textContent = st.latestRelease ? `New ${st.latestRelease.name}` : "Update Available";
  }
  if (updateBtn) {
    updateBtn.textContent = st.installed
      ? st.updateAvailable
        ? "Update to Latest Nightly"
        : "Reinstall Latest Nightly"
      : "Install Latest Nightly";
  }
  if (mcBadge && mcPath) {
    if (st.officialMcFound && st.officialMinecraftDir) {
      mcBadge.className = "badge badge-emerald";
      mcBadge.textContent = "Official 26.3 Linked";
      mcPath.textContent = st.officialMinecraftDir;
    } else if (st.officialMinecraftDir) {
      mcBadge.className = "badge badge-amber";
      mcBadge.textContent = "26.3 Not Played Officially";
      mcPath.textContent = `${st.officialMinecraftDir} · Conquest will use verified Mojang manifest`;
    } else {
      mcBadge.className = "badge";
      mcBadge.textContent = "Not Found";
      mcPath.textContent = "Install Official Minecraft 26.3 or choose your .minecraft folder";
    }
  }
  if (prepBtn) {
    prepBtn.textContent = st.resourcesReady ? "Reverify Resources" : "Prepare Resources";
  }

  const releases = Array.isArray(st.releases) ? st.releases : [];
  if (releases.length === 0) {
    listEl.innerHTML = `<div class="subtext" style="padding: 12px 0;">No Horizon Nightly releases loaded yet. Click Check Updates to refresh from GitHub.</div>`;
    return;
  }

  listEl.innerHTML = releases
    .map((rel, idx) => {
      const dateStr = formatDateShort(rel.publishedAt);
      const sizeStr = formatBytes(rel.sizeBytes);
      const isCurrent = Boolean(rel.isInstalled);
      const isLatest = idx === 0;
      const btnLabel = isCurrent
        ? "Installed"
        : isLatest && st.installed
        ? "Update"
        : "Install";
      return `
        <div class="horizon-release-row card-stagger ${isCurrent ? "is-current" : ""}" style="--stagger: ${Math.min(idx, 10)};">
          <div class="horizon-release-meta">
            <div style="display: flex; align-items: center; gap: 8px; flex-wrap: wrap;">
              <strong>${escapeHtml(rel.name || rel.tag)}</strong>
              <span class="badge mono">${escapeHtml(rel.tag)}</span>
              ${isLatest ? `<span class="badge badge-crimson">Latest</span>` : ""}
              ${isCurrent ? `<span class="badge badge-emerald">Active</span>` : ""}
            </div>
            <div class="subtext" style="margin: 0; font-size: 12px;">${escapeHtml(dateStr)} · ${escapeHtml(sizeStr)} · ${escapeHtml(rel.assetName)}</div>
            ${rel.body ? `<div class="horizon-release-body">${escapeHtml(rel.body)}</div>` : ""}
          </div>
          <div class="actions-row" style="flex-shrink: 0;">
            ${rel.htmlUrl ? `<button type="button" class="btn btn-ghost btn-sm" data-open-ext="${escapeHtml(rel.htmlUrl)}" title="View on GitHub">GitHub ↗</button>` : ""}
            <button type="button" class="btn ${isCurrent ? "btn-secondary" : "btn-primary"} btn-sm" data-install-horizon-tag="${escapeHtml(rel.tag)}">${escapeHtml(btnLabel)}</button>
          </div>
        </div>`;
    })
    .join("");
}

async function refreshHorizonStatus(forceRefresh = false) {
  try {
    const st = await invoke("get_horizon_status", { forceRefresh });
    state.horizonStatus = st;
    renderHorizonStatusUI(st);
    renderHorizonNightlyPanel();
    if (state.activeView === "instance-detail") renderInstanceHeader();
    if (state.activeView === "play") renderCommandDeck();
    if (state.activeView === "profiles") renderProfilesLibrary();
  } catch {}
}

function renderLauncherUpdateStatus() {
  const info = state.updateInfo;
  const statusEl = el("about-update-status");
  const installBtn = el("about-install-update-btn");
  const pillBtn = el("titlebar-update-btn");
  const pillLbl = el("titlebar-update-label");
  const card = el("launcher-update-card");
  const cardVer = el("update-card-version");
  const cardBtn = el("update-card-action-btn");
  const cardProg = el("update-card-progress");
  if (!info) return;
  if (info.updateAvailable && info.latestVersion) {
    const cleanVer = String(info.latestVersion).replace(/^v/i, "");
    if (statusEl) statusEl.textContent = `New build ${cleanVer} available from conquestmc.top`;
    installBtn?.classList.remove("hidden");
    pillBtn?.classList.remove("hidden");
    if (pillLbl) pillLbl.textContent = `Update ${cleanVer}`;
    if (card) {
      card.classList.remove("hidden");
      if (cardVer) cardVer.textContent = `Launcher ${cleanVer}`;
      if (cardBtn && !state.launcherUpdating) {
        cardBtn.disabled = false;
        cardBtn.textContent = "Update";
      }
      if (cardProg && !state.launcherUpdating) {
        cardProg.classList.add("hidden");
      }
    }
  } else {
    if (statusEl) statusEl.textContent = `Up to date on version ${info.currentVersion}`;
    installBtn?.classList.add("hidden");
    pillBtn?.classList.add("hidden");
    card?.classList.add("hidden");
  }
}

async function checkLauncherUpdates(silent = false) {
  const statusEl = el("about-update-status");
  if (!silent && statusEl) statusEl.textContent = "Checking conquestmc.top for updates...";
  try {
    const info = await invoke("check_launcher_update");
    state.updateInfo = info;
    renderLauncherUpdateStatus();

    const autoEnabled = state.settings?.launcherAutoCheckUpdates !== false;
    const canAutoInPlace = state.autoUpdateInPlaceSupported !== false;
    const canDirectDownload = Boolean(info.downloadUrl);
    if (
      info.updateAvailable &&
      info.latestVersion &&
      autoEnabled &&
      canAutoInPlace &&
      canDirectDownload &&
      state.autoUpdatedVersion !== info.latestVersion
    ) {
      state.autoUpdatedVersion = info.latestVersion;
      await installLauncherUpdate(true);
      return;
    }

    if (!silent) {
      showToast(
        info.updateAvailable
          ? `Update ${info.latestVersion} is ready to install`
          : `Conquest Launcher ${info.currentVersion} is up to date`,
        "ok"
      );
    }
  } catch (err) {
    if (!silent) showToast(err, "err");
  }
}

async function installLauncherUpdate(isAuto = false) {
  const info = state.updateInfo;
  if (!info || !info.downloadUrl || state.launcherUpdating) return;
  state.launcherUpdating = true;
  const btn = el("about-install-update-btn");
  const cardBtn = el("update-card-action-btn");
  const cardProg = el("update-card-progress");
  const cardFill = el("update-card-progress-fill");
  if (btn) btn.disabled = true;
  if (cardBtn) {
    cardBtn.disabled = true;
    cardBtn.textContent = isAuto ? "Auto updating..." : "Downloading...";
  }
  if (cardProg && cardFill) {
    cardProg.classList.remove("hidden");
    cardFill.style.width = "14%";
  }
  let willRestart = false;
  const taskId = makeTaskId("upd");
  const updateLabel = info.latestVersion
    ? `Launcher Update v${info.latestVersion}`
    : "Launcher Update";
  registerTaskRetry(taskId, updateLabel, () => installLauncherUpdate(false));
  try {
    const res = await invoke("download_and_install_update", {
      downloadUrl: info.downloadUrl,
      filename: info.filename || null,
      sha256: info.sha256 || null,
      taskId,
    });
    willRestart = Boolean(res?.shouldExit);
    clearTaskOnSuccess(taskId);
    if (willRestart) {
      if (cardBtn) cardBtn.textContent = "Restarting...";
      showToast("Applying update and restarting Conquest Launcher", "ok");
    } else {
      if (cardBtn) {
        cardBtn.disabled = false;
        cardBtn.textContent = "Update";
      }
      cardProg?.classList.add("hidden");
      showToast("Update package downloaded and opened", "ok");
    }
  } catch (err) {
    if (cardBtn) {
      cardBtn.disabled = false;
      cardBtn.textContent = "Retry Update";
    }
    cardProg?.classList.add("hidden");
    if (!String(err).toLowerCase().includes("cancelled")) {
      recordFailedTask(taskId, updateLabel, err);
      showToast(formatFriendlyDownloadError(err), "err");
    } else {
      clearTaskOnSuccess(taskId);
    }
  } finally {
    clearActiveTask(taskId);
    state.launcherUpdating = false;
    if (btn) btn.disabled = false;
    if (!willRestart && cardBtn) {
      cardBtn.disabled = false;
      if (cardBtn.textContent !== "Retry Update") cardBtn.textContent = "Update";
    }
  }
}

// =========================================================
// Animated Top-Left Crest Global Search (Profiles, Settings, Worlds, Workshop)
// =========================================================

const GLOBAL_SEARCH_SETTINGS_INDEX = [
  { id: "set-language", cat: "general", title: "Display Language", desc: "Switch interface language across 8 locales", keys: "language locale vietnamese english" },
  { id: "set-startup", cat: "general", title: "Open on System Startup", desc: "Launch automatically with Windows", keys: "startup boot windows autostart" },
  { id: "set-min-tray", cat: "general", title: "Minimize to System Tray", desc: "Keep app running in tray when closed", keys: "tray minimize background" },
  { id: "set-min-launch", cat: "general", title: "Minimize on Game Launch", desc: "Hide launcher window when Minecraft starts", keys: "minimize hide launch game" },
  { id: "set-spotify-enabled", cat: "general", title: "Spotify Music", desc: "Listen to Spotify inside Conquest Launcher", keys: "spotify music audio player song" },
  { id: "set-auto-check-updates", cat: "general", title: "Automatic Updates", desc: "Check conquestmc.top and update automatically", keys: "update auto version upgrade" },
  { id: "set-preferred-browser", cat: "general", title: "External Browser", desc: "Choose Brave or Chrome for external links", keys: "browser brave chrome link" },
  { id: "theme-opt-grid", cat: "appearance", title: "Theme Mode", desc: "Dark obsidian, pure OLED black, light or system", keys: "theme dark light oled mode color" },
  { id: "accent-swatches", cat: "appearance", title: "Accent Color", desc: "Customize Conquest Crimson and accent highlight", keys: "accent crimson color red highlight" },
  { id: "bg-presets-grid", cat: "appearance", title: "Custom Background and ASCII Prism", desc: "Choose ASCII Prism, ASCII Crimson, GIF or image wallpaper", keys: "background wallpaper ascii prism matrix gif image" },
  { id: "set-bg-parallax", cat: "appearance", title: "Dynamic Parallax Background", desc: "Subtle backdrop sway following cursor movement", keys: "parallax motion dynamic sway background" },
  { id: "set-dock-auto-hide", cat: "appearance", title: "Auto Hide Navigation Bar", desc: "Hide bottom dock automatically and bounce up on hover", keys: "dock hotbar taskbar navigation auto hide" },
  { id: "set-rail-hold-enabled", cat: "appearance", title: "Hold to Launch Profile", desc: "Hold click on any profile in left rail to start game", keys: "hold click rail profile duration launch" },
  { id: "horizon-status-card", cat: "java", title: "Horizon Rust Engine", desc: "Manage Horizon Rust Nightly runtime and official assets", keys: "horizon rust nightly 26.3 runtime engine" },
  { id: "set-ram", cat: "defaults", title: "Default Memory Allocation", desc: "Adjust JVM RAM size and garbage collection preset", keys: "ram memory jvm zgc g1gc performance" },
  { id: "set-gpu-pref", cat: "gpu", title: "Graphics Adapter", desc: "Select dedicated NVIDIA or AMD GPU for Minecraft", keys: "gpu graphics nvidia amd dedicated fps" },
  { id: "set-data-dir", cat: "storage", title: "Storage Location", desc: "Inspect cache, worlds, mods and move data directory", keys: "storage folder disk cache path clean" },
  { id: "set-discord-rpc", cat: "privacy", title: "Discord Rich Presence", desc: "Show active Minecraft profile on Discord status", keys: "discord rpc presence status privacy" },
  { id: "set-friends-enabled", cat: "privacy", title: "Friends Cloud Sync", desc: "Enable or disable Friends tab and cloud presence", keys: "friends social online sync" },
  { id: "about-check-update-btn", cat: "about", title: "About and Check Updates", desc: "View launcher build version and check for updates", keys: "about version updates changelog" },
];

const GLOBAL_SEARCH_QUICK_NAV = [
  { key: "play", title: "Play", desc: "Open main launch deck and recent worlds", keys: "play home launch lobby" },
  { key: "profiles", title: "Profiles", desc: "Manage Java Edition and Horizon Rust instances", keys: "profiles instances modpacks" },
  { key: "modhub", title: "Workshop", desc: "Browse Modrinth and CurseForge mods and modpacks", keys: "workshop mods modpacks shaders resourcepacks" },
  { key: "skins", title: "Skins", desc: "Customize 3D player skin and capes", keys: "skins cape avatar 3d" },
  { key: "friends", title: "Friends", desc: "View friends online and join servers together", keys: "friends social requests" },
  { key: "spotify", title: "Open Spotify Music", desc: "Open external Spotify and sync live now playing", keys: "spotify music listen song" },
  { key: "new-profile", title: "Create New Profile", desc: "Add a new Java or Horizon Rust profile", keys: "new create profile instance" },
  { key: "ascii-prism", title: "Apply ASCII Prism Background", desc: "Switch immediately to Obsidian Prism ASCII waves", keys: "ascii prism wave background matrix" },
];

function initGlobalBrandSearch() {
  const shell = el("brand-search-shell");
  const trigger = el("brand-search-trigger");
  const bar = el("brand-search-bar");
  const input = el("brand-search-input");
  const clearBtn = el("brand-search-clear");
  const dropdown = el("brand-search-dropdown");
  if (!shell || !trigger || !bar || !input || !dropdown) return;

  let isOpen = false;
  let items = [];
  let selectedIdx = 0;
  let remoteTimer = null;
  let remoteSeq = 0;
  let remoteHits = [];

  const closeSearch = () => {
    if (!isOpen) return;
    isOpen = false;
    shell.classList.remove("is-open");
    trigger.setAttribute("aria-expanded", "false");
    bar.setAttribute("aria-hidden", "true");
    dropdown.classList.add("hidden");
    input.blur();
    if (state.activeView === "browser" && !document.querySelector(".modal-backdrop:not(.hidden)")) {
      requestAnimationFrame(() => mountEmbeddedBrowser(state.browserUrl));
    }
  };

  const openSearch = () => {
    el("downloads-popover")?.classList.add("hidden");
    el("account-popover")?.classList.add("hidden");
    el("sidebar-account-btn")?.setAttribute("aria-expanded", "false");
    if (state.spotify?.visible) hideSpotifyDrawer(false);
    if (state.activeView === "browser") unmountEmbeddedBrowser();
    isOpen = true;
    shell.classList.add("is-open");
    trigger.setAttribute("aria-expanded", "true");
    bar.setAttribute("aria-hidden", "false");
    dropdown.classList.remove("hidden");
    renderResults();
    setTimeout(() => {
      input.focus();
      input.select();
    }, 60);
  };

  const executeItem = async (entry) => {
    if (!entry) return;
    closeSearch();
    if (entry.kind === "profile") {
      if (entry.playNow) {
        await triggerPlayInstance(entry.id);
      } else {
        await openInstanceDetail(entry.id, "overview");
      }
      return;
    }
    if (entry.kind === "world") {
      await triggerLaunchWorld(entry.instId, entry.folderName);
      return;
    }
    if (entry.kind === "setting") {
      openSettingsModal(entry.cat);
      setTimeout(() => {
        const target = el(entry.id);
        const row = target?.closest(".setting-row") || target;
        if (row) {
          row.scrollIntoView({ behavior: "smooth", block: "center" });
          row.classList.add("search-flash");
          setTimeout(() => row.classList.remove("search-flash"), 1600);
        }
      }, 120);
      return;
    }
    if (entry.kind === "workshop-hit") {
      const p = entry.project;
      await openProjectDetail(p.platform || "modrinth", p.id, p.projectType || "mod", state.activeView || "play");
      return;
    }
    if (entry.kind === "workshop-query") {
      setView("modhub");
      const qInput = el("discover-query");
      if (qInput) qInput.value = entry.query;
      state.modhubPage = 1;
      await runModHubSearch();
      return;
    }
    if (entry.kind === "nav") {
      if (entry.key === "spotify") {
        await openSpotifyDrawer();
      } else if (entry.key === "new-profile") {
        await openNewProfileModal();
      } else if (entry.key === "ascii-prism") {
        state.bgPresetDraft = "preset:ascii-prism";
        if (state.settings) {
          state.settings.customBgFile = "preset:ascii-prism";
          invoke("update_settings", { settings: state.settings }).catch(() => {});
        }
        applyBuiltInPresetBackground("preset:ascii-prism");
        showToast("Applied ASCII Prism background", "ok");
      } else {
        setView(entry.key);
      }
    }
  };

  const renderResults = () => {
    const rawQ = input.value.trim();
    const q = rawQ.toLowerCase();
    clearBtn?.classList.toggle("hidden", !rawQ);

    const groups = [];
    items = [];

    if (!q) {
      const quickEntries = GLOBAL_SEARCH_QUICK_NAV.slice(0, 7).map((n) => ({
        kind: "nav",
        key: n.key,
        title: n.title,
        desc: n.desc,
        tag: "Jump",
      }));
      groups.push({ label: "Quick Access", entries: quickEntries });

      const recentProfiles = (state.instances || []).slice(0, 4).map((inst) => ({
        kind: "profile",
        id: inst.id,
        title: inst.name,
        desc: `${inst.mcVersion} · ${inst.engine === "horizon" ? "Horizon Rust" : inst.loader}`,
        icon: resolveInstanceIconSrc(inst.icon),
        tag: "Profile",
      }));
      if (recentProfiles.length) groups.push({ label: "Profiles", entries: recentProfiles });
    } else {
      const profMatches = (state.instances || [])
        .filter((inst) => `${inst.name} ${inst.mcVersion} ${inst.loader} ${inst.engine}`.toLowerCase().includes(q))
        .slice(0, 5)
        .map((inst) => ({
          kind: "profile",
          id: inst.id,
          title: inst.name,
          desc: `${inst.mcVersion} · ${inst.engine === "horizon" ? "Horizon Rust" : inst.loader}`,
          icon: resolveInstanceIconSrc(inst.icon),
          tag: "Profile",
        }));
      if (profMatches.length) groups.push({ label: "Profiles", entries: profMatches });

      const worldMatches = [];
      for (const [instId, wList] of Object.entries(state.commandDeckWorlds || {})) {
        if (!Array.isArray(wList)) continue;
        const owner = state.instances.find((i) => i.id === instId);
        for (const w of wList) {
          if (`${w.displayName || ""} ${w.folderName || ""}`.toLowerCase().includes(q)) {
            worldMatches.push({
              kind: "world",
              instId,
              folderName: w.folderName,
              title: w.displayName || w.folderName,
              desc: owner ? `World in ${owner.name}` : "Saved World",
              icon: w.iconDataUrl || (owner ? resolveInstanceIconSrc(owner.icon) : ""),
              tag: "Play World",
            });
          }
        }
      }
      if (worldMatches.length) groups.push({ label: "Worlds", entries: worldMatches.slice(0, 4) });

      const setMatches = GLOBAL_SEARCH_SETTINGS_INDEX
        .filter((s) => `${s.title} ${s.desc} ${s.keys}`.toLowerCase().includes(q))
        .slice(0, 5)
        .map((s) => ({
          kind: "setting",
          id: s.id,
          cat: s.cat,
          title: s.title,
          desc: s.desc,
          tag: "Settings",
        }));
      if (setMatches.length) groups.push({ label: "Settings", entries: setMatches });

      const navMatches = GLOBAL_SEARCH_QUICK_NAV
        .filter((n) => `${n.title} ${n.desc} ${n.keys}`.toLowerCase().includes(q))
        .slice(0, 4)
        .map((n) => ({
          kind: "nav",
          key: n.key,
          title: n.title,
          desc: n.desc,
          tag: "Action",
        }));
      if (navMatches.length) groups.push({ label: "Actions", entries: navMatches });

      const workshopEntries = remoteHits.slice(0, 4).map((p) => ({
        kind: "workshop-hit",
        project: p,
        title: p.title || p.slug || "Project",
        desc: p.summary || p.description || p.author || "Workshop",
        icon: p.iconUrl || "",
        tag: p.projectType === "modpack" ? "Modpack" : "Mod",
      }));
      workshopEntries.push({
        kind: "workshop-query",
        query: rawQ,
        title: `Search Workshop for "${rawQ}"`,
        desc: "Browse mods, modpacks, shaders and resource packs",
        tag: "Workshop",
      });
      groups.push({ label: "Workshop", entries: workshopEntries });
    }

    if (groups.length === 0) {
      dropdown.innerHTML = `<div class="gs-empty">No matching profiles, settings or mods found</div>`;
      return;
    }

    let html = "";
    for (const g of groups) {
      html += `<div class="gs-group-label">${escapeHtml(g.label)}</div>`;
      for (const entry of g.entries) {
        const idx = items.length;
        items.push(entry);
        const iconHtml = entry.icon
          ? `<img src="${escapeHtml(entry.icon)}" alt="" />`
          : entry.kind === "setting"
          ? `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9"/></svg>`
          : `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>`;
        html += `
          <button type="button" class="gs-item ${idx === selectedIdx ? "is-selected" : ""}" data-gs-idx="${idx}" role="option">
            <span class="gs-item-icon">${iconHtml}</span>
            <div class="gs-item-meta">
              <strong>${escapeHtml(entry.title)}</strong>
              <span>${escapeHtml(entry.desc || "")}</span>
            </div>
            <span class="gs-item-tag">${escapeHtml(entry.tag || "")}</span>
          </button>`;
      }
    }
    if (selectedIdx >= items.length) selectedIdx = 0;
    dropdown.innerHTML = html;
  };

  trigger.addEventListener("click", (e) => {
    e.stopPropagation();
    if (isOpen) closeSearch();
    else openSearch();
  });

  clearBtn?.addEventListener("click", (e) => {
    e.stopPropagation();
    input.value = "";
    remoteHits = [];
    selectedIdx = 0;
    renderResults();
    input.focus();
  });

  input.addEventListener("input", () => {
    selectedIdx = 0;
    remoteHits = [];
    renderResults();
    const q = input.value.trim();
    if (remoteTimer) clearTimeout(remoteTimer);
    if (q.length >= 2) {
      const mySeq = ++remoteSeq;
      remoteTimer = setTimeout(async () => {
        try {
          const [modsRes, packsRes] = await Promise.allSettled([
            invoke("search_content", {
              platform: "modrinth",
              query: q,
              projectType: "mod",
              mcVersion: null,
              loader: null,
              categories: null,
              sort: "relevance",
              offset: 0,
              limit: 2,
            }),
            invoke("search_content", {
              platform: "modrinth",
              query: q,
              projectType: "modpack",
              mcVersion: null,
              loader: null,
              categories: null,
              sort: "relevance",
              offset: 0,
              limit: 2,
            }),
          ]);
          if (mySeq !== remoteSeq || !isOpen) return;
          const mHits = modsRes.status === "fulfilled" && Array.isArray(modsRes.value?.hits) ? modsRes.value.hits : [];
          const pHits = packsRes.status === "fulfilled" && Array.isArray(packsRes.value?.hits) ? packsRes.value.hits : [];
          remoteHits = [...pHits, ...mHits];
          renderResults();
        } catch {}
      }, 240);
    }
  });

  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      closeSearch();
      return;
    }
    if (!items.length) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      selectedIdx = (selectedIdx + 1) % items.length;
      renderResults();
      dropdown.querySelector(`[data-gs-idx="${selectedIdx}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      selectedIdx = (selectedIdx - 1 + items.length) % items.length;
      renderResults();
      dropdown.querySelector(`[data-gs-idx="${selectedIdx}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      executeItem(items[selectedIdx]);
    }
  });

  dropdown.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-gs-idx]");
    if (!btn) return;
    const idx = Number(btn.getAttribute("data-gs-idx"));
    executeItem(items[idx]);
  });

  document.addEventListener("click", (e) => {
    if (isOpen && !shell.contains(e.target)) closeSearch();
  });
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (isOpen) closeSearch();
      else openSearch();
    }
  });
}

window.state = state;
window.triggerPlayInstance = triggerPlayInstance;
window.renderCommandDeckHeroOnly = renderCommandDeckHeroOnly;
window.formatDuration = formatDuration;
window.syncPlayProfilesRailStates = syncPlayProfilesRailStates;
window.openInstanceDetail = openInstanceDetail;
window.reloadCoreState = reloadCoreState;
window.openModal = openModal;
document.addEventListener("DOMContentLoaded", boot);
