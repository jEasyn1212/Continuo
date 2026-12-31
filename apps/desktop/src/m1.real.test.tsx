// docs/acceptance-m1.md 的 G2 和 G3 里带页面或 HTTP 的部分。终端、MCP 和 App 各自问服务的，在
// crates/continuo-cli/tests/m1_interfaces.rs 里比。
import { createHash } from "node:crypto";
import {
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { cleanup, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { Lab, mayConfirm } from "./common/lab.testing";
import { choose, click, fill, LONG, open, says } from "./common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Tree = Record<string, string>;
/** 验收表要的：应当怎样，实际怎样。 */
function record(id: string, steps: object[]) {
  const dir = path.resolve(
    import.meta.dirname,
    "../../../target/acceptance/m1",
  );
  mkdirSync(dir, { recursive: true });
  writeFileSync(
    path.join(dir, `${id}.json`),
    `${JSON.stringify({ id, steps }, null, 2)}\n`,
  );
}

describe.runIf(mayConfirm())("有人能确认时", () => {
  let lab: Lab;
  beforeEach(() => {
    sessionStorage.clear();
    localStorage.clear();
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
  });
  afterEach(async () => {
    cleanup();
    await lab.close();
  });

  /** 这个 HOME 里不归 Continuo 自己的每个文件、文件夹和链接。 */
  function outside(): Tree {
    const tree: Tree = {};
    const walk = (name: string) => {
      const file = path.join(lab.home, name);
      const stat = lstatSync(file);
      const mode = (stat.mode & 0o7777).toString(8);
      if (stat.isDirectory()) {
        tree[name] = `folder ${mode}`;
        for (const child of readdirSync(file)) {
          const at = path.join(name, child);
          if (at !== "library" && at !== ".config/continuo") walk(at);
        }
      } else if (stat.isSymbolicLink())
        tree[name] = `link ${readlinkSync(file)}`;
      else
        tree[name] = `${mode} ${createHash("sha256")
          .update(readFileSync(file))
          .digest("hex")}`;
    };
    walk("");
    return tree;
  }
  const changed = (before: Tree, after: Tree) =>
    [...new Set([...Object.keys(before), ...Object.keys(after)])]
      .filter((file) => before[file] !== after[file])
      .sort();

  test("App 里改一条共用的正好动这个 HOME 里 5 个文件，改一条工作的正好 3 个", async () => {
    lab.sevenLandings();
    const steps: object[] = [];
    for (const [id, line, expected] of [
      [
        "guardrails",
        "改完要跑一遍测试。",
        [
          ...[".claude-personal/CLAUDE.md", ".claude/CLAUDE.md"],
          ...[".codex/AGENTS.md", ".hermes/SOUL.md"],
          ".hermes/profiles/mambo/SOUL.md",
        ],
      ],
      [
        "catalog",
        "登记日期。",
        [".claude/CLAUDE.md", ".codex/work.config.toml", ".hermes/SOUL.md"],
      ],
    ] as const) {
      const before = outside();
      open(`prompts/${id}`);
      await choose("radio", /^写$/);
      await fill("正文", (old) => `${old}${line}\n`);
      await says(/^保存后会写进 \d 份配置/);
      await click(/^看改了哪/);
      const files = await screen.findByRole(
        "list",
        { name: "会改的 agent 文件" },
        LONG,
      );
      expect(within(files).getAllByRole("listitem")).toHaveLength(
        expected.length,
      );
      // 只是看，什么都没动。
      expect(changed(before, outside())).toEqual([]);
      await click(/^保存/);
      await says("存好了");
      const after = outside();
      const found = changed(before, after);
      steps.push({
        ...{ step: id, expected, actual: found },
        files: found.map((file) => ({
          ...{ path: file, before: before[file], after: after[file] },
        })),
      });
      record("G3-app", steps);
      expect(found).toEqual([...expected]);
      for (const file of expected) expect(lab.read(file)).toContain(line);
    }
  });

  test("浏览器走 HTTP 拿到的和终端一样，而且什么都确认不了", async () => {
    lab.sevenLandings();
    await lab.open({ admin: true, writes: true, network: true });
    const launch = window.location.hash.replace("#launch=", "");
    const post = async (to: string, token: string, body: object) =>
      (
        await fetch(to, {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            "X-Continuo-Client": "web-v1",
            Authorization: `Bearer ${token}`,
          },
          body: JSON.stringify(body),
        })
      ).json();
    const { data } = await post("/api/session", "", { launch });
    const steps: object[] = [];
    const same = async (method: string, params: object = {}) => {
      const web = await post("/api/call", data.token, { method, params });
      const terminal = await lab.invoke("api_call", {
        method,
        params: params as Record<string, unknown>,
      });
      // 最早一次没推的提交过了多久，什么时候问就是多少。
      if (method === "sync.status")
        for (const { data } of [web, terminal] as {
          data: Record<string, unknown>;
        }[]) {
          expect(data.backlog_seconds).toEqual(expect.any(Number));
          data.backlog_seconds = "seconds";
        }
      steps.push({ step: method, expected: terminal, actual: web });
      record("G2-http", steps);
      expect(web, method).toEqual(terminal);
      return web;
    };
    for (const method of [
      ...["system.describe", "adapter.list", "library.list", "layout.list"],
      ...["local.status", "local.receipts", "sync.status", "sync.held"],
    ])
      await same(method);
    const note = { kind: "note", id: "guardrails" };
    const { version } = (await same("library.read", note)).data;
    await same("library.read", { kind: "note", id: "nowhere" });
    const edit = { ...note, content: "先看。\n", expected: version };
    await same("library.preview", { action: "write", ...edit });
    await same("local.plan", { target: "codex" });

    const before = outside();
    const refused = await post("/api/call", data.token, {
      method: "library.delete",
      params: { ...note, expected: version },
    });
    expect(refused.error.code).toBe("needs_local_confirmation");
    expect(changed(before, outside())).toEqual([]);
    expect(lab.read("library/notes/guardrails.md")).toContain("改动之前");
  });
});
