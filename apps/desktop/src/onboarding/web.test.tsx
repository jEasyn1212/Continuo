// The wizards in a browser against the real service: the Web bridge, the CLI and a temporary
// HOME with fictional agents. A browser can never confirm, so this covers what it can do alone,
// what the service really answers, and where it leads instead. Needs the CLI:
// cargo build -p continuo-cli
import { existsSync, symlinkSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab } from "../common/lab.testing";

let lab: Lab;
async function open(permissions: object) {
  await lab.open(permissions);
  render(<App />);
}
// The real service does real Git work, which a loaded machine stretches.
const patient = { timeout: 30_000 };
vi.setConfig({ testTimeout: 90_000 });
async function click(name: string | RegExp) {
  await waitFor(
    () =>
      expect(
        screen.getByRole<HTMLButtonElement>("button", { name }).disabled,
      ).toBe(false),
    patient,
  );
  await act(async () => fireEvent.click(screen.getByRole("button", { name })));
}
const type = (label: string, value: string) =>
  act(async () =>
    fireEvent.change(screen.getByLabelText(label), { target: { value } }),
  );
const step = (title: string) =>
  waitFor(
    () =>
      expect(
        document.querySelector('[aria-current="step"] h2')?.textContent,
      ).toBe(title),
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

test("A browser makes the library, finds the content, and leaves the import to the terminal", async () => {
  await open({ writes: true, admin: true, network: true });
  await click(/从这台电脑导入/);
  // What there is to import shows before anything is made.
  await screen.findByRole("checkbox", { name: /Claude Code/ }, patient);
  await type("知识库放在哪里", "~/library");
  await type("这台电脑叫什么", "paper-desk");
  await click("建立知识库");
  await step("连上私有仓");
  expect(existsSync(path.join(lab.home, "library"))).toBe(true);

  // Reopened: the library is there, so it goes on and does not make a second one.
  cleanup();
  render(<App />);
  await step("连上私有仓");
  await click("以后再连");
  await screen.findByText("已勾选 1 项", {}, patient);
  const page = document.body.textContent!;
  expect(page).toContain("claude-code-instructions");
  expect(page).toContain("gallery");
  expect(page).toContain("含 1 个密钥");
  expect(page).not.toContain("fictional-value");
  expect(localStorage.getItem("continuo.onboarding")).not.toContain(
    "Paper rules",
  );

  const before = lab.cli("call", "sync.status").head;
  await click("核对要导入的内容");
  await click("导入这 1 项");
  const dialog = await screen.findByRole("dialog", {}, patient);
  expect(dialog.textContent).toContain("不能在浏览器里确认");
  expect(dialog.textContent).toContain("continuo call import.batch_commit");
  await click("知道了");
  expect(document.body.textContent).toContain("这一步要到别处做完");
  expect(lab.cli("call", "sync.status").head).toBe(before);
  expect(lab.read(".claude/CLAUDE.md")).toBe(
    "# Paper rules\n\nWrite the test first.\n",
  );
  expect(lab.sent.filter((s) => s.method === "repo.init")).toHaveLength(1);
});

test("Only the configurations surely in use are ticked, each other one says why", async () => {
  // Two in use, one skills directory; a copy, another program's folder, and one nobody can tell.
  lab.put(".claude/skills/fold/SKILL.md", "---\nname: fold\n---\nOnce.\n");
  lab.put(".claude-personal/CLAUDE.md", "# Home\n");
  lab.put(".claude-personal/.claude.json", "{}");
  symlinkSync(
    path.join(lab.home, ".claude/skills"),
    path.join(lab.home, ".claude-personal/skills"),
  );
  lab.put(".claude-personal copy/.claude.json", "{}");
  lab.put(".claude-mem/settings.json", "{}");
  lab.put(".claude-quiet/settings.json", "{}");
  await open({ writes: true, admin: true });
  await click(/从这台电脑导入/);
  await screen.findAllByRole("checkbox", { name: /Claude Code/ }, patient);
  const found = [
    ...screen
      .getByRole("region", { name: "这台电脑上的 agent" })
      .querySelectorAll("li"),
  ].map((row) => [
    row.querySelector<HTMLInputElement>("input")!.checked,
    /名字像备份|别的工具|看不出/.exec(row.textContent!)?.[0],
  ]);
  expect(found).toEqual([
    [true, undefined],
    [false, "别的工具"],
    [true, undefined],
    [false, "名字像备份"],
    [false, "看不出"],
  ]);
});

test("A read-only browser says what is off instead of offering the step", async () => {
  await open({});
  await click(/从这台电脑导入/);
  await screen.findByText("网页没有开启这一步需要的权限");
  expect(screen.queryByRole("button", { name: "建立知识库" })).toBeNull();
  await click("返回");
  await click(/从私有仓恢复/);
  await screen.findByText("网页没有开启这一步需要的权限");
  expect(screen.queryByRole("button", { name: "核对并取回" })).toBeNull();
});

test("Joining is led to the terminal with the same values", async () => {
  await open({ writes: true, admin: true, network: true });
  await click(/从私有仓恢复/);
  await type("私有仓地址", "git@github.com:paper/home.git");
  await type("知识库放在哪里", "~/library");
  await type("这台电脑叫什么", "paper-desk");
  await click("核对并取回");
  const dialog = await screen.findByRole("dialog", {}, patient);
  expect(dialog.textContent).toContain(
    "continuo join --remote git@github.com:paper/home.git --repo '~/library' --device paper-desk",
  );
  await click("知道了");
  expect(existsSync(path.join(lab.home, "library"))).toBe(false);
});

test("What the service refuses to take over is shown with its reasons", async () => {
  lab.put(".claude.json", "{}");
  lab.put(".codex/config.toml", "");
  lab.library();
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({
      entry: "import",
      open: true,
      library: { head: lab.cli("call", "sync.status").head },
    }),
  );
  await open({ writes: true, admin: true, network: true });
  await step("接管这台电脑上的 agent");
  const notice = await screen.findByText(
    /还不能接管，先解决这 \d+ 处/,
    {},
    patient,
  );
  expect(notice.parentElement!.textContent).toContain(
    "缺少必需的 agent 落点：codex",
  );
  await click("先不接管");
  await step("收尾");
});
