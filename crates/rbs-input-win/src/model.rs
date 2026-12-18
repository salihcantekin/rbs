//! Platform-neutral helpers of the Raw Input handler: what a mouse report's button
//! flags mean, the wheel's notches, the mask bits, the QPC conversion and the keyboard's
//! scan codes, virtual keys and `ToUnicodeEx` results (ADR-0266). Pure, so their tests
//! run on every OS.

use rbs_input::{Button, EventMask, KeyCode, Modifiers};

/// `RAWMOUSE.usButtonFlags` bits (`RI_MOUSE_*`, stable since Windows XP).
pub(crate) mod ri {
    pub const LEFT_DOWN: u16 = 0x0001;
    pub const LEFT_UP: u16 = 0x0002;
    pub const RIGHT_DOWN: u16 = 0x0004;
    pub const RIGHT_UP: u16 = 0x0008;
    pub const MIDDLE_DOWN: u16 = 0x0010;
    pub const MIDDLE_UP: u16 = 0x0020;
    pub const BUTTON_4_DOWN: u16 = 0x0040;
    pub const BUTTON_4_UP: u16 = 0x0080;
    pub const BUTTON_5_DOWN: u16 = 0x0100;
    pub const BUTTON_5_UP: u16 = 0x0200;
    pub const WHEEL: u16 = 0x0400;
    pub const HWHEEL: u16 = 0x0800;
}

/// One notch of the wheel (`WHEEL_DELTA`).
pub(crate) const WHEEL_DELTA: f32 = 120.0;

/// The button transitions of one report, in a fixed order: every flag set gives one.
pub(crate) const TRANSITIONS: [(u16, Button, bool); 10] = [
    (ri::LEFT_DOWN, Button::Left, true),
    (ri::LEFT_UP, Button::Left, false),
    (ri::RIGHT_DOWN, Button::Right, true),
    (ri::RIGHT_UP, Button::Right, false),
    (ri::MIDDLE_DOWN, Button::Middle, true),
    (ri::MIDDLE_UP, Button::Middle, false),
    (ri::BUTTON_4_DOWN, Button::Back, true),
    (ri::BUTTON_4_UP, Button::Back, false),
    (ri::BUTTON_5_DOWN, Button::Forward, true),
    (ri::BUTTON_5_UP, Button::Forward, false),
];

/// Every button flag.
pub(crate) const BUTTON_FLAGS: u16 = 0x03ff;

/// The wheel's `(dx, dy)` notches of a report, `None` without a wheel flag.
/// `usButtonData` is a signed count of `WHEEL_DELTA` units: positive is away from
/// the user for the vertical wheel and to the right for the horizontal one, the
/// port's signs.
pub(crate) fn wheel(flags: u16, data: u16) -> Option<(f32, f32)> {
    let notches = f32::from(data as i16) / WHEEL_DELTA;
    if flags & ri::WHEEL != 0 {
        Some((0.0, notches))
    } else if flags & ri::HWHEEL != 0 {
        Some((notches, 0.0))
    } else {
        None
    }
}

/// The mouse classes of `mask` as bits, for an atomic.
pub(crate) fn mask_bits(mask: EventMask) -> u8 {
    let mut bits = 0;
    if mask.contains(EventMask::POINTER) {
        bits |= 1;
    }
    if mask.contains(EventMask::BUTTONS) {
        bits |= 2;
    }
    if mask.contains(EventMask::WHEEL) {
        bits |= 4;
    }
    if mask.contains(EventMask::KEYS) {
        bits |= 8;
    }
    bits
}

/// The inverse of [`mask_bits`].
pub(crate) fn mask_from_bits(bits: u8) -> EventMask {
    let mut mask = EventMask::NONE;
    if bits & 1 != 0 {
        mask = mask.union(EventMask::POINTER);
    }
    if bits & 2 != 0 {
        mask = mask.union(EventMask::BUTTONS);
    }
    if bits & 4 != 0 {
        mask = mask.union(EventMask::WHEEL);
    }
    if bits & 8 != 0 {
        mask = mask.union(EventMask::KEYS);
    }
    mask
}

/// Whether a mask needs the mouse registered with Raw Input.
pub(crate) fn wants_mouse(bits: u8) -> bool {
    bits & 7 != 0
}

/// Whether a mask needs the keyboard registered with Raw Input.
pub(crate) fn wants_keys(bits: u8) -> bool {
    bits & 8 != 0
}

/// `RAWKEYBOARD.Flags` bits (`RI_KEY_*`).
pub(crate) mod rk {
    pub const BREAK: u16 = 0x01;
    pub const E0: u16 = 0x02;
    pub const E1: u16 = 0x04;
}

/// Virtual-key codes the handler reads (`VK_*`, stable since Windows 95).
pub(crate) mod vk {
    pub const SHIFT: u16 = 0x10;
    pub const CONTROL: u16 = 0x11;
    pub const MENU: u16 = 0x12;
    pub const PRIOR: u16 = 0x21;
    pub const NEXT: u16 = 0x22;
    pub const END: u16 = 0x23;
    pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const INSERT: u16 = 0x2D;
    pub const DELETE: u16 = 0x2E;
    pub const LWIN: u16 = 0x5B;
    pub const RWIN: u16 = 0x5C;
    pub const LSHIFT: u16 = 0xA0;
    pub const RSHIFT: u16 = 0xA1;
    pub const LCONTROL: u16 = 0xA2;
    pub const RCONTROL: u16 = 0xA3;
    pub const LMENU: u16 = 0xA4;
    pub const RMENU: u16 = 0xA5;
    /// Raw Input's "no key" (a fake key or an overrun).
    pub const NONE: u16 = 0xFF;
}

/// The virtual key of each modifier bit, in [`Modifiers`] bit order (left Ctrl,
/// Shift, Alt, Win, then the right ones), for `GetAsyncKeyState`.
pub(crate) const MODIFIER_VKS: [u16; 8] = [
    vk::LCONTROL,
    vk::LSHIFT,
    vk::LMENU,
    vk::LWIN,
    vk::RCONTROL,
    vk::RSHIFT,
    vk::RMENU,
    vk::RWIN,
];

/// The keyboard state `ToUnicodeEx` reads for the held Ctrl, Alt and Shift (Win is
/// ignored by it): `0x80` on each key that is down, generic and sided.
pub(crate) fn key_state(mods: Modifiers) -> [u8; 256] {
    let mut state = [0u8; 256];
    let mut set = |on: bool, keys: &[u16]| {
        if on {
            for k in keys {
                state[usize::from(*k)] = 0x80;
            }
        }
    };
    set(mods.any(Modifiers::LEFT_CTRL), &[vk::CONTROL, vk::LCONTROL]);
    set(
        mods.any(Modifiers::RIGHT_CTRL),
        &[vk::CONTROL, vk::RCONTROL],
    );
    set(mods.any(Modifiers::LEFT_ALT), &[vk::MENU, vk::LMENU]);
    set(mods.any(Modifiers::RIGHT_ALT), &[vk::MENU, vk::RMENU]);
    set(mods.any(Modifiers::LEFT_SHIFT), &[vk::SHIFT, vk::LSHIFT]);
    set(mods.any(Modifiers::RIGHT_SHIFT), &[vk::SHIFT, vk::RSHIFT]);
    state
}

/// Whether a `ToUnicodeEx` result types a character: a dead key (negative count) or a
/// printable first character (Ctrl+C gives U+0003, which is not).
pub(crate) fn types_char(count: i32, first: u16) -> bool {
    if count < 0 {
        return true;
    }
    count > 0
        && char::decode_utf16([first])
            .next()
            .and_then(Result::ok)
            .is_some_and(rbs_input::is_printable)
}

/// The character of a `ToUnicodeEx` result without modifiers, if it gave one (a dead
/// key gives its accent).
pub(crate) fn base_char(count: i32, first: u16) -> Option<char> {
    if count == 0 {
        return None;
    }
    char::decode_utf16([first]).next().and_then(Result::ok)
}

/// Whether a scan code is in a numpad position: the numpad block without the E0
/// prefix, whatever NumLock makes of it (Alt codes are typed there).
pub(crate) fn numpad_position(make: u16, e0: bool) -> bool {
    !e0 && (matches!(make, 0x47..=0x53) || make == 0x37)
}

/// The layout-independent key of a scan code (set 1, as Raw Input gives it). In the
/// numpad block a navigation virtual key (NumLock off) reads as that key, so
/// keypad End alone is End; `None` for a code without a key here (Pause, fakes).
pub(crate) fn key_of(make: u16, e0: bool, virtual_key: u16) -> Option<KeyCode> {
    if numpad_position(make, e0) {
        let nav = match virtual_key {
            vk::HOME => Some(KeyCode::HOME),
            vk::UP => Some(KeyCode::UP),
            vk::PRIOR => Some(KeyCode::PAGE_UP),
            vk::LEFT => Some(KeyCode::LEFT),
            vk::RIGHT => Some(KeyCode::RIGHT),
            vk::END => Some(KeyCode::END),
            vk::DOWN => Some(KeyCode::DOWN),
            vk::NEXT => Some(KeyCode::PAGE_DOWN),
            vk::INSERT => Some(KeyCode::INSERT),
            vk::DELETE => Some(KeyCode::DELETE),
            _ => None,
        };
        if nav.is_some() {
            return nav;
        }
    }
    let code = if e0 {
        match make {
            0x1C => 0x58, // keypad Enter
            0x1D => 0xE4, // right Ctrl
            0x35 => 0x54, // keypad /
            0x37 => 0x46, // Print Screen
            0x38 => 0xE6, // right Alt
            0x47 => 0x4A,
            0x48 => 0x52,
            0x49 => 0x4B,
            0x4B => 0x50,
            0x4D => 0x4F,
            0x4F => 0x4D,
            0x50 => 0x51,
            0x51 => 0x4E,
            0x52 => 0x49,
            0x53 => 0x4C,
            0x5B => 0xE3, // left Win
            0x5C => 0xE7, // right Win
            0x5D => 0x65, // Menu
            _ => return None,
        }
    } else {
        // Q W E R T Y U I O P, A S D F G H J K L, Z X C V B N M by position.
        const TOP: [u8; 10] = [0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13];
        const HOME_ROW: [u8; 9] = [0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F];
        const BOTTOM: [u8; 7] = [0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10];
        const KEYPAD: [u8; 13] = [
            0x5F, 0x60, 0x61, 0x56, 0x5C, 0x5D, 0x5E, 0x57, 0x59, 0x5A, 0x5B, 0x62, 0x63,
        ];
        match make {
            0x01 => 0x29,
            0x02..=0x0B => 0x1E + (make - 0x02) as u8,
            0x0C => 0x2D,
            0x0D => 0x2E,
            0x0E => 0x2A,
            0x0F => 0x2B,
            0x10..=0x19 => TOP[usize::from(make - 0x10)],
            0x1A => 0x2F,
            0x1B => 0x30,
            0x1C => 0x28,
            0x1D => 0xE0,
            0x1E..=0x26 => HOME_ROW[usize::from(make - 0x1E)],
            0x27 => 0x33,
            0x28 => 0x34,
            0x29 => 0x35,
            0x2A => 0xE1,
            0x2B => 0x31,
            0x2C..=0x32 => BOTTOM[usize::from(make - 0x2C)],
            0x33 => 0x36,
            0x34 => 0x37,
            0x35 => 0x38,
            0x36 => 0xE5,
            0x37 => 0x55, // keypad *
            0x38 => 0xE2,
            0x39 => 0x2C,
            0x3A => 0x39,
            0x3B..=0x44 => 0x3A + (make - 0x3B) as u8,
            0x45 => 0x53,
            0x46 => 0x47,
            0x47..=0x53 => KEYPAD[usize::from(make - 0x47)],
            0x56 => 0x64,
            0x57 => 0x44,
            0x58 => 0x45,
            0x64..=0x6E => 0x68 + (make - 0x64) as u8,
            0x76 => 0x73,
            _ => return None,
        }
    };
    Some(KeyCode(code))
}

/// QPC ticks to nanoseconds without overflow; a zero frequency reads as 1 Hz.
pub(crate) fn qpc_to_nanos(counter: i64, frequency: i64) -> u64 {
    let counter = u128::from(counter.unsigned_abs());
    let frequency = u128::from(frequency.unsigned_abs().max(1));
    u64::try_from(counter * 1_000_000_000 / frequency).unwrap_or(u64::MAX)
}

/// The program file name of a full image path (`C:\\Games\\game.exe` gives
/// `game.exe`), the foreground watch's app id. `None` for an empty name.
pub(crate) fn file_name(path: &str) -> Option<&str> {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_flag_has_one_transition() {
        let mut all = 0u16;
        for (flag, _, _) in TRANSITIONS {
            assert_eq!(flag.count_ones(), 1, "{flag:#x}");
            assert_eq!(all & flag, 0, "{flag:#x} twice");
            all |= flag;
        }
        assert_eq!(all, BUTTON_FLAGS);
        assert_eq!(BUTTON_FLAGS & (ri::WHEEL | ri::HWHEEL), 0);
    }

    #[test]
    fn side_buttons_are_back_then_forward() {
        let find = |flag| TRANSITIONS.iter().find(|t| t.0 == flag).map(|t| (t.1, t.2));
        assert_eq!(find(ri::BUTTON_4_DOWN), Some((Button::Back, true)));
        assert_eq!(find(ri::BUTTON_5_UP), Some((Button::Forward, false)));
        assert_eq!(find(ri::LEFT_DOWN), Some((Button::Left, true)));
        assert_eq!(find(ri::RIGHT_UP), Some((Button::Right, false)));
    }

    #[test]
    fn wheel_data_is_signed_notches() {
        assert_eq!(wheel(ri::WHEEL, 120), Some((0.0, 1.0)));
        assert_eq!(wheel(ri::WHEEL, (-240i16) as u16), Some((0.0, -2.0)));
        assert_eq!(wheel(ri::HWHEEL, 60), Some((0.5, 0.0)));
        assert_eq!(wheel(ri::HWHEEL, (-120i16) as u16), Some((-1.0, 0.0)));
        assert_eq!(wheel(ri::LEFT_DOWN, 120), None);
        assert_eq!(wheel(0, 0), None);
    }

    #[test]
    fn mask_bits_round_trip() {
        for bits in 0..8u8 {
            assert_eq!(mask_bits(mask_from_bits(bits)), bits);
        }
        assert_eq!(
            mask_from_bits(mask_bits(EventMask::MOUSE)),
            EventMask::MOUSE
        );
        assert_eq!(mask_bits(EventMask::KEYS), 8);
        assert!(wants_keys(8) && !wants_mouse(8));
        assert!(wants_mouse(1) && !wants_keys(7));
    }

    #[test]
    fn scan_codes_map_to_positions() {
        assert_eq!(key_of(0x10, false, 0x51), Some(KeyCode(0x14)), "Q");
        assert_eq!(key_of(0x2E, false, 0x43), Some(KeyCode(0x06)), "C");
        assert_eq!(key_of(0x25, false, 0x4B), Some(KeyCode(0x0E)), "K");
        assert_eq!(key_of(0x12, false, 0x45), Some(KeyCode(0x08)), "E");
        assert_eq!(key_of(0x1F, false, 0x53), Some(KeyCode(0x16)), "S");
        assert_eq!(key_of(0x02, false, 0x31), Some(KeyCode::DIGIT_1));
        assert_eq!(key_of(0x0B, false, 0x30), Some(KeyCode::DIGIT_0));
        assert_eq!(key_of(0x3F, false, 0x74), Some(KeyCode(0x3E)), "F5");
        assert_eq!(key_of(0x58, false, 0x7B), Some(KeyCode::F12));
        assert_eq!(key_of(0x76, false, 0x87), Some(KeyCode::F24));
        assert_eq!(key_of(0x1D, false, vk::CONTROL), Some(KeyCode::LEFT_CTRL));
        assert_eq!(key_of(0x1D, true, vk::CONTROL), Some(KeyCode::RIGHT_CTRL));
        assert_eq!(key_of(0x38, true, vk::MENU), Some(KeyCode::RIGHT_ALT));
        assert_eq!(key_of(0x5B, true, vk::LWIN), Some(KeyCode::LEFT_META));
        // The arrow cluster's End and the numpad's, NumLock off and on.
        assert_eq!(key_of(0x4F, true, vk::END), Some(KeyCode::END));
        assert_eq!(key_of(0x4F, false, vk::END), Some(KeyCode::END));
        assert_eq!(key_of(0x4F, false, 0x61), Some(KeyCode::KEYPAD_1));
        assert!(numpad_position(0x4F, false) && !numpad_position(0x4F, true));
        assert!(numpad_position(0x4E, false), "numpad +, hex Alt codes");
        assert!(!numpad_position(0x35, true), "numpad / has E0");
        assert_eq!(key_of(0x45, false, 0x13), Some(KeyCode(0x53)));
        assert_eq!(key_of(0x00, false, vk::NONE), None);
        for make in 0..0x80u16 {
            if let Some(k) = key_of(make, false, 0) {
                assert!(k.0 >= 4, "{make:#x}");
            }
        }
    }

    #[test]
    fn to_unicode_results() {
        assert!(types_char(1, u16::from(b'@')), "AltGr+Q");
        assert!(!types_char(1, 0x03), "Ctrl+C is U+0003");
        assert!(types_char(-1, u16::from(b'^')), "a dead key");
        assert!(!types_char(0, 0));
        assert_eq!(base_char(1, u16::from(b'k')), Some('k'));
        assert_eq!(base_char(0, 0), None);
    }

    #[test]
    fn the_key_state_sets_generic_and_sided_keys() {
        let s = key_state(Modifiers::LEFT_CTRL | Modifiers::RIGHT_ALT);
        assert_eq!(s[usize::from(vk::CONTROL)], 0x80);
        assert_eq!(s[usize::from(vk::LCONTROL)], 0x80);
        assert_eq!(s[usize::from(vk::RMENU)], 0x80);
        assert_eq!(s[usize::from(vk::MENU)], 0x80);
        assert_eq!(s[usize::from(vk::SHIFT)], 0);
        assert_eq!(s[usize::from(vk::LWIN)], 0, "ToUnicodeEx ignores Win");
    }

    #[test]
    fn qpc_converts_without_overflow() {
        assert_eq!(qpc_to_nanos(10_000_000, 10_000_000), 1_000_000_000);
        assert_eq!(qpc_to_nanos(3, 3_000_000_000), 1);
        // A year of 10 MHz ticks.
        let year = 10_000_000i64 * 3600 * 24 * 365;
        assert_eq!(qpc_to_nanos(year, 10_000_000), 31_536_000_000_000_000);
        assert_eq!(qpc_to_nanos(5, 0), 5_000_000_000);
    }

    #[test]
    fn the_app_id_is_the_program_file_name() {
        assert_eq!(
            file_name(r"C:\Program Files\Zoom\Zoom.exe"),
            Some("Zoom.exe")
        );
        assert_eq!(file_name("game.exe"), Some("game.exe"));
        assert_eq!(file_name(r"\\?\D:\x\obs64.exe"), Some("obs64.exe"));
        assert_eq!(file_name(r"C:\dir\"), None);
        assert_eq!(file_name(""), None);
    }
}
