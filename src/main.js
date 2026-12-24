import { getCurrentWindow } from "@tauri-apps/api/window";
import { appVersion, call, expandVars, fileSrc, isLinux, isTauri, loadPathVars, onEvent } from "./api.js";
import { initInput } from "./input.js";
import { renderControls } from "./controls.js";
import { play, preloadSounds, setSoundsOn } from "./sounds.js";
import { TEXT_SIZES, setTextSize } from "./textsize.js";

const ALL = "All";
const LAUNCH_COOLDOWN_MS = 3000;
const PAGE = 8; // overlay rows skipped by LB / RB
const WAKE_GRACE_MS = 3000; // controller ignored after the display wakes (WAKE_GRACE in idle.rs)
const FOCUS_GRACE_MS = 1000; // controller ignored after the launcher comes back to the front

const $ = (id) => document.getElementById(id);
const el = {
  tabs: $("tabs"), tiles: $("tiles"), clock: $("clock"), time: $("time"), date: $("date"),
  heroCategory: $("hero-category"), heroTitle: $("hero-title"), heroSub: $("hero-sub"),
  backdropA: $("backdrop-a"), backdropB: $("backdrop-b"),
  overlay: $("overlay"), overlayTitle: $("overlay-title"), overlayList: $("overlay-list"),
  overlaySubtitle: $("overlay-subtitle"), overlayPreview: $("overlay-preview"),
  overlayFooter: $("overlay-footer"),
  modal: $("modal"), modalTitle: $("modal-title"), modalBody: $("modal-body"), modalOk: $("modal-ok"),
  nowRunning: $("now-running"), nowRunningText: $("now-running-text"),
  toast: $("toast"),
};

const state = {
  config: null,
  cat: 0,         // index into tabs()
  idx: 0,         // index into visibleApps()
  zone: "tiles",  // "tiles" | "tabs": which row has focus on the home screen
  overlay: null,  // { title, items, idx, onBack }
  session: null,  // { name, path, running } while a launched app is still open
  volume: null,   // PC volume in percent; null until read, or when there are no speakers
  update: null,   // { version, notes } when a newer release is on GitHub
  checking: false, // "Check for updates" is waiting for GitHub
  fwUpdate: null, // { installed, latest, port } when the TV transmitter has newer firmware
  flashing: false, // the TV transmitter's firmware is being updated
  // What the TV transmitter reported ({ port, state, problem, version, brands,
  // brand } from tv_status), plus a brand picked but not sent to it yet.
  tv: { status: null, loading: false, pendingBrand: null, savingBrand: false },
  version: "",    // this launcher's version
  modal: null,    // { onClose, tv? } while the Controls or port picker pop-up is open
  lastLaunch: 0,
};

// ---------------------------------------------------------------- helpers

const tabs = () => [ALL, ...state.config.categories];
const currentTab = () => tabs()[state.cat];
const visibleApps = () =>
  currentTab() === ALL ? state.config.apps : state.config.apps.filter((a) => a.category === currentTab());
const focusedApp = () => visibleApps()[state.idx];

function hueOf(text) {
  let h = 0;
  for (const ch of text) h = (h * 31 + ch.charCodeAt(0)) % 360;
  return h;
}

function initials(name) {
  return name.split(/\s+/).filter(Boolean).slice(0, 2).map((w) => w[0].toUpperCase()).join("");
}

function fileName(path) {
  return path.split(/[\\/]/).pop() || path;
}

async function save() {
  try {
    await call("save_config", { config: state.config });
  } catch (err) {
    toast(`Could not save: ${err}`, true);
  }
}

// `ms` is how long it stays up; 0 keeps it until the next toast (progress).
let toastTimer;
function toast(message, isError = false, ms = 2800) {
  if (isError) play("error");
  el.toast.textContent = message;
  el.toast.classList.toggle("error", isError);
  el.toast.classList.add("show");
  clearTimeout(toastTimer);
  if (ms) toastTimer = setTimeout(() => el.toast.classList.remove("show"), ms);
}

// ---------------------------------------------------------------- rendering

function renderTabs() {
  el.tabs.replaceChildren(
    ...tabs().map((name, i) => {
      const b = document.createElement("button");
      b.className = "tab" + (i === state.cat ? " active" : "");
      b.textContent = name;
      b.addEventListener("click", () => setCategory(i));
      return b;
    }),
  );
}

function renderTiles() {
  const apps = visibleApps();
  if (!apps.length) {
    const empty = document.createElement("div");
    empty.className = "tile empty focused";
    empty.innerHTML = `<span class="tile-label">No apps here yet</span>
      <span class="tile-hint">Press <kbd class="btn-y">Y</kbd> / <kbd>S</kbd> to scan for apps</span>`;
    el.tiles.replaceChildren(empty);
    el.tiles.style.transform = "translateX(0)";
    renderHero();
    return;
  }

  el.tiles.replaceChildren(
    ...apps.map((app, i) => {
      const tile = document.createElement("button");
      tile.className = "tile";
      tile.style.setProperty("--hue", hueOf(app.name));
      tile.innerHTML = `<span class="tile-initials"></span><span class="tile-label"></span>`;
      tile.querySelector(".tile-initials").textContent = initials(app.name);
      tile.querySelector(".tile-label").textContent = app.name;
      if (app.icon) {
        const img = new Image();
        img.className = "tile-art";
        img.alt = "";
        img.decoding = "async";
        img.src = fileSrc(app.icon);
        img.onerror = () => img.remove();
        tile.prepend(img);
      }
      tile.addEventListener("click", () => {
        const wasTiles = state.zone === "tiles";
        setZone("tiles");
        if (state.idx === i && wasTiles) launch(app);
        else setIndex(i);
      });
      return tile;
    }),
  );
  renderFocus();
}

function renderFocus() {
  const tiles = el.tiles.children;
  [...tiles].forEach((t, i) => t.classList.toggle("focused", i === state.idx));
  const tile = tiles[state.idx];
  // Keep the focused tile anchored near the left, console-style.
  if (tile) el.tiles.style.transform = `translateX(${-Math.max(0, tile.offsetLeft - tiles[0].offsetLeft)}px)`;
  renderHero();
}

let backdropFlip = false;
let backdropKey = "";
function renderHero() {
  const app = focusedApp();
  el.heroCategory.textContent = app ? app.category : currentTab();
  el.heroTitle.textContent = app ? app.name : "Nothing here yet";
  el.heroSub.textContent = app ? fileName(app.path) : "";
  renderSession();

  // Cross-fade the blurred backdrop between two layers.
  const wallpaper = state.config.settings.wallpaper;
  const art = app?.hero || app?.icon || wallpaper;
  const key = art || `hue:${app ? hueOf(app.name) : 220}`;
  if (key === backdropKey) return;
  backdropKey = key;
  backdropFlip = !backdropFlip;
  const [show, hide] = backdropFlip ? [el.backdropA, el.backdropB] : [el.backdropB, el.backdropA];
  show.style.backgroundImage = art ? `url("${fileSrc(art)}")` : "";
  show.style.setProperty("--hue", app ? hueOf(app.name) : 220);
  show.classList.toggle("gradient", !art);
  show.classList.toggle("hero-art", !!app?.hero);
  show.classList.add("visible");
  hide.classList.remove("visible");
}

function renderSession() {
  const s = state.session;
  el.nowRunning.hidden = !s;
  if (s) el.nowRunningText.textContent = s.running ? `${s.name} is open` : `Starting ${s.name}…`;
  [...el.tiles.children].forEach((tile, i) => {
    const app = visibleApps()[i];
    tile.classList.toggle("running", !!s && !!app && app.path === s.path);
  });
}

function renderClock() {
  el.clock.hidden = !state.config.settings.showClock;
  const now = new Date();
  el.time.textContent = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  el.date.textContent = now.toLocaleDateString([], { weekday: "long", month: "long", day: "numeric" });
}

function renderAll() {
  renderTabs();
  renderTiles();
  renderClock();
}

// ---------------------------------------------------------------- home navigation

function setCategory(i) {
  const n = tabs().length;
  if (n > 1) play("select");
  state.cat = (i + n) % n;
  state.idx = 0;
  renderTabs();
  renderTiles();
}

function setIndex(i) {
  const n = visibleApps().length;
  if (!n) return;
  const next = Math.max(0, Math.min(n - 1, i));
  if (next !== state.idx) play("select");
  state.idx = next;
  renderFocus();
}

async function launch(app) {
  if (!app) return;
  const running = state.session;
  if (running && running.path !== app.path) {
    return toast(`${running.name} is still open. Close it first, or switch to it from the menu.`, true);
  }
  if (running) {
    play("click");
    return call("session_focus").catch((e) => toast(String(e), true));
  }
  if (Date.now() - state.lastLaunch < LAUNCH_COOLDOWN_MS) return;
  state.lastLaunch = Date.now();
  play("launch_app");
  toast(`Launching ${app.name}…`);
  try {
    await call("launch_app", { name: app.name, path: app.path, args: app.args || "" });
  } catch (err) {
    state.lastLaunch = 0;
    toast(String(err), true);
  }
}

function setZone(zone) {
  if (zone !== state.zone) play("select");
  state.zone = zone;
  document.body.classList.toggle("zone-tabs", zone === "tabs");
}

function handleHome(action) {
  // Available from either row.
  switch (action) {
    case "prevTab": return setCategory(state.cat - 1);
    case "nextTab": return setCategory(state.cat + 1);
    case "menu": play("click"); return openSystemMenu();
  }

  if (state.zone === "tabs") {
    switch (action) {
      case "left": return setCategory(state.cat - 1);
      case "right": return setCategory(state.cat + 1);
      case "down": case "accept": case "back": return setZone("tiles");
    }
    return;
  }

  switch (action) {
    case "left": return setIndex(state.idx - 1);
    case "right": return setIndex(state.idx + 1);
    case "up": return setZone("tabs");
    case "accept": return launch(focusedApp());
    case "options": return focusedApp() && (play("click"), openAppOptions(focusedApp()));
  }
}

// ---------------------------------------------------------------- overlays

// `primary` is an optional { label: () => string, enabled: () => bool, action }
// bound to Y / Start / S and shown pinned at the bottom of the panel.
// `subtitle` is a line under the title; `preview: true` shows a picture of the
// focused item's `preview` path above the list.
function openOverlay(title, items, { onBack, idx = 0, primary, subtitle, preview } = {}) {
  state.overlay = { title, items, idx: Math.min(idx, Math.max(0, items.length - 1)), onBack, primary, subtitle, preview };
  el.overlay.classList.remove("hidden");
  renderOverlay();
}

function closeOverlay() {
  state.overlay = null;
  el.overlay.classList.add("hidden");
}

function renderOverlay() {
  const o = state.overlay;
  el.overlayTitle.textContent = o.title;
  el.overlaySubtitle.hidden = !o.subtitle;
  // The marks keep a right-to-left ellipsis from reordering path punctuation.
  el.overlaySubtitle.textContent = o.subtitle ? `\u200E${o.subtitle}\u200E` : "";
  renderOverlayPreview();
  el.overlayList.replaceChildren(
    ...o.items.map((item, i) => {
      const li = document.createElement("li");
      li.className = "menu-item" + (i === o.idx ? " focused" : "") + (item.danger ? " danger" : "");
      if ("checked" in item) li.classList.add("checkable", item.checked ? "checked" : "unchecked");
      li.textContent = item.label;
      if (item.slider) li.append(renderSlider(item, i));
      if (item.hint) {
        const hint = document.createElement("small");
        hint.textContent = item.hint;
        li.append(hint);
      }
      li.addEventListener("click", () => {
        o.idx = i;
        activateOverlayItem();
      });
      return li;
    }),
  );
  el.overlayList.children[o.idx]?.scrollIntoView({ block: "nearest" });
  renderOverlayFooter();
}

function renderOverlayPreview() {
  const o = state.overlay;
  const box = el.overlayPreview;
  box.hidden = !o.preview;
  if (!o.preview) return;
  const path = o.items[o.idx]?.preview;
  const img = box.querySelector("img");
  const src = path ? fileSrc(path) : "";
  if ((img.getAttribute("src") ?? "") === src) return; // unchanged: keep its loaded / failed state
  img.onerror = () => box.classList.add("empty");
  img.onload = () => box.classList.remove("empty");
  box.classList.toggle("empty", !src);
  if (src) img.src = src;
  else img.removeAttribute("src");
}

// A row of segments; left/right (or a click on a segment) changes the value.
// With `choices` (names for min..max) it picks one of them: only the chosen
// segment is lit, with its name on it.
function renderSlider(item, i, focus = () => (state.overlay.idx = i)) {
  const { value, min, max, choices } = item.slider;
  const bar = document.createElement("div");
  bar.className = "slider" + (choices ? " choices" : "");
  // A slider from 0 has no segment for 0: nothing lit means 0.
  for (let v = choices ? min : Math.max(min, 1); v <= max; v++) {
    const seg = document.createElement("span");
    if (choices) {
      seg.className = "seg" + (v === value ? " on" : "");
      seg.textContent = choices[v - min];
    } else {
      seg.className = "seg" + (v <= value ? " on" : "") + (v === Math.round((min + max) / 2) ? " mid" : "");
    }
    seg.addEventListener("click", (e) => {
      e.stopPropagation();
      focus();
      setSlider(item, v);
    });
    bar.append(seg);
  }
  return bar;
}

function setSlider(item, v) {
  const { min, max, value, onChange } = item.slider;
  const next = Math.min(max, Math.max(min, v));
  if (next === value) return;
  play("select");
  onChange(next);
}

function renderOverlayFooter() {
  const o = state.overlay;
  const hasCheckboxes = o.items.some((it) => "checked" in it);
  const focusedSlider = !!o.items[o.idx]?.slider;
  const hint = (btn, cls, text) => {
    const span = document.createElement("span");
    span.className = "footer-hint";
    span.innerHTML = `<kbd class="${cls}">${btn}</kbd>`;
    span.append(text);
    return span;
  };
  const parts = [];
  if (o.primary) {
    const b = document.createElement("button");
    b.className = "footer-primary" + (o.primary.enabled?.() === false ? " disabled" : "");
    b.innerHTML = `<kbd class="btn-y">Y</kbd>`;
    b.append(o.primary.label());
    b.addEventListener("click", runPrimary);
    parts.push(b);
  }
  if (focusedSlider) parts.push(hint("◀ ▶", "", "Adjust"));
  parts.push(hint("A", "btn-a", hasCheckboxes ? "Select" : "OK"), hint("B", "", "Back"));
  el.overlayFooter.replaceChildren(...parts);
}

function runPrimary() {
  const p = state.overlay?.primary;
  if (!p) return;
  if (p.enabled?.() === false) return toast(p.disabledMessage || "Nothing to do yet", true);
  play("click");
  p.action();
}

function activateOverlayItem() {
  const o = state.overlay;
  const item = o.items[o.idx];
  if (!item) return;
  // Sliders and rows with nothing to do (e.g. "Loading…") are silent; a
  // launch plays its own sound.
  if ("checked" in item || (item.action && !item.slider)) play("click");
  if ("checked" in item) {
    item.checked = !item.checked;
    renderOverlay();
    return;
  }
  item.action?.();
}

function handleOverlay(action) {
  const o = state.overlay;
  const n = o.items.length;
  switch (action) {
    case "up": return moveOverlay((o.idx - 1 + n) % n);
    case "down": return moveOverlay((o.idx + 1) % n);
    // LB / RB (Q / E, PageUp / PageDown) jump a page in long lists.
    case "prevTab": return moveOverlay(Math.max(0, o.idx - PAGE));
    case "nextTab": return moveOverlay(Math.min(n - 1, o.idx + PAGE));
    case "left": case "right": {
      const item = o.items[o.idx];
      if (item?.slider) setSlider(item, item.slider.value + (action === "left" ? -1 : 1));
      return;
    }
    case "accept": return activateOverlayItem();
    case "menu": if (o.primary) return runPrimary();
    // falls through
    case "back": play("click"); return o.onBack ? o.onBack() : closeOverlay();
  }
}

function moveOverlay(idx) {
  if (idx !== state.overlay.idx) play("select");
  state.overlay.idx = idx;
  renderOverlay();
}

function confirm(title, onYes, danger = true) {
  const back = () => openSystemMenu();
  openOverlay(title, [
    { label: "Yes", danger, action: () => { closeOverlay(); onYes(); } },
    { label: "Cancel", action: back },
  ], { onBack: back, idx: 1 });
}

// Checks GitHub for a newer launcher and, with a TV transmitter set up, newer
// transmitter firmware (a board that reports no version gets it either way).
async function checkForUpdates() {
  if (state.checking) return;
  state.checking = true;
  redrawMenu("update");
  const firmware = state.config.settings.tvPort && !state.flashing ? call("check_firmware") : null;
  const [app, fw] = await Promise.allSettled([call("check_update"), firmware]);
  const notes = [];
  let failed = false;
  if (app.status === "fulfilled") {
    if (app.value) state.update = app.value;
    notes.push(app.value ? `SmartWinTV ${app.value.version} is available` : `SmartWinTV is up to date (${state.version})`);
  } else {
    notes.push(String(app.reason));
    failed = true;
  }
  if (fw.status === "fulfilled" && fw.value) {
    const f = fw.value;
    state.fwUpdate = f.available ? f : null;
    if (f.available) notes.push(`TV transmitter firmware ${f.latest} is available`);
    else notes.push(`TV transmitter is up to date (${f.installed})`);
  } else if (fw.status === "rejected") {
    notes.push(String(fw.reason));
    failed = true;
  }
  state.checking = false;
  toast(notes.join(" · "), failed, failed || state.fwUpdate ? 6000 : 2800);
  redrawMenu("update");
}

// Redraws the menu if it is open, keeping the focus where it is (it may have
// moved meanwhile); `fallback` is focused if the focused row is gone.
function redrawMenu(fallback) {
  const o = state.overlay;
  if (o?.title === "Menu") openSystemMenu(o.items[o.idx]?.id ?? fallback);
}

function installUpdate() {
  toast("Downloading update…");
  call("install_update").catch((e) => toast(`Update failed: ${e}`, true));
}

// Flashes the newer firmware found by checkForUpdates; progress comes as
// "firmware-progress" events.
async function installFirmware() {
  if (state.flashing) return;
  state.flashing = true;
  toast("Updating the TV transmitter…", false, 0);
  try {
    const status = await call("install_firmware");
    state.tv.status = status;
    state.fwUpdate = null;
    toast(`TV transmitter updated to firmware ${status.version}`, false, 5000);
  } catch (e) {
    toast(`TV transmitter update failed: ${e}`, true, 10000);
  } finally {
    state.flashing = false;
    redrawMenu("update");
  }
}

// PC volume slider: each segment is 10%.
const VOLUME_STEP = 10;
const volumeLabel = (v) => (v === 0 ? "PC volume: Muted" : `PC volume: ${v}%`);

// Reads the volume (it may have changed outside the launcher) and redraws the
// menu if it is still open.
function refreshVolume() {
  call("get_volume")
    .catch(() => null)
    .then((v) => {
      if (v === state.volume) return;
      state.volume = v;
      const o = state.overlay;
      if (o?.title === "Menu") openSystemMenu(o.items[o.idx]?.id);
    });
}

function openSystemMenu(focusId) {
  if (focusId === undefined) refreshVolume();
  const power = (action) => () => call("power_action", { action }).catch((e) => toast(String(e), true));
  const reopen = (id) => () => openSystemMenu(id);
  const running = state.session;
  const sessionItems = running
    ? [
        {
          id: "switch",
          label: `Switch to ${running.name}`,
          hint: running.running ? "Still open" : "Starting…",
          action: () => { closeOverlay(); call("session_focus").catch((e) => toast(String(e), true)); },
        },
        {
          id: "close-app",
          label: `Close ${running.name}`,
          danger: true,
          action: () => confirm(`Close ${running.name}?`, () =>
            call("session_close")
              .then(() => toast(`Closing ${running.name}…`))
              .catch((e) => toast(String(e), true))),
        },
        {
          id: "forget",
          label: `Stop tracking ${running.name}`,
          hint: "Use if it's closed but the launcher still thinks it's open",
          action: () => { call("session_forget"); closeOverlay(); },
        },
      ]
    : [];

  // First row: "Check for updates", which becomes "Update to …" once one is found.
  const update = state.update
    ? {
        id: "update",
        label: `Update to ${state.update.version}`,
        hint: `Installed: ${state.version}. Downloads and installs it, then the launcher restarts`,
        action: () => confirm(`Install SmartWinTV ${state.update.version}? The launcher will restart.`, installUpdate, false),
      }
    : {
        id: "update",
        label: state.checking ? "Checking for updates…" : "Check for updates",
        hint: `Installed: ${state.version}`,
        action: checkForUpdates,
      };
  const fw = state.fwUpdate;
  const firmwareItems = fw
    ? [{
        id: "fw-update",
        label: state.flashing ? "Updating the TV transmitter…" : `Update TV transmitter to ${fw.latest}`,
        hint: `Installed: ${fw.installed ?? "unknown or no firmware"}. Flashes the ESP32 on ${fw.port}; keep it plugged in`,
        action: () =>
          state.flashing
            ? toast("The TV transmitter is already being updated", true)
            : confirm(`Install firmware ${fw.latest} on the TV transmitter (${fw.port})? It takes about a minute.`, installFirmware, false),
      }]
    : [];

  const items = [
    update,
    ...firmwareItems,
    ...sessionItems,
    { id: "scan", label: "Scan for installed apps", hint: isLinux ? "Apps in your applications menu" : "Start Menu shortcuts", action: openScan },
    { id: "add-file", label: "Add an app from a file", hint: "Browse for a program or shortcut, starting in your user folder", action: openAddFromFile },
    { id: "reload", label: "Reload config", hint: "Re-reads config.json, e.g. after editing it by hand", action: reloadConfig },
    ...(state.volume == null
      ? []
      : [{
          id: "volume",
          label: volumeLabel(state.volume),
          hint: "Speaker volume of the PC (the TV's own volume is separate)",
          slider: {
            value: Math.round(state.volume / VOLUME_STEP),
            min: 0,
            max: 100 / VOLUME_STEP,
            onChange: (v) => {
              state.volume = v * VOLUME_STEP;
              call("set_volume", { percent: state.volume }).catch((e) => toast(String(e), true));
              reopen("volume")();
            },
          },
        }]),
    {
      id: "settings",
      label: "Global settings",
      hint: "Fullscreen, clock, controller mouse, sounds and text size",
      action: openGlobalSettings,
    },
    {
      id: "tv",
      label: "Configure TV",
      hint: tvMenuHint(),
      action: () => openConfigureTv(),
    },
    { id: "controls", label: "Controls", hint: "Every button, in and out of the launcher", action: openControls },
    {
      id: "sleep",
      label: "Sleep",
      hint: "Screen and TV off; the PC stays on, so any button wakes it",
      action: () => confirm("Turn off the screen and TV?", power("sleep"), false),
    },
    { id: "restart", label: "Restart", danger: true, action: () => confirm("Restart the PC now?", power("restart")) },
    { id: "shutdown", label: "Shut down", danger: true, action: () => confirm("Shut down the PC now?", power("shutdown")) },
    { id: "quit", label: "Quit launcher", action: power("quit") },
  ];
  openOverlay("Menu", items, { idx: Math.max(0, items.findIndex((it) => it.id === focusId)) });
}

// Opens on App settings unless `focusId` names another row (e.g. after a change).
function openAppOptions(app, focusId = "settings") {
  const moves = state.config.categories
    .filter((c) => c !== app.category)
    .map((c) => ({
      label: `Move to ${c}`,
      action: () => {
        app.category = c;
        save();
        closeOverlay();
        state.idx = Math.min(state.idx, Math.max(0, visibleApps().length - 1));
        renderTiles();
        toast(`${app.name} moved to ${c}`);
      },
    }));
  // Set / change / remove for one of the app's images.
  const imageItems = (field, noun, emptyHint) => [
    {
      id: field,
      label: `${app[field] ? "Change" : "Set"} ${noun}`,
      hint: app[field] ? fileName(app[field]) : emptyHint,
      action: () => openImagePicker(app, IMAGE_FIELDS[field]),
    },
    ...(app[field]
      ? [{
          id: `clear-${field}`,
          label: `Remove ${noun}`,
          action: () => {
            app[field] = "";
            save();
            renderTiles();
            toast(`Removed the ${noun} from ${app.name}`);
            openAppOptions(app, field);
          },
        }]
      : []),
  ];
  const items = [
    {
      id: "settings",
      label: "App settings",
      action: () => openAppSettings(app),
    },
    ...imageItems("icon", "icon", "Cover image for the tile (portrait, 600×900 works best)"),
    ...imageItems("hero", "hero image", "Background while the tile is focused (16:9 works best)"),
    ...moves,
    {
      label: "Remove from launcher",
      danger: true,
      action: () => {
        state.config.apps = state.config.apps.filter((a) => a !== app);
        save();
        closeOverlay();
        state.idx = Math.min(state.idx, Math.max(0, visibleApps().length - 1));
        renderTiles();
        toast(`Removed ${app.name}`);
      },
    },
  ];
  openOverlay(app.name, items, { idx: Math.max(0, items.findIndex((it) => it.id === focusId)) });
}

// ---------------------------------------------------------------- app settings pop-up

// Per-app exceptions; they apply while this app (and anything it opens) is open.
// Each row is checked when the feature is on; `key` is the config field and
// `inverted` means the field stores "off" (e.g. disableControllerMouse).
const APP_SETTINGS = [
  {
    key: "disableControllerMouse",
    inverted: true,
    label: "Controller mouse",
    on: "Acts as a mouse in its windows (turn off for apps with controller support)",
    off: "Never acts as a mouse/keyboard while this app is open",
  },
  {
    key: "cursorAlwaysActive",
    label: "Cursor always active",
    on: "The controller mouse stays on in this app, fullscreen too",
    off: "Fullscreen windows need Back + Start to turn the cursor on",
  },
  {
    key: "disableDpadArrows",
    inverted: true,
    label: "D-pad as arrow keys",
    on: "The D-pad presses arrow keys in mouse mode (turn off if presses arrive twice)",
    off: "The D-pad goes to the app untouched (no duplicate presses in apps with controller support)",
  },
  {
    key: "disableGuideHome",
    inverted: true,
    label: "Home shortcuts",
    on: "Xbox button opens the home menu, hold Back + Start goes home (turn off for e.g. RetroArch)",
    off: "Xbox button and Back + Start go to the app, not home",
  },
  {
    key: "noSleepWhenInactive",
    label: "No sleep when inactive",
    on: "The screen and TV stay on while this app is open, e.g. for music",
    off: "The screen and TV turn off after the usual idle time",
  },
];

const settingOn = (app, s) => !!app[s.key] !== !!s.inverted;

// One line for the X menu: the settings that differ from the defaults.
function appSettingsSummary(app) {
  const changed = APP_SETTINGS.filter((s) => !!app[s.key]).map((s) => `${s.label}: ${settingOn(app, s) ? "On" : "Off"}`);
  return changed.length ? changed.join(" · ") : "Controller, Home button and sleep options for this app";
}

function openAppSettings(app) {
  closeOverlay();
  el.modalTitle.textContent = `${app.name} settings`;
  el.modalBody.classList.add("app-settings");
  el.modalOk.hidden = true;
  el.modal.classList.remove("hidden");
  state.modal = { appSettings: { app, idx: 0 }, onClose: () => openAppOptions(app, "settings") };
  renderAppSettings();
}

function renderAppSettings() {
  const { app, idx } = state.modal.appSettings;
  const intro = document.createElement("p");
  intro.className = "modal-intro";
  intro.textContent = "These apply while this app, and anything it opens, is open.";

  const list = document.createElement("ul");
  list.className = "modal-list";
  APP_SETTINGS.forEach((s, i) => {
    const on = settingOn(app, s);
    const li = document.createElement("li");
    li.className = "menu-item checkable " + (on ? "checked" : "unchecked") + (i === idx ? " focused" : "");
    li.textContent = s.label;
    const hint = document.createElement("small");
    hint.textContent = on ? s.on : s.off;
    li.append(hint);
    li.addEventListener("click", () => {
      state.modal.appSettings.idx = i;
      toggleAppSetting();
    });
    list.append(li);
  });

  const hints = document.createElement("div");
  hints.className = "modal-hints";
  hints.innerHTML = '<span><kbd class="btn-a">A</kbd>Turn on / off</span><span><kbd class="btn-b">B</kbd>Done</span>';

  el.modalBody.replaceChildren(intro, list, hints);
  list.children[idx]?.scrollIntoView({ block: "nearest" });
}

function toggleAppSetting() {
  const { app, idx } = state.modal.appSettings;
  const s = APP_SETTINGS[idx];
  app[s.key] = !app[s.key];
  // No controller mouse at all and "cursor always active" can't both hold.
  if (s.key === "disableControllerMouse" && app.disableControllerMouse) app.cursorAlwaysActive = false;
  if (s.key === "cursorAlwaysActive" && app.cursorAlwaysActive && app.disableControllerMouse) {
    app.disableControllerMouse = false;
    toast("Controller mouse turned back on for this app");
  }
  save();
  renderAppSettings();
}

function handleAppSettings(action) {
  const m = state.modal.appSettings;
  const n = APP_SETTINGS.length;
  switch (action) {
    case "up": m.idx = (m.idx - 1 + n) % n; return renderAppSettings();
    case "down": m.idx = (m.idx + 1) % n; return renderAppSettings();
    case "accept": return toggleAppSetting();
    case "back": case "menu": return closeModal();
  }
}

// ---------------------------------------------------------------- global settings pop-up

// Launcher-wide settings: on/off rows (A) and sliders (left / right). Built
// fresh on each draw, so labels follow the current values.
function globalSettings() {
  const st = state.config.settings;
  const toggle = (label, on, hintOn, hintOff, set) => ({ label, checked: on, hint: on ? hintOn : hintOff, toggle: () => set(!on) });
  return [
    toggle("Fullscreen", !!st.fullscreen, "The launcher fills the screen (F11 switches too)", "The launcher is in a window (F11 switches too)",
      () => toggleFullscreen().then(renderGlobalSettings)),
    toggle("Show clock", !!st.showClock, "Time and date in the top corner", "No clock on the home screen", (on) => {
      st.showClock = on;
      renderClock();
    }),
    toggle("Controller mouse", !!st.controllerMouse, "The controller works as a mouse + keyboard in windowed apps", "The controller only drives the launcher and games", (on) => {
      st.controllerMouse = on;
      call("set_controller_mouse", { enabled: on });
    }),
    {
      label: `Controller cursor sensitivity: ${st.mouseSpeed ?? 5}`,
      hint: "Controller cursor speed (5 = default)",
      slider: { value: st.mouseSpeed ?? 5, min: 1, max: 9, onChange: (v) => {
        st.mouseSpeed = v;
        call("set_mouse_speed", { level: v });
      } },
    },
    toggle("UI sounds", st.uiSounds !== false, "Sounds for moving around, choosing, launching and closing apps", "No sounds", (on) => {
      st.uiSounds = on;
      setSoundsOn(on);
    }),
    {
      label: "Text size",
      hint: "Text in menus and pop-ups (the home screen stays the same)",
      slider: { value: Math.max(0, TEXT_SIZES.indexOf(st.textSize)), min: 0, max: TEXT_SIZES.length - 1, choices: ["Small", "Medium", "Large"], onChange: (v) => {
        st.textSize = TEXT_SIZES[v];
        setTextSize(TEXT_SIZES[v]);
      } },
    },
  ];
}

function openGlobalSettings() {
  closeOverlay();
  el.modalTitle.textContent = "Global settings";
  el.modalBody.classList.add("app-settings");
  el.modalOk.hidden = true;
  el.modal.classList.remove("hidden");
  state.modal = { globalSettings: { idx: 0 }, onClose: () => openSystemMenu("settings") };
  renderGlobalSettings();
}

function renderGlobalSettings() {
  const m = state.modal?.globalSettings;
  if (!m) return; // closed meanwhile (fullscreen switches asynchronously)
  const rows = globalSettings();
  const list = document.createElement("ul");
  list.className = "modal-list";
  rows.forEach((row, i) => {
    const li = document.createElement("li");
    li.className = "menu-item" + (i === m.idx ? " focused" : "");
    if ("checked" in row) li.classList.add("checkable", row.checked ? "checked" : "unchecked");
    li.textContent = row.label;
    const focus = () => (m.idx = i);
    if (row.slider) li.append(renderSlider(globalSlider(row), i, focus));
    const hint = document.createElement("small");
    hint.textContent = row.hint;
    li.append(hint);
    li.addEventListener("click", () => {
      focus();
      if (row.toggle) {
        play("click");
        changeGlobalSetting(row.toggle);
      } else renderGlobalSettings();
    });
    list.append(li);
  });

  const hints = document.createElement("div");
  hints.className = "modal-hints";
  hints.innerHTML = rows[m.idx]?.slider
    ? '<span><kbd>◀ ▶</kbd>Adjust</span><span><kbd class="btn-b">B</kbd>Done</span>'
    : '<span><kbd class="btn-a">A</kbd>Turn on / off</span><span><kbd class="btn-b">B</kbd>Done</span>';

  el.modalBody.replaceChildren(list, hints);
  list.children[m.idx]?.scrollIntoView({ block: "nearest" });
}

// A slider that saves and redraws the pop-up after its change.
const globalSlider = (row) => ({ ...row, slider: { ...row.slider, onChange: (v) => changeGlobalSetting(() => row.slider.onChange(v)) } });

function changeGlobalSetting(change) {
  change();
  save();
  renderGlobalSettings();
}

function handleGlobalSettings(action) {
  const m = state.modal.globalSettings;
  const rows = globalSettings();
  const n = rows.length;
  const row = rows[m.idx];
  switch (action) {
    case "up": m.idx = (m.idx - 1 + n) % n; return renderGlobalSettings();
    case "down": m.idx = (m.idx + 1) % n; return renderGlobalSettings();
    case "left": case "right":
      if (row.slider) setSlider(globalSlider(row), row.slider.value + (action === "left" ? -1 : 1));
      return;
    case "accept": return row.toggle && changeGlobalSetting(row.toggle);
    case "back": case "menu": return closeModal();
  }
}

// ---------------------------------------------------------------- image picker

// Which app field each picker sets, and the %LAUNCHER% folder it opens in
// (created by Rust if missing).
const IMAGE_FIELDS = {
  icon: { field: "icon", kind: "icons", noun: "icon", title: "Choose an icon" },
  hero: { field: "hero", kind: "heroes", noun: "hero image", title: "Choose a hero image" },
};

const isUrl = (path) => /^(https?:|data:|blob:)/i.test(path);

// Paths inside the launcher's data folder are saved as %LAUNCHER%\..., so the
// config keeps working if the user profile moves.
function shortenPath(path) {
  const root = expandVars("%LAUNCHER%");
  if (root === "%LAUNCHER%") return path;
  const lower = path.toLowerCase();
  const r = root.toLowerCase().replace(/[\\/]+$/, "");
  return lower.startsWith(r + "\\") || lower.startsWith(r + "/") ? "%LAUNCHER%" + path.slice(r.length) : path;
}

async function openImagePicker(app, spec) {
  const current = app[spec.field] && !isUrl(app[spec.field]) ? expandVars(app[spec.field]) : "";
  let dir = "";
  try {
    dir = await call("media_dir", { kind: spec.kind });
  } catch (err) {
    toast(String(err), true);
  }
  browseFiles({
    title: spec.title,
    images: true,
    back: () => openAppOptions(app, spec.field),
    empty: { label: "No folders or images here", hint: "Copy images into this folder, or go up to browse" },
    pick: (e) => {
      app[spec.field] = shortenPath(e.path);
      save();
      renderTiles();
      toast(`${spec.noun[0].toUpperCase()}${spec.noun.slice(1)} set for ${app.name}`);
      openAppOptions(app, spec.field);
    },
  }, dir, current);
}

// The built-in file browser. `picker` is { title, images, back, pick(entry), empty }:
// `images` lists pictures with a preview (otherwise programs and shortcuts),
// `back` leaves the browser from the top level, `pick` gets the chosen file,
// and `empty` is the row shown in a folder with nothing to list.
let browseToken = 0;
async function browseFiles(picker, dir, focusPath) {
  const token = ++browseToken;
  openOverlay(picker.title, [{ label: "Loading…" }], { onBack: picker.back, subtitle: dir || "This PC" });

  let listing;
  try {
    listing = await call("list_dir", { path: dir, kind: picker.images ? "images" : "apps" });
  } catch (err) {
    if (token !== browseToken || !state.overlay) return;
    toast(String(err), true);
    if (dir) return browseFiles(picker, "", null); // e.g. a folder that was deleted
    return picker.back();
  }
  if (token !== browseToken || !state.overlay) return; // left the browser meanwhile

  const hasParent = listing.parent !== null && listing.parent !== undefined;
  const up = hasParent ? () => browseFiles(picker, listing.parent, listing.path) : picker.back;
  const items = listing.entries.map((e) =>
    e.isDir
      ? { label: `📁  ${e.name}`, path: e.path, action: () => browseFiles(picker, e.path, null) }
      : { label: e.name, path: e.path, preview: picker.images ? e.path : undefined, action: () => picker.pick(e) },
  );
  if (hasParent) items.unshift({ label: "⬆  Up one folder", hint: listing.parent || "This PC", action: up });
  if (!listing.entries.length) items.push(picker.empty);

  const lower = focusPath?.toLowerCase();
  const focus = lower ? items.findIndex((it) => it.path?.toLowerCase() === lower) : -1;
  openOverlay(picker.title, items, {
    onBack: up,
    idx: focus >= 0 ? focus : 0,
    subtitle: listing.path || "This PC",
    preview: picker.images && listing.entries.some((e) => !e.isDir),
  });
}

// Paths are case-insensitive on Windows, case-sensitive on Linux.
const samePath = (a, b) => (isLinux ? a === b : a.toLowerCase() === b.toLowerCase());

// Adds one program or shortcut picked in the file browser, starting in the
// user's home folder (C:\Users\<name> on Windows, $HOME on Linux).
function openAddFromFile() {
  const home = expandVars(isLinux ? "%HOME%" : "%USERPROFILE%");
  browseFiles({
    title: "Add an app",
    images: false,
    back: () => openSystemMenu("add-file"),
    empty: {
      label: "No folders or programs here",
      hint: isLinux
        ? "Programs (files marked executable), .sh scripts, AppImages and .desktop entries"
        : "Programs and shortcuts: .exe, .lnk, .url, .bat, .cmd",
    },
    pick: (e) => {
      if (state.config.apps.some((a) => samePath(expandVars(a.path), e.path))) {
        return toast(`${e.name} is already on the home screen`, true);
      }
      // A .desktop entry is already listed under its app's name.
      const name = e.name.replace(/\.(exe|lnk|url|bat|cmd|sh|appimage)$/i, "");
      state.config.apps.push({ name, path: e.path, icon: "", hero: "", category: "Programs", args: "" });
      save();
      closeOverlay();
      renderTiles();
      toast(`Added ${name} to Programs`);
    },
  }, home.startsWith("%") ? "" : home, null);
}

async function openScan() {
  openOverlay("Scanning…", [{ label: "Looking through the Start Menu…" }]);
  const found = await call("scan_programs");
  if (!state.overlay) return; // closed while scanning
  const have = new Set(state.config.apps.map((a) => a.name.toLowerCase()));
  const fresh = found.filter((f) => !have.has(f.name.toLowerCase()));
  if (!fresh.length) {
    openOverlay("Scan complete", [{ label: "No new apps found", action: openSystemMenu }], { onBack: openSystemMenu });
    return;
  }

  const items = fresh.map((f) => ({ label: f.name, hint: fileName(f.path), checked: false, app: f }));
  const selected = () => items.filter((i) => i.checked);
  openOverlay(`Found ${fresh.length} apps`, items, {
    onBack: openSystemMenu,
    primary: {
      label: () => `Add selected (${selected().length})`,
      enabled: () => selected().length > 0,
      disabledMessage: "Select at least one app with A first",
      action: () => {
        const chosen = selected();
        for (const { app } of chosen) {
          state.config.apps.push({ name: app.name, path: app.path, icon: "", hero: "", category: "Programs", args: "" });
        }
        save();
        closeOverlay();
        renderTiles();
        toast(`Added ${chosen.length} app${chosen.length === 1 ? "" : "s"} to Programs`);
      },
    },
  });
}

async function importOld() {
  try {
    const [config, added] = await call("import_tvlauncher_config");
    state.config = config;
    closeOverlay();
    renderAll();
    toast(added ? `Imported ${added} apps from TvLauncher` : "Nothing new to import");
  } catch (err) {
    toast(String(err), true);
  }
}

async function toggleFullscreen() {
  if (!isTauri) return document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen();
  const win = getCurrentWindow();
  const next = !(await win.isFullscreen());
  await win.setFullscreen(next);
  state.config.settings.fullscreen = next;
  save();
}

// ---------------------------------------------------------------- controls pop-up

function openControls() {
  closeOverlay();
  el.modalTitle.textContent = "Controls";
  renderControls(el.modalBody);
  el.modalBody.scrollTop = 0;
  el.modal.classList.remove("hidden");
  state.modal = {
    onClose: () => {
      openSystemMenu("controls");
    },
  };
}

function closeModal() {
  const { onClose } = state.modal;
  state.modal = null;
  el.modal.classList.add("hidden");
  el.modalBody.classList.remove("tv-setup", "app-settings");
  el.modalOk.hidden = false;
  onClose?.();
}

function handleModal(action) {
  if (action === "up" || action === "down") play("select");
  else if (action === "accept" || action === "back" || action === "menu") play("click");
  if (state.modal.tv) return handleTvSetup(action);
  if (state.modal.appSettings) return handleAppSettings(action);
  if (state.modal.globalSettings) return handleGlobalSettings(action);
  const step = el.modalBody.clientHeight * 0.4;
  switch (action) {
    case "up": return el.modalBody.scrollBy({ top: -step, behavior: "smooth" });
    case "down": return el.modalBody.scrollBy({ top: step, behavior: "smooth" });
    case "accept": case "back": case "menu": return closeModal();
  }
}

// ---------------------------------------------------------------- Configure TV

// The ESP32 transmitter's firmware names its brands ("samsung lg sony").
const BRAND_NAMES = { samsung: "Samsung", lg: "LG", sony: "Sony" };
const brandName = (id) => BRAND_NAMES[id] ?? id.charAt(0).toUpperCase() + id.slice(1);

// The last status, if it is for the port in use.
function tvStatus() {
  const s = state.tv.status;
  return s && s.port === (state.config.settings.tvPort || "") ? s : null;
}

function tvMenuHint() {
  const port = state.config.settings.tvPort;
  if (!port) return "Turn the TV on and off with an ESP32 IR transmitter";
  const brand = tvStatus()?.brand;
  return `IR transmitter on ${port} turns the ${brand ? brandName(brand) + " " : ""}TV on and off`;
}

// What is wrong with the transmitter, in words (for a status that isn't "ok").
function tvProblem(s) {
  switch (s.state) {
    case "closed": return `${s.port} can't be opened (${s.problem})`;
    case "silent": return `nothing answered on ${s.port}: no SmartWinTV firmware? Check for updates can install it`;
    case "flashing": return "its firmware is being updated";
    default: return s.problem || "it isn't answering";
  }
}

// Menu → Configure TV: the transmitter's port, and the TV brand it sends codes for.
function openConfigureTv(focusId = "port") {
  const tv = state.tv;
  const port = state.config.settings.tvPort || "";
  const s = tvStatus();
  if (port && !s && !tv.loading) refreshTvStatus(false);

  let portHint;
  if (!port) portHint = "No TV control: pick the ESP32's COM port";
  else if (!s) portHint = "Checking the transmitter…";
  else if (s.state !== "ok") portHint = tvProblem(s).replace(/^./, (c) => c.toUpperCase());
  else portHint = s.version ? `Transmitter firmware ${s.version}` : "Old transmitter firmware: Check for updates can update it";

  const brand = tv.pendingBrand ?? s?.brand;
  let brandItem;
  if (s?.brands.length) {
    brandItem = {
      id: "brand",
      label: `TV brand: ${brand ? brandName(brand) : "?"}`,
      hint: tv.savingBrand || tv.pendingBrand ? "Saving on the transmitter…" : "Saved on the transmitter itself",
      slider: {
        value: s.brands.indexOf(brand),
        min: 0,
        max: s.brands.length - 1,
        choices: s.brands.map(brandName),
        onChange: (v) => pickBrand(s.brands[v]),
      },
    };
  } else {
    const why = !port
      ? "Pick the port first"
      : !s
        ? "Checking the transmitter…"
        : s.state === "ok"
          ? "This firmware has no brand choice: Check for updates can update it"
          : "Needs the transmitter to answer";
    brandItem = { id: "brand", label: "TV brand", hint: why, action: () => toast(why, true) };
  }

  const items = [
    { id: "port", label: `Port: ${port || "None"}`, hint: portHint, action: openTvSetup },
    brandItem,
  ];
  openOverlay("Configure TV", items, {
    idx: Math.max(0, items.findIndex((it) => it.id === focusId)),
    onBack: () => openSystemMenu("tv"),
    primary: port
      ? {
          label: () => (tv.loading ? "Checking…" : "Check again"),
          enabled: () => !tv.loading,
          disabledMessage: "Still checking the transmitter",
          action: () => refreshTvStatus(true),
        }
      : undefined,
  });
}

function redrawConfigureTv() {
  const o = state.overlay;
  if (o?.title === "Configure TV") openConfigureTv(o.items[o.idx]?.id);
}

// Asks the TV thread what the board reported; `refresh` asks the board again.
async function refreshTvStatus(refresh) {
  const tv = state.tv;
  if (tv.loading) return;
  tv.loading = true;
  redrawConfigureTv();
  const port = state.config.settings.tvPort || "";
  try {
    tv.status = await call("tv_status", { refresh });
  } catch (e) {
    // A status anyway, so the page doesn't ask again in a loop.
    tv.status = { port, state: "closed", problem: String(e), version: null, brands: [], brand: null };
  } finally {
    tv.loading = false;
    redrawConfigureTv();
  }
}

// Left / right on the brand row. Each "settv" writes the board's flash, so
// the brand is sent once the scrolling stops.
let brandTimer;
function pickBrand(brand) {
  if (state.flashing) return toast("Wait for the TV transmitter update to finish", true);
  state.tv.pendingBrand = brand;
  redrawConfigureTv();
  clearTimeout(brandTimer);
  brandTimer = setTimeout(saveBrand, 700);
}

async function saveBrand() {
  const tv = state.tv;
  const brand = tv.pendingBrand;
  if (!brand) return;
  if (tv.savingBrand) return void (brandTimer = setTimeout(saveBrand, 300));
  if (brand === tv.status?.brand) {
    tv.pendingBrand = null;
    return redrawConfigureTv();
  }
  tv.savingBrand = true;
  try {
    tv.status = await call("set_tv_brand", { brand });
    toast(`TV brand set to ${brandName(brand)}`);
  } catch (e) {
    toast(`Couldn't change the TV brand: ${e}`, true, 6000);
  } finally {
    tv.savingBrand = false;
    if (tv.pendingBrand === brand) tv.pendingBrand = null;
    redrawConfigureTv();
  }
}

// Configure TV → Port: picks the COM port of the ESP32 IR transmitter.
function openTvSetup() {
  if (state.flashing) return toast("Wait for the TV transmitter update to finish", true);
  closeOverlay();
  el.modalTitle.textContent = "Choose port";
  el.modalBody.classList.add("tv-setup");
  el.modalOk.hidden = true;
  el.modal.classList.remove("hidden");
  state.modal = { tv: { ports: null, idx: 0, busy: false }, onClose: () => openConfigureTv("port") };
  refreshTvPorts();
}

// The rows: every COM port, then "None" to turn TV control off.
function tvRows() {
  const ports = state.modal.tv.ports ?? [];
  return [...ports, { name: "", description: "No TV control" }];
}

async function refreshTvPorts() {
  const tv = state.modal?.tv;
  if (!tv) return;
  tv.ports = null;
  renderTvSetup();
  const ports = await call("list_com_ports").catch(() => []);
  if (state.modal?.tv !== tv) return; // closed meanwhile
  tv.ports = ports;
  const current = state.config.settings.tvPort || "";
  tv.idx = Math.max(0, tvRows().findIndex((p) => p.name === current));
  renderTvSetup();
}

function renderTvSetup() {
  const tv = state.modal.tv;
  const current = state.config.settings.tvPort || "";
  const intro = document.createElement("p");
  intro.className = "tv-intro";
  intro.textContent =
    "Turns your TV on and off with an infrared transmitter (an ESP32) plugged into this PC by USB, instead of HDMI-CEC. Pick its COM port.";

  const list = document.createElement("ul");
  list.className = "tv-ports";
  if (!tv.ports) {
    const li = document.createElement("li");
    li.className = "tv-empty";
    li.textContent = "Looking for COM ports…";
    list.append(li);
  } else {
    if (!tv.ports.length) {
      const li = document.createElement("li");
      li.className = "tv-empty";
      li.textContent = "No COM ports found. Plug in the ESP32 and press Y to look again.";
      list.append(li);
    }
    tvRows().forEach((port, i) => {
      const li = document.createElement("li");
      li.className = "menu-item" + (i === tv.idx ? " focused" : "");
      li.textContent = port.name || "None";
      const hint = document.createElement("small");
      hint.textContent = [port.description, port.name === current ? "In use" : ""].filter(Boolean).join(" · ");
      li.append(hint);
      li.addEventListener("click", () => {
        tv.idx = i;
        chooseTvPort();
      });
      list.append(li);
    });
  }

  const hints = document.createElement("div");
  hints.className = "tv-hints";
  hints.innerHTML =
    '<span><kbd class="btn-a">A</kbd>Use</span><span><kbd class="btn-y">Y</kbd>Look again</span>' +
    '<span><kbd class="btn-b">B</kbd>Cancel</span>';

  el.modalBody.replaceChildren(intro, list, hints);
  list.children[tv.idx + (tv.ports && !tv.ports.length ? 1 : 0)]?.scrollIntoView({ block: "nearest" });
}

function handleTvSetup(action) {
  const tv = state.modal.tv;
  const n = tvRows().length;
  switch (action) {
    case "up": tv.idx = (tv.idx - 1 + n) % n; return renderTvSetup();
    case "down": tv.idx = (tv.idx + 1) % n; return renderTvSetup();
    case "accept": return chooseTvPort();
    case "menu": return refreshTvPorts();
    case "back": return closeModal();
  }
}

async function chooseTvPort() {
  const tv = state.modal?.tv;
  if (!tv?.ports || tv.busy) return;
  const port = tvRows()[tv.idx]?.name ?? "";
  tv.busy = true;
  if (port) toast(`Checking ${port}…`);
  try {
    const status = await call("set_tv_port", { port });
    state.config.settings.tvPort = port;
    state.tv.status = status;
    state.tv.pendingBrand = null;
    if (state.fwUpdate?.port !== port) state.fwUpdate = null;
    if (!port) toast("TV control turned off");
    else if (status.state === "ok") toast(`TV transmitter found on ${port}${status.brand ? ` (${brandName(status.brand)})` : ""}`);
    else toast(`Saved ${port}, but ${tvProblem(status)}`, true, 6000);
    closeModal();
  } catch (err) {
    tv.busy = false;
    toast(String(err), true);
  }
}

// ---------------------------------------------------------------- startup

// Xbox button in the launcher: on the home screen in fullscreen it minimises
// the launcher to show the desktop (the Xbox button there opens a menu that
// brings it back). With a menu or pop-up open, or in a window, it acts like
// Start / Y as before.
async function onGuide() {
  const onHome = !state.overlay && !state.modal;
  if (isTauri && onHome && (await getCurrentWindow().isFullscreen())) {
    return call("show_desktop").catch((e) => toast(String(e), true));
  }
  onAction("menu");
}

// Menu → Reload: re-reads config.json (e.g. after editing it by hand) and
// redraws the home screen. A file with a mistake is reported, not loaded.
async function reloadConfig() {
  let config;
  try {
    config = await call("reload_config");
  } catch (err) {
    return toast(String(err), true);
  }
  state.config = config;
  setSoundsOn(config.settings.uiSounds !== false);
  setTextSize(config.settings.textSize);
  state.cat = Math.min(state.cat, tabs().length - 1);
  state.idx = Math.min(state.idx, Math.max(0, visibleApps().length - 1));
  closeOverlay();
  renderAll();
  if (isTauri) {
    const win = getCurrentWindow();
    if ((await win.isFullscreen()) !== config.settings.fullscreen) await win.setFullscreen(config.settings.fullscreen);
  }
  toast(`Reloaded config.json: ${config.apps.length} app${config.apps.length === 1 ? "" : "s"}`);
}

function onAction(action) {
  if (action === "fullscreen") return toggleFullscreen();
  if (state.modal) return handleModal(action);
  if (state.overlay) return handleOverlay(action);
  handleHome(action);
}

function hideIdleCursor() {
  let timer;
  const wake = () => {
    document.body.classList.remove("no-cursor");
    clearTimeout(timer);
    timer = setTimeout(() => document.body.classList.add("no-cursor"), 3000);
  };
  window.addEventListener("mousemove", wake);
  wake();
}

async function start() {
  try {
    state.config = await call("get_config");
    await loadPathVars();
    state.version = await appVersion();
  } catch (err) {
    toast(`Could not load config: ${err}`, true);
    return;
  }

  setSoundsOn(state.config.settings.uiSounds !== false);
  setTextSize(state.config.settings.textSize);
  preloadSounds();

  if (isTauri && !state.config.settings.fullscreen) {
    getCurrentWindow().setFullscreen(false);
  }

  state.session = await call("get_session");
  // The controller's Guide button, seen by Rust while the launcher is in front.
  onEvent("guide", onGuide);
  onEvent("session", (session) => {
    if (state.session && !session) play("close_app");
    state.session = session;
    renderSession();
    if (state.overlay?.title === "Menu") openSystemMenu(state.overlay.items[state.overlay.idx]?.id);
  });

  // A newer release on GitHub (checked by Rust at startup and twice a day).
  const announce = (update) => {
    state.update = update;
    toast(`SmartWinTV ${update.version} is available: install it from the menu`);
    if (state.overlay?.title === "Menu") openSystemMenu(state.overlay.items[state.overlay.idx]?.id);
  };
  onEvent("update", announce);
  onEvent("update-progress", (percent) => toast(`Downloading update… ${percent}%`));
  onEvent("firmware-progress", (message) => toast(message, false, 0));
  call("get_update").then((u) => u && !state.update && announce(u));

  renderAll();
  setInterval(renderClock, 15_000);
  window.addEventListener("resize", renderFocus);
  hideIdleCursor();
  el.modalOk.addEventListener("click", closeModal);

  const input = initInput(onAction, {
    onPadChange: (connected, pad) =>
      toast(`${connected ? "Controller connected" : "Controller disconnected"}: ${pad.id.split("(")[0].trim()}`),
  });
  // Sent by Rust when Windows turns the display off or on: no per-frame work
  // while it's off, and none for a moment after, while the TV turns on, so
  // presses spammed to wake it can't open anything.
  let wakeTimer;
  onEvent("display", ({ on }) => {
    clearTimeout(wakeTimer);
    if (on) wakeTimer = setTimeout(() => input.resume("display"), WAKE_GRACE_MS);
    else input.pause("display");
  });
  // No controller input while minimised (Xbox button on the home screen) or
  // behind another app, so a press meant for the desktop can't launch a tile,
  // and none for a moment after it comes back (from the desktop, or an app
  // closed with its X), so extra presses of A can't launch one either.
  if (isTauri) {
    let focusTimer;
    getCurrentWindow().onFocusChanged(({ payload: focused }) => {
      clearTimeout(focusTimer);
      if (focused) focusTimer = setTimeout(() => input.resume("focus"), FOCUS_GRACE_MS);
      else input.pause("focus");
    });
  }
}

start();
