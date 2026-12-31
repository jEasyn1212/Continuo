import { readFileSync } from "node:fs";
import path from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { ServiceError } from "../api";
import { describeError, ErrorNotice, ERRORS } from "./errors";
afterEach(cleanup);

const read = (file: string) =>
  readFileSync(path.resolve(import.meta.dirname, "../../../..", file), "utf8");

test("Every code of the service and of the local Web has Chinese words and a next step", () => {
  const core = [
    ...read("crates/continuo-core/src/v2/contract/error.rs").matchAll(
      /Code::\w+ => "([a-z0-9_]+)"/g,
    ),
  ].map((m) => m[1]);
  const web = [
    ...`${read("apps/desktop/web/server.mjs")}${read("apps/desktop/web/mcp-client.mjs")}`.matchAll(
      /"([a-z]+_[a-z_]+)"/g,
    ),
  ].map((m) => m[1]);
  expect(core).toHaveLength(28);
  expect(web.length).toBeGreaterThan(3);
  for (const code of [...core, ...web]) {
    expect(Object.keys(ERRORS)).toContain(code);
    const { title, next } = describeError(new ServiceError(code, "raw words"));
    for (const text of [title, next]) {
      expect(text).toMatch(/[一-鿿]/);
      expect(text).not.toContain("raw words");
      expect(text).not.toContain(code);
    }
  }
});

test("The service's own words are folded away, and an unknown code still reads well", () => {
  render(
    <ErrorNotice
      error={
        new ServiceError("odd_code", "library is not clean", {
          paths: ["notes/a.md", "notes/b.md"],
        })
      }
    />,
  );
  const notice = screen.getByRole("alert");
  expect(notice.querySelector("strong")!.textContent).toBe("这一步没有完成");
  const folded = notice.querySelector("details")!;
  expect(folded.open).toBe(false);
  expect(folded.textContent).toContain("library is not clean (odd_code)");
  expect(folded.textContent).toContain("notes/b.md");
  expect(screen.queryByRole("button")).toBeNull();
});

test("New content that is not on this machine yet names what stops it", () => {
  const behind = (message: string, more: object) =>
    describeError(
      new ServiceError("blocked", message, {
        ...{ commit: "c1", reason: "behind" },
        ...more,
      }),
    );
  const said = behind("x", {});
  expect(said.title).toContain("还没做完");
  expect(said.next).toContain("立即同步");
  const cause = { code: "blocked", message: "~/.claude 是一个链接" };
  const why = `库的新内容还没写完，卡在这一处：${cause.message}。先处理它，再同步一次`;
  expect(behind(why, { cause }).next).toContain(cause.message);
});

test("A directory that was moved during a write is named", () => {
  const pending = (moved: string[]) =>
    describeError(
      new ServiceError("journal_pending", "", { paths: ["~/a"], moved }),
    );
  expect(pending(["~/.claude/skills"]).next).toContain("~/.claude/skills");
  expect(pending(["~/.claude/skills"]).next).toContain("「待处理」");
  expect(pending([]).title).toBe(ERRORS.journal_pending[0]);
});

test("A write that failed halfway says what became of the files", () => {
  const said = (code: string, details: object) =>
    describeError(new ServiceError(code, "raw", { ...details }));
  const back = said("io_error", { rolled_back: true });
  expect(back.title).toContain("已经全部退回原样");
  expect(back.next).toBe(ERRORS.io_error[1]);
  expect(said("io_error", { finished: true }).title).toContain("已经写完");
  expect(said("io_error", {}).title).toBe(ERRORS.io_error[0]);

  const kept = said("external_change", {
    rolled_back: true,
    kept: ["~/.claude/CLAUDE.md"],
  });
  expect(kept.title).toContain("那份改动留着没动");
  expect(kept.next).toContain("~/.claude/CLAUDE.md");
  const lib = [1, 2, 3, 4, 5].map((n) => `~/lib/${n}.md`);
  const stuck = said("journal_pending", {
    paths: lib,
    stuck: lib.map((path) => ({ path, code: "io_error", reason: "denied" })),
  });
  expect(stuck.title).toContain("有文件退不回去");
  expect(stuck.next).toContain("~/lib/3.md 等 5 个");
  expect(stuck.next).toContain("然后同步一次");
  expect(stuck.detail).toContain("~/lib/5.md");

  const lock = "~/.config/continuo/staging/worktrees/library/index.lock";
  const held = {
    paths: [lock],
    stuck: [{ path: lock, code: "git_failed", reason: "locked" }],
    git: [{ pid: 71, name: "git" }],
    next: "wait",
  };
  const waits = said("journal_pending", held);
  expect(waits.title).toContain("库文件夹被别的程序占着");
  expect(waits.next).toContain("git（进程 71）");
  expect(waits.next).toContain(`要手工删 ${lock}，先确认没有程序在用`);
  const unknown = said("git_failed", { paths: [lock], git: [] });
  expect(unknown.title).toContain("没有做任何改动");
  expect(unknown.next).toContain("先关掉正在用这个文件夹的 Git 程序");
});

test("A record of our own that got too large says so, and what helps", () => {
  const { title, next } = describeError(
    new ServiceError("too_large", "生效账本会有 33.0 MB，所以什么都没有写", {
      path: "~/.config/continuo/effective.json",
      most: 33554432,
      next: "满 30 天以后再试",
    }),
  );
  expect(title).toBe("生效账本会有 33.0 MB，所以什么都没有写");
  expect(next).toBe("满 30 天以后再试。");
  expect(describeError(new ServiceError("too_large", "raw", {})).title).toBe(
    ERRORS.too_large[0],
  );
});

test("A file changed after it was written says what to put back, and where that is", () => {
  const said = (before: object[]) =>
    describeError(new ServiceError("journal_pending", "raw", { before }));
  const kept = "~/.config/continuo/state/writer/backup-1.json";
  const body = `~/.config/continuo/state/texts/${"a".repeat(64)}`;
  const { title, next } = said([
    { path: "~/my notes/a.md", was: "file", mode: "0644", backup: body },
    { path: "~/b", was: "link", backup: kept },
    { path: "~/c", was: "nothing" },
  ]);
  expect(title).toContain("后来又被改过");
  expect(next).toContain("到「待处理」里处理：改过的留着，其余的退回");
  expect(next).toContain("那次写入之前的样子");
  expect(next).toContain(`~/my notes/a.md 的原文在 ${body}`);
  expect(next).toContain("复制回去后将权限恢复为 0644");
  expect(next).not.toContain("base64");
  expect(next).toContain(`~/b 那时是一个链接，指向哪里写在 ${kept}`);
  expect(next).toContain("~/c 那时还没有，把现在的移走");
});

test("The state of this computer is not shown while a write is still open", () => {
  const said = (paths: string[]) =>
    describeError(
      new ServiceError("journal_pending", "", { paths }, "local.status"),
    );
  expect(said(["~/a"]).title).toContain("停在一半");
  expect(said(["~/a"]).next).toContain("还没退回的文件：~/a。");
  expect(said([]).next).not.toContain("还没退回的文件");
});

test("Landings that want something else at one place are named with what they want", () => {
  const conflicts = [
    { kind: "install_mode", targets: ["codex", "codex/work"], path: "~/a" },
  ];
  const text = (details: object) =>
    describeError(new ServiceError("blocked", "raw", { ...details }));
  const link = { install: "symlink", same_content: true };
  const others = [
    { target: "codex/work", state: "unchanged", wants: link },
    {
      target: "codex/home",
      state: "waiting",
      wants: { install: "copy", same_content: false },
    },
    { target: "codex/trip", state: "kept", wants: { removed: true } },
    { target: "codex/desk", state: "waiting", wants: null },
  ];
  const said = text({ conflicts, others });
  expect(said.title).toContain("没有做任何改动");
  expect(said.next).toContain("codex/work 要软链；");
  expect(said.next).toContain(
    "codex/home 要副本，要的内容是另一个版本，它自己也在等你决定；",
  );
  expect(said.next).toContain(
    "codex/trip 没有这一项，因为你在这台电脑上选过不要这次改动",
  );
  expect(said.next).toContain("到「同步」的记录里对它点「重新跟着更新」");
  expect(said.next).toContain("codex/desk 要什么现在还判断不了，");
  expect(text({ conflicts, others: others.slice(0, 2) }).next).toContain(
    "或者先决定它们在等的改动",
  );
  // One landing applied by itself has no `others`.
  expect(text({ conflicts }).next).toContain("codex、codex/work");
  const other = [{ kind: "content", targets: ["codex"], path: "~/a" }];
  expect(text({ conflicts: other }).title).toBe(ERRORS.blocked[0]);
});

test("Places that cannot be written are named with what helps", () => {
  const { title, next } = describeError(
    new ServiceError("blocked", "还不能退回", {
      unwritable: [
        { path: "~/a", reason: "这个文件上了锁" },
        { path: "~/b", reason: "这个目录现在不在" },
      ],
    }),
  );
  expect(title).toBe("有位置现在写不了，没有做任何改动");
  expect(next).toContain("~/a：这个文件上了锁；~/b：这个目录现在不在。");
});

test("A write that other landings came to use says whose writes go back first", () => {
  const { title, next } = describeError(
    new ServiceError("blocked", "other targets need what this receipt wrote", {
      targets: ["codex/work"],
      paths: ["~/.agents/skills/fold"],
    }),
  );
  expect(title).toBe(
    "codex/work 也在用那次写入的内容，不能单独退回，没有做任何改动",
  );
  expect(next).toContain("先把 codex/work 后来的写入退回，再退这一次");
});

test("What keeps the library folder at its code is named, and so is what has to come along", () => {
  const named = (landing: string) => ({ codex: "Codex" })[landing] ?? landing;
  const said = (code: string, message: string, details: object) =>
    describeError(new ServiceError(code, message, { ...details }), named);
  const holds = said("blocked", "库文件夹现在换不到这份代码，所以……", {
    item: "codex:mcp:crane",
    next: "deal with what `holding` names",
    holding: [
      { item: "codex:mcp:press", reason: "它被手改过" },
      { path: "~/library/skills/tool/server.py", reason: "里面有改动" },
    ],
  });
  expect(holds.title).toBe("库文件夹现在换不到这份代码，没有做任何改动");
  expect(holds.next).toBe(
    "Codex 的 press：它被手改过；~/library/skills/tool/server.py：里面有改动。先处理这些，再试一次。",
  );
  const edited = said("external_change", "the native file was edited", {
    holding: [{ item: "codex:mcp:press", reason: "它被手改过" }],
  });
  expect(edited.title).toContain("这份代码现在换不了，没有做任何改动");
  expect(edited.next).toContain("Codex 的 press：它被手改过。");
  const part = said("invalid_params", "raw", {
    missing: ["codex:mcp:press", "claude-desk:mcp:press"],
    together: [{ item: "codex:mcp:crane", version: "a" }],
  });
  expect(part.title).toContain("只能一起决定");
  expect(part.next).toBe(
    "还要一起选上：Codex 的 press、claude-desk 的 press。",
  );
});

test("A step that needs the latest code leads to what keeps the old one", () => {
  const { title, next } = describeError(
    new ServiceError("blocked", "raw", {
      commit: "b",
      checkout: "a",
      items: ["codex:mcp:crane"],
      next: "sync.unpin",
    }),
  );
  expect(title).toContain("要用库里最新的代码，没有做任何改动");
  expect(next).toContain("重新决定");
});

test("A place that keeps the library back is named, and nothing is asked to be decided", () => {
  const place = {
    target: "codex",
    agent: "codex",
    path: "~/.agents/skills",
    reason: "现在不在，放回来就一起继续",
  };
  const said = (next: string, more: object) =>
    describeError(
      new ServiceError("blocked", "raw", {
        ...{ commit: "b", checkout: "a", items: ["codex:skill:fold"], next },
        ...more,
      }),
    );
  const only = said("这些位置处理好，再同步一次就继续", {
    unreachable: [place],
  });
  expect(only.title).toContain("没有做任何改动");
  const away = "codex 的 ~/.agents/skills：现在不在，放回来就一起继续";
  expect(only.next).toBe(`${away}。处理好以后再同步一次就行，不用你决定什么。`);
  // Several things may be in the way at once, and each is told.
  const links = [
    { path: "/Users/me/bin/a", reason: "它指着库文件夹", next: "删掉它。" },
  ];
  const all = said("逐条接受或拒绝（sync.decide）", {
    unreachable: [place],
    links,
  }).next;
  expect(all).toContain(
    `${away}；以前装的链接 ~/bin/a：它指着库文件夹。删掉它。处理好以后再同步一次。`,
  );
  expect(all).toContain("另外，先到「待处理」决定还在等的改动");
});

test("A directory that is not there is not something deleted from the library", () => {
  const { title, next } = describeError(
    new ServiceError("not_found", "raw", { missing_directory: "~/paper/hm" }),
  );
  expect(title).toBe("目录 ~/paper/hm 现在不在");
  expect(next).toContain("放回来就行");
});

test("Why a landing is not written has its own words, and what to do", () => {
  const standing = read("crates/continuo-core/src/v2/effective/standing.rs");
  for (const reason of [
    "given_back",
    "abandoned",
    "not_started",
    "takeover_lost",
    "takeover_record",
  ]) {
    if (reason !== "takeover_record") expect(standing).toContain(`"${reason}"`);
    const { title, next } = describeError(
      new ServiceError("blocked", "raw words", { reason, target: "codex" }),
    );
    expect(title).not.toBe(ERRORS.blocked[0]);
    expect(next).toMatch(/「Agent」|「设置」/);
  }
});

test("A write whose backup is lost says that the others still go back", () => {
  const state = read("crates/continuo-core/src/v2/writer/state.rs");
  expect(state).toContain('"backup_lost"');
  const { title, next } = describeError(
    new ServiceError("io_error", "raw words", { reason: "backup_lost" }),
  );
  expect(title).toContain("备份丢了或者不完整");
  expect(next).toContain("别的写入照常能退");
  expect(next).toContain("到「Agent」里打开这份配置重新写入");
});

test("A write that cannot go back because the library moved on says what to do there", () => {
  const ledger = read("crates/continuo-core/src/v2/secrets/grants/ledger.rs");
  expect(ledger).toContain('"source_changed"');
  const { title, next } = describeError(
    new ServiceError("blocked", "raw words", {
      reason: "source_changed",
      path: "~/.codex/config.toml",
    }),
  );
  expect(title).toContain("没有撤回");
  expect(next).toContain("改回当时的内容");
  expect(next).toContain("到「Agent」里打开这份配置重新写入");
});

test("What has to be taken back first is named with its time, its entries and where", () => {
  const named = (landing: string) => ({ codex: "Codex" })[landing] ?? landing;
  const said = (first: object[]) =>
    describeError(
      new ServiceError("blocked", "raw", {
        // What it says besides is in the details for troubleshooting.
        holding: [{ item: "codex:mcp:press", reason: "raw" }],
        targets: ["codex"],
        first,
      }),
      named,
    );
  const at = new Date(2026, 11, 24, 10, 35).getTime() / 1000;
  const round = {
    kind: "round",
    record: "r",
    at,
    items: ["codex:always:house", "claude-desk:always:house"],
  };
  const one = said([round]);
  expect(one.title).toBe("后来还有 1 次写入要先撤回，没有做任何改动");
  expect(one.next).toBe(
    "2026年12月24日 10:35 的同步后写入（Codex 的 house、claude-desk 的 house），到「同步」的记录里撤回。然后再来撤回这一次。",
  );
  const two = said([
    { kind: "takeover", batch: "b", at, items: ["codex:skill:fold"] },
    { kind: "apply", receipt: "a", items: ["codex:always:house"] },
  ]);
  expect(two.title).toContain("还有 2 次写入");
  expect(two.next).toMatch(/^从最近的一次开始：2026年12月24日 10:35 的交接/);
  const many = said(Array.from({ length: 5 }, () => round));
  expect(many.title).toContain("还有 5 次写入");
  expect(many.next.split("同步后写入")).toHaveLength(4);
  expect(many.next).toContain("；再往前还有 2 次，");
  // No time is known for this one.
  expect(two.next).toContain("全部还原；写入（Codex 的 house），");
});

test("A shared connection that cannot be released says what differs or what is missing", () => {
  const said = (details: object) =>
    describeError(new ServiceError("blocked", "raw", { ...details }));
  const differs = said({
    reason: "readers_differ",
    targets: ["codex", "codex/work"],
    differs: ["命令：codex 是 a，codex/work 是 b"],
  });
  expect(differs.title).toContain("没有允许它用密钥");
  expect(differs.next).toContain("命令：codex 是 a，codex/work 是 b。");
  const missing = said({
    reason: "program_not_mapped",
    command: "paper-scan",
    target: "codex/work",
  });
  expect(missing.title).toContain("paper-scan");
  expect(missing.next).toContain("codex/work");
});

test("Why nothing could be released is told in the service's words", () => {
  for (const reason of [
    "none_together",
    "not_lapsed",
    "program_invalid",
    "secret_too_common",
  ]) {
    const own = "密钥「press」太短，允许以后分不清哪里是它。换一个再允许。";
    const said = describeError(new ServiceError("blocked", own, { reason }));
    expect(said.title).toMatch(/，没有做任何改动$/);
    expect(said.title).not.toBe(ERRORS.blocked[0]);
    expect(said.next).toBe(own);
  }
});

test("What stands in the way of a release or of taking it back is told in plain words", () => {
  const said = (code: string, message: string, details: object) =>
    describeError(
      new ServiceError(code, message, { ...details }, "secret.revoke"),
    );
  for (const reason of ["duplicate_key", "unusual_format", "value_remains"]) {
    const own = "/tmp/config.yaml 里有两条「press」，打开它只留下一条";
    const { title, next } = said("blocked", own, { reason });
    expect(title).toContain("要先手工改");
    expect(next).toBe(`${own}。`);
  }
  // It names the line, also where it stops a landing that would read the file from now on.
  const where =
    "连接「press」写在 /tmp/config.toml，被手工改过，第 7 行还有密钥";
  for (const [code, reason] of [
    ["blocked", "native_changed"],
    ["external_change", undefined],
  ] as const) {
    const { title, next } = said(code, `${where}（命令行是 secret.revoke）`, {
      ...{ reason, entry: "press", lines: [7] },
    });
    expect(title).toContain("press");
    expect(next).toBe(`${where}。`);
  }
  const special = said("blocked", "raw words", {
    ...{ reason: "special_permissions", path: "~/.codex/run" },
  });
  expect(special.title).toContain("没有做任何改动");
  expect(special.next).toContain("~/.codex/run 的特殊权限位");
  expect(special.title + special.next).not.toContain("raw words");
  const edited = said("blocked", "native_changed", {
    ...{ reason: "native_changed", path: "/tmp/config.toml" },
  });
  expect(edited.title).toContain("手改过");
  expect(edited.next).toContain("/tmp/config.toml");
  expect(edited.title + edited.next).not.toContain("native_changed");
  // For a release: which agent, which connection, and what has to be done first.
  const why = (more: object) =>
    said("blocked", "raw", {
      ...{ reason: "native_changed", for: "codex/work", entry: "press" },
      ...{ path: "/Users/ann/.codex/config.toml", ...more },
    });
  for (const [more, ...words] of [
    [{ why: "own" }, "不是 Continuo 写的", "交接", "~/.codex/config.toml"],
    [{ why: "not_applied" }, "还没有写进去过", "「Agent」里打开这份配置"],
    [{ why: "edited" }, "手改过", "选好留哪一份", "~/.codex/config.toml"],
    [
      {
        reason: "native_mode",
        why: "hard_link",
        says: "它在别处还有一个硬链接",
      },
      ...["它的配置文件现在不能写", "它在别处还有一个硬链接。"],
    ],
    [{ reason: "native_mode" }, "它的配置文件现在不能写", "是不是你自己的"],
    [{ reason: "no_route" }, "没有用到这个密钥", "不用允许"],
    [{ reason: "no_route", why: "not_here" }, "停用", "放回这一套"],
  ] as [object, ...string[]][]) {
    const { title, next } = why(more);
    expect(title).toContain("codex/work");
    for (const word of words) expect(title + next).toContain(word);
  }
  expect(why({ why: "own" }).title).toContain("「press」");
  const link =
    "/Users/ann/.claude 是一个链接，指到 /Users/ann/b。把它换掉，再试一次";
  expect(said("out_of_scope", link, { why: "link" })).toMatchObject({
    title: "要读写的地方有一个链接，没有做任何改动",
    next: "~/.claude 是一个链接，指到 ~/b。把它换掉，再试一次。",
  });
  const note = "笔记「desk」第 3 行读不了";
  expect(said("invalid_format_v1", note, { reason: "note_head" }).next).toBe(
    `${note}。改好以后再试一次。`,
  );
  expect(
    said("blocked", "raw", { reason: "ambiguous_route", entries: ["a", "b"] })
      .title,
  ).toContain("分不清要动哪一条");
  expect(said("not_found", "raw", {}).title).toContain("没有可收回的");
});

test("A backup that is gone after 30 days says so, and what helps instead", () => {
  const gone = (details: object) =>
    describeError(
      new ServiceError(
        "not_found",
        "那次写入的备份已经到期，不能逐字节退回，什么都没改。要让文件回到库里的内容，重新写入这份配置（命令行是 local.apply）",
        { path: "~/.codex/AGENTS.md", ...details },
      ),
    );
  const { title, next } = gone({ reason: "backup_expired" });
  expect(title).toContain("备份已经到期");
  expect(next).toContain("什么都没改");
  expect(next).toMatch(/重新写入这份配置。$/);
  // Anything else that is not there is said as before.
  expect(gone({}).title).toBe("没有找到要看的内容");
});

test("Each reason a private repository could not be used has its own words", () => {
  const reasons = [
    ...read("crates/continuo-core/src/v2/git/publish/remote.rs").matchAll(
      /"(remote_[a-z]+|github_[a-z_]+|repository_not_visible|git_settings)"/g,
    ),
  ].map((m) => m[1]);
  expect(new Set(reasons).size).toBe(6);
  const said = [...new Set(reasons)].map((reason) => {
    const text = describeError(
      new ServiceError("blocked", "raw words", { reason }),
    );
    for (const words of [text.title, text.next]) {
      expect(words).toMatch(/[一-鿿]/);
      expect(words).not.toContain("raw words");
      expect(words).not.toContain(reason);
    }
    return text.title;
  });
  expect(new Set(said).size).toBe(6);
  expect(said).not.toContain(ERRORS.blocked[0]);
});

test("An agent's new version is named, and told apart from one that did not answer", () => {
  const versions = [{ agent: "codex", before: "0.177.4", now: "0.178.0" }];
  for (const code of ["confirmation_stale", "plan_changed"]) {
    const { title } = describeError(new ServiceError(code, "", { versions }));
    expect(title).toContain("codex 的版本从 0.177.4 变成了 0.178.0");
    expect(title).toContain("没有做任何改动");
  }
  const { title } = describeError(
    new ServiceError("probe_failed", "", { agents: { codex: "timeout" } }),
  );
  expect(title).toContain("没有回答");
  expect(title).not.toContain("变");
});

test("Why macOS did not verify the owner is told apart", () => {
  const titles = ["failed", "cancelled", "unavailable"].map(
    (reason) =>
      describeError(
        new ServiceError("confirmation_declined", "", {
          assurance: "owner",
          reason,
        }),
      ).title,
  );
  expect(new Set(titles).size).toBe(3);
  for (const title of titles) expect(title).toContain("没有做任何改动");
});

test("A linked directory is named, with what to do about it", () => {
  const { title, next, detail } = describeError(
    new ServiceError("out_of_scope", "raw words", {
      path: "~/.claude/skills",
      reason: "它是一个链接，不顺着它读写",
      next: "put a real directory in its place",
    }),
  );
  expect(title).toContain("~/.claude/skills");
  expect(title).toContain("链接");
  expect(next).toContain("普通目录");
  expect(detail).toContain("put a real directory in its place");
  const twice = describeError(
    new ServiceError("out_of_scope", "raw words", {
      path: "~/.claude/CLAUDE.md",
      reason:
        "这个文件在别处还有一个硬链接；把它另存一份，再放回原处，就能继续",
    }),
  );
  expect(twice.title).toContain(
    "~/.claude/CLAUDE.md：这个文件在别处还有一个硬链接",
  );
  expect(twice.next).toBe("把它另存一份，再放回原处，就能继续。");
  expect(describeError(new ServiceError("out_of_scope", "")).title).toBe(
    ERRORS.out_of_scope[0],
  );
});

test("An operation whose push was interrupted is named, with the one step that helps", () => {
  const { title, next } = describeError(
    new ServiceError("blocked", "raw words", {
      reason: "publication_unsettled",
      operation: "library.encrypt",
      next: "sync.run",
    }),
  );
  expect(title).toContain("「整份加密」");
  expect(next).toContain("立即同步");
});

test("Each way an interrupted push can end says what the person can do", () => {
  const said = (details: Record<string, unknown>) => {
    const text = describeError(
      new ServiceError("blocked", "raw words", details),
    );
    expect(JSON.stringify(text.title + text.next)).not.toContain("raw words");
    return `${text.title}。${text.next}`;
  };
  const reason = "publication_unsettled";
  for (const [stop, what] of [
    ["built_on", "没有推上去"],
    ["taken_back", "私有仓库被退回去了"],
    ["replaced", "现在里面没有它"],
  ]) {
    const text = said({ reason, stop, operation: "device.approve" });
    expect(text).toContain(what);
    expect(text).toContain("到「同步」里选怎么处理");
    expect(text).not.toContain("立即同步");
  }
  const undo = "要取消信任，另外移除这台设备";
  expect(said({ reason: "publication_arrived", undo })).toContain(undo);
  expect(said({ reason: "publication_unasked" })).toContain("连不上私有仓库");
  const asked = said({
    publication: "unknown",
    reason: "publication_unfinished",
  });
  expect(asked).toContain("已经推上去了");
  expect(asked).not.toContain("不能确定");
  const file = "~/.config/continuo/state/secrets/device.json";
  const damaged = said({ reason: "record_damaged", file });
  expect(damaged).toContain(file);
  expect(damaged).toContain("重建这份记录");
  const denied = { publication: "unknown", reason: "push_permission" };
  expect(said(denied)).toContain("推送权限");
});

test("An agent that is not written because of its version is named, with what to do", () => {
  for (const [code, reason] of [
    ["blocked", "version_unknown"],
    ["blocked", "version_unsupported"],
    ["probe_failed", "no_answer"],
  ]) {
    const { title, next } = describeError(
      new ServiceError(code, "认不出 Codex 的版本，没有做任何改动", {
        reason,
        agent: "codex",
        next: "只找这三处。改好以后再试一次。",
      }),
    );
    expect(title).toBe("认不出 Codex 的版本，没有做任何改动");
    expect(next).toBe("只找这三处。改好以后再试一次。");
  }
});

test("Why no system dialog appears is told apart, and nobody is sent to pass one", () => {
  const about = (details: object) =>
    describeError(
      new ServiceError("needs_local_confirmation", "", { ...details }),
    );
  const next = "先找出并停掉那个程序，不要去通过它弹的框。";
  const paused = { reason: "owner_paused", wait_seconds: 252, next };
  expect(about(paused).title).toContain("连续几次没有通过");
  expect(about(paused).next).toBe(`再等 5 分钟后重试。${next}`);
  expect(about({ ...paused, damaged: true }).title).toContain("记录坏过");
  const busy = about({ reason: "owner_count_busy", next: "看是谁占着。" });
  expect(busy.title).toContain("正占着");
  expect(busy.next).toBe("看是谁占着。");
  const lock = { reason: "owner_count_unreadable", file: "~/x.lock" };
  expect(about(lock).next).toContain("~/x.lock");
});

test("One place that is in the way is named with what helps there", () => {
  const details = {
    target: "hermes",
    path: "~/.hermes/skills",
    reason: "没有权限读这个目录；改回权限就能继续",
  };
  const said = (code: string, more = {}) =>
    describeError(new ServiceError(code, "raw", { ...details, ...more }));
  expect(said("blocked")).toMatchObject({
    title: "hermes 现在写不了，没有动它",
    next: `${details.path}：${details.reason}。`,
  });
  expect(said("io_error", { rolled_back: true })).toMatchObject({
    title: "写到一半没有成功，已经全部退回原样",
    next: `${details.path}：${details.reason}。`,
  });
  // A code is nothing to show.
  expect(said("blocked", { reason: "install_mode" }).next).not.toContain(
    "install_mode",
  );
});

test("blocked errors carrying targets[].message explain the real reason in plain Chinese with affected configs", () => {
  const title = (t: string) =>
    ({ "claude-work": "Claude Code · 工作", "codex/work": "Codex · 工作" })[
      t
    ] ?? t;
  const collide = describeError(
    new ServiceError(
      "blocked",
      "this machine could not render these targets after the edit; nothing was written",
      {
        targets: [
          {
            target: "claude-work",
            code: "blocked",
            message: "same skill name has different content",
          },
          {
            target: "codex/work",
            code: "blocked",
            message: "same skill name has different content",
          },
        ],
      },
    ),
    title,
  );
  expect(collide.title).toContain("同名");
  expect(collide.title).not.toContain("这一步现在不能做");
  expect(collide.next).toContain("Claude Code · 工作、Codex · 工作");
  expect(collide.next).not.toContain("通常是有改动在等你决定");
  expect(collide.next).toContain("给谁用");

  const cyclic = describeError(
    new ServiceError("blocked", "raw", {
      targets: [
        {
          target: "claude-work",
          code: "blocked",
          message: "cyclic skill dependency",
        },
      ],
    }),
    title,
  );
  expect(cyclic.title).toContain("互相依赖");
  expect(cyclic.next).toContain("Claude Code · 工作");
});
