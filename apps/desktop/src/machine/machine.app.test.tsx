// The App's side of 本机应用: states and answers that are hard to bring about for real. Only the
// Tauri bridge is replaced; answers have the shape core gives. The same steps run against the
// real service in `machine.test.tsx` (browser) and `machine.real.test.tsx` (App).
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  AgentRegistry,
  ConnectionProvider,
  LocalConfirmation,
  OPERATIONS,
  ShellContext,
  type SyncStatus,
  visible,
} from "../common";
import { MachinePage } from ".";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Params = Record<string, unknown>;
type Answer = { ok: boolean; data?: unknown; error?: unknown };
const ok = (data: unknown): Answer => ({ ok: true, data });
const no = (code: string, details: object = {}): Answer => ({
  ok: false,
  error: { code, message: "words of the service", details },
});
const BINDING = "ab12cd34" + "0".repeat(56);
const needs = (method: string, assurance = "presence") =>
  no("needs_local_confirmation", {
    method,
    binding: BINDING,
    code: "AB12-CD34",
    assurance,
    summary: ["what core computed"],
    effects: [],
  });

const HOME = "/Users/paper";
const region = (path: string, status: string, more: object = {}) => ({
  region: { target: "claude-code", path: `${HOME}/${path}`, locator: null },
  status,
  candidates: [{ id: "rules", kind: "note" }],
  other_targets: [],
  actions: [],
  ...more,
});
const TWO = ["rules", "more"].map((id) => ({ id, kind: "note" }));
const landing = (id: string, status: object = { state: "ready" }) => ({
  id,
  agent: id,
  role: { kind: "whole" },
  status,
});
const file = (path: string, diff?: string, change = "modify") => ({
  path: `${HOME}/${path}`,
  change,
  diff,
});

let status: {
  targets: object[];
  unavailable: object[];
  held_back?: object;
  takeover?: object;
  left?: object[];
};
let landings: object[];
let sync: Partial<SyncStatus>;
let answers: Record<string, (params: Params) => Answer>;
let confirmed: (method: string, params: Params) => Answer;
let sent: { command: string; method: string; params: Params }[];
const refresh = vi.fn();
const openPage = vi.fn();
const calls = (method: string, command = "api_call") =>
  sent.filter((s) => s.method === method && s.command === command);

beforeEach(() => {
  sent = [];
  refresh.mockReset();
  openPage.mockReset();
  landings = [landing("claude-code")];
  sync = {};
  status = {
    targets: [
      {
        target: "claude-code",
        agent: "claude-code",
        regions: [region(".claude/CLAUDE.md", "clean")],
      },
    ],
    unavailable: [],
  };
  answers = {
    "local.scan": () => ok({ instances: [] }),
    "layout.list": () =>
      ok({
        layouts: [
          {
            id: "default",
            title: null,
            description: null,
            selected: true,
            targets: landings,
            needs: [],
            problem: null,
          },
        ],
      }),
    "layout.vars": () => ok({ layout: "default", vars: [] }),
    "local.status": () => ok(status),
    "local.plan": () => ok(plan([])),
    "local.receipts": () => ok({ receipts: [] }),
  };
  confirmed = () => no("internal_error");
  invoke.mockImplementation(
    async (
      command: string,
      { method, params }: { method: string; params: Params },
    ) => {
      sent.push({ command, method, params });
      const answer =
        command === "api_confirm"
          ? confirmed(method, params)
          : ((await answers[method]?.(params)) ?? no("not_found"));
      return { api_version: "2", ...answer };
    },
  );
});
afterEach(cleanup);

const plan = (files: object[], more: object = {}) => ({
  binding: "c0",
  tier: "auto",
  effects: [],
  degradations: [],
  budget: { resident_chars: 0, index_chars: 0, estimated_tokens: 12 },
  manual_steps: [],
  files,
  ...more,
});

async function open(first = "接管") {
  render(
    <ConnectionProvider
      connection={{
        mode: "app",
        version: "0",
        permissions: { write: true, network: true, admin: true },
        operations: new Map(
          Object.keys(OPERATIONS).map((method) => [
            method,
            {
              method,
              write: false,
              network: false,
              admin: true,
              confirm: "never",
              implemented: true,
            },
          ]),
        ),
      }}
    >
      <LocalConfirmation>
        <AgentRegistry library>
          <ShellContext.Provider
            value={{
              sync: { head: "h1", held: [], ...sync } as unknown as SyncStatus,
              syncError: null,
              refreshing: false,
              refresh,
              openPage,
              openEntry: () => {},
            }}
          >
            <MachinePage />
          </ShellContext.Provider>
        </AgentRegistry>
      </LocalConfirmation>
    </ConnectionProvider>,
  );
  await screen.findByRole("region", { name: first });
}
const region_ = (name: string) => screen.findByRole("region", { name });
const click = async (name: string | RegExp, where?: HTMLElement) => {
  const button = await (where ? within(where) : screen).findByRole("button", {
    name,
  });
  await act(async () => fireEvent.click(button));
};
const pick = (role: "radio" | "checkbox", name: RegExp) =>
  act(async () => fireEvent.click(screen.getByRole(role, { name })));
const text = () => document.body.textContent!;

test("Trouble comes first, and frozen entries lead to the sync page", async () => {
  sync = { held: ["frozen:note:rules"] };
  answers["sync.held"] = () =>
    ok({ held: [{ item: sync.held![0], reasons: [{ reason: "off" }] }] });
  landings = ["fine", "new", "edited", "frozen", "undone", "broken"]
    .map((id) => landing(id))
    .concat(
      landing("linked"),
      landing("unset", { state: "pending", missing: ["desk"] }),
      landing("old-tool"),
      landing("leaving"),
      landing("newer"),
      landing("away"),
      landing("mine"),
      landing("untouched"),
      landing("skipping"),
    );
  const one = (target: string, state: string) => ({
    target,
    agent: target,
    regions: [region(`${target}.md`, state)],
  });
  status = {
    targets: [
      one("fine", "clean"),
      { target: "new", agent: "new", regions: [], not_started: true },
      one("edited", "edited"),
      one("frozen", "clean"),
      one("undone", "clean"),
      one("old-tool", "clean"),
      one("leaving", "remove"),
      one("newer", "something_new"),
      one("mine", "edited"),
      // It shares a file that another landing already writes.
      { ...one("untouched", "update"), not_started: true },
      // Only that skill stays as it is; the landing can still be written.
      {
        ...one("skipping", "clean"),
        unreadable: [{ id: "fold", why: "SKILL.md 第 3 行读不了" }],
      },
    ],
    unavailable: [
      { target: "broken", error: { code: "io_error", message: "x" } },
      {
        target: "linked",
        error: {
          code: "out_of_scope",
          message: "x",
          details: {
            path: "~/.claude-personal/skills",
            reason: "它指向的目录不存在",
          },
        },
      },
      {
        target: "away",
        error: {
          code: "not_found",
          message: "x",
          details: { missing_directory: "~/paper/hm" },
        },
      },
    ],
    held_back: {
      items: ["frozen:note:rules", "undone:note:rules", "skipping:skill:fold"],
    },
    takeover: {
      alerts: [],
      paused_targets: ["old-tool"],
      given_back: [{ target: "mine", batch_id: "batch-1", at: 1 }],
    },
  };
  await open();
  const tags = () =>
    [...document.querySelectorAll(".machine-list li")].map(
      (r) => r.querySelector(".tag")!.textContent,
    );
  // Only the list of what waits says that somebody is asked.
  await waitFor(() => expect(tags()).toContain("●等你决定"));
  expect(tags()).toEqual([
    "⚠旧工具写回，已暂停",
    "⚠读不出来",
    "⚠停着，没有写",
    "⚠要先设置 desk",
    "⚠目录不在",
    "–已退回接管",
    "?状态看不懂",
    "✎本机改过",
    "●等你决定",
    "−会移除",
    "⚠有内容读不了",
    "○还没写入",
    "○还没写入",
    "–停在你选的版本",
    "✔一致",
  ]);
  await click(/Linked/);
  expect((await region_("Linked")).textContent).toContain(
    "~/.claude-personal/skills：它指向的目录不存在",
  );
  // Not said to have no configuration: it may only be somewhere else for now.
  await click(/Away/);
  expect((await region_("Away")).textContent).toContain(
    "目录 ~/paper/hm 现在不在，所以没有写这里。移走了的，放回来就行",
  );
  await click(/Frozen/);
  expect((await region_("Frozen")).textContent).toContain("rules");
  // The first one can be written by the person; what waits is decided elsewhere.
  expect(calls("local.plan").map((s) => s.params)).toEqual([
    { target: "old-tool" },
  ]);
  await click("去同步页决定");
  expect(openPage).toHaveBeenCalledWith("sync", "waiting", "frozen:note:rules");
});

test("A preview of a landing nobody applied says why it cannot be written", async () => {
  status.targets = [
    { target: "claude-code", agent: "x", regions: [], not_started: true },
  ];
  answers["local.plan"] = () => no("blocked");
  await open();
  await screen.findByRole("button", { name: "重新预览" });
  expect(text()).toContain("应用或接管以后才会自动更新");
});

test("A note that cannot be read is named with its day, and the landing can still be written", async () => {
  const why = "笔记「habits」这一版先不写进 agent：第 2 行不合 YAML 的写法";
  const at = Date.UTC(2026, 10, 20, 4) / 1000;
  const row = {
    target: "claude-code",
    agent: "x",
    regions: [region(".claude/CLAUDE.md", "update")],
    unreadable: [
      {
        ...{ kind: "note", id: "habits", why },
        broken: { commit: "bad0001", at, outside: true },
        kept: { commit: "0ld0001", at: at - 86_400 * 13 },
      },
    ],
  };
  status.targets = [row];
  status.held_back = { items: ["claude-code:always:habits"] };
  answers["local.plan"] = () => ok(plan([file(".claude/CLAUDE.md")]));
  await open();
  expect(text()).toContain(why);
  expect(text()).toMatch(/这一版是 2026年11月20日/);
  expect(text()).toMatch(/还在用 2026年11月7日.* 的旧版/);
  expect(text()).not.toContain("处改动在等你决定");
  await screen.findByRole("button", { name: "写入到这个 agent" });
});

test("A damaged record offers a confirmed reapply even when file bytes already match", async () => {
  status.targets = [];
  status.unavailable = [
    {
      target: "claude-code",
      error: {
        code: "blocked",
        message: "落点记录损坏",
        details: { reapply: true },
      },
    },
  ];
  answers["local.plan"] = () =>
    ok(
      plan([], {
        tier: "confirm",
        effects: [{ kind: "takeover", detail: "先备份现有文件" }],
      }),
    );
  answers["local.apply"] = () => needs("local.apply");
  await open();
  await screen.findByRole("button", { name: "重新应用到这个 agent" });
  expect(text()).toContain("先备份现有文件");
  expect(calls("local.apply")).toHaveLength(0);
  await click("重新应用到这个 agent");
  await click("取消", await screen.findByRole("dialog"));
  expect(calls("local.apply", "api_confirm")).toHaveLength(0);
  confirmed = () =>
    ok({
      receipt: "r",
      writes: 1,
      files: [],
      backups: { "~/.claude/CLAUDE.md": "~/state/texts/old-original" },
    });
  await click("重新应用到这个 agent");
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/old-original/);
});

test("A damaged landing outside the layout can be abandoned without removing agent files", async () => {
  status.unavailable = [
    {
      target: "old-agent",
      error: {
        code: "blocked",
        message: "已移出布局",
        details: { abandon: true },
      },
    },
  ];
  answers["local.plan"] = ({ action }) =>
    ok(
      action === "abandon"
        ? plan([], {
            binding: "out",
            tier: "confirm",
            manual_steps: ["原样保留文件，可能还有放行过的密钥"],
          })
        : plan([]),
    );
  answers["local.apply"] = () => needs("local.apply");
  await open();
  await screen.findByText(/原样保留文件/);
  expect(calls("local.apply")).toHaveLength(0);
  await click("放弃损坏记录");
  await click("取消", await screen.findByRole("dialog"));
  expect(calls("local.apply", "api_confirm")).toHaveLength(0);
  confirmed = () => ok({ receipt: "a", writes: 0, files: [] });
  await click("放弃损坏记录");
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已放弃 old-agent/);
  expect(calls("local.apply", "api_confirm")[0].params).toEqual({
    target: "old-agent",
    action: "abandon",
    plan: "out",
  });
});

test("What stays the agent's own is named where the library's can be put there", async () => {
  const why = ".claude/skills/crane 由 agent 自己管，没有动它";
  const place = {
    path: ".claude/skills/crane",
    items: ["claude-code:skill:crane"],
    returned: false,
    why,
    next: "x",
  };
  const row = {
    target: "claude-code",
    agent: "x",
    regions: [region(".claude/CLAUDE.md", "clean")],
  };
  status.targets = [{ ...row, own: [{ ...place, state: "found" }] }];
  answers["local.plan"] = () =>
    ok(
      plan([file(".claude/skills/crane")], {
        tier: "confirm",
        effects: [{ kind: "takeover", detail: why }],
      }),
    );
  await open();
  expect(text()).toContain("有内容归 agent 自己管");
  expect(text()).toContain("这 1 处归 agent 自己管");
  expect(text()).toContain(why);
  expect(text()).toContain("用下面的预览写入，原来的先备份");
  await screen.findByRole("button", { name: "写入到这个 agent" });
});

test("What the person said no to is asked again on the sync page", async () => {
  const why = ".claude/skills/crane 由 agent 自己管，没有动它";
  const own = { path: ".claude/skills/crane", returned: false, why, next: "x" };
  status.targets = [
    {
      target: "claude-code",
      agent: "x",
      regions: [region(".claude/CLAUDE.md", "clean")],
      own: [{ ...own, items: ["claude-code:skill:crane"], state: "declined" }],
    },
  ];
  await open();
  expect(text()).toContain(why);
  expect(text()).toContain("点「恢复跟随」，同步一次再接受");
  expect(text()).not.toContain("用下面的预览写入");
});

test("What waits for an answer is not listed as left to the agent", async () => {
  const why = ".claude/skills/crane 已经有内容，没有动它";
  status.targets = [
    {
      target: "claude-code",
      agent: "x",
      regions: [region(".claude/CLAUDE.md", "clean")],
      own: [
        {
          path: ".claude/skills/crane",
          items: ["claude-code:skill:crane"],
          returned: false,
          state: "waiting",
          why,
          next: "x",
        },
      ],
    },
  ];
  sync = { held: ["claude-code:skill:crane"] };
  answers["sync.held"] = () =>
    ok({ held: [{ item: sync.held![0], reasons: [{ reason: "own" }] }] });
  status.held_back = { items: sync.held };
  await open();
  await screen.findByRole("button", { name: "去同步页决定" });
  expect(text()).not.toContain("归 agent 自己管");
});

test("Cancelling writes nothing and keeps the preview; confirming shows the receipt", async () => {
  status.targets = [
    { target: "claude-code", agent: "x", regions: [], not_started: true },
  ];
  answers["local.plan"] = () =>
    ok(
      plan([file(".claude/CLAUDE.md", "@@ -1 +1 @@\n-old\n+new\n")], {
        tier: "confirm",
        effects: [{ kind: "layout_change", detail: "claude-code" }],
      }),
    );
  answers["local.apply"] = () => needs("local.apply");
  await open();
  await click("写入到这个 agent");
  await click("取消", await screen.findByRole("dialog"));
  expect(calls("local.apply", "api_confirm")).toHaveLength(0);
  expect(refresh).not.toHaveBeenCalled();
  expect(await region_("写入预览")).toBeTruthy();

  // macOS did not verify the owner: said so, nothing written, and it can be tried again.
  confirmed = () =>
    no("confirmation_declined", { assurance: "owner", reason: "failed" });
  await click("写入到这个 agent");
  await click("去确认", await screen.findByRole("dialog"));
  const refused = await screen.findByRole("alertdialog");
  expect(refused.textContent).toContain("macOS 没有验证通过");
  await click("关闭", refused);
  expect(text()).not.toContain("已写入");

  confirmed = () =>
    ok({
      receipt: "r-1",
      writes: 1,
      files: [file(".claude/CLAUDE.md")],
    });
  await click("写入到这个 agent");
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已写入 1 个文件/);
  expect(text()).toContain("~/.claude/CLAUDE.md");
  expect(text()).not.toContain(HOME);
  expect(refresh).toHaveBeenCalledTimes(1);
  expect(calls("local.apply").at(-1)!.params).toEqual({
    target: "claude-code",
    plan: "c0",
  });
});

const PAPER = `${HOME}/.claude/skills/fold`;
const KEPT = {
  path: PAPER,
  entry: "fold",
  targets: ["claude-code"],
  files: [{ path: `${PAPER}/mine.txt`, reason: "foreign" }],
};

test.each([
  [
    "several entries in one place",
    { actions: ["restore", "unmanage"], candidates: TWO },
    "认不出手改的是哪一条",
    ["恢复成知识库的样子", "不再管理这一处"],
  ],
  [
    "nothing wanted any more",
    { actions: ["restore", "unmanage"], desired: null },
    "不能直接收进知识库",
    ["从本机移除", "不再管理这一处"],
  ],
  [
    "a newer version waits",
    { actions: ["restore"] },
    "还有知识库的新版本在等你决定",
    ["恢复成上次批准的样子"],
  ],
  [
    "another landing uses it",
    { actions: [], other_targets: ["codex"] },
    "请到那个落点决定",
    [],
  ],
])(
  "A hand edit offers only what the service allows: %s",
  async (_, more, why, choices) => {
    status.targets = [
      {
        target: "claude-code",
        agent: "claude-code",
        regions: [region("a.md", "edited", more)],
      },
    ];
    answers["local.reclaim_preview"] = ({ action }) =>
      ok({
        edit: { diff: "@@ -1 +1 @@\n-written\n+mine" },
        ...(action !== undefined && {
          binding: `for-${action}`,
          effects: [],
          other_targets: [],
          native: [file("a.md", "@@ -1 +1 @@\n-mine\n+written")],
          source: [],
        }),
      });
    answers["local.reclaim"] = ({ action }) =>
      ok({ action, commit: null, receipt: "r", apply: null });
    await open();
    const edit = await region_("处理 ~/a.md");
    await within(edit).findByText("+mine");
    expect(edit.textContent).toContain(why);
    const offered = within(edit).queryAllByRole("radio");
    expect(
      offered.map((r) => r.closest("label")!.querySelector("strong")!),
    ).toMatchObject(choices.map((textContent) => ({ textContent })));
    if (!choices.length) return;
    await pick("radio", new RegExp(choices[0]));
    await within(edit).findByText("本机文件会改");
    await click(/^(恢复这一处|从本机移除)$/, edit);
    await screen.findByText(/^已(恢复成|从本机移除)/);
    expect(calls("local.reclaim")[0].params).toMatchObject({
      action: "restore",
      plan: "for-restore",
    });
  },
);

test("An agent whose version is not known is named with what to do, and nothing is written", async () => {
  const stopped = {
    agent: "claude-code",
    reason: "version_unknown",
    what: "认不出 Claude Code 的版本",
    next: "只找 ~/.local/bin。装在别处的，放一个链接。",
  };
  sync = { held: ["claude-code:always:rules"] };
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [region("a.md", "blocked")],
      stopped,
    },
  ];
  await open();
  await screen.findByText(/认不出 Claude Code 的版本，所以先不写它/);
  expect(text()).toContain("只找 ~/.local/bin");
  expect(text()).toContain("因为版本，先不写");
  expect(text()).toContain("能自动写入的就会接着写");
  expect(text()).not.toContain("认不出这处内容");
  expect(text()).not.toContain("在等你决定");
  expect(screen.queryByRole("region", { name: /^处理/ })).toBeNull();
  expect(calls("local.plan")).toHaveLength(0);
});

test("An agent newer than what was tried is said in one line, and asks for nothing", async () => {
  const [row] = status.targets;
  const what = "Claude Code 2.9.0：这个版本比我们试过的新，写入照常。";
  status.targets = [
    { ...row, newer: { agent: "claude-code", version: "2.9.0", what } },
  ];
  await open();
  expect((await screen.findByText(what)).className).toBe("muted");
  expect(screen.getAllByText(what)).toHaveLength(1);
  expect(document.querySelector(".notice")).toBeNull();
  // The preview goes on as for any other version, and nothing is counted as waiting.
  await waitFor(() => expect(calls("local.plan")).toHaveLength(1));
  expect(text()).not.toContain("先不写");
  expect(text()).not.toContain("要先处理");
  expect(calls("local.plan", "api_confirm")).toEqual([]);
});

test("While an agent is asked for its version the page says so, and goes on by itself", async () => {
  const landing = (more: object) => ({
    target: "claude-code",
    agent: "claude-code",
    regions: [region("a.md", "clean")],
    ...more,
  });
  status.targets = [
    landing({
      stopped: {
        agent: "claude-code",
        reason: "asking",
        what: "正在问 Claude Code 的版本",
        next: "问到以后这里会自己更新。",
      },
    }),
  ];
  Object.assign(status, { asking: ["claude-code"] });
  await open();
  await screen.findByText(/正在问 Claude Code 的版本…问到以后/);
  expect(text()).not.toContain("先不写");
  Object.assign(status, { asking: undefined });
  status.targets = [landing({})];
  await waitFor(() => expect(text()).not.toContain("正在问"), {
    timeout: 5000,
  });
  expect(text()).toContain("一致");
});

test("A landing no round writes is not promised to go on once its version is known", async () => {
  const stopped = {
    agent: "claude-code",
    reason: "version_unknown",
    what: "认不出 Claude Code 的版本",
    next: "放一个链接。",
  };
  for (const [more, title] of [
    [{ not_started: true }, "还没写入"],
    [{ given_back: { batch_id: "b", at: 1 } }, "已退回接管"],
  ] as const) {
    status.targets = [
      { target: "claude-code", agent: "x", regions: [], stopped, ...more },
    ];
    await open();
    await screen.findByText(/认不出 Claude Code 的版本，所以先不写它/);
    expect(text()).toContain("改好以后也不会自动写，要你自己应用或者接管");
    expect(text()).not.toContain("就会接着写");
    expect(text()).toContain(title);
    expect(text()).not.toContain("因为版本，先不写");
    cleanup();
  }
});

test("A landing that got another folder waits for a decision, not for a hand edit", async () => {
  const held = ["claude-code:always:rules", "claude-code:mcp:press"];
  sync = { held };
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [region("a.md", "blocked"), region("b.json", "blocked")],
    },
  ];
  answers["sync.held"] = () =>
    ok({
      held: held.map((item) => ({
        item,
        base: "a",
        candidate: "a",
        reasons: [
          { reason: "effect", kind: "layout_change" },
          { reason: "layout" },
        ],
      })),
    });
  await open();
  await screen.findByText("这个落点换了目录，等你决定");
  expect(text()).toContain("rules 常驻内容 换了位置，内容没变");
  expect(text()).toContain("接受其中任何一项，就是接受整个落点");
  expect(text()).toContain("●等你决定");
  expect(screen.queryByRole("region", { name: /^处理/ })).toBeNull();
  expect(calls("local.plan")).toHaveLength(0);
  await click("去同步页决定");
  expect(openPage).toHaveBeenCalledWith(
    "sync",
    "waiting",
    "claude-code:always:rules",
  );
});

const CODE = {
  items: [
    { item: "claude-code:mcp:crane", version: "v1" },
    { item: "claude-code:skill:fold", version: "v2" },
    { item: "codex:mcp:crane", version: "v3" },
  ],
  together: [["claude-code:mcp:crane", "codex:mcp:crane"]],
  connections: ["crane"],
  skills: ["fold"],
  targets: ["claude-code", "codex"],
  files: { total: 1, paths: ["library/skills/fold/scripts/run.sh"] },
};

test("One change of code is one thing to decide, with a button right to it", async () => {
  const held = [
    "claude-code:mcp:crane",
    "claude-code:skill:fold",
    "claude-code:always:rules",
  ];
  sync = { held: [...held, "codex:mcp:crane"] };
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [region("a.md", "blocked")],
    },
  ];
  answers["sync.held"] = () =>
    ok({
      held: sync.held!.map((item) => ({ item, reasons: [], base: "a" })),
      code_changes: [CODE],
    });
  await open();
  await screen.findByText("2 处改动在等你决定");
  expect(text()).toContain(
    "知识库里的一处代码变了，这里有 2 项用到它：crane、fold",
  );
  await click("去处理这一处代码变化");
  expect(openPage).toHaveBeenLastCalledWith(
    "sync",
    "waiting",
    "claude-code:mcp:crane",
  );
  await click("去同步页决定");
  expect(openPage).toHaveBeenLastCalledWith(
    "sync",
    "waiting",
    "claude-code:always:rules",
  );
});

test.each([
  ["revoke", "这处代码你选了不要，还在用旧的"],
  ["undo", "这处代码你撤回了，还在用旧的"],
] as const)(
  "Code that was turned down (%s) stays in sight at its landings, and waits for nobody",
  async (by, said) => {
    const { files: _, ...here } = CODE;
    sync = { held: [], declined: [{ ...here, by, at: 1, record: null }] };
    status.targets = ["claude-code", "codex"].map((target) => ({
      target,
      agent: target,
      regions: [region("a.md", "clean")],
    }));
    await open();
    await screen.findByText(`${said}：crane、fold。`);
    expect(text()).toContain("–用旧代码");
    expect(text()).not.toMatch(/等你决定|本机文件和知识库一样/);
    await click("重新决定");
    expect(openPage).toHaveBeenLastCalledWith(
      "sync",
      "waiting",
      "claude-code:mcp:crane",
    );
  },
);

test("A landing that runs the same copy as one that stands still says which, and asks nobody", async () => {
  const items = ["claude-code:mcp:crane", "codex:mcp:crane"];
  sync = { held: items };
  status.targets = [
    { target: "claude-code", agent: "claude-code", regions: [] },
  ];
  const unreachable = {
    ...{ target: "codex", agent: "codex", path: "~/.codex" },
    reason: "没有权限读这个目录",
  };
  answers["sync.held"] = () =>
    ok({
      held: [
        { item: items[0], reasons: [{ reason: "effect" }] },
        { item: items[1], reasons: [], unreachable },
      ],
      code_changes: [
        {
          items: items.map((item) => ({ item })),
          ...{ together: [items], connections: ["crane"], skills: [] },
          ...{ targets: [], files: { total: 1, paths: ["run.sh"] } },
        },
      ],
    });
  await open();
  await screen.findByText(/这里的 crane 先用旧的，现在不用你决定/);
  expect(text()).toContain("有一处代码要和别的落点一起换，那边现在停着");
  expect(text()).toContain("~/.codex 没有权限读这个目录");
  expect(text()).not.toMatch(/等你决定|去同步页决定|去再同步一次/);
});

test("What waits for the version of its agent alone is not said to wait for a person", async () => {
  sync = { held: ["claude-code:mcp:crane"] };
  status.targets = [
    { target: "claude-code", agent: "claude-code", regions: [] },
  ];
  answers["sync.held"] = () =>
    ok({
      held: [{ item: sync.held![0], reasons: [{ reason: "version_unknown" }] }],
      code_changes: [],
    });
  await open();
  // The agent is not among those that are stopped now, so only a round is missing.
  await screen.findByText(
    "先停着，现在不用你决定。版本已经可以用了，再同步一次，就会自动写入。",
  );
  expect(text()).toContain("上次同步时没有对上 agent 的版本");
  expect(text()).toContain("↓还差同步");
  expect(text()).not.toContain("冻结中");
  expect(text()).not.toMatch(/等你决定|去同步页决定/);
  await click("去再同步一次");
  expect(openPage).toHaveBeenLastCalledWith("sync", "overview");
});

test("Why something waits is not guessed while it is read", async () => {
  sync = { held: ["claude-code:mcp:crane"] };
  status.targets = [
    { target: "claude-code", agent: "claude-code", regions: [] },
  ];
  let read = (_: unknown) => {};
  answers["sync.held"] = () => new Promise((done) => (read = done)) as never;
  await open();
  await screen.findByText(/^有改动还没有写进来/);
  expect(text()).not.toMatch(/等你决定|去同步页|不用你决定/);
  await act(async () =>
    read(ok({ held: [{ item: sync.held![0], reasons: [{ reason: "off" }] }] })),
  );
  await screen.findByText("1 处改动在等你决定");
});

test("A preview refused for a change of code leads to that change", async () => {
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [region("a.md", "pending")],
    },
  ];
  answers["local.plan"] = () =>
    no("blocked", {
      items: ["claude-code:mcp:crane", "claude-code:skill:fold"],
      code_changes: [CODE],
    });
  await open();
  await click("去处理这一处代码变化");
  expect(openPage).toHaveBeenLastCalledWith(
    "sync",
    "waiting",
    "claude-code:mcp:crane",
  );
  expect(screen.queryByRole("button", { name: "去同步页决定" })).toBeNull();
});

test("A landing never written is written with one confirmation, whatever waits for it", async () => {
  sync = { held: ["claude-code:always:rules"] };
  status.targets = [
    { target: "claude-code", agent: "x", regions: [], not_started: true },
  ];
  answers["local.plan"] = () =>
    ok(plan([file("a.md", "@@ -0,0 +1 @@\n+new", "create")]));
  await open();
  await region_("写入预览");
  expect(text()).toContain("还没写入");
  expect(text()).not.toContain("等你决定");
});

test("A skill folder with the person's files stays as a whole, and names them", async () => {
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [region(".claude/skills/fold/SKILL.md", "kept")],
      kept_packages: [KEPT],
    },
  ];
  answers["local.plan"] = () =>
    ok({
      ...plan([file(".claude/CLAUDE.md")]),
      kept_packages: [KEPT],
      manual_steps: [`${KEPT.path} 会留下`, "重启 agent"],
    });
  await open();
  await screen.findByText("整个文件夹都会留下");
  await screen.findByText("重启 agent");
  expect(text()).not.toContain("fold 会留下");
  expect(text()).toContain("~/.claude/skills/fold/mine.txt 不是 Continuo 写的");
  expect(text()).toContain("文件夹留着");
});

test("A key that only the person can take out of a file is said", async () => {
  const key = region(".hermes/config.yaml", "kept");
  key.region.locator = "/mcp_servers/press" as unknown as null;
  status.targets = [
    { target: "claude-code", agent: "claude-code", regions: [key] },
  ];
  const step = "请手工删掉「press」";
  answers["local.plan"] = () => ok(plan([], { manual_steps: [step] }));
  await open();
  await screen.findByText(step);
  expect(text()).toContain("有一项要手工删");
  expect(text()).not.toContain("文件夹");
});

test("Encrypted content other accounts can read is said, and a write tightens it", async () => {
  Object.assign(status, {
    readable_by_others: { paths: [`${HOME}/.claude/CLAUDE.md`, "/other"] },
  });
  answers["local.plan"] = () => ok(plan([file(".claude/CLAUDE.md")]));
  await open();
  await screen.findByText(/这台电脑上的其他账户也能读/);
  expect(text()).not.toContain("/other");
  await screen.findByRole("button", { name: "写入到这个 agent" });
});

const leaving = (more: object) => ({
  from: "default",
  to: "travel",
  digest: "d0",
  added: [],
  kept: [],
  removed: ["claude-code"],
  paused: [],
  effects: [],
  retire: [
    { path: `${HOME}/keep.md`, locator: null, fate: "keep" },
    { path: `${HOME}/go.md`, locator: null, fate: "release" },
    { path: `${HOME}/shared.md`, locator: null, fate: "drop_reader" },
  ],
  kept_packages: [KEPT],
  ...more,
});
async function select(apply: object) {
  const list = answers["layout.list"]({}).data as { layouts: object[] };
  list.layouts.push({
    ...list.layouts[0],
    id: "travel",
    title: "旅途",
    selected: false,
  });
  answers["layout.list"] = () => ok(list);
  answers["layout.preview_switch"] = () => ok(leaving({}));
  answers["layout.select"] = () => ok({ layout: "travel", apply });
  await open();
  await click("预览切换到 旅途");
  const preview = await region_("切换预览");
  await within(preview).findByText("接受以后会移除 1 处，留下 2 处");
  return preview;
}

test("A switch says what will go and what stays, then leads to deciding", async () => {
  const preview = await select({
    held: [
      { base: "a", candidate: null },
      { base: "a", candidate: "b" },
    ],
    left: [{ target: "hermes", home: "/x", removable: true }],
    not_started: ["claude-code"],
  });
  expect(
    [...preview.querySelectorAll(".files li")].map((li) => li.textContent),
  ).toEqual([
    "~/go.md接受以后会移除",
    expect.stringMatching(/^~\/keep\.md不会移除：被手改过/),
    "~/shared.md别的 agent 还在用，留着",
  ]);
  expect(preview.textContent).toContain("mine.txt");
  expect(preview.textContent).not.toContain("原样留着");
  await click("切换到这个布局", preview);
  await screen.findByText(/已换成「旅途」，agent 的文件还没有动/);
  expect(text()).toContain(
    "有 2 项等你决定，其中 1 项接受以后会从 agent 里移除",
  );
  expect(text()).toContain("有落点离开以后，还留着一些内容");
  expect(calls("layout.select")[0].params).toEqual({
    layout: "travel",
    plan: "d0",
  });
  await click("去决定");
  expect(openPage).toHaveBeenCalledWith("sync", "waiting");
});

test("A switch whose removals are not known yet says so, and is no failure", async () => {
  const preview = await select({ error: { code: "busy", message: "x" } });
  await click("切换到这个布局", preview);
  await screen.findByText(/会改哪些内容还没算出来/);
  expect(text()).toContain("已换成「旅途」");
  expect(screen.queryByRole("alert")).toBeNull();
  await click("去同步");
  expect(openPage).toHaveBeenCalledWith("sync");
});

test("A read that meets another one is asked again; a change is not", async () => {
  let busy = 2;
  answers["local.plan"] = () =>
    busy-- > 0 ? no("busy") : ok(plan([file("a.md", "@@ -1 +1 @@\n-a\n+b")]));
  answers["local.apply"] = () => no("busy");
  await open();
  await click("写入到这个 agent");
  expect((await screen.findByRole("alert")).textContent).toContain(
    "另一个 Continuo 操作正在进行",
  );
  expect(calls("local.apply")).toHaveLength(1);
});

test("An effect nobody can judge has no button", async () => {
  answers["local.plan"] = () =>
    ok(
      plan([file("a.md", "@@ -1 +1 @@\n-a\n+b")], {
        tier: "pause",
        effects: [{ kind: "unknown", detail: "?" }],
      }),
    );
  await open();
  expect((await region_("写入预览")).textContent).toContain("所以不能写入");
  expect(screen.queryByRole("button", { name: /写入到/ })).toBeNull();
});

test("Hidden characters in a difference and a path can be seen", async () => {
  expect(visible("a\u202eb\u200b\r\u001b[2J\u0085\ufeff\n\t中🙂")).toBe(
    "a\\u{202e}b\\u{200b}\\r\\x1b[2J\\x85\\u{feff}\n\t中🙂",
  );
  answers["local.plan"] = () =>
    ok(plan([file("a\u202egnp.md", "@@ -1 +1 @@\n-ok\n+ok\u200b \u202egnp")]));
  await open();
  const shown = (await region_("写入预览")).textContent!;
  expect(shown).toContain("a\\u{202e}gnp.md");
  expect(shown).toContain("+ok\\u{200b} \\u{202e}gnp");
  expect(shown).not.toMatch(/[\u200b\u202e]/);
});

test("Rolling back is previewed and bound to that preview", async () => {
  const receipts = [
    {
      id: "r-4",
      targets: ["claude-code"],
      files: [{ path: "a", change: "modify" }],
      kind: "apply",
      latest: false,
      unavailable: "落点 claude-code 的旧记录损坏，不能退回这一次",
    },
    {
      id: "r-3",
      targets: ["claude-code", "codex"],
      files: [{ path: "a", change: "modify" }],
      kind: "round",
      latest: true,
      at: 1_790_000_000,
    },
    {
      id: "r-2",
      targets: ["claude-code"],
      files: [{ path: "a", change: "modify" }],
      kind: "takeover",
      latest: false,
    },
  ];
  answers["local.receipts"] = () => ok({ receipts });
  let binding = "b1";
  answers["local.rollback_preview"] = () =>
    ok({
      receipt: "r-3",
      binding,
      effects: [],
      files: [file("a.md", "@@ -1 +1 @@\n-new\n+old")],
      kept: [{ path: "~/shared.md", targets: ["codex"] }],
      manual_steps: ["对落点 codex 的连接「press」重新放行一次"],
    });
  answers["local.rollback"] = ({ plan }) =>
    plan === "b2"
      ? ok({
          receipt: "r-4",
          writes: 1,
          files: [],
          manual_steps: ["放行 press"],
        })
      : no("plan_changed");
  await open();
  const history = await region_("回滚");
  expect(history.textContent).toContain("旧记录损坏，不能退回这一次");
  expect(history.textContent).toContain("同时写了 codex");
  // A takeover is only undone as a whole.
  expect(history.textContent).toContain("要整批退回");
  expect(within(history).getAllByRole("button")).toHaveLength(1);
  await click("预览退回", history);
  const shown = (await region_("退回预览")).textContent;
  expect(shown).toContain("+old");
  expect(shown).toMatch(/shared\.md 留着不动，codex 还在用。/);
  expect(shown).toContain("对落点 codex 的连接「press」重新放行一次");
  expect(calls("local.rollback")).toHaveLength(0);

  binding = "b2";
  await click("退回这次写入");
  await click("重新预览", await screen.findByRole("alertdialog"));
  await waitFor(() =>
    expect(calls("local.rollback_preview").length).toBeGreaterThan(1),
  );
  expect(text()).not.toContain("已退回，");
  await click("退回这次写入");
  await screen.findByText(/已退回，写回了 1 个文件/);
  expect(text()).toContain("放行 press");
  // Only the receipt: with a target too, core wants the receipt to belong to it alone.
  expect(calls("local.rollback").map((c) => c.params)).toEqual([
    { receipt: "r-3", plan: "b1" },
    { receipt: "r-3", plan: "b2" },
  ]);
});

test("Whose apply goes back is said, when another landing wrote the shared file", async () => {
  const receipt = {
    id: "r-3",
    targets: ["codex"],
    files: [{ path: "a", change: "modify" }],
    kind: "apply",
    latest: true,
  };
  answers["local.receipts"] = () => ok({ receipts: [receipt] });
  answers["local.rollback_preview"] = () =>
    ok({
      receipt: "r-3",
      targets: ["codex"],
      binding: "b1",
      effects: [],
      files: [file("a.md", "@@ -1 +1 @@\n-new\n+old")],
    });
  await open();
  const history = await region_("回滚");
  expect(history.textContent).toContain("写的是 codex");
  expect(history.textContent).not.toContain("同时写了");
  await click("预览退回", history);
  const shown = await region_("退回预览");
  expect(shown.textContent).toContain("退的是写到 codex 的那一次");
});

test("A hand edit is shown first, settled only by a choice, and its receipt tells the rest", async () => {
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [
        region(".claude/CLAUDE.md", "edited", {
          actions: ["reclaim", "restore", "unmanage"],
          other_targets: ["codex"],
        }),
      ],
    },
  ];
  answers["local.reclaim_preview"] = ({ action }) =>
    ok({
      binding: `for-${action}`,
      effects: [],
      other_targets: action === "reclaim" ? ["codex"] : [],
      native: [],
      source:
        action === "reclaim"
          ? [{ path: "notes/rules.md", diff: "@@ -1 +1 @@\n-a\n+mine" }]
          : [],
      edit: { diff: "@@ -1 +1 @@\n-written\n+mine" },
    });
  answers["local.reclaim"] = () => needs("local.reclaim");
  confirmed = () =>
    ok({
      action: "reclaim",
      commit: "c",
      receipt: "r",
      apply: { error: { code: "blocked", message: "later" } },
    });
  await open();
  const edit = await region_("处理 ~/.claude/CLAUDE.md");
  await within(edit).findByText("+mine");
  expect(edit.textContent).toContain("codex 也在用");
  expect(within(edit).queryByRole("button")).toBeNull();
  for (const radio of within(edit).getAllByRole("radio"))
    expect((radio as HTMLInputElement).checked).toBe(false);

  await pick("radio", /收进知识库/);
  await within(edit).findByText("notes/rules.md");
  await click("收进知识库", edit);
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已收进知识库，存在本机，还没推送/);
  expect(text()).toContain("接着写到各个 agent 时没有完成");
  expect(calls("local.reclaim")[0].params).toEqual({
    target: "claude-code",
    path: `${HOME}/.claude/CLAUDE.md`,
    action: "reclaim",
    plan: "for-reclaim",
  });
});

const ACTIVE = {
  alerts: [],
  paused_targets: [],
  active: {
    batch_id: "batch-1",
    layout: "default",
    targets: ["claude-code", "codex"],
    created_at: 1_790_000_000,
    backup_path: `${HOME}/.config/continuo/backups/t1`,
  },
  revert_incomplete: null,
};
const revert = (
  conflicts: string[],
  keep: string[] = [],
  restore: string[] = [],
) => ({
  batch_id: "batch-1",
  ready: conflicts.every((c) => keep.includes(c) || restore.includes(c)),
  external_conflicts: conflicts,
  restorable: conflicts,
  plan: `with-${keep.length}-${restore.length}`,
  effects: [],
  restore_paths: [`${HOME}/.codex/AGENTS.md`],
  already_restored: [],
  kept: keep,
  legacy_entries_to_restore: [
    { id: "a", name: "定时同步", disabled_by_continuo: true },
  ],
  legacy_entries_manual: [
    { id: "b", name: "me sync", disabled_by_continuo: false },
  ],
});

const behind = (more: object = {}) => ({
  target: "hermes",
  agent: "hermes",
  home: `${HOME}/.hermes`,
  state: "left",
  waiting: [],
  removable: false,
  regions: [],
  kept_packages: [],
  manual_steps: [],
  ...more,
});
const LEFT = "离开布局后留下的内容";

test("What a landing left is removed after its preview; cancelling and failing keep it", async () => {
  status.left = [
    behind({ removable: true, regions: [region(".hermes/a.md", "remove")] }),
    behind({
      home: `${HOME}/old`,
      regions: [region("old/skills/fold/SKILL.md", "kept")],
      kept_packages: [KEPT],
      manual_steps: [`${KEPT.path} 整个留下`, "自己删掉那一项"],
    }),
  ];
  answers["local.plan"] = ({ target }) =>
    ok(
      target === "hermes"
        ? plan([file(".hermes/a.md", "-gone", "delete")], {
            binding: "r1",
            effects: [
              { kind: "deletion", detail: "said twice", path: `${HOME}/a` },
            ],
          })
        : plan([]),
    );
  answers["local.apply"] = () => needs("local.apply");
  await open();
  const panel = await region_(LEFT);
  await within(panel).findByText("会从这些地方移除");
  expect(panel.textContent).toContain("~/.hermes");
  expect(panel.textContent).toContain("~/old");
  expect(panel.textContent).toContain("mine.txt 不是 Continuo 写的");
  expect(panel.textContent).toContain("自己删掉那一项");
  expect(panel.textContent).not.toContain("整个留下");
  expect(panel.textContent).not.toContain("said twice");
  expect(panel.textContent).not.toContain("没有需要特别留意的影响");
  // Both folders are of one landing, and one confirmation is for both.
  expect(
    calls("local.plan").filter((c) => c.params.target === "hermes"),
  ).toHaveLength(1);

  await click("移除这些内容", panel);
  await click("取消", await screen.findByRole("dialog"));
  expect(calls("local.apply", "api_confirm")).toHaveLength(0);
  expect(panel.textContent).not.toContain("已移除");

  confirmed = () => no("external_change");
  await click("移除这些内容", panel);
  await click("去确认", await screen.findByRole("dialog"));
  await within(panel).findByRole("alert");
  await within(panel).findByText("会从这些地方移除");

  confirmed = () => {
    status.left = [];
    return ok({ receipt: "r", writes: 1, files: [file(".hermes/a.md")] });
  };
  await click("移除这些内容", panel);
  await click("去确认", await screen.findByRole("dialog"));
  // The receipt outlives the row it is about.
  await within(panel).findByText("已移除，原来的内容有备份");
  await waitFor(() => expect(text()).not.toContain("~/old"));
  expect(calls("local.apply").at(-1)!.params).toEqual({
    target: "hermes",
    plan: "r1",
  });
  await click("知道了", panel);
  expect(screen.queryByRole("region", { name: LEFT })).toBeNull();
});

test("What was removed is listed below, and comes back after a preview and a confirmation", async () => {
  const receipt = (id: string, targets: string[], change: string) => ({
    ...{ id, targets, kind: "apply", latest: false, at: 1_790_000_000 },
    files: [{ path: `${HOME}/.hermes/${id}.md`, change }],
  });
  let removed = [
    receipt("gone", ["hermes"], "remove"),
    // Of a landing the layout has, and a write from before it left.
    receipt("here", ["claude-code"], "remove"),
    receipt("early", ["hermes"], "create"),
    // Undone in the records of the sync page.
    { ...receipt("round", ["hermes"], "remove"), kind: "round" },
  ];
  answers["local.receipts"] = ({ target }) =>
    ok({ receipts: target ? [] : removed });
  answers["local.rollback_preview"] = ({ receipt }) =>
    ok({
      ...{ receipt, binding: "back", effects: [] },
      files: [file(".hermes/gone.md", "+kept text", "create")],
    });
  answers["local.rollback"] = () => needs("local.rollback");
  await open();
  // Nothing is left behind, and the panel is there for this alone.
  const list = await region_("最近移除的");
  expect(list.textContent).toContain("移除了 hermes 留下的内容");
  expect(within(list).getAllByRole("listitem")).toHaveLength(1);
  await click("预览退回", list);
  expect((await region_("退回预览")).textContent).toContain("gone.md");
  await click("退回这次移除", list);
  await click("取消", await screen.findByRole("dialog"));
  expect(calls("local.rollback", "api_confirm")).toHaveLength(0);

  confirmed = () => no("external_change");
  await click("退回这次移除", list);
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByRole("alert");
  expect(text()).not.toContain("已退回，");

  confirmed = () => {
    removed = [];
    status.left = [behind({ removable: true })];
    return ok({ receipt: "r", writes: 1, files: [] });
  };
  await click("退回这次移除", list);
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText("已退回，写回了 1 个文件");
  expect(calls("local.rollback").at(-1)!.params).toEqual({
    receipt: "gone",
    plan: "back",
  });
  await region_("hermes 留下的内容");
  expect(screen.queryByRole("region", { name: "最近移除的" })).toBeNull();
});

test("A removal whose answer was lost is not called done", async () => {
  status.left = [behind({ removable: true })];
  answers["local.plan"] = () =>
    ok(plan([file(".hermes/a.md", "-gone", "delete")]));
  answers["local.apply"] = () => needs("local.apply");
  confirmed = () => {
    throw new Error("gone");
  };
  await open();
  const panel = await region_(LEFT);
  const reads = calls("local.status").length;
  await click("移除这些内容", panel);
  await click("去确认", await screen.findByRole("dialog"));
  await within(panel).findByRole("alert");
  expect(panel.textContent).not.toContain("已移除");
  await waitFor(() =>
    expect(calls("local.status").length).toBeGreaterThan(reads),
  );
});

test("A secret a landing left in a file is told, and where to take it back", async () => {
  status.left = [
    behind({
      removable: true,
      manual_steps: [
        "连接「press」写在 ~/.hermes/config.yaml，第 7 行还有放行过的密钥。可以直接收回放行（命令行是 secret.revoke，target 填 hermes，entry 填 press）；想连这一条一起拿掉，就对落点 hermes 再写入一次（命令行是 local.apply）",
      ],
    }),
  ];
  await open();
  const panel = await region_(LEFT);
  expect(panel.textContent).toContain("第 7 行还有放行过的密钥");
  expect(panel.textContent).not.toMatch(/secret\.revoke|local\.apply/);
  await click("去同步页", panel);
  expect(openPage).toHaveBeenCalledWith("sync");
});

test("A hand edit a landing left is removed or kept by the person", async () => {
  status.left = [
    behind({
      regions: [
        region(".hermes/a.md", "edited", {
          actions: ["restore", "unmanage"],
          other_targets: ["codex"],
        }),
        region(".hermes/b.md", "blocked"),
      ],
      kept_packages: [
        {
          path: `${HOME}/.hermes/skills/one`,
          files: [{ path: `${HOME}/.hermes/a.md`, reason: "edited" }],
        },
      ],
      manual_steps: [
        `${HOME}/.hermes/a.md 被手改过`,
        "处理好以后再写入一次（命令行是 local.apply）",
      ],
    }),
  ];
  answers["local.reclaim_preview"] = ({ action }) =>
    ok({
      edit: { diff: "+mine" },
      binding: `for-${action}`,
      effects: [],
      other_targets: [],
      native: [],
      source: [],
    });
  answers["local.reclaim"] = ({ action }) =>
    ok({ action, commit: null, receipt: "r", apply: null });
  await open();
  const panel = await region_(LEFT);
  await within(panel).findByText("+mine");
  expect(panel.textContent).toContain("不知道还在不在，先不动~/.hermes/b.md");
  expect(panel.textContent).not.toContain("还要你自己做");
  expect(panel.textContent).not.toContain("整个文件夹都会留下");
  expect(panel.textContent).not.toContain("也在用");
  expect(within(panel).queryByRole("button", { name: /移除/ })).toBeNull();
  await pick("radio", /不再管理这一处/);
  await pick("radio", /从本机移除/);
  await click("从本机移除", panel);
  await within(panel).findByText("已从本机移除，原来的内容有备份");
  expect(calls("local.reclaim")[0].params).toEqual({
    target: "claude-code",
    path: `${HOME}/.hermes/a.md`,
    action: "restore",
    plan: "for-restore",
  });
});

test("What cannot be seen now is only let go of, a folder with all that is in it", async () => {
  const [folder, config] = [".hermes/skills/fold", ".hermes/config.yaml"];
  const unmanage = { actions: ["unmanage"] };
  const key = region(config, "blocked", unmanage);
  const link = `${HOME}/${folder} 现在是一个链接，指到别的地方。记录先留着；确定不要了，就对落点 claude-code 的 ${HOME}/${folder} 选「不再管理这一处」（命令行是 local.reclaim，path 写这个路径，action 写 unmanage），文件和链接都不动`;
  status.left = [
    behind({
      // Also while the agent cannot be judged.
      error: { code: "blocked", message: "words" },
      regions: [
        region(`${folder}/SKILL.md`, "blocked", unmanage),
        region(folder, "blocked", unmanage),
        region(".hermes/skills/folded", "blocked"),
        { ...key, region: { ...key.region, locator: "/mcp_servers/press" } },
      ],
      manual_steps: [link],
    }),
  ];
  answers["local.reclaim_preview"] = () =>
    ok({
      edit: { diff: null },
      binding: "let-go",
      effects: [
        {
          kind: "layout_change",
          path: `${HOME}/${folder}`,
          detail: "Continuo 以后不写这一处",
        },
      ],
      other_targets: [],
      native: [],
      source: [],
    });
  answers["local.reclaim"] = ({ action }) =>
    ok({ action, commit: null, receipt: "r" });
  await open();
  const panel = await region_(LEFT);
  const list = within(panel).getByRole("list", { name: "现在看不到的" });
  expect([...list.children].map((li) => li.textContent)).toEqual([
    "~/.hermes/skills/fold连同里面的 1 处这里现在是一个链接，指到别的地方。把原来的文件夹放回来就能继续清理；不要了就点「不再管理这一处」。不再管理这一处",
    "~/.hermes/skills/folded",
    "/mcp_servers/press · ~/.hermes/config.yaml不再管理这一处",
  ]);
  // Said once, next to its button, and not in the words for a terminal.
  expect(panel.textContent).not.toContain("还要你自己做");
  expect(panel.textContent).not.toMatch(/命令行|local\.|unmanage/);
  expect(panel.textContent).not.toMatch(/手改过|本机改了什么|已移除|删除/);
  expect(calls("local.reclaim_preview")).toHaveLength(0);

  const row = list.children[0] as HTMLElement;
  await click("不再管理这一处", row);
  await within(row).findByText(/Continuo 以后不写这一处/);
  within(row).getByRole("button", { name: "收起" });
  await click("不再管理这一处", row);
  await within(panel).findByText(/这一处以后不归 Continuo 管/);
  expect(calls("local.reclaim")[0].params).toEqual({
    target: "claude-code",
    path: `${HOME}/${folder}`,
    action: "unmanage",
    plan: "let-go",
  });
});

test("A removal the person undid leads to the records, where it can be followed again", async () => {
  sync = { held: ["claude-code:always:rules"] };
  status.left = [
    behind({ state: "waiting", waiting: ["hermes:always:rules"] }),
  ];
  await open();
  const row = await region_("hermes 留下的内容");
  expect(row.textContent).toContain("你撤销过这次移除");
  await click("去同步页", row);
  expect(openPage).toHaveBeenCalledWith("sync", undefined);
});

test("A removal that waits for the version of its agent says so and asks for no decision", async () => {
  sync = { held: ["hermes:always:rules"] };
  status.left = [
    behind({
      state: "waiting",
      waiting: ["hermes:always:rules"],
      stopped: {
        agent: "hermes",
        reason: "version_unsupported",
        what: "这台电脑上的 Hermes 是 9.9.9，Continuo 支持的是 >=0.22.5, <1.0",
        next: "把 Hermes 或 Continuo 更新到对得上的版本。",
      },
    }),
  ];
  await open();
  const row = await region_("hermes 留下的内容");
  expect(row.textContent).toContain("9.9.9");
  expect(row.textContent).toContain("现在还不能移除");
  expect(row.textContent).toContain("一共 1 项要移除，现在不用你决定");
  expect(row.textContent).not.toContain("等你决定");
  expect(
    within(row).queryByRole("button", { name: "去同步页决定" }),
  ).toBeNull();
});

test("Nothing is removed while it waits, belongs to a landing, cannot be judged or a revert is open", async () => {
  sync = { held: ["hermes:always:rules", "hermes:skills:fold"] };
  status.left = [
    behind({
      state: "waiting",
      waiting: ["hermes:always:rules", "hermes:skills:fold"],
    }),
    behind({
      target: "claude-code",
      agent: "claude-code",
      home: `${HOME}/old`,
      removable: true,
    }),
    behind({
      target: "codex",
      agent: "codex",
      home: `${HOME}/.codex`,
      error: { code: "blocked", message: "words" },
      regions: [region(".codex/AGENTS.md", "blocked")],
    }),
  ];
  await open();
  const waiting = await region_("hermes 留下的内容");
  expect(waiting.textContent).toContain("一共 2 项");
  await click("去同步页决定", waiting);
  expect(openPage).toHaveBeenCalledWith("sync", "waiting");
  const moved = await region_("claude-code 留下的内容");
  expect(moved.textContent).toContain("旧目录里能移除的会一起移除");
  const absent = await region_("codex 留下的内容");
  within(absent).getByRole("alert");
  expect(screen.queryByRole("button", { name: "移除这些内容" })).toBeNull();
  expect(calls("local.plan").map((c) => c.params.target)).not.toContain(
    "hermes",
  );

  cleanup();
  status.left = [behind({ removable: true })];
  status.takeover = {
    ...ACTIVE,
    revert_incomplete: {
      batch_id: "batch-1",
      reason: "x",
      paths: [],
      recorded_at: 1,
    },
  };
  await open();
  const panel = await region_(LEFT);
  expect(panel.textContent).toContain("上次整批退回没有做完");
  expect(within(panel).queryByRole("button")).toBeNull();
});

test("A takeover is confirmed as one plan, and the receipt says where the backup is", async () => {
  answers["local.takeover_preview"] = () =>
    ok({
      ready: true,
      blockers: [],
      plan: "t0",
      effects: [{ kind: "takeover", detail: "3" }],
      targets: [],
      resources: [
        {
          path: `${HOME}/.codex/AGENTS.md`,
          targets: ["codex"],
          before_sha256: "1",
          after_sha256: "2",
          legacy_blocks_replaced: [{ tool: "my-hub" }],
          imported_duplicates_removed: 1,
          imported_duplicates: [
            { note: "rules", text: "Tabs, not spaces.", places: 1 },
          ],
          diff: "@@ -1 +1 @@\n-old block\n+new block",
        },
      ],
      links: [
        {
          path: `${HOME}/.claude/skills/x`,
          original_target: "/old/x",
          new_target: "/new/x",
        },
      ],
      legacy_entries: [
        {
          id: "me",
          name: "me sync",
          kind: "manual",
          state: "manual_only",
          stop_instructions: "以后不要再运行它",
          note: "",
        },
      ],
      manual_steps: [],
      reload_required: ["work（claude-code）"],
      unverified_native_capabilities: [],
      backup_root: `${HOME}/.config/continuo/backups`,
    });
  answers["local.takeover"] = () => needs("local.takeover", "owner");
  confirmed = () =>
    ok({
      batch_id: "batch-1",
      backup_path: `${HOME}/.config/continuo/backups/t1`,
      written_paths: ["a", "b"],
      reload_required: [],
      manual_steps: [],
    });
  await open();
  await click("预览接管");
  const shown = (await region_("接管计划")).textContent!;
  for (const part of [
    "+new block",
    "会替换掉：my-hub 写的一段、1 处已经导入知识库的原文",
    "会删掉 1 处重复的原文",
    "1 处，笔记「rules」",
    "Tabs, not spaces.",
    "原来指向 /old/x，以后指向 /new/x",
    "先备份到 ~/.config/continuo/backups",
    "以后不要再运行它",
    "重新打开 work，让它读到新内容",
  ])
    expect(shown).toContain(part);
  await click(/^接管这/);
  const dialog = await screen.findByRole("dialog");
  expect(dialog.textContent).toContain("Touch ID");
  status.takeover = ACTIVE;
  await click("去确认", dialog);
  await screen.findByText("接管完成，写了 2 个文件");
  expect(text()).toContain("~/.config/continuo/backups/t1");
  expect(calls("local.takeover")[0].params).toEqual({ plan: "t0" });
  await screen.findByRole("button", { name: "预览整批退回" });
});

test("An agent that does not work can be left out this time, and put back in", async () => {
  const detail = "按你的选择这次先跳过 Codex";
  answers["local.takeover_preview"] = ({ skip }) =>
    ok({
      ready: !!skip,
      blockers: skip
        ? []
        : [
            {
              kind: "adapter_read_only",
              target: "codex",
              detail: "认不出 Codex 的版本",
              may_skip: "codex",
            },
            { kind: "x", detail: "别的原因" },
          ],
      skipped: skip
        ? [{ agent: "codex", targets: ["codex"], detail, chosen: true }]
        : [],
      plan: skip ? "t2" : "",
      effects: [],
      targets: [],
      resources: [
        {
          path: `${HOME}/.claude/CLAUDE.md`,
          targets: ["claude-code"],
          before_sha256: "1",
          after_sha256: "2",
          legacy_blocks_replaced: [],
          imported_duplicates_removed: 0,
        },
      ],
      links: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  answers["local.takeover"] = () => needs("local.takeover", "owner");
  await open();
  await click("预览接管");
  expect((await region_("接管计划")).textContent).toContain(
    "它的文件一个字不动",
  );
  expect(screen.getAllByRole("button", { name: /^这次先跳过/ })).toHaveLength(
    1,
  );
  await click("这次先跳过 Codex");
  await screen.findByRole("button", { name: /^接管这/ });
  expect((await region_("接管计划")).textContent).toContain(detail);
  await click("不跳过 Codex");
  await click("这次先跳过 Codex");
  await click(/^接管这/);
  await screen.findByRole("dialog");
  expect(calls("local.takeover")[0].params).toEqual({
    plan: "t2",
    skip: ["codex"],
  });
  expect(calls("local.takeover_preview").map((c) => c.params)).toEqual([
    {},
    { skip: ["codex"] },
    {},
    { skip: ["codex"] },
  ]);
});

// What an older tool left: links the service asks about, `more` are blockers of another kind.
const SKILLS = [".claude/skills", ".codex/skills"].flatMap((folder) =>
  Array.from({ length: 20 }, (_, n) => `${HOME}/${folder}/paper-${n}`),
);
let leadsTo: (path: string) => string;
const linked = (paths: string[], more: object[] = []) => {
  leadsTo = (path) => `/old/hub/${path.split("/").at(-1)}`;
  answers["local.takeover_preview"] = ({ replace_links }) => {
    const chosen = (replace_links as string[] | undefined) ?? [];
    const left = paths.filter((path) => !chosen.includes(path));
    const link = (path: string) => ({
      path,
      targets: ["codex"],
      original_target: leadsTo(path),
    });
    const gone = paths.filter((path) => chosen.includes(path)).map(link);
    const ready = !left.length && !more.length;
    return ok({
      ready,
      blockers: [
        ...left.map((path, n) => ({
          kind: "unverified_link",
          path,
          link: leadsTo(path),
          behind: n ? "unread" : "different",
          detail: "a long sentence of the service",
        })),
        ...more,
      ],
      plan: ready ? `without-${chosen.length}` : "",
      effects: chosen.map((path) => ({
        kind: "deletion",
        path,
        detail: "删除 agent 的文件",
      })),
      targets: [],
      resources: ready
        ? chosen.map((path) => ({
            path,
            targets: ["codex"],
            before_sha256: "1",
            after_sha256: "2",
            legacy_blocks_replaced: [],
            imported_duplicates_removed: 0,
          }))
        : [],
      links: ready ? gone : [],
      replaced_links: gone,
      kept_links: [link(`${HOME}/.codex/skills/my-own`)],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  };
};
const previews = () => calls("local.takeover_preview").map((c) => c.params);
const box = (name: string) =>
  screen.getByRole<HTMLInputElement>("checkbox", { name });

test("Dozens of old links are chosen one by one or all at once, and go with the takeover", async () => {
  linked(SKILLS);
  answers["local.takeover"] = () => needs("local.takeover", "owner");
  confirmed = () => no("plan_changed");
  await open();
  await click("预览接管");
  const list = await region_("旧链接");
  expect(list.textContent).toContain("有 40 个旧链接要你决定");
  expect(list.textContent).toContain("它指向的文件夹和文件不动");
  // Where each one is and leads to, and not the service's long sentence.
  const claude = within(list).getByRole("group", { name: /\.claude\/skills/ });
  expect(claude.textContent).toContain("~/.claude/skills 里的 20 个");
  expect(claude.textContent).toContain("paper-0指向 /old/hub/paper-0内容不同");
  expect(claude.textContent).toContain("paper-1指向 /old/hub/paper-1没核对过");
  expect(text()).not.toContain("a long sentence");
  expect(text()).not.toContain("还不能接管，先解决");
  expect(text()).toContain("1 个旧链接名字不同，会留着");
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
  expect(previews()).toEqual([{}]);

  // Several in a row are one new preview, and the list never leaves.
  for (const n of [3, 5])
    fireEvent.click(
      within(claude).getByRole("checkbox", { name: `paper-${n}` }),
    );
  expect(list.textContent).toContain("已选 2 个，还有 38 个没决定");
  await waitFor(() => expect(previews()).toHaveLength(2));
  expect(previews()[1]).toEqual({ replace_links: [SKILLS[3], SKILLS[5]] });
  await click("全选");
  expect(list.isConnected).toBe(true);
  // Nothing can be confirmed for a choice the service has not answered yet.
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
  await click(/^接管这/);
  const all = [...SKILLS].sort();
  expect(previews().at(-1)).toEqual({ replace_links: all });
  expect(text()).toContain("会移走你选的 40 个旧链接，用库里的");
  expect(text()).not.toContain("删除 agent 的文件");
  expect(text()).not.toContain("没有需要特别留意的影响");
  await click("去确认", await screen.findByRole("dialog"));
  expect(calls("local.takeover")[0].params).toEqual({
    replace_links: all,
    plan: "without-40",
  });
  // The links changed before it was confirmed: previewed again, with the same choice.
  await click(/知道了|关闭/);
  await waitFor(() => expect(previews()).toHaveLength(4));
  expect(previews().at(-1)).toEqual({ replace_links: all });

  await click("全不选");
  await waitFor(() => expect(previews().at(-1)).toEqual({}));
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull(),
  );
});

test("A chosen link that leads elsewhere by now is asked about again; other blockers stay apart", async () => {
  const [one, two] = SKILLS;
  linked(
    [one, two],
    [{ kind: "hand_edit", path: `${HOME}/x`, detail: "改过，先处理" }],
  );
  await open();
  await click("预览接管");
  await region_("旧链接");
  expect((await region_("接管计划")).textContent).toContain(
    "还不能接管，先解决这 1 处",
  );
  await click("全选");
  await waitFor(() => expect(previews()).toHaveLength(2));
  // All links decided, and still not ready.
  await screen.findByText("还不能接管，先解决这 1 处");
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
  const before = leadsTo;
  leadsTo = (path) => (path === one ? "/elsewhere" : before(path));
  await click("重新核对");
  await waitFor(() => expect(box("paper-0").checked).toBe(false));
  expect(box("paper-1").checked).toBe(true);
  await waitFor(() =>
    expect(previews().at(-1)).toEqual({ replace_links: [two] }),
  );
});

test("A machine that was taken over can be taken over once more, for a later import", async () => {
  status.takeover = ACTIVE;
  answers["local.takeover_preview"] = () =>
    ok({
      ready: false,
      blockers: [{ kind: "x", detail: "先停在这里" }],
      plan: "",
      effects: [],
      targets: [],
      resources: [],
      links: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  await open();
  await screen.findByRole("button", { name: "预览整批退回" });
  expect(calls("local.takeover_preview")).toEqual([]);
  await click("再接管一次");
  expect((await region_("接管计划")).textContent).toContain("先停在这里");
  expect(text()).toContain("先退最近一次，再退上一次");
  await click("收起接管计划");
  expect(screen.queryByRole("region", { name: "接管计划" })).toBeNull();

  // Everything is written: a link that leads there already is not said to change.
  const same = answers["local.takeover_preview"];
  const link = `${HOME}/library/skills/x`;
  const linked = (original_target?: string) => () => {
    const { data, ...rest } = same({});
    return {
      ...rest,
      data: {
        ...(data as object),
        ready: true,
        blockers: [],
        plan: "t1",
        links: [
          {
            path: `${HOME}/.claude/skills/x`,
            original_target: link,
            new_target: link,
          },
          ...(original_target
            ? [
                {
                  path: `${HOME}/.claude/skills/y`,
                  original_target,
                  new_target: link,
                },
              ]
            : []),
        ],
      },
    };
  };
  const settled = linked()();
  const skipped = [
    {
      agent: "hermes",
      targets: ["hermes"],
      detail: "没找到 Hermes，这次跳过；它在这台电脑上能用以后，再接管一次",
    },
  ];
  Object.assign(settled.data, { skipped });
  answers["local.takeover_preview"] = () => settled;
  await click("再接管一次");
  await screen.findByText("没有要换的，agent 的文件已经和知识库一致。");
  const left = screen.getByRole("list", { name: "跳过的 agent" });
  expect(left.textContent).toContain("再接管一次");
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
  await click("收起接管计划");
  answers["local.takeover_preview"] = linked("/old/y");
  await click("再接管一次");
  expect((await region_("接管计划")).textContent).toContain("1 个链接会改指向");
  await screen.findByRole("button", { name: /^接管这/ });
});

test("What was given back says so, and is applied or taken over again from there", async () => {
  const GIVEN = { target: "claude-code", batch_id: "batch-1", at: 1 };
  status.targets = [
    { target: "claude-code", agent: "claude-code", regions: [] },
  ];
  status.takeover = { alerts: [], active: null, given_back: [GIVEN] };
  answers["local.plan"] = () => no("blocked");
  answers["local.takeover_preview"] = () => no("internal_error");
  await open();
  const detail = await region_("Claude Code");
  await within(detail).findByText(/你退回了这里的接管/);
  await within(detail).findByRole("button", { name: "重新预览" });
  expect((await region_("接管")).textContent).toContain("已退回");
  expect(calls("local.takeover_preview")).toEqual([]);
  await click("重新接管", detail);
  await waitFor(() => expect(calls("local.takeover_preview")).toHaveLength(1));

  // The files are the same already: it is still offered, or nothing would end the pause.
  answers["local.plan"] = () => ok(plan([]));
  answers["local.apply"] = () => needs("local.apply");
  confirmed = () => ok({ receipt: null, writes: 0, files: [] });
  await click("刷新");
  await click("重新应用到这个 agent", detail);
  status.takeover = { alerts: [], active: null, given_back: [] };
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText("本来就一致，没有写任何文件");
  await waitFor(() => expect(text()).not.toContain("已退回"));
});

test("An abandoned landing opens takeover directly and never offers an ordinary apply", async () => {
  const reason = "这个落点已放弃过，要重新接管才会继续写。";
  sync = {
    last_error: {
      at: 1,
      code: "blocked",
      message: "没有更新",
      landings: [
        {
          target: "claude-code",
          agent: "claude-code",
          path: "~/.claude",
          reason,
        },
      ],
    },
  };
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [],
      abandoned: reason,
    },
  ];
  answers["local.takeover_preview"] = () => no("internal_error");
  await open();
  const detail = await region_("Claude Code");
  await within(detail).findByText(reason);
  expect(calls("local.plan")).toHaveLength(0);
  expect(calls("local.takeover_preview")).toHaveLength(0);
  await click("重新接管", detail);
  await waitFor(() => expect(calls("local.takeover_preview")).toHaveLength(1));
  expect(calls("local.apply")).toHaveLength(0);
});

test("A landing that waits for a takeover is taken over also where no file changes", async () => {
  const row = { target: "claude-code", agent: "claude-code", regions: [] };
  const abandoned = "这个落点已放弃过，要重新接管才会继续写。";
  status.targets = [{ ...row, abandoned }];
  status.takeover = ACTIVE;
  const file = {
    path: `${HOME}/.claude/CLAUDE.md`,
    targets: ["claude-code"],
    before_sha256: "a",
    after_sha256: "a",
    legacy_blocks_replaced: [],
    imported_duplicates_removed: 0,
  };
  const target = {
    id: "claude-code",
    agent: "claude-code",
    home: `${HOME}/.claude`,
    always_notes: [],
    on_demand_notes: [],
    skills: [],
    vendor_skills: [],
    mcp: [],
    degradations: [],
  };
  const same = (targets: object[]) => () =>
    ok({
      ready: true,
      blockers: [],
      plan: "t1",
      effects: [],
      targets,
      resources: [file],
      links: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  answers["local.takeover_preview"] = same([target]);
  answers["local.takeover"] = () => needs("local.takeover");
  confirmed = () =>
    ok({
      batch_id: "batch-2",
      backup_path: `${HOME}/.config/continuo/backups/t2`,
      written_paths: [],
      reload_required: [],
      manual_steps: [],
      unverified_native_capabilities: [],
    });
  await open();
  await click("重新接管", await region_("Claude Code"));
  await screen.findByText(/的文件不用改，只是重新开始由 Continuo 管。$/);
  expect(text()).not.toContain("没有要换的");
  await click("接管这 1 个");
  status.targets = [row];
  status.takeover = {
    ...ACTIVE,
    active: { ...ACTIVE.active, batch_id: "batch-2" },
  };
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/^接管完成/);
  expect(calls("local.takeover")[0].params).toEqual({ plan: "t1" });

  // In force, and nothing to change: there is nothing to do, as before.
  await click("再接管一次");
  await screen.findByText("没有要换的，agent 的文件已经和知识库一致。");
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
  await click("收起接管计划");

  // Nor does this takeover help a landing it leaves out.
  status.targets = [{ ...row, abandoned }];
  answers["local.takeover_preview"] = same([{ ...target, id: "codex" }]);
  await click("刷新");
  await click("再接管一次");
  await screen.findByText("没有要换的，agent 的文件已经和知识库一致。");
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
});

test("Reverting asks about each changed file: it stays, or goes back, only when chosen", async () => {
  const changed = [
    `${HOME}/.claude/CLAUDE.md`,
    `${HOME}/.hermes/SOUL.md`,
    `${HOME}/.hermes/skills`,
  ];
  const [claude, soul, folder] = changed;
  status.takeover = ACTIVE;
  const link = `${HOME}/.claude/skills/x`;
  answers["local.takeover_revert_preview"] = ({ keep, restore }) => {
    const plan = revert(changed, keep as string[], restore as string[]);
    const restore_paths = [...plan.restore_paths, link];
    return ok({
      ...plan,
      restore_paths,
      restorable: [claude, soul],
      taken_back: [`${HOME}/.codex/config.toml`],
      read_along: [
        `${HOME}/.claude/settings.json 退回以后，Codex 读到的也跟着变：它读的 ${HOME}/.codex/AGENTS.md 经链接指到这里`,
      ],
      fixed_links: [link],
    });
  };
  answers["local.takeover_revert"] = () => needs("local.takeover_revert");
  confirmed = () =>
    ok({
      restored_paths: ["x"],
      kept_paths: [claude, folder],
      replaced: [{ path: soul, backup: `${HOME}/.config/backup-1.json` }],
      legacy_restored: true,
      backup_preserved: `${HOME}/.config/continuo/backups/t1`,
    });
  await open();
  await click("预览整批退回");
  const preview = await region_("整批退回预览");
  await within(preview).findByText("~/.claude/CLAUDE.md");
  const of = (name: RegExp) =>
    within(within(preview).getByRole("group", { name }));
  const chosen = () =>
    (within(preview).getAllByRole("radio") as HTMLInputElement[])
      .filter((radio) => radio.checked)
      .map((radio) => radio.name);
  expect(chosen()).toEqual([]);
  expect(preview.textContent).toContain("留现在的，以后不归 Continuo 管");
  // Said before anything is touched: what the stopped attempt wrote goes back first.
  within(preview).getByRole("heading", {
    name: "上次写到一半停了，要先恢复这些文件",
  });
  expect(preview.textContent).toContain("~/.codex/config.toml");
  // Nothing is written for Codex, and it reads the file all the same.
  expect(preview.textContent).toContain("Codex 读到的也跟着变");
  // A folder is never swapped for a file: it can only stay.
  expect(of(/skills/).getAllByRole("radio")).toHaveLength(1);
  // Only what Continuo stopped is started again; the rest was never stopped.
  expect(preview.textContent).toContain("会重新启用：定时同步");
  expect(preview.textContent).toContain("me sync 要你自己运行");
  // A link that will point at a fixed copy is not also listed as put back.
  within(preview).getByRole("heading", {
    name: "会改为指向一份固定副本的链接",
  });
  expect(preview.textContent!.split(".claude/skills/x")).toHaveLength(2);
  const go = () => screen.queryByRole("button", { name: "整批退回接管前" });
  expect(go()).toBeNull();

  fireEvent.click(of(/CLAUDE/).getByRole("radio", { name: "留现在的" }));
  await waitFor(() =>
    expect(calls("local.takeover_revert_preview").at(-1)!.params.keep).toEqual([
      claude,
    ]),
  );
  // Choosing one does not choose the others, and the chosen one stays in the list.
  expect(chosen()).toEqual([`fate ${claude}`]);
  expect(go()).toBeNull();
  fireEvent.click(of(/SOUL/).getByRole("radio", { name: "换回接管前的" }));
  fireEvent.click(of(/skills/).getByRole("radio"));
  await click("整批退回接管前");
  const dialog = await screen.findByRole("dialog");
  // The service keeps the record of the batch, but none is in force any more.
  status.takeover = { ...ACTIVE, active: null };
  await click("去确认", dialog);
  await screen.findByText(/已整批退回/);
  await screen.findByRole("button", { name: "预览接管" });
  expect(text()).not.toContain("已接管");
  expect(calls("local.takeover_revert")[0].params).toEqual({
    batch: "batch-1",
    keep: [claude, folder],
    restore: [soul],
    plan: "with-2-1",
  });
  expect(text()).toContain("换掉的内容在 ~/.config/backup-1.json");
});

test("A fixed copy somebody edited is said, and a revert asks which content to keep", async () => {
  const link = `${HOME}/.claude/skills/x`;
  const file = `${HOME}/.config/continuo/held/link-1/SKILL.md`;
  const edited = { link, copy: `${HOME}/.config/continuo/held/link-1` };
  status.takeover = {
    ...ACTIVE,
    edited_copies: [{ ...edited, files: [file] }],
  };
  answers["local.takeover_revert_preview"] = ({ copies }) => {
    const choice = (copies as Record<string, string> | undefined)?.[link];
    return ok({
      ...revert([]),
      ready: !!choice,
      plan: `with-${choice}`,
      edited_copies: [{ ...edited, files: [file], choice }],
    });
  };
  answers["local.takeover_revert"] = () => needs("local.takeover_revert");
  confirmed = () =>
    ok({
      restored_paths: ["x"],
      kept_paths: [],
      legacy_restored: true,
      backup_preserved: `${HOME}/.config/continuo/backups/t1`,
    });
  await open();
  const said = await screen.findByRole("group", { name: "被改过的固定副本" });
  expect(said.textContent).toContain("改动没有进知识库");
  expect(said.textContent).toContain("link-1/SKILL.md");
  await click("预览整批退回");
  const preview = await region_("整批退回预览");
  await within(preview).findByRole("radio", { name: "留着现在的内容" });
  // Neither is chosen for the person, and without a choice there is nothing to confirm.
  for (const radio of within(preview).getAllByRole("radio"))
    expect((radio as HTMLInputElement).checked).toBe(false);
  expect(preview.textContent).toContain("都处理好或者有了决定");
  expect(screen.queryByRole("button", { name: "整批退回接管前" })).toBeNull();
  await pick("radio", /换回原来的内容/);
  await click("整批退回接管前");
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已整批退回/);
  expect(calls("local.takeover_revert")[0].params).toEqual({
    batch: "batch-1",
    copies: { [link]: "original" },
    plan: "with-original",
  });
});

test("A takeover record that is gone is said at each landing and at the takeover", async () => {
  status.takeover = { ...ACTIVE, active: null, lost: true };
  await open();
  const takeover = await region_("接管");
  expect(takeover.textContent).toContain("接管记录不见了，先不写任何落点");
  expect(takeover.textContent).toContain("takeover/state.json");
  expect(text()).toContain("分不清这个落点你有没有退回过");
});

test("A write held back by a landing that shares the file leads to where that is settled", async () => {
  const one = (why: string) => ({
    target: "codex/home",
    path: "~/.claude/skills/x/SKILL.md",
    items: ["codex/home:skill:x"],
    why,
  });
  for (const [why, says, goes] of [
    ["waiting", "「x」有改动在等你决定", "去同步页决定"],
    ["kept", "「恢复跟随」", "去同步页"],
    ["behind", "还没跟上知识库", "去同步页"],
    ["layout", "布局给 codex/home 的内容和这里不一样", "去知识库"],
  ]) {
    answers["local.plan"] = () =>
      no("blocked", { beside: [one(why)], items: [one(why).items[0]] });
    await open();
    await screen.findByRole("button", { name: goes });
    expect(text()).toContain("别的落点也在用同一个文件");
    expect(text()).toContain(says);
    cleanup();
  }
});

test("A place that cannot be written is not called changed, and can stay as well", async () => {
  const [edited, linked] = [
    `${HOME}/.claude/CLAUDE.md`,
    `${HOME}/.hermes/SOUL.md`,
  ];
  status.takeover = ACTIVE;
  const why = "这个文件在别处还有一个硬链接，先把它解开";
  answers["local.takeover_revert_preview"] = ({ keep }) =>
    ok({
      ...revert([edited, linked], keep as string[]),
      unwritable: [{ path: linked, reason: why }].filter(
        ({ path }) => !(keep as string[] | undefined)?.includes(path),
      ),
    });
  answers["local.takeover_revert"] = () => needs("local.takeover_revert");
  confirmed = () =>
    ok({
      restored_paths: ["x"],
      kept_paths: [edited, linked],
      legacy_restored: true,
      backup_preserved: `${HOME}/.config/continuo/backups/t1`,
    });
  await open();
  await click("预览整批退回");
  const preview = await region_("整批退回预览");
  await within(preview).findByText(why);
  const group = (name: string) => within(preview).getByRole("group", { name });
  const stuck = () => group("这些位置现在写不了").textContent;
  const changed = () => group("接管以后，这些文件被别的程序改过").textContent;
  expect(stuck()).toContain("SOUL.md");
  expect(stuck()).not.toContain("不归 Continuo 管");
  expect(changed()).toContain("CLAUDE.md");
  expect(changed()).not.toContain("SOUL.md");
  await pick("checkbox", /SOUL/);
  await pick("radio", /留现在的/);
  // Chosen, it is still said for what it is.
  await screen.findByRole("button", { name: "整批退回接管前" });
  expect(stuck()).toContain(why);
  await click("整批退回接管前");
  status.takeover = { ...ACTIVE, active: null };
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已整批退回/);
  expect(text()).toMatch(
    /不归 Continuo 管：[^：]*CLAUDE\.md.*处理好以后可以重新接管：[^：]*SOUL\.md/,
  );
});

test("An unfinished revert says what happened and opens the way to finish it", async () => {
  const path = `${HOME}/.claude/CLAUDE.md`;
  status.takeover = {
    ...ACTIVE,
    active: null,
    revert_incomplete: {
      batch_id: "batch-1",
      reason: "changed",
      paths: [path],
      recorded_at: 1_790_000_000,
    },
  };
  let conflicts = [path];
  answers["local.takeover_revert_preview"] = ({ keep = [] }) =>
    (keep as string[]).every((path) => conflicts.includes(path))
      ? ok(revert(conflicts, keep as string[]))
      : no("invalid_params", { allowed: conflicts });
  await open();
  const takeover = await region_("接管");
  expect(takeover.textContent).toContain("退回没有做完");
  expect(takeover.textContent).toContain("逐个决定以后");
  // Everything else would only answer that this comes first, so it is said once.
  expect(text()).toContain("先在下面的「接管」里做完，再处理这里");
  for (const method of ["local.plan", "local.receipts"])
    expect(calls(method)).toHaveLength(0);
  await within(takeover).findAllByRole("radio");
  await pick("radio", /留现在的/);
  await screen.findByRole("button", { name: "整批退回接管前" });
  // Put back by hand after that choice: checked again, nothing is left to choose.
  conflicts = [];
  await click("重新核对", takeover);
  await waitFor(() => expect(screen.queryByRole("radio")).toBeNull());
  await screen.findByRole("button", { name: "整批退回接管前" });
});

test("A write that stopped halfway comes first and is settled around what others changed", async () => {
  // The landings are not listed meanwhile, only what stopped.
  const listed = answers["local.status"];
  answers["local.status"] = () =>
    no("journal_pending", {
      paths: ["~/.claude/CLAUDE.md"],
      interrupted: { method: "local.apply", changed: 1 },
    });
  const file = (name: string, state: string) => ({
    path: `${HOME}/.claude/${name}`,
    state,
  });
  const left = {
    method: "local.apply",
    complete: false,
    files: [
      file("CLAUDE.md", "written"),
      file("settings.json", "changed"),
      file("skills/x", "not_written"),
    ],
    moved: [],
    plan: "p1",
    effects: [],
  };
  answers["local.recover_preview"] = () => ok(left);
  answers["local.recover"] = () => needs("local.recover", "presence");
  confirmed = () => {
    answers["local.status"] = listed;
    return ok({
      method: "local.apply",
      finished: false,
      restored: [left.files[0].path],
      kept: [left.files[1].path],
    });
  };
  await open("中断的写入");
  const notice = await region_("中断的写入");
  const lists = within(notice).getAllByRole("list");
  expect(lists.map((l) => l.textContent)).toEqual([
    "~/.claude/CLAUDE.md",
    "~/.claude/settings.json",
    "~/.claude/skills/x",
  ]);
  // Everything else would only answer that this comes first.
  expect(text()).toContain("先在最上面把它处理好，再处理这里");
  expect(text()).toContain("没有读取");
  expect(screen.queryByRole("region", { name: "接管" })).toBeNull();
  for (const method of ["local.plan", "local.receipts"])
    expect(calls(method)).toHaveLength(0);
  await click("恢复其他的，留着改过的", notice);
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText("中断的写入收好了，恢复了 1 处");
  expect(calls("local.recover")[0].params).toEqual({ plan: "p1" });
  expect(text()).toContain("重新做一次原来那一步就好");
  await waitFor(() => expect(text()).not.toContain("先在最上面把它处理好"));
});

test("Why the library folder stays back is said here, and where to go for it", async () => {
  const next = "`items` 里有 2 个连接跑的是知识库文件夹里的同一份代码";
  const item = "claude-code:mcp:crane";
  status.held_back = { items: [item], next };
  await open();
  const said = await region_("知识库文件夹停在旧的一版");
  expect(said.textContent).toContain("有 2 个连接跑的是");
  expect(said.textContent).not.toContain("items");
  await click("去同步页", said);
  expect(openPage).toHaveBeenLastCalledWith("sync", "waiting", item);
});

test("A sync cut short is settled here though the layouts cannot be read, and says what is next", async () => {
  const listed = answers["local.status"];
  const file = { path: `${HOME}/.claude/CLAUDE.md`, state: "written" };
  answers["local.status"] = () =>
    no("journal_pending", {
      paths: ["~/.claude/CLAUDE.md"],
      interrupted: { method: "sync.run", changed: 0 },
    });
  // The library folder is still at the commit before.
  answers["layout.list"] = () =>
    no("blocked", { commit: "c1", reason: "behind" });
  answers["local.recover_preview"] = () =>
    ok({
      ...{ method: "sync.run", complete: false, files: [file] },
      ...{ moved: [], plan: "p1", effects: [] },
    });
  answers["local.recover"] = () => needs("local.recover", "presence");
  confirmed = () => {
    answers["local.status"] = listed;
    return ok({
      ...{ method: "sync.run", finished: false },
      ...{ restored: [file.path], kept: [] },
    });
  };
  await open("中断的写入");
  const notice = await region_("中断的写入");
  await click("恢复成写入以前", notice);
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText("中断的写入收好了，恢复了 1 处");
  await screen.findByText("上一次同步或导入还没有做完，没有做任何改动");
  expect(text()).toContain("点「立即同步」，会接着做完");
  expect(text()).not.toContain("这里才会列出各个落点");
});

test("A record that cannot be read is named here, instead of a sync that would not help", async () => {
  const file = "~/.config/continuo/state/takeover/state.json";
  sync = {
    damaged: {
      message: `这台电脑的接管记录读不了：${file}。它读得了以前，不会再往 agent 的文件里写新内容`,
      file,
      next: "从备份放回这个文件",
    },
  };
  answers["local.status"] = () => no("io_error");
  await open("读不了的记录");
  const said = await region_("读不了的记录");
  expect(said.textContent).toContain("接管记录读不了");
  expect(said.textContent).toContain("takeover/state.json");
  expect(said.textContent).toContain("从备份放回这个文件。");
  expect(text()).not.toContain("检查磁盘空间");
  // A sync cut short as well: the layouts cannot be read, and a sync is not what is next.
  cleanup();
  answers["layout.list"] = () =>
    no("blocked", { commit: "c1", reason: "behind" });
  await open("读不了的记录");
  await screen.findByText(/处理好上面这份记录/);
  expect(text()).not.toContain("点「立即同步」");
});

test("An old tool writing again is said once per file", async () => {
  const alert = {
    batch_id: "batch-1",
    path: `${HOME}/.codex/AGENTS.md`,
    targets: ["codex"],
    marker: "<!-- my-hub:identity:start -->",
    tool: "me sync",
    stop: "不要再运行 me sync，也不要点 my-hub 里的「同步」",
  };
  landings = [landing("codex")];
  status.targets = [
    {
      target: "codex",
      agent: "codex",
      regions: [region("AGENTS.md", "update")],
    },
  ];
  status.takeover = {
    ...ACTIVE,
    alerts: [
      alert,
      { ...alert, marker: "<!-- my-hub:identity:end -->" },
      { ...alert },
    ],
    paused_targets: ["codex"],
  };
  await open();
  const notice = await screen.findByRole("alert", { name: "旧工具写回" });
  const said = within(notice).getAllByRole("listitem");
  expect(said.map((row) => row.textContent)).toEqual([
    expect.stringMatching(/又出现了 my-hub:identity$/),
    "写它的是 me sync：不要再运行 me sync，也不要点 my-hub 里的「同步」。",
  ]);
  expect(notice.textContent).toContain("先不自动写：Codex。别的落点照常");
  expect(notice.textContent).toContain("先停掉写它的旧工具");
  // Nothing writes there by itself; the person still may.
  expect(screen.getByRole("button", { name: "写入到这个 agent" })).toBeTruthy();
});

const variable = (name: string, more: object = {}) => ({
  name,
  default: null,
  local: null,
  value: null,
  targets: ["claude-code"],
  mcp: [],
  ...more,
});
/** The answer for whatever is asked: each value as typed, and one landing it moves. */
const varsPreview =
  (more: object = {}) =>
  (params: Params) =>
    ok({
      plan: "v0",
      unchanged: false,
      effects: [{ kind: "layout_change", detail: "words of the service" }],
      vars: Object.entries(params.vars as Record<string, string | null>).map(
        ([name, local]) => ({
          name,
          default: null,
          before: { local: null, value: null },
          after: { local, value: local },
        }),
      ),
      targets: [
        {
          target: "claude-code",
          title: null,
          files: [file(".claude-new/CLAUDE.md", "@@ -0,0 +1 @@\n+new\n")],
        },
      ],
      unresolved: [],
      ...more,
    });
const type = (name: RegExp, value: string) =>
  act(async () =>
    fireEvent.change(screen.getByLabelText(name), { target: { value } }),
  );

test("A missing variable is filled in, previewed, confirmed, and nothing else moves yet", async () => {
  landings = [landing("claude-code", { state: "pending", missing: ["desk"] })];
  let list = [
    variable("desk"),
    variable("code", { default: "~/Code", value: `${HOME}/Code`, mcp: ["m"] }),
    variable("spare", { local: "x", value: "x", targets: [] }),
  ];
  answers["layout.vars"] = () => ok({ layout: "default", vars: list });
  answers["layout.preview_vars"] = varsPreview();
  answers["layout.set_vars"] = () => needs("layout.set_vars");
  await open();
  const panel = await region_("布局变量");
  expect(text()).toContain("请在下面的「布局变量」里填好");
  expect(panel.textContent).toContain("还没有值，用到它的落点写不了");
  expect(panel.textContent).toContain("现在是 ~/Code，用的是布局里的默认值");
  expect(panel.textContent).toContain("MCP 连接「m」");
  expect(panel.textContent).toContain("现在没有落点用到它。清空就没有值了。");
  const ask = within(panel).getByRole("button", { name: "预览影响" });
  expect((ask as HTMLButtonElement).disabled).toBe(true);

  await type(/^desk/, " ~/desk ");
  await type(/^spare/, "");
  await click("预览影响", panel);
  const preview = await region_("变量预览");
  await within(preview).findByText("改了以后");
  expect(calls("layout.preview_vars")[0].params).toEqual({
    vars: { desk: "~/desk", spare: null },
  });
  expect(preview.textContent).toContain("spare：没有值");
  expect(preview.textContent).toContain("~/.claude-new/CLAUDE.md");

  // Another value: what was previewed is no longer what would be set.
  await type(/^desk/, "~/other");
  expect(screen.queryByRole("button", { name: "设成这些值" })).toBeNull();
  await click("预览影响", panel);
  await click("设成这些值");
  await click("取消", await screen.findByRole("dialog"));
  expect(calls("layout.set_vars", "api_confirm")).toHaveLength(0);
  expect(screen.getByLabelText<HTMLInputElement>(/^desk/).value).toBe(
    "~/other",
  );

  confirmed = () => {
    list = [variable("desk", { local: "~/other", value: `${HOME}/other` })];
    return ok({
      written: true,
      apply: {
        held: [
          { base: "a", candidate: "b", new: false },
          { base: "a", candidate: "b", new: true },
        ],
        not_started: ["claude-code"],
      },
    });
  };
  await click("设成这些值");
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText("变量已设好，agent 的文件还没有动");
  expect(calls("layout.set_vars").at(-1)!.params).toEqual({
    vars: { desk: "~/other", spare: null },
    plan: "v0",
  });
  // Only what this change made wait.
  expect(text()).toContain("有 1 项等你决定");
  expect(text()).toContain("还没写过的落点请在上面看过差异，再写入");
  await screen.findByText("~/other");
  await click("去决定");
  expect(openPage).toHaveBeenCalledWith("sync", "waiting");
});

test("A landing that would stop is named; a value that cannot be used is refused", async () => {
  answers["layout.vars"] = () =>
    ok({ vars: [variable("desk", { local: "~/d", value: `${HOME}/d` })] });
  answers["layout.preview_vars"] = varsPreview({
    targets: [],
    unresolved: [
      {
        target: "claude-code",
        title: "Claude Code",
        code: "blocked",
        message: "words",
        details: { status: { missing: ["desk"] } },
        stops: true,
      },
      {
        target: "codex",
        title: "Codex",
        code: "not_found",
        message: "no configuration of this agent at that root",
      },
    ],
  });
  await open();
  const panel = await region_("布局变量");
  await type(/^desk/, "");
  await click("预览影响", panel);
  await within(panel).findByText(
    "Claude Code会停下，已有的文件先留着：缺变量「desk」",
  );
  expect(panel.textContent).toContain(
    "Codex现在写不了：那个位置没有这个 agent 的配置文件夹",
  );
  expect(panel.textContent).not.toContain("没有落点受影响");

  answers["layout.preview_vars"] = () =>
    no("blocked", { variable: "desk", reason: "credential" });
  await type(/^desk/, "looks-like-a-key");
  await click("预览影响", panel);
  await within(panel).findByRole("button", { name: "重新预览" });
  expect(screen.queryByRole("button", { name: "设成这些值" })).toBeNull();

  // Out of date in between: previewed again before it can be set.
  answers["layout.preview_vars"] = varsPreview();
  answers["layout.set_vars"] = () => no("plan_changed");
  await type(/^desk/, "~/e");
  await click("预览影响", panel);
  const before = calls("layout.preview_vars").length;
  await click("设成这些值");
  await click("重新预览", await screen.findByRole("alertdialog"));
  await waitFor(() =>
    expect(calls("layout.preview_vars").length).toBeGreaterThan(before),
  );
  expect(text()).not.toContain("变量已设好");
});

test("A layout without variables shows no panel for them", async () => {
  await open();
  expect(screen.queryByRole("region", { name: "布局变量" })).toBeNull();
});

test("What a file needs by hand first is said with the landing", async () => {
  const step = `${HOME}/config.yaml 的「mcp_servers」里有两条「press」，只留下一条`;
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [region("config.yaml", "blocked", { other_targets: ["codex"] })],
      manual_steps: [step],
    },
  ];
  await open();
  expect((await region_("要先手工改")).textContent).toContain(
    step.replace(HOME, "~"),
  );
  await screen.findByText(/先照上面写的手工改这个文件/);
  expect(text()).not.toContain("请到那个落点决定");
});

test("A landing that stands still says where and what helps, and asks for no decision", async () => {
  sync = {
    held: ["claude-code:skill:fold"],
    last_error: {
      at: 1,
      code: "blocked",
      message: "raw",
      landings: [
        {
          target: "claude-code",
          agent: "claude-code",
          path: "~/.claude/skills",
          reason: "这个目录现在不能写；改成可以写就能继续",
        },
      ],
    },
  };
  await open();
  await screen.findByText(
    /^上次同步没有更新这里。~\/\.claude\/skills：这个目录/,
  );
  expect(text()).toContain("停着，没有写");
  expect(text()).not.toMatch(/等你决定|去同步页/);
  expect(calls("local.plan")).toHaveLength(0);
});

test("A landing that shares the place of another one stands still with it", async () => {
  const place = {
    target: "elsewhere",
    agent: "codex",
    path: "~/.agents/skills",
    reason: "没有权限读这个目录；改好权限就能继续",
  };
  const item = "claude-code:skill:fold";
  sync = {
    held: [item, "claude-code:note:rules"],
    last_error: { at: 1, code: "blocked", message: "raw", landings: [place] },
  };
  const entry = { base: "a", candidate: "b", reasons: [] };
  answers["sync.held"] = () =>
    ok({
      held: [
        { ...entry, item, unreachable: place },
        { ...entry, item: "claude-code:note:rules" },
      ],
    });
  await open();
  await screen.findByText(
    /^上次同步没有更新这里。~\/\.agents\/skills：没有权限/,
  );
  // Only the other one is somebody's to decide.
  await screen.findByText("1 处改动在等你决定");
  expect(text()).toContain("停着，没有写");
});
