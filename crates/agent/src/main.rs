mod socket;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use peal_proto::Message;

fn main() {
    let mtm = MainThreadMarker::new().expect("peal-agent must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    if let Err(err) = socket::listen(handle) {
        eprintln!("peal-agent: {err}");
        std::process::exit(1);
    }
    app.run();
}

fn handle(message: Message) {
    eprintln!("peal-agent: {message:?}");
}
