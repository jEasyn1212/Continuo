// 「待处理」里和本机文件有关的几件：手改过的、写到一半停下的、搬走以后留下的、旧工具写回的。
// 从旧「本机应用」页的用例搬来，查的是同一件事。
import {
  act,
  cleanup,
  fireEvent,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  Ask,
  begin,
  click,
  confirmed,
  made,
  No,
  open,
  page,
  settle,
  status,
  world,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);

const HOME = "/Users/paper";
const target = "claude-work";
const place = (path: string, status: string, more: object = {}) => ({
  region: { target, path: `${HOME}/${path}`, locator: null },
  status,
  candidates: [{ id: "rules", kind: "note" }],
  other_targets: [],
  actions: [],
  ...more,
});
/** 这台电脑上第一份配置的状态。 */
const machine = (row: object) => {
  const { targets } = world.fake.machine as { targets: object[] };
  targets[0] = { target, agent: "claude-code", regions: [], ...row };
};
const answer = async (name: "去确认" | "取消") =>
  click(name, within(await screen.findByRole("dialog")));
const choose = async (name: string | RegExp) => {
  await act(async () => fireEvent.click(screen.getByRole("radio", { name })));
  await settle();
};

const TWO = ["rules", "travel"].map((id) => ({ id, kind: "note" }));
it.each([
  [
    "一处由几条拼成",
    { actions: ["restore", "unmanage"], candidates: TWO },
    "认不出你改的是哪条",
    ["恢复成库里的样子", "不再管理这一处"],
  ],
  [
    "库里已经不要这一处了",
    { actions: ["restore", "unmanage"], desired: null },
    "没法直接收进库里",
    ["从本机移除", "不再管理这一处"],
  ],
  [
    "库里还有新的一版在等",
    { actions: ["restore"] },
    "库里还有一版在等决定",
    ["恢复成上次同意的样子"],
  ],
  [
    "别的配置也在用",
    { actions: [], other_targets: ["codex"] },
    "Codex · 默认 在用，请在那份配置里处理",
    [],
  ],
])("手改过的只给服务允许的办法：%s", async (_, more, why, choices) => {
  machine({ regions: [place("a.md", "edited", more)] });
  world.answers["local.reclaim_preview"] = ({
    action,
  }: {
    action?: string;
  }) => ({
    edit: { diff: "@@ -1 +1 @@\n-written\n+mine" },
    ...(action && {
      ...{ binding: `for-${action}`, effects: [], other_targets: [] },
      native: [
        {
          path: `${HOME}/a.md`,
          change: "modify",
          diff: "@@ -1 +1 @@\n-mine\n+written",
        },
      ],
      source: [],
    }),
  });
  world.answers["local.reclaim"] = ({ action }: { action: string }) => ({
    ...{ action, commit: null, receipt: "r", apply: null },
  });
  await open("todo");
  expect(page()).toContain("mine");
  expect(page()).toContain(why);
  const offered = screen.queryAllByRole("radio");
  expect(
    offered.map((r) => r.closest("label")!.querySelector(".firm")!.textContent),
  ).toEqual(choices);
  // 没有一样是先替人选好的。
  for (const one of offered)
    expect((one as HTMLInputElement).checked).toBe(false);
  if (!choices.length) return;
  await choose(new RegExp(choices[0]));
  await click(/^(恢复这一处|从本机移除)$/);
  expect(made("local.reclaim")[0].params).toMatchObject({
    ...{ action: "restore", plan: "for-restore" },
  });
});

/** 一次写入停在半路上：写了一个，另一个后来又被改过，还有一个没轮到。 */
const stopped = (method: string, files: object[]) => {
  const cut = { method, changed: 1 };
  world.answers["sync.status"] = status({ interrupted: cut } as object);
  world.answers["local.status"] = new No("journal_pending", {
    ...{ paths: ["~/.claude/CLAUDE.md"], interrupted: cut },
  });
  world.answers["local.recover_preview"] = {
    ...{ method, complete: false, files, moved: [], plan: "p1", effects: [] },
  };
};
const over = () => {
  delete world.answers["sync.status"];
  delete world.answers["local.status"];
};
const at = (name: string, state: string) => ({
  path: `${HOME}/.claude/${name}`,
  state,
});

it("写到一半停下的排最前，说清哪些写了、哪些后来又改过，收好它才轮到别的", async () => {
  const files = [
    at("CLAUDE.md", "written"),
    at("settings.json", "changed"),
    at("skills/x", "not_written"),
  ];
  stopped("local.apply", files);
  world.answers["local.recover"] = (_: object, command: string) => {
    if (command !== "api_confirm") return new Ask();
    over();
    return {
      ...{ method: "local.apply", finished: false },
      ...{ restored: [files[0].path], kept: [files[1].path] },
    };
  };
  await open("todo");
  screen.getByRole("heading", { name: "上次没写完，先收好它" });
  const block = (name: string) =>
    screen.getByRole("heading", { name }).closest("section")!.textContent;
  expect(block("写到这里了，会恢复到写入前")).toContain("CLAUDE.md");
  expect(block("后来又改过，原样留着")).toContain("settings.json");
  expect(block("没写过的文件")).toContain("skills/x");
  await click("恢复其他的，留着改过的");
  await answer("去确认");
  expect(page()).toContain("恢复了 1 个文件");
  expect(page()).toMatch(/保留了这些本机改动.*settings\.json/);
  expect(confirmed("local.recover")[0].params).toEqual({ plan: "p1" });
  expect(page()).toContain("没有要你处理的事");

  // 没收好以前，别的预览只会再答一遍「先收好它」，所以不问。
  cleanup();
  stopped("local.apply", files);
  world.fake.sent = [];
  await open("agents/claude-work/left");
  expect(page()).toContain("上次没写完，先收好它");
  for (const method of ["local.plan", "local.receipts"])
    expect(made(method)).toHaveLength(0);
});

it("一轮同步停在半路、连用哪一套都读不出来，也能在这里收好，收好以后说接着同步", async () => {
  const file = at("CLAUDE.md", "written");
  stopped("sync.run", [file]);
  // 库文件夹还停在前一版。
  world.answers["layout.list"] = new No("blocked", {
    ...{ commit: "c1", reason: "behind" },
  });
  world.answers["local.recover"] = (_: object, command: string) => {
    if (command !== "api_confirm") return new Ask();
    over();
    return {
      ...{ method: "sync.run", finished: false },
      ...{ restored: [file.path], kept: [] },
    };
  };
  await open("todo");
  await click("恢复到写入前");
  await answer("去确认");
  expect(page()).toContain("恢复了 1 个文件");
  // 用哪一套还读不出来，所以不能说没有事了；接着做什么写在原因里。
  expect(page()).not.toContain("没有要你处理的事");
  expect(page()).toContain(
    "上一次同步或收内容进来还没做完，这次没有做任何改动",
  );
  expect(page()).toMatch(/点「立即同步」，会接着做完/);
});

const behind = (more: object = {}) => ({
  ...{ target: "hermes", agent: "hermes", home: `${HOME}/.hermes` },
  ...{ state: "left", waiting: [], removable: false, regions: [] },
  ...{ kept_packages: [], manual_steps: [] },
  ...more,
});
const gone = {
  path: `${HOME}/.hermes/a.md`,
  change: "delete",
  diff: "@@ -1 +0,0 @@\n-gone",
};
const removal = (effects: object[] = []) => ({
  ...{ binding: "r1", tier: "auto", effects, degradations: [], files: [gone] },
  budget: { resident_chars: 0, index_chars: 0, estimated_tokens: 0 },
  manual_steps: [],
});
it("搬走以后留下的，先看再确认才移除；取消、没成都还留着。搬过两次也只算一件", async () => {
  const skill = `${HOME}/old/skills/fold`;
  world.fake.machine.left = [
    behind({ removable: true, regions: [place(".hermes/a.md", "remove")] }),
    behind({
      home: `${HOME}/old`,
      regions: [place("old/skills/fold/SKILL.md", "kept")],
      kept_packages: [
        {
          path: skill,
          files: [{ path: `${skill}/mine.txt`, reason: "foreign" }],
        },
      ],
      manual_steps: [`${skill} 整个留下`, "自己删掉那一项"],
    }),
  ];
  world.answers["local.plan"] = removal([
    { kind: "deletion", detail: "said twice", path: `${HOME}/a` },
  ]);
  let after: unknown = new No("external_change");
  world.answers["local.apply"] = (_: object, command: string) => {
    if (command !== "api_confirm") return new Ask();
    if (!(after instanceof No)) world.fake.machine.left = [];
    return after;
  };
  await open("todo");
  // 两个旧文件夹是一份配置的，一份计划、一次确认。
  expect(document.querySelectorAll(".todo-list [data-row]")).toHaveLength(1);
  expect(made("local.plan").map((c) => c.params)).toEqual([
    { target: "hermes" },
  ]);
  expect(page()).toContain("~/.hermes");
  expect(page()).toContain("~/old");
  expect(page()).toContain("mine.txt 不是 Continuo 写的");
  expect(page()).toContain("自己删掉那一项");
  expect(page()).not.toMatch(/said twice|没有需要特别留意的影响/);

  await click("移除这些内容");
  await answer("取消");
  expect(confirmed("local.apply")).toHaveLength(0);
  expect(page()).not.toContain("已移除");

  await click("移除这些内容");
  await answer("去确认");
  screen.getByRole("alert");
  expect(page()).toContain("会从这些地方移除");

  after = { receipt: "r", writes: 1, files: [gone] };
  await click("移除这些内容");
  await answer("去确认");
  // 这一件没有了，结果还说得到。
  expect(page()).toContain("已移除，原来的内容有备份");
  expect(page()).toContain("没有要你处理的事");
  expect(confirmed("local.apply").at(-1)!.params).toEqual({
    ...{ target: "hermes", plan: "r1" },
  });
});

it("移除的回答丢了：不说成做完了，重新去看", async () => {
  world.fake.machine.left = [behind({ removable: true })];
  world.answers["local.plan"] = removal();
  let asked = 0;
  world.answers["local.apply"] = (_: object, command: string) => {
    if (command !== "api_confirm") return new Ask();
    asked++;
    throw new Error("gone");
  };
  await open("todo");
  const reads = made("local.status").length;
  await click("移除这些内容");
  await answer("去确认");
  screen.getByRole("alert");
  expect(page()).not.toContain("已移除");
  expect(made("local.status").length).toBeGreaterThan(reads);
  expect(asked).toBe(1);
});

it("上次整批还原没做完时，留下的先不移除", async () => {
  world.fake.machine.left = [behind({ removable: true })];
  world.fake.machine.takeover = {
    revert_incomplete: {
      ...{ batch_id: "b", reason: "x", paths: [], recorded_at: 1 },
    },
  };
  await open("todo/left:hermes");
  expect(page()).toMatch(/没有做完/);
  expect(screen.queryByRole("button", { name: "移除这些内容" })).toBeNull();
  expect(made("local.plan")).toHaveLength(0);
});

it("旧工具又写回来：一个文件说一次，说是谁写的、怎么停", async () => {
  const alert = {
    ...{ batch_id: "b", path: `${HOME}/.codex/AGENTS.md`, targets: ["codex"] },
    ...{ marker: "<!-- my-hub:identity:start -->", tool: "me sync" },
    stop: "不要再运行 me sync，也不要点 my-hub 里的「同步」",
  };
  world.fake.machine.takeover = {
    alerts: [
      alert,
      { ...alert, marker: "<!-- my-hub:identity:end -->" },
      { ...alert },
    ],
    paused_targets: ["codex"],
  };
  await open("todo");
  screen.getByRole("heading", { name: "me sync 又写回来了" });
  expect(page().split("AGENTS.md")).toHaveLength(2);
  expect(page()).toContain("认出了 my-hub:identity不要再运行 me sync");
  expect(page()).toContain("Codex · 默认，先不写它们");
  expect(page()).toContain("停掉旧工具，删掉它写回的那一段，再同步一次");
});
