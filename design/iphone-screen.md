# The iPhone screen: what Alma has and Mochis doesn't yet

Kept for later. The Mochis iPhone app is on hold, so this is the list to work from when it starts.

Source: [Alma](https://github.com/yetone/alma) (MIT), commit 567b9253. Its iPhone screen is native Swift in
`ios-native/Alma/Artifacts/Screen*.swift` (about 14,700 lines), and the Mac side is `server-go/internal/screenlive`
(about 7,000 lines of Go; `electron/screen-live.ts` is the older TypeScript version). Both drive the computer-use
helper that Mochis already builds from `helper/`, through `shot_display`, `remote_input`, `remote_cursor`,
`remote_cursor_shape`, `remote_scroll_info`, `remote_focus`, `remote_dock`, `screen_windows`, `lock_screen` and
`unlock_screen`. Nothing in the helper is missing.

## What Mochis has now

The phone web page has a screen page, behind Settings, Phone, "Show and use this Mac's screen" (off by default):

- One JPEG at a time over the sealed phone channel, about 3 to 5 a second.
- Tap clicks, holding right-clicks, dragging scrolls, two fingers zoom the picture.
- A text field that types on the Mac (corrections go as deletes and new text), and esc, tab, arrows, delete and return.

## The connection Alma uses

A WebSocket, `/ws/screen`. Positions are fractions (0 to 1) of the display or window.

- From the Mac: `status` (the display's size, windows offered), `frame` (JPEG), `pulse` (once a second, frames sent),
  `rtc_offer` and `rtc_ice` (the picture moves to WebRTC video), `cursor` (the Mac's pointer and its shape),
  `focus` (whether a text field has focus, and whether it's a password), `scroll_info`, `clipboard`, `windows`,
  `workspaces`, `viewport`, `input_ack`, `still_locked`, `unlock_result`, `error`.
- From the phone: `pointer`, `scroll`, `scroll_to`, `key` (with `phase` for held keys), `text`, `mouse_mode`,
  `cursor`, `viewport`, `phone_display`, `focus_window`, `focus_previous`, `windows`, `workspace`, `lock`, `unlock`,
  `privacy_screen`, `mac_chrome`, `frame_ack`, `input_ping`, `rtc_start`, `rtc_answer`, `rtc_ice`, `rtc_stop`,
  `viewer_stats`, `viewer_log`, `leave`.

Mochis would carry the same messages sealed with the phone's key, as its other phone requests are.

## Alma's iPhone screen, file by file

| File | What it does |
|---|---|
| ScreenLiveModel | The connection: JPEG frames, then WebRTC video; touches and keys going up |
| ScreenLiveView | Full screen only: the picture fills the phone |
| ScreenFullView | The phone turned on its side, edge to edge, no bars |
| ScreenPointer | Mouse mode: the phone is a trackpad and moves a drawn pointer; taps click where it is |
| ScreenTapMark | A ring where a tap landed; a double ring for a right click |
| ScreenKeys | A hardware keyboard is the Mac's keyboard; the on-screen one gets sticky ⌘ ⌃ ⌥ ⇧, F1 to F12, Home and End, ⌦, and common shortcuts |
| ScreenQuickRow | One row of keys over the picture: esc, the Mac's apps (switch between them), keys for the app in front, tab, ⌘, keyboard |
| ScreenDictation | Speak, and the words are typed on the Mac |
| ScreenScrollStrip | A scrollbar on the phone that mirrors the one under the Mac's pointer |
| ScreenTargetPicker | Control the whole display or one window; displays as rows, windows as snapshots |
| ScreenWindowOrb | A small floating capsule: the app in front, and back to the one before |
| ScreenDisplayMode | Fit, Fill or 1:1; shortcut presets for macOS, Windows and Linux; a text bar for longer or CJK text |
| ScreenQuality | Video presets: pixels, frames and bits per second, and Data Saver |
| ScreenFreezeWatch | Notices a picture that stopped while the Mac still sends, and brings it back |
| ScreenAudioOut | The Mac's sound on the phone's speaker, without the microphone |
| ScreenSessionSheet | One panel for the session: latency, display size, menu bar and Dock, how a finger acts, sound, game keys |
| ScreenGamePad | Game keys that stay down while held, arrows or WASD, and a game controller |
| ScreenRail, ScreenLaptopLayout, ScreenLaptopDeck, ScreenLaptopKeyboard | Layouts for a folding phone: a side rail, and a laptop shape with keyboard and trackpad |

## When this starts

1. Port the Mac side (`screenlive`) into Mochis: the messages above over the sealed phone channel, then WebRTC video.
2. Port the iPhone files into the Mochis iPhone app, keeping Alma's license and credit.
3. The phone web page can share the Mac side and take the parts a browser can do (mouse mode, tap marks, the target
   picker, the scrollbar, the auto keyboard, quality).
