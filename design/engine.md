# Mochis's own engine

`crates/mochis-engine` runs the bots in place of OpenBot's engine: one Rust program that the app starts beside itself
and talks to over loopback, with the same API. To try it: `cargo build -p mochis-engine`, then start Mochis with
`BOTS_ENGINE=target/debug/mochis-engine`. Without that, Mochis runs OpenBot's engine as before.

## Parts

| Part | What it does |
|---|---|
| `crates/cascade-chat` | Runs Claude Code and Codex over their SDK protocols, and keeps the chats. A copy from Cascade; see its `MOCHIS.md`. |
| `host.rs` | What can be asked for: bots, messages, answers, settings |
| `relay.rs` | The tools' events, as the app's, for chats, groups and side threads |
| `conversation.rs` | Threads, as the page the app shows. Works on data alone. |
| `instructions.rs` | What each bot is told: who it is, its user, what it remembers, and the group it is in |
| `schedule.rs`, `scheduler.rs` | Routines: when each runs, in the user's own time zone, and starting them |
| `groups.rs` | Groups: who gets a message, what each bot is told, and handing work on with @Name |
| `sides.rs` | Side threads, from a chat at a message, and search |
| `transfer.rs` | Bots packed into a file and unpacked: backups and moving to another Mac |
| `attachments.rs` | Files sent with a message, moved into the bot's folder |
| `usage.rs` | How much of each plan is used, as the tools report it |
| `homes.rs` | The bots' own Codex home, sharing only the sign-in |
| `browser/` | The bots' browser: the Chrome on this Mac, without a window, over a private pipe; the live view; the bots' browser tools |
| `apps/` | The user's apps (MCP servers), passed on to the bots through Mochis's own tools, and signing in to them |
| `tools/` | The MCP server every bot gets: memory, browser, and the user's apps |
| `store/` | Bots, memories, routines, groups and settings, in SQLite |
| `http/` | The API. Takes requests apart and has no rules of its own. |

## Choices

- **The same API as OpenBot's engine**, for the parts the app uses. The app needs no second client, and the same tests
  run on both.
- **Only Claude Code and Codex**, over their SDK protocols, with the accounts they are signed in to.
- **A bot starts knowing nothing** but what Mochis tells it. Claude Code runs without the user's own setup (no
  "user" settings, no MCP servers but Mochis's, no auto-memory, none of its own schedules, notifications, plugins or
  messages to other sessions). Codex runs in the bots' own home (`codex-home/`), whose settings turn off memories,
  hooks, plugins, apps, history and `AGENTS.md`, and the user's skills in `~/.agents/skills`. Only the sign-in is
  shared, by links that Codex follows when it renews it (`homes.rs`). What the user's organization manages still applies.
- **Limits are the tools' own.** "Its own folder" runs in Claude Code's or Codex's sandbox: commands can write only in
  the folder and temporary ones, without asking, and edits elsewhere ask. "Ask first" asks before anything. "Everything"
  asks nothing.
- **Each bot's key says whose it is.** Its tools reach only its own memories, its own tabs, and the apps.
- **Apps go through the engine.** A sign-in's token stays here and is renewed here; the bots' tools never hold one.
  Mochis's memory tools, and the browser tools that only open, read or scroll pages, run without asking. Clicking, typing and pressing keys in the browser, and the apps' tools, ask as the bot's limits say.
- **One browser for all bots**, with a profile of its own, so a bot stays signed in and the user's own Chrome is left
  alone. It starts with the first page and stops with the last.
- **A group is threads of its own.** Each bot is told what the others said since it last spoke; a line that starts
  with another bot's name hands it a task, at most four times in a row. A bot does one task at a time in a group, and
  the others wait in the engine, so that each turn is its task's own and stopping one stops only it.
- **What a bot is told changes without losing anything.** A change to its name, memories, shared instructions, apps or
  group marks its threads' sessions stale; each starts again before its next turn, and the messages waiting stay.
- **What can't be shown whole can't be allowed by a rule.** An approval too long to show goes to the app without a
  command, so only the user can answer it.
- **Written from what the engine has to do**, never from OpenBot's code or prompts, whose license doesn't allow it here.
  Parts ported from Alma (MIT) say so where they are.

## Moving and backups

`transfer.rs` packs bots into one file of our own: a gzipped tar with `bots.json` (each bot, its memories, routines,
settings and chat; the groups whose bots all go, with what was said and their routines; and for a whole copy, the
shared instructions and apps) and then each bot's folder under `files/<key>/`. The app reads it and sends it in 4 MB
parts, each with its SHA-256, and never looks inside. Unpacking makes new bots with new ids and folders; their chat
comes back as messages, which the bot is told when it next answers. Sign-ins to apps stay behind.

## Still to do

1. Bringing over bots from OpenBot's engine, for people who used Mochis 0.1.x
2. More than one account for each tool
