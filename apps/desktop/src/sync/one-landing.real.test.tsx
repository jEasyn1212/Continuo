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
const HERMES = ".hermes/profiles/mambo";
let closed = HERMES;
const may = (mode: number) => chmodSync(path.join(lab.home, closed), mode);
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
    closed = HERMES;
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
    // The number is there once the list of what waits is read.
    await says("1 个落点这次没有更新，别的都正常");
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

const TWO = ["codex", "codex-two"]
  .map(
    (id) => `\n[[targets]]\nid = "${id}"\nagent = "codex"\nhome = "~/.${id}"\n`,
  )
  .join("");
test.runIf(ownerDouble())(
  "What shares the place of another landing stands still with it, and both pages say so",
  async () => {
    lab = new Lab();
    closed = ".codex-two";
    invoke.mockImplementation(lab.invoke);
    lab.codex();
    lab.put(".codex-two/config.toml", 'model = "x"\n');
    lab.library();
    lab.reviewed({
      "skills/fold/SKILL.md":
        "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折。\n",
      "sets/common.toml": 'title = "共用"\nskills = ["fold"]\n',
      "layouts/default.toml": `title = "纸馆"\n\n[skills]\ninstall = "copy"\n${TWO}`,
    });
    for (const id of ["codex", "codex-two"])
      lab.confirm("apply", "--target", id);
    const skill = ".agents/skills/fold/SKILL.md";
    expect(lab.read(skill)).toContain("先对折");
    may(0o000);
    // Only the second root is closed; the skill folder both read is fine.
    lab.write("skill", "fold", (old) => old.replace("先对折", "先压平"));

    render(<App />);
    await click("同步");
    await click("立即同步");
    await says("2 个落点这次没有更新，别的都正常");
    // The names of the landings are read again after the round.
    await says(/Codex( \(codex\))?：用的是同一个位置，一起停着/);
    // The result of the round and the state of the files count them the same.
    await says(/有 2 个落点没有更新，原因写在上面/);
    await says("有 2 个落点停着，没有写");
    expect(page()).toContain("~/.codex-two 没有权限读这个目录");
    expect(page()).not.toMatch(/等你确认|等你决定|去确认/);
    expect(lab.read(skill)).toContain("先对折");
    const tab = await screen.findByRole("tab", { name: "等你处理" }, LONG);
    await act(async () => fireEvent.click(tab));
    const cards = await screen.findAllByRole("article", {}, LONG);
    // The same skill for the same reason: one card with both landings, and the change once.
    expect(cards.map((c) => c.textContent)).toHaveLength(1);
    const said = cards[0].textContent!;
    expect(said.split("~/.codex-two 没有权限")).toHaveLength(2);
    expect(said.split("先压平")).toHaveLength(2);
    expect(said).toMatch(/Codex.*Codex.* 和 .*用同一个位置，一起停着/);
    expect(within(cards[0]).queryAllByRole("button")).toHaveLength(0);

    await click("本机应用");
    await waitFor(
      () => expect(screen.getAllByText(/停着，没有写/)).toHaveLength(2),
      LONG,
    );
    expect(page()).not.toMatch(/等你决定|去同步页/);

    may(0o755);
    await click("同步");
    await click("立即同步");
    await says(/本机应用了/);
    expect(lab.read(skill)).toContain("先压平");
    await waitFor(
      () => expect(page()).not.toContain("个落点这次没有更新"),
      LONG,
    );
  },
);
