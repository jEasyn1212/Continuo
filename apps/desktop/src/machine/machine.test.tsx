// 本机应用 against the real service: the Web bridge, the CLI and a temporary HOME.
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
import { App } from "../App";
import { Lab } from "../common/lab.testing";

let lab: Lab;
beforeEach(() => {
  sessionStorage.clear();
  lab = new Lab();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});

// Every step starts a real process or Git; a busy machine takes several times as long.
const LONG = { timeout: 30_000 };
vi.setConfig({ testTimeout: 90_000, hookTimeout: 60_000 });
const panel = (name: string | RegExp) =>
  screen.findByRole("region", { name }, LONG);
const click = async (name: string | RegExp, where = screen as unknown) => {
  const { findByRole } = where as ReturnType<typeof within>;
  const button = await findByRole("button", { name }, LONG);
  await act(async () => fireEvent.click(button));
};
async function machine(permissions?: object) {
  await lab.open(permissions);
  render(<App />);
  await click("本机应用");
  await screen.findByRole("heading", { level: 1, name: "本机应用" }, LONG);
}
const calls = (method: string) => lab.sent.filter((s) => s.method === method);
const NOTE = "notes/claude-code-instructions.md";
const edited = () =>
  lab.reviewed({
    [NOTE]: lab
      .read(`library/${NOTE}`)
      .replace("Write the test first.", "Write two tests first."),
  });

test("An update is previewed as a real difference, written with that plan, and read again", async () => {
  lab.library();
  lab.confirm("apply");
  edited();
  await machine();
  const detail = await panel("Claude Code");
  const plan = await within(detail).findByRole(
    "region",
    { name: "写入预览" },
    LONG,
  );
  const diff = within(plan).getByLabelText("文件差异").textContent!;
  expect(diff).toContain("-Write the test first.");
  expect(diff).toContain("+Write two tests first.");
  expect(plan.textContent).toContain("只改文字");
  expect(screen.getAllByText("有更新没写入").length).toBeGreaterThan(0);
  expect(lab.read(".claude/CLAUDE.md")).not.toContain("two tests");
  expect(calls("local.apply")).toHaveLength(0);

  await click("写入到这个 agent", within(detail));
  await within(detail).findByText(/已写入 1 个文件/, {}, LONG);
  expect(lab.read(".claude/CLAUDE.md")).toContain("Write two tests first.");
  expect(calls("local.apply")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
  // The state is read again, never guessed; the receipt stays.
  await screen.findByText("一致", {}, LONG);
  await within(detail).findByText("知识库里没有更新，不用写入。", {}, LONG);
  expect(within(detail).queryByRole("button", { name: /写入到/ })).toBeNull();
  expect(within(detail).getByText(/已写入 1 个文件/)).toBeTruthy();
});

test("A plan that is out of date is not written; the new one has to be looked at", async () => {
  lab.library();
  lab.confirm("apply");
  edited();
  await machine();
  const detail = await panel("Claude Code");
  await within(detail).findByRole("button", { name: "写入到这个 agent" }, LONG);
  lab.put(
    ".claude/CLAUDE.md",
    `Mine, above the block.\n${lab.read(".claude/CLAUDE.md")}`,
  );
  const before = lab.read(".claude/CLAUDE.md");
  await click("写入到这个 agent", within(detail));
  const dialog = await screen.findByRole("alertdialog", {}, LONG);
  expect(dialog.textContent).toContain("没有做任何改动");
  expect(lab.read(".claude/CLAUDE.md")).toBe(before);
  const plans = calls("local.plan").length;
  await click("重新预览", within(dialog));
  await waitFor(
    () => expect(calls("local.plan").length).toBeGreaterThan(plans),
    LONG,
  );
  await click("写入到这个 agent", within(detail));
  await within(detail).findByText(/已写入 1 个文件/, {}, LONG);
  expect(lab.read(".claude/CLAUDE.md")).toContain("Mine, above the block.");
  expect(lab.read(".claude/CLAUDE.md")).toContain("Write two tests first.");
});

test("A lost answer is never called unchanged: the page reads again and shows what is there", async () => {
  lab.library();
  lab.confirm("apply");
  edited();
  await machine();
  const detail = await panel("Claude Code");
  await within(detail).findByRole("button", { name: "写入到这个 agent" }, LONG);
  lab.lose = "local.apply";
  await click("写入到这个 agent", within(detail));
  const alert = await within(detail).findByRole("alert", {}, LONG);
  expect(alert.textContent).toContain("连接断了");
  expect(alert.textContent).toContain("先看改动有没有生效");
  expect(detail.textContent).not.toContain("没有做任何改动");
  await screen.findByText("一致", {}, LONG);
  expect(lab.read(".claude/CLAUDE.md")).toContain("Write two tests first.");
  expect(calls("local.apply")).toHaveLength(1);
});

test("A new landing needs a confirmation a browser cannot give, and says so", async () => {
  lab.codex();
  lab.library();
  lab.confirm("apply");
  lab.reviewed({
    "layouts/default.toml": `${lab.read("library/layouts/default.toml")}\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\n`,
  });
  await machine();
  // Codex never got anything, so it comes before Claude Code and is shown first.
  const detail = await panel("Codex");
  expect(
    screen.getAllByRole("button", { name: /Claude Code|Codex/ })[0].textContent,
  ).toContain("Codex");
  await click("写入到这个 agent", within(detail));
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("不能在浏览器里确认");
  await click("知道了", within(dialog));
  await within(detail).findByText(/还没有做改动/, {}, LONG);
  expect(lab.read(".codex/AGENTS.md")).toBe("# Codex rules\n\nSmall diffs.\n");
});

test("A hand edit comes first and stops the write", async () => {
  lab.library();
  lab.confirm("apply");
  lab.put(
    ".claude/CLAUDE.md",
    lab.read(".claude/CLAUDE.md").replaceAll("Write the test", "Skip the test"),
  );
  await machine();
  const detail = await panel("Claude Code");
  await screen.findByText("本机改过", {}, LONG);
  expect(within(detail).queryByRole("button", { name: /写入到/ })).toBeNull();
  expect(calls("local.plan")).toHaveLength(0);
  expect(lab.read(".claude/CLAUDE.md")).toContain("Skip the test");
});

test("Read-only admin sees the difference but gets no button", async () => {
  lab.library();
  lab.confirm("apply");
  edited();
  await machine({ admin: true });
  const detail = await panel("Claude Code");
  await within(detail).findByLabelText("文件差异", {}, LONG);
  expect(within(detail).queryByRole("button", { name: /写入到/ })).toBeNull();
  expect(detail.textContent).toContain("--allow-writes");
});

test("Switching says what stays, what is left alone and why something is paused", async () => {
  lab.library();
  lab.confirm("apply");
  lab.reviewed({
    "layouts/travel.toml":
      'title = "旅途轻装"\n\n[[targets]]\nid = "road"\nagent = "claude-code"\nhome = "${var:road}/cc"\n',
  });
  await machine();
  await click("预览切换到 旅途轻装");
  const preview = await panel("切换预览");
  await within(preview).findByRole("button", { name: "切换到这个布局" }, LONG);
  expect(preview.textContent).toContain("离开 1 个：Claude Code");
  expect(preview.textContent).toMatch(
    /暂时不写 1 个：Claude Code（road）（要先设置 .*road/,
  );
  expect(preview.textContent).toContain("接受以后会移除 1 处");
  await click("取消", within(preview));
  expect(screen.queryByRole("region", { name: "切换预览" })).toBeNull();
  expect(calls("layout.select")).toHaveLength(0);
});

test("Taking over is one page: why not yet, then the whole plan", async () => {
  lab.library();
  // Codex is here but not in the layout; Hermes is not installed.
  lab.put(".codex/config.toml", "");
  await machine();
  await click("预览接管");
  const preview = await panel("接管计划");
  expect(preview.textContent).toContain("还不能接管");
  expect(preview.textContent).toContain("缺少必需的 agent 落点：codex");
  const skipped = within(preview).getByRole("list", { name: "跳过的 agent" });
  expect(skipped.textContent).toContain("这台电脑上没装 Hermes，跳过");
  expect(skipped.textContent).not.toContain("Codex");
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
  // Old tools are named with how to stop them, and never said to be stopped.
  expect(preview.textContent).toContain("要你自己停用");
  expect(preview.textContent).toContain("原来的文件会先备份到");
});

test("Three agents are taken over with one complete plan, confirmed outside the browser", async () => {
  lab.threeAgents();
  await machine();
  await click("预览接管");
  const preview = await panel("接管计划");
  const go = await screen.findByRole("button", { name: "接管这 3 个" }, LONG);
  const text = preview.textContent!;
  for (const file of [".claude/CLAUDE.md", ".codex/AGENTS.md", "SOUL.md"])
    expect(text).toContain(file);
  expect(text).toContain("段已经导入知识库的原文");
  await act(async () => fireEvent.click(go));
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("不能在浏览器里确认");
  expect(calls("local.takeover")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
  await click("知道了", within(dialog));
  expect(lab.read(".codex/AGENTS.md")).toBe("# Codex rules\n\nSmall diffs.\n");
});
