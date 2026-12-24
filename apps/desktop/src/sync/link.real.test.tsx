// A link the person put on the way to what a landing left: nothing waits for a decision, and yet
// the library of this machine stays where it is. Both pages say which link, why, and what to do.
import { cleanup, render, waitFor } from "@testing-library/react";
import { renameSync, rmSync, symlinkSync } from "node:fs";
import path from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";
import { click, LONG, page, region, says } from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

const target = (id: string, agent: string) =>
  `\n[[targets]]\nid = "${id}"\nagent = "${agent}"\nhome = "~/.${id}"\n`;
const layout = (...targets: string[]) => `title = "纸馆"\n${targets.join("")}`;
const ask = async (method: string, params: object = {}) =>
  (await lab.invoke("api_call", { method, params: params as any })).data as any;
const CLAUDE = target("claude", "claude-code");
const TWO = `${target("claude-two", "claude-code")}set = "folds"\n`;

test.runIf(ownerDouble())(
  "Links alone that keep the library back are named, with why and what to do",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    const at = (file: string) => path.join(lab.home, file);
    lab.put(".claude-two/CLAUDE.md", "# Two\n");
    lab.library();
    const skill = (text: string) =>
      `---\nname: fold\ndescription: 折一只纸鹤\n---\n${text}\n`;
    lab.reviewed({
      "skills/fold/SKILL.md": skill("先对折。"),
      "sets/common.toml": 'title = "共用"\n',
      "sets/folds.toml": 'title = "折纸"\nskills = ["fold"]\n',
      "layouts/default.toml": layout(CLAUDE, TWO),
    });
    for (const id of ["claude", "claude-two"])
      lab.confirm("apply", "--target", id);
    await ask("sync.run");
    // The person's own link on the way: Continuo does not write through it.
    renameSync(at(".claude-two/skills"), at("own-skills"));
    symlinkSync(at("own-skills"), at(".claude-two/skills"));
    lab.reviewed({ "layouts/default.toml": layout(CLAUDE) });
    await ask("sync.run");
    const [{ item, version: seen }] = (await ask("sync.held")).held;
    const decision = { item, version: seen, decision: "accept" };
    await lab.confirmed("sync.decide", decision);
    const { version } = await ask("library.read", {
      ...{ kind: "skill", id: "fold" },
    });
    await lab.confirmed("library.write", {
      ...{ kind: "skill", id: "fold", path: "SKILL.md" },
      ...{ expected: version, content: skill("先对折，再压平。") },
    });

    render(<App />);
    const told = async () => {
      const said = (await region("挡着更新的链接")).textContent;
      expect(said).toContain("知识库的更新还没有在这台电脑上生效");
      expect(said).toContain(
        "但 ~/.claude-two/skills 现在是一个链接，Continuo 不顺着它改里面的东西",
      );
      expect(said).toMatch(/Claude Code（claude-two） 的 \S+\/skills\/fold/);
      expect(said).toContain("或者删掉 ~/.claude-two/skills/fold");
    };
    await click("本机应用");
    await told();
    // What it left is named apart from the agent.
    const behind = await region("claude-two 留下的内容");
    expect(behind.textContent).toMatch(/^Claude Code claude-two/);
    await click("去再同步一次");
    await told();
    // The other landing was written; there is only nothing for it.
    await says("现在没有要写的内容");
    // Nobody is asked anything.
    expect(page()).not.toMatch(/等你决定|等你确认/);

    rmSync(at("own-skills/fold"));
    await click("立即同步");
    await waitFor(
      () => expect(page()).not.toContain("还没有在这台电脑上生效"),
      LONG,
    );
  },
);
