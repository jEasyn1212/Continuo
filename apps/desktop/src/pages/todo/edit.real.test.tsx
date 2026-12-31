// 本机手改接真实服务：收进库里、恢复、不再管这一处，和看过以后文件又变了（见 `real.testing.tsx`）。
import { cleanup, screen, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, expect, test, vi } from "vitest";
import { Lab, mayConfirm, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  choose,
  click,
  holds,
  LONG,
  open,
  page,
  region,
  same,
  says,
} from "../../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

/** 在这里确认，要用弹不出真系统框的 CLI。 */
const confirming = test.runIf(mayConfirm());
const LIVE = ".claude/CLAUDE.md";
const NOTE = "library/notes/claude-code-instructions.md";
let lab: Lab;
beforeAll(() => {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
  lab.library();
  lab.confirm("apply");
  // 换一句只有受管的那段里才有的话：原来手写的那句还在上面，不能一起改到。
  lab.reviewed({
    [NOTE.replace("library/", "")]: lab
      .read(NOTE)
      .replace("Write the test first.", "Write two tests first."),
  });
  lab.cli("apply");
  lab.keep("once");
});
afterEach(cleanup);
afterAll(() => lab.close());
/** 像编辑器那样直接改了受管的那段。 */
const edit = () =>
  lab.put(LIVE, lab.read(LIVE).replaceAll("Write two tests", "Skip the tests"));
const one = () => region("这一件");

confirming("手改先读差异，什么都不先选；确认以后才收进库里", async () => {
  lab.use("once");
  edit();
  const before = { [LIVE]: lab.read(LIVE), [NOTE]: lab.read(NOTE) };
  open("todo");
  const item = await one();
  await holds("+Skip the tests first.", item);
  for (const radio of within(item).getAllByRole<HTMLInputElement>("radio"))
    expect(radio.checked).toBe(false);
  await choose("radio", /^收进库里/);
  await within(item).findByText("库里的改动", {}, LONG);
  expect(item.textContent).toContain("notes/claude-code-instructions.md");
  await click("收进库里", item);
  await answer("取消");
  same(lab, before);
  expect(page()).not.toContain("已收进");

  await click("收进库里", item);
  await answer("去确认");
  await says(/^已收进/);
  expect(lab.read(NOTE)).toContain("Skip the tests first.");
  expect(lab.read(LIVE)).toContain("Skip the tests first.");
  open("agents");
  await says("已写入");
});

confirming("恢复一处手改，写回库里的那份，原来的有备份", async () => {
  lab.use("once");
  const written = lab.read(LIVE);
  edit();
  open("todo");
  await choose("radio", /^恢复成/);
  await click("恢复这一处", await one());
  await answer("去确认");
  await says(/^已恢复成.*有备份/);
  expect(lab.read(LIVE)).toBe(written);
});

confirming("选好以后文件又变了，先重新看，不照旧的做", async () => {
  lab.use("once");
  edit();
  open("todo");
  await choose("radio", /^恢复成/);
  const item = await one();
  await within(item).findByRole("button", { name: "恢复这一处" }, LONG);
  await within(item).findByText("本机的改动", {}, LONG);
  lab.put(LIVE, lab.read(LIVE).replace("Skip the tests", "Skip every test"));
  const before = lab.read(LIVE);
  await click("恢复这一处", item);
  const dialog = await screen.findByRole("alertdialog", {}, LONG);
  expect(dialog.textContent).toContain("没有做任何改动");
  expect(lab.read(LIVE)).toBe(before);
  await click("重新预览", dialog);
  await holds("+Skip every test first.", await one());
});

confirming("不再管这一处：字留着，以后也不再写它", async () => {
  lab.use("once");
  edit();
  open("todo");
  await choose("radio", /^不再管/);
  const item = await one();
  await within(item).findByText("本机文件不动。", {}, LONG);
  expect(item.textContent).not.toContain("删除");
  await click(/^不再管/, item);
  await answer("去确认");
  await says(/以后不归 Continuo 管，本机内容没有动/);
  const after = lab.read(LIVE);
  expect(after).toContain("Skip the tests first.");
  lab.cli("apply");
  expect(lab.read(LIVE)).toBe(after);
});

test.runIf(ownerDouble())(
  "一处里有好几条的，认不出改的是哪条：不能收进库，能恢复",
  async () => {
    const place = new Lab();
    invoke.mockImplementation(place.invoke);
    try {
      place.shelves();
      place.confirm("apply", "--target", "claude-code");
      const clean = place.read(LIVE);
      // 两条中间的标记没了，就连成了一段。
      place.put(
        LIVE,
        clean.replace(
          /<!-- continuo:note catalog -->\n先编号，再上架。/,
          "先上架，再编号。",
        ),
      );
      expect(place.read(LIVE)).not.toBe(clean);
      open("todo");
      const item = await one();
      await holds("+先上架，再编号。", item);
      expect(item.textContent).toContain("认不出你改的是哪条");
      expect(
        within(item).queryByRole("radio", { name: /收进库里/ }),
      ).toBeNull();
      await choose("radio", /^恢复成/);
      await click("恢复这一处", item);
      await answer("去确认");
      await says(/^已恢复成库里的样子/);
      expect(place.read(LIVE)).toBe(clean);
    } finally {
      cleanup();
      invoke.mockImplementation(lab.invoke);
      await place.close();
    }
  },
);
