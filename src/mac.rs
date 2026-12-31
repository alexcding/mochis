//! The parts of the Mac that Rune doesn't cover: the menu bar item with the bots' faces, dictation,
//! and where the pointer is.
use crate::avatar::Look;
use crate::state::State;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSImage, NSMenu, NSMenuItem, NSScreen, NSStatusBar, NSStatusItem, NSWorkspace, NSWorkspaceIconCreationOptions};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSData, NSInteger, NSObject, NSPoint, NSRect, NSSize, NSString, ns_string};
use rune::AppHandle;
use std::cell::RefCell;
use std::path::Path;

/// What a menu item asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    PointAndChat,
    Bot(String),
    Open,
    Settings,
    Quit,
}

/// A bot as the menu shows it: its id, name and look.
pub type Entry = (String, String, Look);

type Handler = fn(&AppHandle<State>, Pick);

struct Bar {
    item: Retained<NSStatusItem>,
    target: Retained<Target>,
    shown: Option<(Vec<Entry>, bool)>,
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no subclassing rules, and this class has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "BotsMenuTarget"]
    #[ivars = (AppHandle<State>, Handler)]
    struct Target;

    impl Target {
        #[unsafe(method(pick:))]
        fn pick(&self, item: &NSMenuItem) {
            let picks = picks(&BAR.with_borrow(|bar| bar.as_ref().and_then(|b| b.shown.clone())).unwrap_or_default().0);
            if let Some(pick) = usize::try_from(item.tag()).ok().and_then(|at| picks.into_iter().nth(at)) {
                let (app, handler) = self.ivars();
                handler(app, pick)
            }
        }
    }
);

/// Everything the menu offers, in order. An item's tag is its place here.
fn picks(bots: &[Entry]) -> Vec<Pick> {
    let bots = bots.iter().map(|(id, ..)| Pick::Bot(id.clone()));
    [Pick::PointAndChat].into_iter().chain(bots).chain([Pick::Open, Pick::Settings, Pick::Quit]).collect()
}

/// Puts the bots in the menu bar. Only the main thread can.
pub fn install(app: AppHandle<State>, handler: Handler) {
    let Some(main) = MainThreadMarker::new() else { return };
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0);
    if let (Some(button), Some(image)) = (item.button(main), image(include_bytes!("../avatars/menubar.png"))) {
        image.setSize(NSSize::new(20.0, 20.0));
        image.setTemplate(true);
        image.setAccessibilityDescription(Some(ns_string!("Mochis")));
        button.setImage(Some(&image));
        button.setToolTip(Some(ns_string!("Mochis")))
    }
    let target = Target::alloc(main).set_ivars((app, handler));
    // SAFETY: init of NSObject.
    let target = unsafe { msg_send![super(target), init] };
    BAR.set(Some(Bar { item, target, shown: None }))
}

/// Shows these bots in the menu. `point` is whether Point and Chat has its shortcut.
pub fn sync(bots: Vec<Entry>, point: bool) {
    let Some(main) = MainThreadMarker::new() else { return };
    BAR.with_borrow_mut(|bar| {
        let Some(bar) = bar else { return };
        let now = Some((bots, point));
        if bar.shown == now {
            return;
        }
        bar.shown = now;
        let bots = &bar.shown.as_ref().expect("just set").0;
        let menu = NSMenu::new(main);
        let (mut tag, last) = (0, bots.len() as NSInteger + 1);
        let mut add = |title: &str, key: &str, icon: Option<Retained<NSImage>>| {
            // SAFETY: the target has the action, and lives as long as the item.
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(main), &NSString::from_str(title), Some(sel!(pick:)), &NSString::from_str(key))
            };
            let target: &AnyObject = &bar.target;
            // SAFETY: as above.
            unsafe { item.setTarget(Some(target)) };
            item.setTag(tag);
            item.setImage(icon.as_deref());
            // Since macOS 27 a menu hides its pictures unless an item asks for its own.
            if icon.is_some() && item.respondsToSelector(sel!(setPreferredImageVisibility:)) {
                const VISIBLE: NSInteger = 1;
                // SAFETY: the item has this method, which takes one NSInteger.
                let _: () = unsafe { msg_send![&item, setPreferredImageVisibility: VISIBLE] };
            }
            if key == " " {
                item.setKeyEquivalentModifierMask(NSEventModifierFlags::Option)
            }
            menu.addItem(&item);
            if [0, last - 1, last + 1].contains(&tag) && !(tag == 0 && last == 1) || tag == 0 {
                menu.addItem(&NSMenuItem::separatorItem(main))
            }
            tag += 1
        };
        add("Point and Chat…", if point { " " } else { "" }, None);
        for (_, name, look) in bots {
            add(name, "", face(*look))
        }
        add("Open Mochis", "", None);
        add("Settings…", ",", None);
        add("Quit", "", None);
        bar.item.setMenu(Some(&menu))
    })
}

fn image(bytes: &[u8]) -> Option<Retained<NSImage>> {
    NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))
}

/// A bot's face at the size of a menu's pictures.
fn face(look: Look) -> Option<Retained<NSImage>> {
    let (picture, [x, y, w, h]) = look.still(18.0, is_dark())?;
    let picture = image(&picture)?;
    // SAFETY: a null rectangle asks for the whole picture.
    let whole = unsafe { picture.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }?;
    let part = CGImage::with_image_in_rect(Some(&whole), NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)))?;
    Some(NSImage::initWithCGImage_size(NSImage::alloc(), &part, NSSize::new(18.0, 18.0)))
}

/// Gives an app the same icon as this one, the way Finder's Get Info does. The app's own files stay as
/// they are, since macOS doesn't start one whose signed files have changed.
pub fn dress(app: &Path) -> bool {
    let picture = image(include_bytes!("../avatars/mochi/icon.png"));
    let file = NSString::from_str(&app.to_string_lossy());
    picture.is_some_and(|picture| NSWorkspace::sharedWorkspace().setIcon_forFile_options(Some(&picture), &file, NSWorkspaceIconCreationOptions::empty()))
}

/// Whether menus are dark. They follow the Mac, not the window.
fn is_dark() -> bool {
    let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
    defaults.stringForKey(ns_string!("AppleInterfaceStyle")).is_some_and(|style| style.to_string() == "Dark")
}

/// Starts the Mac's dictation in the focused field.
pub fn dictate() {
    // The field takes the focus first.
    let Some(main) = MainThreadMarker::new().filter(|_| !cfg!(test)) else { return };
    let app = NSApplication::sharedApplication(main);
    // SAFETY: AppKit looks for something that can do this, and does nothing if there isn't.
    unsafe { app.sendAction_to_from(sel!(startDictation:), None, None) };
}

/// A place for a window of this size by the pointer, from the top left of the main screen.
pub fn near_pointer(width: f64, height: f64) -> Option<(f64, f64)> {
    let main = MainThreadMarker::new()?;
    let at = NSEvent::mouseLocation();
    let screens = NSScreen::screens(main);
    // The Mac counts up from the bottom of the first screen.
    let top = screens.firstObject()?.frame().size.height;
    let inside = |f: &NSRect| (f.origin.x..=f.origin.x + f.size.width).contains(&at.x) && (f.origin.y..=f.origin.y + f.size.height).contains(&at.y);
    let area = screens.iter().find(|s| inside(&s.frame())).or_else(|| screens.firstObject())?.visibleFrame();
    let left = (at.x + 14.0).min(area.origin.x + area.size.width - width - 8.0).max(area.origin.x + 8.0);
    let above = (at.y - 14.0).max(area.origin.y + height + 8.0).min(area.origin.y + area.size.height - 8.0);
    Some((left, top - above))
}

/// Whether what AppKit is handling now came from the keyboard, as a menu's shortcut does, rather than a click.
pub fn from_keyboard() -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    NSApplication::sharedApplication(mtm).currentEvent().is_some_and(|e| e.r#type() == objc2_app_kit::NSEventType::KeyDown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_gets_a_mochi_for_its_icon() {
        let app = std::env::temp_dir().join(format!("bots-icon-{}.app", std::process::id()));
        std::fs::create_dir_all(&app).unwrap();
        assert!(dress(&app));
        assert!(app.join("Icon\r").is_file());
        std::fs::remove_dir_all(app).unwrap();
    }

    #[test]
    fn a_menu_item_leads_to_its_own_bot() {
        let bot = |id: &str| (id.to_owned(), String::new(), Look::new(id));
        let picks = picks(&[bot("a"), bot("b")]);
        assert_eq!(picks[2], Pick::Bot("b".into()));
        assert_eq!((&picks[0], &picks[3], &picks[5]), (&Pick::PointAndChat, &Pick::Open, &Pick::Quit));
    }

    #[test]
    fn every_face_has_a_menu_picture() {
        for look in [Look { style: 0, shape: 0, color: 0 }, Look { style: 3, shape: 13, color: 10 }] {
            assert_eq!(face(look).unwrap().size(), NSSize::new(18.0, 18.0));
        }
    }
}
