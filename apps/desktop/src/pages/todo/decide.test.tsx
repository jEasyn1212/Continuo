// 「待处理」里一处改动怎么说、怎么决定。从旧同步页「等你处理」的用例搬来，查的是同一件事。
import { act, cleanup, fireEvent, screen } from "@testing-library/react";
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
  status,
  world,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);

const button = (name: string) => screen.queryByRole("button", { name });
/** 等决定的有这几行。 */
const waits = (held: Held[], more: object = {}) => {
  world.answers["sync.held"] = lists({ held, ...more });
  world.answers["sync.status"] = status({ held: held.map((h) => h.item) });
};
const one = (id: string, more: Partial<Held> = {}): Held => {
  const key = { ...HELD.key, id, ...more.key };
  return {
    ...{ ...HELD, version: "v1", ...more },
    key,
    item: `${key.target}:${key.slot}:${key.id}`,
  };
};

it("差异里看不见的字写出来，太大的说没显示全，同意时带上看到的版本", async () => {
  waits([
    one("git-flow", {
      changes: [
        {
          path: "skills/git-flow/run.sh",
          change: "modify",
          diff: "@@ -1 +1 @@\n-echo a\n+echo \u202eb\u200b\n",
        },
        {
          path: "skills/git-flow/big.md",
          change: "create",
          unavailable: "too_large",
        },
      ],
    }),
  ]);
  world.answers["sync.decide"] = new Ask({ applied: [HELD.key] });
  await open("todo");
  expect(page()).toContain("echo \\u{202e}b\\u{200b}");
  expect(page()).not.toMatch(/[\u202e\u200b]/);
  expect(page()).toContain("没有显示全");
  const reads = made("sync.held").length;
  await click("换成新的");
  expect(made("sync.held")).toHaveLength(reads);
  await click("取消");
  // 没点头就什么都没发生，按钮还在。
  expect(confirmed("sync.decide")).toHaveLength(0);
  expect(made("sync.held")).toHaveLength(reads);
  await click("换成新的");
  await click("去确认");
  expect(confirmed("sync.decide")[0].params).toEqual({
    item: HELD.item,
    decision: "accept",
    version: "v1",
  });
  expect(page()).toContain("已经写到本机");
});

it("只是换了先后的，不说成有新内容", async () => {
  const detail =
    "文字「plans」里有一处没改，但前后的写法变了，现在可能会读入别的文件：@~/x.md";
  waits([
    one("plans", {
      key: { target: "claude-work", slot: "always", id: "plans" },
      reasons: [
        { reason: "effect", kind: "external_reference" },
        { reason: "order" },
      ],
      effects: [{ kind: "external_reference", entry: "plans", detail }],
      changes: [
        {
          path: "sets/common.toml",
          change: "modify",
          diff: '-always = ["house", "plans"]\n+always = ["plans", "house"]\n',
        },
      ],
    }),
  ]);
  await open("todo");
  expect(page()).toContain("几篇文字要换顺序，内容没变");
  expect(page()).toContain("几篇文字换了先后，这样排会让其中某一行开始起作用");
  expect(page()).toContain("@~/x.md");
  expect(page()).not.toContain("决定以前，这里继续用原来的");
});

it.each([
  ["先放着", "defer", "这件事还会留在这里"],
  ["不要这次改动", "revoke", "在同步记录里重新决定"],
])("%s：本机继续用旧的", async (name, decision, text) => {
  waits([one("git-flow")]);
  world.answers["sync.decide"] = new Ask({});
  await open("todo");
  await click(name);
  await click("去确认");
  expect(confirmed("sync.decide")[0].params).toEqual({
    item: HELD.item,
    decision,
    version: "v1",
  });
  expect(page()).toContain(text);
});

it("决定以后还要自己动手的，写出来", async () => {
  const step = "请在 ~/.hermes/config.yaml 里手工删掉「press」";
  waits([one("git-flow")]);
  world.answers["sync.decide"] = new Ask({ applied: [], manual_steps: [step] });
  await open("todo");
  await click("换成新的");
  await click("去确认");
  expect(page()).toContain(`还要你自己做${step}`);
});

it("那里已经有 agent 自己的一份：说出是哪份，换的话先备份，不换就留着", async () => {
  const detail =
    "~/.claude/skills/git-flow 已经有内容，这台电脑没有写过它的记录，算 agent 自己的，没有动它";
  waits([
    one("git-flow", {
      base: null,
      reasons: [{ reason: "own" }, { reason: "effect", kind: "takeover" }],
      effects: [{ kind: "takeover", detail }],
    }),
  ]);
  await open("todo");
  expect(page()).toContain(detail);
  expect(page()).toContain("先备份 agent 自己的那份");
  expect(page()).not.toContain("会在本机加上这一条");
  expect(button("换成这份")).not.toBeNull();
  expect(button("留它的")).not.toBeNull();
});

it("那个位置要先改好的，说怎么办，不给同意", async () => {
  const detail =
    "Hermes 的 ~/.hermes/SOUL.md 是一个链接，指到 dots/SOUL.md。Continuo 不顺着链接写，没有动它";
  waits([
    one("git-flow", {
      base: null,
      reasons: [{ reason: "own", stuck: true }],
      effects: [{ kind: "takeover", detail }],
    }),
  ]);
  await open("todo");
  expect(page()).toContain(detail);
  expect(page()).toContain("处理后，再同步一次");
  expect(button("换成这份")).toBeNull();
  expect(button("留它的")).not.toBeNull();
});

it("新版读不出来的技能：说哪一行，本机的不动，能直接打开它去改", async () => {
  const detail = "技能「git-flow」先不写进 agent：SKILL.md 第 3 行读不了";
  waits([
    one("git-flow", {
      class: "pause",
      reasons: [{ reason: "unreadable" }],
      effects: [{ kind: "unknown", detail }],
    }),
  ]);
  await open("todo");
  expect(page()).toContain(detail);
  expect(page()).toContain("本机的文件不动");
  expect(page()).not.toContain("会从这份配置里拿掉");
  expect(button("换成新的")).toBeNull();
  expect(
    screen.getByRole("link", { name: /^打开 / }).getAttribute("href"),
  ).toBe("#/skills/git-flow");
});

it("读不出来的提示词：什么时候存的、怎么存的、agent 这阵子用哪一版", async () => {
  const detail = "笔记「habits」这一版先不写进 agent：第 2 行不合 YAML 的写法";
  const at = (day: number) => Date.UTC(2026, 10, day, 4) / 1000;
  const note = (id: string, more: Partial<Held>) =>
    one(id, {
      key: { target: "claude-work", slot: "always", id },
      class: "pause",
      reasons: [{ reason: "unreadable" }],
      effects: [{ kind: "unknown", detail }],
      broken: { commit: "bad0001", at: at(20), outside: true },
      ...more,
    });
  const shown = async (row: Held) => {
    cleanup();
    waits([row]);
    await open("todo");
    expect(button("换成新的")).toBeNull();
    return page();
  };
  const old = await shown(
    note("habits", {
      kept: { commit: "0ld0001", at: at(7) },
      with: ["codex:always:habits"],
    }),
  );
  expect(old).toContain(detail);
  expect(old).toMatch(/这一版是 2026年11月20日.* 存进/);
  expect(old).toContain("在网页上或者直接用 Git 改的");
  expect(old).toContain("记录里没有写是哪台电脑");
  expect(old).toMatch(/还在用 2026年11月7日.* 的旧版/);
  // 哪次提交只给要查的人看。
  const fold = document.querySelector("details.fold")!;
  expect(fold.hasAttribute("open")).toBe(false);
  for (const text of ["notes/habits.md", "bad0001", "0ld0001"])
    expect(fold.textContent).toContain(text);
  expect(await shown(note("fresh", { base: null, kept: null }))).toContain(
    "agent 里先没有这一篇",
  );
  const mine = await shown(
    note("mine", {
      broken: { commit: "bad0002", at: at(21), outside: false },
      kept: { commit: "0ld0002" } as Held["kept"],
    }),
  );
  expect(mine).toContain("是用 Continuo 存的");
  expect(mine).toContain("还在用原来的旧版");
});

it("agent 自己已经能读到的，不说成还没给它看", async () => {
  const straight = {
    kind: "visibility_expansion",
    detail:
      "Codex 直接读着库里的文件夹：它读的 ~/.codex/skills/git-flow 经链接指到 ~/library/skills/git-flow。它已经读到新内容，不等这里确认",
  };
  for (const [effects, read] of [
    [[straight], true],
    [HELD.effects, false],
  ] as const) {
    cleanup();
    waits([one("git-flow", { effects: [...effects] })]);
    await open("todo");
    expect(page().includes("也可能已有其他 agent 读到这些内容")).toBe(read);
    expect(page().includes("它已经读到新内容")).toBe(read);
    cleanup();
    await open("sync");
    expect(page()).toContain("1 件等你处理");
    expect(page().includes("你决定之前还用旧的")).toBe(!read);
  }
});

const LAYOUT = [{ reason: "layout" }];
const layoutChange = (id: string, more: Partial<Held> = {}) =>
  one(id, { effects: [], changes: [], reasons: LAYOUT, ...more });

it("配置换了位置：内容没变就照实说，不给一段空的差异，写在一处的一起换", async () => {
  const reasons = [{ reason: "effect", kind: "layout_change" }, ...LAYOUT];
  waits([
    layoutChange("git-flow", { reasons, candidate: HELD.base }),
    layoutChange("rules", {
      key: { target: "claude-work", slot: "always", id: "rules" },
      reasons,
      changes: [{ path: "notes/rules.md", change: "modify", diff: "+new" }],
    }),
  ]);
  world.answers["sync.decide"] = new Ask({ applied: [HELD.key] });
  await open("todo");
  expect(page()).toContain("会写到新位置，内容没变。原来那里的会移除。");
  expect(page()).not.toMatch(/看不到改了哪些字|不显示/);
  // 服务还没说 `with` 的，同一份配置的布局改动一起走，内容也一起给看。
  expect(page()).toMatch(/还会一起换掉 规矩 · Claude Code/);
  expect(page()).toContain("会写到新位置，内容也变了");
  expect(page()).toContain("new");
  await click("换成新的");
  await click("去确认");
  expect(confirmed("sync.decide")[0].params).toMatchObject({
    item: HELD.item,
    decision: "accept",
  });
});

it("几份配置共用的一起换：之前列出来，之后说真换了哪几个", async () => {
  const key = { target: "codex", slot: "skill" as const, id: "fold" };
  const shared = ["codex/work:skill:fold", "claude-personal:skill:fold"];
  waits([layoutChange("fold", { key, with: ["codex:skill:a", ...shared] })]);
  world.answers["sync.decide"] = new Ask({ applied: [key], with: [shared[0]] });
  await open("todo");
  expect(page()).toMatch(
    /还会一起换掉 a · Codex · 默认、fold · Codex · 工作、fold · Claude Code · 个人/,
  );
  await click("换成新的");
  await click("去确认");
  expect(page()).toContain("一起换的还有 fold · Codex · 工作。");
  cleanup();
  // 给了一个空的也是回答：没有别的跟着。
  waits([layoutChange("git-flow", { with: [] })]);
  await open("todo");
  expect(page()).not.toContain("一起接受");
});

it("不再用的只从那份配置拿掉，文件夹里还有别的东西就整个留下", async () => {
  waits([
    layoutChange("rules", {
      key: { target: "claude-work", slot: "always", id: "rules" },
      candidate: null,
      changes: [{ path: "notes/rules.md", change: "remove", diff: "-old" }],
    }),
  ]);
  await open("todo");
  expect(page()).toContain("会从这份配置里拿掉。库里还有。");
  expect(button("拿掉")).not.toBeNull();
  cleanup();
  const at = "/Users/x/.claude/skills/git-flow";
  waits([
    layoutChange("git-flow", {
      candidate: null,
      kept_packages: [
        {
          path: at,
          entry: "git-flow",
          targets: ["claude-work"],
          files: [
            { path: `${at}/mine.txt`, reason: "foreign" },
            { path: `${at}/SKILL.md`, reason: "edited" },
          ],
        },
      ],
    }),
  ]);
  await open("todo");
  expect(page()).toContain("不再给这份配置用，整个文件夹留在本机");
  expect(page()).not.toContain("会从这份配置里拿掉");
  expect(page()).toContain("mine.txt 不是 Continuo 写的");
  expect(page()).toContain("SKILL.md 被手改过");
});

const CODE_ROWS = (
  [
    ["claude-work", "mcp", "crane"],
    ["codex", "mcp", "crane"],
    ["claude-work", "skill", "fold"],
  ] as const
).map(([target, slot, id], n) =>
  one(id, {
    key: { target, slot, id },
    version: `v${n}`,
    changes:
      slot === "skill"
        ? [{ path: "scripts/run.sh", change: "modify", diff: "+echo new" }]
        : [],
  }),
);
const CODE_CHANGE = {
  items: CODE_ROWS.map(({ item, version }) => ({ item, version: version! })),
  together: [["claude-work:mcp:crane", "codex:mcp:crane"]],
  connections: ["crane"],
  skills: ["fold"],
  targets: ["claude-work", "codex"],
  files: {
    total: 60,
    paths: Array.from({ length: 50 }, (_, n) => `library/code/${n}.sh`),
  },
};
const codeChange = () => waits(CODE_ROWS, { code_changes: [CODE_CHANGE] });

it("一处代码停下来的几项是一件事、一次回答，文件太多就说只列了多少", async () => {
  codeChange();
  world.answers["sync.decide"] = new Ask({
    items: CODE_CHANGE.items,
    applied: CODE_ROWS.map((h) => h.key),
    with: [],
  });
  await open("todo");
  expect(screen.getByRole("link", { name: /^待处理/ }).textContent).toBe(
    "待处理1",
  );
  expect(page()).toContain("同一处代码，影响 3 项");
  expect(page()).toContain("涉及 60 个文件");
  expect(page()).toContain("只列出其中 50 个");
  expect(page()).toContain("crane · Codex");
  expect(page()).toContain("fold · Claude Code");
  expect(page()).toContain("echo new");
  await click("换成新的");
  await click("去确认");
  expect(made("sync.decide")).toHaveLength(1);
  expect(confirmed("sync.decide")[0].params).toEqual({
    items: CODE_CHANGE.items,
    decision: "accept",
  });
});

it.each([
  ["不要这次改动", "revoke"],
  ["先放着", "defer"],
])("一处代码也能整个答「%s」", async (name, decision) => {
  codeChange();
  world.answers["sync.decide"] = { items: CODE_CHANGE.items, decision };
  await open("todo");
  await click(name);
  expect(made("sync.decide")[0].params).toEqual({
    items: CODE_CHANGE.items,
    decision,
  });
});

it("跑同一份代码的只能一起选，其余可以分开；没选的还等着", async () => {
  codeChange();
  world.answers["sync.decide"] = new Ask({ applied: [CODE_ROWS[0].key] });
  await open("todo");
  await click("分开处理");
  const accept = () => button("换成新的") as HTMLButtonElement;
  expect(accept().disabled).toBe(true);
  // 全选、两处的 crane、fold。
  expect(screen.getAllByRole("checkbox")).toHaveLength(3);
  await act(async () => {
    fireEvent.click(screen.getByRole("checkbox", { name: /crane/ }));
  });
  expect(page()).toContain("没选的继续用旧代码");
  expect(page()).toContain("已选 2 项");
  await click("换成新的");
  expect(made("sync.decide")[0].params).toEqual({
    items: CODE_CHANGE.items.slice(0, 2),
    decision: "accept",
  });
  await click("去确认");
  expect(page()).toContain("还有 1 项继续用旧代码，等你决定");
});

it("分不开的不给「分开处理」；代码以外还有改动的说出来，一样的只列一遍", async () => {
  const rows = CODE_ROWS.slice(0, 2).map((row): Held => ({
    ...row,
    reasons: [{ reason: "effect", kind: "mcp_connection" }],
    effects: [],
    changes: [
      { path: "mcp/crane.toml", change: "modify", diff: "+args = [2]" },
    ],
  }));
  waits(rows, {
    code_changes: [
      {
        ...CODE_CHANGE,
        items: rows.map(({ item, version }) => ({ item, version, more: true })),
        skills: [],
      },
    ],
  });
  await open("todo");
  expect(button("分开处理")).toBeNull();
  expect(page()).toContain("还有别的改动");
  expect(page()).toContain("MCP 的连接方式变了");
  expect(page().split("args = [2]")).toHaveLength(2);
});

it("要回答的那一版刚换过：重新读，不拿旧的回答顶上", async () => {
  codeChange();
  world.answers["sync.decide"] = new No("invalid_params", {
    items: [CODE_CHANGE.items[0].item],
  });
  await open("todo");
  const read = made("sync.held").length;
  await click("换成新的");
  expect(made("sync.held").length).toBeGreaterThan(read);
  expect(made("sync.decide")).toHaveLength(1);
  expect(page()).toContain("内容在你确认之前变了，没有做任何改动");
});

it("不止一处连在一起等，用不着人决定的不出现在这里", async () => {
  const tied = ["codex", "claude-work"].map((target) =>
    one("crane", { key: { target, slot: "mcp", id: "crane" } }),
  );
  const items = tied.map((h) => h.item);
  tied[0].reasons = [{ reason: "version_unknown" }];
  waits(tied, {
    code_changes: [
      {
        items: items.map((item) => ({ item, version: "v" })),
        ...{ together: [items], connections: ["crane"], skills: [] },
        targets: ["codex", "claude-work"],
        files: { total: 1, paths: ["skills/git-flow/run.sh"] },
      },
    ],
  });
  await open("todo");
  expect(page()).toContain("没有要你处理的事");
  cleanup();
  await open("sync");
  expect(page()).toContain("2 项改动因为版本先不写，不用你确认");
  expect(page()).not.toContain("等你决定");
});

it("只改了技能脚本而连接只是跟着换：标题说技能，跟着换的连接折起来点开再列", async () => {
  const rows: Held[] = [
    one("web-search", {
      key: { target: "claude-work", slot: "mcp", id: "web-search" },
      base: "1",
      candidate: "1",
      loads: true,
      only_code: true,
      version: "v0",
      effects: [
        {
          kind: "executable_content",
          entry: "web-search",
          detail:
            "连接「web-search」会从知识库目录加载代码，从版本 f0981932fdd6 到 a1b2c3d4e5f6 有 1 个文件变了：skills/release-check/scripts/check.sh",
        },
      ],
      changes: [],
    }),
    one("code-review", {
      key: { target: "claude-work", slot: "mcp", id: "code-review" },
      base: "1",
      candidate: "1",
      loads: true,
      only_code: true,
      version: "v1",
      effects: [
        {
          kind: "executable_content",
          entry: "code-review",
          detail:
            "连接「code-review」会从知识库目录加载代码，从版本 f0981932fdd6 到 a1b2c3d4e5f6 有 1 个文件变了：skills/release-check/scripts/check.sh",
        },
      ],
      changes: [],
    }),
    one("release-check", {
      key: { target: "claude-work", slot: "skill", id: "release-check" },
      base: "1",
      candidate: "2",
      only_code: true,
      version: "v2",
      effects: [
        {
          kind: "executable_content",
          entry: "release-check",
          detail: "技能「release-check」里的脚本 scripts/check.sh 变了",
        },
      ],
      changes: [
        {
          path: "skills/release-check/scripts/check.sh",
          change: "modify",
          diff: "-echo 1\n+echo 2",
        },
      ],
    }),
  ];
  waits(rows, {
    code_changes: [
      {
        items: rows.map(({ item, version }) => ({ item, version })),
        together: [rows.slice(0, 2).map((r) => r.item)],
        connections: ["web-search", "code-review"],
        skills: ["release-check"],
        targets: ["claude-work"],
        files: { total: 1, paths: ["skills/release-check/scripts/check.sh"] },
      },
    ],
  });
  await open("todo");
  expect(
    screen.getByRole("heading", {
      level: 1,
      name: "release-check 里会运行的东西变了",
    }),
  ).toBeTruthy();
  expect(page()).not.toContain("如果密钥要交给新去处");
  const fold = screen
    .getByText("另有 2 条连接也从库里取代码，会一起换")
    .closest("details")!;
  expect(fold.open).toBe(false);
  expect(fold.textContent).toContain("web-search");
  expect(fold.textContent).toContain("code-review");
});
