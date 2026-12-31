// The sync page in the App. Only the Tauri bridge is replaced; answers have the shapes the
// service gives (docs/m1-interfaces.md). What a browser can do runs against the real service in
// `service.test.tsx`.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { OPERATIONS } from "../operations";
import type { Beside } from "../common";
import type { Conflict, Held, Status } from "../common/sync/model";
import { runText } from "../common/sync/runText";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Params = Record<string, unknown>;
class No {
  constructor(
    readonly code: string,
    readonly details: Params = {},
    readonly message?: string,
  ) {}
}
/** The method asks for confirmation; `after` is the answer once the person confirmed. */
class Ask {
  constructor(readonly after: unknown = {}) {}
}
let answers: Record<string, unknown>;
/** What the App says of the last look it took by itself. */
let last: { at: number; error: object | null } | null;
let calls: { command: string; method: string; params: Params }[];
const made = (method: string) =>
  calls.filter((c) => c.method === method && c.command === "api_call");
const confirmed = (method: string) =>
  calls.filter((c) => c.method === method && c.command === "api_confirm");

const STATUS: Status = {
  head: "a".repeat(40),
  checkout: "a".repeat(40),
  applied: "a".repeat(40),
  remote: "a".repeat(40),
  unpushed: 0,
  oldest: null,
  fetched_at: 1_797_000_000,
  external_changes: 0,
  held: [],
  pins: [],
  conflicts: [],
  notices: [],
  summary: null,
  paused: null,
  failure: null,
};
const status = (more: Partial<Status>) => ({ ...STATUS, ...more });
const HELD: Held = {
  item: "claude-code:skill:git-flow",
  key: { target: "claude-code", slot: "skill", id: "git-flow" },
  class: "confirm",
  reasons: [{ reason: "effect", kind: "executable_content" }],
  base: "b".repeat(64),
  candidate: "c".repeat(64),
  commits: ["d".repeat(40)],
  since: 1_797_000_000,
  effects: [
    { kind: "executable_content", detail: "scripts/run.sh", path: "run.sh" },
  ],
};
const lists = (more: object) => ({
  held: [],
  pins: [],
  records: [],
  summary: null,
  notices: [],
  ...more,
});
const recipients = (generation: number, ...ids: string[]) => ({
  generation,
  recovery: "age1recovery",
  devices: ids.map((id) => ({
    id,
    public_key: `age1${id}`,
    joined_at: "2026-05-01T08:00:00Z",
    approved_by: "init",
  })),
});
const REPORT = {
  remote: "git@github.com:someone/library.git",
  pushed: true,
  apply: { applied: [], held: [], disclosure: null },
};

async function open() {
  calls = [];
  invoke.mockImplementation(
    async (command: string, { method, params }: Record<string, never> = {}) => {
      if (command === "last_check") return last;
      calls.push({ command, method, params });
      let answer = answers[method];
      if (typeof answer === "function") answer = await answer(params, command);
      if (answer === undefined) answer = new No("not_implemented");
      if (answer instanceof Ask) {
        if (command === "api_call")
          answer = new No("needs_local_confirmation", {
            method,
            binding: "36769d7f" + "0".repeat(56),
            code: "3676-9D7F",
            assurance: "owner",
            summary: ["what core computed"],
            effects: [],
          });
        else answer = answer.after;
      }
      return answer instanceof No
        ? {
            api_version: "2",
            ok: false,
            error: {
              code: answer.code,
              message: answer.message ?? "words of the service",
              details: answer.details,
            },
          }
        : { api_version: "2", ok: true, data: answer };
    },
  );
  render(<App />);
  const nav = await screen.findByRole("navigation");
  await click("同步", within(nav));
  // Every read has been answered.
  await act(async () => {});
}
type Where = ReturnType<typeof within>;
const click = (name: string | RegExp, where = screen as Where) =>
  act(async () => fireEvent.click(where.getByRole("button", { name })));
const tab = (name: RegExp) =>
  act(async () => fireEvent.click(screen.getByRole("tab", { name })));
const panel = () => screen.getByRole("tabpanel").textContent!;
const type = (label: string, value: string) =>
  act(async () =>
    fireEvent.change(screen.getByLabelText(label), { target: { value } }),
  );

beforeEach(() => {
  invoke.mockReset();
  last = null;
  answers = {
    "system.version": { version: "0.7.0" },
    "system.describe": {
      operations: Object.keys(OPERATIONS).map((method) => ({
        method,
        implemented: true,
      })),
    },
    "sync.status": STATUS,
    "sync.held": lists({}),
    "layout.list": {
      layouts: [
        {
          id: "default",
          title: null,
          description: null,
          selected: true,
          needs: [],
          problem: null,
          targets: [
            {
              id: "claude-code",
              agent: "claude-code",
              role: { kind: "whole" },
              status: { state: "ready" },
            },
          ],
        },
      ],
    },
    "local.scan": { instances: [] },
    "local.status": { targets: [], unavailable: [] },
    "device.list": { recipients: null, review: null, paused: false },
    "secret.list": {
      published: [],
      local_only: [],
      drafts: [],
      paused: false,
    },
  };
});
afterEach(cleanup);

test("Pushed, applied and loaded are never told as one", async () => {
  answers["sync.run"] = {
    ...REPORT,
    apply: { error: { code: "external_change", message: "edited" } },
  };
  await open();
  await click("立即同步");
  expect(panel()).toContain("已经推到私有仓。别的电脑要等它自己同步");
  expect(panel()).toContain("写入本机的 agent 时停下了");
  expect(panel()).toContain("文件被其他程序改过");
  expect(panel()).not.toContain("两端");
});

test("What failed twice names the file and is tried again from here", async () => {
  const error = {
    code: "blocked",
    message: "raw",
    details: {
      reason: "failed_before",
      count: 2,
      path: "~/.hermes/SOUL.md",
      cause: { code: "io_error", message: "Permission denied" },
      next: "在 App 的「同步」页点「立即同步」",
    },
  };
  const waits = () => document.querySelector(".sync-todo")!;
  answers["sync.status"] = status({ failure: { count: 1, error: null } });
  await open();
  expect(waits().textContent).toContain("上次写入本机没有写成");
  cleanup();

  answers["sync.status"] = status({ failure: { count: 2, error } });
  answers["sync.run"] = { ...REPORT, apply: { error } };
  await open();
  expect(waits().textContent).toContain("连续 2 次");
  expect(waits().textContent).toContain("~/.hermes/SOUL.md");
  await click("立即同步", within(waits() as HTMLElement));
  expect(made("sync.run")).toHaveLength(1);
  expect(panel()).toContain("检查磁盘空间和文件权限");
  expect(panel()).toContain("处理好以后，在 App 的「同步」页点「立即同步」");
  cleanup();

  // What the last round says of it stands in full below; the to-do does not say it again.
  answers["sync.status"] = status({
    failure: { count: 2, error },
    last_error: { at: 1_797_000_000, ...error, landings: [] },
  });
  await open();
  expect(waits().textContent).toContain("上次写入本机没有写成");
  screen.getByRole("region", { name: "上一轮没有写进 agent" });
  expect(panel().split("连续 2 次")).toHaveLength(2);
});

test.each([
  [
    { sent: 1, unpushed: 1, recorded: true },
    ["这次推了 1 次提交", "还有 1 次提交没推"],
    ["已经是最新的", "补记"],
  ],
  [
    { sent: 2, unpushed: 0, recorded: false },
    ["这次推了 2 次提交", "下次同步会自动补记"],
    ["还有", "已经是最新的"],
  ],
  [
    { pushed: false, sent: 0, unpushed: 1, recorded: true },
    ["这次没有推送", "还有 1 次提交没推"],
    ["已经是最新的", "已经推到私有仓。"],
  ],
  [
    { pushed: false, sent: 0, unpushed: 0, recorded: true },
    ["私有仓里已经是最新的"],
    ["还有", "这次推了"],
  ],
])(
  "What was pushed and what is left are both said (%o)",
  (more, says, never) => {
    const text = runText({ ...REPORT, ...more });
    for (const words of says) expect(text).toContain(words);
    for (const words of never) expect(text).not.toContain(words);
  },
);

test("A push this machine could not record is never told as not sent", async () => {
  answers["sync.run"] = new No("blocked", {
    publication: "published",
    remote: "b".repeat(40),
    sent: 2,
    recorded: false,
    received: true,
    applied: 1,
  });
  await open();
  await click("立即同步");
  expect(panel()).toContain("已经推到私有仓，推了 2 次提交，但本机没能记下来");
  expect(panel()).toContain("取回的改动已经合进这台电脑，写进 agent 的有 1 项");
  expect(panel()).not.toContain("没有做任何改动");
  expect(panel()).not.toContain("没有推送上去");
});

test("Landings that disagree about a file are named with the way out", async () => {
  const one = (target: string, why: Beside["why"]) => ({
    target,
    path: "~/.claude/skills/x/SKILL.md",
    items: [`${target}:skill:x`],
    why,
  });
  answers["sync.status"] = status({
    disagreeing: [one("codex/home", "kept"), one("desk", "layout")],
  });
  await open();
  const group = screen.getByRole("group", { name: "对不上的落点" });
  expect(group.textContent).toContain("codex/home 的「x」你选过保持不变");
  expect(group.textContent).toContain("布局给 desk 的内容和这里不一样");
  within(group).getByRole("button", { name: "去知识库" });
  await click("去记录");
  expect(
    screen.getByRole("tab", { name: /记录/ }).getAttribute("aria-selected"),
  ).toBe("true");
});

test("A cancelled round says what it had merged before", async () => {
  answers["sync.run"] = new No("cancelled", {
    publication: "not_published",
    received: true,
    applied: 0,
  });
  await open();
  await click("立即同步");
  expect(panel()).toContain("已取消，没有推送");
  expect(panel()).toContain("取回的改动已经合进这台电脑。");
});

test.each([
  ["git_failed", "remote_unreachable", "连不上 GitHub"],
  ["git_failed", "remote_unverified", "看不懂 GitHub 的回答"],
  ["git_failed", "local_git", "保存的知识库历史读不出来"],
  ["blocked", "github_login", "gh auth login"],
  ["blocked", "remote_empty", "换回原来那个"],
  ["blocked", "github_cli_missing", "brew install gh"],
  ["blocked", "repository_not_visible", "账号看不到它"],
])(
  "A repository that was not verified (%s, %s) says what to do",
  async (code, reason, words) => {
    answers["sync.run"] = new No(code, {
      reason,
      publication: "not_published",
    });
    await open();
    await click("立即同步");
    expect(panel()).toContain(words);
    expect(panel()).toContain("没有推送上去，本机的改动都还在");
  },
);

const failed = (code: string, details: Params = {}) => ({
  at: 1_797_000_000,
  error: { code, message: "words of the service", details },
});
const checked = () =>
  act(async () => window.dispatchEvent(new Event("continuo:checked")));

test("A look the App took by itself says why it failed, until a sync says how that ended", async () => {
  answers["sync.run"] = REPORT;
  await open();
  expect(panel()).not.toContain("最近一次自动同步");
  last = failed("git_failed", { reason: "remote_unreachable" });
  await checked();
  expect(panel()).toContain("最近一次自动同步没有成功");
  expect(panel()).toContain("连不上 GitHub");
  last = failed("blocked", { reason: "github_login" });
  await checked();
  expect(panel()).toContain("gh auth login");
  expect(panel()).not.toContain("连不上 GitHub");
  await click("立即同步");
  expect(panel()).not.toContain("最近一次自动同步");
});

test("A look that worked, and one that only found conflicts, add nothing", async () => {
  last = { at: 1_797_000_000, error: null };
  await open();
  expect(panel()).not.toContain("最近一次自动同步");
  last = failed("blocked", { conflicts: ["note:rules"] });
  await checked();
  expect(panel()).not.toContain("最近一次自动同步");
  last = failed("blocked", {
    conflicts: ["note:rules"],
    drafts: ["note:rules"],
  });
  await checked();
  expect(panel()).toContain("没存好的改动，和取回来的内容撞上了");
});

test("A push the App does not know the end of is not called failed or done", async () => {
  last = failed("git_failed", { publication: "unknown" });
  await open();
  expect(panel()).toContain("还不能确定有没有推上去，下次同步会核对");
});

test("What the App fetched by itself is in every list without a refresh", async () => {
  await open();
  screen.getByRole("tab", { name: "等你处理" });
  answers["sync.held"] = lists({ held: [HELD] });
  answers["sync.status"] = status({ held: [HELD] as never });
  await checked();
  screen.getByRole("tab", { name: "等你处理 (1)" });
});

test("No remote is only said when the service says so", async () => {
  answers["sync.status"] = status({ remote: null, unpushed: 3 });
  await open();
  expect(panel()).toContain("还没有成功推送过");
  expect(panel()).not.toContain("还没有备份");
  cleanup();
  answers["sync.status"] = status({
    remote: null,
    unpushed: 3,
    remote_configured: false,
  });
  answers["repo.remote"] = new Ask();
  await open();
  expect(panel()).toContain("还没有备份：内容只在这台电脑上");
  await type("私有仓地址", "git@github.com:someone/library.git");
  await click("核对这个地址");
  await click("去确认");
  expect(confirmed("repo.remote")[0].params).toEqual({
    remote: "git@github.com:someone/library.git",
  });
  expect(panel()).toContain("成功后才算有备份");
});

test.each([
  ["connection_lost", {}, "结果未知"],
  [
    "git_failed",
    { publication: "unknown" },
    "还不能确定有没有推上去，下次同步会核对",
  ],
  [
    "cancelled",
    { publication: "unknown", received: true, applied: 1 },
    "已取消；还不能确定有没有推上去，下次同步会核对",
  ],
])(
  "An unknown result (%s) is said, not repeated",
  async (code, details, says) => {
    answers["sync.run"] = new No(code, details);
    await open();
    const reads = made("sync.status").length;
    await click("立即同步");
    expect(panel()).toContain(says);
    expect(panel()).not.toContain("没有推送");
    if ("received" in details)
      expect(panel()).toContain("合进这台电脑，写进 agent 的有 1 项");
    expect(made("sync.run")).toHaveLength(1);
    expect(made("sync.status").length).toBeGreaterThan(reads);
  },
);

test("A push that certainly failed says the changes are still here", async () => {
  answers["sync.run"] = new No("git_failed", { publication: "not_published" });
  await open();
  await click("立即同步");
  expect(panel()).toContain("没有推送上去，本机的改动都还在");
  expect(panel()).not.toContain("结果未知");
});

test("Repairs only appear when the service asks for one", async () => {
  await open();
  expect(panel()).not.toContain("需要修复");
  answers["sync.run"] = new No("blocked", {
    commit: "e".repeat(40),
    next: "sync.repair",
  });
  answers["sync.repair"] = new Ask({ commit: "f".repeat(40) });
  await click("立即同步");
  expect(panel()).toContain("有改动不是 Continuo 存的");
  await click("放弃这些内容");
  await click("取消");
  expect(confirmed("sync.repair")).toHaveLength(0);
  expect(panel()).toContain("需要修复");
  await click("检查并收下");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({ action: "review_main" });
  expect(panel()).toContain("收下了");
  expect(panel()).not.toContain("需要修复");
});

test("A repair the service reports by itself keeps its result on screen", async () => {
  answers["sync.status"] = status({ repair: { action: "normalize_paths" } });
  answers["sync.repair"] = (_: Params, command: string) => {
    if (command === "api_confirm")
      answers["sync.status"] = status({ repair: null });
    return new Ask({});
  };
  await open();
  expect(panel()).toContain("有文件名在别的系统上会对不上");
  expect(screen.queryByRole("button", { name: "放弃这些内容" })).toBeNull();
  await click("统一文件名");
  await click("去确认");
  expect(panel()).toContain("文件名改好了");
  expect(panel()).not.toContain("需要修复");
});

test("An operation that is still open can be given up, and nothing else is offered", async () => {
  answers["sync.status"] = status({
    publication: { title: "整份加密", stop: null },
  });
  answers["sync.repair"] = (_: Params, command: string) => {
    if (command === "api_confirm")
      answers["sync.status"] = status({ publication: null });
    return new Ask({ kept: 0, certain: false });
  };
  await open();
  expect(panel()).toContain("上次的「整份加密」还不知道有没有推上去");
  for (const name of ["放弃这些内容", "再推一次"])
    expect(screen.queryByRole("button", { name })).toBeNull();
  await click("放弃这次操作");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({ action: "give_up" });
  expect(panel()).toContain("已经回到「整份加密」之前");
  expect(panel()).toContain("下次同步会告诉你");
  expect(panel()).not.toContain("需要修复");
});

test("What was saved on top of it stays when it is given up", async () => {
  answers["sync.status"] = status({
    publication: { title: "整份加密", stop: "built_on" },
    repair: { action: "give_up" },
  });
  answers["sync.repair"] = new Ask({ kept: 2, certain: true });
  await open();
  expect(panel()).toContain("后来保存的内容会留下");
  expect(screen.queryByRole("button", { name: "放弃这些内容" })).toBeNull();
  await click("放弃这次操作");
  await click("去确认");
  expect(panel()).toContain("后来保存的 2 个文件都留下了");
  expect(panel()).not.toContain("下次同步会告诉你");
});

test("An operation somebody took back is pushed again only when the person says so", async () => {
  const title = "发布密钥";
  answers["sync.status"] = status({
    publication: { title, stop: "taken_back" },
    repair: { action: "give_up" },
  });
  answers["sync.repair"] = new Ask({
    settled: { title, publication: "published" },
  });
  await open();
  expect(panel()).toContain("推上去过，后来被退回了");
  screen.getByRole("button", { name: "放弃这次操作" });
  await click("再推一次");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({
    action: "publish_again",
  });
  expect(panel()).toContain(`上次中断的「${title}」已经推到私有仓`);
});

test("What the remote no longer has is not offered to be pushed again", async () => {
  answers["sync.status"] = status({
    publication: { title: "整份加密", stop: "replaced" },
    repair: { action: "give_up" },
  });
  await open();
  expect(panel()).toContain("现在私有仓里没有它");
  expect(panel()).toContain("原文和草稿都还在");
  screen.getByRole("button", { name: "放弃这次操作" });
  expect(screen.queryByRole("button", { name: "再推一次" })).toBeNull();
});

test("A damaged record can be made anew, also when only the last sync says so", async () => {
  await open();
  answers["sync.run"] = new No("blocked", {
    reason: "record_damaged",
    file: "~/.config/continuo/state/secrets/device.json",
    next: "sync.repair",
    action: "rebuild_record",
  });
  answers["sync.repair"] = new Ask({ damaged_copy: "device.json.damaged-1" });
  await click("立即同步");
  expect(panel()).toContain("~/.config/continuo/state/secrets/device.json");
  expect(screen.queryByRole("button", { name: "放弃这些内容" })).toBeNull();
  await click("重建这份记录");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({
    action: "rebuild_record",
  });
  expect(panel()).toContain("device.json.damaged-1");
  expect(panel()).toContain("按提示核对设备");
  expect(panel()).toContain("把原文挪到别处");
});

test("Rebuilding says what comes back", async () => {
  answers["sync.status"] = status({ unpushed: 2 });
  answers["sync.run"] = new No("scan_rejected", {
    findings: [
      { path: "notes/keys.md", rule: "secret_value", commit: "e".repeat(40) },
    ],
  });
  answers["sync.rebuild"] = new Ask({});
  await open();
  await click("立即同步");
  expect(panel()).toContain("里面像是有密钥或口令");
  expect(panel()).toContain("不填就一个都不带回来");
  await type("要带回来的文件，每行一个", "notes/a.md\n\n notes/b.md \n");
  expect(panel()).toContain("会带回 2 个文件");
  await click("从私有仓重建");
  await click("去确认");
  expect(confirmed("sync.rebuild")[0].params).toEqual({
    paths: ["notes/a.md", "notes/b.md"],
  });
});

test("A refusal without names is looked up, and told apart from fetched content", async () => {
  answers["sync.run"] = new No("scan_rejected");
  answers["sync.check"] = new No("scan_rejected", {
    findings: [
      { path: "notes/a.md", rule: "absolute_path", commit: "e".repeat(40) },
    ],
  });
  await open();
  await click("立即同步");
  expect(panel()).toContain("写了这台电脑上的完整路径");
  expect(panel()).toContain("notes/a.md");
  answers["sync.check"] = {};
  await click("立即同步");
  expect(panel()).toContain("从私有仓取回来的内容没有通过检查");
  expect(made("sync.run")).toHaveLength(2);
});

test("A note whose head cannot be read is named, wherever it comes from", async () => {
  const said = "笔记「desk」第 3 行：看不懂这一行";
  const bad = (more: object) => () => {
    const { code, details } = new No("scan_rejected", {
      ...{ reason: "note_head", note: "desk", line: 3 },
      findings: [{ path: "notes/desk.md", rule: "invalid_format_v1" }],
      ...more,
    });
    return new No(code, details, said);
  };
  answers["sync.run"] = bad({});
  await open();
  await click("立即同步");
  expect(panel()).toContain(said);
  expect(panel()).toContain("已经拦下，没有推送");
  const commit = "e".repeat(40);
  const rule = "note_unsealed";
  answers["sync.run"] = bad({
    ...{ reason: rule, findings: undefined, back: null },
    refused: [{ path: "notes/desk.md", rule, commit, at: 1_700_000_000 }],
  });
  await click("立即同步");
  expect(panel()).toContain(said);
  expect(panel()).toContain("整份加密的笔记被换成了明文，没有合进来");
  expect(panel()).not.toContain("已经拦下，没有推送");
  expect(panel()).not.toContain("可以退回到");
});

const SLIP = {
  ...{ path: "sets/common.toml", kind: "set", why: "第 1 行写错了" },
  ...{ commit: "e".repeat(40), at: 1_700_000_000, outside: true },
};
const GONE = {
  ...{ path: "notes/desk", kind: "removed", why: "被直接删掉了" },
  ...{ commit: "f".repeat(40), at: 1_700_100_000, outside: true },
};
const slipped = (more: object) =>
  new No("scan_rejected", { reason: "history_slip", slips: [SLIP], ...more });

test("Old mistakes are listed, and passed over after a local confirmation", async () => {
  answers["sync.run"] = slipped({
    ...{ now: false, slips: [SLIP, GONE] },
    ...{ next: "sync.repair", action: "skip_history" },
  });
  answers["sync.repair"] = new Ask({ skipped: 2, next: "sync.run" });
  await open();
  await click("立即同步");
  expect(panel()).toContain("最新的一版已经改好了");
  expect(panel()).toContain("第 1 行写错了");
  expect(panel()).toContain("被直接删掉了");
  expect(panel()).toContain("没有经过 Continuo");
  expect(made("sync.check")).toHaveLength(0);
  expect(panel()).not.toContain("放弃这些内容");
  await click("跳过这几处");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({
    action: "skip_history",
  });
  expect(panel()).toContain("记下了。再点一次「立即同步」。");
  expect(panel()).not.toContain("跳过这几处");
});

test("As long as the newest version is wrong there is nothing to confirm", async () => {
  answers["sync.run"] = slipped({ now: true });
  await open();
  await click("立即同步");
  expect(panel()).toContain("最新的一版有写错的地方");
  expect(panel()).toContain("退回那一次改动");
  expect(panel()).not.toContain("跳过这几处");
  answers["sync.run"] = slipped({ now: true, slips: [GONE] });
  await click("立即同步");
  expect(panel()).toContain("把那一次删除退回去");
});

test("What is never passed over says where to go back to", async () => {
  const at = 1_700_000_000;
  const { code, details } = new No("scan_rejected", {
    reason: "history_refused",
    back: { commit: "a".repeat(40), at, outside: false },
    refused: [{ path: null, rule: "secret_value", commit: "e".repeat(40), at }],
  });
  answers["sync.run"] = new No(code, details, "先作废，再退回到那天");
  await open();
  await click("立即同步");
  expect(panel()).toContain("私有仓的历史里有不能放过的内容");
  expect(panel()).toContain("先作废，再退回到那天。");
  expect(panel()).toContain("a".repeat(40));
  expect(panel()).not.toContain("跳过这几处");
});

test("A held change shows the difference with hidden characters spelled out", async () => {
  answers["sync.held"] = lists({
    held: [
      {
        ...HELD,
        version: "v1",
        changes: [
          {
            path: "skills/git-flow/run.sh",
            change: "modify",
            diff: "@@ -1 +1 @@\n-echo a\n+echo \u202eb\u200b\n",
          },
          {
            path: "skills/git-flow/big.md",
            change: "create",
            unavailable: "too_large",
          },
        ],
      },
    ],
  });
  answers["sync.decide"] = new Ask({ applied: [HELD.key] });
  await open();
  await tab(/^等你处理 \(1\)/);
  expect(panel()).toContain("改动里有脚本或程序");
  expect(panel()).toContain("echo \\u{202e}b\\u{200b}");
  expect(panel()).not.toMatch(/[\u202e\u200b]/);
  expect(panel()).toContain("没有显示全");
  const reads = made("sync.held").length;
  await click("接受");
  expect(made("sync.held")).toHaveLength(reads);
  await click("去确认");
  expect(confirmed("sync.decide")[0].params).toEqual({
    item: HELD.item,
    decision: "accept",
    version: "v1",
  });
  expect(panel()).toContain("新版本已经写到本机");
});

test("Texts that only change places are not told as a new version", async () => {
  const detail =
    "文字「plans」里有一处没改，但前后的写法变了，现在可能会读入别的文件：@~/x.md";
  const reasons = [
    { reason: "effect", kind: "external_reference" },
    { reason: "order" },
  ];
  const held = {
    ...HELD,
    item: "claude-code:always:plans",
    version: "v1",
    reasons,
    effects: [{ kind: "external_reference", entry: "plans", detail }],
  };
  const set = {
    path: "sets/common.toml",
    change: "modify",
    diff: '-always = ["house", "plans"]\n+always = ["plans", "house"]\n',
  };
  answers["sync.held"] = lists({ held: [{ ...held, changes: [set] }] });
  await open();
  await tab(/^等你处理/);
  expect(panel()).toContain("几篇文字换成新的先后，内容不变");
  expect(panel()).toContain("几篇文字换了先后，这样排会让其中某一行开始起作用");
  expect(panel()).toContain("@~/x.md");
  expect(panel()).not.toContain("换成新版本");
});

test.each([
  ["暂缓", "defer", "先放着"],
  ["不要这次改动", "revoke", "恢复跟随"],
])("%s keeps the old version", async (button, decision, text) => {
  answers["sync.held"] = lists({ held: [{ ...HELD, version: "v1" }] });
  answers["sync.decide"] = new Ask({});
  await open();
  await tab(/^等你处理/);
  await click(button);
  await click("去确认");
  expect(confirmed("sync.decide")[0].params).toEqual({
    item: HELD.item,
    decision,
    version: "v1",
  });
  expect(panel()).toContain(text);
});

test("What a landing left behind is said after a sync, and leads to where it is removed", async () => {
  answers["sync.run"] = {
    ...REPORT,
    apply: { left: [{ target: "hermes", home: "/x", removable: false }] },
  };
  await open();
  await click("立即同步");
  expect(panel()).toContain("有落点离开布局以后，还留着一些内容没有移除");
  await click("去本机应用");
  await screen.findByRole("heading", { level: 1, name: "本机应用" });
});

test("What is left to do by hand after a decision or a sync is said", async () => {
  const step = "请在 ~/.hermes/config.yaml 里手工删掉「press」";
  answers["sync.held"] = lists({ held: [{ ...HELD, version: "v1" }] });
  answers["sync.decide"] = new Ask({ applied: [], manual_steps: [step] });
  answers["sync.run"] = {
    remote: null,
    pushed: false,
    apply: { manual_steps: [step] },
  };
  await open();
  await click("立即同步");
  expect(panel()).toContain(`还要你自己做${step}`);
  await tab(/^等你处理/);
  await click("接受");
  await click("去确认");
  expect(panel()).toContain(`还要你自己做${step}`);
});

test("Closing the confirmation decides nothing and keeps the page as it was", async () => {
  answers["sync.held"] = lists({ held: [{ ...HELD, version: "v1" }] });
  answers["sync.decide"] = new Ask({});
  await open();
  await tab(/^等你处理/);
  const reads = made("sync.held").length;
  await click("接受");
  await click("取消");
  expect(confirmed("sync.decide")).toHaveLength(0);
  expect(made("sync.held")).toHaveLength(reads);
  expect(screen.getByRole("button", { name: "接受" })).toBeTruthy();
});

test("Without a version a moved candidate is read again before anything is sent", async () => {
  answers["sync.held"] = lists({ held: [HELD] });
  answers["sync.decide"] = new Ask({});
  await open();
  await tab(/^等你处理/);
  expect(panel()).toContain("这一版还看不到");
  answers["sync.held"] = lists({
    held: [{ ...HELD, candidate: "9".repeat(64) }],
  });
  await click("接受");
  expect(made("sync.decide")).toHaveLength(0);
  expect(panel()).toContain("内容在你确认之前变了，没有做任何改动");
  await click("接受");
  expect(made("sync.decide")).toHaveLength(1);
});

test("What cannot be accepted offers no accept button", async () => {
  answers["sync.held"] = lists({
    held: [
      { ...HELD, class: "ask", reasons: [{ reason: "hand_edit" }] },
      {
        ...HELD,
        item: "claude-code:mcp:odd",
        class: "pause",
        reasons: [{ reason: "effect", kind: "unknown" }],
      },
    ],
  });
  await open();
  await tab(/^等你处理/);
  expect(screen.queryByRole("button", { name: "接受" })).toBeNull();
  expect(panel()).toContain("自动写入会盖掉那份改动");
  expect(panel()).toContain("判断不了安不安全");
  await click("去本机应用", within(screen.getAllByRole("article")[0]));
  await screen.findByRole("heading", { level: 1, name: "本机应用" });
});

test("Something of the agent's own is named, kept on no and backed up on yes", async () => {
  const detail =
    "~/.claude/skills/git-flow 已经有内容，这台电脑没有写过它的记录，算 agent 自己的，没有动它";
  answers["sync.held"] = lists({
    held: [
      {
        ...HELD,
        base: null,
        reasons: [
          { reason: "own", path: "~/.claude/skills/git-flow" },
          { reason: "effect", kind: "takeover" },
        ],
        effects: [{ kind: "takeover", detail }],
      },
    ],
  });
  await open();
  await tab(/^等你处理/);
  expect(panel()).toContain(detail);
  expect(panel()).toContain("接受后先备份 agent 自己的那份");
  expect(panel()).toContain("选「不要这次改动」，就一直留着它");
  expect(panel()).not.toContain("新增这一项");
  expect(screen.getByRole("button", { name: "接受" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "不要这次改动" })).toBeTruthy();
});

test("A place that has to change first says so and offers no yes", async () => {
  const detail =
    "Hermes 的 ~/.hermes/SOUL.md 是一个链接，指到 dots/SOUL.md。Continuo 不顺着链接写，没有动它";
  answers["sync.held"] = lists({
    held: [
      {
        ...HELD,
        base: null,
        reasons: [{ reason: "own", path: "~/.hermes/SOUL.md", stuck: true }],
        effects: [{ kind: "takeover", detail }],
      },
    ],
  });
  await open();
  await tab(/^等你处理/);
  expect(panel()).toContain(detail);
  expect(panel()).toContain("处理好，再同步一次");
  expect(panel()).not.toContain("接受后");
  expect(screen.queryByRole("button", { name: "接受" })).toBeNull();
  expect(screen.getByRole("button", { name: "不要这次改动" })).toBeTruthy();
});

test("A skill that cannot be read says which line, and is no removal", async () => {
  const detail = "技能「git-flow」先不写进 agent：SKILL.md 第 3 行读不了";
  answers["sync.held"] = lists({
    held: [
      {
        ...HELD,
        class: "pause",
        reasons: [{ reason: "unreadable" }],
        effects: [{ kind: "unknown", detail }],
      },
    ],
  });
  await open();
  await tab(/^等你处理/);
  expect(panel()).toContain(detail);
  expect(panel()).toContain("agent 里现有的那份不动，也不会删");
  expect(panel()).not.toContain("接受后");
  expect(screen.queryByRole("button", { name: "接受" })).toBeNull();
  await click("去知识库改");
  await screen.findByRole("heading", { level: 1, name: "知识库" });
});

test("A note that cannot be read says since when, who changed it and what the agent has meanwhile", async () => {
  const detail = "笔记「habits」这一版先不写进 agent：第 2 行不合 YAML 的写法";
  const at = (day: number) => Date.UTC(2026, 10, day, 4) / 1000;
  const note = (id: string, more: object) => ({
    ...HELD,
    item: `claude-code:always:${id}`,
    key: { target: "claude-code", slot: "always", id },
    class: "pause",
    reasons: [{ reason: "unreadable" }],
    effects: [{ kind: "unknown", detail }],
    broken: { commit: "bad0001", at: at(20), outside: true },
    ...more,
  });
  answers["sync.held"] = lists({
    held: [
      note("habits", {
        kept: { commit: "0ld0001", at: at(7) },
        with: ["codex:always:habits"],
      }),
      note("fresh", { base: null, kept: null }),
      note("mine", {
        broken: { commit: "bad0002", at: at(21), outside: false },
        kept: { commit: "0ld0002" },
      }),
    ],
  });
  await open();
  await tab(/^等你处理/);
  const [old, fresh, mine] = screen.getAllByRole("article");
  expect(old.textContent).toContain(detail);
  expect(old.textContent).toContain("agent 里现有的那份不动，也不会删");
  expect(old.textContent).toMatch(/这一版是 2026年11月20日.* 存进知识库的/);
  expect(old.textContent).toContain("在网页上或者直接用 Git 改的");
  expect(old.textContent).toContain("记录里没有写是哪台电脑");
  // Nothing can be accepted, so nothing goes with it either.
  expect(old.textContent).not.toContain("一起接受");
  expect(old.textContent).toMatch(/还在用 2026年11月7日.* 的旧版/);
  // Which commit is only for who looks for it.
  const fold = old.querySelector("details.fold")!;
  expect(fold.hasAttribute("open")).toBe(false);
  expect(fold.textContent).toContain("notes/habits.md");
  expect(fold.textContent).toContain("bad0001");
  expect(fold.textContent).toContain("0ld0001");
  expect(fresh.textContent).toContain("agent 里先没有这一篇");
  expect(fresh.textContent).not.toContain("现有的那份不动");
  expect(mine.textContent).toContain("是用 Continuo 存的");
  expect(mine.textContent).toContain("还在用原来的旧版");
  expect(screen.queryByRole("button", { name: "接受" })).toBeNull();
});

const SCRIPT = { reason: "effect", kind: "executable_content" };
const STOPPED = {
  agent: "claude-code",
  reason: "version_unknown",
  what: "认不出 Claude Code 的版本",
  next: "只找 ~/.local/bin、/opt/homebrew/bin 和 /usr/local/bin。装在别处的，放一个链接。",
};

test("An entry that waits for its agent says which one and what to do, and offers nothing to turn down", async () => {
  const waiting = (id: string) => ({
    ...HELD,
    item: `claude-code:skill:${id}`,
    key: { ...HELD.key, id },
    class: "pause",
    reasons: [{ reason: "version_unknown" }],
    effects: [],
  });
  answers["sync.held"] = lists({
    held: [
      waiting("one"),
      { ...waiting("two"), reasons: [...waiting("two").reasons, SCRIPT] },
      HELD,
    ],
    stopped: [{ ...STOPPED, target: "claude-code" }],
  });
  await open();
  // Only what somebody can decide is counted as waiting for them.
  await screen.findByText("1 项改动等你确认，本机还在用原来的版本");
  await screen.findByText("2 项改动因为 agent 的版本先不写，不用你确认");
  expect(screen.getByRole("tab", { name: "等你处理 (1)" })).toBeTruthy();
  await tab(/^等你处理/);
  expect(screen.getAllByText(/^认不出 Claude Code 的版本/)).toHaveLength(1);
  expect(panel()).toContain("只找 ~/.local/bin");
  expect(panel()).toContain("内容没有问题");
  expect(panel()).toContain("2 项，不用你确认");
  const [other, one, two] = screen.getAllByRole("article");
  for (const card of [one, two]) {
    expect(within(card).queryAllByRole("button")).toHaveLength(0);
    expect(card.textContent).toContain("现在不用你决定");
    expect(card.textContent).toContain("认不出这个 agent 的版本");
    expect(card.textContent).not.toContain("判断不了安不安全");
  }
  // What runs something is never promised to be written by itself.
  expect(one.textContent).toContain("就会自动写入");
  expect(two.textContent).toContain("之后会先问你");
  expect(two.textContent).not.toContain("自动写入");
  expect(within(other).getByRole("button", { name: "接受" })).toBeTruthy();
  expect(
    within(other).getByRole("button", { name: "不要这次改动" }),
  ).toBeTruthy();
});

test("Nothing is counted before the list says what each entry waits for", async () => {
  const version = { reasons: [{ reason: "no_answer" }] };
  const second = { ...HELD, ...version, item: "claude-code:skill:other" };
  answers["sync.status"] = status({ held: [HELD.item, second.item] });
  let read = (_: unknown) => {};
  answers["sync.held"] = () => new Promise((done) => (read = done));
  await open();
  const quiet = () => {
    screen.getByRole("tab", { name: "等你处理" });
    expect(panel()).not.toMatch(/等你确认|等你决定|先不写|\d+ 项改动/);
  };
  quiet();
  await tab(/^等你处理/);
  quiet();
  expect(panel()).toContain("正在读取");
  await act(async () => read(lists({ held: [HELD, second] })));
  screen.getByRole("tab", { name: "等你处理 (1)" });
  expect(panel()).toContain("1 项，不用你确认");
  // The way to have the version asked again.
  await click("去再同步一次");
  await screen.findByText("1 项改动等你确认，本机还在用原来的版本");
  expect(panel()).toContain("1 项改动因为 agent 的版本先不写");
});

test("What an agent may read by itself is not said to be kept from it", async () => {
  const straight = {
    kind: "visibility_expansion",
    detail:
      "Codex 直接读着知识库文件夹：它读的 ~/.codex/skills/git-flow 经链接指到 ~/library/skills/git-flow。它已经读到新内容，不等这里确认",
  };
  const OLD = "本机还在用原来的版本";
  const KEPT = "这些改动不会写到 agent 里";
  answers["sync.status"] = status({ held: [HELD.item] });
  for (const [effects, kept] of [
    [[straight], false],
    [HELD.effects, true],
  ] as const) {
    answers["sync.held"] = lists({ held: [{ ...HELD, effects }] });
    cleanup();
    await open();
    await tab(/^等你处理 \(1\)/);
    await screen.findByText(/1 项改动等你确认/);
    expect(panel().includes(OLD)).toBe(kept);
    expect(panel().includes(KEPT)).toBe(kept);
    expect(panel().includes("Continuo 不写这些改动")).toBe(!kept);
    expect(panel().includes("它已经读到新内容")).toBe(!kept);
  }
});

test("A list that cannot be read is said without a number", async () => {
  answers["sync.status"] = status({ held: [HELD.item] });
  answers["sync.held"] = new No("io_error");
  await open();
  await screen.findByText("有改动还没有写进 agent，是什么原因现在读不到");
  screen.getByRole("tab", { name: "等你处理" });
  expect(panel()).not.toContain("等你确认");
});

test("A version, a place and one change of code are three different things", async () => {
  const one = (target: string, more: Partial<Held>): Held => ({
    ...{ ...HELD, ...more },
    item: `${target}:skill:git-flow`,
    key: { ...HELD.key, target },
  });
  const code = [one("codex", {}), one("claude-code", {})];
  const held = [
    ...code,
    one("hermes", { reasons: [{ reason: "version_unsupported" }] }),
    // Both: the place comes first, a version is only asked for where it can be used.
    one("codex/work", {
      class: "pause",
      reasons: [{ reason: "no_answer" }],
      unreachable: AWAY,
    }),
  ];
  const change = {
    items: code.map(({ item }) => ({ item, version: "v" })),
    ...{ together: [], connections: [], skills: ["git-flow"] },
    targets: ["codex", "claude-code"],
    files: { total: 1, paths: ["skills/git-flow/run.sh"] },
  };
  answers["sync.status"] = status({ held: held.map((h) => h.item) });
  answers["sync.held"] = lists({ held, code_changes: [change] });
  answers["sync.run"] = {
    ...{ remote: "r", pushed: true },
    apply: { applied: [], held, code_changes: [change] },
  };
  await open();
  const said = "有 1 处改动等你决定（共 2 项）";
  await screen.findByText(new RegExp(`^${said}`));
  expect(panel()).toContain("1 项改动因为 agent 的版本先不写");
  await click("立即同步");
  expect(panel()).toContain("有 1 处改动没有自动应用（共 2 项）");
  await tab(/^等你处理 \(1\)$/);
  const part = (name: string) => screen.getByRole("region", { name });
  expect(part("等你确认").textContent).toContain("要决定 1 次，共 2 项");
  expect(part("因为版本，先不写").textContent).toContain("1 项，不用你确认");
  expect(part("先停着").textContent).toContain("1 项，不用你确认");
});

const AWAY = {
  target: "claude-code",
  agent: "claude-code",
  path: "~/.claude/skills",
  reason: "没有权限读这个目录；改回权限就能继续",
};
test.each([
  ["place", { unreachable: AWAY }, "先停着", AWAY.reason],
  [
    "version",
    { reasons: [{ reason: "version_unknown" }] },
    "因为版本，先不写",
    "codex 的版本现在不能用",
  ],
] as const)(
  "Connections that run one copy of the code wait together for the %s of one of them",
  async (_, why, title, said) => {
    const one = (target: string, more: Partial<Held> = {}): Held => ({
      ...{ ...HELD, ...more },
      item: `${target}:mcp:crane`,
      key: { target, slot: "mcp", id: "crane" },
    });
    const held = [one("codex", why as Partial<Held>), one("hermes")];
    const items = held.map((h) => h.item);
    answers["sync.status"] = status({ held: items });
    answers["sync.held"] = lists({
      held,
      code_changes: [
        {
          items: items.map((item) => ({ item, version: "v" })),
          ...{ together: [items], connections: ["crane"], skills: [] },
          targets: ["codex", "hermes"],
          files: { total: 1, paths: ["skills/git-flow/run.sh"] },
        },
      ],
    });
    await open();
    await tab(/^等你处理$/);
    const part = screen.getByRole("region", { name: title });
    expect(part.textContent).toContain("2 项，不用你确认");
    const card = within(part).getByRole("article");
    expect(card.textContent).toContain("先停着，现在不用你决定");
    expect(card.textContent).toContain(said);
    expect(card.textContent).toContain("只能一起换");
    expect(within(card).queryAllByRole("button")).toHaveLength(0);
    expect(panel()).not.toMatch(/等你确认|等你决定/);
  },
);

const LAYOUT = [{ reason: "layout" }];
const layoutChange = (more: Partial<Held>): Held => ({
  ...HELD,
  version: "v1",
  effects: [],
  changes: [],
  reasons: LAYOUT,
  ...more,
});

test("A landing that got another folder is no empty difference, and is accepted whole", async () => {
  const reasons = [{ reason: "effect", kind: "layout_change" }, ...LAYOUT];
  const same = "b".repeat(64);
  answers["sync.held"] = lists({
    held: [
      layoutChange({ reasons, candidate: same }),
      layoutChange({
        reasons,
        item: "claude-code:always:rules",
        changes: [{ path: "notes/rules.md", change: "modify", diff: "+new" }],
      }),
    ],
  });
  answers["sync.decide"] = new Ask({ applied: [HELD.key] });
  await open();
  await tab(/^等你处理/);
  const [moved, both] = screen.getAllByRole("article");
  expect(moved.textContent).toContain(
    "换了位置，内容没变。接受后会写到新的目录，原来那里的会移除。",
  );
  // A service that does not say `with` yet: the changes of the layout go together.
  expect(moved.textContent).toContain("会一起接受另外 1 项");
  expect(moved.textContent).toContain("「rules」");
  expect(moved.textContent).not.toMatch(/看不到|不显示/);
  expect(both.textContent).toContain("换了位置，内容也有新版本");
  expect(both.textContent).toContain("+new");
  await click("接受", within(moved));
  await click("去确认");
  expect(panel()).toContain("接受了，已经写到新的目录");
});

test("What several landings share is accepted together, and named before and after", async () => {
  const item = "codex:skill:fold";
  const own = ["a", "b", "c", "d", "e"].map((id) => `codex:skill:${id}`);
  const shared = ["codex/work:skill:fold", "codex/home:skill:fold"];
  const key = { target: "codex", slot: "skill" as const, id: "fold" };
  answers["sync.held"] = lists({
    held: [
      layoutChange({ item, key, with: [...own, ...shared] }),
      layoutChange({ with: [] }),
    ],
  });
  // What was really accepted is what is said afterwards.
  answers["sync.decide"] = new Ask({ applied: [key], with: [shared[0]] });
  await open();
  await tab(/^等你处理/);
  const [card, alone] = screen.getAllByRole("article");
  expect(card.textContent).toContain("会一起接受另外 7 项");
  const rows = within(card)
    .getAllByRole("listitem")
    .map((row) => row.textContent);
  expect(rows).toContainEqual(expect.stringMatching(/「a」「b」「c」等 5 项$/));
  expect(rows).toContainEqual(expect.stringMatching(/^codex\/work「fold」$/));
  expect(rows).toContainEqual(expect.stringMatching(/^codex\/home「fold」$/));
  // An empty list is an answer: nothing else goes with it.
  expect(alone.textContent).not.toContain("一起接受");
  await click("接受", within(card));
  await click("去确认");
  expect(panel()).toContain("一起接受的还有：codex/work 的「fold」。");
});

test("A landing that left is removed from the agent only, and a folder with other files stays", async () => {
  answers["sync.held"] = lists({
    held: [
      layoutChange({
        item: "claude-code:always:rules",
        candidate: null,
        changes: [{ path: "notes/rules.md", change: "remove", diff: "-old" }],
      }),
      layoutChange({
        candidate: null,
        kept_packages: [
          {
            path: "/Users/x/.claude/skills/git-flow",
            entry: "git-flow",
            targets: ["claude-code"],
            files: [
              {
                path: "/Users/x/.claude/skills/git-flow/mine.txt",
                reason: "foreign",
              },
              {
                path: "/Users/x/.claude/skills/git-flow/SKILL.md",
                reason: "edited",
              },
            ],
          },
        ],
      }),
    ],
  });
  answers["sync.decide"] = new Ask({ applied: [HELD.key] });
  await open();
  await tab(/^等你处理/);
  const [text, skill] = screen.getAllByRole("article");
  expect(text.textContent).toContain(
    "接受后会从这个 agent 里移除。知识库不受影响。",
  );
  expect(skill.textContent).toContain("文件夹整个留在本机，不会移除");
  expect(skill.textContent).not.toMatch(/会从本机删除|要移除的内容/);
  expect(skill.textContent).toContain("mine.txt 不是 Continuo 写的");
  expect(skill.textContent).toContain("SKILL.md 被手改过");
  await click("接受", within(skill));
  await click("去确认");
  expect(panel()).toContain("文件夹整个留在本机，没有移除");
});

const CODE_ROWS = [
  ["claude-code", "mcp", "crane"],
  ["codex", "mcp", "crane"],
  ["claude-code", "skill", "fold"],
].map(([target, slot, id], n): Held => ({
  ...HELD,
  item: `${target}:${slot}:${id}`,
  key: { target, slot: slot as "mcp" | "skill", id },
  version: `v${n}`,
  changes:
    slot === "skill"
      ? [{ path: "scripts/run.sh", change: "modify", diff: "+echo new" }]
      : [],
}));
const CODE_CHANGE = {
  items: CODE_ROWS.map(({ item, version }) => ({ item, version })),
  together: [["claude-code:mcp:crane", "codex:mcp:crane"]],
  connections: ["crane"],
  skills: ["fold"],
  targets: ["claude-code", "codex"],
  files: {
    total: 60,
    paths: Array.from({ length: 50 }, (_, n) => `library/code/${n}.sh`),
  },
};
const codeChange = () => {
  answers["sync.held"] = lists({
    held: [HELD, ...CODE_ROWS],
    code_changes: [CODE_CHANGE],
  });
  answers["sync.status"] = status({
    held: [HELD, ...CODE_ROWS].map((h) => h.item),
  });
};
const codeCard = () =>
  within(screen.getByRole("article", { name: "同一处代码变化" }));

test("What one change of code stopped is one card and one answer", async () => {
  codeChange();
  answers["sync.decide"] = new Ask({
    items: CODE_CHANGE.items,
    applied: CODE_ROWS.map((h) => h.key),
    with: [],
  });
  await open();
  // Two decisions, not the four rows behind them.
  screen.getByRole("tab", { name: "等你处理 (2)" });
  await tab(/^等你处理/);
  expect(panel()).toContain("要决定 2 次，共 4 项");
  expect(screen.getAllByRole("article")).toHaveLength(2);
  const card = codeCard();
  const said = screen.getByRole("article", {
    name: "同一处代码变化",
  }).textContent;
  expect(said).toContain("变了 60 个文件");
  expect(said).toContain("还有 54 个");
  expect(said).toContain("这里只列前 50 个");
  expect(said).toMatch(/会用到的连接crane/);
  expect(said).toMatch(/会用到的技能fold/);
  expect(said).toContain("在这 2 个落点上");
  expect(said).toContain("+echo new");
  await click("看过了，全部接受", card);
  await click("去确认");
  expect(made("sync.decide")).toHaveLength(1);
  expect(confirmed("sync.decide")).toHaveLength(1);
  expect(made("sync.decide")[0].params).toEqual({
    items: CODE_CHANGE.items,
    decision: "accept",
  });
});

test("Entries of the same landings are one row in the record, with the landings behind it", async () => {
  const at = (entry: string, ...targets: string[]) =>
    targets.map((target) => `${target}:${entry}`);
  answers["sync.held"] = lists({
    records: [
      {
        id: "r1",
        at: 1_797_000_000,
        kind: "confirmed",
        entries: [
          ...at("mcp:crane", "claude-code", "codex"),
          // The order of the landings does not matter.
          ...at("mcp:kite", "codex", "claude-code"),
          ...at("skill:fold", "claude-code"),
        ],
        changes: [],
        undo: null,
      },
    ],
  });
  await open();
  await tab(/^记录/);
  const [card] = screen.getAllByRole("article");
  const [both, one, ...more] = within(card).getAllByRole("listitem");
  expect(more).toHaveLength(0);
  const fold = both.querySelector("details")!;
  expect(fold.open).toBe(false);
  expect(fold.querySelector("summary")!.textContent).toMatch(
    /crane.*kite.*2 个落点/,
  );
  expect(fold.textContent).toMatch(/Claude Code.*codex/i);
  expect(one.querySelector("details")).toBeNull();
  expect(one.textContent).toMatch(/fold.*Claude Code/i);
});

test.each([
  ["都不要", "revoke"],
  ["先不决定", "defer"],
])("The whole change can also be answered with %s", async (name, decision) => {
  codeChange();
  answers["sync.decide"] = { items: CODE_CHANGE.items, decision };
  await open();
  await tab(/^等你处理/);
  await click(name, codeCard());
  expect(made("sync.decide")[0].params).toEqual({
    items: CODE_CHANGE.items,
    decision,
  });
});

test("What runs the same copy of the code is one box, the rest can be answered apart", async () => {
  codeChange();
  answers["sync.decide"] = new Ask({ applied: [CODE_ROWS[0].key] });
  await open();
  await tab(/^等你处理/);
  await click("分开处理…", codeCard());
  const accept = (n: number) =>
    codeCard().getByRole<HTMLButtonElement>("button", {
      name: `接受选中的 ${n} 项`,
    });
  expect(accept(0).disabled).toBe(true);
  expect(panel()).toContain("它们用的是同一份代码，只能一起决定");
  // One for the connection at both places; the skill, and its only place.
  expect(codeCard().getAllByRole("checkbox")).toHaveLength(3);
  await act(async () =>
    fireEvent.click(codeCard().getByRole("checkbox", { name: /crane/ })),
  );
  expect(panel()).toContain("没选的继续用旧代码，还会留在这里等你决定");
  await click("接受选中的 2 项", codeCard());
  expect(made("sync.decide")[0].params).toEqual({
    items: CODE_CHANGE.items.slice(0, 2),
    decision: "accept",
  });
  await click("去确认");
  expect(panel()).toContain("接受了 2 项，已经换成新代码");
  expect(panel()).toContain("其余 1 项继续用旧代码，还在等你决定");
});

test("A skill taken at some of its places only is half ticked", async () => {
  codeChange();
  const [first, second] = CODE_ROWS;
  answers["sync.held"] = lists({
    held: CODE_ROWS,
    code_changes: [{ ...CODE_CHANGE, together: [] }],
  });
  await open();
  await tab(/^等你处理/);
  await click("分开处理…", codeCard());
  const boxes = codeCard().getAllByRole<HTMLInputElement>("checkbox");
  expect(first.key.id).toBe(second.key.id);
  await act(async () => fireEvent.click(boxes[1]));
  expect([boxes[0].checked, boxes[0].indeterminate]).toEqual([false, true]);
});

test("With nothing to answer apart there is no button for it, and other changes are shown", async () => {
  const rows = CODE_ROWS.slice(0, 2).map((row): Held => ({
    ...row,
    reasons: [{ reason: "effect", kind: "mcp_connection" }],
    changes: [
      { path: "mcp/crane.toml", change: "modify", diff: "+args = [2]" },
    ],
  }));
  answers["sync.held"] = lists({
    held: rows,
    code_changes: [
      {
        ...CODE_CHANGE,
        items: rows.map(({ item, version }) => ({ item, version, more: true })),
        skills: [],
      },
    ],
  });
  await open();
  await tab(/^等你处理/);
  expect(codeCard().queryByRole("button", { name: /分开处理/ })).toBeNull();
  // The same at both landings: once.
  expect(codeCard().getAllByText("crane 除了代码，还有别的要看")).toHaveLength(
    1,
  );
  expect(panel()).toContain("MCP 的连接方式变了");
  expect(panel()).toContain("+args = [2]");
});

const DECLINED = {
  ...CODE_CHANGE,
  at: 1_797_000_000,
  by: "revoke" as const,
  record: null,
};
const turnedDown = () => {
  const { files: _, ...here } = DECLINED;
  answers["sync.status"] = status({ held: [], declined: [here] });
  answers["sync.held"] = lists({
    declined: [DECLINED],
    pins: DECLINED.items.map(({ item }) => ({ item, record: "", at: 1 })),
  });
};
test("Code that was turned down stays in sight, is not counted, and is asked again at once", async () => {
  turnedDown();
  answers["sync.unpin"] = new Ask({ code_changes: [CODE_CHANGE] });
  await open();
  expect(panel()).toContain("这处代码你选了不要，还在用旧的：crane、fold");
  // Entry by entry it cannot be taken back.
  await tab(/^记录/);
  expect(screen.queryByRole("button", { name: "恢复跟随" })).toBeNull();
  expect(panel()).toContain("这几项不能单独恢复，要一起重新决定");
  await click("重新决定");
  const card = within(
    screen.getByRole("article", { name: "还在用旧代码的一处" }),
  );
  await click("重新决定", card);
  await click("去确认");
  expect(confirmed("sync.unpin")).toHaveLength(1);
  expect(made("sync.unpin")[0].params).toEqual({ items: DECLINED.items });
  expect(panel()).toContain("回到「等你确认」里了");
});

test("A write that stopped halfway is the first thing on the overview", async () => {
  const cut = (changed: number) =>
    status({
      interrupted: { method: "sync.run", changed },
      notices: [{ record: "r1", at: 1, entries: [HELD.item] }],
    });
  answers["sync.status"] = cut(0);
  await open();
  const first = () => document.querySelector(".sync-todo")!;
  expect(first().textContent).toContain(
    "上次「同步」写到一半停了，下次同步会先把它收好",
  );
  expect(panel()).toContain("上次写到一半停了，要先收好");
  cleanup();

  answers["sync.status"] = cut(2);
  await open();
  expect(first().textContent).toContain(
    "有 2 个文件后来又被改过，要你看过再决定",
  );
  await click("去本机应用", within(first() as HTMLElement));
  await screen.findByRole("heading", { level: 1, name: "本机应用" });
});

test("A record that cannot be read is named first on the overview, with what to do", async () => {
  const file = "~/.config/continuo/state/writer/journal.json";
  answers["sync.status"] = status({
    damaged: {
      message: `上一次写入停在半路，它的记录读不了：${file}。它读得了以前，不会再往 agent 的文件里写新内容`,
      file,
      next: "从备份放回这个文件，再同步一次。没有备份就先留着它，不要删",
    },
    notices: [{ record: "r1", at: 1, entries: [HELD.item] }],
  });
  // Nothing that needs the record is answered.
  answers["local.status"] = new No("journal_pending");
  await open();
  const group = screen.getByRole("group", { name: "读不了的记录" });
  expect(group.textContent).toContain(file);
  expect(group.textContent).toContain("没有备份就先留着它，不要删。");
  expect(
    group.compareDocumentPosition(document.querySelector(".sync-todo")!),
  ).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(panel()).toContain("有一份记录读不了，先不写新内容");
  expect(panel()).not.toContain("原生文件已写");
});

test("Where it cannot be asked again right away, the page says to sync first", async () => {
  turnedDown();
  answers["sync.unpin"] = { items: DECLINED.items, code_changes: null };
  await open();
  await tab(/^等你处理/);
  await click(
    "重新决定",
    within(screen.getByRole("article", { name: "还在用旧代码的一处" })),
  );
  expect(panel()).toContain("点「立即同步」，它才会回到「等你确认」里");
});

test("A change that got a new version meanwhile is read again before it is answered", async () => {
  codeChange();
  answers["sync.decide"] = new No("invalid_params", {
    items: [CODE_CHANGE.items[0].item],
  });
  await open();
  await tab(/^等你处理/);
  const read = made("sync.held").length;
  await click("看过了，全部接受", codeCard());
  expect(made("sync.held").length).toBeGreaterThan(read);
  expect(made("sync.decide")).toHaveLength(1);
});

const side = (path: string, text: string) => ({
  deleted: false,
  files: [{ path, text }],
});
const CONFLICTS: Conflict[] = [
  {
    entry: "notes/identity",
    version: "seen",
    local: side("notes/identity.md", "mine\u202e"),
    remote: side("notes/identity.md", "theirs"),
  },
  {
    entry: "skills/git-flow",
    version: "seen",
    local: { deleted: true, files: [] },
    remote: {
      deleted: false,
      files: [
        { path: "skills/git-flow/x.bin", unavailable: "binary" },
        {
          path: "skills/git-flow/y.md",
          text: "head",
          unavailable: "too_large",
        },
      ],
    },
  },
];
const conflicted = (stamp: string) =>
  status({
    conflicts: ["notes/identity", "skills/git-flow"],
    source: { stamp },
  });

test("Conflicts are shown side by side and sent together once all are chosen", async () => {
  answers["sync.status"] = conflicted("s1");
  answers["sync.held"] = lists({ conflicts: CONFLICTS });
  answers["sync.resolve"] = new Ask(REPORT);
  await open();
  await tab(/^等你处理 \(2\)/);
  expect(panel()).toContain("mine\\u{202e}");
  expect(panel()).toContain("这一边把它删掉了");
  expect(panel()).toContain("这不是文本文件");
  expect(panel()).toContain("没有显示全");
  const [first, second] = screen.getAllByRole("group");
  const merge = () =>
    screen.getByRole("button", {
      name: "按选好的合并",
    }) as HTMLButtonElement;
  const pick = (where: HTMLElement, name: string) =>
    act(async () =>
      fireEvent.click(within(where).getByRole("radio", { name })),
    );
  await pick(first, "留这台电脑的");
  expect(merge().disabled).toBe(true);
  expect(panel()).toContain("还有 1 项没选");
  await pick(second, "留私有仓的");
  await click("按选好的合并");
  await click("去确认");
  expect(confirmed("sync.resolve")[0].params).toEqual({
    entry: "notes/identity",
    choice: "local",
    others: { "skills/git-flow": "remote" },
    version: "seen",
  });
  expect(panel()).toContain("按你选的合好了。已经推到私有仓");
});

test("Long texts show where they differ, and all of it when asked", async () => {
  const text = (change: string) =>
    [
      ...Array.from({ length: 12 }, (_, n) => `第 ${n} 行`),
      change,
      "最后",
    ].join("\n");
  const same = { path: "skills/fold/SKILL.md", text: "一样的" };
  answers["sync.status"] = status({ conflicts: ["skills/fold"] });
  answers["sync.held"] = lists({
    conflicts: [
      {
        entry: "skills/fold",
        local: {
          deleted: false,
          files: [same, { path: "skills/fold/a.md", text: text("先写测试") }],
        },
        remote: {
          deleted: false,
          files: [
            same,
            { path: "skills/fold/a.md", text: text("先写\n文档") },
            { path: "skills/fold/b.md", text: "多出来的" },
          ],
        },
      },
    ],
  });
  answers["library.list"] = {
    entries: [
      { kind: "skill", id: "fold", title: "折页", sets: [], layouts: [] },
    ],
  };
  await open();
  await tab(/^等你处理/);
  const mine = () => sideText(/^折页/, "留这台电脑的")!;
  const marked = () =>
    [...group(/^折页/).querySelectorAll("mark")].map((m) => m.textContent);
  expect(marked()).toEqual(["先写测试", "先写", "文档"]);
  expect(mine()).toContain("⋯ 10 行两边一样");
  expect(mine()).toContain("第 10 行");
  expect(mine()).not.toContain("第 3 行");
  expect(mine()).toContain("这个文件两边一样");
  expect(sideText(/^折页/, "留私有仓的")).toContain("只有这一边有这个文件");

  await click("展开看全文");
  expect(mine()).toContain("第 3 行");
  expect(mine()).toContain("一样的");
  expect(marked()).toEqual(["先写测试", "先写", "文档"]);
  await click("只看不同的地方");
  expect(mine()).not.toContain("第 3 行");
});

test("What waits and what conflicts is called by its name; two of one name keep the ID", async () => {
  answers["sync.status"] = status({
    held: [HELD.item],
    conflicts: ["notes/identity"],
  });
  answers["sync.held"] = lists({ held: [HELD], conflicts: [CONFLICTS[0]] });
  answers["library.list"] = {
    entries: [
      {
        kind: "skill",
        id: "git-flow",
        title: "提交流程",
        sets: [],
        layouts: [],
      },
      { kind: "note", id: "identity", title: "身份", sets: [], layouts: [] },
      {
        kind: "note",
        id: "identity-old",
        title: "身份",
        sets: [],
        layouts: [],
      },
    ],
  };
  await open();
  await tab(/^等你处理/);
  screen.getByRole("article", { name: "提交流程" });
  group(/^身份（identity）/);
  expect(panel()).not.toContain("git-flow");
});

const set = (id: string, title: string) => ({ id, title });
const group = (name: string | RegExp) => screen.getByRole("group", { name });
const sideText = (name: string | RegExp, side: string) =>
  within(group(name)).getByRole("radio", { name: side }).closest(".inset")!
    .textContent;

test("What each choice does to the sets is said before choosing", async () => {
  const [both, deleted] = CONFLICTS;
  answers["sync.status"] = status({
    conflicts: ["notes/identity", "skills/git-flow", "sets/trip"],
    source: { stamp: "s1" },
  });
  answers["sync.held"] = lists({
    conflicts: [
      {
        ...both,
        local: { ...both.local, sets: [set("common", "共用")] },
        remote: { ...both.remote, sets: [] },
        keep: null,
      },
      {
        ...deleted,
        local: { ...deleted.local, sets: [] },
        remote: {
          ...deleted.remote,
          sets: [set("common", "共用"), set("extra", "新加的")],
        },
        keep: {
          back: [set("common", "共用")],
          gone: [set("trip", "出差"), set("lost", "旧的")],
          replaced: [{ ...set("work", "工作"), by: "shelving" }],
        },
      },
      {
        entry: "sets/trip",
        version: "seen",
        local: { deleted: true, files: [], sets: [] },
        remote: { ...side("sets/trip.toml", "x"), sets: [] },
        keep: null,
      },
    ],
  });
  await open();
  await tab(/^等你处理/);
  const mine = "留这台电脑的";
  const theirs = "留私有仓的";
  expect(sideText("identity 文字", mine)).toContain(
    "现在用在这些组合里：「共用」",
  );
  expect(sideText("identity 文字", theirs)).toContain("现在没有组合在用它");
  expect(panel()).not.toContain("选这一边：留下它。现在");
  expect(sideText("git-flow 技能", mine)).toContain(
    "选这一边：删掉它，并从这些组合里去掉：「共用」、「新加的」。",
  );
  const kept = () => sideText("git-flow 技能", theirs);
  expect(kept()).toContain("放回这些组合：「共用」");
  expect(kept()).toContain("要用就自己加到别的组合：「出差」、「旧的」");
  expect(kept()).toContain("组合「工作」里已经改用「shelving」");
  for (const id of ["common", "extra", "trip", "work"])
    expect(kept()).not.toContain(id);
  expect(group("trip 组合").textContent).not.toMatch(/组合里|没有组合/);
  // A set that is kept as well is no longer one that is gone.
  await act(async () =>
    fireEvent.click(
      within(group("trip 组合")).getByRole("radio", { name: theirs }),
    ),
  );
  expect(kept()).toContain("要用就自己加到别的组合：「旧的」");
});

test("An entry no set used says so, and an older service says nothing of sets", async () => {
  answers["sync.status"] = conflicted("s1");
  const [both, deleted] = CONFLICTS;
  answers["sync.held"] = lists({
    conflicts: [
      both,
      {
        ...deleted,
        local: { ...deleted.local, sets: [] },
        remote: { ...deleted.remote, sets: [] },
        keep: { back: [], gone: [], replaced: [] },
      },
    ],
  });
  await open();
  await tab(/^等你处理/);
  expect(screen.getAllByRole("group")[0].textContent).not.toContain("组合");
  expect(panel()).toContain("选这一边：删掉它。");
  expect(panel()).toContain("没有组合用过它，要用就自己加到组合里");
});

test("A choice made for other content does not count", async () => {
  answers["sync.status"] = conflicted("s1");
  answers["sync.held"] = lists({ conflicts: CONFLICTS });
  answers["sync.resolve"] = () => {
    answers["sync.status"] = conflicted("s2");
    return new No("plan_changed");
  };
  await open();
  await tab(/^等你处理/);
  for (const radio of screen.getAllByRole("radio", { name: "留私有仓的" }))
    await act(async () => fireEvent.click(radio));
  await click("按选好的合并");
  // The shared dialog tells it, and asking again would send the choices for the old content.
  expect(screen.getByRole("alertdialog").textContent).toContain(
    "内容和刚才预览的不一样了",
  );
  await click("关闭");
  expect(made("sync.resolve")).toHaveLength(1);
  expect(panel()).toContain("还有 2 项没选");
});

test("Conflicts nobody can see yet cannot be chosen blindly", async () => {
  answers["sync.status"] = conflicted("s1");
  await open();
  await tab(/^等你处理/);
  expect(panel()).toContain("两边各写了什么，这一版还看不到");
  expect(screen.queryByRole("radio")).toBeNull();
  expect(screen.queryByRole("button", { name: "按选好的合并" })).toBeNull();
});

test("Cleanup warns about a damaged landing and points to the local repair", async () => {
  const warning =
    "清理时发现落点 work 的记录读不了，仍保留它可能使用的敏感内容。";
  answers["sync.status"] = status({ cleanup: warning });
  await open();
  expect(panel()).toContain(warning);
  expect(screen.getByRole("button", { name: "去本机应用" })).toBeTruthy();
});

test("Summary, notices and disclosure stay until they are acknowledged", async () => {
  const full = status({
    summary: {
      offline: 9 * 86_400,
      entries: ["always:identity", "skill:git-flow"],
      at: 1_797_000_000,
    },
    notices: [
      { record: "r1", at: 1_797_000_000, entries: ["claude-code:always:x"] },
    ],
    disclosure: ["会话可能继续用旧内容"],
  });
  answers["sync.status"] = full;
  await open();
  expect(panel()).toContain("离线了 9 天，积下 2 项改动");
  expect(panel()).toContain("会话可能继续用旧内容");

  // Leaving the page, or closing the App, does not count as having seen it.
  cleanup();
  await open();
  expect(panel()).toContain("离线了 9 天");
  const kinds = async (name: string, next: Partial<Status>) => {
    answers["sync.acknowledge"] = (_: Params, command: string) => {
      if (command === "api_confirm")
        answers["sync.status"] = {
          ...(answers["sync.status"] as Status),
          ...next,
        };
      return new Ask({});
    };
    await click(name);
    await click("去确认");
    return confirmed("sync.acknowledge").at(-1)!.params;
  };
  expect(await kinds("知道了", { disclosure: null })).toEqual({
    kind: "disclosure",
  });
  expect(panel()).not.toContain("会话可能继续用旧内容");
  await click("去看汇总");
  expect(await kinds("看过了", { summary: null })).toEqual({ kind: "summary" });
  expect(panel()).not.toContain("离线期间积下的改动");
  await tab(/^记录/);
  expect(await kinds("知道了", { notices: [] })).toEqual({ kind: "notices" });
  expect(panel()).not.toContain("你还没看过");
});

test("Every page says that syncing by itself waits for the text, and leads to it", async () => {
  const lines = { disclosure: ["会话可能继续用旧内容"] };
  const note = () => screen.queryByText(/自动同步还没开始/);
  // Without a remote there is nothing to start.
  answers["sync.status"] = status({ ...lines, remote_configured: false });
  await open();
  expect(note()).toBeNull();
  cleanup();

  answers["sync.status"] = status({ ...lines, remote_configured: true });
  await open();
  const nav = screen.getByRole("navigation");
  for (const page of ["知识库", "本机应用"]) {
    await click(page, within(nav));
    expect(note()).toBeTruthy();
    await click("看说明");
    await screen.findByRole("heading", { level: 1, name: "同步" });
    expect(document.activeElement!.textContent).toContain(lines.disclosure[0]);
  }
  // On this very page too, from another tab, more than once.
  for (const _ of [1, 2]) {
    await tab(/^记录/);
    await click("看说明");
    expect(panel()).toContain(lines.disclosure[0]);
    expect(document.activeElement!.textContent).toContain(lines.disclosure[0]);
  }
  expect(made("sync.run")).toHaveLength(0);

  answers["sync.acknowledge"] = (_: Params, command: string) => {
    if (command === "api_confirm")
      answers["sync.status"] = status({
        disclosure: null,
        remote_configured: true,
      });
    return new Ask({});
  };
  expect(panel()).toContain("App 会自己同步");
  await click("知道了");
  await click("去确认");
  expect(note()).toBeNull();
});

test("A pinned entry follows again after confirming", async () => {
  answers["sync.held"] = lists({
    pins: [{ item: HELD.item, record: "", at: 1_797_000_000, undone: "" }],
  });
  answers["sync.unpin"] = new Ask({});
  await open();
  await tab(/^记录/);
  expect(panel()).toContain("不要那次改动");
  await click("恢复跟随");
  await click("去确认");
  expect(confirmed("sync.unpin")[0].params).toEqual({ item: HELD.item });
  expect(panel()).toContain("恢复跟随了");
});

test("An expired encrypted apply explains why undo is unavailable", async () => {
  answers["sync.held"] = lists({
    records: [
      {
        id: "expired",
        kind: "auto",
        at: 1_797_000_000,
        commit: null,
        entries: [HELD.item],
        expired: true,
      },
    ],
  });
  await open();
  await tab(/^记录/);
  expect(panel()).toContain("满 30 天后不能再撤回");
  expect(panel()).not.toContain("撤回…");
});

test("Undoing in the repository too is a choice of its own", async () => {
  answers["sync.held"] = lists({
    records: [
      {
        id: "r1",
        kind: "auto",
        at: 1_797_000_000,
        commit: null,
        entries: [HELD.item],
        undo: null,
      },
    ],
  });
  answers["sync.undo_apply"] = new Ask({});
  await open();
  await tab(/^记录/);
  await click("撤回…");
  expect(made("sync.undo_apply")).toHaveLength(0);
  await click("连仓库一起退回");
  await click("去确认");
  expect(confirmed("sync.undo_apply")[0].params).toEqual({
    record: "r1",
    revert_repository: true,
  });
  expect(panel()).toContain("推上去之后，别的电脑同步时才会跟着退回");
});

test("A pairing code is compared with the new device before approving", async () => {
  answers["device.list"] = {
    recipients: recipients(1, "desk"),
    review: null,
    paused: false,
    this_device: { id: "desk", member: true, key: "keychain" },
    pending: [
      { device: "laptop", pairing_code: "AB12-CD34", fingerprint: "f" },
    ],
  };
  answers["device.approve"] = new Ask({});
  await open();
  await click("去核对");
  expect(panel()).toContain("AB12-CD34");
  expect(panel()).toContain("先走到新设备跟前");
  await click("新设备上也是这个码，批准");
  await click("去确认");
  expect(confirmed("device.approve")[0].params).toEqual({ device: "laptop" });
});

test("Without the list of requests the name is typed and the code checked later", async () => {
  answers["device.list"] = {
    recipients: recipients(1, "desk"),
    review: null,
    paused: false,
  };
  answers["device.approve"] = new Ask({});
  await open();
  await tab(/^设备与密钥/);
  expect(panel()).toContain("有哪些设备在申请，这一版还看不到");
  expect(panel()).toContain("配对码会显示在下一步的确认框里");
  await type("新设备的名字", "laptop");
  await click("去核对配对码");
  await click("去确认");
  expect(confirmed("device.approve")[0].params).toEqual({ device: "laptop" });
});

test("A changed recipient list is compared before it is confirmed", async () => {
  answers["device.list"] = {
    recipients: recipients(1, "desk", "old"),
    review: recipients(2, "desk", "laptop"),
    paused: true,
  };
  answers["device.confirm_recipient"] = new Ask({});
  await open();
  await click("去核对");
  const review = screen
    .getByRole("heading", { name: "核对能解开密钥的设备" })
    .closest("section")!;
  const row = (name: string) =>
    within(review).getByText(name).closest("li")!.textContent;
  expect(row("laptop")).toContain("新加入");
  expect(row("old")).toContain("不在名单里了");
  expect(row("desk")).not.toContain("新加入");
  await click("核对并确认");
  await click("去确认");
  expect(confirmed("device.confirm_recipient")[0].params).toEqual({
    generation: 2,
  });
});

test("Revoking first says what it cannot do, and never offers this machine", async () => {
  answers["device.list"] = {
    recipients: recipients(1, "desk", "laptop"),
    review: null,
    paused: false,
    pending: [],
    this_device: { id: "desk", member: true, key: "file" },
  };
  answers["secret.list"] = {
    published: ["github-token"],
    local_only: [],
    drafts: [],
    paused: false,
  };
  answers["device.revoke"] = new Ask({});
  await open();
  await tab(/^设备与密钥/);
  await click("撤销…");
  expect(made("device.revoke")).toHaveLength(0);
  const group = screen.getByRole("group", { name: "撤销 laptop" });
  expect(group.textContent).toContain("先去 GitHub 收回它的访问权");
  expect(group.textContent).toContain("github-token");
  await click("撤销这台设备");
  await click("去确认");
  expect(confirmed("device.revoke")[0].params).toEqual({ device: "laptop" });
});

test("A new machine makes its key, then shows the code it asked with", async () => {
  answers["device.list"] = {
    recipients: recipients(1, "desk"),
    review: null,
    paused: false,
    pending: [],
    this_device: { id: "laptop", member: false, key: null },
  };
  answers["device.setup"] = new Ask({});
  answers["device.request"] = new Ask({ pairing_code: "AB12-CD34" });
  await open();
  await tab(/^设备与密钥/);
  const ask = () =>
    screen.getByRole("button", { name: "申请加入" }) as HTMLButtonElement;
  expect(screen.queryByRole("button", { name: "申请加入" })).toBeNull();
  await click("存进登录钥匙串");
  answers["device.list"] = {
    ...(answers["device.list"] as object),
    this_device: { id: "laptop", member: false, key: "keychain" },
  };
  await click("去确认");
  expect(confirmed("device.setup")[0].params).toEqual({ backend: "keychain" });
  expect(ask().disabled).toBe(false);
  await click("申请加入");
  await click("去确认");
  expect(panel()).toContain("AB12-CD34");
});

test("Typing a secret goes to the terminal until the App can take it", async () => {
  answers["secret.set"] = new No("needs_local_confirmation", {
    method: "secret.set",
  });
  await open();
  await tab(/^设备与密钥/);
  await type("新密钥的名字", "github-token");
  await click("填写新密钥");
  expect(screen.getByRole("dialog").textContent).toContain("要在终端里做");
  await click("知道了");
  expect(panel()).toContain("这里还没有做任何改动");
  // Read again, it stays until what it is about has changed.
  await click("刷新");
  expect(panel()).toContain("这里还没有做任何改动");
  const list = answers["secret.list"] as { drafts: string[] };
  answers["secret.list"] = { ...list, drafts: ["paper-token"] };
  await click("刷新");
  expect(panel()).toContain("填好了还没发布");
  expect(panel()).not.toContain("这里还没有做任何改动");

  // Once the App has its input, the same button simply works.
  answers["secret.set"] = new Ask({ draft: "github-token" });
  await click("填写新密钥");
  await click("去确认");
  expect(panel()).toContain("github-token 填好了，只在这台电脑上");
});

test("Secrets are released where they are used, or to a chosen landing", async () => {
  const secret = {
    published: ["github-token"],
    local_only: [],
    drafts: ["mail-token"],
    paused: false,
  };
  answers["secret.list"] = secret;
  answers["secret.grant"] = new Ask({});
  answers["secret.publish"] = new Ask({});
  await open();
  await tab(/^设备与密钥/);
  expect(panel()).toContain("哪些密钥已经放行给了谁，这一版还看不到");
  await click("发布");
  await click("去确认");
  expect(confirmed("secret.publish")).toHaveLength(1);
  await click(
    "放行和移除",
    within(screen.getByText("github-token").closest("li")!),
  );
  await type("放行给哪个落点", "claude-code");
  await click("放行");
  await click("去确认");
  expect(confirmed("secret.grant")[0].params).toEqual({
    id: "github-token",
    target: "claude-code",
  });

  answers["secret.list"] = {
    ...secret,
    uses: [
      {
        id: "github-token",
        target: "claude-code",
        entry: "github",
        status: "pending",
      },
    ],
  };
  await click("刷新");
  expect(panel()).not.toContain("这一版还看不到哪些");
  expect(screen.queryByLabelText("放行给哪个落点")).toBeNull();
  await click("放行");
  await click("去确认");
  expect(confirmed("secret.grant")).toHaveLength(2);
});

test("A connection whose change still waits is not offered a release", async () => {
  const use = { id: "github-token", target: "claude-code" };
  answers["secret.list"] = {
    published: ["github-token"],
    local_only: [],
    drafts: [],
    paused: false,
    uses: [
      { ...use, entry: "github", status: "unknown" },
      { ...use, entry: "mirror", status: "granted" },
    ],
  };
  await open();
  await tab(/^设备与密钥/);
  await click(
    "放行和移除",
    within(screen.getByText("github-token").closest("li")!),
  );
  const row = (name: string) => screen.getByText(name).closest("li")!;
  expect(row("github").textContent).toContain("这条连接有改动在等决定");
  expect(row("mirror").textContent).toContain("已放行");
  expect(screen.queryByRole("button", { name: "放行" })).toBeNull();
});

test("Landings that read one place are one row, and one release is for all of them", async () => {
  const all = ["codex", "codex/work", "codex/personal"];
  const uses = (status: string) =>
    all.map((target) => ({
      ...{ id: "github-token", target, entry: "github", status },
      with: all.filter((other) => other !== target),
    }));
  answers["secret.list"] = {
    published: ["github-token"],
    local_only: [],
    drafts: [],
    paused: false,
    uses: [
      ...uses("pending"),
      {
        ...{ id: "github-token", target: "claude-code", entry: "github" },
        ...{ status: "granted", with: [] },
      },
    ],
  };
  answers["secret.grant"] = new Ask({ targets: all });
  await open();
  await tab(/^设备与密钥/);
  await click(
    "放行和移除",
    within(screen.getByText("github-token").closest("li")!),
  );
  const button = screen.getByRole("button", { name: "放行" });
  const row = button.closest("li")!.textContent!;
  expect(row).toContain("读的是同一个文件，放行一次就都能用");
  for (const id of ["work", "personal"]) expect(row).toContain(id);
  expect(panel().split("读的是同一个文件")).toHaveLength(2);
  await click("放行");
  await click("去确认");
  expect(confirmed("secret.grant")).toHaveLength(1);
  expect(confirmed("secret.grant")[0].params.target).toBe("codex");
  expect(panel()).toMatch(
    /可以在这台电脑上给 .*work.*personal.* 用了，已经写进配置文件/,
  );
});

test("A secret still in the file of a landing that left is listed until it is taken back", async () => {
  const left = (id: string, target: string, step: string) => ({
    ...{ id, target, entry: "press", status: "unknown", with: [] },
    manual_steps: [step],
  });
  answers["secret.list"] = {
    published: ["github-token"],
    local_only: [],
    drafts: [],
    paused: false,
    uses: [
      left(
        "github-token",
        "codex/old-desk",
        "连接「press」写在 /tmp/config.toml，这里已经用不到它了，放行过的密钥还在里面。接受移除就一起拿掉",
      ),
      // This one is not even in the library any more.
      left(
        "forgotten",
        "codex/old-desk",
        "现在读不到这个文件，里面可能还有放行过的密钥",
      ),
      {
        ...{ id: "never-set", target: "codex", entry: "github" },
        ...{ status: "pending", with: [] },
      },
    ],
  };
  await open();
  await tab(/^设备与密钥/);
  const row = (id: string) => screen.getByText(id).closest("li")!;
  await click("放行和移除", within(row("github-token")));
  expect(row("github-token").textContent).toContain("codex/old-desk");
  within(row("github-token")).getByText("密钥还在");
  within(row("github-token")).getByRole("button", { name: "收回" });
  within(row("github-token")).getByRole("button", { name: "移除" });

  await click("放行和移除", within(row("forgotten")));
  expect(row("forgotten").textContent).toContain("知识库里没有它");
  within(row("forgotten")).getByText("现在说不准");
  within(row("forgotten")).getByRole("button", { name: "收回" });
  expect(
    within(row("forgotten")).queryByRole("button", { name: "移除" }),
  ).toBeNull();
  expect(screen.queryByText("never-set")).toBeNull();
});

test("Lapsed releases are renewed with one confirmation, and each that failed says why", async () => {
  const row = (entry: string, more: object = {}) => ({
    ...{ target: "codex", with: ["codex/work"], entry, ids: ["github-token"] },
    ...{ because: ["device_list"], new_value: false, message: "设备名单变了" },
    ...more,
  });
  answers["secret.list"] = {
    published: ["github-token"],
    local_only: [],
    drafts: [],
    paused: false,
    uses: [],
    again: [row("press"), row("mirror", { new_value: null }), row("kite")],
    alone: [
      row("post", { ids: ["one", "two"], message: "它的命令变了，要单独核对" }),
    ],
  };
  answers["secret.grant_again"] = new Ask({
    results: [
      { ...row("press"), targets: ["codex", "codex/work"], status: "已放行" },
      {
        ...{ ...row("mirror"), targets: ["codex"], status: "待配置" },
        message: "这个文件上了锁",
      },
    ],
  });
  answers["secret.grant"] = new Ask({ targets: ["codex"] });
  await open();
  await tab(/^设备与密钥/);
  const part = () => screen.getByRole("region", { name: "要放行的连接" });
  expect(part().textContent).toContain("有 4 条连接的放行失效了");
  expect(part().textContent).toContain("设备名单变了");
  // The list cannot tell whether the value is a new one, and does not say that it is not.
  expect(part().textContent!.split("换没换新值还没比过")).toHaveLength(2);
  const boxes = within(part()).getAllByRole<HTMLInputElement>("checkbox");
  // The first one is for all of them.
  expect(boxes.map((box) => box.checked)).toEqual([true, true, true, true]);
  await act(async () => fireEvent.click(boxes[3]));
  expect([boxes[0].checked, boxes[0].indeterminate]).toEqual([false, true]);
  await click("重新放行这 2 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")).toHaveLength(1);
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: ["press", "mirror"].map((entry) => ({ target: "codex", entry })),
  });
  expect(panel()).toContain("重新放行了 1 条，已经写进配置文件");
  expect(
    screen.getByRole("region", { name: "这些没有做成" }).textContent,
  ).toMatch(/的 mirror：这个文件上了锁/);

  // What has to be looked at by itself is released with the ordinary operation, one secret each.
  expect(part().textContent).toContain("它的命令变了，要单独核对");
  await click("重新放行 two");
  await click("去确认");
  expect(confirmed("secret.grant")[0].params).toEqual({
    ...{ id: "two", target: "codex", entry: "post" },
  });
  expect(screen.queryByRole("region", { name: "这些没有做成" })).toBeNull();
});

test("Connections nobody released yet are ticked one by one or all at once, and each says where it goes", async () => {
  const config = "/Users/ann/.codex/config.toml";
  const row = (entry: string, more: object = {}) => ({
    ...{ target: "codex", with: ["codex/work"], entry, ids: ["github-token"] },
    ...{ to: `https://${entry}.invalid/mcp`, before: false, beside: [LINKED] },
    ...{ only_read: ["codex/work"], message: "这台电脑上没有放行它的记录" },
    writes: [`放在请求头 Authorization；密钥写进 ${config}`],
    ...more,
  });
  const list = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    ...{ paused: false, uses: [], again: [], alone: [] },
  };
  const first = [
    row("press"),
    row("mirror", { before: true, message: "以前放行过，退回接管时拿掉了" }),
    row("kite"),
  ];
  answers["secret.list"] = { ...list, first };
  answers["secret.grant_again"] = new Ask({
    results: first.map((r) => ({ ...r, targets: ["codex"], status: "已放行" })),
  });
  await open();
  await tab(/^设备与密钥/);
  const part = () => screen.getByRole("region", { name: "要放行的连接" });
  const boxes = () =>
    within(part())
      .getAllByRole<HTMLInputElement>("checkbox")
      .map((box) => box.checked);
  const tick = (at: number) =>
    act(async () =>
      fireEvent.click(within(part()).getAllByRole("checkbox")[at]),
    );
  expect(part().textContent).toContain("有 3 条连接还没有放行");
  // Only what was released before and says the same as then.
  expect(boxes()).toEqual([false, false, true, false]);
  const press = within(part()).getByText("press").closest("li")!;
  for (const words of [
    "密钥：github-token",
    "交给：https://press.invalid/mcp",
    "写到：放在请求头 Authorization；密钥写进 ~/.codex/config.toml",
    "没有这条连接、但也读得到密钥：codex/work",
    LINKED.replace("/Users/ann/", "~/"),
    "没有放行它的记录",
  ])
    expect(press.textContent).toContain(words);
  await tick(0);
  expect(boxes()).toEqual([true, true, true, true]);
  await tick(3);
  screen.getByRole("button", { name: "放行这 2 条" });

  // One goes somewhere else since: whoever ticked it has not seen that.
  const moved = row("press", { to: "https://other.invalid/mcp" });
  answers["secret.list"] = { ...list, first: [moved, ...first.slice(1)] };
  await click(/^刷新/);
  expect(boxes()).toEqual([false, false, true, false]);
  await tick(1);
  await click("放行这 2 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: ["press", "mirror"].map((entry) => ({ target: "codex", entry })),
  });
  expect(panel()).toContain("放行了 3 条，已经写进配置文件");
});

test("A connection that starts a program is released with the others, once it is known which one gets the secret", async () => {
  const row = (entry: string, more: object = {}) => ({
    ...{ target: "codex", with: [], entry, ids: ["github-token"] },
    ...{ to: null, before: false, beside: [], only_read: [], writes: [] },
    ...{ message: "这台电脑上没有放行它的记录", ...more },
  });
  const program = (command: string, more: object = {}) => ({
    ...{ command, args: [], warnings: [], candidates: [], selected: null },
    ...{ needs_choice: false, fixed: false, error: null, ...more },
  });
  const [brew, local] = ["/opt/homebrew/bin/npx", "/usr/local/bin/npx"];
  const LATER =
    "第 2 个参数 @paper/press：这段代码不归 Continuo 管，它以后变了不会再问你";
  const press = program("npx", {
    ...{ args: ["-y", "@paper/press"], needs_choice: true },
    ...{ warnings: ["npx 会下载并运行代码", LATER] },
    candidates: [brew, local],
  });
  const why = "第 1 个参数 ./press.js 指到知识库里，那里没有这个文件";
  const barred = program("node", { args: ["./press.js"], error: why });
  const use = (entry: string, more: object) => ({
    ...{ id: "github-token", entry, target: "codex", status: "pending" },
    ...more,
  });
  answers["secret.list"] = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    ...{ paused: false, again: [] },
    uses: [
      use("press", { program: press }),
      use("torn", { program: barred, why }),
    ],
    first: [
      row("kite", { to: "https://kite.invalid/mcp", program: null }),
      row("press", { program: press }),
      row("mirror", {
        program: { ...press, args: ["-y", "@paper/mirror"], warnings: [] },
      }),
      row("scan", { program: program("paper-scan", { needs_choice: true }) }),
      row("lamp", {
        program: program("uvx", { candidates: ["/x/uvx"], selected: "/x/uvx" }),
      }),
    ],
    alone: [
      row("post", {
        program: program("/opt/post", { selected: "/opt/post", fixed: true }),
      }),
      row("fold", {
        program: program("deno", {
          ...{ candidates: ["/a/deno", "/b/deno"], selected: "/b/deno" },
        }),
      }),
    ],
  };
  answers["secret.grant_again"] = new Ask({ results: [] });
  answers["secret.grant"] = new Ask({ targets: ["codex"] });
  await open();
  await tab(/^设备与密钥/);
  const part = () => screen.getByRole("region", { name: "要放行的连接" });
  const box = (name: string) =>
    within(part()).getByRole<HTMLInputElement>("checkbox", {
      name: new RegExp(`^${name}`),
    });
  const tick = (name: string) =>
    act(async () => void fireEvent.click(box(name)));
  const fill = (name: string, value: string) =>
    act(
      async () =>
        void fireEvent.change(within(part()).getByLabelText(name), {
          target: { value },
        }),
    );
  // Everything the program gets, and what nobody watches later.
  const said = box("press").closest("li")!.textContent!;
  for (const words of ["-y", "@paper/press", "npx 会下载并运行代码", LATER])
    expect(said).toContain(words);
  expect(["kite", "press", "scan", "lamp"].map((n) => box(n).disabled)).toEqual(
    [false, true, true, false],
  );
  expect(box("lamp").closest("li")!.textContent).toContain("交给：/x/uvx");
  // All of them are those that can go.
  await tick("全选（2 条）");
  screen.getByRole("button", { name: "放行这 2 条" });

  // One command of one landing is one program: chosen once, for both that start it.
  await fill("press 的密钥交给哪个 npx", local);
  expect(
    within(part()).getByLabelText<HTMLSelectElement>(
      "mirror 的密钥交给哪个 npx",
    ).value,
  ).toBe(local);
  expect([box("press").disabled, box("press").checked]).toEqual([false, false]);
  await tick("press");
  const path = "scan 要用的 paper-scan 的完整路径";
  await fill(path, "bin/scan");
  expect(part().textContent).toContain("要写完整路径，以 / 开头");
  expect(box("scan").disabled).toBe(true);
  await fill(path, "/opt/paper/scan");
  await tick("scan");
  await click("放行这 4 条");
  await click("去确认");
  const place = (entry: string, program_path?: string) => ({
    ...{ target: "codex", entry, ...(program_path && { program_path }) },
  });
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: [
      place("kite"),
      place("press", local),
      place("scan", "/opt/paper/scan"),
      place("lamp", "/x/uvx"),
    ],
  });

  // One by one: what the connection names itself is not sent, a choice is.
  const only = (entry: string) =>
    within(within(part()).getByText(entry).closest("li")!);
  await click("重新放行", only("post"));
  await click("去确认");
  await click("fold 换成别的程序", within(part()));
  await fill("fold 的密钥交给哪个 deno", "/a/deno");
  await click("重新放行", only("fold"));
  await click("去确认");
  await click("放行和移除");
  const uses = screen.getByText("放行和移除").closest("li")!;
  const torn = within(uses).getByText("torn").closest("li")!;
  // Said once, and there is no button that would only fail.
  expect(torn.textContent!.split("那里没有这个文件")).toHaveLength(2);
  expect(within(torn).queryByRole("button")).toBeNull();
  await click("放行", within(within(uses).getByText("press").closest("li")!));
  await click("去确认");
  expect(confirmed("secret.grant").map((c) => c.params)).toEqual(
    [place("post"), place("fold", "/a/deno"), place("press", local)].map(
      (params) => ({ id: "github-token", ...params }),
    ),
  );
  expect(panel()).not.toContain("programs.toml");
});

test("A wrong program can be changed at any time, before and after the release", async () => {
  const WRONG = "/opt/wrong/npx";
  const program = (more: object = {}) => ({
    ...{ command: "npx", args: ["@paper/press"], warnings: ["会下载"] },
    ...{ candidates: [WRONG], selected: WRONG, needs_choice: false },
    ...{ fixed: false, error: null, ...more },
  });
  const use = (entry: string, status: string, more: object = {}) => ({
    ...{ id: "github-token", entry, target: "codex", status },
    ...{ with: ["codex/work"], program: program(), ...more },
  });
  const uses = [
    use("press", "pending"),
    use("kite", "granted"),
    use("mirror", "granted"),
    // Another command, a path of its own, and one of a landing that reads something else.
    use("lamp", "granted", { program: program({ command: "uvx" }) }),
    use("post", "granted", { program: program({ fixed: true }) }),
    use("scan", "granted", { target: "hermes", with: [] }),
  ];
  answers["secret.list"] = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    ...{ paused: false, again: [], alone: [], uses },
    first: [
      {
        ...{ target: "codex", with: ["codex/work"], entry: "press" },
        ...{ ids: ["github-token"], message: "没有放行它的记录" },
        ...{ before: true, program: program() },
      },
    ],
  };
  answers["secret.grant"] = new Ask({ targets: ["codex"] });
  await open();
  await tab(/^设备与密钥/);
  const part = () =>
    within(screen.getByRole("region", { name: "要放行的连接" }));
  const box = () =>
    part().getByRole<HTMLInputElement>("checkbox", { name: /^press/ });
  const PATH = "press 要用的 npx 的完整路径";
  const type = (value: string, where = part(), label = PATH) =>
    act(
      async () =>
        void fireEvent.change(where.getByLabelText(label), {
          target: { value },
        }),
    );
  expect(box().checked).toBe(true);
  await click("press 换成别的程序", part());
  // Nothing goes anywhere while it is open, and it says what goes along.
  expect([box().checked, box().disabled]).toEqual([false, true]);
  const said = box().closest("li")!.textContent!;
  expect(said).toContain("这里的 kite、mirror 也用 npx，会一起换成这一个");
  expect(said).toContain("要再重新放行一次");
  expect(said).toContain(`现在用的是 ${WRONG}`);
  await click("press 不换程序了", part());
  expect(part().queryByLabelText(PATH)).toBeNull();
  expect(box().closest("li")!.textContent).toContain(`交给：${WRONG}`);
  // Back is not looked at again.
  expect([box().checked, box().disabled]).toEqual([false, false]);
  await click("press 换成别的程序", part());
  await type("/opt/right/npx");
  await act(async () => void fireEvent.click(box()));
  expect(box().checked).toBe(true);
  // Whoever ticked it has not seen another one.
  await type("/opt/other/npx");
  expect(box().checked).toBe(false);
  await click("press 不换程序了", part());

  // Released already: the same, and it is released again for the other one.
  await click("放行和移除");
  const row = (entry: string) =>
    within(screen.getByText(entry, { selector: "small" }).closest("li")!);
  expect(row("kite").queryByText("会下载")).toBeNull();
  expect(row("kite").queryByRole("button", { name: "重新放行" })).toBeNull();
  expect(
    row("post").queryByRole("button", { name: /换成别的程序/ }),
  ).toBeNull();
  await click("kite 换成别的程序", row("kite"));
  row("kite").getByText("会下载");
  const again = () =>
    row("kite").getByRole<HTMLButtonElement>("button", { name: "重新放行" });
  expect(again().disabled).toBe(true);
  await type(WRONG, row("kite"), "kite 要用的 npx 的完整路径");
  expect(again().disabled).toBe(true);
  await type("/opt/right/npx", row("kite"), "kite 要用的 npx 的完整路径");
  await click("重新放行", row("kite"));
  await click("去确认");
  expect(confirmed("secret.grant")[0].params).toEqual({
    ...{ id: "github-token", target: "codex", entry: "kite" },
    program_path: "/opt/right/npx",
  });
  // What was chosen is what the service says from now on.
  expect(row("kite").queryByLabelText(/完整路径/)).toBeNull();
});

test("A program that cannot be used is changed for another; what is wrong with an argument is only said", async () => {
  const why = "无法读取所选程序来核对内容，请检查文件或另选程序";
  const broken = {
    ...{ command: "npx", args: [], warnings: [], candidates: [] },
    // The service does not call it the chosen one any more.
    ...{ selected: null, needs_choice: true, fixed: false },
    ...{ error: why, error_in: "program" },
  };
  const row = (entry: string, program: object) => ({
    ...{ target: "codex", with: [], entry, ids: ["github-token"], program },
    ...{ message: "连接用的程序换过", before: true, new_value: false },
  });
  const use = (entry: string, program: object) => ({
    ...{ id: "github-token", target: "codex", status: "lapsed", with: [] },
    ...{ entry, program, why },
  });
  const other = (command: string, more: object = {}) => ({
    ...broken,
    ...{ command, ...more },
  });
  answers["secret.list"] = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    paused: false,
    first: [row("press", { ...broken, candidates: ["/a/npx"] })],
    again: [row("kite", other("uvx"))],
    alone: [
      row("mirror", other("deno")),
      row("lamp", other("bun", { error_in: "arguments" })),
    ],
    uses: [
      use("torn", other("node", { error_in: "arguments" })),
      use("own", other("/x/own", { fixed: true })),
      // An older service does not say which.
      use("old", other("ruby", { error_in: undefined })),
      use("scan", other("scan")),
    ],
  };
  answers["secret.grant_again"] = new Ask({ results: [] });
  answers["secret.grant"] = new Ask({ targets: ["codex"] });
  await open();
  await tab(/^设备与密钥/);
  const part = within(screen.getByRole("region", { name: "要放行的连接" }));
  const change = async (entry: string, command: string, where: Where) => {
    where.getByText(`现在不能放行：${why}`);
    await type(`${entry} 要用的 ${command} 的完整路径`, `/b/${entry}`);
    // That was about the other one.
    expect(where.queryByText(`现在不能放行：${why}`)).toBeNull();
  };
  const box = (entry: string) =>
    part.getByRole<HTMLInputElement>("checkbox", {
      name: new RegExp(`^${entry}`),
    });
  for (const [entry, command] of [
    ["press", "npx"],
    ["kite", "uvx"],
  ]) {
    expect([box(entry).disabled, box(entry).checked]).toEqual([true, false]);
    if (entry === "press") await type("press 的密钥交给哪个 npx", "own");
    await change(entry, command, within(box(entry).closest("li")!));
    await act(async () => void fireEvent.click(box(entry)));
  }
  await click("放行这 2 条");
  await click("去确认");
  const place = (entry: string) => ({
    ...{ target: "codex", entry, program_path: `/b/${entry}` },
  });
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: [place("kite"), place("press")],
  });

  const alone = (entry: string) => within(part.getByText(entry).closest("li")!);
  expect(
    alone("mirror").queryByRole("button", { name: "重新放行" }),
  ).toBeNull();
  await change("mirror", "deno", alone("mirror"));
  await click("重新放行", alone("mirror"));
  await click("去确认");
  await click("放行和移除");
  const small = (entry: string) =>
    within(screen.getByText(entry, { selector: "small" }).closest("li")!);
  await change("scan", "scan", small("scan"));
  await click("重新放行", small("scan"));
  await click("去确认");
  expect(confirmed("secret.grant").map((c) => c.params)).toEqual(
    ["mirror", "scan"].map((entry) => ({
      id: "github-token",
      ...place(entry),
    })),
  );
  for (const where of [
    alone("lamp"),
    small("torn"),
    small("own"),
    small("old"),
  ]) {
    where.getByText(`现在不能放行：${why}`);
    expect(where.queryByRole("button", { name: /换成|重新放行/ })).toBeNull();
  }
});

test("Where several are found, another one or a path of one's own can still be taken", async () => {
  const program = {
    ...{ command: "npx", args: [], warnings: [], selected: "/a/npx" },
    ...{ candidates: ["/a/npx", "/b/npx"], needs_choice: false },
    ...{ fixed: false, error: null },
  };
  const row = {
    ...{ target: "codex", with: [], entry: "press", ids: ["github-token"] },
    ...{ message: "没有放行它的记录", before: false, program },
  };
  answers["secret.list"] = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    ...{ paused: false, again: [], alone: [], uses: [], first: [row] },
  };
  answers["secret.grant_again"] = new Ask({
    results: [{ ...row, status: "待配置", message: "没有写" }],
  });
  await open();
  await tab(/^设备与密钥/);
  await click("press 换成别的程序");
  const which = () =>
    screen.getByLabelText<HTMLSelectElement>("press 的密钥交给哪个 npx");
  const pick = (value: string) =>
    act(async () => void fireEvent.change(which(), { target: { value } }));
  expect([...which().options].map((o) => o.text)).toEqual([
    ...["/a/npx", "/b/npx", "都不是，自己填路径"],
  ]);
  await pick("/b/npx");
  await act(
    async () =>
      void fireEvent.click(
        screen.getByLabelText(/^press/, { selector: "[type=checkbox]" }),
      ),
  );
  screen.getByRole("button", { name: "放行这 1 条" });
  await pick("own");
  screen.getByRole("button", { name: "先勾上要放行的" });
  await type("press 要用的 npx 的完整路径", "/c/npx");
  await act(
    async () =>
      void fireEvent.click(
        screen.getByLabelText(/^press/, { selector: "[type=checkbox]" }),
      ),
  );
  await click("放行这 1 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: [{ target: "codex", entry: "press", program_path: "/c/npx" }],
  });
  // It was not released, so what was filled in is still there.
  expect(
    screen.getByLabelText<HTMLInputElement>("press 要用的 npx 的完整路径")
      .value,
  ).toBe("/c/npx");
});

test("While something is not synced yet, the secrets offer to do that first", async () => {
  const list = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    ...{ paused: false, again: [], alone: [], first: [] },
    uses: [
      {
        ...{ id: "github-token", target: "codex", entry: "press" },
        ...{ status: "unknown", with: [], manual_steps: [] },
      },
    ],
  };
  answers["secret.list"] = { ...list, sync_first: true };
  answers["sync.run"] = REPORT;
  await open();
  await tab(/^设备与密钥/);
  expect(
    screen.getByRole("status", { name: "先同步再放行" }).textContent,
  ).toContain("有改动还没同步，放行现在说不准");
  answers["secret.list"] = { ...list, sync_first: false };
  await click("先同步");
  expect(made("sync.run")).toHaveLength(1);
  expect(screen.queryByRole("button", { name: "先同步" })).toBeNull();
});

test("A library that stays at an earlier version says why nothing can be released, not to sync", async () => {
  const item = "codex:mcp:crane";
  const list = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    ...{ paused: false, again: [], alone: [], first: [], uses: [] },
    sync_first: false,
  };
  const reasons: [string, string][] = [
    [
      "`items` 里有一个连接跑的是知识库文件夹里的代码，新代码在等你决定：在同步页接受或者不要（sync.held、sync.decide）",
      "新代码在等你决定",
    ],
    [
      "你不要或者撤回过知识库文件夹里的新代码：在同步页「等你处理」的「还在用旧代码」里点「重新决定」（sync.held 的 `declined`、sync.unpin）",
      "点「重新决定」",
    ],
  ];
  for (const [next, words] of reasons) {
    answers["secret.list"] = { ...list, held_back: { items: [item], next } };
    await open();
    await tab(/^设备与密钥/);
    const why = screen.getByRole("region", {
      name: "知识库文件夹停在旧的一版",
    });
    expect(why.textContent).toContain(words);
    expect(screen.queryByRole("status", { name: "先同步再放行" })).toBeNull();
    expect(
      screen.queryByRole("button", { name: /同步一次|先同步/ }),
    ).toBeNull();
    fireEvent.click(
      within(why).getByRole("button", { name: "去「等你处理」" }),
    );
    await screen.findByRole("tab", { name: /^等你处理/, selected: true });
    cleanup();
  }

  // Something to put right outside: only then a sync goes on from there.
  const link = {
    path: "/Users/ann/.agents/tool",
    reason: "它经过一个你自己建的链接",
    next: "把这个链接换成普通文件夹",
  };
  const next = "`links` 里的链接还指着知识库文件夹";
  answers["secret.list"] = {
    ...list,
    held_back: { items: [], next, links: [link] },
  };
  answers["sync.run"] = REPORT;
  await open();
  await tab(/^设备与密钥/);
  const links = screen.getByRole("region", { name: "挡着更新的链接" });
  expect(links.textContent).toContain(link.next);
  answers["secret.list"] = list;
  await click("处理好了，再同步一次");
  expect(made("sync.run")).toHaveLength(1);
  expect(screen.queryByRole("region", { name: "挡着更新的链接" })).toBeNull();
});

const LINKED =
  "Codex（Continuo 也在写它；它读的 /Users/ann/.codex/config.toml 经链接指到这里）";
test("A release that no longer holds is told apart, and can be renewed or taken back", async () => {
  const use = (entry: string, status: string, more: object = {}) => ({
    ...{ id: "github-token", target: "codex", entry, status, with: [] },
    ...more,
  });
  answers["secret.list"] = {
    published: ["github-token"],
    local_only: [],
    drafts: [],
    paused: false,
    uses: [
      // Personal reads the file and does not have the connection.
      use("press", "lapsed", {
        with: ["codex/personal"],
        manual_steps: [
          "连接「press」写在 /tmp/config.toml，以前的放行已经不算数，但密钥还在里面",
        ],
      }),
      use("mirror", "pending", {
        why: "/Users/ann/.codex/config.toml 在别处还有一个硬链接，只改这里，那边会停在旧内容",
      }),
      use("github", "granted"),
      use("mail", "unknown"),
      use("desk", "recorded"),
      use("fold", "lapsed", {
        beside: [
          "Hermes（Continuo 现在不写它；它读的 /Users/ann/a 经链接指到这里）",
          LINKED,
        ],
        newcomers: [LINKED],
      }),
      use("torn", "unknown", {
        manual_steps: [
          "连接「torn」写在 /tmp/config.toml，被手工改过，可能还有放行过的密钥。整条删掉",
        ],
      }),
      use("gone", "unknown", {
        manual_steps: [
          "连接「gone」写在 /tmp/config.toml，已经不归 Continuo 管，第 3、9 行还有放行过的密钥。删掉这几行里的密钥",
        ],
      }),
      use("post", "unknown", {
        manual_steps: [
          "连接「post」写在 /tmp/config.toml，被手工改过，第 7 行有这个密钥存好、还没发布的新值。还要用就先发布新值（命令行是 secret.publish），再重新放行一次（命令行是 secret.grant），不用了就收回放行（secret.revoke），只去掉密钥",
        ],
      }),
    ],
  };
  answers["secret.grant"] = new Ask({ targets: ["codex"] });
  answers["secret.revoke"] = new Ask({
    ...{ targets: ["codex"], changed: true, remains: "no" },
    notice: "Continuo 的备份里还有旧的密钥",
  });
  await open();
  await tab(/^设备与密钥/);
  await click(
    "放行和移除",
    within(screen.getByText("github-token").closest("li")!),
  );
  const row = (name: string) => screen.getByText(name).closest("li")!;
  const buttons = (name: string) =>
    within(row(name))
      .queryAllByRole("button")
      .map((b) => b.textContent);
  expect(row("press").textContent).toContain("放行已失效");
  expect(row("press").textContent).toContain("但密钥还在里面");
  expect(row("press").textContent).toMatch(/personal.* 也读得到这个文件/);
  expect(row("press").textContent).not.toContain("放行一次就都能用");
  expect(row("mirror").textContent).not.toContain("还留着");
  expect(row("mail").textContent).toContain("可能还留着");
  expect(buttons("press")).toEqual(["重新放行", "现在就收回"]);
  expect(buttons("mirror")).toEqual(["放行"]);
  expect(buttons("github")).toEqual(["收回"]);
  expect(buttons("mail")).toEqual(["收回"]);
  // Edited by hand: where it stands, not that a change waits.
  expect(row("post").textContent).toContain(
    "第 7 行有这个密钥存好、还没发布的新值。还要用就先发布新值，再重新放行一次，不用了就收回放行，只去掉密钥",
  );
  expect(row("post").textContent).toContain("被手工改过，密钥还在");
  expect(row("post").textContent).not.toContain("说不准");
  expect(row("gone").textContent).toContain("密钥还在");
  // Nobody found it, so nobody says that it is there.
  for (const name of ["mail", "torn"])
    expect(row(name).textContent).toContain("现在说不准");
  expect(row("post").textContent).not.toMatch(/在等决定|secret\.revoke/);
  expect(buttons("post")).toEqual(["收回"]);
  // Nothing is in the file yet.
  expect(row("desk").textContent).toContain("应用或接管这个落点时一起写");
  expect(buttons("desk")).toEqual(["收回"]);
  // Who reads the file through a link, and who of them came after the release.
  expect(row("fold").textContent).toMatch(
    /多了一个读得到密钥的：Codex（Continuo 也在写它；它读的 ~\/\.codex\/config\.toml 经链接/,
  );
  expect(row("fold").textContent).toMatch(
    /还有 agent 也读得到这个文件：Hermes/,
  );
  expect(row("mirror").textContent).not.toContain("也读得到");
  // What to do about the file before anything can be released into it.
  expect(row("mirror").textContent).toMatch(
    /现在不能放行：~\/\.codex\/config\.toml 在别处还有一个硬链接/,
  );

  await click("现在就收回", within(row("press")));
  await click("去确认");
  expect(confirmed("secret.revoke")[0].params).toEqual({
    ...{ id: "github-token", target: "codex", entry: "press" },
  });
  expect(panel()).toMatch(
    /配置文件里不再有它的密钥。[^、]*codex 用不了 press 了/i,
  );
  expect(panel()).toContain("要再用就重新放行");
  expect(panel()).toContain("备份里还有旧的密钥。");
  await click("重新放行", within(row("press")));
  await click("去确认");
  // One connection at a time, also where several use one secret.
  expect(confirmed("secret.grant")[0].params).toEqual({
    ...{ id: "github-token", target: "codex", entry: "press" },
  });
  expect(panel()).toMatch(/给 [^、]*codex 的 press 用了/i);

  await click("收回", within(row("desk")));
  await click("去确认");
  expect(panel()).toContain("不再记着这次放行了，没有改文件");
  for (const [status, said] of [
    ["已记下", "现在没有改文件。应用或接管"],
    ["待配置", "还要用别的密钥"],
  ]) {
    answers["secret.grant"] = new Ask({ targets: ["codex"], status });
    await click("放行", within(row("mirror")));
    await click("去确认");
    expect(panel()).toContain(said);
    expect(panel()).not.toContain("已经写进配置文件");
  }

  // The service says whether the file was written and what is left in it; the page adds nothing.
  const GONE = "配置文件里不再有它的密钥";
  const ONLY = "只取消了放行记录，没有改配置文件";
  const LEFT = "还留在文件里，没有动";
  const QUIET = "以后不再提醒";
  const LOOK = "没法确认文件里还有没有这个密钥，请自己打开看一眼";
  const SWAPPED = "已经换回密钥的名字";
  const all = [GONE, ONLY, LEFT, QUIET, LOOK, SWAPPED];
  for (const [done, ...says] of [
    [{ changed: true, remains: "no" }, GONE],
    [{ changed: true, remains: "yes" }, SWAPPED, LEFT],
    [{ changed: true, remains: "unknown" }, SWAPPED, LOOK],
    [{ changed: false, remains: "no" }, ONLY],
    [{ changed: false, remains: "yes" }, ONLY, LEFT, QUIET],
    [{ changed: false, remains: "unknown" }, ONLY, LOOK],
    [{}, LOOK],
  ] as [object, ...string[]][]) {
    const notice = "第 7 行按你自己的内容算，没有动";
    answers["secret.revoke"] = new Ask({ targets: ["codex"], notice, ...done });
    await click("收回", within(row("mail")));
    await click("去确认");
    expect(all.filter((words) => panel().includes(words))).toEqual(
      all.filter((words) => says.includes(words)),
    );
    expect(panel()).toContain(`${notice}。`);
  }

  answers["secret.revoke"] = new No("not_found", {});
  await click("收回", within(row("mail")));
  expect(panel()).toContain("没有可收回的");
});

test("A reading that waits for another one is tried again", async () => {
  let first = true;
  answers["sync.held"] = () => {
    if (!first) return lists({ held: [HELD] });
    first = false;
    return new No("busy");
  };
  await open();
  await tab(/^等你处理/);
  await screen.findByRole("article", { name: "git-flow" });
  expect(screen.queryByRole("alert")).toBeNull();
});

test("Operations the service does not have yet are said, not offered", async () => {
  answers["system.describe"] = {
    operations: Object.keys(OPERATIONS).map((method) => ({
      method,
      implemented: !["secret.set", "sync.run"].includes(method),
    })),
  };
  answers["sync.status"] = status({ failure: { count: 1, error: null } });
  await open();
  expect(panel()).toContain("上次写入本机没有写成");
  expect(panel()).toContain("尚未提供同步。");
  expect(screen.queryByRole("button", { name: "立即同步" })).toBeNull();
  await tab(/^设备与密钥/);
  expect(panel()).toContain("尚未提供填写密钥。");
  expect(screen.queryByRole("button", { name: "填写新密钥" })).toBeNull();
});

test("One landing that stands still is named with what helps, and the sync did not fail", async () => {
  answers["sync.status"] = status({
    held: [HELD.item, "codex:skill:git-flow"],
    last_error: {
      at: 1_797_000_000,
      code: "blocked",
      message: "raw",
      landings: [AWAY, { ...AWAY, path: "~/.claude" }],
    },
  });
  const paused: Held = { ...HELD, class: "pause", unreachable: AWAY };
  answers["sync.held"] = lists({
    held: [
      paused,
      {
        ...paused,
        item: "codex:skill:git-flow",
        key: { ...HELD.key, target: "codex" },
      },
    ],
  });
  answers["sync.run"] = {
    remote: "r",
    pushed: true,
    apply: {
      applied: [HELD.key],
      held: [
        { ...HELD, unreachable: AWAY },
        {
          ...HELD,
          item: "codex:skill:git-flow",
          key: { ...HELD.key, target: "codex" },
          unreachable: AWAY,
        },
      ],
      unreachable: [AWAY, { ...AWAY, path: "~/.claude" }],
    },
  };
  await open();
  // The one that shares the place counts too.
  expect(panel()).toContain("2 个落点这次没有更新，别的都正常");
  expect(panel()).toContain("用的是同一个位置，一起停着");
  expect(panel()).toContain(`~/.claude/skills ${AWAY.reason}。`);
  expect(panel()).not.toMatch(/没有成功|没有写进这台电脑/);
  // Nobody is asked about what goes on by itself, so no number says so.
  const nobody = () => {
    screen.getByRole("tab", { name: "等你处理" });
    expect(panel()).not.toMatch(/等你确认|去确认/);
  };
  nobody();
  await click("立即同步");
  expect(panel()).toContain("有 2 个落点没有更新，原因写在上面");
  nobody();
  await tab(/^等你处理$/);
  expect(panel()).toContain("2 项，不用你确认");
  expect(panel()).not.toContain("等你确认");
  // One skill, one reason, two landings: one card.
  const card = screen.getByRole("article");
  expect(card.textContent).toContain("先停着，现在不用你决定");
  expect(card.textContent!.split(AWAY.reason)).toHaveLength(2);
  expect(card.textContent).toMatch(/codex 和 .+ 用同一个位置，一起停着/i);
  expect(within(card).queryAllByRole("button")).toHaveLength(0);
});

test("How many landings stand still is said once the list of what waits is read", async () => {
  const items = [HELD.item, "codex:skill:git-flow"];
  answers["sync.status"] = status({
    held: items,
    last_error: {
      ...{ at: 1, code: "blocked", message: "" },
      landings: [AWAY],
    },
  });
  answers["local.status"] = {
    targets: [],
    unavailable: [{ target: AWAY.target, error: { code: "x", message: "" } }],
  };
  let read = (_: unknown) => {};
  answers["sync.held"] = () => new Promise((done) => (read = done));
  await open();
  await screen.findByText("有落点这次没有更新，别的都正常");
  await screen.findByText("有落点停着，没有写");
  expect(panel()).not.toMatch(/\d 个落点/);
  await act(async () =>
    read(
      lists({
        held: items.map((item) => ({ ...HELD, item, unreachable: AWAY })),
      }),
    ),
  );
  await screen.findByText("2 个落点这次没有更新，别的都正常");
  await screen.findByText("有 2 个落点停着，没有写");
});

test("A place the library waits for as well is not said to leave the rest as usual", async () => {
  answers["sync.status"] = status({
    last_error: {
      at: 1_797_000_000,
      code: "blocked",
      message: "raw",
      landings: [{ ...AWAY, library: true }],
    },
  });
  await open();
  await screen.findByText(
    "1 个落点这次没有更新，知识库也先停在这台电脑确认过的版本",
  );
  expect(panel()).not.toContain("别的都正常");
  answers["sync.run"] = {
    remote: "r",
    pushed: true,
    apply: { unreachable: [{ ...AWAY, library: true }] },
  };
  await click("立即同步");
  expect(panel()).toContain(
    "原因写在上面，知识库也先停在这台电脑确认过的版本。",
  );
  expect(panel()).not.toContain("别的都正常");
});

test("What waits for a decision is counted without what stands still", async () => {
  const other = { ...HELD, item: "codex:skill:git-flow" };
  answers["sync.status"] = status({
    held: [HELD.item, other.item],
    last_error: {
      at: 1_797_000_000,
      code: "blocked",
      message: "raw",
      landings: [AWAY],
    },
  });
  answers["sync.held"] = lists({
    held: [{ ...HELD, class: "pause", unreachable: AWAY }, other],
  });
  await open();
  expect(panel()).toContain("1 项改动等你确认");
  await tab(/^等你处理 \(1\)$/);
  const card = (name: string) =>
    within(screen.getByRole("region", { name })).getAllByRole("article");
  expect(card("等你确认")).toHaveLength(1);
  expect(card("先停着")).toHaveLength(1);
});

test("Each link that keeps the library back is told with its agent, why and what helps", async () => {
  const at = (path: string) => ({ region: { path } });
  answers["local.status"] = {
    targets: [
      { target: "codex", agent: "codex", regions: [at("/Users/me/.codex/a")] },
    ],
    left: [
      {
        ...{ target: "claude-two", agent: "claude-code" },
        ...{ home: "/Users/me/.claude-two", regions: [] },
      },
    ],
    unavailable: [],
    held_back: {
      items: [],
      links: ["/Users/me/.codex/a", "/Users/me/.claude-two/b", "/opt/c"].map(
        (path) => ({ path, reason: "它现在读不到", next: "删掉它" }),
      ),
    },
  };
  await open();
  const part = await screen.findByRole("region", { name: "挡着更新的链接" });
  const rows = within(part)
    .getAllByRole("listitem")
    .map((row) => row.textContent);
  expect(rows).toHaveLength(3);
  expect(rows[0]).toMatch(/^codex 的 ~\/\.codex\/a/i);
  expect(rows[1]).toMatch(/^Claude Code（claude-two） 的 ~\/\.claude-two\/b/);
  expect(rows[2]).toMatch(/^\/opt\/c/);
  for (const row of rows)
    expect(row).toMatch(/为什么停着：.*但 它现在读不到。怎么处理：删掉它。$/);
});

test("A round that wrote nothing at all says why, once", async () => {
  answers["sync.status"] = status({
    last_error: {
      at: 1_797_000_000,
      code: "io_error",
      message: "raw",
      landings: [],
    },
  });
  await open();
  screen.getByRole("region", { name: "上一轮没有写进 agent" });
  expect(panel()).not.toContain("个落点这次没有更新");
  // The answer of the round just run says the same.
  answers["sync.run"] = {
    remote: "r",
    pushed: true,
    apply: { error: { code: "io_error", message: "raw" } },
  };
  await click("立即同步");
  expect(
    screen.queryByRole("region", { name: "上一轮没有写进 agent" }),
  ).toBeNull();
});
