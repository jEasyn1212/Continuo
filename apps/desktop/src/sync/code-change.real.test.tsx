// One script changes in a library with three connections and seven landings, in the App against
// the real service: what stops is one question, answered with one confirmation.
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { chmodSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { act } from "react";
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

type Json = Record<string, any>;
const RUN = "skills/fold/scripts/run.sh";
const ask = async (method: string, params: object = {}) =>
  (await lab.invoke("api_call", { method, params: params as Json }))
    .data as Json;
/** What the copies of the script in the agents say. */
const copies = () =>
  [
    ".claude",
    ".claude-personal",
    ".agents",
    ".hermes",
    ".hermes/profiles/mambo",
  ]
    .map((home) => lab.read(`${home}/skills/fold/scripts/run.sh`))
    .map((text) => /echo (\w+)/.exec(text)![1]);

/** Three connections that do not say what they load, a skill with a script, all in place. */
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
  cleanup();
  render(<App />);
  await toDecide();
}
async function toDecide() {
  await click("同步");
  const tab = await screen.findByRole("tab", { name: "等你处理 (1)" }, LONG);
  await act(async () => fireEvent.click(tab));
  await screen.findAllByText("变了 1 个文件", {}, LONG);
}
const decided = () =>
  invoke.mock.calls.filter(
    ([command, args]) =>
      command === "api_confirm" && args.method === "sync.decide",
  );

test.runIf(ownerDouble())(
  "Twenty-eight entries of one script are accepted with one answer",
  async () => {
    await house();
    const { held, code_changes } = await ask("sync.held");
    expect(held).toHaveLength(28);
    expect(code_changes).toHaveLength(1);
    expect(copies()).toEqual(Array(5).fill("one"));

    await waiting();
    expect(page()).toContain("要决定 1 次，共 28 项");
    expect(page()).toContain("crane、kite、press");
    expect(page()).toContain("在这 7 个落点上");
    expect(page()).toContain("+echo two");
    await click("看过了，全部接受");
    await answer("去确认");
    await screen.findByRole("tab", { name: "等你处理" }, LONG);
    expect(decided()).toHaveLength(1);
    expect(copies()).toEqual(Array(5).fill("two"));
    expect((await ask("sync.held")).held).toEqual([]);
  },
);

test.runIf(ownerDouble())(
  "The connections that run the same copy move as one, and the skill waits by itself",
  async () => {
    await house();
    await waiting();
    await click("分开处理…");
    await says("它们用的是同一份代码，只能一起决定。");
    fireEvent.click(
      await screen.findByRole("checkbox", { name: "MCP crane、kite、press" }),
    );
    await click("接受选中的 21 项");
    await answer("去确认");
    await says(/其余 7 项继续用旧代码，还在等你决定/);
    expect(decided()).toHaveLength(1);
    // The library folder is what the connections run; the agents have copies of the skill.
    expect(lab.read(`library/${RUN}`)).toContain("echo two");
    expect(copies()).toEqual(Array(5).fill("one"));
    const { held } = await ask("sync.held");
    expect(held).toHaveLength(7);
  },
);

test.runIf(ownerDouble())(
  "What was turned down is said on both pages until it is asked again",
  async () => {
    await house();
    await waiting();
    await click("都不要");
    await answer("去确认");
    await says(/没有换，继续用旧代码/);
    await screen.findByRole("tab", { name: "等你处理" }, LONG);
    await click("本机应用");
    await says(/^这处代码你选了不要，还在用旧的/);
    expect(page()).toContain("–用旧代码");
    expect(page()).not.toContain("等你决定");
    // Leads to the card, which asks again after one answer.
    await click("重新决定");
    const card = await screen.findByRole(
      "article",
      { name: "还在用旧代码的一处" },
      LONG,
    );
    await act(async () =>
      fireEvent.click(within(card).getByRole("button", { name: "重新决定" })),
    );
    await answer("去确认");
    await says(/回到「等你确认」里了/);
    await screen.findByRole("tab", { name: "等你处理 (1)" }, LONG);
    expect((await ask("sync.held")).code_changes[0].items).toHaveLength(28);
    expect(copies()).toEqual(Array(5).fill("one"));
    expect(lab.read(`library/${RUN}`)).toContain("echo one");
  },
);

test.runIf(ownerDouble())(
  "What was turned down together is asked again together from the records, and is then accepted",
  async () => {
    await house();
    await waiting();
    await click("都不要");
    await answer("去确认");
    await says(/没有换，继续用旧代码/);
    const records = await screen.findByRole("tab", { name: /^记录/ }, LONG);
    await act(async () => fireEvent.click(records));
    await says(/这几项不能单独恢复，要一起重新决定/);
    expect(screen.queryByRole("button", { name: "恢复跟随" })).toBeNull();
    await click("重新决定");
    const card = await screen.findByRole(
      "article",
      { name: "还在用旧代码的一处" },
      LONG,
    );
    await click("重新决定", card);
    await answer("去确认");
    await says(/回到「等你确认」里了/);
    expect(copies()).toEqual(Array(5).fill("one"));

    await waiting();
    await click("看过了，全部接受");
    await answer("去确认");
    await screen.findByRole("tab", { name: "等你处理" }, LONG);
    expect(copies()).toEqual(Array(5).fill("two"));
    expect(lab.read(`library/${RUN}`)).toContain("echo two");
    const { held, pins, declined } = await ask("sync.held");
    expect([held, pins, declined]).toEqual([[], [], []]);
  },
);

test.runIf(ownerDouble())(
  "A connection changed by hand keeps the new code out, and is named",
  async () => {
    await house();
    const config = path.join(lab.home, ".claude.json");
    writeFileSync(
      config,
      readFileSync(config, "utf8").replace("paper-kite", "paper-hawk"),
    );
    await waiting();
    await click("看过了，全部接受");
    await says(/的 kite：.+先处理这些，再试一次。/);
    expect(page()).toContain("没有做任何改动");
    expect(copies()).toEqual(Array(5).fill("one"));
    expect(lab.read(`library/${RUN}`)).toContain("echo one");
  },
);

test.runIf(ownerDouble())(
  "One place that cannot be read keeps every connection on the old code, and nobody is asked",
  async () => {
    await house();
    const codex = path.join(lab.home, ".codex");
    chmodSync(codex, 0o000);
    try {
      await ask("sync.run");
      // The four copies of the skill elsewhere are all somebody can decide now.
      await waiting();
      expect(page()).toContain("等你确认要决定 1 次，共 4 项");
      expect(page()).toContain("别处也有用到这些代码的，现在换不了");
      expect(page()).toContain("24 项，不用你确认");
      const still = await screen.findByRole("article", {
        name: "先不换的一处代码",
      });
      expect(still.textContent).toContain("crane、kite、press");
      expect(still.textContent).toContain("~/.codex 没有权限读这个目录");
      expect(within(still).queryAllByRole("button")).toHaveLength(0);
      await click("本机应用");
      await click(/^Hermes · 工作/);
      await says(/这里的 crane、kite、press 先用旧的，现在不用你决定/);

      await toDecide();
      await click("看过了，全部接受");
      await answer("去确认");
      await says(/都接受了/);
      await screen.findByRole("tab", { name: "等你处理" }, LONG);
      expect(page()).not.toMatch(/等你确认|等你决定/);
      expect(copies()).toEqual(["two", "two", "one", "two", "two"]);
      expect(lab.read(`library/${RUN}`)).toContain("echo one");
    } finally {
      chmodSync(codex, 0o755);
    }
    await ask("sync.run");
    await waiting();
    await click("看过了，全部接受");
    await answer("去确认");
    await screen.findByRole("tab", { name: "等你处理" }, LONG);
    expect(copies()).toEqual(Array(5).fill("two"));
    expect(lab.read(`library/${RUN}`)).toContain("echo two");
  },
);
