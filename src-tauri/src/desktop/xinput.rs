//! Minimal XInput access, loaded at runtime so we can use the undocumented
//! `XInputGetStateEx` (ordinal 100), which also reports the Guide button.

use windows::core::{s, w, PCSTR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

pub const DPAD_UP: u16 = 0x0001;
pub const DPAD_DOWN: u16 = 0x0002;
pub const DPAD_LEFT: u16 = 0x0004;
pub const DPAD_RIGHT: u16 = 0x0008;
pub const START: u16 = 0x0010;
pub const BACK: u16 = 0x0020;
pub const L_THUMB: u16 = 0x0040;
pub const R_THUMB: u16 = 0x0080;
pub const LB: u16 = 0x0100;
pub const RB: u16 = 0x0200;
pub const GUIDE: u16 = 0x0400;
pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;
pub const X: u16 = 0x4000;
pub const Y: u16 = 0x8000;

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Gamepad {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

#[repr(C)]
#[derive(Default)]
struct State {
    packet: u32,
    pad: Gamepad,
}

type GetStateFn = unsafe extern "system" fn(u32, *mut State) -> u32;

pub struct XInput {
    get_state: GetStateFn,
    slot: Option<u32>,
}

impl XInput {
    pub fn load() -> Option<Self> {
        for dll in [w!("xinput1_4.dll"), w!("xinput1_3.dll"), w!("xinput9_1_0.dll")] {
            unsafe {
                let Ok(lib) = LoadLibraryW(dll) else { continue };
                let f = GetProcAddress(lib, PCSTR(100 as *const u8))
                    .or_else(|| GetProcAddress(lib, s!("XInputGetState")));
                if let Some(f) = f {
                    return Some(Self { get_state: std::mem::transmute::<_, GetStateFn>(f), slot: None });
                }
            }
        }
        None
    }

    fn read(&self, slot: u32) -> Option<Gamepad> {
        let mut state = State::default();
        (unsafe { (self.get_state)(slot, &mut state) } == 0).then_some(state.pad)
    }

    /// State of the active controller. Polling empty slots is slow, so only
    /// search for a controller when `rescan` is true.
    pub fn poll(&mut self, rescan: bool) -> Option<Gamepad> {
        if let Some(slot) = self.slot {
            if let Some(pad) = self.read(slot) {
                return Some(pad);
            }
            self.slot = None;
        }
        if rescan {
            for slot in 0..4 {
                if let Some(pad) = self.read(slot) {
                    self.slot = Some(slot);
                    return Some(pad);
                }
            }
        }
        None
    }
}
