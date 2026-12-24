// UI sounds from public/sounds/. Each is decoded once and then played from
// memory, so fast D-pad repeats don't lag. Used by both the launcher page and
// the overlay window (the Xbox button menu); they share an origin, so the
// on/off choice kept in localStorage reaches both.
//
//   select      focus moves (menus, tiles, tabs, sliders)
//   click       a menu item is chosen, or a menu is opened or closed
//   launch_app  an app starts
//   close_app   the app the launcher started has closed
//   error       an error message

const NAMES = ["select", "click", "launch_app", "close_app", "error"];
const VOLUME = 0.6;
const KEY = "ui-sounds";

let ctx = null;
let out = null;
const buffers = {};
const playing = {}; // name -> the source still playing it

function init() {
  if (ctx) return;
  ctx = new AudioContext();
  out = ctx.createGain();
  out.gain.value = VOLUME;
  out.connect(ctx.destination);
  for (const name of NAMES) {
    fetch(`/sounds/${name}.mp3`)
      .then((r) => r.arrayBuffer())
      .then((data) => ctx.decodeAudioData(data))
      .then((buffer) => (buffers[name] = buffer))
      .catch((e) => console.warn(`Couldn't load sound ${name}:`, e));
  }
}

export const soundsOn = () => localStorage.getItem(KEY) !== "0";

export function setSoundsOn(on) {
  localStorage.setItem(KEY, on ? "1" : "0");
  if (on) init();
}

/** Loads the sounds now, so the first one plays without a delay. */
export function preloadSounds() {
  if (soundsOn()) init();
}

export function play(name) {
  if (!soundsOn()) return;
  init();
  if (ctx.state === "suspended") ctx.resume().catch(() => {});
  const buffer = buffers[name];
  if (!buffer) return;
  // A sound restarts rather than piling up on itself (held D-pad repeats).
  try { playing[name]?.stop(); } catch {}
  const source = ctx.createBufferSource();
  source.buffer = buffer;
  source.connect(out);
  source.onended = () => playing[name] === source && delete playing[name];
  source.start();
  playing[name] = source;
}
