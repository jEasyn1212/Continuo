// 第一次打开这几页在浏览器里：网页桥、真的 CLI、临时 HOME。浏览器不能确认，所以看它自己能做什么、
// 要确认的带去哪里做完、没开权限时怎么说。
import { existsSync, symlinkSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Lab } from "../../common/lab.testing";
import { App } from "../../shell/App";

let lab: Lab;
const patient = { timeout: 15_000 };
vi.setConfig({ testTimeout: 90_000 });
const page = () => document.body.textContent!;

const DOORS = { import: /^从这台电脑开始/, restore: /^从私有仓库恢复/ };
/** 地址里带着一次性的钥匙，不能先改，从门里进去。 */
async function open(permissions: object, entry: keyof typeof DOORS) {
  await lab.open(permissions);
  render(<App />);
  await click(DOORS[entry]);
}
async function click(name: string | RegExp) {
  await waitFor(
    () =>
      expect(
        screen.getByRole<HTMLButtonElement>("button", { name }).disabled,
        page(),
      ).toBe(false),
    patient,
  );
  await act(async () => fireEvent.click(screen.getByRole("button", { name })));
}
const type = async (label: string, value: string) => {
  const field = await screen.findByLabelText(label, {}, patient);
  await act(async () => fireEvent.change(field, { target: { value } }));
};
const at = (title: string | RegExp) =>
  waitFor(
    () =>
      expect(
        screen.getByRole("heading", { level: 1 }).textContent,
        page(),
      ).toMatch(title),
    patient,
  );

beforeEach(() => {
  lab = new Lab();
  lab.put(
    ".claude.json",
    JSON.stringify({
      mcpServers: {
        gallery: {
          type: "http",
          url: "https://gallery.invalid",
          headers: { Authorization: "Bearer fictional-value" },
        },
      },
    }),
  );
  sessionStorage.clear();
  localStorage.clear();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});

test("建库、找内容能在浏览器里做，收进来带到终端去确认", async () => {
  await open({ writes: true, admin: true, network: true }, "import");
  await type("文件夹", "~/library");
  await type("这台电脑叫", "paper-desk");
  await click("建好，去挑内容");
  await at(/^找到 \d+ 份配置/);
  expect(existsSync(path.join(lab.home, "library"))).toBe(true);
  await click("收 gallery，不要密钥");
  expect(page()).not.toContain("fictional-value");
  expect(localStorage.getItem("continuo.onboarding")).not.toContain(
    "Paper rules",
  );

  const before = lab.cli("call", "sync.status").head;
  await click("收进来");
  const dialog = await screen.findByRole("dialog", {}, patient);
  expect(dialog.textContent).toContain("不能在浏览器里确认");
  expect(dialog.textContent).toContain("continuo call import.batch_commit");
  await click("知道了");
  expect(page()).toContain("这一步要到别处做完");
  expect(lab.cli("call", "sync.status").head).toBe(before);
  expect(lab.read(".claude/CLAUDE.md")).toBe(
    "# Paper rules\n\nWrite the test first.\n",
  );
  expect(lab.sent.filter((s) => s.method === "repo.init")).toHaveLength(1);
});

test("真在用的才替人勾上，备份、别的工具的、看不出的各说为什么", async () => {
  // 两份在用、共用一个技能文件夹；一份备份、一份别的程序的、一份谁也说不准。
  const skill = "---\nname: fold\ndescription: fold\n---\nOnce.\n";
  lab.put(".claude/skills/fold/SKILL.md", skill);
  lab.put(".claude-personal/CLAUDE.md", "# Home\n");
  lab.put(".claude-personal/.claude.json", "{}");
  symlinkSync(
    path.join(lab.home, ".claude/skills"),
    path.join(lab.home, ".claude-personal/skills"),
  );
  lab.put(".claude-personal copy/.claude.json", "{}");
  lab.put(".claude-mem/settings.json", "{}");
  lab.put(".claude-quiet/settings.json", "{}");
  await open({ writes: true, admin: true, network: true }, "import");
  await type("文件夹", "~/library");
  await type("这台电脑叫", "paper-desk");
  await click("建好，去挑内容");
  await at(/^找到 \d+ 份配置/);
  const found = (
    await screen.findAllByRole("group", { name: /^Claude Code / }, patient)
  ).map((line) => [
    path.basename(line.getAttribute("aria-label")!),
    within(line).getByRole<HTMLInputElement>("checkbox").checked,
    /像备份|像别的工具|看不出/.exec(line.textContent!)?.[0],
  ]);
  expect(
    Object.fromEntries(found.map(([name, ...rest]) => [name, rest])),
  ).toEqual({
    ".claude": [true, undefined],
    ".claude-personal": [true, undefined],
    ".claude-personal copy": [false, "像备份"],
    ".claude-mem": [false, "像别的工具"],
    ".claude-quiet": [false, "看不出"],
  });
});

test("只能看的网页：说清没开权限，不给点了会失败的按钮", async () => {
  await open({}, "import");
  await screen.findByText("网页没有开启这一步需要的权限", {}, patient);
  expect(screen.queryByRole("button", { name: /^建好/ })).toBeNull();
  await click("返回");
  await click(/^从私有仓库恢复/);
  await screen.findByText("网页没有开启这一步需要的权限", {}, patient);
  expect(screen.queryByRole("button", { name: "取回来" })).toBeNull();
});

test("取回来带到终端，填的都带上，这边什么都没建", async () => {
  await open({ writes: true, admin: true, network: true }, "restore");
  await type("仓库地址", "git@github.com:paper/home.git");
  await type("文件夹", "~/library");
  await type("这台电脑叫", "paper-desk");
  await click("取回来");
  const dialog = await screen.findByRole("dialog", {}, patient);
  expect(dialog.textContent).toContain(
    "continuo join --remote git@github.com:paper/home.git --repo '~/library' --device paper-desk",
  );
  await click("知道了");
  expect(existsSync(path.join(lab.home, "library"))).toBe(false);
});
