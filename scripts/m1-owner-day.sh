#!/bin/sh
# What the person double-clicks in the hands-on M1 acceptance (docs/acceptance-m1-owner.md).
#
#   scripts/m1-owner-day.sh prepare APP CLI  # by whoever prepares: the folder with everything
#
# The other commands are started by the .command files `prepare` writes there. In the person's
# own account:
#
#   begin      checks what has to be right, keeps the agents' files as they are outside of
#              Continuo, makes the empty private repository and installs the App. Nothing is
#              changed unless every check passed.
#   compare    what differs from the files `begin` kept
#
# For the long list only (docs/acceptance-m1-accounts.md), with two macOS test accounts:
#
#   accounts | clean         the person's account: a gh the test accounts may use
#   lay a|b                  a test account: fictional agents, never into an account in use
#   github | signout | code  a test account that was laid out: GitHub, and a change of code
#
# The copy `begin` keeps may hold credentials. It stays below HOME, for this account only.
set -eu
umask 022

day="${CONTINUO_DAY:-/Users/Shared/Continuo-acceptance}"
apps="${CONTINUO_APPS:-/Applications}"
gh_at=/usr/local/bin/gh
laid="$HOME/.continuo-acceptance"
before="$HOME/Continuo-before-takeover"
library="$HOME/continuo-library"
repository=continuo-library
private=continuo-acceptance-private
public=continuo-acceptance-public
here=$(cd "$(dirname "$0")" && pwd -P)

stop() { echo; echo "停下了：$1"; exit 1; }
sha() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
test_account() {
  [ -f "$laid" ] || stop '这一步只在「试验甲」「试验乙」里做，而且要先双击「1-布置」。'
}
# Homebrew's own belongs to the account that installed it, and Continuo starts no program that
# another account could replace. This one belongs to the system.
hub() { "$gh_at" "$@"; }

prepare() {
  app="$1" cli="$2"
  [ -d "$app/Contents/MacOS" ] || stop "没有找到打包好的 App：$app"
  "$cli" version | grep -q '"owner_auth": *"macos"' ||
    stop '这个 continuo 不会要真的指纹或密码，不能用来验收。'
  [ ! -e "$day" ] || stop "$day 已经在了，先看一眼里面是什么，再决定要不要删。"
  mkdir -p "$day/tools" "$day/附录-测试账号"
  cp -R "$app" "$day/tools/Continuo.app"
  cp "$cli" "$day/tools/continuo"
  cp "$here/m1-owner-day.sh" "$here/m1-acceptance-home.sh" "$day/tools/"
  chmod 755 "$day/tools/continuo" "$day/tools"/*.sh
  for step in '1-检查并装好 begin' '2-和接管前比一比 compare' \
    '附录-测试账号/0-准备 accounts' '附录-测试账号/1-布置试验甲 lay a' \
    '附录-测试账号/1-布置试验乙 lay b' '附录-测试账号/2-登录GitHub github' \
    '附录-测试账号/3-改一处代码 code' '附录-测试账号/4-退出GitHub signout' \
    '附录-测试账号/9-收拾 clean'; do
    file="$day/${step%% *}.command"
    printf '#!/bin/sh\nexec "%s/tools/m1-owner-day.sh" %s\n' "$day" "${step#* }" > "$file"
    chmod 755 "$file"
  done
  echo "放好了：$day"
}

good() { echo "  好  $1"; }
bad() { echo "  不行  $1"; failed=1; }

# The seven configurations and whether Continuo writes to them, told by the program that will.
agents() {
  "$day/tools/continuo" scan 2> /dev/null | /usr/bin/python3 -c '
import json, sys
try:
    found = json.load(sys.stdin)["data"]["instances"]
except Exception:
    print("不行 没能查出这台电脑上的 agent，把这一行发给我们"); sys.exit()
wanted = {("claude-code", ".claude", None): "Claude Code",
          ("claude-code", ".claude-personal", None): "Claude Code（个人）",
          ("codex", ".codex", None): "Codex",
          ("codex", ".codex", "work"): "Codex（work）",
          ("codex", ".codex", "personal"): "Codex（personal）",
          ("hermes", ".hermes", None): "Hermes",
          ("hermes", ".hermes", "mambo"): "Hermes（mambo）"}
there = {(i["agent"], i["home"].rstrip("/").split("/")[-1], i.get("native_profile")): i
         for i in found}
for key, name in wanted.items():
    row = there.get(key)
    version = (row or {}).get("version") or "版本认不出"
    if row is None:
        print(f"不行 {name}：没有找到它的配置")
    elif row.get("refused"):
        print(f"不行 {name}：它的配置导入不了")
    elif row.get("read_only"):
        print(f"不行 {name} {version}：Continuo 还不支持写这个版本")
    else:
        print(f"好 {name} {version}")'
}

# An address of the repository Git reaches without asking anything, as the App will.
reachable() {
  for url in "git@github.com:$1/$repository.git" "https://github.com/$1/$repository.git"; do
    if GIT_TERMINAL_PROMPT=0 GIT_ASKPASS=/usr/bin/true \
      GIT_SSH_COMMAND='ssh -o BatchMode=yes -o ConnectTimeout=10' \
      git ls-remote "$url" > /dev/null 2>&1; then
      echo "$url"
      return
    fi
  done
}

begin() {
  [ ! -f "$laid" ] || stop '这一步在你自己的账号里做。'
  PATH="$PATH:/opt/homebrew/bin:/usr/local/bin"
  failed=
  echo '先检查，还没有动任何东西：'
  for new in "$library" "$HOME/.config/continuo" "$before"; do
    [ ! -e "$new" ] || bad "$new 已经在了，以前做过一半？先找我们看一眼"
  done
  found=$(agents)
  while read -r how what; do
    if [ "$how" = 好 ]; then good "$what"; else bad "$what"; fi
  done <<LIST
$found
LIST
  free=$(df -g "$HOME" | awk 'NR == 2 { print $4 }')
  if [ "$free" -ge 5 ]; then good "磁盘还剩 $free GB"; else bad "磁盘只剩 $free GB，先腾到 5 GB"; fi
  who=
  if ! command -v gh > /dev/null; then bad '没有 gh：在终端运行 brew install gh'
  elif ! who=$(gh api user --jq .login 2> /dev/null); then
    who=; bad '没有登录 GitHub，或者连不上：在终端运行 gh auth login'
  else good "登录着 GitHub：$who"; fi
  if [ -n "$who" ]; then
    case "$(gh repo view "$who/$repository" --json isPrivate,isEmpty \
      --jq '"\(.isPrivate) \(.isEmpty)"' 2> /dev/null || echo none)" in
      none | 'true true') ;;
      *) bad "GitHub 上已经有 $repository，而且不是空的私有仓。先看看里面是什么，不要的就改个名字" ;;
    esac
  fi
  busy=$(ps -axo comm= | grep -cE '(/|^)(claude|codex)$|/\.claude/remote/ccd-cli/' || true)
  if [ "$busy" -eq 0 ]; then good '没有 Claude Code 或 Codex 在跑'
  else bad "还有 $busy 个 Claude Code 或 Codex 在跑。等它们做完，把会话都关掉（Orca 里的也算）"; fi
  [ -z "$failed" ] || stop '上面写着「不行」的先弄好，再双击一次。什么都没有动。'

  echo; echo '都好了。先在 Continuo 之外留一份原样：'
  record
  echo; echo '建一个空的私有仓：'
  gh repo view "$who/$repository" > /dev/null 2>&1 || gh repo create "$repository" --private
  url=$(reachable "$who")
  [ -n "$url" ] || stop "仓库建好了，但这台电脑的 Git 还连不上它。把这一行发给我们，agent 的文件没有动。"
  if [ -e "$apps/Continuo.app" ]; then
    mv "$apps/Continuo.app" "$before/Continuo-old.app"
    echo "原来的 Continuo 挪到了 $before 里。"
  fi
  cp -R "$day/tools/Continuo.app" "$apps/Continuo.app"
  printf %s "$url" | pbcopy
  echo; echo "装好了。私有仓地址已经复制好，等下直接粘贴："; echo "  $url"
  open "$apps/Continuo.app"
}

accounts() {
  brew=$(command -v gh) || stop '这台电脑上没有 gh。'
  [ ! -e "$gh_at" ] || stop "$gh_at 已经在了，不是这里放的，没有动它。"
  echo '要给测试账号放一份 gh。请输入这台 Mac 的登录密码（输入时不显示）。'
  cp -L "$brew" "$day/tools/gh"
  sudo mkdir -p "$(dirname "$gh_at")"
  sudo install -o root -g wheel -m 755 "$day/tools/gh" "$gh_at"
  [ -e "$apps/Continuo.app" ] || cp -R "$day/tools/Continuo.app" "$apps/Continuo.app"
  echo '装好了。'
}

lay() {
  "$here/m1-acceptance-home.sh" --here "$1"
  echo "$1" > "$laid"
  echo '布置好了，里面都是虚构内容。'
}

github() {
  test_account
  hub auth status --hostname github.com > /dev/null 2>&1 ||
    hub auth login --hostname github.com --git-protocol https --web --skip-ssh-key
  hub auth setup-git --hostname github.com
  who=$(hub api user --jq .login)
  if [ "$(cat "$laid")" = a ]; then
    hub repo view "$who/$private" > /dev/null 2>&1 || hub repo create "$private" --private
    hub repo view "$who/$public" > /dev/null 2>&1 || hub repo create "$public" --public
    printf '\n公开的（只用来看它被拒绝）：\n  https://github.com/%s/%s.git\n' "$who" "$public"
  fi
  printf '\n私有的：\n  https://github.com/%s/%s.git\n\n' "$who" "$private"
  echo '登录好了。这个窗口先别关，地址等下要用。'
}

signout() {
  test_account
  hub auth logout --hostname github.com
  echo '这个测试账号退出了 GitHub，你自己的账号不受影响。'
}

code() { # as another computer would: a commit pushed with plain Git
  test_account
  who=$(hub api user --jq .login)
  work=$(mktemp -d)
  git clone --quiet "https://github.com/$who/$private.git" "$work/repo"
  script="$work/repo/skills/fold/scripts/crease.sh"
  [ -f "$script" ] || stop '私有仓里还没有技能 fold，先把导入那一步做完、同步过一次。'
  echo 'echo folded twice' >> "$script"
  git -C "$work/repo" -c user.name=acceptance -c user.email=acceptance@example.invalid \
    commit --quiet -m 'Crease twice' -- skills/fold/scripts/crease.sh
  git -C "$work/repo" push --quiet origin HEAD
  rm -rf "$work"
  echo '改好了，已经推到私有仓。回到 Continuo 点「立即同步」。'
}

# What a takeover may write, below HOME.
files() {
  for file in .claude/CLAUDE.md .claude-personal/CLAUDE.md .codex/AGENTS.md .codex/*.toml \
    .hermes/SOUL.md .hermes/config.yaml .hermes/profiles/*/SOUL.md .hermes/profiles/*/config.yaml; do
    [ -e "$file" ] || [ -L "$file" ] && echo "$file"
  done
  for dir in .claude .claude-personal .codex .agents .hermes .hermes/profiles/*; do
    [ -L "$dir/skills" ] && echo "$dir/skills"
    [ -d "$dir/skills" ] && [ ! -L "$dir/skills" ] && find "$dir/skills" \( -type f -o -type l \)
  done
  return 0
}

look() { # one line each: what, how it is, path
  cd "$HOME"
  files | sort -u | while IFS= read -r file; do
    if [ -L "$file" ]; then echo "链接 $(readlink "$file") ~/$file"
    else echo "文件 $(sha "$file") $(stat -f %Lp "$file") ~/$file"; fi
  done
  # Claude Code keeps its own state in this file all day; only the connections count.
  for file in .claude.json .claude-personal/.claude.json; do
    [ -f "$file" ] || continue
    echo "连接 $(/usr/bin/python3 -c 'import hashlib, json, sys
servers = json.load(open(sys.argv[1])).get("mcpServers")
print(hashlib.sha256(json.dumps(servers).encode()).hexdigest())' "$file") ~/$file"
  done
}

driver() { git -C "$HOME/.task" config --local --get-regexp '^merge\.' 2> /dev/null | sort || true; }

record() {
  mkdir -m 700 "$before"
  look > "$before/look.txt"
  driver > "$before/task-driver.txt"
  # Copies as well: what is needed to put things back by hand, should nothing else work.
  (cd "$HOME" && { files; ls .claude.json .claude-personal/.claude.json 2> /dev/null || true; } |
    sort -u | tar -cf "$before/files.tar" -T -)
  echo "记好了，$(wc -l < "$before/look.txt" | tr -d ' ') 项，在 $before。"
  echo '里面有一份原文件的副本，可能带着密钥，只有你的账号能读，不要发给别人。'
}

compare() {
  [ -f "$before/look.txt" ] || stop '还没有留过原样，先双击「1-检查并装好」。'
  now=$(mktemp -d)
  look > "$now/look.txt"
  driver > "$now/task-driver.txt"
  if cmp -s "$before/task-driver.txt" "$now/task-driver.txt"; then
    echo '任务仓的合并设置：和原来一样。'
  else
    echo '任务仓的合并设置：不一样了！停下，告诉我们。'
  fi
  if cmp -s "$before/look.txt" "$now/look.txt"; then
    echo 'agent 的文件：和接管前完全一样。'
  else
    echo 'agent 的文件：下面这些和接管前不同（没有退回时，不同是正常的）。'
    diff "$before/look.txt" "$now/look.txt" | sed -n 's/^[<>].* \(~\/.*\)$/  \1/p' | sort -u
  fi
  rm -rf "$now"
}

clean() {
  if [ -f "$gh_at" ] && [ -f "$day/tools/gh" ] &&
    [ "$(sha "$gh_at")" = "$(sha "$day/tools/gh")" ]; then
    echo '要拿走给测试账号用的那份 gh，请输入登录密码。'
    sudo rm "$gh_at"
  fi
  rm -rf "$day"
  echo '收拾好了。Continuo 留在「应用程序」里。'
}

case "${1-}" in
  prepare) prepare "${2:?the packaged Continuo.app}" "${3:?the release build of continuo}" ;;
  lay) lay "${2:?a or b}" ;;
  begin | compare | accounts | clean | github | signout | code) "$1" ;;
  *) sed -n '2,23p' "$0"; exit 2 ;;
esac
