// A temporary HOME with fictional agents and the real CLI, reached through the real Web bridge
// or in place of the App's commands, for the tests of every page. Needs the CLI:
// cargo build -p continuo-cli
import { execFile, execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, vi } from "vitest";
import { EFFECTS } from "./effects";
// @ts-expect-error plain JavaScript without types
import { startWebServer } from "../../web/server.mjs";

/** `CONTINUO_TEST_CLI` names another build, such as one with the owner test double. */
const binary =
  process.env.CONTINUO_TEST_CLI ??
  path.resolve(import.meta.dirname, "../../../../target/debug/continuo");
/** Whether this CLI has the test double for the device owner (`test-owner-auth`). */
export const ownerDouble = () =>
  JSON.parse(execFileSync(binary, ["version"], { encoding: "utf8" })).data
    .owner_auth === "test-double";
/**
 * Whether the tests may confirm as a person here. On a Mac without the double, a confirmation
 * that needs the owner would show the real macOS dialog, so none is ever started.
 */
export const mayConfirm = () => process.platform !== "darwin" || ownerDouble();

const sample = (file: string) =>
  path.resolve(
    import.meta.dirname,
    "../../../../fixtures/format-v1/sample-repo",
    file,
  );
const note = (title: string, body: string) =>
  `---\ntitle: ${title}\n---\n${body}\n`;
const SETS = {
  "sets/common.toml": 'title = "共用"\nalways = ["guardrails"]\n',
  "sets/work.toml":
    'title = "工作"\nalways = ["catalog"]\nskills = ["fold"]\nmcp = ["press"]\n',
  "sets/personal.toml":
    'title = "个人"\nalways = ["scrapbook"]\nmanual = ["letter"]\n',
};
const EXTRAS = {
  "skills/fold/SKILL.md":
    "---\nname: fold\ndescription: 折一只纸鹤\n---\n先对折。\n",
  "skills.d/fold.toml": 'requires = ["swatches"]\n',
  ...Object.fromEntries(
    ["lock.toml", "default/SKILL.md", "default/references/pairs.md"].map(
      (file) => [
        `vendor/swatches/${file}`,
        readFileSync(sample(`vendor/swatches/${file}`)),
      ],
    ),
  ),
  "mcp/press.toml":
    'description = "打印队列"\ntransport = "http"\nurl = "https://press.paper.invalid/mcp"\n',
};
const target = (id: string, agent: string, home: string, rest: string) =>
  `\n[[targets]]\nid = "${id}"\nagent = "${agent}"\nhome = "${home}"\n${rest}\n`;
const LAYOUT =
  'title = "纸馆"\n\n[skills]\ninstall = "copy"\n' +
  target("claude-code", "claude-code", "~/.claude", 'set = "work"');
const SEVEN = [
  'title = "纸馆"\n',
  target("claude-code", "claude-code", "~/.claude", 'set = "work"'),
  target(
    "claude-personal",
    "claude-code",
    "~/.claude-personal",
    'set = "personal"',
  ),
  target(
    "codex",
    "codex",
    "~/.codex",
    'native_profiles = { work = "work", personal = "personal" }',
  ),
  target("hermes-work", "hermes", "~/.hermes", 'set = "work"'),
  target(
    "hermes-personal",
    "hermes",
    "~/.hermes",
    'set = "personal"\nnative_profile = "mambo"',
  ),
].join("");
// Runs a program on a terminal of its own and types one answer. What it says there goes to a
// file; its own output stays apart.
const TERMINAL = `
import os, pty, sys
out = os.dup(1)
pid, fd = pty.fork()
if pid == 0:
    os.dup2(out, 1)
    os.execv(sys.argv[3], sys.argv[3:])
os.write(fd, sys.argv[1].encode() + b"\\n")
with open(sys.argv[2], "wb") as said:
    while True:
        try: text = os.read(fd, 4096)
        except OSError: break
        if not text: break
        said.write(text)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
`;

// The same for the recovery passphrase: writes down the one that is shown, and types what is
// written down when asked.
const PAPER = `
import os, pty, re, sys
out = os.dup(1)
pid, fd = pty.fork()
if pid == 0:
    os.dup2(out, 1)
    os.execv(sys.argv[2], sys.argv[2:])
said = b""
while True:
    try: text = os.read(fd, 4096)
    except OSError: break
    if not text: break
    said += text
    if not said.endswith("（不显示）：".encode()): continue
    shown = re.search(rb"\\n  ([a-z-]{30,})\\r", said)
    if shown:
        with open(sys.argv[1], "wb") as paper: paper.write(shown[1])
    with open(sys.argv[1], "rb") as paper: os.write(fd, paper.read() + b"\\n")
    said = b""
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
`;

type Params = Record<string, unknown>;
type Answer = {
  ok: boolean;
  data?: unknown;
  error?: { code: string; message: string; details?: Params };
};

/**
 * Calls that have not answered yet. A page that is gone can leave some, and they go on writing to
 * the HOME: each test waits for its own before the next one replaces it.
 */
const running = new Set<Promise<unknown>>();
const tracked = <T>(call: Promise<T>) => {
  const over: Promise<unknown> = call.then(
    () => running.delete(over),
    () => running.delete(over),
  );
  running.add(over);
  return call;
};
const settled = async () => {
  while (running.size) await Promise.all(running);
};
afterEach(settled);

export class Lab {
  dir = realpathSync(mkdtempSync(path.join(tmpdir(), "continuo-ui-")));
  home = path.join(this.dir, "home");
  /** The private repository, and the paper with the recovery passphrase. */
  remote = path.join(this.dir, "remote.git");
  paper = path.join(this.dir, "paper.txt");
  /** Every call the page made, in order. */
  sent: { method: string; params: Params }[] = [];
  /** Set to lose the answer of the next call of a method after the service did it. */
  lose: string | null = null;
  /** What the owner test double answers: `pass`, `fail` or `cancel`. */
  owner = "pass";
  private server?: {
    url: string;
    launchUrl: string;
    close: () => Promise<void>;
  };

  constructor() {
    this.put("../assets/index.html", "<!doctype html><title>Continuo</title>");
    this.put(
      ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
      '{"name":"@anthropic-ai/claude-code","version":"2.1.143"}',
    );
    this.put(".claude/CLAUDE.md", "# Paper rules\n\nWrite the test first.\n");
  }
  /** Where the next process stops ([`midway`]). */
  private halfway: string | undefined;
  private env = () => ({
    ...(this.halfway && { CONTINUO_TEST_HALFWAY: this.halfway }),
    HOME: this.home,
    PATH: process.env.PATH,
    GIT_ASKPASS: "/usr/bin/true",
    GIT_TERMINAL_PROMPT: "0",
    GIT_CONFIG_NOSYSTEM: "1",
    CONTINUO_TEST_OWNER_AUTH: this.owner,
  });
  put(file: string, text: string | Buffer) {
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

  /** One operation of the service that asks nobody. */
  private call = (method: string, input: object) =>
    JSON.parse(
      execFileSync(binary, ["call", method, "--input", "-"], {
        env: this.env(),
        input: JSON.stringify(input),
        encoding: "utf8",
      }),
    ).data;
  /** A deletion, which a person confirms. */
  delete(kind: string, id: string) {
    const { version } = this.call("library.read", { kind, id });
    this.put("delete.json", JSON.stringify({ kind, id, expected: version }));
    this.confirm("call", "library.delete", "--input", "delete.json");
  }
  /** An edit made somewhere else, through the service. */
  write(kind: string, id: string, change: (old: string) => string) {
    const { content, version } = this.call("library.read", { kind, id });
    this.call("library.write", {
      kind,
      id,
      content: change(content),
      expected: version,
    });
  }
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
  reviewed(files: Record<string, string | Buffer>) {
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
  /** The CLI on a terminal of its own, where a person answers `y`. */
  confirm(...args: string[]) {
    const said = path.join(this.dir, "said.txt");
    execFileSync("python3", ["-c", TERMINAL, "y", said, binary, ...args], {
      env: this.env(),
      cwd: this.home,
      stdio: "ignore",
    });
  }
  /**
   * `library()` with a private repository next to this HOME and this machine on its list of
   * devices, with a key in a file: what encrypting needs. Only with the owner test double.
   */
  privateLibrary() {
    this.bare();
    const library = ["--repo", "~/library", "--device", "paper-desk"];
    this.confirm("init", ...library, "--remote", this.remote);
    this.import("claude-code", "~/.claude");
    this.confirm("device", "setup", "--backend", "file");
    this.cli("sync");
    this.recovery();
  }
  /** A new recovery passphrase, on the paper of this machine. */
  recovery() {
    const typed = ["-c", PAPER, this.paper, binary, "call", "recovery.create"];
    execFileSync("python3", typed, {
      env: this.env(),
      cwd: this.home,
      stdio: "ignore",
    });
    this.cli("sync");
  }
  /** An empty private repository. */
  bare() {
    const bare = ["init", "--quiet", "--bare", "--initial-branch=main"];
    execFileSync("git", [...bare, this.remote], { env: this.env() });
  }
  /**
   * Somebody publishes files at `page`, an address that does not exist: the Git of this HOME
   * goes there by SSH, and a script stands in for `ssh` and answers from a repository next to
   * this HOME, since a path is no source. Once more is another version.
   */
  author(page: string, files: Record<string, string>) {
    const { host, pathname } = new URL(page);
    const [there, server] = ["../author", path.join(this.dir, "server")];
    const source = path.join(server, `${pathname}.git`);
    if (!existsSync(source)) {
      const bare = ["init", "--quiet", "--bare", "--initial-branch=main"];
      execFileSync("git", [...bare, source], { env: this.env() });
      const ssh = path.join(this.dir, "ssh");
      const answer = `for last; do :; done\ncd '${server}' && exec sh -c "$last"\n`;
      writeFileSync(ssh, `#!/bin/sh\n${answer}`, { mode: 0o755 });
      this.put(
        ".gitconfig",
        `[core]\n\tsshCommand = ${ssh}\n` +
          `[url "git@${host}:"]\n\tinsteadOf = https://${host}/\n`,
      );
      this.git(".", "init", "--quiet", "--initial-branch=main", there);
    }
    for (const [file, text] of Object.entries(files))
      this.put(`${there}/${file}`, text);
    this.git(there, "add", "--", ".");
    this.git(there, "commit", "--quiet", "-m", "publish");
    this.git(there, "push", "--quiet", source, "HEAD:main");
  }
  /** Files another machine changed and pushed to the private repository. */
  elsewhere(files: Record<string, (old: string) => string>) {
    const there = "../elsewhere";
    this.git(".", "clone", "--quiet", this.remote, there);
    for (const [file, change] of Object.entries(files)) {
      this.put(`${there}/${file}`, change(this.read(`${there}/${file}`)));
      this.git(there, "add", "--", file);
    }
    this.git(there, "commit", "--quiet", "-m", "edit: elsewhere");
    this.git(there, "push", "--quiet", "origin", "HEAD:main");
  }
  /** Shared, work and personal texts, a skill that needs a third-party one, a connection. */
  shelves(sets: Record<string, string> = {}) {
    this.library();
    this.reviewed({
      "notes/guardrails.md": note("护栏", "改动之前先看清现状。"),
      "notes/catalog.md": note("编目", "先编号，再上架。"),
      "notes/scrapbook.md": note("剪贴", "周末整理。"),
      "notes/letter.md": note("回信模板", "见字如面。"),
      "notes/spare.md": note("备用纸", "还没想好放哪。"),
      ...EXTRAS,
      ...SETS,
      ...sets,
      "layouts/default.toml": LAYOUT,
    });
  }
  /** An encrypted text, the way a synced one arrives. */
  sealed(id: string) {
    const cipher = readFileSync(sample("secrets/archive-pass.age"));
    this.reviewed({
      [`notes/${id}.md.age`]: cipher,
      "secrets/manifest.toml": `[[files]]\npath = "notes/${id}.md.age"\ngeneration = 1\nsha256 = "${createHash("sha256").update(cipher).digest("hex")}"\n`,
      "secrets/recipients.toml": readFileSync(
        sample("secrets/recipients.toml"),
      ),
      "secrets/recovery-key.age": readFileSync(
        sample("secrets/recovery-key.age"),
      ),
    });
  }
  /** Codex, in a version Continuo may write. */
  codex() {
    // What an npm install leaves; a program asked for its version is slow on a busy machine.
    this.put(
      ".local/lib/node_modules/@openai/codex/package.json",
      '{"name":"@openai/codex","version":"0.177.4"}',
    );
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
  /**
   * The seven landings of the daily layout, all applied: two Claude Code homes, Codex with a
   * work and a personal profile, and two Hermes homes. `more` is in the library from the start.
   */
  sevenLandings(more: Record<string, string> = {}) {
    this.codex();
    this.put(".claude-personal/CLAUDE.md", "# Home\n");
    for (const profile of ["work", "personal"])
      this.put(`.codex/${profile}.config.toml`, 'model = "x"\n');
    this.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
    this.put(".hermes/SOUL.md", "Calm.\n");
    this.put(".hermes/profiles/mambo/SOUL.md", "Sing.\n");
    this.library();
    this.reviewed({
      "notes/guardrails.md": note("护栏", "改动之前先看清现状。"),
      "notes/catalog.md": note("编目", "先编号，再上架。"),
      "notes/scrapbook.md": note("剪贴", "周末整理。"),
      "sets/common.toml": 'title = "共用"\nalways = ["guardrails"]\n',
      "sets/work.toml": 'title = "工作"\nalways = ["catalog"]\n',
      "sets/personal.toml": 'title = "个人"\nalways = ["scrapbook"]\n',
      "layouts/default.toml": SEVEN,
      ...more,
    });
    for (const target of [
      ...["claude-code", "claude-personal", "codex", "codex/work"],
      ...["codex/personal", "hermes-work", "hermes-personal"],
    ])
      this.confirm("apply", "--target", target);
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
      const response = await tracked(
        fetch(server.url + url, {
          ...init,
          signal: undefined,
          headers: { ...(init.headers as object), Origin: server.url },
        }),
      );
      if (body && body.method === this.lose) {
        this.lose = null;
        await response.text();
        throw new TypeError("connection lost");
      }
      return response;
    });
    this.launch();
  }
  /** Puts the one-time address the bridge printed into the address bar. */
  launch() {
    window.location.hash = new URL(this.server!.launchUrl).hash;
  }
  /**
   * What the App's two service commands do, for a mocked `invoke`. The terminal of the CLI stands in
   * for the native dialog: the request, its binding and the decision are the service's own.
   */
  invoke = async (
    command: string,
    args: { method: string; params: Params; binding?: string },
  ): Promise<Answer> => {
    // The App's own window, not the service.
    if (command === "drafts") return { ok: true };
    // It has not looked by itself yet.
    if (command === "last_check") return null as never;
    const { method, params, binding } = args;
    this.sent.push({ method, params });
    let answer = await this.ask(method, params);
    if (answer.error?.code === "needs_local_confirmation") {
      answer = await this.requested(method, params);
      const asked = answer.error;
      if (
        command === "api_confirm" &&
        asked?.code === "needs_local_confirmation"
      )
        answer =
          asked.details!.binding === binding
            ? await this.ask(method, params, "y")
            : { ok: false, error: { code: "confirmation_stale", message: "" } };
    }
    if (method === this.lose) {
      this.lose = null;
      throw new Error("no answer");
    }
    return answer;
  };
  private said = () =>
    readFileSync(path.join(this.dir, "said.txt"), "utf8").replaceAll("\r", "");
  /**
   * Stops once at the owner's verification to learn what would be confirmed, as the App does
   * before its dialog. No verification comes up then, so it is none that did not pass.
   */
  private async requested(method: string, params: Params): Promise<Answer> {
    if (!mayConfirm())
      throw new Error(`${method} needs a CLI with the owner test double`);
    const { owner } = this;
    this.owner = "unavailable";
    const answer = await this.ask(method, params, "n");
    this.owner = owner;
    if (answer.error?.code !== "confirmation_declined") return answer;
    // The CLI prints the details, then what is done and what it affects, then the code.
    const said = this.said();
    const [details, body] = said
      .slice(said.indexOf("\n详情\n") + 4)
      .split("\n\n")
      .map((part) => part.split("\n").map((line) => line.slice(2)));
    const [, binding] = /绑定摘要 (\S+)/.exec(said)!;
    const [, code] = /\n确认码 (\S+)/.exec(said)!;
    const effects = [...new Set(said.split("\n"))].flatMap((line) => {
      const [, label, detail] = /^  · (.+?)：(.*)$/.exec(line) ?? [];
      const kind = Object.keys(EFFECTS).find((k) => EFFECTS[k] === label);
      return kind ? [{ kind, detail }] : [];
    });
    const asks = body.indexOf("影响：");
    const request = {
      ...{ method, binding, code, effects },
      assurance: said.includes("Touch ID") ? "owner" : "presence",
      summary: (asks < 0 ? body : body.slice(0, asks)).filter(Boolean),
      details: details.filter((line) => !line.startsWith("绑定摘要 ")),
    };
    return {
      ok: false,
      error: {
        code: "needs_local_confirmation",
        message: "",
        details: request,
      },
    };
  }
  private asked = 0;
  /** One operation; on a terminal when there is something to type. */
  private ask(method: string, params: Params, typed?: string) {
    const input = path.join(this.dir, `input-${this.asked++}.json`);
    writeFileSync(input, JSON.stringify(params));
    const line = [binary, "call", method, "--input", input];
    const said = path.join(this.dir, "said.txt");
    const asks = method === "recovery.create" && typed === "y";
    const [file, ...args] = asks
      ? ["python3", "-c", PAPER, this.paper, ...line]
      : typed
        ? ["python3", "-c", TERMINAL, typed, said, ...line]
        : line;
    const call = new Promise<Answer>((resolve, reject) => {
      const child = execFile(
        file,
        args,
        { env: this.env(), cwd: this.home, maxBuffer: 1 << 26 },
        (failure, out) => {
          try {
            resolve(JSON.parse(out));
          } catch {
            reject(failure ?? new Error(`no answer to ${method}`));
          }
        },
      );
      child.stdin?.end();
    });
    return tracked(call);
  }

  /** One operation a person confirms, to prepare a state. */
  async confirmed(method: string, params: Params) {
    if (!mayConfirm())
      throw new Error(`${method} needs a CLI with the owner test double`);
    const answer = await this.ask(method, params, "y");
    if (!answer.ok)
      throw new Error(`${method}: ${JSON.stringify(answer.error)}`);
    return answer.data;
  }

  /**
   * The next write of the agents' files stops after `writes` changes, another program changes
   * `file`, and the write goes on, or its process is ended. Needs a CLI with `test-halfway`.
   */
  midway(file: string, text: string, { writes = 1, end = false } = {}) {
    const stopped = path.join(this.dir, "stopped");
    this.halfway = `${writes}:${stopped}`;
    const timer = setInterval(() => {
      const pid = existsSync(stopped) && readFileSync(stopped, "utf8");
      if (!pid) return;
      clearInterval(timer);
      this.halfway = undefined;
      if (file) this.put(file, text);
      if (end) process.kill(Number(pid), "SIGKILL");
      rmSync(stopped);
    }, 5);
  }

  /** Keeps this HOME under a name; it records absolute paths, so it only works in its place. */
  keep(name: string) {
    renameSync(this.home, path.join(this.dir, name));
  }
  /** Puts a copy of a kept HOME in place. */
  use(name: string) {
    rmSync(this.home, { recursive: true, force: true });
    execFileSync("cp", ["-Rp", path.join(this.dir, name), this.home]);
    this.sent = [];
    this.lose = null;
  }
  /** Stops the bridge, lets what the page still asked for end, and leaves the files. */
  async stop() {
    vi.unstubAllGlobals();
    await this.server?.close();
    this.server = undefined;
    await settled();
  }
  async close() {
    await this.stop();
    rmSync(this.dir, { recursive: true, force: true });
  }
}
