// The App's side of 本机应用: states and answers that are hard to bring about for real. Only the
// Tauri bridge is replaced; answers have the shape core gives. The same steps run against the
// real service in `machine.test.tsx` (browser) and `machine.real.test.tsx` (App).
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  AgentRegistry,
  ConnectionProvider,
  LocalConfirmation,
  OPERATIONS,
  ShellContext,
  type SyncStatus,
  visible,
} from "../common";
import { MachinePage } from ".";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Params = Record<string, unknown>;
type Answer = { ok: boolean; data?: unknown; error?: unknown };
const ok = (data: unknown): Answer => ({ ok: true, data });
const no = (code: string, details: object = {}): Answer => ({
  ok: false,
  error: { code, message: "words of the service", details },
});
const BINDING = "ab12cd34" + "0".repeat(56);
const needs = (method: string, assurance = "presence") =>
  no("needs_local_confirmation", {
    method,
    binding: BINDING,
    code: "AB12-CD34",
    assurance,
    summary: ["what core computed"],
    effects: [],
  });

const HOME = "/Users/paper";
const region = (path: string, status: string, more: object = {}) => ({
  region: { target: "claude-code", path: `${HOME}/${path}`, locator: null },
  status,
  candidates: [{ id: "rules", kind: "note" }],
  other_targets: [],
  actions: [],
  ...more,
});
const landing = (id: string, status: object = { state: "ready" }) => ({
  id,
  agent: id,
  role: { kind: "whole" },
  status,
});
const file = (path: string, diff?: string, change = "modify") => ({
  path: `${HOME}/${path}`,
  change,
  diff,
});

let status: {
  targets: object[];
  unavailable: object[];
  held_back?: object;
  takeover?: object;
};
let landings: object[];
let answers: Record<string, (params: Params) => Answer>;
let confirmed: (method: string, params: Params) => Answer;
let sent: { command: string; method: string; params: Params }[];
const refresh = vi.fn();
const openPage = vi.fn();
const calls = (method: string, command = "api_call") =>
  sent.filter((s) => s.method === method && s.command === command);

beforeEach(() => {
  sent = [];
  refresh.mockReset();
  openPage.mockReset();
  landings = [landing("claude-code")];
  status = {
    targets: [
      {
        target: "claude-code",
        agent: "claude-code",
        regions: [region(".claude/CLAUDE.md", "clean")],
      },
    ],
    unavailable: [],
  };
  answers = {
    "local.scan": () => ok({ instances: [] }),
    "layout.list": () =>
      ok({
        layouts: [
          {
            id: "default",
            title: null,
            description: null,
            selected: true,
            targets: landings,
            needs: [],
            problem: null,
          },
        ],
      }),
    "local.status": () => ok(status),
    "local.plan": () => ok(plan([])),
    "local.receipts": () => ok({ receipts: [] }),
  };
  confirmed = () => no("internal_error");
  invoke.mockImplementation(
    async (
      command: string,
      { method, params }: { method: string; params: Params },
    ) => {
      sent.push({ command, method, params });
      const answer =
        command === "api_confirm"
          ? confirmed(method, params)
          : (answers[method]?.(params) ?? no("not_found"));
      return { api_version: "2", ...answer };
    },
  );
});
afterEach(cleanup);

const plan = (files: object[], more: object = {}) => ({
  binding: "c0",
  tier: "auto",
  effects: [],
  degradations: [],
  budget: { resident_chars: 0, index_chars: 0, estimated_tokens: 12 },
  manual_steps: [],
  files,
  ...more,
});

async function open() {
  render(
    <ConnectionProvider
      connection={{
        mode: "app",
        version: "0",
        permissions: { write: true, network: true, admin: true },
        operations: new Map(
          Object.keys(OPERATIONS).map((method) => [
            method,
            {
              method,
              write: false,
              network: false,
              admin: true,
              confirm: "never",
              implemented: true,
            },
          ]),
        ),
      }}
    >
      <LocalConfirmation>
        <AgentRegistry library>
          <ShellContext.Provider
            value={{
              sync: { head: "h1" } as SyncStatus,
              syncError: null,
              refreshing: false,
              refresh,
              openPage,
              openEntry: () => {},
            }}
          >
            <MachinePage />
          </ShellContext.Provider>
        </AgentRegistry>
      </LocalConfirmation>
    </ConnectionProvider>,
  );
  await screen.findByRole("region", { name: "接管" });
}
const region_ = (name: string) => screen.findByRole("region", { name });
const click = async (name: string | RegExp, where?: HTMLElement) => {
  const button = await (where ? within(where) : screen).findByRole("button", {
    name,
  });
  await act(async () => fireEvent.click(button));
};
const pick = (role: "radio" | "checkbox", name: RegExp) =>
  act(async () => fireEvent.click(screen.getByRole(role, { name })));
const text = () => document.body.textContent!;

test("Trouble comes first, and frozen entries lead to the sync page", async () => {
  landings = ["fine", "new", "edited", "frozen", "broken"]
    .map((id) => landing(id))
    .concat(
      landing("unset", { state: "pending", missing: ["desk"] }),
      landing("old-tool"),
      landing("leaving"),
      landing("newer"),
      landing("mine"),
    );
  const one = (target: string, state: string) => ({
    target,
    agent: target,
    regions: [region(`${target}.md`, state)],
  });
  status = {
    targets: [
      one("fine", "clean"),
      { target: "new", agent: "new", regions: [] },
      one("edited", "edited"),
      one("frozen", "clean"),
      one("old-tool", "clean"),
      one("leaving", "remove"),
      one("newer", "something_new"),
      one("mine", "edited"),
    ],
    unavailable: [
      { target: "broken", error: { code: "io_error", message: "x" } },
    ],
    held_back: { items: ["frozen:note:rules"] },
    takeover: {
      alerts: [],
      paused_targets: ["old-tool"],
      given_back: [{ target: "mine", batch_id: "batch-1", at: 1 }],
    },
  };
  await open();
  const rows = document.querySelectorAll(".machine-list li");
  expect([...rows].map((r) => r.querySelector(".tag")!.textContent)).toEqual([
    "⚠旧工具写回，已暂停",
    "⚠读不出来",
    "⚠要先设置 desk",
    "–已退回，先不自动写",
    "?状态看不懂",
    "✎本机改过",
    "❄冻结中",
    "−会移除",
    "○还没写入",
    "✔一致",
  ]);
  await click(/Frozen/);
  expect((await region_("frozen")).textContent).toContain("note:rules");
  expect(calls("local.plan")).toHaveLength(0);
  await click("去同步页");
  expect(openPage).toHaveBeenCalledWith("sync");
});

test("Cancelling writes nothing and keeps the preview; confirming shows the receipt", async () => {
  status.targets = [{ target: "claude-code", agent: "x", regions: [] }];
  answers["local.plan"] = () =>
    ok(
      plan([file(".claude/CLAUDE.md", "@@ -1 +1 @@\n-old\n+new\n")], {
        tier: "confirm",
        effects: [{ kind: "layout_change", detail: "claude-code" }],
      }),
    );
  answers["local.apply"] = () => needs("local.apply");
  await open();
  await click("写入到这个 agent");
  await click("取消", await screen.findByRole("dialog"));
  expect(calls("local.apply", "api_confirm")).toHaveLength(0);
  expect(refresh).not.toHaveBeenCalled();
  expect(await region_("写入预览")).toBeTruthy();

  // macOS did not verify the owner: said so, nothing written, and it can be tried again.
  confirmed = () =>
    no("confirmation_declined", { assurance: "owner", reason: "failed" });
  await click("写入到这个 agent");
  await click("去确认", await screen.findByRole("dialog"));
  const refused = await screen.findByRole("alertdialog");
  expect(refused.textContent).toContain("macOS 没有验证通过");
  await click("关闭", refused);
  expect(text()).not.toContain("已写入");

  confirmed = () =>
    ok({
      receipt: "r-1",
      writes: 1,
      files: [file(".claude/CLAUDE.md")],
    });
  await click("写入到这个 agent");
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已写入 1 个文件/);
  expect(text()).toContain("~/.claude/CLAUDE.md");
  expect(text()).not.toContain(HOME);
  expect(refresh).toHaveBeenCalledTimes(1);
  expect(calls("local.apply").at(-1)!.params).toEqual({
    target: "claude-code",
    plan: "c0",
  });
});

test("Several entries in one place cannot be told apart: no action, and what to do by hand", async () => {
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [region("a.md", "conflict")],
    },
  ];
  await open();
  expect((await region_("处理 ~/a.md")).textContent).toContain(
    "请把要留的改动抄进知识库里对应的那一条",
  );
  expect(screen.queryAllByRole("radio")).toHaveLength(0);
  for (const method of ["local.plan", "local.reclaim_preview"])
    expect(calls(method)).toHaveLength(0);
});

test("A read that meets another one is asked again; a change is not", async () => {
  let busy = 2;
  answers["local.plan"] = () =>
    busy-- > 0 ? no("busy") : ok(plan([file("a.md", "@@ -1 +1 @@\n-a\n+b")]));
  answers["local.apply"] = () => no("busy");
  await open();
  await click("写入到这个 agent");
  expect((await screen.findByRole("alert")).textContent).toContain(
    "另一个 Continuo 操作正在进行",
  );
  expect(calls("local.apply")).toHaveLength(1);
});

test("An effect nobody can judge has no button", async () => {
  answers["local.plan"] = () =>
    ok(
      plan([file("a.md", "@@ -1 +1 @@\n-a\n+b")], {
        tier: "pause",
        effects: [{ kind: "unknown", detail: "?" }],
      }),
    );
  await open();
  expect((await region_("写入预览")).textContent).toContain("所以不能写入");
  expect(screen.queryByRole("button", { name: /写入到/ })).toBeNull();
});

test("Hidden characters in a difference and a path can be seen", async () => {
  expect(visible("a\u202eb\u200b\r\u001b[2J\u0085\ufeff\n\t中🙂")).toBe(
    "a\\u{202e}b\\u{200b}\\r\\x1b[2J\\x85\\u{feff}\n\t中🙂",
  );
  answers["local.plan"] = () =>
    ok(plan([file("a\u202egnp.md", "@@ -1 +1 @@\n-ok\n+ok\u200b \u202egnp")]));
  await open();
  const shown = (await region_("写入预览")).textContent!;
  expect(shown).toContain("a\\u{202e}gnp.md");
  expect(shown).toContain("+ok\\u{200b} \\u{202e}gnp");
  expect(shown).not.toMatch(/[\u200b\u202e]/);
});

test("Rolling back is previewed and bound to that preview", async () => {
  const receipts = [
    {
      id: "r-3",
      targets: ["claude-code", "codex"],
      files: [{ path: "a", change: "modify" }],
      kind: "round",
      latest: true,
      at: 1_790_000_000,
    },
    {
      id: "r-2",
      targets: ["claude-code"],
      files: [{ path: "a", change: "modify" }],
      kind: "takeover",
      latest: false,
    },
  ];
  answers["local.receipts"] = () => ok({ receipts });
  let binding = "b1";
  answers["local.rollback_preview"] = () =>
    ok({
      receipt: "r-3",
      binding,
      effects: [],
      files: [file("a.md", "@@ -1 +1 @@\n-new\n+old")],
      kept: [{ path: "~/shared.md", targets: ["codex"] }],
    });
  answers["local.rollback"] = ({ plan }) =>
    plan === "b2"
      ? ok({ receipt: "r-4", writes: 1, files: [] })
      : no("plan_changed");
  await open();
  const history = await region_("回滚");
  expect(history.textContent).toContain("同时写了 codex");
  // A takeover is only undone as a whole.
  expect(history.textContent).toContain("要整批退回");
  expect(within(history).getAllByRole("button")).toHaveLength(1);
  await click("预览退回", history);
  const shown = (await region_("退回预览")).textContent;
  expect(shown).toContain("+old");
  expect(shown).toMatch(/shared\.md 留着不动，codex 还在用。/);
  expect(calls("local.rollback")).toHaveLength(0);

  binding = "b2";
  await click("退回这次写入");
  await click("重新预览", await screen.findByRole("alertdialog"));
  await waitFor(() =>
    expect(calls("local.rollback_preview").length).toBeGreaterThan(1),
  );
  expect(text()).not.toContain("已退回，");
  await click("退回这次写入");
  await screen.findByText(/已退回，写回了 1 个文件/);
  // Only the receipt: with a target too, core wants the receipt to belong to it alone.
  expect(calls("local.rollback").map((c) => c.params)).toEqual([
    { receipt: "r-3", plan: "b1" },
    { receipt: "r-3", plan: "b2" },
  ]);
});

test("A hand edit is shown first, settled only by a choice, and its receipt tells the rest", async () => {
  status.targets = [
    {
      target: "claude-code",
      agent: "claude-code",
      regions: [
        region(".claude/CLAUDE.md", "edited", {
          actions: ["reclaim", "restore", "unmanage"],
          other_targets: ["codex"],
        }),
      ],
    },
  ];
  answers["local.reclaim_preview"] = ({ action }) =>
    ok({
      binding: `for-${action}`,
      effects: [],
      other_targets: action === "reclaim" ? ["codex"] : [],
      native: [],
      source:
        action === "reclaim"
          ? [{ path: "notes/rules.md", diff: "@@ -1 +1 @@\n-a\n+mine" }]
          : [],
      edit: { diff: "@@ -1 +1 @@\n-written\n+mine" },
    });
  answers["local.reclaim"] = () => needs("local.reclaim");
  confirmed = () =>
    ok({
      action: "reclaim",
      commit: "c",
      receipt: "r",
      apply: { error: { code: "blocked", message: "later" } },
    });
  await open();
  const edit = await region_("处理 ~/.claude/CLAUDE.md");
  await within(edit).findByText("+mine");
  expect(edit.textContent).toContain("codex 也在用");
  expect(within(edit).queryByRole("button")).toBeNull();
  for (const radio of within(edit).getAllByRole("radio"))
    expect((radio as HTMLInputElement).checked).toBe(false);

  await pick("radio", /收进知识库/);
  await within(edit).findByText("notes/rules.md");
  await click("收进知识库", edit);
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已收进知识库，存在本机，还没推送/);
  expect(text()).toContain("接着写到各个 agent 时没有完成");
  expect(calls("local.reclaim")[0].params).toEqual({
    target: "claude-code",
    path: `${HOME}/.claude/CLAUDE.md`,
    action: "reclaim",
    plan: "for-reclaim",
  });
});

const ACTIVE = {
  alerts: [],
  paused_targets: [],
  active: {
    batch_id: "batch-1",
    layout: "default",
    targets: ["claude-code", "codex"],
    created_at: 1_790_000_000,
    backup_path: `${HOME}/.config/continuo/backups/t1`,
  },
  revert_incomplete: null,
};
const revert = (conflicts: string[], keep: string[] = []) => ({
  batch_id: "batch-1",
  ready: conflicts.every((c) => keep.includes(c)),
  external_conflicts: conflicts.filter((c) => !keep.includes(c)),
  plan: `with-${keep.length}`,
  effects: [],
  restore_paths: [`${HOME}/.codex/AGENTS.md`],
  already_restored: [],
  kept: keep,
  legacy_entries_to_restore: [
    { id: "a", name: "定时同步", disabled_by_continuo: true },
    { id: "b", name: "me sync", disabled_by_continuo: false },
  ],
});

test("A takeover is confirmed as one plan, and the receipt says where the backup is", async () => {
  answers["local.takeover_preview"] = () =>
    ok({
      ready: true,
      blockers: [],
      plan: "t0",
      effects: [{ kind: "takeover", detail: "3" }],
      targets: [],
      resources: [
        {
          path: `${HOME}/.codex/AGENTS.md`,
          targets: ["codex"],
          before_sha256: "1",
          after_sha256: "2",
          legacy_blocks_replaced: [{ tool: "my-hub" }],
          imported_duplicates_removed: 1,
          diff: "@@ -1 +1 @@\n-old block\n+new block",
        },
      ],
      links: [
        {
          path: `${HOME}/.claude/skills/x`,
          original_target: "/old/x",
          new_target: "/new/x",
        },
      ],
      legacy_entries: [
        {
          id: "me",
          name: "me sync",
          kind: "manual",
          state: "manual_only",
          stop_instructions: "以后不要再运行它",
          note: "",
        },
      ],
      manual_steps: [],
      reload_required: ["codex"],
      unverified_native_capabilities: [],
      backup_root: `${HOME}/.config/continuo/backups`,
    });
  answers["local.takeover"] = () => needs("local.takeover", "owner");
  confirmed = () =>
    ok({
      batch_id: "batch-1",
      backup_path: `${HOME}/.config/continuo/backups/t1`,
      written_paths: ["a", "b"],
      reload_required: [],
      manual_steps: [],
    });
  await open();
  await click("预览接管");
  const shown = (await region_("接管计划")).textContent!;
  for (const part of [
    "+new block",
    "会替换掉：my-hub 写的一段、1 段已经导入知识库的原文",
    "原来指向 /old/x，以后指向 /new/x",
    "先备份到 ~/.config/continuo/backups",
    "以后不要再运行它",
  ])
    expect(shown).toContain(part);
  await click(/^接管这/);
  const dialog = await screen.findByRole("dialog");
  expect(dialog.textContent).toContain("Touch ID");
  status.takeover = ACTIVE;
  await click("去确认", dialog);
  await screen.findByText("接管完成，写了 2 个文件");
  expect(text()).toContain("~/.config/continuo/backups/t1");
  expect(calls("local.takeover")[0].params).toEqual({ plan: "t0" });
  await screen.findByRole("button", { name: "预览整批退回" });
});

test("A machine that was taken over can be taken over once more, for a later import", async () => {
  status.takeover = ACTIVE;
  answers["local.takeover_preview"] = () =>
    ok({
      ready: false,
      blockers: [{ kind: "x", detail: "先停在这里" }],
      plan: "",
      effects: [],
      targets: [],
      resources: [],
      links: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  await open();
  await screen.findByRole("button", { name: "预览整批退回" });
  expect(calls("local.takeover_preview")).toEqual([]);
  await click("再接管一次");
  expect((await region_("接管计划")).textContent).toContain("先停在这里");
  expect(text()).toContain("先退最近一次，再退上一次");
  await click("收起接管计划");
  expect(screen.queryByRole("region", { name: "接管计划" })).toBeNull();

  // Everything is written: a link that leads there already is not said to change.
  const same = answers["local.takeover_preview"];
  const link = `${HOME}/library/skills/x`;
  const linked = (original_target?: string) => () => {
    const { data, ...rest } = same({});
    return {
      ...rest,
      data: {
        ...(data as object),
        ready: true,
        blockers: [],
        plan: "t1",
        links: [
          {
            path: `${HOME}/.claude/skills/x`,
            original_target: link,
            new_target: link,
          },
          ...(original_target
            ? [
                {
                  path: `${HOME}/.claude/skills/y`,
                  original_target,
                  new_target: link,
                },
              ]
            : []),
        ],
      },
    };
  };
  answers["local.takeover_preview"] = linked();
  await click("再接管一次");
  await screen.findByText("没有要换的，agent 的文件已经和知识库一致。");
  expect(screen.queryByRole("button", { name: /^接管这/ })).toBeNull();
  await click("收起接管计划");
  answers["local.takeover_preview"] = linked("/old/y");
  await click("再接管一次");
  expect((await region_("接管计划")).textContent).toContain("1 个链接会改指向");
  await screen.findByRole("button", { name: /^接管这/ });
});

test("What was given back says so, and is applied or taken over again from there", async () => {
  const GIVEN = { target: "claude-code", batch_id: "batch-1", at: 1 };
  status.targets = [
    { target: "claude-code", agent: "claude-code", regions: [] },
  ];
  status.takeover = { alerts: [], active: null, given_back: [GIVEN] };
  answers["local.plan"] = () => no("blocked");
  answers["local.takeover_preview"] = () => no("internal_error");
  await open();
  const detail = await region_("claude-code");
  await within(detail).findByText(/你退回了这里的接管/);
  await within(detail).findByText(/多半是 agent 里原有的那份还在/);
  expect((await region_("接管")).textContent).toContain("已退回");
  expect(calls("local.takeover_preview")).toEqual([]);
  await click("重新接管", detail);
  await waitFor(() => expect(calls("local.takeover_preview")).toHaveLength(1));

  // The files are the same already: it is still offered, or nothing would end the pause.
  answers["local.plan"] = () => ok(plan([]));
  answers["local.apply"] = () => needs("local.apply");
  confirmed = () => ok({ receipt: null, writes: 0, files: [] });
  await click("刷新");
  await click("重新应用到这个 agent", detail);
  status.takeover = { alerts: [], active: null, given_back: [] };
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText("本来就一致，没有写任何文件");
  await waitFor(() => expect(text()).not.toContain("已退回"));
});

test("Reverting asks about each changed file; none is kept unless chosen", async () => {
  const changed = [`${HOME}/.claude/CLAUDE.md`, `${HOME}/.hermes/SOUL.md`];
  status.takeover = ACTIVE;
  answers["local.takeover_revert_preview"] = ({ keep }) =>
    ok(revert(changed, keep as string[]));
  answers["local.takeover_revert"] = () => needs("local.takeover_revert");
  confirmed = () =>
    ok({
      restored_paths: ["x"],
      kept_paths: changed,
      legacy_restored: true,
      backup_preserved: `${HOME}/.config/continuo/backups/t1`,
    });
  await open();
  await click("预览整批退回");
  const preview = await region_("整批退回预览");
  await within(preview).findByText("~/.claude/CLAUDE.md");
  const boxes = () =>
    within(preview).getAllByRole("checkbox") as HTMLInputElement[];
  expect(boxes().map((b) => b.checked)).toEqual([false, false]);
  expect(preview.textContent).toContain(
    "保留现状的文件以后不归 Continuo 管，备份仍然留着",
  );
  // Only what Continuo stopped is started again; the rest was never stopped.
  expect(preview.textContent).toContain("会重新启用：定时同步");
  expect(preview.textContent).toContain("me sync 要你自己运行");
  const go = () => screen.queryByRole("button", { name: "整批退回接管前" });
  expect(go()).toBeNull();

  await pick("checkbox", /CLAUDE/);
  await waitFor(() =>
    expect(calls("local.takeover_revert_preview").at(-1)!.params.keep).toEqual([
      changed[0],
    ]),
  );
  // Choosing one does not choose the other, and the chosen one stays in the list.
  expect(boxes().map((b) => b.checked)).toEqual([true, false]);
  expect(go()).toBeNull();
  await pick("checkbox", /SOUL/);
  await click("整批退回接管前");
  const dialog = await screen.findByRole("dialog");
  // The service keeps the record of the batch, but none is in force any more.
  status.takeover = { ...ACTIVE, active: null };
  await click("去确认", dialog);
  await screen.findByText(/已整批退回/);
  await screen.findByRole("button", { name: "预览接管" });
  expect(text()).not.toContain("已接管");
  expect(calls("local.takeover_revert")[0].params).toEqual({
    batch: "batch-1",
    keep: changed,
    plan: "with-2",
  });
});

test("An unfinished revert says what happened and opens the way to finish it", async () => {
  const path = `${HOME}/.claude/CLAUDE.md`;
  status.takeover = {
    ...ACTIVE,
    active: null,
    revert_incomplete: {
      batch_id: "batch-1",
      reason: "changed",
      paths: [path],
      recorded_at: 1_790_000_000,
    },
  };
  let conflicts = [path];
  answers["local.takeover_revert_preview"] = ({ keep }) =>
    ok(revert(conflicts, keep as string[]));
  await open();
  const takeover = await region_("接管");
  expect(takeover.textContent).toContain("退回没有做完");
  expect(takeover.textContent).toContain("逐个决定以后");
  // Everything else would only answer that this comes first, so it is said once.
  expect(text()).toContain("先在下面的「接管」里做完，再处理这里");
  for (const method of ["local.plan", "local.receipts"])
    expect(calls(method)).toHaveLength(0);
  await within(takeover).findByRole("checkbox");
  // Put back by hand: checked again, nothing is left to choose.
  conflicts = [];
  await click("重新核对", takeover);
  await screen.findByRole("button", { name: "整批退回接管前" });
  expect(screen.queryByRole("checkbox")).toBeNull();
});

test("An old tool writing again is said once per file", async () => {
  const alert = {
    batch_id: "batch-1",
    path: `${HOME}/.codex/AGENTS.md`,
    targets: ["codex"],
    marker: "<!-- my-hub:identity:start -->",
  };
  status.takeover = {
    ...ACTIVE,
    alerts: [
      alert,
      { ...alert, marker: "<!-- my-hub:identity:end -->" },
      { ...alert },
    ],
    paused_targets: ["codex"],
  };
  await open();
  const notice = await screen.findByRole("alert", { name: "旧工具写回" });
  expect(within(notice).getAllByRole("listitem")).toHaveLength(1);
  expect(notice.textContent).toContain("又出现了 my-hub:identity先停掉");
  expect(notice.textContent).toContain("已经暂停写入：codex");
  expect(notice.textContent).toContain("先停掉写它的旧工具");
});
