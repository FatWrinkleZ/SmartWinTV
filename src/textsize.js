// Text size of the menus and pop-ups (Settings > Text size). The CSS scales
// those by `--text-scale`, picked by `data-text-size` on <html>; the home
// screen keeps its size. The overlay window has the same origin, so it reads
// the choice from localStorage, as it does the sounds on/off.

export const TEXT_SIZES = ["small", "medium", "large"];
const KEY = "text-size";

const valid = (size) => (TEXT_SIZES.includes(size) ? size : "small");

/** Applies `size` to this window and shares it with the overlay. */
export function setTextSize(size) {
  size = valid(size);
  localStorage.setItem(KEY, size);
  document.documentElement.dataset.textSize = size;
}

/** Applies the size last set by the launcher (for the overlay window). */
export function applyStoredTextSize() {
  document.documentElement.dataset.textSize = valid(localStorage.getItem(KEY));
}
