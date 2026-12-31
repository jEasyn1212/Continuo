import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "../../shell/App";
import { Fake, no, ok } from "../../shell/fake.testing";
import { to } from "../../shell/route";
import type { MachineStatus } from "../../common/machine/types";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
let fake: Fake;
const target = "claude-work",
  file = { path: "~/work/A.md", change: "modify", diff: "-one\n+two" };
const plan = {
  binding: "plan-1",
  tier: "confirm",
  effects: [],
  files: [file],
  degradations: [],
  manual_steps: [],
  budget: { estimated_tokens: 42 },
};
const row = () => (fake.machine as unknown as MachineStatus).targets[0];
const open = (...path: string[]) => {
  history.replaceState(null, "", to("agents", ...path));
  render(<App />);
};
const click = async (name: string | RegExp) => {
  const b = await screen.findByRole("button", { name });
  await waitFor(() => expect(b.hasAttribute("disabled")).toBe(false));
  await act(async () => {
    fireEvent.click(b);
  });
};
const accept = () => click("去确认");
beforeEach(() => {
  fake = new Fake();
  localStorage.clear();
  invoke.mockImplementation(fake.invoke);
  fake.answers["compose.preview"] = () =>
    ok({
      layout: "office",
      targets: (fake.machine as unknown as MachineStatus).targets.map((t) => ({
        target: t.target,
        agent: t.agent,
        always: ["rules"],
        manual: ["draft"],
        on_demand: [{ id: "weekly", when: "写周报时", paths: ["work/"] }],
        skills: [{ id: "helper" }],
        mcp: ["wiki"],
        budget: { resident_chars: 29, index_chars: 13 },
        sources: [
          { kind: "note", id: "rules", set: "common" },
          { kind: "mcp", id: "wiki", set: "common", required_by: "helper" },
        ],
      })),
    });
  fake.answers["local.receipts"] = () => ok({ receipts: [] });
  fake.answers["local.plan"] = () => ok(plan);
});
afterEach(cleanup);

it("总览按家分组，读到什么有顺序、出处、文件和不写入的手动项", async () => {
  row().regions[0].candidates = [{ id: "rules", kind: "note" }];
  open();
  expect(await screen.findAllByText("29 字")).toHaveLength(4);
  expect(screen.getAllByRole("heading", { name: "Claude Code" })).toHaveLength(
    1,
  );
  fireEvent.click(screen.getByTitle("Claude Code · 工作"));
  await screen.findByText("先问再做。");
  await screen.findByText(/写周报时.*work/);
  await screen.findByText(/技能 helper 需要它/);
  expect(screen.getByText("旧模板").closest("a")?.hash).toBe("#/prompts/draft");
  expect(screen.getByText(/管理 1 处/)).toBeTruthy();
});
it("库里有新代码等着决定时读不到内容，说清去哪决定，不当成出错", async () => {
  fake.answers["compose.preview"] = () =>
    no("blocked", {
      checkout: "a",
      commit: "b",
      items: ["claude-work:mcp:wiki"],
      next: "新代码在等你决定（sync.decide）",
    });
  open();
  const link = await screen.findByRole("link", { name: "去待处理" });
  expect(link.getAttribute("href")).toBe("#/todo");
  expect(screen.queryByText(/没有做任何改动/)).toBeNull();
  expect(screen.queryByText(/数量按库里安排的内容算/)).toBeNull();
  fireEvent.click(screen.getByTitle("Claude Code · 工作"));
  await screen.findByRole("heading", { name: "Claude Code · 工作" });
  expect(screen.getByRole("link", { name: "去待处理" })).toBeTruthy();
  expect(screen.queryByText(/下面是库里安排的内容/)).toBeNull();
});
it("新代码都选过不要：不说等你决定，带去同步记录", async () => {
  const items = ["claude-work:mcp:wiki", "codex:mcp:wiki"];
  fake.answers["compose.preview"] = () =>
    no("blocked", { checkout: "a", commit: "b", items });
  fake.sync.declined = [
    {
      ...{ items: items.map((item) => ({ item })), together: [items] },
      ...{ connections: ["wiki"], skills: [], targets: [] },
      ...{ by: "revoke", at: 1, record: null },
    },
  ];
  open();
  await screen.findByText(/库里的新代码没换上，还在用旧的/);
  const links = screen.getAllByRole("link", { name: "同步记录" });
  expect(links[0].getAttribute("href")).toBe("#/sync");
  expect(screen.queryByText(/等你决定/)).toBeNull();
  expect(screen.queryByRole("link", { name: "去待处理" })).toBeNull();
});
it("接上新装的 agent 进入再导入", async () => {
  open();
  await click("接上新装的 agent");
  expect(location.hash).toBe("#/start/import_more");
});
it("第一次写入，核对预览，取消没写，确认带预览绑定", async () => {
  row().not_started = true;
  fake.confirming.add("local.apply");
  fake.answers["local.apply"] = () => {
    row().not_started = false;
    return ok({
      writes: 1,
      files: [file],
      receipt: "a",
      backups: { "~/work/A.md": "~/backup/A.md" },
    });
  };
  open(target);
  await click("写进去");
  await screen.findByText(/42 个 token/);
  await click("写进去");
  await click("取消");
  expect(
    fake.calls("local.apply").some((x) => x.command === "api_confirm"),
  ).toBe(false);
  await click("写进去");
  await accept();
  await screen.findByText(/已经读回核对过/);
  expect(fake.calls("local.apply").at(-1)?.params).toEqual({
    target,
    plan: "plan-1",
  });
});
it("有未知影响时不能提交", async () => {
  row().not_started = true;
  fake.answers["local.plan"] = () => ok({ ...plan, tier: "pause" });
  open(target, "left");
  await screen.findByText(/判断不了/);
  expect(screen.queryByRole("button", { name: "写进去" })).toBeNull();
});
it("手改过只能在待处理里决定，重写不会盖过去", async () => {
  Object.assign(row().regions[0], { status: "edited", actions: ["restore"] });
  open(target, "write");
  const link = await screen.findByRole("link", { name: "去处理" });
  expect(link.getAttribute("href")).toMatch(/^#\/todo\/edited/);
  expect(fake.calls("local.plan")).toHaveLength(0);
});
it("重写先列权限问题、保留目录和手动步骤，计划失效后不会沿用", async () => {
  fake.machine.readable_by_others = { paths: [file.path] };
  row().regions[0].region.path = file.path;
  fake.answers["local.plan"] = () =>
    ok({
      ...plan,
      manual_steps: ["先检查归档"],
      kept_packages: [
        {
          path: "~/work/helper",
          entry: "helper",
          targets: [target],
          files: [{ path: "extra", reason: "foreign" }],
        },
      ],
    });
  fake.answers["local.apply"] = () => no("plan_changed");
  open(target, "write");
  await screen.findByText(/其他账户也能读/);
  await screen.findByText(/先检查归档/);
  await click("重新写入");
  await screen.findByRole("alertdialog");
  await click("重新预览");
  await waitFor(() =>
    expect(fake.calls("local.plan").length).toBeGreaterThan(1),
  );
  expect(fake.calls("local.apply")).toHaveLength(1);
});
it("历史显示共同写入，交接不能单退，退回预览保留其他配置还用的文件", async () => {
  const receipt = {
    id: "older",
    kind: "apply",
    at: 105,
    targets: [target, "codex"],
    files: [file],
  };
  fake.answers["local.receipts"] = () =>
    ok({
      receipts: [
        receipt,
        { ...receipt, id: "batch", kind: "takeover" },
        { ...receipt, id: "gone", unavailable: "备份已不在" },
      ],
    });
  fake.answers["local.rollback_preview"] = () =>
    ok({
      receipt: "older",
      targets: [target, "codex"],
      binding: "undo-plan",
      files: [file],
      effects: [],
      kept: [{ path: "B.md", targets: ["codex"] }],
      manual_steps: ["要重新填凭据"],
    });
  fake.confirming.add("local.rollback");
  fake.answers["local.rollback"] = () =>
    ok({ writes: 1, files: [], manual_steps: ["重新打开"], receipt: "undo" });
  open(target, "history");
  await screen.findByText("备份已不在");
  expect(screen.getByText("去看交接").closest("a")?.hash).toBe(
    "#/settings/handover",
  );
  await click("退回到这之前…");
  await screen.findByText(/留着不动/);
  await click("退回这次写入");
  await accept();
  expect(fake.calls("local.rollback").at(-1)?.params).toEqual({
    receipt: "older",
    plan: "undo-plan",
  });
  await screen.findByText("重新打开");
});
it("别的配置写的共用文件，说清是谁写的；看过以后又变了，重新预览才能退", async () => {
  const receipt = {
    ...{ id: "r-3", kind: "apply", at: 105, latest: true },
    ...{ targets: ["codex"], files: [file] },
  };
  fake.answers["local.receipts"] = () => ok({ receipts: [receipt] });
  let binding = "b1";
  fake.answers["local.rollback_preview"] = () =>
    ok({
      ...{ receipt: "r-3", targets: ["codex"], binding, effects: [] },
      files: [file],
    });
  fake.answers["local.rollback"] = ({ plan }) =>
    plan === "b2"
      ? ok({ writes: 1, files: [], receipt: "undo" })
      : no("plan_changed");
  open(target, "history");
  await screen.findByText("写的是 Codex · 默认");
  expect(screen.queryByText(/同时写了/)).toBeNull();
  await click("退回到这之前…");
  await screen.findByText(/涉及 Codex · 默认/);
  binding = "b2";
  await click("退回这次写入");
  await click("重新预览");
  await waitFor(() =>
    expect(fake.calls("local.rollback_preview").length).toBeGreaterThan(1),
  );
  expect(screen.queryByText(/已退回，/)).toBeNull();
  await click("退回这次写入");
  await screen.findByText(/已退回，写回了 1/);
  // 只给回执：再给配置的话，服务会要求这一次只写过它。
  expect(fake.calls("local.rollback").map((c) => c.params)).toEqual([
    { receipt: "r-3", plan: "b1" },
    { receipt: "r-3", plan: "b2" },
  ]);
});
it("历史加载失败不说没有，重试才给空状态", async () => {
  fake.answers["local.receipts"] = () => no("not_found");
  open(target, "history");
  await screen.findByText("重试");
  expect(screen.queryByText("没有能退回的写入")).toBeNull();
  fake.answers["local.receipts"] = () => ok({ receipts: [] });
  await click("重试");
  await screen.findByText("没有能退回的写入");
});
it("上一轮中断时不能预览退回或写入", async () => {
  fake.machine.interrupted = { method: "local.apply", changed: 1 };
  open(target, "history");
  await screen.findByText(/先收好上次/);
  expect(fake.calls("local.receipts")).toHaveLength(0);
});
it("正文只读到一部分时保留读到的，未读到的不当成空正文", async () => {
  fake.answers["library.read"] = (p) =>
    p.id === "rules" ? no("not_found") : undefined;
  open(target);
  await screen.findByText("重试");
  await screen.findByText("旧模板");
});

it("第一次写入缺文件夹时在原页填，先看影响，再按预览保存", async () => {
  const vars = [
    {
      name: "workdir",
      local: null,
      value: null,
      default: null,
      targets: [target],
      mcp: [],
    },
  ];
  fake.answers["layout.list"] = () =>
    ok({
      layouts: [
        {
          id: "office",
          title: "办公室",
          description: null,
          selected: true,
          needs: [],
          problem: null,
          targets: [
            {
              id: target,
              agent: "claude-code",
              role: { kind: "whole" },
              status: { state: "pending", missing: ["workdir"] },
            },
          ],
        },
      ],
    });
  fake.answers["layout.vars"] = () => ok({ vars });
  fake.answers["layout.preview_vars"] = () =>
    ok({
      plan: "paths",
      vars: [],
      unchanged: false,
      effects: [],
      targets: [],
      unresolved: [],
    });
  fake.answers["layout.set_vars"] = () => ok({ apply: null });
  fake.confirming.add("layout.set_vars");
  open(target, "left");
  fireEvent.change(await screen.findByLabelText("workdir"), {
    target: { value: "/tmp/work" },
  });
  await click("预览影响");
  await click("设成这些值");
  await accept();
  await screen.findByText(/已记下，配置文件还没有动/);
  expect(fake.calls("layout.set_vars").at(-1)?.params).toEqual({
    vars: { workdir: "/tmp/work" },
    plan: "paths",
  });
  expect(fake.calls("local.apply")).toHaveLength(0);
});

it("版本不支持时只说原因和下一步，不问要不要写入", async () => {
  row().stopped = {
    agent: "claude-code",
    reason: "version_unsupported",
    what: "这个版本暂不支持",
    next: "更新后再试。",
  };
  open(target, "left");
  await screen.findByText(/这个版本暂不支持/);
  expect(fake.calls("local.plan")).toHaveLength(0);
  expect(screen.queryByRole("link", { name: "去处理" })).toBeNull();
});
it("重复文件名标明父目录，两份配置的密钥数各自计算", async () => {
  fake.secrets.first = ["wiki", "other"].map((entry, i) => ({
    entry,
    target: i ? "codex" : target,
    with: [],
    ids: [entry],
    message: "",
  }));
  fake.answers["local.receipts"] = () =>
    ok({
      receipts: [
        {
          id: "two",
          kind: "apply",
          targets: [target],
          files: ["work", "private"].map((folder) => ({
            ...file,
            path: folder + "/guide/SKILL.md",
          })),
        },
      ],
    });
  open(target, "history");
  await screen.findByText("work/guide/SKILL.md、private/guide/SKILL.md");
  fireEvent.click(screen.getByRole("radio", { name: /还没写进去/ }));
  await screen.findByText(/wiki 要用密钥/);
  expect(screen.queryByText("other 要用密钥")).toBeNull();
});

it("技能来源相同只在标题下放一次，来源不同就在每条后面标明", async () => {
  const skills = ["first", "second"].map((id) => ({ id }));
  const compose = (same: boolean) =>
    ok({
      layout: "office",
      targets: [
        {
          target,
          agent: "claude-code",
          always: [],
          manual: [],
          on_demand: [],
          skills,
          mcp: [],
          budget: { resident_chars: 0, index_chars: 0 },
          sources: skills.map(({ id }, i) => ({
            kind: "skill",
            id,
            set: same || !i ? "work" : "other",
          })),
        },
      ],
    });
  fake.answers["compose.preview"] = () => compose(true);
  open(target);
  const label = await screen.findByText("来自「工作」");
  expect(label.closest(".from")).toBeTruthy();
  cleanup();
  fake.answers["compose.preview"] = () => compose(false);
  open(target);
  expect((await screen.findByText("来自「工作」")).closest("a")?.hash).toBe(
    "#/skills/first",
  );
  expect(screen.getByText("来自「other」").closest("a")?.hash).toBe(
    "#/skills/second",
  );
});

it("写入步骤兼容新旧交接提示，保留文件名和引号内的原文", async () => {
  fake.answers["local.plan"] = () =>
    ok({
      ...plan,
      manual_steps: [
        "接管前请看 ~/接管前/A.md 和「私有仓地址」",
        "交接后只留一份",
        "私有仓库地址已更换",
      ],
    });
  open(target, "write");
  const steps = await screen.findByRole("region", {
    name: "写入后还要你自己做",
  });
  expect(steps.textContent).toContain(
    "交接前请看 ~/接管前/A.md 和「私有仓地址」",
  );
  screen.getByText(/交接后只留一份/);
  screen.getByText(/私有仓库地址已更换/);
});
