// 知识库 against the real service: the Web bridge, the CLI and a temporary HOME.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { existsSync } from "node:fs";
import path from "node:path";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab } from "../common/lab.testing";

let lab: Lab;
beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  lab = new Lab();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});

// Every step starts a real process or Git; a busy machine takes several times as long.
const LONG = { timeout: 60_000 };
vi.setConfig({ testTimeout: 180_000, hookTimeout: 60_000 });
const panel = (name: string | RegExp) =>
  screen.findByRole("region", { name }, LONG);
const click = async (name: string | RegExp, where?: HTMLElement) => {
  const button = await (where ? within(where) : screen).findByRole(
    "button",
    { name },
    LONG,
  );
  await act(async () => fireEvent.click(button));
};
const type = async (label: string, change: (old: string) => string) => {
  const field = (await screen.findByLabelText(
    label,
    {},
    LONG,
  )) as HTMLTextAreaElement;
  await act(async () =>
    fireEvent.change(field, { target: { value: change(field.value) } }),
  );
};
const list = () => screen.findByRole("navigation", { name: "条目" }, LONG);
const calls = (method: string) => lab.sent.filter((s) => s.method === method);
async function open(permissions?: object) {
  await lab.open(permissions);
  render(<App />);
  await list();
}
/** Opens an entry and waits until its text can be edited. */
async function edit(title: string, change: (old: string) => string) {
  await click(title, await list());
  await panel(title);
  await type(`「${title}」的正文`, change);
}
/** The bar says what is not saved yet; the save button works only with a current impact. */
const save = async () => {
  const button = await screen.findByRole("button", { name: "保存" });
  await waitFor(
    () => expect((button as HTMLButtonElement).disabled).toBe(false),
    LONG,
  );
  await act(async () => fireEvent.click(button));
};
const items = (where: HTMLElement) =>
  within(where)
    .getAllByRole("listitem")
    .map((li) => li.textContent!);

test("Everything is listed by set, also what nobody uses; search and kinds narrow it", async () => {
  lab.shelves();
  lab.sealed("diary");
  await open();
  const nav = await list();
  await within(nav).findByRole("region", { name: "工作" }, LONG);
  await waitFor(
    () =>
      expect(
        within(nav)
          .getAllByRole("region")
          .map((g) => [
            g.getAttribute("aria-label"),
            ...within(g)
              .getAllByRole("button")
              .map((b) => b.textContent),
          ]),
      ).toEqual([
        ["共用", "护栏"],
        ["工作", "编目", "fold", "press"],
        ["个人", "回信模板", "剪贴"],
        ["别的技能需要的", "swatches第三方"],
        ["没放进任何组合", "claude-code-instructions", "diary加密", "备用纸"],
      ]),
    LONG,
  );
  // No layout of this library uses the personal set.
  expect(within(nav).getByText(/没有布局在用/).parentElement!.textContent).toBe(
    "个人 · 没有布局在用",
  );
  fireEvent.change(screen.getByLabelText("搜索条目"), {
    target: { value: "纸鹤" },
  });
  expect(
    within(nav)
      .getAllByRole("button")
      .map((b) => b.textContent),
  ).toEqual(["fold"]);
  fireEvent.change(screen.getByLabelText("搜索条目"), {
    target: { value: "" },
  });
  fireEvent.change(screen.getByLabelText("只看哪一类"), {
    target: { value: "mcp" },
  });
  expect(
    within(nav)
      .getAllByRole("button")
      .map((b) => b.textContent),
  ).toEqual(["press"]);
  await click("press", nav);
  await within(await panel("press")).findByDisplayValue(
    "https://press.paper.invalid/mcp",
    {},
    LONG,
  );
  fireEvent.change(screen.getByLabelText("只看哪一类"), {
    target: { value: "" },
  });

  // An encrypted entry has metadata and no text; a third-party one is read only.
  await click("diary加密", nav);
  const sealed = await panel("diary");
  await within(sealed).findByText(/整份加密了/, {}, LONG);
  expect(sealed.querySelector("textarea")).toBeNull();
  await click("swatches第三方", nav);
  const vendor = await panel("swatches");
  await within(vendor).findByText(/核对过的快照/, {}, LONG);
  expect(vendor.querySelector("textarea")).toBeNull();
  await click("看 default/references/pairs.md");
  await waitFor(
    () => expect(document.querySelector(".library-source")).toBeTruthy(),
    LONG,
  );
});

test("Shared text reaches 5 places and work text 3, and saving changes just those", async () => {
  lab.sevenLandings();
  const shared = [
    ...[".claude/CLAUDE.md", ".claude-personal/CLAUDE.md"],
    ...[".codex/AGENTS.md", ".hermes/SOUL.md"],
    ".hermes/profiles/mambo/SOUL.md",
  ];
  const work = [
    ...[".claude/CLAUDE.md", ".codex/work.config.toml"],
    ".hermes/SOUL.md",
  ];
  const all = [...new Set([...shared, ...work, ".codex/personal.config.toml"])];
  const state = () => new Map(all.map((file) => [file, lab.read(file)]));
  await open();

  let before = state();
  const changed = () =>
    all.filter((file) => lab.read(file) !== before.get(file));
  await edit("护栏", (old) => `${old}改完要跑一遍测试。\n`);
  await screen.findByText("还没保存 · 影响 5 处，涉及 7 个落点", {}, LONG);
  const files = screen.getByRole("list", { name: "会改的原生文件" });
  expect(
    items(files).map((row) => shared.find((file) => row.includes(file))),
  ).toEqual(shared);
  expect(files.textContent).toContain("+改完要跑一遍测试。");
  // One file, three readers.
  expect(files.textContent).toContain(
    "读它的落点：Codex、Codex · 个人、Codex · 工作",
  );
  const landings = screen.getByRole("list", { name: "受影响的落点" });
  expect(items(landings)).toHaveLength(7);
  expect(landings.textContent).toMatch(/常驻 \d+ → \d+ 字 · 索引 \d+ 字/);
  expect(changed()).toEqual([]);
  expect(calls("library.write")).toHaveLength(0);
  await save();
  const receipt = (await screen.findByText("「护栏」改好了", {}, LONG))
    .parentElement!;
  expect(receipt.textContent).toContain("已存到本机");
  expect(receipt.textContent).toContain("还没推送");
  expect(calls("library.write")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
  // Whatever the round wrote is among the five, and the receipt says so either way.
  expect(changed().every((file) => shared.includes(file))).toBe(true);
  expect(changed()).toContain(".claude/CLAUDE.md");
  if (changed().length < 5)
    expect(receipt.textContent).toContain("去同步页确认");

  before = state();
  await edit("编目", (old) => `${old}登记日期。\n`);
  await screen.findByText("还没保存 · 影响 3 处，涉及 3 个落点", {}, LONG);
  expect(
    items(screen.getByRole("list", { name: "会改的原生文件" })).map((row) =>
      work.find((file) => row.includes(file)),
    ),
  ).toEqual(work);
  await save();
  await screen.findByText("「编目」改好了", {}, LONG);
  for (const file of work) expect(lab.read(file)).toContain("登记日期。");
  expect(lab.read(".claude-personal/CLAUDE.md")).not.toContain("登记日期。");
  expect(lab.read(".codex/personal.config.toml")).not.toContain("登记日期。");
});

test("A text changed elsewhere is never overwritten: both are shown and one is chosen", async () => {
  lab.shelves();
  await open();
  await edit("备用纸", () => "我写的这一份。\n");
  await screen.findByText(/^还没保存 · 这台电脑上没有落点会受影响/, {}, LONG);
  lab.write("note", "spare", (old) =>
    old.replace("还没想好放哪。", "别处写的那一份。"),
  );
  await save();
  const dialog = await screen.findByRole("alertdialog", {}, LONG);
  expect(dialog.textContent).toContain("没有做任何改动");
  await click("重新预览", dialog);
  const theirs = await panel("库里现在的");
  expect(theirs.textContent).toContain("别处写的那一份。");
  expect((await panel("我写的")).textContent).toContain("我写的这一份。");
  expect(lab.read("library/notes/spare.md")).toContain("别处写的那一份。");
  expect(
    (screen.getByRole("button", { name: "保存" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);

  await click("留我写的，接着改");
  // The difference is now against what the other side wrote.
  await waitFor(
    () =>
      expect(document.querySelector(".library-live")!.textContent).toContain(
        "-别处写的那一份。",
      ),
    LONG,
  );
  await save();
  await screen.findByText("「备用纸」改好了", {}, LONG);
  expect(lab.read("library/notes/spare.md")).toBe(
    "---\ntitle: 备用纸\n---\n我写的这一份。\n",
  );
});

test("A lost answer is not called a failure: the text is read again and found saved", async () => {
  lab.shelves();
  await open();
  await edit("备用纸", (old) => `${old}补一句。\n`);
  await screen.findByText(/没有落点会受影响/, { selector: "strong" }, LONG);
  lab.lose = "library.write";
  await save();
  await screen.findByText("重新读过了：「备用纸」已经存到本机", {}, LONG);
  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
  expect(calls("library.write")).toHaveLength(1);
  expect(lab.read("library/notes/spare.md")).toContain("补一句。");
});

test("Read-only Web shows texts and offers no change", async () => {
  lab.shelves();
  await open({});
  await click("护栏", await list());
  const entry = await panel("护栏");
  await within(entry).findByText("改动之前先看清现状。", {}, LONG);
  expect(entry.textContent).toContain("--allow-writes --allow-admin");
  expect(entry.querySelector("textarea")).toBeNull();
  for (const name of ["新建", "放进组合", "删除", "改编号", "加密"])
    expect(screen.queryByRole("button", { name })).toBeNull();
  expect(calls("library.preview")).toHaveLength(0);
});

test("What needs a confirmation cannot be saved in a browser, and the draft stays", async () => {
  lab.shelves();
  await open();
  await edit("编目", (old) => `${old}今天是 !\`date\`\n`);
  await screen.findByText(/由 macOS 验证是你本人/, {}, LONG);
  expect(
    screen.getByRole("list", { name: "需要留意的影响" }).textContent,
  ).toContain("会运行的命令");
  await save();
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("还没有做任何改动");
  await click("知道了", dialog);
  await screen.findByText(/回到这里点「刷新」/);
  expect(lab.read("library/notes/catalog.md")).not.toContain("date");
  expect(
    (screen.getByLabelText("「编目」的正文") as HTMLTextAreaElement).value,
  ).toContain("!`date`");
  // Leaving asks first.
  await click("护栏", await list());
  const ask = await screen.findByRole("alertdialog");
  expect(ask.textContent).toContain("「编目」");
  await click("继续编辑", ask);
  expect(screen.getByLabelText("「编目」的正文")).toBeTruthy();
});

test("A script for a skill cannot be saved in a browser either, until it was confirmed elsewhere", async () => {
  lab.shelves();
  await open();
  await click(/^fold/, await list());
  const files = await panel("技能里的文件");
  await click("新增文件", files);
  const script = "#!/bin/sh\necho one\n";
  await type("新文件的内容", () => script);
  await type("文件名", () => "scripts/run.sh");
  await screen.findByText(/由 macOS 验证是你本人/, {}, LONG);
  await save();
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("还没有做任何改动");
  await click("知道了", dialog);
  await screen.findByText(/回到这里点「刷新」/);
  const there = path.join(lab.home, "library/skills/fold/scripts");
  expect(existsSync(there)).toBe(false);
  const typed = () =>
    screen.getByLabelText<HTMLTextAreaElement>("新文件的内容").value;
  expect(typed()).toBe(script);

  lab.reviewed({ "skills/fold/scripts/run.sh": script });
  await click("刷新");
  await screen.findByRole("button", { name: "打开 scripts/run.sh" }, LONG);
  expect(screen.queryByText(/回到这里点「刷新」/)).toBeNull();
  await within(files).findByText(/技能里已经有这个文件了/);
  expect(typed()).toBe(script);
});

test("A new text is created, put into a set, and then found from the agent's side", async () => {
  lab.shelves();
  await open();
  await click("新建");
  await type("标题", () => "交接");
  await type("编号（英文，用作文件名）", () => "Hand Over");
  await screen.findByText(/只能用小写字母/);
  await type("编号（英文，用作文件名）", () => "catalog");
  await screen.findByText(/已经有这个编号了/);
  await type("编号（英文，用作文件名）", () => "handover");
  await type("新条目的正文", () => "下班前写清楚做到哪。");
  await screen.findByText(/没有落点会受影响/, {}, LONG);
  await click("存进知识库");
  await panel("交接");
  expect(lab.read("library/notes/handover.md")).toBe(
    '---\ntitle: "交接"\n---\n下班前写清楚做到哪。\n',
  );
  const uses = await panel("用在哪");
  expect(uses.textContent).toContain("没有放进任何组合");
  await click("放进组合", uses);
  await act(async () =>
    fireEvent.change(within(uses).getByLabelText("组合"), {
      target: { value: "work" },
    }),
  );
  await within(uses).findByText(/涉及 1 个落点/, {}, LONG);
  await click("放进「工作」", uses);
  await screen.findByText("「交接」放进了「工作」", {}, LONG);
  expect(lab.read("library/sets/work.toml")).toMatch(
    /always = \[\s*"catalog",\s*"handover",?\s*\]/,
  );

  await click("看「Claude Code」读到的全部内容");
  const pieces = await screen.findByRole(
    "list",
    { name: "常驻正文，按顺序" },
    LONG,
  );
  await waitFor(() => expect(items(pieces)).toHaveLength(3), LONG);
  expect(items(pieces).map((p) => p.match(/来自「(.+?)」/)![1])).toEqual([
    "共用",
    "工作",
    "工作",
  ]);
  expect(items(pieces)[2]).toContain("下班前写清楚做到哪。");
  await click("打开「编目」");
  await panel("编目");
});

test("Deleting and renaming say first who uses the entry", async () => {
  lab.shelves();
  await open();
  await click("编目", await list());
  const manage = await panel("管理");
  await click("改编号", manage);
  await type("新编号（现在是 catalog）", () => "numbering");
  const changes = await within(manage).findByRole(
    "list",
    { name: "知识库里改的文件", hidden: true },
    LONG,
  );
  expect(changes.textContent).toContain("sets/work.toml");
  expect(manage.textContent).toContain("这一步要在本机确认");
  await click("取消", manage);

  await click("删除", manage);
  expect(manage.textContent).toContain("「编目」还在组合「工作」里用着");
  expect(manage.textContent).toContain("这个编号不能再用");
  await within(manage).findByText(/涉及 1 个落点/, {}, LONG);
  await click("删除「编目」", manage);
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("还没有做任何改动");
  await click("知道了", dialog);
  expect(lab.read("library/notes/catalog.md")).toContain("先编号");

  // Something else still needs this one: the service refuses, and the page says why first.
  await click("取消", manage);
  await click("swatches第三方", await list());
  const other = await panel("管理");
  await click("删除", other);
  expect(other.textContent).toContain("技能 fold 还需要它");
  await within(other).findByRole("alert", {}, LONG);
  expect(
    (
      within(other).getByRole("button", {
        name: "删除「swatches」",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
});

test("A set keeps an entry for some agents: the impact first, and nothing else of it is lost", async () => {
  lab.codex();
  // Neither a title nor a hint: what is not there does not come back as something else.
  lab.shelves({
    "notes/spare.md":
      "---\ntitle: 备用纸\ndescription: 折纸时用\n---\n还没想好放哪。\n",
    "sets/common.toml":
      'always = ["guardrails"]\non_demand = [{ note = "spare" }]\n\n[only.notes]\nspare = ["codex"]\n',
  });
  await open();
  await click("备用纸", await list());
  expect((await panel("用在哪")).textContent).toContain("只给 Codex");
  await click("护栏", await list());
  const uses = await panel("用在哪");
  const scope = "改「common」把它给哪些 agent";
  await click(scope, uses);
  const box = (name: string | RegExp) => within(uses).getByLabelText(name);
  const save = () =>
    within(uses).getByRole("button", { name: "保存范围" }) as HTMLButtonElement;
  await act(async () => fireEvent.click(box(/只给选中的 agent/)));
  await act(async () => fireEvent.click(box("Codex")));
  // Claude Code would lose it, which is for the person at this machine to confirm.
  await within(uses).findByText(/涉及 1 个落点/, {}, LONG);
  expect(uses.textContent).toContain("Claude Code");
  expect(uses.textContent).toContain("这一步要在本机确认");

  await act(async () => fireEvent.click(box("Claude Code")));
  await act(async () => fireEvent.click(box("Codex")));
  await within(uses).findByText(/没有落点会受影响/, {}, LONG);
  await waitFor(() => expect(save().disabled).toBe(false), LONG);
  await act(async () => fireEvent.click(save()));
  await screen.findByText("「common」现在只把「护栏」给 Claude Code", {}, LONG);
  const saved = lab.read("library/sets/common.toml");
  expect(saved).toMatch(/guardrails = \[\s*"claude-code",?\s*\]/);
  expect(saved).toMatch(/spare = \[\s*"codex",?\s*\]/);
  expect(saved).not.toMatch(/title|when/);
  await waitFor(
    () => expect(uses.textContent).toContain("只给 Claude Code"),
    LONG,
  );
});

test("A third-party skill shows its source without a network, and a source out of reach harms nothing", async () => {
  lab.shelves();
  await open({ admin: true, writes: true, network: true });
  await click("swatches第三方", await list());
  const source = await panel("来源和更新");
  expect(source.textContent).toContain(
    "https://press.paper.invalid/color-kit.git",
  );
  expect(source.textContent).toContain("提交 4fd7dc1342c2");
  expect(source.textContent).toContain("来源没有写明");
  const stored = lab.read("library/vendor/swatches/lock.toml");
  await type("看哪个分支", () => "paper");
  await click("看有没有新版本", source);
  const notice = await within(source).findByRole("alert", {}, LONG);
  expect(notice.textContent).toContain("或者来源没有「paper」分支");
  expect(notice.textContent).toContain("快照没有动，照常可用");
  expect(calls("vendor.preview_update")[0].params).toEqual({
    id: "swatches",
    branch: "paper",
  });
  expect(lab.read("library/vendor/swatches/lock.toml")).toBe(stored);
});
