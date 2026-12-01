//! Touch ID before an Allow that Guard says can't be undone. LocalAuthentication
//! is called through the runtime: one class and one method don't justify
//! another binding crate.

use std::sync::Mutex;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::{NSError, NSString};

#[link(name = "LocalAuthentication", kind = "framework")]
unsafe extern "C" {}

/// `LAPolicyDeviceOwnerAuthentication`: Touch ID, falling back to the login
/// password on a Mac without a sensor or with it locked out.
const DEVICE_OWNER: isize = 2;

/// Asks for Touch ID, then calls `done` on the main thread with whether it
/// passed. Anything that goes wrong counts as a no.
pub fn confirm(reason: &str, done: impl FnOnce(bool) + Send + 'static) {
    let Some(class) = AnyClass::get(c"LAContext") else {
        return done(false);
    };
    let context: Retained<AnyObject> = unsafe { msg_send![class, new] };
    let done = Mutex::new(Some(done));
    // The context must outlive the prompt, so the reply holds it.
    let keep = context.clone();
    let reply = RcBlock::new(move |ok: Bool, _error: *mut NSError| {
        let _ = &keep;
        if let Some(done) = done.lock().ok().and_then(|mut d| d.take()) {
            let ok = ok.as_bool();
            DispatchQueue::main().exec_async(move || done(ok));
        }
    });
    let reason = NSString::from_str(reason);
    unsafe {
        let _: () = msg_send![
            &context,
            evaluatePolicy: DEVICE_OWNER,
            localizedReason: &*reason,
            reply: &*reply
        ];
    }
}
