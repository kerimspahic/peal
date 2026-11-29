mod banner;
mod claude;
mod login;
mod notifier;
mod socket;
mod spotify;
mod spotify_bridge;
mod title;

use std::cell::RefCell;
use std::time::Instant;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use peal_proto::Message;

use banner::{Banner, Deduper};

thread_local! {
    static DEDUPER: RefCell<Deduper> = RefCell::default();
}

fn main() {
    let mtm = MainThreadMarker::new().expect("peal-agent must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    notifier::start();
    spotify_bridge::start();
    login::register_if_installed();
    if let Err(err) = socket::listen(on_message) {
        eprintln!("peal-agent: {err}");
        std::process::exit(1);
    }
    app.run();
}

/// Runs on the connection's thread, so reading a long transcript never
/// stalls the main thread. Dedupe state lives on the main thread only.
fn on_message(message: Message) {
    let Some((banner, dedupe)) = prepare(message) else {
        return;
    };
    DispatchQueue::main().exec_async(move || {
        let admitted = !dedupe
            || DEDUPER.with_borrow_mut(|deduper| deduper.admit(&banner.thread, Instant::now()));
        if admitted {
            notifier::post(&banner);
        }
    });
}

/// `~/Library/Caches/Peal`, created on first use.
pub fn cache_dir() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/Peal");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn prepare(message: Message) -> Option<(Banner, bool)> {
    match message {
        Message::Notify(notify) => Some((Banner::from_notify(notify), false)),
        Message::Hook { payload, host } => {
            let alert = claude::alert(&payload)?;
            let session_title = alert
                .transcript_path
                .as_deref()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|transcript| title::session_title(&transcript));
            Some((Banner::from_alert(alert, session_title, host), true))
        }
    }
}
