//! Key names and shortcut sentences (ADR-0273 decision 7). A key's name in chord text
//! (`PageUp`) is a stored format and stays as it is; these are the words a user reads
//! (`Page Up`, `Esc`). Symbols (`⌘`, `↩`, `←`) and letters are not translated.

messages! {
    /// The Space key.
    key_space = "key.space": "Space";
    /// The Enter key, where it has a name.
    key_enter = "key.enter": "Enter";
    /// The Escape key, where it has a name.
    key_escape = "key.escape": "Esc";
    /// The Tab key, where it has a name.
    key_tab = "key.tab": "Tab";
    /// The Backspace key, where it has a name.
    key_backspace = "key.backspace": "Backspace";
    /// The Delete key, where it has a name.
    key_delete = "key.delete": "Delete";
    /// The Insert key.
    key_insert = "key.insert": "Insert";
    /// The Home key.
    key_home = "key.home": "Home";
    /// The End key.
    key_end = "key.end": "End";
    /// The Page Up key.
    key_page_up = "key.page-up": "Page Up";
    /// The Page Down key.
    key_page_down = "key.page-down": "Page Down";
    /// The Control modifier on Windows and Linux.
    key_ctrl = "key.ctrl": "Ctrl";
    /// The Alt modifier.
    key_alt = "key.alt": "Alt";
    /// The Shift modifier.
    key_shift = "key.shift": "Shift";
    /// The Windows key, as a modifier.
    key_win = "key.win": "Win";
    /// The Super key, as a modifier on Linux.
    key_super = "key.super": "Super";
    /// A chord macOS keeps for itself.
    key_reason_mac_reserved = "key.reason.mac-reserved": "macOS uses this shortcut.";
    /// A chord with the Windows key.
    key_reason_win_meta = "key.reason.win-meta": "Windows keeps shortcuts with the Windows key.";
    /// A chord with the Super key.
    key_reason_super_meta = "key.reason.super-meta": "The desktop keeps shortcuts with the Super key.";
    /// A chord Windows keeps for itself.
    key_reason_win_reserved = "key.reason.win-reserved": "Windows uses this shortcut.";
    /// A chord the Linux desktop keeps for itself.
    key_reason_desktop_reserved = "key.reason.desktop-reserved": "The desktop uses this shortcut.";
    /// F21 to F24 as global shortcuts on macOS.
    key_reason_mac_no_high_f = "key.reason.mac-no-high-f": "macOS has no global shortcuts for F21 to F24.";
    /// What a global chord needs on macOS.
    key_reason_mac_global = "key.reason.mac-global": "A global shortcut needs Command or Control (or F13 to F20 alone).";
    /// What a global chord needs on Windows and Linux.
    key_reason_other_global = "key.reason.other-global": "A global shortcut needs Ctrl without Alt, or Alt with Shift (or F13 to F24 alone); Ctrl+Alt types characters on many layouts.";
    /// Option plus a typing key on macOS.
    key_reason_mac_option = "key.reason.mac-option": "Option with this key types a character; add Command or Control, or make it global.";
    /// A global chord that other apps commonly use.
    key_warn_common = "key.warn.common": "Other apps use this shortcut; while it is global they will not get it.";
    /// An earlier binding holds the chord.
    key_problem_conflict = "key.problem.conflict": "Also bound to {title}; this one does nothing.", title: Name;
    /// Global shortcuts do not exist here.
    key_problem_no_global = "key.problem.no-global": "Global shortcuts are not available on this system yet.";
    /// A command has too many shortcuts.
    key_problem_too_many = "key.problem.too-many": "A command has at most {max} shortcuts.", max: Int;
    /// Shift with a digit or punctuation key.
    key_reason_shift_layout = "key.reason.shift-layout": "Shift with this key types something else on other keyboard layouts; use another key.";
}
