//! Updates, as Cascade has them: Sparkle checks the feed of signed releases on GitHub every six hours and
//! downloads a newer Mochis by itself, which it checks against the key in this copy before it installs it.
//! Once one is ready, the sidebar shows a button that installs it and opens the new Mochis at once. Otherwise it
//! is installed when Mochis quits. A copy without a feed and a key in its Info.plist, such as one built for this
//! Mac, has no updates.
use crate::state::State;
use block2::{DynBlock, RcBlock};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSBundle, NSObject, NSString};
use rune::AppHandle;
use std::cell::RefCell;

thread_local! {
    /// Sparkle's controller and what it tells, for as long as Mochis runs.
    static UPDATER: RefCell<Option<(Retained<AnyObject>, Retained<Told>)>> = const { RefCell::new(None) };
    /// Installs the update that is ready, and opens the new Mochis.
    static NOW: RefCell<Option<RcBlock<dyn Fn()>>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no subclassing rules, and this class has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MochisUpdaterDelegate"]
    #[ivars = AppHandle<State>]
    struct Told;

    unsafe impl NSObjectProtocol for Told {}

    impl Told {
        /// Sparkle has an update ready, which it installs when Mochis quits, or now with the block.
        #[unsafe(method(updater:willInstallUpdateOnQuit:immediateInstallationBlock:))]
        fn ready(&self, _updater: &AnyObject, item: &AnyObject, now: &DynBlock<dyn Fn()>) -> Bool {
            NOW.set(Some(now.copy()));
            // SAFETY: SUAppcastItem's version for people, a string.
            let version: Option<Retained<NSString>> = unsafe { msg_send![item, displayVersionString] };
            let version = version.map(|v| v.to_string()).unwrap_or_default();
            self.ivars().update(move |s: &mut State, tx: &mut rune::Tx| {
                s.update_ready = Some(version);
                tx.instant()
            });
            Bool::YES
        }
    }
);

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

/// Starts Sparkle, which checks and downloads by itself from then on. Only the main thread can.
pub fn start(app: Option<AppHandle<State>>) {
    let (Some(main), Some(app)) = (MainThreadMarker::new(), app) else { return };
    if unavailable().is_some() || UPDATER.with_borrow(Option::is_some) {
        return;
    }
    let path = NSBundle::mainBundle().privateFrameworksPath().map(|p| p.to_string() + "/Sparkle.framework");
    let Some(framework) = path.and_then(|p| NSBundle::bundleWithPath(&NSString::from_str(&p))) else { return };
    // SAFETY: Sparkle's framework from this app's own signed bundle; loading it runs only its initializers.
    if !unsafe { framework.load() } {
        return;
    }
    let Some(class) = AnyClass::get(c"SPUStandardUpdaterController") else { return };
    let told = Told::alloc(main).set_ivars(app);
    // SAFETY: init of NSObject.
    let told: Retained<Told> = unsafe { msg_send![super(told), init] };
    let nothing: Option<&AnyObject> = None;
    let delegate: &AnyObject = &told;
    // SAFETY: Sparkle 2's initializer, on the main thread. It keeps the delegate weakly, so it is kept here.
    let controller: Option<Retained<AnyObject>> = unsafe {
        let made: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![made, initWithStartingUpdater: Bool::YES, updaterDelegate: Some(delegate), userDriverDelegate: nothing]
    };
    UPDATER.set(controller.map(|c| (c, told)))
}

impl State {
    /// Installs the update that is ready and opens the new Mochis, unless that would cut short a move or a
    /// bot at work. For a bot at work, a second press goes ahead.
    pub fn restart_to_update(&mut self) {
        if self.is_moving() || self.is_busy_with_own() || self.backup.busy.is_some() {
            self.notice = Some("Bots are being moved or backed up. Restart to update once that is done.".into());
            return;
        }
        let working = self.turns.keys().next().and_then(|id| self.bot(id)).map(|b| b.name.clone());
        if let Some(name) = working
            && !std::mem::replace(&mut self.update_sure, true)
        {
            self.notice = Some(format!("{name} is at work, and restarting stops it. Press again to restart anyway."));
            return;
        }
        self.notice = Some("Installing the update. Mochis opens again in a moment.".into());
        install_now()
    }
}

/// Installs the update that is ready and opens the new Mochis. Only the main thread can.
pub fn install_now() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    // The block is kept: if quitting is cancelled, it can be called again.
    if let Some(now) = NOW.with_borrow(|now| now.clone()) {
        now.call(())
    }
}

/// Looks for an update now, and says what it found.
pub fn check() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    UPDATER.with_borrow(|updater| {
        if let Some((controller, _)) = updater {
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
