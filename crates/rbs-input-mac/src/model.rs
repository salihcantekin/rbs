//! Platform-neutral helpers of the tap: which Core Graphics event types a mask needs,
//! what an event type means, the other-button numbers, which clock an event
//! timestamp is in, and the keyboard's key codes and modifier flags (ADR-0266). Pure,
//! so their tests run on every OS.

use rbs_input::{Button, EventMask, KeyCode, Modifiers, Permission};

/// Core Graphics event type numbers (`CGEventType`, stable since macOS 10.4).
pub(crate) mod cg {
    pub const LEFT_DOWN: u32 = 1;
    pub const LEFT_UP: u32 = 2;
    pub const RIGHT_DOWN: u32 = 3;
    pub const RIGHT_UP: u32 = 4;
    pub const MOVED: u32 = 5;
    pub const LEFT_DRAGGED: u32 = 6;
    pub const RIGHT_DRAGGED: u32 = 7;
    pub const KEY_DOWN: u32 = 10;
    pub const KEY_UP: u32 = 11;
    pub const FLAGS_CHANGED: u32 = 12;
    pub const SCROLL_WHEEL: u32 = 22;
    pub const OTHER_DOWN: u32 = 25;
    pub const OTHER_UP: u32 = 26;
    pub const OTHER_DRAGGED: u32 = 27;
    /// `kCGEventTapDisabledByTimeout`.
    pub const DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    /// `kCGEventTapDisabledByUserInput`.
    pub const DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
}

const fn bit(ty: u32) -> u64 {
    1 << ty
}

/// The `CGEventMask` a tap needs for `mask`: moves and drags for the pointer, downs
/// and ups for buttons, the scroll wheel for the wheel, key downs, ups and modifier
/// changes for keys (ADR-0266 decision 4).
pub(crate) fn cg_event_mask(mask: EventMask) -> u64 {
    let mut out = 0;
    if mask.contains(EventMask::POINTER) {
        out |= bit(cg::MOVED)
            | bit(cg::LEFT_DRAGGED)
            | bit(cg::RIGHT_DRAGGED)
            | bit(cg::OTHER_DRAGGED);
    }
    if mask.contains(EventMask::BUTTONS) {
        out |= bit(cg::LEFT_DOWN)
            | bit(cg::LEFT_UP)
            | bit(cg::RIGHT_DOWN)
            | bit(cg::RIGHT_UP)
            | bit(cg::OTHER_DOWN)
            | bit(cg::OTHER_UP);
    }
    if mask.contains(EventMask::WHEEL) {
        out |= bit(cg::SCROLL_WHEEL);
    }
    if mask.contains(EventMask::KEYS) {
        out |= bit(cg::KEY_DOWN) | bit(cg::KEY_UP) | bit(cg::FLAGS_CHANGED);
    }
    out
}

/// The classes of `mask` as bits, for an atomic.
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

/// Whether mask bits want keys.
pub(crate) fn wants_keys(bits: u8) -> bool {
    bits & 8 != 0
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

/// Which physical button a Core Graphics event type names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
    /// The button number field says which one.
    Other,
}

/// What a tapped event means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A move or a drag: only the position.
    Move,
    Down(Side),
    Up(Side),
    Wheel,
    /// A key went down (`true`) or up.
    Key(bool),
    /// A modifier key went down or up; the event's flags say which.
    Flags,
    /// The system disabled the tap; re-enable it.
    Disabled,
}

/// The meaning of event type `ty`, or `None` for a type the tap does not use.
pub(crate) fn classify(ty: u32) -> Option<Kind> {
    Some(match ty {
        cg::MOVED | cg::LEFT_DRAGGED | cg::RIGHT_DRAGGED | cg::OTHER_DRAGGED => Kind::Move,
        cg::LEFT_DOWN => Kind::Down(Side::Left),
        cg::RIGHT_DOWN => Kind::Down(Side::Right),
        cg::OTHER_DOWN => Kind::Down(Side::Other),
        cg::LEFT_UP => Kind::Up(Side::Left),
        cg::RIGHT_UP => Kind::Up(Side::Right),
        cg::OTHER_UP => Kind::Up(Side::Other),
        cg::SCROLL_WHEEL => Kind::Wheel,
        cg::KEY_DOWN => Kind::Key(true),
        cg::KEY_UP => Kind::Key(false),
        cg::FLAGS_CHANGED => Kind::Flags,
        cg::DISABLED_BY_TIMEOUT | cg::DISABLED_BY_USER_INPUT => Kind::Disabled,
        _ => return None,
    })
}

/// The port's button for `side`; `number` is `kCGMouseEventButtonNumber`, read only
/// for [`Side::Other`]: 2 middle, 3 back, 4 forward, anything else ignored.
pub(crate) fn button(side: Side, number: i64) -> Option<Button> {
    match side {
        Side::Left => Some(Button::Left),
        Side::Right => Some(Button::Right),
        Side::Other => match number {
            2 => Some(Button::Middle),
            3 => Some(Button::Back),
            4 => Some(Button::Forward),
            _ => None,
        },
    }
}

/// `CGEventFlags` bits the tap reads: the generic modifiers and the device-dependent
/// sided bits (`NX_DEVICE*KEYMASK`, IOKit's `IOLLEvent.h`, stable since 10.0).
pub(crate) mod flag {
    pub const SHIFT: u64 = 0x0002_0000;
    pub const CONTROL: u64 = 0x0004_0000;
    pub const OPTION: u64 = 0x0008_0000;
    pub const COMMAND: u64 = 0x0010_0000;
    pub const LEFT_CONTROL: u64 = 0x0000_0001;
    pub const LEFT_SHIFT: u64 = 0x0000_0002;
    pub const RIGHT_SHIFT: u64 = 0x0000_0004;
    pub const LEFT_COMMAND: u64 = 0x0000_0008;
    pub const RIGHT_COMMAND: u64 = 0x0000_0010;
    pub const LEFT_OPTION: u64 = 0x0000_0020;
    pub const RIGHT_OPTION: u64 = 0x0000_0040;
    pub const RIGHT_CONTROL: u64 = 0x0000_2000;
}

/// The modifiers an event's flags carry, in the port's terms: Control is Ctrl,
/// Option is Alt, Command is Meta (ADR-0266 decision 3, `COMMAND_KEYS`). A generic
/// bit without either sided bit (a synthetic event) reads as the left key.
pub(crate) fn modifiers(flags: u64) -> Modifiers {
    let side = |generic: u64, left: u64, right: u64, l: Modifiers, r: Modifiers| {
        if flags & generic == 0 {
            return Modifiers::NONE;
        }
        let mut out = Modifiers::NONE;
        if flags & left != 0 {
            out = out.union(l);
        }
        if flags & right != 0 {
            out = out.union(r);
        }
        if out.is_empty() { l } else { out }
    };
    side(
        flag::CONTROL,
        flag::LEFT_CONTROL,
        flag::RIGHT_CONTROL,
        Modifiers::LEFT_CTRL,
        Modifiers::RIGHT_CTRL,
    )
    .union(side(
        flag::SHIFT,
        flag::LEFT_SHIFT,
        flag::RIGHT_SHIFT,
        Modifiers::LEFT_SHIFT,
        Modifiers::RIGHT_SHIFT,
    ))
    .union(side(
        flag::OPTION,
        flag::LEFT_OPTION,
        flag::RIGHT_OPTION,
        Modifiers::LEFT_ALT,
        Modifiers::RIGHT_ALT,
    ))
    .union(side(
        flag::COMMAND,
        flag::LEFT_COMMAND,
        flag::RIGHT_COMMAND,
        Modifiers::LEFT_META,
        Modifiers::RIGHT_META,
    ))
}

/// The layout-independent key of a macOS virtual key code (`kVK_*`, by position on
/// an ANSI keyboard), or `None` for a key without one here (Fn, media keys).
pub(crate) fn key_of(code: u16) -> Option<KeyCode> {
    // kVK_ANSI_* 0x00..=0x32 by code, then the rest. 0 marks no key.
    const LOW: [u8; 0x33] = [
        0x04, 0x16, 0x07, 0x09, 0x0B, 0x0A, 0x1D, 0x1B, 0x06, 0x19, // A S D F H G Z X C V
        0x64, 0x05, 0x14, 0x1A, 0x08, 0x15, 0x1C, 0x17, 0x1E, 0x1F, // § B Q W E R Y T 1 2
        0x20, 0x21, 0x23, 0x22, 0x2E, 0x26, 0x24, 0x2D, 0x25, 0x27, // 3 4 6 5 = 9 7 - 8 0
        0x30, 0x12, 0x18, 0x2F, 0x0C, 0x13, 0x28, 0x0F, 0x0D,
        0x34, // ] O U [ I P Return L J '
        0x0E, 0x33, 0x31, 0x36, 0x38, 0x11, 0x10, 0x37, 0x2B,
        0x2C, // K ; \ , / N M . Tab Space
        0x35, // `
    ];
    let hid = match code {
        0x00..=0x32 => LOW[usize::from(code)],
        0x33 => 0x2A,                              // Delete (backspace)
        0x35 => 0x29,                              // Escape
        0x36 => 0xE7,                              // right Command
        0x37 => 0xE3,                              // Command
        0x38 => 0xE1,                              // Shift
        0x39 => 0x39,                              // Caps Lock
        0x3A => 0xE2,                              // Option
        0x3B => 0xE0,                              // Control
        0x3C => 0xE5,                              // right Shift
        0x3D => 0xE6,                              // right Option
        0x3E => 0xE4,                              // right Control
        0x40 => 0x6C,                              // F17
        0x41 => 0x63,                              // keypad .
        0x43 => 0x55,                              // keypad *
        0x45 => 0x57,                              // keypad +
        0x47 => 0x53,                              // keypad Clear
        0x4B => 0x54,                              // keypad /
        0x4C => 0x58,                              // keypad Enter
        0x4E => 0x56,                              // keypad -
        0x4F => 0x6D,                              // F18
        0x50 => 0x6E,                              // F19
        0x51 => 0x67,                              // keypad =
        0x52 => 0x62,                              // keypad 0
        0x53..=0x59 => 0x59 + (code - 0x53) as u8, // keypad 1..7
        0x5A => 0x6F,                              // F20
        0x5B => 0x60,                              // keypad 8
        0x5C => 0x61,                              // keypad 9
        0x5D => 0x89,                              // JIS Yen
        0x5E => 0x87,                              // JIS underscore
        0x5F => 0x85,                              // JIS keypad comma
        0x60 => 0x3E,                              // F5
        0x61 => 0x3F,                              // F6
        0x62 => 0x40,                              // F7
        0x63 => 0x3C,                              // F3
        0x64 => 0x41,                              // F8
        0x65 => 0x42,                              // F9
        0x66 => 0x91,                              // JIS Eisu
        0x67 => 0x44,                              // F11
        0x68 => 0x90,                              // JIS Kana
        0x69 => 0x68,                              // F13
        0x6A => 0x6B,                              // F16
        0x6B => 0x69,                              // F14
        0x6D => 0x43,                              // F10
        0x6F => 0x45,                              // F12
        0x71 => 0x6A,                              // F15
        0x72 => 0x49,                              // Help (Insert)
        0x73 => 0x4A,                              // Home
        0x74 => 0x4B,                              // Page Up
        0x75 => 0x4C,                              // forward Delete
        0x76 => 0x3D,                              // F4
        0x77 => 0x4D,                              // End
        0x78 => 0x3B,                              // F2
        0x79 => 0x4E,                              // Page Down
        0x7A => 0x3A,                              // F1
        0x7B => 0x50,                              // Left
        0x7C => 0x4F,                              // Right
        0x7D => 0x51,                              // Down
        0x7E => 0x52,                              // Up
        _ => return None,
    };
    (hid != 0).then_some(KeyCode(hid))
}

/// How far an event timestamp may be from now and still be believed.
pub(crate) const PLAUSIBLE_NANOS: u64 = 1_000_000_000;

/// The host time in nanoseconds (`mach_absolute_time` scaled) of an event whose
/// `CGEventGetTimestamp` is `raw`.
///
/// The documented unit is nanoseconds, but on Apple silicon the value is in mach
/// ticks. Of the two readings, raw as nanoseconds and `raw * numer / denom`, this picks
/// the one nearer `now_nanos` (host time when the event arrived); when both are more
/// than [`PLAUSIBLE_NANOS`] away, the event is stamped as arriving now.
pub(crate) fn event_host_nanos(raw: u64, numer: u32, denom: u32, now_nanos: u64) -> u64 {
    let scaled = if denom == 0 {
        raw
    } else {
        let wide = u128::from(raw) * u128::from(numer) / u128::from(denom);
        u64::try_from(wide).unwrap_or(u64::MAX)
    };
    let (a, b) = (raw.abs_diff(now_nanos), scaled.abs_diff(now_nanos));
    let (best, gap) = if b < a { (scaled, b) } else { (raw, a) };
    if gap > PLAUSIBLE_NANOS {
        now_nanos
    } else {
        best
    }
}

/// The Input Monitoring status (`input-port.md`, "macOS adapter"). `granted`:
/// `CGPreflightListenEventAccess`. `asked`: a request already ran in this process.
/// The preflight cannot tell "not asked" from "refused", and the system shows its
/// prompt only once, so after one request a missing grant reads `Denied` (the same
/// rule as ScreenCaptureKit, ADR-0141 decision 5).
pub(crate) fn permission(granted: bool, asked: bool) -> Permission {
    match (granted, asked) {
        (true, _) => Permission::Granted,
        (false, true) => Permission::Denied,
        (false, false) => Permission::NotDetermined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_asks_for_moves_and_drags_only() {
        let m = cg_event_mask(EventMask::POINTER);
        for ty in [
            cg::MOVED,
            cg::LEFT_DRAGGED,
            cg::RIGHT_DRAGGED,
            cg::OTHER_DRAGGED,
        ] {
            assert_ne!(m & bit(ty), 0, "{ty}");
        }
        assert_eq!(m.count_ones(), 4);
    }

    #[test]
    fn buttons_ask_for_downs_and_ups_only() {
        let m = cg_event_mask(EventMask::BUTTONS);
        for ty in [
            cg::LEFT_DOWN,
            cg::LEFT_UP,
            cg::RIGHT_DOWN,
            cg::RIGHT_UP,
            cg::OTHER_DOWN,
            cg::OTHER_UP,
        ] {
            assert_ne!(m & bit(ty), 0, "{ty}");
        }
        assert_eq!(m.count_ones(), 6);
    }

    #[test]
    fn wheel_asks_for_the_scroll_wheel_and_keys_for_nothing() {
        assert_eq!(cg_event_mask(EventMask::WHEEL), bit(cg::SCROLL_WHEEL));
        assert_eq!(
            cg_event_mask(EventMask::KEYS),
            bit(cg::KEY_DOWN) | bit(cg::KEY_UP) | bit(cg::FLAGS_CHANGED)
        );
        assert_eq!(cg_event_mask(EventMask::NONE), 0);
        assert_eq!(cg_event_mask(EventMask::MOUSE).count_ones(), 11);
    }

    #[test]
    fn mask_bits_round_trip() {
        for bits in 0..16u8 {
            assert_eq!(mask_bits(mask_from_bits(bits)), bits);
        }
        assert_eq!(
            mask_from_bits(mask_bits(EventMask::MOUSE)),
            EventMask::MOUSE
        );
        assert_eq!(mask_bits(EventMask::KEYS), 8);
        assert!(wants_keys(mask_bits(EventMask::KEYS)));
        assert!(!wants_keys(mask_bits(EventMask::MOUSE)));
    }

    #[test]
    fn types_classify() {
        assert_eq!(classify(cg::MOVED), Some(Kind::Move));
        assert_eq!(classify(cg::OTHER_DRAGGED), Some(Kind::Move));
        assert_eq!(classify(cg::LEFT_DOWN), Some(Kind::Down(Side::Left)));
        assert_eq!(classify(cg::RIGHT_UP), Some(Kind::Up(Side::Right)));
        assert_eq!(classify(cg::OTHER_DOWN), Some(Kind::Down(Side::Other)));
        assert_eq!(classify(cg::SCROLL_WHEEL), Some(Kind::Wheel));
        assert_eq!(classify(cg::DISABLED_BY_TIMEOUT), Some(Kind::Disabled));
        assert_eq!(classify(cg::DISABLED_BY_USER_INPUT), Some(Kind::Disabled));
        assert_eq!(classify(cg::KEY_DOWN), Some(Kind::Key(true)));
        assert_eq!(classify(cg::KEY_UP), Some(Kind::Key(false)));
        assert_eq!(classify(cg::FLAGS_CHANGED), Some(Kind::Flags));
        assert_eq!(classify(13), None, "tablet");
        assert_eq!(classify(0), None, "null");
    }

    #[test]
    fn other_buttons_map_by_number() {
        assert_eq!(button(Side::Left, 99), Some(Button::Left));
        assert_eq!(button(Side::Right, 0), Some(Button::Right));
        assert_eq!(button(Side::Other, 2), Some(Button::Middle));
        assert_eq!(button(Side::Other, 3), Some(Button::Back));
        assert_eq!(button(Side::Other, 4), Some(Button::Forward));
        assert_eq!(button(Side::Other, 5), None);
        assert_eq!(button(Side::Other, 0), None);
        assert_eq!(button(Side::Other, -1), None);
    }

    #[test]
    fn key_codes_map_by_position() {
        assert_eq!(key_of(0x00), Some(KeyCode::A));
        assert_eq!(key_of(0x06), Some(KeyCode::Z));
        assert_eq!(key_of(0x28), Some(KeyCode(0x0E)), "K");
        assert_eq!(key_of(0x12), Some(KeyCode::DIGIT_1));
        assert_eq!(key_of(0x1D), Some(KeyCode::DIGIT_0));
        assert_eq!(key_of(0x24), Some(KeyCode::ENTER));
        assert_eq!(key_of(0x31), Some(KeyCode::SPACE));
        assert_eq!(key_of(0x33), Some(KeyCode::BACKSPACE));
        assert_eq!(key_of(0x75), Some(KeyCode::DELETE));
        assert_eq!(key_of(0x7A), Some(KeyCode::F1));
        assert_eq!(key_of(0x6F), Some(KeyCode::F12));
        assert_eq!(key_of(0x69), Some(KeyCode::F13));
        assert_eq!(key_of(0x7E), Some(KeyCode::UP));
        assert_eq!(key_of(0x53), Some(KeyCode::KEYPAD_1));
        assert_eq!(key_of(0x37), Some(KeyCode::LEFT_META));
        assert_eq!(key_of(0x3E), Some(KeyCode::RIGHT_CTRL));
        assert_eq!(key_of(0x3F), None, "Fn");
        assert_eq!(key_of(0x48), None, "volume");
        // Every letter appears once.
        let mut letters = 0u32;
        for code in 0..0x80u16 {
            if let Some(KeyCode(k)) = key_of(code)
                && (0x04..=0x1D).contains(&k)
            {
                let b = 1u32 << (k - 0x04);
                assert_eq!(letters & b, 0, "{k:#x} twice");
                letters |= b;
            }
        }
        assert_eq!(letters, (1 << 26) - 1);
        // Modifier keys map to modifiers.
        for code in [0x36, 0x37, 0x38, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E] {
            assert!(key_of(code).is_some_and(KeyCode::is_modifier), "{code:#x}");
        }
    }

    #[test]
    fn flags_give_sided_modifiers() {
        assert_eq!(modifiers(0), Modifiers::NONE);
        assert_eq!(
            modifiers(flag::COMMAND | flag::LEFT_COMMAND),
            Modifiers::LEFT_META
        );
        assert_eq!(
            modifiers(flag::COMMAND | flag::RIGHT_COMMAND | flag::SHIFT | flag::LEFT_SHIFT),
            Modifiers::RIGHT_META | Modifiers::LEFT_SHIFT
        );
        assert_eq!(
            modifiers(flag::CONTROL | flag::RIGHT_CONTROL | flag::OPTION | flag::RIGHT_OPTION),
            Modifiers::RIGHT_CTRL | Modifiers::RIGHT_ALT
        );
        // A synthetic event with the generic bit only reads as the left key.
        assert_eq!(modifiers(flag::OPTION), Modifiers::LEFT_ALT);
        // Sided bits without the generic bit are stale and ignored.
        assert_eq!(modifiers(flag::LEFT_COMMAND), Modifiers::NONE);
    }

    /// The decision 3 table on macOS's flags: Command and Control always make a
    /// shortcut, Option alone never does, Shift alone and plain keys never do.
    #[test]
    fn mac_shortcut_table() {
        use rbs_input::{KeyPress, KeyVerdict, ShortcutFilter, ShortcutPolicy};
        let k = KeyCode(0x0E);
        let down = |flags: u64, key: KeyCode| {
            let mut f = ShortcutFilter::new();
            let press = KeyPress {
                key,
                mods: modifiers(flags),
                types_char: false,
                numpad_position: false,
                base: None,
            };
            f.key_down(ShortcutPolicy::COMMAND_KEYS, &press) == KeyVerdict::Down
        };
        assert!(down(flag::COMMAND | flag::LEFT_COMMAND, k), "Cmd+K");
        assert!(
            down(
                flag::COMMAND | flag::LEFT_COMMAND | flag::CONTROL | flag::LEFT_CONTROL,
                k
            ),
            "Ctrl+Cmd+K"
        );
        assert!(down(flag::CONTROL | flag::LEFT_CONTROL, k), "Ctrl+K");
        assert!(!down(flag::OPTION | flag::LEFT_OPTION, k), "Option+K types");
        assert!(!down(flag::SHIFT | flag::LEFT_SHIFT, k), "Shift+K types");
        assert!(!down(0, k), "K");
        assert!(down(0, KeyCode(0x3E)), "F5");
        assert!(down(0, KeyCode::ESCAPE), "Esc");
        assert!(!down(0, KeyCode::ENTER), "Enter");
    }

    const NOW: u64 = 3_600_000_000_000; // an hour after boot

    #[test]
    fn nanosecond_timestamps_are_kept() {
        // Intel: numer = denom = 1, both readings agree.
        assert_eq!(
            event_host_nanos(NOW - 2_000_000, 1, 1, NOW),
            NOW - 2_000_000
        );
        // Apple silicon timebase, but the value already in nanoseconds.
        assert_eq!(
            event_host_nanos(NOW - 2_000_000, 125, 3, NOW),
            NOW - 2_000_000
        );
    }

    #[test]
    fn tick_timestamps_are_scaled() {
        // 24 MHz ticks: 125/3 ns per tick.
        let ticks = (NOW - 3_000_000) * 3 / 125;
        let got = event_host_nanos(ticks, 125, 3, NOW);
        assert!(got.abs_diff(NOW - 3_000_000) < 100, "{got}");
    }

    #[test]
    fn implausible_timestamps_fall_back_to_arrival() {
        assert_eq!(event_host_nanos(0, 125, 3, NOW), NOW);
        assert_eq!(event_host_nanos(NOW + 5_000_000_000, 1, 1, NOW), NOW);
        assert_eq!(event_host_nanos(u64::MAX, 125, 3, NOW), NOW);
        // Exactly at the bound is still believed.
        assert_eq!(
            event_host_nanos(NOW - PLAUSIBLE_NANOS, 1, 1, NOW),
            NOW - PLAUSIBLE_NANOS
        );
    }

    #[test]
    fn a_zero_denominator_reads_raw() {
        assert_eq!(event_host_nanos(NOW - 10, 125, 0, NOW), NOW - 10);
    }

    #[test]
    fn permission_reads_denied_only_after_a_request() {
        assert_eq!(permission(true, false), Permission::Granted);
        assert_eq!(permission(true, true), Permission::Granted);
        assert_eq!(permission(false, false), Permission::NotDetermined);
        assert_eq!(permission(false, true), Permission::Denied);
    }
}
