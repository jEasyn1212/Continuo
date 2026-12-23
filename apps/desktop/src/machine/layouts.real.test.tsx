// Switching layouts and an edit nobody can place, in the App against the real service.
import { cleanup, screen, within } from "@testing-library/react";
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
    expect(fold.textContent).toContain("一起等着的 5 项会同时生效");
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
