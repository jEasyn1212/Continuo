import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "../../shell/App";
import { Fake, no, ok } from "../../shell/fake.testing";
import { to } from "../../shell/route";
import type { MachineStatus } from "../../common/machine/types";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
let fake: Fake;
const open = (id = "") => {
  history.replaceState(null, "", to("todo", id));
  render(<App />);
};
const click = async (name: string | RegExp) => {
  const b = await screen.findByRole("button", { name });
  await waitFor(() => expect(b.hasAttribute("disabled")).toBe(false));
  await act(async () => {
    fireEvent.click(b);
  });
};
const choose = async (name: RegExp) => {
  const radio = await screen.findByRole("radio", { name });
  await act(async () => {
    fireEvent.click(radio);
  });
};
const approve = () => click("去确认");
const target = "claude-work";
const held = (id: string, slot = "mcp") => ({
  item: `${target}:${slot}:${id}`,
  key: { target, id, slot },
  class: "confirm",
  version: "v2",
  base: "a",
  candidate: "b",
  since: 100,
  reasons: [{ reason: "effect", kind: "mcp_connection" }],
  effects: [{ kind: "mcp_connection", detail: "连接换地址" }],
  changes: [
    {
      path: "mcp/service.toml",
      change: "modify",
      diff: "@@ -1 +1 @@\n-url=old\n+url=new",
    },
  ],
  commits: ["c"],
});
const accepted = (method: string) =>
  fake.calls(method).filter((s) => s.command === "api_confirm");
const machine = () => fake.machine as unknown as MachineStatus;
beforeEach(() => {
  fake = new Fake();
  localStorage.clear();
  invoke.mockImplementation(fake.invoke);
});
afterEach(cleanup);

it("地址换了，先对照，确认只决定这一版，数字减少并把焦点交给下一件", async () => {
  const h = held("docs");
  fake.held.held = [h];
  fake.sync.held = [h.item];
  fake.sync.external_changes = 1;
  fake.sync.external_paths = ["notes/test.md"];
  fake.confirming.add("sync.decide");
  fake.answers["sync.decide"] = () => {
    fake.held.held = [];
    fake.sync.held = [];
    return ok({ applied: [h.item] });
  };
  open(h.item);
  await screen.findByText("new");
  await click("换成新的");
  expect(accepted("sync.decide")).toHaveLength(0);
  await approve();
  await waitFor(() =>
    expect(accepted("sync.decide")[0]?.params).toEqual({
      item: h.item,
      version: "v2",
      decision: "accept",
    }),
  );
  await screen.findByLabelText("1 件");
  await waitFor(() =>
    expect(document.activeElement?.getAttribute("href")).toBe(
      to("todo", "outside"),
    ),
  );
  expect(fake.calls("secret.grant_again")).toHaveLength(0);
});
it("没有版本号时重读，换过一版就作废，不继续", async () => {
  const h = { ...held("other"), version: undefined };
  fake.held.held = [h];
  open();
  await screen.findByText("new");
  fake.held = { ...fake.held, held: [{ ...h, candidate: "changed" }] };
  await click("先放着");
  await screen.findByText(/内容在你确认之前变了/);
  expect(fake.calls("sync.decide")).toHaveLength(0);
});
it.each([
  ["own", "留它的", "revoke"],
  ["hand_edit", "先放着", "defer"],
  ["unreadable", "不要这次改动", "revoke"],
])("不能直接接受 %s，仍能先放着或不要", async (reason, button, decision) => {
  const h = { ...held("own", "skill"), reasons: [{ reason, stuck: true }] };
  fake.held.held = [h];
  fake.answers["sync.decide"] = () => ok({});
  open();
  await click(button);
  expect(fake.calls("sync.decide")[0]?.params.decision).toBe(decision);
  expect(
    screen.queryByRole("button", { name: /换成这份|换成新的/ }),
  ).toBeNull();
});
it("同一份脚本分开处理，共用的两条一起交，作废后重读", async () => {
  const rows = [held("helper", "skill"), held("wiki"), held("issue")];
  fake.held.held = rows;
  fake.held.code_changes = [
    {
      items: rows.map(({ item, version }) => ({ item, version })),
      together: [rows.slice(0, 2).map((r) => r.item)],
      skills: ["helper"],
      connections: ["wiki", "issue"],
      targets: [target],
      files: { total: 8, paths: ["helper.sh"] },
    },
  ];
  fake.answers["sync.decide"] = () =>
    no("invalid_params", { missing: [rows[0].item] });
  open();
  await click("分开处理");
  const boxes = screen.getAllByRole("checkbox");
  expect(boxes).toHaveLength(3);
  fireEvent.click(boxes[1]);
  await click("换成新的");
  await screen.findByText(/内容在你确认之前变了/);
  expect(fake.calls("sync.decide")[0]?.params.items).toEqual(
    rows.slice(0, 2).map(({ item, version }) => ({ item, version })),
  );
});
it("两边都改过，选全才交，带上同一批版本", async () => {
  const side = (text: string) => ({
    deleted: false,
    files: [{ path: "guide.md", text }],
  });
  const conflicts = ["notes/rules", "notes/weekly"];
  fake.sync.conflicts = conflicts;
  fake.held.conflicts = conflicts.map((entry) => ({
    entry,
    local: side("自己写的"),
    remote: side("另一台写的"),
    version: "batch",
  }));
  fake.answers["sync.resolve"] = () => ok({});
  fake.confirming.add("sync.resolve");
  open();
  const mine = await screen.findAllByRole("radio", { name: "留这台电脑的" });
  fireEvent.click(mine[0]);
  expect(
    screen
      .getByRole("button", { name: "按选好的合并" })
      .hasAttribute("disabled"),
  ).toBe(true);
  fireEvent.click(screen.getAllByRole("radio", { name: "留私有仓库的" })[1]);
  await click("按选好的合并");
  await approve();
  expect(accepted("sync.resolve")[0].params).toEqual({
    entry: conflicts[0],
    choice: "local",
    others: { [conflicts[1]]: "remote" },
    version: "batch",
  });
});
it("手改先读差异，再预览。收进库里但写文件失败也要告诉人", async () => {
  const place = machine().targets[0].regions[0];
  place.status = "edited";
  place.actions = ["reclaim", "restore", "unmanage"];
  fake.answers["local.reclaim_preview"] = (p) =>
    ok({
      edit: { diff: "-旧\n+新", truncated: true },
      ...(!!p.action && {
        binding: "plan-edit",
        source: [],
        effects: [],
        native: [],
        other_targets: ["codex"],
      }),
    });
  fake.confirming.add("local.reclaim");
  fake.answers["local.reclaim"] = () =>
    ok({
      action: "reclaim",
      receipt: null,
      commit: "x",
      apply: { error: { code: "blocked", message: "留待同步" } },
    });
  open();
  await screen.findByText(/只列出一部分/);
  await choose(/收进库里/);
  await click("收进库里");
  await approve();
  expect(accepted("local.reclaim")[0].params).toEqual({
    target,
    path: place.region.path,
    action: "reclaim",
    plan: "plan-edit",
  });
  await screen.findByText(/已收进知识库/);
});
it("命令型必须选程序，两条一次确认，半成功列出失败原因", async () => {
  const program = {
    command: "npx",
    args: ["wiki"],
    warnings: ["会下载并运行代码", "以后变了不会再问你"],
    candidates: ["/opt/bin/npx", "/usr/bin/npx"],
    selected: null,
    needs_choice: true,
    fixed: false,
    error: null,
  };
  const first = ["wiki", "book"].map((entry) => ({
    target,
    entry,
    before: false,
    message: "第一次用",
    with: [],
    ids: [entry + "-key"],
    writes: ["写到 work/settings.json"],
    program,
  }));
  fake.secrets.first = first;
  fake.secrets.uses = first.map((row) => ({
    ...row,
    id: row.ids[0],
    status: "pending",
  }));
  fake.confirming.add("secret.grant_again");
  fake.answers["secret.grant_again"] = () =>
    ok({
      results: first.map((row, i) => ({
        ...row,
        status: i ? "失败" : "已放行",
        message: i ? "文件变了" : undefined,
      })),
    });
  open();
  const select = await screen.findByRole("radio", { name: "/opt/bin/npx" });
  expect(
    (screen.getAllByRole("checkbox")[0] as HTMLInputElement).disabled,
  ).toBe(true);
  fireEvent.click(select);
  fireEvent.click(await screen.findByRole("checkbox", { name: /全选/ }));
  await click("允许这 2 条");
  await approve();
  expect(accepted("secret.grant_again")[0].params.items).toEqual(
    first.map(({ target, entry }) => ({
      target,
      entry,
      program_path: "/opt/bin/npx",
    })),
  );
  await screen.findByText(/文件变了/);
});
it("新电脑要核对码，取消不批准，批准后末件消失", async () => {
  fake.devices.recipients = { devices: [] };
  fake.devices.pending = [{ device: "studio", pairing_code: "ABCD-1234" }];
  fake.confirming.add("device.approve");
  fake.answers["device.approve"] = () => {
    fake.devices.pending = [];
    return ok({});
  };
  open();
  await screen.findByText("ABCD-1234");
  await click("码一样，同意");
  await click("取消");
  expect(accepted("device.approve")).toHaveLength(0);
  await click("码一样，同意");
  await approve();
  await screen.findByText("没有要你处理的事");
  expect(accepted("device.approve")[0].params).toEqual({ device: "studio" });
});
it("名单按代核对，离线汇总只记看过", async () => {
  fake.devices.review = {
    generation: 4,
    recovery: null,
    devices: [{ id: "studio", public_key: "pub" }],
  };
  fake.sync.summary = {
    entries: ["codex:always:rules"],
    offline: 299999,
    at: 100,
  };
  fake.answers["device.confirm_recipient"] = () => {
    fake.devices.review = null;
    return ok({});
  };
  fake.answers["sync.acknowledge"] = () => ok({});
  open("roster");
  await click("核对过了");
  await click("看过了");
  expect(fake.calls("device.confirm_recipient")[0].params).toEqual({
    generation: 4,
  });
  expect(fake.calls("sync.acknowledge")[0].params).toEqual({ kind: "summary" });
  expect(fake.calls("sync.run")).toHaveLength(0);
});
it("没写完，留着又改过的，绑定预览才恢复", async () => {
  fake.sync.interrupted = { method: "local.apply", changed: 2 };
  fake.answers["local.recover_preview"] = () =>
    ok({
      plan: "resume",
      files: [
        { path: "mine", state: "changed" },
        { path: "old", state: "written" },
      ],
    });
  fake.confirming.add("local.recover");
  fake.answers["local.recover"] = () =>
    ok({ finished: false, kept: ["mine"], restored: ["old"] });
  open();
  await click("恢复其他的，留着改过的");
  await approve();
  expect(accepted("local.recover")[0].params).toEqual({ plan: "resume" });
});
it("整批还原没做完，选过手改和副本要重新预览", async () => {
  const copies = [{ link: "link", copy: "copy", files: ["copy/a.md"] }];
  fake.machine.takeover = {
    revert_incomplete: {
      batch_id: "b",
      reason: "被改过",
      paths: ["x"],
      recorded_at: 2,
    },
    edited_copies: copies,
  };
  fake.answers["local.takeover_revert_preview"] = (p) =>
    ok({
      plan: "back",
      ready: !!p.keep && !!p.copies,
      external_conflicts: ["x"],
      restorable: ["x"],
      edited_copies: copies,
      effects: [],
      restore_paths: [],
      already_restored: [],
      kept: [],
      legacy_entries_to_restore: [],
      legacy_entries_manual: [],
    });
  fake.answers["local.takeover_revert"] = () =>
    ok({ restored_paths: [], kept_paths: ["x"], backup_preserved: "backup" });
  open("revert");
  const file = within(await screen.findByRole("region", { name: "x" }));
  expect(file.getAllByRole("radio")).toHaveLength(2);
  await choose(/保留现状/);
  await choose(/留改过的/);
  await click("接着还原");
  expect(fake.calls("local.takeover_revert")[0].params).toEqual({
    batch: "b",
    keep: ["x"],
    copies: { link: "edited" },
    plan: "back",
  });
});
it("读不到密钥清单不能当作没有事情", async () => {
  fake.answers["secret.list"] = () => no("not_found");
  open();
  await screen.findByText(/还不能确定有没有/);
  expect(screen.queryByText("没有要你处理的事")).toBeNull();
});
it("旧工具、链接、共用文件、外部改动、丢记录各自说清下一步", async () => {
  fake.machine.takeover = {
    lost: true,
    alerts: [
      { marker: "tool", path: "abc", targets: [target], stop: "请关掉自动写" },
    ],
  };
  fake.machine.held_back = {
    items: [],
    links: [{ path: "link", reason: "挡住了", next: "移走链接" }],
  };
  fake.sync.disagreeing = [
    {
      target,
      path: "guide.md",
      why: "layout",
      items: [target + ":always:rules"],
    },
  ];
  fake.sync.external_changes = 1;
  fake.sync.external_paths = ["notes/n.md"];
  open("lost");
  await screen.findByText("takeover/state.json");
  const list = within(await screen.findByRole("region", { name: "待处理" }));
  for (const [item, says] of [
    [/旧工具/, /请关掉自动写/],
    [/链接挡着/, /移走链接/],
    [/共用一个文件/, /改给谁用/],
    [/仓库文件夹/, /原来的编辑器/],
  ]) {
    fireEvent.click(list.getByRole("link", { name: item }));
    await screen.findByText(says);
  }
});

it("单条允许只记下时明确还没写文件", async () => {
  fake.secrets.alone = [
    {
      target,
      entry: "wiki",
      ids: ["key-a"],
      message: "只在这里用",
      with: [],
      to: "docs.test",
      writes: ["写到 work/config.toml"],
    },
  ];
  fake.confirming.add("secret.grant");
  fake.answers["secret.grant"] = () => ok({ status: "已记下" });
  open();
  await click(/允许用/);
  await approve();
  await screen.findByText(/已记下，还没改文件/);
  expect(accepted("secret.grant")[0].params).toMatchObject({
    target,
    entry: "wiki",
    id: "key-a",
  });
});

it("搬走后从旧目录移除，预览和确认绑定同一份计划", async () => {
  const old = "old-work";
  machine().left = [
    {
      target: old,
      agent: "codex",
      state: "left",
      home: "~/earlier",
      waiting: [],
      removable: true,
      regions: [],
      manual_steps: [],
    },
  ];
  const files = [{ path: "~/earlier/A.md", change: "remove", diff: "-old" }];
  fake.answers["local.plan"] = () =>
    ok({
      binding: "old-plan",
      tier: "confirm",
      files,
      effects: [],
      degradations: [],
      manual_steps: [],
      budget: { estimated_tokens: 0 },
    });
  fake.confirming.add("local.apply");
  fake.answers["local.apply"] = () => {
    machine().left = [];
    return ok({ writes: 1, files, receipt: "removed", backups: {} });
  };
  open();
  await screen.findByRole("region", { name: "移除预览" });
  await click("移除这些内容");
  await approve();
  expect(accepted("local.apply")[0].params).toMatchObject({
    target: old,
    plan: "old-plan",
  });
});

it("同一改动影响两份配置，选第二份就只提交第二份", async () => {
  const one = held("docs");
  const two = {
    ...one,
    key: { ...one.key, target: "codex" },
    item: "codex:mcp:docs",
    version: "codex-ver",
  };
  fake.held.held = [one, two];
  fake.sync.held = [one.item, two.item];
  fake.answers["sync.decide"] = () => ok({ applied: [two.item] });
  fake.confirming.add("sync.decide");
  open();
  await screen.findByText("一份一份确认");
  fireEvent.click(screen.getAllByRole("radio")[1]);
  await click("换成新的");
  await approve();
  expect(accepted("sync.decide")[0].params).toEqual({
    item: two.item,
    version: "codex-ver",
    decision: "accept",
  });
});
it.each([
  ["保留原有内容", "own", "留它的"],
  ["不拿掉", "deletion", "留着"],
])("%s 时只拒绝这一版", async (_, reason, text) => {
  const h = {
    ...held("helper", "skill"),
    reasons: [{ reason }],
    candidate: reason === "deletion" ? null : "new",
  };
  fake.held.held = [h];
  fake.sync.held = [h.item];
  fake.answers["sync.decide"] = () => ok({});
  open();
  await click(text);
  expect(fake.calls("sync.decide")[0].params.decision).toBe("revoke");
  await screen.findByText(/同步记录里重新决定/);
});
it("删除和修改冲突，要列出会放回和放不回的分组", async () => {
  const entry = "notes/rules",
    back = [{ id: "work", title: "工作" }];
  fake.sync.conflicts = [entry];
  fake.held.conflicts = [
    {
      entry,
      local: {
        files: [{ path: "n.md", text: "new" }],
        deleted: false,
        sets: back,
      },
      remote: { files: [], deleted: true, sets: [] },
      version: "v3",
      keep: { back, gone: [{ id: "old", title: "已归档" }], replaced: [] },
    },
  ];
  open();
  await screen.findByText(/会放回.*工作/);
  await screen.findByText(/已归档.*放不回去/);
  await screen.findByText(/从.*工作.*去掉/);
});
it("记录坏了先说要修哪一份，修复前不能同意写入", async () => {
  fake.sync.damaged = {
    file: "state.json",
    message: "写入记录读不出来",
    next: "从备份放回这份记录",
  };
  const h = held("docs");
  fake.held.held = [h];
  fake.sync.held = [h.item];
  open();
  await screen.findByText(/从备份放回这份记录/);
  await screen.findByText(/state.json/);
  const list = within(await screen.findByRole("region", { name: "待处理" }));
  fireEvent.click(await list.findByRole("link", { name: /连接方式变了/ }));
  expect(
    (await screen.findByRole("button", { name: "换成新的" })).hasAttribute(
      "disabled",
    ),
  ).toBe(true);
});
it("手改只能恢复时不让选收进来，也不让停止管理", async () => {
  Object.assign(machine().targets[0].regions[0], {
    status: "edited",
    actions: ["restore"],
  });
  fake.answers["local.reclaim_preview"] = () => ok({ edit: { diff: null } });
  open();
  await screen.findByText(/上次写的内容没留着/);
  expect(screen.getAllByRole("radio")).toHaveLength(1);
  expect(screen.getByRole("radio", { name: /恢复成上次同意/ })).toBeTruthy();
});

it("同一条技能用在两处，打开技能的链接只放一个", async () => {
  const one = held("weekly-report", "skill");
  const two = {
    ...one,
    key: { ...one.key, target: "codex" },
    item: "codex:skill:weekly-report",
  };
  const rows = [one, two];
  fake.held.held = rows;
  fake.held.code_changes = [
    {
      items: rows.map(({ item, version }) => ({ item, version })),
      together: [rows.map((h) => h.item)],
      skills: ["weekly-report"],
      connections: [],
      targets: [target, "codex"],
      files: { total: 1, paths: ["report.sh"] },
    },
  ];
  open();
  await screen.findByText(/同一处代码，影响/);
  expect(
    screen.getAllByRole("link", { name: "打开 weekly-report" }),
  ).toHaveLength(1);
});
it("完整路径可自己填，选好的程序只给换程序入口，外部代码单独标红", async () => {
  const first = ["wiki", "sales"].map((entry, i) => ({
    target,
    entry,
    ids: [entry + "-key"],
    before: false,
    with: [],
    message: "",
    writes: [
      `放在环境变量 TOKEN；密钥写进 /Users/demo/config.json，这个文件只有你的账户能读`,
    ],
    program: {
      command: i ? "uvx" : "npx",
      args: i
        ? ["sales-code"]
        : ["-y", "wiki-client", "https://wiki.example.test"],
      candidates: i ? ["/opt/uvx"] : ["/bin/npx", "/opt/npx"],
      selected: i ? "/opt/uvx" : null,
      needs_choice: !i,
      fixed: false,
      error: null,
      warnings: ["npx 会下载并运行代码"],
    },
  }));
  fake.secrets.first = first;
  open();
  await screen.findByRole("heading", { name: "npx 用哪个" });
  expect(screen.queryByRole("heading", { name: "uvx 用哪个" })).toBeNull();
  expect(
    Array.from(document.querySelectorAll(".hop .mark"), (n) => n.textContent),
  ).toEqual(["wiki-client", "sales-code"]);
  await choose(/自己填路径/);
  const path = screen.getByRole("textbox", { name: "npx 的完整路径" });
  fireEvent.change(path, { target: { value: "bad" } });
  await screen.findByText(/要写完整路径/);
  fireEvent.change(path, { target: { value: "/local/bin/npx" } });
  fireEvent.click(await screen.findByRole("checkbox", { name: /全选/ }));
  expect(screen.getByRole("button", { name: "允许这 2 条" })).toBeTruthy();
  await click(/为 sales 换程序/);
  await screen.findByRole("heading", { name: "uvx 用哪个" });
  await click("不换了");
  expect(screen.queryByRole("heading", { name: "uvx 用哪个" })).toBeNull();
});

it("待处理省去两版首次允许的重复解释，保留程序变化提示", async () => {
  const messages = [
    "这台电脑上没有放行它的记录",
    "这台电脑还没允许过它",
    "以前允许过，但连接用的程序或脚本换过",
  ];
  fake.secrets.first = messages.map((message, i) => ({
    target,
    entry: "wiki-" + i,
    before: false,
    ids: ["wiki-key"],
    with: [],
    message,
    writes: ["写进 ~/.demo/config.json"],
    to: "https://wiki.example.invalid",
  }));
  open();
  await screen.findByText(messages[2]);
  for (const text of messages.slice(0, 2))
    expect(screen.queryByText(text)).toBeNull();
});
