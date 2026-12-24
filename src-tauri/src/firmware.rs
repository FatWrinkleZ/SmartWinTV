//! Firmware updates for the ESP32 TV transmitter, from the GitHub releases of
//! esp32-ir-tv-power-controller.
//!
//! "Check for updates" asks the board for its version (`tv::status_blocking`)
//! and compares it with the latest release's tag. A board that answers no
//! "version" (old firmware, other firmware or none at all) counts as older than
//! any release. Installing downloads the release's `swtv-firmware.json` and the
//! files it lists, checks their sizes, closes the launcher's own port handle
//! (`tv::hold`) and runs esptool to write each file at its offset. The parts
//! are flashed separately, never as one image at 0x0, so the NVS partition at
//! 0x9000, which holds the saved TV brand, is kept. esptool resets the board
//! when it's done; the launcher then reconnects (`tv::release`) and checks the
//! version again.
//!
//! esptool isn't bundled (it's ~14 MB, ten times the launcher): the first
//! update downloads Espressif's standalone build, pinned to one version and
//! checked against its SHA-256, and keeps only the esptool program in the
//! launcher's data folder.

use crate::tv;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const LATEST_RELEASE: &str = "https://api.github.com/repos/FatWrinkleZ/esp32-ir-tv-power-controller/releases/latest";
const MANIFEST: &str = "swtv-firmware.json";
const BAUD: &str = "460800";

const ESPTOOL_VERSION: &str = "5.7.0";
/// The esptool download for this system: (file name suffix, SHA-256).
fn esptool_archive() -> Result<(&'static str, &'static str), String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok(("windows-amd64.zip", "c97911246149141eab535b3a6dd5367cd3c16ba17098bce27ac6af780708c9e9")),
        ("linux", "x86_64") => Ok(("linux-amd64.tar.gz", "f35ac7ab299b1fcdcf2a583ef447705dcc2409c48ecf34178bb30587253b042b")),
        ("linux", "aarch64") => Ok(("linux-aarch64.tar.gz", "fdfca2b662987d76c0c22acee8ef0f07cb57e2e3a54d374cf17409bc14778e07")),
        ("linux", "arm") => Ok(("linux-armv7.tar.gz", "1028dc5b24040c3d9147d6a2f99b3a5a07f5108bd945c963f208a91decd04270")),
        (os, arch) => Err(format!("there is no esptool download for {os} on {arch}")),
    }
}
const ESPTOOL_EXE: &str = if cfg!(windows) { "esptool.exe" } else { "esptool" };

#[derive(Clone, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    chip: String,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    offset: String,
    file: String,
    size: u64,
}

/// The result of "Check for updates" for the transmitter.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirmwareCheck {
    /// The board's version; None if it didn't report one.
    installed: Option<String>,
    latest: String,
    /// True if `latest` should be flashed.
    available: bool,
    port: String,
}

/// The release found by the last check that had something to install.
static PENDING: Mutex<Option<Release>> = Mutex::new(None);
static FLASHING: AtomicBool = AtomicBool::new(false);

/// "1.2.0" or "v1.2.0" → (1, 2, 0). Anything else (a dev build such as
/// "0.0.0-dev+b8d38e4", a git hash) is None: older than any release.
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim();
    let v = v.strip_prefix('v').unwrap_or(v);
    let mut parts = v.split('.').map(|p| (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok()).flatten());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn needs_update(installed: Option<&str>, latest: (u64, u64, u64)) -> bool {
    installed.and_then(parse_version).is_none_or(|v| v < latest)
}

fn client() -> Result<reqwest::Client, String> {
    // reqwest uses rustls here without a built-in crypto provider; install
    // ring, exactly as tauri-plugin-updater does for its own requests.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::Client::builder()
        .user_agent(concat!("SmartWinTV/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

async fn get(client: &reqwest::Client, url: &str) -> Result<reqwest::Response, String> {
    client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| e.to_string())
}

async fn latest_release(client: &reqwest::Client) -> Result<Release, String> {
    let bytes = get(client, LATEST_RELEASE).await?.bytes().await.map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("unexpected answer from GitHub: {e}"))
}

/// Part of "Check for updates": asks the board for its version and GitHub for
/// the latest firmware. Err if the transmitter's port can't be opened.
#[tauri::command]
pub async fn check_firmware() -> Result<Option<FirmwareCheck>, String> {
    if FLASHING.load(Ordering::SeqCst) {
        return Err("The TV transmitter is being updated".into());
    }
    let status = tauri::async_runtime::spawn_blocking(|| tv::status_blocking(true)).await.map_err(|e| e.to_string())??;
    match status.state {
        "none" => return Ok(None),
        "closed" => {
            return Err(format!("Couldn't reach the TV transmitter on {}: {}", status.port, status.problem.unwrap_or_default()));
        }
        _ => {}
    }
    let release = latest_release(&client()?).await.map_err(|e| format!("Couldn't check for transmitter firmware: {e}"))?;
    let latest = parse_version(&release.tag_name).ok_or_else(|| format!("The latest firmware release has an odd tag \"{}\"", release.tag_name))?;
    // "silent" (nothing answered) and firmware without "version" both have no version.
    let available = needs_update(status.version.as_deref(), latest);
    let check = FirmwareCheck {
        installed: status.version,
        latest: release.tag_name.trim_start_matches('v').to_string(),
        available,
        port: status.port,
    };
    *PENDING.lock().unwrap() = available.then_some(release);
    Ok(Some(check))
}

/// Progress for the page, as one line of text ("firmware-progress" events).
fn progress(app: &AppHandle, message: impl Into<String>) {
    let _ = app.emit_to("main", "firmware-progress", message.into());
}

/// Flashes the release found by `check_firmware`. Returns the board's status
/// afterwards, whose version is the new one.
#[tauri::command]
pub async fn install_firmware(app: AppHandle) -> Result<tv::TvStatus, String> {
    let release = PENDING.lock().unwrap().clone().ok_or("There is no firmware update to install")?;
    if FLASHING.swap(true, Ordering::SeqCst) {
        return Err("The TV transmitter is already being updated".into());
    }
    let result = install(&app, &release).await;
    FLASHING.store(false, Ordering::SeqCst);
    if result.is_ok() {
        *PENDING.lock().unwrap() = None;
    }
    result
}

async fn install(app: &AppHandle, release: &Release) -> Result<tv::TvStatus, String> {
    let client = client()?;
    let dir = std::env::temp_dir().join(format!("swtv-firmware-{}", release.tag_name.trim_start_matches('v')));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make a temporary folder: {e}"))?;

    progress(app, "Downloading the firmware…");
    let manifest_url = asset_url(release, MANIFEST)?;
    let bytes = get(&client, manifest_url).await?.bytes().await.map_err(|e| e.to_string())?;
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| format!("{MANIFEST} is unreadable: {e}"))?;
    check_manifest(&manifest)?;
    let mut files = Vec::new();
    for part in &manifest.parts {
        let data = get(&client, asset_url(release, &part.file)?).await?.bytes().await.map_err(|e| e.to_string())?;
        if data.len() as u64 != part.size {
            return Err(format!("{} downloaded as {} bytes instead of {}; try again", part.file, data.len(), part.size));
        }
        let path = dir.join(&part.file);
        std::fs::write(&path, &data).map_err(|e| format!("Couldn't save {}: {e}", part.file))?;
        files.push((part.offset.clone(), path));
    }

    let esptool = ensure_esptool(app, &client).await?;

    let app2 = app.clone();
    let chip = manifest.chip.clone();
    let total = manifest.parts.len();
    tauri::async_runtime::spawn_blocking(move || {
        // The launcher's own handle must be closed: esptool needs the port to
        // itself, and toggles DTR / RTS to put the board in its bootloader.
        // From here on, `release` must run whatever happens.
        let flashed = match tv::hold()? {
            Some(port) => {
                tv::log(&format!("Flashing firmware on {port}"));
                flash(&app2, &esptool, &chip, &port, &files, total)
            }
            None => Err("Pick the transmitter's port in Configure TV first".to_string()),
        };
        if flashed.is_ok() {
            progress(&app2, "Restarting the transmitter…");
            // esptool resets the board; give it a moment to boot.
            std::thread::sleep(Duration::from_secs(1));
        }
        let status = tv::release();
        flashed?;
        status
    })
    .await
    .map_err(|e| e.to_string())?
    .and_then(|status| {
        if status.version.as_deref() == Some(manifest.version.as_str()) {
            tv::log(&format!("Firmware updated to {}", manifest.version));
            Ok(status)
        } else {
            Err(format!(
                "Flashed, but the transmitter now reports {} instead of {}",
                status.version.as_deref().unwrap_or("no version"),
                manifest.version
            ))
        }
    })
}

fn asset_url<'a>(release: &'a Release, name: &str) -> Result<&'a str, String> {
    release
        .assets
        .iter()
        .find(|a| a.name == name)
        .map(|a| a.browser_download_url.as_str())
        .ok_or_else(|| format!("The firmware release has no {name}"))
}

/// The manifest comes from the network: only plain file names, hex offsets
/// and a chip name go on esptool's command line.
fn check_manifest(m: &Manifest) -> Result<(), String> {
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) && !s.starts_with('.');
    if !plain(&m.chip) {
        return Err(format!("{MANIFEST} names an odd chip \"{}\"", m.chip));
    }
    if m.parts.is_empty() {
        return Err(format!("{MANIFEST} lists no files"));
    }
    for p in &m.parts {
        let hex = p.offset.strip_prefix("0x").is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()));
        if !plain(&p.file) || !hex {
            return Err(format!("{MANIFEST} has an odd entry \"{}\" at \"{}\"", p.file, p.offset));
        }
        // Flashing at 0x0 would mean a merged image, which erases the saved TV brand.
        if u64::from_str_radix(&p.offset[2..], 16).unwrap_or(0) == 0 {
            return Err(format!("{MANIFEST} flashes {} at 0x0, which would erase the saved TV brand", p.file));
        }
    }
    Ok(())
}

/// esptool, downloaded once into the launcher's data folder.
async fn ensure_esptool(app: &AppHandle, client: &reqwest::Client) -> Result<PathBuf, String> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("esptool").join(ESPTOOL_VERSION);
    let exe = dir.join(ESPTOOL_EXE);
    if exe.is_file() {
        return Ok(exe);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    let (suffix, sha256) = esptool_archive()?;
    let url = format!("https://github.com/espressif/esptool/releases/download/v{ESPTOOL_VERSION}/esptool-v{ESPTOOL_VERSION}-{suffix}");
    let archive = dir.join(format!("download-{suffix}"));

    let mut response = get(client, &url).await.map_err(|e| format!("Couldn't download esptool: {e}"))?;
    let total = response.content_length();
    let mut file = std::fs::File::create(&archive).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let (mut done, mut shown) = (0u64, u64::MAX);
    while let Some(chunk) = response.chunk().await.map_err(|e| format!("Couldn't download esptool: {e}"))? {
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        hash.update(&chunk);
        done += chunk.len() as u64;
        if let Some(total) = total.filter(|t| *t > 0) {
            let percent = done * 100 / total;
            if percent / 5 != shown / 5 {
                shown = percent;
                progress(app, format!("Downloading esptool (first update only)… {percent}%"));
            }
        }
    }
    drop(file);
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if digest != sha256 {
        let _ = std::fs::remove_file(&archive);
        return Err("The esptool download didn't match its checksum; try again".into());
    }

    progress(app, "Unpacking esptool…");
    let (from, to) = (archive.clone(), exe.clone());
    let unpacked = tauri::async_runtime::spawn_blocking(move || extract_esptool(&from, &to)).await.map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&archive);
    unpacked?;
    Ok(exe)
}

/// Copies the esptool program out of the downloaded archive, via a temporary
/// name so an interrupted copy isn't mistaken for a finished one.
fn extract_esptool(archive: &Path, exe: &Path) -> Result<(), String> {
    let partial = exe.with_extension("partial");
    let mut out = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
    let found = copy_esptool(archive, &mut out).map_err(|e| format!("Couldn't unpack esptool: {e}"))?;
    drop(out);
    if !found {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("{ESPTOOL_EXE} isn't in the esptool download"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&partial, exe).map_err(|e| e.to_string())
}

/// Windows: a zip with esptool-windows-amd64/esptool.exe in it.
#[cfg(windows)]
fn copy_esptool(archive: &Path, out: &mut std::fs::File) -> Result<bool, String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if entry.name().is_ok_and(|n| n.rsplit('/').next() == Some(ESPTOOL_EXE)) {
            std::io::copy(&mut entry, out).map_err(|e| e.to_string())?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Linux: a .tar.gz with esptool-linux-<arch>/esptool in it.
#[cfg(not(windows))]
fn copy_esptool(archive: &Path, out: &mut std::fs::File) -> Result<bool, String> {
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(archive).map_err(|e| e.to_string())?);
    let mut tar = tar::Archive::new(gz);
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let is_esptool = entry.path().is_ok_and(|p| p.file_name().is_some_and(|n| n == ESPTOOL_EXE));
        if is_esptool && entry.header().entry_type().is_file() {
            std::io::copy(&mut entry, out).map_err(|e| e.to_string())?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn esptool_command(exe: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// esptool v5 spells its commands with dashes ("write-flash"), v4 with underscores.
fn write_flash_command(exe: &Path) -> &'static str {
    let output = esptool_command(exe).arg("version").output();
    let text = output.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    // "esptool v5.7.0" (v5) or "esptool.py v4.8.1" (v4).
    let major = text.split_whitespace().find_map(|w| w.strip_prefix('v')).and_then(|v| v.split('.').next()?.parse::<u32>().ok());
    if major.is_some_and(|m| m < 5) {
        "write_flash"
    } else {
        "write-flash"
    }
}

/// Runs esptool, passing its progress lines on to the page.
fn flash(app: &AppHandle, exe: &Path, chip: &str, port: &str, files: &[(String, PathBuf)], total: usize) -> Result<(), String> {
    let mut cmd = esptool_command(exe);
    cmd.args(["--chip", chip, "--port", port, "--baud", BAUD, write_flash_command(exe)]);
    for (offset, path) in files {
        cmd.arg(offset).arg(path);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start esptool: {e}"))?;
    progress(app, "Connecting to the transmitter…");

    // stderr on its own thread, so neither pipe can fill up and stall esptool.
    let stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::BufReader::new(stderr).read_to_string(&mut text);
        text
    });

    // The last lines that weren't progress, for the error message.
    let mut last = Vec::<String>::new();
    let (mut part, mut shown) = (0usize, String::new());
    let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut raw = Vec::new();
    // A progress line ends in \r when esptool redraws it in place.
    while reader.read_until(b'\n', &mut raw).map_err(|e| e.to_string())? > 0 {
        for line in String::from_utf8_lossy(&raw).split('\r') {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let percent = percent_in(line);
            if percent.is_none() {
                tv::log(&format!("esptool: {line}"));
                last.push(line.to_string());
                if last.len() > 5 {
                    last.remove(0);
                }
            }
            // "Compressed 206624 bytes to 113425..." starts each file.
            if line.starts_with("Compressed ") {
                part = (part + 1).min(total);
            }
            let message = match percent {
                Some(p) => format!("Flashing the transmitter: part {}/{total}, {p}%", part.max(1)),
                None if line.starts_with("Connecting") => "Connecting to the transmitter…".into(),
                None => continue,
            };
            if message != shown {
                progress(app, &message);
                shown = message;
            }
        }
        raw.clear();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let errors = errors.join().unwrap_or_default();
    for line in errors.lines().filter(|l| !l.trim().is_empty()) {
        tv::log(&format!("esptool: {}", line.trim()));
    }
    if status.success() {
        return Ok(());
    }
    // esptool's own summary: "ERROR: A fatal error occurred: Failed to connect to ESP32: ..."
    let lines: Vec<&str> = errors.lines().chain(last.iter().map(String::as_str)).map(str::trim).filter(|l| !l.is_empty()).collect();
    let reason = lines
        .iter()
        .find_map(|l| l.split_once("fatal error occurred:").map(|(_, why)| why.trim()))
        .or_else(|| lines.iter().rev().find(|l| l.contains("rror") || l.contains("Failed")).copied())
        .or_else(|| lines.last().copied())
        .unwrap_or("esptool stopped")
        .trim_end_matches('.')
        .to_string();
    if reason.contains("Could not open") {
        return Err(format!("{reason}. Close any other program using the port and try again"));
    }
    Err(format!("{reason}. Hold the board's BOOT button while you choose Update again"))
}

/// The percentage in an esptool progress line: "Writing at 0x00010000 [==>  ] 34.5% ..."
/// (v5) or "Writing at 0x00010000... (34 %)" (v4).
fn percent_in(line: &str) -> Option<u32> {
    let end = line.find('%')?;
    let before = line[..end].trim_end();
    let start = before.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map_or(0, |i| i + 1);
    before[start..].parse::<f32>().ok().map(|p| p.round().clamp(0.0, 100.0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert_eq!(parse_version("v1.2.0"), Some((1, 2, 0)));
        assert_eq!(parse_version("1.10.3"), Some((1, 10, 3)));
        assert_eq!(parse_version("0.0.0-dev+b8d38e4"), None);
        assert_eq!(parse_version("b8d38e4"), None);
        assert_eq!(parse_version("1.2"), None);
        assert!(needs_update(None, (1, 0, 0)));
        assert!(needs_update(Some("0.0.0-dev+b8d38e4"), (1, 0, 0)));
        assert!(needs_update(Some("1.0.0"), (1, 2, 0)));
        assert!(!needs_update(Some("1.2.0"), (1, 2, 0)));
        assert!(!needs_update(Some("1.3.0"), (1, 2, 0)));
    }

    #[test]
    fn reads_progress() {
        assert_eq!(percent_in("Writing at 0x00010000 [=====>    ] 34.5% 81920/206624 bytes..."), Some(35));
        assert_eq!(percent_in("Writing at 0x00010000... (34 %)"), Some(34));
        assert_eq!(percent_in("Wrote 206624 bytes"), None);
    }

    #[test]
    fn rejects_odd_manifests() {
        let part = |offset: &str, file: &str| Part { offset: offset.into(), file: file.into(), size: 1 };
        let manifest = |parts| Manifest { version: "1.0.0".into(), chip: "esp32".into(), parts };
        assert!(check_manifest(&manifest(vec![part("0x1000", "bootloader.bin"), part("0x10000", "swtv_ir.bin")])).is_ok());
        assert!(check_manifest(&manifest(vec![part("0x0", "merged.bin")])).is_err());
        assert!(check_manifest(&manifest(vec![part("0x1000", "../evil.bin")])).is_err());
        assert!(check_manifest(&manifest(vec![part("4096", "a.bin")])).is_err());
    }
}
