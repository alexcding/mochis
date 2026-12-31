# cascade-chat in Mochis

A copy of `crates/cascade-chat` from [Cascade](https://github.com/alexcding/cascade-mac) (MIT, see `LICENSE`), at
`30a336000ce72cfdc17ed21104eaf32971dc12f5`. It is itself a port of Synara (MIT), see `SYNARA.md`.

Mochis changes these things, so that the next version can be taken over them:

- `AgentGateway::instructions` gives a session the host's own instructions. Claude gets them in place of the lines
  about Cascade, and Codex as the thread's `developerInstructions`.
- Claude runs the gateway's own tools without asking (`permissions.allow` in the session's settings).
- The ACP layer (`provider/acp`, `provider/driver.rs`) is left out. Claude Code and Codex are driven over their SDK
  protocols alone, by `provider/claude` and `provider/codex`.
- Claude starts with `--setting-sources=project,local --strict-mcp-config`, auto-memory off, and the tools a bot has no
  use for denied (`CLAUDE_TOOLS_A_BOT_LACKS`), so that it knows nothing of the user's own setup.
- `RuntimeMode::Sandboxed`: the tool's own sandbox, writing only in the thread's folder, without asking.
- `GatewayConnection.allowed_tools` names the gateway's tools Claude runs without asking; the rest ask.
- `ChatEngine::import_messages` puts messages from elsewhere in a thread, which its next turn tells the agent of.
- `ChatEngine::refresh_session` has a thread's session start again before its next turn, resuming its conversation,
  to read its instructions anew, without dropping the turns in its queue as `thread.session.stop` does.
- `ChatEngine::is_idle` says whether a thread has no turn running, starting or queued.
