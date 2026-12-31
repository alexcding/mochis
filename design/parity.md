# Parity with OpenBot's engine

Notes for now, on how far Mochis's own engine (`crates/mochis-engine`) is from OpenBot's, and how to close the gap.
OpenBot's engine stays the one Mochis ships; ours is developed on `native-engine`. Everything here describes
behaviour in our own words. Nothing of OpenBot's code or prompts comes in (PolyForm Noncommercial).

## Where it stands (2026-12-31, OpenBot 0.96.9)

| | Count |
|---|---|
| API paths in OpenBot's engine | about 918, and 463 capability names |
| Paths the Mochis app calls | 76 |
| Of those, ones our engine doesn't serve | 5 |
| OpenBot's paths our engine serves | 66 |

How the counts were taken: the app's paths are the `"/v1/…"` strings in `src/` and `phone/`; ours are the `route("/v1/…")`
lines in `crates/mochis-engine/src`; OpenBot's are the `"/v1/…"` strings in the installed engine's `app.asar` (names
only, read to count, not kept). Paths with ids are matched as patterns.

### What the app calls that we lack

- **A queued message, changed or taken back**: `/v1/agents/{bot}/queue/{id}`.
- **A bot asking the user to take over its browser**, and the answer: `/v1/browser-takeovers/respond`.
- **The browser's actions by name**: `/v1/browser/{action}`. Each one still has to be checked.
- **Custom command-line agents**: `/v1/admin/custom-agents/save` and `/delete`. Out of scope: Claude Code and Codex
  only.

### What OpenBot has beyond that, by area

| Area | Paths | Call |
|---|---|---|
| Providers: other command-line tools, detection, the ACP registry | ~105 | Out: Claude Code and Codex only |
| Host settings and events | ~90 | Partly: go through each |
| Connectors, vault, password managers, email, CRM | ~120 | To decide: services the bots use |
| Workflows, routine flows, the workflow builder | ~57 | Likely: automations of several steps |
| Agent extras: threads, approvals, tasks, memories, import, follow-ups | ~75 | Mostly wanted |
| Browser profiles, proxies, takeover | ~33 | Wanted |
| Sign-in, team, mobile sign-in, sign-in relay, NEAR wallet | ~70 | Out: no sign-in and no extras |
| Voice, remote screen, live activities, push | ~20 | Out, or done in the app another way |

That leaves about 350 paths to go through.

## How to close it

1. **A list of features, not of paths.** Go through each area once, and mark each feature: wanted, out of scope, or
   done by the app itself. Keep it here, with what each does in our own words.
2. **Tests that run on both engines.** `tests/api.rs` takes the engine to run from a variable, so each scenario runs on
   OpenBot's engine and on ours. A feature is covered when the same test passes on both: the measure is the test, not
   a judgement.
3. **Area by area, most used first**: the paths the app calls (above), then the agent extras, the browser, the host
   settings, workflows, and the connectors if they are wanted.
4. **The eval says what is missing.** Our engine logs `Not done yet: {method} {path}` for a path it doesn't serve; the
   eval collects those lines from the app's live tests, so a new gap shows up at once.

## Known differences that are on purpose

- No sign-in, accounts, team or cloud: Mochis uses the command-line tools' own sign-ins.
- Claude Code and Codex only, over their SDK protocols; no ACP, no other tools.
- Bots start knowing nothing of the user's own Claude Code or Codex setup.
- Voice calls are gone; dictation through Codex stays, in the app.
