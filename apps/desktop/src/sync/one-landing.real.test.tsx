// One agent's folder cannot be read, in the App against the real service: only that landing stands
// still, both pages say where and what helps, and the next sync goes on by itself.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { chmodSync } from "node:fs";
import path from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";
import { click, LONG, page, says } from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
const may = (mode: number) =>
  chmodSync(path.join(lab.home, ".hermes/profiles/mambo"), mode);
afterEach(() => {
  cleanup();
  // Or the folder of the test cannot be removed.
  may(0o755);
  return lab.close();
});

test.runIf(ownerDouble())(
  "An agent whose folder cannot be read is left out alone, and catches up once it can",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.sevenLandings();
    may(0o000);
    // Saving writes to the agents at once.
    lab.write("note", "guardrails", (old) =>
      old.replace("改动之前", "动手之前"),
    );

    render(<App />);
    await click("同步");
    await click("立即同步");
    await says(/有 1 个落点没有更新，原因写在上面/);
    expect(page()).toContain("1 个落点这次没有更新，别的都正常");
    expect(page()).toContain("~/.hermes/profiles/mambo 没有权限读这个目录");
    expect(page()).not.toContain("没有成功");
    expect(lab.read(".claude/CLAUDE.md")).toContain("动手之前");

    // The place is named once, however many of its parts could not be read.
    const said = screen.getByText("1 个落点这次没有更新，别的都正常");
    expect(within(said.parentElement!).getAllByRole("listitem")).toHaveLength(
      1,
    );
    const tab = await screen.findByRole("tab", { name: "等你处理" }, LONG);
    expect(page()).not.toMatch(/等你确认|去确认/);
    await act(async () => fireEvent.click(tab));
    const cards = await screen.findAllByRole("article", {}, LONG);
    for (const card of cards) {
      expect(card.textContent).toContain("先停着，现在不用你决定");
      expect(card.textContent).toContain("~/.hermes/profiles/mambo 没有权限");
      expect(within(card).queryAllByRole("button")).toHaveLength(0);
    }

    await click("本机应用");
    await screen.findByText(/停着，没有写/, {}, LONG);
    expect(page()).toContain("~/.hermes/profiles/mambo：没有权限读这个目录");
    expect(page()).not.toContain("等你决定");

    may(0o755);
    expect(lab.read(".hermes/profiles/mambo/SOUL.md")).toContain("改动之前");
    await click("同步");
    await click("立即同步");
    await says(/本机应用了/);
    await waitFor(() => expect(page()).not.toContain("个落点这次没有更新"), {
      timeout: 30_000,
    });
    expect(lab.read(".hermes/profiles/mambo/SOUL.md")).toContain("动手之前");
  },
);
