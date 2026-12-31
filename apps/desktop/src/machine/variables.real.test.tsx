// The variables of a layout in the App against the real service: a machine that lacks one.
import {
  act,
  cleanup,
  fireEvent,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, mayConfirm } from "../common/lab.testing";
import {
  answer,
  click,
  LONG,
  machine,
  region,
  says,
} from "../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const LOCAL = ".config/continuo/local.toml";
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

test.runIf(mayConfirm())(
  "A missing variable is set here, and only then its landing can be written",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.library();
    lab.put("away/.claude/CLAUDE.md", "# away\n");
    lab.reviewed({
      "layouts/default.toml": lab
        .read("library/layouts/default.toml")
        .replace('"~/.claude"', '"${var:trip}/.claude"'),
    });
    await machine();
    await says("要先设置 trip");
    const panel = await region("布局变量");
    await within(panel).findByText(/还没有值，用到它的落点写不了/, {}, LONG);
    const field = within(panel).getByLabelText(/^trip/);
    const type = (value: string) =>
      act(async () => fireEvent.change(field, { target: { value } }));

    // Never kept in a plain file, and not repeated.
    await type(`ghp_${"a1B2c3D4e5F6".repeat(3)}`);
    await click("预览影响", panel);
    await screen.findByRole("button", { name: "重新预览" }, LONG);
    expect(lab.read(LOCAL)).not.toContain("[vars]");

    await type("~/away");
    await click("预览影响", panel);
    const preview = await region("变量预览");
    // Nobody wrote it yet, so setting the value changes no file; the page shows them next.
    await within(preview).findByText(
      /还没有写进这个 agent，应用或接管以后才会自动更新/,
      {},
      LONG,
    );
    await click("设成这些值", preview);
    await answer("去确认");
    await says("变量已设好，agent 的文件还没有动");
    expect(lab.read(LOCAL)).toContain('[vars]\ntrip = "~/away"\n');
    expect(lab.read("away/.claude/CLAUDE.md")).toBe("# away\n");

    await click("写入到这个 agent");
    await answer("去确认");
    await says(/已写入 \d+ 个文件/);
    expect(lab.read("away/.claude/CLAUDE.md")).toContain(
      "Write the test first.",
    );
  },
);
