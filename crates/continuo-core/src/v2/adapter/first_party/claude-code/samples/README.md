# Claude Code contract samples (adapter API 1)

Fictional configuration only. `{home}` stands for the instance root the test picks.

| File | Role |
|---|---|
| `native.CLAUDE.md` | Native sample: the person's own text around an older managed block |
| `import.json` | Expected `import` items for `native.CLAUDE.md` (sha256 is computed by the test) |
| `notes.json` | Library notes in the common set, in `always` order |
| `rendered.CLAUDE.md` | Expected native file after rendering `notes.json` into `native.CLAUDE.md` |

Bytes outside the block in `rendered.CLAUDE.md` equal those in `native.CLAUDE.md`.
