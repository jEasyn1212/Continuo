// 两台电脑都改了的，左右对照着选。从旧同步页的用例搬来，查的是同一件事。
import {
  act,
  cleanup,
  fireEvent,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Conflict } from "../../common/sync/model";
import {
  Ask,
  begin,
  click,
  confirmed,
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

const MINE = "留这台电脑的";
const THEIRS = "留私有仓库的";
const side = (path: string, text: string) => ({
  deleted: false,
  files: [{ path, text }],
});
const CONFLICTS: Conflict[] = [
  {
    entry: "notes/identity",
    version: "seen",
    local: side("notes/identity.md", "mine\u202e"),
    remote: side("notes/identity.md", "theirs"),
  },
  {
    entry: "skills/git-flow",
    version: "seen",
    local: { deleted: true, files: [] },
    remote: {
      deleted: false,
      files: [
        { path: "skills/git-flow/x.bin", unavailable: "binary" },
        {
          path: "skills/git-flow/y.md",
          text: "head",
          unavailable: "too_large",
        },
      ],
    },
  },
];
const conflicted = (conflicts: Conflict[], stamp = "s1") => {
  world.answers["sync.status"] = status({
    conflicts: conflicts.map((c) => c.entry),
    source: { stamp },
  });
  world.answers["sync.held"] = lists({ conflicts });
};
/** 名字是它的那一项。 */
const about = (name: string) =>
  screen.getByRole("heading", { level: 2, name }).closest("section")!;
/** 那一项的一边：选它的那格，和下面写的。 */
const half = (name: string, which: string) =>
  within(about(name)).getByRole("radio", { name: which }).closest(".both > *")!
    .textContent!;
const pick = async (name: string, which: string) => {
  await act(async () => {
    fireEvent.click(within(about(name)).getByRole("radio", { name: which }));
  });
};
const merge = () =>
  screen.getByRole("button", { name: "按选好的合并" }) as HTMLButtonElement;

it("左右对照，全选好才能交，一次交完", async () => {
  conflicted(CONFLICTS);
  world.answers["sync.resolve"] = new Ask(REPORT);
  await open("todo");
  expect(page()).toContain("mine\\u{202e}");
  expect(page()).toContain("这一边删掉了");
  expect(page()).toContain("这不是文本文件");
  await pick("identity", MINE);
  expect(merge().disabled).toBe(true);
  expect(page()).toContain("还有 1 项没选");
  await pick("git-flow", THEIRS);
  await click("按选好的合并");
  await click("去确认");
  expect(confirmed("sync.resolve")[0].params).toEqual({
    entry: "notes/identity",
    choice: "local",
    others: { "skills/git-flow": "remote" },
    version: "seen",
  });
  expect(page()).toContain("按你选的合好了。已经推到私有仓");
});

it("太长没给全的，说没有显示全", async () => {
  conflicted(CONFLICTS);
  await open("todo");
  expect(half("git-flow", THEIRS)).toContain("没有显示全");
});

it("长的只给看不一样的地方，要看全文再展开", async () => {
  const text = (change: string) =>
    [
      ...Array.from({ length: 12 }, (_, n) => `第 ${n} 行`),
      change,
      "最后",
    ].join("\n");
  const same = { path: "skills/fold/SKILL.md", text: "一样的" };
  conflicted([
    {
      entry: "skills/fold",
      local: {
        deleted: false,
        files: [same, { path: "skills/fold/a.md", text: text("先写测试") }],
      },
      remote: {
        deleted: false,
        files: [
          same,
          { path: "skills/fold/a.md", text: text("先写\n文档") },
          { path: "skills/fold/b.md", text: "多出来的" },
        ],
      },
    },
  ]);
  await open("todo");
  const mine = () => half("fold", MINE);
  const marked = () =>
    [...about("fold").querySelectorAll(".diffs")]
      .map((m) => m.textContent)
      .filter(Boolean);
  expect(marked()).toEqual(["先写测试", "先写", "文档", "多出来的"]);
  expect(mine()).toContain("⋯ 10 行两边一样");
  expect(mine()).toContain("第 10 行");
  expect(mine()).not.toContain("第 3 行");
  expect(mine()).toContain("这一边没有这个文件");
  await click("展开看全文");
  expect(mine()).toContain("第 3 行");
  await click("只看不同的地方");
  expect(mine()).not.toContain("第 3 行");
});

it("叫它的名字；重名的才写出代号", async () => {
  conflicted([CONFLICTS[0]]);
  const row = (id: string, title: string) => ({
    ...{ kind: "note", id, title, version: id },
    ...{ sets: [], layouts: [], encrypted: false, vendor: false },
  });
  world.answers["library.list"] = {
    entries: [row("identity", "身份"), row("identity-old", "身份")],
  };
  await open("todo");
  expect(
    screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent),
  ).toContain("身份（identity）");
  cleanup();
  world.answers["library.list"] = { entries: [row("identity", "身份")] };
  await open("todo");
  expect(page()).not.toContain("（identity）");
});

const set = (id: string, title: string) => ({ id, title });
it("选之前就说清每一边对分组的影响", async () => {
  const [both, deleted] = CONFLICTS;
  conflicted([
    {
      ...both,
      local: { ...both.local, sets: [set("common", "共用")] },
      remote: { ...both.remote, sets: [] },
      keep: null,
    },
    {
      ...deleted,
      local: { ...deleted.local, sets: [] },
      remote: {
        ...deleted.remote,
        sets: [set("common", "共用"), set("extra", "新加的")],
      },
      keep: {
        back: [set("common", "共用")],
        gone: [set("trip", "出差"), set("lost", "旧的")],
        replaced: [{ ...set("work", "工作"), by: "shelving" }],
      },
    },
    {
      entry: "sets/trip",
      version: "seen",
      local: { deleted: true, files: [], sets: [] },
      remote: { ...side("sets/trip.toml", "x"), sets: [] },
      keep: null,
    },
  ]);
  await open("todo");
  expect(half("identity", MINE)).toContain("用在 「共用」");
  expect(half("identity", THEIRS)).toContain("还没有分组在用");
  expect(half("git-flow", MINE)).toContain(
    "删掉它，也从 「共用」、「新加的」 去掉。",
  );
  const kept = () => half("git-flow", THEIRS);
  expect(kept()).toContain("会放回 「共用」。");
  expect(kept()).toContain("「出差」、「旧的」 也删了，放不回去。");
  expect(kept()).toContain("工作 里已经换成 shelving，不再放回。");
  for (const id of ["common", "extra", "trip", "work"])
    expect(kept()).not.toContain(id);
  expect(about("trip").textContent).not.toMatch(/用在|没有分组/);
  // 那个分组也留下的话，就不再是「也删了」。
  await pick("trip", THEIRS);
  expect(kept()).toContain("「旧的」 也删了，放不回去。");
  expect(kept()).not.toContain("「出差」");
});

it("没有分组用过的说只留在库里，旧版本的服务没说分组就不提", async () => {
  const [both, deleted] = CONFLICTS;
  conflicted([
    both,
    {
      ...deleted,
      local: { ...deleted.local, sets: [] },
      remote: { ...deleted.remote, sets: [] },
      keep: { back: [], gone: [], replaced: [] },
    },
  ]);
  await open("todo");
  expect(about("identity").textContent).not.toContain("分组");
  expect(half("git-flow", MINE)).toContain("删掉它。");
  expect(half("git-flow", THEIRS)).toContain("只留在库里");
});

it("对着旧内容选的不算数，也不会拿去再问一次", async () => {
  conflicted(CONFLICTS);
  world.answers["sync.resolve"] = () => {
    conflicted(CONFLICTS, "s2");
    return new No("plan_changed");
  };
  await open("todo");
  await pick("identity", THEIRS);
  await pick("git-flow", THEIRS);
  await click("按选好的合并");
  expect(screen.getByRole("alertdialog").textContent).toContain(
    "内容和刚才预览的不一样了",
  );
  await click("关闭");
  await settle();
  expect(made("sync.resolve")).toHaveLength(1);
  expect(page()).toContain("还有 2 项没选");
});

it("看不到两边写了什么，就不给闭着眼选", async () => {
  conflicted(CONFLICTS);
  world.answers["sync.held"] = lists({});
  await open("todo");
  expect(page()).toContain("identity 两边的内容没读到，先不选");
  expect(screen.queryByRole("radio")).toBeNull();
  expect(merge().disabled).toBe(true);
});
