// The shell against the real service: the Web bridge, the CLI and a temporary HOME with
// fictional agents. Needs the CLI: cargo build -p continuo-cli
import { execFileSync } from "node:child_process";
import {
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
  configure,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
// @ts-expect-error plain JavaScript without types
import { startWebServer } from "../web/server.mjs";
import { App } from "./App";

// Every answer comes from a real CLI process: the default second is too short on a busy machine.
configure({ asyncUtilTimeout: 30_000 });
const binary = path.resolve(
  import.meta.dirname,
  "../../../target/debug/continuo",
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
const git = (cwd: string, ...args: string[]) =>
  execFileSync(
    "git",
    [
      ...["core.hooksPath=/dev/null", "core.autocrlf=false"],
      ...["user.name=T", "user.email=t@example.invalid"],
    ]
      .flatMap((setting) => ["-c", setting])
      .concat(args),
    { env: env(), cwd: path.join(home, cwd), encoding: "utf8" },
  ).trim();

/** A library with the imported layout and a second one, the way a reviewed edit lands. */
function library() {
  cli("init", "--repo", "~/library", "--device", "paper-desk");
  const root = ["import", "--agent", "claude-code", "--root", "~/.claude"];
  cli(...root, "--digest", cli(...root, "--preview").digest);
  put(
    "library/layouts/travel.toml",
    'title = "旅途轻装"\n\n[[targets]]\nid = "claude-code"\nagent = "claude-code"\nhome = "~/.claude"\n',
  );
  git("library", "add", "--", "layouts/travel.toml");
  git("library", "commit", "--quiet", "-m", "edit: reviewed");
  git(
    ".config/continuo/staging",
    "update-ref",
    "refs/heads/main",
    git("library", "rev-parse", "HEAD"),
  );
}
async function open(permissions: object = {}) {
  server = await startWebServer({
    binary,
    assets: path.join(dir, "assets"),
    port: 0,
    env: env(),
    ...permissions,
  });
  // Node's fetch wants an absolute URL and its own AbortSignal; a browser adds the Origin.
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
const heading = (name: string) =>
  screen.findByRole("heading", { level: 1, name });
const click = (name: string, within_ = screen as ReturnType<typeof within>) =>
  act(async () => fireEvent.click(within_.getByRole("button", { name })));

beforeEach(() => {
  dir = realpathSync(mkdtempSync(path.join(tmpdir(), "continuo-shell-")));
  home = path.join(dir, "home");
  put(".claude/CLAUDE.md", "# Paper rules\n\nWrite the test first.\n");
  put("../assets/index.html", "<!doctype html><title>Continuo</title>");
  sent = [];
  sessionStorage.clear();
});
afterEach(async () => {
  cleanup();
  vi.unstubAllGlobals();
  await server.close();
  rmSync(dir, { recursive: true, force: true });
});

test("Without a library there are only the two entries, and no navigation", async () => {
  await open({ admin: true });
  await heading("开始使用 Continuo");
  expect(window.location.hash).toBe("");
  expect(screen.queryByRole("navigation")).toBeNull();
  const entries = within(screen.getByRole("main")).getAllByRole("button");
  expect(entries.map((b) => b.querySelector("strong")!.textContent)).toEqual([
    "从这台电脑导入",
    "从私有仓恢复",
  ]);

  await act(async () => fireEvent.click(entries[0]));
  // The new view's heading gets the focus, and the agents come from the real search.
  expect(document.activeElement).toBe(await heading("从这台电脑导入"));
  await screen.findByText("Claude Code");
  expect(screen.queryByText("Codex")).toBeNull();
  await click("返回");
  await act(async () =>
    fireEvent.click(screen.getByRole("button", { name: /从私有仓恢复/ })),
  );
  await heading("从私有仓恢复");
  expect(screen.getAllByText("尚未提供").length).toBeGreaterThan(0);
});

test("With a library there are three pages that show what the service says", async () => {
  library();
  await open({ admin: true });
  await heading("知识库");
  const nav = screen.getByRole("navigation", { name: "主导航" });
  expect(
    within(nav)
      .getAllByRole("button")
      .map((b) => b.textContent),
  ).toEqual(["知识库", "本机应用", "同步"]);
  await screen.findByRole("heading", {
    level: 2,
    name: "claude-code-instructions",
  });

  await click("本机应用", within(nav));
  expect(document.activeElement).toBe(await heading("本机应用"));
  expect(within(nav).getByRole("button", { current: "page" }).textContent).toBe(
    "本机应用",
  );
  await screen.findByText("还没写入");

  await click("同步", within(nav));
  await heading("同步");
  expect(screen.getByText("已存到本机")).toBeTruthy();
  expect(screen.getByText(/还没推送过/)).toBeTruthy();
  await screen.findByText("还没有写入过");
});

test("A browser sees the request but can never confirm it", async () => {
  library();
  await open({ admin: true, writes: true });
  await heading("知识库");
  await click("本机应用");
  await screen.findByRole("button", { name: "预览切换到 旅途轻装" });
  await click("预览切换到 旅途轻装");
  await screen.findByRole("button", { name: "切换到这个布局" });
  await click("切换到这个布局");
  const dialog = await screen.findByRole("dialog");
  expect(dialog.getAttribute("aria-label")).toBe(
    "「切换布局」不能在浏览器里确认",
  );
  expect(dialog.textContent).toMatch(/确认码 [0-9A-F]{4}-[0-9A-F]{4}/);
  expect(dialog.textContent).toContain("还没有做任何改动");
  expect(dialog.textContent).toMatch(
    /continuo layout select --layout travel --plan [0-9a-f]{64}/,
  );
  expect(
    within(dialog)
      .getAllByRole("button")
      .map((b) => b.textContent),
  ).toEqual(["复制", "知道了"]);
  await click("知道了");
  expect(sent.filter((m) => m === "layout.select")).toHaveLength(1);
  const { layouts } = cli("call", "layout.list");
  expect(layouts.find((l: { selected: boolean }) => l.selected).id).not.toBe(
    "travel",
  );
  expect(readFileSync(path.join(home, ".claude/CLAUDE.md"), "utf8")).toContain(
    "Paper rules",
  );
});

test("Read-only Web says what is off and offers no switch", async () => {
  library();
  await open();
  await heading("知识库");
  await screen.findByText("未开启：保存、联网、本机配置");
  await click("本机应用");
  await screen.findByText(/加上 --allow-admin 就能看到/);
  expect(screen.queryByRole("button", { name: /预览切换/ })).toBeNull();
  expect(sent).not.toContain("local.status");
});

test("A used launch address leads back to the terminal", async () => {
  await open();
  await heading("开始使用 Continuo");
  cleanup();
  sessionStorage.clear();
  window.location.hash = new URL(server.launchUrl).hash;
  render(<App />);
  const notice = await screen.findByRole("alert");
  expect(notice.textContent).toContain("还没有连上本机服务");
  expect(notice.textContent).toContain("一次性地址");
});
