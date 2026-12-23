// The wizards in a browser against the real service: the Web bridge, the CLI and a temporary
// HOME with fictional agents. A browser can never confirm, so this covers what it can do alone,
// what the service really answers, and where it leads instead. Needs the CLI:
// cargo build -p continuo-cli
import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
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
// @ts-expect-error plain JavaScript without types
import { startWebServer } from "../../web/server.mjs";
import { App } from "../App";

const binary = path.resolve(
  import.meta.dirname,
  "../../../../target/debug/continuo",
);
let dir: string, home: string;
let server: { url: string; launchUrl: string; close: () => Promise<void> };
let sent: string[];
const env = () => ({
  HOME: home,
  PATH: process.env.PATH,
  GIT_ASKPASS: "/usr/bin/true",
  GIT_TERMINAL_PROMPT: "0",
  GIT_CONFIG_NOSYSTEM: "1",
});
const put = (file: string, text: string) => {
  mkdirSync(path.dirname(path.join(home, file)), { recursive: true });
  writeFileSync(path.join(home, file), text);
};
const cli = (...args: string[]) =>
  JSON.parse(
    execFileSync(binary, args, {
      env: env(),
      cwd: home,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }),
  ).data;

async function open(permissions: object) {
  server = await startWebServer({
    binary,
    assets: path.join(dir, "assets"),
    port: 0,
    env: env(),
    ...permissions,
  });
  const { fetch } = globalThis;
  vi.stubGlobal("fetch", (url: string, init: RequestInit) => {
    if (url === "/api/call") sent.push(JSON.parse(String(init.body)).method);
    return fetch(server.url + url, {
      ...init,
      signal: undefined,
      headers: { ...(init.headers as object), Origin: server.url },
    });
  });
  window.location.hash = new URL(server.launchUrl).hash;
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
  dir = realpathSync(mkdtempSync(path.join(tmpdir(), "continuo-onboarding-")));
  home = path.join(dir, "home");
  put(".claude/CLAUDE.md", "# Paper rules\n\nWrite the test first.\n");
  put(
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
  put("../assets/index.html", "<!doctype html><title>Continuo</title>");
  sent = [];
  sessionStorage.clear();
  localStorage.clear();
});
afterEach(async () => {
  cleanup();
  vi.unstubAllGlobals();
  await server.close();
  rmSync(dir, { recursive: true, force: true });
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
  expect(existsSync(path.join(home, "library"))).toBe(true);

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

  const before = cli("call", "sync.status").head;
  await click("核对要导入的内容");
  await click("导入这 1 项");
  const dialog = await screen.findByRole("dialog", {}, patient);
  expect(dialog.textContent).toContain("不能在浏览器里确认");
  expect(dialog.textContent).toContain("continuo call import.batch_commit");
  await click("知道了");
  expect(document.body.textContent).toContain("这一步要到别处做完");
  expect(cli("call", "sync.status").head).toBe(before);
  expect(readFileSync(path.join(home, ".claude/CLAUDE.md"), "utf8")).toBe(
    "# Paper rules\n\nWrite the test first.\n",
  );
  expect(sent.filter((m) => m === "repo.init")).toHaveLength(1);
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
  expect(existsSync(path.join(home, "library"))).toBe(false);
});

test("What the service refuses to take over is shown with its reasons", async () => {
  put(".claude.json", "{}");
  cli("init", "--repo", "~/library", "--device", "paper-desk");
  const root = ["import", "--agent", "claude-code", "--root", "~/.claude"];
  cli(...root, "--digest", cli(...root, "--preview").digest);
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({
      entry: "import",
      open: true,
      library: { head: cli("call", "sync.status").head },
    }),
  );
  await open({ writes: true, admin: true, network: true });
  await step("接管这台电脑上的 agent");
  const notice = await screen.findByText(
    "现在还不能接管，什么都没有改",
    {},
    patient,
  );
  expect(notice.parentElement!.textContent).toContain(
    "缺少必需的 agent 落点：codex",
  );
  await click("先不接管");
  await step("收尾");
});
