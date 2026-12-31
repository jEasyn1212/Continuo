// 写入历史接真实服务：退回一次写入，和退回时别人刚改过、答复丢了会怎样（见 `real.testing.tsx`）。
import { cleanup, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, expect, test, vi } from "vitest";
import { Lab } from "../../common/lab.testing";
import {
  click,
  LONG,
  open,
  page,
  region,
  says,
} from "../../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const LIVE = ".claude/CLAUDE.md";
const NOTE = "library/notes/claude-code-instructions.md";
let lab: Lab;
beforeAll(() => {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
  lab.library();
  lab.confirm("apply");
  // 写过两次，才有能退回去的。
  lab.reviewed({
    [NOTE.replace("library/", "")]: lab
      .read(NOTE)
      .replace("Write the test first.", "Write two tests first."),
  });
  lab.cli("apply");
  lab.keep("twice");
});
afterEach(cleanup);
afterAll(() => lab.close());
const calls = (method: string) => lab.sent.filter((s) => s.method === method);
/** 打开写入历史，点开最近一次写入的退回预览。 */
async function preview() {
  lab.use("twice");
  open("agents/claude-code/history");
  await click("退回到这之前…", (await says(/最近一次/)).closest("li")!);
  const shown = await region("退回预览");
  await within(shown).findByRole("button", { name: "退回这次写入" }, LONG);
  return shown;
}

test("退回之前看得到会怎样变，退回以后只动本机，库里还是新的", async () => {
  const shown = await preview();
  expect(shown.textContent).toContain("+Write the test first.");
  expect(lab.read(LIVE)).toContain("two tests");
  await click("退回这次写入", shown);
  await says("已退回，写回了 1 个文件。重开对话后生效。");
  expect(lab.read(LIVE)).toContain("Write the test first.");
  // 只退本机：库里还是新的那句，页面也说还没写进去。
  expect(lab.read(NOTE)).toContain("two tests");
  open("agents");
  await says("有更新没写进去");
  expect(calls("local.rollback")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
});

test("预览以后文件又被别人改过，就不盖掉它", async () => {
  await preview();
  lab.put(LIVE, lab.read(LIVE).replaceAll("Write two tests", "Skip the tests"));
  const before = lab.read(LIVE);
  await click("退回这次写入");
  await says(
    /文件被其他程序改过，Continuo 没有覆盖它|不一样了，没有做任何改动/,
  );
  expect(page()).not.toContain("已退回，");
  expect(lab.read(LIVE)).toBe(before);
});

test("退回的答复丢了不说没改，重新读出现在的样子，也不再来一次", async () => {
  await preview();
  lab.lose = "local.rollback";
  await click("退回这次写入");
  await says("下面已经重新读取，请以现在显示的状态为准。");
  expect(page()).not.toContain("没有做任何改动");
  expect(lab.read(LIVE)).toContain("Write the test first.");
  expect(calls("local.rollback").length).toBe(1);
});
