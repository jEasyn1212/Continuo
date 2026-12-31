// 加密：点下去以前说清楚谁在读、改不回来、哪里还有明文；结果说不准时不说成没做，也不自己再来一次。
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Fake, no, ok } from "../../shell/fake.testing";
import {
  button,
  click,
  items,
  menu,
  openEntry,
  page,
  ready,
} from "./drive.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let fake: Fake;
beforeEach(() => {
  fake = new Fake();
  invoke.mockImplementation(fake.invoke);
  localStorage.clear();
});
afterEach(cleanup);

const LEFT_PLAIN =
  "历史里的明文仍然看得到，这台电脑和私有仓的 Git 历史里都有。";
/** `library.preview` 对加密的回答：没有编号，也没有正文。 */
const sealing = (more: object = {}) => {
  fake.answers["library.preview"] = ({ action }) =>
    action === "encrypt"
      ? ok({
          ...{ plan: null, version: "v", next_version: null },
          ...{ unchanged: false, assurance: "owner", effects: [] },
          ...{ changes: [], sets: [], layouts: [], targets: [] },
          ...{ unresolved: [], notice: LEFT_PLAIN, readers: ["codex"] },
          ...more,
        })
      : undefined;
};
const answer = (data: object) => {
  fake.answers["library.encrypt"] = ({ id }) => {
    fake.entries.find((e) => e.id === id)!.encrypted = true;
    fake.head++;
    return ok(data);
  };
};
const ask = async () => {
  await openEntry("prompts/rules");
  await menu(/加密/);
};
const encrypt = async () => {
  await ready("加密");
  await click(button("加密"));
};
const dialog = () => screen.getByRole("dialog");
const held = (target: string, fresh: boolean) => ({
  item: `${target}:skill:fold`,
  key: { target, slot: "skill", id: "fold" },
  new: fresh,
});
const file = (target: string) => ({
  target,
  title: null,
  agent: "codex",
  items: [`${target}:skill:fold`],
  class: "confirm",
  reasons: [{ reason: "effect", kind: "layout_change" }],
  effects: [],
  budget: { before: null, after: null },
  files: [{ path: `~/.${target}/skills/fold`, change: "modify" }],
});

it("说清楚谁还读得到、加密以后做不了什么、哪里还有明文；确认了才做", async () => {
  sealing();
  answer({ notice: LEFT_PLAIN, apply: { held: [held("codex", true)] } });
  fake.confirming.add("library.encrypt");
  await ask();
  await ready("加密");
  const text = dialog().textContent!;
  expect(text).toContain("这台电脑上 1 份配置照样读得到：Codex");
  expect(text).toContain("不能在这里看、改、删，也不能改英文名");
  expect(text).toContain("先在名单里，才能继续收到它的更新");
  expect(text).toContain("电脑和恢复口令都丢了，它就再也打不开");
  expect(text).toContain("加密后马上推到私有仓库");
  expect(text).toContain("用到它的办公室");
  expect(text).toContain("写给 agent 的内容不变");
  expect(text).toContain(LEFT_PLAIN);
  expect(fake.calls("library.preview").at(-1)!.params).toEqual({
    ...{ action: "encrypt", kind: "note", id: "rules" },
    expected: expect.stringMatching(/^rules-/),
  });
  await click(button("加密"));
  await click(await screen.findByRole("button", { name: "去确认" }));
  await screen.findByText("「规矩」加密好了，推到仓库了");
  expect(
    fake.sent.filter((s) => s.command === "api_confirm").map((s) => s.params),
  ).toEqual([{ kind: "note", id: "rules" }]);
  expect(page()).toContain(LEFT_PLAIN);
  // 加密过的不能改名、删掉、再加密，也不给这些入口。
  expect(screen.queryByRole("radio", { name: "写" })).toBeNull();
  expect(screen.queryByRole("menuitem")).toBeNull();
  // 已经跟着跑过一轮：剩下的是要决定，不是再同步一次。
  expect(page()).toContain("的文件要换，先等你决定");
  await click(button("去决定"));
  expect(location.hash).toBe("#/todo");
});

it.each([
  ["git_failed", { publication: "unknown" }, "还不能确定有没有推上去"],
  ["cancelled", { publication: "unknown" }, "已取消；还不能确定有没有推上去"],
  ["connection_lost", {}, "结果未知"],
  // 仓库里已经加密了，不知道的是这台电脑上剩下的那点。
  ["external_change", { published: true }, "结果未知"],
])(
  "不知道成没成的（%s），不说成没做，也不自己再来一次",
  async (code, more, says) => {
    sealing();
    fake.answers["library.encrypt"] = () => no(code, more);
    await ask();
    await encrypt();
    await screen.findByText(new RegExp(says));
    expect(page()).not.toMatch(/没有提交改动|加密好了|没有覆盖它/);
    expect(fake.calls("library.encrypt")).toHaveLength(1);
  },
);

const TWICE = "这个文件在别处还有一个硬链接";
it("别的账户也能读的文件一起收紧；收不紧的先说，做完再说每个怎么样了", async () => {
  const at = (name: string) => `/Users/paper/.${name}/RULES.md`;
  sealing({
    tightens: [
      ...["one", "two", "six"].map((n) => ({ path: at(n), from: "0644" })),
      { path: at("ten"), from: "0644", why: TWICE },
    ],
  });
  answer({
    tightened: [at("one")],
    not_tightened: [
      { path: at("two"), reason: "edited" },
      { path: at("six"), reason: "something_new" },
      { path: at("ten"), reason: "hard_link", why: TWICE },
    ],
  });
  await ask();
  await ready("加密");
  expect(items("会改成只有你能读的文件")).toEqual([
    "~/.one/RULES.md",
    "~/.two/RULES.md",
    "~/.six/RULES.md",
  ]);
  expect(items("收不紧的文件")).toEqual([`~/.ten/RULES.md ${TWICE}`]);
  // 一起改了，不用再自己写一次。
  expect(dialog().textContent).not.toContain("再写一次");
  await encrypt();
  await screen.findByText(/加密好了/);
  expect(items("改成只有你能读的文件")).toEqual(["~/.one/RULES.md"]);
  expect(items("别的账户还能读的文件")).toEqual([
    "~/.two/RULES.md 确认以后它变了，所以没有动",
    "~/.six/RULES.md 没有成功",
    `~/.ten/RULES.md ${TWICE}`,
  ]);
});

it("只有这台电脑上的原文没清掉时，也说文件的权限怎么样了", async () => {
  sealing();
  fake.answers["library.encrypt"] = () =>
    no("external_change", {
      published: true,
      tightened: ["/Users/paper/.one/RULES.md"],
      not_tightened: [{ path: "/Users/paper/.two/RULES.md", reason: "denied" }],
    });
  await ask();
  await encrypt();
  await screen.findByText("这些文件改成只有你的账户能读了：");
  expect(items("改成只有你能读的文件")).toEqual(["~/.one/RULES.md"]);
  expect(items("别的账户还能读的文件")).toEqual([
    "~/.two/RULES.md 没有权限改它",
  ]);
});

it("有文件要换的，先说是哪些、要等你决定；以前就在等的不算在这次里", async () => {
  sealing({ targets: [file("codex")] });
  answer({
    apply: { held: [held("codex", true), held("claude-work", false)] },
  });
  await ask();
  await ready("加密");
  expect(dialog().textContent).toContain(
    "1 份配置的文件要换成只有你能读的，会先等你决定",
  );
  expect(items("会改的 agent 文件")[0]).toContain("~/.codex/skills/fold");
  expect(dialog().textContent).not.toContain("内容不变");
  await encrypt();
  const waits = await screen.findByText(/的文件要换，先等你决定/);
  expect(waits.textContent).toContain("Codex");
  expect(waits.textContent).not.toContain("Claude Code");
});

it("加密成了、写进 agent 没成：两件事分开说，没清掉的原文照原话说", async () => {
  sealing();
  const notice = "库工作目录里的原文这次没清掉（写不进去）";
  answer({ notice, apply: { error: { code: "io_error", message: "raw" } } });
  await ask();
  await encrypt();
  await screen.findByText("「规矩」加密好了，推到仓库了");
  expect(page()).toContain("写进 agent 那一步没做完，下次同步会再试");
  expect(page()).toContain("raw (io_error)");
  expect(page()).toContain(notice);
});

it("没有配置在读就说没有；算不出的不说成没有", async () => {
  sealing({ readers: [] });
  await ask();
  await ready("加密");
  expect(dialog().textContent).toContain("这台电脑上没有配置在读它");
  cleanup();
  sealing({
    readers: [],
    unresolved: [
      { target: "codex", title: null, code: "blocked", message: "" },
    ],
  });
  await ask();
  await ready("加密");
  expect(items("现在算不出的配置")[0]).toContain("Codex");
  expect(dialog().textContent).not.toContain("没有配置在读它");
});

it("还没算好就点不了；算不出来能再算一次", async () => {
  fake.answers["library.preview"] = () => no("probe_failed");
  await ask();
  await within(dialog()).findByText(/没有回答自己的版本/);
  expect(button("加密").disabled).toBe(true);
  sealing();
  await click(button("再算一次"));
  await ready("加密");
});

it.each([
  ["no_recipients", "还不在名单里", "#/settings/computers"],
  ["not_recipient", "还不在名单里", "#/settings/computers"],
  ["recipient_confirmation", "还没在这里核对过", "#/sync"],
])("这台电脑还不能加密（%s）：说为什么，带你去办", async (reason, why, at) => {
  fake.answers["library.preview"] = () => no("blocked", { reason });
  await ask();
  await waitFor(() => expect(dialog().textContent).toContain(why));
  expect(screen.queryByRole("button", { name: "加密" })).toBeNull();
  await click(button("去看看"));
  await waitFor(() => expect(location.hash).toBe(at));
});

it("这个版本不能加密：说一句，没有按钮，也不去算", async () => {
  fake.without.add("library.encrypt");
  await ask();
  expect(dialog().textContent).toContain("这个版本还不能加密");
  expect(screen.queryByRole("button", { name: "加密" })).toBeNull();
  expect(fake.calls("library.preview")).toEqual([]);
});
