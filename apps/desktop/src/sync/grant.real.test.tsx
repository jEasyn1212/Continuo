// Releasing a secret and taking it back in the App against the real service: Codex and its
// profiles read one `config.toml`, and the connection in it starts a program.
import { chmodSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  screen,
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

/** The work profile has the connection; Codex itself and the personal one only read the file. */
async function desk() {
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
    expect(plan.textContent).toMatch(/重新放行/);
    await click(/^写入/, plan);
    await answer("去确认");
    await says(/已写入/);
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    await click("预览退回", await region("回滚"));
    const back = await region("退回以后还要你自己做");
    expect(back.textContent).toContain("重新放行");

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
    const lapsed = await region("放行已失效的连接");
    expect(lapsed.textContent).toContain("有 2 条连接的放行失效了");
    const crane = within(lapsed).getByRole("checkbox", { name: /crane/ });
    await act(async () => fireEvent.click(crane));
    within(lapsed).getByRole("button", { name: "重新放行这 1 条" });
    await act(async () => fireEvent.click(crane));
    await click("重新放行这 2 条", lapsed);
    await answer("去确认");
    await says(/重新放行了 2 条，已经写进配置文件/);
    expect(held()).toBe(2);
    for (const name of ["crane", "fold"])
      within(await row(name)).getByText("已放行");
    expect(
      screen.queryByRole("region", { name: "放行已失效的连接" }),
    ).toBeNull();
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
    within(await row("fold")).getByText("已放行");

    // Edited by hand: the page names the line, and only the secret is taken out.
    lab.put(
      CONFIG,
      lab
        .read(CONFIG)
        .replace(/(\[mcp_servers\.fold\]\n)/, '$1args = ["--mine"]\n'),
    );
    const edited = await row("fold");
    expect(edited.textContent).toMatch(/被手工改过，第 \d+ 行还有放行过的密钥/);
    expect(edited.textContent).not.toMatch(/命令行|在等决定/);
    within(edited).getByText("被手工改过，密钥还在");
    await click("收回", edited);
    await answer("去确认");
    await says(/备份里还有旧的密钥/);
    expect(held()).toBe(0);
    expect(lab.read(CONFIG)).toContain("--mine");
  },
);
