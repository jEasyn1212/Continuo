// Taking over and giving the batch back in the App, against the real service (see
// `real.testing.tsx`). Both need the device owner, so this runs only with a CLI that has the
// owner test double; any other would show the real macOS dialog, and is never asked:
//   cargo build -p continuo-cli --target-dir DIR \
//     --features continuo-core/test-owner-auth,continuo-core/test-halfway
//   CONTINUO_TEST_CLI=DIR/debug/continuo npx vitest run src/machine/takeover.real.test.tsx
import { existsSync, mkdirSync, readlinkSync, symlinkSync } from "node:fs";
import path from "node:path";
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import {
  afterAll,
  afterEach,
  beforeAll,
  describe,
  expect,
  test,
  vi,
} from "vitest";
import { Lab, ownerDouble } from "../common/lab.testing";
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
} from "./real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const FILES = [".claude/CLAUDE.md", ".codex/AGENTS.md", ".hermes/SOUL.md"];
const [CLAUDE, CODEX, HERMES] = FILES;
const OTHER = "Changed by another program.\n";

describe.runIf(ownerDouble())("With the owner test double", () => {
  let lab: Lab;
  const files = () =>
    Object.fromEntries(FILES.map((file) => [file, lab.read(file)]));
  const calls = (method: string) => lab.sent.filter((s) => s.method === method);
  let original: Record<string, string>;
  beforeAll(async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.threeAgents();
    original = files();
    lab.keep("three");
    lab.use("three");
    const { plan } = lab.cli("call", "local.takeover_preview");
    await lab.confirmed("local.takeover", { plan });
    lab.keep("taken");
  });
  afterEach(cleanup);
  afterAll(() => lab.close());

  test("Three agents are taken over, and all given back exactly as they were", async () => {
    lab.use("three");
    await machine();
    await click("预览接管");
    const plan = await region("接管计划");
    for (const name of ["Claude Code", "Codex", "Hermes"])
      expect(plan.textContent).toContain(name);
    // Refused by macOS: said so, and nothing is different.
    lab.owner = "fail";
    await click("接管这 3 个");
    await answer("去确认");
    const refused = await screen.findByRole("alertdialog", {}, LONG);
    expect(refused.textContent).toContain("macOS 没有验证通过");
    await click("关闭", refused);
    same(lab, original);
    lab.owner = "pass";
    await click("接管这 3 个");
    await answer("去确认");
    await says(/^接管完成，写了 \d+ 个文件/);
    expect(files()).not.toEqual(original);

    await click("预览整批退回");
    const preview = await region("整批退回预览");
    await click("整批退回接管前", preview);
    await answer("取消");
    expect(files()).not.toEqual(original);
    await click("整批退回接管前");
    await answer("去确认");
    await says(/^已整批退回，恢复了 \d+ 个文件/);
    same(lab, original);
    // Tools a person runs by hand are never said to be started again.
    expect(page()).not.toContain("会重新启用");
    // Nothing is written there by itself; from each landing there are two ways back.
    await screen.findByRole("button", { name: "预览重新接管" }, LONG);
    expect(await screen.findAllByText("已退回接管", {}, LONG)).toHaveLength(3);
    await click(/^Hermes/);
    const hermes = await region("Hermes");
    await click("重新应用到这个 agent", hermes);
    await answer("取消");
    same(lab, original);
    await click("重新应用到这个 agent", hermes);
    await answer("去确认");
    await says(/^已写入 1 个文件/);
    await waitFor(
      () => expect(screen.getAllByText("已退回接管")).toHaveLength(2),
      LONG,
    );
    same(lab, { [CLAUDE]: original[CLAUDE], [CODEX]: original[CODEX] });
    await click(/^Codex/);
    await click("重新接管", await region("Codex"));
    await click("接管这 3 个");
    await answer("去确认");
    await says(/^接管完成，写了 \d+ 个文件/);
    await waitFor(() => expect(page()).not.toContain("已退回"), LONG);
  });

  test("Links of an older tool go only when chosen, and come back with the batch", async (ctx) => {
    lab.use("three");
    const { operations } = lab.cli("call", "system.describe");
    ctx.skip(
      !JSON.stringify(operations).includes("replace_links"),
      "this service does not take replace_links yet",
    );
    const skill = (says: string) =>
      `---\nname: fold\ndescription: Fold paper\n---\n${says}\n`;
    lab.put("old-hub/fold/SKILL.md", skill("The old way."));
    lab.reviewed({
      "skills/fold/SKILL.md": skill("The way of the library."),
      "sets/common.toml": 'title = "Paper"\nskills = ["fold"]\n',
    });
    const at = (dir: string) => path.join(lab.home, dir, "skills/fold");
    const old = path.join(lab.home, "old-hub/fold");
    for (const dir of [".claude", ".codex"]) {
      mkdirSync(path.dirname(at(dir)), { recursive: true });
      symlinkSync(old, at(dir));
    }
    await machine();
    await click("预览接管");
    const list = await region("旧链接");
    expect(list.textContent).toContain("有 2 个旧链接要你决定");
    await choose("checkbox", /fold/, 0);
    await says("已选 1 个，还有 1 个没决定");
    await click("全选");
    await click("接管这 3 个");
    await answer("去确认");
    await says(/^接管完成，写了 \d+ 个文件/);
    // Codex reads the library's from another folder.
    expect(existsSync(at(".codex"))).toBe(false);
    for (const dir of [".claude", ".agents"])
      expect(lab.read(`${dir}/skills/fold/SKILL.md`)).toContain("the library");
    // Only the links went.
    expect(lab.read("old-hub/fold/SKILL.md")).toBe(skill("The old way."));

    await click("预览整批退回");
    await click("整批退回接管前", await region("整批退回预览"));
    await answer("去确认");
    await says(/^已整批退回，恢复了/);
    for (const dir of [".claude", ".codex"])
      expect(readlinkSync(at(dir))).toBe(old);
  });

  test("A file changed since the takeover stays only when chosen, one by one", async () => {
    lab.use("taken");
    lab.put(CODEX, OTHER);
    lab.put(HERMES, OTHER);
    await machine();
    await click("预览整批退回");
    const preview = await region("整批退回预览");
    await within(preview).findAllByRole("checkbox", {}, LONG);
    const boxes = () =>
      within(preview).getAllByRole<HTMLInputElement>("checkbox");
    expect(boxes().map((box) => box.checked)).toEqual([false, false]);
    const go = () => screen.queryByRole("button", { name: "整批退回接管前" });
    await says("上面每一处都有了决定，才能整批退回。");
    expect(go()).toBeNull();
    await choose("checkbox", /AGENTS\.md/);
    await waitFor(
      () =>
        expect(
          calls("local.takeover_revert_preview").at(-1)!.params.keep,
        ).toHaveLength(1),
      LONG,
    );
    expect(boxes()).toHaveLength(2);
    expect(go()).toBeNull();
    await choose("checkbox", /SOUL\.md/);
    await click("整批退回接管前");
    await answer("去确认");
    await says(/^已整批退回，恢复了/);
    expect(page()).toContain("保留现状、以后不归 Continuo 管");
    same(lab, { [CLAUDE]: original[CLAUDE], [CODEX]: OTHER, [HERMES]: OTHER });
  });

  test("A revert cut short says so, and is finished after deciding about the file", async () => {
    lab.use("taken");
    await machine();
    await click("预览整批退回");
    await screen.findByRole("button", { name: "整批退回接管前" }, LONG);
    // It stops after its first write, always at the same place, and the file changes there.
    lab.midway(HERMES, OTHER);
    await click("整批退回接管前");
    await answer("去确认");
    await says("上次退回没有做完，两边的自动写入都停着");
    expect(page()).not.toContain("已整批退回");
    expect(lab.read(HERMES)).toBe(OTHER);
    expect(lab.read(".config/continuo/state/writer/journal.json")).not.toBe("");

    // Opened again later: it is still the first thing to settle, and nothing is chosen.
    await machine();
    await says("上次退回没有做完，两边的自动写入都停着");
    const [box] = await screen.findAllByRole<HTMLInputElement>(
      "checkbox",
      {},
      LONG,
    );
    expect(box.checked).toBe(false);
    // What is back already, what is not and what was changed.
    await says(/^\d+ 个已经是接管前的样子$/);
    expect(page()).toContain("SOUL.md");
    await choose("checkbox", /SOUL\.md/);
    await click("整批退回接管前");
    await answer("去确认");
    await says(/^已整批退回，恢复了/);
    same(lab, { ...original, [HERMES]: OTHER });
    await waitFor(() => expect(page()).not.toContain("退回没有做完"), LONG);
  });
});
