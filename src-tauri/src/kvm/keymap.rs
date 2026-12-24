//! Pure-Rust USB HID Usage Page 0x07 bidirectional key mapping between macOS
//! virtual keycodes (`CGKeyCode`) and Windows PS/2 Set-1 scancodes, plus
//! cross-OS `Cmd ↔ Ctrl` auto-swapping, hotkey chord matching, and scroll feel
//! normalization.

use std::collections::HashSet;

use engine::KvmOs;

// Standard USB HID Usage Page 0x07 Modifier usages.
pub const HID_LCTRL: u16 = 0xE0;
pub const HID_LSHIFT: u16 = 0xE1;
pub const HID_LALT: u16 = 0xE2;
pub const HID_LGUI: u16 = 0xE3;
pub const HID_RCTRL: u16 = 0xE4;
pub const HID_RSHIFT: u16 = 0xE5;
pub const HID_RALT: u16 = 0xE6;
pub const HID_RGUI: u16 = 0xE7;
pub const HID_ESCAPE: u16 = 0x29;
#[allow(dead_code)]
pub const HID_CAPSLOCK: u16 = 0x39;

/// Table row: `(hid_usage, macos_keycode, win_scancode, win_extended)`.
const KEYMAP_TABLE: &[(u16, u16, u16, bool)] = &[
    // Letters A-Z
    (0x04, 0x00, 0x1E, false), // A
    (0x05, 0x0B, 0x30, false), // B
    (0x06, 0x08, 0x2E, false), // C
    (0x07, 0x02, 0x20, false), // D
    (0x08, 0x0E, 0x12, false), // E
    (0x09, 0x03, 0x21, false), // F
    (0x0A, 0x05, 0x22, false), // G
    (0x0B, 0x04, 0x23, false), // H
    (0x0C, 0x22, 0x17, false), // I
    (0x0D, 0x26, 0x24, false), // J
    (0x0E, 0x28, 0x25, false), // K
    (0x0F, 0x25, 0x26, false), // L
    (0x10, 0x2E, 0x32, false), // M
    (0x11, 0x2D, 0x31, false), // N
    (0x12, 0x1F, 0x18, false), // O
    (0x13, 0x23, 0x19, false), // P
    (0x14, 0x0C, 0x10, false), // Q
    (0x15, 0x0F, 0x13, false), // R
    (0x16, 0x01, 0x1F, false), // S
    (0x17, 0x11, 0x14, false), // T
    (0x18, 0x20, 0x16, false), // U
    (0x19, 0x09, 0x2F, false), // V
    (0x1A, 0x0D, 0x11, false), // W
    (0x1B, 0x07, 0x2D, false), // X
    (0x1C, 0x10, 0x15, false), // Y
    (0x1D, 0x06, 0x2C, false), // Z
    // Number row 1-9, 0
    (0x1E, 0x12, 0x02, false), // 1
    (0x1F, 0x13, 0x03, false), // 2
    (0x20, 0x14, 0x04, false), // 3
    (0x21, 0x15, 0x05, false), // 4
    (0x22, 0x17, 0x06, false), // 5
    (0x23, 0x16, 0x07, false), // 6
    (0x24, 0x1A, 0x08, false), // 7
    (0x25, 0x1C, 0x09, false), // 8
    (0x26, 0x19, 0x0A, false), // 9
    (0x27, 0x1D, 0x0B, false), // 0
    // Control & punctuation
    (0x28, 0x24, 0x1C, false), // Enter
    (0x29, 0x35, 0x01, false), // Escape
    (0x2A, 0x33, 0x0E, false), // Backspace
    (0x2B, 0x30, 0x0F, false), // Tab
    (0x2C, 0x31, 0x39, false), // Space
    (0x2D, 0x1B, 0x0C, false), // Minus
    (0x2E, 0x18, 0x0D, false), // Equal
    (0x2F, 0x21, 0x1A, false), // LeftBracket
    (0x30, 0x1E, 0x1B, false), // RightBracket
    (0x31, 0x2A, 0x2B, false), // Backslash
    (0x33, 0x29, 0x27, false), // Semicolon
    (0x34, 0x27, 0x28, false), // Quote
    (0x35, 0x32, 0x29, false), // Grave
    (0x36, 0x2B, 0x33, false), // Comma
    (0x37, 0x2F, 0x34, false), // Period
    (0x38, 0x2C, 0x35, false), // Slash
    (0x39, 0x39, 0x3A, false), // CapsLock
    // Function keys F1-F12
    (0x3A, 0x7A, 0x3B, false), // F1
    (0x3B, 0x78, 0x3C, false), // F2
    (0x3C, 0x63, 0x3D, false), // F3
    (0x3D, 0x76, 0x3E, false), // F4
    (0x3E, 0x60, 0x3F, false), // F5
    (0x3F, 0x61, 0x40, false), // F6
    (0x40, 0x62, 0x41, false), // F7
    (0x41, 0x64, 0x42, false), // F8
    (0x42, 0x65, 0x43, false), // F9
    (0x43, 0x6D, 0x44, false), // F10
    (0x44, 0x67, 0x57, false), // F11
    (0x45, 0x6F, 0x58, false), // F12
    // Navigation cluster
    (0x46, 0x69, 0x37, true), // PrintScreen / F13
    (0x49, 0x72, 0x52, true), // Insert / Help
    (0x4A, 0x73, 0x47, true), // Home
    (0x4B, 0x74, 0x49, true), // PageUp
    (0x4C, 0x75, 0x53, true), // Delete (Forward)
    (0x4D, 0x77, 0x4F, true), // End
    (0x4E, 0x79, 0x51, true), // PageDown
    (0x4F, 0x7C, 0x4D, true), // ArrowRight
    (0x50, 0x7B, 0x4B, true), // ArrowLeft
    (0x51, 0x7D, 0x50, true), // ArrowDown
    (0x52, 0x7E, 0x48, true), // ArrowUp
    // Numpad
    (0x53, 0x47, 0x45, false), // NumLock / Clear
    (0x54, 0x4B, 0x35, true),  // KP Divide
    (0x55, 0x43, 0x37, false), // KP Multiply
    (0x56, 0x4E, 0x4A, false), // KP Minus
    (0x57, 0x45, 0x4E, false), // KP Plus
    (0x58, 0x4C, 0x1C, true),  // KP Enter
    (0x59, 0x53, 0x4F, false), // KP 1
    (0x5A, 0x54, 0x50, false), // KP 2
    (0x5B, 0x55, 0x51, false), // KP 3
    (0x5C, 0x56, 0x4B, false), // KP 4
    (0x5D, 0x57, 0x4C, false), // KP 5
    (0x5E, 0x58, 0x4D, false), // KP 6
    (0x5F, 0x59, 0x47, false), // KP 7
    (0x60, 0x5B, 0x48, false), // KP 8
    (0x61, 0x5C, 0x49, false), // KP 9
    (0x62, 0x52, 0x52, false), // KP 0
    (0x63, 0x41, 0x53, false), // KP Decimal
    // Modifiers
    (HID_LCTRL, 0x3B, 0x1D, false),
    (HID_LSHIFT, 0x38, 0x2A, false),
    (HID_LALT, 0x3A, 0x38, false),
    (HID_LGUI, 0x37, 0x5B, true),
    (HID_RCTRL, 0x3E, 0x1D, true),
    (HID_RSHIFT, 0x3C, 0x36, false),
    (HID_RALT, 0x3D, 0x38, true),
    (HID_RGUI, 0x36, 0x5C, true),
];

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn macos_keycode_to_hid(keycode: u16) -> Option<u16> {
    KEYMAP_TABLE
        .iter()
        .find(|(_, mac, _, _)| *mac == keycode)
        .map(|(hid, _, _, _)| *hid)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn hid_to_macos_keycode(hid: u16) -> Option<u16> {
    KEYMAP_TABLE
        .iter()
        .find(|(h, _, _, _)| *h == hid)
        .map(|(_, mac, _, _)| *mac)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn windows_scancode_to_hid(scancode: u16, extended: bool) -> Option<u16> {
    // Windows WH_KEYBOARD_LL frequently sets LLKHF_EXTENDED on Right Shift
    // (scancode 0x36) even though PS/2 Set-1 encodes it without an E0 prefix.
    if scancode == 0x36 {
        return Some(HID_RSHIFT);
    }
    KEYMAP_TABLE
        .iter()
        .find(|(_, _, sc, ext)| *sc == scancode && *ext == extended)
        .map(|(hid, _, _, _)| *hid)
}

/// Fallback mapping from Win32 `KBDLLHOOKSTRUCT.vkCode` when a keyboard driver,
/// IME, or virtual input omits a standard PS/2 scancode. Uses `extended` to
/// disambiguate generic `VK_CONTROL`/`VK_MENU` right-side modifiers.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn windows_vk_fallback_to_hid_with_extended(vk_code: u32, extended: bool) -> Option<u16> {
    match vk_code {
        0xA0 | 0x10 => Some(HID_LSHIFT), // VK_LSHIFT / VK_SHIFT
        0xA1 => Some(HID_RSHIFT),        // VK_RSHIFT
        0xA2 => Some(HID_LCTRL),         // VK_LCONTROL
        0xA3 => Some(HID_RCTRL),         // VK_RCONTROL
        0x11 => Some(if extended { HID_RCTRL } else { HID_LCTRL }), // VK_CONTROL
        0xA4 => Some(HID_LALT),          // VK_LMENU
        0xA5 => Some(HID_RALT),          // VK_RMENU
        0x12 => Some(if extended { HID_RALT } else { HID_LALT }), // VK_MENU
        0x5B => Some(HID_LGUI),          // VK_LWIN
        0x5C => Some(HID_RGUI),          // VK_RWIN
        0x0D => Some(0x28),              // VK_RETURN
        _ => None,
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn windows_vk_fallback_to_hid(vk_code: u32) -> Option<u16> {
    windows_vk_fallback_to_hid_with_extended(vk_code, false)
}

/// Returns true if the USB HID usage represents a left/right modifier key.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn is_modifier_hid(hid: u16) -> bool {
    matches!(
        hid,
        HID_LCTRL | HID_LSHIFT | HID_LALT | HID_LGUI | HID_RCTRL | HID_RSHIFT | HID_RALT | HID_RGUI
    )
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn hid_to_windows_scancode(hid: u16) -> Option<(u16, bool)> {
    KEYMAP_TABLE
        .iter()
        .find(|(h, _, _, _)| *h == hid)
        .map(|(_, _, sc, ext)| (*sc, *ext))
}

/// Applies cross-OS `Cmd ↔ Ctrl` auto-swapping when enabled and controlling
/// across macOS ↔ Windows. Android touchpad shortcuts already target the
/// destination OS modifier directly, so they bypass swapping.
pub fn remap_hid_for_os(hid: u16, source_os: KvmOs, target_os: KvmOs, swap_cmd_ctrl: bool) -> u16 {
    if !swap_cmd_ctrl
        || !matches!(
            (source_os, target_os),
            (KvmOs::Macos, KvmOs::Windows) | (KvmOs::Windows, KvmOs::Macos)
        )
    {
        return hid;
    }
    match hid {
        HID_LCTRL => HID_LGUI,
        HID_LGUI => HID_LCTRL,
        HID_RCTRL => HID_RGUI,
        HID_RGUI => HID_RCTRL,
        other => other,
    }
}

/// Parsed hotkey chord (e.g. `Ctrl+Alt+S` or `Ctrl+Alt+Shift+Esc`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub gui: bool,
    pub key_hid: u16,
}

impl HotkeyChord {
    pub fn parse(spec: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut gui = false;
        let mut key_hid = None;

        for token in spec.split('+').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" | "option" | "opt" => alt = true,
                "shift" => shift = true,
                "cmd" | "command" | "meta" | "super" | "win" => gui = true,
                other => {
                    key_hid = parse_key_name_to_hid(other);
                }
            }
        }

        Some(Self {
            ctrl,
            alt,
            shift,
            gui,
            key_hid: key_hid?,
        })
    }

    /// Returns true if pressing `pressed_hid` while `held` modifiers are active
    /// completes this chord.
    pub fn matches(&self, held: &HashSet<u16>, pressed_hid: u16) -> bool {
        if pressed_hid != self.key_hid {
            return false;
        }
        let has_ctrl = held.contains(&HID_LCTRL) || held.contains(&HID_RCTRL);
        let has_alt = held.contains(&HID_LALT) || held.contains(&HID_RALT);
        let has_shift = held.contains(&HID_LSHIFT) || held.contains(&HID_RSHIFT);
        let has_gui = held.contains(&HID_LGUI) || held.contains(&HID_RGUI);

        has_ctrl == self.ctrl
            && has_alt == self.alt
            && has_shift == self.shift
            && has_gui == self.gui
    }
}

fn parse_key_name_to_hid(name: &str) -> Option<u16> {
    if name.len() == 1 {
        let b = name.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some(0x04 + (b - b'a') as u16);
        }
        if (b'1'..=b'9').contains(&b) {
            return Some(0x1E + (b - b'1') as u16);
        }
        if b == b'0' {
            return Some(0x27);
        }
    }
    match name {
        "esc" | "escape" => Some(HID_ESCAPE),
        "enter" | "return" => Some(0x28),
        "space" => Some(0x2C),
        "tab" => Some(0x2B),
        "backspace" => Some(0x2A),
        "delete" | "del" => Some(0x4C),
        "f1" => Some(0x3A),
        "f2" => Some(0x3B),
        "f3" => Some(0x3C),
        "f4" => Some(0x3D),
        "f5" => Some(0x3E),
        "f6" => Some(0x3F),
        "f7" => Some(0x40),
        "f8" => Some(0x41),
        "f9" => Some(0x42),
        "f10" => Some(0x43),
        "f11" => Some(0x44),
        "f12" => Some(0x45),
        "left" => Some(0x50),
        "right" => Some(0x4F),
        "up" => Some(0x52),
        "down" => Some(0x51),
        _ => None,
    }
}

/// Normalizes scroll deltas so the controlled screen follows the controller's
/// scroll feel by default while honoring user-configured invert & speed controls.
pub fn normalize_scroll(
    dx: f64,
    dy: f64,
    precise: bool,
    source_os: KvmOs,
    target_os: KvmOs,
    invert: bool,
    speed: f64,
) -> (f64, f64) {
    let clamped_speed = if speed.is_finite() {
        speed.clamp(0.5, 3.0)
    } else {
        1.0
    };
    let sign = if invert { -1.0 } else { 1.0 };

    // Bridge pixel/point-like macOS trackpad deltas vs Windows WHEEL_DELTA (120) units.
    let cross_scale = match (source_os, target_os, precise) {
        // macOS smooth trackpad (pixels) -> Windows WHEEL_DELTA ticks
        (KvmOs::Macos, KvmOs::Windows, true) => 4.5,
        // macOS notched mouse wheel -> Windows WHEEL_DELTA ticks
        (KvmOs::Macos, KvmOs::Windows, false) => 40.0,
        // Windows WHEEL_DELTA (120 per notch) -> macOS points/lines
        (KvmOs::Windows, KvmOs::Macos, false) => 1.0 / 30.0,
        (KvmOs::Windows, KvmOs::Macos, true) => 0.25,
        _ => 1.0,
    };

    let factor = sign * clamped_speed * cross_scale;
    (
        (dx * factor).clamp(-16_384.0, 16_384.0),
        (dy * factor).clamp(-16_384.0, 16_384.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_macos_and_windows_keycodes_through_hid() {
        for &(hid, mac, sc, ext) in KEYMAP_TABLE {
            assert_eq!(
                macos_keycode_to_hid(mac),
                Some(hid),
                "mac -> hid for {hid:#x}"
            );
            assert_eq!(
                hid_to_macos_keycode(hid),
                Some(mac),
                "hid -> mac for {hid:#x}"
            );
            assert_eq!(
                windows_scancode_to_hid(sc, ext),
                Some(hid),
                "win -> hid for {hid:#x}"
            );
            assert_eq!(
                hid_to_windows_scancode(hid),
                Some((sc, ext)),
                "hid -> win for {hid:#x}"
            );
        }
    }

    #[test]
    fn swaps_cmd_and_ctrl_only_across_different_oses_when_enabled() {
        assert_eq!(
            remap_hid_for_os(HID_LGUI, KvmOs::Macos, KvmOs::Windows, true),
            HID_LCTRL
        );
        assert_eq!(
            remap_hid_for_os(HID_LCTRL, KvmOs::Macos, KvmOs::Windows, true),
            HID_LGUI
        );
        assert_eq!(
            remap_hid_for_os(HID_RGUI, KvmOs::Windows, KvmOs::Macos, true),
            HID_RCTRL
        );
        // Disabled: no swap
        assert_eq!(
            remap_hid_for_os(HID_LGUI, KvmOs::Macos, KvmOs::Windows, false),
            HID_LGUI
        );
        // Same OS: no swap
        assert_eq!(
            remap_hid_for_os(HID_LGUI, KvmOs::Macos, KvmOs::Macos, true),
            HID_LGUI
        );
        // Android controller: no swap (mobile shortcut bar targets destination OS directly)
        assert_eq!(
            remap_hid_for_os(HID_LGUI, KvmOs::Android, KvmOs::Windows, true),
            HID_LGUI
        );
        assert_eq!(
            remap_hid_for_os(HID_LCTRL, KvmOs::Android, KvmOs::Macos, true),
            HID_LCTRL
        );
    }

    #[test]
    fn parses_and_matches_quick_switch_and_panic_hotkeys() {
        let quick = HotkeyChord::parse("Ctrl+Alt+S").expect("parse quick switch");
        let panic = HotkeyChord::parse("Ctrl+Alt+Shift+Esc").expect("parse panic");

        let mut held = HashSet::from([HID_LCTRL, HID_LALT]);
        assert!(quick.matches(&held, 0x16)); // S
        assert!(!panic.matches(&held, HID_ESCAPE));

        held.insert(HID_LSHIFT);
        assert!(!quick.matches(&held, 0x16));
        assert!(panic.matches(&held, HID_ESCAPE));
    }

    #[test]
    fn normalizes_scroll_with_invert_and_speed() {
        let (dx, dy) = normalize_scroll(0.0, 10.0, true, KvmOs::Macos, KvmOs::Windows, false, 1.5);
        assert_eq!(dx, 0.0);
        assert!((dy - 67.5).abs() < 1e-6);

        let (_, inv_dy) =
            normalize_scroll(0.0, 10.0, true, KvmOs::Macos, KvmOs::Windows, true, 1.0);
        assert!((inv_dy + 45.0).abs() < 1e-6);
    }

    #[test]
    fn maps_windows_right_shift_regardless_of_extended_flag_and_vk_fallback() {
        assert_eq!(windows_scancode_to_hid(0x36, false), Some(HID_RSHIFT));
        assert_eq!(windows_scancode_to_hid(0x36, true), Some(HID_RSHIFT));
        assert_eq!(windows_vk_fallback_to_hid(0xA0), Some(HID_LSHIFT));
        assert_eq!(windows_vk_fallback_to_hid(0xA1), Some(HID_RSHIFT));
        assert_eq!(windows_vk_fallback_to_hid(0x0D), Some(0x28));
        assert!(is_modifier_hid(HID_LSHIFT));
        assert!(is_modifier_hid(HID_RSHIFT));
        assert!(is_modifier_hid(HID_LCTRL));
        assert!(is_modifier_hid(HID_RGUI));
        assert!(!is_modifier_hid(0x28)); // Enter
    }

    #[test]
    fn windows_vk_fallback_disambiguates_generic_ctrl_and_alt_by_extended_flag() {
        assert_eq!(
            windows_vk_fallback_to_hid_with_extended(0x11, false),
            Some(HID_LCTRL)
        );
        assert_eq!(
            windows_vk_fallback_to_hid_with_extended(0x11, true),
            Some(HID_RCTRL)
        );
        assert_eq!(
            windows_vk_fallback_to_hid_with_extended(0x12, false),
            Some(HID_LALT)
        );
        assert_eq!(
            windows_vk_fallback_to_hid_with_extended(0x12, true),
            Some(HID_RALT)
        );
    }
}
