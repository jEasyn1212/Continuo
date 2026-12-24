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

test("A directory that was moved during a write is named", () => {
  const pending = (moved: string[]) =>
    describeError(
      new ServiceError("journal_pending", "", { paths: ["~/a"], moved }),
    );
  expect(pending(["~/.claude/skills"]).next).toContain("~/.claude/skills");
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
  expect(said.next).toContain("点「恢复跟随」");
  expect(said.next).toContain("codex/desk 要什么现在还判断不了，");
  expect(text({ conflicts, others: others.slice(0, 2) }).next).toContain(
    "或者先决定它们在等的改动",
  );
  // One landing applied by itself has no `others`.
  expect(text({ conflicts }).next).toContain("codex、codex/work");
  const other = [{ kind: "content", targets: ["codex"], path: "~/a" }];
  expect(text({ conflicts: other }).title).toBe(ERRORS.blocked[0]);
});

test("Why a landing is not written has its own words, and what to do", () => {
  const standing = read("crates/continuo-core/src/v2/effective/standing.rs");
  for (const reason of [
    "given_back",
    "not_started",
    "takeover_lost",
    "takeover_record",
  ]) {
    if (reason !== "takeover_record") expect(standing).toContain(`"${reason}"`);
    const { title, next } = describeError(
      new ServiceError("blocked", "raw words", { reason, target: "codex" }),
    );
    expect(title).not.toBe(ERRORS.blocked[0]);
    expect(next).toContain("本机应用页");
  }
});

test("A shared connection that cannot be released says what differs or what is missing", () => {
  const said = (details: object) =>
    describeError(new ServiceError("blocked", "raw", { ...details }));
  const differs = said({
    reason: "readers_differ",
    targets: ["codex", "codex/work"],
    differs: ["命令：codex 是 a，codex/work 是 b"],
  });
  expect(differs.title).toContain("没有放行");
  expect(differs.next).toContain("命令：codex 是 a，codex/work 是 b。");
  const missing = said({
    reason: "program_not_mapped",
    command: "paper-scan",
    target: "codex/work",
  });
  expect(missing.title).toContain("paper-scan");
  expect(missing.next).toContain("codex/work");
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
    [{ why: "own" }, "不是 Continuo 写的", "接管", "~/.codex/config.toml"],
    [{ why: "not_applied" }, "还没有对它应用过", "应用这个落点"],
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
    [{ reason: "no_route" }, "没有用到这个密钥", "不用放行"],
    [{ reason: "no_route", why: "not_here" }, "停用", "放回布局"],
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
    ["taken_back", "私有仓被退回去了"],
    ["replaced", "现在里面没有它"],
  ]) {
    const text = said({ reason, stop, operation: "device.approve" });
    expect(text).toContain(what);
    expect(text).toContain("「需要修复」");
    expect(text).not.toContain("立即同步");
  }
  const undo = "要取消信任，另外移除这台设备";
  expect(said({ reason: "publication_arrived", undo })).toContain(undo);
  expect(said({ reason: "publication_unasked" })).toContain("连不上私有仓");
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
