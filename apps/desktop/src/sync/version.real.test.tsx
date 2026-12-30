// An agent in a version Continuo does not write, then in one it does, in the App against the real
// service: both pages say which of the two it is, and what is missing is one more sync.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";
import { click, LONG, page, says } from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

const RUN = "skills/fold/scripts/run.sh";
const target = (id: string, agent: string) =>
  `\n[[targets]]\nid = "${id}"\nagent = "${agent}"\nhome = "~/.${id}"\n`;
const codexIs = (version: string) =>
  lab.put(
    ".local/lib/node_modules/@openai/codex/package.json",
    JSON.stringify({ name: "@openai/codex", version }),
  );
const ask = async (method: string, params: object = {}) =>
  (await lab.invoke("api_call", { method, params: params as any })).data as any;

/** The part of the sync page about versions, in an App that was just opened. */
async function part() {
  cleanup();
  render(<App />);
  await click("同步");
  const tab = await screen.findByRole("tab", { name: /^等你处理/ }, LONG);
  await act(async () => fireEvent.click(tab));
  const region = { name: "因为版本，先不写" };
  return screen.findByRole("region", region, LONG);
}

test.runIf(ownerDouble())(
  "Once the version is right again both pages ask for one more sync, and no longer call it wrong",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.codex();
    lab.put(".codex-two/config.toml", 'model = "x"\n');
    lab.library();
    lab.reviewed({
      "skills/fold/SKILL.md":
        "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折。\n",
      [RUN]: "#!/bin/sh\necho one\n",
      "mcp/crane.toml":
        'transport = "stdio"\ncommand = "npx"\nargs = ["paper-crane"]\n',
      "sets/common.toml":
        'title = "共用"\nskills = ["fold"]\nmcp = ["crane"]\n',
      "layouts/default.toml": `title = "纸馆"\n\n[skills]\ninstall = "copy"\n${target("codex", "codex")}${target("codex-two", "codex")}${target("claude", "claude-code")}`,
    });
    for (const id of ["codex", "codex-two", "claude"])
      lab.confirm("apply", "--target", id);
    await ask("sync.run");
    const { version } = await ask("library.read", {
      kind: "skill",
      id: "fold",
    });
    codexIs("9.9.9");
    await lab.confirmed("library.write", {
      ...{ kind: "skill", id: "fold", path: "scripts/run.sh" },
      ...{ expected: version, content: "#!/bin/sh\necho two\n" },
    });
    await ask("sync.run");

    const wrong = await part();
    await within(wrong).findByText(/这台电脑上的 Codex 是 9\.9\.9/, {}, LONG);
    expect(wrong.textContent).toContain("Codex 的版本现在不能用");
    expect(wrong.textContent).toContain("版本对了再同步一次");
    expect(wrong.textContent).not.toContain("已经可以用了");

    codexIs("0.177.4");
    const right = await part();
    await within(right).findByText(
      /^Codex 的版本已经可以用了，还没再同步$/,
      {},
      LONG,
    );
    expect(right.textContent).not.toMatch(/9\.9\.9|现在不能用|版本对了/);
    expect(right.textContent).toContain("Codex 的版本已经可以用了，还差再同步");
    // One change of a skill is one card, whichever of the two landings it is for.
    const fold = within(right).getAllByRole("article", { name: "fold" });
    expect(fold).toHaveLength(1);
    expect(fold[0].textContent!.split("+echo two")).toHaveLength(2);
    // Neither is there anything wrong with Claude, which only waits for the other two.
    expect(within(right).getByRole("button").textContent).toBe("去再同步一次");

    await click("本机应用");
    // Both of Codex are only a sync away; nothing is frozen.
    await waitFor(
      () => expect(screen.getAllByText("还差同步")).toHaveLength(2),
      LONG,
    );
    expect(page()).not.toContain("冻结中");
    await click(/^Codex.*two/);
    await says(/版本已经可以用了，再同步一次，之后会先问你/);
    await click(/^Claude Code/);
    await says(/这里的 crane 先用旧的，现在不用你决定/);
    await says(/Codex 的版本已经可以用了，还差再同步一次/);
    expect(page()).not.toMatch(/现在不能用|版本对了/);

    await click("去再同步一次");
    await says(/agent 的版本已经可以用了，再同步一次就会/);
    await click("立即同步");
    await screen.findByRole("tab", { name: "等你处理 (1)" }, LONG);
    await waitFor(() => expect(page()).not.toContain("agent 的版本"), LONG);
    expect(page()).toContain("有 1 处改动等你决定（共 6 项）");
  },
);
