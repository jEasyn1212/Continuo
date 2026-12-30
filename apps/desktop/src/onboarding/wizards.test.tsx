// Both wizards in the App. Only the Tauri bridge is replaced: a small service that keeps the
// state a step changes and answers in the shapes the real one was seen to give. The browser's
// side runs against the real service in `web.test.tsx`.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { App } from "../App";
import type { LocalProgram } from "../common";
import { OPERATIONS } from "../operations";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Json = Record<string, unknown>;
type Answer = {
  api_version: string;
  ok: boolean;
  data?: unknown;
  error?: Json;
};
const ok = (data: unknown): Answer => ({ api_version: "2", ok: true, data });
const no = (code: string, details: Json = {}): Answer => ({
  api_version: "2",
  ok: false,
  error: { code, message: "words of the service", details },
});
const digest = (n: number) => String(n).padStart(64, "0");

const HOME = "/Users/paper";
const REMOTE = "git@github.com:paper/home.git";
const AGENTS = [
  { agent: "claude-code", home: `${HOME}/.claude`, read_only: false },
  { agent: "codex", home: `${HOME}/.codex`, read_only: false },
];
const TARGETS = AGENTS.map(({ agent }) => ({
  id: agent,
  agent,
  role: { kind: "whole" },
  status: { state: "ready" },
}));
const item = (id: string, more: Json = {}) => ({
  key: `key-${id}`,
  id,
  kind: "note",
  column: { column: "common" },
  sources: [
    {
      agent: "claude-code",
      profile: null,
      origin: "instructions",
      takeover: null,
      source: { path: `${HOME}/.claude/${id}` },
    },
  ],
  effects: [],
  secrets: [],
  encryption_prompt: "首次发布只提交密文。",
  warnings: [],
  selectable: true,
  ...more,
});
const secretEffect = (path: string) => ({
  kind: "secret_destination",
  entry: "gallery",
  path,
  detail: "binds secret handle(s) [import-1] to MCP server `gallery`",
});

const TRIP = {
  name: "trip",
  default: null,
  local: null,
  value: null as string | null,
  targets: ["claude-code"],
  mcp: [],
};

/** What the service remembers. */
let world: {
  /** What a scan finds; without it, `AGENTS`. */
  agents?: Json[];
  unseen?: object[];
  /** What `gallery` starts, where it does not lead to an address. */
  program?: LocalProgram;
  /** Roots the preview refuses, and why. */
  refuses?: Record<string, { path: string; reason: string }>;
  library: boolean;
  commit: number;
  checkout: number;
  approved: boolean;
  pushed: boolean;
  recipients: string[] | null;
  layouts: boolean;
  selected: boolean;
  imported: string[];
  items: ReturnType<typeof item>[];
  written: string[];
  taken: boolean;
  /** Taken over before and taken back: the record stays, without a batch in force. */
  takenBack?: boolean;
  ready: boolean;
  /** What naming the folder of a third-party skill leads to. */
  vendor?: (grant: Json) => { view: Json };
  /** The set the layout already gives every configuration. */
  bound?: string;
  /** In the library since an earlier batch, and what the preview says about it. */
  held?: { entries: Json[]; preview: Json };
  /** What a newer service adds. */
  facts: Json;
  thisDevice?: string;
  /** The first landing still needs the variable `trip`. */
  lacking?: boolean;
  /** What the next sync leaves to the person. */
  byHand?: string[];
  /** The one connection with a secret, once it is released. */
  released?: boolean;
  /** Something here is not in the private repository yet. */
  unsynced?: boolean;
  /** What keeps the library's folder at an earlier version. */
  back?: Json;
};
let sent: { command: string; method: string; params: Json }[];
/** Answers used once instead of the service's own, by `command method`. */
let once: Map<string, (Answer | Error)[]>;
const next = (what: string, ...answers: (Answer | Error)[]) =>
  once.set(what, [...(once.get(what) ?? []), ...answers]);

const CONFIRMED = new Set([
  "repo.remote",
  "repo.join",
  "import.batch_commit",
  "layout.select",
  "layout.set_vars",
  "local.apply",
  "local.takeover",
  "secret.grant",
  "secret.grant_again",
  "recovery.create",
  "sync.acknowledge",
]);
const head = () => digest(world.commit);
/** What the service says of a connection nobody released yet. */
const GALLERY = {
  ...{ target: "claude-code", with: ["codex"], entry: "gallery" },
  ...{ ids: ["import-1"], only_read: [], beside: [], before: false },
  to: "https://gallery.invalid/mcp",
  writes: [`放在请求头 Authorization；密钥写进 ${HOME}/.claude.json`],
  message: "这台电脑上没有放行它的记录",
};

const service: Record<string, (params: Json) => Answer> = {
  "system.describe": () =>
    ok({
      operations: Object.keys(OPERATIONS).map((method) => ({
        method,
        implemented: true,
      })),
    }),
  "system.version": () => ok({ version: "0.7.0" }),
  "local.scan": () =>
    ok({
      instances: world.agents ?? AGENTS,
      ...(world.unseen && { unreachable: world.unseen }),
    }),
  "sync.status": () =>
    world.library
      ? ok({
          head: head(),
          checkout: digest(world.checkout),
          applied: null,
          remote: world.pushed ? head() : null,
          unpushed: 0,
          held: [],
          pins: [],
          conflicts: [],
          notices: [],
          summary: null,
          paused: null,
          failure: null,
          ...world.facts,
        })
      : no("not_found"),
  "layout.list": () =>
    ok({
      layouts: world.layouts
        ? [
            {
              id: "default",
              title: null,
              description: null,
              selected: world.selected,
              targets: world.lacking
                ? TARGETS.map((t, at) =>
                    at
                      ? t
                      : {
                          ...t,
                          status: { state: "pending", missing: ["trip"] },
                        },
                  )
                : TARGETS,
              needs: [],
              problem: null,
            },
          ]
        : [],
    }),
  "compose.preview": () => ok({ head: head(), layout: "default", targets: [] }),
  "repo.init": () => {
    if (world.library) return no("already_exists");
    world.library = true;
    return ok({});
  },
  "repo.remote": () => {
    world.approved = true;
    return ok({});
  },
  "repo.join": () => {
    Object.assign(world, { library: true, pushed: true, layouts: true });
    return ok({ enrollment: { reason: "not_recipient" } });
  },
  "sync.run": () => {
    if (world.approved) world.pushed = true;
    world.checkout = world.commit;
    world.unsynced = false;
    return ok({
      remote: world.pushed ? head() : null,
      apply: world.byHand && { manual_steps: world.byHand },
    });
  },
  "layout.vars": () =>
    ok({ vars: [TRIP, { ...TRIP, name: "code", value: "/x" }] }),
  "layout.preview_vars": ({ vars }) =>
    ok({
      plan: digest(40),
      unchanged: false,
      effects: [],
      vars: [
        {
          ...TRIP,
          before: { local: null, value: null },
          after: { local: (vars as Json).trip, value: `${HOME}/away` },
        },
      ],
      targets: [],
      unresolved: [],
    }),
  "layout.set_vars": () => {
    world.lacking = false;
    return ok({ written: true, apply: null });
  },
  "sync.acknowledge": () => {
    world.facts = { ...world.facts, disclosure: null };
    return ok({});
  },
  "device.list": () =>
    ok({
      recipients: world.recipients && {
        devices: world.recipients.map((id) => ({ id })),
      },
      ...(world.thisDevice && { this_device: { id: world.thisDevice } }),
    }),
  "secret.list": () =>
    ok({
      published: ["import-1"],
      local_only: [],
      drafts: [],
      paused: false,
      // Shown and marked together, as landings that read one place are.
      uses: ["claude-code", "codex"].map((target, _, all) => ({
        ...{ id: "import-1", entry: "gallery", target },
        status:
          world.unsynced || world.back
            ? "unknown"
            : world.released
              ? "granted"
              : "pending",
        with: all.filter((other) => other !== target),
        program: world.program,
      })),
      sync_first: !!world.unsynced,
      ...(world.back && { held_back: world.back }),
      first:
        world.unsynced || world.back || world.released || world.program?.error
          ? []
          : [{ ...GALLERY, program: world.program }],
    }),
  // Nothing in it yet, so 知识库 offers the import.
  "library.list": () =>
    ok({ head: head(), entries: world.held?.entries ?? [] }),
  "import.batch_preview": ({ choices, sources: asked, vendors }) => {
    const why = (s: Json) => world.refuses?.[String(s.root)];
    const sources = (asked as Json[]).filter((s) => !why(s));
    const picked = Object.values((choices ?? {}) as Record<string, Json>);
    const views = ((vendors ?? []) as Json[]).map((grant) => ({
      id: grant.id,
      warnings: [],
      ...world.vendor!(grant).view,
    })) as Json[];
    const ready = (id: string) => views.find((v) => v.id === id && v.repo);
    return ok({
      ...world.held?.preview,
      digest: digest(1000 + world.commit),
      vendors: views,
      items: world.items
        .filter((i) => !world.imported.includes(i.key))
        .map((i) =>
          ready(i.id)
            ? {
                ...i,
                external: null,
                selectable: true,
                column: { column: "attention", reason: "需确认" },
                sources: i.sources.map((s) => ({ ...s, origin: "vendor" })),
                pins: [
                  {
                    variant: "default",
                    repo: ready(i.id)!.repo,
                    branch:
                      ((vendors ?? []) as Json[]).find((v) => v.id === i.id)
                        ?.branch ?? null,
                    commit: digest(9),
                    subdir: "fold",
                    license: "UNKNOWN",
                  },
                ],
              }
            : i,
        ),
      skipped: [
        { path: `${HOME}/.claude/history.jsonl`, reason: "not_read" },
        ...world.imported.map((path) => ({ path, reason: "existing" })),
      ],
      effects: [],
      changes: picked.map((c) => ({ path: `notes/${c.id}.md` })),
      incomplete: [],
      refused: (asked as Json[]).flatMap((s, source) =>
        why(s) ? [{ native_profile: null, ...s, source, ...why(s) }] : [],
      ),
      sources: sources.map((s) => ({
        native_profile: null,
        persona: null,
        shared: false,
        from: s.persona ? "chosen" : "none",
        ...s,
      })),
      reach: Object.entries((choices ?? {}) as Record<string, Json>).map(
        ([key, c]) => ({
          key,
          targets: TARGETS.map((t) => t.id).filter(
            (id) =>
              c.set === "common" &&
              (!c.only || (c.only as string[]).includes(id)),
          ),
        }),
      ),
      layout: {
        layout: "default",
        targets: picked.length ? TARGETS.map((t) => t.id) : [],
        filled: [],
        selects: picked.length > 0,
        conflicts: world.bound
          ? sources
              .filter((s) => s.persona && s.persona !== world.bound)
              .map((s) => ({
                kind: "other_set",
                target: s.agent,
                agent: s.agent,
                home: s.root,
                native_profile: null,
                bound: world.bound,
                wanted: s.persona,
              }))
          : [],
        landings: TARGETS.map(({ id, agent }) => ({
          id,
          agent,
          native_profile: null,
          persona: null,
        })),
      },
    });
  },
  "import.batch_commit": ({ choices, preview }) => {
    if (preview !== digest(1000 + world.commit)) return no("plan_changed");
    world.imported.push(...Object.keys(choices as Json));
    world.commit++;
    Object.assign(world, {
      checkout: world.commit,
      layouts: true,
      selected: true,
    });
    return ok({ commit: head(), published: true, incomplete: [] });
  },
  "layout.preview_switch": () => ok({ added: TARGETS, digest: digest(7) }),
  "layout.select": () => {
    world.selected = true;
    return ok({});
  },
  "local.status": () =>
    ok({
      targets: [],
      unavailable: world.ready
        ? []
        : [
            {
              target: "codex",
              error: { code: "blocked", message: "encrypted note" },
            },
          ],
      ...((world.taken || world.takenBack) && {
        takeover: {
          alerts: [],
          active: world.taken ? { batch_id: "batch-1" } : null,
        },
      }),
    }),
  "local.plan": ({ target }) => {
    const path = `${HOME}/${target}.json`;
    const done = world.written.includes(String(target));
    return ok({
      binding: digest(done ? 21 : 20),
      effects: done ? [] : [secretEffect(path)],
      degradations: [],
      manual_steps: done
        ? []
        : ["原文仍在，接管前会出现重复: the original text is still there"],
      files: [
        {
          path,
          change: done ? "unchanged" : "create",
          diff: "+ /mcpServers/gallery\n",
        },
      ],
    });
  },
  "local.apply": ({ target }) => {
    world.written.push(String(target));
    return ok({ receipt: "r", writes: 1 });
  },
  "local.takeover_preview": () =>
    ok({
      ready: world.ready,
      blockers: world.ready
        ? []
        : [{ kind: "unknown_effect", detail: "目录与文件互换，先停在预览" }],
      layout: "default",
      plan: world.ready ? digest(30) : "",
      effects: [secretEffect(`${HOME}/.claude.json`)],
      targets: [
        {
          id: "claude-code",
          agent: "claude-code",
          home: `${HOME}/.claude`,
          always_notes: ["rules"],
          on_demand_notes: [],
          skills: [],
          vendor_skills: [],
          mcp: ["gallery"],
          degradations: [],
        },
      ],
      resources: [
        {
          path: `${HOME}/.claude.json`,
          targets: ["claude-code"],
          before_sha256: digest(1),
          after_sha256: digest(2),
          legacy_blocks_replaced: [],
          imported_duplicates_removed: 0,
        },
      ],
      links: [],
      legacy_entries: [],
      manual_steps: ["停止手动运行旧的同步命令。"],
      reload_required: [],
      unverified_native_capabilities: [
        { agent: "codex", capability: "x", reason: "没有在真实会话里试过。" },
      ],
    }),
  "local.takeover": () => {
    world.taken = true;
    return ok({
      written_paths: [`${HOME}/.claude.json`],
      manual_steps: ["停止手动运行旧的同步命令。"],
      reload_required: ["claude-code"],
      unverified_native_capabilities: [],
    });
  },
  "secret.grant_again": () => {
    world.released = true;
    const { target, entry, ids } = GALLERY;
    const targets = [target, ...GALLERY.with];
    return ok({ results: [{ target, entry, ids, targets, status: "已放行" }] });
  },
  "secret.grant": () => ok({ targets: ["claude-code", "codex"] }),
  "recovery.create": () => {
    world.recipients = ["studio-mac"];
    return ok({});
  },
};

beforeEach(() => {
  localStorage.clear();
  sent = [];
  once = new Map();
  world = {
    library: false,
    commit: 1,
    checkout: 1,
    approved: false,
    pushed: false,
    recipients: null,
    layouts: false,
    selected: false,
    imported: [],
    items: [item("rules"), item("style")],
    written: [],
    taken: false,
    ready: true,
    facts: {},
  };
  invoke.mockReset();
  invoke.mockImplementation(
    async (
      command: string,
      { method, params }: { method: string; params: Json },
    ) => {
      sent.push({ command, method, params });
      const answer = once.get(`${command} ${method}`)?.shift();
      if (answer instanceof Error) throw answer;
      if (answer) return answer;
      if (command === "api_call" && CONFIRMED.has(method))
        return no("needs_local_confirmation", {
          method,
          binding: digest(5),
          code: "0000-0005",
          assurance: "presence",
          summary: [`do ${method}`],
          effects: [],
        });
      return service[method](params);
    },
  );
});
afterEach(cleanup);

const changes = (method: string) =>
  sent.filter((s) => s.method === method && s.command === "api_confirm");
const button = (name: string | RegExp) =>
  screen.findByRole("button", { name }, { timeout: 5000 });
async function click(name: string | RegExp) {
  await waitFor(
    () =>
      expect(
        screen.getByRole<HTMLButtonElement>("button", { name }).disabled,
      ).toBe(false),
    { timeout: 5000 },
  );
  await act(async () => fireEvent.click(screen.getByRole("button", { name })));
}
async function confirm() {
  await click("去确认");
}
const type = (label: string, value: string) =>
  act(async () => {
    const input = screen.getByLabelText(label);
    fireEvent.change(input, { target: { value } });
    fireEvent.blur(input);
  });
const step = async (title: string) =>
  waitFor(
    () =>
      expect(
        document.querySelector('[aria-current="step"] h2')?.textContent,
      ).toBe(title),
    { timeout: 5000 },
  );
const now = () => document.querySelector('[aria-current="step"]')!.textContent!;

async function start(entry: "从这台电脑导入" | "从私有仓恢复") {
  render(<App />);
  await click(new RegExp(entry));
}
async function reopen() {
  cleanup();
  render(<App />);
}
/** A library with the private repository connected, at the choice of content. */
async function connected() {
  Object.assign(world, { library: true, approved: true, pushed: true });
  render(<App />);
  await click("从这台电脑导入");
  await step("挑选并导入内容");
}

test("Import: from nothing to a finished takeover, one step after another", async () => {
  await start("从这台电脑导入");
  await step("建知识库");
  expect((await button("建立知识库")).hasAttribute("disabled")).toBe(true);
  await type("知识库放在哪里", "library");
  await type("这台电脑叫什么", "Studio Mac");
  expect(now()).toContain("请写完整路径");
  expect(now()).toContain("只能用小写字母");
  await type("知识库放在哪里", "~/library");
  await type("这台电脑叫什么", "studio-mac");
  await click("建立知识库");
  await step("连上私有仓");
  expect(sent.find((s) => s.method === "repo.init")!.params).toEqual({
    repo: "~/library",
    device: "studio-mac",
  });

  await type("私有仓地址", REMOTE);
  await click("核对并连接");
  await confirm();
  await step("挑选并导入内容");
  expect(sent.filter((s) => s.method === "sync.run")).toHaveLength(1);

  await screen.findByText("已勾选 2 项");
  await click("核对要导入的内容");
  await click("导入这 2 项");
  expect(screen.getByRole("dialog").textContent).toContain(
    "do import.batch_commit",
  );
  await confirm();
  await step("接管这台电脑上的 agent");
  expect(changes("import.batch_commit")[0].params.choices).toEqual({
    "key-rules": { id: "rules", set: "common" },
    "key-style": { id: "style", set: "common" },
  });

  // One complete plan; the manual work and what nobody verified stand apart.
  await button("按这份计划接管");
  expect(now()).toContain("gallery 会先断开");
  expect(screen.getByLabelText("要你自己做的").textContent).toContain(
    "停止手动运行旧的同步命令",
  );
  expect(
    screen.getByText("还没有在真实 agent 上验证过的地方").closest("details")!
      .textContent,
  ).toContain("没有在真实会话里试过");
  await click("按这份计划接管");
  await confirm();
  await step("收尾");
  expect(changes("local.takeover")[0].params).toEqual({ plan: digest(30) });

  // Everything about it is on the page, nothing is ticked, and one answer is for both landings.
  const waiting = await screen.findByRole("region", { name: "要放行的连接" });
  expect(waiting.textContent).toContain("有 1 条连接还没有放行");
  expect(waiting.textContent).toContain("Claude Code、Codex");
  expect(waiting.textContent).toContain("交给：https://gallery.invalid/mcp");
  expect(waiting.textContent).toContain("密钥写进 ~/.claude.json");
  expect(
    screen.getByRole<HTMLButtonElement>("button", { name: "先勾上要放行的" })
      .disabled,
  ).toBe(true);
  await act(async () =>
    fireEvent.click(within(waiting).getByRole("checkbox", { name: /gallery/ })),
  );
  await click("放行这 1 条");
  await confirm();
  await screen.findByText("上次在这里放行过");
  expect(screen.getByText(/放行了 1 条，已经写进配置文件/)).toBeTruthy();
  expect(screen.queryByRole("region", { name: "要放行的连接" })).toBeNull();
  expect(changes("secret.grant_again")[0].params).toEqual({
    items: [{ target: "claude-code", entry: "gallery" }],
  });
  await click("完成，打开知识库");
  await screen.findByRole("heading", { level: 1, name: "知识库" });
  await reopen();
  await screen.findByRole("heading", { level: 1, name: "知识库" });
});

test("What is applied without asking is read before the first sync", async () => {
  const text = "撤回只能恢复配置";
  const facts = { repo_id: "one", disclosure: [text] };
  Object.assign(world, { library: true, facts });
  render(<App />);
  await click("从这台电脑导入");
  await step("连上私有仓");
  expect(now()).toContain(text);
  expect(screen.queryByRole("button", { name: "核对并连接" })).toBeNull();
  await type("私有仓地址", REMOTE);
  await click("知道了");
  await confirm();
  expect(changes("sync.acknowledge")[0].params).toEqual({ kind: "disclosure" });
  await click("核对并连接");
  await confirm();
  await step("挑选并导入内容");
  expect(sent.filter((s) => s.method === "sync.run")).toHaveLength(1);

  // The same for the copy of this machine that lags behind.
  cleanup();
  Object.assign(world, { layouts: true, selected: true, commit: 2, facts });
  render(<App />);
  await step("接管这台电脑上的 agent");
  await screen.findByText(text);
  expect(screen.queryByRole("button", { name: "同步" })).toBeNull();
  await click("知道了");
  await confirm();
  await click("同步");
  await waitFor(() => expect(world.checkout).toBe(2));
});

test("Closing in the middle leads back to the same step, and nothing is done twice", async () => {
  await start("从这台电脑导入");
  await type("这台电脑叫什么", "studio-mac");
  // Before there is a library the two entries are the start; what was typed is kept.
  await reopen();
  await click(/从这台电脑导入/);
  expect(screen.getByLabelText<HTMLInputElement>("这台电脑叫什么").value).toBe(
    "studio-mac",
  );
  await click("建立知识库");
  await step("连上私有仓");
  await reopen();
  await step("连上私有仓");
  await click("以后再连");
  await step("挑选并导入内容");
  await screen.findByText("已勾选 2 项");
  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^style/ })),
  );
  await screen.findByText("已勾选 1 项");
  await reopen();
  await screen.findByText("已勾选 1 项");
  await click("核对要导入的内容");
  await click("导入这 1 项");
  await confirm();
  await step("接管这台电脑上的 agent");
  await reopen();
  await step("接管这台电脑上的 agent");
  await click("先不接管");
  await step("收尾");
  expect(changes("local.takeover")).toHaveLength(0);
  expect(changes("import.batch_commit")).toHaveLength(1);
  expect(sent.filter((s) => s.method === "repo.init")).toHaveLength(1);

  // Going back on purpose is not undone at the next start.
  await click("返回");
  await screen.findByRole("heading", { level: 1, name: "知识库" });
  await reopen();
  await screen.findByRole("heading", { level: 1, name: "知识库" });
});

test("Another library is never taken for the one the wizard was left with", async () => {
  await start("从这台电脑导入");
  await type("这台电脑叫什么", "studio-mac");
  await click("建立知识库");
  await step("连上私有仓");
  world.commit = 40;
  await reopen();
  await screen.findByRole("heading", { level: 1, name: "知识库" });
});

test("The choice shows origin, merged copies, reasons to skip and where a secret goes", async () => {
  const two = item("rules");
  two.sources = [
    ...two.sources,
    { ...two.sources[0], agent: "codex", source: { path: `${HOME}/copy` } },
  ];
  world.items = [
    two,
    item("gallery", {
      kind: "mcp",
      column: { column: "attention", reason: "每个密钥须选择去向" },
      secrets: [
        {
          key: "import-1",
          field: "/headers/Authorization",
          options: ["encrypted", "local_only", "discard"],
        },
      ],
    }),
    item("odd", {
      column: { column: "attention", reason: "需提供来源锁" },
      selectable: false,
    }),
  ];
  await connected();
  await screen.findByText("已勾选 1 项");
  expect(screen.getByText("2 处内容相同，合成一份")).toBeTruthy();
  expect(screen.getByLabelText("rules 的来源").textContent).toContain("~/copy");
  expect(now()).toContain("历史里仍然有明文");
  expect(now()).toContain("账号、会话、记忆这类内容，从来不读");
  expect(now()).toContain("这是第三方技能，要先补上它的来源");
  expect(
    screen.getByRole<HTMLInputElement>("checkbox", { name: /^odd/ }).disabled,
  ).toBe(true);

  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^gallery/ })),
  );
  await act(async () =>
    fireEvent.change(
      screen.getByLabelText("gallery 的密钥 /headers/Authorization"),
      { target: { value: "discard" } },
    ),
  );
  // Two of a kind cannot share a name, and a name has to be one.
  await act(async () =>
    fireEvent.change(screen.getByLabelText("rules 的名字"), {
      target: { value: "Rules!" },
    }),
  );
  expect(now()).toContain("只能用小写字母");
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    true,
  );
  await act(async () =>
    fireEvent.change(screen.getByLabelText("rules 的名字"), {
      target: { value: "house-rules" },
    }),
  );
  await click("核对要导入的内容");
  await click("导入这 2 项");
  await confirm();
  await waitFor(() => expect(changes("import.batch_commit")).toHaveLength(1));
  expect(changes("import.batch_commit")[0].params.choices).toEqual({
    "key-rules": { id: "house-rules", set: "common" },
    "key-gallery": {
      id: "gallery",
      set: "common",
      secrets: { "import-1": "discard" },
    },
  });
});

test("A connection that would stop working is not ticked by itself, and says why", async () => {
  const why = "第 1 个参数 ./press.js 指到知识库里，那里没有这个文件";
  world.items = [
    item("rules"),
    item("press", {
      ...{ kind: "mcp", grant_warning: why, warnings: [why, "另一句"] },
      secrets: [
        { key: "import-9", field: "/env/TOKEN", options: ["encrypted"] },
      ],
    }),
  ];
  await connected();
  await screen.findByText("已勾选 1 项");
  const press = screen.getByRole<HTMLInputElement>("checkbox", {
    name: /^press/,
  });
  expect(press.checked).toBe(false);
  const said = press.closest("li")!.textContent!;
  expect(said).toContain(`接管以后会用不了：${why}`);
  expect(said.split(why)).toHaveLength(2);
  expect(said).toContain("另一句");
  // It is the person's to bring in all the same.
  await act(async () => fireEvent.click(press));
  await screen.findByText("已勾选 2 项");
});

test("A skill whose description lacks quotes waits alone, and gets them only when ticked", async () => {
  const quote = {
    line: 3,
    before: "description: Use when: folding",
    after: 'description: "Use when: folding"',
  };
  world.items = [
    item("rules"),
    item("fold", {
      kind: "skill",
      unreadable: "SKILL.md 第 3 行读不了",
      quote,
    }),
    item("kite", {
      kind: "skill",
      column: { column: "attention", reason: "SKILL.md 的开头读不了" },
      unreadable: "SKILL.md 的开头缺少说明（description）",
      selectable: false,
    }),
  ];
  await connected();
  await screen.findByText("已勾选 1 项");
  const asked = screen.getByRole("region", { name: "要你决定的" });
  expect(asked.textContent).toContain("SKILL.md 第 3 行读不了");
  expect(asked.textContent).toContain("缺少说明（description）");
  expect(asked.textContent).toContain("agent 里的原文件不动");
  const lines = screen.getByRole("group", { name: "fold 改前改后" });
  expect(lines.textContent).toContain(quote.before);
  expect(lines.textContent).toContain(quote.after);
  expect(screen.queryByLabelText(/给 kite 的说明/)).toBeNull();
  const tick = "给 fold 的说明加上引号再导入";
  await act(async () => fireEvent.click(screen.getByLabelText(tick)));
  await screen.findByText("已勾选 2 项");
  await click("核对要导入的内容");
  await screen.findByRole("button", { name: "导入这 2 项" });
  expect(now()).toContain("说明会加上引号（第 3 行）");
  expect(now()).toContain(quote.after);
  await click("导入这 2 项");
  await confirm();
  await waitFor(() => expect(changes("import.batch_commit")).toHaveLength(1));
  expect(changes("import.batch_commit")[0].params.choices).toEqual({
    "key-rules": { id: "rules", set: "common" },
    "key-fold": { id: "fold", set: "common", quote_description: true },
  });
});

test("Each item says why it goes where, can be changed, and shows where it lands", async () => {
  const one = {
    column: { column: "common" },
    suggestion: { set: "common", only: ["codex"], basis: "one_agent" },
  };
  const codex = item("x").sources.map((s) => ({ ...s, agent: "codex" }));
  world.items = [
    item("rules", {
      suggestion: { set: "common", only: [], basis: "shared" },
      sources: [...item("rules").sources, ...codex],
    }),
    item("press", { ...one, kind: "skill", sources: codex }),
    item("clock", { ...one, kind: "skill", sources: codex }),
    item("desk", {
      column: { column: "persona", set: "work" },
      suggestion: { set: "work", only: [], basis: "persona" },
    }),
  ];
  world.bound = "work";
  await connected();
  await screen.findByText("已勾选 4 项");
  const group = (name: string) =>
    screen.getByRole("region", { name }).textContent;
  expect(group("建议共用")).toContain("Claude Code、Codex 里内容相同");
  expect(group("建议只给原来的 agent")).toContain(
    "只在 Codex 里有，建议只给 Codex",
  );
  expect(group("建议只给某一种用途")).toContain("「工作」配置");
  expect(now()).not.toContain("还要在布局里指定");

  // Opened to every agent, and to one more: the last one cannot be taken away.
  const agents = (id: string) =>
    within(
      screen.getByRole("group", { name: `${id} 给哪些 agent`, hidden: true }),
    );
  const tick = (id: string, name: RegExp) =>
    act(async () =>
      fireEvent.click(agents(id).getByRole("checkbox", { name, hidden: true })),
    );
  await tick("press", /所有 agent/);
  expect(
    agents("clock").getByRole<HTMLInputElement>("checkbox", {
      name: "Codex",
      hidden: true,
    }).disabled,
  ).toBe(true);
  await tick("clock", /Claude Code/);

  // What a configuration is used for is asked, and never overrides the layout.
  await act(async () =>
    fireEvent.change(await screen.findByLabelText("Codex ~/.codex 的用途"), {
      target: { value: "personal" },
    }),
  );
  await screen.findByText("已勾选 4 项");
  await click("核对要导入的内容");
  const conflict = await screen.findByRole("region", {
    name: "和现在的布局对不上",
  });
  expect(conflict.textContent).toContain(
    "布局里是只给工作用，这次选的是只给个人用",
  );
  expect(screen.queryByRole("button", { name: /^导入这/ })).toBeNull();
  await click("~/.codex 照现在的布局");

  await button("导入这 4 项");
  const list = within(screen.getByLabelText("将要导入"));
  const row = (id: string) => list.getByText(id).closest("li")!.textContent;
  expect(row("rules")).toContain("会装到 Claude Code、Codex");
  expect(row("desk")).toContain("哪儿都装不到");
  await click("导入这 4 项");
  await confirm();
  await waitFor(() => expect(changes("import.batch_commit")).toHaveLength(1));
  const { choices, sources } = changes("import.batch_commit")[0].params;
  expect(choices).toEqual({
    "key-rules": { id: "rules", set: "common" },
    "key-press": { id: "press", set: "common" },
    "key-clock": { id: "clock", set: "common", only: ["codex", "claude-code"] },
    "key-desk": { id: "desk", set: "work" },
  });
  expect((sources as Json[])[1].persona).toBe("work");
});

test("What may not be in use is listed with the reason, and only read once ticked", async () => {
  const claude = (name: string, aside?: string) => ({
    agent: "claude-code",
    home: `${HOME}/${name}`,
    read_only: false,
    ...(aside && { aside }),
  });
  const table: [string, string | undefined, string][] = [
    [".claude", undefined, ""],
    [".claude-personal", undefined, ""],
    [".claude-personal copy", "backup", "名字像备份或副本，默认不勾"],
    [".claude-20261223", "dated", "名字带日期，像备份，默认不勾"],
    [".claude-mem", "other_tool", "名字像别的工具的文件夹，默认不勾"],
    [".claude-quiet", "unclear", "看不出是不是在用，默认不勾"],
  ];
  world.agents = [
    ...table.map(([name, aside]) => claude(name, aside)),
    {
      ...{ agent: "codex", home: `${HOME}/.codex`, read_only: false },
      ...{ native_profile: "work-old", aside: "backup" },
    },
  ];
  await connected();
  const rows = [
    ...screen
      .getByRole("region", { name: "这台电脑上的 agent" })
      .querySelectorAll("li"),
  ];
  const box = (at: number) =>
    rows[at].querySelector<HTMLInputElement>("input[type=checkbox]")!;
  for (const [at, [, aside, why]] of table.entries()) {
    expect(box(at).checked).toBe(!aside);
    expect(box(at).disabled).toBe(false);
    if (why) expect(rows[at].textContent).toContain(why);
    else expect(rows[at].textContent).not.toContain("默认不勾");
  }
  expect(box(6).checked).toBe(false);
  const roots = () =>
    (
      sent.filter((s) => s.method === "import.batch_preview").at(-1)!.params
        .sources as Json[]
    ).map((s) => s.root);
  await waitFor(() =>
    expect(roots()).toEqual([`${HOME}/.claude`, `${HOME}/.claude-personal`]),
  );
  await act(async () => fireEvent.click(box(5)));
  await waitFor(() => expect(roots()).toContain(`${HOME}/.claude-quiet`));
});

test("Configurations of one agent: old copies wait to be ticked, a shared skills directory is said", async () => {
  const claude = (name: string, more: Json = {}) => ({
    agent: "claude-code",
    home: `${HOME}/${name}`,
    read_only: false,
    ...more,
  });
  const [own, personal] = [`${HOME}/.claude`, `${HOME}/.claude-personal`];
  world.agents = [
    claude(".claude", { skills_with: [personal] }),
    claude(".claude-personal", { skills_home: own, skills_with: [own] }),
    claude(".claude-backup", { aside: "backup" }),
    claude(".claude-odd", {
      refused: { path: "~/.claude-odd/skills", reason: "它指向的目录不存在" },
    }),
    ...AGENTS.slice(1),
  ];
  await connected();
  await screen.findByText("已勾选 2 项");
  const rows = () => [
    ...screen
      .getByRole("region", { name: "这台电脑上的 agent" })
      .querySelectorAll("li"),
  ];
  const box = (at: number) =>
    rows()[at].querySelector<HTMLInputElement>("input[type=checkbox]")!;
  const roots = () =>
    (
      sent.filter((s) => s.method === "import.batch_preview").at(-1)!.params
        .sources as Json[]
    ).map((s) => s.root);
  expect([0, 1, 2, 3, 4].map((at) => box(at).checked)).toEqual([
    true,
    true,
    false,
    false,
    true,
  ]);
  expect(roots()).toEqual([own, personal, `${HOME}/.codex`]);
  expect(rows()[2].textContent).toContain("名字像备份或副本，默认不勾");

  // Known before anything is chosen, on both rows, each of which is about its own path; and one
  // of them alone is not enough.
  for (const [at, mine, other] of [
    [0, "~/.claude", "~/.claude-personal"],
    [1, "~/.claude-personal", "~/.claude"],
  ] as const) {
    const label = rows()[at].querySelector("label")!;
    expect(label.querySelector(".path")!.textContent).toBe(mine);
    expect(label.querySelectorAll(".path")).toHaveLength(1);
    expect(rows()[at].querySelector(".ob-more")!.textContent).toBe(
      `和 ${other} 共用技能目录：给其中一份的技能，另一份也会读到。`,
    );
  }
  expect(rows()[4].textContent).not.toContain("共用技能目录");
  const alone = "只勾这一份时先不写进 agent";
  expect(rows()[1].textContent).not.toContain(alone);
  await act(async () => fireEvent.click(box(0)));
  expect(rows()[1].textContent).toContain(alone);
  expect(rows()[0].textContent).not.toContain(alone);
  await act(async () => fireEvent.click(box(0)));

  // Not to be ticked, and why.
  expect(box(3).disabled).toBe(true);
  expect(rows()[3].textContent).toContain("这份导入不了，其他的照常");
  expect(rows()[3].textContent).toContain("它指向的目录不存在");

  // An old copy is read once the person says so.
  await act(async () => fireEvent.click(box(2)));
  await waitFor(() => expect(roots()).toContain(`${HOME}/.claude-backup`));
});

test("A configuration refused on reading stops nothing, and the answers stay with their rows", async () => {
  const root = `${HOME}/.claude`;
  world.refuses = {
    [root]: { path: "~/.claude/skills", reason: "它指向的不是目录" },
  };
  await connected();
  await screen.findByText("已勾选 2 项");
  const [claude, codex] = screen
    .getByRole("region", { name: "这台电脑上的 agent" })
    .querySelectorAll("li");
  expect(claude.textContent).toContain("这份导入不了，其他的照常");
  expect(claude.textContent).toContain("它指向的不是目录");
  expect(claude.querySelector("select")).toBeNull();
  expect(codex.textContent).not.toContain("导入不了");
  // The first answer is about the second row.
  const use = within(codex as HTMLElement).getByRole<HTMLSelectElement>(
    "combobox",
    { name: /^Codex .* 的用途$/ },
  );
  await act(async () =>
    fireEvent.change(use, { target: { value: "personal" } }),
  );
  await waitFor(() =>
    expect(
      sent.filter((s) => s.method === "import.batch_preview").at(-1)!.params
        .sources,
    ).toEqual([
      { agent: "claude-code", root },
      { agent: "codex", root: `${HOME}/.codex`, persona: "personal" },
    ]),
  );
});

test("A third-party skill is read only when asked, says what is missing, and is then chosen", async () => {
  const path = `${HOME}/hub/.skills-vendor/kit/fold`;
  const manifest = `${HOME}/hub/skills.external.json`;
  const link = {
    kind: "skill",
    column: { column: "local" },
    selectable: false,
    encryption_prompt: null,
    external: { path, manifest },
  };
  // Two configurations of one agent link to the same folder; it is sent once.
  const [place] = item("fold").sources;
  const both = [place, { ...place, profile: "work" }];
  world.items = [item("rules"), item("fold", { ...link, sources: both })];
  world.vendor = (grant) =>
    grant.repo
      ? {
          view: {
            repo: grant.repo,
            listed_branch: "next",
            missing: [],
            problem: null,
          },
        }
      : { view: { repo: null, missing: ["repo"], problem: null } };
  await connected();
  await screen.findByText("已勾选 1 项");
  const last = () =>
    sent.filter((s) => s.method === "import.batch_preview").at(-1)!.params
      .vendors;
  expect(last()).toEqual([]);
  await click("读取 fold 的来源");
  await screen.findByText("检出里没有写来源，或者写的地址不能用。");
  const sources = [{ agent: "claude-code", path }];
  expect(last()).toEqual([{ id: "fold", sources, manifest }]);

  await type("fold 的来源清单", "hub/list.json");
  expect(now()).toContain("请写完整路径");
  await type("fold 的来源清单", "");
  const repo = "https://source.invalid/kit.git";
  await type("fold 的来源地址", repo);
  await click("读取 fold 的来源");
  // Now it can be chosen, one by one, and keeps the name its source knows.
  await screen.findByText(/第三方技能，Claude Code 在用/);
  expect(now()).toContain("许可不明");
  // The branch in the list is an offer; the person takes it.
  expect(now()).toContain("跟来源的默认分支。来源清单里写的是「next」分支");
  await click("以后跟「next」分支");
  await screen.findByText(/跟来源的「next」分支/);
  expect(now()).toContain("先把所有电脑上的 Continuo 都升级");
  await click("以后跟默认分支");
  await screen.findByText(/跟来源的默认分支/);
  await click("以后跟「next」分支");
  await screen.findByText(/跟来源的「next」分支/);
  expect(screen.queryByLabelText("从别处链接来的技能")).toBeNull();
  await screen.findByText("已勾选 1 项");
  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^fold/ })),
  );
  expect(screen.getByLabelText<HTMLInputElement>("fold 的名字").disabled).toBe(
    true,
  );
  await click("核对要导入的内容");
  await click("导入这 2 项");
  await confirm();
  await waitFor(() => expect(changes("import.batch_commit")).toHaveLength(1));
  expect(changes("import.batch_commit")[0].params.vendors).toEqual([
    { id: "fold", sources, repo, branch: "next" },
  ]);
});

test("Encrypted content asks for the private repository, then for a passphrase, then goes", async () => {
  world.library = true;
  render(<App />);
  await click("从这台电脑导入");
  await click("以后再连");
  await screen.findByText("已勾选 2 项");
  await act(async () =>
    fireEvent.click(screen.getByLabelText("整份加密 style")),
  );
  expect(now()).toContain("首次发布只提交密文");
  await click("核对要导入的内容");
  await screen.findByText("想原样导入，先连上私有仓");
  expect(screen.queryByRole("button", { name: /^导入这/ })).toBeNull();
  await type("私有仓地址", REMOTE);
  await click("核对并连接");
  await confirm();

  await screen.findByText("先创建恢复口令");
  await click("创建恢复口令");
  // Typed in the App's own window, never here. Closing that window changes nothing.
  expect(now()).toContain("确认以后会弹出一个小窗口，口令在那里输入");
  expect(document.body.textContent).not.toContain("只能在终端里输入");
  next(
    "api_confirm recovery.create",
    no("confirmation_declined", { reason: "input_cancelled" }),
  );
  await confirm();
  await screen.findByText(/没有输入完/);
  await click("关闭");
  expect(now()).toContain("还没有恢复口令，内容也还没有导入");
  await click("创建恢复口令");
  await confirm();
  await click("导入这 2 项");
  await confirm();
  await step("接管这台电脑上的 agent");
  expect(
    (changes("import.batch_commit")[0].params.choices as Json)["key-style"],
  ).toEqual({ id: "style", set: "common", encrypt: true });
});

test("Without a private repository, what needs one can be left out or lose its secret", async () => {
  const secret = (key: string) => ({
    kind: "mcp",
    column: { column: "common" },
    secrets: [
      {
        key,
        field: "/headers/Authorization",
        options: ["encrypted", "local_only", "discard"],
      },
    ],
  });
  world.items = [
    item("rules"),
    item("gallery", secret("import-1")),
    item("clock", secret("import-2")),
    item("diary"),
  ];
  world.library = true;
  render(<App />);
  await click("从这台电脑导入");
  await click("以后再连");
  await screen.findByText("已勾选 4 项");
  await act(async () =>
    fireEvent.change(
      screen.getByLabelText("clock 的密钥 /headers/Authorization"),
      { target: { value: "local_only" } },
    ),
  );
  await act(async () =>
    fireEvent.click(screen.getByLabelText("整份加密 diary")),
  );
  await click("核对要导入的内容");
  const group = async (name: string) =>
    (await screen.findByRole("region", { name })).textContent;
  expect(await group("密钥要加密后同步到其他电脑")).toContain("gallery");
  expect(await group("密钥只留在这台电脑")).toContain("clock");
  expect(await group("要整份加密")).toContain("diary");
  expect(screen.queryByRole("button", { name: /^导入这/ })).toBeNull();

  await click("导入 gallery，不要密钥");
  await click("这次不导入 clock");
  await click("这次不导入 diary");
  await click("导入这 2 项");
  await confirm();
  await waitFor(() => expect(changes("import.batch_commit")).toHaveLength(1));
  expect(changes("import.batch_commit")[0].params.choices).toEqual({
    "key-rules": { id: "rules", set: "common" },
    "key-gallery": {
      id: "gallery",
      set: "common",
      secrets: { "import-1": "discard" },
    },
  });
  expect(changes("repo.remote")).toHaveLength(0);
});

test("Plain content without a private repository is tried; refused, it says what is missing", async () => {
  world.library = true;
  render(<App />);
  await click("从这台电脑导入");
  await click("以后再连");
  await click("核对要导入的内容");
  next("api_call import.batch_commit", no("blocked"));
  await click("导入这 2 项");
  await screen.findByText("先连上私有仓");
  expect(now()).toContain("这些内容还没有导入");
  expect(world.imported).toEqual([]);
});

test("Cancelled, then out of date: nothing is imported and the list is read again", async () => {
  await connected();
  await click("核对要导入的内容");
  await click("导入这 2 项");
  await click("取消");
  await screen.findByText("没有确认，这一步还没做");
  expect(now()).toContain("这些内容还没有导入");

  const reads = () =>
    sent.filter((s) => s.method === "import.batch_preview").length;
  await click("导入这 2 项");
  next("api_confirm import.batch_commit", no("confirmation_stale"));
  await confirm();
  const before = reads();
  await click("重新预览");
  await screen.findByText("内容变了，请重新看一遍");
  await waitFor(() => expect(reads()).toBeGreaterThan(before));
  expect(world.imported).toEqual([]);
  // The new list can be confirmed as usual.
  await click("导入这 2 项");
  await confirm();
  await step("接管这台电脑上的 agent");
});

test("A lost answer is not taken for a failure: it looks first, and does not import twice", async () => {
  await connected();
  await click("核对要导入的内容");
  await click("导入这 2 项");
  // It went through, but the answer never came back, and the layout was not chosen.
  invoke.mockImplementationOnce(async () => {
    world.imported = ["key-rules", "key-style"];
    world.commit++;
    throw new Error("gone");
  });
  await confirm();
  await waitFor(() => expect(now()).toContain("结果未知"));
  await waitFor(() => expect(now()).toContain("刚才勾选的都已在库里"));
  expect(screen.queryByRole("button", { name: /^导入这/ })).toBeNull();
  await click("继续下一步");
  await step("选布局");
});

// The push began and nobody answered: timed out, or cancelled in the middle.
describe.each([
  ["git_failed", "还不能确定有没有推上去，下次同步会核对"],
  ["cancelled", "已取消；还不能确定有没有推上去，下次同步会核对"],
])("A push without an answer (%s) is never called not done", (code, says) => {
  const unanswered = () => no(code, { publication: "unknown" });
  const NOT_DONE = /还没有推到|没有提交改动|还没有导入|没有恢复口令/;
  const read = async () => {
    await waitFor(() => expect(now()).toContain(says));
    await waitFor(() => expect(now()).not.toContain("正在重新读取"));
    expect(now()).not.toMatch(NOT_DONE);
  };

  test("the first one", async () => {
    Object.assign(world, { library: true, approved: true });
    render(<App />);
    await click("从这台电脑导入");
    await type("私有仓地址", REMOTE);
    next("api_call sync.run", unanswered());
    await click("地址已核对过，直接推送");
    await read();
    expect(now()).toContain("有没有到私有仓还不知道");
    expect(sent.filter((s) => s.method === "sync.run")).toHaveLength(1);
    // Asked again it looks first, and goes on.
    await click("地址已核对过，直接推送");
    await step("挑选并导入内容");
  });

  test("a batch, stored here or not", async () => {
    await connected();
    await click("核对要导入的内容");
    next("api_confirm import.batch_commit", unanswered());
    await click("导入这 2 项");
    await confirm();
    await read();
    expect(now()).toContain("还看不出这一批有没有进库");
    // This time the library of this machine has it already.
    invoke.mockImplementationOnce(async () => {
      world.imported = ["key-rules"];
      world.commit++;
      return unanswered();
    });
    await click("导入这 2 项");
    await read();
    await waitFor(() => expect(now()).toContain("很可能导入成功了"));
  });

  test("another batch", async () => {
    await inUse();
    await screen.findByText("已勾选 1 项");
    await click("核对要导入的内容");
    next("api_confirm import.batch_commit", unanswered());
    await click("导入这 1 项");
    await confirm();
    await read();
    expect(now()).toContain("还看不出这一批有没有进库");
  });

  test("the recovery passphrase", async () => {
    await connected();
    await screen.findByText("已勾选 2 项");
    await act(async () =>
      fireEvent.click(screen.getByLabelText("整份加密 style")),
    );
    await click("核对要导入的内容");
    await screen.findByText("先创建恢复口令");
    next("api_call recovery.create", unanswered());
    await click("创建恢复口令");
    await read();
    expect(now()).toContain("还看不出恢复口令有没有建好");
  });
});

test("Published but not finished here: never import again, only finish", async () => {
  await connected();
  await click("核对要导入的内容");
  await click("导入这 2 项");
  world.layouts = true;
  world.commit++;
  next("api_confirm import.batch_commit", no("io_error", { published: true }));
  await confirm();
  await step("选布局");
  expect(now()).toContain("不要再导一次");
  await click("同步");
  await waitFor(() => expect(world.checkout).toBe(world.commit));
  await click("用这个布局");
  await confirm();
  await step("接管这台电脑上的 agent");
});

test("A takeover that is refused shows every reason and can wait", async () => {
  Object.assign(world, {
    library: true,
    pushed: true,
    layouts: true,
    selected: true,
    ready: false,
    takenBack: true,
  });
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({ entry: "import", open: true, library: { head: head() } }),
  );
  render(<App />);
  await step("接管这台电脑上的 agent");
  await screen.findByText(/目录与文件互换/);
  await screen.findByText("Codex");
  expect(screen.queryByRole("button", { name: "按这份计划接管" })).toBeNull();
  world.ready = true;
  await click("刷新");
  await click("按这份计划接管");
  next(
    "api_confirm local.takeover",
    no("confirmation_declined", { assurance: "owner", reason: "failed" }),
  );
  await confirm();
  await click("关闭");
  await screen.findByText("没有确认，这一步还没做");
  await click("先不接管");
  await step("收尾");
  expect(world.taken).toBe(false);
});

test("The takeover of the wizard asks about old links, and takes the choice along", async () => {
  Object.assign(world, {
    library: true,
    pushed: true,
    layouts: true,
    selected: true,
    takenBack: true,
  });
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({ entry: "import", open: true, library: { head: head() } }),
  );
  const path = `${HOME}/.claude/skills/fold`;
  const usual = service["local.takeover_preview"];
  service["local.takeover_preview"] = (params) => {
    const chosen = !!params.replace_links;
    const { data } = usual({}) as { data: object };
    return ok({
      ...data,
      ready: chosen,
      blockers: chosen
        ? []
        : [{ kind: "unverified_link", path, link: "/old/fold", detail: "" }],
      replaced_links: chosen ? [{ path, original_target: "/old/fold" }] : [],
      kept_links: [],
    });
  };
  try {
    render(<App />);
    await step("接管这台电脑上的 agent");
    await screen.findByText("有 1 个旧链接要你决定");
    expect(screen.queryByRole("button", { name: "按这份计划接管" })).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: "fold" }));
    await click("按这份计划接管");
    await confirm();
    await step("收尾");
    expect(changes("local.takeover")[0].params).toEqual({
      replace_links: [path],
      plan: digest(30),
    });
  } finally {
    service["local.takeover_preview"] = usual;
  }
});

test("Restore: join, skip the key, choose, write, and say which connections do not work", async () => {
  world.recipients = ["old-mac"];
  await start("从私有仓恢复");
  await type("私有仓地址", "https://me:token@github.com/me/home");
  expect(now()).toContain("不要带用户名、密码或令牌");
  await type("私有仓地址", REMOTE);
  await type("这台电脑叫什么", "new-mac");
  await click("核对并取回");
  // The second confirmation of the same operation is asked too.
  next(
    "api_confirm repo.join",
    no("needs_local_confirmation", {
      method: "repo.join",
      binding: digest(6),
      summary: ["second"],
      effects: [],
    }),
  );
  await confirm();
  expect(screen.getByRole("dialog").textContent).toContain("second");
  await confirm();

  await step("恢复密钥");
  await waitFor(() => expect(now()).toContain("old-mac"));
  await click("先跳过");
  await step("选布局");
  await click("用这个布局");
  await confirm();
  expect(changes("layout.select")[0].params).toEqual({
    layout: "default",
    plan: digest(7),
  });

  await step("预览并写入这台电脑");
  const row = within(await screen.findByLabelText("Claude Code"));
  expect((await row.findByText("新建")).closest("li")!.textContent).toContain(
    "~/claude-code.json",
  );
  expect(row.getByText(/原文仍在/).textContent).not.toContain("original:");
  await act(async () =>
    fireEvent.click(row.getByRole("button", { name: "写入 1 个文件" })),
  );
  await confirm();
  await row.findByText("已经写好");
  expect(changes("local.apply")[0].params).toEqual({
    target: "claude-code",
    plan: digest(20),
  });
  await click("下一步");

  await step("收尾");
  const list = screen.getByLabelText("暂时不能用的连接").textContent;
  expect(list).toBe("galleryClaude Code、Codex");
  expect(screen.queryByRole("button", { name: "放行" })).toBeNull();

  // Later, with the passphrase: one sync, then each connection can be released.
  await click("现在输入恢复口令");
  await step("恢复密钥");
  world.recipients = ["old-mac", "new-mac"];
  world.commit++;
  await click("做完了，重新检查");
  await click("同步");
  await step("收尾");
  await screen.findByRole("region", { name: "要放行的连接" });

  // New code of the library waits: no sync changes that, so the wizard leads to where it is.
  const item = "codex:mcp:crane";
  world.back = {
    items: [item],
    next: "新代码在等你决定：在同步页接受或者不要",
  };
  await reopen();
  await step("收尾");
  const back = await screen.findByRole("region", {
    name: "知识库文件夹停在旧的一版",
  });
  expect(back.textContent).toContain("新代码在等你决定");
  within(back).getByRole("button", { name: "去「等你处理」" });
  expect(screen.queryByRole("button", { name: "先同步" })).toBeNull();
  const single = screen.getAllByRole<HTMLButtonElement>("button", {
    name: "放行",
  });
  expect(single.map((button) => button.disabled)).toEqual([true, true]);
  world.back = undefined;

  // Something here is not in the private repository: nothing can be told before a sync.
  world.unsynced = true;
  await reopen();
  await step("收尾");
  await click("先同步");
  // Nothing can be released to it: the reason stands there, and no button that would fail.
  const program: LocalProgram = {
    ...{ command: "npx", args: ["-y", "@paper/gallery"], warnings: [] },
    ...{ candidates: ["/a/npx", "/b/npx"], selected: null },
    ...{ needs_choice: true, fixed: false, error: null },
  };
  world.program = { ...program, error: "它是 Continuo 自己目录里的文件" };
  await reopen();
  await step("收尾");
  expect(await screen.findAllByText("放行不了")).toHaveLength(2);
  expect(now()).toContain("现在不能放行：它是 Continuo 自己目录里的文件");
  expect(screen.queryByRole("button", { name: "放行" })).toBeNull();
  world.program = program;
  await reopen();
  await step("收尾");
  const which = await screen.findByLabelText("gallery 的密钥交给哪个 npx");
  await act(async () =>
    fireEvent.change(which, { target: { value: "/b/npx" } }),
  );
  // Both read one place here, so there is one to release, and one answer is for both.
  await act(async () =>
    fireEvent.click(await screen.findByRole("checkbox", { name: /gallery/ })),
  );
  await click("放行这 1 条");
  await confirm();
  expect(await screen.findAllByText("上次在这里放行过")).toHaveLength(2);
  expect(changes("secret.grant_again").map((c) => c.params)).toEqual([
    {
      items: [
        { target: "claude-code", entry: "gallery", program_path: "/b/npx" },
      ],
    },
  ]);
  expect(changes("secret.grant")).toHaveLength(0);

  // It was the wrong one: another is taken from here too, for one that is released already.
  world.program = { ...program, selected: "/b/npx", needs_choice: false };
  await reopen();
  await step("收尾");
  const change = () =>
    screen.findAllByRole("button", { name: "gallery 换成别的程序" });
  await act(async () => fireEvent.click((await change())[0]));
  expect(screen.queryAllByText("上次在这里放行过")).toHaveLength(0);
  await act(async () =>
    fireEvent.change(screen.getAllByLabelText(/^gallery 的密钥交给/)[0], {
      target: { value: "/a/npx" },
    }),
  );
  await act(async () =>
    fireEvent.click(screen.getAllByRole("button", { name: "重新放行" })[0]),
  );
  await confirm();
  await waitFor(() => expect(changes("secret.grant")).toHaveLength(1));
  expect(changes("secret.grant")[0].params).toMatchObject({
    program_path: "/a/npx",
  });
  expect(await screen.findAllByText("上次在这里放行过")).toHaveLength(2);
});

test("A value the layout lacks is set where the files are written, and what a sync leaves is told", async () => {
  Object.assign(world, {
    library: true,
    pushed: true,
    layouts: true,
    selected: true,
    lacking: true,
    byHand: ["在 `~/.claude/old.md` 里删掉旧的那段"],
    commit: 2,
  });
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({ entry: "restore", open: true, library: { head: head() } }),
  );
  render(<App />);
  await step("预览并写入这台电脑");
  await click("同步");
  expect(
    (await screen.findByRole("region", { name: "还要你自己做" })).textContent,
  ).toContain("里删掉旧的那段");

  const row = within(await screen.findByLabelText("Claude Code"));
  row.getByText("要先填上 trip，才能写入。");
  const form = within(screen.getByRole("region", { name: "先填这台电脑的值" }));
  const field = await form.findByLabelText(/^trip/);
  // Only what is lacking is asked here.
  expect(form.queryByLabelText(/^code/)).toBeNull();
  await act(async () =>
    fireEvent.change(field, { target: { value: "~/away" } }),
  );
  await click("预览影响");
  await click("设成这些值");
  await confirm();
  expect(changes("layout.set_vars")[0].params).toEqual({
    vars: { trip: "~/away" },
    plan: digest(40),
  });
  // The same step goes on, and what was left to do is still there.
  await row.findByRole("button", { name: "写入 1 个文件" });
  expect(screen.queryByRole("region", { name: "先填这台电脑的值" })).toBeNull();
  await step("预览并写入这台电脑");
  screen.getByRole("region", { name: "还要你自己做" });
  await click("下一步");
  await step("收尾");
  expect(
    screen.getByRole("region", { name: "要你自己做的" }).textContent,
  ).toContain("old.md");
});

test("Restore keeps the address after a stop between the two confirmations", async () => {
  await start("从私有仓恢复");
  await type("私有仓地址", REMOTE);
  await type("这台电脑叫什么", "new-mac");
  await click("核对并取回");
  await click("取消");
  await screen.findByText("没有确认，这一步还没做");
  expect(now()).toContain("请用同一个仓库地址");
  await reopen();
  await click(/从私有仓恢复/);
  expect(screen.getByLabelText<HTMLInputElement>("私有仓地址").value).toBe(
    REMOTE,
  );
  next("api_call repo.join", no("git_failed"));
  await click("核对并取回");
  await screen.findByText("Git 操作没有成功");
  expect(now()).toContain("知识库还没有取回");
});

test("A library without encrypted content asks for no key", async () => {
  Object.assign(world, { library: true, pushed: true, layouts: true });
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({ entry: "restore", open: true, library: { head: head() } }),
  );
  render(<App />);
  await step("选布局");
  expect(screen.getByText(/不需要恢复密钥/)).toBeTruthy();
});

test("What waits for a decision leads to the sync page, and a busy lock is waited for", async () => {
  Object.assign(world, {
    library: true,
    pushed: true,
    layouts: true,
    selected: true,
  });
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({ entry: "restore", open: true, library: { head: head() } }),
  );
  next(
    "api_call local.plan",
    no("busy"),
    no("blocked", { items: ["claude-code:mcp:gallery"] }),
  );
  render(<App />);
  await step("预览并写入这台电脑");
  await click("去同步页决定");
  await screen.findByRole("heading", { level: 1, name: "同步" });
});

test("What the service knows wins over what was typed", async () => {
  Object.assign(world, {
    library: true,
    approved: true,
    facts: { repo_id: "one", remote_configured: true, remote_url: REMOTE },
  });
  render(<App />);
  await click("从这台电脑导入");
  await step("连上私有仓");
  expect(now()).toContain("地址已经核对过，只差第一次推送");
  await click("地址已核对过，直接推送");
  await step("挑选并导入内容");
  expect(changes("repo.remote")).toHaveLength(0);

  // This machine is on the list under the name the service gives, whatever was typed.
  Object.assign(world, { layouts: true, thisDevice: "new-mac" });
  world.recipients = ["old-mac", "new-mac"];
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({
      entry: "restore",
      open: true,
      device: "typo",
      library: { id: "one", head: "earlier" },
    }),
  );
  await reopen();
  await step("选布局");
  expect(screen.getByText("这台电脑能打开加密的内容。")).toBeTruthy();
});

/** A library in use, whose `press` is not the `press` of this machine. */
async function inUse() {
  Object.assign(world, {
    library: true,
    approved: true,
    pushed: true,
    layouts: true,
    selected: true,
    items: [
      item("press", { column: { column: "attention", reason: "同名" } }),
      item("crane"),
    ],
    held: {
      entries: [{ id: "press", kind: "note", title: "press", sets: [] }],
      preview: {
        existing: [
          {
            kind: "note",
            id: "rules",
            found_as: "old-rules",
            sources: item("rules").sources,
            compared: "same",
            sets: [{ set: "common", only: ["codex"] }],
          },
        ],
        differences: {
          "key-press": [
            { path: "", library: "Ink.", found: "Fold.", omitted: null },
          ],
        },
      },
    },
  });
  render(<App />);
  await click("再导入");
  await step("挑选要加进来的");
}

test("Another batch: what is held is not offered, and a used name needs another one", async () => {
  await inUse();
  const held = await screen.findByRole("region", { name: "已在库里" });
  expect(held.textContent).toContain("这台电脑上叫「old-rules」");
  expect(held.textContent).toContain("只给 Codex");
  expect(held.textContent).toContain("Claude Code 现在读不到库里这一份");
  const box = within(held).getByRole<HTMLInputElement>("checkbox");
  expect([box.checked, box.disabled]).toEqual([false, true]);

  const both = screen.getByRole("region", { name: "press 的两份内容" });
  expect(both.textContent).toMatch(/库里的Ink\..*这台电脑上的Fold\./);
  await screen.findByText("已勾选 1 项");
  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^press/ })),
  );
  await screen.findByText("已勾选 2 项");
  // Its own name would be the library's entry: there is no way to replace that from here.
  const next = await button("核对要导入的内容");
  expect(next.hasAttribute("disabled")).toBe(true);
  expect(now()).toContain("库里已经有这个名字");
  await type("press 的名字", "press-here");
  await click("核对要导入的内容");
  await click("导入这 2 项");
  await confirm();
  await step("写进 agent");
  const { params } = changes("import.batch_commit")[0];
  expect(params.choices).toEqual({
    "key-crane": { id: "crane", set: "common" },
    "key-press": { id: "press-here", set: "common" },
  });
  expect(params).not.toHaveProperty("connect");

  // Not now: what is still in the way, both ways on, and back.
  await click("先不接管");
  await step("收尾");
  const left = await screen.findByLabelText("还没写进去的");
  expect(left.textContent).toContain("有 1 个文件等着写入");
  expect(left.textContent).toContain("会读到两遍");
  await click("回去看接管计划");
  await click("按这份计划接管");
  await confirm();
  await step("收尾");
  expect(now()).toContain("已经写好");
});

test("Another batch with nothing to add still leads to what is not written yet", async () => {
  await inUse();
  await screen.findByText("已勾选 1 项");
  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^crane/ })),
  );
  await click("这次不加，看写进 agent 还差什么");
  await step("写进 agent");
  await click("先不接管");
  await screen.findByLabelText("还没写进去的");
  expect(sent.some((s) => s.method === "import.batch_commit")).toBe(false);
});

test("Another batch on a machine that was taken over says it is taken over once more", async () => {
  world.taken = true;
  await inUse();
  await screen.findByText("已勾选 1 项");
  await click("核对要导入的内容");
  await click("导入这 1 项");
  await confirm();
  await step("写进 agent");
  await waitFor(() => expect(now()).toContain("这台电脑接管过了"));
  await click("按这份计划接管");
  await confirm();
  await step("收尾");
  expect(changes("local.takeover")).toHaveLength(1);
});

test("A place that cannot be looked at is named, and the agents elsewhere are listed", async () => {
  world.unseen = [
    {
      agent: "hermes",
      path: "~/.hermes",
      reason: "没有权限读这个目录；改回权限就能继续",
    },
  ];
  await connected();
  await screen.findByText(`已勾选 ${AGENTS.length} 项`);
  const found = screen.getByRole("region", { name: "这台电脑上的 agent" });
  expect(found.textContent).toContain("这些位置这次没能看，别的照常列出");
  expect(found.textContent).toContain("~/.hermes 没有权限读这个目录");
});

test("Unrecognized MCP fields warn about plaintext, block until chosen, and support plain or encrypt-all", async () => {
  world.recipients = ["studio-mac"];
  world.items = [
    item("kept-hdr", {
      kind: "mcp",
      column: {
        column: "attention",
        reason: "有认不出来的字段，不加密会明文进库，需逐项选择或全选加密",
      },
      secrets: [
        {
          key: "import-hdr",
          field: "/http_headers/X-Other",
          options: ["encrypted", "plain", "local_only", "discard"],
          uncertain: true,
          notice: "认不出是不是密钥；不加密的话会明文进库",
        },
      ],
    }),
    item("kept-env", {
      kind: "mcp",
      column: {
        column: "attention",
        reason: "有认不出来的字段，不加密会明文进库，需逐项选择或全选加密",
      },
      secrets: [
        {
          key: "import-env",
          field: "/env/CUSTOM_VAR",
          options: ["encrypted", "plain", "local_only", "discard"],
          uncertain: true,
          notice: "认不出是不是密钥；不加密的话会明文进库",
        },
      ],
    }),
  ];
  await connected();
  await screen.findByText("已勾选 0 项");
  expect(now()).toContain("/http_headers/X-Other");
  expect(now()).toContain("/env/CUSTOM_VAR");
  expect(now()).toContain("不加密会明文进库");

  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^kept-hdr/ })),
  );
  expect(now()).toContain(
    "请先决定是否加密（未选择不能导入）：/http_headers/X-Other",
  );
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    true,
  );

  await act(async () =>
    fireEvent.change(
      screen.getByLabelText("kept-hdr 的字段 /http_headers/X-Other"),
      { target: { value: "plain" } },
    ),
  );
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    false,
  );

  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^kept-env/ })),
  );
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    true,
  );
  await click("把 kept-env 认不出来的字段全部选加密");
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    false,
  );

  await click("核对要导入的内容");
  await screen.findByRole("button", { name: "导入这 2 项" });
  expect(now()).toContain("会明文进库：/http_headers/X-Other");
  await click("导入这 2 项");
  await confirm();
  await waitFor(() => expect(changes("import.batch_commit")).toHaveLength(1));
  expect(changes("import.batch_commit")[0].params.choices).toEqual({
    "key-kept-hdr": {
      id: "kept-hdr",
      set: "common",
      secrets: { "import-hdr": "plain" },
    },
    "key-kept-env": {
      id: "kept-env",
      set: "common",
      secrets: { "import-env": "encrypted" },
    },
  });
});

test("Standalone re-import uses the same unrecognized-field choices and batch encrypt-all", async () => {
  Object.assign(world, {
    library: true,
    approved: true,
    pushed: true,
    layouts: true,
    selected: true,
    recipients: ["studio-mac"],
    held: {
      entries: [{ id: "press", kind: "note", title: "press", sets: [] }],
      preview: {},
    },
    items: [
      item("kept-url", {
        kind: "mcp",
        column: {
          column: "attention",
          reason: "有认不出来的字段，不加密会明文进库，需逐项选择或全选加密",
        },
        secrets: [
          {
            key: "import-url",
            field: "/url?x",
            options: ["encrypted", "plain", "local_only", "discard"],
            uncertain: true,
            notice: "认不出是不是密钥；不加密的话会明文进库",
          },
        ],
      }),
    ],
  });
  render(<App />);
  await click("再导入");
  await step("挑选要加进来的");
  await screen.findByText(/\/url\?x/);
  await act(async () =>
    fireEvent.click(screen.getByRole("checkbox", { name: /^kept-url/ })),
  );
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    true,
  );
  await click("认不出来的字段全部选加密");
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    false,
  );
  await click("核对要导入的内容");
  await click("导入这 1 项");
  await confirm();
  await waitFor(() => expect(changes("import.batch_commit")).toHaveLength(1));
  expect(changes("import.batch_commit")[0].params.choices).toEqual({
    "key-kept-url": {
      id: "kept-url",
      set: "common",
      secrets: { "import-url": "encrypted" },
    },
  });
});

test("Confirming the remaining fields as plain only fills blanks on one connection", async () => {
  world.recipients = ["studio-mac"];
  world.items = ["paper", "ink"].map((id) =>
    item(id, {
      kind: "mcp",
      column: { column: "attention", reason: "请逐项确认" },
      secrets: [
        { key: "known", field: "/env/TOKEN", options: ["encrypted"] },
        {
          key: "chosen",
          field: "/env/SITE",
          options: ["encrypted", "plain"],
          uncertain: true,
        },
        {
          key: "arg",
          field: "第 1 个参数",
          options: ["plain"],
          uncertain: true,
        },
      ],
    }),
  );
  await connected();
  await screen.findByText("已勾选 0 项");
  for (const id of ["paper", "ink"]) {
    await act(async () =>
      fireEvent.click(
        screen.getByRole("checkbox", { name: new RegExp(`^${id}`) }),
      ),
    );
  }
  await click("把 paper 认不出来的字段全部选加密");
  await click("paper 这一条剩下的都不是密钥");
  const value = (name: string) =>
    (screen.getByLabelText(name) as HTMLSelectElement).value;
  expect(value("paper 的密钥 /env/TOKEN")).toBe("encrypted");
  expect(value("paper 的字段 /env/SITE")).toBe("encrypted");
  expect(value("paper 的字段 第 1 个参数")).toBe("plain");
  expect(value("ink 的字段 /env/SITE")).toBe("");
  expect(value("ink 的字段 第 1 个参数")).toBe("");
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    true,
  );
  await click("ink 这一条剩下的都不是密钥");
  expect(value("ink 的字段 /env/SITE")).toBe("plain");
  expect((await button("核对要导入的内容")).hasAttribute("disabled")).toBe(
    false,
  );
});
