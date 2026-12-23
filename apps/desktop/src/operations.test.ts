// @vitest-environment node
// The interface may only call what the real service describes. Needs the CLI:
// cargo build -p continuo-cli
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, expect, test } from "vitest";
import { OPERATIONS, shellQuote, terminalCommand } from "./operations";

const root = path.resolve(import.meta.dirname, "../../..");
const bin = path.join(root, "target/debug");
let home: string;
beforeAll(() => {
  home = mkdtempSync(path.join(tmpdir(), "continuo-ui-"));
});
afterAll(() => rmSync(home, { recursive: true, force: true }));
const env = () => ({
  HOME: home,
  PATH: `${bin}:${process.env.PATH}`,
  GIT_ASKPASS: "/usr/bin/true",
  GIT_TERMINAL_PROMPT: "0",
  GIT_CONFIG_NOSYSTEM: "1",
});

function catalog(): Map<string, { implemented: boolean }> {
  const answer = JSON.parse(
    execFileSync(path.join(bin, "continuo"), ["call", "system.describe"], {
      env: env(),
      encoding: "utf8",
    }),
  );
  return new Map(
    answer.data.operations.map((op: { method: string }) => [op.method, op]),
  );
}

test("The interface names exactly the operations the service has", () => {
  expect(Object.keys(OPERATIONS).sort()).toEqual([...catalog().keys()].sort());
});

test("Every operation a page calls or runs has code behind it", () => {
  const used = new Set<string>();
  for (const file of readdirSync(import.meta.dirname, {
    recursive: true,
    encoding: "utf8",
  })) {
    if (!/\.tsx?$/.test(file) || /\.test\.tsx?$/.test(file)) continue;
    const source = readFileSync(path.join(import.meta.dirname, file), "utf8");
    for (const [, method] of source.matchAll(
      /\b(?:call|run)(?:<[^()]*>)?\(\s*"([^"]+)"/g,
    ))
      used.add(method);
  }
  expect([...used]).toEqual(
    expect.arrayContaining(["sync.status", "layout.list", "layout.select"]),
  );
  const operations = catalog();
  const missing = [...used].filter((m) => !operations.get(m)?.implemented);
  expect(missing).toEqual([]);
});

test("A pasted line reaches the CLI with the same values", () => {
  const nasty = `it's "a" $(touch x) \`id\` \\ 中文`;
  const echoed = spawnSync("bash", ["-c", `printf %s ${shellQuote(nasty)}`], {
    encoding: "utf8",
  });
  expect(echoed.stdout).toBe(nasty);

  expect(terminalCommand("layout.select", { layout: "a b", plan: "c0" })).toBe(
    "continuo layout select --layout 'a b' --plan c0",
  );
  const plan = "0".repeat(64);
  expect(terminalCommand("local.rollback", { receipt: "r1", plan })).toBe(
    `continuo rollback --receipt r1 --plan ${plan}`,
  );
  // Both forms are understood: without a library the operation itself answers.
  for (const line of [
    terminalCommand("local.rollback", { receipt: "r1", plan }),
    terminalCommand("local.reclaim", {
      target: "t",
      path: "~/.claude/CLAUDE.md",
      action: "restore",
      plan,
    }),
    terminalCommand("local.takeover_revert", { batch: "b", keep: ["~/a b"] }),
    terminalCommand("layout.select", { layout: "x", plan: "0".repeat(64) }),
    terminalCommand("local.takeover_revert", { note: nasty }),
  ]) {
    const { stdout } = spawnSync("bash", ["-c", line!], {
      env: env(),
      cwd: home,
      encoding: "utf8",
    });
    expect([
      "not_found",
      "invalid_params",
      "needs_local_confirmation",
    ]).toContain(JSON.parse(stdout).error.code);
  }
  expect(readdirSync(home)).not.toContain("x");
});

test("No line is offered when a value hides characters", () => {
  for (const value of ["a\nrm b", "a\u001b[2K", "a\u202eb", "a\u200bb"])
    expect(terminalCommand("layout.select", { layout: value })).toBeNull();
  expect(terminalCommand("layout.select", { layout: "--plan" })).toContain(
    "continuo call layout.select --input",
  );
});
