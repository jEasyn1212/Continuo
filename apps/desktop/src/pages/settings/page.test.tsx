import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, it, expect, vi } from "vitest";
import { App } from "../../shell/App";
import { Fake, no, ok } from "../../shell/fake.testing";
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
let fake: Fake;
beforeEach(() => {
  fake = new Fake();
  invoke.mockImplementation(fake.invoke);
  fake.answers["layout.vars"] = () => ok({ vars: [] });
  fake.answers["local.receipts"] = () => ok({ receipts: [] });
});
afterEach(cleanup);
const click = async (name: string | RegExp) => {
  const el = await screen.findByRole("button", { name });
  await act(async () => void fireEvent.click(el));
};
function open(part: string) {
  history.replaceState(null, "", "/#/settings/" + part);
  render(<App />);
}
function confirm(method: string, data: object = {}) {
  fake.confirming.add(method);
  fake.answers[method] = () => ok(data);
}
async function accept(method: string, expected: object) {
  await screen.findByText("AB12-CD34");
  expect(fake.calls(method).at(-1)).toMatchObject({
    command: "api_call",
    params: expected,
  });
  await click("去确认");
  expect(fake.calls(method).at(-1)).toMatchObject({
    command: "api_confirm",
    params: expected,
  });
}
it("通用保留首次自动写进的说明，读过才开始同步", async () => {
  fake.sync.disclosure = ["自动同步说明"];
  fake.answers["sync.acknowledge"] = () => {
    fake.sync.disclosure = null;
    return ok({});
  };
  open("general");
  await screen.findByText("自动同步说明");
  await click("知道了");
  expect(fake.calls("sync.acknowledge")[0].params).toEqual({
    kind: "disclosure",
  });
  screen.getByText("会运行程序、换网址、动密钥、删东西的");
});
it("换地址只认 remote_url，离开先问，取消核对保留草稿", async () => {
  fake.sync.remote_url = "git@example.org:me/library";
  confirm("repo.remote");
  open("repo");
  await screen.findByText("git@example.org:me/library");
  await click("换地址…");
  const input = screen.getByLabelText("新地址");
  fireEvent.change(input, { target: { value: " git@example.org:me/new " } });
  fireEvent.click(screen.getByText("通用"));
  await click("继续编辑");
  await click("核对并换过去");
  await screen.findByText("AB12-CD34");
  await act(
    async () =>
      void fireEvent.click(
        within(screen.getByRole("dialog")).getByText("取消"),
      ),
  );
  expect((input as HTMLInputElement).value).toContain("me/new");
  expect(fake.calls("repo.remote")).toHaveLength(1);
  await click("核对并换过去");
  await accept("repo.remote", { remote: "git@example.org:me/new" });
});
it("仓库只检查，备份有才可删，没推送过不能重建", async () => {
  Object.assign(fake.sync, {
    remote: null,
    path_backups: [{ commit: "old", name: "before" }],
  });
  fake.answers["sync.check"] = () => ok({});
  confirm("sync.remove_path_backup");
  open("repo");
  await click("检查");
  expect(fake.calls("sync.run")).toHaveLength(0);
  expect((screen.getByText("重建…") as HTMLButtonElement).disabled).toBe(true);
  await click("删除备份");
  await accept("sync.remove_path_backup", { commit: "old" });
});
const recipients = {
  devices: [
    { id: "office", approved_by: "init" },
    { id: "home", approved_by: "office" },
  ],
  recovery: "age",
  generation: 2,
};
it("移除前列出已见过的密钥，不能移除本机，恢复口令单独确认", async () => {
  Object.assign(fake.devices, {
    recipients,
    this_device: { id: "office", member: true, key: "file" },
  });
  fake.secrets.published = ["paper-key"];
  confirm("device.revoke");
  confirm("recovery.create");
  open("computers");
  await click("移除…");
  screen.getByText(/先去 GitHub/);
  screen.getByText("paper-key");
  await click("移除这台电脑");
  await accept("device.revoke", { device: "home" });
  await click("换一个…");
  await accept("recovery.create", {});
});
it("没钥匙先选存法，申请拿到的码在这台电脑保留", async () => {
  Object.assign(fake.devices, {
    recipients,
    this_device: { id: "air", member: false, key: null },
  });
  fake.answers["device.setup"] = () => {
    fake.devices.this_device = { id: "air", member: false, key: "file" };
    return ok({});
  };
  confirm("device.request", { pairing_code: "K7M4" });
  open("computers");
  await screen.findByText("还没有钥匙");
  expect(
    screen
      .getAllByText("先做好钥匙")
      .every((x) => (x as HTMLButtonElement).disabled),
  ).toBe(true);
  await click("存成独立文件");
  expect(fake.calls("device.setup")[0].params).toEqual({ backend: "file" });
  await click("申请加入");
  await accept("device.request", {});
  await screen.findByText("K7M4");
  await screen.findByText("用恢复口令加入…");
});
it("填、换、发布、移除各自核对，密钥值不经页面", async () => {
  Object.assign(fake.secrets, {
    drafts: ["paper-key"],
    uses: [
      { target: "codex", id: "paper-key", entry: "wiki", status: "recorded" },
    ],
  });
  for (const method of ["secret.set", "secret.publish", "secret.forget"])
    confirm(method);
  open("secrets");
  await click("填一个新密钥");
  fireEvent.change(screen.getByLabelText("新密钥的名字"), {
    target: { value: "new-key" },
  });
  await click("填写密钥");
  await accept("secret.set", { id: "new-key" });
  await click("发布");
  await accept("secret.publish", {});
  await click(/paper-key 的更多操作/);
  fireEvent.click(await screen.findByText("换新值…"));
  await accept("secret.set", { id: "paper-key" });
  await click(/paper-key 的更多操作/);
  fireEvent.click(await screen.findByText("移除…"));
  await click("移除密钥");
  await accept("secret.forget", { id: "paper-key" });
  expect(
    fake
      .calls("secret.set")
      .every((r) => Object.keys(r.params).join() === "id"),
  ).toBe(true);
});
it("还没允许用的密钥，在表里就看得到", async () => {
  Object.assign(fake.secrets, {
    published: ["paper-key", "map-key"],
    uses: [
      { target: "codex", id: "paper-key", entry: "wiki", status: "pending" },
      { target: "codex", id: "map-key", entry: "maps", status: "granted" },
    ],
  });
  open("secrets");
  const row = async (name: string) =>
    (await screen.findByRole("button", { name })).closest(".tr")!.textContent;
  expect(await row("paper-key")).toContain("，还没允许");
  expect(await row("map-key")).not.toContain("还没允许");
});
it("读取失败不会报空，密钥暂停时没有写入口", async () => {
  fake.answers["secret.list"] = () => no("internal_error");
  open("secrets");
  await screen.findByRole("alert");
  expect(screen.queryByText("还没有密钥")).toBeNull();
  cleanup();
  fake.answers["secret.list"] = () =>
    ok({ ...fake.secrets, paused: true, drafts: ["example"] });
  open("secrets");
  await screen.findByText("密钥暂时不能改");
  expect((screen.getByText("发布") as HTMLButtonElement).disabled).toBe(true);
});
it("换一套绑定预览摘要，作废后重新预览，不会自动重试", async () => {
  const layout = { targets: [], needs: [], problem: null, description: null };
  fake.answers["layout.list"] = () =>
    ok({
      layouts: [
        { ...layout, id: "office", selected: true, title: "办公室" },
        { ...layout, id: "travel", selected: false, title: "出差" },
      ],
    });
  fake.answers["layout.preview_switch"] = () =>
    ok({
      to: "travel",
      added: [],
      kept: [],
      removed: ["codex"],
      paused: [],
      retire: [],
      digest: "d1",
    });
  fake.answers["layout.select"] = () => no("plan_changed");
  open("plan");
  await click("预览换成 出差");
  await click("换成这套");
  await click("重新预览");
  await waitFor(() =>
    expect(fake.calls("layout.preview_switch").length).toBeGreaterThan(1),
  );
  expect(fake.calls("layout.select").map((c) => c.params)).toEqual([
    { layout: "travel", plan: "d1" },
  ]);
});
it("文件夹改了先看影响，没存离开要问", async () => {
  fake.answers["layout.vars"] = () =>
    ok({
      vars: [
        {
          name: "work_dir",
          local: null,
          default: null,
          value: null,
          targets: [],
          mcp: [],
        },
      ],
    });
  fake.answers["layout.preview_vars"] = () =>
    ok({ plan: "v1", vars: [], targets: [], unresolved: [], effects: [] });
  confirm("layout.set_vars", { written: true, apply: null });
  open("plan");
  const box = await screen.findByRole("textbox");
  fireEvent.change(box, { target: { value: "~/Work" } });
  fireEvent.click(screen.getByText("通用"));
  await click("继续编辑");
  await click("预览影响");
  await click("设成这些值");
  await accept("layout.set_vars", { vars: { work_dir: "~/Work" }, plan: "v1" });
});
const active = {
  batch_id: "batch",
  layout: "office",
  targets: ["codex"],
  created_at: 1,
  backup_path: "~/backup",
};
it.each([false, true])(
  "交接和再交接使用同一套预览与确认，已交接 %s",
  async (again) => {
    if (again) fake.machine.takeover = { active };
    fake.answers["local.takeover_preview"] = () =>
      ok({
        ready: true,
        blockers: [],
        plan: "take",
        effects: ["first", "second"].map((entry) => ({
          kind: "mcp_connection",
          entry,
          path: "~/AGENTS.md",
          detail: "改了命令",
        })),
        targets: [],
        resources: [
          {
            path: "~/AGENTS.md",
            targets: ["codex"],
            before_sha256: "1",
            after_sha256: "2",
            legacy_blocks_replaced: [],
            imported_duplicates_removed: 0,
            diff: "-old\n+new",
          },
        ],
        links: [],
        legacy_entries: [],
        manual_steps: [],
        reload_required: [],
        unverified_native_capabilities: [],
        backup_root: "~/backup",
      });
    confirm("local.takeover", {
      batch_id: "b",
      backup_path: "~/backup",
      written_paths: ["a"],
      reload_required: [],
      manual_steps: [],
    });
    open("handover");
    await click(again ? "再交接一次" : "看看会怎么变…");
    const group = await screen.findByRole("button", {
      name: /网址和密钥 2 项/,
    });
    expect(group.closest("section")?.textContent).toContain("second");
    fireEvent.click(group);
    expect(group.getAttribute("aria-expanded")).toBe("false");
    await click(/换过去（/);
    await accept("local.takeover", { plan: "take" });
    await screen.findByText(/交接完成/);
  },
);
it.each([false, true])(
  "逐个决定改过的文件后才能全部还原，之前中断 %s",
  async (incomplete) => {
    fake.machine.takeover = {
      active,
      revert_incomplete: incomplete
        ? { batch_id: "batch", recorded_at: 123, paths: ["~/a"] }
        : null,
    };
    fake.answers["local.takeover_revert_preview"] = ({ keep, restore }) =>
      ok({
        batch_id: "batch",
        ready: !!keep && !!restore,
        external_conflicts: ["~/a", "~/b"],
        restorable: ["~/a"],
        restore_paths: [],
        already_restored: [],
        kept: keep ?? [],
        plan: "p1",
        effects: [],
        legacy_entries_to_restore: [],
        legacy_entries_manual: [],
      });
    confirm("local.takeover_revert", {
      kept_paths: ["~/b"],
      restored_paths: ["~/a"],
      backup_preserved: "~/backup",
    });
    open("handover");
    if (!incomplete) await click("看看会怎么变…");
    const restore = await screen.findByRole("radio", { name: "换回交接前的" });
    fireEvent.click(restore);
    expect(
      screen.queryByRole("button", { name: "全部还原到交接之前" }),
    ).toBeNull();
    fireEvent.click(screen.getAllByRole("radio", { name: "留现在的" })[1]);
    await click("全部还原到交接之前");
    await accept("local.takeover_revert", {
      keep: ["~/b"],
      restore: ["~/a"],
      plan: "p1",
      batch: "batch",
    });
    await screen.findByText(/已全部还原/);
  },
);

it("还原成功后不再预览退完的那一批，直接说现在归谁写", async () => {
  fake.machine.takeover = { active };
  let reverted = false;
  fake.answers["local.takeover_revert_preview"] = () =>
    reverted
      ? no("blocked")
      : ok({
          batch_id: "batch",
          ready: true,
          external_conflicts: [],
          restore_paths: ["~/a"],
          already_restored: [],
          kept: [],
          gives_back: ["codex"],
          plan: "p1",
          effects: [],
          legacy_entries_to_restore: [],
          legacy_entries_manual: [],
        });
  fake.confirming.add("local.takeover_revert");
  fake.answers["local.takeover_revert"] = () => {
    reverted = true;
    // 本机状态读得慢：旧答案还在屏幕上的那一会儿也不能说错。
    fake.slow.add("local.status");
    fake.machine = {
      ...fake.machine,
      takeover: {
        active: null,
        given_back: [{ target: "codex", batch_id: "batch", at: 1 }],
      },
    };
    return ok({
      kept_paths: [],
      restored_paths: ["~/a"],
      backup_preserved: "~/backup",
    });
  };
  open("handover");
  await screen.findByText("1 份归 Continuo 写");
  await click("看看会怎么变…");
  await click("全部还原到交接之前");
  await accept("local.takeover_revert", { plan: "p1", batch: "batch" });
  const done = (await screen.findByText(/已全部还原，恢复了 1 个文件/)).closest(
    ".notice",
  )!;
  expect(done.textContent).toContain(
    "现在归你自己和原来的工具写，Continuo 不写",
  );
  const calm = async () => {
    await act(async () => void (await new Promise((r) => setTimeout(r, 60))));
    expect(fake.calls("local.takeover_revert_preview")).toHaveLength(1);
    expect(screen.queryByText("1 份归 Continuo 写")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  };
  await calm();
  screen.getByText("正在看现在归谁写…");
  fake.slow.clear();
  await screen.findByText("归你自己和原来的工具写");
  await calm();
  screen.getByRole("button", { name: "再交接一次" });
});

it("背景重读失败，不能操作旧地址，重读成功草稿还在", async () => {
  open("repo");
  await click("换地址…");
  const value = "git@example.test:me/draft";
  fireEvent.change(screen.getByLabelText("新地址"), { target: { value } });
  fake.answers["sync.status"] = () => no("internal_error");
  await act(
    async () => void window.dispatchEvent(new Event("continuo:checked")),
  );
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "核对并换过去" })).toBeNull(),
  );
  delete fake.answers["sync.status"];
  await act(
    async () => void window.dispatchEvent(new Event("continuo:checked")),
  );
  await screen.findByRole("button", { name: "核对并换过去" });
  expect((screen.getByLabelText("新地址") as HTMLInputElement).value).toBe(
    value,
  );
});
it("交接预览按配置列文件，父目录排在后面也能折叠，文件数量和差异都不丢", async () => {
  const file = (path: string, targets: string[], diff?: string) => ({
    path,
    targets,
    diff,
    before_sha256: null,
    after_sha256: path,
    legacy_blocks_replaced: [],
    imported_duplicates_removed: 0,
  });
  const folder = "~/skills/weekly-report";
  const list = [
    file(folder + "/SKILL.md", ["codex"], "+body"),
    file(folder + "/scripts/run", ["codex"], "+run"),
    file(folder + "/refs/a", ["codex"], "+reference"),
    file(folder + "/scripts", ["codex"]),
    file(folder + "/refs", ["codex"]),
    file(folder, []),
    {
      ...file("~/rules.md", ["codex"], "-old\n+new"),
      before_sha256: "old",
      imported_duplicates_removed: 1,
    },
    file("~/other.md", ["claude-work"], "+other"),
    file("~/shared.md", ["codex", "claude-work"], "+shared"),
    {
      ...file("~/removed.md", ["codex"], "-removed"),
      before_sha256: "old",
      after_sha256: null,
    },
    { ...file("~/same.md", ["codex"]), before_sha256: "~/same.md" },
  ];
  const targets = [
    ["codex", "codex"],
    ["claude-work", "claude-code"],
  ].map(([id, agent]) => ({
    id,
    agent,
    home: "~/" + id,
    always_notes: ["rules"],
    on_demand_notes: [],
    skills: [],
    vendor_skills: [],
    mcp: [],
    degradations: [],
  }));
  fake.answers["local.takeover_preview"] = () =>
    ok({
      ready: true,
      plan: "take",
      targets,
      resources: list,
      blockers: [],
      links: [],
      effects: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  open("handover");
  await click("看看会怎么变…");
  await screen.findByText("一起交接 2 份配置");
  const summary = await screen.findByText("新建 3 个、修改 1 个、删除 1 个");
  const preview = summary.closest(".file-tree")!;
  const group = summary.closest("details")!;
  expect(group.open).toBe(false);
  expect(group.querySelector("strong")?.textContent).toContain("Codex");
  fireEvent.click(summary);
  const tree = screen.getByText(folder).closest("details")!;
  expect(tree.querySelector("summary")?.textContent).toContain("3 个文件");
  expect(tree.querySelectorAll("pre")).toHaveLength(3);
  expect(preview.querySelectorAll("pre")).toHaveLength(7);
  expect(preview.textContent).not.toContain("same.md");
  expect(
    screen.getByText(/会替换掉 1 处已经收进来的原文/).closest("li")
      ?.textContent,
  ).toContain("~/rules.md");
  for (const details of preview.querySelectorAll("details")) {
    if (!details.open) fireEvent.click(details.querySelector("summary")!);
  }
  for (const text of [
    "body",
    "run",
    "reference",
    "new",
    "other",
    "shared",
    "removed",
  ]) {
    expect(
      [...preview.querySelectorAll("pre")].filter((p) =>
        p.textContent?.includes(text),
      ),
    ).toHaveLength(1);
  }
});
