// 第一次打开、再收一批、从仓库恢复：在新外壳里走。只换掉 App 的通道，后面是一个记得住每一步的小服务，
// 回答的样子和真的一样（和 `onboarding/wizards.test.tsx` 是同一个）。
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
import { OPERATIONS } from "../../operations";
import { App } from "../../shell/App";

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

/** 配置定了用途，里面的东西就建议只给那个用途。 */
function follow(i: ReturnType<typeof item>, sources: Json[]) {
  const homes = i.sources.map(({ source }) =>
    sources.find((s) => source.path.startsWith(`${s.root}/`)),
  );
  const set = homes[0]?.persona;
  return set && homes.every((s) => s?.persona === set)
    ? { ...i, suggestion: { set, only: [], basis: "persona" } }
    : i;
}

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
      })),
      sync_first: !!world.unsynced,
      ...(world.back && { held_back: world.back }),
      first: world.unsynced || world.back || world.released ? [] : [GALLERY],
    }),
  "sync.held": () => ok({ held: [], records: [], pins: [], code_changes: [] }),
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
            : follow(i, sources),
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
  history.replaceState(null, "", "/");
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
const LATE = { timeout: 5000 };
const all = () => document.body.textContent!;
const buttons = (name: string | RegExp) =>
  screen.queryAllByRole<HTMLButtonElement>("button", { name });
const off = (name: string | RegExp) => {
  const [button] = buttons(name);
  if (!button) throw new Error(`没有按钮 ${name}`);
  return button.disabled;
};
async function click(name: string | RegExp) {
  await waitFor(() => expect(off(name), String(name)).toBe(false), LATE);
  await act(async () => void fireEvent.click(buttons(name)[0]));
}
const confirm = () => click("去确认");
const says = (text: string | RegExp) =>
  waitFor(() => expect(all()).toMatch(text), LATE);
const change = (label: string, value: string) =>
  act(async () => {
    const [field] = screen.getAllByLabelText(label);
    fireEvent.change(field, { target: { value } });
    fireEvent.blur(field);
  });
/** 这一屏的标题。 */
const at = (title: string | RegExp) =>
  waitFor(
    () =>
      expect(screen.getByRole("heading", { level: 1 }).textContent).toMatch(
        title,
      ),
    LATE,
  );
const box = (name: string | RegExp) =>
  screen.getByRole<HTMLInputElement>("checkbox", { name });
const tick = (name: string | RegExp) =>
  act(async () => void fireEvent.click(box(name)));
const radio = (group: string | RegExp, name: string | RegExp) =>
  act(
    async () =>
      void fireEvent.click(
        within(screen.getByRole("radiogroup", { name: group })).getByRole(
          "radio",
          { name },
        ),
      ),
  );
const region = (name: string | RegExp) =>
  screen.findByRole("region", { name }, LATE);
const row = (id: string) => screen.getByRole("listitem", { name: id });
/** 展开一类内容。要人看过原因的那类本来就开着。 */
const unfold = async (kind: string) => {
  await waitFor(
    () =>
      expect(
        buttons(new RegExp(`^${kind}(挑一挑|收起)$`)).length,
      ).toBeGreaterThan(0),
    LATE,
  );
  if (buttons(`${kind}挑一挑`).length) await click(`${kind}挑一挑`);
};
async function menu(id: string, action: string) {
  await click(`${id} 更多`);
  await act(
    async () =>
      void fireEvent.click(screen.getByRole("menuitem", { name: action })),
  );
}
const committed = async () => {
  await waitFor(
    () => expect(changes("import.batch_commit")).toHaveLength(1),
    LATE,
  );
  return changes("import.batch_commit")[0].params;
};
const take = async () => {
  await click("收进来");
  await confirm();
};
const lastAsked = () =>
  sent.filter((s) => s.method === "import.batch_preview").at(-1)!.params;
const roots = () => (lastAsked().sources as Json[]).map((s) => s.root);

const open = (entry: "import" | "import_more" | "restore") => {
  history.replaceState(null, "", `#/start/${entry}`);
  render(<App />);
};
/** 关掉 App 再打开：地址不留，做到哪一步靠服务和记下来的。 */
function reopen() {
  cleanup();
  history.replaceState(null, "", "/");
  render(<App />);
}
const left = (entry: string, more: Json = {}) =>
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({ entry, open: true, library: { head: head() }, ...more }),
  );
const USED = {
  ...{ library: true, approved: true, pushed: true },
  ...{ layouts: true, selected: true },
};
async function connected() {
  Object.assign(world, { library: true, approved: true, pushed: true });
  open("import");
  await at(/^找到 \d+ 份配置/);
}
/** 库建好了，没连仓库。 */
async function alone() {
  world.library = true;
  open("import");
  await at("连上私有仓库");
  await click("以后再连");
  await at(/^找到/);
}
const KEY = ["encrypted", "local_only", "discard"];
const connection = (id: string, secrets: Json[]) =>
  item(id, {
    kind: "mcp",
    column: { column: "attention", reason: "每个密钥须选择去向" },
    secrets,
  });
const secret = (key: string) => ({
  ...{ key, field: "/headers/Authorization", options: KEY },
});
const unsure = (key: string, field: string, options = [...KEY, "plain"]) => ({
  ...{ key, field, options, uncertain: true },
});

describe("从这台电脑开始", () => {
  test("从什么都没有到换好了", async () => {
    render(<App />);
    await click(/^从这台电脑开始/);
    await at("先定个放东西的地方");
    expect(off("建好，去挑内容")).toBe(true);
    await change("文件夹", "library");
    await change("这台电脑叫", "Studio Mac");
    expect(all()).toContain("请写完整路径");
    expect(all()).toContain("只能用小写字母");
    await change("文件夹", "~/library");
    await change("这台电脑叫", "studio-mac");
    await change("私有仓库", REMOTE);
    await click("建好，去连仓库");
    await at("连上私有仓库");
    expect(sent.find((s) => s.method === "repo.init")!.params).toEqual({
      repo: "~/library",
      device: "studio-mac",
    });
    // 地址已经填过，不用再填。
    await click("连上仓库");
    await confirm();
    await at("找到 2 份配置，挑要收进来的");
    expect(changes("repo.remote")[0].params).toEqual({ remote: REMOTE });
    expect(sent.filter((s) => s.method === "sync.run")).toHaveLength(1);

    await click("收进来");
    expect(screen.getByRole("dialog").textContent).toContain(
      "do import.batch_commit",
    );
    await confirm();
    await at("让 agent 换用这一份");
    expect((await committed()).choices).toEqual({
      "key-rules": { id: "rules", set: "common" },
      "key-style": { id: "style", set: "common" },
    });

    // 完整的计划：换哪几份、改什么、会断开什么、备份、要自己做的、没试过的。
    expect((await region("会换这些")).textContent).toContain("1 条提示词");
    expect((await region("会换这些")).textContent).toContain("1 个文件");
    expect((await region("会先断开的连接")).textContent).toContain("gallery");
    expect((await region("另外")).textContent).toContain("先存一份原来的文件");
    expect((await region("要你自己做的")).textContent).toContain(
      "停止手动运行旧的同步命令",
    );
    expect(
      screen.getByText("1 处还没有在真的 agent 上试过").closest("details")!
        .textContent,
    ).toContain("没有在真实会话里试过");
    await click("换过去");
    await confirm();
    await at("换好了");
    expect(changes("local.takeover")[0].params).toEqual({ plan: digest(30) });
    expect(all()).toContain("写了 1 个文件");
    expect(all()).toContain("要重新打开的：Claude Code");
    expect((await region("还要你自己做")).textContent).toContain(
      "停止手动运行旧的同步命令",
    );

    // 密钥还没写进去：带到那一件，在那里看清楚再允许。
    await click(/^1 条连接要用密钥/);
    await waitFor(() => expect(location.hash).toMatch(/keys$/));
    reopen();
    await screen.findByRole("navigation", { name: "主导航" }, LATE);
  });

  test("同步之前要看的，看过才同步", async () => {
    const text = "撤回只能恢复配置";
    const facts = { repo_id: "one", disclosure: [text] };
    Object.assign(world, { library: true, facts });
    open("import");
    await at("连上私有仓库");
    await says(text);
    expect(buttons("连上仓库")).toHaveLength(0);
    await change("私有仓库", REMOTE);
    await click("知道了，连上仓库");
    // 先不看：不往下走。
    await click("取消");
    await says("还没有同步");
    expect(changes("repo.remote")).toHaveLength(0);
    await click("知道了，连上仓库");
    await confirm();
    expect(changes("sync.acknowledge")[0].params).toEqual({
      kind: "disclosure",
    });
    await confirm();
    await at(/^找到/);
    expect(sent.filter((s) => s.method === "sync.run")).toHaveLength(1);

    // 这台电脑用的那一份落后时也一样。
    cleanup();
    Object.assign(world, { ...USED, commit: 2, facts });
    left("import", { library: { id: "one", head: "earlier" } });
    render(<App />);
    await at("让 agent 换用这一份");
    expect((await region("先同步一次")).textContent).toContain(text);
    await click("知道了，同步");
    await confirm();
    await waitFor(() => expect(world.checkout).toBe(2));
  });

  test("中途关掉，再打开还在那一步，做过的不重做", async () => {
    open("import");
    await at("先定个放东西的地方");
    await change("这台电脑叫", "studio-mac");
    await click("先关掉");
    await click(/^从这台电脑开始/);
    expect(screen.getByLabelText<HTMLInputElement>("这台电脑叫").value).toBe(
      "studio-mac",
    );
    // 没填仓库就是以后再说。
    await click("建好，去挑内容");
    await at(/^找到/);
    reopen();
    await at(/^找到/);
    await unfold("提示词");
    await tick(/^style/);
    reopen();
    await at(/^找到/);
    await unfold("提示词");
    expect(box(/^style/).checked).toBe(false);
    await take();
    await at("让 agent 换用这一份");
    reopen();
    await at("让 agent 换用这一份");
    // 去别处看看，再打开还在这一步。
    await click("先关掉");
    await screen.findByRole("navigation", { name: "主导航" }, LATE);
    reopen();
    await at("让 agent 换用这一份");
    await click("先不换");
    await at("先没换");
    expect(changes("local.takeover")).toHaveLength(0);
    expect(changes("import.batch_commit")).toHaveLength(1);
    expect(sent.filter((s) => s.method === "repo.init")).toHaveLength(1);
    // 说过做完了，就不再带回来。
    await click("关掉");
    await screen.findByRole("navigation", { name: "主导航" }, LATE);
    reopen();
    await screen.findByRole("navigation", { name: "主导航" }, LATE);
  });

  test("换了一个库，不接着上次那个做", async () => {
    open("import");
    await at("先定个放东西的地方");
    await change("这台电脑叫", "studio-mac");
    await click("建好，去挑内容");
    await at(/^找到/);
    world.commit = 40;
    reopen();
    await screen.findByRole("navigation", { name: "主导航" }, LATE);
  });

  test("服务知道的比填过的算数：地址核对过就只差推上去", async () => {
    Object.assign(world, {
      ...{ library: true, approved: true },
      facts: { repo_id: "one", remote_configured: true, remote_url: REMOTE },
    });
    open("import");
    await says("地址核对过了，只差第一次推上去");
    await click("推上去");
    await at(/^找到/);
    expect(changes("repo.remote")).toHaveLength(0);
  });
});

describe("挑内容", () => {
  test("几处一样的合成一份，看得到来自哪里，名字不对收不了，密钥能不要", async () => {
    const two = item("rules");
    two.sources = [
      ...two.sources,
      { ...two.sources[0], agent: "codex", source: { path: `${HOME}/copy` } },
    ];
    world.items = [
      two,
      connection("gallery", [secret("import-1")]),
      item("odd", {
        column: { column: "attention", reason: "需提供来源锁" },
        selectable: false,
      }),
    ];
    world.recipients = ["studio-mac"];
    await connected();
    await unfold("提示词");
    expect(row("rules").textContent).toContain("2 处一样，合成一份");
    expect(all()).toContain("历史里仍然有明文");
    expect(all()).toContain("账号、对话记录和 agent 自己的记忆，从来不读");
    expect(row("odd").textContent).toContain("是别人写的，还认不出从哪来");
    expect(box(/^odd/).disabled).toBe(true);
    await menu("rules", "改名字、给谁用");
    expect(screen.getByLabelText("rules 的来源").textContent).toContain(
      "~/copy",
    );
    // 带密钥的连接先勾上，密钥默认加密。
    await radio("密钥怎么处理", "不要");
    await change("rules 的名字", "Rules!");
    expect(row("rules").textContent).toContain("只能用小写字母");
    await says("有 1 个名字要改");
    expect(off("收进来")).toBe(true);
    await change("rules 的名字", "house-rules");
    await take();
    expect((await committed()).choices).toEqual({
      "key-rules": { id: "house-rules", set: "common" },
      "key-gallery": {
        ...{ id: "gallery", set: "common" },
        secrets: { "import-1": "discard" },
      },
    });
  });

  /** 几份 Claude Code 配置，各有一份同名、内容不一样的提示词。 */
  function rivals(...folders: string[]) {
    world.agents = folders.map((folder) => ({
      ...{ agent: "claude-code", home: `${HOME}/${folder}`, read_only: false },
    }));
    world.items = folders.map((folder) => ({
      ...item("house", {
        column: {
          column: "attention",
          reason: "同名但内容不同，请分别选择 ID",
        },
      }),
      key: `key-${folder}`,
      sources: [
        {
          ...item("house").sources[0],
          source: { path: `${HOME}/${folder}/CLAUDE.md` },
        },
      ],
    }));
  }
  const personas = (params: Json) =>
    (params.sources as Json[]).map((s) => s.persona);

  test("同名的并成一组：一下都收，各叫各的名字，只给原来那份配置", async () => {
    rivals(".claude", ".claude-personal");
    await connected();
    const group = await screen.findByRole(
      "listitem",
      { name: "house 有 2 份" },
      LATE,
    );
    expect(group.textContent).toContain("house 有 2 份，内容不一样");
    expect(group.textContent).toContain("~/.claude/CLAUDE.md");
    expect(group.textContent).toContain("~/.claude-personal/CLAUDE.md");
    expect(all()).toContain("1 组同名的还没定");
    await click("house 都收，分开起名");
    const mine = row("~/.claude-personal/CLAUDE.md");
    await waitFor(
      () =>
        expect(mine.textContent).toContain(
          "存成 house-personal · 给 Claude Code，只在个人用",
        ),
      LATE,
    );
    await waitFor(() => expect(off("收进来")).toBe(false), LATE);
    expect(mine.textContent).not.toContain("也会装到");
    expect(all()).toContain("~/.claude 是工作，~/.claude-personal 是个人");
    // 名字还能再改。
    await menu("~/.claude/CLAUDE.md", "改名字、给谁用");
    await change("~/.claude/CLAUDE.md 的名字", "house-personal");
    await says("和另一项重名了");
    await change("~/.claude/CLAUDE.md 的名字", "house-office");
    await take();
    const params = await committed();
    expect(personas(params)).toEqual(["work", "personal"]);
    expect(params.choices).toEqual({
      "key-.claude": {
        ...{ id: "house-office", set: "work", only: ["claude-code"] },
      },
      "key-.claude-personal": {
        ...{ id: "house-personal", set: "personal", only: ["claude-code"] },
      },
    });
  });

  test("只收一份时别的不收；会多装到哪份说出来", async () => {
    rivals(".claude", ".claude-personal");
    await connected();
    const mine = await screen.findByRole(
      "listitem",
      { name: "~/.claude/CLAUDE.md" },
      LATE,
    );
    await act(
      async () =>
        void fireEvent.click(
          within(mine).getByRole("button", { name: "只收这一份" }),
        ),
    );
    await says("只收一份，另外 1 份不收");
    expect(all()).not.toContain("还没定");
    expect(mine.textContent).toContain("也会装到 ~/.claude-personal");
    await take();
    const params = await committed();
    expect(params.choices).toEqual({
      "key-.claude": { id: "house", set: "common" },
    });
  });

  test("超过三份先收起来；库里有的名字避开，核心不让用的说是哪一个", async () => {
    rivals(".claude", ".claude-a", ".claude-b", ".claude-c");
    world.held = { entries: [{ kind: "note", id: "house-a" }], preview: {} };
    await connected();
    await screen.findByRole("listitem", { name: "house 有 4 份" }, LATE);
    expect(all()).not.toContain("~/.claude-b/CLAUDE.md");
    const real = service["import.batch_preview"];
    service["import.batch_preview"] = (params) =>
      Object.values((params.choices ?? {}) as Record<string, Json>).some(
        (c) => c.id === "house-b",
      )
        ? no("invalid_params")
        : real(params);
    try {
      await click("house 都收，分开起名");
      await says("存成 house-main");
      expect(row("~/.claude-a/CLAUDE.md").textContent).toContain(
        "存成 house-a-claude-code",
      );
      await says("这个名字不能用，多半是以前从库里删掉过同名的");
      expect(row("~/.claude-b/CLAUDE.md").textContent).toContain("不能用");
      expect(off("收进来")).toBe(true);
      await change("~/.claude-b/CLAUDE.md 的名字", "house-b-new");
      await waitFor(() => expect(off("收进来")).toBe(false), LATE);
    } finally {
      service["import.batch_preview"] = real;
    }
  });

  test("跳过的说原因，库里已有的不混在里面", async () => {
    await connected();
    await says("跳过了 1 处，看原因");
    expect(
      screen.getByText("跳过了 1 处，看原因").closest("details")!.textContent,
    ).toContain("~/.claude/history.jsonl");
  });

  test("换过去会用不了的不自己勾，说为什么，要收也能收", async () => {
    const why = "第 1 个参数 ./press.js 指到知识库里，那里没有这个文件";
    world.recipients = ["studio-mac"];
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
    await unfold("MCP 连接");
    expect(box(/^press/).checked).toBe(false);
    const said = row("press").textContent!;
    expect(said).toContain("换过去以后会用不了：第 1 个参数 ./press.js");
    expect(said.split("./press.js")).toHaveLength(2);
    expect(said).toContain("另一句");
    await tick(/^press/);
    await take();
    expect(Object.keys((await committed()).choices as Json)).toContain(
      "key-press",
    );
  });

  test("说明缺引号的技能等人勾，勾了才加", async () => {
    const quote = {
      line: 3,
      before: "description: Use when: folding",
      after: 'description: "Use when: folding"',
    };
    world.items = [
      item("rules"),
      item("fold", {
        ...{ kind: "skill", unreadable: "SKILL.md 第 3 行读不了", quote },
      }),
      item("kite", {
        kind: "skill",
        column: { column: "attention", reason: "SKILL.md 的开头读不了" },
        unreadable: "SKILL.md 的开头缺少说明（description）",
        selectable: false,
      }),
    ];
    await connected();
    await unfold("技能");
    expect(row("fold").textContent).toContain("SKILL.md 第 3 行读不了");
    expect(row("kite").textContent).toContain("缺少说明（description）");
    expect(row("fold").textContent).toContain("agent 里的原文件不动");
    const lines = screen.getByRole("group", { name: "fold 改前改后" });
    expect(lines.textContent).toContain(quote.before);
    expect(lines.textContent).toContain(quote.after);
    expect(screen.queryByLabelText(/给 kite 的说明/)).toBeNull();
    await tick(/^给 fold 的说明加上引号再收/);
    await take();
    expect((await committed()).choices).toEqual({
      "key-rules": { id: "rules", set: "common" },
      "key-fold": { id: "fold", set: "common", quote_description: true },
    });
  });

  test("每条给谁可以改，装不到哪儿会说，和现在用的对不上要先定", async () => {
    const one = {
      suggestion: { set: "common", only: ["codex"], basis: "one_agent" },
    };
    const codex = item("x").sources.map((s) => ({ ...s, agent: "codex" }));
    world.items = [
      item("rules", { sources: [...item("rules").sources, ...codex] }),
      item("press", { ...one, sources: codex }),
      item("clock", { ...one, sources: codex }),
      item("desk", {
        column: { column: "persona", set: "work" },
        suggestion: { set: "work", only: [], basis: "persona" },
      }),
    ];
    world.bound = "work";
    await connected();
    await unfold("提示词");
    expect(row("press").textContent).toContain("给 Codex");
    expect(row("desk").textContent).toContain("只在工作用");
    await waitFor(
      () => expect(row("desk").textContent).toContain("这台电脑上哪儿都装不到"),
      LATE,
    );
    for (const id of ["press", "clock", "rules"])
      await menu(id, "改名字、给谁用");
    expect(row("press").textContent).toContain("建议只给 Codex");
    const agents = (id: string) =>
      within(screen.getByRole("group", { name: `${id} 给哪些 agent` }));
    await act(
      async () =>
        void fireEvent.click(
          agents("press").getByRole("checkbox", { name: /所有 agent/ }),
        ),
    );
    // 最后一家去不掉：一家都不写就等于所有。
    expect(
      agents("clock").getByRole<HTMLInputElement>("checkbox", { name: "Codex" })
        .disabled,
    ).toBe(true);
    await act(
      async () =>
        void fireEvent.click(
          agents("clock").getByRole("checkbox", { name: "Claude Code" }),
        ),
    );
    await waitFor(
      () =>
        expect(row("rules").textContent).toContain("会装到Claude Code、Codex"),
      LATE,
    );

    await change("Codex ~/.codex 平时用来", "personal");
    await says("现在用的那一套里，它是「工作」，这次选的是「个人」");
    expect(off("收进来")).toBe(true);
    await click("~/.codex 照现在的来");
    await take();
    const { choices, sources } = await committed();
    expect(choices).toEqual({
      "key-rules": { id: "rules", set: "common" },
      "key-press": { id: "press", set: "common" },
      "key-clock": {
        ...{ id: "clock", set: "common", only: ["codex", "claude-code"] },
      },
      "key-desk": { id: "desk", set: "work" },
    });
    expect((sources as Json[])[1].persona).toBe("work");
  });

  test("可能没在用的配置列出原因，勾了才读", async () => {
    const claude = (name: string, aside?: string) => ({
      ...{ agent: "claude-code", home: `${HOME}/${name}`, read_only: false },
      ...(aside && { aside }),
    });
    const table: [string, string | undefined, string][] = [
      [".claude", undefined, ""],
      [".claude-personal copy", "backup", "名字像备份或副本，先没勾"],
      [".claude-20261223", "dated", "名字带日期，像备份，先没勾"],
      [".claude-mem", "other_tool", "名字像别的工具的文件夹，先没勾"],
      [".claude-quiet", "unclear", "看不出是不是在用，先没勾"],
    ];
    world.agents = table.map(([name, aside]) => claude(name, aside));
    await connected();
    for (const [name, aside, why] of table) {
      const line = screen.getByRole("group", {
        name: `Claude Code ~/${name}`,
      });
      const own = within(line).getByRole<HTMLInputElement>("checkbox");
      expect([own.checked, own.disabled]).toEqual([!aside, false]);
      if (why) expect(line.textContent).toContain(why);
      else expect(line.textContent).not.toContain("先没勾");
    }
    await waitFor(() => expect(roots()).toEqual([`${HOME}/.claude`]));
    await tick("收进 Claude Code ~/.claude-quiet");
    await waitFor(
      () => expect(roots()).toContain(`${HOME}/.claude-quiet`),
      LATE,
    );
  });

  test("共用技能文件夹的说清楚；读不了的那份不能勾，别的照常", async () => {
    const claude = (name: string, more: Json = {}) => ({
      ...{ agent: "claude-code", home: `${HOME}/${name}`, read_only: false },
      ...more,
    });
    const [own, personal] = [`${HOME}/.claude`, `${HOME}/.claude-personal`];
    world.agents = [
      claude(".claude", { skills_with: [personal] }),
      claude(".claude-personal", { skills_home: own, skills_with: [own] }),
      claude(".claude-odd", {
        refused: { path: "~/.claude-odd/skills", reason: "它指向的目录不存在" },
      }),
      claude(".claude-old", { read_only: true, version: "0.1" }),
      ...AGENTS.slice(1),
    ];
    await connected();
    const line = (name: string) =>
      screen.getByRole("group", { name: `Claude Code ~/${name}` });
    expect(line(".claude").textContent).toContain(
      "和 ~/.claude-personal 共用技能文件夹：给其中一份的技能，另一份也会读到",
    );
    const alone = "只勾这一份时先不写进 agent";
    expect(line(".claude-personal").textContent).not.toContain(alone);
    await tick("收进 Claude Code ~/.claude");
    expect(line(".claude-personal").textContent).toContain(alone);
    expect(line(".claude").textContent).not.toContain(alone);
    expect(box("收进 Claude Code ~/.claude-odd").disabled).toBe(true);
    expect(line(".claude-odd").textContent).toContain("它指向的目录不存在");
    expect(line(".claude-old").textContent).toContain(
      "这个版本只能收进来，不能写",
    );
  });

  test("读的时候被拒的一份不挡别的，回答还对得上各自那一行", async () => {
    const root = `${HOME}/.claude`;
    world.refuses = {
      [root]: { path: "~/.claude/skills", reason: "它指向的不是目录" },
    };
    await connected();
    await says("这份收不了，其他的照常");
    const claude = screen.getByRole("group", { name: "Claude Code ~/.claude" });
    expect(claude.textContent).toContain("它指向的不是目录");
    expect(claude.querySelector("select")).toBeNull();
    await change("Codex ~/.codex 平时用来", "personal");
    await waitFor(
      () =>
        expect(lastAsked().sources).toEqual([
          { agent: "claude-code", root },
          { agent: "codex", root: `${HOME}/.codex`, persona: "personal" },
        ]),
      LATE,
    );
  });

  test("别人写的技能点了才读来源，缺什么说什么，能跟指定的分支", async () => {
    const path = `${HOME}/hub/.skills-vendor/kit/fold`;
    const manifest = `${HOME}/hub/skills.external.json`;
    const [place] = item("fold").sources;
    world.items = [
      item("rules"),
      item("fold", {
        ...{ kind: "skill", column: { column: "local" }, selectable: false },
        ...{ encryption_prompt: null, external: { path, manifest } },
        // 同一家的两份配置链到同一个文件夹，只问一次。
        sources: [place, { ...place, profile: "work" }],
      }),
    ];
    world.vendor = (grant) =>
      grant.repo
        ? {
            view: {
              ...{ repo: grant.repo, listed_branch: "next" },
              ...{ missing: [], problem: null },
            },
          }
        : { view: { repo: null, missing: ["repo"], problem: null } };
    await connected();
    await unfold("技能");
    expect(lastAsked().vendors).toEqual([]);
    await click("读 fold 的来源");
    const sources = [{ agent: "claude-code", path }];
    await waitFor(
      () =>
        expect(lastAsked().vendors).toEqual([
          { id: "fold", sources, manifest },
        ]),
      LATE,
    );
    await says("没有写来源，或者写的地址不能用");
    await change("fold 的来源清单", "hub/list.json");
    expect(all()).toContain("请写完整路径");
    await change("fold 的来源清单", "");
    const repo = "https://source.invalid/kit.git";
    await change("fold 的来源地址", repo);
    await click("读 fold 的来源");
    await waitFor(() => expect(row("fold").textContent).toContain(repo), LATE);
    expect(row("fold").textContent).toContain("许可不明");
    await click("以后跟「next」分支");
    await says("跟来源的「next」分支");
    expect(all()).toContain("先把所有电脑上的 Continuo 都升级");
    await click("以后跟默认分支");
    await says("跟来源的默认分支");
    await click("以后跟「next」分支");
    await says("跟来源的「next」分支");
    expect(box(/^fold/).checked).toBe(false);
    await tick(/^fold/);
    await menu("fold", "改名字、给谁用");
    expect(
      screen.getByLabelText<HTMLInputElement>("fold 的名字").disabled,
    ).toBe(true);
    await take();
    expect((await committed()).vendors).toEqual([
      { id: "fold", sources, repo, branch: "next" },
    ]);
  });

  test("看不了的位置说出来，别处的照常列出", async () => {
    world.unseen = [
      {
        ...{ agent: "hermes", path: "~/.hermes" },
        reason: "没有权限读这个目录；改回权限就能继续",
      },
    ];
    await connected();
    expect(all()).toContain("这些位置这次没能看，别的照常列出");
    expect(all()).toContain("~/.hermes 没有权限读这个目录");
    expect(all()).toContain("找到 2 份配置");
  });

  test("没看成和没有是两回事：没看成只能重试，没有才说没有", async () => {
    next("api_call local.scan", no("busy"));
    Object.assign(world, { library: true, approved: true, pushed: true });
    open("import");
    await at("没有看成这台电脑上的 agent");
    expect(all()).not.toContain("没有找到");
    expect(buttons("先不收，进去看看")).toHaveLength(0);
    world.agents = [];
    await click("重试");
    await at("这台电脑上没有找到 agent");
    expect(off("先不收，进去看看")).toBe(false);
  });

  test("里面的内容没读出来：配置照常列着，收不了，重试就好", async () => {
    next("api_call import.batch_preview", no("io_error"));
    await connected();
    await says("内容没有读出来，先别往下走");
    expect(off("收进来")).toBe(true);
    await click("重试");
    await says("收进来的内容");
    await waitFor(() => expect(off("收进来")).toBe(false), LATE);
  });
});

describe("密钥", () => {
  const FIELDS = [
    connection("kept-hdr", [unsure("import-hdr", "/http_headers/X-Other")]),
    connection("kept-env", [unsure("import-env", "/env/CUSTOM_VAR")]),
  ];
  test("认不出的在最上面当场问，答完才能收；说成不是的，写明会原样进仓库", async () => {
    world.recipients = ["studio-mac"];
    world.items = FIELDS;
    await connected();
    const asked = await region("要你先说一下的");
    expect(asked.textContent).toContain("有 2 处认不出是不是密钥");
    const hdr = within(asked).getByRole("listitem", { name: "kept-hdr" });
    expect(hdr.textContent).toContain("请求头 X-Other");
    expect(hdr.textContent).toContain("~/.claude/kept-hdr");
    expect(asked.textContent).toContain("它会原样写进仓库");
    // 排在这一步的最前面，两个答案都不替人选。
    expect(
      asked.compareDocumentPosition(await region("这台电脑上的配置")),
    ).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    expect(
      within(asked)
        .getAllByRole("radio")
        .some((r) => r.getAttribute("aria-checked") === "true"),
    ).toBe(false);
    expect(off("收进来")).toBe(true);
    await radio(/^kept-hdr/, "不是");
    expect(off("收进来")).toBe(true);
    expect(all()).toContain("有 1 处认不出是不是密钥");
    await radio(/^kept-env/, "是密钥");
    expect(asked.textContent).toContain("1 处当成密钥，加密收");
    const plain = screen.getByRole("group", { name: "会原样写进仓库的" });
    expect(plain.textContent).toContain("kept-hdr 的请求头 X-Other");
    expect(plain.textContent).not.toContain("kept-env");
    await take();
    expect((await committed()).choices).toEqual({
      "key-kept-hdr": {
        ...{ id: "kept-hdr", set: "common" },
        secrets: { "import-hdr": "plain" },
      },
      "key-kept-env": {
        ...{ id: "kept-env", set: "common" },
        secrets: { "import-env": "encrypted" },
      },
    });
  });

  test("一次把能加密的都当密钥；再收一批时也一样", async () => {
    Object.assign(world, { ...USED, recipients: ["studio-mac"] });
    world.items = FIELDS;
    open("import_more");
    await region("要你先说一下的");
    await click("能加密的 2 处都当密钥");
    await take();
    const { choices } = await committed();
    expect(
      Object.values(choices as Record<string, Json>).map((c) => c.secrets),
    ).toEqual([{ "import-hdr": "encrypted" }, { "import-env": "encrypted" }]);
  });

  test("启动命令里的字没法加密：只能说不是，或者这条不收", async () => {
    world.recipients = ["studio-mac"];
    world.items = ["paper", "ink"].map((id) =>
      connection(id, [
        { key: "known", field: "/env/TOKEN", options: ["encrypted"] },
        unsure("chosen", "/env/SITE", ["encrypted", "plain"]),
        unsure("arg", "第 1 个参数", ["plain"]),
        unsure("last", "第 3 个参数", ["plain"]),
      ]),
    );
    await connected();
    await region("要你先说一下的");
    const arg = screen.getByRole("radiogroup", {
      name: /^paper 的args 里第 1、3 个参数/,
    });
    expect(within(arg).getAllByRole("radio")).toHaveLength(1);
    // 一条连接一组：办法全页只说一次，两个按钮每组一个。
    expect(all().split("没法加密")).toHaveLength(2);
    expect(all()).toContain("原文可能是密钥，所以不显示");
    expect(buttons(/^paper .*都不是密钥$/)).toHaveLength(1);
    expect(buttons("paper 这条不收")).toHaveLength(1);
    // 答过的不改，只补没答的，也只管这一条连接。
    await radio(/^paper 的环境变量 SITE/, "是密钥");
    await radio(/^paper 的args 里第 1、3 个参数/, "不是密钥");
    expect(all()).toContain("有 2 处认不出是不是密钥");
    await click("ink 剩下的都不是密钥");
    expect(all()).toContain("认不出的都说好了");
    await click("ink 这条不收");
    await take();
    expect((await committed()).choices).toEqual({
      "key-paper": {
        ...{ id: "paper", set: "common" },
        secrets: {
          known: "encrypted",
          chosen: "encrypted",
          arg: "plain",
          last: "plain",
        },
      },
    });
  });

  test("要加密的先连仓库，再设口令，口令不经过页面", async () => {
    await alone();
    await unfold("提示词");
    await menu("style", "整份加密");
    expect(row("style").textContent).toContain("首次发布只提交密文");
    const need = await region("没连私有仓库");
    expect(need.textContent).toContain("要整份加密");
    expect(off("收进来")).toBe(true);
    await change("私有仓库", REMOTE);
    await click("连上仓库");
    await confirm();

    const first = await region("先设恢复口令");
    expect(first.textContent).toContain("只显示一次，抄下来再输一遍");
    expect(first.textContent).toContain("口令在那里输入，不经过这个页面");
    expect(first.textContent).toContain("style");
    expect(off("收进来")).toBe(true);
    next(
      "api_confirm recovery.create",
      no("confirmation_declined", { reason: "input_cancelled" }),
    );
    await click("设口令…");
    await confirm();
    await says(/没有输入完/);
    await click("关闭");
    await says("还没有恢复口令，内容也还没有收进来");
    await click("设口令…");
    await confirm();
    await says("恢复口令设好了");
    await take();
    await at("让 agent 换用这一份");
    expect(
      (changes("import.batch_commit")[0].params.choices as Json)["key-style"],
    ).toEqual({ id: "style", set: "common", encrypt: true });
  });

  test("没有仓库时：不要密钥，或者这次不收，其余照收", async () => {
    world.items = [
      item("rules"),
      connection("gallery", [secret("import-1")]),
      connection("clock", [secret("import-2")]),
      item("diary"),
    ];
    await alone();
    await unfold("提示词");
    await menu("diary", "整份加密");
    await change("clock 的密钥 /headers/Authorization", "local_only");
    const group = async (name: string) => (await region(name)).textContent;
    expect(await group("密钥要加密后同步")).toContain("gallery");
    expect(await group("密钥只留这台电脑")).toContain("clock");
    expect(await group("要整份加密")).toContain("diary");
    expect(off("收进来")).toBe(true);
    await click("收 gallery，不要密钥");
    await click("这次不收 clock");
    await click("这次不收 diary");
    await take();
    expect((await committed()).choices).toEqual({
      "key-rules": { id: "rules", set: "common" },
      "key-gallery": {
        ...{ id: "gallery", set: "common" },
        secrets: { "import-1": "discard" },
      },
    });
    expect(changes("repo.remote")).toHaveLength(0);
  });
});

describe("没收成", () => {
  test("没有仓库被挡住：说差什么", async () => {
    await alone();
    next("api_call import.batch_commit", no("blocked"));
    await click("收进来");
    await says("刚才因为还没有私有仓库，被挡住了");
    expect(all()).toContain("这些内容还没有收进来");
    expect(world.imported).toEqual([]);
  });

  test("没确认、内容变了：都没收，清单重新读过才能再点", async () => {
    await connected();
    await click("收进来");
    await click("取消");
    await says("没有确认，这一步还没做");
    expect(all()).toContain("这些内容还没有收进来");
    const reads = () =>
      sent.filter((s) => s.method === "import.batch_preview").length;
    await click("收进来");
    next("api_confirm import.batch_commit", no("confirmation_stale"));
    await confirm();
    const before = reads();
    await click("重新预览");
    await says("内容变了，请重新看一遍");
    await waitFor(() => expect(reads()).toBeGreaterThan(before), LATE);
    expect(world.imported).toEqual([]);
    await take();
    await at("让 agent 换用这一份");
  });

  test("没等到回答不当成失败，看过库再说，不收两遍", async () => {
    await connected();
    await click("收进来");
    invoke.mockImplementationOnce(async () => {
      world.imported = ["key-rules", "key-style"];
      world.commit++;
      throw new Error("gone");
    });
    await confirm();
    await says("结果未知");
    await says("刚才勾的都已经在库里");
    expect(buttons("收进来")).toHaveLength(0);
    await click("下一步");
    await at("这台电脑用哪一套");
  });

  describe.each([
    ["git_failed", "还不能确定有没有推上去，下次同步会核对"],
    ["cancelled", "已取消；还不能确定有没有推上去，下次同步会核对"],
  ])("推上去没有回答（%s），不说成没做", (code, words) => {
    const unanswered = () => no(code, { publication: "unknown" });
    const NOT_DONE = /还没有推到|没有提交改动|还没有收进来|没有恢复口令/;
    const read = async () => {
      await says(words);
      await waitFor(() => expect(all()).not.toContain("正在重新读取"), LATE);
      expect(all()).not.toMatch(NOT_DONE);
    };
    test("第一次推", async () => {
      Object.assign(world, {
        ...{ library: true, approved: true },
        facts: { remote_configured: true, remote_url: REMOTE },
      });
      open("import");
      next("api_call sync.run", unanswered());
      await click("推上去");
      await read();
      expect(all()).toContain("有没有到仓库还不知道");
      await click("推上去");
      await at(/^找到/);
    });
    test("收进来的一批，进没进库都有", async () => {
      await connected();
      next("api_confirm import.batch_commit", unanswered());
      await take();
      await read();
      expect(all()).toContain("还看不出这一批有没有进库");
      await waitFor(() => expect(off("收进来")).toBe(false), LATE);
      invoke.mockImplementationOnce(async () => {
        world.imported = ["key-rules"];
        world.commit++;
        return unanswered();
      });
      await click("收进来");
      await read();
      await says("很可能收成功了");
    });
    test("恢复口令", async () => {
      await connected();
      await unfold("提示词");
      await menu("style", "整份加密");
      await region("先设恢复口令");
      next("api_call recovery.create", unanswered());
      await click("设口令…");
      await read();
      expect(all()).toContain("还看不出恢复口令有没有建好");
    });
  });

  test("已经进库、只是没收好尾：绝不再收一次", async () => {
    await connected();
    await click("收进来");
    world.layouts = true;
    world.commit++;
    next(
      "api_confirm import.batch_commit",
      no("io_error", { published: true }),
    );
    await confirm();
    await at("这台电脑用哪一套");
    expect(all()).toContain("不要再收一次");
    await click("同步");
    await waitFor(() => expect(world.checkout).toBe(world.commit), LATE);
    await click("用这一套，看要写什么");
    await confirm();
    await at("让 agent 换用这一份");
  });
});

describe("换过去", () => {
  test("不能换时说每一处原因，好了能重看，也可以先不换", async () => {
    Object.assign(world, { ...USED, ready: false, takenBack: true });
    left("import");
    render(<App />);
    await at("让 agent 换用这一份");
    await says("目录与文件互换");
    await says("还不能换，先解决这 1 处");
    expect(buttons("换过去")).toHaveLength(0);
    world.ready = true;
    await click("处理好了，重新核对");
    await waitFor(() => expect(off("换过去")).toBe(false), LATE);
    next(
      "api_confirm local.takeover",
      no("confirmation_declined", { assurance: "owner", reason: "failed" }),
    );
    await click("换过去");
    await confirm();
    await click("关闭");
    await says("没有确认，这一步还没做");
    await click("先不换");
    await at("先没换");
    expect(world.taken).toBe(false);
  });

  /** 换一种计划，用完还原。 */
  const planned = async (
    plan: (params: Json, usual: Json) => Json,
    run: () => Promise<void>,
  ) => {
    Object.assign(world, USED);
    left("import");
    const usual = service["local.takeover_preview"];
    service["local.takeover_preview"] = (params) =>
      ok(plan(params, usual({}).data as Json));
    try {
      render(<App />);
      await at("让 agent 换用这一份");
      await run();
    } finally {
      service["local.takeover_preview"] = usual;
    }
  };
  test("旧链接要逐个定，定好的一起带去", async () => {
    const path = `${HOME}/.claude/skills/fold`;
    await planned(
      (params, usual) => {
        const chosen = !!params.replace_links;
        return {
          ...{ ...usual, ready: chosen, kept_links: [] },
          blockers: chosen
            ? []
            : [
                {
                  kind: "unverified_link",
                  path,
                  link: "/old/fold",
                  detail: "",
                },
              ],
          replaced_links: chosen
            ? [{ path, original_target: "/old/fold" }]
            : [],
        };
      },
      async () => {
        await says("有 1 个旧链接要你决定");
        expect(buttons("换过去")).toHaveLength(0);
        await tick("fold");
        await click("换过去");
        await confirm();
        await at("换好了");
        expect(changes("local.takeover")[0].params).toEqual({
          replace_links: [path],
          plan: digest(30),
        });
      },
    );
  });
  test("一家用不了，这次可以先跳过它，也能改回来", async () => {
    await planned(
      ({ skip }, usual) => ({
        ...usual,
        ready: !!skip,
        blockers: skip
          ? []
          : [{ kind: "blocked_plan", detail: "x", may_skip: "codex" }],
        skipped: skip
          ? [
              {
                ...{ agent: "codex", targets: ["codex"] },
                ...{ detail: "这次先不换它", chosen: true },
              },
            ]
          : [],
      }),
      async () => {
        await click("这次先跳过 Codex");
        await waitFor(() => expect(off("换过去")).toBe(false), LATE);
        await click("不跳过 Codex");
        await click("这次先跳过 Codex");
        await click("换过去");
        await confirm();
        await at("换好了");
        expect(changes("local.takeover")[0].params).toEqual({
          skip: ["codex"],
          plan: digest(30),
        });
      },
    );
  });
  test("库和仓库里的不一样时，说不准哪些在等允许，不当成没有", async () => {
    const finish = async () => {
      await click("换过去");
      await confirm();
      await at("换好了");
    };
    await planned(
      (_, usual) => usual,
      async () => {
        world.unsynced = true;
        await finish();
        await says("这台电脑上有改动还没同步");
        expect(buttons(/条连接要用密钥/)).toHaveLength(0);
        await click("先同步");
        await waitFor(
          () => expect(buttons(/^1 条连接要用密钥/)).toHaveLength(1),
          LATE,
        );
        expect(all()).not.toContain("这台电脑上有改动还没同步");
      },
    );
    cleanup();
    Object.assign(world, { taken: false });
    await planned(
      (_, usual) => usual,
      async () => {
        world.back = { items: ["codex:mcp:crane"], next: "新代码在等你决定" };
        await finish();
        await says("新代码在等你决定");
        expect(buttons("先同步")).toHaveLength(0);
        expect(buttons("去「等你处理」")).toHaveLength(1);
      },
    );
  });
  test("旧的脚本、重复的原文、会改的链接、要留意的影响都说到", async () => {
    await planned(
      (_, usual) => ({
        ...usual,
        backup_root: `${HOME}/.config/continuo/backup`,
        legacy_entries: [
          {
            ...{ id: "a", name: "dotsync", kind: "job", state: "active" },
            ...{ disabled_by_continuo: true, note: "" },
            stop_instructions: "不要再运行 dotsync。",
          },
        ],
        links: [
          {
            path: `${HOME}/.claude/skills/fold`,
            original_target: "/old/fold",
            new_target: "/new/fold",
          },
        ],
        resources: [
          {
            ...(usual.resources as Json[])[0],
            imported_duplicates_removed: 2,
            imported_duplicates: [{ note: "rules", text: "先说。", places: 2 }],
          },
        ],
        effects: [
          { kind: "deletion", path: `${HOME}/a`, detail: "换掉整个目录" },
          { kind: "deletion", path: `${HOME}/b`, detail: "换掉整个目录" },
        ],
      }),
      async () => {
        const more = (await region("另外")).textContent;
        expect(more).toContain("~/.config/continuo/backup");
        expect(more).toContain("dotsync 换的时候会暂停");
        expect(more).toContain("不要再运行 dotsync");
        const what = (await region("会换这些")).textContent;
        expect(what).toContain("会删掉 2 处重复的原文");
        expect(what).toContain("先说。");
        expect(what).toContain("1 个链接会改指向");
        // 同一件事说一次，后面跟着是哪几处。
        const watch = (await region("要留意的")).textContent!;
        expect(watch.split("换掉整个目录")).toHaveLength(2);
        expect(watch).toContain("~/a~/b");
      },
    );
  });
});

describe("从私有仓库恢复", () => {
  async function joined() {
    open("restore");
    await at("从哪个仓库取回来");
    await change("仓库地址", REMOTE);
    await change("这台电脑叫", "new-mac");
    await click("取回来");
  }
  test("取回来、先跳过密钥、选一套、写进去，说清楚哪些连接用不了", async () => {
    world.recipients = ["old-mac"];
    render(<App />);
    await click(/^从私有仓库恢复/);
    await at("从哪个仓库取回来");
    await change("仓库地址", "https://me:token@github.com/me/home");
    expect(all()).toContain("不要带用户名、密码或令牌");
    await change("仓库地址", REMOTE);
    await change("这台电脑叫", "new-mac");
    await click("取回来");
    // 同一个操作的第二次确认也照样问。
    next(
      "api_confirm repo.join",
      no("needs_local_confirmation", {
        ...{ method: "repo.join", binding: digest(6) },
        ...{ summary: ["second"], effects: [] },
      }),
    );
    await confirm();
    expect(screen.getByRole("dialog").textContent).toContain("second");
    await confirm();

    await at("打开密钥");
    await says("old-mac");
    await radio("怎么打开密钥", /^先跳过/);
    await click("先跳过");
    await at("写进这台电脑");
    await click("用这一套，看要写什么");
    await confirm();
    expect(changes("layout.select")[0].params).toEqual({
      layout: "default",
      plan: digest(7),
    });
    expect((await region("会先断开的连接")).textContent).toContain(
      "这台电脑还打不开",
    );
    await click("写进去");
    await confirm();
    await at("都写好了");
    const list = (await region("暂时不能用的连接")).textContent;
    expect(list).toContain("gallery Claude Code");
    expect(buttons(/条连接要用密钥/)).toHaveLength(0);

    // 以后再打开密钥：同步一次，就能去允许。
    await click("现在打开密钥");
    await at("打开密钥");
    world.recipients = ["old-mac", "new-mac"];
    world.commit++;
    next("api_confirm recovery.create", ok({}));
    await click("输入口令");
    await confirm();
    await click("同步");
    await at("都写好了");
    await click(/^1 条连接要用密钥/);
  });

  test("也可以一份一份写，没写的说还差什么", async () => {
    Object.assign(world, USED);
    left("restore");
    render(<App />);
    await at("写进这台电脑");
    const one = within(
      await screen.findByLabelText("Claude Code", {
        selector: "li.one",
      }),
    );
    await waitFor(() => expect(one.getByText("新建")).toBeTruthy(), LATE);
    expect(one.getByText(/原文仍在/).textContent).not.toContain("original:");
    await click("写 Claude Code 的 1 个文件");
    await confirm();
    await one.findByText("已经写好", {}, LATE);
    expect(changes("local.apply")[0].params).toEqual({
      target: "claude-code",
      plan: digest(20),
    });
    await click("写好了，下一步");
    await at("内容取回来了");
    const rest = (await region("还没写进去的")).textContent;
    expect(rest).toContain("Codex");
    expect(rest).not.toContain("Claude Code");
    await click(/^1 条连接要用密钥/);
  });

  test("请另一台电脑同意：对得上码，那边同意以后同步就开", async () => {
    world.recipients = ["old-mac"];
    Object.assign(world, { ...USED, selected: false, thisDevice: "new-mac" });
    service["device.setup"] = () => ok({});
    service["device.request"] = () => ok({ pairing_code: "AB12-CD34" });
    left("restore");
    render(<App />);
    await says("输入恢复口令");
    await act(
      async () =>
        void fireEvent.click(
          screen.getByRole("radio", { name: /^在另一台电脑上同意/ }),
        ),
    );
    expect(all()).toContain("打开 old-mac 上的「待处理」");
    await click("发出申请");
    await says("AB12-CD34");
    // 那边还没同意：看过了也还在这一步。
    await click("那边同意了，检查一下");
    await at("打开密钥");
    world.recipients = ["old-mac", "new-mac"];
    await click("那边同意了，检查一下");
    await at("写进这台电脑");
  });

  test("缺的文件夹在写之前填，同步留下要自己做的也说到", async () => {
    Object.assign(world, {
      ...{ ...USED, lacking: true, commit: 2 },
      byHand: ["在 `~/.claude/old.md` 里删掉旧的那段"],
    });
    left("restore");
    render(<App />);
    await at("写进这台电脑");
    await click("同步");
    expect((await region("同步好了，还要你自己做")).textContent).toContain(
      "里删掉旧的那段",
    );
    await says("先填上 trip 才能写");
    const form = within(await region("这台电脑自己的文件夹"));
    const field = await form.findByLabelText(/^trip/);
    expect(form.queryByLabelText(/^code/)).toBeNull();
    await act(
      async () => void fireEvent.change(field, { target: { value: "~/away" } }),
    );
    await click("预览影响");
    await click("设成这些值");
    await confirm();
    expect(changes("layout.set_vars")[0].params).toEqual({
      vars: { trip: "~/away" },
      plan: digest(40),
    });
    await waitFor(
      () =>
        expect(
          screen.queryByRole("region", { name: "这台电脑自己的文件夹" }),
        ).toBeNull(),
      LATE,
    );
    await click("先不写");
    expect((await region("还要你自己做")).textContent).toContain("old.md");
  });

  test("两次确认之间停下，地址还在，换地址会被挡住也说到", async () => {
    await joined();
    await click("取消");
    await says("没有确认，这一步还没做");
    expect(all()).toContain("请用同一个仓库地址");
    reopen();
    await click(/^从私有仓库恢复/);
    expect(screen.getByLabelText<HTMLInputElement>("仓库地址").value).toBe(
      REMOTE,
    );
    next("api_call repo.join", no("git_failed"));
    await click("取回来");
    await says("Git 操作没有成功");
    expect(all()).toContain("还没有取回来");
  });

  test("没有加密内容的库不问密钥", async () => {
    Object.assign(world, { library: true, pushed: true, layouts: true });
    left("restore");
    render(<App />);
    await at("写进这台电脑");
    await says("用哪一套");
  });

  test("名单里认的是服务给的名字，不是填过的", async () => {
    Object.assign(world, { ...USED, selected: false, thisDevice: "new-mac" });
    world.recipients = ["old-mac", "new-mac"];
    left("restore", { device: "typo" });
    render(<App />);
    await at("写进这台电脑");
  });

  test("有改动在等决定的，带去决定；一时忙就等一下", async () => {
    Object.assign(world, USED);
    left("restore");
    next(
      "api_call local.plan",
      no("busy"),
      no("blocked", { items: ["claude-code:mcp:gallery"] }),
    );
    render(<App />);
    await at("写进这台电脑");
    await click("去同步页决定");
    await waitFor(() => expect(location.hash).not.toContain("start"), LATE);
  });
});

describe("以后再收一批", () => {
  /** 在用的库，里面的 press 和这台电脑上的不一样。 */
  async function inUse() {
    Object.assign(world, {
      ...USED,
      items: [
        item("press", { column: { column: "attention", reason: "同名" } }),
        item("crane"),
      ],
      held: {
        entries: [{ id: "press", kind: "note", title: "press", sets: [] }],
        preview: {
          existing: [
            {
              ...{ kind: "note", id: "rules", found_as: "old-rules" },
              ...{ sources: item("rules").sources, compared: "same" },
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
    open("import_more");
    await at("挑要加进来的");
    await region("收进来的内容");
  }
  test("已有的列出来不能再收；同名的并排看，要换个名字", async () => {
    await inUse();
    const held = (await region("库里已经有的")).textContent;
    expect(held).toContain("这台电脑上叫「old-rules」");
    expect(held).toContain("只给 Codex");
    expect(held).toContain("Claude Code 现在读不到库里这一份");
    const both = await region("press 的两份内容");
    expect(both.textContent).toMatch(/库里的Ink\..*这台电脑上的Fold\./);
    expect(box(/^press/).checked).toBe(false);
    await tick(/^press/);
    // 用原来的名字就是库里那一条：这里没有盖掉它的办法。
    await says("库里已经有这个名字");
    expect(off("收进来")).toBe(true);
    await change("press 的名字", "press-here");
    await take();
    await at("写进 agent");
    const params = await committed();
    expect(params.choices).toEqual({
      "key-crane": { id: "crane", set: "common" },
      "key-press": { id: "press-here", set: "common" },
    });
    expect(params).not.toHaveProperty("connect");

    // 先不写：还差什么、两条路、回得去。
    await click("先不写");
    await at("先没换");
    const rest = (await region("还没写进去的")).textContent;
    expect(rest).toContain("有 1 个文件等着写");
    expect(rest).toContain("会读到两遍");
    await click(/^回去看要换什么/);
    await click("换过去");
    await confirm();
    await at("换好了");
  });
  test("没有要加的，也能去看还差什么", async () => {
    await inUse();
    await tick(/^crane/);
    await click("这次不加，看还差什么");
    await at("写进 agent");
    await click("先不写");
    await region("还没写进去的");
    expect(sent.some((s) => s.method === "import.batch_commit")).toBe(false);
  });
  test("换过一次的电脑，说清这是再换一次；没等到回答不说成没收", async () => {
    world.taken = true;
    await inUse();
    next(
      "api_confirm import.batch_commit",
      no("git_failed", { publication: "unknown" }),
    );
    await take();
    await says("还看不出这一批有没有进库");
    expect(all()).not.toContain("还没有收进来");
    await take();
    await at("写进 agent");
    await says("这台电脑以前换过一次");
    await click("换过去");
    await confirm();
    await at("换好了");
    expect(changes("local.takeover")).toHaveLength(1);
  });
  test("只接上新装的 agent，不收内容", async () => {
    Object.assign(world, { ...USED, items: [] });
    const usual = service["import.batch_preview"];
    service["import.batch_preview"] = (params) => {
      const { data } = usual(params) as { data: Json };
      return ok({
        ...data,
        sources: (data.sources as Json[]).map((s, i) => ({ ...s, bound: !i })),
        changes: params.connect ? [{ path: "layouts/default.toml" }] : [],
      });
    };
    try {
      open("import_more");
      await says("新的，会接上");
      await waitFor(() => expect(all()).toContain("已经在用"), LATE);
      await click("只接上，不收内容");
      await confirm();
      const params = await committed();
      expect(params).toMatchObject({ connect: true, choices: {} });
      await at("写进 agent");
    } finally {
      service["import.batch_preview"] = usual;
    }
  });
});
