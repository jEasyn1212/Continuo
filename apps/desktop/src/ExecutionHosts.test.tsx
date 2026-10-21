import React from "react";
import { test, expect, vi, afterEach } from "vitest";
import {
  render,
  fireEvent,
  screen,
  waitFor,
  cleanup,
} from "@testing-library/react";
import { mkdtempSync, rmSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { ExecutionHosts } from "./ExecutionHosts";
const binary = path.resolve("../../target/debug/continuo");
let root = "";
function control(action: string, params: unknown = {}) {
  const r = spawnSync(
    binary,
    ["--data-dir", root, "connection", action, "--input", "-"],
    { input: JSON.stringify(params), encoding: "utf8" },
  );
  return JSON.parse(r.stdout);
}
function fixture() {
  root = realpathSync(mkdtempSync(path.join(tmpdir(), "continuo-host-ui-")));
  vi.stubGlobal("fetch", async (input: any, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/bootstrap")) {
      const state = control("status");
      return new Response(
        JSON.stringify({
          ok: true,
          data: {
            token: "isolated-stdio",
            mode: "web",
            tools: [],
            execution: state.data.execution,
            permissions: state.data.permissions,
          },
        }),
      );
    }
    const args = JSON.parse(String(init?.body));
    return new Response(JSON.stringify(control(args.action, args.params)));
  });
}
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  if (root) rmSync(root, { recursive: true, force: true });
});
async function click(name: string) {
  await waitFor(() => {
    const b = screen.getByRole("button", { name });
    expect(b.matches(":disabled")).toBe(false);
    fireEvent.click(b);
  });
}
async function fill(label: string, value: string) {
  fireEvent.change(await screen.findByLabelText(label), { target: { value } });
}
test("Connection form saves a real local profile with read-only default and explicit remote paths", async () => {
  fixture();
  render(
    <ExecutionHosts
      disabled={false}
      signal={0}
      beforeSwitch={async () => true}
      onChanged={async () => {}}
      onBusy={() => {}}
    />,
  );
  await click("选择执行主机");
  await click("＋ 添加 SSH 主机");
  await fill("主机名称", "Mini");
  await fill("SSH 别名或 user@host", "mini");
  await fill("远程 Continuo CLI 路径", "/opt/continuo/bin/continuo");
  await fill("远程数据目录", "/data/remote-vault");
  expect((screen.getByLabelText("修改内容") as HTMLInputElement).checked).toBe(
    false,
  );
  expect(
    screen.getByLabelText("配置 agent、Skill 与目录").matches(":disabled"),
  ).toBe(true);
  await click("保存 SSH 主机");
  await screen.findByRole("button", { name: "连接" });
  const state = control("status").data;
  expect(state.hosts[0].permissions.writes).toBe(false);
  expect(state.hosts[0].data_dir).toBe("/data/remote-vault");
  expect(state.selected).toBe("local");
});
test("Unsaved connection edits require discard and application veto prevents an SSH connection attempt", async () => {
  fixture();
  let state = control("status").data;
  control("save", {
    expected_revision: state.revision,
    host: {
      id: "",
      label: "Mini",
      destination: "mini",
      binary: "/opt/continuo",
      data_dir: "/data/remote",
      revision: "",
      permissions: {
        writes: false,
        admin: false,
        sync: false,
        probes: false,
        processes: false,
      },
    },
  });
  const before = vi.fn(async () => false),
    changed = vi.fn(async () => {});
  render(
    <ExecutionHosts
      disabled={false}
      signal={0}
      beforeSwitch={before}
      onChanged={changed}
      onBusy={() => {}}
    />,
  );
  await click("选择执行主机");
  await click("连接");
  expect(before).toHaveBeenCalledTimes(1);
  expect(changed).not.toHaveBeenCalled();
  expect(control("status").data.selected).toBe("local");
  await click("＋ 添加 SSH 主机");
  await fill("主机名称", "Draft host");
  await click("取消编辑");
  await screen.findByRole("alertdialog");
  await click("继续编辑");
  expect((screen.getByLabelText("主机名称") as HTMLInputElement).value).toBe(
    "Draft host",
  );
  await click("取消编辑");
  await click("放弃修改");
  await waitFor(() => expect(screen.queryByLabelText("主机名称")).toBeNull());
  expect(control("status").data.hosts).toHaveLength(1);
});
