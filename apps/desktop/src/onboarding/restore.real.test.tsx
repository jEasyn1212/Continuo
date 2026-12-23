// The last steps of 从私有仓恢复 in the App against the real service (see `real.testing.tsx` of
// 本机应用): the layout needs a value only this machine can give.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, mayConfirm } from "../common/lab.testing";
import { answer, click, LONG, region, says } from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

test.runIf(mayConfirm())(
  "A value the layout lacks is set in the wizard, and the writing goes on there",
  async () => {
    localStorage.clear();
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.library();
    lab.put("away/.claude/CLAUDE.md", "# away\n");
    lab.reviewed({
      "layouts/default.toml": lab
        .read("library/layouts/default.toml")
        .replace('"~/.claude"', '"${var:trip}/.claude"'),
    });
    const { head } = lab.cli("call", "sync.status");
    localStorage.setItem(
      "continuo.onboarding",
      JSON.stringify({ entry: "restore", open: true, library: { head } }),
    );
    render(<App />);
    await says(/要先填上 trip，才能写入/);

    const form = await region("先填这台电脑的值");
    const field = await within(form).findByLabelText(/^trip/, {}, LONG);
    await act(async () =>
      fireEvent.change(field, { target: { value: "~/away" } }),
    );
    await click("预览影响", form);
    // Nobody wrote this landing yet, so setting the value makes no sync write it.
    await within(form).findByText(/还没有写进这个 agent/, {}, LONG);
    await click("设成这些值", form);
    await answer("去确认");

    await click(/^写入 \d+ 个文件$/);
    expect(
      screen.queryByRole("region", { name: "先填这台电脑的值" }),
    ).toBeNull();
    await answer("去确认");
    await says("已经写好");
    expect(lab.read("away/.claude/CLAUDE.md")).toContain(
      "Write the test first.",
    );
  },
);
