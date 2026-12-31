// 待处理里一次允许好几条连接用密钥，接真实服务：换过恢复口令、还原又交接以后怎么再来一次；
// 会启动程序的先选好交给哪个；以前允许过的先勾上，别的不替人勾。
import { chmodSync, rmSync, symlinkSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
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
import {
  CONFIG,
  holdsValue,
  programs,
  two,
} from "../../common/secrets.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const confirming = test.runIf(ownerDouble());
type Json = Record<string, any>;
let lab: Lab;
beforeEach(() => {
  lab = new Lab();
  invoke.mockReset().mockImplementation(lab.invoke);
});
afterEach(() => {
  cleanup();
  return lab.close();
});
/** 打开「N 条连接要用密钥」那一件，等名单读出来。 */
async function keys() {
  open("todo");
  const item = await pick(/要用密钥/);
  await within(item).findAllByRole("checkbox", {}, LONG);
  return item;
}
const box = (item: HTMLElement, name: string) =>
  within(item).getByRole<HTMLInputElement>("checkbox", {
    name: new RegExp(`^${name} `),
  });
const tick = (item: HTMLElement, name: string) =>
  act(async () => void fireEvent.click(box(item, name)));
/** 一条一条的，不算「全选」。 */
const ticked = (item: HTMLElement) =>
  within(item)
    .getAllByRole<HTMLInputElement>("checkbox", { name: / Codex/ })
    .map((one) => one.checked);
const allow = async (label: string) => {
  await click(label);
  await answer("去确认");
};
const nothingLeft = () => says("没有要你处理的事");

confirming("换过恢复口令，以前的允许都失效：一次重新允许", async () => {
  await two(lab);
  await keys();
  await choose("checkbox", /^全选能允许的 2 条/);
  await allow("允许这 2 条");
  await holds("已把 2 条连接的密钥写进配置文件");
  expect(holdsValue(lab)).toBe(2);
  lab.recovery();

  const item = await keys();
  // 以前允许过、什么都没变的，先勾上了。
  expect(ticked(item)).toEqual([true, true]);
  await tick(item, "crane");
  await screen.findByRole("button", { name: "重新允许这 1 条" }, LONG);
  await tick(item, "crane");
  await allow("重新允许这 2 条");
  await holds("已把 2 条连接的密钥写进配置文件");
  expect(holdsValue(lab)).toBe(2);
  await nothingLeft();
  for (const name of ["crane", "fold"])
    expect(
      lab
        .cli("call", "secret.list")
        .uses.filter((u: Json) => u.entry === name)
        .map((u: Json) => u.status),
    ).toContain("granted");
});

confirming(
  "还原以后再交接：允许过的先勾上，没允许过的不替人勾；没同步的先同步",
  async () => {
    await two(lab);
    // 交接要这台电脑上的 agent 都在这一套里。
    lab.reviewed({
      "layouts/default.toml": `${lab.read("library/layouts/default.toml")}\n[[targets]]\nid = "claude-code"\nagent = "claude-code"\nhome = "~/.claude"\nset = "personal"\n`,
    });
    lab.cli("sync");
    const takeover = async () => {
      const { plan, ...left } = lab.cli("call", "local.takeover_preview");
      expect(left.blockers).toEqual([]);
      const done = await lab.confirmed("local.takeover", { plan });
      return (done as Json).batch_id;
    };
    const batch = await takeover();

    // 谁都没允许过：每条说清交给谁、写到哪，一条都不勾。
    const first = await keys();
    expect(first.textContent).toContain("密钥会走到哪");
    expect(first.textContent).toMatch(/bin\/fold/);
    expect(first.textContent).toMatch(/\.codex\/config\.toml/);
    expect(first.textContent).toContain("没用这条连接，也看得到文件里的密钥");
    expect(ticked(first)).toEqual([false, false]);
    await tick(first, "crane");
    await allow("允许这 1 条");
    await holds("已把 1 条连接的密钥写进配置文件");
    expect(holdsValue(lab)).toBe(1);

    await lab.confirmed("local.takeover_revert", { batch });
    await takeover();
    expect(holdsValue(lab)).toBe(0);
    const again = await keys();
    expect(again.textContent).toMatch(/以前允许过/);
    expect(ticked(again)).toEqual([true, false]);
    await tick(again, "fold");
    await allow("允许这 2 条");
    await holds("已把 2 条连接的密钥写进配置文件");
    expect(holdsValue(lab)).toBe(2);

    // 库里有改动还没推上去，允许就说不准：从那条连接的页上同步一次就好。
    lab.reviewed({ "notes/fresh.md": "---\ntitle: 新\n---\n新的一条。\n" });
    open("connections/crane/allow");
    await holds("还没同步");
    await click(/^先同步/);
    await waitFor(
      () =>
        expect(screen.queryByRole("button", { name: /^先同步/ })).toBeNull(),
      LONG,
    );
    await waitFor(() => expect(page()).not.toContain("还没同步"), LONG);
    expect(holdsValue(lab)).toBe(2);
  },
);

confirming(
  "会启动程序的几条一起允许，交给页上选的那个；升级以后点一次就好",
  async () => {
    const at = await programs(
      lab,
      ...["fold", "lamp", "press", "scan", "torn"],
    );
    const held = () => holdsValue(lab);
    const item = await keys();
    const said = (name: string) => box(item, name).closest("li")!.textContent!;
    expect(said("lamp")).toMatch(/\.cargo\/bin\/paper-lamp/);
    expect(item.textContent).toContain("lamp.invalid");
    expect(item.textContent).toContain("@paper/scan");
    expect(item.textContent).toMatch(/以后变了也?不会再问你/);
    expect([box(item, "scan").disabled, box(item, "press").disabled]).toEqual([
      true,
      true,
    ]);
    // 参数指着不存在的文件，给不了，说是第几个参数。
    expect(item.textContent).toMatch(/第 1 个参数：指向库里不存在的文件/);

    await choose("radio", /\.local\/bin\/paper-scan/);
    await fill("paper-press 的完整路径", at.hidden, item);
    await choose("checkbox", /^全选能允许的 4 条/);
    await allow("允许这 4 条");
    await holds("已把 4 条连接的密钥写进配置文件");
    expect(held()).toBe(4);
    // 写的是链接自己，不是它现在指着的那个。
    for (const written of [at.linked, at.lamp, at.hidden])
      expect(lab.read(CONFIG)).toContain(JSON.stringify(written));
    expect(page()).not.toContain("programs.toml");

    // 一起失效，一起重新允许：程序都已经知道了。
    lab.recovery();
    await keys();
    await allow("重新允许这 4 条");
    await holds("已把 4 条连接的密钥写进配置文件");
    expect(held()).toBe(4);

    // 链接后面换了一版：什么都不拿走，点一次就又允许了。
    const next = path.join(lab.home, "cellar/2/paper-scan");
    lab.put("cellar/2/paper-scan", "#!/bin/sh\nexit 2\n");
    chmodSync(next, 0o755);
    rmSync(at.linked);
    symlinkSync(next, at.linked);
    lab.cli("sync");
    expect(held()).toBe(4);
    open("todo");
    const upgraded = await pick(/要用密钥/);
    await holds("连接用的程序或脚本换过", upgraded);
    const scan = [...upgraded.querySelectorAll<HTMLElement>("section")].find(
      (one) => /^scan /.test(one.textContent!),
    )!;
    await click(/^允许用/, scan);
    await answer("去确认");
    await holds("的密钥已经写进配置文件");
    expect(held()).toBe(4);
    const written = lab.read(CONFIG);
    lab.cli("sync");
    expect(lab.read(CONFIG)).toBe(written);
  },
);

confirming(
  "在这里换掉选错的程序；读不了的那个不能交给它，换一个就行",
  async () => {
    const at = await programs(lab, "lamp", "mint", "press");
    const uses = (file: string) =>
      lab.read(CONFIG).split(`command = ${JSON.stringify(file)}`).length - 1;
    chmodSync(at.lamp, 0o111);
    const item = await keys();
    expect(item.textContent).toContain("无法读取所选程序");
    expect(box(item, "lamp").disabled).toBe(true);
    await fill("paper-press 的完整路径", at.other, item);
    await tick(item, "mint");
    await tick(item, "press");
    await allow("允许这 2 条");
    await holds("已把 2 条连接的密钥写进配置文件");
    expect(uses(at.other)).toBe(2);

    const rest = await keys();
    // 找到的那个读不了，自己填一个别的。
    const found = within(rest).queryByLabelText(
      "lamp 的密钥交给哪个 paper-lamp",
    );
    if (found)
      await act(
        async () => void fireEvent.change(found, { target: { value: "own" } }),
      );
    await fill("lamp 要用的 paper-lamp 的完整路径", at.hidden, rest);
    await tick(rest, "lamp");
    await allow("允许这 1 条");
    await holds("已把 1 条连接的密钥写进配置文件");
    expect([uses(at.hidden), holdsValue(lab)]).toEqual([1, 3]);
    await nothingLeft();
  },
);
