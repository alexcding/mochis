//! Updates, as Cascade has them: Sparkle checks the feed of signed releases on GitHub once a day and offers a
//! newer Mochis, which it checks against the key in this copy before it installs it. A copy without a feed and a
//! key in its Info.plist, such as one built for this Mac, has no updates.
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{MainThreadMarker, msg_send};
use objc2_foundation::{NSBundle, NSString};
use std::cell::RefCell;

thread_local! {
    /// Sparkle's controller, for as long as Mochis runs.
    static UPDATER: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

/// Why this copy can't update itself, if it can't: Cascade's UpdateConfiguration.
pub fn unavailable_reason(packaged: bool, feed: Option<&str>, key: Option<&str>) -> Option<&'static str> {
    if !packaged {
        return Some("Updates come with Mochis from its releases.");
    }
    let good_feed = feed.and_then(|f| f.strip_prefix("https://")).is_some_and(|rest| {
        let host = rest.split(['/', '?']).next().unwrap_or_default();
        !host.is_empty() && !host.contains('@') && !rest.contains('#')
    });
    if !good_feed {
        return Some("This copy of Mochis was built without updates.");
    }
    if key.and_then(crate::screen::base64_decode).is_none_or(|k| k.len() != 32) {
        return Some("This copy of Mochis was built without a key for its updates.");
    }
    None
}

fn info(key: &str) -> Option<String> {
    let value = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(key))?;
    Some(value.downcast::<NSString>().ok()?.to_string())
}

/// Why this copy can't update itself, if it can't.
pub fn unavailable() -> Option<&'static str> {
    let packaged = NSBundle::mainBundle().bundlePath().to_string().ends_with(".app");
    unavailable_reason(packaged, info("SUFeedURL").as_deref(), info("SUPublicEDKey").as_deref())
}

/// Starts Sparkle, which checks by itself from then on. Only the main thread can.
pub fn start() {
    if MainThreadMarker::new().is_none() || unavailable().is_some() || UPDATER.with_borrow(Option::is_some) {
        return;
    }
    let path = NSBundle::mainBundle().privateFrameworksPath().map(|p| p.to_string() + "/Sparkle.framework");
    let Some(framework) = path.and_then(|p| NSBundle::bundleWithPath(&NSString::from_str(&p))) else { return };
    // SAFETY: Sparkle's framework from this app's own signed bundle; loading it runs only its initializers.
    if !unsafe { framework.load() } {
        return;
    }
    let Some(class) = AnyClass::get(c"SPUStandardUpdaterController") else { return };
    let nothing: Option<&AnyObject> = None;
    // SAFETY: Sparkle 2's initializer, on the main thread, with no delegates.
    let controller: Option<Retained<AnyObject>> = unsafe {
        let made: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![made, initWithStartingUpdater: Bool::YES, updaterDelegate: nothing, userDriverDelegate: nothing]
    };
    UPDATER.set(controller)
}

/// Looks for an update now, and says what it found.
pub fn check() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    UPDATER.with_borrow(|updater| {
        if let Some(controller) = updater {
            let nothing: Option<&AnyObject> = None;
            // SAFETY: SPUStandardUpdaterController's action, which takes a sender.
            let _: () = unsafe { msg_send![controller, checkForUpdates: nothing] };
        }
    })
}

/// Whether Sparkle runs, so a check can be asked for.
pub fn running() -> bool {
    UPDATER.with_borrow(Option::is_some)
}

#[cfg(test)]
mod tests {
    use super::unavailable_reason;

    #[test]
    fn only_a_release_with_a_feed_and_a_key_updates() {
        let key = Some("pXAx8Y8ZaDcTJ0MbQKnyYtzBxCjXE7lAHmHHXVkbeTU=");
        let feed = Some("https://github.com/alexcding/mochis/releases/latest/download/appcast.xml");
        assert_eq!(unavailable_reason(true, feed, key), None);
        assert!(unavailable_reason(false, feed, key).is_some());
        for bad in ["", "http://github.com/a.xml", "https:///a.xml", "https://me@github.com/a.xml", "https://github.com/a.xml#x"] {
            assert!(unavailable_reason(true, Some(bad), key).is_some(), "{bad}")
        }
        assert!(unavailable_reason(true, feed, Some("short")).is_some());
        assert!(unavailable_reason(true, feed, None).is_some());
    }
}
