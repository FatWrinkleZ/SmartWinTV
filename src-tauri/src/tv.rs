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
    /// Switch to another COM port (None = no TV control) and test it.
    SetPort(Option<String>, Sender<Result<(), String>>),
    /// The port from a reloaded config: switched to only if it changed.
    UsePort(Option<String>),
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
            let mut worker = Worker { port, link: None, off_at: None };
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

struct Worker {
    port: Option<String>,
    link: Option<Link>,
    off_at: Option<Instant>,
}

impl Worker {
    fn send(&mut self, cmd: &str) {
        let Some(port) = self.port.clone() else { return };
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

    fn set_port(&mut self, port: Option<String>) -> Result<(), String> {
        self.link = None;
        self.port = port.clone();
        let Some(port) = port else {
            log("TV control turned off");
            return Ok(());
        };
        log(&format!("TV transmitter set to {port}"));
        let result = self.request(&port, "ping").and_then(|reply| {
            if reply.starts_with("SWTV pong") {
                Ok(())
            } else {
                Err(format!("unexpected reply \"{reply}\""))
            }
        });
        match &result {
            Ok(()) => log(&format!("{port} answered ping")),
            Err(e) => {
                log(&format!("{port} didn't answer ping: {e}"));
                self.link = None;
            }
        }
        result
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

/// Saves the IR transmitter's COM port (empty = no TV control) and tests it.
/// Err only if saving failed; Ok(Some(problem)) if saved but the board didn't answer.
#[tauri::command]
pub async fn set_tv_port(app: AppHandle, port: String) -> Result<Option<String>, String> {
    let port = Some(port.trim().to_string()).filter(|p| !p.is_empty());
    let mut cfg = config::read_config(&app)?;
    cfg.settings.tv_port = port.clone().unwrap_or_default();
    config::write_config(&app, &cfg)?;

    let (tx, rx) = mpsc::channel();
    post(Msg::SetPort(port, tx));
    tauri::async_runtime::spawn_blocking(move || match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e),
        Err(_) => Some("the TV thread didn't answer".into()),
    })
    .await
    .map_err(|e| e.to_string())
}
