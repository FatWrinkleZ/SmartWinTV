<div align="center">

# SmartWinTV

**Turn a Windows PC into a living-room console.**

A 10-foot, controller-first app launcher for Windows, with a built-in controller mouse and on-screen keyboard so you never have to reach for a keyboard and mouse again.

Built with **Tauri 2** · Rust backend · plain HTML/CSS/JS frontend

<img src="screenshots/Home.png" alt="SmartWinTV home screen" width="900" />

</div>

---

## Features

### A home screen made for the couch

Your apps sit in one row of big cover tiles, grouped into categories (**All**, **Games**, **Media**, **Programs**, **Other**). The focused app's name and category are shown large across the screen, with the clock in the corner and button hints along the bottom. Everything works with a gamepad, a TV remote or a keyboard.

- **D-pad** to move, **A** to launch, **LB / RB** to switch category
- **Scan for installed apps** finds programs in your Start Menu, so there's no config file to write
- **Add an app from a file** browses from your user folder for one program or shortcut (.exe, .lnk, .url, .bat, .cmd) the scan didn't find
- **Reload config** re-reads config.json after you edit it by hand, without restarting the launcher. A file with a mistake is reported with its line and column instead of being loaded
- **One app at a time:** the launcher keeps track of what you opened, shows an *OPEN* badge on it, and comes back to the front by itself when you close it

### Make it yours

<p align="center">
  <img src="screenshots/ChangeIcon.png" alt="App options menu with Change icon" width="900" />
</p>

Press **X** on any tile to open its options:

- **Set icon / Change icon** opens a file browser inside the launcher, built for the controller, starting in `%LAUNCHER%\AppIcons`. Browse anywhere on the PC, see a preview of each image, and pick a cover with **A**. Portrait 600×900 art (like SteamGridDB's grids) fits the tiles best.
- **Set hero image** works the same way, starting in `%LAUNCHER%\HeroImages`, and shows the image full screen behind the home screen while that app is focused. Wide 16:9 art fits best.
- **Move to…** puts the app in another category
- **App settings** opens a pop-up of on/off switches for that app: the controller mouse and home shortcuts (for apps with their own controller support, such as ES-DE or RetroArch), and keeping the screen on (for music apps)
- **Remove from launcher**

### A built-in keyboard for every app

<p align="center">
  <img src="screenshots/CustomKeyboard.png" alt="On-screen keyboard typing a search in Plex" width="900" />
</p>

Click the left stick (**L3**) in any windowed app to bring up the on-screen keyboard, and type straight into whatever has focus: a search box, a browser address bar, a chat. Every button has a job, shown along the bottom of the keyboard:

**A** type · **X** backspace · **Y** space · **LB / RB** move the caret · **LT** shift · **RT** symbols · **Start** enter

### Your whole PC, from the gamepad

<table>
<tr>
<td width="340"><img src="screenshots/GamepadAsMouse.png" alt="System menu with controller mouse settings" width="320" /></td>
<td>

Outside the launcher, the controller becomes a **mouse and keyboard** for windowed apps. The left stick moves the cursor, the right stick scrolls, and **A**, **B** and **Y** are left, right and middle click. Fullscreen games are left alone, so their own controller support keeps working.

Press **Y / Start** (or **S** on a keyboard) to open the system menu:

- **PC volume** on a slider, in 10% steps
- **Global settings**, a pop-up with:
  - **Fullscreen** and **Show clock** on or off
  - **Controller mouse** on or off, and its **cursor sensitivity** from 1 to 9
  - **UI sounds** on or off (the sounds are in `public/sounds/`; replace the files to change them)
  - **Text size**: Small, Medium or Large text in the menus and pop-ups (the home screen keeps its size)
- **Configure TV**: pick the COM port of an [ESP32 infrared transmitter](https://github.com/FatWrinkleZ/esp32-ir-tv-power-controller) plugged in by USB, and your TV's brand (Samsung, LG or Sony), and the launcher turns the TV on when the screen wakes or you press the Xbox button, and off when the screen turns off, so no HDMI-CEC adapter is needed
- **Sleep** turns the screen and TV off but keeps the PC awake, so any controller button wakes everything; **Restart** and **Shut down** work as usual
- **Controls**, a full button reference inside the launcher

Press the **Xbox button** on the launcher's home screen to minimise it and use the desktop with the controller. Press it again on the desktop, or in any app, for a quick menu: **Go home**, **Close** the app (not on the desktop), go back, change the **PC volume** (◀ ▶), or **Sleep**. Holding **Back + Start** goes straight home.

</td>
</tr>
</table>

---

## Get started

```powershell
npm install        # first time only
npm run app        # dev mode: opens the launcher with hot reload for HTML/CSS/JS
npm run bundle     # release build + installer in src-tauri/target/release/bundle/nsis
```

The first `npm run app` compiles the Rust side, which takes a few minutes. Later runs are fast.

**UI-only iteration:** `npm run dev` and open http://localhost:1420 in any browser. The frontend detects that it is not inside Tauri and uses mock apps (see `src/api.js`), so you can restyle without the Rust side.

### Linux (early)

The launcher also builds and runs on Linux, with the same `npm` commands (`npm run bundle` writes `.deb`, `.rpm` and `.AppImage` packages). First install Tauri's [Linux dependencies](https://v2.tauri.app/start/prerequisites/#linux) plus `libudev-dev` for the TV transmitter's serial port.

What works: the home screen and menus, **Scan for installed apps** (it reads the `.desktop` entries of your applications menu, including Flatpak and Snap apps), **Add an app from a file** (starting in your home folder; programs marked executable, scripts, AppImages and `.desktop` entries), the file browser for icons and hero images, launching apps, and updates.

Not on Linux yet: the controller mouse and on-screen keyboard, the Xbox button menu, screen-off handling with TV on/off, PC volume, and Shut down / Restart. To use the TV transmitter, add yourself to the `dialout` group (`sudo usermod -aG dialout $USER`, then log in again).

## Controls

| Action        | Keyboard / remote        | Gamepad        |
|---------------|--------------------------|----------------|
| Move          | Arrow keys               | D-pad / left stick |
| Launch/select | Enter, Space             | A              |
| Back / close  | Esc, Backspace           | B              |
| App options   | X or C                   | X              |
| System menu   | S                        | Y or Start (Guide on the home screen minimises the launcher) |
| Category row  | Up to focus the pills, Left / Right to pick, Down to return | same on D-pad |
| Jump category (a page, in menus) | Q / E, PageUp / PageDown | LB / RB |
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
| `Guide` (Xbox button) | Open the Guide menu over the app or the desktop: Go home / Close the app / Back to it / PC volume / Sleep (D-pad + `A`, ◀ ▶ on the volume, `B` or `Guide` to dismiss), unless the app opted out (see below; the desktop always has it) |
| Hold `Back` + `Start` | Go straight back to the launcher, unless the app opted out |

**Per-app settings:** press `X` on an app's tile in the launcher, then **App settings**, to change these for that app:

- **Controller mouse:** never act as a mouse/keyboard while the app is open (for ES-DE, RetroArch, Steam Big Picture, ...)
- **Home shortcuts:** let the app use the Guide button and Back + Start itself
- **D-pad as arrow keys:** stop the D-pad from pressing arrow keys, for apps that already read the controller's D-pad (otherwise each press arrives twice, e.g. in the Angel Studios app)
- **Cursor always active** (switch *on*): keep the controller mouse on in the app's windows, fullscreen ones too, so you never have to tap Back + Start for it (for a fullscreen browser, YouTube or a media player). A tap of Back + Start still turns it off for the current window
- **No sleep when inactive** (switch *on*): keep the screen, and so the TV, on while the app is open, even if it's in the background and nobody touches the controller (for Spotify or other music, which stops when the TV turns off). **Sleep** in the menu still turns everything off

They're saved in config.json as `disableControllerMouse` / `disableGuideHome` / `cursorAlwaysActive` / `disableDpadArrows` / `noSleepWhenInactive`, and apply to every window in front while that launched app is open, so emulators started by ES-DE are covered too.

| Mouse mode | |
|---|---|
| Left stick | Move cursor (hold `LT` for precision) |
| Right stick | Scroll |
| `A` / `RT` | Left click (hold to drag) |
| `B` | Right click |
| `Y` | Middle click |
| `X` | Esc |
| `L3` (click left stick) | Open on-screen keyboard |
| D-pad | Arrow keys (unless switched off for the app) |
| `LB` / `RB` | Previous / next tab |
| `Back` | Browser back (Alt+Left). On the desktop: Alt+Space, which opens [PowerToys Run](https://learn.microsoft.com/windows/powertoys/run) if it's installed |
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

## TV power control

PC graphics cards don't support HDMI-CEC, so the launcher turns the TV on and off with an ESP32 infrared transmitter instead: **[esp32-ir-tv-power-controller](https://github.com/FatWrinkleZ/esp32-ir-tv-power-controller)**. Plug it into the PC by USB, then in **Menu → Configure TV** pick its COM port under **Port** and your TV under **TV brand** (left / right to change it). The brand list comes from the transmitter's firmware, and the brand is saved on the transmitter itself.

**Check for updates** also checks the transmitter's firmware against the [latest firmware release](https://github.com/FatWrinkleZ/esp32-ir-tv-power-controller/releases). If it's newer, or the board reports no version (older, other or no firmware), **Update TV transmitter to x.y.z** appears below the launcher's own update. That flashes the board over USB in about a minute, and the TV brand saved on it is kept. The first firmware update downloads Espressif's esptool (about 65 MB) into the launcher's data folder. If flashing fails, hold the board's **BOOT** button while you choose the update again.

## Updates

The launcher checks GitHub for a newer release 30 seconds after it starts, then every 12 hours; **Check for updates** at the top of the menu checks right away. When there is one, a toast says so and that first item becomes **Update to x.y.z**. Choosing it downloads the installer, checks its signature, and restarts the launcher on the new version.

To publish a release:

1. One time only: run `npx tauri signer generate -w "$env:USERPROFILE\.tauri\smartwintv.key"` in PowerShell, then paste the public key it prints into `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`. Add the private key file's contents and its password as the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (Settings → Secrets and variables → Actions). Keep the key and password safe: without them, installed copies can't update anymore.
2. Bump `version` in `src-tauri/Cargo.toml` (the only place the version is set) in your PR.
3. Merge it into master. The **Release** workflow sees a version with no release yet, builds and signs the installer, and creates a draft release `v<version>` with the setup exe, its `.sig` and `latest.json` (about 10 minutes; watch it in the **Actions** tab). Merges that don't change the version build nothing.
4. Write the release notes on the draft and press **Publish**, which also creates the tag. Launchers see the update from then on.

To release without GitHub Actions, build locally with the key in `TAURI_SIGNING_PRIVATE_KEY` (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`), run `npm run bundle` then `npm run latest-json -- "What changed"`, and upload the three files from `src-tauri/target/release/bundle/nsis/` to a release tagged `v<version>`.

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
  src/launcher.rs     launching apps, sleep (screen + TV off)/restart/shutdown
  src/tv.rs           TV on/off and brand through the ESP32 IR transmitter (COM port), tv.log
  src/firmware.rs     transmitter firmware updates from GitHub (flashed with esptool)
  src/volume.rs       PC master volume (Core Audio)
  src/updater.rs      update checks + install from GitHub Releases
  src/scanner.rs      Start Menu scan for installed apps
  src/files.rs        folder listing for the icon file browser
  src/desktop/        controller mouse + keyboard (XInput, SendInput, overlay window);
                      idle.rs: screen-off detection, low-power polling, wake on input
```

Config is stored at `%APPDATA%\com.smartwintv.app\config.json`. Each app has `name`, `path` (exe, .lnk, .url, folder, or a URI such as `steam://rungameid/570`), `icon` (cover image path or https URL; tiles are 2:3 portrait like SteamGridDB's 600x900 grids, set by `--tile-ratio` in `src/styles.css`), `hero` (optional full-screen background shown sharp behind the home screen while the app is focused; without one, the icon is shown blurred), `category` and `args`.

`path`, `icon` and `args` can use Windows variables such as `%APPDATA%` or `%USERPROFILE%`, plus `%LAUNCHER%`, which is the launcher's own data folder. The easiest way to set `icon` and `hero` is **Set icon** / **Set hero image** in an app's options (see above). Those pickers open in `%LAUNCHER%\AppIcons\` and `%LAUNCHER%\HeroImages\`, which the launcher creates on startup, and save images from there as `%LAUNCHER%\...` paths. To write it by hand, reference them like this:

```json
"icon": "%LAUNCHER%\\AppIcons\\Plex.png"
```

Edit config.json while the launcher is closed, or it may overwrite your changes on its next save.

## Adding a backend feature

1. Write a `#[tauri::command]` function in a module under `src-tauri/src/`.
2. Add it to `generate_handler![...]` in `src-tauri/src/lib.rs`.
3. Call it from JS with `call("command_name", { arg })` from `src/api.js`, and add a mock there if you want browser mode to keep working.

## License

[MIT](LICENSE)
