//! Posting banners through UserNotifications, and acting on a click.

use std::path::{Path, PathBuf};
use std::process::Command;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSString, NSURL, NSUUID};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationAttachment,
    UNNotificationInterruptionLevel, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::banner::{Activate, Banner, Image, Sound};

const BUNDLE_KEY: &str = "activateBundle";
const FOLDER_KEY: &str = "activateFolder";
const SESSION_KEY: &str = "activateSession";
const TTY_KEY: &str = "activateTty";

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "PealNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            let info = response.notification().request().content().userInfo();
            if let Some(bundle_id) = string_for(&info, BUNDLE_KEY) {
                activate(&Activate {
                    bundle_id,
                    folder: string_for(&info, FOLDER_KEY),
                    session: string_for(&info, SESSION_KEY),
                    tty: string_for(&info, TTY_KEY),
                });
            }
            completion.call(());
        }
    }
);

/// Must run before the app finishes launching: a click on a banner can be
/// what launched Peal, and that response goes to whichever delegate is set.
pub fn start() {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The center holds its delegate weakly; this one lives as long as Peal.
    std::mem::forget(delegate);

    let on_answer = RcBlock::new(|granted: Bool, error: *mut NSError| {
        if granted.as_bool() {
            peal_proto::log!("banners allowed");
            return;
        }
        let reason = unsafe { error.as_ref() }
            .map(|e| e.localizedDescription().to_string())
            .unwrap_or_else(|| "turned off in System Settings › Notifications".into());
        peal_proto::log!("banners are not allowed: {reason}");
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &on_answer,
    );
}

pub fn post(banner: &Banner) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&banner.title));
    if let Some(subtitle) = &banner.subtitle {
        content.setSubtitle(&NSString::from_str(subtitle));
    }
    if let Some(body) = &banner.body {
        content.setBody(&NSString::from_str(body));
    }
    content.setThreadIdentifier(&NSString::from_str(&banner.thread));
    if banner.passive {
        content.setInterruptionLevel(UNNotificationInterruptionLevel::Passive);
    }
    let sound = match banner.sound {
        Sound::Default => Some(UNNotificationSound::defaultSound()),
        Sound::Named(name) => Some(UNNotificationSound::soundNamed(&NSString::from_str(name))),
        Sound::Silent => None,
    };
    content.setSound(sound.as_deref());
    let source = match &banner.image {
        Some(Image::Glyph(glyph)) => {
            resources_dir().map(|dir| dir.join("Glyphs").join(glyph.file_name()))
        }
        Some(Image::File(path)) => Some(path.clone()),
        None => None,
    };
    if let Some(attachment) = source.as_deref().and_then(attachment) {
        content.setAttachments(&NSArray::from_retained_slice(&[attachment]));
    }
    if let Some(target) = &banner.activate {
        let mut keys = vec![NSString::from_str(BUNDLE_KEY)];
        let mut values = vec![NSString::from_str(&target.bundle_id)];
        if let Some(folder) = &target.folder {
            keys.push(NSString::from_str(FOLDER_KEY));
            values.push(NSString::from_str(folder));
        }
        if let Some(session) = &target.session {
            keys.push(NSString::from_str(SESSION_KEY));
            values.push(NSString::from_str(session));
        }
        if let Some(tty) = &target.tty {
            keys.push(NSString::from_str(TTY_KEY));
            values.push(NSString::from_str(tty));
        }
        let keys: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
        let info = NSDictionary::from_retained_objects(&keys, &values);
        // Strings for keys and values are valid plist types, which is all
        // userInfo requires.
        unsafe { content.setUserInfo(Retained::cast_unchecked::<NSDictionary>(info).as_ref()) };
    }

    let id = NSUUID::UUID().UUIDString();
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    let on_added = RcBlock::new(|error: *mut NSError| {
        if let Some(error) = unsafe { error.as_ref() } {
            peal_proto::log!("banner not posted: {}", error.localizedDescription());
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, Some(&on_added));
}

/// The system moves an attachment's file into its own store, so each banner
/// gets a fresh copy rather than the glyph inside the signed bundle or the art
/// in the cache. The extension stays, since it's how the type is detected.
fn attachment(source: &Path) -> Option<Retained<UNNotificationAttachment>> {
    let cache = crate::cache_dir()?;
    let id = NSUUID::UUID().UUIDString().to_string();
    let extension = source.extension()?.to_str()?;
    let copy = cache.join(format!("{id}.{extension}"));
    std::fs::copy(source, &copy).ok()?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(copy.to_str()?));
    unsafe {
        UNNotificationAttachment::attachmentWithIdentifier_URL_options_error(
            &NSString::from_str(&id),
            &url,
            None,
        )
    }
    .inspect_err(|e| peal_proto::log!("attachment failed: {}", e.localizedDescription()))
    .ok()
}

fn resources_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.parent()?.join("Resources"))
}

pub fn string_for(info: &NSDictionary, key: &str) -> Option<String> {
    let key = NSString::from_str(key);
    let key: &AnyObject = &key;
    let value = info.objectForKey(key)?;
    Some(value.downcast::<NSString>().ok()?.to_string())
}

/// Brings the session's app forward. In VS Code that's the session's own
/// window, which takes macOS to its Space, then, for a session in the
/// extension's panel, its tab. In the Claude desktop app it's the session.
/// Off the main thread: it reads those apps' state, and waits for VS Code's
/// window before asking for the tab.
pub fn activate(target: &Activate) {
    peal_proto::log!(
        "open {}, session {}",
        target.bundle_id,
        target.session.as_deref().map_or("none", crate::short)
    );
    let target = target.clone();
    std::thread::spawn(move || {
        let open = |what: Option<&str>| {
            let status = Command::new("/usr/bin/open")
                .args(["-b", &target.bundle_id])
                .args(what)
                .status();
            if let Err(err) = status {
                peal_proto::log!("could not open {}: {err}", target.bundle_id);
            }
        };
        if let Some(tty) = &target.tty
            && select_tab(&target.bundle_id, tty)
        {
            return;
        }
        if target.bundle_id == crate::desktop::BUNDLE_ID {
            let link = target
                .session
                .as_deref()
                .and_then(crate::desktop::session_link);
            open(link.as_deref());
            return;
        }
        // Terminals would open a new window for a folder, so they're only
        // brought forward.
        let editor = crate::vscode::Editor::for_bundle(&target.bundle_id);
        let (Some(editor), Some(folder)) = (editor, &target.folder) else {
            open(None);
            return;
        };
        open(Some(
            &editor.window_for(Path::new(folder)).to_string_lossy(),
        ));
        // VS Code hands the link to whichever window is in front, so the
        // session's window has to get there first.
        if let Some(link) = target
            .session
            .as_deref()
            .and_then(|s| editor.session_link(s))
        {
            std::thread::sleep(TAB_DELAY);
            open(Some(&link));
        }
    });
}

/// Terminal's or iTerm's tab on this device, brought to the front. False
/// for any other app, or if the tab has gone.
fn select_tab(bundle_id: &str, tty: &str) -> bool {
    let tty = tty.replace(['"', '\\'], "");
    let script = match bundle_id {
        "com.apple.Terminal" => format!(
            r#"tell application id "com.apple.Terminal"
  repeat with w in windows
    repeat with t in tabs of w
      if tty of t is "{tty}" then
        set selected of t to true
        set index of w to 1
        activate
        return "found"
      end if
    end repeat
  end repeat
end tell"#
        ),
        "com.googlecode.iterm2" => format!(
            r#"tell application id "com.googlecode.iterm2"
  repeat with w in windows
    repeat with t in tabs of w
      repeat with s in sessions of t
        if tty of s is "{tty}" then
          select w
          select t
          select s
          activate
          return "found"
        end if
      end repeat
    end repeat
  end repeat
end tell"#
        ),
        _ => return false,
    };
    Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "found")
}

/// Long enough for VS Code to bring the window forward, Space switch
/// included, before the link arrives.
const TAB_DELAY: std::time::Duration = std::time::Duration::from_millis(450);
