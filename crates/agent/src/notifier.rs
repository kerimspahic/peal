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

/// Editors that focus the window already showing a folder when asked to open
/// it. Terminals would open a new window instead, so they're only activated.
const FOLDER_EDITORS: &[&str] = &["com.microsoft.VSCode", "com.microsoft.VSCodeInsiders"];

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
            eprintln!("peal-agent: banners allowed");
            return;
        }
        let reason = unsafe { error.as_ref() }
            .map(|e| e.localizedDescription().to_string())
            .unwrap_or_else(|| "turned off in System Settings › Notifications".into());
        eprintln!("peal-agent: banners are not allowed: {reason}");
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
            eprintln!(
                "peal-agent: banner not posted: {}",
                error.localizedDescription()
            );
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
    .inspect_err(|e| {
        eprintln!(
            "peal-agent: attachment failed: {}",
            e.localizedDescription()
        )
    })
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

pub fn activate(target: &Activate) {
    let mut open = Command::new("/usr/bin/open");
    open.args(["-b", &target.bundle_id]);
    if let Some(folder) = &target.folder
        && FOLDER_EDITORS.contains(&target.bundle_id.as_str())
    {
        open.arg(folder);
    }
    if let Err(err) = open.status() {
        eprintln!("peal-agent: could not open {}: {err}", target.bundle_id);
    }
}
