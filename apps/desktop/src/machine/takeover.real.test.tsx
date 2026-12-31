// Taking over and giving the batch back in the App, against the real service (see
// `real.testing.tsx`). Both need the device owner, so this runs only with a CLI that has the
// owner test double; any other would show the real macOS dialog, and is never asked:
//   cargo build -p continuo-cli --target-dir DIR \
//     --features continuo-core/test-owner-auth,continuo-core/test-halfway
//   CONTINUO_TEST_CLI=DIR/debug/continuo npx vitest run src/machine/takeover.real.test.tsx
import {
  existsSync,
  mkdirSync,
  readlinkSync,
  rmSync,
  symlinkSync,
} from "node:fs";
import path from "node:path";
import {
  cleanup,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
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
} from "../common/real.testing";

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

  /** Why the background, which cannot ask anybody, does nothing. */
  const refusal = (method: string): string => {
    try {
      lab.cli("call", method);
    } catch (failed) {
      return JSON.parse((failed as { stdout: string }).stdout).error.code;
    }
    throw new Error(`${method} went through`);
  };
  // Only those of the preview: the page asks about local edits with radios too.
  const radios = async () =>
    within(await region("整批退回预览")).findAllByRole<HTMLInputElement>(
      "radio",
      {},
      LONG,
    );
  const fate = async (file: RegExp, name: string) => {
    const group = await screen.findByRole("group", { name: file }, LONG);
    fireEvent.click(within(group).getByRole("radio", { name }));
  };

  test("A landing given up and put back is taken over again, though its file is right already", async () => {
    lab.use("taken");
    const written = files();
    const layout = "layouts/default.toml";
    const three = lab.read(`library/${layout}`);
    const parts = three.split(/^(?=\[\[targets\]\])/m);
    // What was written there cannot be read any more, and it leaves the layout.
    const config = ".config/continuo";
    const { landings } = JSON.parse(lab.read(`${config}/effective.json`));
    rmSync(path.join(lab.home, config, "state/texts", landings["claude-code"]));
    const others = parts.filter((p) => !p.includes('id = "claude-code"'));
    lab.reviewed({ [layout]: others.join("") });
    lab.cli("sync");
    await machine();
    // Not to be clicked before its preview is there.
    await says("放弃记录后的影响");
    await click("放弃损坏记录");
    await answer("去确认");
    await says(/已放弃/);

    lab.reviewed({ [layout]: three });
    lab.cli("sync");
    await machine();
    await click(/^Claude Code/);
    const claude = await region("Claude Code");
    await within(claude).findByText(/要重新接管才会继续写/, {}, LONG);
    await click("重新接管", claude);
    await says(/的文件不用改，只是重新开始由 Continuo 管。$/);
    await click("接管这 3 个");
    await answer("取消");
    await click("接管这 3 个");
    await answer("去确认");
    await says(/^接管完成/);
    await waitFor(() => expect(page()).not.toContain("需要重新接管"), LONG);
    expect(files()).toEqual(written);
    await click("再接管一次");
    await says("没有要换的，agent 的文件已经和知识库一致。");

    // It is written again by itself.
    const { targets: rows } = lab.cli("call", "local.status");
    const [{ id }] = rows
      .find((t: { target: string }) => t.target === "claude-code")
      .regions.flatMap((r: { candidates: { id: string }[] }) => r.candidates);
    lab.write("note", id, (old) => `${old}\nWrite it down.\n`);
    lab.cli("sync");
    expect(lab.read(CLAUDE)).toContain("Write it down.");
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

  test("A file changed since the takeover stays or goes back as chosen, one by one", async () => {
    lab.use("taken");
    lab.put(CODEX, OTHER);
    lab.put(HERMES, OTHER);
    await machine();
    await click("预览整批退回");
    expect((await radios()).filter((one) => one.checked)).toHaveLength(0);
    expect(await radios()).toHaveLength(4);
    const go = () => screen.queryByRole("button", { name: "整批退回接管前" });
    await says("上面列出的都处理好或者有了决定，才能整批退回。");
    expect(go()).toBeNull();
    await fate(/AGENTS\.md/, "留现在的");
    await waitFor(
      () =>
        expect(
          calls("local.takeover_revert_preview").at(-1)!.params.keep,
        ).toHaveLength(1),
      LONG,
    );
    expect((await radios()).filter((one) => one.checked)).toHaveLength(1);
    expect(go()).toBeNull();
    await fate(/SOUL\.md/, "换回接管前的");
    await click("整批退回接管前");
    await answer("去确认");
    await says(/^已整批退回，恢复了/);
    expect(page()).toContain("保留现状、以后不归 Continuo 管");
    expect(page()).toMatch(/SOUL\.md 换回了接管前的.*换掉的内容在/);
    same(lab, { ...original, [CODEX]: OTHER });
  });

  test.each([
    ["留现在的", OTHER],
    ["换回接管前的", undefined],
  ])(
    "A revert cut short says so, and is finished after choosing for the file: %s",
    async (choice, left) => {
      lab.use("taken");
      await machine();
      await click("预览整批退回");
      await screen.findByRole("button", { name: "整批退回接管前" }, LONG);
      // It stops once the last of the files is written, and that one changes. One it had not
      // come to would be in nobody's way.
      lab.midway(HERMES, OTHER, { writes: FILES.length });
      await click("整批退回接管前");
      await answer("去确认");
      await says("上次退回没有做完，两边的自动写入都停着");
      expect(page()).not.toContain("已整批退回");
      expect(lab.read(HERMES)).toBe(OTHER);
      const journal = ".config/continuo/state/writer/journal.json";
      expect(lab.read(journal)).not.toBe("");

      // A sync in between writes to none of them and leaves the journal.
      const stopped = files();
      expect(refusal("sync.run")).toMatch(/^(journal_pending|blocked)$/);
      expect(files()).toEqual(stopped);
      expect(lab.read(journal)).not.toBe("");

      // Opened again later: it is still the first thing to settle, and nothing is chosen.
      await machine();
      await says("上次退回没有做完，两边的自动写入都停着");
      expect((await radios()).filter((one) => one.checked)).toHaveLength(0);
      // What is back already, what goes back first, what is not and what was changed.
      await says(/^\d+ 个已经是接管前的样子$/);
      await says("上次写到一半停了，要先恢复这些文件");
      expect(page()).toContain("SOUL.md");
      expect(files()).toEqual(stopped);
      await fate(/SOUL\.md/, choice);
      await click("整批退回接管前");
      await answer("去确认");
      await says(/^已整批退回，恢复了/);
      same(lab, { ...original, ...(left && { [HERMES]: left }) });
      await waitFor(() => expect(page()).not.toContain("退回没有做完"), LONG);
    },
  );
});
