//! Keeps the notch out of Space switches. A window on every Space still slides
//! out and back in when you swipe between Spaces, so the notch would vanish and
//! pop back while the camera housing it never moves. A window in a SkyLight
//! space of its own, raised above all others, isn't part of the swipe at all.
//!
//! Private API, looked up at run time: if a macOS release drops it, the notch
//! falls back to ordinary all-Spaces behaviour instead of Peal failing to launch.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2_app_kit::NSWindow;
use objc2_foundation::{NSArray, NSNumber};

type Connection = c_int;
type SpaceId = u64;
/// An `NSArray`, toll-free bridged to the `CFArrayRef` these functions take.
type CFArray = *const c_void;

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

struct Space {
    id: SpaceId,
    connection: Connection,
    add_windows: unsafe extern "C" fn(Connection, CFArray, CFArray),
}

static SPACE: OnceLock<Option<Space>> = OnceLock::new();

/// Moves `window` into Peal's own space, created on first use and kept for
/// the life of the process, since the notch is rebuilt when displays change.
pub fn pin(window: &NSWindow) {
    let Some(space) = SPACE.get_or_init(create).as_ref() else {
        eprintln!("peal-agent: no SkyLight spaces; the notch will blink on Space switches");
        return;
    };
    let windows = NSArray::from_retained_slice(&[NSNumber::new_isize(window.windowNumber())]);
    let spaces = NSArray::from_retained_slice(&[NSNumber::new_u64(space.id)]);
    unsafe { (space.add_windows)(space.connection, cf(&windows), cf(&spaces)) };
}

fn create() -> Option<Space> {
    let main_connection: unsafe extern "C" fn() -> Connection = lookup(c"CGSMainConnectionID")?;
    let space_create: unsafe extern "C" fn(Connection, c_int, *const c_void) -> SpaceId =
        lookup(c"CGSSpaceCreate")?;
    let set_level: unsafe extern "C" fn(Connection, SpaceId, c_int) =
        lookup(c"CGSSpaceSetAbsoluteLevel")?;
    let show_spaces: unsafe extern "C" fn(Connection, CFArray) = lookup(c"CGSShowSpaces")?;
    let add_windows = lookup(c"CGSAddWindowsToSpaces")?;

    unsafe {
        let connection = main_connection();
        // Flag 1 is what every known caller passes; other values give the
        // space desktop behaviour.
        let id = space_create(connection, 1, std::ptr::null());
        if id == 0 {
            return None;
        }
        set_level(connection, id, c_int::MAX);
        show_spaces(
            connection,
            cf(&NSArray::from_retained_slice(&[NSNumber::new_u64(id)])),
        );
        Some(Space {
            id,
            connection,
            add_windows,
        })
    }
}

/// `T` must be the function pointer type matching the symbol's C signature.
fn lookup<T: Copy>(name: &CStr) -> Option<T> {
    let symbol = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
    (!symbol.is_null()).then(|| unsafe { std::mem::transmute_copy(&symbol) })
}

fn cf(array: &Retained<NSArray<NSNumber>>) -> CFArray {
    Retained::as_ptr(array).cast()
}
