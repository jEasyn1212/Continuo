// 再导入一批 in the App against the real service (see `real.testing.tsx` of 本机应用): a first
// batch, then a new skill and a new agent, and the second batch adds those and nothing else.
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, mayConfirm } from "../common/lab.testing";
import {
  answer,
  click,
  LONG,
  page,
  region,
  says,
} from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Json = Record<string, any>;
const skill = (name: string, text: string) =>
  `---\nname: ${name}\ndescription: ${name}\n---\n${text}\n`;

describe.runIf(mayConfirm())("With a person who can confirm", () => {
  let lab: Lab;
  beforeEach(async () => {
    localStorage.clear();
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.put(".claude/skills/fold/SKILL.md", skill("fold", "Once."));
    lab.cli("init", "--repo", "~/library", "--device", "paper-desk");
    const sources = [{ agent: "claude-code", root: "~/.claude" }];
    const found = (await lab.invoke("api_call", {
      method: "import.batch_preview",
      params: { sources },
    })) as { data: Json };
    const choices = Object.fromEntries(
      found.data.items.map((i: Json) => [
        i.key,
        { id: i.id, set: "common", only: ["claude-code"] },
      ]),
    );
    const params = { sources, choices };
    const plan = (await lab.invoke("api_call", {
      method: "import.batch_preview",
      params,
    })) as { data: Json };
    await lab.confirmed("import.batch_commit", {
      ...params,
      preview: plan.data.digest,
    });
  });
  afterEach(async () => {
    cleanup();
    await lab.close();
  });
  const entries = () =>
    (lab.cli("call", "library.list").entries as Json[])
      .filter((e) => ["note", "skill", "mcp"].includes(e.kind))
      .map((e) => `${e.kind}/${e.id}`)
      .sort();

  test("A second batch adds the new skill and the new agent, and says what is left to do", async () => {
    expect(entries()).toEqual(["note/claude-code-instructions", "skill/fold"]);
    const sets = lab.read("library/sets/common.toml");
    lab.put(".claude/skills/crane/SKILL.md", skill("crane", "Twice."));
    lab.codex();
    lab.put(".agents/skills/fold/SKILL.md", skill("fold", "Another way."));

    render(<App />);
    await click("再导入");
    await screen.findByRole("heading", { level: 1, name: "再导入一批" }, LONG);
    // What is there already is listed, not ticked and not offered.
    const held = await region("已在库里");
    expect(held.textContent).toContain("claude-code-instructions");
    for (const box of within(held).getAllByRole<HTMLInputElement>("checkbox")) {
      expect(box.checked).toBe(false);
      expect(box.disabled).toBe(true);
    }
    expect(page()).toContain("新的，会接上");
    // The other `fold`: both texts, and not ticked.
    const both = await region("fold 的两份内容");
    expect(both.textContent).toContain("Once.");
    expect(both.textContent).toContain("Another way.");
    const other = within(await region("要你决定的"));
    for (const box of other.getAllByRole<HTMLInputElement>("checkbox"))
      expect(box.checked).toBe(false);
    await says("已勾选 2 项");

    await click("核对要导入的内容");
    const list = await screen.findByRole("list", { name: "将要导入" }, LONG);
    expect(list.textContent).toContain("crane");
    expect(list.textContent).toContain("codex-instructions");
    expect(page()).toMatch(/布局里会接上：Codex/);
    await click("导入这 2 项");
    await answer("去确认");

    await screen.findByRole("button", { name: "先不接管" }, LONG);
    expect(entries()).toEqual([
      "note/claude-code-instructions",
      "note/codex-instructions",
      "skill/crane",
      "skill/fold",
    ]);
    const now = lab.read("library/sets/common.toml");
    expect(now).toContain('fold = ["claude-code"]');
    expect(now).toContain('claude-code-instructions = ["claude-code"]');
    expect(sets).not.toContain("crane");
    expect(lab.read("library/skills/fold/SKILL.md")).toContain("Once.");
    expect(lab.read(".claude/skills/crane/SKILL.md")).toContain("Twice.");

    // Not taken over: what stands in the way, by name, and the two ways on.
    // The page reads everything again after the import, and the button is off meanwhile.
    await waitFor(() => {
      const later = screen.getByRole<HTMLButtonElement>("button", {
        name: "先不接管",
      });
      expect(later.disabled).toBe(false);
      fireEvent.click(later);
    }, LONG);
    const left = await screen.findByRole(
      "list",
      { name: "还没写进去的" },
      LONG,
    );
    expect(left.textContent).toMatch(/\.claude\/skills\/(crane|fold)/);
    const next = await region("接下来怎么办");
    expect(next.textContent).toContain("接管");
    expect(next.textContent).toContain("本机应用");
    await click("去「本机应用」");
    await screen.findByRole("heading", { level: 1, name: "本机应用" }, LONG);
    await region("接管");
  });

  test("A new agent with nothing new is connected without importing", async () => {
    lab.codex();
    lab.put(".codex/AGENTS.md", lab.read(".claude/CLAUDE.md"));
    render(<App />);
    await click("再导入");
    const held = await region("已在库里");
    // The library keeps this text to Claude Code; that is said, not changed.
    expect(held.textContent).toContain("Codex 现在读不到库里这一份");
    await click("不导入内容，只接上新的 agent");
    await click("只接上，不导入内容");
    await answer("去确认");
    await screen.findByRole("button", { name: "先不接管" }, LONG);
    expect(entries()).toEqual(["note/claude-code-instructions", "skill/fold"]);
    expect(lab.read("library/layouts/default.toml")).toContain("~/.codex");
  });
});
