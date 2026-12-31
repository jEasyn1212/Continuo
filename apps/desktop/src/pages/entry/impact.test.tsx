// 保存以前看的影响：到哪几份配置、改哪些文件、为什么要等；存的只能是看过的那一次。
import { cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Fake, no, ok, skill } from "../../shell/fake.testing";
import {
  button,
  click,
  items,
  openEntry,
  page,
  ready,
  type,
} from "./drive.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let fake: Fake;
let asked: number;
beforeEach(() => {
  fake = new Fake();
  asked = 0;
  invoke.mockImplementation(fake.invoke);
  localStorage.clear();
});
afterEach(cleanup);

const reach = (target: string, more: object = {}) => ({
  target,
  title: null,
  agent: target.split(/[-/]/)[0] === "codex" ? "codex" : "claude-code",
  items: [`${target}:always:rules`],
  class: "auto",
  reasons: [],
  effects: [],
  budget: {
    before: { resident_chars: 10, index_chars: 0 },
    after: { resident_chars: 14, index_chars: 0 },
  },
  files: [
    {
      path: `/Users/paper/.${target}/RULES.md`,
      locator: null,
      change: "modify",
      diff: "@@ -1 +1 @@\n-old\n+new\n",
    },
  ],
  ...more,
});
const previewing = (more: object) => {
  fake.answers["library.preview"] = () =>
    ok({
      ...{ plan: `plan-${++asked}`, version: "1", unchanged: false },
      ...{ assurance: null, effects: [], changes: [], sets: [], layouts: [] },
      ...{ targets: [], unresolved: [] },
      ...more,
    });
};
const write = async (text: string) => {
  await openEntry("prompts/rules");
  await click(await screen.findByRole("radio", { name: "写" }));
  await type("正文", text);
};
const details = () => click(button(/看改了哪 \d+ 行/));

it("影响跟着写的变，存的是最后看过的那一次", async () => {
  previewing({ targets: [reach("codex")] });
  await write("新的。");
  await screen.findByText("保存后会写进 1 份配置");
  await details();
  expect(items("会到哪几份配置")[0]).toContain("每次都读的 10 → 14 字");
  expect(items("会改的 agent 文件")[0]).toContain("~/.codex/RULES.md");
  await type("正文", "更新的。");
  // 上一次的答案不能拿来存。
  expect(button(/^保存/).disabled).toBe(true);
  await screen.findByText("正在算会写进哪几份…");
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(asked).toBe(2);
  expect(fake.calls("library.write").map((c) => c.params)).toEqual([
    {
      ...{ kind: "note", id: "rules", plan: "plan-2" },
      content: '---\ntitle: "规矩"\n---\n更新的。',
      expected: expect.stringMatching(/^rules-/),
    },
  ]);
});

it("看过以后情况变了：重新算，看过新的才存", async () => {
  previewing({ targets: [reach("codex")] });
  fake.answers["library.write"] = () => no("plan_changed");
  await write("新的。");
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByRole("alertdialog");
  await click(button("重新预览"));
  await waitFor(() => expect(asked).toBe(2));
  screen.getByDisplayValue("新的。");
  delete fake.answers["library.write"];
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(fake.calls("library.write").map((c) => c.params.plan)).toEqual([
    "plan-1",
    "plan-2",
  ]);
});

it("算不出的配置不说成没影响，说得出各自为什么；存完也还这么说", async () => {
  previewing({
    unresolved: [
      {
        ...{ target: "codex", title: null, code: "blocked", message: "words" },
        details: { variable: "desk" },
      },
      { target: "codex/work", title: null, code: "not_found", message: "" },
    ],
  });
  await write("新的。");
  await screen.findByText("有 2 份配置现在算不出会怎么写");
  expect(page()).not.toContain("没有配置要跟着改");
  await details();
  const [first, second] = items("现在算不出的配置");
  expect(first).toContain("还没填「desk」在这台电脑上是哪个文件夹");
  expect(second).toContain("那里没有这个 agent 的配置文件夹");
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(page()).toContain("有 2 份配置现在算不出，别的不用改");
});

it("几份配置读同一个文件只算一处，写明谁在读；要等的说为什么", async () => {
  const { files } = reach("claude-work");
  previewing({
    targets: [
      reach("claude-work", { files }),
      reach("claude-personal", {
        files,
        class: "confirm",
        reasons: [{ reason: "effect", kind: "dynamic_command" }],
        waiting: ["claude-personal:always:rules"],
      }),
      reach("codex", {
        items: [],
        also: [{ item: "codex:skill:fold", class: "auto", reasons: [] }],
      }),
    ],
  });
  await write("bad \u202e order");
  await screen.findByText(/写进 1 份配置，1 份先等你决定/);
  await details();
  const changed = items("会改的 agent 文件").filter((t) => t?.includes("读它"));
  expect(changed).toHaveLength(1);
  expect(changed[0]).toContain(
    "读它的：Claude Code · 工作、Claude Code · 个人",
  );
  const [, waits] = items("会到哪几份配置");
  expect(waits).toContain("先等你决定");
  expect(waits).toContain("会运行的命令");
  expect(waits).toContain("它在这里早就停在旧的");
  expect(page()).toContain("还有 1 处以前没写进去的，会一起处理");
  // 看不见的方向控制符照实写出来，不让它改掉显示的顺序。
  const [changes] = screen.getAllByLabelText("改动");
  expect(changes.textContent).toMatch(/bad .+ order/);
  expect(changes.textContent).not.toContain("\u202e");
});

it("文件只变了能不能直接运行：说这个，不摆一块空的改动", async () => {
  fake.entries.push(
    skill("fold", "折纸时", { files: { "run.sh": { content: "echo 1\n" } } }),
  );
  fake.sets.work.skills = ["fold"];
  previewing({
    changes: [
      { path: "skills/fold/run.sh", change: "modify", executable: true },
    ],
  });
  await openEntry("skills/fold/run.sh");
  await screen.findByLabelText("run.sh 的内容");
  await click(button("这个文件"));
  await click(screen.getByRole("menuitem", { name: /改名/ }));
  await type("文件名", "bin/run.sh");
  await ready("改名");
  expect(items("库里改的文件")[0]).toContain("以后可以直接运行。");
  expect(items("库里改的文件")[0]).not.toContain("没有可以显示的改动");
});
