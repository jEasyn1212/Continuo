// 一台电脑删了，另一台改了，在 App 里接真实服务选留哪一份；私有仓库就在临时 HOME 旁边。
import { cleanup } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  choose,
  click,
  holds,
  open,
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

test.runIf(ownerDouble())(
  "留下这台电脑删掉的那条，先说会放回哪里，选了就真的放回去",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.privateLibrary();
    lab.reviewed({
      "notes/catalog.md": "---\ntitle: 编目\n---\n先编号，再上架。\n",
      "sets/work.toml": 'title = "工作"\nalways = ["catalog"]\n',
    });
    lab.cli("sync");
    lab.elsewhere({ "notes/catalog.md": (old) => `${old}别忘了贴标签。\n` });
    lab.delete("note", "catalog");
    expect(lab.read("library/sets/work.toml")).not.toContain("catalog");

    open("sync");
    await click(/^立即同步|^再试一次/);
    await says("停着，等你选一份");
    open("todo");
    const item = await pick(/编目|catalog/);
    await holds("会放回「工作」", item);
    await holds("删掉它，也从「工作」去掉", item);
    await choose("radio", /留私有仓库的/);
    await click("就用这一份", item);
    await answer("去确认");
    await says(/按你选的合好了/);
    expect(lab.read("library/notes/catalog.md")).toContain("贴标签");
    expect(lab.read("library/sets/work.toml")).toContain("catalog");
  },
);
