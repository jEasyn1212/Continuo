import React from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import {
  mkdtemp,
  mkdir,
  writeFile,
  readFile,
  lstat,
  readlink,
  realpath,
  rm,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import { createRequire } from "node:module";
import path from "node:path";
import { spawnSync } from "node:child_process";

import { call, connect, Adapter, Entity, Event as StoredEvent } from "./api";
import { ManagedWorkspace } from "./ManagedWorkspace";
import { SyncWorkspace } from "./SyncWorkspace";
import { SessionWorkspace } from "./SessionWorkspace";
import {
  McpLibrary as McpWorkspace,
  McpWorkspace as McpCenter,
} from "./McpWorkspace";

import { SkillScopes } from "./SkillScopes";
import { SkillLibrary, CapabilityWorkspace } from "./CapabilityWorkspace";
import { TaskWorkspace } from "./TaskWorkspace";
import { IdentityWorkspace } from "./IdentityWorkspace";
import { IdentityCenter, IdentityLibrary } from "./IdentityCenter";
import { VirtualWorkspace } from "./VirtualWorkspace";
import { AgentSettings } from "./AgentSettings";
import { DirectoryPicker } from "./DirectoryPicker";
import { IdentityInstallations } from "./IdentityInstallations";
import { App } from "./main";
import { NAVIGATION_KEY } from "./Navigation";
const { startWebServer } = createRequire(path.resolve("package.json"))(
  "./web/server.mjs",
) as {
  startWebServer(
    options: Record<string, unknown>,
  ): Promise<{ url: string; close(): Promise<void> }>;
};
const binary = path.resolve("../../target/debug/continuo");
const realFetch = globalThis.fetch;
function holdResponse(
  method: string,
  matches: (params: any) => boolean = () => true,
) {
  let held = false,
    release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  vi.stubGlobal("fetch", (async (
    input: RequestInfo | URL,
    init?: RequestInit,
  ) => {
    const request =
      typeof init?.body === "string" ? JSON.parse(init.body) : null;
    const response = await realFetch(
      typeof input === "string" && input.startsWith("/")
        ? new URL(input, service.url)
        : input,
      init,
    );
    if (!held && request?.method === method && matches(request.params)) {
      held = true;
      await gate;
    }
    return response;
  }) as typeof fetch);
  return { release, isHeld: () => held };
}
let directory: string,
  dataDir: string,
  service: { url: string; close: () => Promise<void> },
  adapters: Adapter[];
beforeEach(async () => {
  localStorage.clear();
  directory = await realpath(
    await mkdtemp(path.join(tmpdir(), "continuo-task-ui-")),
  );
  dataDir = path.join(directory, "vault");
  const assets = path.join(directory, "assets");
  await mkdir(assets);
  await writeFile(
    path.join(assets, "index.html"),
    "<!doctype html><title>Isolated task UI test</title>",
  );
  service = await startWebServer({
    binary,
    assets,
    dataDir,
    port: 0,
    writes: true,
  });
  vi.stubGlobal("fetch", ((input: RequestInfo | URL, init?: RequestInit) =>
    realFetch(
      typeof input === "string" && input.startsWith("/")
        ? new URL(input, service.url)
        : input,
      init,
    )) as typeof fetch);
  await connect();
  adapters = (await call<{ adapters: Adapter[] }>("agent.list")).adapters;
});
afterEach(async () => {
  cleanup();
  await service?.close();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  await rm(directory, { recursive: true, force: true });
});
function ui(writable = true) {
  render(
    <TaskWorkspace
      writable={writable}
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
}
async function fill(label: string, value: string) {
  await waitFor(() => {
    const input = screen.getByLabelText(label);
    expect(input.matches(":disabled")).toBe(false);
    fireEvent.change(input, { target: { value } });
  });
}
async function clickTab(name: string) {
  const tab = await screen.findByRole("tab", { name });
  await waitFor(() => expect(tab.matches(":disabled")).toBe(false));
  fireEvent.click(tab);
}
async function click(name: string | RegExp) {
  await waitFor(() => {
    const button = screen.getByRole("button", { name });
    expect(button.matches(":disabled")).toBe(false);
    fireEvent.click(button);
  });
}
async function createTask() {
  ui();
  await click("＋ 新建任务");
  await fill("任务名称", "Release review");
  await fill("任务目标", "Review the release and its evidence");
  await fill("验收标准", "All checks pass\nReview notes exist");
  await fill("下一步", "Read source\nVerify checks");
  await click("保存任务");
  await screen.findByRole("button", { name: "编辑目标" });
  await screen.findByRole("button", { name: "进展" });
}
test("Task forms operate the real Web/MCP core through create, status, progress, decision, artifact and handoff", async () => {
  await createTask();
  await fill("新状态", "active");
  await fill("变化原因", "Start review");
  await click("记录状态变化");
  await waitFor(() =>
    expect(
      (screen.getByLabelText("变化原因") as HTMLTextAreaElement).value,
    ).toBe(""),
  );
  await click("进展");
  await fill("本次进展", "Read all changed files");
  await fill("已执行的检查", "cargo test: passed");
  await click("记录进展");
  await screen.findByText("Read all changed files");
  await click("决策");
  await fill("决策", "Preserve both devices' edits");
  await fill("理由与权衡", "Causal history prevents lost updates");
  await click("记录决策");
  await screen.findByText("Causal history prevents lost updates");
  await click("产物");
  await fill("产物名称", "Review notes");
  await fill("可携带的引用", "project:docs/review.md");
  await fill("验证说明", "Read locally; verify again on the next device");
  await click("登记产物");
  await screen.findByText("project:docs/review.md");
  await click("接续");
  await fill("目标 agent", "codex");
  await click("生成接续材料");
  await screen.findByLabelText("接续指令");
  const prompt = (screen.getByLabelText("接续指令") as HTMLTextAreaElement)
    .value;
  expect(prompt).toContain("Read all changed files");
  expect(prompt).toContain("Causal history prevents lost updates");
  expect(prompt).toContain("project:docs/review.md");
  await fill("目标设备工作目录", "/tmp");
  await click("生成使用此任务的启动计划");
  const plan = await screen.findByLabelText("任务启动计划");
  expect(plan.textContent).toContain('"executed": false');
  await fill("目标设备工作目录", directory);
  expect(screen.queryByLabelText("任务启动计划")).toBeNull();
  const persisted = await call<{ entities: Entity[] }>("entity.list", {
    kind: "task",
  });
  const task = persisted.entities[0];
  expect(task.heads[0].data.artifacts).toHaveLength(1);
  expect(task.heads[0].data.progress).toHaveLength(2);
  await click("目标与状态");
  await fill("新状态", "done");
  await fill("完成结论", "All evidence checked");
  await click("记录状态变化");
  await screen.findByText("All evidence checked");
  await click("接续");
  expect(
    (screen.getByRole("button", { name: "生成接续材料" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  await screen.findByText("先重新打开已结束的任务");
});
test("Stale UI saves show a conflict and retain the user's draft instead of replacing newer records", async () => {
  await createTask();
  await click("编辑目标");
  await fill("任务目标", "My unsaved goal");
  const all = await call<{ entities: Entity[] }>("entity.list", {
    kind: "task",
  });
  const task = all.entities[0];
  const updated = spawnSync(
    binary,
    ["--data-dir", dataDir, "call", "entity.update", "--input", "-"],
    {
      encoding: "utf8",
      input: JSON.stringify({
        id: task.id,
        expected_revision: task.heads[0].revision,
        data: { ...task.heads[0].data, goal: "Updated by another interface" },
      }),
    },
  );
  expect(updated.status).toBe(0);
  await click("保存任务");
  await screen.findByRole("alert");
  expect((screen.getByLabelText("任务目标") as HTMLTextAreaElement).value).toBe(
    "My unsaved goal",
  );
  const current = await call<Entity>("entity.get", { id: task.id });
  expect(current.heads[0].data.goal).toBe("Updated by another interface");
});
test("Read-only task UI disables record mutations while still allowing inspection and handoff", async () => {
  const task = await call<Entity>("entity.create", {
    kind: "task",
    name: "Readonly review",
    data: { goal: "Inspect only", next_steps: ["Read evidence"] },
  });
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: false,
  });
  await connect();
  ui(false);
  fireEvent.click(
    await screen.findByRole("button", { name: /^Readonly review/ }),
  );
  await screen.findByRole("button", { name: "编辑目标" });
  expect(
    (screen.getByRole("button", { name: "编辑目标" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  expect(
    (
      (await screen.findByRole("button", {
        name: "记录状态变化",
      })) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  await click("接续");
  await click("生成接续材料");
  await screen.findByLabelText("接续指令");
  const current = await call<Entity>("entity.get", { id: task.id });
  expect(current.heads[0].revision).toBe(task.heads[0].revision);
});

test("Unsubmitted progress remains across task views and protects task changes", async () => {
  await createTask();
  const second = await call<Entity>("entity.create", {
    kind: "task",
    name: "Second task",
    data: { goal: "Another goal", next_steps: ["Another step"] },
  });
  await click("进展");
  await fill("本次进展", "Unsaved investigation");
  await fill("已执行的检查", "Check still being recorded");
  await click("决策");
  await fill("决策", "Draft decision");
  await fill("理由与权衡", "Draft rationale");
  await click("进展");
  expect((screen.getByLabelText("本次进展") as HTMLTextAreaElement).value).toBe(
    "Unsaved investigation",
  );
  const event = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(event);
  expect(event.defaultPrevented).toBe(true);
  const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  await click("＋ 新建任务");
  expect(confirm).toHaveBeenCalled();
  expect(screen.queryByLabelText("任务名称")).toBeNull();
  expect(
    (await call<Entity>("entity.get", { id: second.id })).heads[0].data.goal,
  ).toBe("Another goal");
});
test("Identity forms keep their real capability bindings and device-local selection after task UI changes", async () => {
  const cap = await call<Entity>("entity.create", {
    kind: "capability",
    name: "Source rules",
    data: { description: "Check citations" },
  });
  const mcp = await call<Entity>("entity.create", {
    kind: "mcp",
    name: "Local tools",
    data: {},
  });
  render(
    <IdentityWorkspace
      writable
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await click("＋ 新建身份");
  await fill("身份名称", "Research identity");
  await fill("角色说明", "Research work");
  await fill("身份补充提示词（常驻）", "Verify claims before reporting");
  await fill("偏好 agent", "codex");
  fireEvent.click(
    await screen.findByRole("checkbox", { name: /Source rules/ }),
  );
  fireEvent.click(screen.getByRole("checkbox", { name: /Local tools/ }));
  await click("保存身份");
  await screen.findByRole("button", { name: "编辑身份" });
  await click("设为本机当前身份");
  await waitFor(async () => {
    const current = await call<{
      state: string;
      context: { identity: StoredEvent };
    }>("identity.current");
    expect(current.state).toBe("ready");
    expect(current.context.identity.name).toBe("Research identity");
  });
  const all = await call<{ entities: Entity[] }>("entity.list", {
    kind: "identity",
  });
  expect(all.entities[0].heads[0].data.capability_ids).toEqual([cap.id]);
  expect(all.entities[0].heads[0].data.mcp_ids).toEqual([mcp.id]);
  await click("检查关联");
  await screen.findByText("指引与关联记录有效");
  await click("清除当前身份");
  await waitFor(async () =>
    expect((await call<{ state: string }>("identity.current")).state).toBe(
      "none",
    ),
  );
});

async function enableIsolatedProbes() {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
    probes: true,
  });
  await connect();
}
test("MCP forms separate synced definitions, local maps, manual checks and registration plans against the real core", async () => {
  await enableIsolatedProbes();
  render(
    <McpWorkspace
      writable
      admin
      probes
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await click("＋ 新建 MCP");
  await fill("MCP 名称", "Local fixture tools");
  await fill("注册名称", "fixture-tools");
  await fill("程序提示", "continuo");
  await click("保存 MCP 定义");
  await click("配置本机映射");
  await fill("可执行文件", binary);
  await fill(
    "命令参数（JSON 数组）",
    JSON.stringify([
      "--data-dir",
      path.join(directory, "isolated-mcp-server"),
      "mcp",
    ]),
  );
  await click("保存本机映射");
  await click("生成 MCP 注册计划");
  await screen.findByText(/"config_written": false/);
  expect(
    (screen.getByLabelText("可复制的注册文档") as HTMLTextAreaElement).value,
  ).toContain("fixture-tools");
  const confirmation = vi.spyOn(window, "confirm").mockReturnValue(false);
  await click("检查连接（需确认）");
  const checkDialog = await screen.findByRole("alertdialog", {
    name: "检查 MCP 连接？",
  });
  expect(checkDialog.textContent).toContain(binary);
  await act(async () => {
    fireEvent.click(within(checkDialog).getByRole("button", { name: "取消" }));
  });
  expect(confirmation).not.toHaveBeenCalled();
  const all = (
    await call<{ entities: Entity[] }>("entity.list", { kind: "mcp" })
  ).entities;
  expect(
    (
      await call<{ connection: { state: string } }>("mcp.inspect", {
        id: all[0].id,
        target_agent: "codex",
      })
    ).connection.state,
  ).toBe("not_checked");
  await click("检查连接（需确认）");
  await click("执行检查");
  await screen.findByText("检查成功");
  await click("清除本机映射");
  await click("清除映射");
  await screen.findByText("这台设备尚未配置运行命令");
  expect(
    screen
      .getByRole("button", { name: "检查连接（需确认）" })
      .matches(":disabled"),
  ).toBe(true);
});

test("MCP connection check cancellation remains available while the protocol request is pending", async () => {
  await enableIsolatedProbes();
  const file = path.join(directory, "isolated-hanging-server.mjs");
  await writeFile(file, "process.stdin.resume();\n");
  const record = await call<Entity>("entity.create", {
    kind: "mcp",
    name: "Hanging fixture",
    data: { server_key: "hanging-fixture" },
  });
  await call("mcp.map", {
    id: record.id,
    expected_revision: record.heads[0].revision,
    expected_mapping_revision: "none",
    mapping: { executable: process.execPath, args: [file] },
  });
  vi.spyOn(window, "confirm").mockReturnValue(true);
  render(
    <McpWorkspace
      writable
      admin
      probes
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await click(/Hanging fixture/);
  await click("检查连接（需确认）");
  await click("执行检查");
  await screen.findByRole("button", { name: "取消连接检查" });
  await waitFor(async () =>
    expect(
      (
        await call<{ connection: { state: string } }>("mcp.inspect", {
          id: record.id,
          target_agent: "codex",
        })
      ).connection.state,
    ).toBe("running"),
  );
  await click("取消连接检查");
  await screen.findByText("已取消");
  const inspect = await call<{ connection: { state: string } }>("mcp.inspect", {
    id: record.id,
    target_agent: "codex",
  });
  expect(inspect.connection.state).toBe("cancelled");
});

async function sessionFixture() {
  const task = await call<Entity>("entity.create", {
    kind: "task",
    name: "Linked task",
    data: { goal: "Continue recorded work", next_steps: ["Check source"] },
  });
  return {
    task,
    session: await call<Entity>("session.register", {
      name: "Recorded session",
      data: {
        agent: "codex",
        native_session_id: "fixture-native-id",
        task_id: task.id,
        summary: "Review reached verification",
      },
    }),
  };
}
function sessionUi(writable = true, refreshSignal: unknown = 0) {
  return (
    <SessionWorkspace
      writable={writable}
      admin={true}
      adapters={adapters}
      refreshSignal={refreshSignal}
      onChange={async () => {}}
    />
  );
}
test("Session UI registers links, generates fresh handoff context and records cancellation without process execution", async () => {
  const task = await call<Entity>("entity.create", {
    kind: "task",
    name: "Linked task",
    data: { goal: "Review change", next_steps: ["Read tests"] },
  });
  render(sessionUi());
  await click("＋ 登记会话");
  await fill("会话名称", "New recorded session");
  await fill("来源 agent", "codex");
  await fill("原生会话 ID", "fixture-native-id");
  await screen.findByRole("option", { name: "Linked task" });
  await fill("关联任务", task.id);
  await fill("可携带的会话摘要", "Reviewed source, verify tests next");
  await click("保存会话");
  await screen.findByRole("button", { name: "编辑会话关联" });
  await click("生成会话接续材料");
  const packet = await screen.findByLabelText("会话接续指令");
  expect((packet as HTMLTextAreaElement).value).toContain("Reviewed source");
  expect((packet as HTMLTextAreaElement).value).not.toContain(
    "fixture-native-id",
  );
  await fill("接续设备工作目录", dataDir);
  await fill("接续目标 agent", "hermes");
  await click("生成新会话接续计划");
  expect((await screen.findByLabelText("会话计划")).textContent).toContain(
    '"executed": false',
  );
  expect(screen.getByLabelText("会话计划").textContent).not.toContain(
    "fixture-native-id",
  );
  await fill("会话新状态", "cancelled");
  await fill("会话变化原因", "Stop this recorded work");
  await click("记录会话状态");
  await waitFor(() =>
    expect(
      screen
        .getByRole("button", { name: "生成会话接续材料" })
        .matches(":disabled"),
    ).toBe(true),
  );
});
test("Session environment is local, needs explicit native-state confirmation, and supports discard and clearing", async () => {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
  });
  await connect();
  const { session } = await sessionFixture();
  render(sessionUi());
  await click(/Recorded session/);
  await screen.findByRole("button", { name: "编辑会话关联" });
  await click("配置本机环境");
  await fill("本机 agent 可执行路径", binary);
  await fill("本机工作目录", dataDir);
  await fill("本机账号引用", "credential:test-reference");
  await click("保存本机环境");
  await waitFor(() =>
    expect(
      screen
        .getByRole("button", { name: "生成原生恢复计划" })
        .matches(":disabled"),
    ).toBe(true),
  );
  await click("配置本机环境");
  const confirm = screen.getByLabelText(
    "我已确认这台设备和所用账号下存在这个原生会话",
  );
  fireEvent.click(confirm);
  await click("保存本机环境");
  await click("生成原生恢复计划");
  expect((await screen.findByLabelText("会话计划")).textContent).toContain(
    '"mode": "native_resume"',
  );
  expect(screen.getByLabelText("会话计划").textContent).toContain(
    '"account_authentication_verified": false',
  );
  await click("编辑会话关联");
  await fill("会话名称", "Unsaved rename");
  vi.spyOn(window, "confirm").mockReturnValue(false);
  await click("取消编辑");
  expect((screen.getByLabelText("会话名称") as HTMLInputElement).value).toBe(
    "Unsaved rename",
  );
  vi.mocked(window.confirm).mockReturnValue(true);
  await click("取消编辑");
  expect(
    (await call<Entity>("entity.get", { id: session.id })).heads[0].name,
  ).toBe("Recorded session");
  await click("清除本机环境");
  await waitFor(() =>
    expect(
      screen
        .getByRole("button", { name: "生成原生恢复计划" })
        .matches(":disabled"),
    ).toBe(true),
  );
});
test("Session stale edits retain draft and readonly UI prevents mutations", async () => {
  const { session } = await sessionFixture();
  const view = render(sessionUi());
  await click(/Recorded session/);
  await click("编辑会话关联");
  await fill("会话名称", "Draft preserved");
  await call("entity.update", {
    id: session.id,
    expected_revision: session.heads[0].revision,
    name: "Other entry update",
  });
  await click("保存会话");
  await screen.findByRole("alert");
  expect((screen.getByLabelText("会话名称") as HTMLInputElement).value).toBe(
    "Draft preserved",
  );
  view.unmount();
  render(sessionUi(false));
  expect(
    screen.getByRole("button", { name: "＋ 登记会话" }).matches(":disabled"),
  ).toBe(true);
  await click(/Other entry update/);
  await screen.findByRole("button", { name: "编辑会话关联" });
  expect(
    screen.getByRole("button", { name: "编辑会话关联" }).matches(":disabled"),
  ).toBe(true);
  expect(
    screen.getByRole("button", { name: "配置本机环境" }).matches(":disabled"),
  ).toBe(true);
});

test("Session checks refresh when linked task changes and remove plans from the old context", async () => {
  const { session, task } = await sessionFixture();
  const view = render(sessionUi());
  await click(/Recorded session/);
  await click("生成会话接续材料");
  await screen.findByLabelText("会话接续指令");
  await call("entity.delete", {
    id: task.id,
    expected_revision: task.heads[0].revision,
  });
  view.rerender(sessionUi(true, 1));
  await screen.findByText("关联任务缺失、已删除或有冲突");
  expect(screen.queryByLabelText("会话接续指令")).toBeNull();
  expect(
    screen
      .getByRole("button", { name: "生成会话接续材料" })
      .matches(":disabled"),
  ).toBe(true);
  expect(
    (await call<Entity>("entity.get", { id: session.id })).heads[0].revision,
  ).toBe(session.heads[0].revision);
});

async function syncUi(allowed = true) {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
    sync: allowed,
  });
  await connect();
  render(
    <SyncWorkspace
      writable={true}
      admin={true}
      networkAllowed={allowed}
      refreshSignal={0}
      onChange={async () => {}}
      onOpenModule={() => {}}
    />,
  );
}
function fixtureGit(args: string[]) {
  const result = spawnSync("git", args, { encoding: "utf8" });
  expect(result.status).toBe(0);
}
function secondCall(vault: string, method: string, params: object = {}) {
  const result = spawnSync(
    binary,
    ["--data-dir", vault, "--allow-sync", "call", method, "--input", "-"],
    { encoding: "utf8", input: JSON.stringify(params) },
  );
  expect(result.status).toBe(0);
  return JSON.parse(result.stdout).data;
}
async function configureSyncForm() {
  const remote = path.join(directory, "storage.git"),
    key = path.join(directory, "key");
  fixtureGit(["init", "--bare", "--quiet", remote]);
  await click("配置同步存储");
  await fill("用户存储地址", remote);
  await fill("本机工作区密钥文件", key);
  await click("为新工作区生成密钥");
  await click("保存同步配置");
  await waitFor(() =>
    expect(screen.queryByLabelText("用户存储地址")).toBeNull(),
  );
  return { remote, key };
}
test("Sync forms configure a real encrypted fixture, preview pending records, synchronize, pause and safely retry", async () => {
  vi.spyOn(window, "confirm").mockReturnValue(true);
  await call("entity.create", {
    kind: "task",
    name: "Real portable record",
    data: { goal: "Check" },
  });
  await syncUi();
  const { remote } = await configureSyncForm();
  await click("检查远端待同步");
  await waitFor(async () =>
    expect((await call<any>("sync.inspect")).pending_upload).toBe(1),
  );
  const branches = spawnSync("git", ["--git-dir", remote, "branch", "--list"], {
    encoding: "utf8",
  });
  expect(branches.stdout.trim()).toBe("");
  // The precheck exposes pending counts before its background job completes.
  // Wait for the actual control to become available before requesting sync.
  await waitFor(
    () =>
      expect(
        (
          screen.getByRole("button", {
            name: "同步 / 安全重试",
          }) as HTMLButtonElement
        ).disabled,
      ).toBe(false),
    { timeout: 5000 },
  );
  await click("同步 / 安全重试");
  await waitFor(
    async () =>
      expect((await call<any>("sync.inspect")).pending_upload).toBe(0),
    { timeout: 5000 },
  );
  await click("停用本机同步");
  await screen.findByRole("button", { name: "恢复本机同步" });
  expect(
    (
      screen.getByRole("button", {
        name: "同步 / 安全重试",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  expect((await call<any>("sync.inspect")).device_revocation_supported).toBe(
    false,
  );
  await click("恢复本机同步");
  await click("同步 / 安全重试");
  await waitFor(async () =>
    expect((await call<any>("sync.inspect")).job.result.uploaded).toBe(0),
  );
}, 20000);
test("Sync recovery previews explicit history, cancellation makes no write, and restore preserves the tombstone", async () => {
  const record = await call<Entity>("entity.create", {
    kind: "task",
    name: "Restore work",
    data: { goal: "Kept goal" },
  });
  const tombstone = await call<Entity>("entity.delete", {
    id: record.id,
    expected_revision: record.heads[0].revision,
  });
  await syncUi(false);
  await fill("已删除的记录", record.id);
  await fill("要恢复的历史 revision", record.heads[0].revision);
  await click("查看历史版本");
  await screen.findByLabelText("恢复版本预览");
  await click("取消恢复");
  expect(
    (await call<Entity>("entity.get", { id: record.id })).heads[0].deleted,
  ).toBe(true);
  await fill("已删除的记录", record.id);
  await fill("要恢复的历史 revision", record.heads[0].revision);
  await click("查看历史版本");
  await click("恢复所选版本");
  await waitFor(async () =>
    expect(
      (await call<Entity>("entity.get", { id: record.id })).heads[0].deleted,
    ).toBe(false),
  );
  const restored = await call<Entity>("entity.get", { id: record.id });
  expect(restored.heads[0].parents).toEqual([tombstone.heads[0].revision]);
  expect(
    (await call<any>("entity.history", { id: record.id })).total_versions,
  ).toBe(3);
  expect(
    (
      screen.getByRole("button", {
        name: "同步 / 安全重试",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
});
test("Sync conflicts keep both real encrypted device versions until an explicit merge references both", async () => {
  vi.spyOn(window, "confirm").mockReturnValue(true);
  await syncUi();
  const { remote, key } = await configureSyncForm();
  const a = await call<Entity>("entity.create", {
    kind: "task",
    name: "Concurrent work",
    data: { goal: "Initial" },
  });
  await call("sync.run");
  const other = path.join(directory, "other");
  secondCall(other, "sync.configure", { remote, key_file: key });
  secondCall(other, "sync.run");
  await call("entity.update", {
    id: a.id,
    expected_revision: a.heads[0].revision,
    data: { goal: "Mini choice" },
  });
  secondCall(other, "entity.update", {
    id: a.id,
    expected_revision: a.heads[0].revision,
    data: { goal: "Air choice" },
  });
  secondCall(other, "sync.run");
  await call("sync.run");
  await click("刷新同步状态");
  await click("核对并整理版本");
  const conflicted = await call<Entity>("entity.get", { id: a.id });
  expect(conflicted.heads).toHaveLength(2);
  await fill("整理后的记录内容", JSON.stringify({ goal: "Keep both choices" }));
  await click("保存冲突整理");
  await waitFor(async () =>
    expect((await call<Entity>("entity.get", { id: a.id })).conflicted).toBe(
      false,
    ),
  );
  const merged = await call<Entity>("entity.get", { id: a.id });
  expect(merged.heads[0].parents.sort()).toEqual(
    conflicted.heads.map((h) => h.revision).sort(),
  );
  expect(merged.heads[0].data.goal).toBe("Keep both choices");
}, 20000);

async function managedUi(allowed = true) {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
    processes: allowed,
  });
  await connect();
  const entity = await call<any>("entity.create", {
    kind: "mcp",
    name: "Owned test server",
    data: { transport: "stdio", server_key: "owned" },
  });
  await call("mcp.map", {
    id: entity.id,
    expected_revision: entity.heads[0].revision,
    expected_mapping_revision: "none",
    mapping: { executable: binary, args: ["mcp"] },
  });
  render(
    <ManagedWorkspace
      adapters={adapters}
      writable={true}
      admin={true}
      executionAllowed={allowed}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  return entity;
}
test("Managed forms preview, confirm deployment, retain rollback versions and control a real built-in process", async () => {
  const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
  const e = await managedUi();
  await fill("MCP 定义", e.id);
  await click("预览配置文件");
  await screen.findByLabelText("配置预览");
  await click("确认投递配置");
  await screen.findByText("完整性：文件完整");
  const first = await call<any>("deployment.inspect", {
    target_agent: "codex",
  });
  await click("预览配置文件");
  await click("确认投递配置");
  await waitFor(async () =>
    expect(
      (await call<any>("deployment.inspect", { target_agent: "codex" }))
        .expected_revision,
    ).not.toBe(first.expected_revision),
  );
  await click("回滚上一选择");
  await waitFor(async () =>
    expect(
      (await call<any>("deployment.inspect", { target_agent: "codex" })).active
        .generation,
    ).toBe(first.active.generation),
  );
  await fill("运行时长（毫秒）", "10000");
  await fill("超时（毫秒）", "15000");
  confirm.mockReturnValue(false);
  await click("确认启动模拟程序");
  expect((await call<any>("process.list")).runs).toHaveLength(0);
  confirm.mockReturnValue(true);
  await click("确认启动模拟程序");
  await waitFor(
    () =>
      expect(screen.getByLabelText("运行标准输出").textContent).toContain(
        "Continuo simulator only",
      ),
    { timeout: 5000 },
  );
  expect(
    screen.getByRole("button", { name: "回滚上一选择" }).matches(":disabled"),
  ).toBe(true);
  await click("停止此运行");
  await waitFor(
    () => expect(screen.getByRole("status").textContent).toContain("已停止"),
    { timeout: 5000 },
  );
  expect(screen.getByText(/子进程结束：已确认并回收/)).toBeTruthy();
  expect((await call<any>("process.list")).runs[0].real_agent_executed).toBe(
    false,
  );
});
test("Managed Web UI exposes closed execution and service rejects direct escalation", async () => {
  await managedUi(false);
  expect(
    screen
      .getByRole("button", { name: "确认启动模拟程序" })
      .matches(":disabled"),
  ).toBe(true);
  expect(screen.getByText(/执行能力默认关闭/)).toBeTruthy();
  await expect(
    call("process.start", { confirm_simulation: true }),
  ).rejects.toThrow("当前入口未获授权");
});

test("Audit: refresh invalidates task material when its linked identity is deleted", async () => {
  const identity = await call<Entity>("entity.create", {
    kind: "identity",
    name: "Linked identity",
    data: { instructions: "Reviewed context" },
  });
  const task = await call<Entity>("entity.create", {
    kind: "task",
    name: "Dependent task",
    data: { identity_id: identity.id, goal: "Continue", next_steps: ["Check"] },
  });
  const props = { writable: true, adapters, onChange: async () => {} };
  const view = render(<TaskWorkspace {...props} refreshSignal={0} />);
  await click(/Dependent task/);
  await click("接续");
  await click("生成接续材料");
  await screen.findByLabelText("接续指令");
  await call("entity.delete", {
    id: identity.id,
    expected_revision: identity.heads[0].revision,
  });
  view.rerender(<TaskWorkspace {...props} refreshSignal={1} />);
  await waitFor(() => expect(screen.queryByLabelText("接续指令")).toBeNull());
  expect(
    (await call<Entity>("entity.get", { id: task.id })).heads[0].revision,
  ).toBe(task.heads[0].revision);
});

test("Device metadata has no product entry and late page responses cannot replace identity records or drafts", async () => {
  await call("entity.create", {
    kind: "task",
    name: "Unrelated task",
    data: { goal: "Keep task separate" },
  });
  const role = await call<Entity>("entity.create", {
    kind: "identity",
    name: "Fixture role",
    data: { instructions: "Own instructions" },
  });
  localStorage.setItem(
    NAVIGATION_KEY,
    JSON.stringify({ optional: { task: true, session: true } }),
  );
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  const nav = screen.getByRole("navigation");
  expect(within(nav).queryByRole("button", { name: /^设备/ })).toBeNull();
  expect(
    screen.queryByRole("button", { name: /设备信息与环境说明/ }),
  ).toBeNull();
  await screen.findByText("5 个基础模块");
  const catalog = await call<any>("system.describe");
  expect(
    catalog.operations.find((o: any) => o.method === "entity.create")
      .input_schema.properties.kind.enum,
  ).not.toContain("device");
  expect((await call<any>("system.status")).device_id).toMatch(
    /^[0-9a-f-]{36}$/,
  );
  const delayed = holdResponse("entity.list", (p) => !p.kind);
  fireEvent.click(within(nav).getByRole("button", { name: /Agent 配置/ }));
  await waitFor(() => expect(delayed.isHeld()).toBe(true));
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await clickTab("仓库");
  await screen.findByRole("button", { name: /Fixture role/ });
  delayed.release();
  await new Promise((resolve) => setTimeout(resolve, 30));
  expect(screen.queryByRole("button", { name: /Unrelated task/ })).toBeNull();
  await click(/Fixture role/);
  await click("编辑身份");
  await fill("身份补充提示词（常驻）", "Unsaved role instructions");
  const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  fireEvent.click(within(nav).getByRole("button", { name: /任务/ }));
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect(confirm).not.toHaveBeenCalled();
  expect(
    (screen.getByLabelText("身份补充提示词（常驻）") as HTMLTextAreaElement)
      .value,
  ).toBe("Unsaved role instructions");
  expect(
    (await call<Entity>("entity.get", { id: role.id })).heads[0].data
      .instructions,
  ).toBe("Own instructions");
  await call("entity.update", {
    id: role.id,
    expected_revision: role.heads[0].revision,
    data: { instructions: "Updated by another interface" },
  });
  await click("刷新状态 ↻");
  await click("保存身份");
  await screen.findByRole("alert");
  expect(
    (screen.getByLabelText("身份补充提示词（常驻）") as HTMLTextAreaElement)
      .value,
  ).toBe("Unsaved role instructions");
  expect(
    (await call<Entity>("entity.get", { id: role.id })).heads[0].data
      .instructions,
  ).toBe("Updated by another interface");
});

test("Audit: sync saves freeze submitted drafts and historical previews bind the exact source", async () => {
  vi.spyOn(window, "confirm").mockReturnValue(true);
  await syncUi();
  const key = path.join(directory, "temporary-key"),
    remote = path.join(directory, "isolated-storage.git");
  fixtureGit(["init", "--bare", "--quiet", remote]);
  await call("sync.key_generate", { path: key });
  await click("配置同步存储");
  await fill("用户存储地址", remote);
  await fill("本机工作区密钥文件", key);
  const save = holdResponse("sync.configure");
  await click("保存同步配置");
  await waitFor(() => expect(save.isHeld()).toBe(true));
  expect(screen.getByLabelText("用户存储地址").matches(":disabled")).toBe(true);
  expect(
    screen.getByRole("button", { name: "取消配置编辑" }).matches(":disabled"),
  ).toBe(true);
  save.release();
  await waitFor(() =>
    expect(screen.queryByLabelText("用户存储地址")).toBeNull(),
  );
  const e = await call<Entity>("entity.create", {
    kind: "task",
    name: "Restore exact version",
    data: { goal: "Original" },
  });
  const next = await call<Entity>("entity.update", {
    id: e.id,
    expected_revision: e.heads[0].revision,
    data: { goal: "Later" },
  });
  await call("entity.delete", {
    id: e.id,
    expected_revision: next.heads[0].revision,
  });
  await click("刷新同步状态");
  await fill("已删除的记录", e.id);
  await fill("要恢复的历史 revision", e.heads[0].revision);
  const preview = holdResponse("entity.history_version");
  await click("查看历史版本");
  await waitFor(() => expect(preview.isHeld()).toBe(true));
  expect(
    screen.getByLabelText("要恢复的历史 revision").matches(":disabled"),
  ).toBe(true);
  expect(
    screen.getByRole("button", { name: "取消恢复" }).matches(":disabled"),
  ).toBe(true);
  preview.release();
  await screen.findByLabelText("恢复版本预览");
  await fill("要恢复的历史 revision", next.heads[0].revision);
  expect(screen.queryByLabelText("恢复版本预览")).toBeNull();
  expect(
    screen.getByRole("button", { name: "恢复所选版本" }).matches(":disabled"),
  ).toBe(true);
  await click("查看历史版本");
  await screen.findByLabelText("恢复版本预览");
  await click("恢复所选版本");
  await waitFor(async () =>
    expect(
      (await call<Entity>("entity.get", { id: e.id })).heads[0].data.goal,
    ).toBe("Later"),
  );
});

test("Audit: refresh observes external MCP and session mapping clears without a portable revision change", async () => {
  await enableIsolatedProbes();
  const m = await call<Entity>("entity.create", {
    kind: "mcp",
    name: "Mapped server",
    data: { server_key: "mapped" },
  });
  await call("mcp.map", {
    id: m.id,
    expected_revision: m.heads[0].revision,
    expected_mapping_revision: "none",
    mapping: { executable: binary, args: ["mcp"] },
  });
  const props = {
    writable: true,
    admin: true,
    probes: true,
    adapters,
    onChange: async () => {},
  };
  const view = render(<McpWorkspace {...props} refreshSignal={0} />);
  await click(/Mapped server/);
  await click("生成 MCP 注册计划");
  await screen.findByLabelText("可复制的注册文档");
  const mi = await call<any>("mcp.inspect", {
    id: m.id,
    target_agent: "codex",
  });
  await call("mcp.clear_mapping", {
    id: m.id,
    expected_mapping_revision: mi.mapping.revision,
  });
  view.rerender(<McpWorkspace {...props} refreshSignal={1} />);
  await waitFor(() =>
    expect(screen.queryByLabelText("可复制的注册文档")).toBeNull(),
  );
  await screen.findByText("这台设备尚未配置运行命令");
  view.unmount();
  const { session } = await sessionFixture();
  await call("session.map", {
    id: session.id,
    expected_revision: session.heads[0].revision,
    expected_mapping_revision: "none",
    mapping: {
      executable: binary,
      cwd: dataDir,
      state_present_confirmed: true,
    },
  });
  const sv = render(sessionUi());
  await click(/Recorded session/);
  await click("生成原生恢复计划");
  await screen.findByLabelText("会话计划");
  const si = await call<any>("session.inspect", { id: session.id });
  await call("session.clear_mapping", {
    id: session.id,
    expected_mapping_revision: si.mapping.revision,
  });
  sv.rerender(sessionUi(true, 1));
  await waitFor(() => expect(screen.queryByLabelText("会话计划")).toBeNull());
  await waitFor(() =>
    expect(
      screen
        .getByRole("button", { name: "生成原生恢复计划" })
        .matches(":disabled"),
    ).toBe(true),
  );
});

async function nativeUiFixture(view: "settings" | "content" = "settings") {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
  });
  await connect();
  const root = await realpath(directory);
  const home = path.join(root, "hermes");
  await mkdir(path.join(home, "profiles", "mambo"), { recursive: true });
  await writeFile(
    path.join(home, "profiles", "mambo", "SOUL.md"),
    "Original personal instructions",
  );
  const prompt = await call<Entity>("entity.create", {
    kind: "prompt",
    name: "Common prompt",
    data: { body: "Always verify results." },
  });
  const reference = await call<Entity>("entity.create", {
    kind: "reference",
    name: "Business reference",
    data: {
      description: "Read when business facts are needed",
      body: "REFERENCE BODY ONLY ON DEMAND",
    },
  });
  const identity = await call<Entity>("entity.create", {
    kind: "identity",
    name: "Personal role",
    data: { prompt_ids: [prompt.id], reference_ids: [reference.id] },
  });
  render(
    view === "settings" ? (
      <AgentSettings writable admin adapters={adapters} refreshSignal={0} />
    ) : (
      <IdentityLibrary
        writable
        admin
        adapters={adapters}
        refreshSignal={0}
        onChange={async () => {}}
      />
    ),
  );
  return { home, prompt, reference, identity };
}
test("Native profile UI discovers Hermes homes and applies reference indexes without preloading bodies", async () => {
  const f = await nativeUiFixture();
  fireEvent.click(screen.getByRole("tab", { name: "本机实例" }));
  await click("添加实例");
  await fill("配置根目录（留空使用默认位置）", f.home);
  await click("查找本机 profiles 与路径");
  await fill("目标 profile", "mambo");
  await screen.findByText(path.join(f.home, "profiles", "mambo", "SOUL.md"));
  await fill("目标名称", "Hermes personal");
  await click("保存本机目标");
  await screen.findByRole("heading", {
    name: "Hermes personal",
  });
  fireEvent.click(screen.getByRole("tab", { name: "应用与更新" }));
  if (!screen.queryByLabelText("身份或预设"))
    fireEvent.click(screen.getByRole("tab", { name: "应用与更新" }));
  await screen.findByRole("option", { name: "身份 · Personal role" });
  await fill("身份或预设", f.identity.id);
  const t = (
    await call<{ targets: { target: { id: string } }[] }>("target.list")
  ).targets[0].target;
  await fill("本机投递目标", t.id);
  await click("预览文件差异");
  await screen.findByRole("heading", { name: "常驻提示词 · Hermes personal" });
  const resident = screen.getByRole("heading", {
    name: "常驻提示词 · Hermes personal",
  }).nextElementSibling!;
  expect(resident.textContent).toContain("Always verify");
  expect(resident.textContent).toContain("Business reference");
  expect(resident.textContent).not.toContain("REFERENCE BODY");
  await click("应用上述文件修改");
  await screen.findByRole("heading", { name: "原生文件已更新" });
  expect(
    await readFile(path.join(f.home, "profiles", "mambo", "SOUL.md"), "utf8"),
  ).not.toContain("REFERENCE BODY");
  expect(
    await readFile(
      path.join(
        f.home,
        "profiles",
        "mambo",
        "continuo-references",
        f.reference.id + ".md",
      ),
      "utf8",
    ),
  ).toContain("REFERENCE BODY");
  expect(screen.getByText(/当前会话加载尚未验证/)).toBeTruthy();
});
test("Reference editor saves through real core and projects edits only to already-applied targets", async () => {
  const f = await nativeUiFixture("content");
  const t = await call<{ target: { id: string } }>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Personal target",
  });
  const p = await call<{ plan_digest: string }>("configuration.preview", {
    id: f.identity.id,
    target_id: t.target.id,
  });
  await call("configuration.apply", {
    id: f.identity.id,
    target_id: t.target.id,
    plan_digest: p.plan_digest,
    confirm_apply: true,
  });
  fireEvent.click(screen.getByRole("tab", { name: "References" }));
  await click(/Business reference/);
  await click("编辑");
  await fill(
    "参考正文 · 不进入常驻提示词",
    "UPDATED REFERENCE STILL ON DEMAND",
  );
  await click("保存References");
  await screen.findByRole("status");
  expect(screen.getByRole("status").textContent).toContain("1 个已应用目标");
  expect(
    await readFile(
      path.join(
        f.home,
        "profiles",
        "mambo",
        "continuo-references",
        f.reference.id + ".md",
      ),
      "utf8",
    ),
  ).toContain("UPDATED REFERENCE");
  expect(
    await readFile(path.join(f.home, "profiles", "mambo", "SOUL.md"), "utf8"),
  ).not.toContain("UPDATED REFERENCE");
});
test("Native preview becomes stale after external file changes and UI reports failure without overwriting", async () => {
  const f = await nativeUiFixture();
  const t = await call<{ target: { id: string } }>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Personal target",
  });
  cleanup();
  render(
    <AgentSettings writable admin adapters={adapters} refreshSignal={0} />,
  );
  if (!screen.queryByLabelText("身份或预设"))
    fireEvent.click(screen.getByRole("tab", { name: "应用与更新" }));
  await screen.findByRole("option", { name: "身份 · Personal role" });
  await fill("身份或预设", f.identity.id);
  await fill("本机投递目标", t.target.id);
  await click("预览文件差异");
  await screen.findByRole("heading", { name: "常驻提示词 · Personal target" });
  await writeFile(
    path.join(f.home, "profiles", "mambo", "SOUL.md"),
    "External edit after preview",
  );
  await click("应用上述文件修改");
  await screen.findByRole("alert");
  expect(screen.queryByRole("heading", { name: "原生文件已更新" })).toBeNull();
  expect(
    await readFile(path.join(f.home, "profiles", "mambo", "SOUL.md"), "utf8"),
  ).toBe("External edit after preview");
});

test("Bound target UI edits and detaches records without deleting native files, and restores management", async () => {
  const f = await nativeUiFixture();
  fireEvent.click(screen.getByRole("tab", { name: "本机实例" }));
  await click("添加实例");
  await fill("配置根目录（留空使用默认位置）", f.home);
  await click("查找本机 profiles 与路径");
  await fill("目标 profile", "mambo");
  await fill("目标名称", "Personal Hermes");
  await click("保存本机目标");
  await screen.findByRole("heading", { name: "Personal Hermes" });
  await click("编辑目标");
  await fill("目标名称", "Renamed Hermes");
  await click("保存目标修改");
  await screen.findByRole("heading", { name: "Renamed Hermes" });
  const file = path.join(f.home, "profiles", "mambo", "SOUL.md");
  const before = await readFile(file, "utf8");
  vi.spyOn(window, "confirm").mockReturnValue(true);
  await click("解除绑定");
  await screen.findByText("还没有配置本机实例。");
  expect(await readFile(file, "utf8")).toBe(before);
  await click("恢复绑定");
  await screen.findByRole("heading", { name: "Renamed Hermes" });
  expect(await readFile(file, "utf8")).toBe(before);
});

test("Presets are a separate navigation module and identity content exposes actual Markdown sources", async () => {
  await nativeUiFixture();
  cleanup();
  render(<App />);
  const nav = await screen.findByRole("navigation", { name: "主导航" });
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await clickTab("仓库");
  await screen.findByRole("tab", { name: "提示词" });
  expect(screen.queryByRole("tab", { name: "预设" })).toBeNull();
  fireEvent.click(screen.getByRole("tab", { name: "提示词" }));
  await click(/Common prompt/);
  const detail = await screen.findByText("Markdown 真源");
  fireEvent.click(detail);
  await screen.findByText(new RegExp("/prompts/.*\\.md$"));
  fireEvent.click(within(nav).getByRole("button", { name: /^预设/ }));
  await screen.findByRole("heading", { name: "预设", level: 1 });
  expect(screen.queryByRole("tab", { name: "预设" })).toBeNull();
  expect(screen.queryByRole("tab", { name: "提示词" })).toBeNull();
  await click("新建预设");
  await fill("名称", "Focused work");
  await click("保存预设");
  await screen.findByRole("heading", { name: "Focused work" });
  const presets = await call<{ entities: Entity[] }>("entity.list", {
    kind: "preset",
  });
  expect(presets.entities).toHaveLength(1);
  const info = await call<{ paths: string[] }>("document.info", {
    id: presets.entities[0].id,
  });
  expect(info.paths[0]).toContain("/presets/");
});

test("Identity library shortcut stays in installation view and adapter details remain in settings", async () => {
  const f = await nativeUiFixture();
  await call("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Work Hermes",
  });
  cleanup();
  render(<App />);
  const nav = await screen.findByRole("navigation", { name: "主导航" });
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await clickTab("仓库");
  await screen.findByRole("tab", { name: "提示词" });
  await click(/Personal role/);
  await click("应用到…");
  await screen.findByRole("heading", { name: "身份", level: 1 });
  await screen.findByRole("option", { name: "身份 · Personal role" });
  expect((screen.getByLabelText("身份或预设") as HTMLSelectElement).value).toBe(
    f.identity.id,
  );
  await click("生成预览");
  const generated = screen.getByRole("article", { name: "生成文件预览" });
  expect(
    (await within(generated).findByLabelText("生成文件内容")).textContent,
  ).toContain("Always verify results.");
  await click("应用上述文件修改");
  await screen.findByText(/原生文件已更新。常驻指令需/);
  expect(
    await readFile(path.join(f.home, "profiles", "mambo", "SOUL.md"), "utf8"),
  ).toContain("Always verify results.");
  await waitFor(() =>
    expect(screen.getByRole("tab", { name: "仓库" }).matches(":disabled")).toBe(
      false,
    ),
  );
  fireEvent.click(within(nav).getByRole("button", { name: /Agent 配置/ }));
  await screen.findByText("已登记应用：Personal role");
  fireEvent.click(screen.getByRole("tab", { name: "适配能力" }));
  await screen.findByText("开发接口：查看启动参数（高级）");
});

test("Automatic update policy belongs to the instance and persists while editing content elsewhere", async () => {
  const f = await nativeUiFixture();
  const t = await call<{ target: { id: string } }>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Manual Hermes",
  });
  const p = await call<{ plan_digest: string }>("configuration.preview", {
    id: f.identity.id,
    target_id: t.target.id,
  });
  await call("configuration.apply", {
    id: f.identity.id,
    target_id: t.target.id,
    plan_digest: p.plan_digest,
    confirm_apply: true,
  });
  cleanup();
  const view = render(
    <AgentSettings writable admin adapters={adapters} refreshSignal={0} />,
  );
  const checkbox = await screen.findByLabelText("保存后自动更新 Manual Hermes");
  fireEvent.click(checkbox);
  await waitFor(() =>
    expect(
      (
        screen.getByLabelText(
          "保存后自动更新 Manual Hermes",
        ) as HTMLInputElement
      ).checked,
    ).toBe(false),
  );
  const file = path.join(
    f.home,
    "profiles",
    "mambo",
    "continuo-references",
    f.reference.id + ".md",
  );
  const before = await readFile(file, "utf8");
  view.unmount();
  render(
    <IdentityLibrary
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  expect(screen.queryByText(/保存后更新已经应用/)).toBeNull();
  fireEvent.click(screen.getByRole("tab", { name: "References" }));
  await click(/Business reference/);
  await click("编辑");
  await fill(
    "参考正文 · 不进入常驻提示词",
    "Change held until manual application",
  );
  await click("保存References");
  await waitFor(() =>
    expect(screen.queryByLabelText("参考正文 · 不进入常驻提示词")).toBeNull(),
  );
  expect(await readFile(file, "utf8")).toBe(before);
  const listed = await call<any>("target.list");
  expect(listed.targets[0].target.auto_update).toBe(false);
  cleanup();
  render(
    <AgentSettings writable admin adapters={adapters} refreshSignal={0} />,
  );
  expect(
    (
      (await screen.findByLabelText(
        "保存后自动更新 Manual Hermes",
      )) as HTMLInputElement
    ).checked,
  ).toBe(false);
  await click("管理应用");
  await screen.findByText("来源已有新版本，重新预览并应用后更新文件。");
  expect((screen.getByLabelText("身份或预设") as HTMLSelectElement).value).toBe(
    f.identity.id,
  );
});

test("Agent instance drafts guard navigation without making content creation depend on a bound instance", async () => {
  await nativeUiFixture();
  cleanup();
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  const nav = screen.getByRole("navigation", { name: "主导航" });
  fireEvent.click(within(nav).getByRole("button", { name: /Agent 配置/ }));
  await click("添加实例");
  await fill("配置根目录（留空使用默认位置）", directory);
  const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect(screen.getByRole("heading", { name: "Agent 配置" })).toBeTruthy();
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await screen.findByRole("alertdialog");
  await click("放弃修改");
  expect(confirm).not.toHaveBeenCalled();
  await clickTab("仓库");
  await screen.findByRole("tab", { name: "身份" });
  const targets = await call<any>("target.list");
  expect(targets.targets).toHaveLength(0);
  await click("＋ 新建身份");
  await fill("身份名称", "Unbound role");
  await click("保存身份");
  await screen.findByRole("heading", { name: "Unbound role", level: 2 });
});

async function workspaceUi(writable = true) {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
  });
  await connect();
  render(
    <VirtualWorkspace
      writable={writable}
      admin={writable}
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
}
test("Virtual workspace creates Markdown, binds projects without source copy, generates native context and preserves directories on deletion", async () => {
  await workspaceUi();
  await click("新建工作区");
  await fill("工作区名称", "WorkSpace_Chat");
  await fill("工作区指令", "Discuss and plan before changing code.");
  await click("添加项目引用");
  await fill("项目名称 1", "App repo");
  await fill("仓库引用 1", "https://example.invalid/app.git");
  await click("保存工作区");
  await screen.findByRole("heading", { name: "WorkSpace_Chat", level: 2 });
  const workspaces = await call<{ entities: Entity[] }>("entity.list", {
    kind: "workspace",
  });
  const w = workspaces.entities[0];
  const info = await call<{ paths: string[] }>("document.info", { id: w.id });
  expect(info.paths[0]).toContain("/workspaces/");
  expect(await readFile(info.paths[0], "utf8")).toContain("Discuss and plan");
  fireEvent.click(screen.getByRole("tab", { name: "关联项目" }));
  const project = path.join(directory, "actual-project");
  await mkdir(project);
  await writeFile(path.join(project, "main.ts"), "PRIVATE SOURCE");
  await click("绑定本机目录");
  await fill("本机项目目录", project);
  await click("保存本机位置");
  await screen.findByText("已绑定");
  fireEvent.click(screen.getByRole("tab", { name: "在 agent 中使用" }));
  await click("预览工作区");
  fireEvent.focus(
    await screen.findByRole("button", { name: "工作区生成说明" }),
  );
  await screen.findByText(/在 Codex 桌面版添加此目录/);
  await click("生成本机工作区");
  await screen.findByRole("heading", { name: "本机目录已生成" });
  const i = await call<any>("workspace.inspect", { id: w.id });
  const generated = i.generations.codex.directory;
  expect(await readFile(path.join(generated, "AGENTS.md"), "utf8")).toContain(
    "Discuss and plan",
  );
  expect(await readFile(path.join(generated, "PROJECTS.md"), "utf8")).toContain(
    project,
  );
  expect(await readFile(path.join(project, "main.ts"), "utf8")).toBe(
    "PRIVATE SOURCE",
  );
  await expect(readFile(path.join(generated, "main.ts"))).rejects.toThrow();
  await waitFor(() =>
    expect(
      screen.getByRole("button", { name: "删除" }).matches(":disabled"),
    ).toBe(false),
  );
  await click("删除");
  await click("确认删除工作区");
  await screen.findByRole("heading", { name: "选择一个工作区" });
  expect(await readFile(path.join(generated, "AGENTS.md"), "utf8")).toContain(
    "Discuss and plan",
  );
});
test("Workspace skill and reference bodies stay out of resident instructions and readonly actions stay disabled", async () => {
  const r = await call<Entity>("entity.create", {
    kind: "reference",
    name: "Only when needed",
    data: { body: "REF BODY MUST BE ON DEMAND" },
  });
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Read only workspace",
    data: { instructions: "Context", reference_ids: [r.id] },
  });
  await workspaceUi(false);
  await screen
    .findByRole("button", { name: /Read only workspace/ })
    .then((b) => fireEvent.click(b));
  await screen.findByRole("heading", { name: "Read only workspace", level: 2 });
  expect(
    screen.getByRole("button", { name: "新建工作区" }).matches(":disabled"),
  ).toBe(true);
  expect(
    screen.getByRole("button", { name: "编辑工作区" }).matches(":disabled"),
  ).toBe(true);
  fireEvent.click(screen.getByRole("tab", { name: "在 agent 中使用" }));
  expect(
    (await screen.findByRole("button", { name: "预览工作区" })).matches(
      ":disabled",
    ),
  ).toBe(true);
  const plan = await call<any>("workspace.preview", {
    id: w.id,
    target_agent: "codex",
  });
  expect(plan.resident_instructions).not.toContain(
    "REF BODY MUST BE ON DEMAND",
  );
  expect(plan.reference_count).toBe(1);
});
test("Workspace edits retain the draft after a stale save and unsaved navigation is guarded", async () => {
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Workspace A",
    data: { instructions: "base" },
  });
  await workspaceUi();
  await click(/Workspace A/);
  await click("编辑工作区");
  await fill("工作区指令", "my draft");
  await call("entity.update", {
    id: w.id,
    expected_revision: w.heads[0].revision,
    data: { instructions: "other editor" },
  });
  await click("保存工作区");
  await screen.findByRole("alert");
  expect(
    (screen.getByLabelText("工作区指令") as HTMLTextAreaElement).value,
  ).toBe("my draft");
  const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  await click("新建工作区");
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect(confirm).not.toHaveBeenCalled();
  expect(
    (screen.getByLabelText("工作区指令") as HTMLTextAreaElement).value,
  ).toBe("my draft");
});

test("Workspace cancel works with browser confirm unavailable and preserves stored Markdown", async () => {
  const browserConfirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Saved workspace",
    data: { instructions: "stored instructions" },
  });
  const source = await call<{ paths: string[] }>("document.info", { id: w.id });
  const original = await readFile(source.paths[0], "utf8");
  await workspaceUi();
  await click(/Saved workspace/);
  await click("编辑工作区");
  await fill("工作区指令", "unsaved draft");
  await click("取消编辑");
  const dialog = await screen.findByRole("alertdialog");
  expect(document.activeElement).toBe(
    within(dialog).getByRole("button", { name: "继续编辑" }),
  );
  fireEvent(dialog, new Event("cancel", { bubbles: false, cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(
    (screen.getByLabelText("工作区指令") as HTMLTextAreaElement).value,
  ).toBe("unsaved draft");
  await click("取消编辑");
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect(
    (screen.getByLabelText("工作区指令") as HTMLTextAreaElement).value,
  ).toBe("unsaved draft");
  await click("取消编辑");
  await screen.findByRole("alertdialog");
  await click("放弃修改");
  await screen.findByRole("heading", { name: "Saved workspace", level: 2 });
  expect(screen.queryByLabelText("工作区指令")).toBeNull();
  expect(await readFile(source.paths[0], "utf8")).toBe(original);
  await click("新建工作区");
  await fill("工作区指令", "draft with empty name");
  await click("取消编辑");
  await screen.findByRole("alertdialog");
  await click("放弃修改");
  await screen.findByRole("heading", { name: "选择一个工作区" });
  await click("新建工作区");
  await click("取消编辑");
  await screen.findByRole("heading", { name: "选择一个工作区" });
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(browserConfirm).not.toHaveBeenCalled();
  expect(
    (await call<{ entities: Entity[] }>("entity.list", { kind: "workspace" }))
      .entities,
  ).toHaveLength(1);
});

test("Workspace unsaved module navigation uses the shared in-app confirmation", async () => {
  await workspaceUi();
  cleanup();
  const browserConfirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  const nav = screen.getByRole("navigation", { name: "主导航" });
  fireEvent.click(within(nav).getByRole("button", { name: /^工作区/ }));
  await click("新建工作区");
  await fill("工作区名称", "unsaved workspace");
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect((screen.getByLabelText("工作区名称") as HTMLInputElement).value).toBe(
    "unsaved workspace",
  );
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await screen.findByRole("alertdialog");
  await click("放弃修改");
  await clickTab("仓库");
  await screen.findByRole("tab", { name: "身份" });
  expect(browserConfirm).not.toHaveBeenCalled();
  expect(
    (await call<{ entities: Entity[] }>("entity.list", { kind: "workspace" }))
      .entities,
  ).toHaveLength(0);
});

test("Project preparation searches real local metadata, binds chosen source and generates a working symlink", async () => {
  const projectId = crypto.randomUUID();
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Linked source",
    data: {
      projects: [
        {
          id: projectId,
          name: "Example",
          kind: "git",
          remote: "https://example.invalid/team/app.git",
        },
      ],
    },
  });
  const searchRoot = path.join(directory, "projects");
  const source = path.join(searchRoot, "renamed-app");
  await mkdir(path.join(source, ".git"), { recursive: true });
  await writeFile(
    path.join(source, ".git/config"),
    '[remote "origin"]\nurl = git@example.invalid:team/app.git\n',
  );
  await writeFile(path.join(source, "code.ts"), "SOURCE REMAINS HERE");
  await workspaceUi();
  await click(/Linked source/);
  fireEvent.click(screen.getByRole("tab", { name: "关联项目" }));
  await click("绑定本机目录");
  await waitFor(() =>
    expect(
      screen.getByRole("button", { name: "选择目录…" }).matches(":disabled"),
    ).toBe(false),
  );
  fireEvent.click(await screen.findByRole("tab", { name: "查找源码" }));
  await fill("查找范围", searchRoot);
  await click("查找匹配仓库");
  await screen.findByText("仓库地址匹配");
  await click("使用这个目录");
  expect(
    (screen.getByLabelText("本机项目目录") as HTMLInputElement).value,
  ).toBe(source);
  await click("保存本机位置");
  await screen.findByText("已绑定");
  fireEvent.click(screen.getByRole("tab", { name: "在 agent 中使用" }));
  await click("预览工作区");
  await screen.findByText("源码软链接 · 1");
  await click("生成本机工作区");
  await screen.findByRole("heading", { name: "本机目录已生成" });
  const i = await call<any>("workspace.inspect", { id: w.id });
  const generated = i.generations.codex;
  const link = path.join(generated.directory, generated.links[0].path);
  expect((await lstat(link)).isSymbolicLink()).toBe(true);
  expect(await readlink(link)).toBe(source);
  await writeFile(path.join(link, "code.ts"), "EDIT THROUGH LINK");
  expect(await readFile(path.join(source, "code.ts"), "utf8")).toBe(
    "EDIT THROUGH LINK",
  );
  const portable = await call<any>("entity.get", { id: w.id });
  expect(JSON.stringify(portable)).not.toContain(source);
});

test("Source checkout preview shows destination and respects disabled network operations", async () => {
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Checkout source",
    data: {
      projects: [
        {
          id: crypto.randomUUID(),
          name: "Example",
          kind: "git",
          remote: "https://example.invalid/team/app.git",
        },
      ],
    },
  });
  await workspaceUi();
  await click(/Checkout source/);
  fireEvent.click(screen.getByRole("tab", { name: "关联项目" }));
  await click("绑定本机目录");
  fireEvent.click(screen.getByRole("tab", { name: "获取源码" }));
  await fill("源码存放的父目录", directory);
  await fill("新建目录名称", "checkout");
  await click("预览获取位置");
  const preview = await screen.findByRole("region", { name: "源码获取预览" });
  expect(
    within(preview).getByText(path.join(directory, "checkout")),
  ).toBeTruthy();
  expect(
    within(preview).getByText("https://example.invalid/team/app.git"),
  ).toBeTruthy();
  expect(
    within(preview)
      .getByRole("button", { name: "确认获取源码并绑定" })
      .matches(":disabled"),
  ).toBe(true);
  await expect(lstat(path.join(directory, "checkout"))).rejects.toThrow();
  await call("entity.update", {
    id: w.id,
    expected_revision: w.heads[0].revision,
    name: "Changed elsewhere",
  });
  await click("预览获取位置");
  await screen.findByRole("alert");
  expect(
    (screen.getByLabelText("源码存放的父目录") as HTMLInputElement).value,
  ).toBe(directory);
  expect(
    (screen.getByLabelText("新建目录名称") as HTMLInputElement).value,
  ).toBe("checkout");
  await expect(lstat(path.join(directory, "checkout"))).rejects.toThrow();
});

test("In-flight source preparation prevents module navigation until completion", async () => {
  const projectId = crypto.randomUUID();
  await call("entity.create", {
    kind: "workspace",
    name: "Busy preparation",
    data: {
      projects: [
        { id: projectId, name: "Project", kind: "local", remote: null },
      ],
    },
  });
  await workspaceUi();
  cleanup();
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  const nav = screen.getByRole("navigation", { name: "主导航" });
  fireEvent.click(within(nav).getByRole("button", { name: /^工作区/ }));
  await click(/Busy preparation/);
  fireEvent.click(screen.getByRole("tab", { name: "关联项目" }));
  await click("绑定本机目录");
  fireEvent.click(await screen.findByRole("tab", { name: "查找源码" }));
  await fill("查找范围", directory);
  const delayed = holdResponse("workspace.find_projects");
  await click("查找匹配仓库");
  await waitFor(() => expect(delayed.isHeld()).toBe(true));
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  expect(
    screen.getByRole("heading", { name: "工作区", level: 1 }),
  ).toBeTruthy();
  expect(screen.queryByRole("alertdialog")).toBeNull();
  await act(async () => {
    delayed.release();
  });
  await screen.findByText(/没有找到候选目录/);
  await click("取消绑定");
  await screen.findByRole("alertdialog");
  await act(async () => {
    await click("放弃修改");
  });
  await waitFor(() => expect(screen.queryByLabelText("查找范围")).toBeNull());
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await clickTab("仓库");
  await screen.findByRole("tab", { name: "身份" });
});

test("Complete Skill library imports original files, previews without editors, updates and rolls back via the real core", async () => {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
  });
  await connect();
  const source = path.join(directory, "research");
  await mkdir(path.join(source, "references"), { recursive: true });
  const original =
    "---\nname: research\ndescription: Useful workflow\nmetadata:\n  author: fixture\n---\n# Original Skill\nRead references/guide.md on demand.\n";
  await writeFile(path.join(source, "SKILL.md"), original);
  await writeFile(
    path.join(source, "references/guide.md"),
    "Private resource body",
  );
  render(
    <SkillLibrary
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await click("＋ 添加 Skill");
  fireEvent.click(screen.getByRole("tab", { name: "本地目录 / ZIP" }));
  await fill("本机目录或 ZIP 路径", source);
  await click("预览来源");
  await screen.findByRole("button", { name: "确认添加" });
  expect(screen.queryByLabelText("能力正文")).toBeNull();
  await screen.findByText("Original Skill");
  await click("确认添加");
  await screen.findByText("只读预览");
  expect(screen.queryByRole("textbox", { name: "能力正文" })).toBeNull();
  await waitFor(() => {
    const resourceButton = within(
      screen.getByLabelText("Skill 文件树"),
    ).getByRole("button", { name: /references\/guide.md/ });
    expect(resourceButton.matches(":disabled")).toBe(false);
    fireEvent.click(resourceButton);
  });
  await screen.findByText("Private resource body");
  const all = await call<{ entities: Entity[] }>("entity.list", {
    kind: "capability",
  });
  const first = all.entities[0];
  const inspection = await call<any>("skill.inspect", { id: first.id });
  expect(
    await readFile(path.join(inspection.directory, "SKILL.md"), "utf8"),
  ).toBe(original);
  await writeFile(
    path.join(source, "references/guide.md"),
    "New resource version",
  );
  await click("导入新版本");
  await fill("本机目录或 ZIP 路径", source);
  await click("预览来源");
  await screen.findByRole("button", { name: "确认更新" });
  await click("确认更新");
  await screen.findByText("只读预览");
  const current = await call<Entity>("entity.get", { id: first.id });
  expect(current.heads[0].data.package).not.toEqual(
    first.heads[0].data.package,
  );
  await click("版本记录");
  fireEvent.click(
    within(
      (
        await screen.findByText(
          (first.heads[0].data.package as { digest: string }).digest.slice(
            0,
            12,
          ),
        )
      ).closest(".skill-version") as HTMLElement,
    ).getByRole("button", { name: "使用此版本" }),
  );
  await waitFor(async () =>
    expect(
      (await call<Entity>("entity.get", { id: first.id })).heads[0].data
        .package,
    ).toEqual(first.heads[0].data.package),
  );
});

test("Skill source addition enforces network permissions, preserves cancelled previews and locks main navigation while preparing", async () => {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
  });
  await connect();
  const source = path.join(directory, "research");
  await mkdir(source);
  await writeFile(
    path.join(source, "SKILL.md"),
    "---\nname: research\ndescription: Useful workflow\n---\n# Preview\n",
  );
  localStorage.setItem(
    NAVIGATION_KEY,
    JSON.stringify({ optional: { task: true, session: true } }),
  );
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  fireEvent.click(
    within(screen.getByRole("navigation")).getByRole("button", {
      name: /^SKILL/,
    }),
  );
  fireEvent.click(await screen.findByRole("tab", { name: "仓库" }));
  await click("＋ 添加 Skill");
  await fill("GitHub 仓库", "https://github.com/fixture/skills");
  expect(
    screen.getByRole("button", { name: "预览来源" }).matches(":disabled"),
  ).toBe(true);
  fireEvent.click(screen.getByRole("tab", { name: "本地目录 / ZIP" }));
  await fill("本机目录或 ZIP 路径", source);
  const gate = holdResponse("skill.preview_local");
  await click("预览来源");
  await waitFor(() => expect(gate.isHeld()).toBe(true));
  fireEvent.click(
    within(screen.getByRole("navigation")).getByRole("button", {
      name: /^任务/,
    }),
  );
  expect(screen.getByRole("heading", { name: "添加 Skill" })).toBeTruthy();
  expect(screen.queryByRole("alertdialog")).toBeNull();
  gate.release();
  await screen.findByRole("button", { name: "确认添加" });
  await click("取消");
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect(screen.getByRole("button", { name: "确认添加" })).toBeTruthy();
  await click("取消");
  await click("放弃修改");
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "确认添加" })).toBeNull(),
  );
  expect(
    (await call<{ entities: Entity[] }>("entity.list", { kind: "capability" }))
      .entities,
  ).toHaveLength(0);
});

async function skillScopeFixture() {
  await service.close();
  service = await startWebServer({
    binary,
    assets: path.join(directory, "assets"),
    dataDir,
    port: 0,
    writes: true,
    admin: true,
  });
  await connect();
  const source = path.join(directory, "research");
  await mkdir(source);
  await writeFile(
    path.join(source, "SKILL.md"),
    "---\nname: research\ndescription: Inspect evidence\n---\n# Scope workflow\nRead sources when needed.\n",
  );
  const p = await call<any>("skill.preview_local", { path: source });
  const skill = await call<Entity>("skill.import", {
    ticket: p.ticket,
    package_digest: p.candidates[0].package.digest,
    confirm_import: true,
  });
  const home = path.join(directory, "scope-hermes");
  await mkdir(path.join(home, "profiles/work/skills/external"), {
    recursive: true,
  });
  await writeFile(
    path.join(home, "profiles/work/skills/external/SKILL.md"),
    "---\nname: external\ndescription: External package\n---\n# External workflow\n",
  );
  const target = await call<any>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: home,
    profile: "work",
    label: "Work Hermes",
  });
  return { skill, home, target };
}
test("Skill preview opens immediately, closes during a held read and restores keyboard focus", async () => {
  await skillScopeFixture();
  render(
    <SkillScopes
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  const trigger = await screen.findByRole("button", { name: "预览 external" });
  trigger.focus();
  const held = holdResponse("skill.scope_read");
  fireEvent.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: "Skill 预览" });
  expect(dialog.hasAttribute("open")).toBe(true);
  expect(within(dialog).getByText("正在读取 Skill…")).toBeTruthy();
  await waitFor(() => expect(held.isHeld()).toBe(true));
  fireEvent.click(within(dialog).getByRole("button", { name: "关闭预览" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(trigger);
  held.release();
  fireEvent.click(trigger);
  const reopened = await screen.findByRole("dialog", { name: "Skill 预览" });
  await within(reopened).findByText("External workflow");
  fireEvent(reopened, new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

test("Skill tabs share their header and portable tags can be added, filtered and removed without editing source", async () => {
  const f = await skillScopeFixture();
  const original = await readFile(
    path.join(directory, "research/SKILL.md"),
    "utf8",
  );
  render(
    <CapabilityWorkspace
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await screen.findByRole("heading", { name: "Work Hermes" });
  const heading = screen.getByRole("heading", { name: "Skills", level: 1 });
  const tabs = screen.getByRole("tablist", { name: "Skills 页面" });
  fireEvent.click(within(tabs).getByRole("tab", { name: "仓库" }));
  expect(screen.getByRole("heading", { name: "Skills", level: 1 })).toBe(
    heading,
  );
  expect(screen.getByRole("tablist", { name: "Skills 页面" })).toBe(tabs);
  await click(/research.*本地导入/);
  const tags = await screen.findByRole("region", { name: "Skill 标签" });
  fireEvent.change(within(tags).getByRole("combobox", { name: "添加标签" }), {
    target: { value: "工作" },
  });
  fireEvent.click(within(tags).getByRole("button", { name: "添加标签" }));
  await screen.findByRole("button", { name: "移除标签 工作" });
  const tagged = await call<Entity>("entity.get", { id: f.skill.id });
  expect(tagged.heads[0].data.tags).toEqual(["工作"]);
  expect(
    await readFile(path.join(directory, "research/SKILL.md"), "utf8"),
  ).toBe(original);
  fireEvent.change(screen.getByRole("combobox", { name: "标签筛选" }), {
    target: { value: "untagged" },
  });
  await screen.findByText("没有匹配的 Skill。");
  fireEvent.change(screen.getByRole("combobox", { name: "标签筛选" }), {
    target: { value: "tag:工作" },
  });
  expect(
    screen.getByRole("button", { name: /research.*本地导入/ }),
  ).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "移除标签 工作" }));
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "移除标签 工作" })).toBeNull(),
  );
  const cleared = await call<Entity>("entity.get", { id: f.skill.id });
  expect(cleared.heads[0].data.tags ?? []).toEqual([]);
  fireEvent.click(within(tabs).getByRole("tab", { name: "安装" }));
  await screen.findByRole("heading", { name: "Work Hermes" });
  expect(screen.getByRole("tablist", { name: "Skills 页面" })).toBe(tabs);
});
test("Skill scope panel reads real profile directories, toggles complete packages and preserves unmanaged sources", async () => {
  const f = await skillScopeFixture();
  render(
    <SkillScopes
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await screen.findByRole("heading", { name: "Work Hermes" });
  expect(await screen.findByText("外部 Skill")).toBeTruthy();
  const off = await screen.findByRole("switch", { name: "启用 research" });
  fireEvent.click(off);
  await screen.findByRole("switch", { name: "停用 research" });
  expect(
    await lstat(path.join(f.home, "profiles/work/skills/research")),
  ).toHaveProperty("isSymbolicLink");
  expect(
    (
      await lstat(path.join(f.home, "profiles/work/skills/research"))
    ).isSymbolicLink(),
  ).toBe(true);
  await waitFor(() =>
    expect(
      screen
        .getByRole("switch", { name: "停用 research" })
        .matches(":disabled"),
    ).toBe(false),
  );
  fireEvent.click(screen.getByRole("switch", { name: "停用 research" }));
  await screen.findByRole("switch", { name: "启用 research" });
  await expect(
    lstat(path.join(f.home, "profiles/work/skills/research")),
  ).rejects.toThrow();
  expect(
    await readFile(
      path.join(f.home, "profiles/work/skills/external/SKILL.md"),
      "utf8",
    ),
  ).toContain("External workflow");
  await click("预览 external");
  await screen.findByText("External workflow");
  expect(screen.queryByRole("textbox", { name: "能力正文" })).toBeNull();
  await click("关闭预览");
  await click("收录");
  await screen.findByRole("button", { name: "确认收录" });
  await click("确认收录");
  await screen.findByText(/完整文件已收录到仓库/);
  expect(
    (
      await lstat(path.join(f.home, "profiles/work/skills/external"))
    ).isDirectory(),
  ).toBe(true);
});
test("App removes text rules and busy scope mutations cannot be abandoned or bypassed in readonly UI", async () => {
  await skillScopeFixture();
  render(<App />);
  const nav = await screen.findByRole("navigation", { name: "主导航" });
  fireEvent.click(within(nav).getByRole("button", { name: /^SKILL/ }));
  await screen.findByRole("tab", { name: "安装" });
  expect(screen.queryByRole("tab", { name: "文本规则" })).toBeNull();
  const held = holdResponse("skill.scope_toggle");
  fireEvent.click(await screen.findByRole("switch", { name: "启用 research" }));
  await waitFor(() => expect(held.isHeld()).toBe(true));
  expect(screen.getByRole("tab", { name: "仓库" }).matches(":disabled")).toBe(
    true,
  );
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  expect(screen.getByRole("heading", { name: "Skills" })).toBeTruthy();
  held.release();
  await screen.findByRole("switch", { name: "停用 research" });
  cleanup();
  render(
    <SkillScopes
      writable={false}
      admin={false}
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  expect(
    (await screen.findByRole("switch", { name: "停用 research" })).matches(
      ":disabled",
    ),
  ).toBe(true);
  expect(
    screen.getByRole("button", { name: "收录" }).matches(":disabled"),
  ).toBe(true);
});
test("Workspace scope toggle clearly publishes a new directory and preserves the original generation", async () => {
  const f = await skillScopeFixture();
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Workspace Chat",
    data: { capability_ids: [f.skill.id] },
  });
  const p = await call<any>("workspace.preview", {
    id: w.id,
    target_agent: "hermes",
  });
  const first = await call<any>("workspace.generate", {
    id: w.id,
    target_agent: "hermes",
    plan_digest: p.plan_digest,
  });
  render(
    <SkillScopes
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  fireEvent.click(screen.getByRole("tab", { name: "工作区" }));
  await click(/Workspace Chat/);
  fireEvent.click(await screen.findByRole("switch", { name: "停用 research" }));
  await screen.findByText(/已生成新的工作区版本/);
  expect(
    await readFile(
      path.join(first.directory, ".hermes/skills/research/SKILL.md"),
      "utf8",
    ),
  ).toContain("Scope workflow");
  const i = await call<any>("workspace.inspect", { id: w.id });
  expect(i.generations.hermes.directory).not.toBe(first.directory);
  await expect(
    lstat(path.join(i.generations.hermes.directory, ".hermes/skills/research")),
  ).rejects.toThrow();
});

test("Workspace selection is independent of native agents and each agent installation remains isolated", async () => {
  async function toggle(name: string) {
    const button = await screen.findByRole("switch", { name });
    await waitFor(() => expect(button.matches(":disabled")).toBe(false));
    fireEvent.click(button);
  }
  const f = await skillScopeFixture();
  const workspace = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Shared Workspace",
    data: { capability_ids: [] },
  });
  render(
    <SkillScopes
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await screen.findByRole("heading", { name: "Work Hermes" });
  fireEvent.click(
    within(screen.getByRole("group", { name: "选择实例所属 agent" })).getByRole(
      "button",
      { name: "Codex" },
    ),
  );
  await screen.findByText("暂无实例");
  fireEvent.click(screen.getByRole("tab", { name: "工作区" }));
  const workspaceButton = await screen.findByRole("button", {
    name: /Shared Workspace/,
  });
  expect(
    screen.getAllByRole("button", { name: /Shared Workspace/ }),
  ).toHaveLength(1);
  fireEvent.click(workspaceButton);
  await screen.findByRole("heading", { name: "Shared Workspace" });
  const picker = screen.getByRole("group", { name: "查看工作区的 agent 安装" });
  expect(within(picker).getAllByRole("button")).toHaveLength(3);
  fireEvent.click(within(picker).getByRole("button", { name: "Hermes" }));
  await toggle("启用 research");
  await screen.findByRole("switch", { name: "停用 research" });
  const hermes = (await call<any>("workspace.inspect", { id: workspace.id }))
    .generations.hermes.directory;
  expect(
    (
      await lstat(path.join(hermes, ".hermes/skills/research"))
    ).isSymbolicLink(),
  ).toBe(true);
  await waitFor(() =>
    expect(
      within(picker)
        .getByRole("button", { name: "Codex" })
        .matches(":disabled"),
    ).toBe(false),
  );
  fireEvent.click(within(picker).getByRole("button", { name: "Codex" }));
  await toggle("启用 research");
  await screen.findByRole("switch", { name: "停用 research" });
  const codex = (await call<any>("workspace.inspect", { id: workspace.id }))
    .generations.codex.directory;
  expect(
    (await lstat(path.join(codex, ".agents/skills/research"))).isSymbolicLink(),
  ).toBe(true);
  await waitFor(() =>
    expect(
      within(picker)
        .getByRole("button", { name: "Hermes" })
        .matches(":disabled"),
    ).toBe(false),
  );
  fireEvent.click(within(picker).getByRole("button", { name: "Hermes" }));
  await toggle("停用 research");
  await screen.findByRole("switch", { name: "启用 research" });
  const current = await call<any>("workspace.inspect", { id: workspace.id });
  expect(current.generations.codex.directory).toBe(codex);
  expect(
    (await lstat(path.join(codex, ".agents/skills/research"))).isSymbolicLink(),
  ).toBe(true);
  await expect(
    lstat(
      path.join(
        current.generations.hermes.directory,
        ".hermes/skills/research",
      ),
    ),
  ).rejects.toThrow();
  await expect(
    lstat(path.join(f.home, "profiles/work/skills/research")),
  ).rejects.toThrow();
  expect(
    (await call<Entity>("entity.get", { id: workspace.id })).heads[0].data
      .capability_ids,
  ).toEqual([]);
});

test("Workspaces remain usable without any registered agent instance", async () => {
  await call("entity.create", {
    kind: "workspace",
    name: "Independent Workspace",
    data: {},
  });
  render(
    <SkillScopes
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await screen.findByRole("heading", { name: "Independent Workspace" });
  expect(
    screen.getByRole("tab", { name: "工作区" }).getAttribute("aria-selected"),
  ).toBe("true");
  expect(
    screen.getAllByRole("button", { name: /Independent Workspace/ }),
  ).toHaveLength(1);
  expect(
    screen.queryByRole("group", { name: "选择实例所属 agent" }),
  ).toBeNull();
  const picker = screen.getByRole("group", { name: "查看工作区的 agent 安装" });
  fireEvent.click(within(picker).getByRole("button", { name: "Codex" }));
  fireEvent.focus(screen.getByRole("button", { name: "工作区 Skill说明" }));
  await screen.findByRole("tooltip");
  expect(screen.getByRole("tooltip").textContent).toContain("工作区内容共用");
  expect(screen.queryByRole("button", { name: "配置本机 Agent" })).toBeNull();
  expect((await call<any>("target.list")).targets).toHaveLength(0);
});

test("MCP installation and library tabs manage real native entries, protect secrets and preserve profile isolation", async () => {
  await enableIsolatedProbes();
  const home = path.join(directory, "mcp-hermes");
  await mkdir(path.join(home, "profiles", "work"), { recursive: true });
  const native = path.join(home, "profiles", "work", "config.yaml");
  await writeFile(
    native,
    "model: keep\nmcp_servers:\n  native-http:\n    url: https://example.org/mcp\n    headers:\n      Authorization: PRIVATE_MCP_TOKEN_VALUE\n    timeout: 70\n",
  );
  const t = await call<any>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: home,
    profile: "work",
    label: "Hermes 工作",
  });
  await call("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: home,
    profile: "default",
    label: "Hermes 默认",
  });
  const props = {
    writable: true,
    admin: true,
    probes: false,
    adapters,
    refreshSignal: 0,
    onChange: async () => {},
  };
  render(<McpCenter {...props} />);
  await screen.findByRole("button", { name: "预览 native-http" });
  expect(
    screen.getByRole("tab", { name: "安装" }).getAttribute("aria-selected"),
  ).toBe("true");
  await click("预览 native-http");
  expect(document.body.textContent).not.toContain("PRIVATE_MCP_TOKEN_VALUE");
  await click("关闭预览");
  await click("纳入管理");
  await click("确认纳入管理");
  await screen.findByText(
    "已加入仓库并纳入管理。原生配置保持原样，已有凭据只留在执行主机。",
  );
  expect(
    (await call<any>("entity.list", { kind: "mcp" })).entities[0].heads[0].data,
  ).toEqual(
    expect.objectContaining({ server_key: "native-http", transport: "http" }),
  );
  await click("禁用");
  await click("确认禁用");
  await waitFor(async () =>
    expect(await readFile(native, "utf8")).not.toContain("native-http:"),
  );
  await click("启用");
  await click("确认启用");
  await waitFor(async () =>
    expect(await readFile(native, "utf8")).toContain("PRIVATE_MCP_TOKEN_VALUE"),
  );
  expect(document.body.textContent).not.toContain("PRIVATE_MCP_TOKEN_VALUE");
  await click(/Hermes 默认/);
  await screen.findByText("未启用");
  expect(await readFile(native, "utf8")).toContain("native-http:");
  fireEvent.click(screen.getByRole("tab", { name: "仓库" }));
  await click(/native-http/);
  await screen.findByText("有效版本");
  fireEvent.click(screen.getByRole("tab", { name: "安装" }));
  await screen.findByText("未启用");
  expect(screen.getByRole("tab", { name: "仓库" }).textContent).toBe("仓库");
});

test("MCP shared HTML discard dialog keeps library drafts when switching installation tabs is cancelled", async () => {
  const browserConfirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  render(
    <McpCenter
      writable
      admin
      probes={false}
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  fireEvent.click(screen.getByRole("tab", { name: "仓库" }));
  await click("＋ 新建 MCP");
  await fill("MCP 名称", "Unsaved MCP");
  fireEvent.click(screen.getByRole("tab", { name: "安装" }));
  const dialog = await screen.findByRole("alertdialog");
  await act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name: "继续编辑" }));
  });
  expect((screen.getByLabelText("MCP 名称") as HTMLInputElement).value).toBe(
    "Unsaved MCP",
  );
  expect(browserConfirm).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("tab", { name: "安装" }));
  await act(async () => {
    fireEvent.click(
      (await screen.findByRole("alertdialog")).querySelector(".danger")!,
    );
  });
  await screen.findByText("先配置一个 agent 实例");
  expect(screen.queryByLabelText("MCP 名称")).toBeNull();
});

test("Workspace MCP installs without an instance, preserves old directories and selects each agent independently", async () => {
  await enableIsolatedProbes();
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "MCP Chat",
    data: { instructions: "Keep context" },
  });
  await call<Entity>("entity.create", {
    kind: "mcp",
    name: "Project Docs",
    data: {
      server_key: "project-docs",
      transport: "http",
      endpoint: "https://example.org/mcp",
    },
  });
  render(
    <McpCenter
      writable
      admin
      probes={false}
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  fireEvent.click(await screen.findByRole("tab", { name: "工作区" }));
  await screen.findByRole("button", { name: /MCP Chat/ });
  expect(screen.getAllByRole("button", { name: /MCP Chat/ })).toHaveLength(1);
  await screen.findByRole("button", { name: "预览 Project Docs" });
  await click("启用");
  await screen.findByText(/将生成新的工作区目录/);
  await click("确认启用");
  await screen.findByText(/工作区新版本已生成/);
  const claude = (await call<any>("workspace.inspect", { id: w.id }))
    .generations["claude-code"];
  expect(
    await readFile(path.join(claude.directory, ".mcp.json"), "utf8"),
  ).toContain("project-docs");
  fireEvent.click(
    within(screen.getByRole("group", { name: "工作区 MCP agent" })).getByRole(
      "button",
      { name: "Codex" },
    ),
  );
  await screen.findByText("未启用");
  await click("启用");
  await click("确认启用");
  await screen.findByText(/工作区新版本已生成/);
  const codex = (await call<any>("workspace.inspect", { id: w.id })).generations
    .codex;
  expect(
    await readFile(path.join(codex.directory, ".codex/config.toml"), "utf8"),
  ).toContain("project-docs");
  await click("禁用");
  await click("确认禁用");
  await screen.findByText("未启用");
  expect(
    await readFile(path.join(codex.directory, ".codex/config.toml"), "utf8"),
  ).toContain("project-docs");
  expect(
    await readFile(path.join(claude.directory, ".mcp.json"), "utf8"),
  ).toContain("project-docs");
  fireEvent.click(screen.getByRole("tab", { name: "仓库" }));
  fireEvent.click(screen.getByRole("tab", { name: "安装" }));
  await screen.findByRole("group", { name: "工作区 MCP agent" });
  expect(
    within(screen.getByRole("group", { name: "工作区 MCP agent" }))
      .getByRole("button", { name: "Codex" })
      .getAttribute("aria-pressed"),
  ).toBe("true");
  fireEvent.click(
    within(screen.getByRole("group", { name: "工作区 MCP agent" })).getByRole(
      "button",
      { name: "Hermes" },
    ),
  );
  await screen.findByText(/Hermes 暂不支持工作区级 MCP 配置/);
  await waitFor(() =>
    expect(
      (screen.getByRole("button", { name: "启用" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true),
  );
  expect((await call<any>("target.list")).targets).toHaveLength(0);
});

test("Identity installation previews live native files, references, reviewed output and rollback through the real core", async () => {
  const f = await nativeUiFixture();
  await call("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Identity Hermes",
  });
  cleanup();
  render(
    <IdentityCenter
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  const current = await screen.findByRole("article", { name: "当前配置预览" });
  expect(within(current).getByLabelText("当前文件内容").textContent).toBe(
    "Original personal instructions",
  );
  expect(screen.getByText("原生配置")).toBeTruthy();
  await fill("身份或预设", f.identity.id);
  await click("生成预览");
  const generated = screen.getByRole("article", { name: "生成文件预览" });
  const output = await within(generated).findByLabelText("生成文件内容");
  expect(output.textContent).toContain("Original personal instructions");
  expect(output.textContent).toContain("Always verify results.");
  expect(output.textContent).not.toContain("REFERENCE BODY ONLY ON DEMAND");
  await fill(
    "生成配置文件",
    path.join(
      f.home,
      "profiles",
      "mambo",
      "continuo-references",
      f.reference.id + ".md",
    ),
  );
  expect(within(generated).getByLabelText("生成文件内容").textContent).toBe(
    "REFERENCE BODY ONLY ON DEMAND",
  );
  fireEvent.click(within(generated).getByRole("tab", { name: "差异" }));
  expect(within(generated).getByLabelText("文件差异").textContent).toContain(
    "REFERENCE BODY ONLY ON DEMAND",
  );
  await click("应用上述文件修改");
  await screen.findByText("已安装");
  expect(within(current).getByLabelText("当前文件内容").textContent).toContain(
    "Always verify results.",
  );
  expect(
    within(current).getByLabelText("当前文件内容").querySelector("mark"),
  ).toBeTruthy();
  await click("预览撤回上次应用");
  await screen.findByRole("heading", { name: "撤回预览" });
  fireEvent.click(within(generated).getByRole("tab", { name: "文件" }));
  expect(within(generated).getByLabelText("生成文件内容").textContent).toBe(
    "Original personal instructions",
  );
  await click("确认撤回上次应用");
  await screen.findByText("原生配置");
  expect(
    await readFile(path.join(f.home, "profiles", "mambo", "SOUL.md"), "utf8"),
  ).toBe("Original personal instructions");
});

test("Identity installation stale previews reject writes and keep current file reading available", async () => {
  const f = await nativeUiFixture();
  await call("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Stale Hermes",
  });
  cleanup();
  render(
    <IdentityCenter
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await screen.findByLabelText("当前文件内容");
  await fill("身份或预设", f.identity.id);
  await click("生成预览");
  await screen.findByLabelText("生成文件内容");
  const file = path.join(f.home, "profiles", "mambo", "SOUL.md");
  await writeFile(file, "External edit after preview");
  await click("应用上述文件修改");
  await screen.findByRole("alert");
  expect(await readFile(file, "utf8")).toBe("External edit after preview");
  expect(screen.queryByLabelText("生成文件内容")).toBeNull();
  await click("刷新配置");
  await waitFor(() =>
    expect(screen.getByLabelText("当前文件内容").textContent).toBe(
      "External edit after preview",
    ),
  );
});

test("Identity installation does not let a late native read replace the selected instance", async () => {
  const f = await nativeUiFixture();
  const first = await call<any>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "First identity",
  });
  const other = path.join(directory, "other-hermes");
  await mkdir(other);
  await writeFile(path.join(other, "SOUL.md"), "SECOND_NATIVE_CONTENT");
  await call("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: other,
    profile: "default",
    label: "Second identity",
  });
  cleanup();
  const held = holdResponse(
    "identity.scope_inspect",
    (p) => p.scope_id === `target:${first.target.id}`,
  );
  render(
    <IdentityCenter
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await waitFor(() => expect(held.isHeld()).toBe(true));
  await click(/Second identity/);
  await waitFor(() =>
    expect(screen.getByLabelText("当前文件内容").textContent).toBe(
      "SECOND_NATIVE_CONTENT",
    ),
  );
  await act(async () => held.release());
  expect(screen.getByLabelText("当前文件内容").textContent).toBe(
    "SECOND_NATIVE_CONTENT",
  );
  expect(screen.queryByText("Original personal instructions")).toBeNull();
});

test("Identity root tabs guard library drafts with the shared App dialog", async () => {
  await nativeUiFixture();
  cleanup();
  const browser = vi.spyOn(window, "confirm").mockReturnValue(false);
  render(
    <IdentityCenter
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await clickTab("仓库");
  await click("＋ 新建身份");
  await fill("身份名称", "Unsaved library role");
  await clickTab("安装");
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect((screen.getByLabelText("身份名称") as HTMLInputElement).value).toBe(
    "Unsaved library role",
  );
  await clickTab("安装");
  await screen.findByRole("alertdialog");
  await click("放弃修改");
  await screen.findByRole("button", { name: "刷新配置" });
  expect(
    screen.getByRole("tab", { name: "安装" }).getAttribute("aria-selected"),
  ).toBe("true");
  expect(browser).not.toHaveBeenCalled();
  expect(
    (await call<any>("entity.list", { kind: "identity" })).entities,
  ).toHaveLength(1);
});

test("Identity workspace preview uses its portable composition and reads the existing generation independently", async () => {
  const f = await nativeUiFixture();
  const w = await call<Entity>("entity.create", {
    kind: "workspace",
    name: "Identity Chat",
    data: { source_id: f.identity.id, instructions: "WORKSPACE_GUIDANCE" },
  });
  cleanup();
  render(
    <IdentityCenter
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
    />,
  );
  await clickTab("工作区");
  await screen.findByRole("heading", { name: "Identity Chat" });
  fireEvent.click(
    within(screen.getByRole("group", { name: "工作区身份 agent" })).getByRole(
      "button",
      { name: "Codex" },
    ),
  );
  await screen.findByText("还没有生成此 agent 的工作区文件");
  expect(screen.queryByLabelText("身份或预设")).toBeNull();
  await click("生成预览");
  const generated = await screen.findByLabelText("生成文件内容");
  expect(generated.textContent).toContain("WORKSPACE_GUIDANCE");
  expect(generated.textContent).toContain("Always verify results.");
  expect(generated.textContent).not.toContain("REFERENCE BODY ONLY ON DEMAND");
  await click("应用到新工作区目录");
  await screen.findByText("已生成");
  const actual = await call<any>("identity.scope_inspect", {
    scope_id: `workspace:${w.id}:codex`,
  });
  expect(screen.getByLabelText("当前文件内容").textContent).toContain(
    "WORKSPACE_GUIDANCE",
  );
  expect(
    screen.getByRole("button", { name: "复制当前工作区目录" }),
  ).toBeTruthy();
  const before = await readFile(
    path.join(actual.directory, "AGENTS.md"),
    "utf8",
  );
  await call("entity.update", {
    id: f.prompt.id,
    expected_revision: f.prompt.heads[0].revision,
    name: "Common prompt",
    data: { body: "NEW_WORKSPACE_PROMPT" },
  });
  await click("刷新配置");
  await screen.findByText("组合资料已有变化，生成预览后可更新。");
  expect(screen.getByLabelText("当前文件内容").textContent).toContain(
    "Always verify results.",
  );
  await click("生成预览");
  await screen.findByLabelText("生成文件内容");
  expect(screen.getByLabelText("生成文件内容").textContent).toContain(
    "NEW_WORKSPACE_PROMPT",
  );
  await click("应用到新工作区目录");
  await waitFor(() =>
    expect(screen.getByLabelText("当前文件内容").textContent).toContain(
      "NEW_WORKSPACE_PROMPT",
    ),
  );
  expect(await readFile(path.join(actual.directory, "AGENTS.md"), "utf8")).toBe(
    before,
  );
});

test("Navigation prioritizes native configuration and leaves task/session optional by default", async () => {
  const task = await call<Entity>("entity.create", {
    kind: "task",
    name: "Hidden optional task",
    data: { goal: "Keep this record" },
  });
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  const nav = screen.getByRole("navigation", { name: "主导航" });
  expect(
    within(nav)
      .getAllByRole("button")
      .slice(0, 5)
      .map((b) => b.getAttribute("title")),
  ).toEqual(["预设", "身份", "工作区", "SKILL", "MCP"]);
  expect(within(nav).queryByRole("button", { name: /^任务/ })).toBeNull();
  expect(within(nav).queryByRole("button", { name: /^会话/ })).toBeNull();
  expect(
    screen.queryByRole("button", { name: /Hidden optional task/ }),
  ).toBeNull();
  await click("导航设置");
  const settings = await screen.findByRole("dialog", { name: "导航设置" });
  fireEvent.click(
    within(settings).getByRole("switch", { name: "显示任务模块" }),
  );
  await waitFor(() =>
    expect(
      within(settings)
        .getByRole("switch", { name: "显示会话模块" })
        .matches(":disabled"),
    ).toBe(false),
  );
  fireEvent.click(
    within(settings).getByRole("switch", { name: "显示会话模块" }),
  );
  await waitFor(() =>
    expect(
      within(nav)
        .getAllByRole("button")
        .slice(0, 7)
        .map((b) => b.getAttribute("title")),
    ).toEqual(["预设", "身份", "工作区", "SKILL", "MCP", "任务", "会话"]),
  );
  await click("关闭导航设置");
  expect(
    (await call<Entity>("entity.get", { id: task.id })).heads[0].deleted,
  ).toBe(false);
  cleanup();
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  expect(
    within(screen.getByRole("navigation", { name: "主导航" })).getByRole(
      "button",
      { name: /^任务/ },
    ),
  ).toBeTruthy();
});

test("Navigation layout switches preserve drafts and the floating menu keeps guarded navigation", async () => {
  await nativeUiFixture();
  cleanup();
  render(<App />);
  const nav = await screen.findByRole("navigation", { name: "主导航" });
  fireEvent.click(within(nav).getByRole("button", { name: /^身份/ }));
  await clickTab("仓库");
  await click("＋ 新建身份");
  await fill("身份名称", "Keep my identity draft");
  await click("收起侧边栏");
  expect(screen.getByRole("complementary", { name: "图标侧栏" })).toBeTruthy();
  expect((screen.getByLabelText("身份名称") as HTMLInputElement).value).toBe(
    "Keep my identity draft",
  );
  await click("切换悬浮球");
  expect(screen.queryByRole("complementary", { name: "图标侧栏" })).toBeNull();
  await click("打开快捷导航");
  const menu = await screen.findByRole("dialog", { name: "快捷导航" });
  fireEvent.click(within(menu).getByRole("button", { name: /^MCP/ }));
  const guard = await screen.findByRole("alertdialog");
  const escape = new KeyboardEvent("keydown", {
    key: "Escape",
    bubbles: true,
    cancelable: true,
  });
  document.dispatchEvent(escape);
  expect(escape.defaultPrevented).toBe(false);
  expect(screen.getByRole("dialog", { name: "快捷导航" })).toBe(menu);
  fireEvent(guard, new window.Event("cancel", { cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect((screen.getByLabelText("身份名称") as HTMLInputElement).value).toBe(
    "Keep my identity draft",
  );
  fireEvent.click(within(menu).getByRole("button", { name: /^MCP/ }));
  await screen.findByRole("alertdialog");
  await click("放弃修改");
  await screen.findByRole("heading", { name: "MCP", level: 1 });
  expect(screen.queryByRole("dialog", { name: "快捷导航" })).toBeNull();
  await click("打开快捷导航");
  await click("展开完整侧栏");
  expect(screen.getByRole("complementary", { name: "完整侧栏" })).toBeTruthy();
});

test("Hiding an active optional module protects its draft and retains the underlying task", async () => {
  const task = await call<Entity>("entity.create", {
    kind: "task",
    name: "Optional task record",
    data: { goal: "Preserve data" },
  });
  localStorage.setItem(
    NAVIGATION_KEY,
    JSON.stringify({ mode: "full", optional: { task: true } }),
  );
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  fireEvent.click(
    within(screen.getByRole("navigation", { name: "主导航" })).getByRole(
      "button",
      { name: /^任务/ },
    ),
  );
  await click("＋ 新建任务");
  await fill("任务名称", "Unsaved optional task");
  await click("导航设置");
  const settings = await screen.findByRole("dialog", { name: "导航设置" });
  fireEvent.click(
    within(settings).getByRole("switch", { name: "显示任务模块" }),
  );
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  await waitFor(() =>
    expect(
      (
        within(settings).getByRole("switch", {
          name: "显示任务模块",
        }) as HTMLInputElement
      ).checked,
    ).toBe(true),
  );
  expect((screen.getByLabelText("任务名称") as HTMLInputElement).value).toBe(
    "Unsaved optional task",
  );
  fireEvent.click(
    within(settings).getByRole("switch", { name: "显示任务模块" }),
  );
  await screen.findByRole("alertdialog");
  await click("放弃修改");
  await screen.findByRole("heading", { name: "工作空间", level: 1 });
  expect(
    within(screen.getByRole("navigation", { name: "主导航" })).queryByRole(
      "button",
      { name: /^任务/ },
    ),
  ).toBeNull();
  await click("关闭导航设置");
  const stored = await call<Entity>("entity.get", { id: task.id });
  expect(stored.heads[0].deleted).toBe(false);
  expect(
    (await call<any>("entity.list", { kind: "task" })).entities,
  ).toHaveLength(1);
});

test("Floating navigation is keyboard reachable, dismisses safely and persists a bounded position", async () => {
  localStorage.setItem(
    NAVIGATION_KEY,
    JSON.stringify({ mode: "floating", position: { x: 0, y: 0.7 } }),
  );
  render(<App />);
  await screen.findByRole("button", { name: "打开快捷导航" });
  const ball = screen.getByRole("button", { name: "打开快捷导航" });
  fireEvent.keyDown(ball, { key: "ArrowRight" });
  await waitFor(() =>
    expect(
      JSON.parse(localStorage.getItem(NAVIGATION_KEY)!).position.x,
    ).toBeGreaterThan(0),
  );
  const before = JSON.parse(localStorage.getItem(NAVIGATION_KEY)!);
  fireEvent.click(ball);
  const menu = await screen.findByRole("dialog", { name: "快捷导航" });
  expect(menu.contains(document.activeElement)).toBe(true);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog", { name: "快捷导航" })).toBeNull();
  expect(document.activeElement).toBe(ball);
  await click("打开快捷导航");
  fireEvent.pointerDown(document.body);
  expect(screen.queryByRole("dialog", { name: "快捷导航" })).toBeNull();
  cleanup();
  render(<App />);
  await screen.findByRole("button", { name: "打开快捷导航" });
  expect(JSON.parse(localStorage.getItem(NAVIGATION_KEY)!).position.x).toBe(
    before.position.x,
  );
});

test("Malformed or unavailable browser preferences do not block access to the main modules", async () => {
  localStorage.setItem(NAVIGATION_KEY, "broken-json");
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  expect(screen.getByRole("complementary", { name: "完整侧栏" })).toBeTruthy();
  expect(
    within(screen.getByRole("navigation", { name: "主导航" })).queryByRole(
      "button",
      { name: /^任务/ },
    ),
  ).toBeNull();
  cleanup();
  const storage = vi
    .spyOn(Storage.prototype, "setItem")
    .mockImplementation(() => {
      throw new Error("Storage unavailable");
    });
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  await click("收起侧边栏");
  expect(screen.getByRole("complementary", { name: "图标侧栏" })).toBeTruthy();
  storage.mockRestore();
});

test("Complete application shows MCP blockers before writing and permits explicit exclusion", async () => {
  const f = await nativeUiFixture();
  const target = await call<any>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Bundle profile",
  });
  const mcp = await call<Entity>("entity.create", {
    kind: "mcp",
    name: "Missing mapping",
    data: { server_key: "missing" },
  });
  const preset = await call<Entity>("entity.create", {
    kind: "preset",
    name: "Complete preset",
    data: { prompt_ids: [f.prompt.id], mcp_ids: [mcp.id] },
  });
  cleanup();
  render(
    <IdentityInstallations
      writable
      admin
      adapters={adapters}
      refreshSignal={0}
      onChange={async () => {}}
      onLibrary={() => {}}
      initialSelection={{
        kind: "target",
        agent: "hermes",
        targetId: target.target.id,
        sourceId: preset.id,
      }}
    />,
  );
  await screen.findByRole("heading", { name: "Bundle profile" });
  await click("生成预览");
  await screen.findByText("MCP 缺少运行配置，请先在 MCP 仓库补齐映射。");
  expect(
    (
      screen.getByRole("button", {
        name: "应用上述文件修改",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  expect(
    await readFile(path.join(f.home, "profiles/mambo/SOUL.md"), "utf8"),
  ).toBe("Original personal instructions");
  fireEvent.click(screen.getByRole("checkbox", { name: /包含关联 MCP/ }));
  await click("生成预览");
  await waitFor(() =>
    expect(
      (
        screen.getByRole("button", {
          name: "应用上述文件修改",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false),
  );
  await click("应用上述文件修改");
  await waitFor(async () =>
    expect(
      await readFile(path.join(f.home, "profiles/mambo/SOUL.md"), "utf8"),
    ).toContain("Always verify results."),
  );
  expect(
    (await call<any>("mcp.install_inspect", { target_id: target.target.id }))
      .installed_count,
  ).toBe(0);
});

test("Directory browsing selects an actual execution-host directory without modifying it", async () => {
  await nativeUiFixture();
  cleanup();
  const root = await realpath(directory);
  await mkdir(path.join(root, "source-project"));
  const selected = vi.fn();
  render(<DirectoryPicker value={root} onSelect={selected} />);
  await click("浏览目录");
  await screen.findByRole("dialog", { name: "选择执行主机目录" });
  await click("source-project");
  await waitFor(() =>
    expect(
      (screen.getByRole("textbox", { name: "目录路径" }) as HTMLInputElement)
        .value,
    ).toBe(path.join(root, "source-project")),
  );
  await click("选择此目录");
  expect(selected).toHaveBeenCalledWith(path.join(root, "source-project"));
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("Open App detects direct Markdown changes and reports actual file update requirements", async () => {
  const f = await nativeUiFixture();
  const target = await call<any>("target.map", {
    expected_revision: "none",
    target_agent: "hermes",
    config_root: f.home,
    profile: "mambo",
    label: "Watched profile",
  });
  const args = { scope_id: `target:${target.target.id}`, id: f.identity.id };
  const plan = await call<any>("identity.bundle_preview", args);
  await call("identity.bundle_apply", {
    ...args,
    plan_digest: plan.plan_digest,
    confirm_apply: true,
  });
  const info = await call<any>("document.info", { id: f.prompt.id });
  cleanup();
  render(<App />);
  await screen.findByText("Web · 已连接核心");
  const source = await readFile(info.paths[0], "utf8");
  await writeFile(
    info.paths[0],
    source.replace("Always verify results.", "External file change detected."),
  );
  await waitFor(
    async () =>
      expect(
        await readFile(path.join(f.home, "profiles/mambo/SOUL.md"), "utf8"),
      ).toContain("External file change detected."),
    { timeout: 9000 },
  );
  await click("文件状态");
  await screen.findByRole("dialog", { name: "配置更新状态" });
  await screen.findByText("需新会话或重载后加载");
});
