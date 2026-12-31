// 换过去和全部还原，接真实服务。两样都要机主验证，所以只在带替身的 CLI 上跑，别的会弹出真的系统验证框：
//   cargo build -p continuo-cli --target-dir DIR \
//     --features continuo-core/test-owner-auth,continuo-core/test-halfway
//   CONTINUO_TEST_CLI=DIR/debug/continuo npx vitest run src/pages/settings/handover.real.test.tsx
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
import { Lab, ownerDouble } from "../../common/lab.testing";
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

const FILES = [".claude/CLAUDE.md", ".codex/AGENTS.md", ".hermes/SOUL.md"];
const [CLAUDE, CODEX, HERMES] = FILES;
const OTHER = "Changed by another program.\n";
const ALL = "全部还原到交接之前";

describe.runIf(ownerDouble())("带机主验证的替身", () => {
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
  const handover = () => open("settings/handover");
  /** 展开「看看会怎么变…」：没交接时是换过去的，交接了以后是还原的。 */
  const look = () => click("看看会怎么变…");

  test("三家一起换过去，一个字节不差地还原，再交给它", async () => {
    lab.use("three");
    handover();
    await look();
    const plan = await region("交接计划");
    for (const name of ["Claude Code", "Codex", "Hermes"])
      expect(plan.textContent).toContain(name);
    // macOS 没让过：照实说，什么都没变。
    lab.owner = "fail";
    await click(/换过去（3 份）/);
    await answer("去确认");
    const refused = await screen.findByRole("alertdialog", {}, LONG);
    expect(refused.textContent).toContain("macOS 没有验证通过");
    await click("关闭", refused);
    same(lab, original);
    lab.owner = "pass";
    await click(/换过去（3 份）/);
    await answer("去确认");
    await says(/^交接完成，写了 \d+ 个文件/);
    expect(files()).not.toEqual(original);

    await look();
    const preview = await region("全部还原预览");
    await click(ALL, preview);
    await answer("取消");
    expect(files()).not.toEqual(original);
    await click(ALL);
    await answer("去确认");
    await says(/^已全部还原，恢复了 \d+ 个文件/);
    same(lab, original);
    // 要人自己运行的工具，不说会替人重新启用。
    expect(page()).not.toContain("会重新启用");

    // 以后不自动写；每一份都有两条路回来。
    open("agents");
    expect(await screen.findAllByText("已还原", {}, LONG)).toHaveLength(3);
    open("agents/hermes/left");
    await click("重新写入");
    await answer("取消");
    same(lab, original);
    await click("重新写入");
    await answer("去确认");
    await says(/^写了 1 个文件/);
    open("agents");
    await waitFor(
      () => expect(screen.getAllByText("已还原")).toHaveLength(2),
      LONG,
    );
    same(lab, { [CLAUDE]: original[CLAUDE], [CODEX]: original[CODEX] });
    handover();
    await click("再交接一次");
    await click(/换过去（3 份）/);
    await answer("去确认");
    await says(/^交接完成，写了 \d+ 个文件/);
    open("agents");
    expect(await screen.findAllByText("已写入", {}, LONG)).toHaveLength(3);
    expect(page()).not.toContain("已还原");
  });

  /** 后台问不了人，为什么什么都没做。 */
  const refusal = (method: string): string => {
    try {
      lab.cli("call", method);
    } catch (failed) {
      return JSON.parse((failed as { stdout: string }).stdout).error.code;
    }
    throw new Error(`${method} went through`);
  };
  const radios = async (where: string | RegExp) =>
    within(await region(where)).findAllByRole<HTMLInputElement>(
      "radio",
      {},
      LONG,
    );
  const checked = async (where: string | RegExp) =>
    (await radios(where)).filter((one) => one.checked);
  const REVERT = "全部还原预览";
  const fate = async (file: RegExp, name: string) => {
    const group = await screen.findByRole("group", { name: file }, LONG);
    fireEvent.click(within(group).getByRole("radio", { name }));
  };

  test("放弃过记录的配置放回来以后，文件虽然已经对了，还是要再交接一次才归它写", async () => {
    lab.use("taken");
    const written = files();
    const layout = "layouts/default.toml";
    const three = lab.read(`library/${layout}`);
    const parts = three.split(/^(?=\[\[targets\]\])/m);
    // 写过什么读不出来了，它又离开了这一套。
    const config = ".config/continuo";
    const { landings } = JSON.parse(lab.read(`${config}/effective.json`));
    rmSync(path.join(lab.home, config, "state/texts", landings["claude-code"]));
    const others = parts.filter((p) => !p.includes('id = "claude-code"'));
    lab.reviewed({ [layout]: others.join("") });
    lab.cli("sync");
    handover();
    // 影响没读出来以前按不下去。
    await says("放弃记录后的影响");
    await click("放弃损坏记录");
    await answer("去确认");
    await says(/已放弃/);

    lab.reviewed({ [layout]: three });
    lab.cli("sync");
    open("agents/claude-code/left");
    await says(/重新交给 Continuo 后才会继续写/);
    await screen.findByRole("link", { name: "重新交接" }, LONG);
    handover();
    await click("再交接一次");
    await says(/的文件不用改，只是重新开始由 Continuo 管。$/);
    await click(/换过去（3 份）/);
    await answer("取消");
    await click(/换过去（3 份）/);
    await answer("去确认");
    await says(/^交接完成/);
    expect(files()).toEqual(written);
    await click("再交接一次");
    await says("没有要换的，agent 的文件已经和库一致。");

    // 以后又自己写了。
    const { targets: rows } = lab.cli("call", "local.status");
    const [{ id }] = rows
      .find((t: { target: string }) => t.target === "claude-code")
      .regions.flatMap((r: { candidates: { id: string }[] }) => r.candidates);
    lab.write("note", id, (old) => `${old}\nWrite it down.\n`);
    lab.cli("sync");
    expect(lab.read(CLAUDE)).toContain("Write it down.");
  });

  test("旧工具留下的链接勾了才移走，全部还原时一起回来", async () => {
    lab.use("three");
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
    handover();
    await look();
    const list = await region("旧链接");
    expect(list.textContent).toContain("有 2 个旧链接要你决定");
    await choose("checkbox", /fold/, 0);
    await says("已选 1 个，还有 1 个没决定");
    await click("全选");
    await click(/换过去（3 份）/);
    await answer("去确认");
    await says(/^交接完成，写了 \d+ 个文件/);
    // Codex 从另一个文件夹读库里的。
    expect(existsSync(at(".codex"))).toBe(false);
    for (const dir of [".claude", ".agents"])
      expect(lab.read(`${dir}/skills/fold/SKILL.md`)).toContain("the library");
    // 只移走了链接。
    expect(lab.read("old-hub/fold/SKILL.md")).toBe(skill("The old way."));

    await look();
    await click(ALL, await region(REVERT));
    await answer("去确认");
    await says(/^已全部还原，恢复了/);
    for (const dir of [".claude", ".codex"])
      expect(readlinkSync(at(dir))).toBe(old);
  });

  test("交接以后改过的文件，一个一个选留着还是换回去", async () => {
    lab.use("taken");
    lab.put(CODEX, OTHER);
    lab.put(HERMES, OTHER);
    handover();
    await look();
    expect(await checked(REVERT)).toHaveLength(0);
    expect(await radios(REVERT)).toHaveLength(4);
    const go = () => screen.queryByRole("button", { name: ALL });
    await says("上面列出的都处理好或者有了决定，才能全部还原。");
    expect(go()).toBeNull();
    await fate(/AGENTS\.md/, "留现在的");
    await waitFor(
      () =>
        expect(
          calls("local.takeover_revert_preview").at(-1)!.params.keep,
        ).toHaveLength(1),
      LONG,
    );
    expect(await checked(REVERT)).toHaveLength(1);
    expect(go()).toBeNull();
    await fate(/SOUL\.md/, "换回交接前的");
    await click(ALL);
    await answer("去确认");
    await says(/^已全部还原，恢复了/);
    expect(page()).toContain("保留现状、以后不归 Continuo 管");
    expect(page()).toMatch(/SOUL\.md 换回了交接前的.*换掉的内容在/);
    same(lab, { ...original, [CODEX]: OTHER });
  });

  test.each([
    ["留现在的", OTHER],
    ["换回交接前的", undefined],
  ])(
    "还原到一半停了就照实说，选好那个文件留哪份再做完：%s",
    async (choice, left) => {
      lab.use("taken");
      handover();
      await look();
      await screen.findByRole("button", { name: ALL }, LONG);
      // 写完最后一个文件才停，改的就是它；还没写到的，改了也不碍事。
      lab.midway(HERMES, OTHER, { writes: FILES.length });
      await click(ALL);
      await answer("去确认");
      await says("上次还原没有做完，两边都先不自动写");
      expect(page()).not.toContain("已全部还原");
      expect(lab.read(HERMES)).toBe(OTHER);
      const journal = ".config/continuo/state/writer/journal.json";
      expect(lab.read(journal)).not.toBe("");

      // 中间同步一次，三个文件都不写，那份记录也留着。
      const stopped = files();
      expect(refusal("sync.run")).toMatch(/^(journal_pending|blocked)$/);
      expect(files()).toEqual(stopped);
      expect(lab.read(journal)).not.toBe("");

      // 待处理也把它排在最前，别的按钮先按不了。
      open("todo");
      await holds("上次还原没有做完", await region("这一件"));

      // 以后再打开：还是第一件要收拾的，什么都没有替人选。
      handover();
      await says("上次还原没有做完，两边都先不自动写");
      expect(await checked(REVERT)).toHaveLength(0);
      // 哪些已经回去了，哪些先恢复，哪些还没有，哪个又被改过。
      await says(/^\d+ 个已经是交接前的样子$/);
      await says("上次写到一半停了，要先恢复这些文件");
      expect(page()).toContain("SOUL.md");
      expect(files()).toEqual(stopped);
      await fate(/SOUL\.md/, choice);
      await click(ALL);
      await answer("去确认");
      await says(/^已全部还原，恢复了/);
      same(lab, { ...original, ...(left && { [HERMES]: left }) });
      await waitFor(() => expect(page()).not.toContain("还原没有做完"), LONG);
    },
  );
});
