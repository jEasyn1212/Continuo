// 一次同步的进程断在半路，在 App 里接真实服务收拾好（见 `real.testing.tsx`）：库文件夹还停在前一版，
// 收好、再同步一次以前，用的哪一套也读不出来。
import { cleanup, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  answer,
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

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

const FILES = [".claude/CLAUDE.md", ".claude-personal/CLAUDE.md"];

test.runIf(ownerDouble())(
  "断在半路的同步先恢复到写入以前，下一次全部写成",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.sevenLandings();
    const ask = (method: string, params: Record<string, unknown>) =>
      lab.invoke("api_call", { method, params });
    const note = { kind: "note", id: "guardrails" };
    const { content, version } = (await ask("library.read", note))
      .data as Record<string, string>;
    // 存了就同步，那个进程断在半路：没有答复。
    lab.midway("", "", { writes: 2, end: true });
    await ask("library.write", {
      ...note,
      content: content.replace("改动之前", "动手之前"),
      expected: version,
    }).catch(() => null);
    for (const file of FILES) expect(lab.read(file)).toContain("动手之前");

    // 有别的读取占着锁时，`interrupted` 和 `damaged` 不在回答里：等上一页要的都答完，排在后面的也问过。
    const settled = async () => {
      cleanup();
      let seen = -1;
      while (seen !== invoke.mock.calls.length) {
        seen = invoke.mock.calls.length;
        await Promise.allSettled(invoke.mock.results.map((r) => r.value));
        await new Promise((done) => setTimeout(done, 200));
      }
    };
    // 那份记录读不了时，页面照样打得开，说是哪个文件、怎么办。
    const journal = ".config/continuo/state/writer/journal.json";
    const record = lab.read(journal);
    lab.put(journal, "{");
    open("todo");
    const lost = await pick(/有一份记录读不了/);
    await holds("writer/journal.json", lost);
    await holds("从备份放回这个文件，再同步一次", lost);
    await settled();
    open("sync");
    await says("有一份记录读不了");
    await holds("writer/journal.json");
    expect(page()).not.toContain("上次写到一半停了");
    lab.put(journal, record);
    await settled();

    // 同步页先说，带去收拾的地方。
    open("sync");
    await says("上次写到一半停了");
    open("agents");
    await says("上一次同步或收内容进来还没做完，这次没有做任何改动");
    await settled();
    open("todo");
    const cut = await pick(/上次没写完|写到一半/);
    await click("恢复到写入前", cut);
    await answer("去确认");
    await says("恢复了 2 个文件。");
    for (const file of FILES) expect(lab.read(file)).toContain("改动之前");

    open("sync");
    await click(/^立即同步|^再试一次/);
    await says(/写好了/);
    expect(page()).not.toContain("写到一半停了");
    for (const file of FILES) expect(lab.read(file)).toContain("动手之前");
    open("agents");
    await waitFor(() => expect(page()).toContain("都写进去了"), LONG);
    expect(page()).not.toContain("还没做完");
  },
);
