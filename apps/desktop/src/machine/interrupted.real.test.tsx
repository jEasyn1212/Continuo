// A sync whose process ends halfway, settled in the App against the real service (see
// `real.testing.tsx`): the library folder is still at the commit before, so the layouts are not
// readable either until it is settled and synced again.
import { cleanup } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../common/lab.testing";
import { answer, click, machine, page, region, says } from "./real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

const FILES = [".claude/CLAUDE.md", ".claude-personal/CLAUDE.md"];

test.runIf(ownerDouble())(
  "A sync cut short is taken back on this page, and the next one writes it all",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.sevenLandings();
    const ask = (method: string, params: Record<string, unknown>) =>
      lab.invoke("api_call", { method, params });
    const note = { kind: "note", id: "guardrails" };
    const { content, version } = (await ask("library.read", note))
      .data as Record<string, string>;
    // Saving syncs at once, and the process of that is ended halfway: there is no answer.
    lab.midway("", "", { writes: 2, end: true });
    await ask("library.write", {
      ...note,
      content: content.replace("改动之前", "动手之前"),
      expected: version,
    }).catch(() => null);
    for (const file of FILES) expect(lab.read(file)).toContain("动手之前");

    await machine();
    // The overview says it first, and leads here.
    await click("同步");
    await says(/上次「同步」写到一半停了，下次同步会先把它收好/);
    await click("去本机应用");
    const cut = await region("中断的写入");
    await says("上次「同步」写到一半停了");
    expect(page()).toContain("这里才会列出各个落点");
    await click("恢复成写入以前", cut);
    await answer("去确认");
    await says("中断的写入收好了，恢复了 2 处");
    for (const file of FILES) expect(lab.read(file)).toContain("改动之前");
    await says("上一次同步或导入还没有做完，没有做任何改动");

    await click("同步");
    await click("立即同步", await region("备份到私有仓"));
    await says(/本机应用了/);
    expect(page()).not.toContain("写到一半停了");
    for (const file of FILES) expect(lab.read(file)).toContain("动手之前");
    await machine();
    await region("接管");
    expect(page()).not.toContain("还没有做完");
  },
);
