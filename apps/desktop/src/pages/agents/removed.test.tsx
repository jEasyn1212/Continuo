// 「旧文件夹和移除记录」：搬走以后、不再用以后留下的东西。能移除的在待处理里办（todo/files.test.tsx），
// 这里管看不到的、手改过的、要自己收回的，和以前移除过、想退回来的。
import {
  act,
  cleanup,
  fireEvent,
  screen,
  within,
} from "@testing-library/react";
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
  world,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const HOME = "/Users/paper";
const place = (path: string, status: string, more: object = {}) => ({
  region: { target: "hermes", path: `${HOME}/${path}`, locator: null },
  status,
  candidates: [{ id: "rules", kind: "note" }],
  other_targets: [],
  actions: [],
  ...more,
});
const behind = (more: object = {}) => ({
  ...{ target: "hermes", agent: "hermes", home: `${HOME}/.hermes` },
  ...{ state: "left", waiting: [], removable: false, regions: [] },
  ...{ kept_packages: [], manual_steps: [] },
  ...more,
});
const left = (...rows: object[]) => (world.fake.machine.left = rows);
const at = "agents/removed";
const row = (name: string) =>
  screen.findByRole("region", { name: `${name} 留下的内容` });
const answer = async (name: "去确认" | "取消") =>
  click(name, within(await screen.findByRole("dialog")));
const pick = async (name: RegExp) => {
  await act(async () => fireEvent.click(screen.getByRole("radio", { name })));
  await settle();
};

beforeEach(() => begin(invoke));
afterEach(cleanup);

it("记录坏了、这台电脑也不再用的那一份，确认以后只去掉记录，文件原样留着", async () => {
  world.fake.machine.unavailable = [
    {
      target: "old-agent",
      error: { code: "blocked", message: "x", details: { abandon: true } },
    },
  ];
  world.answers["local.plan"] = ({ action }: { action?: string }) => ({
    ...{ binding: action === "abandon" ? "out" : "c0", tier: "confirm" },
    ...{ effects: [], degradations: [], files: [] },
    budget: { resident_chars: 0, index_chars: 0, estimated_tokens: 0 },
    manual_steps: ["原样保留文件，可能还有允许过的密钥"],
  });
  world.answers["local.apply"] = new Ask({
    receipt: "a",
    writes: 0,
    files: [],
  });
  await open("agents");
  fireEvent.click(screen.getByRole("link", { name: "旧文件夹和移除记录" }));
  await settle();
  expect(page()).toContain("原样保留文件");
  await click("放弃损坏记录");
  await answer("取消");
  expect(confirmed("local.apply")).toHaveLength(0);
  await click("放弃损坏记录");
  await answer("去确认");
  await screen.findByText(/已放弃 old-agent/);
  expect(confirmed("local.apply")[0].params).toEqual({
    ...{ target: "old-agent", action: "abandon", plan: "out" },
  });
});

it("移除过的列在这里，先看再确认就能退回；还在用的、写进去的、一轮同步的不列", async () => {
  const receipt = (id: string, targets: string[], change: string) => ({
    ...{ id, targets, kind: "apply", latest: false, at: 1_790_000_000 },
    files: [{ path: `${HOME}/.hermes/${id}.md`, change }],
  });
  let removed = [
    receipt("gone", ["hermes"], "remove"),
    receipt("here", ["claude-work"], "remove"),
    receipt("early", ["hermes"], "create"),
    { ...receipt("round", ["hermes"], "remove"), kind: "round" },
  ];
  world.answers["local.receipts"] = ({ target }: { target?: string }) => ({
    receipts: target ? [] : removed,
  });
  world.answers["local.rollback_preview"] = {
    ...{ receipt: "gone", binding: "back", effects: [] },
    files: [
      {
        path: `${HOME}/.hermes/gone.md`,
        diff: "@@ -0,0 +1 @@\n+kept text",
        change: "create",
      },
    ],
  };
  const after: unknown = new No("external_change");
  world.answers["local.rollback"] = (_: object, command: string) =>
    command === "api_confirm" ? after : new Ask();
  await open(at);
  const list = await screen.findByRole("region", { name: "最近移除的" });
  expect(within(list).getAllByRole("listitem")).toHaveLength(1);
  expect(list.textContent).toContain("移除了 hermes 留下的内容");
  await click("预览退回", within(list));
  const preview = screen.getByRole("region", { name: "退回预览" });
  expect(preview.textContent).toContain("+kept text");
  await click("退回这次移除", within(list));
  await answer("取消");
  expect(confirmed("local.rollback")).toHaveLength(0);

  await click("退回这次移除", within(list));
  await answer("去确认");
  screen.getByRole("alert");
  expect(page()).not.toContain("已退回，");

  world.answers["local.rollback"] = (_: object, command: string) => {
    if (command !== "api_confirm") return new Ask();
    removed = [];
    left(behind({ removable: true }));
    return { receipt: "r", writes: 1, files: [] };
  };
  await click("退回这次移除", within(list));
  await answer("去确认");
  expect(page()).toContain("已退回，写回了 1 个文件");
  expect(confirmed("local.rollback").at(-1)!.params).toEqual({
    ...{ receipt: "gone", plan: "back" },
  });
  await row("hermes");
  expect(screen.queryByRole("region", { name: "最近移除的" })).toBeNull();
});

it("文件里还留着密钥的，说在哪一行、去哪收回，不说命令", async () => {
  left(
    behind({
      removable: true,
      manual_steps: [
        "连接「press」写在 ~/.hermes/config.yaml，第 7 行还有放行过的密钥。可以直接收回放行（命令行是 secret.revoke，target 填 hermes，entry 填 press）；想连这一条一起拿掉，就对落点 hermes 再写入一次（命令行是 local.apply）",
      ],
    }),
  );
  await open(at);
  const one = await row("hermes");
  expect(one.textContent).toContain("第 7 行还有");
  expect(one.textContent).not.toMatch(/secret\.revoke|local\.apply/);
  await click(/^去/, within(one));
  expect(location.hash).toBe("#/settings/secrets");
});

it("手改过的，移除还是自己留着由人选；说不准还在不在的先不动", async () => {
  left(
    behind({
      regions: [
        place(".hermes/a.md", "edited", {
          actions: ["restore", "unmanage"],
          other_targets: ["codex"],
        }),
        place(".hermes/b.md", "blocked"),
      ],
      kept_packages: [
        {
          path: `${HOME}/.hermes/skills/one`,
          files: [{ path: `${HOME}/.hermes/a.md`, reason: "edited" }],
        },
      ],
      manual_steps: [
        `${HOME}/.hermes/a.md 被手改过`,
        "处理好以后再写入一次（命令行是 local.apply）",
      ],
    }),
  );
  world.answers["local.reclaim_preview"] = ({
    action,
  }: {
    action: string;
  }) => ({
    ...{ edit: { diff: "@@ -0,0 +1 @@\n+mine" }, binding: `for-${action}` },
    ...{ effects: [], other_targets: [], native: [], source: [] },
  });
  world.answers["local.reclaim"] = ({ action }: { action: string }) => ({
    ...{ action, commit: null, receipt: "r", apply: null },
  });
  await open(at);
  const one = await row("hermes");
  expect(one.textContent).toContain("+mine");
  expect(one.textContent).toMatch(/不知道还在不在，先不动~\/\.hermes\/b\.md/);
  // 同一件事不说两遍，别人那里还有没有也不关这里的事。
  expect(one.textContent).not.toMatch(/还要你自己做|整个文件夹都会留下|也在用/);
  expect(within(one).queryByRole("button", { name: /移除/ })).toBeNull();
  await pick(/不再管理这一处/);
  await pick(/从本机移除/);
  await click("从本机移除", within(one));
  await screen.findByText("已从本机移除，原来的内容有备份");
  expect(made("local.reclaim")[0].params).toEqual({
    target: "hermes",
    path: `${HOME}/.hermes/a.md`,
    ...{ action: "restore", plan: "for-restore" },
  });
});

it("现在看不到的只能不再管理，一个文件夹连里面的一起，文件和链接都不动", async () => {
  const [folder, config] = [".hermes/skills/fold", ".hermes/config.yaml"];
  const unmanage = { actions: ["unmanage"] };
  const key = place(config, "blocked", unmanage);
  const link = `${HOME}/${folder} 现在是一个链接，指到别的地方。记录先留着；确定不要了，就对落点 hermes 的 ${HOME}/${folder} 选「不再管理这一处」（命令行是 local.reclaim，path 写这个路径，action 写 unmanage），文件和链接都不动`;
  left(
    behind({
      // agent 自己认不出来的时候也一样能办。
      error: { code: "blocked", message: "words" },
      regions: [
        place(`${folder}/SKILL.md`, "blocked", unmanage),
        place(folder, "blocked", unmanage),
        place(".hermes/skills/folded", "blocked"),
        { ...key, region: { ...key.region, locator: "/mcp_servers/press" } },
      ],
      manual_steps: [link],
    }),
  );
  world.answers["local.reclaim_preview"] = {
    ...{ edit: { diff: null }, binding: "let-go" },
    effects: [
      {
        kind: "layout_change",
        path: `${HOME}/${folder}`,
        detail: "Continuo 以后不写这一处",
      },
    ],
    ...{ other_targets: [], native: [], source: [] },
  };
  world.answers["local.reclaim"] = ({ action }: { action: string }) => ({
    ...{ action, commit: null, receipt: "r" },
  });
  await open(at);
  const one = await row("hermes");
  const list = within(one).getByRole("list", { name: "现在看不到的" });
  expect([...list.children].map((li) => li.textContent)).toEqual([
    "~/.hermes/skills/fold连同里面的 1 处这里现在是一个链接，指到别的地方。把原来的文件夹放回来就能继续清理；不要了就点「不再管理这一处」。不再管理这一处",
    "~/.hermes/skills/folded",
    "/mcp_servers/press · ~/.hermes/config.yaml不再管理这一处",
  ]);
  // 原因和按钮在同一行说一次，不带给终端看的话。
  expect(one.textContent).not.toMatch(
    /还要你自己做|命令行|local\.|unmanage|手改过|本机改了什么|已移除|删除/,
  );
  expect(made("local.reclaim_preview")).toHaveLength(0);

  const first = within(list.children[0] as HTMLElement);
  await click("不再管理这一处", first);
  first.getByText(/Continuo 以后不写这一处/);
  first.getByRole("button", { name: "收起" });
  await click("不再管理这一处", first);
  expect(page()).toContain("这一处以后不归 Continuo 管");
  expect(made("local.reclaim")[0].params).toEqual({
    target: "hermes",
    path: `${HOME}/${folder}`,
    ...{ action: "unmanage", plan: "let-go" },
  });
});

it("撤销过的移除不算等着，去同步记录里能重新跟着更新", async () => {
  world.fake.sync.held = ["claude-work:always:rules"];
  left(behind({ state: "waiting", waiting: ["hermes:always:rules"] }));
  await open(at);
  const one = await row("hermes");
  expect(one.textContent).toContain("你撤销过这次移除");
  await click(/^去/, within(one));
  expect(location.hash).toBe("#/sync");
});

it("只差 agent 版本的移除，说现在是哪一版、怎么办，不叫人决定", async () => {
  world.fake.sync.held = ["hermes:always:rules"];
  const stopped = {
    ...{ agent: "hermes", reason: "version_unsupported" },
    what: "这台电脑上的 Hermes 是 9.9.9，Continuo 支持的是 >=0.22.5, <1.0",
    next: "把 Hermes 或 Continuo 更新到对得上的版本。",
  };
  left(behind({ state: "waiting", waiting: ["hermes:always:rules"], stopped }));
  await open(at);
  const one = await row("hermes");
  expect(one.textContent).toContain("9.9.9");
  expect(one.textContent).toContain("现在还不能移除");
  expect(one.textContent).toContain("一共 1 项要移除，现在不用你决定");
  expect(within(one).queryByRole("button")).toBeNull();
});

it("等决定的带去决定；还在用的跟着下一次写入走；这里从不放移除按钮", async () => {
  const waiting = ["hermes:always:rules", "hermes:skill:fold"];
  world.fake.sync.held = waiting;
  left(
    behind({ state: "waiting", waiting }),
    behind({
      ...{ target: "claude-work", agent: "claude-code", removable: true },
      home: `${HOME}/old`,
    }),
    behind({
      ...{ target: "gone", agent: "codex", home: `${HOME}/.codex` },
      error: { code: "blocked", message: "words" },
      regions: [place(".codex/AGENTS.md", "blocked")],
    }),
  );
  await open(at);
  const first = await row("hermes");
  expect(first.textContent).toContain("一共 2 项");
  expect((await row("claude-work")).textContent).toContain("~/old");
  within(await row("gone")).getByRole("alert");
  expect(screen.queryByRole("button", { name: "移除这些内容" })).toBeNull();
  expect(made("local.plan")).toHaveLength(0);
  await click(/^去/, within(first));
  expect(location.hash).toMatch(/^#\/todo/);
});
