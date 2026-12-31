// 一条连接允许和收回密钥：每种状态怎么说、给哪个按钮。从旧「设备与密钥」的用例搬来。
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
  HELD,
  lists,
  No,
  open,
  page,
  status as syncStatus,
  world,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);

const use = (status: string, more: object = {}) => ({
  ...{ id: "github-token", target: "codex", entry: "press", status },
  ...{ with: [], ...more },
});
const keys = (...uses: object[]) => {
  world.fake.entries = [
    { kind: "mcp", id: "press", title: "press", content: "" },
  ];
  world.answers["secret.list"] = {
    ...{ published: ["github-token"], local_only: [], drafts: [] },
    ...{ paused: false, again: [], alone: [], first: [], uses },
  };
};
const CONFIG = "/Users/ann/.codex/config.toml";
const LINKED = `Codex（Continuo 也在写它；它读的 ${CONFIG} 经链接指到这里）`;
const allow = () => screen.queryByRole("button", { name: /^允许/ });

it.each<[string, object, string, boolean]>([
  // 以前允许过、现在不算数的：文件里还有，能重新允许。
  [
    "lapsed",
    {
      manual_steps: [
        "连接「press」写在 /tmp/config.toml，以前的放行已经不算数，但密钥还在里面",
      ],
    },
    "但密钥还在里面",
    true,
  ],
  ["pending", {}, "在本机确认时核对去向", true],
  // 有东西挡着的，先说怎么办，不给一个点了会失败的按钮。
  [
    "pending",
    { why: `${CONFIG} 在别处还有一个硬链接，只改这里，那边会停在旧内容` },
    "~/.codex/config.toml 在别处还有一个硬链接",
    false,
  ],
  ["granted", {}, "", false],
  ["recorded", {}, "还没写进文件，写进或交接时一起写", false],
  ["unknown", {}, "现在还说不准。连接有改动或还没推送", false],
])("%s（%o）说清楚是哪种，能允许才给允许", async (status, more, says, can) => {
  keys(use(status, more));
  await open("connections/press/allow");
  expect(page()).toContain(says);
  expect(!!allow() && !(allow() as HTMLButtonElement).disabled).toBe(can);
  cleanup();
  // 还没允许过的没有可收回的，别的都能收回。
  await open("connections/press/revoke");
  expect(!!screen.queryByRole("button", { name: "收回" })).toBe(
    status !== "pending",
  );
});

it("手工改过的：说在第几行、怎么办，不带命令", async () => {
  keys(
    use("unknown", {
      manual_steps: [
        "连接「press」写在 /tmp/config.toml，被手工改过，第 7 行有这个密钥存好、还没发布的新值。还要用就先发布新值（命令行是 secret.publish），再重新放行一次（命令行是 secret.grant），不用了就收回放行（secret.revoke），只去掉密钥",
      ],
    }),
  );
  await open("connections/press/revoke");
  expect(page()).toMatch(
    /第 7 行有这个密钥存好、还没发布的新值。还要用就先发布新值，再重新(放行|允许)一次/,
  );
  expect(page()).not.toMatch(/secret\.|说不准/);
});

it("文件还有谁读得到、允许以后又多了谁，都说", async () => {
  keys(
    use("lapsed", {
      beside: [
        "Hermes（Continuo 现在不写它；它读的 /Users/ann/a 经链接指到这里）",
        LINKED,
      ],
      newcomers: [LINKED],
    }),
  );
  await open("connections/press/allow");
  expect(page()).toMatch(
    /多了一个读得到密钥的：Codex（Continuo 也在写它；它读的 ~\/\.codex\/config\.toml 经链接/,
  );
  expect(page()).toMatch(/还有 agent 也读得到这个文件：Hermes/);
});

it("几份配置读同一个文件：允许一次，写成给了哪几份", async () => {
  const all = ["codex", "codex/work"];
  keys(
    ...all.map((target) =>
      use("pending", { target, with: all.filter((t) => t !== target) }),
    ),
  );
  world.answers["secret.grant"] = new Ask({ targets: all });
  await open("connections/press/allow");
  expect(page()).toContain("共用这个文件");
  expect(screen.getAllByRole("button", { name: /^允许/ })).toHaveLength(1);
  await click("允许用密钥");
  await click("去确认");
  expect(confirmed("secret.grant")).toHaveLength(1);
  expect(confirmed("secret.grant")[0].params).toEqual({
    ...{ id: "github-token", target: "codex", entry: "press" },
  });
  expect(page()).toMatch(/已写进 Codex.*、Codex.*工作 的配置文件/);
});

it("这条连接自己还有改动在等决定，先去决定", async () => {
  keys(use("pending"));
  const item = "codex:mcp:press";
  world.answers["sync.status"] = syncStatus({ held: [item] });
  world.answers["sync.held"] = lists({
    held: [
      { ...HELD, item, key: { target: "codex", slot: "mcp", id: "press" } },
    ],
  });
  await open("connections/press/allow");
  screen.getByRole("link", { name: "先决定这条连接的改动，再允许用密钥" });
  expect((allow() as HTMLButtonElement).disabled).toBe(true);
});

it.each([
  ["已记下", /已记下，没改文件/],
  ["待配置", /还缺别的密钥，都允许以后才写进文件/],
])("允许以后照服务说的讲：%s", async (status, says) => {
  keys(use("pending"));
  world.answers["secret.grant"] = new Ask({ targets: ["codex"], status });
  await open("connections/press/allow");
  await click("允许用密钥");
  await click("去确认");
  expect(page()).toMatch(says);
  expect(page()).not.toMatch(/已写进 .* 的配置文件/);
});

const GONE = "文件里没有它的密钥了";
const ONLY = "只取消了允许记录，没有改配置文件";
const LEFT = "还留在文件里，没有动";
const QUIET = "以后不再提醒";
const LOOK = "没法确认文件里还有没有这个密钥，请打开看一眼";
const SWAPPED = "已经把写进去的那一处换回密钥名";
const ALL = [GONE, ONLY, LEFT, QUIET, LOOK, SWAPPED];
it.each<[object, string[]]>([
  [{ changed: true, remains: "no" }, [SWAPPED, GONE]],
  [{ changed: true, remains: "yes" }, [SWAPPED, LEFT]],
  [{ changed: true, remains: "unknown" }, [SWAPPED, LOOK]],
  [{ changed: false, remains: "no" }, [ONLY, GONE]],
  [{ changed: false, remains: "yes" }, [ONLY, LEFT, QUIET]],
  [{ changed: false, remains: "unknown" }, [ONLY, LOOK]],
  [{}, [LOOK]],
])(
  "收回以后文件改没改、还剩不剩，服务怎么说就怎么说（%o）",
  async (done, says) => {
    keys(use("granted"));
    const notice = "第 7 行按你自己的内容算，没有动";
    world.answers["secret.revoke"] = new Ask({
      ...{ targets: ["codex"], notice, ...done },
    });
    await open("connections/press/revoke");
    await click("收回");
    await click("去确认");
    expect(confirmed("secret.revoke")[0].params).toEqual({
      ...{ id: "github-token", target: "codex", entry: "press" },
    });
    expect(ALL.filter((words) => page().includes(words)).sort()).toEqual(
      [...says].sort(),
    );
    expect(page()).toContain(notice);
  },
);

it("只记下、没写过文件的，收回时说没有改文件；已经没有的说没有", async () => {
  keys(use("recorded"));
  world.answers["secret.revoke"] = new Ask({ targets: ["codex"] });
  await open("connections/press/revoke");
  await click("收回");
  await click("去确认");
  expect(page()).toContain("不再记着这次允许，没有改文件");
  world.answers["secret.revoke"] = new No("not_found", {});
  await click("收回");
  expect(page()).toContain("没有可收回的");
});

it("离开了这套配置、文件里还留着密钥的，在连接和密钥里都还看得到，能收回", async () => {
  const step =
    "连接「press」写在 /tmp/config.toml，这里已经用不到它了，放行过的密钥还在里面。接受移除就一起拿掉";
  const old = { target: "codex/old-desk", manual_steps: [step] };
  keys(
    use("unknown", old),
    // 库里连这个密钥都没有了。
    use("unknown", { ...old, id: "forgotten" }),
    use("pending", { id: "never-set", entry: "github" }),
  );
  world.answers["secret.revoke"] = new Ask({ targets: ["codex/old-desk"] });
  await open("connections/press/revoke");
  expect(page()).toContain("old-desk");
  expect(page()).toContain("还在里面");
  expect(screen.getAllByRole("button", { name: "收回" })).toHaveLength(2);
  cleanup();
  await open("settings/secrets");
  const row = document.querySelector<HTMLElement>(
    '[data-row][title$="forgotten"]',
  )!.parentElement!.parentElement!;
  // 从来没填过、也没写进去过的，不在这里充数。
  expect(page()).not.toContain("never-set");
  expect(row.textContent).toContain("库里已移除");
  await act(async () => void fireEvent.click(row.querySelector("[data-row]")!));
  expect(row.textContent).toContain("库里没有它，agent 的文件里可能还有");
  within(row).getAllByRole("link", { name: "press" });
});
