// A temporary HOME with fictional agents, the real CLI and the real Web bridge, for the tests
// of this page. Needs the CLI: cargo build -p continuo-cli
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { vi } from "vitest";
// @ts-expect-error plain JavaScript without types
import { startWebServer } from "../../web/server.mjs";

const binary = path.resolve(
  import.meta.dirname,
  "../../../../target/debug/continuo",
);

export class Lab {
  dir = realpathSync(mkdtempSync(path.join(tmpdir(), "continuo-machine-")));
  home = path.join(this.dir, "home");
  /** Every call the page made, in order. */
  sent: { method: string; params: Record<string, unknown> }[] = [];
  /** Set to lose the answer of the next call of a method after the service did it. */
  lose: string | null = null;
  private server?: {
    url: string;
    launchUrl: string;
    close: () => Promise<void>;
  };

  constructor() {
    this.put("../assets/index.html", "<!doctype html><title>Continuo</title>");
    this.put(".claude/CLAUDE.md", "# Paper rules\n\nWrite the test first.\n");
  }
  private env = () => ({
    HOME: this.home,
    PATH: process.env.PATH,
    GIT_ASKPASS: "/usr/bin/true",
    GIT_TERMINAL_PROMPT: "0",
    GIT_CONFIG_NOSYSTEM: "1",
  });
  put(file: string, text: string) {
    const to = path.join(this.home, file);
    mkdirSync(path.dirname(to), { recursive: true });
    writeFileSync(to, text);
  }
  read = (file: string) => readFileSync(path.join(this.home, file), "utf8");
  cli = (...args: string[]) =>
    JSON.parse(
      execFileSync(binary, args, {
        env: this.env(),
        cwd: this.home,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      }),
    ).data;
  private git = (cwd: string, ...args: string[]) =>
    execFileSync(
      "git",
      [
        ...["core.hooksPath=/dev/null", "core.autocrlf=false"],
        ...["user.name=T", "user.email=t@example.invalid"],
      ]
        .flatMap((setting) => ["-c", setting])
        .concat(args),
      { env: this.env(), cwd: path.join(this.home, cwd), encoding: "utf8" },
    ).trim();

  import(agent: string, root: string) {
    const args = ["import", "--agent", agent, "--root", root];
    this.cli(...args, "--digest", this.cli(...args, "--preview").digest);
  }
  /** A library made from the Claude Code configuration. */
  library() {
    this.cli("init", "--repo", "~/library", "--device", "paper-desk");
    this.import("claude-code", "~/.claude");
  }
  /** Files of the library, committed the way a reviewed edit lands. */
  reviewed(files: Record<string, string>) {
    for (const [file, text] of Object.entries(files)) {
      this.put(`library/${file}`, text);
      this.git("library", "add", "--", file);
    }
    this.git("library", "commit", "--quiet", "-m", "edit: reviewed");
    this.git(
      ".config/continuo/staging",
      "update-ref",
      "refs/heads/main",
      this.git("library", "rev-parse", "HEAD"),
    );
  }
  /** Codex, in a version Continuo may write. */
  codex() {
    this.put(
      ".local/bin/codex",
      "#!/bin/sh\n[ \"$1\" = --version ] && echo 'codex-cli 0.177.4'\n",
    );
    chmodSync(path.join(this.home, ".local/bin/codex"), 0o700);
    this.put(".codex/AGENTS.md", "# Codex rules\n\nSmall diffs.\n");
  }
  /** Codex and Hermes next to Claude Code, all in one layout. */
  threeAgents() {
    this.codex();
    this.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
    this.put(".hermes/SOUL.md", "# Soul\n\nBe calm.\n");
    this.library();
    this.import("codex", "~/.codex");
    this.import("hermes", "~/.hermes");
    this.reviewed({
      "layouts/default.toml":
        this.read("library/layouts/default.toml") +
        ["codex", "hermes"]
          .map(
            (a) =>
              `\n[[targets]]\nid = "${a}"\nagent = "${a}"\nhome = "~/.${a}"\n`,
          )
          .join(""),
    });
  }

  /** Starts the bridge and lets the page reach it. Render `<App />` afterwards. */
  async open(permissions: object = { admin: true, writes: true }) {
    const server = await startWebServer({
      binary,
      assets: path.join(this.dir, "assets"),
      port: 0,
      env: this.env(),
      ...permissions,
    });
    this.server = server;
    const { fetch } = globalThis;
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      const body = url === "/api/call" ? JSON.parse(String(init.body)) : null;
      if (body) this.sent.push(body);
      const response = await fetch(server.url + url, {
        ...init,
        signal: undefined,
        headers: { ...(init.headers as object), Origin: server.url },
      });
      if (body && body.method === this.lose) {
        this.lose = null;
        await response.text();
        throw new TypeError("connection lost");
      }
      return response;
    });
    window.location.hash = new URL(server.launchUrl).hash;
  }
  async close() {
    vi.unstubAllGlobals();
    await this.server?.close();
    rmSync(this.dir, { recursive: true, force: true });
  }
}
