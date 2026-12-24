// Unifies keyboard, TV remotes (which send arrow/Enter keys) and gamepads
// (via the standard Gamepad API) into a small set of actions:
//   up down left right accept back menu options prevTab nextTab fullscreen

const KEYS = {
  ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right",
  Enter: "accept", " ": "accept",
  Escape: "back", Backspace: "back", BrowserBack: "back",
  s: "menu", S: "menu", ContextMenu: "menu",
  x: "options", X: "options", c: "options", C: "options",
  q: "prevTab", Q: "prevTab", PageUp: "prevTab",
  e: "nextTab", E: "nextTab", PageDown: "nextTab",
  F11: "fullscreen",
};

// "Standard" gamepad mapping (Xbox layout; PlayStation maps to the same indices).
const PAD = {
  0: "accept", 1: "back", 2: "options", 3: "menu",
  4: "prevTab", 5: "nextTab", 9: "menu",
  12: "up", 13: "down", 14: "left", 15: "right",
};

const DIRECTIONS = new Set(["up", "down", "left", "right"]);
const REPEAT_DELAY = 380; // ms before a held direction starts repeating
const REPEAT_RATE = 110;  // ms between repeats

export function initInput(onAction, { onPadChange } = {}) {
  window.addEventListener("keydown", (e) => {
    const action = KEYS[e.key];
    if (!action) return;
    e.preventDefault();
    onAction(action, { repeat: e.repeat, source: "keyboard" });
  });

  window.addEventListener("gamepadconnected", (e) => onPadChange?.(true, e.gamepad));
  window.addEventListener("gamepaddisconnected", (e) => onPadChange?.(false, e.gamepad));

  const held = new Map(); // action -> next repeat timestamp
  const pausedBy = new Set(); // why the gamepad loop is stopped, e.g. "display", "focus"
  let frame = 0;

  function pressedActions() {
    const active = new Set();
    for (const pad of navigator.getGamepads?.() ?? []) {
      if (!pad) continue;
      for (const [index, action] of Object.entries(PAD)) {
        if (pad.buttons[index]?.pressed) active.add(action);
      }
      // Sticks are deliberately not mapped: the Rust side turns the left
      // stick into a mouse cursor, and menus move with the D-pad only.
    }
    return active;
  }

  function poll(now) {
    const active = pressedActions();

    for (const action of active) {
      const next = held.get(action);
      if (next === undefined) {
        onAction(action, { repeat: false, source: "gamepad" });
        held.set(action, now + REPEAT_DELAY);
      } else if (DIRECTIONS.has(action) && now >= next) {
        onAction(action, { repeat: true, source: "gamepad" });
        held.set(action, now + REPEAT_RATE);
      }
    }
    for (const action of held.keys()) if (!active.has(action)) held.delete(action);

    frame = pausedBy.size ? 0 : requestAnimationFrame(poll);
  }
  frame = requestAnimationFrame(poll);

  return {
    /**
     * Stops the per-frame gamepad loop for `reason`: "display" while the
     * display is off, "focus" while the window isn't focused (minimised or
     * behind another app; the Gamepad API keeps reporting presses then).
     */
    pause(reason) {
      pausedBy.add(reason);
      cancelAnimationFrame(frame);
      frame = 0;
    },
    /** Lifts `reason`; the loop restarts once nothing else holds it. */
    resume(reason) {
      if (!pausedBy.delete(reason) || pausedBy.size) return;
      // Whatever is held now is the press that woke the screen or brought the
      // launcher back: ignore it until released.
      for (const action of pressedActions()) held.set(action, Infinity);
      frame = requestAnimationFrame(poll);
    },
  };
}
