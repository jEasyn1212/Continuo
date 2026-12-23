// Switching layouts and an edit nobody can place, in the App against the real service.
import { existsSync, lstatSync, renameSync, symlinkSync } from "node:fs";
import path from "node:path";
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../common/lab.testing";
import {
  answer,
  choose,
  click,
  LONG,
  machine,
  page,
  region,
  says,
} from "./real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

/** The connection among what is written takes the owner of the machine. */
const confirming = test.runIf(ownerDouble());
const claude = (id: string, home: string) =>
  `\n[[targets]]\nid = "${id}"\nagent = "claude-code"\nhome = "${home}"\nset = "work"\n`;
const layout = (title: string, ...targets: string[]) =>
  `title = "${title}"\n\n[skills]\ninstall = "copy"\n${targets.join("")}`;
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});
/** The work texts, a skill and a connection written to `~/.claude`; two more folders wait. */
function written() {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
  lab.put(".claude-new/CLAUDE.md", "# new\n");
  lab.shelves();
  lab.reviewed({
    "layouts/moved.toml": layout(
      "搬家",
      claude("claude-code", "~/.claude-new"),
    ),
    "layouts/other.toml": layout("另一处", claude("second", "~/.claude-new")),
  });
  lab.confirm("apply", "--target", "claude-code");
}
const LIVE = ".claude/CLAUDE.md";
const NEW = ".claude-new/CLAUDE.md";
const FOLD = "skills/fold/SKILL.md";
async function switchTo(name: string) {
  await machine();
  await click(`预览切换到 ${name}`);
  const preview = await region("切换预览");
  await within(preview).findByText(/^接受以后会移除 \d+ 处/, {}, LONG);
  await click("切换到这个布局", preview);
  await answer("去确认");
  await says(`已换成「${name}」，agent 的文件还没有动`);
}
const card = (name: string) => screen.findByRole("article", { name }, LONG);

confirming(
  "A landing gets another folder: one decision writes there and removes here",
  async () => {
    written();
    const before = lab.read(LIVE);
    await switchTo("搬家");
    expect(lab.read(LIVE)).toBe(before);
    await says("这个落点换了目录，等你决定");
    expect(page()).toMatch(/fold 技能 换了位置，内容没变/);

    await click("去决定");
    const fold = await card("fold");
    expect(fold.textContent).toContain("换了位置，内容没变");
    expect(fold.textContent).toContain("会一起接受另外 4 项");
    await click("接受", fold);
    await answer("去确认");
    await says(/接受了，已经写到新的目录/);
    await says("没有要你处理的改动");
    expect(lab.read(NEW)).toContain("先编号，再上架。");
    expect(lab.read(`.claude-new/${FOLD}`)).toContain("先对折。");
    expect(lab.read(LIVE)).not.toContain("先编号");
    expect(() => lab.read(`.claude/${FOLD}`)).toThrow();
  },
);

confirming(
  "A landing leaves and another comes: one is decided, the other written at once",
  async () => {
    written();
    await switchTo("另一处");
    await click("去决定");
    // The same entries wait twice: to be removed there, and to be written here.
    const going = (
      await screen.findAllByRole("article", { name: "fold" }, LONG)
    ).find((c) => c.textContent!.includes("会从这个 agent 里移除"))!;
    expect(going.textContent).toContain("知识库不受影响");
    await click("接受", going);
    await answer("去确认");
    await says(/接受了，已经从本机移除/);
    expect(lab.read(LIVE)).not.toContain("先编号");
    expect(() => lab.read(`.claude/${FOLD}`)).toThrow();
    expect(lab.read("library/notes/catalog.md")).toContain("先编号");
    expect(lab.read(NEW)).toBe("# new\n");

    await says(/有还没写过的落点/);
    await click("去本机应用");
    await click("写入到这个 agent");
    await answer("去确认");
    await says(/已写入 \d+ 个文件/);
    expect(lab.read(NEW)).toContain("先编号，再上架。");
  },
);

confirming(
  "A folder left behind and then replaced by a link is let go of, the link stays",
  async () => {
    written();
    const fold = path.join(lab.home, ".claude/skills/fold");
    lab.put(".claude/skills/fold/mine.txt", "mine\n");
    await switchTo("另一处");
    await click("去决定");
    const going = (
      await screen.findAllByRole("article", { name: "fold" }, LONG)
    ).find((c) => c.textContent!.includes("mine.txt"))!;
    await click("接受", going);
    await answer("去确认");
    await says(/接受了/);
    renameSync(fold, path.join(lab.home, "aside"));
    symlinkSync(path.join(lab.home, "aside"), fold);

    await click("去本机应用");
    const left = await region("claude-code 留下的内容");
    const list = await within(left).findByRole(
      "list",
      { name: "现在看不到的" },
      LONG,
    );
    expect(list.children).toHaveLength(1);
    expect(left.textContent).not.toContain("手改过");
    await click("不再管理这一处", list);
    await within(list).findByText(/文件和链接都不动/);
    await click("不再管理这一处", list);
    await answer("去确认");
    await says(/这一处以后不归 Continuo 管/);
    expect(lstatSync(fold).isSymbolicLink()).toBe(true);
    expect(lab.read("aside/mine.txt")).toBe("mine\n");
    expect(lab.read("aside/SKILL.md")).toContain("先对折。");
    await waitFor(
      () => expect(screen.queryByText(/现在看不到/)).toBeNull(),
      LONG,
    );
  },
);

confirming(
  "A folder with the person's file stays, and goes once that is moved away",
  async () => {
    written();
    const own = path.join(lab.home, ".claude/skills/fold/mine.txt");
    lab.put(".claude/skills/fold/mine.txt", "mine\n");
    await switchTo("另一处");
    await click("去决定");
    const going = (
      await screen.findAllByRole("article", { name: "fold" }, LONG)
    ).find((c) => c.textContent!.includes("mine.txt"))!;
    await click("接受", going);
    await answer("去确认");
    await says(/接受了/);
    await click("去本机应用");
    const left = await region("离开布局后留下的内容");
    expect(left.textContent).toContain("整个文件夹都会留下");
    expect(left.textContent).toContain("mine.txt 不是 Continuo 写的");
    expect(
      within(left).queryByRole("button", { name: "移除这些内容" }),
    ).toBeNull();

    renameSync(own, path.join(lab.home, "mine.txt"));
    await click("刷新");
    await click("移除这些内容", left);
    await answer("取消");
    expect(lab.read(`.claude/${FOLD}`)).toContain("先对折。");
    await click("移除这些内容", left);
    await answer("去确认");
    await says("已移除，原来的内容有备份");
    expect(existsSync(path.dirname(own))).toBe(false);
    expect(lab.read("mine.txt")).toBe("mine\n");
    await click("知道了", left);

    const past = await region("最近移除的");
    await waitFor(
      () =>
        expect(
          screen.queryByRole("region", { name: "claude-code 留下的内容" }),
        ).toBeNull(),
      LONG,
    );
    await click("预览退回", past);
    // Only plain text comes back, so the preview was all there is to ask.
    await click("退回这次移除", past);
    await says(/^已退回，写回了/);
    expect(lab.read(`.claude/${FOLD}`)).toContain("先对折。");
    await region("claude-code 留下的内容");
  },
);

confirming(
  "An edit in a place several entries share is restored or left alone",
  async () => {
    written();
    const clean = lab.read(LIVE);
    // Without the mark between them the two texts are one.
    lab.put(
      LIVE,
      clean.replace(
        /<!-- continuo:note catalog -->\n先编号，再上架。/,
        "先上架，再编号。",
      ),
    );
    await machine();
    const box = await region(/^处理 .*CLAUDE\.md$/);
    await within(box).findByText("+先上架，再编号。", {}, LONG);
    expect(box.textContent).toContain("认不出手改的是哪一条");
    expect(within(box).queryByRole("radio", { name: /收进知识库/ })).toBeNull();
    await choose("radio", /恢复成知识库的样子/);
    await within(box).findByText("本机文件会改", {}, LONG);
    await click("恢复这一处", box);
    await answer("去确认");
    await says(/已恢复成知识库的样子/);
    expect(lab.read(LIVE)).toBe(clean);
  },
);
