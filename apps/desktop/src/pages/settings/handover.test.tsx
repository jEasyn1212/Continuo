// 交接和还原：换过去以前看整份计划，确认一次；还原时别的程序改过的文件逐个问，没选的不动。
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
import { Fake, no, ok, type Answer } from "../../shell/fake.testing";
import { to } from "../../shell/route";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const HOME = "/Users/paper";
let fake: Fake;
/** 在确认框里点了「去确认」以后，本机服务怎么答。 */
let confirmed: (method: string, params: Record<string, unknown>) => Answer;
const asking = (method: string, owner = false) => {
  fake.confirming.add(method);
  if (owner) fake.owner.add(method);
  fake.answers[method] = (params) => confirmed(method, params);
};
const calls = (method: string) =>
  fake.calls(method).filter((s) => s.command === "api_call");

beforeEach(() => {
  fake = new Fake();
  localStorage.clear();
  invoke.mockImplementation(fake.invoke);
  confirmed = () => no("internal_error");
});
afterEach(cleanup);

const open = async (...path: string[]) => {
  history.replaceState(
    null,
    "",
    path.length ? to("agents", ...path) : to("settings", "handover"),
  );
  render(<App />);
  await screen.findByText(path.length ? "写入历史" : "agent 的配置现在归谁写");
};
const again = () =>
  act(async () => void fireEvent.keyDown(window, { key: "r", metaKey: true }));
const region_ = (name: string) => screen.findByRole("region", { name });
const click = async (name: string | RegExp, where?: HTMLElement) => {
  const button = await (where ? within(where) : screen).findByRole("button", {
    name,
  });
  await waitFor(() => expect(button.hasAttribute("disabled")).toBe(false));
  await act(async () => void fireEvent.click(button));
};
const pick = (role: "radio" | "checkbox", name: RegExp) =>
  act(async () => void fireEvent.click(screen.getByRole(role, { name })));
const text = () => document.querySelector("main")!.textContent!;

const ACTIVE = {
  alerts: [],
  paused_targets: [],
  active: {
    batch_id: "batch-1",
    layout: "default",
    targets: ["claude-work", "codex"],
    created_at: 1_790_000_000,
    backup_path: `${HOME}/.config/continuo/backups/t1`,
  },
  revert_incomplete: null,
};
const revert = (
  conflicts: string[],
  keep: string[] = [],
  restore: string[] = [],
) => ({
  batch_id: "batch-1",
  ready: conflicts.every((c) => keep.includes(c) || restore.includes(c)),
  external_conflicts: conflicts,
  restorable: conflicts,
  plan: `with-${keep.length}-${restore.length}`,
  effects: [],
  restore_paths: [`${HOME}/.codex/AGENTS.md`],
  already_restored: [],
  kept: keep,
  legacy_entries_to_restore: [
    { id: "a", name: "定时同步", disabled_by_continuo: true },
  ],
  legacy_entries_manual: [
    { id: "b", name: "me sync", disabled_by_continuo: false },
  ],
});

it("交接当一份计划确认，写完说备份在哪", async () => {
  fake.answers["local.takeover_preview"] = () =>
    ok({
      ready: true,
      blockers: [],
      plan: "t0",
      effects: [{ kind: "takeover", detail: "3" }],
      targets: [],
      resources: [
        {
          path: `${HOME}/.codex/AGENTS.md`,
          targets: ["codex"],
          before_sha256: "1",
          after_sha256: "2",
          legacy_blocks_replaced: [{ tool: "my-hub" }],
          imported_duplicates_removed: 1,
          imported_duplicates: [
            { note: "rules", text: "Tabs, not spaces.", places: 1 },
          ],
          diff: "@@ -1 +1 @@\n-old block\n+new block",
        },
      ],
      links: [
        {
          path: `${HOME}/.claude/skills/x`,
          original_target: "/old/x",
          new_target: "/new/x",
        },
      ],
      legacy_entries: [
        {
          id: "me",
          name: "me sync",
          kind: "manual",
          state: "manual_only",
          stop_instructions: "以后不要再运行它",
          note: "",
        },
      ],
      manual_steps: [],
      reload_required: ["work（claude-work）"],
      unverified_native_capabilities: [],
      backup_root: `${HOME}/.config/continuo/backups`,
    });
  asking("local.takeover", true);
  confirmed = () =>
    ok({
      batch_id: "batch-1",
      backup_path: `${HOME}/.config/continuo/backups/t1`,
      written_paths: ["a", "b"],
      reload_required: [],
      manual_steps: [],
    });
  await open();
  await click("看看会怎么变…");
  const shown = (await region_("交接计划")).textContent!;
  for (const part of [
    "+new block",
    "会替换掉 my-hub 写的一段、1 处已经收进来的原文",
    "会删掉 1 处重复的原文",
    "1 处，笔记「rules」",
    "Tabs, not spaces.",
    "原来指向 /old/x，以后指向 /new/x",
    "先备份到 ~/.config/continuo/backups",
    "以后不要再运行它",
    "重新打开 work，让它读到新内容",
  ])
    expect(shown).toContain(part);
  await click(/^换过去/);
  const dialog = await screen.findByRole("dialog");
  expect(dialog.textContent).toContain("Touch ID");
  fake.machine.takeover = ACTIVE;
  await click("去确认", dialog);
  await screen.findByText("交接完成，写了 2 个文件");
  expect(text()).toContain("~/.config/continuo/backups/t1");
  expect(calls("local.takeover")[0].params).toEqual({ plan: "t0" });
  await screen.findByRole("button", { name: "看看会怎么变…" });
});

it("用不了的 agent 这次可以先跳过，也能再放回来", async () => {
  const detail = "按你的选择这次先跳过 Codex";
  fake.answers["local.takeover_preview"] = ({ skip }) =>
    ok({
      ready: !!skip,
      blockers: skip
        ? []
        : [
            {
              kind: "adapter_read_only",
              target: "codex",
              detail: "认不出 Codex 的版本",
              may_skip: "codex",
            },
            { kind: "x", detail: "别的原因" },
          ],
      skipped: skip
        ? [{ agent: "codex", targets: ["codex"], detail, chosen: true }]
        : [],
      plan: skip ? "t2" : "",
      effects: [],
      targets: [],
      resources: [
        {
          path: `${HOME}/.claude/CLAUDE.md`,
          targets: ["claude-work"],
          before_sha256: "1",
          after_sha256: "2",
          legacy_blocks_replaced: [],
          imported_duplicates_removed: 0,
        },
      ],
      links: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  asking("local.takeover", true);
  await open();
  await click("看看会怎么变…");
  expect((await region_("交接计划")).textContent).toContain(
    "它的文件一个字不动",
  );
  expect(screen.getAllByRole("button", { name: /^这次先跳过/ })).toHaveLength(
    1,
  );
  await click("这次先跳过 Codex");
  await screen.findByRole("button", { name: /^换过去/ });
  expect((await region_("交接计划")).textContent).toContain(detail);
  await click("不跳过 Codex");
  await click("这次先跳过 Codex");
  await click(/^换过去/);
  await screen.findByRole("dialog");
  expect(calls("local.takeover")[0].params).toEqual({
    plan: "t2",
    skip: ["codex"],
  });
  expect(calls("local.takeover_preview").map((c) => c.params)).toEqual([
    {},
    { skip: ["codex"] },
    {},
    { skip: ["codex"] },
  ]);
});

// What an older tool left: links the service asks about, `more` are blockers of another kind.
const SKILLS = [".claude/skills", ".codex/skills"].flatMap((folder) =>
  Array.from({ length: 20 }, (_, n) => `${HOME}/${folder}/paper-${n}`),
);
let leadsTo: (path: string) => string;
const linked = (paths: string[], more: object[] = []) => {
  leadsTo = (path) => `/old/hub/${path.split("/").at(-1)}`;
  fake.answers["local.takeover_preview"] = ({ replace_links }) => {
    const chosen = (replace_links as string[] | undefined) ?? [];
    const left = paths.filter((path) => !chosen.includes(path));
    const link = (path: string) => ({
      path,
      targets: ["codex"],
      original_target: leadsTo(path),
    });
    const gone = paths.filter((path) => chosen.includes(path)).map(link);
    const ready = !left.length && !more.length;
    return ok({
      ready,
      blockers: [
        ...left.map((path, n) => ({
          kind: "unverified_link",
          path,
          link: leadsTo(path),
          behind: n ? "unread" : "different",
          detail: "a long sentence of the service",
        })),
        ...more,
      ],
      plan: ready ? `without-${chosen.length}` : "",
      effects: chosen.map((path) => ({
        kind: "deletion",
        path,
        detail: "删除 agent 的文件",
      })),
      targets: [],
      resources: ready
        ? chosen.map((path) => ({
            path,
            targets: ["codex"],
            before_sha256: "1",
            after_sha256: "2",
            legacy_blocks_replaced: [],
            imported_duplicates_removed: 0,
          }))
        : [],
      links: ready ? gone : [],
      replaced_links: gone,
      kept_links: [link(`${HOME}/.codex/skills/my-own`)],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  };
};
const previews = () => calls("local.takeover_preview").map((c) => c.params);
const box = (name: string) =>
  screen.getByRole<HTMLInputElement>("checkbox", { name });

it("几十个旧链接能逐个选也能全选，跟着交接一起走", async () => {
  linked(SKILLS);
  asking("local.takeover", true);
  confirmed = () => no("plan_changed");
  await open();
  await click("看看会怎么变…");
  const list = await region_("旧链接");
  expect(list.textContent).toContain("有 40 个旧链接要你决定");
  expect(list.textContent).toContain("它指向的文件夹和文件不动");
  // Where each one is and leads to, and not the service's long sentence.
  const claude = within(list).getByRole("group", { name: /\.claude\/skills/ });
  expect(claude.textContent).toContain("~/.claude/skills 里的 20 个");
  expect(claude.textContent).toContain("paper-0指向 /old/hub/paper-0内容不同");
  expect(claude.textContent).toContain("paper-1指向 /old/hub/paper-1没核对过");
  expect(text()).not.toContain("a long sentence");
  expect(text()).not.toContain("还不能交接，先解决");
  expect(text()).toContain("1 个旧链接名字不同，会留着");
  expect(screen.queryByRole("button", { name: /^换过去/ })).toBeNull();
  expect(previews()).toEqual([{}]);

  // Several in a row are one new preview, and the list never leaves.
  for (const n of [3, 5])
    fireEvent.click(
      within(claude).getByRole("checkbox", { name: `paper-${n}` }),
    );
  expect(list.textContent).toContain("已选 2 个，还有 38 个没决定");
  await waitFor(() => expect(previews()).toHaveLength(2));
  expect(previews()[1]).toEqual({ replace_links: [SKILLS[3], SKILLS[5]] });
  await click("全选");
  expect(list.isConnected).toBe(true);
  // Nothing can be confirmed for a choice the service has not answered yet.
  expect(screen.queryByRole("button", { name: /^换过去/ })).toBeNull();
  await click(/^换过去/);
  const all = [...SKILLS].sort();
  expect(previews().at(-1)).toEqual({ replace_links: all });
  expect(text()).toContain("会移走你选的 40 个旧链接，用库里的");
  expect(text()).not.toContain("删除 agent 的文件");
  expect(text()).not.toContain("没有需要特别留意的影响");
  await click("去确认", await screen.findByRole("dialog"));
  expect(calls("local.takeover")[0].params).toEqual({
    replace_links: all,
    plan: "without-40",
  });
  // The links changed before it was confirmed: previewed again, with the same choice.
  await click(/知道了|关闭/);
  await waitFor(() => expect(previews()).toHaveLength(4));
  expect(previews().at(-1)).toEqual({ replace_links: all });

  await click("全不选");
  await waitFor(() => expect(previews().at(-1)).toEqual({}));
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: /^换过去/ })).toBeNull(),
  );
});

it("选过的链接又指到别处了要重新问；别的原因另外列", async () => {
  const [one, two] = SKILLS;
  linked(
    [one, two],
    [{ kind: "hand_edit", path: `${HOME}/x`, detail: "改过，先处理" }],
  );
  await open();
  await click("看看会怎么变…");
  await region_("旧链接");
  expect((await region_("交接计划")).textContent).toContain(
    "还不能交接，先解决这 1 处",
  );
  await click("全选");
  await waitFor(() => expect(previews()).toHaveLength(2));
  // All links decided, and still not ready.
  await screen.findByText("还不能交接，先解决这 1 处");
  expect(screen.queryByRole("button", { name: /^换过去/ })).toBeNull();
  const before = leadsTo;
  leadsTo = (path) => (path === one ? "/elsewhere" : before(path));
  await click("重新核对");
  await waitFor(() => expect(box("paper-0").checked).toBe(false));
  expect(box("paper-1").checked).toBe(true);
  await waitFor(() =>
    expect(previews().at(-1)).toEqual({ replace_links: [two] }),
  );
});

it("交接过的能再交接一次；没有要换的就说没有，不给按钮", async () => {
  fake.machine.takeover = ACTIVE;
  fake.answers["local.takeover_preview"] = () =>
    ok({
      ready: false,
      blockers: [{ kind: "x", detail: "先停在这里" }],
      plan: "",
      effects: [],
      targets: [],
      resources: [],
      links: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  await open();
  await screen.findByRole("button", { name: "看看会怎么变…" });
  expect(calls("local.takeover_preview")).toEqual([]);
  await click("再交接一次");
  expect((await region_("交接计划")).textContent).toContain("先停在这里");
  expect(text()).toContain("先还原最近一次，再还原上一次");
  await click("收起");
  expect(screen.queryByRole("region", { name: "交接计划" })).toBeNull();

  // Everything is written: a link that leads there already is not said to change.
  const same = fake.answers["local.takeover_preview"];
  const link = `${HOME}/library/skills/x`;
  const linked = (original_target?: string) => () => {
    const { data, ...rest } = same({})!;
    return {
      ...rest,
      data: {
        ...(data as object),
        ready: true,
        blockers: [],
        plan: "t1",
        links: [
          {
            path: `${HOME}/.claude/skills/x`,
            original_target: link,
            new_target: link,
          },
          ...(original_target
            ? [
                {
                  path: `${HOME}/.claude/skills/y`,
                  original_target,
                  new_target: link,
                },
              ]
            : []),
        ],
      },
    };
  };
  const settled = linked()();
  const skipped = [
    {
      agent: "hermes",
      targets: ["hermes"],
      detail: "没找到 Hermes，这次跳过；它在这台电脑上能用以后，再交接一次",
    },
  ];
  Object.assign(settled.data, { skipped });
  fake.answers["local.takeover_preview"] = () => settled;
  await click("再交接一次");
  await screen.findByText("没有要换的，agent 的文件已经和库一致。");
  const left = screen.getByRole("list", { name: "跳过的 agent" });
  expect(left.textContent).toContain("再交接一次");
  expect(screen.queryByRole("button", { name: /^换过去/ })).toBeNull();
  await click("收起");
  fake.answers["local.takeover_preview"] = linked("/old/y");
  await click("再交接一次");
  expect((await region_("交接计划")).textContent).toContain("1 个链接会改指向");
  await screen.findByRole("button", { name: /^换过去/ });
});

it("等着重新交接的那份，文件不用改也能重新开始由 Continuo 管", async () => {
  const row = { target: "claude-work", agent: "claude-code", regions: [] };
  const abandoned = "这个落点已放弃过，要重新交接才会继续写。";
  fake.machine.targets = [{ ...row, abandoned }];
  fake.machine.takeover = ACTIVE;
  const file = {
    path: `${HOME}/.claude/CLAUDE.md`,
    targets: ["claude-work"],
    before_sha256: "a",
    after_sha256: "a",
    legacy_blocks_replaced: [],
    imported_duplicates_removed: 0,
  };
  const target = {
    id: "claude-work",
    agent: "claude-code",
    home: `${HOME}/.claude`,
    always_notes: [],
    on_demand_notes: [],
    skills: [],
    vendor_skills: [],
    mcp: [],
    degradations: [],
  };
  const same = (targets: object[]) => () =>
    ok({
      ready: true,
      blockers: [],
      plan: "t1",
      effects: [],
      targets,
      resources: [file],
      links: [],
      legacy_entries: [],
      manual_steps: [],
      reload_required: [],
      unverified_native_capabilities: [],
    });
  fake.answers["local.takeover_preview"] = same([target]);
  asking("local.takeover");
  confirmed = () =>
    ok({
      batch_id: "batch-2",
      backup_path: `${HOME}/.config/continuo/backups/t2`,
      written_paths: [],
      reload_required: [],
      manual_steps: [],
      unverified_native_capabilities: [],
    });
  await open();
  await click("再交接一次");
  await screen.findByText(/的文件不用改，只是重新开始由 Continuo 管。$/);
  expect(text()).not.toContain("没有要换的");
  await click(/^换过去/);
  fake.machine.targets = [row];
  fake.machine.takeover = {
    ...ACTIVE,
    active: { ...ACTIVE.active, batch_id: "batch-2" },
  };
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/^交接完成/);
  expect(calls("local.takeover")[0].params).toEqual({ plan: "t1" });

  // In force, and nothing to change: there is nothing to do, as before.
  await click("再交接一次");
  await screen.findByText("没有要换的，agent 的文件已经和库一致。");
  expect(screen.queryByRole("button", { name: /^换过去/ })).toBeNull();
  await click("收起");

  // Nor does this takeover help a landing it leaves out.
  fake.machine.targets = [{ ...row, abandoned }];
  fake.answers["local.takeover_preview"] = same([{ ...target, id: "codex" }]);
  await again();
  await click("再交接一次");
  await screen.findByText("没有要换的，agent 的文件已经和库一致。");
  expect(screen.queryByRole("button", { name: /^换过去/ })).toBeNull();
});

it("还原时，别的程序改过的文件逐个问，选了才动", async () => {
  const changed = [
    `${HOME}/.claude/CLAUDE.md`,
    `${HOME}/.hermes/SOUL.md`,
    `${HOME}/.hermes/skills`,
  ];
  const [claude, soul, folder] = changed;
  fake.machine.takeover = ACTIVE;
  const link = `${HOME}/.claude/skills/x`;
  fake.answers["local.takeover_revert_preview"] = ({ keep, restore }) => {
    const plan = revert(changed, keep as string[], restore as string[]);
    const restore_paths = [...plan.restore_paths, link];
    return ok({
      ...plan,
      restore_paths,
      restorable: [claude, soul],
      taken_back: [`${HOME}/.codex/config.toml`],
      read_along: [
        `${HOME}/.claude/settings.json 退回以后，Codex 读到的也跟着变：它读的 ${HOME}/.codex/AGENTS.md 经链接指到这里`,
      ],
      fixed_links: [link],
    });
  };
  asking("local.takeover_revert");
  confirmed = () =>
    ok({
      restored_paths: ["x"],
      kept_paths: [claude, folder],
      replaced: [{ path: soul, backup: `${HOME}/.config/backup-1.json` }],
      legacy_restored: true,
      backup_preserved: `${HOME}/.config/continuo/backups/t1`,
    });
  await open();
  await click("看看会怎么变…");
  const preview = await region_("全部还原预览");
  await within(preview).findByText("~/.claude/CLAUDE.md");
  const of = (name: RegExp) =>
    within(within(preview).getByRole("group", { name }));
  const chosen = () =>
    (within(preview).getAllByRole("radio") as HTMLInputElement[])
      .filter((radio) => radio.checked)
      .map((radio) => radio.name);
  expect(chosen()).toEqual([]);
  expect(preview.textContent).toContain("留现在的，以后不归 Continuo 管");
  // Said before anything is touched: what the stopped attempt wrote goes back first.
  within(preview).getByRole("heading", {
    name: "上次写到一半停了，要先恢复这些文件",
  });
  expect(preview.textContent).toContain("~/.codex/config.toml");
  // Nothing is written for Codex, and it reads the file all the same.
  expect(preview.textContent).toContain("Codex 读到的也跟着变");
  // A folder is never swapped for a file: it can only stay.
  expect(of(/skills/).getAllByRole("radio")).toHaveLength(1);
  // Only what Continuo stopped is started again; the rest was never stopped.
  expect(preview.textContent).toContain("会重新启用：定时同步");
  expect(preview.textContent).toContain("me sync 要你自己运行");
  // A link that will point at a fixed copy is not also listed as put back.
  within(preview).getByRole("heading", {
    name: "会改为指向一份固定副本的链接",
  });
  expect(preview.textContent!.split(".claude/skills/x")).toHaveLength(2);
  const go = () => screen.queryByRole("button", { name: "全部还原到交接之前" });
  expect(go()).toBeNull();

  fireEvent.click(of(/CLAUDE/).getByRole("radio", { name: "留现在的" }));
  await waitFor(() =>
    expect(calls("local.takeover_revert_preview").at(-1)!.params.keep).toEqual([
      claude,
    ]),
  );
  // Choosing one does not choose the others, and the chosen one stays in the list.
  expect(chosen()).toEqual([`fate ${claude}`]);
  expect(go()).toBeNull();
  fireEvent.click(of(/SOUL/).getByRole("radio", { name: "换回交接前的" }));
  fireEvent.click(of(/skills/).getByRole("radio"));
  await click("全部还原到交接之前");
  const dialog = await screen.findByRole("dialog");
  // The service keeps the record of the batch, but none is in force any more.
  fake.machine = {
    ...fake.machine,
    takeover: { ...ACTIVE, active: null },
  };
  await click("去确认", dialog);
  await screen.findByText(/已全部还原/);
  await screen.findByRole("button", { name: "看看会怎么变…" });
  expect(text()).not.toContain("已接管");
  expect(calls("local.takeover_revert")[0].params).toEqual({
    batch: "batch-1",
    keep: [claude, folder],
    restore: [soul],
    plan: "with-2-1",
  });
  expect(text()).toContain("换掉的内容在 ~/.config/backup-1.json");
});

it("固定副本被改过要说出来，还原时问留哪一份", async () => {
  const link = `${HOME}/.claude/skills/x`;
  const file = `${HOME}/.config/continuo/held/link-1/SKILL.md`;
  const edited = { link, copy: `${HOME}/.config/continuo/held/link-1` };
  fake.machine.takeover = {
    ...ACTIVE,
    edited_copies: [{ ...edited, files: [file] }],
  };
  fake.answers["local.takeover_revert_preview"] = ({ copies }) => {
    const choice = (copies as Record<string, string> | undefined)?.[link];
    return ok({
      ...revert([]),
      ready: !!choice,
      plan: `with-${choice}`,
      edited_copies: [{ ...edited, files: [file], choice }],
    });
  };
  asking("local.takeover_revert");
  confirmed = () =>
    ok({
      restored_paths: ["x"],
      kept_paths: [],
      legacy_restored: true,
      backup_preserved: `${HOME}/.config/continuo/backups/t1`,
    });
  await open();
  await screen.findByText(/还原时留下的固定副本改过，只在这台电脑上/);
  expect(text()).toContain("link-1/SKILL.md");
  await click("看看会怎么变…");
  const preview = await region_("全部还原预览");
  await within(preview).findByRole("radio", { name: "留着现在的内容" });
  // Neither is chosen for the person, and without a choice there is nothing to confirm.
  for (const radio of within(preview).getAllByRole("radio"))
    expect((radio as HTMLInputElement).checked).toBe(false);
  expect(preview.textContent).toContain("都处理好或者有了决定");
  expect(
    screen.queryByRole("button", { name: "全部还原到交接之前" }),
  ).toBeNull();
  await pick("radio", /换回原来的内容/);
  await click("全部还原到交接之前");
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已全部还原/);
  expect(calls("local.takeover_revert")[0].params).toEqual({
    batch: "batch-1",
    copies: { [link]: "original" },
    plan: "with-original",
  });
});

it("交接记录不见了：两处都说，先不写任何配置", async () => {
  fake.machine.takeover = { ...ACTIVE, active: null, lost: true };
  await open();
  const gone = (await screen.findByRole("alert")).textContent;
  expect(gone).toContain("交接记录不见了，所有配置先不写");
  expect(gone).toContain("takeover/state.json");
  cleanup();
  await open("claude-work", "left");
  await screen.findByRole("link", { name: "去处理" });
  expect(calls("local.plan")).toEqual([]);
});

it("写不了的位置不说成被改过，也能选保留现状", async () => {
  const [edited, linked] = [
    `${HOME}/.claude/CLAUDE.md`,
    `${HOME}/.hermes/SOUL.md`,
  ];
  fake.machine.takeover = ACTIVE;
  const why = "这个文件在别处还有一个硬链接，先把它解开";
  fake.answers["local.takeover_revert_preview"] = ({ keep }) =>
    ok({
      ...revert([edited, linked], keep as string[]),
      unwritable: [{ path: linked, reason: why }].filter(
        ({ path }) => !(keep as string[] | undefined)?.includes(path),
      ),
    });
  asking("local.takeover_revert");
  confirmed = () =>
    ok({
      restored_paths: ["x"],
      kept_paths: [edited, linked],
      legacy_restored: true,
      backup_preserved: `${HOME}/.config/continuo/backups/t1`,
    });
  await open();
  await click("看看会怎么变…");
  const preview = await region_("全部还原预览");
  await within(preview).findByText(why);
  const group = (name: string) => within(preview).getByRole("group", { name });
  const stuck = () => group("这些位置现在写不了").textContent;
  const changed = () => group("交接以后，这些文件被别的程序改过").textContent;
  expect(stuck()).toContain("SOUL.md");
  expect(stuck()).not.toContain("不归 Continuo 管");
  expect(changed()).toContain("CLAUDE.md");
  expect(changed()).not.toContain("SOUL.md");
  await pick("checkbox", /SOUL/);
  await pick("radio", /留现在的/);
  // Chosen, it is still said for what it is.
  await screen.findByRole("button", { name: "全部还原到交接之前" });
  expect(stuck()).toContain(why);
  await click("全部还原到交接之前");
  fake.machine.takeover = { ...ACTIVE, active: null };
  await click("去确认", await screen.findByRole("dialog"));
  await screen.findByText(/已全部还原/);
  expect(text()).toMatch(
    /不归 Continuo 管：[^：]*CLAUDE\.md.*处理好以后可以再交接一次：[^：]*SOUL\.md/,
  );
});

it("上次还原没做完：先说清楚，做完它才能干别的", async () => {
  const path = `${HOME}/.claude/CLAUDE.md`;
  fake.machine.takeover = {
    ...ACTIVE,
    active: null,
    revert_incomplete: {
      batch_id: "batch-1",
      reason: "changed",
      paths: [path],
      recorded_at: 1_790_000_000,
    },
  };
  let conflicts = [path];
  fake.answers["local.takeover_revert_preview"] = ({ keep = [] }) =>
    (keep as string[]).every((path) => conflicts.includes(path))
      ? ok(revert(conflicts, keep as string[]))
      : no("invalid_params", { allowed: conflicts });
  await open();
  const why = (await screen.findByRole("alert")).textContent;
  expect(why).toContain("上次还原没有做完，两边都先不自动写");
  expect(why).toContain("逐个决定后再继续");
  await screen.findAllByRole("radio");
  await pick("radio", /留现在的/);
  await screen.findByRole("button", { name: "全部还原到交接之前" });
  // Put back by hand after that choice: checked again, nothing is left to choose.
  conflicts = [];
  await click("重新核对");
  await waitFor(() => expect(screen.queryByRole("radio")).toBeNull());
  await screen.findByRole("button", { name: "全部还原到交接之前" });
  cleanup();
  // 别处只会答「先把它做完」，所以不去问，只说一次、带去做完。
  await open("claude-work", "history");
  await screen.findByText("先收好上次没做完的事");
  for (const method of ["local.plan", "local.receipts"])
    expect(calls(method)).toHaveLength(0);
});
