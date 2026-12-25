// The files of a skill, edited in the App against the real service: a script is added, stored,
// accepted on the sync page, found in every agent, changed and removed again.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { existsSync, lstatSync, statSync } from "node:fs";
import path from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";
import { answer, click, LONG, page, says } from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

/** Claude Code and Codex have a link, Hermes a copy. */
const AGENTS = [".claude", ".agents", ".hermes"];
const at = (home: string, file: string) =>
  path.join(lab.home, home, "skills/fold", file);
const texts = (file: string) =>
  AGENTS.map((home) =>
    existsSync(at(home, file)) ? lab.read(`${home}/skills/fold/${file}`) : null,
  );
const fill = async (label: string, value: string) => {
  const field = await screen.findByLabelText(label, {}, LONG);
  await act(async () => fireEvent.change(field, { target: { value } }));
};
/** A change is offered once its impact was worked out. */
async function change(name: string) {
  await waitFor(
    () =>
      expect(screen.getByRole("button", { name })).toHaveProperty(
        "disabled",
        false,
      ),
    LONG,
  );
  await click(name);
  await answer("去确认");
}
/** From the receipt to the sync page, where one answer is for every landing, and back. */
async function acceptAll() {
  await click("去同步页确认");
  await click("看过了，全部接受");
  await answer("去确认");
  await screen.findByRole("tab", { name: "等你处理" }, LONG);
  await click("知识库");
}

test.runIf(ownerDouble())(
  "A script is added, put to use, changed and removed in every agent",
  async () => {
    lab = new Lab();
    invoke.mockReset().mockImplementation(lab.invoke);
    lab.sevenLandings({
      "skills/fold/SKILL.md":
        "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折。\n",
      "sets/work.toml":
        'title = "工作"\nalways = ["catalog"]\nskills = ["fold"]\n',
    });
    const links = AGENTS.map((home) =>
      lstatSync(path.join(lab.home, home, "skills/fold")).isSymbolicLink(),
    );
    expect(links).toEqual([true, true, false]);

    render(<App />);
    await click("知识库");
    await click(/^fold/);
    await click("新增文件");
    await fill("新文件的内容", "#!/bin/sh\necho one\n");
    await fill("文件名", "skill.md");
    await says(/已经有「SKILL\.md」，只差大小写/);
    await fill("文件名", "scripts/run.sh");
    fireEvent.click(await screen.findByLabelText(/^可执行/));
    await says(/由 macOS 验证是你本人/);
    await change("保存");
    await says("scripts/run.sh 加进「fold」了");
    // Stored, and nowhere else yet.
    expect(texts("scripts/run.sh")).toEqual([null, null, null]);
    await acceptAll();
    const one = "#!/bin/sh\necho one\n";
    expect(texts("scripts/run.sh")).toEqual([one, one, one]);
    for (const home of AGENTS)
      expect(statSync(at(home, "scripts/run.sh")).mode & 0o111).not.toBe(0);

    await click("打开 scripts/run.sh");
    const two = "#!/bin/sh\necho two\n";
    await fill("scripts/run.sh 的内容", two);
    await fill("文件名", "bin/run.sh");
    await change("保存");
    await says("scripts/run.sh 改名为 bin/run.sh 了");
    expect(texts("scripts/run.sh")).toEqual([one, one, one]);
    await acceptAll();
    expect(texts("scripts/run.sh")).toEqual([null, null, null]);
    expect(texts("bin/run.sh")).toEqual([two, two, two]);

    await click("打开 bin/run.sh");
    await click("删除这个文件");
    await change("删除 bin/run.sh");
    await says("bin/run.sh 已经从「fold」里删掉");
    expect(texts("bin/run.sh")).toEqual([two, two, two]);
    await acceptAll();
    expect(texts("bin/run.sh")).toEqual([null, null, null]);
    expect(texts("SKILL.md").every(Boolean)).toBe(true);
    await click(/^fold/);
    await waitFor(() => expect(page()).not.toContain("bin/run.sh"), LONG);
  },
);
