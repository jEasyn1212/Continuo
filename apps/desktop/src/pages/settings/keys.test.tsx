// 设置里的「电脑和恢复口令」「密钥」。从旧「设备与密钥」的用例搬来，查的是同一件事。
import { act, cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  Ask,
  begin,
  click,
  confirmed,
  made,
  No,
  open,
  page,
  settle,
  type,
  world,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);

const recipients = (generation: number, ...ids: string[]) => ({
  generation,
  recovery: "age1recovery",
  devices: ids.map((id) => ({
    ...{ id, public_key: `age1${id}` },
    ...{ joined_at: "2026-05-01T08:00:00Z", approved_by: "init" },
  })),
});
const reread = async () => {
  await act(
    async () => void fireEvent.keyDown(window, { key: "r", metaKey: true }),
  );
  await settle();
};

it("看不到申请列表时，填名字，码在下一步核对", async () => {
  world.answers["device.list"] = {
    ...{ recipients: recipients(1, "desk"), review: null, paused: false },
  };
  world.answers["device.approve"] = new Ask({});
  await open("settings/computers");
  expect(page()).toContain("这一版看不到申请列表");
  expect(page()).toContain("下一步要和新电脑核对两边的码");
  await type("新电脑的名字", "laptop");
  await click("去核对两边的码");
  await click("去确认");
  expect(confirmed("device.approve")[0].params).toEqual({ device: "laptop" });
});

it("新电脑先做钥匙，做好才能申请，申请完把码留在页面上", async () => {
  const me = (key: string | null) => ({
    ...{ recipients: recipients(1, "desk"), review: null, paused: false },
    pending: [],
    this_device: { id: "laptop", member: false, key },
  });
  world.answers["device.list"] = me(null);
  world.answers["device.setup"] = new Ask({});
  world.answers["device.request"] = new Ask({ pairing_code: "AB12-CD34" });
  await open("settings/computers");
  const wait = screen
    .getAllByRole<HTMLButtonElement>("button", { name: "先做好钥匙" })
    .map((b) => b.disabled);
  expect(wait).toEqual([true, true]);
  await click("存进登录钥匙串");
  world.answers["device.list"] = me("keychain");
  await click("去确认");
  expect(confirmed("device.setup")[0].params).toEqual({ backend: "keychain" });
  await click("申请加入");
  await click("去确认");
  expect(page()).toContain("AB12-CD34");
});

it("名单换过的，去待处理逐台对，新加的和不在了的都标出来", async () => {
  world.answers["device.list"] = {
    recipients: recipients(1, "desk", "old"),
    review: recipients(2, "desk", "laptop"),
    paused: true,
  };
  world.answers["device.confirm_recipient"] = new Ask({});
  await open("settings/computers");
  expect(
    screen.getByRole("link", { name: "去核对" }).getAttribute("href"),
  ).toBe("#/todo/roster");
  cleanup();
  await open("todo/roster");
  expect(page()).toMatch(/laptop 新加入/);
  expect(page()).toContain("已移除 old");
  expect(page()).not.toMatch(/desk 新加入/);
  await click("核对过了");
  await click("去确认");
  expect(confirmed("device.confirm_recipient")[0].params).toEqual({
    generation: 2,
  });
});

it("移除一台：先说做不到什么，不给移除正在用的这台", async () => {
  world.answers["device.list"] = {
    ...{ recipients: recipients(1, "desk", "laptop"), review: null },
    ...{ paused: false, pending: [] },
    this_device: { id: "desk", member: true, key: "file" },
  };
  world.fake.secrets.published = ["github-token"];
  world.answers["device.revoke"] = new Ask({});
  await open("settings/computers");
  await click("移除…");
  expect(made("device.revoke")).toHaveLength(0);
  const group = screen.getByRole("group", { name: "移除 laptop" });
  expect(group.textContent).toContain("先去 GitHub 收回它的访问权");
  expect(group.textContent).toContain("github-token");
  await click("移除这台电脑");
  await click("去确认");
  expect(confirmed("device.revoke")[0].params).toEqual({ device: "laptop" });
});

it("填密钥要在别处做时说清楚，那句话留到真有变化为止", async () => {
  world.answers["secret.set"] = new No("needs_local_confirmation", {
    method: "secret.set",
  });
  const list = { published: [], local_only: [], paused: false, uses: [] };
  world.answers["secret.list"] = { ...list, drafts: [] };
  await open("settings/secrets");
  const fill = async () => {
    await click("填一个新密钥");
    await type("新密钥的名字", "github-token");
    await click("填写密钥");
  };
  await fill();
  expect(screen.getByRole("dialog").textContent).toContain("要在终端里做");
  await click("知道了");
  const nothing = "这里还没有做任何改动";
  expect(page()).toContain(nothing);
  await reread();
  expect(page()).toContain(nothing);
  world.answers["secret.list"] = { ...list, drafts: ["paper-token"] };
  await reread();
  expect(page()).toContain("1 个填好了，还没发布");
  expect(page()).not.toContain(nothing);

  // 等 App 自己能填了，同一个按钮直接就行。
  world.answers["secret.set"] = new Ask({ draft: "github-token" });
  await click("填写密钥");
  await click("去确认");
  expect(page()).toContain("github-token 填好了，只在这台电脑上");
});
