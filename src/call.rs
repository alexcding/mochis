//! The sound of a call. The Mac's web view has what a call to Codex needs: the microphone without the
//! echo of the speaker, and WebRTC. It is never shown, and lives as long as the call.
use crate::state::State;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKFrameInfo, WKInactiveSchedulingPolicy, WKMediaCaptureType, WKNavigationDelegate, WKPermissionDecision, WKScriptMessage, WKScriptMessageHandler,
    WKSecurityOrigin, WKUIDelegate, WKUserContentController, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use rune::AppHandle;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;

/// What the page says: how the call is going, or how loud it is.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Said {
    pub kind: String,
    pub value: Value,
}

struct Page {
    view: Retained<WKWebView>,
    _ears: Retained<Ears>,
}

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no subclassing rules, and this class has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "BotsCallEars"]
    #[ivars = (AppHandle<State>, u64)]
    struct Ears;

    unsafe impl NSObjectProtocol for Ears {}

    unsafe impl WKScriptMessageHandler for Ears {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn said(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: called on the main thread with a live message.
            let body = unsafe { message.body() };
            if let Some(said) = body.downcast_ref::<NSString>().and_then(|text| serde_json::from_str(&text.to_string()).ok()) {
                self.tell(said)
            }
        }
    }

    unsafe impl WKUIDelegate for Ears {
        /// The Mac asks the user itself. The page is ours, so it isn't asked about as well.
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn microphone(
            &self, _: &WKWebView, _: &WKSecurityOrigin, _: &WKFrameInfo, kind: WKMediaCaptureType,
            decide: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            let only_sound = kind == WKMediaCaptureType::Microphone;
            decide.call((if only_sound { WKPermissionDecision::Grant } else { WKPermissionDecision::Deny },))
        }
    }

    unsafe impl WKNavigationDelegate for Ears {
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn stopped(&self, _: &WKWebView) {
            self.tell(Said { kind: "lost".into(), value: Value::Null })
        }
    }
);

impl Ears {
    fn tell(&self, said: Said) {
        let (app, id) = self.ivars();
        let id = *id;
        #[cfg(feature = "previews")]
        if std::env::var_os("MOCHIS_SOUND").is_some() {
            eprintln!("call {id}: {} {}", said.kind, said.value.to_string().chars().take(90).collect::<String>())
        }
        app.update(move |s, tx| {
            s.call_said(id, said);
            tx.instant()
        })
    }
}

/// Opens the page for a call. It says "ready" once it can start.
pub fn open(app: AppHandle<State>, id: u64) {
    let Some(main) = MainThreadMarker::new().filter(|_| !cfg!(test)) else { return };
    let ears = Ears::alloc(main).set_ivars((app, id));
    // SAFETY: plain main-thread WebKit calls. The page keeps the view and its delegate together.
    let view = unsafe {
        let ears: Retained<Ears> = msg_send![super(ears), init];
        let setup = WKWebViewConfiguration::new(main);
        setup.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(main));
        setup.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
        // WebKit puts a page that isn't in a window to sleep, and would take the call with it.
        setup.preferences().setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None);
        setup.userContentController().addScriptMessageHandler_name(ProtocolObject::from_ref(&*ears), ns_string!("mochis"));
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(main), NSRect::new(NSPoint::ZERO, NSSize::new(1.0, 1.0)), &setup);
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*ears)));
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*ears)));
        // Pages only get the microphone at a secure address. Nothing is loaded from this one.
        view.loadHTMLString_baseURL(&NSString::from_str(include_str!("call.html")), NSURL::URLWithString(ns_string!("https://bots.invalid/")).as_deref());
        Page { view, _ears: ears }
    };
    close();
    // Only a page in a window may play sound: it goes in one, too small and clear to be seen.
    let app = NSApplication::sharedApplication(main);
    let window = app.mainWindow().or_else(|| app.windows().iter().find(|w| w.isVisible() && w.canBecomeMainWindow()));
    if let Some(content) = window.and_then(|w| w.contentView()) {
        view.view.setAlphaValue(0.0);
        content.addSubview(&view.view)
    }
    PAGE.set(Some(view))
}

/// Calls one of the page's functions.
pub fn run(function: &str, values: &[Value]) {
    let values = values.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
    let script = NSString::from_str(&format!("{function}({values});0"));
    // SAFETY: a main-thread call without a completion handler.
    PAGE.with_borrow(|page| if let Some(page) = page { unsafe { page.view.evaluateJavaScript_completionHandler(&script, None) } })
}

/// A recording to use as the microphone, for checking a call: `MOCHIS_SOUND=<a WAV file>`.
pub fn recording() -> Value {
    #[cfg(feature = "previews")]
    if let Some(sound) = std::env::var_os("MOCHIS_SOUND").and_then(|file| std::fs::read(file).ok()) {
        return json!(base64(&sound));
    }
    json!(null)
}

#[cfg(feature = "previews")]
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for part in bytes.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for at in 0..4 {
            text.push(if at <= part.len() { LETTERS[(n >> (18 - 6 * at) & 63) as usize] as char } else { '=' })
        }
    }
    text
}

/// Ends the call's sound.
pub fn close() {
    let Some(page) = PAGE.take() else { return };
    // SAFETY: plain main-thread WebKit calls.
    unsafe {
        page.view.evaluateJavaScript_completionHandler(ns_string!("mic?.getTracks().forEach(t => t.stop()); peer?.close();0"), None);
        page.view.configuration().userContentController().removeAllScriptMessageHandlers();
        page.view.loadHTMLString_baseURL(ns_string!(""), None);
        page.view.removeFromSuperview();
    }
}
