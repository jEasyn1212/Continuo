// 「同步」这一页：同步一轮怎么说、停下来怎么办、要修的怎么修。从旧同步页的用例搬来，查的是同一件事。
import { cleanup, screen, act } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  Ask,
  begin,
  click,
  confirmed,
  HELD,
  lists,
  made,
  menu,
  No,
  open,
  page,
  type Params,
  REPORT,
  settle,
  status,
  type,
  world,
} from "../scripted.testing";
import { runText } from "../../common/sync/runText";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);
/** 停下来过以后，同一个按钮叫「再试一次」。 */
const sync = () => click(/^(立即同步|再试一次)$/);

it("推上去和写进本机分开说，不说成两边都好了", async () => {
  world.answers["sync.run"] = {
    ...REPORT,
    apply: { error: { code: "external_change", message: "edited" } },
  };
  await open("sync");
  await sync();
  expect(page()).toContain("已经推到私有仓库。别的电脑要等它自己同步");
  expect(page()).toContain("写进这台电脑的 agent 时停下了");
  expect(page()).toContain("文件被其他程序改过");
  expect(page()).not.toContain("两端");
});

it("连着写不进去的说清哪个文件、怎么办，从这里再试", async () => {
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
  world.answers["sync.status"] = status({ failure: { count: 1, error: null } });
  await open("sync");
  expect(page()).toContain("上次没能写进 agent");
  cleanup();

  world.answers["sync.status"] = status({ failure: { count: 2, error } });
  world.answers["sync.run"] = { ...REPORT, apply: { error } };
  await open("sync");
  expect(page()).toContain("连续 2 次");
  expect(page()).toContain("~/.hermes/SOUL.md");
  await sync();
  expect(made("sync.run")).toHaveLength(1);
  expect(page()).toContain("检查磁盘空间和文件权限");
  expect(page()).toContain("处理好以后，在 App 的「同步」页点「立即同步」");
  // 上一轮说过一遍，不再说第二遍。
  expect(page().split("连续 2 次")).toHaveLength(2);
  cleanup();
  world.answers["sync.status"] = status({
    failure: { count: 2, error },
    last_error: { at: 1_797_000_000, ...error, landings: [] },
  });
  await open("sync");
  expect(page().split("连续 2 次")).toHaveLength(2);
});

it.each([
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
    ["已经是最新的", "已经推到私有仓库。"],
  ],
  [
    { pushed: false, sent: 0, unpushed: 0, recorded: true },
    ["私有仓库里已经是最新的"],
    ["还有", "这次推了"],
  ],
])("推了多少、还剩多少都说（%o）", (more, says, never) => {
  const text = runText({ ...REPORT, ...more });
  for (const words of says) expect(text).toContain(words);
  for (const words of never) expect(text).not.toContain(words);
});

it("推上去了只是没记下，不说成没推", async () => {
  world.answers["sync.run"] = new No("blocked", {
    publication: "published",
    remote: "b".repeat(40),
    sent: 2,
    recorded: false,
    received: true,
    applied: 1,
  });
  await open("sync");
  await sync();
  expect(page()).toContain("已经推到私有仓库，推了 2 次提交，但本机没能记下来");
  expect(page()).toContain("取回的改动已经合进这台电脑，写进 agent 的有 1 项");
  expect(page()).not.toContain("没有做任何改动");
  expect(page()).not.toContain("没有推送上去");
});

it("取消了的那一次，说清取回的已经合进来", async () => {
  world.answers["sync.run"] = new No("cancelled", {
    publication: "not_published",
    received: true,
    applied: 0,
  });
  await open("sync");
  await sync();
  expect(page()).toContain("已取消，没有推送");
  expect(page()).toContain("取回的改动已经合进这台电脑。");
});

it.each([
  ["git_failed", "remote_unreachable", "连不上 GitHub"],
  ["git_failed", "remote_unverified", "看不懂 GitHub 的回答"],
  ["git_failed", "local_git", "保存的库历史读不出来"],
  ["blocked", "github_login", "gh auth login"],
  ["blocked", "remote_empty", "换回原来那个"],
  ["blocked", "github_cli_missing", "brew install gh"],
  ["blocked", "repository_not_visible", "账号看不到它"],
])("仓库没核对成（%s，%s），说清怎么办", async (code, reason, words) => {
  world.answers["sync.run"] = new No(code, {
    reason,
    publication: "not_published",
  });
  await open("sync");
  await sync();
  expect(page()).toContain(words);
  expect(page()).toContain("没有推送上去，本机的改动都还在");
});

const failed = (code: string, details: Params = {}) => ({
  at: 1_797_000_000,
  error: { code, message: "words of the service", details },
});
const checked = async () => {
  await act(
    async () => void window.dispatchEvent(new Event("continuo:checked")),
  );
  await settle();
};

it("自动同步没成的说原因，下一次有了结果就换掉", async () => {
  world.answers["sync.run"] = REPORT;
  await open("sync");
  expect(page()).not.toContain("最近一次自动同步");
  world.last = failed("git_failed", { reason: "remote_unreachable" });
  await checked();
  expect(page()).toContain("最近一次自动同步没有成功");
  expect(page()).toContain("连不上 GitHub");
  world.last = failed("blocked", { reason: "github_login" });
  await checked();
  expect(page()).toContain("gh auth login");
  expect(page()).not.toContain("连不上 GitHub");
  await sync();
  expect(page()).not.toContain("最近一次自动同步");
});

it("自动同步成了、只是两边都改了的，不多说一遍", async () => {
  world.last = { at: 1_797_000_000, error: null };
  await open("sync");
  expect(page()).not.toContain("最近一次自动同步");
  world.answers["sync.status"] = status({ conflicts: ["notes/rules"] });
  world.last = failed("blocked", { conflicts: ["notes/rules"] });
  await checked();
  expect(page()).not.toContain("最近一次自动同步");
  world.last = failed("blocked", {
    conflicts: ["note:rules"],
    drafts: ["note:rules"],
  });
  await checked();
  expect(page()).toContain("没存好的改动，和取回来的内容撞上了");
});

it("自动取回来的，侧栏的数字跟着变，不用自己重读", async () => {
  await open("sync");
  const todo = () => screen.getByRole("link", { name: /^待处理/ }).textContent;
  expect(todo()).toBe("待处理");
  world.answers["sync.held"] = lists({ held: [HELD] });
  world.answers["sync.status"] = status({ held: [HELD.item] });
  await checked();
  expect(todo()).toBe("待处理1");
});

it("自动推送不知道成没成的，不说成了也不说没成", async () => {
  world.last = failed("git_failed", { publication: "unknown" });
  await open("sync");
  expect(page()).toContain("还不能确定有没有推上去，下次同步会核对");
});

it.each([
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
])("不知道结果（%s）就照实说，不自己重来", async (code, details, says) => {
  world.answers["sync.run"] = new No(code, details);
  await open("sync");
  const reads = made("sync.status").length;
  await sync();
  expect(page()).toContain(says);
  expect(page()).not.toContain("没有推送");
  if ("received" in details)
    expect(page()).toContain("合进这台电脑，写进 agent 的有 1 项");
  expect(made("sync.run")).toHaveLength(1);
  expect(made("sync.status").length).toBeGreaterThan(reads);
});

it("确定没推上去的，说本机的改动都在", async () => {
  world.answers["sync.run"] = new No("git_failed", {
    publication: "not_published",
  });
  await open("sync");
  await sync();
  expect(page()).toContain("没有推送上去，本机的改动都还在");
  expect(page()).not.toContain("结果未知");
});

it("服务要才给修，取消了不动，修好了收起来", async () => {
  await open("sync");
  const fix = () => screen.queryByRole("button", { name: "检查并收下" });
  expect(fix()).toBeNull();
  world.answers["sync.run"] = new No("blocked", {
    commit: "e".repeat(40),
    next: "sync.repair",
  });
  world.answers["sync.repair"] = new Ask({ commit: "f".repeat(40) });
  await sync();
  expect(page()).toContain("有改动不是 Continuo 存的");
  await menu(/^放弃这些内容/);
  await click("取消");
  expect(confirmed("sync.repair")).toHaveLength(0);
  expect(fix()).not.toBeNull();
  await click("检查并收下");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({ action: "review_main" });
  expect(page()).toContain("收下了");
  expect(fix()).toBeNull();
});

it("修好以后结果还留在页面上", async () => {
  world.answers["sync.status"] = status({
    repair: { action: "normalize_paths" },
  });
  world.answers["sync.repair"] = (_: Params, command: string) => {
    if (command === "api_confirm")
      world.answers["sync.status"] = status({ repair: null });
    return new Ask({});
  };
  await open("sync");
  expect(page()).toContain("有文件名在别的系统上会对不上");
  expect(screen.queryByRole("button", { name: "放弃这些内容" })).toBeNull();
  await click("统一文件名");
  await click("去确认");
  expect(page()).toContain("文件名改好了");
  expect(screen.queryByRole("button", { name: "统一文件名" })).toBeNull();
});

it("还不知道推没推的操作只能放弃", async () => {
  world.answers["sync.status"] = status({
    publication: { title: "整份加密", stop: null },
  });
  world.answers["sync.repair"] = (_: Params, command: string) => {
    if (command === "api_confirm")
      world.answers["sync.status"] = status({ publication: null });
    return new Ask({ kept: 0, certain: false });
  };
  await open("sync");
  expect(page()).toContain("上次的「整份加密」还不知道有没有推上去");
  for (const name of ["放弃这些内容", "再推一次"])
    expect(screen.queryByRole("button", { name })).toBeNull();
  await menu(/^放弃这次操作/);
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({ action: "give_up" });
  expect(page()).toContain("已经回到「整份加密」之前");
  expect(page()).toContain("下次同步会告诉你");
  expect(page()).not.toContain("上次的「整份加密」");
});

it("放弃时，后来保存的都留下", async () => {
  world.answers["sync.status"] = status({
    publication: { title: "整份加密", stop: "built_on" },
    repair: { action: "give_up" },
  });
  world.answers["sync.repair"] = new Ask({ kept: 2, certain: true });
  await open("sync");
  expect(page()).toContain("后来保存的内容会留下");
  expect(screen.queryByRole("button", { name: "放弃这些内容" })).toBeNull();
  await menu(/^放弃这次操作/);
  await click("去确认");
  expect(page()).toContain("后来保存的 2 个文件都留下了");
  expect(page()).not.toContain("下次同步会告诉你");
});

it("被人退回的那次，人说再推才再推", async () => {
  const title = "发布密钥";
  world.answers["sync.status"] = status({
    publication: { title, stop: "taken_back" },
    repair: { action: "give_up" },
  });
  world.answers["sync.repair"] = new Ask({
    settled: { title, publication: "published" },
  });
  await open("sync");
  expect(page()).toContain("推上去过，后来被退回了");
  screen.getAllByRole("button", { name: "更多" });
  await click("再推一次");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({
    action: "publish_again",
  });
  expect(page()).toContain(`上次中断的「${title}」已经推到私有仓`);
});

it("仓库里已经没有的那次，不给再推", async () => {
  world.answers["sync.status"] = status({
    publication: { title: "整份加密", stop: "replaced" },
    repair: { action: "give_up" },
  });
  await open("sync");
  expect(page()).toContain("现在私有仓库里没有它");
  expect(page()).toContain("原文和草稿都还在");
  screen.getAllByRole("button", { name: "更多" });
  expect(screen.queryByRole("button", { name: "再推一次" })).toBeNull();
});

it("记录坏了可以重建，只有上次同步说过也算", async () => {
  await open("sync");
  world.answers["sync.run"] = new No("blocked", {
    reason: "record_damaged",
    file: "~/.config/continuo/state/secrets/device.json",
    next: "sync.repair",
    action: "rebuild_record",
  });
  world.answers["sync.repair"] = new Ask({
    damaged_copy: "device.json.damaged-1",
  });
  await sync();
  expect(page()).toContain("~/.config/continuo/state/secrets/device.json");
  expect(screen.queryByRole("button", { name: "放弃这些内容" })).toBeNull();
  await click("重建这份记录");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({
    action: "rebuild_record",
  });
  expect(page()).toContain("device.json.damaged-1");
  expect(page()).toContain("按提示核对设备");
  expect(page()).toContain("把原文挪到别处");
});

it("从仓库重建时说清带回哪些文件", async () => {
  world.answers["sync.status"] = status({ unpushed: 2 });
  world.answers["sync.run"] = new No("scan_rejected", {
    findings: [
      { path: "notes/keys.md", rule: "secret_value", commit: "e".repeat(40) },
    ],
  });
  world.answers["sync.rebuild"] = new Ask({});
  await open("sync");
  await sync();
  expect(page()).toContain("里面像是有密钥或口令");
  expect(page()).toContain("不填就一个都不带回来");
  await type("要带回来的文件，每行一个", "notes/a.md\n\n notes/b.md \n");
  expect(page()).toContain("会带回 2 个文件");
  await click("从私有仓库重建");
  await click("去确认");
  expect(confirmed("sync.rebuild")[0].params).toEqual({
    paths: ["notes/a.md", "notes/b.md"],
  });
});

it("没说是哪个文件的，去查出来；取回来的内容有问题另外说", async () => {
  world.answers["sync.run"] = new No("scan_rejected");
  world.answers["sync.check"] = new No("scan_rejected", {
    findings: [
      { path: "notes/a.md", rule: "absolute_path", commit: "e".repeat(40) },
    ],
  });
  await open("sync");
  await sync();
  expect(page()).toContain("写了这台电脑上的完整路径");
  expect(page()).toContain("notes/a.md");
  world.answers["sync.check"] = {};
  await sync();
  expect(page()).toContain("从私有仓库取回来的内容没有通过检查");
  expect(made("sync.run")).toHaveLength(2);
});

it("开头写坏的那一篇说出名字，不管从哪来", async () => {
  const said = "笔记「desk」第 3 行：看不懂这一行";
  const bad = (more: object) => () => {
    const { code, details } = new No("scan_rejected", {
      ...{ reason: "note_head", note: "desk", line: 3 },
      findings: [{ path: "notes/desk.md", rule: "invalid_format_v1" }],
      ...more,
    });
    return new No(code, details, said);
  };
  world.answers["sync.run"] = bad({});
  await open("sync");
  await sync();
  expect(page()).toContain(said);
  expect(page()).toContain("已经拦下，没有推送");
  const commit = "e".repeat(40);
  const rule = "note_unsealed";
  world.answers["sync.run"] = bad({
    ...{ reason: rule, findings: undefined, back: null },
    refused: [{ path: "notes/desk.md", rule, commit, at: 1_700_000_000 }],
  });
  await sync();
  expect(page()).toContain(said);
  expect(page()).toContain("整份加密的笔记被换成了明文，没有合进来");
  expect(page()).not.toContain("已经拦下，没有推送");
  expect(page()).not.toContain("可以退回到");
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

it("历史里已经改好的错，确认后跳过", async () => {
  world.answers["sync.run"] = slipped({
    ...{ now: false, slips: [SLIP, GONE] },
    ...{ next: "sync.repair", action: "skip_history" },
  });
  world.answers["sync.repair"] = new Ask({ skipped: 2, next: "sync.run" });
  await open("sync");
  await sync();
  expect(page()).toContain("最新的一版已经改好了");
  expect(page()).toContain("第 1 行写错了");
  expect(page()).toContain("被直接删掉了");
  expect(page()).toContain("没有经过 Continuo");
  expect(made("sync.check")).toHaveLength(0);
  expect(page()).not.toContain("放弃这些内容");
  await click("跳过这几处");
  await click("去确认");
  expect(confirmed("sync.repair")[0].params).toEqual({
    action: "skip_history",
  });
  expect(page()).toContain("记下了。再点一次「立即同步」。");
  expect(page()).not.toContain("跳过这几处");
});

it("最新一版还错着，就没有可确认的", async () => {
  world.answers["sync.run"] = slipped({ now: true });
  await open("sync");
  await sync();
  expect(page()).toContain("最新的一版有写错的地方");
  expect(page()).toContain("退回那一次改动");
  expect(page()).not.toContain("跳过这几处");
  world.answers["sync.run"] = slipped({ now: true, slips: [GONE] });
  await sync();
  expect(page()).toContain("把那一次删除退回去");
});

it("不能放过的，说退回到哪一次", async () => {
  const at = 1_700_000_000;
  const { code, details } = new No("scan_rejected", {
    reason: "history_refused",
    back: { commit: "a".repeat(40), at, outside: false },
    refused: [{ path: null, rule: "secret_value", commit: "e".repeat(40), at }],
  });
  world.answers["sync.run"] = new No(code, details, "先作废，再退回到那天");
  await open("sync");
  await sync();
  expect(page()).toContain("私有仓库的历史里有不能放过的内容");
  expect(page()).toContain("先作废，再退回到那天。");
  expect(page()).toContain("a".repeat(40));
  expect(page()).not.toContain("跳过这几处");
});
