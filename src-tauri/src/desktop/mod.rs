//! Desktop mode: drives the mouse, keyboard and an on-screen keyboard with a
//! controller while a windowed app is in front (similar to JoyXOff).
//!
//! A background thread polls XInput, which works no matter which window has
//! focus. Mouse mode switches on by itself when the foreground window is not
//! the launcher and not fullscreen (fullscreen games keep native controller
//! input). Tap Back+Start to flip that choice for the current window; hold
//! Back+Start to jump back to the launcher, or press Guide for a small menu
//! (go home / close the app / back to it / PC volume / sleep). Apps can opt out of
//! the controller mouse and of the home shortcuts (see `config::Exceptions`);
//! the exceptions apply to every window in front while that launched app is open.

mod idle;
pub use idle::fake_sleep;
pub mod session;
mod sim;
mod win;
mod xinput;

use sim::Button;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use crate::config::Exceptions;
use xinput::{Gamepad, XInput};

static ENABLED: AtomicBool = AtomicBool::new(true);
/// Cursor sensitivity, 1..=9 (5 = default). See `cursor_speed`.
static SPEED_LEVEL: AtomicU8 = AtomicU8::new(DEFAULT_SPEED_LEVEL);

const TICK: Duration = Duration::from_millis(8);
/// Polling while the display is off: few CPU wake-ups, still an instant-feeling wake.
const IDLE_TICK: Duration = Duration::from_millis(100);
const FOREGROUND_EVERY: Duration = Duration::from_millis(150);
const RESCAN_EVERY: Duration = Duration::from_secs(1);
/// Searching empty XInput slots is slow, so do it rarely while the display is off.
const RESCAN_IDLE: Duration = Duration::from_secs(5);
const HOME_HOLD: Duration = Duration::from_millis(800);
const REPEAT_DELAY: Duration = Duration::from_millis(400);
const REPEAT_RATE: Duration = Duration::from_millis(70);
const TOAST_FOR: Duration = Duration::from_millis(2200);
/// Longest wait, after the Guide menu closes, for the buttons to be released
/// before the app gets the focus back.
const FOCUS_BACK_WAIT: Duration = Duration::from_millis(1500);

const TRIGGER_THRESHOLD: u8 = 40;
const LEFT_DEADZONE: f32 = 0.24;
const RIGHT_DEADZONE: f32 = 0.27;
const CURSOR_SPEED: f32 = 500.0;  // px/s at full tilt on a 1080p-tall screen, level 5
pub const DEFAULT_SPEED_LEVEL: u8 = 5;
pub const MAX_SPEED_LEVEL: u8 = 9;
const PRECISION: f32 = 0.3;       // speed factor while LT is held
const SCROLL_SPEED: f32 = 2400.0; // wheel units/s (120 = one notch)

// The 16 real buttons fit in the low bits; triggers and the left stick used
// as a d-pad get virtual bits so they share the same edge/repeat handling.
const fn b(button: u16) -> u32 {
    button as u32
}
const LT: u32 = 1 << 16;
const RT: u32 = 1 << 17;
const LS_UP: u32 = 1 << 18;
const LS_DOWN: u32 = 1 << 19;
const LS_LEFT: u32 = 1 << 20;
const LS_RIGHT: u32 = 1 << 21;
const COMBO: u32 = b(xinput::BACK) | b(xinput::START);

const UP: u32 = b(xinput::DPAD_UP);
const DOWN: u32 = b(xinput::DPAD_DOWN);
const LEFT: u32 = b(xinput::DPAD_LEFT);
const RIGHT: u32 = b(xinput::DPAD_RIGHT);

// Slots in `Desktop::repeat`.
const R_UP: usize = 0;
const R_DOWN: usize = 1;
const R_LEFT: usize = 2;
const R_RIGHT: usize = 3;
const R_BACKSPACE: usize = 4;
const R_CARET_LEFT: usize = 5;
const R_CARET_RIGHT: usize = 6;
const R_SPACE: usize = 7;

/// Normalised stick vector with a radial deadzone and a response curve.
fn stick(x: i16, y: i16, deadzone: f32) -> (f32, f32) {
    let (fx, fy) = (x as f32 / 32767.0, y as f32 / 32767.0);
    let mag = fx.hypot(fy);
    if mag < deadzone {
        return (0.0, 0.0);
    }
    let scaled = ((mag.min(1.0) - deadzone) / (1.0 - deadzone)).powf(2.2);
    (fx / mag * scaled, fy / mag * scaled)
}

/// Any button, trigger or stick is in use (ignoring stick drift and resting triggers).
fn engaged(pad: &Gamepad) -> bool {
    button_bits(pad) != 0
        || stick(pad.lx, pad.ly, LEFT_DEADZONE) != (0.0, 0.0)
        || stick(pad.rx, pad.ry, RIGHT_DEADZONE) != (0.0, 0.0)
}

fn button_bits(pad: &Gamepad) -> u32 {
    let mut bits = pad.buttons as u32;
    if pad.left_trigger > TRIGGER_THRESHOLD {
        bits |= LT;
    }
    if pad.right_trigger > TRIGGER_THRESHOLD {
        bits |= RT;
    }
    let (x, y) = (pad.lx as f32 / 32767.0, pad.ly as f32 / 32767.0);
    if x.hypot(y) > 0.6 {
        bits |= if x.abs() > y.abs() {
            if x > 0.0 { LS_RIGHT } else { LS_LEFT }
        } else if y > 0.0 {
            LS_UP
        } else {
            LS_DOWN
        };
    }
    bits
}

/// What a row of the Guide menu does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GuideItem {
    Home,
    Close,
    Resume,
    /// The PC volume; left / right change it.
    Volume,
    /// Screen and TV off, like Sleep in the launcher menu.
    Sleep,
}

/// The Guide menu shown on the overlay over another app.
struct GuideMenu {
    items: Vec<(GuideItem, String)>,
    idx: usize,
}

struct Desktop {
    app: AppHandle,
    /// Buttons ignored until released, so the press that closed the Guide menu
    /// doesn't also click in the app underneath.
    swallow: u32,
    guide_menu: Option<GuideMenu>,
    /// The app window the Guide menu took the focus from, so the app stops
    /// reading the controller meanwhile (Chromium / Electron apps such as
    /// VacuumTube, and many games, only read it while focused).
    guide_return: Option<isize>,
    /// After the menu closes: give the focus back to this window once every
    /// button is released (or at the deadline), so the press that closed the
    /// menu doesn't reach the app as a fresh press.
    restore_focus: Option<(isize, Instant)>,
    overlay: Option<isize>,
    prev: u32,
    combo_start: Option<Instant>,
    combo_fired: bool,
    /// Back and Start were pressed together, so neither counts as a tap.
    combo_seen: bool,
    fg: win::Foreground,
    fg_checked: Instant,
    /// The user flipped the automatic on/off choice for the current window.
    manual: bool,
    /// Exceptions of the app the launcher started, while it is open.
    exceptions: Option<(String, Exceptions)>,
    active: bool,
    osk: bool,
    overlay_shown: bool,
    toast_until: Option<Instant>,
    mouse_down: [bool; 3],
    move_acc: (f32, f32),
    scroll_acc: (f32, f32),
    repeat: [Option<Instant>; 8],
}

impl Desktop {
    fn new(app: AppHandle, overlay: Option<isize>) -> Self {
        let now = Instant::now();
        Self {
            app,
            swallow: 0,
            guide_menu: None,
            guide_return: None,
            restore_focus: None,
            overlay,
            prev: 0,
            combo_start: None,
            combo_fired: false,
            combo_seen: false,
            fg: win::Foreground::default(),
            fg_checked: now - FOREGROUND_EVERY,
            manual: false,
            exceptions: None,
            active: false,
            osk: false,
            overlay_shown: false,
            toast_until: None,
            mouse_down: [false; 3],
            move_acc: (0.0, 0.0),
            scroll_acc: (0.0, 0.0),
            repeat: [None; 8],
        }
    }

    fn tick(&mut self, pad: &Gamepad, now: Instant, dt: f32) {
        let raw = button_bits(pad);
        self.swallow &= raw;
        let cur = raw & !self.swallow;
        let pressed = cur & !self.prev;
        let released = !cur & self.prev;

        // While the Guide menu holds the focus the overlay is in front; keep
        // treating the app underneath as the foreground window.
        let holding_focus = self.guide_menu.is_some() || self.restore_focus.is_some();
        if !holding_focus && now - self.fg_checked >= FOREGROUND_EVERY {
            self.fg_checked = now;
            let fg = win::foreground().unwrap_or_else(win::Foreground::desktop);
            if fg.hwnd != self.fg.hwnd {
                self.manual = false;
            }
            self.fg = fg;
            self.exceptions = session::exceptions();
        }

        if let Some((h, deadline)) = self.restore_focus {
            if raw != 0 && now < deadline {
                self.release_all();
                self.finish_tick(cur, now);
                return;
            }
            self.restore_focus = None;
            if win::window_alive(h) {
                win::force_foreground(h);
            }
            self.fg_checked = now - FOREGROUND_EVERY; // re-read it next tick
        }

        self.handle_combos(cur, pressed, now);

        if self.guide_menu.is_some() {
            // The menu takes the controller; nothing reaches the app underneath.
            self.release_all();
            self.guide_menu_tick(cur, pressed, now);
            self.finish_tick(cur, now);
            return;
        }

        let want = ENABLED.load(Ordering::Relaxed)
            && !self.fg.ours
            && !self.exc().no_controller_mouse
            && self.auto_on() != self.manual;
        if want != self.active {
            self.set_active(want);
        }

        if self.active {
            if self.osk {
                self.keyboard_tick(pad, cur, pressed, released, now, dt);
            } else {
                self.mouse_tick(pad, cur, pressed, released, now, dt);
            }
        } else if self.fg.ours && ENABLED.load(Ordering::Relaxed) {
            self.launcher_tick(pad, cur, dt);
        } else {
            self.release_all();
        }

        self.finish_tick(cur, now);
    }

    fn finish_tick(&mut self, cur: u32, now: Instant) {
        if cur & COMBO == 0 {
            self.combo_seen = false;
            self.combo_fired = false;
        }
        self.update_overlay(now);
        self.prev = cur;
    }

    // ------------------------------------------------------------ global combos

    /// Exceptions in effect right now (none when the launcher itself is in front).
    fn exc(&self) -> Exceptions {
        match &self.exceptions {
            Some((_, e)) if !self.fg.ours => *e,
            _ => Exceptions::default(),
        }
    }

    /// Whether the controller mouse is on for the current window before any
    /// Back + Start tap: off for fullscreen windows (games keep their own
    /// controller support), unless the app asked for the cursor always on.
    fn auto_on(&self) -> bool {
        self.exc().always_mouse || !self.fg.fullscreen
    }

    fn exception_app(&self) -> &str {
        self.exceptions.as_ref().map_or("this app", |(name, _)| name.as_str())
    }

    fn handle_combos(&mut self, cur: u32, pressed: u32, now: Instant) {
        // Apps can opt out of the home shortcuts (e.g. ES-DE / RetroArch); the
        // desktop always has them, even with such an app open in the background.
        let home_allowed = !self.fg.ours && (self.fg.shell || !self.exc().no_guide_home);
        if pressed & b(xinput::GUIDE) != 0 {
            // The Xbox button also turns the TV on, e.g. after the remote turned it off.
            crate::tv::on();
            if self.fg.ours {
                // In the launcher, Guide opens its side menu (like Start).
                let _ = self.app.emit_to("main", "guide", ());
            } else if self.guide_menu.is_some() {
                self.close_guide_menu(cur);
            } else if home_allowed {
                self.open_guide_menu();
            }
        }

        // Back + Start: hold to go home, tap to flip the controller mouse.
        if cur & COMBO == COMBO {
            let start = *self.combo_start.get_or_insert(now);
            self.combo_seen = true;
            if !self.combo_fired && home_allowed && now - start >= HOME_HOLD {
                self.combo_fired = true;
                self.go_home();
            }
        } else if let Some(start) = self.combo_start.take() {
            if !self.combo_fired && now - start < HOME_HOLD {
                self.toggle_manual(now);
            }
        }
    }

    fn tapped(&self, released: u32, button: u16) -> bool {
        released & b(button) != 0 && !self.combo_seen
    }

    fn toggle_manual(&mut self, now: Instant) {
        if self.fg.ours {
            return;
        }
        if !ENABLED.load(Ordering::Relaxed) {
            return self.toast("Controller mouse is turned off in the launcher menu", now);
        }
        if self.exc().no_controller_mouse {
            let msg = format!("Controller mouse is off for {} (change it with X on its tile)", self.exception_app());
            return self.toast(&msg, now);
        }
        self.manual = !self.manual;
        let on = self.auto_on() != self.manual;
        self.toast(if on { "Controller mouse on" } else { "Controller mouse off" }, now);
    }

    // ------------------------------------------------------------ Guide menu

    fn open_guide_menu(&mut self) {
        self.release_all();
        self.set_osk(false);
        let session = session::current().filter(|s| s.running);
        let mut items = vec![(GuideItem::Home, "Go home".to_string())];
        if self.fg.shell {
            // On the desktop (e.g. after the Xbox button minimised the launcher)
            // there's no window to close.
            items.push((GuideItem::Resume, "Back to the desktop".to_string()));
        } else {
            let (close_label, resume_label) = match &session {
                Some(s) => (format!("Close {}", s.name), format!("Back to {}", s.name)),
                None => ("Close this window".to_string(), "Back to the app".to_string()),
            };
            items.push((GuideItem::Close, close_label));
            items.push((GuideItem::Resume, resume_label));
        }
        if let Ok(v) = crate::volume::get() {
            items.push((GuideItem::Volume, volume_label(v)));
        }
        items.push((GuideItem::Sleep, "Sleep (screen and TV off)".to_string()));
        self.guide_menu = Some(GuideMenu { items, idx: 0 });
        self.repeat = [None; 8];
        self.emit_guide_menu();
        // Take the focus from the app, so it stops reading the controller.
        if let Some(overlay) = self.overlay.filter(|_| !self.fg.shell && self.fg.hwnd != 0) {
            win::show_overlay(overlay, self.fg.hwnd);
            self.overlay_shown = true;
            if win::force_foreground(overlay) {
                self.guide_return = Some(self.fg.hwnd);
            }
        }
    }

    /// Hides the menu; buttons held right now are ignored until released.
    fn close_guide_menu(&mut self, held: u32) {
        self.guide_menu = None;
        if let Some(h) = self.guide_return.take() {
            self.restore_focus = Some((h, Instant::now() + FOCUS_BACK_WAIT));
        }
        self.swallow |= held;
        self.repeat = [None; 8];
        let _ = self.app.emit_to("overlay", "guide-menu", serde_json::Value::Null);
    }

    fn emit_guide_menu(&self) {
        let Some(menu) = &self.guide_menu else { return };
        let items: Vec<serde_json::Value> = menu
            .items
            .iter()
            .map(|(item, label)| match item {
                GuideItem::Volume => serde_json::json!({
                    "label": label,
                    "slider": { "value": crate::volume::get().unwrap_or(0) / crate::volume::STEP, "max": 100 / crate::volume::STEP },
                }),
                _ => serde_json::json!({ "label": label }),
            })
            .collect();
        let _ = self.app.emit_to("overlay", "guide-menu", serde_json::json!({ "items": items, "idx": menu.idx }));
    }

    fn guide_menu_tick(&mut self, cur: u32, pressed: u32, now: Instant) {
        let n = self.guide_menu.as_ref().map_or(0, |m| m.items.len());
        let mut moved = false;
        if self.repeat_fire(R_UP, cur & (UP | LS_UP) != 0, now) {
            if let Some(m) = &mut self.guide_menu {
                m.idx = (m.idx + n - 1) % n;
            }
            moved = true;
        }
        if self.repeat_fire(R_DOWN, cur & (DOWN | LS_DOWN) != 0, now) {
            if let Some(m) = &mut self.guide_menu {
                m.idx = (m.idx + 1) % n;
            }
            moved = true;
        }
        let on_volume = self.guide_menu.as_ref().is_some_and(|m| m.items[m.idx].0 == GuideItem::Volume);
        let left = self.repeat_fire(R_LEFT, on_volume && cur & (LEFT | LS_LEFT) != 0, now);
        let right = self.repeat_fire(R_RIGHT, on_volume && cur & (RIGHT | LS_RIGHT) != 0, now);
        if left != right {
            if let Ok(v) = crate::volume::nudge(if right { 1 } else { -1 }) {
                if let Some(m) = &mut self.guide_menu {
                    m.items[m.idx].1 = volume_label(v);
                }
            }
            moved = true;
        }
        if moved {
            self.emit_guide_menu();
        }

        if pressed & b(xinput::B) != 0 {
            return self.close_guide_menu(cur);
        }
        if pressed & b(xinput::A) == 0 {
            return;
        }
        let Some(item) = self.guide_menu.as_ref().map(|m| m.items[m.idx].0) else { return };
        if item == GuideItem::Volume {
            return; // A does nothing on the slider; the menu stays open
        }
        if item == GuideItem::Home {
            self.guide_return = None; // the launcher takes the focus instead
        }
        self.close_guide_menu(cur);
        match item {
            GuideItem::Home => self.go_home(),
            GuideItem::Close => {
                let closed = session::current().is_some_and(|s| s.running) && session::close();
                if !closed {
                    win::close_window(self.fg.hwnd);
                }
                self.toast("Closing…", now);
            }
            GuideItem::Sleep => {
                crate::tv::off();
                fake_sleep();
            }
            GuideItem::Resume | GuideItem::Volume => {}
        }
    }

    fn go_home(&mut self) {
        self.release_all();
        self.set_osk(false);
        self.manual = false;
        if let Some(w) = self.app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }

    fn set_active(&mut self, on: bool) {
        self.active = on;
        self.repeat = [None; 8];
        if !on {
            self.release_all();
            self.set_osk(false);
        }
    }

    // ------------------------------------------------------------ launcher

    /// Inside the launcher the web page handles buttons and the D-pad itself;
    /// we only add a stick-driven cursor (LT = precision, RT = click).
    fn launcher_tick(&mut self, pad: &Gamepad, cur: u32, dt: f32) {
        let precision = if cur & LT != 0 { PRECISION } else { 1.0 };
        self.move_cursor(pad.lx, pad.ly, LEFT_DEADZONE, precision, dt);
        self.set_mouse(Button::Left, cur & RT != 0);
    }

    // ------------------------------------------------------------ mouse mode

    fn mouse_tick(&mut self, pad: &Gamepad, cur: u32, pressed: u32, released: u32, now: Instant, dt: f32) {
        let precision = if cur & LT != 0 { PRECISION } else { 1.0 };
        self.move_cursor(pad.lx, pad.ly, LEFT_DEADZONE, precision, dt);

        let (sx, sy) = stick(pad.rx, pad.ry, RIGHT_DEADZONE);
        self.scroll_acc.0 += sx * SCROLL_SPEED * dt;
        self.scroll_acc.1 += sy * SCROLL_SPEED * dt;
        let (h, v) = (self.scroll_acc.0.trunc(), self.scroll_acc.1.trunc());
        self.scroll_acc.0 -= h;
        self.scroll_acc.1 -= v;
        sim::wheel(v as i32, h as i32);

        self.set_mouse(Button::Left, cur & (b(xinput::A) | RT) != 0);
        self.set_mouse(Button::Right, cur & b(xinput::B) != 0);
        self.set_mouse(Button::Middle, cur & b(xinput::Y) != 0);

        if pressed & b(xinput::X) != 0 {
            sim::tap(VK_ESCAPE);
        }
        if pressed & b(xinput::L_THUMB) != 0 {
            self.release_all();
            self.set_osk(true);
        }
        if pressed & b(xinput::LB) != 0 {
            sim::chord(&[VK_CONTROL, VK_SHIFT], VK_TAB);
        }
        if pressed & b(xinput::RB) != 0 {
            sim::chord(&[VK_CONTROL], VK_TAB);
        }
        if pressed & b(xinput::R_THUMB) != 0 {
            sim::chord(&[VK_LWIN], VK_TAB);
        }
        if self.tapped(released, xinput::BACK) {
            if self.fg.shell {
                // On the desktop: Alt+Space, PowerToys Run's shortcut.
                sim::chord(&[VK_MENU], VK_SPACE);
            } else {
                sim::chord(&[VK_MENU], VK_LEFT); // back, in browsers and Explorer
            }
        }
        if self.tapped(released, xinput::START) {
            if self.fg.shell {
                // On the desktop, PowerToys Run rather than the Start menu.
                sim::chord(&[VK_MENU], VK_SPACE);
            } else {
                sim::tap(VK_LWIN);
            }
        }

        // Apps with their own D-pad handling would get each press twice.
        if !self.exc().no_dpad_arrows {
            for (slot, mask, vk) in [(R_UP, UP, VK_UP), (R_DOWN, DOWN, VK_DOWN), (R_LEFT, LEFT, VK_LEFT), (R_RIGHT, RIGHT, VK_RIGHT)] {
                if self.repeat_fire(slot, cur & mask != 0, now) {
                    sim::tap(vk);
                }
            }
        }
    }

    fn move_cursor(&mut self, x: i16, y: i16, deadzone: f32, factor: f32, dt: f32) {
        let (vx, vy) = stick(x, y, deadzone);
        let scale = (self.fg.monitor_height as f32 / 1080.0).max(0.5);
        let speed = cursor_speed() * scale * factor * dt;
        self.move_acc.0 += vx * speed;
        self.move_acc.1 -= vy * speed; // stick up = screen up
        let (dx, dy) = (self.move_acc.0.trunc(), self.move_acc.1.trunc());
        self.move_acc.0 -= dx;
        self.move_acc.1 -= dy;
        sim::move_by(dx as i32, dy as i32);
    }

    fn set_mouse(&mut self, button: Button, down: bool) {
        let i = button as usize;
        if self.mouse_down[i] != down {
            self.mouse_down[i] = down;
            sim::button(button, down);
        }
    }

    fn release_all(&mut self) {
        for button in [Button::Left, Button::Right, Button::Middle] {
            self.set_mouse(button, false);
        }
    }

    // ------------------------------------------------------------ on-screen keyboard

    fn keyboard_tick(&mut self, pad: &Gamepad, cur: u32, pressed: u32, released: u32, now: Instant, dt: f32) {
        // Right stick still moves the cursor, e.g. to click into another text field later.
        self.move_cursor(pad.rx, pad.ry, RIGHT_DEADZONE, 1.0, dt);

        for (slot, mask, action) in [
            (R_UP, UP | LS_UP, "up"),
            (R_DOWN, DOWN | LS_DOWN, "down"),
            (R_LEFT, LEFT | LS_LEFT, "left"),
            (R_RIGHT, RIGHT | LS_RIGHT, "right"),
        ] {
            if self.repeat_fire(slot, cur & mask != 0, now) {
                self.emit_key_action(action);
            }
        }
        if pressed & b(xinput::A) != 0 {
            self.emit_key_action("press");
        }
        // Xbox-style: X backspace, Y space, LB/RB caret, LT shift, RT symbols.
        if pressed & LT != 0 {
            self.emit_key_action("shift");
        }
        if pressed & RT != 0 {
            self.emit_key_action("symbols");
        }
        if self.repeat_fire(R_SPACE, cur & b(xinput::Y) != 0, now) {
            sim::tap(VK_SPACE);
            self.emit_key_action("flash:Space");
        }
        if self.repeat_fire(R_BACKSPACE, cur & b(xinput::X) != 0, now) {
            sim::tap(VK_BACK);
            self.emit_key_action("flash:Backspace");
        }
        if self.repeat_fire(R_CARET_LEFT, cur & b(xinput::LB) != 0, now) {
            sim::tap(VK_LEFT);
            self.emit_key_action("flash:Left");
        }
        if self.repeat_fire(R_CARET_RIGHT, cur & b(xinput::RB) != 0, now) {
            sim::tap(VK_RIGHT);
            self.emit_key_action("flash:Right");
        }
        if self.tapped(released, xinput::START) {
            sim::tap(VK_RETURN);
            self.emit_key_action("flash:Enter");
        }
        if self.tapped(released, xinput::BACK) {
            sim::tap(VK_TAB);
        }
        if pressed & (b(xinput::L_THUMB) | b(xinput::B)) != 0 {
            self.set_osk(false);
        }
    }

    fn emit_key_action(&self, action: &str) {
        let _ = self.app.emit_to("overlay", "osk-action", action);
    }

    fn set_osk(&mut self, visible: bool) {
        if self.osk != visible {
            self.osk = visible;
            self.repeat = [None; 8];
            let _ = self.app.emit_to("overlay", "osk-show", visible);
        }
    }

    // ------------------------------------------------------------ overlay + helpers

    fn toast(&mut self, message: &str, now: Instant) {
        self.toast_until = Some(now + TOAST_FOR);
        let ms = TOAST_FOR.as_millis() as u64;
        let _ = self.app.emit_to("overlay", "hud", serde_json::json!({ "message": message, "ms": ms }));
    }

    fn update_overlay(&mut self, now: Instant) {
        let needed = self.osk || self.guide_menu.is_some() || self.restore_focus.is_some() || self.toast_until.is_some_and(|t| now < t);
        if needed == self.overlay_shown {
            return;
        }
        self.overlay_shown = needed;
        if let Some(overlay) = self.overlay {
            if needed {
                win::show_overlay(overlay, self.fg.hwnd);
            } else {
                win::hide_overlay(overlay);
            }
        }
    }

    /// True on the first press, then repeatedly while held.
    fn repeat_fire(&mut self, slot: usize, down: bool, now: Instant) -> bool {
        match (down, self.repeat[slot]) {
            (false, _) => {
                self.repeat[slot] = None;
                false
            }
            (true, None) => {
                self.repeat[slot] = Some(now + REPEAT_DELAY);
                true
            }
            (true, Some(next)) if now >= next => {
                self.repeat[slot] = Some(now + REPEAT_RATE);
                true
            }
            _ => false,
        }
    }
}

fn volume_label(percent: u8) -> String {
    if percent == 0 { "Volume: Muted".into() } else { format!("Volume: {percent}%") }
}

/// Each level is x1.41 the one below: level 1 = 1/4 of level 5, level 9 = 4x.
fn cursor_speed() -> f32 {
    let level = SPEED_LEVEL.load(Ordering::Relaxed) as f32;
    CURSOR_SPEED * 2f32.powf((level - DEFAULT_SPEED_LEVEL as f32) / 2.0)
}

pub fn start(app: AppHandle, enabled: bool, speed: u8) {
    ENABLED.store(enabled, Ordering::Relaxed);
    set_mouse_speed(speed);
    idle::watch(app.clone());
    session::watch(app.clone());

    let overlay = app.get_webview_window("overlay").and_then(|w| {
        let _ = w.set_ignore_cursor_events(true);
        w.hwnd().ok().map(|h| h.0 as isize)
    });
    if let Some(h) = overlay {
        win::make_non_activating(h);
    }

    thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            let Some(mut xinput) = XInput::load() else {
                eprintln!("XInput is not available; controller mouse disabled");
                return;
            };
            let mut desktop = Desktop::new(app, overlay);
            let mut idle = idle::Idle::default();
            let mut last = Instant::now();
            let mut last_rescan = last - RESCAN_EVERY;
            loop {
                let off = idle::display_off();
                thread::sleep(if off { IDLE_TICK } else { TICK });
                let now = Instant::now();
                let dt = (now - last).as_secs_f32().min(0.05);
                last = now;
                let rescan = now - last_rescan >= if off { RESCAN_IDLE } else { RESCAN_EVERY };
                if rescan {
                    last_rescan = now;
                }
                let pad = xinput.poll(rescan).unwrap_or_default();
                // The press that wakes the display is not passed on.
                let pad = if idle.on_pad(engaged(&pad), now) { pad } else { Gamepad::default() };
                desktop.tick(&pad, now, dt);
            }
        })
        .expect("failed to start controller thread");
}

#[tauri::command]
pub fn set_controller_mouse(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

#[tauri::command]
pub fn set_mouse_speed(level: u8) {
    SPEED_LEVEL.store(level.clamp(1, MAX_SPEED_LEVEL), Ordering::Relaxed);
}

/// The Xbox button on the launcher's home screen: minimise the launcher and
/// hand the foreground to the desktop, where the controller drives the mouse.
#[tauri::command]
pub fn show_desktop(app: AppHandle) -> Result<(), String> {
    let main = app.get_webview_window("main").ok_or("No launcher window")?;
    main.minimize().map_err(|e| e.to_string())?;
    win::activate_desktop();
    Ok(())
}

#[tauri::command]
pub fn osk_type(text: String) {
    sim::type_text(&text);
}

#[tauri::command]
pub fn osk_key(key: String) -> Result<(), String> {
    let vk = sim::named_key(&key).ok_or_else(|| format!("Unknown key: {key}"))?;
    sim::tap(vk);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::stick;

    #[test]
    fn stick_deadzone_and_full_tilt() {
        assert_eq!(stick(3000, -3000, 0.24), (0.0, 0.0));
        let (x, y) = stick(32767, 0, 0.24);
        assert!((x - 1.0).abs() < 1e-4 && y == 0.0);
    }
}
