/* Conquest Launcher v3.2.3 — Faithful Lucian Labs UX/UI Elements Module
 * Implements exact Lucian Labs mechanics for #435, #449, #308, #389, #152, #094, #379, #386, #061, #037,
 * plus #097, #012, #429, #438, #442. Zero + New popover. Plain UI copy (no &, no em-dash, no slash titles).
 */
(function () {
  "use strict";

  const rm = () => Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches);
  const esc = (s) =>
    String(s ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  const getInvoke = () => window.__TAURI__?.core?.invoke || window.__TAURI__?.invoke || null;

  let excludedDays = new Set();
  let profilesViewMode = "grid";
  let patchFolder = null; // null = root categories, string = drilled category name
  let weatherCache = null;
  let weatherCityDraft = "";
  let flameRaf = 0;
  let flameAlive = false;
  let flameRoot = null;
  let flameFlare = 0;
  let flameDoneCount = 0;
  let badgeEarnedCache = new Set();

  /* =========================================================
   * #435 Deck-Stacked Toast Notifications (Exact Lucian Mechanics)
   * ========================================================= */
  const toastEngine = (() => {
    const H = 56;
    const GAP = 8;
    const MAX = 3;
    const toasts = [];
    let open = false;
    let paused = false;
    let bound = false;
    let leaveT = 0;

    function getRegion() {
      const rg = document.getElementById("toast-stack");
      if (!rg) return null;
      if (!bound) {
        bound = true;
        rg.classList.add("u435-rg");
        rg.addEventListener("pointerenter", () => {
          clearTimeout(leaveT);
          setOpen(true);
        });
        rg.addEventListener("pointerleave", () => {
          clearTimeout(leaveT);
          leaveT = setTimeout(() => {
            if (!rg.contains(document.activeElement)) setOpen(false);
          }, 120);
        });
        rg.addEventListener("focusin", () => setOpen(true));
        rg.addEventListener("focusout", (e) => {
          if (!rg.contains(e.relatedTarget)) setOpen(false);
        });
      }
      return rg;
    }

    function layout() {
      const rg = getRegion();
      if (!rg) return;
      const live = toasts.filter((t) => !t.gone);
      const n = live.length;
      live.forEach((t, k) => {
        const i = n - 1 - k;
        const y = open ? -i * (H + GAP) : -i * 11;
        const s = open ? 1 : 1 - i * 0.055;
        t.el.style.setProperty("--y", `${y}px`);
        t.el.style.setProperty("--s", s.toFixed(3));
        t.el.style.setProperty("--o", i < MAX ? "1" : "0");
        t.el.style.zIndex = String(20 - i);
        t.el.classList.toggle("is-back", !open && i > 0);
      });
      rg.style.height = `${open && n > 1 ? n * H + (n - 1) * GAP : H + 20}px`;
    }

    function armTimer(t) {
      clearTimeout(t.tm);
      t.t0 = Date.now();
      if (!paused) {
        t.tm = setTimeout(() => dismiss(t, 0, false), t.left);
      }
    }

    function startBar(t, ms) {
      const pb = t.el.querySelector(".u435-pb");
      if (pb) pb.innerHTML = `<i style="animation-duration:${ms}ms"></i>`;
      t.left = ms;
      armTimer(t);
    }

    function setOpen(v) {
      if (open === v) return;
      open = v;
      paused = v;
      const rg = getRegion();
      rg?.classList.toggle("is-paused", v);
      toasts.forEach((t) => {
        if (t.gone) return;
        if (v) {
          clearTimeout(t.tm);
          t.left = Math.max(600, t.left - (Date.now() - t.t0));
        } else {
          armTimer(t);
        }
      });
      layout();
    }

    function dismiss(t, dir = 0, quiet = false) {
      if (t.gone) return;
      t.gone = true;
      clearTimeout(t.tm);
      const node = t.el;
      node.style.pointerEvents = "none";
      const done = () => {
        node.remove();
        const idx = toasts.indexOf(t);
        if (idx >= 0) toasts.splice(idx, 1);
      };
      layout();
      if (rm() || !node.animate) {
        done();
        return;
      }
      const y = node.style.getPropertyValue("--y") || "0px";
      const s = Number(node.style.getPropertyValue("--s") || "1");
      if (dir) {
        const v = Math.max(1.2, Math.abs(t.v || 0));
        const dist = 380;
        const dur = Math.max(160, Math.min(300, dist / v));
        node.classList.add("is-drag");
        node
          .animate(
            [
              { transform: `translate3d(${t.dx || 0}px, ${y}, 0) scale(${s})`, opacity: 1 },
              { transform: `translate3d(${dir * dist}px, ${y}, 0) scale(${s}) rotate(${dir * 6}deg)`, opacity: 0 },
            ],
            { duration: dur, easing: "cubic-bezier(.2,.7,.3,1)", fill: "forwards" }
          )
          .onfinish = done;
      } else {
        node
          .animate(
            [
              { opacity: quiet ? 0 : 1 },
              { transform: `translate3d(0, calc(${y} + 14px), 0) scale(${(s * 0.94).toFixed(3)})`, opacity: 0 },
            ],
            { duration: 240, easing: "cubic-bezier(.4,0,.6,1)", fill: "forwards" }
          )
          .onfinish = done;
      }
    }

    function bindSwipe(t) {
      const node = t.el;
      let on = false;
      let x0 = 0;
      let last = [];
      node.addEventListener("pointerdown", (e) => {
        if (e.button !== 0 || e.target.closest("button") || t.gone) return;
        on = true;
        x0 = e.clientX;
        t.dx = 0;
        t.v = 0;
        last = [[e.clientX, e.timeStamp]];
        node.classList.add("is-drag");
        try { node.setPointerCapture(e.pointerId); } catch {}
      });
      node.addEventListener("pointermove", (e) => {
        if (!on) return;
        t.dx = e.clientX - x0;
        last.push([e.clientX, e.timeStamp]);
        if (last.length > 5) last.shift();
        node.style.setProperty("--x", `${t.dx.toFixed(1)}px`);
        node.style.opacity = String(Math.max(0.35, 1 - Math.abs(t.dx) / 320));
      });
      const end = () => {
        if (!on) return;
        on = false;
        const a = last[0];
        const b = last[last.length - 1];
        t.v = b && a && b[1] > a[1] ? (b[0] - a[0]) / (b[1] - a[1]) : 0;
        node.style.opacity = "";
        if (Math.abs(t.dx) > 80 || Math.abs(t.v) > 0.6) {
          dismiss(t, (Math.abs(t.v) > 0.6 ? t.v : t.dx) > 0 ? 1 : -1, false);
          return;
        }
        node.classList.remove("is-drag");
        node.style.setProperty("--x", "0px");
        t.dx = 0;
      };
      node.addEventListener("pointerup", end);
      node.addEventListener("pointercancel", end);
    }

    function push(message, kind = "ok") {
      const rg = getRegion();
      if (!rg) return;
      const text = String(message ?? "").trim() || "Done";
      const isErr = kind === "err";
      const life = isErr ? 7800 : 4200;
      const node = document.createElement("div");
      node.className = `u435-t ${isErr ? "is-err" : ""}`;
      node.setAttribute("role", "status");
      const iconPath = isErr
        ? '<path d="M8 8l8 8M16 8l-8 8"/>'
        : '<path d="m6 12.5 4 4 8-9"/>';
      node.innerHTML =
        `<span class="u435-ic" aria-hidden="true"><span class="ok"><svg viewBox="0 0 24 24">${iconPath}</svg></span></span>` +
        `<span class="u435-tx"><b>${esc(text)}</b></span>` +
        (isErr ? `<button type="button" class="u435-un">Copy</button>` : "") +
        `<button type="button" class="u435-x" aria-label="Dismiss"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18"/></svg></button>` +
        `<span class="u435-pb" aria-hidden="true"></span>`;
      const t = { el: node, gone: false, left: life, t0: Date.now() };
      node.querySelector(".u435-x")?.addEventListener("click", () => dismiss(t, 0, false));
      node.querySelector(".u435-un")?.addEventListener("click", (e) => {
        navigator.clipboard?.writeText(text).catch(() => {});
        e.currentTarget.textContent = "Copied";
      });
      bindSwipe(t);
      toasts.push(t);
      if (!rm()) {
        node.classList.add("is-in");
        node.style.setProperty("--y", "84px");
        node.style.setProperty("--s", "0.9");
        node.style.setProperty("--o", "0");
        node.style.transition = "none";
        rg.appendChild(node);
        void node.offsetWidth;
        node.style.transition = "";
      } else {
        rg.appendChild(node);
      }
      startBar(t, life);
      const live = toasts.filter((x) => !x.gone);
      if (live.length > MAX) dismiss(live[0], 0, true);
      layout();
    }

    return { push };
  })();

  /* =========================================================
   * #449 Sliding-Pill Fixed 7-Slot Pagination (Exact Lucian Mechanics)
   * ========================================================= */
  function renderPagination(containerId, currentPage, totalPages, attrName, totalItems = null) {
    const container = document.getElementById(containerId);
    if (!container) return;
    if (totalPages <= 1) {
      container.innerHTML = "";
      delete container.dataset.u449Prev;
      return;
    }

    const slotCount = Math.min(7, totalPages);
    const computeWin = (c, tot) => {
      if (tot <= 7) {
        const arr = [];
        for (let i = 1; i <= tot; i++) arr.push(i);
        return arr;
      }
      if (c <= 4) return [1, 2, 3, 4, 5, "", tot];
      if (c >= tot - 3) return [1, "", tot - 4, tot - 3, tot - 2, tot - 1, tot];
      return [1, "", c - 1, c, c + 1, "", tot];
    };
    const nextWin = computeWin(currentPage, totalPages);
    const prevPage = Number(container.dataset.u449Prev || currentPage);
    const goingBack = currentPage < prevPage;
    container.dataset.u449Prev = String(currentPage);

    let nav = container.querySelector(".u449-nav");
    let slots = nav ? Array.from(nav.querySelectorAll(".u449-n")) : [];
    if (!nav || slots.length !== slotCount) {
      container.innerHTML = `
        <nav class="u449-nav" aria-label="Pages">
          <button type="button" class="u449-ar u449-pv" aria-label="Previous page"><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M10 3.5 5.5 8l4.5 4.5"/></svg></button>
          <div class="u449-sl" style="--slots:${slotCount}"><span class="u449-pill" aria-hidden="true"></span></div>
          <button type="button" class="u449-ar u449-nx" aria-label="Next page"><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3.5 10.5 8 6 12.5"/></svg></button>
        </nav>
        <span class="u449-meta"></span>`;
      nav = container.querySelector(".u449-nav");
      const sl = nav.querySelector(".u449-sl");
      slots = [];
      for (let k = 0; k < slotCount; k++) {
        const b = document.createElement("button");
        b.type = "button";
        b.className = "u449-n";
        b.innerHTML = "<span></span>";
        sl.appendChild(b);
        slots.push(b);
      }
    }

    const pv = nav.querySelector(".u449-pv");
    const nx = nav.querySelector(".u449-nx");
    const pill = nav.querySelector(".u449-pill");
    const meta = container.querySelector(".u449-meta");

    pv.disabled = currentPage <= 1;
    pv.setAttribute(attrName, String(Math.max(1, currentPage - 1)));
    nx.disabled = currentPage >= totalPages;
    nx.setAttribute(attrName, String(Math.min(totalPages, currentPage + 1)));

    nextWin.forEach((v, k) => {
      const b = slots[k];
      const old = b.getAttribute("data-v");
      const isDots = v === "";
      b.classList.toggle("is-dots", isDots);
      if (isDots) {
        b.removeAttribute(attrName);
        b.setAttribute("aria-hidden", "true");
        b.tabIndex = -1;
      } else {
        b.setAttribute(attrName, String(v));
        b.removeAttribute("aria-hidden");
        b.tabIndex = 0;
        b.setAttribute("aria-label", `Page ${v}`);
      }
      if (v === currentPage) b.setAttribute("aria-current", "page");
      else b.removeAttribute("aria-current");

      if (old === String(v)) return;
      b.setAttribute("data-v", String(v));
      const txt = isDots ? "…" : String(v);
      if (old === null || rm()) {
        b.innerHTML = `<span>${txt}</span>`;
        return;
      }
      b.querySelectorAll(".is-out").forEach((s) => s.remove());
      const curSpan = b.querySelector("span");
      const nextSpan = document.createElement("span");
      nextSpan.textContent = txt;
      nextSpan.className = "is-in";
      b.classList.toggle("is-back", goingBack);
      if (curSpan) curSpan.className = "is-out";
      b.appendChild(nextSpan);
      setTimeout(() => {
        if (curSpan?.isConnected) curSpan.remove();
      }, 310);
    });

    const activeIdx = Math.max(0, nextWin.indexOf(currentPage));
    if (pill) {
      pill.style.setProperty("--x", `${activeIdx * 34}px`);
      if (prevPage !== currentPage && !rm()) {
        pill.classList.remove("is-sq");
        void pill.offsetWidth;
        pill.classList.add("is-sq");
      }
    }
    if (meta) {
      meta.textContent = totalItems !== null ? `${currentPage} of ${totalPages} · ${totalItems} results` : `${currentPage} of ${totalPages}`;
    }
  }

  /* =========================================================
   * #308 Grid-to-List Morph (Exact Lucian Segmented Icons + FLIP)
   * ========================================================= */
  function flipMorphContainer(container, applyLayoutFn, isListNext = false) {
    if (!container || rm() || typeof Element.prototype.animate !== "function") {
      applyLayoutFn();
      return;
    }
    const items = Array.from(container.children).slice(0, 24);
    const first = new Map();
    items.forEach((ch) => first.set(ch, ch.getBoundingClientRect()));
    applyLayoutFn();
    Array.from(container.children)
      .slice(0, 24)
      .forEach((ch, idx) => {
        const a = first.get(ch);
        if (!a) return;
        const b = ch.getBoundingClientRect();
        if (b.width <= 0 || b.height <= 0) return;
        const dx = a.left - b.left;
        const dy = a.top - b.top;
        const sx = a.width / b.width;
        const sy = a.height / b.height;
        if (Math.abs(dx) < 1 && Math.abs(dy) < 1 && Math.abs(sx - 1) < 0.02) return;
        ch.animate(
          [
            { transformOrigin: "0 0", transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})` },
            { transformOrigin: "0 0", transform: "none" },
          ],
          { duration: 520, delay: Math.min(idx, 10) * 24, easing: "cubic-bezier(.3,1.15,.4,1)", fill: "backwards" }
        );
        if (isListNext) {
          const tx = ch.querySelector(".mh-card-body, .instance-card-head");
          if (tx) {
            tx.animate(
              [{ opacity: 0, transform: "translateX(-10px)" }, { opacity: 1, transform: "none" }],
              { duration: 300, delay: 220 + Math.min(idx, 10) * 24, fill: "backwards" }
            );
          }
        }
      });
  }

  function upgradeViewToggles() {
    const gridSvg =
      '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/></svg>';
    const listSvg =
      '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 4h12M2 8h12M2 12h12"/></svg>';

    // Workshop #modhub-view-grid / #modhub-view-list
    const mhGrid = document.getElementById("modhub-view-grid");
    const mhList = document.getElementById("modhub-view-list");
    if (mhGrid && mhList && !mhGrid.dataset.u308Done) {
      mhGrid.dataset.u308Done = "1";
      mhList.dataset.u308Done = "1";
      const wrap = mhGrid.parentElement;
      if (wrap) wrap.className = "u308-vs";
      mhGrid.className = "u308-v";
      mhList.className = "u308-v";
      mhGrid.innerHTML = gridSvg;
      mhList.innerHTML = listSvg;
      mhGrid.setAttribute("aria-label", "Grid view");
      mhList.setAttribute("aria-label", "List view");
      mhGrid.setAttribute("aria-pressed", "true");
      mhList.setAttribute("aria-pressed", "false");
    }

    // Profiles toolbar toggle
    const toolbar = document.querySelector("#view-profiles .toolbar-row");
    const grid = document.getElementById("instances-grid");
    if (toolbar && grid && !document.getElementById("ux-prof-view-toggle")) {
      const grp = document.createElement("div");
      grp.id = "ux-prof-view-toggle";
      grp.className = "u308-vs";
      grp.setAttribute("role", "group");
      grp.setAttribute("aria-label", "View");
      grp.innerHTML = `
        <button type="button" class="u308-v" data-prof-mode="grid" aria-pressed="true" aria-label="Grid view">${gridSvg}</button>
        <button type="button" class="u308-v" data-prof-mode="list" aria-pressed="false" aria-label="List view">${listSvg}</button>`;
      toolbar.appendChild(grp);
      grp.addEventListener("click", (e) => {
        const btn = e.target.closest("[data-prof-mode]");
        if (!btn) return;
        const mode = btn.getAttribute("data-prof-mode");
        if (mode === profilesViewMode) return;
        profilesViewMode = mode;
        grp.querySelectorAll(".u308-v").forEach((b) => {
          b.setAttribute("aria-pressed", String(b.getAttribute("data-prof-mode") === mode));
        });
        flipMorphContainer(
          grid,
          () => {
            grid.classList.toggle("instances-list-view", mode === "list");
          },
          mode === "list"
        );
      });
    }
  }

  function syncModhubToggle(mode) {
    const mhGrid = document.getElementById("modhub-view-grid");
    const mhList = document.getElementById("modhub-view-list");
    if (mhGrid) {
      mhGrid.className = "u308-v";
      mhGrid.setAttribute("aria-pressed", String(mode !== "list"));
    }
    if (mhList) {
      mhList.className = "u308-v";
      mhList.setAttribute("aria-pressed", String(mode === "list"));
    }
  }

  /* =========================================================
   * #389 Side-Expanding Photo Panels (Home Profile Deck Front)
   * ========================================================= */
  const PANEL_ART = [
    "radial-gradient(60% 40% at 75% 20%, rgba(239,68,68,.55), transparent 72%), linear-gradient(155deg, #450a0a, #18181f 68%, #090a0f)",
    "radial-gradient(60% 45% at 70% 22%, rgba(251,146,60,.42), transparent 72%), linear-gradient(155deg, #3b1d12, #181924 68%, #0b0c12)",
    "radial-gradient(65% 45% at 65% 20%, rgba(56,189,248,.38), transparent 72%), linear-gradient(155deg, #172554, #141827 68%, #090a10)",
    "radial-gradient(60% 40% at 70% 25%, rgba(34,197,94,.36), transparent 72%), linear-gradient(155deg, #14532d, #131c1a 68%, #090c0b)",
    "radial-gradient(60% 40% at 70% 25%, rgba(168,85,247,.38), transparent 72%), linear-gradient(155deg, #3b0764, #181427 68%, #0b0912)",
  ];

  function renderProfilePanelsFrontHtml(activeInst, resolveIconFn) {
    const all = Array.isArray(window.state?.instances) ? window.state.instances : [];
    const sorted = [...all]
      .sort((a, b) => Number(Boolean(b.pinned)) - Number(Boolean(a.pinned)))
      .slice(0, 5);
    if (activeInst && !sorted.some((x) => x.id === activeInst.id)) {
      sorted.unshift(activeInst);
      sorted.length = Math.min(5, sorted.length);
    }
    const list = sorted.length > 0 ? sorted : activeInst ? [activeInst] : [];
    const activeId = activeInst?.id || list[0]?.id || "";
    const statuses = window.state?.statuses || {};

    return `
      <div class="u389" role="group" aria-label="Minecraft profiles">
        ${list
          .map((p, i) => {
            const isOn = p.id === activeId;
            const st = statuses[p.id] || "idle";
            const busy = st === "running" || st === "preparing";
            const isHorizon = p.engine === "horizon";
            const sub = `${p.mcVersion} · ${isHorizon ? "Horizon Rust" : p.loader}`;
            const bg = PANEL_ART[i % PANEL_ART.length];
            const iconSrc = typeof resolveIconFn === "function" ? resolveIconFn(p.icon) : "assets/server-icon.png";
            return `
              <div class="u389-p ${isOn ? "on" : ""}" tabindex="0" role="button" aria-expanded="${isOn ? "true" : "false"}" data-u389-inst="${esc(p.id)}" style="--bg: ${bg};">
                <img class="u389-ico" src="${iconSrc}" alt="" />
                <button type="button" class="u389-open" data-open-inst="${esc(p.id)}" title="Open Profile" aria-label="Open Profile">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/></svg>
                </button>
                <span class="u389-lb">${esc(p.name)}</span>
                <span class="u389-ds">
                  <span>${esc(sub)}</span>
                  ${
                    busy
                      ? `<button type="button" class="u389-cta is-live" data-deck-flip-back="1">Live Deck</button>`
                      : `<button type="button" class="u389-cta" data-u389-play="${esc(p.id)}">▶ Play</button>`
                  }
                </span>
              </div>`;
          })
          .join("")}
      </div>`;
  }

  function bindProfilePanels() {
    const deck = document.getElementById("play-command-deck");
    if (!deck || deck.dataset.u389Bound === "1") return;
    deck.dataset.u389Bound = "1";

    const activatePanel = (panel) => {
      const id = panel?.getAttribute("data-u389-inst");
      if (!id) return;
      const root = panel.closest(".u389");
      if (!root) return;
      root.querySelectorAll(".u389-p").forEach((b) => {
        const on = b === panel;
        b.classList.toggle("on", on);
        b.setAttribute("aria-expanded", String(on));
      });
      if (window.state && window.state.commandProfileId !== id) {
        window.state.commandProfileId = id;
        const ptBadge = document.getElementById("pt-profile-total");
        const found = window.state.instances?.find((x) => x.id === id);
        if (ptBadge && found && typeof window.formatDuration === "function") {
          ptBadge.textContent = window.formatDuration(found.playtimeSeconds);
        }
        if (typeof window.syncPlayProfilesRailStates === "function") {
          window.syncPlayProfilesRailStates();
        }
      }
    };

    deck.addEventListener("pointerenter", (e) => {
      const p = e.target.closest(".u389-p");
      if (p) activatePanel(p);
    }, true);
    deck.addEventListener("focusin", (e) => {
      const p = e.target.closest(".u389-p");
      if (p) activatePanel(p);
    });
    deck.addEventListener("click", (e) => {
      const playBtn = e.target.closest("[data-u389-play]");
      if (playBtn) {
        e.stopPropagation();
        const id = playBtn.getAttribute("data-u389-play");
        if (window.state) window.state.commandProfileId = id;
        if (typeof window.triggerPlayInstance === "function") window.triggerPlayInstance(id);
        return;
      }
      if (e.target.closest("[data-open-inst], [data-deck-flip-back]")) return;
      const p = e.target.closest(".u389-p");
      if (p) activatePanel(p);
    });
    deck.addEventListener("dblclick", (e) => {
      if (e.target.closest("button")) return;
      const p = e.target.closest(".u389-p");
      const id = p?.getAttribute("data-u389-inst");
      if (id && typeof window.openInstanceDetail === "function") {
        window.openInstanceDetail(id);
      }
    });
    deck.addEventListener("keydown", (e) => {
      const p = e.target.closest(".u389-p");
      if (!p) return;
      const d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
      if (!d) return;
      const panels = Array.from(p.parentElement.querySelectorAll(".u389-p"));
      const idx = panels.indexOf(p);
      const next = panels[Math.max(0, Math.min(panels.length - 1, idx + d))];
      if (next) {
        e.preventDefault();
        activatePanel(next);
        next.focus();
      }
    });
  }

  /* =========================================================
   * #152 Drill-Down Treemap with Cover Images (Minecraft Patch Notes)
   * ========================================================= */
  function renderPatchNotesTreemap(container, newsItems) {
    if (!container) return;
    if (!Array.isArray(newsItems) || newsItems.length === 0) {
      container.innerHTML = `<div class="subtext">Loading Minecraft patch notes...</div>`;
      return;
    }

    const groups = new Map();
    for (const item of newsItems) {
      const cat = String(item.category || "Releases").trim() || "Releases";
      if (!groups.has(cat)) groups.set(cat, []);
      groups.get(cat).push(item);
    }
    const catList = Array.from(groups.entries()).slice(0, 3);
    if (patchFolder && !groups.has(patchFolder)) patchFolder = null;

    const isZoom = Boolean(patchFolder);
    let tilesHtml = "";
    if (!isZoom) {
      tilesHtml = catList
        .map(([cat, list]) => {
          const hero = list.find((n) => n.imageUrl) || list[0];
          const img = hero?.imageUrl || "assets/conquest_title.png";
          return `
            <button type="button" data-u152-cat="${esc(cat)}" style="background-image: url('${esc(img)}');">
              <span class="u152-tag">${esc(cat)}</span>
              <span class="u152-title">${esc(hero?.title || cat)}</span>
              <small>${list.length} ${list.length === 1 ? "article" : "articles"}</small>
            </button>`;
        })
        .join("");
    } else {
      const items = (groups.get(patchFolder) || []).slice(0, 6);
      tilesHtml = items
        .map((n) => {
          const img = n.imageUrl || "assets/conquest_title.png";
          return `
            <button type="button" data-u152-url="${esc(n.url)}" style="background-image: url('${esc(img)}');">
              <span class="u152-tag">${esc(n.category || patchFolder)}</span>
              <span class="u152-title">${esc(n.title)}</span>
              <small>${esc(n.date || "")}</small>
            </button>`;
        })
        .join("");
    }

    container.className = "u152";
    container.innerHTML = `
      <div class="path" aria-live="polite">
        <button type="button" class="back" ${isZoom ? "" : "disabled"} aria-label="Back to categories">↖</button>
        <span>${isZoom ? `All updates › ${esc(patchFolder)}` : "All updates"}</span>
      </div>
      <div class="map ${isZoom ? "zoom" : ""}">${tilesHtml}</div>`;

    container.querySelector(".back")?.addEventListener("click", () => {
      patchFolder = null;
      renderPatchNotesTreemap(container, newsItems);
    });
    container.querySelector(".map")?.addEventListener("click", (e) => {
      const btn = e.target.closest("button");
      if (!btn) return;
      const cat = btn.getAttribute("data-u152-cat");
      if (cat) {
        patchFolder = cat;
        renderPatchNotesTreemap(container, newsItems);
        return;
      }
      const url = btn.getAttribute("data-u152-url");
      if (url) {
        const inv = getInvoke();
        if (inv) inv("open_external_url", { url }).catch(() => {});
      }
    });
  }

  /* =========================================================
   * #094 Weather Sky You Scrub Through (Realtime Open-Meteo)
   * ========================================================= */
  const SKY_STOPS = [
    [0, "#0B1026", "#1E2656"],
    [4.5, "#151B44", "#3B3F7A"],
    [6, "#F3A27E", "#6C7FD8"],
    [8, "#8ED0FF", "#4A92F0"],
    [12, "#5CB8FF", "#2F7BFF"],
    [14.5, "#7DA9D6", "#4E73B0"],
    [16.5, "#8C9AAD", "#56657A"],
    [18.6, "#FF9F6E", "#7A5CD6"],
    [20, "#2A2E6E", "#141838"],
    [24, "#0B1026", "#1E2656"],
  ];
  const W_ICONS = {
    sun: '<circle cx="11" cy="11" r="4.4" fill="#FFB020"/><path d="M11 2.5v2M11 17.5v2M2.5 11h2M17.5 11h2M5 5l1.4 1.4M15.6 15.6L17 17M5 17l1.4-1.4M15.6 6.4L17 5" stroke="#FFB020" stroke-width="1.8" stroke-linecap="round"/>',
    moon: '<path d="M14.5 15.8A6.6 6.6 0 0 1 8.2 4.4a6.6 6.6 0 1 0 8.6 9.2 6.6 6.6 0 0 1-2.3 2.2z" fill="#8B9BFF"/>',
    cloud: '<circle cx="8" cy="8" r="3.4" fill="#FFB020"/><path d="M7 18a3.6 3.6 0 0 1-.4-7.2 5 5 0 0 1 9.6.8A3.2 3.2 0 0 1 16.4 18z" fill="#A7B1C2"/>',
    rain: '<path d="M6.6 13a3.6 3.6 0 0 1-.4-7.2 5 5 0 0 1 9.6.8 3.2 3.2 0 0 1 .2 6.4z" fill="#A7B1C2"/><path d="M8 15.5l-1 3M11.5 15.5l-1 3M15 15.5l-1 3" stroke="#3D8BFF" stroke-width="1.8" stroke-linecap="round"/>',
  };

  function hexRgb(c) {
    return [parseInt(c.slice(1, 3), 16), parseInt(c.slice(3, 5), 16), parseInt(c.slice(5, 7), 16)];
  }
  function mixRgb(a, b, t) {
    const ca = hexRgb(a);
    const cb = hexRgb(b);
    return `rgb(${ca.map((v, i) => Math.round(v + (cb[i] - v) * t)).join(",")})`;
  }
  function weatherIconForHour(entry, hour, sr, ss) {
    const isNight = hour < sr || hour >= ss;
    const code = Number(entry?.weatherCode ?? 0);
    const precip = Number(entry?.precipProb ?? 0);
    if (code >= 51 || precip >= 50) return "rain";
    if (code >= 2 || Number(entry?.cloudCover ?? 0) >= 55) return "cloud";
    return isNight ? "moon" : "sun";
  }

  function buildWeatherCard(mountEl, data) {
    const nowDt = new Date();
    const fallbackHour = nowDt.getHours() + nowDt.getMinutes() / 60;
    const w = data || {
      city: "Local Sky",
      region: "",
      currentTempC: 22,
      highC: 25,
      lowC: 17,
      currentHour: fallbackHour,
      sunriseHour: 6,
      sunsetHour: 18.5,
      hourly: Array.from({ length: 24 }, (_, h) => ({
        hour: h,
        tempC: Math.round(20 + 4 * Math.sin(((h - 9) / 24) * Math.PI * 2)),
        weatherCode: h >= 15 && h <= 17 ? 2 : 0,
        cloudCover: h >= 15 && h <= 17 ? 45 : 15,
        precipProb: 0,
        condition: h < 6 || h >= 19 ? "Clear night" : "Clear sky",
      })),
    };

    const cityLabel = w.region ? `${w.city} · ${w.region}` : w.city;
    mountEl.innerHTML = `
      <div class="u094" id="ux-u094-card">
        <div class="u094-sky">
          <div class="u094-stars"></div>
          <svg class="u094-arc" viewBox="0 0 340 224" preserveAspectRatio="none"><path d="M90 174Q215 -90 326 174"/></svg>
          <span class="u094-orb sun"></span>
          <div class="u094-hz"></div>
          <div class="u094-cl a"><svg viewBox="0 0 150 60"><path d="M30 58a24 24 0 0 1-2-48 32 32 0 0 1 60-4 26 26 0 0 1 34 18 18 18 0 0 1 4 34z"/></svg></div>
          <div class="u094-cl b"><svg viewBox="0 0 150 60"><path d="M30 58a24 24 0 0 1-2-48 32 32 0 0 1 60-4 26 26 0 0 1 34 18 18 18 0 0 1 4 34z"/></svg></div>
          <div class="u094-drops"></div>
          <div class="u094-info">
            <div class="u094-city-slot">
              <button type="button" class="u094-city-btn" title="Click to change city">${esc(cityLabel)}</button>
            </div>
            <b class="u094-t">${Math.round(w.currentTempC)}°</b>
            <span class="u094-c">${esc(w.hourly[Math.floor(w.currentHour) % 24]?.condition || "Clear sky")}</span>
            <small class="u094-hl">H ${Math.round(w.highC)}° · L ${Math.round(w.lowC)}°</small>
          </div>
          <span class="u094-now"></span>
        </div>
        <div class="u094-strip" role="slider" tabindex="0" aria-label="Time of day" aria-valuemin="0" aria-valuemax="23.5">
          <div class="u094-labs"></div>
          <div class="u094-trk"><i></i><span class="u094-kn"><i></i></span></div>
        </div>
      </div>`;

    const root = mountEl.querySelector(".u094");
    const sky = root.querySelector(".u094-sky");
    const orb = root.querySelector(".u094-orb");
    const tEl = root.querySelector(".u094-t");
    const cEl = root.querySelector(".u094-c");
    const nowEl = root.querySelector(".u094-now");
    const strip = root.querySelector(".u094-strip");
    const labs = root.querySelector(".u094-labs");
    const trk = root.querySelector(".u094-trk");
    const kn = root.querySelector(".u094-kn");
    const starsEl = root.querySelector(".u094-stars");
    const dropsEl = root.querySelector(".u094-drops");

    // City inline switcher
    const citySlot = root.querySelector(".u094-city-slot");
    citySlot.addEventListener("click", (e) => {
      const btn = e.target.closest(".u094-city-btn");
      if (!btn) return;
      citySlot.innerHTML = `
        <form class="u094-city-form">
          <input type="text" class="u094-city-input" placeholder="City name..." value="${esc(weatherCityDraft || w.city)}" />
        </form>`;
      const inp = citySlot.querySelector("input");
      inp.focus();
      inp.select();
      const submitCity = async () => {
        const q = inp.value.trim();
        weatherCityDraft = q;
        const inv = getInvoke();
        if (inv && q) {
          try {
            const nextW = await inv("get_realtime_weather", { cityQuery: q });
            weatherCache = nextW;
            buildWeatherCard(mountEl, nextW);
            return;
          } catch {}
        }
        buildWeatherCard(mountEl, weatherCache || w);
      };
      citySlot.querySelector("form").addEventListener("submit", (ev) => {
        ev.preventDefault();
        submitCity();
      });
      inp.addEventListener("keydown", (ev) => {
        if (ev.key === "Escape") buildWeatherCard(mountEl, weatherCache || w);
      });
      inp.addEventListener("blur", () => {
        setTimeout(() => {
          if (citySlot.querySelector("input")) buildWeatherCard(mountEl, weatherCache || w);
        }, 140);
      });
    });

    for (let i = 0; i < 18; i++) {
      const s = document.createElement("i");
      s.style.left = `${8 + Math.random() * 84}%`;
      s.style.top = `${6 + Math.random() * 58}%`;
      s.style.animationDelay = `${(Math.random() * 2.6).toFixed(2)}s`;
      starsEl.appendChild(s);
    }
    for (let i = 0; i < 20; i++) {
      const d = document.createElement("i");
      d.style.left = `${(Math.random() * 115).toFixed(1)}%`;
      d.style.animationDelay = `${(-Math.random() * 0.8).toFixed(2)}s`;
      d.style.animationDuration = `${(0.6 + Math.random() * 0.35).toFixed(2)}s`;
      dropsEl.appendChild(d);
    }

    const hourEntry = (h) => {
      const idx = Math.max(0, Math.min(w.hourly.length - 1, Math.floor(h)));
      return w.hourly[idx] || w.hourly[0];
    };
    const fmtHour = (h) => {
      const hh = Math.floor(h);
      const mm = Math.round((h - hh) * 60) >= 30 ? "30" : "00";
      return `${hh % 12 || 12}:${mm}${hh < 12 ? " AM" : " PM"}`;
    };

    const LB = [3, 6, 9, 12, 15, 18, 21].map((h) => {
      const he = hourEntry(h);
      const ico = weatherIconForHour(he, h, w.sunriseHour, w.sunsetHour);
      const b = document.createElement("button");
      b.type = "button";
      b.className = "u094-lb";
      b.tabIndex = -1;
      b.style.left = `${(h / 24) * 100}%`;
      b.innerHTML = `<small>${h % 12 || 12}${h < 12 ? " AM" : " PM"}</small><svg viewBox="0 0 22 22" aria-hidden="true">${W_ICONS[ico]}</svg><b>${Math.round(he.tempC)}°</b>`;
      b.addEventListener("click", (e) => {
        e.stopPropagation();
        glide(h);
      });
      b.addEventListener("pointerdown", (e) => e.stopPropagation());
      labs.appendChild(b);
      return [h, b];
    });

    let hour = w.currentHour;
    let shownT = null;
    let tw = 0;

    function setHour(h) {
      hour = ((h % 24) + 24) % 24;
      let k = 0;
      while (k < SKY_STOPS.length - 2 && SKY_STOPS[k + 1][0] <= hour) k++;
      const a = SKY_STOPS[k];
      const b = SKY_STOPS[k + 1];
      const frac = Math.max(0, Math.min(1, (hour - a[0]) / Math.max(0.01, b[0] - a[0])));
      sky.style.setProperty("--s1", mixRgb(a[1], b[1], frac));
      sky.style.setProperty("--s2", mixRgb(a[2], b[2], frac));

      const sr = w.sunriseHour || 6;
      const ss = w.sunsetHour || 18.5;
      const isDay = hour >= sr && hour < ss;
      const p = isDay
        ? (hour - sr) / Math.max(1, ss - sr)
        : ((hour - ss + 24) % 24) / Math.max(1, 24 - (ss - sr));
      const skyW = sky.clientWidth || 340;
      const ox = ((1 - p) * (1 - p) * 90 + 2 * (1 - p) * p * 215 + p * p * 326) * (skyW / 340);
      const oy = (1 - p) * (1 - p) * 174 + 2 * (1 - p) * p * -90 + p * p * 174;
      orb.className = `u094-orb ${isDay ? "sun" : "moon"}`;
      orb.style.setProperty("--ox", `${ox.toFixed(1)}px`);
      orb.style.setProperty("--oy", `${oy.toFixed(1)}px`);
      orb.style.opacity = Math.min(1, Math.sin(Math.PI * p) * 3.4).toFixed(2);

      const he = hourEntry(hour);
      const ico = weatherIconForHour(he, hour, sr, ss);
      const cloudOp = Math.max(0.12, Math.min(1, (Number(he.cloudCover ?? 20) / 100) * 0.95));
      sky.style.setProperty("--cloud", cloudOp.toFixed(2));
      sky.style.setProperty(
        "--night",
        isDay ? Math.max(0, 1 - Math.min(hour - sr, ss - hour) * 1.5).toFixed(2) : "1"
      );
      root.classList.toggle("rain", ico === "rain");

      const T = Math.round(he.tempC);
      if (T !== shownT) {
        if (shownT !== null && !rm() && tEl.animate) {
          tEl.animate(
            [{ transform: `translateY(${T > shownT ? 10 : -10}px)`, opacity: 0.2 }, { transform: "none", opacity: 1 }],
            { duration: 240, easing: "cubic-bezier(.2,.8,.2,1)" }
          );
        }
        shownT = T;
        tEl.textContent = `${T}°`;
      }
      cEl.textContent = he.condition || (isDay ? "Clear sky" : "Clear night");
      nowEl.textContent = fmtHour(hour);
      trk.style.setProperty("--x", `${((hour / 24) * 100).toFixed(2)}%`);
      kn.classList.toggle("moon", !isDay);

      const near = LB.reduce((m, l) => (Math.abs(l[0] - hour) < Math.abs(m[0] - hour) ? l : m));
      LB.forEach((l) => l[1].classList.toggle("on", l === near && Math.abs(l[0] - hour) <= 1.5));
      strip.setAttribute("aria-valuenow", hour.toFixed(1));
    }

    function glide(to) {
      cancelAnimationFrame(tw);
      const from = hour;
      const t0 = performance.now();
      const dur = rm() ? 1 : 650;
      const step = (n) => {
        if (!root.isConnected) return;
        const k = Math.min(1, (n - t0) / dur);
        const e = k < 0.5 ? 4 * k * k * k : 1 - Math.pow(-2 * k + 2, 3) / 2;
        setHour(from + (to - from) * e);
        if (k < 1) tw = requestAnimationFrame(step);
      };
      step(t0);
    }

    const atX = (e) => {
      const r = trk.getBoundingClientRect();
      return Math.max(0, Math.min(23.5, ((e.clientX - r.left) / Math.max(1, r.width)) * 24));
    };
    let down = false;
    strip.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      down = true;
      cancelAnimationFrame(tw);
      try { strip.setPointerCapture(e.pointerId); } catch {}
      strip.classList.add("drag");
      setHour(atX(e));
    });
    strip.addEventListener("pointermove", (e) => {
      if (down) setHour(atX(e));
    });
    const up = () => {
      if (!down) return;
      down = false;
      strip.classList.remove("drag");
      glide(Math.round(hour * 2) / 2);
    };
    strip.addEventListener("pointerup", up);
    strip.addEventListener("pointercancel", up);
    strip.addEventListener("keydown", (e) => {
      let to = null;
      const r = Math.round(hour);
      if (e.key === "ArrowRight" || e.key === "ArrowUp") to = Math.min(23.5, r + 1);
      else if (e.key === "ArrowLeft" || e.key === "ArrowDown") to = Math.max(0, r - 1);
      else if (e.key === "Home") to = 0;
      else if (e.key === "End") to = 23.5;
      if (to === null) return;
      e.preventDefault();
      glide(to);
    });
    setHour(w.currentHour);
  }

  async function hydrateRealtimeWeather(mountEl) {
    buildWeatherCard(mountEl, weatherCache);
    if (weatherCache) return;
    const inv = getInvoke();
    if (!inv) return;
    try {
      const fresh = await inv("get_realtime_weather", { cityQuery: weatherCityDraft || null });
      weatherCache = fresh;
      if (mountEl.isConnected) buildWeatherCard(mountEl, fresh);
    } catch {}
  }

  /* =========================================================
   * #379 Growing Streak Flame (Exact Procedural 3-Layer SVG + Sparks)
   * ========================================================= */
  function buildStreakCard(mountEl, ptDaily) {
    let streak = 0;
    for (let i = ptDaily.length - 1; i >= 0; i--) {
      if ((ptDaily[i]?.seconds || 0) > 0) streak += 1;
      else if (i < ptDaily.length - 1) break;
    }
    const daySlots =
      ptDaily.length === 7
        ? ptDaily.map((d, idx) => {
            const dt = new Date(`${d.date}T12:00:00`);
            const lbl = Number.isNaN(dt.getTime()) ? "D" : ["S", "M", "T", "W", "T", "F", "S"][dt.getDay()];
            return { lbl, on: (d.seconds || 0) > 0, today: idx === 6 };
          })
        : ["M", "T", "W", "T", "F", "S", "S"].map((lbl, idx) => ({ lbl, on: false, today: idx === 6 }));
    const activeDays = daySlots.filter((d) => d.on).length;
    flameDoneCount = activeDays;

    const uid = "u379" + Math.random().toString(36).slice(2, 7);
    mountEl.innerHTML = `
      <div class="u379 ${activeDays >= 7 ? "is-week" : ""}">
        <div class="u379-glow" aria-hidden="true"></div>
        <div class="u379-fl" aria-hidden="true">
          <svg viewBox="0 0 120 144">
            <defs>
              <linearGradient id="${uid}o" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="#FF7A1A"/><stop offset=".55" stop-color="#F5462A"/><stop offset="1" stop-color="#D9262B"/></linearGradient>
              <linearGradient id="${uid}m" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="#FFC24A"/><stop offset="1" stop-color="#FF8A1F"/></linearGradient>
              <linearGradient id="${uid}c" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="#FFFBEA"/><stop offset="1" stop-color="#FFE27A"/></linearGradient>
            </defs>
            <g class="u379-sp"></g>
            <path class="u379-fo" fill="url(#${uid}o)"/>
            <path class="u379-fm" fill="url(#${uid}m)"/>
            <path class="u379-fc" fill="url(#${uid}c)"/>
          </svg>
        </div>
        <div class="u379-ct" aria-live="polite">
          <span class="u379-nw"><span class="u379-ns"></span></span>
          <b>${streak === 1 ? "day streak" : "day streak"}</b>
        </div>
        <div class="u379-wk">
          ${daySlots
            .map(
              (d) =>
                `<div><div class="u379-dy">${esc(d.lbl)}</div><div class="u379-dt ${d.on ? "is-on" : ""} ${!d.on && d.today ? "is-today" : ""}"></div></div>`
            )
            .join("")}
        </div>
        <div class="u379-bd">Full week</div>
        <button type="button" class="u379-go">${daySlots[6]?.on ? "Keep playing" : "Play today"}</button>
      </div>`;

    const root = mountEl.querySelector(".u379");
    flameRoot = root;
    const fl = root.querySelector(".u379-fl");
    const glow = root.querySelector(".u379-glow");
    const ns = root.querySelector(".u379-ns");
    const go = root.querySelector(".u379-go");
    const maxNum = Math.max(60, streak + 2);
    for (let i = 0; i < maxNum; i++) {
      const n = document.createElement("i");
      n.textContent = String(i);
      ns.appendChild(n);
    }
    ns.style.transform = `translateY(${-streak * 44}px)`;
    const scale = 0.8 + activeDays * 0.048;
    fl.style.transform = `scale(${scale.toFixed(2)})`;
    glow.style.opacity = (0.4 + activeDays * 0.085).toFixed(2);
    glow.style.transform = `scale(${(0.8 + activeDays * 0.055).toFixed(2)})`;

    const svg = fl.querySelector("svg");
    const LY = [
      { el: svg.querySelector(".u379-fo"), w: 40, h: 126, ph: 0, sw: 1 },
      { el: svg.querySelector(".u379-fm"), w: 28, h: 88, ph: 1.7, sw: 0.8 },
      { el: svg.querySelector(".u379-fc"), w: 15, h: 48, ph: 3.1, sw: 0.55 },
    ];
    const PRO = [
      [0.05, 0.6],
      [0.19, 0.96],
      [0.37, 1],
      [0.55, 0.8],
      [0.71, 0.52],
      [0.85, 0.26],
    ];
    const CX = 60;
    const BASE = 138;

    function outline(L, t) {
      const w = L.w * (1 + flameFlare * 0.08);
      const h = L.h * (1 + flameFlare * 0.2);
      const sw = (f) =>
        (Math.sin(t * 1.7 + L.ph) * 0.6 + Math.sin(t * 2.9 + L.ph * 2) * 0.4) *
        h *
        0.13 *
        L.sw *
        Math.pow(f, 1.5);
      const R = [];
      const Lf = [];
      PRO.forEach((q) => {
        const f = q[0];
        const y = BASE - f * h;
        const x = q[1] * w;
        const s0 = sw(f);
        R.push([CX + x + s0 + Math.sin(t * 6.1 + f * 7 + L.ph) * w * 0.07 * f, y]);
        Lf.unshift([CX - x + s0 - Math.sin(t * 5.3 + f * 6 + L.ph + 2) * w * 0.07 * f, y]);
      });
      const tip = [
        CX + sw(1) + Math.sin(t * 4.3 + L.ph) * w * 0.12,
        BASE - h * (1 + Math.sin(t * 5.2 + L.ph) * 0.035),
      ];
      const P = [[CX, BASE]].concat(R, [tip, tip], Lf);
      const n = P.length;
      let d = `M${P[0][0].toFixed(1)} ${P[0][1].toFixed(1)}`;
      for (let i = 0; i < n; i++) {
        const a = P[(i - 1 + n) % n];
        const b = P[i];
        const c = P[(i + 1) % n];
        const e = P[(i + 2) % n];
        d += ` C${(b[0] + (c[0] - a[0]) / 6).toFixed(1)} ${(b[1] + (c[1] - a[1]) / 6).toFixed(1)} ${(c[0] - (e[0] - b[0]) / 6).toFixed(1)} ${(c[1] - (e[1] - b[1]) / 6).toFixed(1)} ${c[0].toFixed(1)} ${c[1].toFixed(1)}`;
      }
      L.el.setAttribute("d", d + "Z");
    }

    const spg = svg.querySelector(".u379-sp");
    const SP = [];
    for (let k = 0; k < 7; k++) {
      const c = document.createElementNS("http://www.w3.org/2000/svg", "circle");
      spg.appendChild(c);
      SP.push({ el: c, t0: -1, life: 1000, x: CX, dx: 0, r: 1.4 });
    }
    function sparks(now) {
      SP.forEach((p, k) => {
        const on = k < 2 + Math.round(flameDoneCount * 0.7 + flameFlare * 3);
        if (p.t0 < 0 || now - p.t0 > p.life) {
          if (!on) {
            p.el.setAttribute("r", "0");
            p.t0 = -1;
            return;
          }
          p.t0 = now + Math.random() * 600;
          p.life = 900 + Math.random() * 700;
          p.x = CX + (Math.random() - 0.5) * 30;
          p.dx = (Math.random() - 0.5) * 30;
          p.r = 1 + Math.random() * 1.6;
        }
        const q = (now - p.t0) / p.life;
        if (q < 0) {
          p.el.setAttribute("r", "0");
          return;
        }
        p.el.setAttribute("cx", (p.x + p.dx * q + Math.sin(q * 9 + k) * 3).toFixed(1));
        p.el.setAttribute("cy", (BASE - 70 - q * 80).toFixed(1));
        p.el.setAttribute("r", (p.r * (1 - q)).toFixed(2));
        p.el.setAttribute("opacity", (1 - q).toFixed(2));
      });
    }

    go.addEventListener("click", () => {
      flameFlare = 1;
      const cid = window.state?.commandProfileId || window.state?.instances?.[0]?.id;
      if (cid && typeof window.triggerPlayInstance === "function") {
        window.triggerPlayInstance(cid);
      }
    });

    cancelAnimationFrame(flameRaf);
    let vis = true;
    if ("IntersectionObserver" in window) {
      new IntersectionObserver((es) => {
        vis = Boolean(es[0]?.isIntersecting);
      }).observe(root);
    }
    if (rm()) {
      LY.forEach((L) => outline(L, 0));
      return;
    }
    let lastTs = 0;
    flameAlive = true;
    const frame = (now) => {
      if (!root.isConnected || flameRoot !== root) {
        flameAlive = false;
        return;
      }
      flameRaf = requestAnimationFrame(frame);
      if (!vis || document.hidden || document.body.classList.contains("bg-paused")) return;
      if (now - lastTs < 33) return; // smooth 30 FPS flame
      lastTs = now;
      const t = now / 1000;
      flameFlare = Math.max(0, flameFlare - 0.03);
      LY.forEach((L) => outline(L, t));
      sparks(now);
    };
    flameRaf = requestAnimationFrame(frame);
  }

  /* =========================================================
   * #386 Glowing Unlockable Badges (Exact Lucian Medallions + Burst + 3D Flip)
   * ========================================================= */
  function buildBadgesCard(mountEl, st, ptDaily) {
    const insts = Array.isArray(st.instances) ? st.instances : [];
    const totalSec = insts.reduce((a, i) => a + (i.playtimeSeconds || 0), 0);
    const hasHorizon = insts.some((i) => i.engine === "horizon");
    const totalWorlds = Object.values(st.commandDeckWorlds || {}).reduce(
      (a, arr) => a + (Array.isArray(arr) ? arr.length : 0),
      0
    );
    const totalMods = Object.values(st.instanceCounts || {}).reduce((a, c) => a + (Number(c?.mods) || 0), 0);
    let streak = 0;
    for (let i = ptDaily.length - 1; i >= 0; i--) {
      if ((ptDaily[i]?.seconds || 0) > 0) streak += 1;
      else if (i < ptDaily.length - 1) break;
    }

    const BD = [
      ["First step", "Create your first Minecraft profile", Math.min(1, insts.length), 1],
      ["Steady", "Play three days in a row", Math.min(3, streak), 3],
      ["Collector", "Install ten mods across profiles", Math.min(10, totalMods), 10],
      ["Explorer", "Create your first survival world", Math.min(1, totalWorlds), 1],
      ["Pioneer", "Add a Horizon Rust profile", hasHorizon ? 1 : 0, 1],
      ["Legend", "Play five hours in Conquest", Math.min(5, Math.floor(totalSec / 3600)), 5],
    ];
    const CL = [
      ["#74C0FC", "#1C7ED6"],
      ["#FFA94D", "#E8590C"],
      ["#B197FC", "#6741D9"],
      ["#63E6BE", "#0CA678"],
      ["#FF8787", "#E03131"],
      ["#FFE066", "#F08C00"],
    ];
    const IC = [
      '<path d="M6 21V4M6 4h11l-2.5 4.5L17 13H6"/>',
      '<rect x="4" y="5.5" width="16" height="14.5" rx="3"/><path d="M4 10h16M9 3.5v4M15 3.5v4M9.2 15l2 2 3.8-3.8"/>',
      '<path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/>',
      '<circle cx="12" cy="12" r="8.5"/><path d="M15.2 8.8l-2 5.4-5.4 2 2-5.4z" fill="#fff"/>',
      '<path d="M13 2L3 14h9l-1 8 10-12h-9l1-8z"/>',
      '<path d="M4 8l4.2 4L12 5.5 15.8 12 20 8l-1.8 9.5H5.8z"/><path d="M6 20.5h12"/>',
    ];

    const uid = Math.random().toString(36).slice(2, 7);
    const earnedCount = BD.filter((d) => d[2] >= d[3]).length;
    mountEl.innerHTML = `
      <div class="u386">
        <div class="u386-hd"><b>My badges</b><span class="u386-n" aria-live="polite">${earnedCount} of 6 earned</span></div>
        <div class="u386-gd"></div>
        <button type="button" class="u386-go">Celebrate earned</button>
      </div>`;
    const root = mountEl.querySelector(".u386");
    const gd = root.querySelector(".u386-gd");
    const go = root.querySelector(".u386-go");
    const cards = [];

    function burst(b, i) {
      if (rm()) return;
      const rb = root.getBoundingClientRect();
      const r = b.querySelector(".u386-m").getBoundingClientRect();
      const cx0 = r.left - rb.left + r.width / 2;
      const cy0 = r.top - rb.top + r.height / 2;
      for (let s = 0; s < 14; s++) {
        const p = document.createElement("span");
        p.className = "u386-sp";
        p.style.left = `${cx0 - 3}px`;
        p.style.top = `${cy0 - 3}px`;
        p.style.background = CL[i][s % 2];
        const a = (s / 14) * 6.28;
        const dist = 34 + Math.random() * 26;
        p.style.setProperty("--dx", `${(Math.cos(a) * dist).toFixed(0)}px`);
        p.style.setProperty("--dy", `${(Math.sin(a) * dist).toFixed(0)}px`);
        p.style.animationDelay = "180ms";
        root.appendChild(p);
        setTimeout(() => p.remove(), 1100);
      }
    }

    BD.forEach((d, i) => {
      const earned = d[2] >= d[3];
      const b = document.createElement("button");
      b.type = "button";
      b.className = `u386-b ${earned ? "" : "is-lock"}`;
      b.innerHTML =
        `<span class="u386-f"><span class="u386-m">` +
        `<svg class="u386-md" viewBox="0 0 56 56" aria-hidden="true"><defs><linearGradient id="u386${uid}${i}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${CL[i][0]}"/><stop offset="1" stop-color="${CL[i][1]}"/></linearGradient></defs>` +
        `<circle cx="28" cy="28" r="26" fill="url(#u386${uid}${i})"/><circle cx="28" cy="28" r="21.5" fill="none" stroke="#fff" stroke-opacity=".45" stroke-width="1.4"/><ellipse cx="20" cy="15" rx="10" ry="5" fill="#fff" opacity=".22" transform="rotate(-25 20 15)"/>` +
        `<g transform="translate(16 16)" fill="none" stroke="#fff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round">${IC[i]}</g></svg>` +
        `<svg class="u386-lk" viewBox="0 0 56 56" aria-hidden="true"><g fill="none" stroke="#868E96" stroke-width="2.6" stroke-linecap="round"><path d="M22.5 27v-4a5.5 5.5 0 0 1 11 0v4"/></g><rect x="19.5" y="26.5" width="17" height="13" rx="3.5" fill="#868E96"/><circle cx="28" cy="32" r="1.8" fill="#fff"/></svg>` +
        `</span><b>${esc(d[0])}</b><span class="u386-pg"><i style="--p:${(d[2] / d[3]).toFixed(3)}"></i><small>${d[2]} of ${d[3]}</small></span></span>` +
        `<span class="u386-k" style="--c:${CL[i][0]}"><b>${esc(d[0])}</b><span>${esc(d[1])}</span><small>${earned ? "Unlocked" : `${d[2]} of ${d[3]}`}</small></span>`;
      b.addEventListener("click", () => {
        b.classList.remove("is-new");
        b.classList.toggle("is-flip");
      });
      gd.appendChild(b);
      cards.push({ el: b, earned, idx: i });

      if (earned && !badgeEarnedCache.has(d[0])) {
        badgeEarnedCache.add(d[0]);
      }
    });

    go.disabled = earnedCount === 0;
    go.addEventListener("click", () => {
      cards
        .filter((c) => c.earned)
        .forEach((c, ord) => {
          setTimeout(() => {
            c.el.classList.remove("is-new");
            void c.el.offsetWidth;
            c.el.classList.add("is-new");
            burst(c.el, c.idx);
          }, ord * 140);
        });
    });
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
      row.innerHTML = `<div id="ux-slot-weather"></div><div id="ux-slot-streak"></div><div id="ux-slot-badges"></div>`;
      playMain.insertBefore(row, libRow);
    }

    const st = window.state || {};
    const ptDaily = Array.isArray(st.playtime?.daily)
      ? st.playtime.daily
      : Array.isArray(st.playtimeSummary?.daily)
      ? st.playtimeSummary.daily
      : [];

    const wSlot = document.getElementById("ux-slot-weather");
    const sSlot = document.getElementById("ux-slot-streak");
    const bSlot = document.getElementById("ux-slot-badges");

    if (wSlot && !wSlot.querySelector(".u094")) hydrateRealtimeWeather(wSlot);
    if (sSlot) buildStreakCard(sSlot, ptDaily);
    if (bSlot) buildBadgesCard(bSlot, st, ptDaily);
  }

  /* =========================================================
   * #061 Thumbnail-to-Lightbox Zoom (Click Outside to Close, No X Button)
   * ========================================================= */
  const lightboxEngine = (() => {
    let overlay = null;
    let scrim = null;
    let view = null;
    let imgWrap = null;
    let capEl = null;
    let zoomBadge = null;
    let items = [];
    let cur = -1;
    let isOpen = false;
    let z = 1;
    let tx = 0;
    let ty = 0;

    function ensureOverlay() {
      if (overlay) return overlay;
      overlay = document.createElement("div");
      overlay.id = "u061-lightbox-overlay";
      overlay.className = "u061-overlay";
      overlay.innerHTML = `
        <div class="u061-scrim" aria-hidden="true"></div>
        <div class="u061-view" role="dialog" aria-modal="true" aria-label="Image viewer">
          <div class="u061-img-wrap"><img alt="Screenshot preview" /></div>
          <div class="u061-ui">
            <span class="u061-zoom-badge">2× zoom</span>
            <div class="u061-cap" aria-live="polite"><span><b></b><small></small></span><em></em></div>
          </div>
        </div>`;
      document.body.appendChild(overlay);
      scrim = overlay.querySelector(".u061-scrim");
      view = overlay.querySelector(".u061-view");
      imgWrap = overlay.querySelector(".u061-img-wrap");
      capEl = overlay.querySelector(".u061-cap");
      zoomBadge = overlay.querySelector(".u061-zoom-badge");

      // Click outside the viewer image closes immediately (no X button!)
      scrim.addEventListener("click", close);

      view.addEventListener("dblclick", (e) => {
        const r = view.getBoundingClientRect();
        imgWrap.classList.remove("now");
        setZoom(z > 1 ? 1 : 2.2, e.clientX - r.left, e.clientY - r.top);
      });

      view.addEventListener(
        "wheel",
        (e) => {
          if (!isOpen) return;
          e.preventDefault();
          const r = view.getBoundingClientRect();
          imgWrap.classList.add("now");
          const nextZ = Math.max(1, Math.min(3.5, z * (e.deltaY < 0 ? 1.14 : 0.87)));
          setZoom(nextZ, e.clientX - r.left, e.clientY - r.top);
        },
        { passive: false }
      );

      let sx = 0;
      let sy = 0;
      let ox = 0;
      let oy = 0;
      let mode = "";
      view.addEventListener("pointerdown", (e) => {
        if (!isOpen || e.button !== 0) return;
        sx = e.clientX;
        sy = e.clientY;
        ox = tx;
        oy = ty;
        mode = "wait";
        try { view.setPointerCapture(e.pointerId); } catch {}
      });
      view.addEventListener("pointermove", (e) => {
        if (!mode) return;
        const dx = e.clientX - sx;
        const dy = e.clientY - sy;
        if (mode === "wait" && Math.hypot(dx, dy) > 6) {
          mode = z > 1 ? "pan" : Math.abs(dy) > Math.abs(dx) ? "down" : "side";
        }
        if (mode === "pan") {
          imgWrap.classList.add("now");
          const W = view.clientWidth;
          const H = view.clientHeight;
          tx = Math.min(0, Math.max(W - W * z, ox + dx));
          ty = Math.min(0, Math.max(H - H * z, oy + dy));
          imgWrap.style.transform = `translate(${tx}px, ${ty}px) scale(${z})`;
        } else if (mode === "down") {
          const d = Math.max(0, dy);
          view.style.transform = `translateY(${d}px) scale(${(1 - d / 1600).toFixed(3)})`;
          overlay.style.setProperty("--so", Math.max(0.2, 1 - d / 320).toFixed(2));
        } else if (mode === "side") {
          imgWrap.classList.add("now");
          imgWrap.style.transform = `translateX(${(dx * 0.5).toFixed(1)}px)`;
        }
      });
      const up = (e) => {
        if (!mode) return;
        const dx = e.clientX - sx;
        const dy = e.clientY - sy;
        const m = mode;
        mode = "";
        imgWrap.classList.remove("now");
        if (m === "down") {
          if (dy > 110) {
            close();
            return;
          }
          view.style.transition = "transform 380ms cubic-bezier(.34,1.4,.64,1)";
          view.style.transform = "";
          overlay.style.removeProperty("--so");
          setTimeout(() => (view.style.transition = ""), 400);
        } else if (m === "side") {
          imgWrap.style.transform = "";
          if (Math.abs(dx) > 70 && items.length > 1) go(dx < 0 ? 1 : -1);
        }
      };
      view.addEventListener("pointerup", up);
      view.addEventListener("pointercancel", up);

      document.addEventListener("keydown", (e) => {
        if (!isOpen) return;
        if (e.key === "Escape") {
          e.preventDefault();
          close();
        } else if (e.key === "ArrowRight" && items.length > 1) {
          e.preventDefault();
          go(1);
        } else if (e.key === "ArrowLeft" && items.length > 1) {
          e.preventDefault();
          go(-1);
        }
      });
      return overlay;
    }

    function targetRect() {
      const topOff = 68;
      const availW = window.innerWidth - 64;
      const availH = window.innerHeight - topOff - 40;
      const w = Math.min(1260, Math.max(420, availW * 0.9));
      const h = Math.min(820, Math.max(300, availH * 0.9));
      return {
        l: Math.round((window.innerWidth - w) / 2),
        t: Math.round(topOff + (availH - h) / 2),
        w: Math.round(w),
        h: Math.round(h),
      };
    }

    function thumbRect(idx) {
      const node = items[idx]?.thumb;
      if (!node || !node.isConnected) return targetRect();
      const r = node.getBoundingClientRect();
      return { l: r.left, t: r.top, w: r.width, h: r.height };
    }

    function setZoom(nz, ox = 0, oy = 0) {
      const W = view.clientWidth;
      const H = view.clientHeight;
      if (nz > 1) {
        tx = Math.min(0, Math.max(W - W * nz, ox - ((ox - tx) * nz) / z));
        ty = Math.min(0, Math.max(H - H * nz, oy - ((oy - ty) * nz) / z));
      } else {
        tx = 0;
        ty = 0;
      }
      z = nz;
      imgWrap.style.transform = `translate(${tx}px, ${ty}px) scale(${z})`;
      overlay.classList.toggle("is-zoom", z > 1.02);
      if (zoomBadge) zoomBadge.textContent = `${z.toFixed(1)}× zoom`;
    }

    function updateCaption() {
      const item = items[cur];
      if (!item || !capEl) return;
      capEl.querySelector("b").textContent = item.caption || "Screenshot";
      capEl.querySelector("small").textContent = "Scroll to zoom · Double click 2× · Click outside to close";
      capEl.querySelector("em").textContent = `${cur + 1} of ${items.length}`;
    }

    function morph(from, to, done) {
      view.style.left = `${to.l}px`;
      view.style.top = `${to.t}px`;
      view.style.width = `${to.w}px`;
      view.style.height = `${to.h}px`;
      if (rm() || !view.animate) {
        done?.();
        return;
      }
      view
        .animate(
          [
            { left: `${from.l}px`, top: `${from.t}px`, width: `${from.w}px`, height: `${from.h}px`, borderRadius: "16px" },
            { left: `${to.l}px`, top: `${to.t}px`, width: `${to.w}px`, height: `${to.h}px`, borderRadius: "20px" },
          ],
          { duration: 420, easing: "cubic-bezier(.2,.8,.2,1)" }
        )
        .onfinish = () => done?.();
    }

    function openFrom(thumbEl) {
      ensureOverlay();
      const parent = thumbEl.closest("#proj-gallery-grid, .gallery-grid, .shots-grid") || thumbEl.parentElement;
      const nodes = parent ? Array.from(parent.querySelectorAll("[data-lightbox-src]")) : [thumbEl];
      items = nodes.map((n) => ({
        thumb: n,
        src: n.getAttribute("data-lightbox-src") || "",
        caption: n.getAttribute("data-lightbox-cap") || "",
      }));
      cur = Math.max(0, nodes.indexOf(thumbEl));
      if (!items[cur]?.src) return;

      isOpen = true;
      const img = imgWrap.querySelector("img");
      img.src = items[cur].src;
      setZoom(1);
      updateCaption();
      overlay.classList.add("is-open");
      items[cur].thumb.classList.add("away");
      morph(thumbRect(cur), targetRect(), () => {
        overlay.classList.add("is-ready");
      });
    }

    function go(d) {
      if (!isOpen || items.length <= 1) return;
      items[cur]?.thumb?.classList.remove("away");
      cur = (cur + d + items.length) % items.length;
      items[cur]?.thumb?.classList.add("away");
      setZoom(1);
      const img = imgWrap.querySelector("img");
      img.src = items[cur].src;
      if (!rm() && imgWrap.animate) {
        imgWrap.animate(
          [{ transform: `translateX(${d * 40}px)`, opacity: 0.25 }, { transform: "none", opacity: 1 }],
          { duration: 360, easing: "cubic-bezier(.2,.8,.2,1)" }
        );
      }
      updateCaption();
    }

    function close() {
      if (!isOpen) return;
      const idx = cur;
      overlay.classList.remove("is-ready", "is-zoom");
      setZoom(1);
      view.style.transform = "";
      overlay.style.removeProperty("--so");
      scrim.style.opacity = "0";
      morph(targetRect(), thumbRect(idx), () => {
        isOpen = false;
        overlay.classList.remove("is-open");
        scrim.style.opacity = "";
        items[idx]?.thumb?.classList.remove("away");
      });
    }

    return { openFrom, close };
  })();

  /* =========================================================
   * #037 Account Switcher Menu (Sliding Highlight + Stagger + Pop)
   * ========================================================= */
  function renderAccountSwitcherMenu(accounts, headCache, renderFallbackHeadFn, resolveHeadFn) {
    const pop = document.getElementById("account-popover");
    const chip = document.getElementById("sidebar-account-btn");
    if (!pop) return;
    pop.classList.add("u037-menu");
    const chev = chip?.querySelector("svg:last-child");
    if (chev) chev.classList.add("u037-car");

    const accList = Array.isArray(accounts) ? accounts : [];
    const active = accList.find((a) => a.active) || accList[0] || null;
    const accRowsHtml =
      accList.length > 0
        ? accList
            .map((acc, idx) => {
              const head = headCache?.get(acc.id) || renderFallbackHeadFn(acc.username);
              if (typeof resolveHeadFn === "function") resolveHeadFn(acc);
              const isAct = Boolean(active && acc.id === active.id);
              const sub = acc.kind === "msa" ? "Microsoft Account" : "Offline Player";
              return `
                <li role="none">
                  <button class="u037-it" type="button" role="menuitemradio" aria-checked="${isAct ? "true" : "false"}" style="--i:${idx}" data-u037-switch="${esc(acc.id)}">
                    <img class="player-head" style="width:32px;height:32px;border-radius:10px;flex:none;" data-acc-head="${esc(acc.id)}" src="${head}" alt="" />
                    <span style="min-width:0;overflow:hidden;text-overflow:ellipsis;">
                      <span style="display:block;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${esc(acc.username)}</span>
                      <small>${esc(sub)}</small>
                    </span>
                    <svg class="u037-ck" viewBox="0 0 18 18" aria-hidden="true"><path d="M4 9.5l3.5 3.5L14 6"/></svg>
                  </button>
                </li>`;
            })
            .join("")
        : `<li role="none" style="padding:10px 12px;font-size:12.5px;color:var(--ux-ink-3);">No accounts signed in yet</li>`;

    const baseI = accList.length;
    pop.innerHTML = `
      <p class="u037-sec">Accounts</p>
      <ul class="u037-list" data-u037-group="accounts">
        <li class="u037-hl" role="presentation"></li>
        ${accRowsHtml}
      </ul>
      <div class="u037-sep" role="separator"></div>
      <ul class="u037-list" data-u037-group="actions">
        <li class="u037-hl" role="presentation"></li>
        <li role="none">
          <button class="u037-it" type="button" role="menuitem" style="--i:${baseI}" data-u037-act="add">
            <span class="u037-ico"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg></span>
            <span>Add Account</span>
          </button>
        </li>
        <li role="none">
          <button class="u037-it" type="button" role="menuitem" style="--i:${baseI + 1}" data-u037-act="manage">
            <span class="u037-ico"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M17 21v-2a4 4 0 0 0-4-4H5a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M23 21v-2a4 4 0 0 0-3-3.87"/></svg></span>
            <span>Manage Accounts</span>
          </button>
        </li>
        <li role="none">
          <button class="u037-it" type="button" role="menuitem" style="--i:${baseI + 2}" data-u037-act="settings">
            <span class="u037-ico"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.6 1.6 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.6 1.6 0 0 0-2.7 1.1V21a2 2 0 1 1-4 0v-.1A1.6 1.6 0 0 0 7.6 19.4l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1A1.6 1.6 0 0 0 3.6 14H3.5a2 2 0 1 1 0-4h.1A1.6 1.6 0 0 0 4.6 7.6l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1A1.6 1.6 0 0 0 10 3.6V3.5a2 2 0 1 1 4 0v.1a1.6 1.6 0 0 0 2.7 1.1l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1A1.6 1.6 0 0 0 20.4 10h.1a2 2 0 1 1 0 4h-.1a1.6 1.6 0 0 0-1 1z"/></svg></span>
            <span>Settings</span>
          </button>
        </li>
      </ul>`;

    const allItems = Array.from(pop.querySelectorAll(".u037-it"));
    const moveHl = (it) => {
      const list = it.closest(".u037-list");
      pop.querySelectorAll(".u037-list").forEach((l) => {
        if (l !== list) l.classList.remove("is-hl");
      });
      const bar = list?.querySelector(".u037-hl");
      if (!bar) return;
      bar.style.setProperty("--y", `${it.parentElement.offsetTop}px`);
      bar.style.setProperty("--h", `${it.offsetHeight}px`);
      list.classList.add("is-hl");
    };

    allItems.forEach((it, idx) => {
      it.addEventListener("pointerenter", () => moveHl(it));
      it.addEventListener("focus", () => moveHl(it));
      it.addEventListener("keydown", (e) => {
        const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
        if (d) {
          e.preventDefault();
          allItems[(idx + d + allItems.length) % allItems.length]?.focus();
        } else if (e.key === "Escape") {
          pop.classList.add("hidden");
          chip?.setAttribute("aria-expanded", "false");
          chip?.focus();
        }
      });
      it.addEventListener("click", async () => {
        const swId = it.getAttribute("data-u037-switch");
        const act = it.getAttribute("data-u037-act");
        pop.classList.add("hidden");
        chip?.setAttribute("aria-expanded", "false");
        if (swId) {
          const inv = getInvoke();
          if (inv) {
            try {
              await inv("set_active_account", { id: swId });
              const headImg = document.getElementById("sidebar-account-head");
              if (headImg?.animate && !rm()) {
                headImg.animate(
                  [{ transform: "scale(.6) rotate(-20deg)" }, { transform: "none" }],
                  { duration: 420, easing: "cubic-bezier(.34,1.45,.64,1)" }
                );
              }
              if (typeof window.reloadCoreState === "function") await window.reloadCoreState();
            } catch (err) {
              toastEngine.push(err, "err");
            }
          }
        } else if (act === "add") {
          if (typeof window.openModal === "function") window.openModal("add-account-modal");
        } else if (act === "manage") {
          if (typeof window.openModal === "function") window.openModal("manage-accounts-modal");
        } else if (act === "settings") {
          document.getElementById("titlebar-settings-btn")?.click();
        }
      });
    });
    pop.addEventListener("pointerleave", () => {
      pop.querySelectorAll(".u037-list").forEach((l) => l.classList.remove("is-hl"));
    });
  }

  /* =========================================================
   * Preserved Helpers (#438 Morph, #442 Fly, #012 Bookmark, #097 Donut, Win7 Horizon Modal)
   * ========================================================= */
  async function runMorphButton(btn, fn, opts = {}) {
    if (!btn) return fn();
    btn.classList.add("ux-morph-btn");
    const origHtml = btn.innerHTML;
    const origDisabled = btn.disabled;
    btn.disabled = true;
    btn.classList.remove("is-done");
    btn.classList.add("is-loading");
    btn.innerHTML = `<span class="ux-spin" aria-hidden="true"></span><span>${esc(opts.loadingLabel || "Working")}</span>`;
    try {
      const res = await fn();
      btn.classList.remove("is-loading");
      btn.classList.add("is-done");
      btn.innerHTML = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" style="margin-right:5px;vertical-align:-2px;"><polyline points="20 6 9 17 4 12"/></svg><span>${esc(opts.doneLabel || "Done")}</span>`;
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

  function flyToDownloads(sourceEl) {
    if (rm()) return;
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
    const dur = 520;
    const step = (now) => {
      const p = Math.min(1, (now - start) / dur);
      const t = 1 - Math.pow(1 - p, 3);
      const x = (1 - t) * (1 - t) * sx + 2 * (1 - t) * t * cx + t * t * ex;
      const y = (1 - t) * (1 - t) * sy + 2 * (1 - t) * t * cy + t * t * ey;
      orb.style.transform = `translate3d(${x.toFixed(1)}px, ${y.toFixed(1)}px, 0) scale(${(1 - 0.35 * p).toFixed(2)})`;
      if (p < 1) requestAnimationFrame(step);
      else {
        orb.remove();
        target.classList.remove("ux-cart-bounce");
        void target.offsetWidth;
        target.classList.add("ux-cart-bounce");
      }
    };
    requestAnimationFrame(step);
  }

  function triggerBookmarkBurst(btn) {
    if (!btn) return;
    btn.classList.remove("is-burst");
    void btn.offsetWidth;
    btn.classList.add("is-burst");
    setTimeout(() => btn.classList.remove("is-burst"), 560);
  }

  function enhancePlaytimeDonut(chartEl, days, ringPalette, fmtDur, totalSecAll, defaultSub) {
    if (!chartEl || !Array.isArray(days)) return;
    const r = 58;
    const C = 2 * Math.PI * r;
    const mainEl = document.getElementById("pt-donut-main");
    const subEl = document.getElementById("pt-donut-sub");
    const applySplit = () => {
      const activeList = days
        .map((d, i) => ({ d, i, on: !excludedDays.has(i) && (d.seconds || 0) > 0 }))
        .filter((x) => x.on);
      const sum = activeList.reduce((acc, x) => acc + (x.d.seconds || 0), 0);
      const gapLen = activeList.length > 1 ? 5 : 0;
      const usable = Math.max(10, C - gapLen * activeList.length);
      let offset = 0;
      for (const item of chartEl.querySelectorAll(".pt-legend-item[data-pt-day-idx]")) {
        item.classList.toggle("is-excluded", excludedDays.has(Number(item.getAttribute("data-pt-day-idx"))));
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

  function showHorizonWin7Notice(message) {
    document.getElementById("ux-hw7-modal")?.remove();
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
    document.getElementById("ux-new-pop-wrap")?.remove();
    bindProfilePanels();
    upgradeViewToggles();
    mountSearchKbdHint();
    renderInsightsRow();
    if (!document.body.dataset.uxDelegated) {
      document.body.dataset.uxDelegated = "1";
      document.addEventListener("click", (e) => {
        const instBtn = e.target.closest("[data-quick-install], #proj-quick-install-btn, [data-install-ver]");
        if (instBtn && !instBtn.disabled) flyToDownloads(instBtn);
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
    showToast: toastEngine.push,
    renderPagination,
    flipMorphContainer,
    syncModhubToggle,
    renderProfilePanelsFrontHtml,
    bindProfilePanels,
    renderPatchNotesTreemap,
    renderInsightsRow,
    openLightboxFrom: lightboxEngine.openFrom,
    closeLightbox: lightboxEngine.close,
    renderAccountSwitcherMenu,
    runMorphButton,
    flyToDownloads,
    triggerBookmarkBurst,
    enhancePlaytimeDonut,
    showHorizonWin7Notice,
  };
})();
