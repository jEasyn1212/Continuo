// G2 and G3 of docs/acceptance-m1.md, the parts with a page or HTTP in them. What the terminal,
// MCP and the service say to the App is compared in crates/continuo-cli/tests/m1_interfaces.rs.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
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
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { App } from "./App";
import { Lab, mayConfirm } from "./common/lab.testing";
import { click, LONG } from "./machine/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Tree = Record<string, string>;
/** What was expected and found, for the acceptance table. */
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

describe.runIf(mayConfirm())("With a person who can confirm", () => {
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

  /** Every file, folder and link in this HOME that is not Continuo's own. */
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

  test("In the App a shared text changes exactly 5 files of this HOME and a work text exactly 3", async () => {
    lab.sevenLandings();
    render(<App />);
    const steps: object[] = [];
    for (const [title, line, expected] of [
      [
        "护栏",
        "改完要跑一遍测试。",
        [
          ...[".claude-personal/CLAUDE.md", ".claude/CLAUDE.md"],
          ...[".codex/AGENTS.md", ".hermes/SOUL.md"],
          ".hermes/profiles/mambo/SOUL.md",
        ],
      ],
      [
        "编目",
        "登记日期。",
        [".claude/CLAUDE.md", ".codex/work.config.toml", ".hermes/SOUL.md"],
      ],
    ] as const) {
      const before = outside();
      const nav = await screen.findByRole("navigation", { name: "条目" }, LONG);
      await click(title, nav);
      const text = (await screen.findByLabelText(
        `「${title}」的正文`,
        {},
        LONG,
      )) as HTMLTextAreaElement;
      await act(async () =>
        fireEvent.change(text, {
          target: { value: `${text.value}${line}\n` },
        }),
      );
      const files = await screen.findByRole(
        "list",
        { name: "会改的原生文件" },
        LONG,
      );
      const rows = within(files).getAllByRole("listitem");
      expect(rows).toHaveLength(expected.length);
      // Seeing it changes nothing.
      expect(changed(before, outside())).toEqual([]);
      const save = screen.getByRole("button", { name: "保存" });
      await waitFor(
        () => expect((save as HTMLButtonElement).disabled).toBe(false),
        LONG,
      );
      await act(async () => fireEvent.click(save));
      await screen.findByText(`「${title}」改好了`, {}, LONG);
      const after = outside();
      const found = changed(before, after);
      steps.push({
        ...{ step: title, expected, actual: found },
        files: found.map((file) => ({
          ...{ path: file, before: before[file], after: after[file] },
        })),
      });
      record("G3-app", steps);
      expect(found).toEqual([...expected]);
      for (const file of expected) expect(lab.read(file)).toContain(line);
    }
  });

  test("Over HTTP the browser gets what the terminal gets, and may confirm nothing", async () => {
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
      // How long ago the oldest unpublished commit was: it depends on when one asks.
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
