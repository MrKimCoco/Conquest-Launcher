/* Conquest Launcher v3.2.2 — Lucian Labs 16 UX/UI Elements Module
 * Exposes window.ConquestUX for clean integration with app.js without bloating it.
 * All copy follows strict plain-language rules (no em-dashes, no &, no slashes, no parenthetical prose).
 */
(function () {
  "use strict";

  const breakdownCache = new Map();
  let allSizesCache = { data: null, fetchedAt: 0 };
  let treemapLevel = 1; // 0 = All profiles, 1 = Active profile categories, 2 = Category items
  let treemapCatKey = null;
  let treemapInstId = null;
  let excludedDays = new Set();
  let skyTicks = 6000;
  let profilesViewMode = "grid";

  const fmtBytes = (b) => {
    const n = Number(b || 0);
    if (n >= 1024 * 1024 * 1024) return `${(n / (1024 * 1024 * 1024)).toFixed(1)} GB`;
    if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
    if (n >= 1024) return `${Math.round(n / 1024)} KB`;
    return `${n} B`;
  };

  const esc = (s) =>
    String(s ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");

  function getInvoke() {
    return window.__TAURI__?.core?.invoke || window.__TAURI__?.invoke || null;
  }

  /* =========================================================
   * #438 Loading to Done Morph Button
   * ========================================================= */
  async function runMorphButton(btn, fn, opts = {}) {
    if (!btn) return fn();
    btn.classList.add("ux-morph-btn");
    const origHtml = btn.innerHTML;
    const origDisabled = btn.disabled;
    const loadingText = opts.loadingLabel || "Working";
    const doneText = opts.doneLabel || "Done";
    btn.disabled = true;
    btn.classList.remove("is-done");
    btn.classList.add("is-loading");
    btn.innerHTML = `<span class="ux-spin" aria-hidden="true"></span><span>${esc(loadingText)}</span>`;
    try {
      const res = await fn();
      btn.classList.remove("is-loading");
      btn.classList.add("is-done");
      btn.innerHTML = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" style="margin-right:5px;vertical-align:-2px;"><polyline points="20 6 9 17 4 12"/></svg><span>${esc(doneText)}</span>`;
      setTimeout(() => {
        if (btn.isConnected) {
          btn.classList.remove("is-done");
          btn.innerHTML = origHtml;
          btn.disabled = origDisabled;
        }
      }, opts.resetMs || 1500);
      return res;
    } catch (err) {
      btn.classList.remove("is-loading", "is-done");
      btn.innerHTML = origHtml;
      btn.disabled = origDisabled;
      throw err;
    }
  }

  /* =========================================================
   * #442 Fly-to-Downloads Bézier Arc
   * ========================================================= */
  function flyToDownloads(sourceEl) {
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches) return;
    const target = document.getElementById("downloads-trigger-btn");
    if (!target || !sourceEl?.getBoundingClientRect) return;
    const sr = sourceEl.getBoundingClientRect();
    const tr = target.getBoundingClientRect();
    if (tr.width === 0 && tr.height === 0) return;

    const sx = sr.left + sr.width / 2;
    const sy = sr.top + sr.height / 2;
    const ex = tr.left + tr.width / 2;
    const ey = tr.top + tr.height / 2;
    const cx = (sx + ex) / 2;
    const cy = Math.min(sy, ey) - 120;

    const orb = document.createElement("div");
    orb.className = "ux-fly-orb";
    document.body.appendChild(orb);
    const start = performance.now();
    const dur = 540;
    const step = (now) => {
      const p = Math.min(1, (now - start) / dur);
      const t = 1 - Math.pow(1 - p, 3);
      const x = (1 - t) * (1 - t) * sx + 2 * (1 - t) * t * cx + t * t * ex;
      const y = (1 - t) * (1 - t) * sy + 2 * (1 - t) * t * cy + t * t * ey;
      orb.style.transform = `translate3d(${x.toFixed(1)}px, ${y.toFixed(1)}px, 0) scale(${(1 - 0.35 * p).toFixed(2)})`;
      if (p < 1) {
        requestAnimationFrame(step);
      } else {
        orb.remove();
        target.classList.remove("ux-cart-bounce");
        void target.offsetWidth;
        target.classList.add("ux-cart-bounce");
      }
    };
    requestAnimationFrame(step);
  }

  /* =========================================================
   * #308 WAAPI FLIP Grid-to-List Morph
   * ========================================================= */
  function flipMorphContainer(container, applyLayoutFn) {
    const rm = window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches;
    if (!container || rm || typeof Element.prototype.animate !== "function") {
      applyLayoutFn();
      return;
    }
    const children = Array.from(container.children).slice(0, 24);
    const first = new Map();
    for (const ch of children) first.set(ch, ch.getBoundingClientRect());
    applyLayoutFn();
    for (const ch of Array.from(container.children).slice(0, 24)) {
      const f = first.get(ch);
      if (!f) continue;
      const l = ch.getBoundingClientRect();
      const dx = f.left - l.left;
      const dy = f.top - l.top;
      const sx = l.width > 0 ? f.width / l.width : 1;
      const sy = l.height > 0 ? f.height / l.height : 1;
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1 && Math.abs(sx - 1) < 0.02) continue;
      ch.animate(
        [
          { transformOrigin: "top left", transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})` },
          { transformOrigin: "top left", transform: "translate(0, 0) scale(1, 1)" },
        ],
        { duration: 320, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" }
      );
    }
  }

  /* =========================================================
   * #012 Bookmark Ribbon Burst Helper
   * ========================================================= */
  function triggerBookmarkBurst(btn) {
    if (!btn) return;
    btn.classList.remove("is-burst");
    void btn.offsetWidth;
    btn.classList.add("is-burst");
    setTimeout(() => btn.classList.remove("is-burst"), 560);
  }

  /* =========================================================
   * #152 Drill-Down Treemap (Replaces #play-command-deck Front)
   * ========================================================= */
  async function loadBreakdown(instId) {
    const cached = breakdownCache.get(instId);
    if (cached && Date.now() - cached.fetchedAt < 45000) return cached.data;
    const inv = getInvoke();
    if (!inv) return null;
    try {
      const data = await inv("get_instance_storage_breakdown", { instanceId: instId });
      breakdownCache.set(instId, { data, fetchedAt: Date.now() });
      return data;
    } catch {
      return null;
    }
  }

  async function loadAllSizes() {
    if (allSizesCache.data && Date.now() - allSizesCache.fetchedAt < 60000) return allSizesCache.data;
    const inv = getInvoke();
    if (!inv) return [];
    try {
      const data = await inv("get_all_instances_sizes");
      allSizesCache = { data: Array.isArray(data) ? data : [], fetchedAt: Date.now() };
      return allSizesCache.data;
    } catch {
      return [];
    }
  }

  function renderTreemapFrontHtml(inst, isBusy, counts, isHorizon, horizonLabel) {
    if (treemapInstId !== inst.id) {
      treemapInstId = inst.id;
      treemapLevel = 1;
      treemapCatKey = null;
    }
    const bd = breakdownCache.get(inst.id)?.data || null;
    const allSizes = allSizesCache.data || [];
    const totalLabel = bd ? fmtBytes(bd.totalBytes) : "Scanning";
    const holdMs = Number(window.state?.settings?.railHoldMs ?? 1200);

    let crumbsHtml = `<button type="button" class="tm-crumb-btn ${treemapLevel === 0 ? "is-current" : ""}" data-tm-level="0">All profiles</button>`;
    if (treemapLevel >= 1) {
      crumbsHtml += `<span class="tm-crumb-sep">&rsaquo;</span><button type="button" class="tm-crumb-btn ${treemapLevel === 1 ? "is-current" : ""}" data-tm-level="1">${esc(inst.name)}</button>`;
    }
    if (treemapLevel === 2 && treemapCatKey) {
      const cat = bd?.categories?.find((c) => c.key === treemapCatKey);
      crumbsHtml += `<span class="tm-crumb-sep">&rsaquo;</span><span class="tm-crumb-btn is-current">${esc(cat?.label || treemapCatKey)}</span>`;
    }

    let boardHtml = "";
    if (treemapLevel === 0) {
      const rows = allSizes.length > 0 ? allSizes.slice(0, 6) : [{ id: inst.id, name: inst.name, sizeBytes: 1 }];
      const sum = Math.max(1, rows.reduce((a, r) => a + Math.max(1, r.sizeBytes || 0), 0));
      const tones = ["tm-tone-crimson", "tm-tone-slate", "tm-tone-steel", "tm-tone-ash", "tm-tone-ruby", "tm-tone-slate"];
      boardHtml = rows
        .map((r, i) => {
          const flex = Math.max(12, Math.round((Math.max(1, r.sizeBytes || 0) / sum) * 100));
          return `
            <button type="button" class="tm-tile ${tones[i % tones.length]}" style="flex: ${flex} 1 0;" data-tm-pick-inst="${esc(r.id)}" title="${esc(r.name)}">
              <span class="tm-tile-title">${esc(r.name)}</span>
              <span class="tm-tile-meta">${r.sizeBytes ? fmtBytes(r.sizeBytes) : "Ready"}</span>
            </button>`;
        })
        .join("");
    } else if (treemapLevel === 1) {
      const cats = bd?.categories || [
        { key: "mods", label: "Mods", sizeBytes: 0, itemCount: Number(counts?.mods) || 0 },
        { key: "worlds", label: "Worlds", sizeBytes: 0, itemCount: Number(counts?.worlds) || 0 },
        { key: "resourcepacks", label: "Packs", sizeBytes: 0, itemCount: 0 },
        { key: "other", label: "Other", sizeBytes: 0, itemCount: 0 },
      ];
      const catTones = {
        mods: "tm-tone-slate",
        worlds: "tm-tone-steel",
        resourcepacks: "tm-tone-ash",
        other: "tm-tone-ruby",
      };
      const nonEmpty = cats.filter((c) => !isHorizon || c.key !== "mods");
      const sum = Math.max(1, nonEmpty.reduce((a, c) => a + Math.max(1024 * 1024 * 8, c.sizeBytes || 0), 0));
      const launchSub = isBusy ? "Live Deck" : isHorizon ? horizonLabel || "Horizon Rust" : inst.mcVersion;
      const launchTile = `
        <button type="button" class="tm-tile ${isBusy ? "tm-tone-emerald" : "tm-tone-launch"}" style="flex: 28 1 0; --tm-hold-ms: ${holdMs}ms;" data-tm-launch="${esc(inst.id)}" ${isBusy ? 'data-deck-flip-back="1"' : ""}>
          <span class="tm-tile-title">${isBusy ? "Live Deck" : esc(inst.name)}</span>
          <div>
            <div class="tm-tile-meta">${isBusy ? "Running" : "Launch"}</div>
            <div class="tm-tile-sub">${esc(launchSub)}</div>
          </div>
          <span class="tm-tile-hold-bar" aria-hidden="true"></span>
        </button>`;
      const catTiles = nonEmpty
        .map((c) => {
          const flex = Math.max(14, Math.round((Math.max(1024 * 1024 * 8, c.sizeBytes || 0) / sum) * 72));
          return `
            <button type="button" class="tm-tile ${catTones[c.key] || "tm-tone-slate"}" style="flex: ${flex} 1 0; --tm-hold-ms: ${holdMs}ms;" data-tm-cat="${esc(c.key)}" data-tm-hold-launch="${esc(inst.id)}" title="${esc(c.label)}">
              <span class="tm-tile-title">${esc(c.label)}</span>
              <div>
                <div class="tm-tile-meta">${bd ? fmtBytes(c.sizeBytes) : "Scan"}</div>
                <div class="tm-tile-sub">${c.itemCount || 0} items</div>
              </div>
              <span class="tm-tile-hold-bar" aria-hidden="true"></span>
            </button>`;
        })
        .join("");
      boardHtml = launchTile + catTiles;
    } else {
      const cat = bd?.categories?.find((c) => c.key === treemapCatKey);
      const items = cat?.items || [];
      if (items.length === 0) {
        boardHtml = `<div class="tm-empty">No files stored in ${esc(cat?.label || "folder")}</div>`;
      } else {
        const sum = Math.max(1, items.reduce((a, it) => a + Math.max(1, it.sizeBytes || 0), 0));
        const tones = ["tm-tone-crimson", "tm-tone-slate", "tm-tone-steel", "tm-tone-ash", "tm-tone-ruby"];
        boardHtml = items
          .map((it, i) => {
            const flex = Math.max(14, Math.round((Math.max(1, it.sizeBytes || 0) / sum) * 100));
            return `
              <button type="button" class="tm-tile ${tones[i % tones.length]}" style="flex: ${flex} 1 0;" data-tm-open-path="${esc(it.path)}" title="${esc(it.name)}">
                <span class="tm-tile-title">${esc(it.name)}</span>
                <span class="tm-tile-meta">${fmtBytes(it.sizeBytes)}</span>
              </button>`;
          })
          .join("");
      }
    }

    return `
      <div class="tm-shell" data-tm-inst="${esc(inst.id)}">
        <div class="tm-head">
          <div class="tm-crumbs">${crumbsHtml}</div>
          <div class="tm-head-right">
            <span class="tm-total">${esc(totalLabel)}</span>
            <button type="button" class="tm-corner-btn" data-open-inst="${esc(inst.id)}" title="Profile Details" aria-label="Profile Details">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/></svg>
            </button>
          </div>
        </div>
        <div class="tm-board">${boardHtml}</div>
      </div>`;
  }

  function bindTreemapEvents() {
    const deck = document.getElementById("play-command-deck");
    if (!deck || deck.dataset.tmBound === "1") return;
    deck.dataset.tmBound = "1";

    let holdTimer = null;
    let holdFired = false;
    let activeHoldEl = null;

    const clearHold = () => {
      if (holdTimer) {
        clearTimeout(holdTimer);
        holdTimer = null;
      }
      if (activeHoldEl) {
        activeHoldEl.classList.remove("is-holding");
        activeHoldEl = null;
      }
    };

    deck.addEventListener("pointerdown", (e) => {
      const tile = e.target.closest("[data-tm-hold-launch]");
      if (!tile || e.button !== 0) return;
      const instId = tile.getAttribute("data-tm-hold-launch");
      const holdMs = Number(window.state?.settings?.railHoldMs ?? 1200);
      holdFired = false;
      activeHoldEl = tile;
      tile.classList.add("is-holding");
      holdTimer = setTimeout(() => {
        holdFired = true;
        clearHold();
        if (typeof window.triggerPlayInstance === "function") {
          window.triggerPlayInstance(instId);
        }
      }, holdMs);
    });
    deck.addEventListener("pointerup", clearHold);
    deck.addEventListener("pointerleave", clearHold);
    deck.addEventListener("pointercancel", clearHold);

    deck.addEventListener("click", async (e) => {
      if (holdFired) {
        holdFired = false;
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      const lvlBtn = e.target.closest("[data-tm-level]");
      if (lvlBtn) {
        const nextLvl = Number(lvlBtn.getAttribute("data-tm-level"));
        treemapLevel = nextLvl;
        if (nextLvl < 2) treemapCatKey = null;
        if (nextLvl === 0) await loadAllSizes();
        if (typeof window.renderCommandDeckHeroOnly === "function") {
          window.renderCommandDeckHeroOnly(true);
        }
        return;
      }
      const pickInst = e.target.closest("[data-tm-pick-inst]");
      if (pickInst) {
        const nextId = pickInst.getAttribute("data-tm-pick-inst");
        if (window.state) window.state.commandProfileId = nextId;
        treemapLevel = 1;
        treemapCatKey = null;
        await loadBreakdown(nextId);
        if (typeof window.renderCommandDeckHeroOnly === "function") {
          window.renderCommandDeckHeroOnly(true);
        }
        return;
      }
      const catBtn = e.target.closest("[data-tm-cat]");
      if (catBtn) {
        treemapLevel = 2;
        treemapCatKey = catBtn.getAttribute("data-tm-cat");
        const instId = catBtn.getAttribute("data-tm-hold-launch");
        if (instId) await loadBreakdown(instId);
        if (typeof window.renderCommandDeckHeroOnly === "function") {
          window.renderCommandDeckHeroOnly(true);
        }
        return;
      }
      const launchBtn = e.target.closest("[data-tm-launch]");
      if (launchBtn && !launchBtn.hasAttribute("data-deck-flip-back")) {
        const instId = launchBtn.getAttribute("data-tm-launch");
        if (typeof window.triggerPlayInstance === "function") {
          window.triggerPlayInstance(instId);
        }
        return;
      }
      const pathBtn = e.target.closest("[data-tm-open-path]");
      if (pathBtn) {
        const p = pathBtn.getAttribute("data-tm-open-path");
        const inv = getInvoke();
        if (inv && p) inv("open_folder_in_os", { path: p }).catch(() => {});
      }
    });
  }

  function hydrateTreemapFor(instId) {
    if (!instId) return;
    if (!breakdownCache.has(instId)) {
      loadBreakdown(instId).then((data) => {
        if (data && window.state?.activeView === "play" && window.state?.commandProfileId === instId) {
          if (typeof window.renderCommandDeckHeroOnly === "function") {
            const st = window.state.statuses?.[instId] || "idle";
            if (st !== "running" && st !== "preparing") {
              window.renderCommandDeckHeroOnly(true);
            }
          }
        }
      });
    }
    if (!allSizesCache.data) {
      loadAllSizes();
    }
  }

  /* =========================================================
   * #097 Donut That Re-Splits (Click Legend to Toggle Day)
   * ========================================================= */
  function enhancePlaytimeDonut(chartEl, days, ringPalette, fmtDur, totalSecAll, defaultSub) {
    if (!chartEl || !Array.isArray(days)) return;
    const r = 58;
    const C = 2 * Math.PI * r;
    const mainEl = document.getElementById("pt-donut-main");
    const subEl = document.getElementById("pt-donut-sub");

    const applySplit = () => {
      const included = days.map((d, i) => ({ d, i, on: !excludedDays.has(i) && (d.seconds || 0) > 0 }));
      const activeList = included.filter((x) => x.on);
      const sum = activeList.reduce((acc, x) => acc + (x.d.seconds || 0), 0);
      const gapLen = activeList.length > 1 ? 5 : 0;
      const usable = Math.max(10, C - gapLen * activeList.length);
      let offset = 0;

      for (const item of chartEl.querySelectorAll(".pt-legend-item[data-pt-day-idx]")) {
        const i = Number(item.getAttribute("data-pt-day-idx"));
        item.classList.toggle("is-excluded", excludedDays.has(i));
      }
      for (const seg of chartEl.querySelectorAll(".pt-donut-seg[data-pt-day-idx]")) {
        const i = Number(seg.getAttribute("data-pt-day-idx"));
        const d = days[i];
        if (excludedDays.has(i) || !d?.seconds || sum <= 0) {
          seg.setAttribute("stroke-dasharray", `0 ${C.toFixed(2)}`);
          seg.style.opacity = "0";
        } else {
          const len = Math.max(8, (d.seconds / sum) * usable);
          seg.setAttribute("stroke-dasharray", `${len.toFixed(2)} ${(C - len).toFixed(2)}`);
          seg.setAttribute("stroke-dashoffset", (-offset).toFixed(2));
          seg.style.opacity = "1";
          offset += len + gapLen;
        }
      }
      if (mainEl && subEl) {
        mainEl.textContent = fmtDur(sum);
        subEl.textContent = excludedDays.size > 0 ? `${days.length - excludedDays.size} selected` : defaultSub;
      }
    };

    for (const item of chartEl.querySelectorAll(".pt-legend-item[data-pt-day-idx]")) {
      item.addEventListener("click", () => {
        const i = Number(item.getAttribute("data-pt-day-idx"));
        if (excludedDays.has(i)) excludedDays.delete(i);
        else excludedDays.add(i);
        applySplit();
      });
    }
    if (excludedDays.size > 0) applySplit();
  }

  /* =========================================================
   * Balanced 3-Card Insights Row (#094 Sky, #379 Flame, #386 Badges)
   * ========================================================= */
  function describeSkyPhase(ticks) {
    if (ticks < 2000) return { label: "Morning", bg: "linear-gradient(180deg, #1d3557, #c2410c)", starOp: 0.12 };
    if (ticks < 10500) return { label: "Daytime", bg: "linear-gradient(180deg, #1d4ed8, #60a5fa)", starOp: 0 };
    if (ticks < 13500) return { label: "Sunset", bg: "linear-gradient(180deg, #312e81, #dc2626)", starOp: 0.4 };
    if (ticks < 22000) return { label: "Night", bg: "linear-gradient(180deg, #090b16, #1e1b4b)", starOp: 0.92 };
    return { label: "Sunrise", bg: "linear-gradient(180deg, #1e1b4b, #ea580c)", starOp: 0.25 };
  }

  function updateSkyVisual(row) {
    const stage = row.querySelector(".ux-sky-stage");
    const body = row.querySelector(".ux-sky-body");
    const stars = row.querySelector(".ux-sky-stars");
    const lbl = row.querySelector("[data-sky-label]");
    const tickEl = row.querySelector("[data-sky-ticks]");
    if (!stage || !body || !stars) return;
    const p = describeSkyPhase(skyTicks);
    stage.style.background = p.bg;
    stars.style.opacity = String(p.starOp);
    if (lbl) lbl.textContent = p.label;
    if (tickEl) tickEl.textContent = `${skyTicks} ticks`;
    const isNight = skyTicks >= 13000 && skyTicks < 23000;
    const frac = isNight ? (skyTicks - 13000) / 10000 : ((skyTicks + 1000) % 24000) / 14000;
    const x = 10 + Math.max(0, Math.min(1, frac)) * 80;
    const y = 76 - Math.sin(Math.max(0, Math.min(1, frac)) * Math.PI) * 52;
    body.style.left = `${x.toFixed(1)}%`;
    body.style.top = `${y.toFixed(1)}%`;
    body.style.backgroundColor = isNight ? "#e2e8f0" : "#fde047";
    body.style.boxShadow = isNight
      ? "0 0 18px rgba(226, 232, 240, 0.78)"
      : "0 0 22px rgba(250, 204, 21, 0.85)";
  }

  function renderInsightsRow() {
    const playMain = document.querySelector(".play-main-column");
    const libRow = playMain?.querySelector(".play-library-row");
    if (!playMain || !libRow) return;

    let row = document.getElementById("ux-insights-row");
    if (!row) {
      row = document.createElement("div");
      row.id = "ux-insights-row";
      row.className = "ux-insights-row";
      playMain.insertBefore(row, libRow);
    }

    const st = window.state || {};
    const ptDaily = Array.isArray(st.playtimeSummary?.daily) ? st.playtimeSummary.daily : [];
    let streak = 0;
    for (let i = ptDaily.length - 1; i >= 0; i--) {
      if ((ptDaily[i]?.seconds || 0) > 0) streak += 1;
      else if (i < ptDaily.length - 1) break;
    }
    const dayLetters = ptDaily.length === 7
      ? ptDaily.map((d) => {
          const dt = new Date(`${d.date}T12:00:00`);
          return { lbl: Number.isNaN(dt.getTime()) ? "D" : ["S", "M", "T", "W", "T", "F", "S"][dt.getDay()], lit: (d.seconds || 0) > 0 };
        })
      : ["M", "T", "W", "T", "F", "S", "S"].map((lbl) => ({ lbl, lit: false }));

    const insts = Array.isArray(st.instances) ? st.instances : [];
    const totalSec = insts.reduce((a, i) => a + (i.playtimeSeconds || 0), 0);
    const hasHorizon = insts.some((i) => i.engine === "horizon");
    const totalWorlds = Object.values(st.commandDeckWorlds || {}).reduce((a, arr) => a + (Array.isArray(arr) ? arr.length : 0), 0);
    const totalMods = Object.values(st.instanceCounts || {}).reduce((a, c) => a + (Number(c?.mods) || 0), 0);

    const badges = [
      { title: "First Step", desc: "Create your first profile", cur: Math.min(1, insts.length), max: 1 },
      { title: "Collector", desc: "Install ten mods", cur: Math.min(10, totalMods), max: 10 },
      { title: "Builder", desc: "Create one world", cur: Math.min(1, totalWorlds), max: 1 },
      { title: "Steady", desc: "Play three days in a row", cur: Math.min(3, streak), max: 3 },
      { title: "Pioneer", desc: "Add a Horizon Rust profile", cur: hasHorizon ? 1 : 0, max: 1 },
      { title: "Veteran", desc: "Reach five hours played", cur: Math.min(5, Math.floor(totalSec / 3600)), max: 5 },
    ];
    const earned = badges.filter((b) => b.cur >= b.max).length;

    row.innerHTML = `
      <div class="ux-card ux-sky-card">
        <div class="ux-sky-head">
          <strong data-sky-label>Daytime</strong>
          <span data-sky-ticks>${skyTicks} ticks</span>
        </div>
        <div class="ux-sky-stage">
          <div class="ux-sky-stars"></div>
          <div class="ux-sky-cloud" style="left: 16%;"></div>
          <div class="ux-sky-cloud c2"></div>
          <div class="ux-sky-body"></div>
        </div>
        <div>
          <input id="ux-sky-scrubber" class="ux-sky-range" type="range" min="0" max="23999" step="100" value="${skyTicks}" aria-label="Minecraft sky time" />
          <div class="ux-sky-marks"><span>Morning</span><span>Noon</span><span>Sunset</span><span>Night</span></div>
        </div>
      </div>

      <div class="ux-card ux-streak-card">
        <div class="ux-flame-wrap" aria-hidden="true">
          <svg width="58" height="72" viewBox="0 0 60 74">
            <defs>
              <linearGradient id="uxFlameOut" x1="0" y1="1" x2="0" y2="0">
                <stop offset="0%" stop-color="#b91c1c"/>
                <stop offset="60%" stop-color="#ef4444"/>
                <stop offset="100%" stop-color="#f97316"/>
              </linearGradient>
              <linearGradient id="uxFlameIn" x1="0" y1="1" x2="0" y2="0">
                <stop offset="0%" stop-color="#fde047"/>
                <stop offset="100%" stop-color="#fef9c3"/>
              </linearGradient>
            </defs>
            <path d="M30 4 C39 18 52 28 52 46 C52 60 42 70 30 70 C18 70 8 60 8 46 C8 30 18 21 22 14 C23 20 26 22 27 22 C24 14 27 8 30 4 Z" fill="url(#uxFlameOut)"/>
            <path d="M30 28 C35 36 41 42 41 51 C41 59 36 64 30 64 C24 64 19 59 19 51 C19 42 25 36 30 28 Z" fill="url(#uxFlameIn)"/>
          </svg>
        </div>
        <div>
          <div class="ux-streak-num">${streak}</div>
          <div class="ux-streak-sub">${streak === 1 ? "day streak" : "days streak"}</div>
        </div>
        <div class="ux-streak-days">
          ${dayLetters.map((d) => `<span class="ux-streak-dot ${d.lit ? "is-lit" : ""}">${esc(d.lbl)}</span>`).join("")}
        </div>
      </div>

      <div class="ux-card">
        <div class="ux-badges-head">
          <strong>Badges</strong>
          <span class="ux-badges-count">${earned} of ${badges.length} earned</span>
        </div>
        <div class="ux-badges-grid">
          ${badges
            .map((b) => {
              const ok = b.cur >= b.max;
              const pct = Math.round((b.cur / b.max) * 100);
              return `
                <div class="ux-badge-tile ${ok ? "is-earned" : "is-locked"}" tabindex="0">
                  <div class="ux-badge-inner">
                    <div class="ux-badge-face is-front">
                      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="${ok ? "#f87171" : "#94a3b8"}" stroke-width="2">
                        ${ok ? '<polygon points="12 2 15 9 22 9 16.5 14 18.5 21 12 17 5.5 21 7.5 14 2 9 9 9"/>' : '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>'}
                      </svg>
                      <span class="ux-badge-label">${esc(b.title)}</span>
                      <div class="ux-badge-prog"><i style="width:${pct}%"></i></div>
                    </div>
                    <div class="ux-badge-face is-back">
                      <strong>${esc(b.title)}</strong>
                      <span>${esc(b.desc)}</span>
                      <span style="font-family:monospace;color:#f87171;">${b.cur} of ${b.max}</span>
                    </div>
                  </div>
                </div>`;
            })
            .join("")}
        </div>
      </div>`;

    updateSkyVisual(row);
    row.querySelector("#ux-sky-scrubber")?.addEventListener("input", (e) => {
      skyTicks = Number(e.target.value) || 0;
      updateSkyVisual(row);
    });
    row.querySelectorAll(".ux-badge-tile").forEach((tile) => {
      tile.addEventListener("click", () => tile.classList.toggle("is-flipped"));
    });
  }

  /* =========================================================
   * #475 Morphing + New Popover
   * ========================================================= */
  function mountMorphNewPopover() {
    const railHeader = document.querySelector(".play-rail-header");
    if (!railHeader || document.getElementById("ux-new-pop-wrap")) return;
    const wrap = document.createElement("div");
    wrap.id = "ux-new-pop-wrap";
    wrap.className = "ux-new-pop-wrap";
    wrap.innerHTML = `
      <div id="ux-new-shell" class="ux-new-shell">
        <button type="button" id="ux-new-trigger" class="ux-new-trigger" aria-expanded="false">+ New</button>
        <div class="ux-new-menu">
          <button type="button" class="ux-new-item" data-ux-new="profile">New Profile</button>
          <button type="button" class="ux-new-item" data-ux-new="modpack">Import Modpack</button>
          <button type="button" class="ux-new-item" data-ux-new="horizon">Horizon Rust</button>
          <button type="button" class="ux-new-item" data-ux-new="workshop">Browse Workshop</button>
        </div>
      </div>`;
    railHeader.insertAdjacentElement("afterend", wrap);

    const shell = wrap.querySelector("#ux-new-shell");
    const trig = wrap.querySelector("#ux-new-trigger");
    const closePop = () => {
      shell.classList.remove("is-open");
      trig.setAttribute("aria-expanded", "false");
      trig.textContent = "+ New";
    };
    trig.addEventListener("click", (e) => {
      e.stopPropagation();
      const open = !shell.classList.contains("is-open");
      shell.classList.toggle("is-open", open);
      trig.setAttribute("aria-expanded", String(open));
      trig.textContent = open ? "New  ✕" : "+ New";
    });
    document.addEventListener("click", (e) => {
      if (!wrap.contains(e.target)) closePop();
    });
    wrap.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-ux-new]");
      if (!btn) return;
      const act = btn.getAttribute("data-ux-new");
      closePop();
      if (act === "profile") document.getElementById("open-new-inst-btn")?.click();
      else if (act === "modpack") document.getElementById("open-import-pack-btn")?.click();
      else if (act === "horizon") {
        document.getElementById("titlebar-settings-btn")?.click();
        setTimeout(() => document.getElementById("horizon-status-card")?.scrollIntoView({ behavior: "smooth", block: "center" }), 180);
      } else if (act === "workshop") {
        document.querySelector('.dock-item[data-view="modhub"]')?.click();
      }
    });
  }

  /* =========================================================
   * #308 Profiles Grid-to-List Toggle
   * ========================================================= */
  function mountProfilesViewToggle() {
    const toolbar = document.querySelector("#view-profiles .toolbar-row");
    const grid = document.getElementById("instances-grid");
    if (!toolbar || !grid || document.getElementById("ux-prof-view-toggle")) return;
    const grp = document.createElement("div");
    grp.id = "ux-prof-view-toggle";
    grp.className = "view-toggle-group";
    grp.innerHTML = `
      <button type="button" class="btn btn-sm btn-primary" data-prof-mode="grid">Grid</button>
      <button type="button" class="btn btn-sm btn-secondary" data-prof-mode="list">List</button>`;
    toolbar.appendChild(grp);
    grp.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-prof-mode]");
      if (!btn) return;
      const mode = btn.getAttribute("data-prof-mode");
      if (mode === profilesViewMode) return;
      profilesViewMode = mode;
      grp.querySelectorAll("button").forEach((b) => {
        b.className = `btn btn-sm ${b.getAttribute("data-prof-mode") === mode ? "btn-primary" : "btn-secondary"}`;
      });
      flipMorphContainer(grid, () => {
        grid.classList.toggle("instances-list-view", mode === "list");
      });
    });
  }

  /* =========================================================
   * Horizon Win7 Fallback Modal
   * ========================================================= */
  function showHorizonWin7Notice(message) {
    const existing = document.getElementById("ux-hw7-modal");
    if (existing) existing.remove();
    const wrap = document.createElement("div");
    wrap.id = "ux-hw7-modal";
    wrap.className = "modal-backdrop";
    const cleanMsg = String(message || "").replace("[HORIZON_WIN7_INCOMPAT]", "").trim();
    wrap.innerHTML = `
      <div class="modal-card ux-hw7-card">
        <div class="view-head" style="margin:0;">
          <h2>Windows 7 Compatibility</h2>
          <button type="button" class="btn btn-ghost btn-sm" data-hw7-close>✕</button>
        </div>
        <p class="subtext" style="margin:0; line-height:1.55;">${esc(cleanMsg)}</p>
        <div class="actions-row" style="justify-content:flex-end; flex-wrap:wrap;">
          <button type="button" class="btn btn-secondary btn-sm" data-hw7-folder>Open Horizon Folder</button>
          <button type="button" class="btn btn-primary btn-sm" data-hw7-java>Create Java Profile</button>
        </div>
      </div>`;
    document.body.appendChild(wrap);
    wrap.querySelector("[data-hw7-close]")?.addEventListener("click", () => wrap.remove());
    wrap.addEventListener("click", (e) => {
      if (e.target === wrap) wrap.remove();
    });
    wrap.querySelector("[data-hw7-folder]")?.addEventListener("click", () => {
      const m = cleanMsg.match(/Folder:\s*([^\n]+?)\.\s+Install/) || cleanMsg.match(/Folder:\s*([^\n]+)/);
      const inv = getInvoke();
      if (inv && m?.[1]) inv("open_folder_in_os", { path: m[1].trim() }).catch(() => {});
    });
    wrap.querySelector("[data-hw7-java]")?.addEventListener("click", () => {
      wrap.remove();
      document.getElementById("open-new-inst-btn")?.click();
    });
  }

  /* =========================================================
   * #429 Ctrl+K hint inside Brand Search
   * ========================================================= */
  function mountSearchKbdHint() {
    const bar = document.getElementById("brand-search-bar");
    const clear = document.getElementById("brand-search-clear");
    if (!bar || bar.querySelector(".brand-search-kbd")) return;
    const kbd = document.createElement("span");
    kbd.className = "brand-search-kbd";
    kbd.textContent = "Ctrl K";
    bar.insertBefore(kbd, clear || null);
  }

  function init() {
    bindTreemapEvents();
    mountMorphNewPopover();
    mountProfilesViewToggle();
    mountSearchKbdHint();
    renderInsightsRow();
    if (!document.body.dataset.uxFlyBound) {
      document.body.dataset.uxFlyBound = "1";
      document.addEventListener("click", (e) => {
        const btn = e.target.closest("[data-quick-install], #proj-quick-install-btn, [data-install-ver]");
        if (btn && !btn.disabled) flyToDownloads(btn);
      });
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }

  window.ConquestUX = {
    init,
    runMorphButton,
    flyToDownloads,
    flipMorphContainer,
    triggerBookmarkBurst,
    renderTreemapFrontHtml,
    hydrateTreemapFor,
    bindTreemapEvents,
    enhancePlaytimeDonut,
    renderInsightsRow,
    showHorizonWin7Notice,
    resetTreemapCache: () => {
      breakdownCache.clear();
      allSizesCache = { data: null, fetchedAt: 0 };
    },
  };
})();
