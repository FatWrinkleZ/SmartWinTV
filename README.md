# SmartWinTV

A 10-foot, controller-friendly app launcher for Windows, built with **Tauri 2**: a Rust backend and a plain HTML/CSS/JS frontend (no framework, bundled with Vite).

## Run it

```powershell
npm install        # first time only
npm run app        # dev mode: opens the launcher with hot reload for HTML/CSS/JS
npm run bundle     # release build + installer in src-tauri/target/release/bundle/nsis
```

The first `npm run app` compiles the Rust side, which takes a few minutes. Later runs are fast.

**UI-only iteration:** `npm run dev` and open http://localhost:1420 in any browser. The frontend detects that it is not inside Tauri and uses mock apps (see `src/api.js`), so you can restyle without the Rust side.

## Controls

| Action        | Keyboard / remote        | Gamepad        |
|---------------|--------------------------|----------------|
| Move          | Arrow keys               | D-pad / left stick |
| Launch/select | Enter, Space             | A              |
| Back / close  | Esc, Backspace           | B              |
| App options   | X or C                   | X              |
| System menu   | S                        | Y or Start     |
| Category row  | Up to focus the pills, Left / Right to pick, Down to return | same on D-pad |
| Jump category | Q / E, PageUp / PageDown | LB / RB        |
| Fullscreen    | F11                      |                |
| Mouse cursor  | mouse                    | Left stick (LT = precision), RT clicks |

The full list is also in the launcher: menu > Controls. It is generated from `src/controls.js`, so update that file when you change a mapping.

## One app at a time

After you launch an app, the launcher watches the first window that app brings to the front. While that window is open:

- launching a different app is refused (launching the same app switches to it)
- the home screen shows "<app> is open", and its tile gets an OPEN badge
- the menu gets **Switch to**, **Close** (asks the window to close) and **Stop tracking** (escape hatch if detection gets confused)

When the window closes, the launcher waits ~3 s (in case a launcher/splash hands off to the real game window, which is then tracked instead) and comes back to the front. If no window shows up within 45 s, tracking is dropped. Hiding to the tray counts as closed. The logic is in `src-tauri/src/desktop/session.rs`.

## Controller mouse and on-screen keyboard (windowed apps)

When the app in front is **not** the launcher and **not** fullscreen, the controller drives the mouse and keyboard. Fullscreen games are left alone so their own controller support works. Turn the feature off entirely in the launcher's menu ("Controller mouse"). "Mouse sensitivity" in the same menu sets the cursor speed from 1 to 9 (5 is the default; each step is about 1.4x the one below).

| Anywhere outside the launcher | |
|---|---|
| Tap `Back` + `Start` | Turn the controller mouse on/off for the current window (e.g. on for a fullscreen video, off for a windowed game) |
| Hold `Back` + `Start`, or `Guide` | Go back to the launcher, unless the app opted out (see below) |

**Per-app exceptions:** press `X` on an app's tile in the launcher to switch these off for that app:

- **Controller mouse:** never act as a mouse/keyboard while the app is open (for ES-DE, RetroArch, Steam Big Picture, ...)
- **Home shortcuts:** let the app use the Guide button and Back + Start itself

They're saved in config.json as `disableControllerMouse` / `disableGuideHome`, and apply to every window in front while that launched app is open, so emulators started by ES-DE are covered too.

| Mouse mode | |
|---|---|
| Left stick | Move cursor (hold `LT` for precision) |
| Right stick | Scroll |
| `A` / `RT` | Left click (hold to drag) |
| `B` | Right click |
| `Y` | Middle click |
| `X` | Esc |
| `L3` (click left stick) | Open on-screen keyboard |
| D-pad | Arrow keys |
| `LB` / `RB` | Previous / next tab |
| `Back` | Browser back (Alt+Left) |
| `Start` | Windows Start menu |
| `R3` | Task view (Win+Tab) |

| On-screen keyboard | |
|---|---|
| D-pad / left stick | Pick a key |
| `A` | Type the key |
| `X` | Backspace |
| `Y` | Space |
| `LB` / `RB` | Move the text caret |
| `LT` | Shift (for one letter) |
| `RT` | Symbols |
| `Start` | Enter |
| `Back` | Tab |
| `B` / `L3` | Close |
| Right stick | Move the mouse |

The Rust side lives in `src-tauri/src/desktop/`; the keyboard layout and look are in `src/overlay.js` and `src/overlay.css`. Speeds and deadzones are constants at the top of `desktop/mod.rs`.

Notes: if you also run JoyXOff/JoyToKey, close them to avoid double input. Typing into apps that run as administrator won't work unless the launcher also runs as administrator (a Windows restriction).

## Project layout

```
index.html            page structure
src/styles.css        the entire look; theme variables are at the top
src/main.js           UI state, rendering, menus
src/input.js          keyboard + gamepad mapped to actions (remap here)
src/api.js            calls into Rust, plus browser mocks
overlay.html          overlay window: on-screen keyboard + notifications
src/overlay.js/.css   keyboard layout, navigation and look
src-tauri/
  tauri.conf.json     window, security (CSP, asset protocol), bundling
  capabilities/       what the frontend may call
  src/config.rs       load/save config.json, import from the old TvLauncher
  src/launcher.rs     launching apps, sleep/restart/shutdown
  src/scanner.rs      Start Menu scan for installed apps
  src/desktop/        controller mouse + keyboard (XInput, SendInput, overlay window)
```

Config is stored at `%APPDATA%\com.smartwintv.app\config.json`. Each app has `name`, `path` (exe, .lnk, .url, folder, or a URI such as `steam://rungameid/570`), `icon` (cover image path or https URL; tiles are 2:3 portrait like SteamGridDB's 600x900 grids, set by `--tile-ratio` in `src/styles.css`), `category` and `args`.

`path`, `icon` and `args` can use Windows variables such as `%APPDATA%` or `%USERPROFILE%`, plus `%LAUNCHER%`, which is the launcher's own data folder. Put cover images in `%LAUNCHER%\AppIcons\` and reference them like this:

```json
"icon": "%LAUNCHER%\\AppIcons\\Plex.png"
```

Edit config.json while the launcher is closed, or it may overwrite your changes on its next save.

## Adding a backend feature

1. Write a `#[tauri::command]` function in a module under `src-tauri/src/`.
2. Add it to `generate_handler![...]` in `src-tauri/src/lib.rs`.
3. Call it from JS with `call("command_name", { arg })` from `src/api.js`, and add a mock there if you want browser mode to keep working.

## Ideas for next steps

- Extract exe icons in Rust and fetch cover art from SteamGridDB
- Sound effects for navigation
- Edit/rename apps and pick cover images from the UI
- Category manager, search, reordering
- Start with Windows (`tauri-plugin-autostart`) and a global hotkey to bring the launcher back to the front (`tauri-plugin-global-shortcut`)

## License

[MIT](LICENSE)
