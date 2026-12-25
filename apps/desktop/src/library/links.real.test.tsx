// Adding somebody else's skills from a pasted address, against the real service: the App with
// the terminal of the CLI in place of the native dialog, and the browser, which can only look.
// The repository is a local one, answering through a stand-in for `ssh` at an address that does
// not exist.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
vi.setConfig({ testTimeout: 400_000, hookTimeout: 300_000 });

const LONG = { timeout: 90_000 };
const PAGE = "https://source.invalid/art/paper-kit";
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});
async function click(name: string | RegExp, where?: HTMLElement) {
  const button = await (where ? within(where) : screen).findByRole(
    "button",
    { name },
    LONG,
  );
  await waitFor(
    () => expect((button as HTMLButtonElement).disabled).toBe(false),
    LONG,
  );
  await act(async () => fireEvent.click(button));
}
const fill = async (label: string, value: string) => {
  const field = await screen.findByLabelText(label, {}, LONG);
  await act(async () => fireEvent.change(field, { target: { value } }));
};
const says = (text: string | RegExp) => screen.findByText(text, {}, LONG);
const claude = (file: string) =>
  path.join(lab.home, ".claude/skills/fold", file);

test.runIf(ownerDouble())(
  "A pasted link ends up in the agent once each step is confirmed, and is updated later",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.library();
    lab.confirm("apply", "--target", "claude-code");
    lab.author(PAGE, {
      LICENSE: "MIT License\n",
      "skills/fold/SKILL.md":
        "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折。\n",
      "skills/fold/scripts/fold.sh": "#!/bin/sh\necho fold\n",
      "skills/cut/SKILL.md":
        "---\nname: cut\ndescription: 裁纸\n---\n裁一刀。\n",
    });
    render(<App />);
    await click("知识库");
    await click("从链接添加");
    await fill("链接", `${PAGE}/tree/main/skills`);
    await click("看一看");
    await says("art/paper-kit");
    await act(async () =>
      fireEvent.click(screen.getByRole("checkbox", { name: /^fold/ })),
    );
    await says(/有 1 个，agent 用这个技能时可能会运行：scripts\/fold\.sh/);
    await fill("放进哪个组合", "common");
    await click("添加");
    await click("去确认");
    const receipt = (
      await says(/^「fold」存进了知识库，也放进了/)
    ).closest<HTMLElement>("[role=status]")!;
    expect(receipt.textContent).toContain("等你确认");
    expect(lab.read("library/vendor/fold/lock.toml")).toContain(`${PAGE}.git`);
    expect(existsSync(claude("SKILL.md"))).toBe(false);

    await click("去同步页确认", receipt);
    await click(/^接受/);
    await click("去确认");
    await waitFor(
      () => expect(readFileSync(claude("SKILL.md"), "utf8")).toContain("对折"),
      LONG,
    );

    lab.author(PAGE, {
      "skills/fold/SKILL.md":
        "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折两次。\n",
    });
    await click("知识库");
    await click(/^fold/);
    await click("看有没有新版本");
    await click("更新到这一版");
    await click("去确认");
    await waitFor(
      () => expect(readFileSync(claude("SKILL.md"), "utf8")).toContain("两次"),
      LONG,
    );
  },
);
