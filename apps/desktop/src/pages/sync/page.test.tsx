import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, it, expect, vi } from "vitest";
import { App } from "../../shell/App";
import { Fake, no, ok } from "../../shell/fake.testing";
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
let fake: Fake;
beforeEach(() => {
  fake = new Fake();
  invoke.mockImplementation(fake.invoke);
  history.replaceState(null, "", "/#/sync");
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
const click = async (name: string | RegExp) => {
  const el = await screen.findByRole("button", { name });
  await act(async () => void fireEvent.click(el));
};
const now = Math.floor(Date.now() / 1000);
const record = {
  kind: "auto",
  id: "one",
  at: now,
  entries: ["codex:always:rules", "claude-work:always:rules"],
  changes: [{ path: "notes/rules.md", change: "modify", diff: "-old\n+new" }],
};
const start = () => render(<App />);

it("没有仓库、没推过、没推完各有下一步，不用上次取回猜推送", async () => {
  Object.assign(fake.sync, { remote: null, remote_configured: false });
  start();
  await screen.findByText("改动只在这台电脑上");
  expect(screen.getByText("填仓库地址…").getAttribute("href")).toBe(
    "#/settings/repo",
  );
  cleanup();
  Object.assign(fake.sync, { remote_configured: undefined });
  start();
  await screen.findByText("还没有成功推送过");
  cleanup();
  Object.assign(fake.sync, { remote: "a", unpushed: 2, oldest: null });
  start();
  await screen.findByText("还有 2 次提交没推上去");
  screen.getByText(/最早的时间读不出来/);
});
it("没联网、连续失败与未知结果分开说", async () => {
  const online = vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
  fake.answers["sync.run"] = () => no("git_failed");
  start();
  await screen.findByText(/没联网，改动/);
  online.mockReturnValue(true);
  await act(async () => void window.dispatchEvent(new Event("online")));
  await click("立即同步");
  await click("再试一次");
  await screen.findByText("还是连不上私有仓库");
  fake.answers["sync.run"] = () => no("git_failed", { publication: "unknown" });
  await click("再试一次");
  await screen.findByText("还不知道同步到了哪一步");
});
it("推上去了但没记下、写进本机失败、手动提示单独说", async () => {
  fake.answers["sync.run"] = () =>
    ok({
      remote: "a",
      sent: 2,
      pushed: true,
      recorded: false,
      apply: {
        error: { code: "external_change", message: "changed" },
        manual_steps: ["检查文件"],
      },
    });
  start();
  await click("立即同步");
  await screen.findByText(/推了 2 次提交/);
  screen.getByText("写进这台电脑的 agent 时停下了。");
  screen.getByText("检查文件");
  screen.getByText("已经推上去，等本机补记");
});
it("两台都改时直达那一件，状态读不到就给重读", async () => {
  fake.sync.conflicts = ["notes/rules"];
  start();
  expect((await screen.findByText("去选一份")).getAttribute("href")).toMatch(
    /^#\/todo\//,
  );
  cleanup();
  fake.answers["sync.status"] = () => no("internal_error");
  start();
  await screen.findByText("同步状态读不出来");
  expect(screen.queryByText("都同步好了")).toBeNull();
});
it("只检查不推送，命中没推的历史要选带回哪些文件", async () => {
  fake.answers["sync.check"] = () =>
    no("scan_rejected", {
      findings: [
        { path: "notes/rules.md", rule: "secret_value", commit: "abc" },
      ],
    });
  fake.confirming.add("sync.rebuild");
  start();
  await click("更多");
  fireEvent.click(await screen.findByText("只检查，不推送"));
  fireEvent.change(await screen.findByPlaceholderText("notes/例子.md"), {
    target: { value: "a\na\nb" },
  });
  await click("从私有仓库重建");
  await screen.findByText("AB12-CD34");
  expect(fake.calls("sync.rebuild")[0].params).toEqual({ paths: ["a", "b"] });
  expect(fake.calls("sync.run")).toHaveLength(0);
});
it.each([
  ["review_main", "检查并收下"],
  ["normalize_paths", "统一文件名"],
  ["skip_history", "跳过这几处"],
  ["resume_import", "核对上一次"],
  ["rebuild_record", "重建这份记录"],
])("修复 %s 由本机确认", async (action, name) => {
  fake.sync.repair = { action };
  fake.confirming.add("sync.repair");
  start();
  await click(name);
  await screen.findByText("AB12-CD34");
  expect(fake.calls("sync.repair")[0].params).toEqual({ action });
  await click("取消");
  expect(fake.calls("sync.repair")).toHaveLength(1);
});
it("中断后只在已被退回时能重推，放弃收在更多里", async () => {
  fake.sync.publication = { title: "存一份", stop: "taken_back" };
  fake.confirming.add("sync.repair");
  start();
  await screen.findByText("再推一次");
  fireEvent.click(screen.getAllByRole("button", { name: "更多" }).at(-1)!);
  fireEvent.click(await screen.findByText("放弃这次操作…"));
  await screen.findByText("AB12-CD34");
  expect(fake.calls("sync.repair")[0].params).toEqual({ action: "give_up" });
});
it.each([true, false])(
  "按天显示，展开看差异，撤回仓库 %s 必须核对范围",
  async (all) => {
    fake.held.records = [
      record,
      { ...record, id: "two", at: now - 86400, expired: true },
    ];
    fake.sync.notices = [{ record: "one", entries: [], at: now }];
    fake.confirming.add("sync.undo_apply");
    fake.answers["sync.undo_apply"] = () => ok({});
    start();
    await screen.findByText("昨天");
    await click(/还没看过/);
    screen.getByLabelText("改动");
    if (all) fireEvent.click(screen.getByText("仓库也撤回"));
    await click("撤回…");
    await screen.findByText("AB12-CD34");
    await click("去确认");
    expect(fake.calls("sync.undo_apply").at(-1)).toMatchObject({
      command: "api_confirm",
      params: { record: "one" },
    });
    expect(fake.calls("sync.undo_apply")[0].params.revert_repository).toBe(
      all || undefined,
    );
    await click("都看过了");
    expect(fake.calls("sync.acknowledge")[0].params).toEqual({
      kind: "notices",
    });
  },
);
it("到期和交接不能单独撤回，普通撤回可重新跟着更新", async () => {
  fake.held.records = [
    { ...record, expired: true },
    { ...record, id: "b", batch: "b" },
  ];
  fake.held.pins = [{ record: "one", at: now, item: record.entries[0] }];
  start();
  expect(
    (await screen.findByRole("button", { name: /交接了 2 份配置/ }))
      .textContent,
  ).not.toContain("规矩");
  await click(/交接了 2 份配置/);
  screen.getByText(/规矩.*·/);
  screen.getByText("去交接和还原");
  expect(screen.queryByText("撤回…")).toBeNull();
  await click(/自动.*规矩/);
  screen.getByText(/满 30 天/);
  await click("重新跟着更新");
  expect(fake.calls("sync.unpin")[0].params).toEqual({
    item: record.entries[0],
  });
});
it("拒绝的代码成组再问，不给单独恢复；版本变了不沿用之前的决定", async () => {
  const items = record.entries.map((item) => ({ item, version: "v1" }));
  fake.held.declined = [
    {
      items,
      skills: ["a"],
      connections: [],
      targets: ["codex"],
      by: "revoke",
      files: { total: 1, paths: ["a"] },
      at: now,
      record: null,
      together: [],
    },
  ];
  fake.answers["sync.unpin"] = () => no("blocked", { missing: ["a"] });
  start();
  await click(/还用旧的/);
  await click("重新决定");
  expect(fake.calls("sync.unpin")[0].params).toEqual({ items });
  await waitFor(() => screen.getByText(/内容在你确认之前变了/));
});
it("重读失败保留上次记录，不当成空", async () => {
  fake.held.records = [record];
  fake.answers["sync.run"] = () => {
    fake.answers["sync.held"] = () => no("internal_error");
    return ok({ remote: "r", pushed: false, apply: {} });
  };
  start();
  await screen.findByText("规矩");
  await click("立即同步");
  await screen.findByText(/下面是上次读到的/);
  screen.getByText("规矩");
  expect(screen.queryByText("还没有同步记录")).toBeNull();
});

it("手动成功后，下一次后台失败不会被先前的结果挡住", async () => {
  fake.answers["sync.run"] = () =>
    ok({ remote: "r", pushed: true, sent: 2, apply: {} });
  start();
  await click("立即同步");
  await screen.findByText(/推了 2 次提交/);
  invoke.mockImplementation((command, args) =>
    command === "last_check"
      ? { at: now, error: { code: "git_failed", message: "no", details: {} } }
      : fake.invoke(command, args),
  );
  await act(
    async () => void window.dispatchEvent(new Event("continuo:checked")),
  );
  await screen.findByText(/最近一次自动同步没有成功/);
  expect(screen.queryByText(/推了 2 次提交/)).toBeNull();
});

it("同步记录里只改了技能脚本、另有连接跟着换：行标题先说真的改了的那条", async () => {
  fake.held.records = [
    {
      kind: "confirmed",
      id: "code-1",
      at: now,
      entries: [
        "claude-work:mcp:web-search",
        "claude-work:mcp:code-review",
        "claude-work:skill:release-check",
        "codex:skill:release-check",
      ],
      changes: [
        {
          path: "skills/release-check/scripts/check.sh",
          change: "modify",
          diff: "-echo 1\n+echo 2",
        },
      ],
    },
  ];
  start();
  const row = await screen.findByRole("button", { name: /release-check/ });
  expect(row.textContent).toContain("release-check");
  expect(row.textContent).toContain("另有 2 条连接一起换");
  expect(row.textContent).not.toMatch(/web-search.*release-check/);
});
