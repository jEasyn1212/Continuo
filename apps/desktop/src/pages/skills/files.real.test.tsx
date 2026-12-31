// 自己的技能里的文件，接真实服务：加一个脚本，存好，在待处理里同意，每家 agent 里都有；再改内容、
// 改名、删掉，每一步都是同意了才换。
import { existsSync, lstatSync, statSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  choose,
  click,
  fill,
  holds,
  LONG,
  open,
  page,
  pick,
  says,
} from "../../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

/** Claude Code 和 Codex 是链接，Hermes 是一份副本。 */
const AGENTS = [".claude", ".agents", ".hermes"];
const at = (home: string, file: string) =>
  path.join(lab.home, home, "skills/fold", file);
const texts = (file: string) =>
  AGENTS.map((home) =>
    existsSync(at(home, file)) ? lab.read(`${home}/skills/fold/${file}`) : null,
  );
/** 在待处理里同意，全部配置一次答完。 */
async function accept() {
  // 文件先存好，页面后说完；这一页还有事没做完就重开，它会把地址改回来。
  await holds("份等你决定");
  open("todo");
  await click("换成新的", await pick(/fold/));
  await answer("去确认");
  await says("没有要你处理的事");
}
async function openFile(name: RegExp) {
  open("skills/fold");
  const files = await screen.findByRole(
    "navigation",
    { name: "这个技能的文件" },
    LONG,
  );
  const file = await within(files).findByRole("link", { name }, LONG);
  await act(async () => fireEvent.click(file));
}
/** 这个文件自己的菜单。 */
async function own(item: RegExp) {
  await click("这个文件");
  await act(async () =>
    fireEvent.click(screen.getByRole("menuitem", { name: item })),
  );
  return screen.findByRole("dialog", {}, LONG);
}

test.runIf(ownerDouble())(
  "加一个脚本，每家都用上；再改内容、改名、删掉",
  async () => {
    lab = new Lab();
    invoke.mockReset().mockImplementation(lab.invoke);
    lab.sevenLandings({
      "skills/fold/SKILL.md":
        "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折。\n",
      "sets/work.toml":
        'title = "工作"\nalways = ["catalog"]\nskills = ["fold"]\n',
    });
    expect(
      AGENTS.map((home) =>
        lstatSync(path.join(lab.home, home, "skills/fold")).isSymbolicLink(),
      ),
    ).toEqual([true, true, false]);

    open("skills/fold");
    await click("加一个文件");
    const add = await screen.findByRole("dialog", { name: "加一个文件" }, LONG);
    await fill("文件名", "skill.md", add);
    await holds("只差大小写", add);
    await fill("文件名", "scripts/run.sh", add);
    await choose("checkbox", /让 agent 能直接运行/);
    await click("去写内容", add);
    const one = "#!/bin/sh\necho one\n";
    await fill("scripts/run.sh 的内容", one);
    await says(/保存时要按指纹/);
    await click(/^加上/);
    await answer("去确认");
    await waitFor(
      () => expect(lab.read("library/skills/fold/scripts/run.sh")).toBe(one),
      LONG,
    );
    // 存进库了，别处还没有。
    expect(texts("scripts/run.sh")).toEqual([null, null, null]);
    await accept();
    expect(texts("scripts/run.sh")).toEqual([one, one, one]);
    for (const home of AGENTS)
      expect(statSync(at(home, "scripts/run.sh")).mode & 0o111).not.toBe(0);

    const two = "#!/bin/sh\necho two\n";
    await openFile(/run\.sh/);
    await fill("scripts/run.sh 的内容", two);
    await click(/^保存/);
    await answer("去确认");
    await says("存好了");
    expect(texts("scripts/run.sh")).toEqual([one, one, one]);
    const rename = await own(/^改名/);
    await fill("文件名", "bin/run.sh", rename);
    await click("改名", rename);
    await answer("去确认");
    await says("名字改好了");
    expect(texts("scripts/run.sh")).toEqual([one, one, one]);
    await accept();
    expect(texts("scripts/run.sh")).toEqual([null, null, null]);
    expect(texts("bin/run.sh")).toEqual([two, two, two]);

    await openFile(/run\.sh/);
    const remove = await own(/^删掉这个文件/);
    await click(/^删掉/, remove);
    await answer("去确认");
    await waitFor(
      () =>
        expect(
          existsSync(path.join(lab.home, "library/skills/fold/bin/run.sh")),
        ).toBe(false),
      LONG,
    );
    expect(texts("bin/run.sh")).toEqual([two, two, two]);
    await accept();
    expect(texts("bin/run.sh")).toEqual([null, null, null]);
    expect(texts("SKILL.md").every(Boolean)).toBe(true);
    open("skills/fold");
    await holds("先对折。");
    expect(page()).not.toContain("bin/run.sh");
  },
);
