//! Keeping the Mac awake, the way `caffeinate` does: an IOKit power
//! assertion, held for as long as this value lives.

use std::ffi::c_void;

use objc2::rc::Retained;
use objc2_foundation::NSString;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        kind: *const c_void,
        level: u32,
        name: *const c_void,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

const ON: u32 = 255;

pub struct Assertion {
    id: u32,
    pub display: bool,
}

impl Assertion {
    /// `display` keeps the screen on as well; without it only the Mac stays
    /// awake, and the screen dims and locks as usual. A closed lid still
    /// sleeps either way.
    pub fn take(display: bool) -> Option<Self> {
        let kind = NSString::from_str(if display {
            "PreventUserIdleDisplaySleep"
        } else {
            "PreventUserIdleSystemSleep"
        });
        let name = NSString::from_str("Peal: keep awake");
        let mut id = 0;
        // NSString is toll-free bridged to the CFString IOKit takes.
        let status = unsafe {
            IOPMAssertionCreateWithName(
                Retained::as_ptr(&kind).cast(),
                ON,
                Retained::as_ptr(&name).cast(),
                &mut id,
            )
        };
        if status != 0 {
            eprintln!("peal-agent: can't keep the Mac awake ({status})");
            return None;
        }
        Some(Self { id, display })
    }
}

impl Drop for Assertion {
    fn drop(&mut self) {
        unsafe { IOPMAssertionRelease(self.id) };
    }
}
