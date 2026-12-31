// 把一条正在用的提示词加密，接真实服务：临时 HOME 旁边一个裸仓库，密钥放在文件里。agent 照样读得到，
// 那个文件收紧到只有自己能读；别的程序又放开了，再写一次就收回来。
import { chmodSync, statSync } from "node:fs";
import path from "node:path";
import { cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  click,
  holds,
  LONG,
  menu,
  open,
  says,
} from "../../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const LIVE = ".claude/CLAUDE.md";
const NOTE = "library/notes/claude-code-instructions.md";
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});
const mode = () => statSync(path.join(lab.home, LIVE)).mode & 0o777;

test.runIf(ownerDouble())(
  "正在用的提示词加密以后，agent 照样读得到，别的账户读不到",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.privateLibrary();
    lab.confirm("apply");
    open("prompts/claude-code-instructions");
    await holds("Write the test first.");
    await menu(/^加密/);
    const ask = await screen.findByRole("dialog", { name: /^加密「/ }, LONG);
    await holds("这台电脑上 1 份配置照样读得到", ask);
    await holds("写给 agent 的内容不变", ask);
    const left = await screen.findByRole(
      "list",
      { name: "还有明文的地方", hidden: true },
      LONG,
    );
    expect(left.textContent).toMatch(/Git 历史.*备份.*本机清单.*agent/);
    const files = screen.getByRole("list", { name: "会改成只有你能读的文件" });
    expect(files.textContent).toContain(LIVE);
    expect(mode()).toBe(0o644);
    await click("加密", ask);
    await answer("去确认");
    await says(/加密好了，推到仓库了$/);
    const closed = await screen.findByRole(
      "list",
      { name: "改成只有你能读的文件" },
      LONG,
    );
    expect(closed.textContent).toContain(LIVE);
    expect(mode()).toBe(0o600);
    // 不用再同步，这台电脑的库里已经没有明文了。
    expect(lab.read(`${NOTE}.age`)).toContain("age-encryption");
    expect(() => lab.read(NOTE)).toThrow();

    open("sync");
    await click(/^立即同步|^再试一次/);
    await waitFor(
      () => expect(lab.sent.some((s) => s.method === "sync.run")).toBe(true),
      LONG,
    );
    await holds("都同步好了");
    expect(lab.read(LIVE)).toContain("Write the test first.");
    expect(mode()).toBe(0o600);

    // 别的程序又把它放开了：再写一次就收紧。
    chmodSync(path.join(lab.home, LIVE), 0o644);
    open("agents/claude-code/left");
    await says("其他账户也能读这些文件");
    await click("重新写入");
    await says(/^写了 1 个文件/);
    expect(mode()).toBe(0o600);
    expect(lab.read(LIVE)).toContain("Write the test first.");
  },
);
