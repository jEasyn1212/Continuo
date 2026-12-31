import { describe, expect, it } from "vitest";
import type { Row } from "../common/entry/types";
import { configsOf } from "./configs";
import {
  cellId,
  fieldsAfter,
  givenCells,
  givenText,
  gridOf,
  groupsOf,
  planSets,
  sketchOf,
  toggled,
  type Config,
  type Grid,
} from "./who";

const NAMES: Record<string, string> = { work: "工作", personal: "个人" };
const titleOf = (set: string) => NAMES[set] ?? set;
const agentOf = (agent: string) => agent.toUpperCase();
const config = (id: string, agent: string, set: string | null): Config => ({
  id,
  agent,
  set,
  use: "",
  name: id,
});
/** a 有工作、个人两份；b 有默认、工作、个人三份；c 只有一份。 */
const grid: Grid = gridOf(
  [
    config("a-w", "a", "work"),
    config("a-p", "a", "personal"),
    config("b", "b", null),
    config("b-w", "b", "work"),
    config("b-p", "b", "personal"),
    config("c", "c", null),
  ],
  "common",
  titleOf,
);
type Uses = Row["sets"];
const row = (...sets: Uses) => ({ sets });
const always = (id: string, only?: string[]): Uses[number] => ({
  id,
  use: "always",
  ...(only && { only }),
});
const cells = (...ids: string[]) => new Set(ids);
const all = cells("a:work", "a:personal", "b:", "b:work", "b:personal", "c:");
const plan = (from: { sets: Uses }, given: Set<string>, more: object = {}) =>
  planSets(grid, from, { given, use: "always", when: "", ...more });

it("放在共用的里面，就是给每一份；限了哪几家，就只有那几家", () => {
  expect(givenCells(grid, row(always("common")))).toEqual(all);
  expect(givenCells(grid, row(always("common", ["b"])))).toEqual(
    cells("b:", "b:work", "b:personal"),
  );
  expect(givenCells(grid, row(always("work", ["a"])))).toEqual(cells("a:work"));
  expect(givenCells(grid, row({ id: "common", use: "manual" }))).toEqual(
    cells(),
  );
});

it("「默认」只能跟着这一家的全部一起给：勾上带上别的，去掉别的就去掉它", () => {
  expect(toggled(grid, cells(), ["b:"])).toEqual(
    cells("b:", "b:work", "b:personal"),
  );
  expect(toggled(grid, all, ["b:work"])).toEqual(
    cells("a:work", "a:personal", "b:personal", "c:"),
  );
  // 一整行都勾着时，再点就是都去掉。
  expect(toggled(grid, all, ["a:work", "a:personal"])).toEqual(
    cells("b:", "b:work", "b:personal", "c:"),
  );
});

it("没改就不写", () => {
  expect(plan(row(always("common")), all)).toEqual([]);
  expect(plan(row(always("work", ["a"])), cells("a:work"))).toEqual([]);
  expect(plan(row(), cells())).toEqual([]);
});

it("给全部时放共用的，不限哪几家：以后新接的也有", () => {
  expect(plan(row(), all)).toEqual([
    { set: "common", place: { use: "always", when: "", only: null } },
  ]);
});

it("只去掉一家时，只改共用的那一份", () => {
  const given = cells("b:", "b:work", "b:personal", "c:");
  expect(plan(row(always("common")), given)).toEqual([
    { set: "common", place: { use: "always", when: "", only: ["b", "c"] } },
  ]);
});

it("去掉一家里的一种用途，要拆成两份来写", () => {
  // a 只剩工作：共用的里去掉 a，工作的里给 a。
  const given = cells("a:work", "b:", "b:work", "b:personal", "c:");
  expect(plan(row(always("common")), given)).toEqual([
    // 先给后拿：反过来的话，中间那一刻 a 的工作配置会少读到它。
    { set: "work", place: { use: "always", when: "", only: ["a"] } },
    { set: "common", place: { use: "always", when: "", only: ["b", "c"] } },
  ]);
});

it("「自己复制着用」的，没给谁就不动它；给了就换成要给的读法", () => {
  const from = row({ id: "common", use: "manual" });
  expect(plan(from, cells())).toEqual([]);
  expect(plan(from, all)).toEqual([
    { set: "common", place: { use: "always", when: "", only: null } },
  ]);
});

it("能少改一份就少改一份：两种用途都给了又不带默认的，不动共用的", () => {
  const from = row(always("work"), always("personal", ["b"]));
  expect(
    plan(from, cells("a:work", "a:personal", "b:work", "b:personal")),
  ).toEqual([
    { set: "personal", place: { use: "always", when: "", only: null } },
  ]);
});

it("换成按需读，每一份都要一起换", () => {
  const from = row(always("work"), always("personal"));
  const given = cells("a:work", "a:personal", "b:work", "b:personal");
  expect(
    plan(from, given, { use: "on_demand", when: "写周报时" }).map((c) => [
      c.set,
      c.place!.use,
      c.place!.when,
    ]),
  ).toEqual([
    ["work", "on_demand", "写周报时"],
    ["personal", "on_demand", "写周报时"],
  ]);
});

it("这台电脑没有的 agent、没用到的组合，都不替人改", () => {
  const from = row(always("work", ["a", "elsewhere"]));
  // 有这种用途的都给了，就不再限哪几家。
  expect(plan(from, cells("a:work", "b:work"))).toEqual([
    { set: "work", place: { use: "always", when: "", only: null } },
  ]);
  // 从这台电脑的全部配置里拿掉，别处的那一家还留着。
  expect(plan(from, cells())).toEqual([
    { set: "work", place: { use: "always", when: "", only: ["elsewhere"] } },
  ]);
  expect(plan(row(always("travel")), cells())).toEqual([]);
  expect(
    plan(row(always("travel")), cells(), { others: new Set<string>() }),
  ).toEqual([{ set: "travel", place: null }]);
});

it("写回组合时只动这一条", () => {
  const set = {
    title: "工作",
    always: ["x", "y"],
    only: { notes: { x: ["a"], y: ["b"] } },
  };
  expect(
    fieldsAfter(set, "note", "y", {
      set: "work",
      place: { use: "on_demand", when: "写周报时", only: ["a", "b"] },
    }),
  ).toEqual({
    title: "工作",
    always: ["x"],
    on_demand: [{ note: "y", when: "写周报时" }],
    only: { notes: { x: ["a"], y: ["a", "b"] } },
  });
  expect(
    fieldsAfter(set, "note", "x", { set: "work", place: null }),
  ).toMatchObject({
    always: ["y"],
  });
});

it("一句话说清楚给了谁", () => {
  const text = (...ids: string[]) => givenText(grid, cells(...ids), agentOf);
  expect(text()).toBe("没给 agent");
  expect(givenText(grid, all, agentOf)).toBe("给全部 6 份配置");
  expect(text("a:work", "b:work")).toBe("给工作的 A、B");
  expect(text("a:work", "a:personal")).toBe("给 A");
  expect(text("c:", "a:work")).toBe("给 C、A（工作）");
});

it("一处落点是一份配置，名字里带用途", () => {
  const status = { state: "ready" as const };
  const landings = [
    {
      id: "cw",
      agent: "claude-code",
      role: { kind: "whole" as const },
      status,
    },
    {
      id: "cw2",
      agent: "claude-code",
      role: { kind: "whole" as const },
      status,
    },
    {
      id: "codex",
      agent: "codex",
      role: { kind: "profile_root" as const },
      status,
    },
    {
      id: "codex/work",
      agent: "codex",
      role: {
        kind: "profile_increment" as const,
        profile: "work",
        root: "codex",
      },
      status,
    },
    { id: "h", agent: "hermes", role: { kind: "whole" as const }, status },
  ];
  const written = [
    { id: "cw", set: "work" },
    { id: "cw2", set: "personal" },
    { id: "codex", native_profiles: { work: "work" } },
    { id: "h" },
  ];
  const name = (personas: Map<string, string | null>) =>
    configsOf(landings, personas, written, titleOf, agentOf).map((c) => c.name);
  // 本机服务还没说时，照布局里写的。
  expect(name(new Map())).toEqual([
    "CLAUDE-CODE · 工作",
    "CLAUDE-CODE · 个人",
    "CODEX · 默认",
    "CODEX · 工作",
    "HERMES",
  ]);
  // 这台电脑另外指定过的，以本机服务说的为准；重名的带上编号。
  expect(name(new Map([["cw2", "work"]])).slice(0, 2)).toEqual([
    "CLAUDE-CODE · 工作（cw）",
    "CLAUDE-CODE · 工作（cw2）",
  ]);
  expect(cellId("a", null)).toBe("a:");
});

describe("列表怎么分组", () => {
  const rows = [
    { ...row(always("common")), id: "a" },
    { ...row(always("common", ["b"])), id: "b" },
    { ...row(always("work")), id: "c" },
    { ...row(always("work"), always("personal")), id: "d" },
    { ...row(always("personal", ["a"])), id: "e" },
    { ...row({ id: "common", use: "manual" }), id: "f" },
    { ...row(always("trip")), id: "g" },
    { ...row(), id: "h", required_by: ["x"] },
  ];
  const named = (one: Grid | null) =>
    groupsOf(one, rows).map((g) => [g.title, g.rows.map((r) => r.id).join("")]);
  const groups = [
    ["工作和个人都用", "abd"],
    ["只在工作用", "c"],
    ["只在个人用", "e"],
    ["跟着别的技能装", "h"],
    ["只在别的电脑用", "g"],
    ["没给 agent", "f"],
  ];

  it("都用的在前，没给的在后", () => {
    expect(named(grid)).toEqual(groups);
  });
  it("还没读到配置时照上次的样子分，分出来一样", () => {
    const sets = ["common", "personal", "work", "trip"].map((id) => ({
      ...{ id, common: id === "common" },
    }));
    const seen = grid.cells.map(({ agent, set }) => ({ agent, set }));
    const outline = sketchOf(sets, titleOf, seen);
    expect(named(outline!)).toEqual(groups);
    expect(outline!.agents).toEqual(grid.agents);
    // 没有上次，或者那时的组合不在了：说还不知道，不猜。
    expect(sketchOf(sets, titleOf, [])).toBeUndefined();
    expect(sketchOf(sets.slice(0, 2), titleOf, seen)).toBeUndefined();
    // 没有共用的那一份，本来就分不了。
    expect(sketchOf(sets.slice(1), titleOf, seen)).toBeNull();
  });
  it("这台电脑没选用哪一套时不分", () => {
    expect(named(null)).toEqual([["全部", "abcdefgh"]]);
  });
});
