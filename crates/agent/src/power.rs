//! The battery, from IOKit: read on demand, and a callback on the main run
//! loop whenever the power source or charge changes. No polling.

use std::ffi::c_void;

use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use crate::store::Power;

type CFTypeRef = *const c_void;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFTypeRef;
    fn IOPSGetPowerSourceDescription(blob: CFTypeRef, source: CFTypeRef) -> CFTypeRef;
    fn IOPSGetProvidingPowerSourceType(blob: CFTypeRef) -> CFTypeRef;
    fn IOPSNotificationCreateRunLoopSource(
        callback: extern "C" fn(*mut c_void),
        context: *mut c_void,
    ) -> CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRunLoopGetMain() -> CFTypeRef;
    fn CFRunLoopAddSource(run_loop: CFTypeRef, source: CFTypeRef, mode: CFTypeRef);
    fn CFRelease(value: CFTypeRef);
    static kCFRunLoopDefaultMode: CFTypeRef;
}

pub fn read() -> Power {
    let mut power = Power::default();
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return power;
        }
        // The CF types here are toll-free bridged to their Foundation twins.
        let providing = IOPSGetProvidingPowerSourceType(blob).cast::<NSString>();
        power.on_battery = providing
            .as_ref()
            .is_some_and(|kind| kind.to_string() == "Battery Power");
        let sources = IOPSCopyPowerSourcesList(blob);
        if let Some(list) = sources.cast::<NSArray>().as_ref() {
            for source in list.iter() {
                let source: *const _ = &*source;
                let description =
                    IOPSGetPowerSourceDescription(blob, source.cast()).cast::<NSDictionary>();
                let Some(description) = description.as_ref() else {
                    continue;
                };
                let number = |key: &str| {
                    description
                        .objectForKey(&NSString::from_str(key))
                        .and_then(|value| value.downcast::<NSNumber>().ok())
                        .map(|n| n.as_i64())
                };
                if let (Some(now), Some(max)) = (number("Current Capacity"), number("Max Capacity"))
                    && max > 0
                {
                    power.percent = Some(((now * 100 + max / 2) / max).clamp(0, 100) as u8);
                }
            }
            CFRelease(sources);
        }
        CFRelease(blob);
    }
    power
}

/// Calls `changed` on the main thread for every power change, for the life
/// of the process.
pub fn watch(changed: fn()) {
    unsafe {
        let source = IOPSNotificationCreateRunLoopSource(on_change, changed as *mut c_void);
        if source.is_null() {
            eprintln!("peal-agent: no power notifications");
            return;
        }
        CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopDefaultMode);
    }
}

extern "C" fn on_change(context: *mut c_void) {
    let changed: fn() = unsafe { std::mem::transmute(context) };
    changed();
}
