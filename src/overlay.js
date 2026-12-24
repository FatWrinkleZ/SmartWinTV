// On-screen keyboard + notifications, shown over other apps.
// Rust owns the controller and sends us "osk-action" events; we own the
// layout and selection, and call back into Rust to type.
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { play, preloadSounds } from "./sounds.js";
import { applyStoredTextSize } from "./textsize.js";

// A key is a string (types itself) or { t: text } / { k: named key or mode }.
// `w` is its width in key units; each row adds up to 10.
const LAYERS = {
  letters: [
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
    ["a", "s", "d", "f", "g", "h", "j", "k", "l", "'"],
    [{ k: "shift", label: "⇧ Shift", w: 1.5, btn: "LT" }, "z", "x", "c", "v", "b", "n", "m", { k: "Backspace", label: "⌫", w: 1.5, btn: "X" }],
    [
      { k: "symbols", label: "?123", w: 1.5, btn: "RT" },
      "@",
      { k: "Space", label: "Space", w: 3.5, btn: "Y" },
      ".",
      { t: ".com", w: 1.5 },
      { k: "Enter", label: "Enter ⏎", w: 1.5, btn: "Start" },
    ],
  ],
  symbols: [
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    ["!", "@", "#", "$", "%", "^", "&", "*", "(", ")"],
    ["-", "_", "=", "+", "[", "]", "{", "}", ";", ":"],
    [{ k: "Tab", label: "Tab ⇥", w: 1.5, btn: "Back" }, '"', ",", "/", "\\", "|", "~", "?", { k: "Backspace", label: "⌫", w: 1.5, btn: "X" }],
    [
      { k: "symbols", label: "ABC", w: 1.5, btn: "RT" },
      "<",
      { k: "Space", label: "Space", w: 3.5, btn: "Y" },
      ">",
      { k: "Left", label: "◀", w: 0.75, btn: "LB" },
      { k: "Right", label: "▶", w: 0.75, btn: "RB" },
      { k: "Enter", label: "Enter ⏎", w: 1.5, btn: "Start" },
    ],
  ],
};

const state = { layer: "letters", row: 1, col: 0, shift: false };
const keysEl = document.getElementById("osk-keys");
const oskEl = document.getElementById("osk");
const hudEl = document.getElementById("hud");

const norm = (key) => (typeof key === "string" ? { t: key } : key);
const rows = () => LAYERS[state.layer].map((r) => r.map(norm));

function label(key) {
  if (key.label) return key.label;
  return state.shift && key.t.length === 1 ? key.t.toUpperCase() : key.t;
}

function render() {
  keysEl.replaceChildren(
    ...rows().map((row, r) => {
      const rowEl = document.createElement("div");
      rowEl.className = "osk-row";
      row.forEach((key, c) => {
        const el = document.createElement("div");
        el.className = "osk-key";
        el.style.flexGrow = key.w ?? 1;
        el.dataset.k = key.k ?? "";
        if (key.k) el.classList.add("special");
        if (key.k === "shift" && state.shift) el.classList.add("on");
        if (r === state.row && c === state.col) el.classList.add("focused");
        el.textContent = label(key);
        if (key.btn) {
          const hint = document.createElement("small");
          hint.textContent = key.btn;
          el.append(hint);
        }
        rowEl.append(el);
      });
      return rowEl;
    }),
  );
}

// Horizontal centre of a key, in key units, so up/down picks the key underneath.
function centre(row, col) {
  let x = 0;
  for (let i = 0; i < col; i++) x += row[i].w ?? 1;
  return x + (row[col].w ?? 1) / 2;
}

function move(dr, dc) {
  const all = rows();
  if (dc) {
    const n = all[state.row].length;
    state.col = (state.col + dc + n) % n;
  } else {
    const x = centre(all[state.row], state.col);
    state.row = (state.row + dr + all.length) % all.length;
    const row = all[state.row];
    let best = 0;
    row.forEach((_, c) => {
      if (Math.abs(centre(row, c) - x) < Math.abs(centre(row, best) - x)) best = c;
    });
    state.col = best;
  }
  render();
}

function flash(match) {
  const el = typeof match === "string" ? keysEl.querySelector(`[data-k="${match}"]`) : match;
  if (!el) return;
  el.classList.remove("pressed");
  void el.offsetWidth; // restart the animation
  el.classList.add("pressed");
}

function press() {
  const key = rows()[state.row][state.col];
  flash(keysEl.querySelector(".osk-key.focused"));
  if (key.k === "shift") {
    state.shift = !state.shift;
  } else if (key.k === "symbols") {
    toggleSymbols();
    return;
  } else if (key.k) {
    invoke("osk_key", { key: key.k });
  } else {
    const text = state.shift && key.t.length === 1 ? key.t.toUpperCase() : key.t;
    invoke("osk_type", { text });
    state.shift = false; // one-shot shift, like a phone keyboard
  }
  render();
}

function toggleSymbols() {
  state.layer = state.layer === "letters" ? "symbols" : "letters";
  const all = rows();
  state.row = Math.min(state.row, all.length - 1);
  state.col = Math.min(state.col, all[state.row].length - 1);
  render();
}

const ACTIONS = {
  up: () => move(-1, 0),
  down: () => move(1, 0),
  left: () => move(0, -1),
  right: () => move(0, 1),
  press,
  shift: () => { state.shift = !state.shift; render(); },
  symbols: toggleSymbols,
};

listen("osk-action", ({ payload }) => {
  if (payload.startsWith("flash:")) return flash(payload.slice(6));
  ACTIONS[payload]?.();
});

listen("osk-show", ({ payload: visible }) => {
  if (visible) {
    Object.assign(state, { layer: "letters", row: 1, col: 0, shift: false });
    render();
  }
  oskEl.classList.toggle("visible", visible);
});

const guideEl = document.getElementById("guide");
const guideItemsEl = document.getElementById("guide-items");

const guideAdjustEl = document.getElementById("guide-adjust");

// Rust sends { items: [{ label, slider? }], idx } while the menu is open, null
// to hide it. A slider is { value, max }: `max` segments, `value` of them lit.
preloadSounds();

// The previous menu, to tell opening / moving / closing apart for the sounds.
let lastGuide = null;
const sliderValue = (menu) => menu?.items[menu.idx]?.slider?.value;

listen("guide-menu", ({ payload }) => {
  if (!payload !== !lastGuide) play("click"); // opened, or closed (B, or an item chosen)
  else if (payload && (payload.idx !== lastGuide.idx || sliderValue(payload) !== sliderValue(lastGuide))) play("select");
  lastGuide = payload;
  applyStoredTextSize(); // the launcher may have changed it since
  guideEl.classList.toggle("visible", !!payload);
  if (!payload) return;
  guideItemsEl.replaceChildren(
    ...payload.items.map(({ label, slider }, i) => {
      const li = document.createElement("li");
      li.textContent = label;
      if (i === payload.idx) li.classList.add("focused");
      if (slider) {
        const bar = document.createElement("div");
        bar.className = "slider";
        for (let v = 1; v <= slider.max; v++) {
          const seg = document.createElement("span");
          seg.className = "seg" + (v <= slider.value ? " on" : "");
          bar.append(seg);
        }
        li.append(bar);
      }
      return li;
    }),
  );
  guideAdjustEl.hidden = !payload.items[payload.idx]?.slider;
});

let hudTimer;
listen("hud", ({ payload: { message, ms } }) => {
  hudEl.textContent = message;
  hudEl.classList.add("show");
  clearTimeout(hudTimer);
  // Fade out a little before Rust hides the overlay window.
  hudTimer = setTimeout(() => hudEl.classList.remove("show"), Math.max(300, ms - 300));
});

render();
