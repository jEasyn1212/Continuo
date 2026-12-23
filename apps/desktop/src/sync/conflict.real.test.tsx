// One machine deleted a text, another one edited it: the choice in the App against the real
// service, with the private repository next to a temporary HOME.
import {
  act,
  cleanup,
  fireEvent,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../common/lab.testing";
import {
  answer,
  choose,
  click,
  LONG,
  machine,
  says,
} from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

test.runIf(ownerDouble())(
  "Keeping what this machine deleted says where it goes back, and puts it there",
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

    await machine();
    await click("同步");
    await click("立即同步");
    await says(/同步先停在这里/);
    const tab = await screen.findByRole("tab", { name: /^等你处理/ }, LONG);
    await act(async () => fireEvent.click(tab));
    const conflict = await screen.findByRole(
      "group",
      { name: /catalog/ },
      LONG,
    );
    await within(conflict).findByText(/放回这些组合：「工作」/, {}, LONG);
    expect(conflict.textContent).toContain(
      "选这一边：删掉它，并从这些组合里去掉：「工作」。",
    );
    await choose("radio", /留私有仓的/);
    await click("按选好的合并");
    await answer("去确认");
    await says(/按你选的合好了/);
    expect(lab.read("library/notes/catalog.md")).toContain("贴标签");
    expect(lab.read("library/sets/work.toml")).toContain("catalog");
  },
);
