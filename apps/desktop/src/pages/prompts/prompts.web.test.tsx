// 提示词页在浏览器里，接真实服务：网页桥、真的 CLI、临时 HOME。写到哪几个文件、别处也改过、
// 答复丢了、没开权限、要确认的、新建以后从 agent 那边看得到、改名删掉先说谁在用、只给某几家。
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { Lab } from "../../common/lab.testing";
import {
  browse,
  choose,
  click,
  fill,
  holds,
  LONG,
  menu,
  page,
  region,
  says,
} from "../../common/real.testing";

const ALL = { admin: true, writes: true };
let lab: Lab;
beforeEach(() => {
  localStorage.clear();
  lab = new Lab();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});
const calls = (method: string) => lab.sent.filter((s) => s.method === method);
const items = (where: HTMLElement) =>
  within(where)
    .getAllByRole("listitem")
    .map((li) => li.textContent!);
const list = () => region("提示词");
/** 换到另一条，点「写」。 */
async function write(title: string, change: (old: string) => string) {
  const row = await within(await list()).findByRole(
    "link",
    { name: new RegExp(title) },
    LONG,
  );
  row.click();
  await screen
    .findByRole("heading", { level: 2, name: title }, LONG)
    .catch(() => null);
  await choose("radio", /^写$/);
  await fill("正文", change);
}
/** 看改了哪几行，和会写到哪几个文件。 */
async function reach() {
  await click(/^看改了哪/);
  return screen.findByRole("list", { name: "会改的 agent 文件" }, LONG);
}

test("都列出来，没给谁的也在；能搜正文，加密的只有名字", async () => {
  lab.shelves();
  lab.sealed("diary");
  await browse(lab, ALL, "prompts");
  const names = async () =>
    [...(await list()).querySelectorAll("a[data-row]")].map(
      (a) => a.querySelector(".t, .mono")!.textContent!,
    );
  await waitFor(
    async () =>
      expect((await names()).sort()).toEqual(
        [
          ...["claude-code-instructions", "diary", "编目", "护栏"],
          ...["回信模板", "备用纸", "剪贴"],
        ].sort(),
      ),
    LONG,
  );
  await fill("找标题或正文", "还没想好");
  await waitFor(async () => expect(await names()).toEqual(["备用纸"]), LONG);
  await fill("找标题或正文", "");
  window.location.assign("#/prompts/diary");
  await says("加密过了，这里看不到内容");
  expect(document.querySelector("textarea")).toBeNull();
});

test("共用的写到 5 个文件，工作的写到 3 个，存了只动这几个", async () => {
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
  await browse(lab, ALL, "prompts");

  let before = state();
  const changed = () =>
    all.filter((file) => lab.read(file) !== before.get(file));
  await write("护栏", (old) => `${old}改完要跑一遍测试。\n`);
  await says("保存后会写进 7 份配置");
  const files = await reach();
  expect(
    items(files).map((row) => shared.find((file) => row.includes(file))),
  ).toEqual(shared);
  // 一个文件，三份配置在读。
  expect(files.textContent).toMatch(
    /读它的：Codex · 默认、Codex · 个人、Codex · 工作/,
  );
  const configs = screen.getByRole("list", { name: "会到哪几份配置" });
  expect(items(configs)).toHaveLength(7);
  expect(configs.textContent).toMatch(/每次都读的 \d+ → \d+ 字/);
  expect(changed()).toEqual([]);
  expect(calls("library.write")).toHaveLength(0);
  await click(/^保存/);
  await says("存好了");
  expect(calls("library.write")[0].params.plan).toMatch(/^[0-9a-f]{64}$/);
  expect(changed()).toEqual(shared);
  for (const file of shared)
    expect(lab.read(file)).toContain("改完要跑一遍测试。");

  before = state();
  await write("编目", (old) => `${old}登记日期。\n`);
  await says("保存后会写进 3 份配置");
  expect(
    items(await reach()).map((row) => work.find((file) => row.includes(file))),
  ).toEqual(work);
  await click(/^保存/);
  await waitFor(
    () => expect(lab.read("library/notes/catalog.md")).toContain("登记日期。"),
    LONG,
  );
  await says("存好了");
  expect(changed().sort()).toEqual([...work].sort());
});

test("别处也改过的绝不盖掉：两份都摆出来，选一份接着", async () => {
  lab.shelves();
  await browse(lab, ALL, "prompts");
  await write("备用纸", () => "我写的这一份。\n");
  await says("保存后只存着，没有配置要跟着改");
  lab.write("note", "spare", (old) =>
    old.replace("还没想好放哪。", "别处写的那一份。"),
  );
  await click(/^保存/);
  const dialog = await screen.findByRole("alertdialog", {}, LONG);
  expect(dialog.textContent).toContain("没有做任何改动");
  await click("重新预览", dialog);
  await holds("别处写的那一份。", await region("库里现在的"));
  await holds("我写的这一份。", await region("我写的"));
  expect(lab.read("library/notes/spare.md")).toContain("别处写的那一份。");
  expect(
    screen.getByRole<HTMLButtonElement>("button", { name: /^保存/ }).disabled,
  ).toBe(true);

  await click("留我写的，接着改");
  // 差异改成和对方写的比。
  await click(/^看改了哪/);
  await holds("−别处写的那一份。");
  await click(/^保存/);
  await says("存好了");
  expect(lab.read("library/notes/spare.md")).toBe(
    "---\ntitle: 备用纸\n---\n我写的这一份。\n",
  );
});

test("答复丢了不说没存：重新读过，发现已经存上了", async () => {
  lab.shelves();
  await browse(lab, ALL, "prompts");
  await write("备用纸", (old) => `${old}补一句。\n`);
  await says("保存后只存着，没有配置要跟着改");
  lab.lose = "library.write";
  await click(/^保存/);
  await says(/重新读过了，已经存上了/);
  expect(screen.queryByRole("button", { name: /^保存/ })).toBeNull();
  expect(calls("library.write")).toHaveLength(1);
  expect(lab.read("library/notes/spare.md")).toContain("补一句。");
});

test("只能看的网页：正文照样看，一个改的按钮都没有，说清怎么开", async () => {
  lab.shelves();
  await browse(lab, {}, "prompts/guardrails");
  await says("改动之前先看清现状。");
  expect(page()).toContain("--allow-writes --allow-admin");
  expect(document.querySelector("textarea")).toBeNull();
  for (const name of [/^新建/, /^改英文名/, /^删掉/, /^加密/])
    expect(screen.queryByRole("button", { name })).toBeNull();
  expect(screen.queryByRole("radio", { name: "写" })).toBeNull();
  expect(calls("library.preview")).toHaveLength(0);
});

test("要本机确认的在浏览器里存不了，写的还在，离开先问", async () => {
  lab.shelves();
  await browse(lab, ALL, "prompts");
  await write("编目", (old) => `${old}今天是 !\`date\`\n`);
  await says(/保存时要按指纹/);
  await click(/^看改了哪/);
  await holds("会运行的命令");
  await click(/^保存/);
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("还没有做任何改动");
  await click("知道了", dialog);
  await says(/按 ⌘R 重新读一遍/);
  expect(lab.read("library/notes/catalog.md")).not.toContain("date");
  const typed = () => document.querySelector("textarea")!.value;
  expect(typed()).toContain("!`date`");
  within(await list())
    .getByRole("link", { name: /护栏/ })
    .click();
  const ask = await screen.findByRole("alertdialog", {}, LONG);
  expect(ask.textContent).toContain("「编目」");
  await click("继续编辑", ask);
  expect(typed()).toContain("!`date`");
});

test("新建一条，给了谁，从那份配置那边看得到", async () => {
  lab.shelves();
  await browse(lab, ALL, "prompts");
  await click("新建提示词");
  await fill("标题", "下班");
  await fill("英文名", "Hand Over");
  await holds("只能用小写字母");
  await fill("英文名", "catalog");
  await holds("已经有");
  await fill("英文名", "handover");
  await fill("正文", "下班前写清楚做到哪。");
  await click(/^建好/);
  await waitFor(
    () =>
      expect(lab.read("library/notes/handover.md")).toBe(
        '---\ntitle: "下班"\n---\n下班前写清楚做到哪。\n',
      ),
    LONG,
  );
  await waitFor(
    () =>
      expect(
        lab.read("library/sets/common.toml") +
          lab.read("library/sets/work.toml"),
      ).toContain('"handover"'),
    LONG,
  );
  window.location.assign("#/agents/claude-code");
  await holds("下班前写清楚做到哪。");
  await holds("编目");
});

test("改名和删掉先说动到哪、谁在用，要确认的浏览器里做不了", async () => {
  lab.shelves();
  await browse(lab, ALL, "prompts/catalog");
  await says("先编号，再上架。");
  await menu(/^改英文名/);
  const rename = await screen.findByRole("dialog", { name: "改英文名" }, LONG);
  await fill("新的英文名", "numbering", rename);
  await holds("sets/work.toml", rename);
  await click("取消", rename);

  await menu(/^删掉/);
  const remove = await screen.findByRole(
    "dialog",
    { name: "删掉「编目」？" },
    LONG,
  );
  await holds("1 份配置不再读到它", remove);
  await holds("「工作」里的它", remove);
  expect(remove.textContent).toContain("catalog 不能再用");
  await click("删掉", remove);
  await waitFor(() => expect(page()).toContain("还没有做任何改动"), LONG);
  await click("知道了");
  expect(lab.read("library/notes/catalog.md")).toContain("先编号");
});

test("只给某几家：先看影响，存了也不动这一份里别的", async () => {
  lab.codex();
  // 没写标题，也没写什么时候读：本来没有的，存了也不会冒出来。
  lab.shelves({
    "notes/spare.md":
      "---\ntitle: 备用纸\ndescription: 折纸时用\n---\n还没想好放哪。\n",
    "sets/common.toml":
      'always = ["guardrails"]\non_demand = [{ note = "spare" }]\n\n[only.notes]\nspare = ["codex"]\n',
  });
  lab.reviewed({
    "layouts/default.toml":
      'title = "纸馆"\n\n[[targets]]\nid = "claude-code"\nagent = "claude-code"\nhome = "~/.claude"\nset = "work"\n\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\nset = "work"\n',
  });
  await browse(lab, ALL, "prompts/guardrails");
  await says("改动之前先看清现状。");
  const who = await waitFor(() => {
    const [found] = document.querySelectorAll<HTMLButtonElement>(".who");
    expect(found?.disabled).toBe(false);
    return found;
  }, LONG);
  who.click();
  const form = await screen.findByRole("dialog", { name: "给谁用" }, LONG);
  const codex = await within(form).findByRole<HTMLInputElement>(
    "checkbox",
    { name: /Codex/ },
    LONG,
  );
  codex.click();
  await within(form).findByText("从 1 份里拿掉", {}, LONG);
  await click("改好了", form);
  await waitFor(
    () =>
      expect(lab.read("library/sets/common.toml")).toMatch(
        /guardrails = \[\s*"claude-code",?\s*\]/,
      ),
    LONG,
  );
  const saved = lab.read("library/sets/common.toml");
  expect(saved).toMatch(/spare = \[\s*"codex",?\s*\]/);
  expect(saved).not.toMatch(/title|when/);
  await waitFor(
    () =>
      expect(document.querySelector(".who")!.textContent).toMatch(
        /给 ?Claude Code|Claude Code/,
      ),
    LONG,
  );
});
