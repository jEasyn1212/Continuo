// 「同步」这一页说现在怎样：等你决定的、因为版本先不写的、停着的各算各的。从旧同步页的用例搬来。
import { act, cleanup, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Held } from "../../common/sync/model";
import {
  Ask,
  begin,
  click,
  confirmed,
  HELD,
  lists,
  made,
  No,
  open,
  page,
  REPORT,
  settle,
  status,
  world,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);

const one = (target: string, more: Partial<Held> = {}, id = "git-flow") => ({
  ...{ ...HELD, ...more },
  item: `${target}:skill:${id}`,
  key: { ...HELD.key, target, id },
});
const waits = (held: Held[], more: object = {}) => {
  world.answers["sync.held"] = lists({ held, ...more });
  world.answers["sync.status"] = status({ held: held.map((h) => h.item) });
};
/** 侧栏里「待处理」那一行的字。 */
const todo = () => screen.getByRole("link", { name: /^待处理/ }).textContent;
const link = (name: RegExp) =>
  screen.getByRole("link", { name }).getAttribute("href");
const VERSION = { reasons: [{ reason: "no_answer" }] };
const AWAY = {
  target: "claude-work",
  agent: "claude-code",
  path: "~/.claude/skills",
  reason: "没有权限读这个目录；改回权限就能继续",
};
/** 每一条的读取，先不答，等 `answer` 才答。 */
function later(method: string) {
  const waiting: ((data: unknown) => void)[] = [];
  world.answers[method] = () => new Promise((done) => waiting.push(done));
  return async (data: unknown) => {
    await act(async () => waiting.splice(0).forEach((done) => done(data)));
    await settle();
  };
}

it("要人决定的、等版本的、停着的、同一处代码的，各算各的", async () => {
  const code = [one("codex"), one("claude-work")];
  const held = [
    ...code,
    one("claude-personal", { reasons: [{ reason: "version_unsupported" }] }),
    // 两样都占：先说位置，位置能用了才问版本。
    one("codex/work", { class: "pause", ...VERSION, unreachable: AWAY }),
  ];
  const change = {
    items: code.map(({ item }) => ({ item, version: "v" })),
    ...{ together: [], connections: [], skills: ["git-flow"] },
    targets: ["codex", "claude-work"],
    files: { total: 1, paths: ["skills/git-flow/run.sh"] },
  };
  waits(held, { code_changes: [change] });
  world.answers["sync.run"] = {
    ...{ remote: "r", pushed: true },
    apply: { applied: [], held, code_changes: [change] },
  };
  await open("sync");
  expect(page()).toContain("1 件等你处理");
  expect(page()).toContain("1 项改动因为版本先不写，不用你确认");
  expect(todo()).toBe("待处理1");
  await click("立即同步");
  expect(link(/^1 件等你处理$/)).toBe("#/todo");
});

it("还没读到每一项在等什么，就先不报数", async () => {
  const held = [one("claude-work"), one("claude-work", VERSION, "other")];
  waits(held);
  const answer = later("sync.held");
  await open("sync");
  expect(page()).not.toMatch(/等你决定|先不写|\d+ 处改动/);
  expect(todo()).toBe("待处理");
  await answer(lists({ held }));
  expect(page()).toContain("1 件等你处理");
  expect(page()).toContain("1 项改动因为版本先不写");
  expect(todo()).toBe("待处理1");
});

it("等决定的读不出来：照实说，不报一个数", async () => {
  waits([one("claude-work")]);
  world.answers["sync.held"] = new No("io_error");
  await open("sync");
  expect(page()).toContain("记录读不出来，不影响同步本身");
  expect(page()).not.toContain("等你决定");
  expect(todo()).toBe("待处理没读全");
});

it("一处位置停着：说清哪里、怎么办，不说成同步没成，也不来问人", async () => {
  const held = [
    one("claude-work", { class: "pause", unreachable: AWAY }),
    one("codex", { class: "pause", unreachable: AWAY }),
  ];
  waits(held);
  const landings = [AWAY, { ...AWAY, path: "~/.claude" }];
  world.answers["sync.status"] = status({
    held: held.map((h) => h.item),
    last_error: {
      at: 1_797_000_000,
      code: "blocked",
      message: "raw",
      landings,
    },
  });
  world.answers["sync.run"] = {
    ...{ remote: "r", pushed: true },
    apply: { applied: [HELD.key], held, unreachable: landings },
  };
  await open("sync");
  // 用同一个位置的那一份也算。
  expect(page()).toMatch(/2 (个落点|份配置)这次没有更新，别的都正常/);
  expect(page()).toContain("用的是同一个位置，一起停着");
  expect(page()).toContain(`~/.claude/skills ${AWAY.reason}。`);
  expect(page()).not.toMatch(/没有成功|等你决定/);
  expect(todo()).toBe("待处理");
  await click(/^(立即同步|再试一次)$/);
  expect(page()).toMatch(/有 2 (个落点|份配置)没有更新/);
  expect(todo()).toBe("待处理");
});

it("停着的有几份，要等读到了才报", async () => {
  const items = ["claude-work", "codex"].map((target) =>
    one(target, { unreachable: AWAY }),
  );
  world.answers["sync.status"] = status({
    held: items.map((h) => h.item),
    last_error: { at: 1, code: "blocked", message: "", landings: [AWAY] },
  });
  const answer = later("sync.held");
  await open("sync");
  expect(page()).toMatch(/有(落点|配置)这次没有更新，别的都正常/);
  expect(page()).not.toMatch(/\d+ (个落点|份配置)/);
  await answer(lists({ held: items }));
  expect(page()).toMatch(/2 (个落点|份配置)这次没有更新，别的都正常/);
});

it("库也在等那个位置时，不说别的都照常", async () => {
  const at = { ...AWAY, library: true };
  world.answers["sync.status"] = status({
    last_error: {
      ...{ at: 1_797_000_000, code: "blocked", message: "raw" },
      landings: [at],
    },
  });
  world.answers["sync.run"] = {
    ...{ remote: "r", pushed: true },
    apply: { unreachable: [at] },
  };
  await open("sync");
  const stays = /库也先停在这台电脑确认过的版本/;
  expect(page()).toMatch(stays);
  expect(page()).not.toContain("别的都正常");
  await click(/^(立即同步|再试一次)$/);
  expect(page()).toMatch(stays);
  expect(page()).not.toContain("别的都正常");
});

it("什么都没写成的，原因只说一遍", async () => {
  world.answers["sync.status"] = status({
    last_error: {
      ...{ at: 1_797_000_000, code: "io_error", message: "raw" },
      landings: [],
    },
  });
  world.answers["sync.run"] = {
    ...{ remote: "r", pushed: true },
    apply: { error: { code: "io_error", message: "raw" } },
  };
  await open("sync");
  const said = () => page().split("检查磁盘空间和文件权限").length - 1;
  expect(said()).toBe(1);
  await click(/^(立即同步|再试一次)$/);
  expect(said()).toBe(1);
});

it("库里的文件夹为什么停在旧的一版：说原因，也说去哪里", async () => {
  const next =
    "`items` 里有 2 个连接跑的是知识库文件夹里的同一份代码，新代码在等你决定";
  world.answers["local.status"] = {
    ...world.fake.machine,
    held_back: { items: ["claude-work:mcp:crane"], next },
  };
  await open("sync");
  const said = screen.getByRole("region", { name: "库里的文件夹停在旧的一版" });
  expect(said.textContent).toContain("有 2 个连接跑的是");
  expect(said.textContent).not.toContain("items");
  // 等着决定的读到了，才有去的地方。
  expect(said.querySelector("a")).toBeNull();
  cleanup();
  waits([one("claude-work")]);
  await open("sync");
  expect(
    screen
      .getByRole("region", { name: "库里的文件夹停在旧的一版" })
      .querySelector("a")!
      .getAttribute("href"),
  ).toBe("#/todo");
});

it("写到一半停了的排最前，直接去收好它", async () => {
  world.answers["sync.status"] = status({
    interrupted: { method: "sync.run", changed: 2 },
    notices: [{ record: "r1", at: 1, entries: [HELD.item] }],
  });
  await open("sync");
  expect(page()).toContain("上次写到一半停了");
  expect(link(/^去处理$/)).toBe("#/todo/cut");
  await act(async () => void (location.hash = "#/todo/cut"));
  await settle();
  expect(page()).toContain("上次没写完，先收好它");
});

it("记录读不了：说是哪个文件、怎么办，不说写好了", async () => {
  const file = "~/.config/continuo/state/writer/journal.json";
  world.answers["sync.status"] = status({
    damaged: {
      message: `上一次写入停在半路，它的记录读不了：${file}。它读得了以前，不会再往 agent 的文件里写新内容`,
      file,
      next: "从备份放回这个文件，再同步一次。没有备份就先留着它，不要删",
    },
  });
  // 要用到这份记录的都不答。
  world.answers["local.status"] = new No("journal_pending");
  await open("sync");
  expect(page()).toContain("有一份记录读不了");
  expect(page()).toContain(file);
  expect(page()).toContain("没有备份就先留着它，不要删。");
  expect(page()).not.toMatch(/(原生|配置)文件已写/);
  expect(link(/^去处理$/)).toBe("#/todo/damaged");
});

it("清理时读不了哪份配置的记录，原话说出来，能过去处理", async () => {
  const cleanup =
    "清理时发现配置 work 的记录读不了，仍保留它可能使用的敏感内容。";
  world.answers["sync.status"] = status({ cleanup });
  await open("sync");
  expect(link(/^清理时发现/)).toBe("#/settings/handover");
});

it("同步完：旧文件夹里留下的、要自己动手的都说", async () => {
  const step = "请在 ~/.hermes/config.yaml 里手工删掉「press」";
  world.answers["sync.run"] = {
    ...REPORT,
    apply: {
      left: [{ target: "hermes", home: "/x", removable: false }],
      manual_steps: [step],
    },
  };
  await open("sync");
  await click("立即同步");
  expect(link(/^旧文件夹里还留着一些内容/)).toBe("#/todo");
  expect(page()).toContain(`还要你自己做${step}`);
});

it("自动同步还没开始，每一页都说，读过说明才开始", async () => {
  const note = () => screen.queryByText(/自动同步还没开始/);
  const disclosure = ["会话可能继续用旧内容"];
  // 没有仓库就没有可开始的。
  world.answers["sync.status"] = status({
    ...{ disclosure, remote_configured: false },
  });
  await open("sync");
  expect(note()).toBeNull();
  world.answers["sync.acknowledge"] = (_: unknown, command: string) => {
    if (command === "api_confirm")
      world.answers["sync.status"] = status({
        ...{ disclosure: null, remote_configured: true },
      });
    return new Ask({});
  };
  for (const at of ["prompts", "agents", "sync"]) {
    cleanup();
    world.answers["sync.status"] = status({
      ...{ disclosure, remote_configured: true },
    });
    await open(at);
    expect(note()).not.toBeNull();
    await click("看说明");
    expect(location.hash).toBe("#/settings/general");
    expect(page()).toContain(disclosure[0]);
  }
  expect(made("sync.run")).toHaveLength(0);
  await click("知道了");
  await click("去确认");
  expect(note()).toBeNull();
});

const RECORD = {
  ...{ id: "r1", at: 1_797_000_000, kind: "confirmed", changes: [] },
  undo: null,
};
it("一次写进几份配置的是一行，展开才列每一份", async () => {
  const at = (entry: string, ...targets: string[]) =>
    targets.map((target) => `${target}:${entry}`);
  world.answers["sync.held"] = lists({
    records: [
      {
        ...RECORD,
        entries: [
          ...at("mcp:crane", "claude-work", "codex"),
          ...at("skill:fold", "claude-work"),
        ],
      },
    ],
  });
  await open("sync");
  const row = () => screen.getByRole("button", { name: /crane/ });
  expect(row().textContent).toContain("crane、fold");
  expect(page()).not.toMatch(/crane · .*工作/);
  await click(/crane/);
  expect(page()).toMatch(/crane · MCP Claude Code · 工作、Codex/);
  expect(page()).toMatch(/fold · 技能 Claude Code · 工作/);
});

it("说过不要的可以重新跟着更新，要在本机确认", async () => {
  world.answers["sync.held"] = lists({
    pins: [{ item: HELD.item, record: "", at: 1_797_000_000, undone: "" }],
  });
  world.answers["sync.unpin"] = new Ask({});
  await open("sync");
  await click(/还用旧的/);
  await click("重新跟着更新");
  await click("去确认");
  expect(confirmed("sync.unpin")[0].params).toEqual({ item: HELD.item });
  expect(page()).toContain("重新跟着更新了");
});

it.each([
  [{ code_changes: [{}] }, "回到待处理了。你决定之前还用旧代码"],
  [{ code_changes: null }, "点「立即同步」，它才会回到待处理"],
])("不要过的代码：一起再问，照服务的回答说（%o）", async (answer, says) => {
  const items = ["claude-work:mcp:crane", "codex:mcp:crane"].map((item) => ({
    ...{ item, version: "v" },
  }));
  world.answers["sync.held"] = lists({
    declined: [
      {
        ...{ items, together: [], connections: ["crane"], skills: [] },
        targets: ["claude-work", "codex"],
        files: { total: 1, paths: ["library/code/1.sh"] },
        ...{ at: 1_797_000_000, by: "revoke", record: null },
      },
    ],
    pins: items.map(({ item }) => ({ item, record: "", at: 1 })),
  });
  world.answers["sync.unpin"] = new Ask(answer);
  await open("sync");
  expect(todo()).toBe("待处理");
  await click(/还用旧的/);
  // 单独一项拿不回来。
  expect(screen.queryByRole("button", { name: "重新跟着更新" })).toBeNull();
  await click("重新决定");
  await click("去确认");
  expect(confirmed("sync.unpin")[0].params).toEqual({ items });
  expect(page()).toContain(says);
});

it("服务正忙的读取自己再试，不当成出错", async () => {
  let first = true;
  world.answers["sync.held"] = () => {
    if (!first) return lists({ held: [HELD] });
    first = false;
    return new No("busy");
  };
  world.answers["sync.status"] = status({ held: [HELD.item] });
  await open("sync");
  await screen.findByText(/1 件等你处理/, undefined, { timeout: 3000 });
  expect(screen.queryByRole("alert")).toBeNull();
});

it("这个版本还没有的操作：说没有，不给一个点了没用的按钮", async () => {
  world.fake.without.add("sync.run").add("secret.set");
  world.answers["sync.status"] = status({ failure: { count: 1, error: null } });
  await open("sync");
  expect(page()).toContain("上次没能写进 agent");
  expect(page()).toContain("尚未提供同步。");
  expect(screen.queryByRole("button", { name: /立即同步|再试/ })).toBeNull();
  cleanup();
  await open("settings/secrets");
  expect(page()).toContain("尚未提供填写密钥。");
  expect(screen.queryByRole("button", { name: "填一个新密钥" })).toBeNull();
});

it("同步页待处理数字与侧栏一致，手改与等决定合并为一行按件算", async () => {
  // 1 件手改 + 2 件改动（每件 2 份配置）= 共 3 件待处理，与侧栏一致
  const held = [
    one("claude-work", {}, "a"),
    one("codex", {}, "a"),
    one("claude-work", {}, "b"),
    one("codex", {}, "b"),
  ];
  waits(held);
  world.answers["local.status"] = {
    ...world.fake.machine,
    targets: [
      {
        target: "claude-work",
        agent: "claude-code",
        regions: [
          {
            region: {
              target: "claude-work",
              path: "~/.claude-work/CLAUDE.md",
              locator: null,
            },
            status: "edited",
            actions: ["reclaim", "restore"],
            other_targets: [],
            candidates: [],
          },
        ],
      },
    ],
  };
  await open("sync");
  expect(todo()).toBe("待处理3");
  expect(page()).toContain("3 件等你处理");
  expect(page()).not.toContain("有 1 处要先处理");
  expect(page()).not.toContain("处改动");
});
