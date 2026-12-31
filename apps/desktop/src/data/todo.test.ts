import { expect, it } from "vitest";
import type { MachineStatus } from "../common/machine/types";
import type { Held, HeldList, SecretList, Status } from "../common/sync/model";
import { allowedIn, findTodo, todosOf, type Sources, type Todo } from "./todo";

const say = {
  entry: (_: string | null, id: string) => `「${id}」`,
  config: (target: string) => target,
};
const status = (more: object = {}) =>
  ({
    held: [],
    conflicts: [],
    external_changes: 0,
    ...more,
  }) as unknown as Status;
const todos = (sources: Partial<Sources>): Todo[] =>
  todosOf({ sync: status(), ...sources }, say);
const titles = (sources: Partial<Sources>) =>
  todos(sources).map((t) => t.title);

const held = (item: string, more: Partial<Held> = {}): Held => {
  const [target, slot, id] = item.split(":");
  return {
    item,
    key: { target, slot: slot as Held["key"]["slot"], id },
    base: "1",
    candidate: "2",
    class: "confirm",
    commits: [],
    since: 100,
    reasons: [{ reason: "effect", kind: "mcp_connection" }],
    effects: [{ kind: "mcp_connection", detail: "" }],
    changes: [],
    ...more,
  };
};
const list = (rows: Held[], more: Partial<HeldList> = {}): HeldList => ({
  held: rows,
  pins: [],
  records: [],
  ...more,
});
const place = (target: string, state: string, more: object = {}) => ({
  region: { target, path: "~/.a/RULES.md", locator: null },
  status: state,
  actions: ["reclaim"],
  other_targets: [],
  candidates: [],
  ...more,
});
const machine = (
  targets: Record<string, object[]>,
  more: object = {},
): MachineStatus =>
  ({
    targets: Object.entries(targets).map(([target, regions]) => ({
      target,
      agent: "a",
      regions,
    })),
    unavailable: [],
    ...more,
  }) as unknown as MachineStatus;

it("什么都没有就是没有", () => {
  expect(
    todos({ held: list([]), machine: machine({ a: [place("a", "clean")] }) }),
  ).toEqual([]);
});

it("同一处改动给几份配置，是一件；内容不一样的各是一件", () => {
  const found = todos({
    held: list([
      held("a:mcp:design"),
      held("b:mcp:design"),
      held("c:mcp:design", { candidate: "3" }),
    ]),
  });
  expect(found.map((t) => [t.id, t.from])).toEqual([
    ["change:mcp:design", "影响 a、b"],
    ["change:mcp:design:2", "影响 c"],
  ]);
  // 带着其中任何一项跳过来，都找得到它。
  expect(findTodo(found, "b:mcp:design")).toBe(found[0]);
});

it("同一处代码变了的几条一起决定，是一件", () => {
  const items = ["a:mcp:x", "a:skill:y"];
  const found = todos({
    held: list(
      items.map((i) =>
        held(i, { effects: [{ kind: "executable_content", detail: "" }] }),
      ),
      {
        code_changes: [
          {
            items: items.map((item) => ({ item })),
            together: [items],
            connections: ["x"],
            skills: ["y"],
            targets: ["a"],
            files: { total: 1, paths: ["skills/y/run.py"] },
          },
        ],
      },
    ),
  });
  expect(found).toHaveLength(1);
  expect(found[0].title).toBe("「x」 等 2 条里会运行的东西变了");
});

it("在等 agent 版本、等某个位置放行的，不用人决定，不算", () => {
  expect(
    titles({
      held: list([
        held("a:mcp:x", { reasons: [{ reason: "version_unsupported" }] }),
        held("b:mcp:x", {
          unreachable: { target: "b", agent: "b", path: "~/b", reason: "" },
        }),
      ]),
    }),
  ).toEqual([]);
});

it("说清楚是哪一种", () => {
  const one = (more: Partial<Held>) =>
    todos({ held: list([held("a:skill:x", more)]) })[0].title;
  expect(one({ candidate: null })).toBe("要拿掉 「x」");
  expect(one({ reasons: [{ reason: "own" }] })).toBe(
    "「x」 那里已经有 agent 自己的一份",
  );
  expect(
    one({ base: null, effects: [{ kind: "executable_content", detail: "" }] }),
  ).toBe("「x」 带着会运行的东西");
});

it("只是换了文件夹：说换位置，不说内容或连接变了", () => {
  const items = ["a:always:x", "a:mcp:y"];
  const reasons = [{ reason: "effect", kind: "layout_change" }];
  const title = (more: object = {}) =>
    todos({
      held: list(
        items.map((i) =>
          held(i, { candidate: "1", reasons, with: items, ...more }),
        ),
      ),
    })[0].title;
  expect(title()).toBe("「x」 等 2 条要换到新位置");
  // 内容也变了的，照内容说。
  expect(title({ candidate: "2" })).toBe("「x」 等 2 条的连接方式变了");
});

it("停在半路的还原和交接只算一件，是能接着做的那件", () => {
  const half = (method: string) =>
    todos({
      sync: status({ interrupted: { method, changed: 1 } }),
      machine: machine(
        {},
        {
          interrupted: { method, changed: 1 },
          takeover: {
            alerts: [],
            revert_incomplete: {
              ...{ batch_id: "1", reason: "", paths: ["~/.a/RULES.md"] },
              recorded_at: 1,
            },
          },
        },
      ),
    }).map((t) => [t.kind, t.title, t.from]);
  expect(half("local.takeover_revert")).toEqual([
    ["revert", "上次还原没有做完", "还剩 1 个文件"],
  ]);
  expect(half("local.takeover")).toEqual([
    ["revert", "上次交接没有做完", "还剩 1 个文件"],
  ]);
});

it("两份配置读同一个文件，被改过只算一件；没写过、退回了的不算", () => {
  const edited = { a: [place("a", "edited")], b: [place("b", "edited")] };
  expect(todos({ machine: machine(edited) })).toMatchObject([
    { title: "RULES.md 在外面被改过", from: "a、b", configs: ["a", "b"] },
  ]);
  const status = machine(edited);
  status.targets[0].not_started = true;
  status.targets[1].given_back = { batch_id: "1", at: 1 };
  expect(todos({ machine: status })).toEqual([]);
});

it("停着是因为文件被改过的，和那个文件是同一件事", () => {
  const found = titles({
    machine: machine({
      a: [place("a", "edited", { candidates: [{ id: "x", kind: "note" }] })],
    }),
    held: list([held("a:always:x", { reasons: [{ reason: "hand_edit" }] })]),
  });
  expect(found).toEqual(["RULES.md 在外面被改过"]);
});

it("要用密钥的合成一件，按连接数；停着等它的不另算", () => {
  const row = { target: "a", with: [], entry: "wiki", ids: ["t"], message: "" };
  const secrets = {
    first: [{ ...row, before: false }],
    again: [{ ...row, target: "b", new_value: false }],
    uses: [
      { id: "s", target: "a", entry: "search", status: "pending" },
      { id: "t", target: "a", entry: "wiki", status: "pending" },
      { id: "z", target: "a", entry: "ok", status: "granted" },
    ],
  } as unknown as SecretList;
  const found = todos({
    secrets,
    held: list([held("a:mcp:wiki", { reasons: [{ reason: "not_granted" }] })]),
  });
  expect(found).toMatchObject([
    { id: "keys", title: "2 条连接要用密钥", from: "a、b" },
  ]);
});

it("库和仓库不一样时服务对每条都答说不准：没允许过的还算一件，允许过的不冒出来", () => {
  const use = (target: string, entry: string, status: string) => ({
    ...{ id: "t", target, entry, status },
  });
  const sure = {
    uses: [use("a", "wiki", "granted"), use("a", "search", "pending")],
  } as unknown as SecretList;
  const allowed = allowedIn(sure)!;
  expect(allowed).toEqual(["a/wiki"]);
  const unsure = {
    sync_first: true,
    ...{ first: [], again: [], alone: [] },
    uses: [use("a", "wiki", "unknown"), use("a", "search", "unknown")],
  } as unknown as SecretList;
  // 这时候答的不算数，不能拿它盖掉上次记住的。
  expect(allowedIn(unsure)).toBeUndefined();
  expect(todos({ secrets: unsure, allowed })).toMatchObject([
    {
      ...{ id: "keys", title: "「search」 能不能用密钥还说不准" },
      from: "先同步一次才知道",
    },
  ]);
  expect(todos({ secrets: unsure, allowed: ["a/wiki", "a/search"] })).toEqual(
    [],
  );
  // 只差一把也不算允许过。
  expect(
    allowedIn({
      uses: [use("a", "wiki", "granted"), use("a", "wiki", "pending")],
    } as unknown as SecretList),
  ).toEqual([]);
  // 说得准的时候答「说不准」的，在那条连接的页上写，不在这里决定。
  expect(
    todos({ secrets: { uses: unsure.uses } as unknown as SecretList }),
  ).toEqual([]);
});

it("挡着别的事的排最前，其余按先来后到", () => {
  const found = todos({
    sync: status({
      interrupted: { method: "sync.run", changed: 3 },
      conflicts: ["notes/a", "notes/b"],
      summary: { offline: 9, entries: ["a:always:x"], at: 50 },
      external_changes: 2,
    }),
    machine: machine(
      {},
      {
        takeover: {
          alerts: [
            {
              batch_id: "1",
              path: "~/x",
              targets: ["a"],
              marker: "m",
              tool: "旧工具甲",
            },
            {
              batch_id: "1",
              path: "~/y",
              targets: ["b"],
              marker: "m",
              tool: "旧工具甲",
            },
          ],
        },
      },
    ),
    devices: {
      recipients: null,
      review: { generation: 2, recovery: null, devices: [] },
      paused: true,
      pending: [{ device: "travel-air", pairing_code: "1" }],
    },
    held: list([held("a:mcp:x")]),
  });
  expect(found.map((t) => t.kind)).toEqual([
    "cut",
    "old_tool",
    "conflict",
    "join",
    "roster",
    "outside",
    "offline",
    "change",
  ]);
  expect(found[1]).toMatchObject({
    title: "旧工具甲 又写回来了",
    configs: ["a", "b"],
  });
  expect(found[2].title).toBe("两台电脑都改了 2 处");
});

it("只改了一个技能脚本、两条连接只是跟着换：标题和种类用真的改了的那条，跟着换的放后面一行", () => {
  const items = [
    "claude-work:mcp:web-search",
    "claude-personal:mcp:web-search",
    "claude-work:mcp:code-review",
    "claude-work:skill:release-check",
    "codex/work:skill:release-check",
  ];
  const rows: Held[] = [
    held("claude-work:mcp:web-search", {
      base: "1",
      candidate: "1",
      loads: true,
      only_code: true,
      effects: [{ kind: "executable_content", detail: "" }],
    }),
    held("claude-personal:mcp:web-search", {
      base: "1",
      candidate: "1",
      loads: true,
      only_code: true,
      effects: [{ kind: "executable_content", detail: "" }],
    }),
    held("claude-work:mcp:code-review", {
      base: "1",
      candidate: "1",
      loads: true,
      only_code: true,
      effects: [{ kind: "executable_content", detail: "" }],
    }),
    held("claude-work:skill:release-check", {
      base: "1",
      candidate: "2",
      only_code: true,
      effects: [{ kind: "executable_content", detail: "" }],
      changes: [
        { path: "skills/release-check/scripts/check.sh", change: "modify" },
      ],
    }),
    held("codex/work:skill:release-check", {
      base: "1",
      candidate: "2",
      only_code: true,
      effects: [{ kind: "executable_content", detail: "" }],
      changes: [
        { path: "skills/release-check/scripts/check.sh", change: "modify" },
      ],
    }),
  ];
  const found = todos({
    held: list(rows, {
      code_changes: [
        {
          items: items.map((item) => ({ item })),
          together: [items.slice(0, 3)],
          connections: ["web-search", "code-review"],
          skills: ["release-check"],
          targets: ["claude-work", "claude-personal", "codex/work"],
          files: { total: 1, paths: ["skills/release-check/scripts/check.sh"] },
        },
      ],
    }),
  });
  expect(found).toHaveLength(1);
  expect(found[0]).toMatchObject({
    kind: "change",
    about: "program",
    title: "「release-check」 里会运行的东西变了",
  });
  expect(found[0].from).toContain("claude-work");
  expect(found[0].from).toContain("codex/work");
  expect(found[0].from).not.toContain("claude-personal");
  expect(found[0].kind === "change" && found[0].follow).toBe(
    "另有 2 条连接也从库里取代码，会一起换",
  );

  // 真实 sync.held 返回形状：不带 loads 字段、base/candidate 不同，且 changes 里带着技能脚本，
  // 只有「会从知识库目录加载代码」影响、没有 mcp/<id>.toml 改动。
  const realRows: Held[] = [
    held("claude-personal:mcp:web-search", {
      base: "a1",
      candidate: "b1",
      effects: [
        {
          kind: "executable_content",
          entry: "web-search",
          detail:
            "连接「web-search」会从知识库目录加载代码，从版本 70a9f9ef851d 到 32367fb971bc 有 1 个文件变了：skills/release-check/scripts/check-tags.sh",
        },
        {
          kind: "secret_destination",
          entry: "web-search",
          detail: "密钥会交给变过的代码",
        },
      ],
      changes: [
        {
          path: "skills/release-check/scripts/check-tags.sh",
          change: "modify",
        },
      ],
    }),
    held("claude-work:mcp:team-wiki", {
      base: "a2",
      candidate: "b2",
      effects: [
        {
          kind: "executable_content",
          entry: "team-wiki",
          detail:
            "连接「team-wiki」会从知识库目录加载代码，从版本 70a9f9ef851d 到 32367fb971bc 有 1 个文件变了：skills/release-check/scripts/check-tags.sh",
        },
      ],
      changes: [
        {
          path: "skills/release-check/scripts/check-tags.sh",
          change: "modify",
        },
      ],
    }),
    held("claude-work:skill:release-check", {
      base: "a3",
      candidate: "b3",
      effects: [
        {
          kind: "executable_content",
          detail: "技能「release-check」新增或改动了脚本",
        },
      ],
      changes: [
        {
          path: "skills/release-check/scripts/check-tags.sh",
          change: "modify",
        },
      ],
    }),
  ];
  const realFound = todos({
    held: list(realRows, {
      code_changes: [
        {
          items: realRows.map(({ item }) => ({ item })),
          together: [realRows.slice(0, 2).map((r) => r.item)],
          connections: ["web-search", "team-wiki"],
          skills: ["release-check"],
          targets: ["claude-personal", "claude-work"],
          files: {
            total: 1,
            paths: ["skills/release-check/scripts/check-tags.sh"],
          },
        },
      ],
    }),
  });
  expect(realFound).toHaveLength(1);
  expect(realFound[0]).toMatchObject({
    kind: "change",
    about: "program",
    title: "「release-check」 里会运行的东西变了",
    from: "影响 claude-work",
    follow: "另有 2 条连接也从库里取代码，会一起换",
  });
});
