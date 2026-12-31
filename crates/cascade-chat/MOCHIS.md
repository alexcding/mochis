# cascade-chat in Mochis

A copy of `crates/cascade-chat` from [Cascade](https://github.com/alexcding/cascade-mac) (MIT, see `LICENSE`), at
`30a336000ce72cfdc17ed21104eaf32971dc12f5`. It is itself a port of Synara (MIT), see `SYNARA.md`.

Mochis changes three things, so that the next version can be taken over them:

- `AgentGateway::instructions` gives a session the host's own instructions. Claude gets them in place of the lines
  about Cascade, and Codex as the thread's `developerInstructions`.
- Claude runs the gateway's own tools without asking (`permissions.allow` in the session's settings).
- The ACP layer (`provider/acp`, `provider/driver.rs`) is left out. Claude Code and Codex are driven over their SDK
  protocols alone, by `provider/claude` and `provider/codex`.
