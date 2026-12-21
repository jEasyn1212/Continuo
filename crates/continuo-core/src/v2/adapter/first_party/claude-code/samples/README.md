# Claude Code contract samples (adapter API 1, M1 B4)

Fictional configuration only. `{home}` stands for the instance root the test picks.

| File | Role |
|---|---|
| `native.CLAUDE.md` | Native sample: the person's own text around an older managed block |
| `import.json` | Expected `import` items for `native.CLAUDE.md` (sha256 is computed by the test) |
| `notes.json` | Library notes in the common set, in `always` order |
| `rendered.CLAUDE.md` | Expected native file after rendering `notes.json` into `native.CLAUDE.md` |
| `native.work.CLAUDE.md` | Second-root / work sample containing `@import` and `` !`cmd` `` effect triggers |
| `native.personal.CLAUDE.md` | Personal-root sample (`CLAUDE_CONFIG_DIR` style) |
| `native.claude.json` | Native `~/.claude.json` sample mixing `oauthAccount`, `projects`, `theme` and `/mcpServers` |
| `mcp.json` | Canonical `ResolvedMcp` input for partial `/mcpServers/archive` merge |
| `rendered.claude.json` | Expected `~/.claude.json` after rendering `mcp.json` (preserves `oauthAccount`, `projects`, `theme`, sibling servers) |
| `skills/folio/SKILL.md` | Fictional shared skill package sample |

Bytes outside the block in `rendered.CLAUDE.md` equal those in `native.CLAUDE.md`.
Subtrees outside `/mcpServers/archive` in `rendered.claude.json` equal those in `native.claude.json`.
