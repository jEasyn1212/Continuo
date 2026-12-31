// 有一处写不了，在 App 里接真实服务：只停那一份，同步和 Agent 两页都说停在哪、怎么办，好了以后接着写；
// 只有链接挡着时没人被问，但库里的更新在这台电脑上没生效，要说清是哪条链接。
import { chmodSync, renameSync, rmSync, symlinkSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  click,
  holds,
  LONG,
  open,
  page,
  pick,
  region,
  says,
} from "../../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const confirming = test.runIf(ownerDouble());
let lab: Lab;
let closed = "";
const may = (mode: number) =>
  closed && chmodSync(path.join(lab.home, closed), mode);
afterEach(() => {
  cleanup();
  // 不然测试的文件夹删不掉。
  may(0o755);
  closed = "";
  return lab.close();
});
const start = () => {
  lab = new Lab();
  invoke.mockReset().mockImplementation(lab.invoke);
};
const ask = async (method: string, params: object = {}) =>
  (await lab.invoke("api_call", { method, params: params as any })).data as any;
const target = (id: string, agent: string) =>
  `\n[[targets]]\nid = "${id}"\nagent = "${agent}"\nhome = "~/.${id}"\n`;
const skill = (text: string) =>
  `---\nname: fold\ndescription: 折一只纸鹤\n---\n${text}\n`;
const quiet = () => {
  expect(screen.getAllByRole("link", { name: /^待处理/ })[0].textContent).toBe(
    "待处理",
  );
  expect(page()).not.toMatch(/等你决定|去确认/);
};

confirming("一份配置的文件夹读不了：只停它，能读了接着写", async () => {
  start();
  closed = ".hermes/profiles/mambo";
  lab.sevenLandings();
  may(0o000);
  // 存了就写进各家 agent。
  lab.write("note", "guardrails", (old) => old.replace("改动之前", "动手之前"));
  open("sync");
  await click(/^立即同步|^再试一次/);
  await holds("1 份配置这次没有更新，别的都正常");
  await holds("没有权限读这个目录");
  expect(page()).toContain("~/.hermes/profiles/mambo");
  expect(page()).not.toContain("没有成功");
  expect(lab.read(".claude/CLAUDE.md")).toContain("动手之前");
  // 读不了的有好几处，那个文件夹只说一次。
  const said = screen.getByText(/^1 份配置这次没有更新/).parentElement!;
  expect(within(said).getAllByRole("listitem")).toHaveLength(1);
  quiet();

  open("agents");
  await says(/停着，没有写/);
  expect(screen.getAllByText(/停着，没有写/)).toHaveLength(1);
  open("agents/hermes-personal/left");
  await holds("~/.hermes/profiles/mambo");
  await holds("没有权限读这个目录");
  expect(page()).not.toContain("等你决定");

  may(0o755);
  expect(lab.read(`${closed}/SOUL.md`)).toContain("改动之前");
  open("sync");
  await click(/^立即同步|^再试一次/);
  await says(/写好了/);
  await waitFor(() => expect(page()).not.toContain("份配置这次没有更新"), LONG);
  expect(lab.read(`${closed}/SOUL.md`)).toContain("动手之前");
});

confirming("和停着的那份共用一处的一起停，两页都这么说", async () => {
  start();
  closed = ".codex-two";
  lab.codex();
  lab.put(".codex-two/config.toml", 'model = "x"\n');
  lab.library();
  lab.reviewed({
    "skills/fold/SKILL.md": skill("先对折。"),
    "sets/common.toml": 'title = "共用"\nskills = ["fold"]\n',
    "layouts/default.toml": `title = "纸馆"\n\n[skills]\ninstall = "copy"\n${target("codex", "codex")}${target("codex-two", "codex")}`,
  });
  for (const id of ["codex", "codex-two"]) lab.confirm("apply", "--target", id);
  const file = ".agents/skills/fold/SKILL.md";
  expect(lab.read(file)).toContain("先对折");
  may(0o000);
  // 只有第二份自己的文件夹关着，两份都读的技能文件夹没问题。
  lab.write("skill", "fold", (old) => old.replace("先对折", "先压平"));

  open("sync");
  await click(/^立即同步|^再试一次/);
  await holds("2 份配置这次没有更新，别的都正常");
  await says(/：用的是同一个位置，一起停着/);
  expect(page()).toContain("~/.codex-two 没有权限读这个目录");
  quiet();
  expect(lab.read(file)).toContain("先对折");

  open("agents");
  await waitFor(
    () => expect(screen.getAllByText(/停着，没有写/)).toHaveLength(2),
    LONG,
  );
  // 自己没毛病的那份，说是和谁共用、那边停在哪。
  open("agents/codex/left");
  await holds("~/.codex-two");
  expect(page()).toContain("有一份和它用同一个位置的停着，所以一起停");
  expect(page()).not.toContain("原因没读全");

  may(0o755);
  open("sync");
  await click(/^立即同步|^再试一次/);
  await says(/写好了/);
  expect(lab.read(file)).toContain("先压平");
  await waitFor(() => expect(page()).not.toContain("份配置这次没有更新"), LONG);
});

confirming(
  "agent 版本不对先不写；对了以后只差再同步一次，不再说版本不对",
  async () => {
    start();
    const RUN = "skills/fold/scripts/run.sh";
    const codexIs = (version: string) =>
      lab.put(
        ".local/lib/node_modules/@openai/codex/package.json",
        JSON.stringify({ name: "@openai/codex", version }),
      );
    lab.codex();
    lab.put(".codex-two/config.toml", 'model = "x"\n');
    lab.library();
    lab.reviewed({
      "skills/fold/SKILL.md": skill("先对折。"),
      [RUN]: "#!/bin/sh\necho one\n",
      "mcp/crane.toml":
        'transport = "stdio"\ncommand = "npx"\nargs = ["paper-crane"]\n',
      "sets/common.toml":
        'title = "共用"\nskills = ["fold"]\nmcp = ["crane"]\n',
      "layouts/default.toml": `title = "纸馆"\n\n[skills]\ninstall = "copy"\n${target("codex", "codex")}${target("codex-two", "codex")}${target("claude", "claude-code")}`,
    });
    for (const id of ["codex", "codex-two", "claude"])
      lab.confirm("apply", "--target", id);
    await ask("sync.run");
    const { version } = await ask("library.read", {
      kind: "skill",
      id: "fold",
    });
    codexIs("9.9.9");
    await lab.confirmed("library.write", {
      ...{ kind: "skill", id: "fold", path: "scripts/run.sh" },
      ...{ expected: version, content: "#!/bin/sh\necho two\n" },
    });
    await ask("sync.run");

    open("sync");
    await says(/项改动因为版本先不写，不用你确认/);
    open("agents/codex/left");
    await holds("9.9.9");
    expect(page()).not.toContain("已经可以用了");

    codexIs("0.177.4");
    open("sync");
    await says(/项改动可以再同步一次，看看能不能写/);
    open("agents");
    await waitFor(
      () => expect(screen.getAllByText("还差同步")).toHaveLength(2),
      LONG,
    );
    open("agents/codex-two/left");
    await holds("已经可以用了");
    expect(page()).not.toMatch(/9\.9\.9|现在不能用|版本对了/);
    // Claude 自己没毛病，只是在等另外两份。
    open("agents/claude/left");
    await holds("和别的配置用同一份代码，一处停着，其他也先用旧的。");
    await holds("已经可以用了");

    open("sync");
    await click(/^立即同步|^再试一次/);
    await says(/1 处改动（共 6 项），你决定之前还用旧的/);
    expect(page()).not.toContain("因为版本先不写");
    open("todo");
    await holds("同一处代码，影响 6 项", await pick(/会运行的东西变了/));
  },
);

confirming("只有链接挡着：说是哪一条、为什么、怎么办，移走就好", async () => {
  start();
  const at = (file: string) => path.join(lab.home, file);
  const CLAUDE = target("claude", "claude-code");
  const layout = (...targets: string[]) =>
    `title = "纸馆"\n${targets.join("")}`;
  lab.put(".claude-two/CLAUDE.md", "# Two\n");
  lab.library();
  lab.reviewed({
    "skills/fold/SKILL.md": skill("先对折。"),
    "sets/common.toml": 'title = "共用"\n',
    "sets/folds.toml": 'title = "折纸"\nskills = ["fold"]\n',
    "layouts/default.toml": layout(
      CLAUDE,
      `${target("claude-two", "claude-code")}set = "folds"\n`,
    ),
  });
  for (const id of ["claude", "claude-two"])
    lab.confirm("apply", "--target", id);
  await ask("sync.run");
  // 路上有一条自己放的链接，Continuo 不顺着它写。
  renameSync(at(".claude-two/skills"), at("own-skills"));
  symlinkSync(at("own-skills"), at(".claude-two/skills"));
  lab.reviewed({ "layouts/default.toml": layout(CLAUDE) });
  await ask("sync.run");
  const [{ item, version: seen }] = (await ask("sync.held")).held;
  await lab.confirmed("sync.decide", {
    ...{ item, version: seen, decision: "accept" },
  });
  const { version } = await ask("library.read", { kind: "skill", id: "fold" });
  await lab.confirmed("library.write", {
    ...{ kind: "skill", id: "fold", path: "SKILL.md" },
    ...{ expected: version, content: skill("先对折，再压平。") },
  });

  open("agents/removed");
  await region("claude-two 留下的内容");
  open("sync");
  const blocked = await says("有链接挡着更新，去处理");
  await act(async () => void fireEvent.click(blocked));
  const told = await pick(/有链接挡着更新/);
  await holds("~/.claude-two/skills/fold", told);
  await holds(
    "~/.claude-two/skills 现在是一个链接，Continuo 不顺着它改里面的东西",
    told,
  );
  await holds("或者删掉 ~/.claude-two/skills/fold", told);

  rmSync(at("own-skills/fold"));
  open("sync");
  await click(/^立即同步|^再试一次/);
  await waitFor(() => expect(page()).not.toContain("有链接挡着更新"), LONG);
  open("todo");
  await says("没有要你处理的事");
});
