// The shell against the real service: the Web bridge, the CLI and a temporary HOME with
// fictional agents. Needs the CLI: cargo build -p continuo-cli
import {
  act,
  cleanup,
  configure,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { Lab } from "./common/lab.testing";

// Every answer comes from a real CLI process: the default second is too short on a busy machine.
configure({ asyncUtilTimeout: 30_000 });
let lab: Lab;

/** A library with the imported layout and a second one, the way a reviewed edit lands. */
function library() {
  lab.library();
  lab.reviewed({
    "layouts/travel.toml":
      'title = "旅途轻装"\n\n[[targets]]\nid = "claude-code"\nagent = "claude-code"\nhome = "~/.claude"\n',
  });
}
async function open(permissions: object = {}) {
  await lab.open(permissions);
  render(<App />);
}
const heading = (name: string) =>
  screen.findByRole("heading", { level: 1, name });
const click = (name: string, within_ = screen as ReturnType<typeof within>) =>
  act(async () => fireEvent.click(within_.getByRole("button", { name })));

beforeEach(() => {
  lab = new Lab();
  sessionStorage.clear();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});

test("Without a library there are only the two entries, and no navigation", async () => {
  await open({ admin: true });
  await heading("开始使用 Continuo");
  expect(window.location.hash).toBe("");
  expect(screen.queryByRole("navigation")).toBeNull();
  const entries = within(screen.getByRole("main")).getAllByRole("button");
  expect(entries.map((b) => b.querySelector("strong")!.textContent)).toEqual([
    "从这台电脑导入",
    "从私有仓恢复",
  ]);

  await act(async () => fireEvent.click(entries[0]));
  // The new view's heading gets the focus, and the agents come from the real search.
  expect(document.activeElement).toBe(await heading("从这台电脑导入"));
  await screen.findByText("Claude Code");
  expect(screen.queryByText("Codex")).toBeNull();
  await click("返回");
  await act(async () =>
    fireEvent.click(screen.getByRole("button", { name: /从私有仓恢复/ })),
  );
  await heading("从私有仓恢复");
  expect(screen.getAllByText("尚未提供").length).toBeGreaterThan(0);
});

test("With a library there are three pages that show what the service says", async () => {
  library();
  await open({ admin: true });
  await heading("知识库");
  const nav = screen.getByRole("navigation", { name: "主导航" });
  expect(
    within(nav)
      .getAllByRole("button")
      .map((b) => b.textContent),
  ).toEqual(["知识库", "本机应用", "同步"]);
  await screen.findByRole("heading", {
    level: 2,
    name: "claude-code-instructions",
  });

  await click("本机应用", within(nav));
  expect(document.activeElement).toBe(await heading("本机应用"));
  expect(within(nav).getByRole("button", { current: "page" }).textContent).toBe(
    "本机应用",
  );
  await screen.findByText("还没写入");

  await click("同步", within(nav));
  await heading("同步");
  expect(screen.getByText("已存到本机")).toBeTruthy();
  expect(screen.getByText(/还没推送过/)).toBeTruthy();
  await screen.findByText("还没有写进 agent，应用或接管以后才会自动更新");
});

test("What the App fetched by itself is shown without asking for it", async () => {
  library();
  await open({ admin: true });
  await heading("知识库");
  await click("同步");
  const count = () =>
    Number(/本机有 (\d+) 次提交/.exec(document.body.textContent!)?.[1]);
  await screen.findByText(/还没推送过/);
  const before = count();
  lab.reviewed({ "notes/ink.md": "---\ntitle: 墨水\n---\n先试色。\n" });
  await act(async () => window.dispatchEvent(new Event("continuo:checked")));
  await vi.waitFor(() => expect(count()).toBe(before + 1), 30_000);
});

test("A browser sees the request but can never confirm it", async () => {
  library();
  await open({ admin: true, writes: true });
  await heading("知识库");
  await click("本机应用");
  await screen.findByRole("button", { name: "预览切换到 旅途轻装" });
  await click("预览切换到 旅途轻装");
  await screen.findByRole("button", { name: "切换到这个布局" });
  await click("切换到这个布局");
  const dialog = await screen.findByRole("dialog");
  expect(dialog.getAttribute("aria-label")).toBe(
    "「切换布局」不能在浏览器里确认",
  );
  expect(dialog.textContent).toMatch(/确认码 [0-9A-F]{4}-[0-9A-F]{4}/);
  expect(dialog.textContent).toContain("还没有做任何改动");
  expect(dialog.textContent).toMatch(
    /continuo layout select --layout travel --plan [0-9a-f]{64}/,
  );
  expect(
    within(dialog)
      .getAllByRole("button")
      // What only folds and unfolds is not an answer.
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

test("Read-only Web says what is off and offers no switch", async () => {
  library();
  await open();
  await heading("知识库");
  await screen.findByText("未开启：保存、联网、本机配置");
  await click("本机应用");
  await screen.findByText(/加上 --allow-admin 就能看到/);
  expect(screen.queryByRole("button", { name: /预览切换/ })).toBeNull();
  expect(lab.sent.map((s) => s.method)).not.toContain("local.status");
});

test("A used launch address leads back to the terminal", async () => {
  await open();
  await heading("开始使用 Continuo");
  cleanup();
  sessionStorage.clear();
  lab.launch();
  render(<App />);
  const notice = await screen.findByRole("alert");
  expect(notice.textContent).toContain("还没有连上本机服务");
  expect(notice.textContent).toContain("一次性地址");
});
