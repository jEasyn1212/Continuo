// The sync page in a browser against the real service: Web bridge, CLI, temporary HOME and a
// fictional agent. Needs the CLI: cargo build -p continuo-cli
import {
  act,
  cleanup,
  configure,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import {
  afterAll,
  afterEach,
  beforeAll,
  beforeEach,
  expect,
  test,
  vi,
} from "vitest";
import { App } from "../App";
import { Lab } from "../common/lab.testing";

// Every answer comes from a process of its own; a busy machine takes its time.
configure({ asyncUtilTimeout: 30_000 });
vi.setConfig({ testTimeout: 90_000 });

const NOTE = "library/notes/claude-code-instructions.md";
const LIVE = ".claude/CLAUDE.md";
let lab: Lab;

/** Saves one file of the library the way a reviewed edit lands. */
const save = (file: string, text: string) =>
  lab.reviewed({ [file.replace("library/", "")]: text });
async function open(permissions: object = ALL) {
  await lab.open(permissions);
  render(<App />);
  const nav = await screen.findByRole("navigation");
  await click("同步", within(nav));
  await screen.findByRole("tab", { name: "概览" });
}
const ALL = { admin: true, writes: true, network: true };
const click = (
  name: string | RegExp,
  where = screen as ReturnType<typeof within>,
) => act(async () => fireEvent.click(where.getByRole("button", { name })));
/** Closes the dialog that says where to do it instead. */
const dismiss = () => click("知道了", within(screen.getByRole("dialog")));
const tab = (name: RegExp) =>
  act(async () => fireEvent.click(screen.getByRole("tab", { name })));
const wait = (text: string | RegExp) => screen.findByText(text);
const count = (method: string) =>
  lab.sent.filter((call) => call.method === method).length;

// Making a library takes a while, so it is made once and every test gets its own copy.
beforeAll(() => {
  lab = new Lab();
  lab.library();
  lab.confirm("apply");
  // One edit since: the next round has something to write.
  save(NOTE, "# Paper rules\n\nWrite the test first.\nLabel every folder.\n");
  lab.keep("imported");
  lab.use("imported");
  lab.cli("sync");
  lab.keep("synced");
}, 60_000);
afterAll(() => lab.close());
beforeEach(() => sessionStorage.clear());
afterEach(async () => {
  cleanup();
  await lab.stop();
});

test("Without a remote a sync applies here and says there is no backup", async () => {
  lab.use("imported");
  await open();
  expect(screen.getByText("还没有备份：内容只在这台电脑上")).toBeTruthy();
  await click("立即同步");
  await wait(/还没有备份：还没有设置私有仓.*本机应用了 1 项改动/);
  expect(screen.getByText("还没有备份：内容只在这台电脑上")).toBeTruthy();
  expect(screen.getByText(/撤回只能恢复配置/)).toBeTruthy();
  expect(document.body.textContent).not.toContain("两端都已生效");
  // The address of a private repository is always confirmed on this machine.
  await act(async () =>
    fireEvent.change(screen.getByLabelText("私有仓地址"), {
      target: { value: " git@github.com:someone/library.git " },
    }),
  );
  await click("核对这个地址");
  const dialog = await screen.findByRole("dialog");
  expect(dialog.textContent).toContain("还没有做任何改动");
  await dismiss();
  expect(lab.sent.find((c) => c.method === "repo.remote")!.params).toEqual({
    remote: "git@github.com:someone/library.git",
  });
  expect(screen.getByText(/做完后，点右上角「刷新」看结果/)).toBeTruthy();
});

test("An automatic apply is undone here only, after saying what that means", async () => {
  lab.use("synced");
  save(NOTE, "# Paper rules\n\nWrite the test last.\n");
  lab.cli("sync");
  expect(lab.read(LIVE)).toContain("test last");
  await open();
  await tab(/^记录/);
  await screen.findByText("自动应用了，你还没看过");
  const [newest] = await screen.findAllByRole("article", { name: /自动应用/ });
  await click("撤回…", within(newest));
  expect(newest.textContent).toMatch(/按新内容已经做过的事，撤不回来/);
  expect(count("sync.undo_apply")).toBe(0);
  await click("取消", within(newest));
  expect(count("sync.undo_apply")).toBe(0);
  await click("撤回…", within(newest));
  await click("只撤回本机", within(newest));
  await wait(/本机退回到应用之前的内容了/);
  expect(lab.read(LIVE)).toContain("test first");
  expect(lab.read(NOTE)).toContain("test last");
  expect(lab.sent.find((c) => c.method === "sync.undo_apply")!.params).toEqual({
    record: expect.any(String),
  });
  await screen.findByText("已撤回");

  // What was undone stays put until the person lets it follow again.
  await screen.findByText("本机保持不变的项");
  await click("恢复跟随");
  expect((await screen.findByRole("dialog")).textContent).toContain(
    "continuo unpin --item claude-code:always:claude-code-instructions",
  );
  await dismiss();
});

test("Undoing in the repository too is left to the App", async () => {
  lab.use("synced");
  await open();
  await tab(/^记录/);
  await click("撤回…", within(await screen.findByRole("article")));
  await click("连仓库一起退回");
  await screen.findByRole("dialog");
  await dismiss();
  expect(lab.sent.find((c) => c.method === "sync.undo_apply")!.params).toEqual({
    record: expect.any(String),
    revert_repository: true,
  });
  expect(lab.read(LIVE)).toContain("Paper rules");
});

test("A held change says why, keeps the old version and is looked at again before deciding", async () => {
  lab.use("synced");
  save(NOTE, "# Paper rules\n\nWrite the test first.\n\n@~/other/rules.md\n");
  lab.cli("sync");
  await open();
  expect(await screen.findByText(/1 项改动等你确认/)).toBeTruthy();
  await click("去确认");
  const card = await screen.findByRole("article", {
    name: "claude-code-instructions",
  });
  expect(card.textContent).toContain("改动会引用库以外的文件");
  expect(card.textContent).toContain("接受后会换成新版本");
  if (!card.querySelector(".diff"))
    expect(card.textContent).toContain("这一版还看不到");
  const reads = count("sync.held");
  await click("接受", within(card));
  const dialog = await screen.findByRole("dialog");
  expect(dialog.textContent).toContain(
    "claude-code:always:claude-code-instructions",
  );
  const decided = lab.sent.find((c) => c.method === "sync.decide")!.params;
  expect(decided.decision).toBe("accept");
  if (!decided.version) expect(count("sync.held")).toBe(reads + 1);
  await dismiss();
  expect(lab.read(LIVE)).not.toContain("other/rules");

  // Someone else moved it meanwhile: the old card decides nothing.
  if (decided.version) return;
  save(NOTE, "# Paper rules\n\nWrite no test.\n\n@~/other/rules.md\n");
  lab.cli("sync");
  await click("接受", within(card));
  await wait(/内容在你确认之前变了，没有做任何改动/);
  expect(count("sync.decide")).toBe(1);
});

test("A check names the entry, the reason and the way out", async () => {
  lab.use("imported");
  save(
    "library/notes/paths.md",
    "Look in /Users/somebody/secret-place/notes.txt first.\n",
  );
  await open();
  await click("只检查，不推送");
  await wait("有内容不该进仓库，已经拦下，没有推送");
  const alert = screen.getByRole("alert");
  expect(alert.textContent).toContain("文字 paths");
  expect(alert.textContent).toContain("完整路径");
  expect(alert.textContent).toContain("notes/paths.md");
  // It is in history that was never pushed, and there is nothing clean to rebuild from.
  expect(alert.textContent).toContain("光改文件不够");
  expect(screen.getByText(/没有干净的版本可以用来重建/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "从私有仓重建" })).toBeNull();
});

test("A lost answer is told as unknown and nothing is repeated", async () => {
  lab.use("imported");
  await open();
  lab.lose = "sync.run";
  await click("立即同步");
  await wait("结果未知：不知道这次改动有没有生效");
  expect(count("sync.run")).toBe(1);
  // It did happen; reading again shows it.
  await tab(/^记录/);
  await screen.findByRole("article", { name: /自动应用/ });
  expect(count("sync.run")).toBe(1);
});

test("Changes made outside are listed as not backed up", async () => {
  lab.use("imported");
  lab.put(NOTE, "# Paper rules\n\nSomeone else wrote here.\n");
  await open();
  await wait(/1 处改动不是从这里保存的/);
});

test("Secrets are named here and typed elsewhere", async () => {
  lab.use("imported");
  await open();
  await tab(/^设备与密钥/);
  await screen.findByText(/还没有启用密钥/);
  await screen.findByLabelText("新密钥的名字");
  await act(async () =>
    fireEvent.change(screen.getByLabelText("新密钥的名字"), {
      target: { value: "github-token" },
    }),
  );
  await click("填写新密钥");
  expect((await screen.findByRole("dialog")).textContent).toContain(
    "continuo call secret.set",
  );
  await dismiss();
  expect(lab.cli("call", "secret.list").drafts).toEqual([]);
});

test("Read-only Web explains what is off and offers no dead button", async () => {
  lab.use("synced");
  await open({});
  await screen.findByText(/网页没有开启「同步」需要的权限/);
  expect(screen.queryByRole("button", { name: "立即同步" })).toBeNull();
  await tab(/^记录/);
  expect(screen.queryByRole("button", { name: "知道了" })).toBeNull();
  await tab(/^设备与密钥/);
  await waitFor(() => expect(count("secret.list")).toBeGreaterThan(0));
  expect(screen.queryByRole("button", { name: "填写新密钥" })).toBeNull();
  const allowed = ["system.describe", "system.version", "sync.status"];
  expect(
    lab.sent
      .map((c) => c.method)
      .filter((m) => !allowed.includes(m) && !/list/.test(m)),
  ).toEqual([]);
});
