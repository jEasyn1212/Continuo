#!/bin/sh
# Makes the machines of the hands-on M1 acceptance (docs/acceptance-m1.md §10 and docs/acceptance-m1-owner.md): two
# temporary HOMEs with fictional agents, and an empty bare repository between them. Nothing of
# this Mac's own configuration is read or changed. Prints where they are.
#
#   scripts/m1-acceptance-home.sh            # in a new temporary directory
#   scripts/m1-acceptance-home.sh --here a   # or b: into HOME itself, that of a new macOS account
#                                            # made for the acceptance (scripts/m1-owner-day.sh)
set -eu
umask 022

here=
case "${1-}" in
  '') ;;
  --here) here="${2-}"; case "$here" in a|b) ;; *) echo '--here a, or --here b' >&2; exit 2 ;; esac ;;
  *) echo "unknown argument: $1" >&2; exit 2 ;;
esac

if [ -z "$here" ]; then
  root=$(mktemp -d "${TMPDIR:-/tmp}/continuo-acceptance.XXXXXX")
  root=$(cd "$root" && pwd -P)
  git init --quiet --bare --initial-branch=main "$root/remote.git"
else
  # An account that has any of these is in use: nothing of it is touched.
  for used in .claude .claude-personal .claude.json .codex .hermes .agents .continuo .config/continuo .task .local; do
    if [ -e "$HOME/$used" ] || [ -L "$HOME/$used" ]; then
      echo "这个账号里已经有 ~/$used，不是新建的测试账号，什么都没有动。" >&2
      exit 1
    fi
  done
fi

put() { # FILE, with the content on stdin
  mkdir -p "$(dirname "$1")"
  cat > "$1"
}

says() { # HOME NAME LINE: a stand-in for an agent's program, which only says its version
  printf '#!/bin/sh\necho "%s"\n' "$3" | put "$1/.local/bin/$2"
  chmod 755 "$1/.local/bin/$2"
}

agents() { # HOME: the three agents in versions Continuo writes to, without any text yet
  says "$1" claude '2.1.143 (Claude Code)'
  says "$1" codex 'codex-cli 0.177.4'
  says "$1" hermes 'Hermes Agent v0.22.5'
  put "$1/.local/lib/node_modules/@openai/codex/package.json" <<'JSON'
{"name":"@openai/codex","version":"0.177.4"}
JSON
  echo 0.22.5 | put "$1/.hermes/hermes-agent/VERSION"
  echo 'model: paper' | put "$1/.hermes/config.yaml"
  echo 'model: paper' | put "$1/.hermes/profiles/mambo/config.yaml"
  echo 'model = "paper"' | put "$1/.codex/config.toml"
  echo 'model = "card"' | put "$1/.codex/work.config.toml"
  echo 'model = "tissue"' | put "$1/.codex/personal.config.toml"
  mkdir -p "$1/.claude" "$1/.claude-personal"
  # Must never change.
  echo '0.7 data' | put "$1/.continuo/sentinel.txt"
}

if [ -n "$here" ]; then
  agents "$HOME"
  [ "$here" = a ] || exit 0
  a="$HOME"
else
  a="$root/a"
  b="$root/b"
  agents "$a"
  agents "$b"
fi

shared='<!-- my-skills:rules:start -->
Label every folder.
Write the test first.
<!-- my-skills:rules:end -->'
work='Use the blue swatches.
Trim before noon.'
personal='Sort by travel date.'
printf '%s\n%s\n' "$shared" "$work" | put "$a/.claude/CLAUDE.md"
printf '%s\n%s\n' "$shared" "$personal" | put "$a/.claude-personal/CLAUDE.md"
printf 'Label every folder.\nWrite the test first.\n' | put "$a/.codex/AGENTS.md"
printf '%s\n%s\n' "$shared" "$work" | put "$a/.hermes/SOUL.md"
printf '%s\n%s\n' "$shared" "$personal" | put "$a/.hermes/profiles/mambo/SOUL.md"

put "$a/.claude/skills/fold/SKILL.md" <<'MD'
---
name: fold
description: Fold a paper crane
---
Fold once, then run scripts/crease.sh.
MD
printf '#!/bin/sh\necho crease\n' | put "$a/.claude/skills/fold/scripts/crease.sh"
chmod 755 "$a/.claude/skills/fold/scripts/crease.sh"
put "$a/.claude.json" <<'JSON'
{
  "oauthAccount": "kept as it is",
  "mcpServers": {
    "press": {
      "type": "http",
      "url": "https://press.paper.invalid/mcp",
      "headers": { "Authorization": "Bearer fictional-heron-pencil-4" }
    },
    "crane": { "type": "stdio", "command": "npx", "args": ["paper-crane"] },
    "kite": { "type": "stdio", "command": "npx", "args": ["paper-kite"] },
    "ruler": { "type": "stdio", "command": "python3", "args": ["-mruler"] }
  }
}
JSON

# A task repository with a merge driver of its own: a takeover leaves it alone.
git init --quiet --initial-branch=main "$a/.task"
git -C "$a/.task" config merge.taskmd.name 'fictional driver'
git -C "$a/.task" config merge.taskmd.driver 'python3 merge.py %O %A %B'

[ -z "$here" ] || exit 0

# What every file was, to compare with after a revert.
(cd "$a" && find . -type f -exec shasum -a 256 {} + | sort -k 2) > "$root/a-before.sha256"

cat <<TXT
ROOT=$root
A=$a
B=$b
REMOTE=$root/remote.git
TXT
