// 「还没写进去」：一份配置停着、等着、读不出来时各怎么说、该去哪；写进去以前看什么、写完说什么。
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "../../shell/App";
import { Fake, no, ok, type Answer } from "../../shell/fake.testing";
import { to } from "../../shell/route";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const HOME = "/Users/paper";
const target = "claude-work";
let fake: Fake;
const region = (path: string, status: string, more: object = {}) => ({
  region: { target, path: `${HOME}/${path}`, locator: null },
  status,
  candidates: [{ id: "rules", kind: "note" }],
  other_targets: [],
  actions: [],
  ...more,
});
const file = (path: string, diff?: string, change = "modify") => ({
  path: `${HOME}/${path}`,
  change,
  diff,
});
const plan = (files: object[], more: object = {}) => ({
  ...{ binding: "c0", tier: "auto", effects: [], degradations: [] },
  ...{ budget: { estimated_tokens: 12 }, manual_steps: [], files },
  ...more,
});
/** 这台电脑上那几份配置的状态；这里只管第一份。 */
function machine(row: object, more: object = {}) {
  const { targets } = fake.machine as { targets: object[] };
  fake.machine = {
    targets: [
      { target, agent: "claude-code", regions: [], ...row },
      ...targets.slice(1),
    ],
    unavailable: [],
    ...more,
  };
}
const clean = () => [region(".claude/CLAUDE.md", "clean")];
/** 停着的几条，和它们停着的原因。 */
const waits = (
  held: { item: string; reasons: object[]; unreachable?: object }[],
  more: object = {},
) => {
  fake.sync.held = held.map((h) => h.item);
  fake.held = {
    held: held.map((h) => {
      const [target, slot, id] = h.item.split(":");
      return {
        ...{ key: { target, slot, id }, class: "confirm", version: "v" },
        ...{ base: "a", candidate: "b", since: 1, effects: [], changes: [] },
        ...h,
      };
    }),
    ...{ records: [], pins: [], code_changes: [] },
    ...more,
  };
};
const open = async (...path: string[]) => {
  history.replaceState(null, "", to("agents", ...path));
  render(<App />);
  await screen.findByRole("heading", { level: 1 });
};
const left = async () => {
  await open(target, "left");
  await waitFor(() =>
    expect(document.querySelector(".agent-content")).not.toBeNull(),
  );
};
const text = () => document.querySelector("main")!.textContent!;
const says = (words: string | RegExp) =>
  waitFor(() => {
    if (typeof words === "string") expect(text()).toContain(words);
    else expect(text()).toMatch(words);
  });
const click = async (name: string | RegExp) => {
  const button = await screen.findByRole("button", { name });
  await waitFor(() => expect(button.hasAttribute("disabled")).toBe(false));
  await act(async () => void fireEvent.click(button));
};
const link = (name: string | RegExp) =>
  screen.getByRole("link", { name }).getAttribute("href");
const written = () =>
  fake.sent.filter(
    (s) => s.method === "local.apply" && s.command === "api_confirm",
  );

beforeEach(() => {
  fake = new Fake();
  localStorage.clear();
  invoke.mockImplementation(fake.invoke);
  fake.answers["local.receipts"] = () => ok({ receipts: [] });
  fake.answers["local.plan"] = () => ok(plan([]));
  fake.answers["compose.preview"] = () =>
    ok({
      layout: "office",
      targets: [target, "claude-personal", "codex", "codex/work"].map(
        (one) => ({
          ...{ target: one, agent: one.split(/[-/]/)[0], always: ["rules"] },
          ...{ on_demand: [], manual: [], skills: [], mcp: [], sources: [] },
          budget: { resident_chars: 10, index_chars: 0 },
        }),
      ),
    });
});
afterEach(cleanup);

it("每一种停法在表里各说各的，有事要办的才标出来", async () => {
  const states: [string, object, string, object?][] = [
    ["fine", { regions: clean() }, "已写入"],
    ["new", { not_started: true }, "还没写入"],
    ["leaving", { regions: [region("a", "remove")] }, "会移除"],
    ["newer", { regions: [region("a", "something_new")] }, "状态看不懂"],
    [
      "skipping",
      {
        regions: clean(),
        unreadable: [{ id: "fold", why: "SKILL.md 第 3 行读不了" }],
      },
      "有内容读不了",
    ],
    ["undone", { regions: clean() }, "停在你选的版本"],
    ["back", { regions: clean() }, "已还原"],
    ["old-tool", { regions: clean() }, "旧工具写回，已暂停"],
  ];
  const lost: [string, object, string][] = [
    ["broken", { code: "io_error" }, "读不出来"],
    [
      "linked",
      {
        code: "out_of_scope",
        details: { path: "~/a", reason: "它指向的目录不存在" },
      },
      "停着，没有写",
    ],
    [
      "away",
      { code: "not_found", details: { missing_directory: "~/paper/hm" } },
      "目录不在",
    ],
    ["absent", { code: "not_found" }, "本机没找到"],
  ];
  const all = [...states, ...lost].map(([id]) => id);
  const targets = [
    ...all.map((id) => ({ id, status: { state: "ready" } })),
    { id: "unset", status: { state: "pending", missing: ["desk"] } },
    { id: "off", status: { state: "disabled" } },
  ].map((one) => ({ ...one, agent: "hermes", role: { kind: "whole" } }));
  fake.answers["layout.list"] = () =>
    ok({
      layouts: [
        {
          ...{ id: "office", title: "办公室", description: null },
          ...{ selected: true, needs: [], problem: null, targets },
        },
      ],
    });
  fake.answers["library.read"] = ({ kind }) =>
    kind === "layout"
      ? ok({
          ...{ kind, id: "office", title: "办公室", version: "l" },
          ...{ sets: [], layouts: [], fields: { targets } },
        })
      : undefined;
  fake.answers["compose.preview"] = () =>
    ok({
      layout: "office",
      targets: all.map((target) => ({
        ...{ target, agent: "hermes", always: [], on_demand: [], manual: [] },
        ...{ skills: [], mcp: [], sources: [] },
        budget: { resident_chars: 0, index_chars: 0 },
      })),
    });
  fake.machine = {
    targets: states.map(([target, row]) => ({
      ...{ target, agent: "hermes", regions: [] },
      ...row,
    })),
    unavailable: lost.map(([target, error]) => ({
      target,
      error: { message: "x", ...error },
    })),
    held_back: { items: ["undone:always:rules", "skipping:skill:fold"] },
    takeover: {
      alerts: [],
      paused_targets: ["old-tool"],
      given_back: [{ target: "back", batch_id: "b", at: 1 }],
    },
  };
  await open();
  const said = (id: string) =>
    document.querySelector(`a.tr[href="#/agents/${id}"]`)!.children[1]
      .textContent;
  await waitFor(() => expect(said("fine")).toBe("已写入"));
  for (const [id, , words] of [...states, ...lost])
    expect([id, said(id)]).toEqual([id, words]);
  expect(said("unset")).toContain("desk");
  expect(said("off")).toBe("本机已停用");
  cleanup();
  // 点进去说清楚是哪里、怎么办；不在的文件夹可能只是挪走了，不说成没装。
  await open("linked", "left");
  await says("~/a：它指向的目录不存在");
  cleanup();
  await open("away", "left");
  await says("~/paper/hm");
  expect(text()).not.toContain("没有这个 agent");
});

it("没写过的预览不出来时，说为什么，能再预览一次", async () => {
  machine({ not_started: true });
  fake.answers["local.plan"] = () => no("blocked");
  await left();
  await screen.findByRole("button", { name: "重新预览" });
  expect(text()).toContain("还没写进去过，所以改动不会自动更新到它");
  expect(screen.queryByRole("button", { name: "写进去" })).toBeNull();
});

it("有一条的开头写坏了：说是哪天写坏的、还在用哪天的旧版，别的照样能写", async () => {
  const why = "笔记「habits」这一版先不写进 agent：第 2 行不合 YAML 的写法";
  const at = Date.UTC(2026, 10, 20, 4) / 1000;
  machine(
    {
      regions: [region(".claude/CLAUDE.md", "update")],
      unreadable: [
        {
          ...{ kind: "note", id: "habits", why },
          broken: { commit: "bad0001", at, outside: true },
          kept: { commit: "0ld0001", at: at - 86_400 * 13 },
        },
      ],
    },
    { held_back: { items: [`${target}:always:habits`] } },
  );
  fake.answers["local.plan"] = () => ok(plan([file(".claude/CLAUDE.md")]));
  await left();
  await says(why);
  expect(text()).toMatch(/这一版是 2026年11月20日/);
  expect(text()).toMatch(/还在用 2026年11月7日.* 的旧版/);
  expect(text()).not.toContain("等你决定");
  await screen.findByRole("button", { name: "重新写入" });
});

it("本机记录坏了：文件一样也能重建记录，先看先备份什么，确认了才做", async () => {
  machine(
    {},
    {
      targets: [],
      unavailable: [
        {
          target,
          error: {
            ...{ code: "blocked", message: "落点记录损坏" },
            details: { reapply: true },
          },
        },
      ],
    },
  );
  fake.answers["local.plan"] = () =>
    ok(
      plan([], {
        tier: "confirm",
        effects: [{ kind: "takeover", detail: "先备份现有文件" }],
      }),
    );
  fake.confirming.add("local.apply");
  fake.answers["local.apply"] = () =>
    ok({
      ...{ receipt: "r", writes: 1, files: [] },
      backups: { "~/.claude/CLAUDE.md": "~/state/texts/old-original" },
    });
  await left();
  await says("先备份现有文件");
  await click("重建记录并写入");
  await click("取消");
  expect(written()).toHaveLength(0);
  await click("重建记录并写入");
  await click("去确认");
  await says("old-original");
});

it("还原过的：文件一样也能重新写进去，写了才恢复自动更新", async () => {
  const given = { target, batch_id: "batch-1", at: 1 };
  machine({}, { takeover: { alerts: [], active: null, given_back: [given] } });
  await left();
  await says("已还原到交接前，重新写入后才会自动更新");
  expect(link("重新交接")).toBe("#/settings/handover");
  fake.confirming.add("local.apply");
  fake.answers["local.apply"] = () => {
    machine({}, { takeover: { alerts: [], active: null, given_back: [] } });
    return ok({ receipt: null, writes: 0, files: [] });
  };
  await click("重新写入");
  await click("去确认");
  await says("本来就一致，没有写任何文件");
  await waitFor(() => expect(text()).not.toContain("已还原到交接前"));
});

it("放弃过记录的：说清楚，只能重新交接，不给普通的写入", async () => {
  const reason = "这个落点已放弃过，要重新接管才会继续写。";
  machine({ abandoned: reason });
  fake.sync.last_error = {
    ...{ at: 1, code: "blocked", message: "没有更新" },
    landings: [{ target, agent: "claude-code", path: "~/.claude", reason }],
  };
  await left();
  await says(reason);
  expect(link("重新交接")).toBe("#/settings/handover");
  expect(fake.calls("local.plan")).toHaveLength(0);
  expect(screen.queryByRole("button", { name: /写/ })).toBeNull();
});

const PLACE = {
  path: ".claude/skills/crane",
  items: [`${target}:skill:crane`],
  returned: false,
  why: ".claude/skills/crane 由 agent 自己管，没有动它",
  next: "想换成库里的，就再写一次",
};
it("位置上已经有 agent 自己的一份：说是哪里、怎么换成库里的，别的照样能写", async () => {
  machine({ regions: clean(), own: [{ ...PLACE, state: "found" }] });
  fake.answers["local.plan"] = () =>
    ok(
      plan([file(".claude/skills/crane")], {
        tier: "confirm",
        effects: [{ kind: "takeover", detail: PLACE.why }],
      }),
    );
  await left();
  await says("这一处由 agent 自己管");
  expect(text()).toContain(PLACE.why);
  expect(text()).toContain(PLACE.next);
  await screen.findByRole("button", { name: "重新写入" });
});

it("选过不要的那一处：带去同步记录重新决定。还在等回答的不算归 agent 管", async () => {
  machine({ regions: clean(), own: [{ ...PLACE, state: "declined" }] });
  await left();
  await says(PLACE.why);
  expect(link("去同步记录重新决定")).toBe("#/sync");
  cleanup();
  machine(
    { regions: clean(), own: [{ ...PLACE, state: "waiting" }] },
    { held_back: { items: PLACE.items } },
  );
  waits([{ item: PLACE.items[0], reasons: [{ reason: "own" }] }]);
  await left();
  await screen.findByRole("link", { name: "去处理" });
  expect(text()).not.toContain("由 agent 自己管");
});

it("macOS 没验证通过：说清楚，什么都没写，能再来一次", async () => {
  machine({ not_started: true });
  fake.answers["local.plan"] = () =>
    ok(plan([file(".claude/CLAUDE.md", "-old\n+new")], { tier: "confirm" }));
  fake.confirming.add("local.apply");
  fake.answers["local.apply"] = () =>
    no("confirmation_declined", { assurance: "owner", reason: "failed" });
  await left();
  await click("写进去");
  await click("去确认");
  const refused = await screen.findByRole("alertdialog");
  expect(refused.textContent).toContain("macOS 没有验证通过");
  await click("关闭");
  expect(text()).not.toMatch(/写了 \d/);
  fake.answers["local.apply"] = () =>
    ok({ receipt: "r-1", writes: 1, files: [file(".claude/CLAUDE.md")] });
  await click("写进去");
  await click("去确认");
  await says("写了 1 个文件，已经读回核对过");
  expect(text()).toContain("~/.claude/CLAUDE.md");
  expect(text()).not.toContain(HOME);
});

const VERSION = {
  agent: "claude-code",
  reason: "version_unknown",
  what: "认不出 Claude Code 的版本",
  next: "只找 ~/.local/bin。装在别处的，放一个链接。",
};
it("认不出 agent 的版本：说怎么办，不写，也不说成等你决定", async () => {
  machine({ regions: [region("a.md", "blocked")], stopped: VERSION });
  waits([{ item: `${target}:always:rules`, reasons: [] }]);
  await left();
  await says(/认不出 Claude Code 的版本，所以先不写它/);
  expect(text()).toContain("只找 ~/.local/bin");
  expect(text()).toContain("能自动写入的就会接着写");
  expect(text()).not.toMatch(/认不出这处内容|等你决定/);
  expect(fake.calls("local.plan")).toHaveLength(0);
});

it.each([
  ["没写进去过的", { not_started: true }],
  ["还原过的", { given_back: { batch_id: "b", at: 1 } }],
])("%s，版本对了也不会自己写，不许诺会接着写", async (_, more) => {
  machine({ stopped: VERSION, ...more });
  await left();
  await says(/认不出 Claude Code 的版本，所以先不写它/);
  expect(text()).toContain("改好以后也不会自动写");
  expect(text()).not.toContain("就会接着写");
});

it("比试过的版本新：一句话，不挡写入，也不算有事", async () => {
  const what = "Claude Code 2.9.0：这个版本比我们试过的新，写入照常。";
  machine({
    regions: clean(),
    newer: { agent: "claude-code", version: "2.9.0", what },
  });
  await left();
  await says(what);
  expect(text().split(what)).toHaveLength(2);
  await waitFor(() => expect(fake.calls("local.plan")).toHaveLength(1));
  expect(text()).not.toMatch(/先不写|先处理/);
});

it("正在问版本：说正在问，问到以后自己更新", async () => {
  machine(
    {
      regions: clean(),
      stopped: {
        ...{ agent: "claude-code", reason: "asking" },
        what: "正在问 Claude Code 的版本",
        next: "问到以后这里会自己更新。",
      },
    },
    { asking: ["claude-code"] },
  );
  await left();
  await says(/正在问 Claude Code 的版本…问到以后/);
  expect(text()).not.toContain("先不写");
  machine({ regions: clean() });
  await waitFor(() => expect(text()).not.toContain("正在问"), {
    timeout: 8000,
  });
});

it("只是上次同步时没对上版本：再同步一次就行，不问人", async () => {
  machine({ regions: clean() });
  waits(
    [{ item: `${target}:mcp:crane`, reasons: [{ reason: "version_unknown" }] }],
    { stopped: [] },
  );
  await left();
  await says("版本已经可以用了");
  expect(text()).not.toMatch(/等你决定|去处理/);
  expect(link("去同步")).toBe("#/sync");
  cleanup();
  await open();
  const said = () =>
    document.querySelector(`a.tr[href="#/agents/${target}"]`)?.children[1]
      .textContent;
  await waitFor(() => expect(said()).toBe("还差同步"));
});

const CODE = {
  items: [
    { item: `${target}:mcp:crane`, version: "v1" },
    { item: `${target}:skill:fold`, version: "v2" },
    { item: "codex:mcp:crane", version: "v3" },
  ],
  together: [[`${target}:mcp:crane`, "codex:mcp:crane"]],
  connections: ["crane"],
  skills: ["fold"],
  targets: [target, "codex"],
  files: { total: 1, paths: ["library/skills/fold/scripts/run.sh"] },
};
it("同一处代码变了是一件，点了就到那一件；别的另算", async () => {
  machine({ regions: [region("a.md", "blocked")] });
  waits(
    [
      ...CODE.items.map(({ item }) => ({
        item,
        reasons: [{ reason: "effect", kind: "executable_content" }],
      })),
      { item: `${target}:always:rules`, reasons: [{ reason: "off" }] },
    ],
    { code_changes: [CODE] },
  );
  await left();
  await waitFor(() =>
    expect(screen.getAllByRole("link", { name: "去处理" })).toHaveLength(2),
  );
  const goes = screen
    .getAllByRole("link", { name: "去处理" })
    .map((a) => decodeURIComponent(a.getAttribute("href")!));
  expect(goes.some((at) => /crane|fold/.test(at))).toBe(true);
  expect(goes.some((at) => /rules/.test(at))).toBe(true);
  expect(fake.calls("local.plan")).toHaveLength(0);
});

it.each([
  ["revoke", "这处代码你选了不要，还在用旧的"],
  ["undo", "这处代码你撤回了，还在用旧的"],
])("不要过的代码（%s）一直看得见，不算等着谁", async (by, said) => {
  const { files: _, ...here } = CODE;
  machine({ regions: clean() });
  fake.sync.declined = [{ ...here, by, at: 1, record: null }];
  await left();
  await says(`${said}：crane、fold。`);
  expect(text()).not.toContain("等你决定");
  await click("重新决定");
  expect(decodeURIComponent(location.hash)).toContain("#/todo");
});

it("和停着的那份用同一份代码：说是哪里停着，不问人", async () => {
  machine({ regions: clean() });
  const items = [`${target}:mcp:crane`, "codex:mcp:crane"];
  waits(
    [
      { item: items[0], reasons: [{ reason: "effect" }] },
      {
        ...{ item: items[1], reasons: [] },
        unreachable: {
          ...{ target: "codex", agent: "codex", path: "~/.codex" },
          reason: "没有权限读这个目录",
        },
      },
    ],
    {
      code_changes: [
        {
          items: items.map((item) => ({ item })),
          ...{ together: [items], connections: ["crane"], skills: [] },
          ...{ targets: [], files: { total: 1, paths: ["run.sh"] } },
        },
      ],
    },
  );
  await left();
  await says("一处停着，其他也先用旧的");
  expect(text()).toContain("~/.codex 没有权限读这个目录");
  expect(text()).not.toContain("等你决定");
  expect(screen.queryByRole("link", { name: "去处理" })).toBeNull();
});

it("为什么等着还没读到时不猜，读到了再说", async () => {
  machine({ regions: clean() });
  waits([{ item: `${target}:always:rules`, reasons: [{ reason: "off" }] }]);
  fake.slow.add("sync.held");
  await open(target, "left");
  await waitFor(() =>
    expect(fake.calls("sync.held").length).toBeGreaterThan(0),
  );
  expect(text()).not.toMatch(/等你决定|都写进去了|不用你决定/);
  fake.slow.clear();
  await screen.findByRole("link", { name: "去处理" });
});

it("预览被新代码挡住：带到那处代码变化", async () => {
  machine({ regions: [region("a.md", "pending")] });
  fake.answers["local.plan"] = () =>
    no("blocked", {
      items: [`${target}:mcp:crane`, `${target}:skill:fold`],
      code_changes: [CODE],
    });
  await left();
  await click("去处理这一处代码变化");
  expect(decodeURIComponent(location.hash)).toBe(`#/todo/${target}:mcp:crane`);
});

it("要留下的技能文件夹整个留着，说出是哪个文件；只能手工删的那一项也说", async () => {
  const path = `${HOME}/.claude/skills/fold`;
  const kept = {
    ...{ path, entry: "fold", targets: [target] },
    files: [{ path: `${path}/mine.txt`, reason: "foreign" }],
  };
  machine({
    regions: [region(".claude/skills/fold/SKILL.md", "kept")],
    kept_packages: [kept],
  });
  fake.answers["local.plan"] = () =>
    ok(
      plan([file(".claude/CLAUDE.md")], {
        kept_packages: [kept],
        manual_steps: [`${path} 会留下`, "重启 agent"],
      }),
    );
  await left();
  await says("整个文件夹都会留下");
  await says("重启 agent");
  // 同一件事不说两遍。
  expect(text()).not.toContain("fold 会留下");
  expect(text()).toContain("~/.claude/skills/fold/mine.txt 不是 Continuo 写的");
  cleanup();
  const key = region(".claude.json", "kept");
  key.region.locator = "/mcp_servers/press" as unknown as null;
  machine({ regions: [key] });
  const step = "请手工删掉「press」";
  fake.answers["local.plan"] = () => ok(plan([], { manual_steps: [step] }));
  await left();
  await says(step);
  expect(text()).not.toContain("文件夹");
});

it("读的时候撞上别的操作会自己再问，写的时候不会", async () => {
  let busy = 2;
  machine({ regions: clean(), manual_steps: ["x"] });
  fake.answers["local.plan"] = () =>
    busy-- > 0 ? no("busy") : ok(plan([file("a.md", "-a\n+b")]));
  fake.answers["local.apply"] = () => no("busy");
  await left();
  await click("重新写入");
  expect((await screen.findByRole("alert")).textContent).toContain(
    "另一个 Continuo 操作正在进行",
  );
  expect(fake.calls("local.apply")).toHaveLength(1);
});

it.each([
  ["waiting", "去处理共用文件的差异", "#/todo"],
  ["behind", "去同步", "#/sync"],
  ["kept", "去同步", "#/sync"],
  ["layout", "去处理共用文件的差异", "#/todo"],
])(
  "共用一个文件的另一份配置不一样（%s）：说是哪份，带去处理",
  async (why, name, at) => {
    machine({ regions: [region("a.md", "pending")] });
    fake.answers["local.plan"] = () =>
      no("blocked", {
        beside: [
          {
            target: "codex",
            path: "~/.agents/a",
            items: ["codex:skill:a"],
            why,
          },
        ],
      });
    await left();
    await screen.findByRole("button", { name: "重新预览" });
    await says(why === "layout" ? "codex 的内容和这里不一样" : "codex 的「a」");
    expect(link(name)).toBe(at);
    expect(screen.queryByRole("button", { name: "重新写入" })).toBeNull();
  },
);

it("换了文件夹等你决定：说清是换位置，不当成手改过，决定以前不预览", async () => {
  const held = ["claude-work:always:rules", "claude-work:mcp:press"];
  machine({
    regions: [region("a.md", "blocked"), region("b.json", "blocked")],
  });
  waits(
    held.map((item) => ({
      item,
      base: "a",
      candidate: "a",
      reasons: [
        { reason: "effect", kind: "layout_change" },
        { reason: "layout" },
      ],
    })),
  );
  await left();
  await waitFor(() =>
    expect(screen.getAllByRole("link", { name: "去处理" })).toHaveLength(2),
  );
  await says("决定前先用上次同意的版本");
  expect(text()).not.toMatch(/认不出来|在外面被改过/);
  expect(fake.calls("local.plan")).toHaveLength(0);
  expect(screen.queryByRole("button", { name: /写/ })).toBeNull();
});

it("还没写进去过的，不管有什么在等，点一次写进去就行", async () => {
  machine({ not_started: true });
  waits([{ item: "claude-work:always:rules", reasons: [] }]);
  fake.answers["local.plan"] = () =>
    ok(plan([file("a.md", "@@ -0,0 +1 @@\n+new", "create")]));
  await left();
  await screen.findByRole("region", { name: "写入预览" });
  await says("还没写进去过");
  expect(text()).not.toMatch(/等你决定|去处理/);
});

it("差异和路径里看不见的字都写出来", async () => {
  machine({ regions: [region("a.md", "update")] });
  fake.answers["local.plan"] = () =>
    ok(plan([file("a\u202egnp.md", "@@ -1 +1 @@\n-ok\n+ok\u200b \u202egnp")]));
  await left();
  await screen.findByRole("region", { name: "写入预览" });
  await says("a\\u{202e}gnp.md");
  await says("ok\\u{200b} \\u{202e}gnp");
  expect(text()).not.toMatch(/[\u200b\u202e]/);
});

it("要先手工改的写在这一份的最前面，不叫人去别的配置决定", async () => {
  const step = `${HOME}/config.yaml 的「mcp_servers」里有两条「press」，只留下一条`;
  machine({
    regions: [region("config.yaml", "blocked", { other_targets: ["codex"] })],
    manual_steps: [step],
  });
  await left();
  await says("需要你手动改");
  await says(step.replace(HOME, "~"));
  expect(text()).not.toContain("请到那");
});

it("上次同步没写成的，说是哪个文件夹、怎么就能好，不叫人决定", async () => {
  machine({ regions: clean() });
  const item = "claude-work:skill:fold";
  waits([{ item, reasons: [] }]);
  fake.held.held = [];
  fake.sync.last_error = {
    ...{ at: 1, code: "blocked", message: "raw" },
    landings: [
      {
        ...{ target, agent: "claude-code", path: "~/.claude/skills" },
        reason: "这个目录现在不能写；改成可以写就能继续",
      },
    ],
  };
  await left();
  await says(/上次同步没有更新这里。~\/\.claude\/skills：这个目录/);
  expect(text()).not.toMatch(/等你决定|去处理/);
});

it("和停着的那份共用一处的，也停着，只有别的那一处要人决定", async () => {
  const where = {
    ...{ target: "elsewhere", agent: "codex", path: "~/.agents/skills" },
    reason: "没有权限读这个目录；改好权限就能继续",
  };
  machine({ regions: clean() });
  waits([
    { item: "claude-work:skill:fold", reasons: [], unreachable: where },
    { item: "claude-work:always:rules", reasons: [] },
  ]);
  fake.sync.last_error = {
    ...{ at: 1, code: "blocked", message: "raw", landings: [where] },
  };
  await left();
  await says(/~\/\.agents\/skills：没有权限/);
  await waitFor(() =>
    expect(screen.getAllByRole("link", { name: "去处理" })).toHaveLength(1),
  );
});
