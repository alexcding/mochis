---
name: mochis-computer-use
description: "Use the apps on the user's Mac through Mochis's Computer Use tools: read an app's window (its accessibility tree and a picture), then click, type, press keys, scroll and drag, in the background, without moving the user's pointer or bringing the app to the front. Use it when the user asks for something done in a Mac app (Music, Notes, Numbers, Finder, Mail, Calendar, a browser, a chat app) rather than in files or a terminal."
---

# Computer use through Mochis

Mochis gives you tools from its **Computer Use** server. They drive the user's Mac apps by their accessibility tree, in the background: the user's frontmost app, pointer and Space stay theirs. This comes from Alma's computer use.

If the tools are missing, Computer Use is off. Ask the user to turn it on in Mochis, in Settings, Computer Use.

## Each turn

1. `get_app_state` with the app's `bundle` (for example `com.apple.Music`) gives the window's elements with refs (`e7`), and a picture of it. Look at the picture when the tree is thin. An app that isn't open is opened in the background. Apps with a playbook get it with the state: follow it.
2. Act on a ref, or on a point in the picture when there is no ref:

| To | Tool |
| --- | --- |
| See which apps there are, with their bundle ids | `list_apps` |
| Open an app in the background | `launch_app` |
| Click, or double-click with `click_count: 2` | `click` with `ref`, or `x` and `y` and the `bundle` |
| Open a context menu | `perform_secondary_action` |
| Type into the focused field, or into a ref | `type_text` |
| Press a key or a shortcut, such as `cmd+s` | `press_key` with the `bundle` |
| Scroll a list or a page | `scroll` with `ref` and `direction` |
| Set a slider, stepper or field | `set_value` |
| Select words in a text area | `select_text` |
| Drag | `drag` |

3. Each action answers with a new picture. Call `get_app_state` again before the next action on a ref: refs can change after an action, so don't reuse them across turns.

## Rules

- Never open an app with a shell command such as `open -a`: that takes the screen from the user. `launch_app` opens it in the background.
- Ask the user in the chat before anything that sends, buys, deletes or posts, and say what it will do.
- "NOT delivered" in an answer means it didn't happen. Don't report success then.
- A refusal that Mochis hasn't been approved to drive an app means the user chose to be asked first. Ask them to allow it in Mochis, in Settings, Computer Use, then try again.
- `not granted` errors: call `permissions`, then ask the user to allow Mochis under Accessibility and Screen Recording in Mochis's Settings, Computer Use.
- System Settings, password managers and login prompts are blocked. Tell the user to do those themselves.
