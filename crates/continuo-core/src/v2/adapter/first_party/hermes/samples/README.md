# Hermes contract samples (adapter API 1)

Fictional configuration only. `{home}` stands for the instance root the test picks.

| File | Role |
|---|---|
| `native.SOUL.md` | Native sample: the person's own text around an older managed block (import only) |
| `native.plain.SOUL.md` | The same text without any block (what render starts from) |
| `import.json` | Expected `import` items for `native.SOUL.md` (sha256 is computed by the test) |
| `notes.json` | Library notes in the common and work sets, in `always` order |
| `rendered.SOUL.md` | Expected native file after rendering `notes.json` into `native.plain.SOUL.md` |
| `native.config.yaml` | Native `config.yaml` with many unrelated keys, comments and two hand-written servers (`ledger`, `scanner`) |
| `mcp.json` | Resolved MCP servers the host hands to `render` (secrets already replaced by handles) |
| `bundled_manifest.v2` / `.v1` | Built-in skill list as Hermes writes it (`name:hash` lines, older plain names) |
| `skills/` | Native skills tree: a category, an own skill with a script, built-ins, curator and hub state |

`rendered.SOUL.md` starts with the exact bytes of `native.plain.SOUL.md`. The test copies
`skills/` and the chosen manifest into a temporary home; it never reads a real Hermes directory.
