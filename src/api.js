// Thin wrapper over Tauri's invoke(). When the page is opened in a plain
// browser (`npm run dev` + http://localhost:1420) it falls back to mock data,
// so you can iterate on HTML/CSS without rebuilding the Rust side.
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";

export const isTauri = "__TAURI_INTERNALS__" in window;
/** Running on Linux (WebKitGTK) rather than Windows (WebView2). */
export const isLinux = /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);

const MOCK_KEY = "mock-config";
const mockApps = [
  ["Steam", "Games"], ["Cyber Racer", "Games"], ["Star Forge", "Games"], ["Pixel Quest", "Games"],
  ["Netflix", "Media"], ["YouTube", "Media"], ["Plex", "Media"], ["Spotify", "Media"],
  ["Firefox", "Programs"], ["File Explorer", "Programs"], ["Discord", "Other"],
].map(([name, category]) => ({ name, category, path: `C:\\Mock\\${name}.exe`, icon: "", args: "" }));

// A transmitter with brand-aware firmware on any port but "".
let mockTvPort = null;
function mockTv(port) {
  mockTvPort = port;
  return port
    ? { port, state: "ok", problem: null, version: "1.0.0", brands: ["samsung", "lg", "sony"], brand: localStorage.getItem("mock-tv-brand") ?? "samsung" }
    : { port: "", state: "none", problem: null, version: null, brands: [], brand: null };
}

const mock = {
  get_config: () =>
    JSON.parse(localStorage.getItem(MOCK_KEY) || "null") ?? {
      apps: mockApps,
      categories: ["Games", "Media", "Programs", "Other"],
      settings: { showClock: true, fullscreen: true, wallpaper: "", controllerMouse: true, mouseSpeed: 5, tvPort: "", uiSounds: true, textSize: "small" },
    },
  save_config: ({ config }) => localStorage.setItem(MOCK_KEY, JSON.stringify(config)),
  reload_config: () => mock.get_config(),
  import_tvlauncher_config: () => { throw "Import only works inside the Tauri app"; },
  scan_programs: () =>
    ["Blender", "GIMP", "OBS Studio", "VLC media player", "Visual Studio Code"].map((name) => ({
      name, path: `C:\\ProgramData\\Start Menu\\${name}.lnk`,
    })),
  media_dir: ({ kind }) => `C:\\Mock\\Pictures\\${kind === "heroes" ? "HeroImages" : "AppIcons"}`,
  list_dir: ({ path }) =>
    path
      ? {
          path,
          parent: path.includes("\\Pictures\\") ? "C:\\Mock\\Pictures" : "",
          entries: path.endsWith("Covers")
            ? []
            : [
                { name: "Covers", path: `${path}\\Covers`, isDir: true },
                { name: "missing.png", path: `${path}\\missing.png`, isDir: false },
              ],
        }
      : { path: "", parent: null, entries: [{ name: "Pictures", path: "C:\\Mock\\Pictures", isDir: true }] },
  launch_app: ({ path }) => console.info("[mock] launch", path),
  power_action: ({ action }) => console.info("[mock] power", action),
  set_controller_mouse: ({ enabled }) => console.info("[mock] controller mouse", enabled),
  set_mouse_speed: ({ level }) => console.info("[mock] mouse speed", level),
  get_update: () => null,
  check_update: () => new Promise((done) => setTimeout(() => done(null), 800)),
  install_update: () => { throw "Updates only work inside the Tauri app"; },
  get_volume: () => Number(localStorage.getItem("mock-volume") ?? 40),
  set_volume: ({ percent }) => localStorage.setItem("mock-volume", percent),
  list_com_ports: () => [
    { name: "COM3", description: "Silicon Labs CP210x USB to UART Bridge" },
    { name: "COM4", description: "Bluetooth" },
  ],
  set_tv_port: ({ port }) => (console.info("[mock] TV port", port), mockTv(port)),
  tv_status: () => new Promise((done) => setTimeout(() => done(mockTv(mockTvPort ?? mock.get_config().settings.tvPort)), 600)),
  set_tv_brand: ({ brand }) => (localStorage.setItem("mock-tv-brand", brand), mockTv(mockTvPort ?? "COM3")),
  check_firmware: () =>
    new Promise((done) => setTimeout(() => done({ installed: "0.0.0-dev+b8d38e4", latest: "1.0.0", available: true, port: "COM3" }), 800)),
  install_firmware: () => { throw "Firmware updates only work inside the Tauri app"; },
  get_session: () => null,
  session_focus: () => {},
  session_close: () => {},
  session_forget: () => {},
};

export async function call(cmd, args = {}) {
  if (isTauri) return invoke(cmd, args);
  return mock[cmd](args);
}

/** This launcher's version, from Cargo.toml. */
export async function appVersion() {
  return isTauri ? getVersion() : "dev";
}

/** Subscribes to an event sent from Rust (no-op in browser mode). */
export function onEvent(name, handler) {
  if (isTauri) listen(name, (e) => handler(e.payload));
}

let pathVars = {};

/** Loads %VAR% values from Rust so config paths like %LAUNCHER%\AppIcons\x.png work. */
export async function loadPathVars() {
  if (isTauri) pathVars = await invoke("get_path_vars");
}

export function expandVars(path) {
  return path.replace(/%([^%]+)%/g, (whole, name) => pathVars[name.toUpperCase()] ?? whole);
}

/** Turns a local file path into a URL the webview can load. */
export function fileSrc(path) {
  if (!path) return "";
  path = expandVars(path);
  if (/^(https?:|data:|blob:)/i.test(path)) return path;
  return isTauri ? convertFileSrc(path) : path;
}
