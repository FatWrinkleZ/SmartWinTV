// Writes latest.json for the updater from the last `npm run bundle`.
// Upload it to the GitHub release together with the setup exe and its .sig.
//
//   npm run latest-json -- "Release notes here"
//
// The release's tag must be v<version> (e.g. v0.1.4), matching Cargo.toml.
import { readFileSync, writeFileSync } from "node:fs";

const REPO = "FatWrinkleZ/SmartWinTV";
const root = new URL("../", import.meta.url);

const cargo = readFileSync(new URL("src-tauri/Cargo.toml", root), "utf8");
const version = cargo.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
if (!version) throw new Error("No version in src-tauri/Cargo.toml");

const nsis = new URL("src-tauri/target/release/bundle/nsis/", root);
const exe = `SmartWinTV_${version}_x64-setup.exe`;
let signature;
try {
  signature = readFileSync(new URL(`${exe}.sig`, nsis), "utf8").trim();
} catch {
  throw new Error(`No ${exe}.sig: run \`npm run bundle\` with TAURI_SIGNING_PRIVATE_KEY set first`);
}

const latest = {
  version,
  notes: process.argv[2] ?? "",
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": {
      signature,
      url: `https://github.com/${REPO}/releases/download/v${version}/${exe}`,
    },
  },
};
const out = new URL("latest.json", nsis);
writeFileSync(out, JSON.stringify(latest, null, 2) + "\n");
console.log(`Wrote ${decodeURIComponent(out.pathname.slice(1))}`);
console.log(`Upload to the v${version} release: ${exe}, ${exe}.sig, latest.json`);
