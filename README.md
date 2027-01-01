<p align="center"><img src="avatars/mochi/icon.png" width="140" alt="A smiling white mochi with a black outline, the app's icon"></p>
<h1 align="center">Mochis</h1>
<p align="center">A native Mac app for a team of local AI bots. They run on the command-line tools you already use, such as <code>claude</code> and <code>codex</code>.</p>

![A chat with a bot](design/img/chat-light.jpg)

There is no account to make and no server of ours. Mochis uses the logins of the tools on your Mac, and your chats, files and memories stay there. What you ask a bot goes to the company behind its model, as it does when you use the tool yourself.

| | |
| --- | --- |
| ![Making a bot](design/img/new-bot-light.jpg) | ![A bot's details](design/img/details-dark.jpg) |
| ![A thread](design/img/thread-light.jpg) | ![The page on a phone](design/img/phone-page.jpg) |

## What it does

- **Bots** with their own model, thinking level, permissions, files and face: one of 14 mochis in 11 colors, or one of four other styles
- **Bot to bot messages**, and **groups** that several bots share
- **Pins** and named **sections** in the sidebar: drag chats and sections around, click a section to fold it, or right-click for more
- **Questions** answered on a card, with one choice, several, or your own words
- **Memory**, **routines**, a **library** of each bot's files, and a **browser** you can watch and use
- The **menu bar** opens any bot. **Point and Chat** (⌥Space) asks a bot about a part of your screen from any app
- **Voice chat** with any bot, and **dictation**, through the Codex command-line tool
- **Threads** off any reply, and **search** in one chat (⌘F) or in all of them (⌘K)
- **Computer use**: bots work in your Mac's apps in the background, without taking your pointer or the window in front
- Your **phone**: read chats, send messages, and answer questions and requests from its browser
- **Marketplace** (⇧⌘M): agents, skills and apps from [OpenBot](https://github.com/openbot-hub/openbot)'s open catalog, and apps and skills of your own
- **Language**: bots talk in your Mac's language, or the one you pick
- **Several Macs**: one runs the bots, and the others show the same chats and sidebar
- **Backups** in your iCloud Drive, which another Mac can restore
- **Notifications** when a bot is done or needs you. Right-click a chat to mute it
- **Rules** that answer a bot's requests for you: always ask, or never ask
- **Updates**: a release downloads a newer one by itself, and a button in the sidebar restarts into it
- Approvals, queued messages, attachments, pictures shown in the chat, pasted pictures and usage limits

## Run

Needs macOS 26, Xcode's command-line tools, [rustup](https://rustup.rs), and `claude` or `codex` signed in. There is no ready-made download yet, so you build it yourself:

```sh
./bundle.sh && open target/Mochis.app
```

The first start downloads the engine by itself (305 MB, then 705 MB on disk) and makes a first bot, whose greeting uses a little of your plan. The app checks its hash and OpenBot's signature, and gives it a mochi for its icon. Everything is kept in `~/Library/Application Support/Mochis`, and the window's own choices are in `window.json` there. Older versions kept it in `Bots`: the first start moves it, along with the paths that point into it, including the bots' Claude sessions, unless another copy of Mochis is open.

## Models

Each bot's settings (the gear in its details) have its model and how much it thinks. The list has every model of every tool that is signed in.

The app finds `claude`, `codex`, `grok`, `opencode`, `cursor-agent`, `copilot`, `kimi`, `devin`, `vibe-acp`, `cline`, `hermes` and `pi` by itself, also when you install one or sign in while it runs. Settings, General shows what it found.

Any other tool works if it speaks the [Agent Client Protocol](https://agentclientprotocol.com). Press Add a CLI there, or the last line of a bot's model list, and type the command that starts it, such as `gemini --acp`. A command alone is tried with `--acp` and `acp` too. The app asks it who it is before it adds it, so a wrong command is refused.

Codex keeps a history of every chat, and the ChatGPT app shows it. So chats with bots that use Codex can show up there too.

A tool that a bot uses is looked for again when that bot gets a message. So after you sign back in to it in Terminal, send the bot something.

## Permissions

New bots can change only their own folder. Edits elsewhere ask first, and shell commands can't write elsewhere, apart from temporary folders. This limits what a bot changes. Don't count on it to stop a bot reading other files.

A bot's own settings have its limit. You can give a bot everything on the Mac. Codex can then still ask first. Claude can't, because the engine allows it every tool.

Point and Chat takes a picture only of what you mark, and only when you press its pointing button. macOS asks for Screen Recording the first time.

If another app already has ⌥Space, Settings, General says so, and Point and Chat opens from the menu bar.

Settings, Permissions has rules that answer requests for you. A path makes a rule about a file or folder, and anything else one about a command. A rule that allows a command covers it only on its own: `cargo test` doesn't cover `cargo test && rm -rf x`. A rule to ask beats one to allow, and it reaches wider: `git push` also asks for `git -C there push`, and a path asks for changes to it and for commands that name it or run in it. A bot can still write a command in a way no rule sees through, so don't use rules to stop one. Rules only answer a bot that asks, so they don't hold back a bot that may change everything.

## Voice

Voice chat and dictation send what you say to OpenAI, over a call that the `codex` command-line tool opens with its own login. A voice chat uses Codex only to listen and speak. The bot you call does the work with its own model. The voices are in a bot's details. To keep dictation away from OpenAI, turn off Settings, General, Dictate with Codex. The Mac's own Dictation then takes it down, as it does without Codex. macOS asks for the microphone the first time.

## Computer use

Settings, Computer Use lets the bots use the apps on the Mac that runs them. A bot reads an app's window through Accessibility and sees a picture of it, then clicks, types, presses keys and scrolls, all in the background: your pointer and the app in front stay yours. macOS asks you once to allow Mochis under Accessibility and Screen Recording.

Bots use these tools without asking each time, so only turn it on if you trust your bots with your apps. They are told to ask in the chat before anything that sends, buys, deletes or posts. The helper that does the work comes from [Alma](https://github.com/yetone/alma) and is built from `helper/` into the app. While it is on, each bot also has the `mochis-computer-use` skill (`skills/`), which tells it how to use the tools. Mochis puts it only in the workspaces the engine made for the bots, and takes it out when you turn computer use off.

## Phone

Turn on Settings, Phone and scan the code. Your phone's browser then opens a page from this Mac, with no account and no server in between. It is off until you turn it on.

- The phone has to be on the same network. With [Tailscale](https://tailscale.com) on both, it works from anywhere.
- The code works once, and only while it shows. Each phone gets its own key, and you can remove one at any time.
- What the page and the Mac say is sealed with that key (XChaCha20-Poly1305), and a copied request is refused. The page itself comes over plain HTTP, so whoever runs the network could swap it for another. Use it at home or over Tailscale, not in a café.
- A phone can do what you can do in a chat, so a bot that may change everything on the Mac can be told to from there. It can't change settings, permissions or rules.
- [Loro](https://loro.dev) keeps the chats in step. This Mac alone writes them. The phone has a copy of the list and of each chat it has shown, so they open at once, and only what changed is sent. The copy holds the newest 40 messages of a chat.
- **Show and use this Mac's screen**, a second switch there, is off until you turn it on. The phone then shows the screen: a tap clicks, holding right-clicks, dragging scrolls, two fingers zoom, and its keyboard types. This moves the Mac's own pointer and keyboard, so whoever has your phone can use your Mac. It needs the same Accessibility and Screen Recording as computer use, and the pictures are never saved.
- The copies stay in the phone's browser, unencrypted, until you remove the phone here and it next connects.
- The Mac has to be awake, with Mochis open. While it is away, a page that is already open still shows its copies, but nothing can be sent and the page can't be loaded again. It can't notify you.

The keys are in `~/Library/Application Support/Mochis/phones.json`, which only you can read.

## Several Macs

One Mac is the gateway. It runs every bot, with its own tools, browser and files. The others show the same chats and run nothing themselves.

1. On the Mac that is to be the gateway, open Settings, Macs, turn on **Make this Mac the gateway** and copy the code.
2. On each other Mac, open Settings, Macs and paste a code under **Connect to a gateway**.

- There is no account. The Macs talk to each other directly, on the same network or over [Tailscale](https://tailscale.com). They don't need the same Apple Account. Bots work only while the gateway is awake, with Mochis open.
- The code works once, and only while it shows. Each Mac then gets a key of its own, and you can remove one at any time.
- Everything between them is sealed with that key (XChaCha20-Poly1305), and a copied connection is refused. Somebody who gets hold of a key could also read what they recorded earlier.
- Another Mac can do nearly everything you can do on the gateway, including changing bots. Rules, phones, backups and adding tools stay on the gateway.
- Each Mac keeps a copy of the newest 200 messages in every chat, to read while the gateway is away. Threads and search need the gateway. The copy is deleted when you disconnect, or when that Mac next connects after you remove it.
- You can go on writing while the gateway is away. Up to 50 messages wait on that Mac, and go out in order once the gateway is back. One that waited for two days is only sent if you say so. Files up to 100 MB wait with their message. Disconnecting or removing the Mac also deletes what still waits. Mochis asks first when you disconnect.
- Only the gateway writes to iCloud Drive, and only its own backups. The others never do.
- The gateway's screen can show on the other Macs. On the gateway, turn on **Show and use this screen on your other Macs** in Settings, Computer Use. Click a bot's computer card, in the bot's details, to connect and fill the window with that screen. Nothing is streamed before that. After you close it, it stays connected for a while, small on the card, so it opens again at once: 3 minutes unless **Stay connected after closing** on the gateway says longer. A change there applies from the next connection. If the gateway can't be reached, the card says so, and clicking it tries again at once. You only watch until you press **Take control**. Then your clicks, scrolling and typing go to the gateway until you press **Stop** or press Option twice. Option twice, or Escape, while watching goes back to the chat. The screen comes as HEVC video from the gateway's hardware encoder, only when something on it changes. Its frames are drawn as they are decoded, so watching costs little on the network. Both Macs need an up-to-date Mochis. While another Mac watches, macOS shows on the gateway that its screen is being recorded.
- The folder of every bot is kept the same on each Mac, in `~/Mochis`. An edit, a new file or a deletion takes about five seconds to reach the other side, or happens once the gateway is back. If a file changed on both, both versions stay, and yours gets the name of your Mac. Deleted files go to the Trash.
- Hidden files, links, `node_modules`, `target`, `__pycache__` and files over 100 MB aren't synced, and neither is everything in a folder with more than 3000 files or more than 12 levels, which Settings, Macs then says. A Mac with such a folder can't become the gateway until that changes. You can still open one of the newest 500 files from the Files list, as a copy.
- When you disconnect, or are removed, or that Mac becomes the gateway, the folders in `~/Mochis` go to its Trash, with any hidden files you added there. The gateway keeps its own.
- Another Mac can become the gateway. In its Settings, Macs, press **Switch** beside **Make this Mac the gateway**. It first copies every bot, chat, memory, setting and file, and shows how far it is. The bots take no messages meanwhile. The two change places only once every file has arrived, and if anything fails or you cancel, the old gateway stays the gateway.
- The new gateway has to be signed in to the tools your bots use, because logins aren't copied. Your rules come along, and it keeps its own rules that ask, but not its own that allow something to every bot. Phones, backups and any third Mac have to be set up again on it. The old gateway keeps its version of the bots, unused, until it becomes the gateway again and they are replaced. If you disconnect it instead, it runs them again, with their routines paused.
- A Mac that goes over to a gateway keeps its own bots. They come back when you disconnect. Settings, Macs offers to move what the gateway doesn't have yet: bots, with their chats, memory, files and skills, and the apps you added, with their keys. What moves stays on that Mac too, with its routines paused.
- The sidebar is the same on every Mac: pins, sections, hidden, marked and starred chats. Which sections are folded and what is muted stay with each Mac.

What each Mac stores, and where:

| | Gateway | Other Macs |
|---|---|---|
| Database, bots and their tools | `~/Library/Application Support/Mochis` | Never copied |
| Copy of the chats, and messages that wait | None | `~/Library/Application Support/Mochis Remote` |
| The bots' folders | In `Mochis/agents` | `~/Mochis` |

A Mac that had bots of its own before it connected keeps those in its own `Mochis` folder, unused until you disconnect. The keys are in `Mochis/macs.json` on every Mac. Only your user can read the keys and the copies of chats, but they aren't encrypted there.

## Backup

Turn on Settings, Backup on the Mac that runs your bots. It then saves a copy to `Bots Backup` in iCloud Drive after something changes, at most once an hour, or when you press Back Up Now. It is off until you turn it on.

- One Mac makes the backups. If you turn it on somewhere else, that Mac takes over and the first one stops. This is a backup, not a sync. To use the same chats on another Mac, see [Several Macs](#several-macs).
- A copy holds your bots, chats, groups, memories, routines and the files in their folders. It has no logins, permissions, rules or phone keys, so a restored bot starts with the limits of a new one.
- Each copy is encrypted on this Mac (XChaCha20-Poly1305). Only the recovery code opens it, so keep that somewhere else too, such as your passwords app.
- Every copy is a full one. The newest three are kept, and the last one of each of the past seven days with a backup.
- Restoring adds bots next to the ones that are there. It never replaces any.

The code is in `~/Library/Application Support/Mochis/backup.json`, which only you can read.

## Develop

```sh
cargo run
cargo test
cargo run -- --snap out.png --scene chat --settle --theme light   # --list-scenes shows the rest
```

`VERSION=0.1.0 ./release.sh out` packs the app as a release has it, in a disk image and a zip. With a Developer ID and an App Store Connect key it also signs them and has Apple check them, and writes `appcast.xml`, the list of updates that [Sparkle](https://sparkle-project.org) reads, signed with the update key named in `sparkle.sh`. That key's private half is only in the release Mac's keychain. Every copy reads the `appcast.xml` of the latest release, and a copy built for your Mac has no updates.

The window is Rust and Rune. It talks to the engine over a loopback address, and starts and stops it. `src/ui` draws, `src/state.rs` holds what is shown, and `src/engine.rs` runs the engine.

Five tests need more, so they are ignored by default. Give each an empty `MOCHIS_DATA` folder:

- `tests::live`, `tests::threads_search_and_rules`, `tests::two_macs` and `tests::backup_and_restore` drive the window against a real engine and use a little of your Claude plan. Set `MOCHIS_ENGINE` to a copy of `OpenBot.app`. They never use your Codex account.
- `tests::a_cli_is_added_and_used` needs the same, and adds a pretend tool, `tests/quill.py`, so it uses no plan.
- `download` fetches and checks the engine.

With `MOCHIS_DATA` set, backups go to its `cloud` folder and not to your iCloud Drive. `MOCHIS_CLOUD` names another folder.

`MOCHIS_SOUND=<file>.wav cargo run` uses a recording as the microphone, with the speaker off, and prints how a call goes.

The `design` folder is for reference. Open either page in a browser:

- `design/app.html` is the design as a working page, with its sizes and colors at the top of `app.css`. Screens the app doesn't have yet are marked.
- `design/index.html` shows pictures of every screen in the app.

`src/engine.rs` pins the engine's version and hashes. `avatars/mochi.ts` draws the mochis, and `avatars/render.ts` the other four styles. `phone/loro` has the browser version of the `loro` crate, which has to be the same version: `web/loro_wasm.js` of the npm package `loro-crdt`, put in one file with `bun build --minify --format=esm`, and its `loro_wasm_bg.wasm`, both packed with `gzip -9 -n`.

## Built with

Mochis stands on other people's work. Thank you to all of them.

| Project | What it does here | License |
| --- | --- | --- |
| [OpenBot](https://github.com/openbot-hub/openbot) by Synthetify Labs | The engine that runs the bots. The app downloads it, and it isn't in this repository | [PolyForm Noncommercial 1.0.0](licenses/OpenBot.md) |
| [Rune](https://github.com/anomalyco/rune) by Anomaly | Draws the window | MIT |
| [Bloub](https://github.com/meowsora/bloub) by Jérémy Perret and MeowSora | The flat, plush, sticker and matrix avatars | [MIT](avatars/LICENSE) |
| [Alma](https://github.com/yetone/alma) by yetone | The computer-use helper in `helper/`, its tools and app playbooks | [MIT](helper/LICENSE-Alma.txt) |
| [Inter](https://github.com/rsms/inter) by Rasmus Andersson and the Inter Project Authors | The font | [SIL Open Font License](fonts/OFL.txt) |
| [Loro](https://github.com/loro-dev/loro) by Zixuan Chen and others | Keeps chats in step with the phone | [MIT](phone/loro/LICENSE) |
| [Sparkle](https://github.com/sparkle-project/Sparkle) | Updates the app. `bundle.sh` downloads it and checks its hash | MIT |
| [objc2](https://github.com/madsmtm/objc2) and block2 | The menu bar and other parts of macOS | MIT (some parts also Zlib or Apache 2.0) |
| [RustCrypto](https://github.com/RustCrypto) (chacha20poly1305, sha2) | Encrypts backups and what the phone sends | MIT or Apache 2.0 |
| [Serde](https://github.com/serde-rs/serde), serde_json, [Chrono](https://github.com/chronotope/chrono), [anyhow](https://github.com/dtolnay/anyhow), [ureq](https://github.com/algesten/ureq), [tungstenite](https://github.com/snapview/tungstenite-rs), [uuid](https://github.com/uuid-rs/uuid), [qrcode](https://github.com/kennytm/qrcode-rust), [libc](https://github.com/rust-lang/libc) | Data, dates, errors, connections and the phone's code | MIT or Apache 2.0 |

`Cargo.lock` lists every other package these bring along.

The mochis are our own drawings. The layout follows [Grok Bot](https://x.ai/bot), but this app isn't made by or connected with xAI, and uses none of its code or pictures. It isn't made by or connected with OpenBot, Alma, Anthropic or OpenAI either.

## License

Mochis' own code and drawings are under the [MIT License](LICENSE). The parts in the table keep their own licenses.

**The engine is for noncommercial use only**, and Mochis can't run bots without it. To use Mochis in a business, you need a commercial license from [OpenBot](https://github.com/openbot-hub/openbot).
