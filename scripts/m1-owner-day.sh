#!/bin/sh
# What the person double-clicks in the hands-on M1 acceptance (docs/acceptance-m1-owner.md).
#
#   scripts/m1-owner-day.sh prepare APP      # by whoever prepares: the folder with everything
#
# The other commands are started by the .command files `prepare` writes there:
#
#   install | clean          the person's account: the App, and a gh the test accounts may use
#   lay a|b                  a test account: fictional agents, never into an account in use
#   github | signout | code  a test account that was laid out: GitHub, and a change of code
#   record | compare         the person's account: what the agents' files were before the takeover
#
# `record` reads the real configuration and keeps a copy below HOME, for this account only. It
# prints no content, and nothing of it leaves this machine.
set -eu
umask 022

day="${CONTINUO_DAY:-/Users/Shared/Continuo-acceptance}"
gh_at=/usr/local/bin/gh
laid="$HOME/.continuo-acceptance"
before="$HOME/Continuo-before-takeover"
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
  app="$1"
  [ -d "$app/Contents/MacOS" ] || stop "没有找到打包好的 App：$app"
  [ ! -e "$day" ] || stop "$day 已经在了，先看一眼里面是什么，再决定要不要删。"
  brew=$(command -v gh) || stop '这台电脑上没有 gh。'
  mkdir -p "$day/tools"
  cp -R "$app" "$day/tools/Continuo.app"
  cp -L "$brew" "$day/tools/gh"
  cp "$here/m1-owner-day.sh" "$here/m1-acceptance-home.sh" "$day/tools/"
  chmod 755 "$day/tools/gh" "$day/tools"/*.sh
  for step in \
    '0-装好 install' '1-布置试验甲 lay a' '1-布置试验乙 lay b' '2-登录GitHub github' \
    '3-改一处代码 code' '4-退出GitHub signout' '5-记下接管前的样子 record' \
    '6-和接管前比一比 compare' '9-收拾 clean'; do
    file="$day/${step%% *}.command"
    printf '#!/bin/sh\nexec "%s/tools/m1-owner-day.sh" %s\n' "$day" "${step#* }" > "$file"
    chmod 755 "$file"
  done
  echo "放好了：$day"
}

install_all() {
  [ ! -e /Applications/Continuo.app ] ||
    stop '「应用程序」里已经有 Continuo 了。先叫准备的人看看是哪一版，再决定换不换。'
  [ ! -e "$gh_at" ] || stop "$gh_at 已经在了，不是这里放的，没有动它。"
  echo '要在「应用程序」里放 Continuo，再给测试账号放一份 gh。请输入这台 Mac 的登录密码（输入时不显示）。'
  sudo mkdir -p "$(dirname "$gh_at")"
  sudo install -o root -g wheel -m 755 "$day/tools/gh" "$gh_at"
  cp -R "$day/tools/Continuo.app" /Applications/Continuo.app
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
  [ ! -f "$laid" ] || stop '这一步在你自己的账号里做。'
  [ ! -e "$before" ] || stop "已经记过了，在 $before。要重新记，先把那个文件夹改个名字。"
  umask 077
  mkdir "$before"
  look > "$before/look.txt"
  driver > "$before/task-driver.txt"
  # Copies as well: what is needed to put things back by hand, should nothing else work.
  (cd "$HOME" && { files; ls .claude.json .claude-personal/.claude.json 2> /dev/null || true; } |
    sort -u | tar -cf "$before/files.tar" -T -)
  echo "记好了，$(wc -l < "$before/look.txt" | tr -d ' ') 项，在 $before。"
  echo '里面有一份原文件的副本，可能带着密钥，只有你的账号能读，不要发给别人。'
}

compare() {
  [ -f "$before/look.txt" ] || stop '还没有记过，先双击「5-记下接管前的样子」。'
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
  if [ -f "$gh_at" ] && [ "$(sha "$gh_at")" = "$(sha "$day/tools/gh")" ]; then
    echo '要拿走给测试账号用的那份 gh，请输入登录密码。'
    sudo rm "$gh_at"
  fi
  rm -rf "$day"
  echo "收拾好了。Continuo 留在「应用程序」里。$before 等你放心了再自己删。"
}

case "${1-}" in
  prepare) prepare "${2:?the packaged Continuo.app}" ;;
  install) install_all ;;
  lay) lay "${2:?a or b}" ;;
  github | signout | code | record | compare | clean) "$1" ;;
  *) sed -n '2,15p' "$0"; exit 2 ;;
esac
