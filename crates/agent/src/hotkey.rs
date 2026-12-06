//! The global shortcuts: by default ⌃⌥P opens the notch, ⌃⌥N a new
//! session, ⌃⌥W wake me; `shortcuts` in config.json changes them. Carbon's
//! hot keys are the one system-wide shortcut API that needs no Accessibility
//! permission; AppKit's global event monitors do.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::null_mut;

use crate::config::Shortcuts;

type OsStatus = i32;
type Ref = *mut c_void;

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

type Handler = extern "C" fn(Ref, Ref, *mut c_void) -> OsStatus;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> Ref;
    fn InstallEventHandler(
        target: Ref,
        handler: Handler,
        count: usize,
        types: *const EventTypeSpec,
        user_data: *mut c_void,
        out: *mut Ref,
    ) -> OsStatus;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: Ref,
        options: u32,
        out: *mut Ref,
    ) -> OsStatus;
    fn UnregisterEventHotKey(hot_key: Ref) -> OsStatus;
    fn GetEventParameter(
        event: Ref,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
    ) -> OsStatus;
}

const KEYBOARD_EVENTS: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const SIGNATURE: u32 = u32::from_be_bytes(*b"peal");
const OPEN: u32 = 1;
const NEW_SESSION: u32 = 2;
const WAKE: u32 = 3;
const COMMAND: u32 = 1 << 8;
const SHIFT: u32 = 1 << 9;
const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;

/// A key and its modifiers, as Carbon takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combo {
    key: u32,
    modifiers: u32,
}

/// Virtual key codes of the ANSI layout, by the character they type.
const KEYS: &[(&str, u32)] = &[
    ("a", 0),
    ("s", 1),
    ("d", 2),
    ("f", 3),
    ("h", 4),
    ("g", 5),
    ("z", 6),
    ("x", 7),
    ("c", 8),
    ("v", 9),
    ("b", 11),
    ("q", 12),
    ("w", 13),
    ("e", 14),
    ("r", 15),
    ("y", 16),
    ("t", 17),
    ("1", 18),
    ("2", 19),
    ("3", 20),
    ("4", 21),
    ("6", 22),
    ("5", 23),
    ("9", 25),
    ("7", 26),
    ("8", 28),
    ("0", 29),
    ("o", 31),
    ("u", 32),
    ("i", 34),
    ("p", 35),
    ("l", 37),
    ("j", 38),
    ("k", 40),
    ("n", 45),
    ("m", 46),
    ("`", 50),
    ("space", 49),
    ("return", 36),
    ("tab", 48),
    ("f1", 122),
    ("f2", 120),
    ("f3", 99),
    ("f4", 118),
    ("f5", 96),
    ("f6", 97),
    ("f7", 98),
    ("f8", 100),
    ("f9", 101),
    ("f10", 109),
    ("f11", 103),
    ("f12", 111),
];

/// `ctrl+opt+p`, `⌃⌥P` or `control-option-space`. At least one of control,
/// option and command, so a shortcut never takes a key you type with.
pub fn parse(text: &str) -> Option<Combo> {
    let text = text.trim().to_lowercase();
    let mut modifiers = 0;
    let mut rest = text.as_str();
    loop {
        rest = rest.trim_start_matches(['+', '-', ' ']);
        let found = [
            ("⌃", CONTROL),
            ("control", CONTROL),
            ("ctrl", CONTROL),
            ("⌥", OPTION),
            ("option", OPTION),
            ("opt", OPTION),
            ("alt", OPTION),
            ("⌘", COMMAND),
            ("command", COMMAND),
            ("cmd", COMMAND),
            ("⇧", SHIFT),
            ("shift", SHIFT),
        ]
        .into_iter()
        .find(|(name, _)| rest.starts_with(name) && rest.len() > name.len());
        let Some((name, modifier)) = found else { break };
        modifiers |= modifier;
        rest = &rest[name.len()..];
    }
    let key = KEYS.iter().find(|(name, _)| *name == rest)?.1;
    (modifiers & (CONTROL | OPTION | COMMAND) != 0).then_some(Combo { key, modifiers })
}

/// How a shortcut is written on screen, `⌃⌥P`; empty when it's off or
/// can't be read.
pub fn display(text: &str) -> String {
    let Some(combo) = parse(text) else {
        return String::new();
    };
    let mut shown = String::new();
    for (modifier, mark) in [(CONTROL, "⌃"), (OPTION, "⌥"), (SHIFT, "⇧"), (COMMAND, "⌘")] {
        if combo.modifiers & modifier != 0 {
            shown.push_str(mark);
        }
    }
    let name = KEYS
        .iter()
        .find(|(_, key)| *key == combo.key)
        .map_or("", |(name, _)| name);
    shown.push_str(&match name {
        "space" => "Space".to_string(),
        "return" => "↩".to_string(),
        "tab" => "⇥".to_string(),
        other => other.to_uppercase(),
    });
    shown
}

thread_local! {
    static REGISTERED: RefCell<Option<(Shortcuts, Vec<Ref>)>> = const { RefCell::new(None) };
}

/// Called at launch and whenever config.json changes; only a change
/// re-registers. If another app holds a combination, the notch still opens
/// on hover and click, and the tab on a click.
pub fn register(shortcuts: &Shortcuts) {
    REGISTERED.with_borrow_mut(|registered| unsafe {
        let target = GetApplicationEventTarget();
        match registered.take() {
            Some((same, hot_keys)) if same == *shortcuts => {
                *registered = Some((same, hot_keys));
                return;
            }
            Some((_, hot_keys)) => {
                for hot_key in hot_keys {
                    UnregisterEventHotKey(hot_key);
                }
            }
            None => {
                let pressed = EventTypeSpec {
                    class: KEYBOARD_EVENTS,
                    kind: HOT_KEY_PRESSED,
                };
                let mut handler = null_mut();
                let status =
                    InstallEventHandler(target, on_pressed, 1, &pressed, null_mut(), &mut handler);
                if status != 0 {
                    eprintln!("peal-agent: no shortcut handler ({status})");
                    return;
                }
            }
        }
        let mut hot_keys = Vec::new();
        for (text, id) in [
            (&shortcuts.open, OPEN),
            (&shortcuts.new_session, NEW_SESSION),
            (&shortcuts.wake, WAKE),
        ] {
            let Some(combo) = parse(text) else {
                if !text.trim().is_empty() {
                    eprintln!("peal-agent: can't read the shortcut {text:?}");
                }
                continue;
            };
            let id = HotKeyId {
                signature: SIGNATURE,
                id,
            };
            let mut hot_key = null_mut();
            let status =
                RegisterEventHotKey(combo.key, combo.modifiers, id, target, 0, &mut hot_key);
            if status == 0 {
                hot_keys.push(hot_key);
            } else {
                eprintln!("peal-agent: {} is taken ({status})", display(text));
            }
        }
        *registered = Some((shortcuts.clone(), hot_keys));
    });
}

extern "C" fn on_pressed(_call: Ref, event: Ref, _data: *mut c_void) -> OsStatus {
    let mut id = HotKeyId {
        signature: 0,
        id: 0,
    };
    let status = unsafe {
        GetEventParameter(
            event,
            DIRECT_OBJECT,
            HOT_KEY_ID,
            null_mut(),
            size_of::<HotKeyId>(),
            null_mut(),
            (&raw mut id).cast(),
        )
    };
    if status != 0 || id.signature != SIGNATURE {
        return 0;
    }
    crate::notch_event(match id.id {
        NEW_SESSION => crate::notch::Event::NewSession,
        WAKE => crate::notch::Event::Wake,
        _ => crate::notch::Event::Shortcut,
    });
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_read_in_words_or_marks_and_need_a_modifier() {
        let p = Some(Combo {
            key: 35,
            modifiers: CONTROL | OPTION,
        });
        assert_eq!(parse("ctrl+opt+p"), p);
        assert_eq!(parse("Control-Option-P"), p);
        assert_eq!(parse("⌃⌥P"), p);
        assert_eq!(parse(" ctrl + alt + p "), p);
        assert_eq!(parse("ctrl+opt+space").map(|c| c.key), Some(49));
        assert_eq!(
            parse("cmd+shift+f5").map(|c| c.modifiers),
            Some(COMMAND | SHIFT)
        );
        assert_eq!(parse("shift+p"), None);
        assert_eq!(parse("p"), None);
        assert_eq!(parse("ctrl+opt+"), None);
        assert_eq!(parse("ctrl+opt+ü"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn shortcuts_show_as_the_menus_write_them() {
        assert_eq!(display("ctrl+opt+p"), "⌃⌥P");
        assert_eq!(display("opt+ctrl+space"), "⌃⌥Space");
        assert_eq!(display("cmd+shift+k"), "⇧⌘K");
        assert_eq!(display(""), "");
        assert_eq!(display("nonsense"), "");
    }
}
