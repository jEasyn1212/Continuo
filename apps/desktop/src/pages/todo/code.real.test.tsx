// 一个脚本变了，三条连接、七份配置都在用，在 App 里接真实服务：停着的是一件事，确认一次就够；
// 能分开的可以分开；不要了还能重新决定；有一处改过或读不了时照实说。
import { chmodSync } from "node:fs";
import path from "node:path";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  choose,
  click,
  holds,
  LONG,
  open,
  page,
  pick,
  says,
} from "../../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const confirming = test.runIf(ownerDouble());
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

type Json = Record<string, any>;
const RUN = "skills/fold/scripts/run.sh";
const HOMES = [
  ...[".claude", ".claude-personal", ".agents"],
  ...[".hermes", ".hermes/profiles/mambo"],
];
const ask = async (method: string, params: object = {}) =>
  (await lab.invoke("api_call", { method, params: params as Json }))
    .data as Json;
/** 各家 agent 文件夹里的那份脚本现在写着什么。 */
const copies = () =>
  HOMES.map((home) => lab.read(`${home}/${RUN}`)).map(
    (text) => /echo (\w+)/.exec(text)![1],
  );
const all = (word: string) => HOMES.map(() => word);

/** 三条连接都没说会读哪些代码，一个带脚本的技能，全部写好了；然后脚本换了一版。 */
async function house() {
  lab = new Lab();
  invoke.mockReset().mockImplementation(lab.invoke);
  const server = (command: string, arg: string) =>
    `transport = "stdio"\ncommand = "${command}"\nargs = ["${arg}"]\n`;
  lab.sevenLandings({
    "mcp/crane.toml": server("npx", "paper-crane"),
    "mcp/kite.toml": server("npx", "paper-kite"),
    "mcp/press.toml": server("python3", "-mpress"),
    "skills/fold/SKILL.md":
      "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折。\n",
    [RUN]: "#!/bin/sh\necho one\n",
    "sets/common.toml":
      'title = "共用"\nalways = ["guardrails"]\nskills = ["fold"]\nmcp = ["crane", "kite", "press"]\n',
  });
  await ask("sync.run");
  expect((await ask("sync.held")).held).toEqual([]);
  const { version } = await ask("library.read", { kind: "skill", id: "fold" });
  await lab.confirmed("library.write", {
    ...{ kind: "skill", id: "fold", path: "scripts/run.sh", expected: version },
    content: "#!/bin/sh\necho two\n",
  });
  await ask("sync.run");
}
async function waiting() {
  open("todo");
  return pick(/会运行的东西变了/);
}
const nothingLeft = () => says("没有要你处理的事");
const decided = () =>
  invoke.mock.calls.filter(
    ([command, args]) =>
      command === "api_confirm" && args.method === "sync.decide",
  );

confirming("二十八处用的是同一个脚本：一件事，确认一次全换好", async () => {
  await house();
  const { held, code_changes } = await ask("sync.held");
  expect(held).toHaveLength(28);
  expect(code_changes).toHaveLength(1);
  expect(copies()).toEqual(all("one"));

  const item = await waiting();
  await holds("同一处代码，影响 28 项", item);
  await holds("+echo two", item);
  for (const one of ["crane", "kite", "press", "fold"])
    expect(item.textContent).toContain(one);
  expect(document.querySelectorAll(".todo-list a")).toHaveLength(1);
  await click("换成新的", item);
  await answer("去确认");
  await nothingLeft();
  expect(decided()).toHaveLength(1);
  expect(copies()).toEqual(all("two"));
  expect((await ask("sync.held")).held).toEqual([]);
});

confirming(
  "分开处理：用同一份代码的连接只能一起换，技能可以先等着",
  async () => {
    await house();
    const item = await waiting();
    await click("分开处理", item);
    await holds("共用同一份代码的要一起选。没选的继续用旧代码。", item);
    // 三条连接 × 七份配置是一组，技能按读同一个文件夹的分。
    await choose("checkbox", /crane.*kite.*press/);
    await holds("已选 21 项", item);
    await click("换成新的", item);
    await answer("去确认");
    await says(/已同意换成新代码。.*还有 7 项继续用旧代码，等你决定。/);
    expect(decided()).toHaveLength(1);
    // 连接运行的是库文件夹里的那份，agent 文件夹里的是技能的副本。
    expect(lab.read(`library/${RUN}`)).toContain("echo two");
    expect(copies()).toEqual(all("one"));
    expect((await ask("sync.held")).held).toHaveLength(7);
  },
);

confirming("不要的一直说着还在用旧的，到同步记录里重新决定，再换", async () => {
  await house();
  await click("不要这次改动", await waiting());
  await answer("去确认");
  await says(/这次不换，本机不动/);
  await nothingLeft();
  expect(copies()).toEqual(all("one"));

  open("agents/claude-code/left");
  await says(/这处代码你选了不要，还在用旧的：.*fold/);
  expect(page()).not.toContain("等你决定");
  // 带去同步记录，那里一次重新问全部。
  await click("去同步记录重新决定");
  await screen.findByRole("heading", { level: 1, name: "同步" }, LONG);
  await click(/还用旧的/);
  await holds("这几项要一起重新决定。");
  expect(screen.queryByRole("button", { name: "重新跟着更新" })).toBeNull();
  await click("重新决定");
  await answer("去确认");
  await says(/回到待处理了/);
  expect((await ask("sync.held")).code_changes[0].items).toHaveLength(28);
  expect(copies()).toEqual(all("one"));
  expect(lab.read(`library/${RUN}`)).toContain("echo one");

  await click("换成新的", await waiting());
  await answer("去确认");
  await nothingLeft();
  expect(copies()).toEqual(all("two"));
  expect(lab.read(`library/${RUN}`)).toContain("echo two");
  const { held, pins, declined } = await ask("sync.held");
  expect([held, pins, declined]).toEqual([[], [], []]);
});

confirming("有一条连接被手改过：新代码先不进来，说出是哪一条", async () => {
  await house();
  lab.put(
    ".claude.json",
    lab.read(".claude.json").replace("paper-kite", "paper-hawk"),
  );
  open("todo");
  await pick(/在外面被改过/);
  const item = await waiting();
  await click("换成新的", item);
  const refused = await screen.findByRole("alert", {}, LONG);
  expect(refused.textContent).toMatch(/kite/);
  expect(page()).toContain("没有做任何改动");
  expect(copies()).toEqual(all("one"));
  expect(lab.read(`library/${RUN}`)).toContain("echo one");
});

confirming(
  "有一处读不了：三条连接都先用旧的，不拿去问人，好了再换",
  async () => {
    await house();
    const codex = path.join(lab.home, ".codex");
    chmodSync(codex, 0o000);
    try {
      await ask("sync.run");
      // 现在能决定的只有另外四份技能。
      const item = await waiting();
      await holds("同一处代码，影响 4 项", item);
      await holds("还有其他配置先停着，不在这次决定里。", item);
      open("agents/hermes-work/left");
      await holds("和别的配置用同一份代码，一处停着，其他也先用旧的。");
      await holds("~/.codex");
      open("sync");
      await holds("没有权限");

      await click("换成新的", await waiting());
      await answer("去确认");
      await nothingLeft();
      expect(copies()).toEqual(["two", "two", "one", "two", "two"]);
      expect(lab.read(`library/${RUN}`)).toContain("echo one");
    } finally {
      chmodSync(codex, 0o755);
    }
    await ask("sync.run");
    const item = await waiting();
    await click("换成新的", item);
    await answer("去确认");
    await nothingLeft();
    expect(copies()).toEqual(all("two"));
    expect(lab.read(`library/${RUN}`)).toContain("echo two");
  },
);
