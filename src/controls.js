// Every control in one place; the Controls pop-up is built from this list.
// Each row is [buttons, description]. Buttons: alternatives separated by " / ",
// combos joined with "+".

export const CONTROLS = [
  {
    title: "In the launcher",
    rows: [
      ["D-pad", "Move between tiles and menus"],
      ["Up", "Focus the category row (Left / Right to pick, Down to return)"],
      ["A", "Launch / select"],
      ["B", "Back"],
      ["X", "App options (icon, hero image, app settings, move, remove)"],
      ["Y / Start", "Open this menu"],
      ["Guide (Xbox button)", "On the home screen: minimise the launcher to show the desktop. In menus: like Start"],
      ["LB / RB", "Previous / next category (in menus: jump a page)"],
      ["Left stick", "Move the mouse cursor (hold LT for precision)"],
      ["RT", "Click under the cursor"],
    ],
    note: "While an app you launched is still open, other apps can't be launched. Menu has Switch to / Close for it, and the launcher comes back by itself when it closes.",
  },
  {
    title: "Anywhere else",
    rows: [
      ["Back+Start", "Tap: controller mouse on / off for this window"],
      ["Back+Start", "Hold: return to the launcher"],
      ["Guide (Xbox button)", "Menu: go home, close the app or back to it, volume, sleep (also turns the TV on)"],
    ],
    note: "The controller mouse turns on by itself in windowed apps and stays off in fullscreen games. Press X on an app's tile, then App settings, to turn the controller mouse or the home shortcuts off for that app.",
  },
  {
    title: "Mouse mode",
    rows: [
      ["Left stick", "Move cursor"],
      ["LT", "Hold for slow, precise movement"],
      ["Right stick", "Scroll"],
      ["A / RT", "Left click (hold to drag)"],
      ["B", "Right click"],
      ["Y", "Middle click"],
      ["X", "Esc"],
      ["L3", "Open the on-screen keyboard"],
      ["D-pad", "Arrow keys (unless switched off for the app with X)"],
      ["LB / RB", "Previous / next tab"],
      ["Back", "Browser back (on the desktop: Alt+Space, for PowerToys Run)"],
      ["Start", "Windows Start menu (on the desktop: Alt+Space, for PowerToys Run)"],
      ["R3", "Task view"],
    ],
  },
  {
    title: "On-screen keyboard",
    rows: [
      ["D-pad / Left stick", "Pick a key"],
      ["A", "Type the key"],
      ["X", "Backspace"],
      ["Y", "Space"],
      ["LB / RB", "Move the text caret"],
      ["LT", "Shift (one letter)"],
      ["RT", "Symbols"],
      ["Start", "Enter"],
      ["Back", "Tab"],
      ["B / L3", "Close the keyboard"],
      ["Right stick", "Move the mouse"],
    ],
  },
];

export const KEYBOARD_NOTE =
  "Keyboard / TV remote in the launcher: arrows move, Enter launches, Esc goes back, S opens the menu, X app options, Q / E or PageUp / PageDown switch category (or jump a page in menus), F11 fullscreen.";

const BUTTON_CLASS = { A: "btn-a", B: "btn-b", X: "btn-x", Y: "btn-y" };

function chip(name) {
  const k = document.createElement("kbd");
  k.textContent = name;
  if (BUTTON_CLASS[name]) k.className = BUTTON_CLASS[name];
  return k;
}

function buttons(spec) {
  const cell = document.createElement("td");
  cell.className = "controls-buttons";
  spec.split(" / ").forEach((alt, i) => {
    if (i) cell.append(" / ");
    alt.split("+").forEach((name, j) => {
      if (j) cell.append("+");
      cell.append(chip(name.trim()));
    });
  });
  return cell;
}

export function renderControls(container) {
  const sections = CONTROLS.map(({ title, rows, note }) => {
    const section = document.createElement("section");
    section.className = "controls-section";
    const h = document.createElement("h3");
    h.textContent = title;
    const table = document.createElement("table");
    const body = table.createTBody();
    for (const [spec, text] of rows) {
      const tr = body.insertRow();
      const desc = document.createElement("td");
      desc.textContent = text;
      tr.append(buttons(spec), desc);
    }
    section.append(h, table);
    if (note) {
      const p = document.createElement("p");
      p.className = "controls-note";
      p.textContent = note;
      section.append(p);
    }
    return section;
  });
  const footer = document.createElement("p");
  footer.className = "controls-note controls-footer";
  footer.textContent = KEYBOARD_NOTE;
  container.replaceChildren(...sections, footer);
}
