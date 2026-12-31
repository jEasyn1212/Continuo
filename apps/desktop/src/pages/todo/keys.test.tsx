// 「待处理」里允许连接用密钥：哪几条、交给谁、写到哪、谁还读得到。从旧「设备与密钥」的用例搬来。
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
  open,
  page,
  REPORT,
  settle,
  type,
  world,
} from "../scripted.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
beforeEach(() => begin(invoke));
afterEach(cleanup);

const KEYS = {
  ...{ published: ["github-token"], local_only: [], drafts: [] },
  ...{ paused: false, uses: [], again: [], alone: [], first: [] },
};
const row = (entry: string, more: object = {}) => ({
  ...{ target: "codex", with: [], entry, ids: ["github-token"] },
  ...{ to: null, before: false, beside: [], only_read: [], writes: [] },
  ...{ message: "这台电脑上没有放行它的记录", ...more },
});
const program = (command: string, more: object = {}) => ({
  ...{ command, args: [], warnings: [], candidates: [], selected: null },
  ...{ needs_choice: false, fixed: false, error: null, ...more },
});
const box = (name: string | RegExp) =>
  screen.getByRole<HTMLInputElement>("checkbox", {
    name: typeof name === "string" ? new RegExp(`^${name}`) : name,
  });
const tick = async (name: string | RegExp) => {
  await act(async () => void fireEvent.click(box(name)));
};
const pick = async (name: string) => {
  await act(
    async () => void fireEvent.click(screen.getByRole("radio", { name })),
  );
};
const ticked = () =>
  screen.getAllByRole<HTMLInputElement>("checkbox").map((one) => one.checked);
const button = (name: string | RegExp) =>
  screen.queryByRole("button", { name });
/** 要单独允许的那一条。 */
const alone = (entry: string) =>
  within(
    screen
      .getByRole("heading", { level: 2, name: new RegExp(`^${entry}`) })
      .closest("section")!,
  );

it("失效的一次重新允许，没成的各说为什么；要单独看的一把一把允许", async () => {
  const again = (entry: string, more: object = {}) =>
    row(entry, {
      ...{ with: ["codex/work"], because: ["device_list"], new_value: false },
      ...{ message: "设备名单变了", ...more },
    });
  const list = {
    ...KEYS,
    again: [
      again("press"),
      again("mirror", { new_value: null }),
      again("kite"),
    ],
    alone: [
      again("post", {
        ids: ["one", "two"],
        message: "它的命令变了，要单独核对",
      }),
    ],
  };
  world.answers["secret.list"] = list;
  world.answers["secret.grant_again"] = new Ask({
    results: [
      { ...list.again[0], targets: ["codex", "codex/work"], status: "已放行" },
      {
        ...{ ...list.again[1], targets: ["codex"], status: "待配置" },
        message: "这个文件上了锁",
      },
    ],
  });
  world.answers["secret.grant"] = new Ask({ targets: ["codex"] });
  await open("todo/keys");
  expect(page()).toContain("设备名单变了");
  // 说不出值换没换过的，照实说，不说成没换。
  expect(page().split("换没换新值还没比过")).toHaveLength(2);
  expect(ticked()).toEqual([true, true, true, true]);
  await tick("kite");
  const all = box(/^全选/);
  expect([all.checked, all.indeterminate]).toEqual([false, true]);
  await click("重新允许这 2 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")).toHaveLength(1);
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: ["press", "mirror"].map((entry) => ({ target: "codex", entry })),
  });
  expect(page()).toContain("已把 1 条连接的密钥写进配置文件");
  expect(page()).toMatch(/的 mirror：这个文件上了锁/);
  expect(page()).toContain("它的命令变了，要单独核对");
  await click("允许用 two");
  await click("去确认");
  expect(confirmed("secret.grant")[0].params).toEqual({
    ...{ id: "two", target: "codex", entry: "post" },
  });
  expect(page()).not.toContain("这个文件上了锁");
});

const LINKED =
  "Codex（Continuo 也在写它；它读的 /Users/ann/.codex/config.toml 经链接指到这里）";
it("第一次允许：以前允许过又没变的先勾上，每条说清密钥到哪；看过以后变了的要重新勾", async () => {
  const config = "/Users/ann/.codex/config.toml";
  const one = (entry: string, more: object = {}) =>
    row(entry, {
      ...{ with: ["codex/work"], to: `https://${entry}.invalid/mcp` },
      ...{ beside: [LINKED], only_read: ["codex/work"] },
      writes: [`放在请求头 Authorization；密钥写进 ${config}`],
      ...more,
    });
  const first = [
    one("press"),
    one("mirror", { before: true, message: "以前放行过，退回接管时拿掉了" }),
    one("kite"),
  ];
  const list = { ...KEYS, first };
  world.answers["secret.list"] = list;
  world.answers["secret.grant_again"] = new Ask({
    results: first.map((r) => ({ ...r, targets: ["codex"], status: "已放行" })),
  });
  await open("todo/keys");
  // 全选、press、mirror、kite。
  expect(ticked()).toEqual([false, false, true, false]);
  const press = box("press").closest("li")!;
  for (const words of [
    "github-token",
    "https://press.invalid/mcp",
    "放在请求头 Authorization；密钥写进 ~/.codex/config.toml",
    "没用这条连接，也看得到文件里的密钥",
    LINKED.replace("/Users/ann/", "~/"),
  ])
    expect(press.textContent).toContain(words);
  expect(page()).toContain("以前放行过，退回接管时拿掉了");
  await tick(/^全选/);
  expect(ticked()).toEqual([true, true, true, true]);
  await tick("kite");
  expect(button("允许这 2 条")).not.toBeNull();

  // 有一条换了去处：勾它的人没看过这个。
  const moved = one("press", { to: "https://other.invalid/mcp" });
  world.answers["secret.list"] = { ...list, first: [moved, ...first.slice(1)] };
  await act(
    async () => void fireEvent.keyDown(window, { key: "r", metaKey: true }),
  );
  await settle();
  expect(page()).toContain("https://other.invalid/mcp");
  expect(ticked()).toEqual([false, false, true, false]);
  await tick("press");
  await click("允许这 2 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: ["press", "mirror"].map((entry) => ({ target: "codex", entry })),
  });
  expect(page()).toContain("已把 3 条连接的密钥写进配置文件");
});

const place = (entry: string, program_path?: string) => ({
  ...{ target: "codex", entry, ...(program_path && { program_path }) },
});
it("会启动程序的：先定好交给哪个，同一个命令只选一次，选了哪个就交上去哪个", async () => {
  const [brew, local] = ["/opt/homebrew/bin/npx", "/usr/local/bin/npx"];
  const LATER =
    "第 2 个参数 @paper/press：这段代码不归 Continuo 管，它以后变了不会再问你";
  const npx = program("npx", {
    ...{ args: ["-y", "@paper/press"], needs_choice: true },
    ...{ warnings: ["npx 会下载并运行代码", LATER], candidates: [brew, local] },
  });
  world.answers["secret.list"] = {
    ...KEYS,
    uses: [
      {
        ...{ id: "github-token", entry: "mirror", target: "codex" },
        ...{ status: "pending", with: [], program: npx },
      },
    ],
    first: [
      row("kite", { to: "https://kite.invalid/mcp" }),
      row("press", { program: npx }),
      row("mirror", {
        program: { ...npx, args: ["-y", "@paper/mirror"], warnings: [] },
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
  world.answers["secret.grant_again"] = new Ask({ results: [] });
  world.answers["secret.grant"] = new Ask({ targets: ["codex"] });
  await open("todo/keys");
  // 交给程序的每个参数，和以后没人再看的，都在。
  for (const words of ['"-y"', "@paper/press", "npx 会下载并运行代码", LATER])
    expect(page()).toContain(words);
  expect(["kite", "press", "scan", "lamp"].map((n) => box(n).disabled)).toEqual(
    [false, true, true, false],
  );
  expect(box("lamp").closest("li")!.textContent).toContain("/x/uvx");
  await tick(/^全选能允许的 2 条/);
  expect(button("允许这 2 条")).not.toBeNull();

  await pick(local);
  expect(page()).toContain("press、mirror 一起用这个程序");
  expect(["press", "mirror"].map((n) => box(n).disabled)).toEqual([
    false,
    false,
  ]);
  expect(box("press").checked).toBe(false);
  await tick("press");
  await type("paper-scan 的完整路径", "bin/scan");
  expect(page()).toContain("要写完整路径，以 / 开头");
  expect(box("scan").disabled).toBe(true);
  await type("paper-scan 的完整路径", "/opt/paper/scan");
  await tick("scan");
  await click("允许这 4 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: [
      place("kite"),
      place("press", local),
      place("scan", "/opt/paper/scan"),
      place("lamp", "/x/uvx"),
    ],
  });

  // 一条一条来的：连接自己写死的路径不用交，选出来的才交。
  await click("允许用 github-token", alone("post"));
  await click("去确认");
  await click("fold 换成别的程序");
  await act(async () => {
    fireEvent.change(screen.getByLabelText("fold 的密钥交给哪个 deno"), {
      target: { value: "/a/deno" },
    });
  });
  await click("允许用 github-token", alone("fold"));
  await click("去确认");
  expect(confirmed("secret.grant").map((c) => c.params)).toEqual(
    [place("post"), place("fold", "/a/deno")].map((params) => ({
      ...{ id: "github-token", ...params },
    })),
  );
  expect(page()).not.toContain("programs.toml");
});

it("选错的程序随时能换：换的时候先不算勾着，还说清连带哪几条", async () => {
  const WRONG = "/opt/wrong/npx";
  const wrong = (more: object = {}) =>
    program("npx", { candidates: [WRONG], selected: WRONG, ...more });
  const use = (entry: string, status: string, more: object = {}) => ({
    ...{ id: "github-token", entry, target: "codex", status },
    ...{ with: ["codex/work"], program: wrong(), ...more },
  });
  world.answers["secret.list"] = {
    ...KEYS,
    uses: [
      use("press", "pending"),
      use("kite", "granted"),
      use("mirror", "granted"),
      // 另一个命令、自己写死路径的、读另一个文件的：都不跟着换。
      use("lamp", "granted", { program: program("uvx") }),
      use("post", "granted", { program: wrong({ fixed: true }) }),
      use("scan", "granted", { target: "claude-work", with: [] }),
    ],
    first: [
      row("press", { with: ["codex/work"], before: true, program: wrong() }),
    ],
  };
  await open("todo/keys");
  const press = () => box("press");
  expect(press().checked).toBe(true);
  await click("为 press 换程序");
  expect(page()).toContain("press、kite、mirror 一起用这个程序");
  expect(page()).toContain("原来的允许会失效，要重新允许");
  await click("不换了");
  expect(screen.queryByRole("heading", { name: "npx 用哪个" })).toBeNull();
  await click("为 press 换程序");
  await pick("都不是，自己填路径");
  expect([press().checked, press().disabled]).toEqual([false, true]);
  await type("npx 的完整路径", "/opt/right/npx");
  await tick("press");
  expect(press().checked).toBe(true);
  // 又换了一个：勾它的人没看过这个。
  await type("npx 的完整路径", "/opt/other/npx");
  expect(press().checked).toBe(false);
  await click("不换了");
  expect(press().checked).toBe(false);
});

it("程序用不了的，换一个就能允许；问题在参数上的只说，不给换", async () => {
  const why = "无法读取所选程序来核对内容，请检查文件或另选程序";
  const broken = (command: string, more: object = {}) =>
    program(command, {
      ...{ needs_choice: true, error: why, error_in: "program", ...more },
    });
  world.answers["secret.list"] = {
    ...KEYS,
    first: [
      row("press", {
        before: true,
        program: broken("npx", { candidates: ["/a/npx"] }),
      }),
    ],
    again: [row("kite", { new_value: false, program: broken("uvx") })],
    alone: [
      row("mirror", { program: broken("deno") }),
      row("lamp", { program: broken("bun", { error_in: "arguments" }) }),
      // 旧一点的服务没说是哪里的问题。
      row("old", { program: broken("ruby", { error_in: undefined }) }),
    ],
  };
  world.answers["secret.grant_again"] = new Ask({ results: [] });
  world.answers["secret.grant"] = new Ask({ targets: ["codex"] });
  await open("todo/keys");
  const change = async (
    entry: string,
    command: string,
    where: Pick<typeof screen, "queryByText">,
  ) => {
    expect(where.queryByText(new RegExp(why))).not.toBeNull();
    await type(`${entry} 要用的 ${command} 的完整路径`, `/b/${entry}`);
    // 那句说的是原来的那个。
    expect(where.queryByText(new RegExp(why))).toBeNull();
  };
  const li = (entry: string) => within(box(entry).closest("li")!);
  expect([box("press").disabled, box("press").checked]).toEqual([true, false]);
  await act(async () => {
    fireEvent.change(screen.getByLabelText("press 的密钥交给哪个 npx"), {
      target: { value: "own" },
    });
  });
  await change("press", "npx", li("press"));
  await tick("press");
  await change("kite", "uvx", li("kite"));
  await tick("kite");
  await click("允许这 2 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: [place("kite", "/b/kite"), place("press", "/b/press")],
  });
  await change("mirror", "deno", alone("mirror"));
  await click("允许用 github-token", alone("mirror"));
  await click("去确认");
  expect(confirmed("secret.grant")[0].params).toEqual({
    ...{ id: "github-token", ...place("mirror", "/b/mirror") },
  });
  for (const entry of ["lamp", "old"]) {
    expect(alone(entry).queryByText(new RegExp(why))).not.toBeNull();
    expect(alone(entry).queryByRole("button", { name: /换成/ })).toBeNull();
    expect(
      alone(entry).queryByRole<HTMLButtonElement>("button", { name: /^允许/ })
        ?.disabled ?? true,
    ).toBe(true);
  }
});

it("没允许成的，填过的路径还留着", async () => {
  const one = row("press", {
    program: program("npx", {
      ...{ candidates: ["/a/npx", "/b/npx"], selected: "/a/npx" },
    }),
  });
  world.answers["secret.list"] = { ...KEYS, first: [one] };
  world.answers["secret.grant_again"] = new Ask({
    results: [{ ...one, status: "待配置", message: "没有写" }],
  });
  await open("todo/keys");
  await click("为 press 换程序");
  expect(
    screen.getAllByRole("radio").map((r) => r.closest("label")!.textContent),
  ).toEqual(["/a/npx", "/b/npx", "都不是，自己填路径"]);
  await pick("/b/npx");
  await tick("press");
  expect(button("允许这 1 条")).not.toBeNull();
  await pick("都不是，自己填路径");
  expect(button("允许这 1 条")).toBeNull();
  await type("npx 的完整路径", "/c/npx");
  await tick("press");
  await click("允许这 1 条");
  await click("去确认");
  expect(confirmed("secret.grant_again")[0].params).toEqual({
    items: [place("press", "/c/npx")],
  });
  expect(page()).toContain("没有写");
  expect(screen.getByLabelText<HTMLInputElement>("npx 的完整路径").value).toBe(
    "/c/npx",
  );
});

const WAITS = {
  ...{ id: "github-token", target: "codex", entry: "press" },
  ...{ status: "pending", with: [] },
};
it("还有改动没同步时，先同步再允许", async () => {
  const list = { ...KEYS, first: [row("press")], uses: [WAITS] };
  world.answers["secret.list"] = { ...list, sync_first: true };
  world.answers["sync.run"] = REPORT;
  await open("todo/keys");
  expect(page()).toContain("有改动还没同步，现在说不准哪些连接能用密钥");
  expect(screen.queryByRole("checkbox")).toBeNull();
  world.answers["secret.list"] = { ...list, sync_first: false };
  await click("先同步");
  expect(made("sync.run")).toHaveLength(1);
  expect(button("先同步")).toBeNull();
  expect(box("press")).not.toBeNull();
});

it.each([
  [
    "`items` 里有一个连接跑的是知识库文件夹里的代码，新代码在等你决定：在「待处理」里接受或者不要（sync.held、sync.decide）",
    "新代码在等你决定",
  ],
  [
    "你不要或者撤回过知识库文件夹里的新代码：到同步记录里点「重新决定」（sync.held 的 `declined`、sync.unpin）",
    "点「重新决定」",
  ],
])("库停在旧的一版时说为什么不能允许，不叫人去同步", async (next, words) => {
  world.answers["secret.list"] = {
    ...{ ...KEYS, first: [row("press")], uses: [WAITS] },
    held_back: { items: ["codex:mcp:crane"], next },
  };
  await open("todo/keys");
  expect(page()).toContain(words);
  expect(page()).not.toMatch(/sync\.|declined/);
  expect(button(/同步一次|先同步/)).toBeNull();
  expect(screen.queryByRole("checkbox")).toBeNull();
});

it("外面有链接挡着的，处理好了从这里再同步", async () => {
  const link = {
    path: "/Users/ann/.agents/tool",
    reason: "它经过一个你自己建的链接",
    next: "把这个链接换成普通文件夹",
  };
  const list = { ...KEYS, first: [row("press")], uses: [WAITS] };
  const next = "`links` 里的链接还指着知识库文件夹";
  world.answers["secret.list"] = {
    ...{ ...list, held_back: { items: [], next, links: [link] } },
  };
  world.answers["sync.run"] = REPORT;
  await open("todo/keys");
  expect(page()).toContain(link.next);
  world.answers["secret.list"] = list;
  await click("处理好了，再同步一次");
  expect(made("sync.run")).toHaveLength(1);
  expect(page()).not.toContain(link.next);
});
