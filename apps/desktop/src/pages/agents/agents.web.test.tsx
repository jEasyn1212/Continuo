// 写进 agent，在浏览器里接真实服务：网页桥、真的 CLI、临时 HOME。
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { Lab, mayConfirm } from "../../common/lab.testing";
import {
  browse,
  click,
  holds,
  LONG,
  page,
  region,
  says,
} from "../../common/real.testing";

const confirming = test.runIf(mayConfirm());
const LIVE = ".claude/CLAUDE.md";
const NOTE = "notes/claude-code-instructions.md";
const ALL = { admin: true, writes: true };
const PAGE = "agents/claude-code/left";
let lab: Lab;
beforeEach(() => {
  localStorage.clear();
  lab = new Lab();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});
const calls = (method: string) => lab.sent.filter((s) => s.method === method);
/** 写过一次，库里又改了一句。 */
function updated() {
  lab.library();
  lab.confirm("apply");
  lab.reviewed({
    [NOTE]: lab
      .read(`library/${NOTE}`)
      .replace("Write the test first.", "Write two tests first."),
  });
}

confirming("有更新：先看到真的差异，照这份预览写，写完重新读", async () => {
  updated();
  await browse(lab, ALL, PAGE);
  const plan = await region("写入预览");
  await holds("-Write the test first.", plan);
  await holds("+Write two tests first.", plan);
  expect(lab.read(LIVE)).not.toContain("two tests");
  expect(calls("local.apply")).toHaveLength(0);

  await click("重新写入", plan);
  await says(/^写了 1 个文件，已经读回核对过/);
  expect(lab.read(LIVE)).toContain("Write two tests first.");
  expect(calls("local.apply")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
  // 状态是重新读的，不是猜的；写成了的那句还留着。
  await says("都写进去了");
  expect(screen.queryByRole("button", { name: "重新写入" })).toBeNull();
  await says(/^写了 1 个文件/);
});

confirming("预览以后文件变了就不写，新的预览要再看一遍", async () => {
  updated();
  await browse(lab, ALL, PAGE);
  await screen.findByRole("button", { name: "重新写入" }, LONG);
  lab.put(LIVE, `Mine, above the block.\n${lab.read(LIVE)}`);
  const before = lab.read(LIVE);
  await click("重新写入");
  const dialog = await screen.findByRole("alertdialog", {}, LONG);
  expect(dialog.textContent).toContain("没有做任何改动");
  expect(lab.read(LIVE)).toBe(before);
  const plans = calls("local.plan").length;
  await click("重新预览", dialog);
  await waitFor(
    () => expect(calls("local.plan").length).toBeGreaterThan(plans),
    LONG,
  );
  await click("重新写入");
  await says(/^写了 1 个文件/);
  expect(lab.read(LIVE)).toContain("Mine, above the block.");
  expect(lab.read(LIVE)).toContain("Write two tests first.");
});

confirming("答复丢了不说没改：重新读，显示现在的样子", async () => {
  updated();
  await browse(lab, ALL, PAGE);
  await screen.findByRole("button", { name: "重新写入" }, LONG);
  lab.lose = "local.apply";
  await click("重新写入");
  const alert = await screen.findByRole("alert", {}, LONG);
  expect(alert.textContent).toContain("连接断了");
  expect(alert.textContent).toContain("先看改动有没有生效");
  expect(page()).not.toContain("没有做任何改动");
  await says("都写进去了");
  expect(lab.read(LIVE)).toContain("Write two tests first.");
  expect(calls("local.apply")).toHaveLength(1);
});

confirming("没写过的那份要确认，浏览器里给不了，说清楚也没动", async () => {
  lab.codex();
  lab.library();
  lab.confirm("apply");
  lab.reviewed({
    "layouts/default.toml": `${lab.read("library/layouts/default.toml")}\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\n`,
  });
  await browse(lab, ALL, "agents");
  await says("还没写进去");
  await holds("1 份还没写进去过");
  window.location.assign("#/agents/codex/left");
  await click("写进去", await region("写入预览"));
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.getAttribute("aria-label")).toMatch(/不能在浏览器里确认$/);
  await click("知道了", dialog);
  await says(/还没有做改动/);
  expect(lab.read(".codex/AGENTS.md")).toBe("# Codex rules\n\nSmall diffs.\n");
});

confirming("本机改过的先等人决定，不预览也不写", async () => {
  lab.library();
  lab.confirm("apply");
  lab.put(LIVE, lab.read(LIVE).replaceAll("Write the test", "Skip the test"));
  await browse(lab, ALL, PAGE);
  await says("文件先不动，等你决定要不要收进来。");
  expect(screen.getByRole("link", { name: "去处理" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: /写/ })).toBeNull();
  expect(calls("local.plan")).toHaveLength(0);
  expect(lab.read(LIVE)).toContain("Skip the test");
});

confirming("没开保存的网页看得到差异，没有写入按钮，说怎么开", async () => {
  updated();
  await browse(lab, { admin: true }, PAGE);
  const plan = await region("写入预览");
  await holds("+Write two tests first.", plan);
  expect(within(plan).queryByRole("button", { name: "重新写入" })).toBeNull();
  expect(plan.textContent).toContain("--allow-writes");
});
