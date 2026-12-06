//! The global shortcuts: ⌃⌥Space opens the notch, ⌃⌥N a new session, ⌃⌥W
//! wake me. Carbon's hot keys are the one system-wide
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
const SPACE: u32 = 49;
const N: u32 = 45;
const W: u32 = 13;
const OPEN: u32 = 1;
const NEW_SESSION: u32 = 2;
const WAKE: u32 = 3;
const CONTROL: u32 = 1 << 12;
const OPTION: u32 = 1 << 11;

/// Registered for the life of the process. If another app holds a
/// combination, the notch still opens on hover and click, and the tab on a
/// click.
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
        for (key, id, name) in [
            (SPACE, OPEN, "⌃⌥Space"),
            (N, NEW_SESSION, "⌃⌥N"),
            (W, WAKE, "⌃⌥W"),
        ] {
            let id = HotKeyId {
                signature: SIGNATURE,
                id,
            };
            let mut hot_key = null_mut();
            let status = RegisterEventHotKey(key, CONTROL | OPTION, id, target, 0, &mut hot_key);
            if status != 0 {
                eprintln!("peal-agent: {name} is taken ({status})");
            }
        }
    }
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
