// 回滚 and settling a hand edit in the App, against the real service (see `real.testing.tsx`).
import { cleanup, screen, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, expect, test, vi } from "vitest";
import { Lab, mayConfirm } from "../common/lab.testing";
import {
  answer,
  choose,
  click,
  LONG,
  machine,
  page,
  region,
  same,
  says,
} from "../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

/** Confirming here takes a CLI that cannot show the real macOS dialog. */
const confirming = test.runIf(mayConfirm());
const LIVE = ".claude/CLAUDE.md";
const NOTE = "library/notes/claude-code-instructions.md";
let lab: Lab;
beforeAll(() => {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
  lab.library();
  lab.confirm("apply");
  // Written twice: there is something to go back to.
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
/** The managed text changed by hand, as an editor would. */
const edit = () =>
  lab.put(LIVE, lab.read(LIVE).replaceAll("Write two tests", "Skip the tests"));
const editBox = () => region(/^处理 .*CLAUDE\.md$/);

test("A write is taken back after seeing what that changes", async () => {
  lab.use("twice");
  await machine();
  const history = await region("回滚");
  await within(history).findByText(/最近一次/, {}, LONG);
  await click(
    "预览退回",
    within(history)
      .getByText(/最近一次/)
      .closest("li")!,
  );
  const preview = await region("退回预览");
  const diff = await within(preview).findByLabelText("文件差异", {}, LONG);
  expect(diff.textContent).toContain("+Write the test first.");
  expect(lab.read(LIVE)).toContain("two tests");
  await click("退回这次写入", preview);
  await says("已退回，写回了 1 个文件");
  expect(lab.read(LIVE)).toContain("Write the test first.");
  // Only this machine: the library keeps the newer text, and the page says there is an update.
  expect(lab.read(NOTE)).toContain("two tests");
  await screen.findAllByText("有更新没写入", {}, LONG);
  expect(calls("local.rollback")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
});

test("A file changed since the preview is not overwritten", async () => {
  lab.use("twice");
  await machine();
  await click("预览退回", (await says(/最近一次/)).closest("li")!);
  await screen.findByRole("button", { name: "退回这次写入" }, LONG);
  edit();
  const before = lab.read(LIVE);
  await click("退回这次写入");
  await says(
    /文件被其他程序改过，Continuo 没有覆盖它|不一样了，没有做任何改动/,
  );
  expect(page()).not.toContain("已退回，");
  expect(lab.read(LIVE)).toBe(before);
});

test("A lost answer of a rollback is unknown, and what is there is read again", async () => {
  lab.use("twice");
  await machine();
  await click("预览退回", (await says(/最近一次/)).closest("li")!);
  await screen.findByRole("button", { name: "退回这次写入" }, LONG);
  lab.lose = "local.rollback";
  await click("退回这次写入");
  await says("下面已经重新读取，请以现在显示的状态为准。");
  expect(page()).not.toContain("没有做任何改动");
  await screen.findAllByText("有更新没写入", {}, LONG);
  expect(lab.read(LIVE)).toContain("Write the test first.");
  expect(calls("local.rollback")).toHaveLength(1);
});

confirming(
  "A hand edit goes into the library, and not before it is confirmed",
  async () => {
    lab.use("twice");
    edit();
    const before = { [LIVE]: lab.read(LIVE), [NOTE]: lab.read(NOTE) };
    await machine();
    const box = await editBox();
    // What was changed shows before anything is chosen, and nothing is chosen beforehand.
    const changed = await within(box).findByLabelText("文件差异", {}, LONG);
    expect(changed.textContent).toContain("+Skip the tests first.");
    for (const radio of within(box).getAllByRole<HTMLInputElement>("radio"))
      expect(radio.checked).toBe(false);
    await choose("radio", /收进知识库/);
    await within(box).findByText("知识库里会改", {}, LONG);
    expect(box.textContent).toContain("notes/claude-code-instructions.md");
    await click("收进知识库", box);
    await answer("取消");
    same(lab, before);
    expect(page()).not.toContain("已收进知识库");

    await click("收进知识库", box);
    await answer("去确认");
    await says("已收进知识库，存在本机，还没推送");
    expect(lab.read(NOTE)).toContain("Skip the tests first.");
    expect(lab.read(LIVE)).toContain("Skip the tests first.");
    await says("一致");
  },
);

confirming("Restoring a hand edit puts the library's text back", async () => {
  lab.use("twice");
  const written = lab.read(LIVE);
  edit();
  await machine();
  await choose("radio", /恢复成知识库的样子/);
  await click("恢复这一处", await editBox());
  await answer("去确认");
  await says("已恢复成知识库的样子，原来的内容有备份");
  expect(lab.read(LIVE)).toBe(written);
  await says("一致");
});

confirming(
  "A choice whose file changed again is previewed once more",
  async () => {
    lab.use("twice");
    edit();
    await machine();
    await choose("radio", /恢复成知识库的样子/);
    const box = await editBox();
    await within(box).findByRole("button", { name: "恢复这一处" }, LONG);
    lab.put(LIVE, lab.read(LIVE).replace("Skip the tests", "Skip every test"));
    const before = lab.read(LIVE);
    await click("恢复这一处", box);
    const dialog = await screen.findByRole("alertdialog", {}, LONG);
    expect(dialog.textContent).toContain("没有做任何改动");
    expect(lab.read(LIVE)).toBe(before);
    await click("重新预览", dialog);
    await within(await editBox()).findByText(
      "+Skip every test first.",
      {},
      LONG,
    );
  },
);

confirming(
  "A place no longer managed keeps its text and is not written again",
  async () => {
    lab.use("twice");
    edit();
    await machine();
    await choose("radio", /不再管理这一处/);
    const box = await editBox();
    await within(box).findByText("本机文件不动。", {}, LONG);
    // Nothing is deleted, and nothing says so.
    await within(box).findByText(/文件里现有的内容不动/, {}, LONG);
    expect(box.textContent).not.toContain("删除");
    await click("不再管理这一处", box);
    await answer("去确认");
    await says("这一处以后不归 Continuo 管，本机内容没有动");
    const after = lab.read(LIVE);
    expect(after).toContain("Skip the tests first.");
    lab.cli("apply");
    expect(lab.read(LIVE)).toBe(after);
  },
);
