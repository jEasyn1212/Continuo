// Encrypting a text an agent reads, in the App against the real service: a bare repository next
// to the temporary HOME, and a key in a file. Needs the CLI with the owner test double.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { chmodSync, statSync } from "node:fs";
import path from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
vi.setConfig({ testTimeout: 400_000, hookTimeout: 300_000 });

const LONG = { timeout: 90_000 };
const LIVE = ".claude/CLAUDE.md";
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});
async function click(name: string | RegExp) {
  const button = await screen.findByRole("button", { name }, LONG);
  await act(async () => fireEvent.click(button));
}
const says = (text: string | RegExp) => screen.findByText(text, {}, LONG);
const mode = () => statSync(path.join(lab.home, LIVE)).mode & 0o777;

test.runIf(ownerDouble())(
  "A text in use is encrypted, and its agent goes on reading it",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.privateLibrary();
    lab.confirm("apply");
    render(<App />);
    await click("知识库");
    await click(/^claude-code-instructions/);
    await click("加密");
    await screen.findByRole("list", { name: "在用它的落点" }, LONG);
    const left = await screen.findByRole("list", { name: "还有明文的地方" });
    expect(left.textContent).toMatch(/Git 历史.*备份.*本机清单.*agent/);
    await says(/加密成功后马上清掉/);
    await says(/写给 agent 的内容不变/);
    const files = await screen.findByRole("list", {
      name: "会改成只有你能读的文件",
    });
    expect(files.textContent).toContain(LIVE);
    expect(mode()).toBe(0o644);
    await click("看确认内容，然后加密");
    await click("去确认");
    await says("「claude-code-instructions」已经加密，并推送到私有仓");
    const closed = await screen.findByRole("list", {
      name: "已经改成只有你能读的文件",
    });
    expect(closed.textContent).toContain(LIVE);
    expect(mode()).toBe(0o600);
    // The plain text is gone from the library of this machine without a sync.
    expect(lab.read("library/notes/claude-code-instructions.md.age")).toContain(
      "age-encryption",
    );
    expect(() =>
      lab.read("library/notes/claude-code-instructions.md"),
    ).toThrow();

    await click("同步");
    await click("立即同步");
    await says(/私有仓里已经是最新的/);
    expect(lab.read(LIVE)).toContain("Write the test first.");
    expect(mode()).toBe(0o600);

    // Another program opened it again: the next write closes it.
    chmodSync(path.join(lab.home, LIVE), 0o644);
    await click("本机应用");
    await says(/这台电脑上的其他账户也能读/);
    await click("写入到这个 agent");
    await says(/已写入 1 个文件/);
    expect(mode()).toBe(0o600);
    expect(lab.read(LIVE)).toContain("Write the test first.");
  },
);
