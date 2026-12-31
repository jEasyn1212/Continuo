// Releasing a secret and taking it back in the App against the real service: Codex and its
// profiles read one `config.toml`, and the connection in it starts a program.
import { chmodSync, mkdirSync, rmSync, symlinkSync } from "node:fs";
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
import { Lab, ownerDouble } from "../common/lab.testing";
import {
  answer,
  click,
  LONG,
  machine,
  page,
  region,
  says,
} from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

type Json = Record<string, any>;
const CONFIG = ".codex/config.toml";
const VALUE = "paper-crane-0123456789-value";

/** The connection of Codex and its secret are in the library, and still in its own file. */
async function stored() {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
  lab.codex();
  for (const profile of ["work", "personal"])
    lab.put(`.codex/${profile}.config.toml`, 'model = "x"\n');
  lab.put(
    CONFIG,
    `[mcp_servers.fold]\ncommand = "fold-mcp"\n\n[mcp_servers.fold.env]\nPAPER_TOKEN = "${VALUE}"\n`,
  );
  lab.privateLibrary();
  program("fold");
  const sources = [{ agent: "codex", root: "~/.codex" }];
  const preview = async (params: Json) =>
    ((await lab.invoke("api_call", { method: "import.batch_preview", params }))
      .data as Json)!;
  const { items } = await preview({ sources });
  const fold = items.find((i: Json) => i.kind === "mcp");
  const secrets = Object.fromEntries(
    fold.secrets.map((field: Json) => [field.key, "encrypted"]),
  );
  const params = {
    sources,
    choices: { [fold.key]: { id: "fold", set: "work", secrets } },
  };
  await lab.confirmed("import.batch_commit", {
    ...params,
    preview: (await preview(params)).digest,
  });
}
/** The work profile has the connection; Codex itself and the personal one only read the file. */
async function desk() {
  await stored();
  lab.reviewed({
    "sets/personal.toml": 'title = "个人"\n',
    "layouts/default.toml":
      'title = "纸馆"\n\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\nnative_profiles = { work = "work", personal = "personal" }\n',
  });
  // A machine without the connection yet.
  lab.put(CONFIG, 'model = "paper"\n');
  lab.cli("sync");
}
/** Which program `fold-mcp` is on this machine, for every Codex landing. */
function program(name: string) {
  lab.put(`bin/${name}`, "#!/bin/sh\n");
  const at = path.join(lab.home, "bin", name);
  chmodSync(at, 0o700);
  lab.put(
    ".config/continuo/programs.toml",
    ["codex", "codex/work", "codex/personal"]
      .map((id) => `[programs."${id}"]\nfold-mcp = ${JSON.stringify(at)}\n`)
      .join(""),
  );
}
/** The row of the connection, on the sync page as it is read now. */
async function row(name = "fold") {
  await machine();
  await click("同步");
  const tab = await screen.findByRole("tab", { name: /^设备与密钥/ }, LONG);
  await act(async () => fireEvent.click(tab));
  await click("放行和移除");
  return (await screen.findByText(name, { selector: "small" }, LONG)).closest(
    "li",
  )!;
}

test.runIf(ownerDouble())(
  "A released secret says who reads it, when it no longer holds, and is taken back",
  async () => {
    await desk();
    lab.confirm("apply", "--target", "codex/work");
    const first = await row();
    // The personal one is not on this machine yet.
    expect(first.textContent).toMatch(/codex 也读得到这个文件/i);
    expect(first.textContent).not.toContain("个人");
    await click("放行", first);
    await answer("去确认");
    await says(/可以在这台电脑上给 .*work.* 用了/);
    expect(lab.read(CONFIG)).toContain(VALUE);

    // One more reader: the value is taken out again, and going back does not return it.
    await machine();
    await click(/Codex · 个人/);
    const plan = await region("写入预览");
    expect(plan.textContent).toMatch(/再允许一次/);
    await click(/^写入/, plan);
    await answer("去确认");
    await says(/已写入/);
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    await click("预览退回", await region("回滚"));
    const back = await region("退回以后还要你自己做");
    expect(back.textContent).toContain("再允许一次");

    const second = await row();
    // The names of the landings come with an answer of their own.
    await within(second).findByText(/个人.*也读得到这个文件/, {}, LONG);
    await click("放行", second);
    await answer("去确认");
    await says(/用了，已经写进配置文件/);
    expect(lab.read(CONFIG)).toContain(VALUE);

    program("other");
    const third = await row();
    expect(third.textContent).toMatch(/密钥还在里面.*放行已失效/);
    within(third).getByRole("button", { name: "重新放行" });
    await click("现在就收回", third);
    await answer("去确认");
    await says(/收回了，配置文件里不再有它的密钥/);
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    expect(page()).toContain("要再用就重新放行");
    // Read again: not released, and nothing of it is left.
    await screen.findByRole("button", { name: "放行" }, LONG);
    expect(page()).not.toContain("原来的密钥还在");
  },
);

/** A second connection with the same secret, and how often the file has its value. */
async function two() {
  await desk();
  lab.reviewed({
    "mcp/crane.toml": lab.read("library/mcp/fold.toml"),
    "sets/work.toml": lab
      .read("library/sets/work.toml")
      .replace(/^mcp = \[[^\]]*\]/m, 'mcp = ["crane", "fold"]'),
  });
  lab.cli("sync");
  lab.confirm("apply", "--target", "codex/work");
  const held = () => lab.read(CONFIG).split(VALUE).length - 1;
  expect(lab.read(CONFIG)).toContain("mcp_servers.crane");
  expect(held()).toBe(0);
  return held;
}

test.runIf(ownerDouble())(
  "What a new recovery passphrase ended is released again in one go",
  async () => {
    const held = await two();
    for (const name of ["crane", "fold"]) {
      await click("放行", await row(name));
      await answer("去确认");
      await says(new RegExp(`给 .*work.* 的 ${name} 用了`));
    }
    lab.recovery();

    await row();
    const lapsed = await region("要放行的连接");
    expect(lapsed.textContent).toContain("有 2 条连接的放行失效了");
    const crane = within(lapsed).getByRole("checkbox", { name: /^crane/ });
    await act(async () => fireEvent.click(crane));
    within(lapsed).getByRole("button", { name: "重新放行这 1 条" });
    await act(async () => fireEvent.click(crane));
    await click("重新放行这 2 条", lapsed);
    await answer("去确认");
    await says(/重新放行了 2 条，已经写进配置文件/);
    expect(held()).toBe(2);
    for (const name of ["crane", "fold"])
      within(await row(name)).getByText("已放行");
    expect(screen.queryByRole("region", { name: "要放行的连接" })).toBeNull();
  },
);

test.runIf(ownerDouble())(
  "What a reverted takeover took back is ticked, the others are not, and what is not pushed is synced from there",
  async () => {
    const held = await two();
    // A takeover wants every agent of this machine in the layout.
    lab.reviewed({
      "layouts/default.toml": `${lab.read("library/layouts/default.toml")}\n[[targets]]\nid = "claude-code"\nagent = "claude-code"\nhome = "~/.claude"\nset = "personal"\n`,
    });
    lab.cli("sync");
    const release = async (label: string) => {
      const part = await region("要放行的连接");
      await click(label, part);
      await answer("去确认");
    };
    const gone = () =>
      waitFor(() => {
        const part = screen.queryByRole("region", { name: "要放行的连接" });
        expect(part).toBeNull();
      }, LONG);
    const boxes = async () =>
      within(await region("要放行的连接"))
        .getAllByRole<HTMLInputElement>("checkbox")
        .map((box) => box.checked);
    const takeover = async () => {
      const { plan, ...left } = lab.cli("call", "local.takeover_preview");
      expect(left.blockers).toEqual([]);
      const done = await lab.confirmed("local.takeover", { plan });
      return (done as Json).batch_id;
    };
    const batch = await takeover();

    // Nobody released any: each says where it goes, and none is ticked.
    await row();
    const first = await region("要放行的连接");
    expect(first.textContent).toMatch(/有 2 条连接还没有放行/);
    expect(first.textContent).toMatch(/交给：.*bin\/fold/);
    expect(first.textContent).toMatch(/写到：.*\.codex\/config\.toml/);
    expect(first.textContent).toMatch(/没有这条连接、但也读得到密钥/);
    expect(await boxes()).toEqual([false, false, false]);
    const crane = within(first).getByRole("checkbox", { name: /^crane/ });
    await act(async () => fireEvent.click(crane));
    await release("放行这 1 条");
    await says(/放行了 1 条，已经写进配置文件/);
    expect(held()).toBe(1);

    await lab.confirmed("local.takeover_revert", { batch });
    await takeover();
    expect(held()).toBe(0);
    await row();
    const again = await region("要放行的连接");
    expect(again.textContent).toMatch(/以前允许过，整批还原/);
    expect(await boxes()).toEqual([false, true, false]);
    await act(async () =>
      fireEvent.click(within(again).getByRole("checkbox", { name: /^全选/ })),
    );
    await release("放行这 2 条");
    await says(/放行了 2 条，已经写进配置文件/);
    expect(held()).toBe(2);
    await gone();

    // An edit that is not in the private repository yet: one sync from here settles it.
    lab.reviewed({ "notes/fresh.md": "---\ntitle: 新\n---\n新的一条。\n" });
    await row();
    await says(/这台电脑上有改动还没同步，放行现在说不准/);
    await click("先同步");
    await waitFor(
      () => expect(screen.queryByRole("button", { name: "先同步" })).toBeNull(),
      LONG,
    );
    within(await row("crane")).getByText("已放行");
    expect(held()).toBe(2);
  },
);

test.runIf(ownerDouble())(
  "One secret of two connections is released and taken back for each by itself",
  async () => {
    const held = await two();

    await click("放行", await row("crane"));
    await answer("去确认");
    await says(/给 .*work.* 的 crane 用了/);
    expect(held()).toBe(1);
    await click("放行", await row("fold"));
    await answer("去确认");
    await says(/给 .*work.* 的 fold 用了/);
    expect(held()).toBe(2);

    await click("收回", await row("crane"));
    await answer("去确认");
    await says(/work.* 用不了 crane 了/);
    expect(held()).toBe(1);
    // The other connection has the same secret.
    expect(page()).toMatch(/已经换回密钥的名字。[^。]*还留在文件里，没有动/);
    expect(page()).not.toContain("配置文件里不再有它的密钥");
    within(await row("fold")).getByText("已放行");

    // Edited by hand: the page names the line, and only the secret is taken out.
    lab.put(
      CONFIG,
      lab
        .read(CONFIG)
        .replace(/(\[mcp_servers\.fold\]\n)/, '$1args = ["--mine"]\n'),
    );
    const edited = await row("fold");
    expect(edited.textContent).toMatch(
      /被手工改过，第 \d+ 行还有允许使用的密钥/,
    );
    expect(edited.textContent).not.toMatch(/命令行|在等决定/);
    within(edited).getByText("被手工改过，密钥还在");
    await click("收回", edited);
    await answer("去确认");
    await says(/备份里还有旧的密钥/);
    expect(held()).toBe(0);
    expect(lab.read(CONFIG)).toContain("--mine");
  },
);

/** Connections that start programs of this machine in several ways; nothing here is ever run. */
async function programs(...all: string[]) {
  await desk();
  const tool = (at: string, link?: string) => {
    lab.put(link ?? at, "#!/bin/sh\nexit 1\n");
    chmodSync(path.join(lab.home, link ?? at), 0o755);
    if (link) {
      mkdirSync(path.dirname(path.join(lab.home, at)), { recursive: true });
      symlinkSync(path.join(lab.home, link), path.join(lab.home, at));
    }
    return path.join(lab.home, at);
  };
  const at = {
    // What a package manager installs: a link to the version there is now.
    linked: tool(".local/bin/paper-scan", "cellar/1/paper-scan"),
    other: tool(".bun/bin/paper-scan"),
    lamp: tool(".cargo/bin/paper-lamp"),
    hidden: tool("tools/paper-press"),
  };
  const fold = lab.read("library/mcp/fold.toml");
  const starts = (command: string, ...args: string[]) =>
    fold.replace(
      /^command = .*$/m,
      `command = ${JSON.stringify(command)}\nargs = ${JSON.stringify(args)}`,
    );
  lab.reviewed({
    "mcp/scan.toml": starts("paper-scan", "-y", "@paper/scan"),
    "mcp/lamp.toml": starts("paper-lamp", "https://lamp.invalid/mcp"),
    "mcp/press.toml": starts("paper-press"),
    "mcp/mint.toml": starts("paper-press", "--mint"),
    "mcp/torn.toml": starts("paper-lamp", "./torn.js"),
    "sets/work.toml": lab
      .read("library/sets/work.toml")
      .replace(/^mcp = \[[^\]]*\]/m, `mcp = ${JSON.stringify(all)}`),
  });
  lab.cli("sync");
  lab.confirm("apply", "--target", "codex/work");
  const held = () => lab.read(CONFIG).split(VALUE).length - 1;
  expect(held()).toBe(0);
  return { at, held };
}

test.runIf(ownerDouble())(
  "Connections that start a program are released together, to the one chosen on the page",
  async () => {
    const { at, held } = await programs(
      ...["fold", "lamp", "press", "scan", "torn"],
    );
    await row();
    const part = await region("要放行的连接");
    const box = (name: string) =>
      within(part).getByRole<HTMLInputElement>("checkbox", {
        name: new RegExp(`^${name}`),
      });
    const fill = (label: string, value: string) =>
      act(
        async () =>
          void fireEvent.change(within(part).getByLabelText(label), {
            target: { value },
          }),
      );
    const said = (name: string) => box(name).closest("li")!.textContent!;
    expect(said("lamp")).toMatch(/交给：.*\.cargo\/bin\/paper-lamp/);
    expect(said("lamp")).toMatch(/lamp\.invalid.*以后变了不会再问你/);
    expect(said("scan")).toMatch(/@paper\/scan.*以后变了不会再问你/);
    expect([box("scan").disabled, box("press").disabled]).toEqual([true, true]);
    // Nothing can be released to it, and it says which argument and why.
    expect(within(part).queryByRole("checkbox", { name: /^torn/ })).toBeNull();
    const torn = screen.getByText("torn", { selector: "small" }).closest("li")!;
    expect(torn.textContent).toMatch(
      /torn\.js现在不能放行：第 1 个参数：指向知识库里不存在的文件/,
    );
    expect(within(torn).queryByRole("button", { name: /放行/ })).toBeNull();

    await fill("scan 的密钥交给哪个 paper-scan", at.linked);
    await fill("press 要用的 paper-press 的完整路径", at.hidden);
    await act(async () =>
      fireEvent.click(within(part).getByRole("checkbox", { name: /^全选/ })),
    );
    await click("放行这 4 条", part);
    await answer("去确认");
    await says(/^放行了 4 条，已经写进配置文件/);
    expect(held()).toBe(4);
    // The link itself, not what it leads to now.
    for (const written of [at.linked, at.lamp, at.hidden])
      expect(lab.read(CONFIG)).toContain(JSON.stringify(written));
    expect(page()).not.toContain("programs.toml");

    // Ended together, and released together: every program is known by now.
    lab.recovery();
    await row();
    const lapsed = await region("要放行的连接");
    await click("重新放行这 4 条", lapsed);
    await answer("去确认");
    await says(/重新放行了 4 条，已经写进配置文件/);
    expect(held()).toBe(4);

    // Another version behind the link: nothing is taken out, and one click releases it again.
    const next = path.join(lab.home, "cellar/2/paper-scan");
    lab.put("cellar/2/paper-scan", "#!/bin/sh\nexit 2\n");
    chmodSync(next, 0o755);
    rmSync(at.linked);
    symlinkSync(next, at.linked);
    lab.cli("sync");
    expect(held()).toBe(4);
    await row("scan");
    const upgraded = await region("要放行的连接");
    expect(upgraded.textContent).toContain("有 1 条连接的放行失效了");
    expect(upgraded.textContent).toContain("连接用的程序或脚本换过");
    for (const where of upgraded.textContent!.split("写到：").slice(1))
      expect(where).toMatch(/^放在/);
    await click("重新放行", upgraded);
    await answer("去确认");
    await says(/给 .*work.* 的 scan 用了/);
    expect(held()).toBe(4);
    const written = lab.read(CONFIG);
    lab.cli("sync");
    expect(lab.read(CONFIG)).toBe(written);

    const scan = await row("scan");
    await click("收回", scan);
    await answer("去确认");
    await says(/work.* 用不了 scan 了/);
    expect(held()).toBe(3);
    // The choice is remembered.
    await row("scan");
    const left = await region("要放行的连接");
    expect(left.textContent).toMatch(/交给：.*\.local\/bin\/paper-scan/);
  },
);

test.runIf(ownerDouble())(
  "A program chosen by mistake is changed after the release, and what shares it is released again",
  async () => {
    const { at, held } = await programs("mint", "press");
    const uses = (file: string) =>
      lab.read(CONFIG).split(`command = ${JSON.stringify(file)}`).length - 1;
    const path = (name: string) => `${name} 要用的 paper-press 的完整路径`;
    const fill = async (label: string, value: string, where: HTMLElement) => {
      const field = await within(where).findByLabelText(label, {}, LONG);
      await act(
        async () => void fireEvent.change(field, { target: { value } }),
      );
    };
    await row("press");
    const part = await region("要放行的连接");
    await fill(path("press"), at.other, part);
    await act(async () =>
      fireEvent.click(within(part).getByRole("checkbox", { name: /^全选/ })),
    );
    await click("放行这 2 条", part);
    await answer("去确认");
    await says(/^放行了 2 条，已经写进配置文件/);
    expect([uses(at.other), held()]).toEqual([2, 2]);

    // The only one there is now, and still not the last word.
    const wrong = await row("press");
    expect(wrong.textContent).toMatch(/已放行.*交给：.*\.bun\/bin\/paper-scan/);
    await click("press 换成别的程序", wrong);
    expect(wrong.textContent).toContain("mint 也用 paper-press，会一起换");
    await click("press 不换程序了", wrong);
    await click("press 换成别的程序", wrong);
    await fill(path("press"), "/nowhere/paper-press", wrong);
    // Refused at once: nobody is asked to confirm it.
    await click("重新放行", wrong);
    await says(/要交给的程序或它带的参数不能用，没有做任何改动/);
    await says(/^请选择普通的可执行文件，或填写它的绝对路径。$/);
    expect(uses(at.other)).toBe(2);
    // Read again since; what was filled in is still there to be put right.
    const field = () =>
      within(
        screen.getByText("press", { selector: "small" }).closest("li")!,
      ).getByLabelText<HTMLInputElement>(path("press"));
    await waitFor(() => expect(field().disabled).toBe(false), LONG);
    expect(field().value).toBe("/nowhere/paper-press");
    const still = field().closest("li")!;
    await fill(path("press"), at.hidden, still);
    await click("重新放行", still);
    await answer("去确认");
    await says(/给 .*work.* 的 press 用了/);
    expect([uses(at.hidden), uses(at.other)]).toEqual([1, 1]);

    // The other one is said to be out of date, and follows with one click.
    await row("press");
    const lapsed = await region("要放行的连接");
    expect(lapsed.textContent).toContain("有 1 条连接的放行失效了");
    expect(lapsed.textContent).toMatch(/mint.*tools\/paper-press/);
    await click(/^重新放行/, lapsed);
    await answer("去确认");
    await says(/放行了 1 条|的 mint 用了/);
    expect([uses(at.hidden), uses(at.other), held()]).toEqual([2, 0, 2]);
  },
);

test.runIf(ownerDouble())(
  "A program that can be run but not read is changed for another, before the release and after it",
  async () => {
    const { at, held } = await programs("lamp", "torn");
    const mode = (file: string, to: number) => chmodSync(file, to);
    const uses = (file: string) =>
      lab.read(CONFIG).split(`command = ${JSON.stringify(file)}`).length - 1;
    const UNREAD = /现在不能放行：无法读取所选程序/;
    /** Fills in another one where the connection stands. */
    const change = async (where: HTMLElement, to: string) => {
      expect(where.textContent).toMatch(UNREAD);
      // One that was found can be taken as well, if it is of any use.
      const found = within(where).queryByLabelText(
        "lamp 的密钥交给哪个 paper-lamp",
      );
      if (found)
        await act(
          async () =>
            void fireEvent.change(found, { target: { value: "own" } }),
        );
      const field = await within(where).findByLabelText(
        "lamp 要用的 paper-lamp 的完整路径",
        {},
        LONG,
      );
      await act(
        async () => void fireEvent.change(field, { target: { value: to } }),
      );
      expect(where.textContent).not.toMatch(UNREAD);
    };
    mode(at.lamp, 0o111);
    await row("lamp");
    const part = await region("要放行的连接");
    const box = () =>
      within(part).getByRole<HTMLInputElement>("checkbox", { name: /^lamp/ });
    expect(box().disabled).toBe(true);
    await change(box().closest("li")!, at.hidden);
    await act(async () => void fireEvent.click(box()));
    await click("放行这 1 条", part);
    await answer("去确认");
    await says(/^放行了 1 条，已经写进配置文件/);
    expect([uses(at.hidden), held()]).toEqual([1, 1]);
    // The same command with an argument that leads nowhere: another program does not help.
    const torn = await row("torn");
    expect(torn.textContent).toMatch(/现在不能放行：第 1 个参数/);
    expect(within(torn).queryByRole("button", { name: /换成/ })).toBeNull();

    mode(at.lamp, 0o755);
    mode(at.hidden, 0o111);
    lab.cli("sync");
    const again = await row("lamp");
    await change(again, at.lamp);
    await click("重新放行", again);
    await answer("去确认");
    await says(/给 .*work.* 的 lamp 用了/);
    expect([uses(at.lamp), uses(at.hidden), held()]).toEqual([1, 0, 1]);
  },
);

test.runIf(ownerDouble())(
  "A release that was only noted down is forgotten without a word about the file",
  async () => {
    await desk();
    const before = lab.read(CONFIG);
    await click("放行", await row());
    await answer("去确认");
    await says(/现在没有改文件/);
    const noted = await row();
    within(noted).getByText("已记下");
    await click("收回", noted);
    await answer("去确认");
    await says(/不再记着这次放行了，没有改文件/);
    expect(page()).not.toMatch(
      /不再有它的密钥|文件里没有它的密钥|还留在文件里/,
    );
    expect(lab.read(CONFIG)).toBe(before);
  },
);

test.runIf(ownerDouble())(
  "What a takeover given back put there may be the person's own, and stays",
  async () => {
    await stored();
    lab.put(".codex/work.config.toml", 'model = "x"\n');
    lab.reviewed({
      "layouts/default.toml":
        'title = "纸馆"\n\n[[targets]]\nid = "claude"\nagent = "claude-code"\nhome = "~/.claude"\n\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\nnative_profiles = { work = "work" }\n',
    });
    lab.cli("sync");
    const mine = lab.read(CONFIG);
    const { plan, blockers } = lab.cli("call", "local.takeover_preview");
    expect(blockers).toEqual([]);
    const { batch_id: batch } = (await lab.confirmed("local.takeover", {
      plan,
    })) as Json;
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    const codex = async () => {
      const first = await row();
      const list = first.parentElement!;
      return within(list)
        .getAllByText("fold", { selector: "small" })
        .map((name) => name.closest("li")!)
        .find((li) => /codex/i.test(li.textContent!))!;
    };
    await click("放行", await codex());
    await answer("去确认");
    await says(/codex.* 的 fold 用了/i);
    expect(lab.read(CONFIG)).toContain(VALUE);
    await lab.confirmed("local.takeover_revert", { batch });
    expect(lab.read(CONFIG)).toBe(mine);

    const back = await codex();
    expect(back.textContent).toContain("可能是你自己原来写的");
    await click("收回", back);
    await answer("去确认");
    await says(
      /只取消了放行记录，没有改配置文件。[^。]*还留在文件里，没有动，以后不再提醒/,
    );
    expect(page()).not.toContain("配置文件里不再有它的密钥");
    expect(lab.read(CONFIG)).toBe(mine);
    expect((await codex()).textContent).not.toContain("可能是你自己原来写的");
  },
);
