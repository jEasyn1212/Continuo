// 「设置 › 用哪一套」：换之前说清哪些会走、哪些留着，换完带去决定；每台电脑各填各的文件夹先看影响。
// 从旧「本机应用」页的用例搬来，查的是同一件事。
import { cleanup, screen, within } from "@testing-library/react";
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
  type,
  world,
  type Params,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);

const HOME = "/Users/paper";
const at = "settings/plan";
const button = (name: string) => screen.queryByRole("button", { name });
const answer = async (name: "去确认" | "取消") =>
  click(name, within(await screen.findByRole("dialog")));

const layout = (id: string, more: object = {}) => ({
  ...{ id, title: id, description: null, selected: false, needs: [] },
  ...{ problem: null, targets: [] },
  ...more,
});
/** 换成「旅途」以后，服务说接着会怎样。 */
async function change(apply: object) {
  world.answers["layout.vars"] = { vars: [] };
  world.answers["layout.list"] = {
    layouts: [
      layout("office", {
        selected: true,
        title: "办公室",
        targets: [
          {
            ...{ id: "claude-work", agent: "claude-code" },
            ...{ role: { kind: "whole" }, status: { state: "ready" } },
          },
        ],
      }),
      layout("travel", { title: "旅途" }),
    ],
  };
  const skill = `${HOME}/.hermes/skills/fold`;
  world.answers["layout.preview_switch"] = {
    ...{ from: "office", to: "travel", digest: "d0" },
    ...{ added: [], kept: [], removed: ["claude-work"], paused: [] },
    effects: [],
    retire: [
      { path: `${HOME}/keep.md`, locator: null, fate: "keep" },
      { path: `${HOME}/go.md`, locator: null, fate: "release" },
      { path: `${HOME}/shared.md`, locator: null, fate: "drop_reader" },
    ],
    kept_packages: [
      {
        path: skill,
        files: [{ path: `${skill}/mine.txt`, reason: "foreign" }],
      },
    ],
  };
  world.answers["layout.select"] = { layout: "travel", apply };
  await open(at);
  await click("预览换成 旅途");
  const preview = screen.getByRole("region", { name: "切换预览" });
  expect(preview.textContent).toMatch(/会移除 1 处，留下 2 处/);
  return within(preview);
}

it("换一套之前说清哪些会移除、哪些留着和为什么，换完带去决定", async () => {
  const preview = await change({
    held: [
      { base: "a", candidate: null },
      { base: "a", candidate: "b" },
    ],
    left: [{ target: "hermes", home: "/x", removable: true }],
    not_started: ["claude-work"],
  });
  const files = [...document.querySelectorAll(".files li")];
  expect(files.map((li) => li.textContent)).toEqual([
    expect.stringMatching(/^~\/go\.md.*会移除$/),
    expect.stringMatching(/^~\/keep\.md不会移除：被手改过/),
    "~/shared.md别的 agent 还在用，留着",
  ]);
  expect(page()).toContain("mine.txt");
  expect(page()).toContain("离开 1 个：Claude Code");
  await click("换成这套", preview);
  expect(page()).toContain("已换成「旅途」，agent 的文件还没有动");
  expect(page()).toMatch(/有 2 项等你决定，其中 1 项.*从 agent 里移除/);
  expect(page()).toMatch(/还留着一些内容/);
  expect(made("layout.select")[0].params).toEqual({
    ...{ layout: "travel", plan: "d0" },
  });
  await click("去决定");
  expect(location.hash).toBe("#/todo");
});

it("换完还没算出要移除什么：照实说，不算出错", async () => {
  const preview = await change({ error: { code: "busy", message: "x" } });
  await click("换成这套", preview);
  expect(page()).toMatch(/会改哪些内容还没算出来/);
  expect(page()).toContain("已换成「旅途」");
  expect(screen.queryByRole("alert")).toBeNull();
  await click("去同步");
  expect(location.hash).toBe("#/sync");
});

const variable = (name: string, more: object = {}) => ({
  ...{ name, default: null, local: null, value: null },
  ...{ targets: ["claude-work"], mcp: [] },
  ...more,
});
/** 问什么就照填的答什么，影响一份配置。 */
const impact =
  (more: object = {}) =>
  ({ vars }: Params) => ({
    ...{ plan: "v0", unchanged: false },
    effects: [{ kind: "layout_change", detail: "words of the service" }],
    vars: Object.entries(vars as Record<string, string | null>).map(
      ([name, local]) => ({
        ...{ name, default: null, before: { local: null, value: null } },
        after: { local, value: local },
      }),
    ),
    targets: [
      {
        ...{ target: "claude-work", title: null },
        files: [
          {
            ...{ path: `${HOME}/.claude-new/CLAUDE.md`, change: "create" },
            diff: "@@ -0,0 +1 @@\n+new\n",
          },
        ],
      },
    ],
    unresolved: [],
    ...more,
  });
const box = (name: string) => screen.getByLabelText<HTMLInputElement>(name);

it("没有值的填好，看过影响，确认，别的文件先不动", async () => {
  let vars = [
    variable("desk"),
    variable("code", { default: "~/Code", value: `${HOME}/Code`, mcp: ["m"] }),
    variable("spare", { local: "x", value: "x", targets: [] }),
  ];
  world.answers["layout.vars"] = () => ({ layout: "office", vars });
  world.answers["layout.preview_vars"] = impact();
  world.answers["layout.set_vars"] = (_: Params, command: string) => {
    if (command !== "api_confirm") return new Ask();
    vars = [variable("desk", { local: "~/other", value: `${HOME}/other` })];
    return {
      written: true,
      apply: {
        held: [
          { base: "a", candidate: "b", new: false },
          { base: "a", candidate: "b", new: true },
        ],
        not_started: ["claude-work"],
      },
    };
  };
  await open(at);
  expect(page()).toMatch(/还没有值，用到它的.*写不了/);
  expect(page()).toMatch(/现在是 ~\/Code，用的是.*默认值/);
  expect(page()).toContain("MCP 连接「m」");
  expect(page()).toMatch(/现在没有.*用到它。清空就没有值了。/);
  expect((button("预览影响") as HTMLButtonElement).disabled).toBe(true);

  await type("desk", " ~/desk ");
  await type("spare", "");
  await click("预览影响");
  expect(made("layout.preview_vars")[0].params).toEqual({
    vars: { desk: "~/desk", spare: null },
  });
  expect(page()).toContain("spare：没有值");
  expect(page()).toContain("~/.claude-new/CLAUDE.md");

  // 又改了：看过的不再是要设成的。
  await type("desk", "~/other");
  expect(button("设成这些值")).toBeNull();
  await click("预览影响");
  await click("设成这些值");
  await answer("取消");
  expect(confirmed("layout.set_vars")).toHaveLength(0);
  expect(box("desk").value).toBe("~/other");

  await click("设成这些值");
  await answer("去确认");
  expect(page()).toContain("agent 的文件还没有动");
  expect(confirmed("layout.set_vars").at(-1)!.params).toEqual({
    vars: { desk: "~/other", spare: null },
    plan: "v0",
  });
  // 只算这次改出来的。
  expect(page()).toContain("有 1 项等你决定");
  expect(page()).toMatch(/还没写进去过的配置，到「Agent」里看过差异再写进去/);
  expect(page()).toContain("~/other");
  await click("去决定");
  expect(location.hash).toBe("#/todo");
});

it("会停下的配置说出名字；不能用的值被拒；看过以后又变了要重新预览", async () => {
  world.answers["layout.vars"] = {
    vars: [variable("desk", { local: "~/d", value: `${HOME}/d` })],
  };
  world.answers["layout.preview_vars"] = impact({
    targets: [],
    unresolved: [
      {
        ...{ target: "claude-work", title: "Claude Code", code: "blocked" },
        ...{ message: "words", stops: true },
        details: { status: { missing: ["desk"] } },
      },
      {
        ...{ target: "codex", title: "Codex", code: "not_found" },
        message: "no configuration of this agent at that root",
      },
    ],
  });
  await open(at);
  await type("desk", "");
  await click("预览影响");
  expect(page()).toMatch(
    /Claude Code.*会停下，已有的文件先留着：还没填.*「desk」/,
  );
  expect(page()).toMatch(
    /Codex.*现在写不了：那个位置没有这个 agent 的配置文件夹/,
  );
  expect(page()).not.toMatch(/没有.*受影响/);

  world.answers["layout.preview_vars"] = new No("blocked", {
    ...{ variable: "desk", reason: "credential" },
  });
  await type("desk", "looks-like-a-key");
  await click("预览影响");
  expect(button("重新预览")).not.toBeNull();
  expect(button("设成这些值")).toBeNull();

  world.answers["layout.preview_vars"] = impact();
  world.answers["layout.set_vars"] = new No("plan_changed");
  await type("desk", "~/e");
  await click("预览影响");
  const before = made("layout.preview_vars").length;
  await click("设成这些值");
  await click("重新预览", within(screen.getByRole("alertdialog")));
  expect(made("layout.preview_vars").length).toBeGreaterThan(before);
  expect(page()).not.toContain("agent 的文件还没有动");
  expect(made("layout.set_vars")).toHaveLength(1);
});

it("这一套不用另外填的，不给输入框", async () => {
  world.answers["layout.vars"] = { layout: "office", vars: [] };
  await open(at);
  expect(page()).toContain("这套配置不用另外填");
  expect(screen.queryByRole("textbox")).toBeNull();
});
