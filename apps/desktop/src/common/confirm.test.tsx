// The App's side of a local confirmation. Only the Tauri bridge is replaced; answers have the
// shape `src-tauri/src/main.rs` and core give. The browser's side runs against the real
// service in `App.test.tsx`.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  LocalConfirmation,
  useLocalAction,
  type LocalOutcome,
} from "./confirm";
import type { Method } from "../operations";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const BINDING = "36769d7f" + "0".repeat(56);
const ok = (data: unknown) => ({ api_version: "2", ok: true, data });
const no = (code: string, details: object = {}) => ({
  api_version: "2",
  ok: false,
  error: { code, message: "words of the service", details },
});
const needs = (more: object = {}) =>
  no("needs_local_confirmation", {
    method: "layout.select",
    binding: BINDING,
    code: "3676-9D7F",
    assurance: "presence",
    summary: ["这台电脑改用布局「travel」，原来用「default」"],
    details: ["预览的摘要 c0"],
    effects: [
      { kind: "layout_change", detail: "travel" },
      { kind: "brand_new_kind", detail: "something", path: "notes/a.md" },
    ],
    ...more,
  });

let outcome: Promise<LocalOutcome<unknown>>;
let method: Method;
let params: Record<string, unknown>;
function Page() {
  const run = useLocalAction();
  return <button onClick={() => (outcome = run(method, params))}>切换</button>;
}
const click = (name: string) =>
  act(async () => fireEvent.click(screen.getByRole("button", { name })));
const commands = () => invoke.mock.calls.map(([command]) => command);

beforeEach(() => {
  invoke.mockReset();
  method = "layout.select";
  params = { layout: "travel", plan: "c0" };
  render(
    <LocalConfirmation>
      <Page />
    </LocalConfirmation>,
  );
});
afterEach(cleanup);

test("The person sees what core computed first, then the App confirms that very binding", async () => {
  let answer!: (value: unknown) => void;
  invoke
    .mockResolvedValueOnce(needs({ assurance: "owner" }))
    .mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
  await click("切换");
  const text = screen.getByRole("dialog").textContent!;
  expect(text).toContain("这台电脑改用布局「travel」，原来用「default」");
  expect(text).toContain("布局");
  expect(text).toContain("未知影响");
  expect(text).toContain("notes/a.md");
  expect(text).toContain("3676-9D7F");
  expect(text).toContain("Touch ID");
  // What only serves to compare is folded away, whole.
  const folded = screen.getByRole("group");
  expect(folded.hasAttribute("open")).toBe(false);
  expect(folded.textContent).toContain("预览的摘要 c0");
  expect(folded.textContent).toContain(BINDING);
  expect(document.activeElement?.textContent).toBe("取消");
  expect(commands()).toEqual(["api_call"]);

  await click("去确认");
  expect(invoke).toHaveBeenLastCalledWith("api_confirm", {
    method: "layout.select",
    params,
    binding: BINDING,
  });
  expect(screen.getByRole("dialog").textContent).toContain("系统对话框");
  expect(screen.getByRole("dialog").querySelector("button")).toBeNull();
  await act(async () => answer(ok({ layout: "travel" })));
  expect(await outcome).toEqual({ status: "done", data: { layout: "travel" } });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("A long request starts with core's overview and keeps every line in the details", async () => {
  const effects = Array.from({ length: 300 }, (_, n) => ({
    kind: "mcp_connection",
    entry: `m${n}`,
    detail: `新增 MCP 连接「m${n}」`,
  }));
  invoke.mockResolvedValueOnce(
    needs({
      summary: effects.map((effect) => `导入 ${effect.entry}`),
      effects,
      overview: {
        summary: ["导入 m0"],
        summary_more: "还有 299 行，全部见「详情」",
        totals: "共 300 项：MCP 连接 300",
        effects: [{ kind: "mcp_connection", text: "新增 MCP 连接「m0」" }],
        effects_more: "还有 299 项（其中高风险 299 项），全部见「详情」",
      },
    }),
  );
  await click("切换");
  const folded = screen.getByRole("group");
  expect(folded.textContent).toContain("导入 m299");
  expect(folded.textContent).toContain("新增 MCP 连接「m299」");
  const whole = folded.textContent!;
  const first = screen.getByRole("dialog").textContent!.replace(whole, "");
  for (const line of [
    "导入 m0",
    "还有 299 行，全部见「详情」",
    "共 300 项：MCP 连接 300",
    "新增 MCP 连接「m0」",
    "其中高风险 299 项",
    "3676-9D7F",
  ])
    expect(first).toContain(line);
  expect(first).not.toContain("m1」");
  await click("取消");
});

test("Files the plan names one by one are one tree, none is lost and the details keep core's lines", async () => {
  const home = "/Users/demo/.claude/skills/helper";
  const summary = [
    "把知识库的内容写进落点 claude，共 5 个文件",
    "新建 /Users/demo/.claude/CLAUDE.md",
    `新建 ${home}/SKILL.md`,
    `新建 ${home}`,
    `新建 ${home}/scripts/run.sh`,
    `删除 ${home}/old.md`,
    "写入前先备份",
  ];
  invoke.mockResolvedValueOnce(needs({ summary }));
  await click("切换");
  const list = screen.getByRole("list", { name: "要做的事" });
  expect([...list.children].map((row) => row.tagName)).toEqual(
    Array(3).fill("LI"),
  );
  expect(list.children[0].textContent).toBe(
    "把库的内容写进配置 claude，共 5 个文件",
  );
  expect(list.children[2].textContent).toBe("写入前先备份");
  const folder = list.querySelector("details")!;
  expect(folder.open).toBe(true);
  expect(folder.querySelector("summary")?.textContent).toContain("3 个文件");
  expect(
    [...folder.querySelectorAll("li")].map((row) => row.textContent),
  ).toEqual(["新建SKILL.md", "新建scripts/run.sh", "删除old.md"]);
  expect(
    [
      ...screen.getByRole("list", { name: "全部要做的事", hidden: true })
        .children,
    ].map((row) => row.textContent),
  ).toEqual(summary);
});

test("What has to be typed is typed in the App's own window, and the page says so", async () => {
  let answer!: (value: unknown) => void;
  method = "secret.set";
  invoke
    .mockResolvedValueOnce(needs())
    .mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
  await click("切换");
  const review = screen.getByRole("dialog");
  expect(review.textContent).toContain("在那里输入密钥的值");
  expect(review.querySelector("input, textarea")).toBeNull();
  await click("去确认");
  const waiting = screen.getByRole("dialog");
  expect(waiting.textContent).toContain("小窗口里输入密钥的值");
  // The plan changed meanwhile: what was typed is gone, and that is said.
  await act(async () => answer(no("plan_changed", { typed: "discarded" })));
  expect(screen.getByRole("alertdialog").textContent).toContain(
    "刚才输入的没有保存",
  );
  await click("关闭");
  expect(await outcome).toEqual({ status: "stale" });
});

test("Closing the review confirms nothing", async () => {
  invoke.mockResolvedValueOnce(needs());
  await click("切换");
  await click("取消");
  expect(await outcome).toEqual({ status: "cancelled" });
  expect(commands()).toEqual(["api_call"]);
});

test.each([
  [{}, "没有确认，没有做任何改动"],
  [{ assurance: "owner", reason: "failed" }, "macOS 没有验证通过"],
  [{ assurance: "owner", reason: "cancelled" }, "macOS 验证被取消或超时"],
  [{ assurance: "owner", reason: "unavailable" }, "现在不能做系统验证"],
  [{ reason: "input_cancelled" }, "没有输入完"],
])(
  "A refusal %j is told apart and leaves things alone",
  async (details, text) => {
    invoke
      .mockResolvedValueOnce(needs())
      .mockResolvedValueOnce(no("confirmation_declined", details));
    await click("切换");
    await click("去确认");
    expect(screen.getByRole("alertdialog").textContent).toContain(text);
    await click("关闭");
    expect(await outcome).toEqual({ status: "cancelled" });
  },
);

test.each([
  [{ reason: "owner_paused", wait_seconds: 252 }, "再等 5 分钟"],
  [{ reason: "owner_paused", wait_seconds: 9 }, "再等 9 秒"],
  [
    { reason: "owner_count_unreadable", file: "~/state/count.json" },
    "~/state/count.json",
  ],
])(
  "While macOS is not asked (%j) nothing sends the person to a terminal, and later it goes on",
  async (details, text) => {
    invoke
      .mockResolvedValueOnce(needs({ assurance: "owner", ...details }))
      .mockResolvedValueOnce(needs({ assurance: "owner" }))
      .mockResolvedValueOnce(needs({ assurance: "owner", ...details }));
    await click("切换");
    expect(screen.getByRole("alertdialog").textContent).toContain(text);
    await click("再试一次");
    await click("去确认");
    expect(screen.getByRole("alertdialog").textContent).toContain(text);
    await click("关闭");
    expect(await outcome).toEqual({ status: "cancelled" });
    expect(commands()).toEqual(["api_call", "api_call", "api_confirm"]);
  },
);

test("Trying again asks core again instead of reusing the old binding", async () => {
  invoke
    .mockResolvedValueOnce(needs())
    .mockResolvedValueOnce(no("confirmation_declined"))
    .mockResolvedValueOnce(
      needs({ binding: "b".repeat(64), code: "BBBB-BBBB" }),
    )
    .mockResolvedValueOnce(ok(null));
  await click("切换");
  await click("去确认");
  await click("再试一次");
  expect(screen.getByRole("dialog").textContent).toContain("BBBB-BBBB");
  await click("去确认");
  expect(invoke.mock.lastCall![1].binding).toBe("b".repeat(64));
  expect((await outcome).status).toBe("done");
});

test.each(["confirmation_stale", "plan_changed", "probe_failed"])(
  "A preview that expired (%s) goes back to the page for a new one",
  async (code) => {
    invoke.mockResolvedValueOnce(needs()).mockResolvedValueOnce(no(code));
    await click("切换");
    await click("去确认");
    expect(screen.getByRole("alertdialog").textContent).toContain(
      "没有做任何改动",
    );
    await click("重新预览");
    expect(await outcome).toEqual({ status: "stale" });
    expect(commands()).toEqual(["api_call", "api_confirm"]);
  },
);

test.each(["version", "expected"])(
  "What the person looked at is also named by `%s`: a refusal before any dialog goes back too",
  async (key) => {
    params = { layout: "travel", [key]: "c0" };
    invoke.mockResolvedValueOnce(no("plan_changed"));
    await click("切换");
    await click("重新预览");
    expect(await outcome).toEqual({ status: "stale" });
    expect(commands()).toEqual(["api_call"]);
  },
);

test("Two confirmations in a row are both shown", async () => {
  invoke
    .mockResolvedValueOnce(needs())
    .mockResolvedValueOnce(
      needs({ binding: "abcd1234" + "0".repeat(56), code: "ABCD-1234" }),
    )
    .mockResolvedValueOnce(ok(null));
  await click("切换");
  await click("去确认");
  expect(screen.getByRole("dialog").textContent).toContain("ABCD-1234");
  expect(screen.getByRole("dialog").getAttribute("aria-label")).toContain(
    "第 2 步",
  );
  await click("去确认");
  expect((await outcome).status).toBe("done");
});

test("What needs a typed secret is sent to the terminal", async () => {
  invoke.mockResolvedValueOnce(
    no("needs_local_confirmation", { method: "layout.select" }),
  );
  await click("切换");
  const text = screen.getByRole("dialog").textContent!;
  expect(text).toContain("要在终端里做");
  expect(text).toContain("continuo layout select --layout travel --plan c0");
  await click("知道了");
  expect(await outcome).toEqual({ status: "elsewhere" });
});

test("Other failures belong to the page, and a second change cannot start meanwhile", async () => {
  invoke.mockResolvedValueOnce(needs()).mockResolvedValueOnce(no("busy"));
  await click("切换");
  const first = outcome;
  await click("切换");
  expect(await outcome).toMatchObject({
    status: "failed",
    error: { code: "busy" },
  });
  await click("去确认");
  expect(await first).toMatchObject({
    status: "failed",
    error: { code: "busy" },
  });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("新确认说明原样显示，旧说明只换显示词，核对详情仍保留原句", async () => {
  const old = "把知识库的内容写进落点 claude";
  const current = "把库里的内容写进配置 codex";
  invoke.mockResolvedValueOnce(needs({ summary: [old, current] }));
  await click("切换");
  const summary = screen.getByRole("list", { name: "要做的事" });
  expect(summary.textContent).toContain("把库的内容写进配置 claude");
  expect(summary.textContent).toContain(current);
  const all = screen.getByRole("list", { name: "全部要做的事", hidden: true });
  expect(all.textContent).toContain(old);
  expect(all.textContent).toContain(current);
  await click("取消");
});

test("核对框标题说这件事、换成本机配置名、版本号进详情、路径不重复三遍且保留全部安全事实", async () => {
  const { ConfigNames } = await import("./agents");
  cleanup();
  const names = new Map([
    ["claude-work", "Claude Code · 工作"],
    ["codex/work", "Codex · 工作"],
  ]);
  render(
    <ConfigNames.Provider value={names}>
      <LocalConfirmation>
        <Page />
      </LocalConfirmation>
    </ConfigNames.Provider>,
  );

  // 1) library.write: 标题说「保存 release-check」，替换配置名和路径不重复三遍
  method = "library.write";
  params = { kind: "skill", id: "release-check", path: "scripts/check.sh" };
  invoke.mockResolvedValueOnce(
    needs({
      method: "library.write",
      assurance: "owner",
      summary: [
        "保存技能「release-check」的改动",
        "修改 skills/release-check/scripts/check.sh",
        "这台电脑上受影响的配置：claude-work、codex/work",
      ],
      effects: [
        {
          kind: "executable_content",
          entry: "release-check",
          path: "skills/release-check/scripts/check.sh",
          detail:
            "技能「release-check」里的脚本 skills/release-check/scripts/check.sh 变了",
        },
      ],
    }),
  );
  await click("切换");
  let dlg = screen.getByRole("dialog");
  expect(dlg.getAttribute("aria-label")).toBe("保存 release-check");
  let folded = screen.getByRole("group");
  let visible = dlg.textContent!.replace(folded.textContent!, "");
  expect(visible).toContain("Claude Code · 工作、Codex · 工作");
  expect(visible).not.toContain("claude-work");
  expect(visible).not.toContain("codex/work");
  expect(
    visible.split("skills/release-check/scripts/check.sh").length - 1,
  ).toBeLessThanOrEqual(2);
  await click("取消");

  // 2) sync.decide: 标题说「把 release-check 换成新的」，版本号进详情，两条取代码连接合说但一条不漏
  method = "sync.decide";
  params = {
    decision: "accept",
    items: [
      { item: "claude-work:mcp:web-search", version: "v1" },
      { item: "claude-work:skill:release-check", version: "v2" },
    ],
  };
  invoke.mockResolvedValueOnce(
    needs({
      method: "sync.decide",
      assurance: "owner",
      summary: [
        "知识库目录从版本 f0981932fdd6 换到 a1b2c3d4e5f6，从那里加载代码的连接都跑那一版的代码",
        "更新技能「release-check」，共 2 份配置：claude-work、codex/work",
        "重新写入 MCP 连接「web-search」，共 1 份配置：claude-work",
        "写入 ~/.claude-work/skills/release-check/scripts/check.sh",
      ],
      effects: [
        {
          kind: "executable_content",
          entry: "web-search",
          detail:
            "连接「web-search」会从知识库目录加载代码，从版本 f0981932fdd6 到 a1b2c3d4e5f6 有 1 个文件变了：skills/release-check/scripts/check.sh",
        },
        {
          kind: "executable_content",
          entry: "code-review",
          detail:
            "连接「code-review」会从知识库目录加载代码，从版本 f0981932fdd6 到 a1b2c3d4e5f6 有 1 个文件变了：skills/release-check/scripts/check.sh",
        },
        {
          kind: "secret_destination",
          entry: "web-search",
          detail: "密钥会交给变过的代码",
        },
      ],
    }),
  );
  await click("切换");
  dlg = screen.getByRole("dialog");
  expect(dlg.getAttribute("aria-label")).toBe("把 release-check 换成新的");
  folded = screen.getByRole("group");
  visible = dlg.textContent!.replace(folded.textContent!, "");
  expect(visible).not.toContain("f0981932fdd6");
  expect(visible).not.toContain("知识库");
  expect(visible).toContain("Claude Code · 工作、Codex · 工作");
  expect(visible).toContain("web-search");
  expect(visible).toContain("code-review");
  expect(visible).toContain("密钥会交给变过的代码");
  const effectsArea = screen.getByRole("region", { name: "影响" });
  expect(
    effectsArea.textContent!.split("skills/release-check/scripts/check.sh")
      .length - 1,
  ).toBe(1);
  // 详情里保留完整版本号与原句
  expect(folded.textContent).toContain("f0981932fdd6");
  expect(folded.textContent).toContain("a1b2c3d4e5f6");
  await click("取消");

  // 3) vendor.add: 标题说「添加 audio-to-text」，「分组「common」」换成人话
  method = "vendor.add";
  params = {
    skills: [{ path: "skills/audio-to-text", id: "audio-to-text" }],
    set: "common",
  };
  invoke.mockResolvedValueOnce(
    needs({
      method: "vendor.add",
      assurance: "owner",
      summary: [
        "添加别人写的技能「audio-to-text」",
        "放进分组「common」，给用这个分组的所有 agent",
        "这台电脑上受影响的配置：claude-work、codex/work",
      ],
      effects: [],
    }),
  );
  await click("切换");
  dlg = screen.getByRole("dialog");
  expect(dlg.getAttribute("aria-label")).toBe("添加 audio-to-text");
  folded = screen.getByRole("group");
  visible = dlg.textContent!.replace(folded.textContent!, "");
  expect(visible).not.toContain("分组「common」");
  expect(visible).toContain("给全部 agent 用");
  expect(visible).toContain("Claude Code · 工作、Codex · 工作");
  await click("取消");
});
