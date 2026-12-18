//! Synthesized mouse and keyboard input (SendInput).

use std::mem::size_of;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn send(inputs: &[INPUT]) {
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn key(vk: VIRTUAL_KEY, scan: u16, mut flags: KEYBD_EVENT_FLAGS) -> INPUT {
    if matches!(vk, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_DELETE | VK_PRIOR | VK_NEXT | VK_INSERT | VK_LWIN) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

pub fn move_by(dx: i32, dy: i32) {
    if dx != 0 || dy != 0 {
        send(&[mouse(MOUSEEVENTF_MOVE, dx, dy, 0)]);
    }
}

pub fn button(b: Button, down: bool) {
    let flags = match (b, down) {
        (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (Button::Left, false) => MOUSEEVENTF_LEFTUP,
        (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
        (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    };
    send(&[mouse(flags, 0, 0, 0)]);
}

/// Wheel deltas in 1/120 notch units; positive = up / right.
pub fn wheel(vertical: i32, horizontal: i32) {
    if vertical != 0 {
        send(&[mouse(MOUSEEVENTF_WHEEL, 0, 0, vertical)]);
    }
    if horizontal != 0 {
        send(&[mouse(MOUSEEVENTF_HWHEEL, 0, 0, horizontal)]);
    }
}

/// Presses `vk` while holding `mods`, e.g. chord(&[VK_CONTROL], VK_TAB).
pub fn chord(mods: &[VIRTUAL_KEY], vk: VIRTUAL_KEY) {
    let none = KEYBD_EVENT_FLAGS(0);
    let mut inputs: Vec<INPUT> = mods.iter().map(|&m| key(m, 0, none)).collect();
    inputs.push(key(vk, 0, none));
    inputs.push(key(vk, 0, KEYEVENTF_KEYUP));
    inputs.extend(mods.iter().rev().map(|&m| key(m, 0, KEYEVENTF_KEYUP)));
    send(&inputs);
}

pub fn tap(vk: VIRTUAL_KEY) {
    chord(&[], vk);
}

/// Types arbitrary text as Unicode key events.
pub fn type_text(text: &str) {
    let inputs: Vec<INPUT> = text
        .encode_utf16()
        .flat_map(|u| {
            [
                key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE),
                key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]
        })
        .collect();
    send(&inputs);
}

/// Named keys the on-screen keyboard can send.
pub fn named_key(name: &str) -> Option<VIRTUAL_KEY> {
    Some(match name {
        "Backspace" => VK_BACK,
        "Enter" => VK_RETURN,
        "Tab" => VK_TAB,
        "Space" => VK_SPACE,
        "Escape" => VK_ESCAPE,
        "Delete" => VK_DELETE,
        "Left" => VK_LEFT,
        "Right" => VK_RIGHT,
        "Up" => VK_UP,
        "Down" => VK_DOWN,
        "Home" => VK_HOME,
        "End" => VK_END,
        _ => return None,
    })
}
