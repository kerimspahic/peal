//! The global shortcut, ⌃⌥Space. Carbon's hot keys are the one system-wide
//! shortcut API that needs no Accessibility permission; AppKit's global event
//! monitors do.

use std::ffi::c_void;
use std::ptr::null_mut;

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
}

const KEYBOARD_EVENTS: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const SPACE: u32 = 49;
const CONTROL: u32 = 1 << 12;
const OPTION: u32 = 1 << 11;

/// Registered for the life of the process. If another app holds the
/// combination, the notch still opens on hover and click.
pub fn register() {
    unsafe {
        let target = GetApplicationEventTarget();
        let pressed = EventTypeSpec {
            class: KEYBOARD_EVENTS,
            kind: HOT_KEY_PRESSED,
        };
        let mut handler = null_mut();
        let status = InstallEventHandler(target, on_pressed, 1, &pressed, null_mut(), &mut handler);
        if status != 0 {
            eprintln!("peal-agent: no shortcut handler ({status})");
            return;
        }
        let id = HotKeyId {
            signature: u32::from_be_bytes(*b"peal"),
            id: 1,
        };
        let mut hot_key = null_mut();
        let status = RegisterEventHotKey(SPACE, CONTROL | OPTION, id, target, 0, &mut hot_key);
        if status != 0 {
            eprintln!("peal-agent: ⌃⌥Space is taken ({status}); no shortcut for the notch");
        }
    }
}

extern "C" fn on_pressed(_call: Ref, _event: Ref, _data: *mut c_void) -> OsStatus {
    crate::notch_event(crate::notch::Event::Shortcut);
    0
}
