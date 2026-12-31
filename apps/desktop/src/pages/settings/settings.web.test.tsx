// 换一套和交接，在浏览器里接真实服务：能看清会怎样，要确认的带回终端。
import { cleanup, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { Lab, mayConfirm } from "../../common/lab.testing";
import {
  browse,
  click,
  holds,
  LONG,
  page,
  region,
} from "../../common/real.testing";

const confirming = test.runIf(mayConfirm());
const ALL = { admin: true, writes: true };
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

confirming("换一套之前说清：谁离开、谁先不写和为什么、会移除几处", async () => {
  lab.library();
  lab.confirm("apply");
  lab.reviewed({
    "layouts/travel.toml":
      'title = "旅途轻装"\n\n[[targets]]\nid = "road"\nagent = "claude-code"\nhome = "${var:road}/cc"\n',
  });
  await browse(lab, ALL, "settings/plan");
  await click("预览换成 旅途轻装");
  const preview = await region("切换预览");
  await within(preview).findByRole("button", { name: "换成这套" }, LONG);
  expect(preview.textContent).toMatch(/离开 1 个：Claude Code/);
  expect(preview.textContent).toMatch(
    /暂时不写 1 个：Claude Code.*要先设置 .*road/,
  );
  expect(preview.textContent).toContain("同意以后会移除 1 处");
  await click("取消", preview);
  expect(screen.queryByRole("region", { name: "切换预览" })).toBeNull();
  expect(calls("layout.select")).toHaveLength(0);
});

test("还不能交接：说差什么、跳过了谁、旧工具要自己停", async () => {
  lab.library();
  // Codex 装着但这一套里没有它，Hermes 没装。
  lab.put(".codex/config.toml", "");
  await browse(lab, ALL, "settings/handover");
  await click("看看会怎么变…");
  await holds("还不能");
  expect(page()).toContain("这台电脑上有 Codex，还没接进这套配置");
  const skipped = screen.getByRole("list", { name: /跳过/ });
  expect(skipped.textContent).toContain("没找到 Hermes，这次跳过");
  expect(skipped.textContent).not.toContain("Codex");
  expect(screen.queryByRole("button", { name: /换过去/ })).toBeNull();
  expect(page()).toContain("要你自己停用");
  expect(page()).toContain("原来的文件会先备份到");
});

test("三家一起交接是一份完整的计划，浏览器里不能确认", async () => {
  lab.threeAgents();
  await browse(lab, ALL, "settings/handover");
  await click("看看会怎么变…");
  const go = await screen.findByRole(
    "button",
    { name: /换过去（3 份）/ },
    LONG,
  );
  for (const file of [".claude/CLAUDE.md", ".codex/AGENTS.md", "SOUL.md"])
    expect(page()).toContain(file);
  await click(/换过去（3 份）/);
  expect(go).toBeTruthy();
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.getAttribute("aria-label")).toMatch(/不能在浏览器里确认$/);
  expect(calls("local.takeover")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
  await click("知道了", dialog);
  expect(lab.read(".codex/AGENTS.md")).toBe("# Codex rules\n\nSmall diffs.\n");
});
