// One script changes in a library with three connections and seven landings, in the App against
// the real service: what stops is one question, answered with one confirmation.
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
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
  invoke.mockImplementation(lab.invoke);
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
  await click("同步");
  const tab = await screen.findByRole("tab", { name: "等你处理 (1)" }, LONG);
  await act(async () => fireEvent.click(tab));
  await says("变了 1 个文件");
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
  "A connection accepted alone leaves the rest waiting, as the page says",
  async () => {
    await house();
    await waiting();
    await click("分开处理…");
    fireEvent.click(await screen.findByRole("checkbox", { name: /crane/ }));
    await says(/其余的还在用旧代码/);
    await click("接受选中的 7 项");
    await answer("去确认");
    await says("要决定 1 次，共 21 项");
    expect(copies()).toEqual(Array(5).fill("one"));
    const { code_changes } = await ask("sync.held");
    expect(code_changes[0].items).toHaveLength(21);
    expect(code_changes[0].connections).toEqual(["kite", "press"]);
  },
);
