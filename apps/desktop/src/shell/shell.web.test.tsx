// 外壳在浏览器里，接真实服务：网页桥、真的 CLI、临时 HOME。没有库时只有「开始」、有库时 7 页、
// 服务自己取回来的会显示、要确认的只能看、没开权限说在哪、用过的启动地址。
import {
  act,
  cleanup,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { Lab } from "../common/lab.testing";
import {
  browse,
  click,
  holds,
  LONG,
  page,
  region,
  says,
} from "../common/real.testing";
import { App } from "./App";

let lab: Lab;
beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  lab = new Lab();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});
/** 收进来的一套，加上另一套。 */
function library() {
  lab.library();
  lab.reviewed({
    "layouts/travel.toml":
      'title = "旅途轻装"\n\n[[targets]]\nid = "claude-code"\nagent = "claude-code"\nhome = "~/.claude"\n',
  });
}
const nav = () =>
  within(screen.getByRole("navigation", { name: "主导航" })).getAllByRole(
    "link",
  );

test("没有库时只有「开始」，没有侧栏，找到的 agent 是真去找的", async () => {
  await lab.open({ admin: true });
  render(<App />);
  await screen.findByRole("button", { name: /^从这台电脑开始/ }, LONG);
  screen.getByRole("button", { name: /^从私有仓库恢复/ });
  expect(window.location.hash).toBe("");
  expect(screen.queryByRole("navigation")).toBeNull();
  await click(/^从这台电脑开始/);
  // 临时 HOME 里真的只有这一份。
  await holds("找到 1 份 agent 配置");
});

test("有库时侧栏 7 页，每页说的是服务答的", async () => {
  library();
  await browse(lab, { admin: true }, "prompts");
  await screen.findByRole("heading", { level: 1, name: "提示词" }, LONG);
  expect(nav().map((a) => a.title)).toEqual([
    ...["待处理", "提示词", "技能", "MCP 连接", "Agent", "同步", "设置"],
  ]);
  await holds("claude-code-instructions");
  await act(async () => nav()[4].click());
  await screen.findByRole("heading", { level: 1, name: "Agent" }, LONG);
  await says("还没写进去");
  await act(async () => nav()[5].click());
  await screen.findByRole("heading", { level: 1, name: "同步" }, LONG);
  await holds("还没设置私有仓库");
});

test("服务自己取回来的，不用点就显示", async () => {
  library();
  await browse(lab, { admin: true }, "prompts");
  await holds("claude-code-instructions");
  expect(page()).not.toContain("墨水");
  lab.reviewed({ "notes/ink.md": "---\ntitle: 墨水\n---\n先试色。\n" });
  await act(async () => window.dispatchEvent(new Event("continuo:checked")));
  await holds("墨水");
});

test("要本机确认的，浏览器看得到要确认什么，但不能在这里确认", async () => {
  library();
  await browse(lab, { admin: true, writes: true }, "settings/plan");
  await click("预览换成 旅途轻装");
  await click("换成这套", await region("切换预览"));
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.getAttribute("aria-label")).toMatch(/不能在浏览器里确认$/);
  expect(dialog.textContent).toMatch(/确认码 [0-9A-F]{4}-[0-9A-F]{4}/);
  expect(dialog.textContent).toContain("还没有做任何改动");
  expect(dialog.textContent).toMatch(
    /continuo layout select --layout travel --plan [0-9a-f]{64}/,
  );
  expect(
    within(dialog)
      .getAllByRole("button")
      // 只管展开收起的不算回答。
      .filter((b) => !b.hasAttribute("aria-expanded"))
      .map((b) => b.textContent),
  ).toEqual(["复制", "知道了"]);
  await click("知道了");
  expect(lab.sent.filter((s) => s.method === "layout.select")).toHaveLength(1);
  const { layouts } = lab.cli("call", "layout.list");
  expect(layouts.find((l: { selected: boolean }) => l.selected).id).not.toBe(
    "travel",
  );
  expect(lab.read(".claude/CLAUDE.md")).toContain("Paper rules");
});

test("只能看的网页说清没开什么，不给点了会失败的按钮，也不去读本机", async () => {
  library();
  await browse(lab, {}, "settings/plan");
  await says("网页，没开：保存、联网、读这台电脑的配置");
  await says("网页没有开启保存和本机配置权限，只能看。");
  expect(screen.queryByRole("button", { name: /预览换成/ })).toBeNull();
  await act(async () => nav()[4].click());
  await screen.findByRole("heading", { level: 1, name: "Agent" }, LONG);
  await act(async () => window.location.assign("#/agents/claude-code/left"));
  await holds("--allow-admin");
  expect(lab.sent.map((s) => s.method)).not.toContain("local.status");
});

test("用过的启动地址，带回终端去重新开", async () => {
  await lab.open();
  render(<App />);
  await screen.findByRole("button", { name: /^从这台电脑开始/ }, LONG);
  cleanup();
  sessionStorage.clear();
  lab.launch();
  render(<App />);
  const notice = await screen.findByRole("alert", {}, LONG);
  await waitFor(() =>
    expect(notice.textContent).toContain("还没有连上本机服务"),
  );
  expect(notice.textContent).toContain("一次性地址");
});
