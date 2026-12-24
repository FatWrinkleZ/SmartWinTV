//! Turning the TV on and off with infrared, through an ESP32 plugged into the
//! PC by USB. PC graphics cards have no HDMI-CEC, and this TV (Samsung
//! UN65MU6300) drops off the network in standby, so Wake-on-LAN can't reach it.
//!
//! The ESP32 firmware's protocol: 115200 8N1, DTR and RTS off (they reset the
//! board), one ASCII command per line ("ping", "on", "off", ...), and one reply
//! line per command starting with "SWTV " ("SWTV ok on", "SWTV error ...").
//! Other lines (boot text) are ignored; "SWTV ready 1" means the board just
//! reset, which opening the port can cause, so the command is sent again.
//!
//! Firmware 1.0.0 and later also drive several TV brands: "tvlist" names them,
//! "gettv" is the board's current one and "settv <brand>" changes it and saves
//! it in the board's flash, so the board (not config.json) is the source of
//! truth. "version" reports the firmware version; older firmware answers it
//! with "SWTV error unknown command". `firmware.rs` flashes newer firmware,
//! after `hold` has closed the port here.
//!
//! "on" is sent when the app starts, when the display turns back on (out of
//! sleep or the menu's fake Sleep) and when the Xbox button is pressed;
//! Samsung's discrete power-on code does nothing to a TV that is already on.
//! When the display turns off, "off" is sent once.
//!
//! What happens is written to `tv.log` next to config.json, since a release
//! build has no console.

use crate::config;
use serde::Serialize;
use serialport::{ClearBuffer, SerialPort, SerialPortType};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const BAUD: u32 = 115_200;
/// The reply comes ~0.35 s after a command (once the IR is sent).
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);
/// After opening the port, the board may still be printing boot text.
const SETTLE: Duration = Duration::from_millis(1200);
/// "ping" is tried this many times, this far apart, when connecting.
const PING_TRIES: u32 = 3;
const PING_GAP: Duration = Duration::from_millis(500);
/// How long a command waits for the TV thread (a full connect can take ~10 s).
const WORKER_WAIT: Duration = Duration::from_secs(25);
/// Display-off right after a Sleep from the menu would send a second "off".
const OFF_DEDUPE: Duration = Duration::from_secs(5);
/// tv.log starts over once it grows past this.
const LOG_LIMIT: u64 = 256 * 1024;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static WORKER: OnceLock<Sender<Msg>> = OnceLock::new();

/// Appends a line to tv.log (and the console in dev builds).
pub(crate) fn log(message: &str) {
    let line = format!("{} {message}", timestamp());
    eprintln!("{line}");
    let Some(path) = LOG_PATH.get() else { return };
    let fresh = std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_LIMIT);
    let file = std::fs::OpenOptions::new().create(true).append(!fresh).write(true).truncate(fresh).open(path);
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{line}");
    }
}

#[cfg(windows)]
fn timestamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

#[cfg(not(windows))]
fn timestamp() -> String {
    String::new()
}

enum Msg {
    Display(bool),
    On,
    Off,
    /// Switch to another COM port (None = no TV control) and connect to it.
    SetPort(Option<String>, Sender<TvStatus>),
    /// The port from a reloaded config: switched to only if it changed.
    UsePort(Option<String>),
    /// What the board reported; with `true`, asks it again.
    Status(bool, Sender<TvStatus>),
    /// Selects (and saves on the board) another TV brand.
    SetBrand(String, Sender<Result<TvStatus, String>>),
    /// Closes the port and sends nothing until `Release` (while flashing).
    Hold(Sender<Option<String>>),
    /// Reopens the port after `Hold` and connects again.
    Release(Sender<TvStatus>),
}

/// What the TV transmitter said when the launcher last connected to it.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TvStatus {
    /// The COM port; empty when there is no TV control.
    pub port: String,
    /// "none" (no port), "closed" (the port can't be opened), "silent" (open,
    /// but nothing answered "ping"), "ok", or "flashing" (firmware update).
    pub state: &'static str,
    pub problem: Option<String>,
    /// The firmware version; None from firmware too old to report it.
    pub version: Option<String>,
    /// The TV brands the firmware supports (empty on old firmware).
    pub brands: Vec<String>,
    /// The brand selected on the board.
    pub brand: Option<String>,
}

impl TvStatus {
    fn new(port: Option<&str>, state: &'static str, problem: Option<String>) -> Self {
        Self { port: port.unwrap_or_default().into(), state, problem, version: None, brands: Vec::new(), brand: None }
    }
}

fn post(msg: Msg) {
    if let Some(tx) = WORKER.get() {
        let _ = tx.send(msg);
    }
}

/// Starts the TV thread with the COM port saved in the config.
pub fn init(app: &AppHandle) {
    if let Ok(dir) = app.path().app_config_dir() {
        let _ = LOG_PATH.set(dir.join("tv.log"));
    }
    let port = config::read_config(app).ok().map(|c| c.settings.tv_port).filter(|p| !p.is_empty());
    let (tx, rx) = mpsc::channel();
    if WORKER.set(tx).is_err() {
        return;
    }
    thread::Builder::new()
        .name("tv".into())
        .spawn(move || {
            if let Some(p) = &port {
                log(&format!("TV transmitter on {p}"));
            }
            let mut worker = Worker { port, link: None, off_at: None, status: None, held: false };
            worker.send("on");
            for msg in rx {
                match msg {
                    Msg::Display(true) | Msg::On => worker.send("on"),
                    Msg::Display(false) => {
                        if worker.off_at.is_none_or(|t| t.elapsed() > OFF_DEDUPE) {
                            worker.send("off");
                        }
                    }
                    Msg::Off => worker.send("off"),
                    Msg::SetPort(port, reply) => {
                        let _ = reply.send(worker.set_port(port));
                    }
                    Msg::UsePort(port) => {
                        if port != worker.port {
                            let _ = worker.set_port(port);
                        }
                    }
                    Msg::Status(refresh, reply) => {
                        let _ = reply.send(worker.status(refresh));
                    }
                    Msg::SetBrand(brand, reply) => {
                        let _ = reply.send(worker.set_brand(&brand));
                    }
                    Msg::Hold(reply) => {
                        worker.link = None;
                        worker.held = true;
                        log("Port closed for a firmware update");
                        let _ = reply.send(worker.port.clone());
                    }
                    Msg::Release(reply) => {
                        worker.held = false;
                        worker.link = None;
                        let _ = reply.send(worker.status(true));
                    }
                }
            }
        })
        .expect("failed to start TV thread");
}

/// The display turned on or off (called by the screen-off idle watcher).
pub fn display_changed(on: bool) {
    post(Msg::Display(on));
}

/// Turns the TV on now (the Xbox button).
pub fn on() {
    post(Msg::On);
}

/// Uses this COM port ("" = none) if it differs from the current one, e.g.
/// after config.json was edited by hand and reloaded.
pub fn use_port(port: &str) {
    let port = Some(port.trim().to_string()).filter(|p| !p.is_empty());
    post(Msg::UsePort(port));
}

/// Turns the TV off now (Sleep from the menu).
pub fn off() {
    post(Msg::Off);
}

/// Sends a message with a reply channel to the TV thread and waits for it.
fn ask<T>(msg: impl FnOnce(Sender<T>) -> Msg) -> Result<T, String> {
    let tx = WORKER.get().ok_or("the TV thread isn't running")?;
    let (reply, rx) = mpsc::channel();
    tx.send(msg(reply)).map_err(|_| "the TV thread stopped")?;
    rx.recv_timeout(WORKER_WAIT).map_err(|_| "the TV thread didn't answer".to_string())
}

/// What the board reported (blocking); `refresh` connects to it again.
pub(crate) fn status_blocking(refresh: bool) -> Result<TvStatus, String> {
    ask(|r| Msg::Status(refresh, r))
}

/// Closes the COM port so esptool can use it, and stops sending commands.
/// Returns the port (None if there is no TV control). Blocking.
pub(crate) fn hold() -> Result<Option<String>, String> {
    ask(Msg::Hold)
}

/// Undoes `hold`: reopens the port and connects again. Blocking.
pub(crate) fn release() -> Result<TvStatus, String> {
    ask(Msg::Release)
}

struct Worker {
    port: Option<String>,
    link: Option<Link>,
    off_at: Option<Instant>,
    /// The result of the last connect, until the port changes.
    status: Option<TvStatus>,
    /// True while a firmware update has the port.
    held: bool,
}

impl Worker {
    fn send(&mut self, cmd: &str) {
        let Some(port) = self.port.clone() else { return };
        if self.held {
            log(&format!("\"{cmd}\" not sent: the firmware is being updated"));
            return;
        }
        if cmd == "off" {
            self.off_at = Some(Instant::now());
        }
        match self.request(&port, cmd) {
            Ok(_) => log(&format!("Sent \"{cmd}\" on {port}")),
            Err(e) => {
                log(&format!("\"{cmd}\" on {port} failed: {e}"));
                // Reopen next time (e.g. the board was unplugged and plugged back in).
                self.link = None;
            }
        }
    }

    fn request(&mut self, port: &str, cmd: &str) -> Result<String, String> {
        if self.link.is_none() {
            self.link = Some(Link::open(port)?);
        }
        self.link.as_mut().unwrap().request(cmd)
    }

    fn set_port(&mut self, port: Option<String>) -> TvStatus {
        self.link = None;
        self.status = None;
        self.port = port.clone();
        match &port {
            Some(p) => log(&format!("TV transmitter set to {p}")),
            None => log("TV control turned off"),
        }
        self.status(true)
    }

    /// The cached status, or a fresh one from `connect`.
    fn status(&mut self, refresh: bool) -> TvStatus {
        if self.held {
            return TvStatus::new(self.port.as_deref(), "flashing", Some("the firmware is being updated".into()));
        }
        if refresh || self.status.is_none() {
            let status = self.connect();
            self.status = Some(status);
        }
        self.status.clone().unwrap()
    }

    /// The connect sequence: open the port (Link::open waits for the board to
    /// settle), "ping" a few times, then "version", "tvlist" and "gettv".
    fn connect(&mut self) -> TvStatus {
        let Some(port) = self.port.clone() else {
            return TvStatus::new(None, "none", None);
        };
        self.link = None;
        let link = match Link::open(&port) {
            Ok(link) => self.link.insert(link),
            Err(e) => {
                log(&format!("{port}: {e}"));
                return TvStatus::new(Some(&port), "closed", Some(e));
            }
        };
        let mut pong = Err(String::new());
        for attempt in 0..PING_TRIES {
            if attempt > 0 {
                thread::sleep(PING_GAP);
            }
            pong = link.request("ping");
            if pong.as_deref().is_ok_and(|r| r.starts_with("SWTV pong")) {
                break;
            }
        }
        match pong {
            Ok(r) if r.starts_with("SWTV pong") => {}
            other => {
                let problem = match other {
                    Ok(r) => format!("unexpected reply \"{r}\""),
                    Err(e) => e,
                };
                log(&format!("{port} didn't answer ping: {problem}"));
                self.link = None;
                return TvStatus::new(Some(&port), "silent", Some(problem));
            }
        }

        let mut status = TvStatus::new(Some(&port), "ok", None);
        // Old firmware answers "SWTV error unknown command" and knows no brands.
        match link.request("version") {
            Ok(r) => status.version = reply_value(&r, "version").map(str::to_string),
            Err(e) => log(&format!("{port}: no firmware version ({e})")),
        }
        if status.version.is_some() {
            if let Ok(r) = link.request("tvlist") {
                status.brands = reply_value(&r, "tvs").unwrap_or_default().split_whitespace().map(str::to_string).collect();
            }
            if let Ok(r) = link.request("gettv") {
                status.brand = reply_value(&r, "tv").map(str::to_string);
            }
        }
        log(&format!(
            "{port} answered: firmware {}, TV {} (of {})",
            status.version.as_deref().unwrap_or("too old to report its version"),
            status.brand.as_deref().unwrap_or("-"),
            if status.brands.is_empty() { "-".to_string() } else { status.brands.join(" ") },
        ));
        status
    }

    fn set_brand(&mut self, brand: &str) -> Result<TvStatus, String> {
        if self.held {
            return Err("the firmware is being updated".into());
        }
        let port = self.port.clone().ok_or("there is no TV transmitter")?;
        let status = self.status(false);
        if status.state != "ok" {
            return Err(status.problem.unwrap_or_else(|| "the TV transmitter isn't answering".into()));
        }
        if !status.brands.iter().any(|b| b == brand) {
            return Err(format!("the transmitter's firmware doesn't support \"{brand}\""));
        }
        match self.request(&port, &format!("settv {brand}")) {
            Ok(_) => {
                log(&format!("TV brand set to {brand} on {port}"));
                let status = self.status.as_mut().unwrap();
                status.brand = Some(brand.to_string());
                Ok(status.clone())
            }
            Err(e) => {
                log(&format!("settv {brand} on {port} failed: {e}"));
                // Ask the board again next time: it is the source of truth.
                self.status = None;
                Err(friendly_error(&e))
            }
        }
    }
}

/// "SWTV tv samsung" with key "tv" → "samsung".
fn reply_value<'a>(reply: &'a str, key: &str) -> Option<&'a str> {
    let rest = reply.strip_prefix("SWTV ")?.strip_prefix(key)?;
    let value = rest.strip_prefix(' ')?.trim();
    (!value.is_empty()).then_some(value)
}

/// The board's "SWTV error ..." replies, in words.
fn friendly_error(e: &str) -> String {
    match e.strip_prefix("SWTV error ").map(str::trim) {
        Some("unknown tv") => "the transmitter doesn't know that TV brand".into(),
        Some("nvs") => "the transmitter couldn't save the brand".into(),
        Some("unsupported") => "that TV brand has no code for this".into(),
        Some(other) => format!("the transmitter said \"{other}\""),
        None => e.to_string(),
    }
}

struct Link {
    port: Box<dyn SerialPort>,
    buf: Vec<u8>,
}

impl Link {
    fn open(name: &str) -> Result<Self, String> {
        let mut port = serialport::new(name, BAUD)
            .timeout(Duration::from_millis(100))
            .dtr_on_open(false)
            .open()
            .map_err(|e| format!("couldn't open {name}: {e}"))?;
        // DTR and RTS are wired to reset / boot mode on ESP32 boards.
        let _ = port.write_data_terminal_ready(false);
        let _ = port.write_request_to_send(false);
        // Let a board that reset on open finish booting, then drop its boot text.
        thread::sleep(SETTLE);
        let _ = port.clear(ClearBuffer::Input);
        Ok(Self { port, buf: Vec::new() })
    }

    fn write_line(&mut self, cmd: &str) -> Result<(), String> {
        self.port.write_all(format!("{cmd}\n").as_bytes()).and_then(|_| self.port.flush()).map_err(|e| e.to_string())
    }

    /// Sends a command and returns its reply line, ignoring non-SWTV lines and
    /// re-sending once if the board turns out to have just reset.
    fn request(&mut self, cmd: &str) -> Result<String, String> {
        let _ = self.port.clear(ClearBuffer::Input);
        self.buf.clear();
        self.write_line(cmd)?;
        let mut deadline = Instant::now() + REPLY_TIMEOUT;
        let mut resent = false;
        loop {
            let Some(line) = self.read_line(deadline)? else {
                return Err("no reply from the IR transmitter".into());
            };
            let Some(body) = line.strip_prefix("SWTV ") else { continue };
            if body.starts_with("ready") {
                // The board reset (opening the port can do that) and lost the command.
                if !resent {
                    resent = true;
                    self.write_line(cmd)?;
                    deadline = Instant::now() + REPLY_TIMEOUT;
                }
                continue;
            }
            if body.starts_with("error") {
                return Err(line);
            }
            return Ok(line);
        }
    }

    /// The next complete line, or None at the deadline.
    fn read_line(&mut self, deadline: Instant) -> Result<Option<String>, String> {
        let mut chunk = [0u8; 256];
        loop {
            if let Some(end) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=end).collect();
                return Ok(Some(String::from_utf8_lossy(&line).trim().to_string()));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            match self.port.read(&mut chunk) {
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

#[derive(Serialize)]
pub struct PortInfo {
    name: String,
    description: String,
}

/// The PC's serial ports, for picking the ESP32's in TV Setup.
#[tauri::command]
pub fn list_com_ports() -> Vec<PortInfo> {
    let mut ports: Vec<PortInfo> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let description = match p.port_type {
                SerialPortType::UsbPort(usb) => usb.product.or(usb.manufacturer).unwrap_or_else(|| "USB serial device".into()),
                SerialPortType::BluetoothPort => "Bluetooth".into(),
                SerialPortType::PciPort => "Built-in serial port".into(),
                SerialPortType::Unknown => String::new(),
            };
            PortInfo { name: p.port_name, description }
        })
        .collect();
    // COM3 before COM10.
    ports.sort_by_key(|p| (p.name.len(), p.name.clone()));
    ports
}

/// Saves the IR transmitter's COM port (empty = no TV control) and connects
/// to it. Err only if saving failed; the status says whether the board answered.
#[tauri::command]
pub async fn set_tv_port(app: AppHandle, port: String) -> Result<TvStatus, String> {
    let port = Some(port.trim().to_string()).filter(|p| !p.is_empty());
    let mut cfg = config::read_config(&app)?;
    cfg.settings.tv_port = port.clone().unwrap_or_default();
    config::write_config(&app, &cfg)?;
    blocking(move || ask(|r| Msg::SetPort(port, r))).await
}

/// What the TV transmitter reported: firmware version, TV brands and the
/// selected one. `refresh` asks the board again instead of using the last answer.
#[tauri::command]
pub async fn tv_status(refresh: bool) -> Result<TvStatus, String> {
    blocking(move || status_blocking(refresh)).await
}

/// Selects a TV brand on the board, which saves it in its own flash.
#[tauri::command]
pub async fn set_tv_brand(brand: String) -> Result<TvStatus, String> {
    blocking(move || ask(|r| Msg::SetBrand(brand, r))?).await
}

/// Runs a blocking call to the TV thread off the async runtime.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_reply_values() {
        assert_eq!(reply_value("SWTV tv samsung", "tv"), Some("samsung"));
        assert_eq!(reply_value("SWTV tvs samsung lg sony", "tv"), None);
        assert_eq!(reply_value("SWTV tvs samsung lg sony", "tvs"), Some("samsung lg sony"));
        assert_eq!(reply_value("SWTV version 1.0.0", "version"), Some("1.0.0"));
        assert_eq!(reply_value("SWTV error unknown command", "version"), None);
        assert_eq!(friendly_error("SWTV error nvs"), "the transmitter couldn't save the brand");
    }
}
