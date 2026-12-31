import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { Effects, plain, plainText, Said, secretName } from "./index";

afterEach(cleanup);

/** As core writes them, for whoever reads a terminal; first the ones records of before still have. */
const CORE = [
  "里面的 a.md 被手改过，先用 local.reclaim 决定怎么处理",
  "停止手动运行 `link-skills`（含 `--force`）。技能软链和副本接管后由 Continuo 统一维护。",
  "停止手动运行 `link-rules`（含 `--force`）。若旧工具曾在 Hermes `memories/USER.md` 留下旧块，请自行手动清理（Continuo 对 Hermes 自动记忆零读零写）。",
  "停止运行 `sync-all`（它会强制执行 `link-skills --force` 与 `link-rules --force`，覆盖已接管的软链和规则块）。",
  "上一次退回未完成（x），两边自动写入均保持暂停，请先用 local.takeover_revert 完成退回",
  "/Users/me/.codex/config.toml 被手改过，要先恢复成批准过的样子，才能接受这个落点的移除（命令行是 local.reclaim 的 restore，再 sync.decide）",
  "a 已不在这个落点的组合里，但被手改过，这次不动。要移除就选「恢复成知识库的样子」，要自己留着就选「不再管理这一处」（命令行是 local.reclaim 的 restore 和 unmanage）",
  "这台电脑还有改动在等你决定，所以这次按已经批准的版本写；后来对知识库和布局的改动，要等它们有了决定才应用（命令行是 sync.held 和 sync.decide）",
  "/Users/me/x 现在是一个链接，记录先留着；确定不要了，就对落点 codex 的 /Users/me/x 选「不再管理这一处」（命令行是 local.reclaim，path 写这个路径，action 写 unmanage），文件和链接都不动",
  "处理好以后，对落点 codex 再写入一次（命令行是 local.apply），能移除的会列出来等你确认",
  "/Users/me/.codex/config.toml 里有放行过的密钥（连接「a」），但它的权限是 0644，别的账户也能读；这个文件这次不写。先把权限改成 0600（终端里 chmod 600 /Users/me/.codex/config.toml），再看这些连接要不要重新放行",
  "`items` 里有 3 个连接跑的是知识库文件夹里的同一份代码，新代码在等你决定：在同步页一起接受，或者一起不要（sync.held 的 `code_changes`、sync.decide），接受以后知识库才会跟上；`links` 里的链接还指着知识库文件夹，照每一条写的办法处理好，再同步一次（sync.run）",
  "你不要或者撤回过知识库文件夹里的新代码，`items` 里有 3 个连接跑的是那同一份：在同步页的「记录」里把它们一起恢复跟随（sync.held 的 `declined`、sync.unpin），就会再来问你；别的内容照常能看、能应用（local.status、local.plan、local.reclaim）",
  "上次还原没完成，请先用 local.takeover_revert 完成还原，再换过去",
  "/Users/me/.codex/config.toml 被手改过，要先恢复成批准过的样子，才能接受这份配置的移除（命令行是 local.reclaim 的 restore，再 sync.decide）",
  "a 已不再给这份配置用，但被手改过，这次不动。要移除就选「恢复成知识库的样子」，要自己留着就选「不再管理这一处」（命令行是 local.reclaim 的 restore 和 unmanage）",
  "你决定之前还用旧的。这次按你已经同意的版本写入，库和这套配置后来的改动要等你决定后才写入（命令行是 sync.held 和 sync.decide）",
  "/Users/me/x 现在是一个链接，记录先留着；确定不要了，就对配置 codex 的 /Users/me/x 选「不再管理这一处」（命令行是 local.reclaim，path 写这个路径，action 写 unmanage），文件和链接都不动",
  "处理好以后，对配置 codex 再写入一次（命令行是 local.apply），能移除的会列出来等你确认",
  "`items` 里有 3 个连接跑的是知识库文件夹里的同一份代码，新代码在等你决定：在「待处理」里一起接受，或者一起不要（sync.held 的 `code_changes`、sync.decide），接受以后库才会跟上",
  "你不要或者撤回过知识库文件夹里的新代码，`items` 里有 3 个连接跑的是那同一份：到同步记录里点「重新决定」，它们会一起再来问你（sync.held 的 `declined`、sync.unpin），别的内容照常能看、能写入（local.status、local.plan、local.reclaim）",
  "MCP 连接「fold」要用密钥 [import-82c575ae11223344]，允许后才写进去",
];

test("no operation, parameter or flag of the command line is said on a page", () => {
  for (const said of CORE) {
    const text = plainText(said);
    expect(text).toMatch(/[\u4e00-\u9fff]/);
    expect(text).not.toMatch(
      /(?:local|sync|secret)\.[a-z_]+|`|命令行|--\w+|chmod|unmanage|import-|\/Users\//,
    );
  }
  expect(plainText(CORE.at(-1)!)).toBe(
    "MCP 连接「fold」要用收进来的密钥，允许后才写进去",
  );
});

test("the library and its buttons have the names the pages use; names and paths stay", () => {
  expect(
    plainText(
      "a 已不再给这份配置用。要移除就选「恢复成知识库的样子」；技能「知识库整理」和 ~/notes/我的知识库/a.md 都在知识库文件夹里",
    ),
  ).toBe(
    "a 已不再给这份配置用。要移除就选「恢复成库里的样子」；技能「知识库整理」和 ~/notes/我的知识库/a.md 都在库文件夹里",
  );
  expect(
    plainText(
      "不用了就取消密钥使用许可（secret.revoke），只去掉密钥，别的内容都留着",
    ),
  ).toBe("不用了就收回允许，只去掉密钥，别的内容都留着");
});

test("why a landing cannot be taken over keeps what to do about it", () => {
  expect(
    plainText(
      "缺少必需的 agent 落点：codex。这台电脑上有 Codex，布局里还没有接它。先在知识库页「再导入」，把它接进布局，再重新预览",
    ),
  ).toBe(
    "这台电脑上有 Codex，布局里还没有接它。先在库页「再导入」，把它接进布局，再重新预览",
  );
  expect(
    plainText(
      "缺少必要的 agent 配置：codex。这台电脑上有 Codex，还没接进这套配置。先在 Agent 页选「接上新装的 agent」，接进来后再预览",
    ),
  ).toBe(
    "这台电脑上有 Codex，还没接进这套配置。先在 Agent 页选「接上新装的 agent」，接进来后再预览",
  );
  expect(plainText("缺少必需的 agent 落点：codex")).toBe(
    "这一套里没有 codex，交接要有它",
  );
  expect(plainText("缺少必需的 agent 配置：codex")).toBe(
    "这一套里没有 codex，交接要有它",
  );
  expect(
    plainText(
      "认不出 Codex 的版本，整批停在预览。主目录里装的那一份读不出版本。更新或重装 Codex，再重新预览",
    ),
  ).toBe(
    "认不出 Codex 的版本。主目录里装的那一份读不出版本。更新或重装 Codex，再重新预览",
  );
});

test("a sentence for people stays as it is", () => {
  const said = "目录还在，里面有你自己的文件，删掉它们以后再点「刷新」";
  expect(plain(said)).toEqual({ text: said });
  // A command an agent runs keeps its marks.
  expect(plain("会执行 !`date`").text).toBe("会执行 !`date`");
});

test("English for a developer waits in a fold", () => {
  expect(plain("some internal reason")).toEqual({
    text: "这里有一处用不了，原因在「详细」里",
    raw: "some internal reason",
  });
  expect(plain("读不出这个文件: unexpected end of input")).toEqual({
    text: "读不出这个文件",
    raw: "unexpected end of input",
  });
  render(<Said text="读不出这个文件: unexpected end of input" />);
  expect(screen.getByText("详细").closest("details")?.open).toBe(false);
});

test("a secret an import named is known by the connections that use it", () => {
  const id = "import-82c575ae11223344";
  const use = (...entries: string[]) => entries.map((entry) => ({ id, entry }));
  const nameOf = (_: "mcp", entry: string) => entry;
  expect(secretName("github-token", use("fold"), nameOf)).toBe("github-token");
  expect(secretName(id, undefined, nameOf)).toBe("收进来的密钥");
  expect(secretName(id, use("fold", "fold"), nameOf)).toBe(
    "收进来的密钥 · 用在 fold",
  );
  expect(secretName(id, use("a", "b"), nameOf)).toBe(
    "收进来的密钥 · 用在 a、b",
  );
  expect(secretName(id, use("a", "b", "c"), nameOf)).toBe(
    "收进来的密钥 · 用在 a、b 等 3 条连接",
  );
});

test("effects that look the same are one line, for two files they are two", () => {
  const effect = (path: string | null, entry: string) =>
    ({ kind: "external_import", detail: "引用外部文件", path, entry }) as never;
  render(
    <Effects
      effects={[
        effect("/Users/me/a.md", "x"),
        effect("/Users/me/a.md", "y"),
        effect("/Users/me/b.md", "x"),
      ]}
    />,
  );
  expect(screen.getAllByRole("listitem")).toHaveLength(2);
});

test("the path of an effect starts its own line", () => {
  render(
    <Effects
      effects={[
        {
          kind: "outbound_network",
          detail: "连到网上的服务",
          path: "/Users/me/.codex/config.toml",
        } as never,
      ]}
    />,
  );
  expect(
    screen.getByText("~/.codex/config.toml").closest("small"),
  ).not.toBeNull();
});

test("A secret left in a file is told without the commands of a terminal", () => {
  expect(
    plainText(
      "连接「press」写在 ~/.codex/config.toml，已经没有落点用它，但还留在文件里，第 7 行还有放行过的密钥。可以直接收回放行（命令行是 secret.revoke，target 填 codex，entry 填 press），只去掉密钥，别的内容都留着；想连这一条一起拿掉，就对落点 codex 再写入一次（命令行是 local.apply）；也可以打开这个文件，删掉这几行里的密钥",
    ),
  ).toBe(
    "连接「press」写在 ~/.codex/config.toml，已经没有落点用它，但还留在文件里，第 7 行还有放行过的密钥。可以直接收回放行，只去掉密钥，别的内容都留着；想连这一条一起拿掉，就到「待处理」里移除它；也可以打开这个文件，删掉这几行里的密钥",
  );
  expect(
    plainText(
      "连接「press」写在 ~/.codex/config.toml，已经没有配置用它，但还留在文件里，第 7 行还有允许使用的密钥。可以直接取消密钥使用许可（命令行是 secret.revoke，target 填 codex，entry 填 press），只去掉密钥，别的内容都留着；想连这一条一起拿掉，就对配置 codex 再写入一次（命令行是 local.apply）；也可以打开这个文件，删掉这几行里的密钥",
    ),
  ).toBe(
    "连接「press」写在 ~/.codex/config.toml，已经没有配置用它，但还留在文件里，第 7 行还有允许使用的密钥。可以直接收回允许，只去掉密钥，别的内容都留着；想连这一条一起拿掉，就到「待处理」里移除它；也可以打开这个文件，删掉这几行里的密钥",
  );
});

test("what was not seen in the real Codex is said without paths or profiles", () => {
  const said = plainText(
    "真实 Codex 进程加载 ~/.agents/skills 与 profile 配置需在目标机器手工复核。",
  );
  expect(said).toContain("没有在真实的 Codex 里看过");
  expect(said).not.toContain("profile");
});
