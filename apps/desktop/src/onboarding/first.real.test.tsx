// Both wizards in the App against the real service (see `real.testing.tsx` of 本机应用): what the
// first machine imports is taken over there, and restored on a second one with the address and
// the recovery passphrase alone.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { readFileSync } from "node:fs";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";
import {
  answer,
  choose,
  LONG,
  page,
  region,
  says,
} from "../machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

/** Fictional, and never on a page or in an answer to one. */
const TOKEN = "fictional-heron-pencil-4";
const SECOND = "fictional-stork-eraser-5";
const FOLD = "---\nname: fold\ndescription: Folds paper.\n---\nFold once.\n";

const OWN = "Said on this machine only.\n";

const labs: Lab[] = [];
afterEach(async () => {
  cleanup();
  for (const lab of labs.splice(0)) await lab.close();
});

const type = async (label: string, value: string) => {
  const field = await screen.findByLabelText(label, {}, LONG);
  act(() => {
    fireEvent.change(field, { target: { value } });
    fireEvent.blur(field);
  });
};
const step = (title: string) =>
  waitFor(() => {
    const now = document.querySelector('[aria-current="step"] h2');
    expect(now?.textContent, page()).toBe(title);
  }, LONG);
/** The page reads everything again after each step, and its buttons are off meanwhile. */
const press = (name: string | RegExp, hidden = false) =>
  waitFor(() => {
    const [button] = screen.getAllByRole<HTMLButtonElement>("button", {
      name,
      hidden,
    });
    expect(button.disabled, page()).toBe(false);
    act(() => void fireEvent.click(button));
  }, LONG);
const confirmed = async (name: string | RegExp, hidden = false) => {
  await press(name, hidden);
  await answer("去确认");
};

/** Both connections, with one answer, once the person ticked them. */
async function releases() {
  const waiting = await region("要放行的连接");
  expect(waiting.textContent).toContain("有 2 条连接还没有放行");
  for (const name of ["press", "crane"])
    expect(waiting.textContent).toMatch(
      new RegExp(
        `交给：https://${name}\\.paper\\.invalid/mcp写到：[^：]*\\.claude\\.json`,
      ),
    );
  const boxes = within(waiting).getAllByRole<HTMLInputElement>("checkbox");
  expect(boxes.map((box) => box.checked)).toEqual([false, false, false]);
  await act(async () => fireEvent.click(boxes[0]));
  await confirmed("放行这 2 条");
  await says(/放行了 2 条，已经写进配置文件/);
  await waitFor(() => {
    expect(screen.getAllByText("上次在这里放行过")).toHaveLength(2);
    expect(screen.queryByRole("region", { name: "要放行的连接" })).toBeNull();
  }, LONG);
}

// Connecting the private repository is the device owner's to confirm.
test.runIf(ownerDouble())(
  "What the first machine imports is restored on a second one",
  async () => {
    const [desk, travel] = [new Lab(), new Lab()];
    labs.push(desk, travel);
    const heard: string[] = [];
    const sit = (lab: Lab) => {
      cleanup();
      localStorage.clear();
      invoke.mockImplementation(
        async (...call: Parameters<typeof lab.invoke>) => {
          const said = await lab.invoke(...call);
          heard.push(JSON.stringify(said));
          return said;
        },
      );
      render(<App />);
    };
    for (const lab of labs) lab.codex();
    desk.put(".claude/skills/fold/SKILL.md", FOLD);
    desk.put(
      ".claude.json",
      JSON.stringify({
        account: "paper",
        mcpServers: {
          press: {
            type: "http",
            url: "https://press.paper.invalid/mcp",
            headers: { Authorization: `Bearer ${TOKEN}` },
          },
          crane: {
            type: "http",
            url: "https://crane.paper.invalid/mcp",
            headers: { Authorization: `Bearer ${SECOND}` },
          },
        },
      }),
    );
    for (const file of [".claude/CLAUDE.md", ".codex/AGENTS.md"])
      travel.put(file, OWN);
    desk.bare();
    travel.remote = desk.remote;
    travel.paper = desk.paper;

    sit(desk);
    await press(/从这台电脑导入/);
    await type("知识库放在哪里", "~/library");
    await type("这台电脑叫什么", "studio-mac");
    await press("建立知识库");
    await step("连上私有仓");
    await confirmed("知道了");
    await type("私有仓地址", desk.remote);
    await confirmed("核对并连接");
    await step("挑选并导入内容");
    for (const name of ["press", "crane"]) {
      await choose("checkbox", new RegExp(`^${name}`));
      await act(async () =>
        fireEvent.change(
          screen.getByLabelText(`${name} 的密钥 /headers/Authorization`),
          { target: { value: "encrypted" } },
        ),
      );
    }
    await press("核对要导入的内容");
    await says("先创建恢复口令");
    // Never the keychain of whoever runs this. The button is behind a question.
    await confirmed("改存成文件", true);
    await confirmed("创建恢复口令");
    await confirmed(/^导入这 \d+ 项$/);
    await step("接管这台电脑上的 agent");
    await confirmed("按这份计划接管");
    await step("收尾");
    await releases();
    await press("完成，打开知识库");
    await screen.findByRole("heading", { level: 1, name: "知识库" }, LONG);
    for (const token of [TOKEN, SECOND])
      expect(desk.read(".claude.json")).toContain(token);

    sit(travel);
    await press(/从私有仓恢复/);
    await type("私有仓地址", desk.remote);
    await type("知识库放在哪里", "~/library");
    await type("这台电脑叫什么", "travel-mac");
    await confirmed("核对并取回");
    await step("恢复密钥");
    await says(/库里有加密的内容/);
    await confirmed("改存成文件", true);
    await confirmed("用恢复口令加入这台电脑");
    await confirmed("知道了");
    await press("同步");
    await step("选布局");
    await confirmed("用这个布局");
    await step("预览并写入这台电脑");
    for (const agent of ["Claude Code", "Codex"]) {
      const row = await screen.findByRole("listitem", { name: agent }, LONG);
      await waitFor(() => {
        const write = within(row).getByRole<HTMLButtonElement>("button", {
          name: /^写入 \d+ 个文件$/,
        });
        expect(write.disabled).toBe(false);
        act(() => void fireEvent.click(write));
      }, LONG);
      await answer("去确认");
      await within(row).findByText("已经写好", {}, LONG);
    }
    await press("下一步");
    await step("收尾");
    await releases();
    await press("完成，打开知识库");
    await screen.findByRole("heading", { level: 1, name: "知识库" }, LONG);

    // The same words, after what the second machine had of its own.
    for (const file of [".claude/CLAUDE.md", ".codex/AGENTS.md"])
      expect(travel.read(file), file).toBe(OWN + desk.read(file));
    const fold = ".claude/skills/fold/SKILL.md";
    expect([desk.read(fold), travel.read(fold)]).toEqual([FOLD, FOLD]);
    const connections = (lab: Lab) =>
      JSON.parse(lab.read(".claude.json")).mcpServers;
    expect(connections(travel)).toEqual(connections(desk));
    const { press: one, crane } = connections(travel);
    expect(one.headers.Authorization).toBe(`Bearer ${TOKEN}`);
    expect(crane.headers.Authorization).toBe(`Bearer ${SECOND}`);
    const paper = readFileSync(desk.paper, "utf8");
    for (const secret of [TOKEN, SECOND, paper])
      expect(heard.filter((said) => said.includes(secret))).toEqual([]);
  },
);
