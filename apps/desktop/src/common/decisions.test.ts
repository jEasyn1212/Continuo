import { expect, test } from "vitest";
import {
  changesOf,
  decisions,
  separable,
  together,
  type CodeChange,
  within,
} from "./decisions";
import { byWaiting, countsOf } from "./stopped";

const change = (...items: string[]): CodeChange => ({
  items: items.map((item) => ({ item })),
  together: [],
  connections: [],
  skills: [],
  targets: [],
  files: { total: 0, paths: [] },
});
const rows = (...items: string[]) => items.map((item) => ({ item }));

test("What one change of code stopped is one decision, anything else one each", () => {
  const held = rows("a", "b", "c", "d");
  expect(decisions(held)).toBe(4);
  expect(decisions(held, null)).toBe(4);
  expect(decisions(held, [change("a", "c")])).toBe(3);
  expect(together(held, [change("a", "c")])).toEqual([
    ["a", "c"],
    ["b"],
    ["d"],
  ]);
  expect(decisions(held, [change("a", "b"), change("c", "d")])).toBe(2);
  expect(decisions([], [change("a")])).toBe(0);
});

test("What is accepted together is one decision, also through a third entry", () => {
  const held = [
    { item: "a", with: ["b"] },
    { item: "b", with: ["a"] },
    { item: "c", with: ["b", "gone"] },
    { item: "d", with: [] },
  ];
  expect(together(held).map((g) => g.sort())).toEqual([["a", "b", "c"], ["d"]]);
  expect(decisions(held, [change("c", "d")])).toBe(1);
});

test("The changes that stopped an entry are found by it", () => {
  const one = change("a", "b");
  expect(changesOf([one, change("c")], ["b", "x"])).toEqual([one]);
  expect(changesOf(null, ["a"])).toEqual([]);
  expect(changesOf(undefined, ["a"])).toEqual([]);
});

test("What runs the same copy is answered as one, the rest one by one", () => {
  const code = { ...change("a", "b", "c", "d"), together: [["a", "c"]] };
  expect(separable(code)).toEqual([["a", "c"], ["b"], ["d"]]);
  expect(separable({ ...change("a", "c"), together: [["a", "c"]] })).toEqual([
    ["a", "c"],
  ]);
});

test("What runs the same copy as an entry that stands still is not decided either", () => {
  const code = {
    ...change("a:mcp:x", "b:mcp:x", "c:mcp:x", "b:skill:s"),
    ...{ together: [["a:mcp:x", "b:mcp:x", "c:mcp:x"]], connections: ["x"] },
    ...{ skills: ["s"], targets: ["a", "b", "c"] },
  };
  const held = code.items.map(({ item }) => ({ item }));
  const [a, ...rest] = held;
  const names = (list: { item: string }[]) => list.map((e) => e.item);
  expect(countsOf(held, [code])).toMatchObject({ times: 1, decide: 4 });

  // A place on this machine, then the version of an agent; the skill is its own answer.
  const barred = { ...a, unreachable: {} };
  const placed = byWaiting([barred, ...rest], [code]);
  expect(names(placed.decide)).toEqual(["b:skill:s"]);
  expect(names(placed.parked)).toEqual(code.together[0]);
  expect(placed.parked.map((e) => e.tied)).toEqual([undefined, barred, barred]);
  const asked = { ...a, reasons: [{ reason: "version_unknown" }] };
  const agent = byWaiting([asked, ...rest], [code]);
  expect(names(agent.version)).toEqual(code.together[0]);
  expect(countsOf([asked, ...rest], [code])).toEqual({
    ...{ times: 1, decide: 1, version: 3, parked: 0 },
  });

  expect(within(code, names(placed.decide))).toMatchObject({
    ...{ items: [{ item: "b:skill:s" }], together: [] },
    ...{ connections: [], skills: ["s"], targets: ["b"] },
  });
});
