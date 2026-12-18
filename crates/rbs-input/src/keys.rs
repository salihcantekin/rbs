//! Keys (ADR-0266 decision 3): the key and modifier types of key events and the one
//! rule that decides which key presses are shortcuts.
//!
//! Adapters map their platform to the neutral [`KeyPress`] on their listener thread and
//! run it through a [`ShortcutFilter`] before the ring, so only shortcuts ever leave the
//! adapter: typed text, and with it a password, never enters RBS's memory beyond the
//! OS callback. The rule has no OS branch (P1, P3): what differs between platforms is
//! the [`ShortcutPolicy`] an adapter passes.

/// A layout-independent key: its USB HID usage on the keyboard page (0x07), so the
/// same physical key has the same code on every platform and layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyCode(pub u8);

impl KeyCode {
    /// `A` (0x04) to `Z` (0x1D) are consecutive.
    pub const A: KeyCode = KeyCode(0x04);
    /// The last letter.
    pub const Z: KeyCode = KeyCode(0x1D);
    /// `1` (0x1E) to `9` (0x26), then `0` (0x27).
    pub const DIGIT_1: KeyCode = KeyCode(0x1E);
    /// The digit 0 key.
    pub const DIGIT_0: KeyCode = KeyCode(0x27);
    /// Enter (Return).
    pub const ENTER: KeyCode = KeyCode(0x28);
    /// Escape.
    pub const ESCAPE: KeyCode = KeyCode(0x29);
    /// Backspace (Delete on a Mac keyboard).
    pub const BACKSPACE: KeyCode = KeyCode(0x2A);
    /// Tab.
    pub const TAB: KeyCode = KeyCode(0x2B);
    /// Space bar.
    pub const SPACE: KeyCode = KeyCode(0x2C);
    /// F1; F2 to F12 follow (0x3A to 0x45).
    pub const F1: KeyCode = KeyCode(0x3A);
    /// F12.
    pub const F12: KeyCode = KeyCode(0x45);
    /// Print Screen.
    pub const PRINT_SCREEN: KeyCode = KeyCode(0x46);
    /// Insert (Help on some Mac keyboards).
    pub const INSERT: KeyCode = KeyCode(0x49);
    /// Home.
    pub const HOME: KeyCode = KeyCode(0x4A);
    /// Page Up.
    pub const PAGE_UP: KeyCode = KeyCode(0x4B);
    /// Delete (forward delete).
    pub const DELETE: KeyCode = KeyCode(0x4C);
    /// End.
    pub const END: KeyCode = KeyCode(0x4D);
    /// Page Down.
    pub const PAGE_DOWN: KeyCode = KeyCode(0x4E);
    /// Right arrow.
    pub const RIGHT: KeyCode = KeyCode(0x4F);
    /// Left arrow.
    pub const LEFT: KeyCode = KeyCode(0x50);
    /// Down arrow.
    pub const DOWN: KeyCode = KeyCode(0x51);
    /// Up arrow.
    pub const UP: KeyCode = KeyCode(0x52);
    /// Keypad `/` (0x54) to keypad `.` (0x63) is the keypad block.
    pub const KEYPAD_SLASH: KeyCode = KeyCode(0x54);
    /// Keypad Enter.
    pub const KEYPAD_ENTER: KeyCode = KeyCode(0x58);
    /// Keypad `1` (0x59) to `9` (0x61), then `0` (0x62).
    pub const KEYPAD_1: KeyCode = KeyCode(0x59);
    /// Keypad `.`.
    pub const KEYPAD_DOT: KeyCode = KeyCode(0x63);
    /// F13; F14 to F24 follow (0x69 to 0x73).
    pub const F13: KeyCode = KeyCode(0x68);
    /// F24.
    pub const F24: KeyCode = KeyCode(0x73);
    /// Left Control (0xE0); Left Shift, Left Alt, Left Meta, then the right ones.
    pub const LEFT_CTRL: KeyCode = KeyCode(0xE0);
    /// Left Shift.
    pub const LEFT_SHIFT: KeyCode = KeyCode(0xE1);
    /// Left Alt (Option).
    pub const LEFT_ALT: KeyCode = KeyCode(0xE2);
    /// Left Meta (Windows key, Command).
    pub const LEFT_META: KeyCode = KeyCode(0xE3);
    /// Right Control.
    pub const RIGHT_CTRL: KeyCode = KeyCode(0xE4);
    /// Right Shift.
    pub const RIGHT_SHIFT: KeyCode = KeyCode(0xE5);
    /// Right Alt (AltGr on many layouts, Option).
    pub const RIGHT_ALT: KeyCode = KeyCode(0xE6);
    /// Right Meta.
    pub const RIGHT_META: KeyCode = KeyCode(0xE7);

    /// Whether this is one of the eight modifier keys.
    pub const fn is_modifier(self) -> bool {
        self.0 >= 0xE0 && self.0 <= 0xE7
    }

    /// The modifier this key is, if it is one.
    pub const fn modifier(self) -> Modifiers {
        if self.is_modifier() {
            Modifiers(1 << (self.0 - 0xE0))
        } else {
            Modifiers::NONE
        }
    }

    /// F1 to F24.
    pub const fn is_function(self) -> bool {
        (self.0 >= Self::F1.0 && self.0 <= Self::F12.0)
            || (self.0 >= Self::F13.0 && self.0 <= Self::F24.0)
    }

    /// Escape, an arrow, Home, End, Page Up, Page Down or Insert: keys that never type
    /// a character (with F1 to F24, decision 3's last bullet).
    pub const fn is_navigation(self) -> bool {
        matches!(
            self.0,
            0x29 | 0x49 | 0x4A | 0x4B | 0x4D | 0x4E | 0x4F..=0x52
        )
    }

    /// The keypad block (keypad `/` to keypad `.`).
    pub const fn is_keypad(self) -> bool {
        self.0 >= Self::KEYPAD_SLASH.0 && self.0 <= Self::KEYPAD_DOT.0
    }
}

/// The held modifiers, left and right apart. Bits follow the HID modifier byte, so
/// [`KeyCode::modifier`] is one shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers(pub u8);

impl Modifiers {
    /// None held.
    pub const NONE: Modifiers = Modifiers(0);
    /// Left Control.
    pub const LEFT_CTRL: Modifiers = Modifiers(1);
    /// Left Shift.
    pub const LEFT_SHIFT: Modifiers = Modifiers(1 << 1);
    /// Left Alt (Option).
    pub const LEFT_ALT: Modifiers = Modifiers(1 << 2);
    /// Left Meta (Windows key, Command).
    pub const LEFT_META: Modifiers = Modifiers(1 << 3);
    /// Right Control.
    pub const RIGHT_CTRL: Modifiers = Modifiers(1 << 4);
    /// Right Shift.
    pub const RIGHT_SHIFT: Modifiers = Modifiers(1 << 5);
    /// Right Alt (AltGr on many layouts, Option).
    pub const RIGHT_ALT: Modifiers = Modifiers(1 << 6);
    /// Right Meta.
    pub const RIGHT_META: Modifiers = Modifiers(1 << 7);
    /// Either Control.
    pub const CTRL: Modifiers = Modifiers(1 | 1 << 4);
    /// Either Shift.
    pub const SHIFT: Modifiers = Modifiers(1 << 1 | 1 << 5);
    /// Either Alt.
    pub const ALT: Modifiers = Modifiers(1 << 2 | 1 << 6);
    /// Either Meta.
    pub const META: Modifiers = Modifiers(1 << 3 | 1 << 7);

    /// Both sets together.
    pub const fn union(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 | other.0)
    }

    /// The modifiers of `self` not in `other`.
    pub const fn without(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 & !other.0)
    }

    /// Whether some modifier of `other` is held.
    pub const fn any(self, other: Modifiers) -> bool {
        self.0 & other.0 != 0
    }

    /// Whether none is held.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, rhs: Modifiers) -> Modifiers {
        self.union(rhs)
    }
}

/// What differs between platforms in the shortcut rule, set by the adapter (no OS
/// branch in the port).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutPolicy {
    /// Control never types a character, so a key with Control held is always a
    /// shortcut (macOS); otherwise Control counts only when the layout gives no
    /// printable character for the held Control, Alt and Shift state (Windows).
    pub ctrl_never_types: bool,
    /// Left Alt alone (with or without Shift) makes a shortcut (Windows menus); off
    /// where Alt types characters (macOS Option).
    pub left_alt_alone: bool,
}

impl ShortcutPolicy {
    /// macOS: Command and Control never type, Option alone never counts.
    pub const COMMAND_KEYS: ShortcutPolicy = ShortcutPolicy {
        ctrl_never_types: true,
        left_alt_alone: false,
    };
    /// Windows: Control counts when the layout types nothing printable, left Alt
    /// alone counts.
    pub const CONTROL_KEYS: ShortcutPolicy = ShortcutPolicy {
        ctrl_never_types: false,
        left_alt_alone: true,
    };
}

/// One key press as an adapter saw it, in neutral terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    /// Which key.
    pub key: KeyCode,
    /// The modifiers held, as the adapter trusts them (decision 3, "Modifiers cannot
    /// stick or arrive early").
    pub mods: Modifiers,
    /// The held Control, Alt and Shift state types a character on this layout (a
    /// printable one, or a dead key). Only read when Control is held and
    /// [`ShortcutPolicy::ctrl_never_types`] is off.
    pub types_char: bool,
    /// The key is in a numpad position (Windows: a scan code without the E0 prefix in
    /// the numpad block, whatever NumLock makes of it), where Alt codes are typed.
    pub numpad_position: bool,
    /// The character the current layout gives the key without modifiers, for showing.
    pub base: Option<char>,
}

/// Whether `ch` is a printable character: not a C0 or C1 control character, not DEL.
pub const fn is_printable(ch: char) -> bool {
    let c = ch as u32;
    !(c < 0x20 || (c >= 0x7F && c <= 0x9F))
}

/// The pure rule (decision 3) for one key-down, before the repeat and Alt-numpad state
/// of [`ShortcutFilter`]: whether it is a shortcut.
pub const fn is_shortcut(policy: ShortcutPolicy, press: &KeyPress) -> bool {
    let key = press.key;
    let mods = press.mods;
    if key.is_modifier() {
        return false;
    }
    if mods.any(Modifiers::META) {
        return true;
    }
    if mods.any(Modifiers::CTRL) && (policy.ctrl_never_types || !press.types_char) {
        return true;
    }
    if policy.left_alt_alone
        && mods.any(Modifiers::LEFT_ALT)
        && !mods.any(Modifiers::RIGHT_ALT)
        && !mods.any(Modifiers::CTRL)
    {
        return true;
    }
    key.is_function() || key.is_navigation()
}

/// What the filter lets out of the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyVerdict {
    /// Push a key-down of this shortcut.
    Down,
    /// Push a key-up: the matching key-down was pushed.
    Up,
    /// Push nothing.
    Drop,
}

/// The adapter-side state of the rule: a fixed key-down bitset (repeats are dropped,
/// a key-up only follows a pushed key-down) and the Alt-numpad latch. Fixed size, no
/// allocation; lives on the adapter's listener thread.
#[derive(Debug, Clone, Default)]
pub struct ShortcutFilter {
    down: [u64; 4],
    pushed: [u64; 4],
    /// A numpad-position key was dropped during the current Alt hold: nothing more is
    /// pushed until Alt is released (hex Alt codes continue with letter keys).
    alt_latched: bool,
}

const fn bit(key: KeyCode) -> (usize, u64) {
    ((key.0 >> 6) as usize, 1 << (key.0 & 63))
}

impl ShortcutFilter {
    /// A filter with no key down.
    pub const fn new() -> Self {
        Self {
            down: [0; 4],
            pushed: [0; 4],
            alt_latched: false,
        }
    }

    /// Forgets every key (a subscription opens, the session locks, the secure desktop
    /// shows): nothing pushed before gets a key-up.
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Whether any pushed shortcut has not had its key-up yet.
    pub fn holds_shortcut(&self) -> bool {
        self.pushed.iter().any(|w| *w != 0)
    }

    /// A key went down.
    pub fn key_down(&mut self, policy: ShortcutPolicy, press: &KeyPress) -> KeyVerdict {
        let (word, mask) = bit(press.key);
        let repeat = self.down[word] & mask != 0;
        self.down[word] |= mask;
        if !press.mods.any(Modifiers::ALT) {
            self.alt_latched = false;
        }
        if repeat || press.key.is_modifier() {
            return KeyVerdict::Drop;
        }
        if press.mods.any(Modifiers::ALT) && (press.numpad_position || self.alt_latched) {
            self.alt_latched = true;
            return KeyVerdict::Drop;
        }
        if !is_shortcut(policy, press) {
            return KeyVerdict::Drop;
        }
        self.pushed[word] |= mask;
        KeyVerdict::Down
    }

    /// A key went up; `mods` are the modifiers still held.
    pub fn key_up(&mut self, key: KeyCode, mods: Modifiers) -> KeyVerdict {
        let (word, mask) = bit(key);
        self.down[word] &= !mask;
        if !mods.any(Modifiers::ALT) {
            self.alt_latched = false;
        }
        if self.pushed[word] & mask == 0 {
            return KeyVerdict::Drop;
        }
        self.pushed[word] &= !mask;
        KeyVerdict::Up
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: ShortcutPolicy = ShortcutPolicy::CONTROL_KEYS;
    const MAC: ShortcutPolicy = ShortcutPolicy::COMMAND_KEYS;

    fn press(key: KeyCode, mods: Modifiers) -> KeyPress {
        KeyPress {
            key,
            mods,
            types_char: false,
            numpad_position: false,
            base: None,
        }
    }

    fn letter(ch: char) -> KeyCode {
        KeyCode(KeyCode::A.0 + (ch as u8 - b'a'))
    }

    fn typing(mut p: KeyPress) -> KeyPress {
        p.types_char = true;
        p
    }

    fn numpad(mut p: KeyPress) -> KeyPress {
        p.numpad_position = true;
        p
    }

    /// One fresh filter per case: (policy, press, expected down verdict).
    #[test]
    fn decision_3_table() {
        let altgr = Modifiers::RIGHT_ALT | Modifiers::LEFT_CTRL; // how Windows reports AltGr
        let ctrl_alt = Modifiers::LEFT_CTRL | Modifiers::LEFT_ALT;
        let cases: &[(&str, ShortcutPolicy, KeyPress, KeyVerdict)] = &[
            // AltGr on an AltGr layout types `@` (Turkish, German Q): never shown.
            (
                "AltGr+Q",
                WIN,
                typing(press(letter('q'), altgr)),
                KeyVerdict::Drop,
            ),
            // Left Ctrl + left Alt also acts as AltGr.
            (
                "LCtrl+LAlt+Q on AltGr layout",
                WIN,
                typing(press(letter('q'), ctrl_alt)),
                KeyVerdict::Drop,
            ),
            // The same combination on a layout where it types nothing is a shortcut.
            (
                "Ctrl+Alt+Q, no character",
                WIN,
                press(letter('q'), ctrl_alt),
                KeyVerdict::Down,
            ),
            // Ctrl+C gives U+0003, not printable: the adapter reports types_char false.
            (
                "Ctrl+C",
                WIN,
                press(letter('c'), Modifiers::LEFT_CTRL),
                KeyVerdict::Down,
            ),
            // A dead key at a Ctrl+Alt position counts as typing.
            (
                "dead key at Ctrl+Alt",
                WIN,
                typing(press(KeyCode(0x2F), ctrl_alt)),
                KeyVerdict::Drop,
            ),
            (
                "Cmd+K",
                MAC,
                press(letter('k'), Modifiers::LEFT_META),
                KeyVerdict::Down,
            ),
            (
                "Ctrl+Cmd+K",
                MAC,
                press(letter('k'), Modifiers::LEFT_META | Modifiers::LEFT_CTRL),
                KeyVerdict::Down,
            ),
            // macOS Control: the layout may give a character, it still never types.
            (
                "mac Ctrl+A",
                MAC,
                typing(press(letter('a'), Modifiers::LEFT_CTRL)),
                KeyVerdict::Down,
            ),
            (
                "Win+E",
                WIN,
                press(letter('e'), Modifiers::LEFT_META),
                KeyVerdict::Down,
            ),
            (
                "Win+Shift+S",
                WIN,
                press(letter('s'), Modifiers::LEFT_META | Modifiers::LEFT_SHIFT),
                KeyVerdict::Down,
            ),
            // Option alone, with or without Shift, types characters on macOS.
            (
                "Option+E",
                MAC,
                typing(press(letter('e'), Modifiers::LEFT_ALT)),
                KeyVerdict::Drop,
            ),
            (
                "Option+Shift+K",
                MAC,
                press(letter('k'), Modifiers::LEFT_ALT | Modifiers::LEFT_SHIFT),
                KeyVerdict::Drop,
            ),
            (
                "Alt+F (menu)",
                WIN,
                press(letter('f'), Modifiers::LEFT_ALT),
                KeyVerdict::Down,
            ),
            // Right Alt alone is AltGr or plain Alt: not the left-Alt bullet.
            (
                "RAlt+F",
                WIN,
                press(letter('f'), Modifiers::RIGHT_ALT),
                KeyVerdict::Drop,
            ),
            // Alt codes: numpad digits under either Alt, NumLock on (keypad codes) or off
            // (navigation codes in numpad positions).
            (
                "LAlt+Num1",
                WIN,
                numpad(press(KeyCode::KEYPAD_1, Modifiers::LEFT_ALT)),
                KeyVerdict::Drop,
            ),
            (
                "RAlt+Num1",
                WIN,
                numpad(press(KeyCode::KEYPAD_1, Modifiers::RIGHT_ALT)),
                KeyVerdict::Drop,
            ),
            (
                "LAlt+End (Num1, NumLock off)",
                WIN,
                numpad(press(KeyCode::END, Modifiers::LEFT_ALT)),
                KeyVerdict::Drop,
            ),
            // The arrow cluster's End (E0 prefix) is no numpad position.
            (
                "Alt+End",
                WIN,
                press(KeyCode::END, Modifiers::LEFT_ALT),
                KeyVerdict::Down,
            ),
            (
                "F5",
                WIN,
                press(KeyCode(0x3E), Modifiers::NONE),
                KeyVerdict::Down,
            ),
            (
                "F13",
                MAC,
                press(KeyCode(0x68), Modifiers::NONE),
                KeyVerdict::Down,
            ),
            (
                "Esc",
                MAC,
                press(KeyCode::ESCAPE, Modifiers::NONE),
                KeyVerdict::Down,
            ),
            (
                "Left",
                WIN,
                press(KeyCode::LEFT, Modifiers::SHIFT),
                KeyVerdict::Down,
            ),
        ];
        check_table(cases);
    }

    /// The rest of the table: plain typing, the editing keys and modifiers alone.
    #[test]
    fn decision_3_table_never_shown() {
        let cases: &[(&str, ShortcutPolicy, KeyPress, KeyVerdict)] = &[
            // Plain typing and the editing keys alone are never shown.
            (
                "a",
                WIN,
                typing(press(letter('a'), Modifiers::NONE)),
                KeyVerdict::Drop,
            ),
            (
                "Shift+A",
                WIN,
                typing(press(letter('a'), Modifiers::LEFT_SHIFT)),
                KeyVerdict::Drop,
            ),
            (
                "Enter",
                WIN,
                press(KeyCode::ENTER, Modifiers::NONE),
                KeyVerdict::Drop,
            ),
            (
                "Tab",
                MAC,
                press(KeyCode::TAB, Modifiers::NONE),
                KeyVerdict::Drop,
            ),
            (
                "Backspace",
                WIN,
                press(KeyCode::BACKSPACE, Modifiers::NONE),
                KeyVerdict::Drop,
            ),
            (
                "Delete",
                WIN,
                press(KeyCode::DELETE, Modifiers::NONE),
                KeyVerdict::Drop,
            ),
            (
                "Space",
                MAC,
                press(KeyCode::SPACE, Modifiers::NONE),
                KeyVerdict::Drop,
            ),
            (
                "Ctrl alone",
                WIN,
                press(KeyCode::LEFT_CTRL, Modifiers::LEFT_CTRL),
                KeyVerdict::Drop,
            ),
            (
                "Cmd alone",
                MAC,
                press(KeyCode::LEFT_META, Modifiers::LEFT_META),
                KeyVerdict::Drop,
            ),
        ];
        check_table(cases);
    }

    /// Runs table cases, one fresh filter each.
    fn check_table(cases: &[(&str, ShortcutPolicy, KeyPress, KeyVerdict)]) {
        for (name, policy, p, want) in cases {
            let mut f = ShortcutFilter::new();
            assert_eq!(f.key_down(*policy, p), *want, "{name}");
        }
    }

    #[test]
    fn a_repeat_is_dropped_and_one_key_up_follows() {
        let mut f = ShortcutFilter::new();
        let p = press(letter('z'), Modifiers::LEFT_CTRL);
        assert_eq!(f.key_down(WIN, &p), KeyVerdict::Down);
        assert_eq!(f.key_down(WIN, &p), KeyVerdict::Drop);
        assert!(f.holds_shortcut());
        assert_eq!(f.key_up(p.key, Modifiers::LEFT_CTRL), KeyVerdict::Up);
        assert_eq!(f.key_up(p.key, Modifiers::LEFT_CTRL), KeyVerdict::Drop);
        assert!(!f.holds_shortcut());
        // Pressed again: a new shortcut.
        assert_eq!(f.key_down(WIN, &p), KeyVerdict::Down);
    }

    #[test]
    fn a_plain_keys_release_is_never_pushed() {
        let mut f = ShortcutFilter::new();
        let a = typing(press(letter('a'), Modifiers::NONE));
        assert_eq!(f.key_down(WIN, &a), KeyVerdict::Drop);
        // Ctrl pressed while `a` is held, then `a` released: still a plain key.
        assert_eq!(f.key_up(a.key, Modifiers::LEFT_CTRL), KeyVerdict::Drop);
    }

    /// A missed Ctrl release: the adapter trusts a modifier only when its tracked and
    /// its async state agree, so it passes no Ctrl; the next plain key is plain.
    #[test]
    fn a_missed_ctrl_release_makes_no_shortcut() {
        let mut f = ShortcutFilter::new();
        assert_eq!(
            f.key_down(WIN, &press(letter('c'), Modifiers::LEFT_CTRL)),
            KeyVerdict::Down
        );
        // Ctrl's key-up never came; the adapter's agreement check clears it.
        let next = typing(press(letter('x'), Modifiers::NONE));
        assert_eq!(f.key_down(WIN, &next), KeyVerdict::Drop);
        assert_eq!(f.key_up(next.key, Modifiers::NONE), KeyVerdict::Drop);
    }

    /// A Ctrl pressed just after a plain key: the plain key's down had no Ctrl, and its
    /// up is not pushed even though Ctrl is held by then.
    #[test]
    fn a_ctrl_pressed_just_after_a_plain_key_does_not_count() {
        let mut f = ShortcutFilter::new();
        let x = typing(press(letter('x'), Modifiers::NONE));
        assert_eq!(f.key_down(WIN, &x), KeyVerdict::Drop);
        assert_eq!(
            f.key_down(WIN, &press(KeyCode::LEFT_CTRL, Modifiers::LEFT_CTRL)),
            KeyVerdict::Drop
        );
        assert_eq!(f.key_up(x.key, Modifiers::LEFT_CTRL), KeyVerdict::Drop);
    }

    /// Hex Alt codes: Alt, numpad `+`, then letters. Once a numpad key is dropped,
    /// nothing more is pushed until Alt is released.
    #[test]
    fn a_hex_alt_code_never_shows() {
        let mut f = ShortcutFilter::new();
        let alt = Modifiers::LEFT_ALT;
        assert_eq!(
            f.key_down(WIN, &numpad(press(KeyCode(0x57), alt))),
            KeyVerdict::Drop
        );
        f.key_up(KeyCode(0x57), alt);
        for ch in ['e', '9'] {
            let key = if ch == 'e' {
                letter('e')
            } else {
                KeyCode(0x26)
            };
            assert_eq!(f.key_down(WIN, &press(key, alt)), KeyVerdict::Drop, "{ch}");
            f.key_up(key, alt);
        }
        // Alt released: the latch clears, Alt+F counts again.
        f.key_up(KeyCode::LEFT_ALT, Modifiers::NONE);
        assert_eq!(f.key_down(WIN, &press(letter('f'), alt)), KeyVerdict::Down);
    }

    #[test]
    fn clear_forgets_pushed_keys() {
        let mut f = ShortcutFilter::new();
        let p = press(KeyCode::F1, Modifiers::NONE);
        assert_eq!(f.key_down(WIN, &p), KeyVerdict::Down);
        f.clear();
        assert!(!f.holds_shortcut());
        assert_eq!(f.key_up(p.key, Modifiers::NONE), KeyVerdict::Drop);
    }

    #[test]
    fn printable() {
        assert!(!is_printable('\u{3}'));
        assert!(!is_printable('\u{7f}'));
        assert!(!is_printable('\u{85}'));
        assert!(is_printable('@'));
        assert!(is_printable('é'));
    }

    #[test]
    fn key_classes() {
        assert!(KeyCode::F1.is_function() && KeyCode::F24.is_function());
        assert!(!KeyCode::PRINT_SCREEN.is_function());
        assert!(KeyCode::ESCAPE.is_navigation() && KeyCode::UP.is_navigation());
        assert!(!KeyCode::DELETE.is_navigation());
        assert_eq!(KeyCode::RIGHT_ALT.modifier(), Modifiers::RIGHT_ALT);
        assert_eq!(KeyCode::LEFT_META.modifier(), Modifiers::LEFT_META);
        assert!(KeyCode::KEYPAD_1.is_keypad() && !KeyCode::UP.is_keypad());
    }
}
