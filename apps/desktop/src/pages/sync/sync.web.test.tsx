// 同步页在浏览器里，接真实服务：网页桥、真的 CLI、临时 HOME 和一个虚构的 agent。
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, expect, test } from "vitest";
import { Lab, mayConfirm } from "../../common/lab.testing";
import {
  browse,
  choose,
  click,
  fill,
  holds,
  LONG,
  menu,
  page,
  pick,
  says,
} from "../../common/real.testing";

const NOTE = "library/notes/claude-code-instructions.md";
const LIVE = ".claude/CLAUDE.md";
const ALL = { admin: true, writes: true, network: true };
const confirming = test.runIf(mayConfirm());
let lab: Lab;

/** 库里存一个文件，和看过再存的一样落下来。 */
const save = (file: string, text: string) =>
  lab.reviewed({ [file.replace("library/", "")]: text });
const sent = (method: string) => lab.sent.filter((c) => c.method === method);
/** 要在本机做的，浏览器里只说去哪做。 */
const dismiss = async () =>
  click("知道了", await screen.findByRole("dialog", {}, LONG));
/** 点开最近的一条记录。 */
async function newest() {
  const table = await waitFor(() => {
    const [row] = document.querySelectorAll<HTMLElement>(".records [data-row]");
    expect(row, page()).toBeTruthy();
    return row;
  }, LONG);
  await act(async () => table.click());
}

// 建一个库要一会儿，建一次，每条用例各拿一份。
beforeAll(() => {
  if (!mayConfirm()) return;
  lab = new Lab();
  lab.library();
  lab.confirm("apply");
  // 之后又改过一次：下一轮有东西要写。
  save(NOTE, "# Paper rules\n\nWrite the test first.\nLabel every folder.\n");
  lab.keep("imported");
  lab.use("imported");
  lab.cli("sync");
  lab.keep("synced");
});
afterAll(() => lab?.close());
afterEach(async () => {
  cleanup();
  await lab.stop();
});

confirming("没有私有仓库时同步只写本机，说清没有备份，去填地址", async () => {
  lab.use("imported");
  await browse(lab, ALL, "sync");
  await says("改动只在这台电脑上");
  await click(/^立即同步|^再试一次/);
  await says(/还没有备份：还没有设置私有仓库。.*写好了 1 项改动/);
  expect(page()).toContain("成功推上去才算有备份");
  expect(lab.read(LIVE)).toContain("Label every folder.");
  // 地址总要在本机确认。
  await act(async () =>
    screen.getByRole("link", { name: "填仓库地址…" }).click(),
  );
  await click("填地址…");
  await fill("新地址", " git@github.com:someone/library.git ");
  await click("核对并换过去");
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("还没有做任何改动");
  await dismiss();
  expect(sent("repo.remote")[0].params).toEqual({
    remote: "git@github.com:someone/library.git",
  });
  await says(/按 ⌘R 重新读一遍/);
});

confirming("自动写进的能只撤回这台电脑，先说撤回意味着什么", async () => {
  lab.use("synced");
  save(NOTE, "# Paper rules\n\nWrite the test last.\n");
  lab.cli("sync");
  expect(lab.read(LIVE)).toContain("test last");
  await browse(lab, ALL, "sync");
  await screen.findByRole("button", { name: "都看过了" }, LONG);
  await newest();
  await says(/agent 已经做过的事撤不回来/);
  expect(sent("sync.undo_apply")).toHaveLength(0);
  await click("撤回…");
  await says(/^这台电脑已撤回/);
  expect(lab.read(LIVE)).toContain("test first");
  expect(lab.read(NOTE)).toContain("test last");
  expect(sent("sync.undo_apply")[0].params).toEqual({
    record: expect.any(String),
  });
  await says("撤回过");

  // 撤回过的先不动，要人说了才再跟着更新。
  await click("重新跟着更新");
  expect((await screen.findByRole("dialog", {}, LONG)).textContent).toContain(
    "continuo unpin --item claude-code:always:claude-code-instructions",
  );
  await dismiss();
});

confirming("连仓库一起撤回要本机确认，浏览器里没动", async () => {
  lab.use("synced");
  await browse(lab, ALL, "sync");
  await newest();
  await choose("radio", /仓库也撤回/);
  await click("撤回…");
  await dismiss();
  expect(sent("sync.undo_apply")[0].params).toEqual({
    record: expect.any(String),
    revert_repository: true,
  });
  expect(lab.read(LIVE)).toContain("Paper rules");
});

confirming(
  "等决定的说为什么，决定之前用旧的；去终端的命令只认看过的那一版",
  async () => {
    lab.use("synced");
    save(NOTE, "# Paper rules\n\nWrite the test first.\n\n@~/other/rules.md\n");
    lab.cli("sync");
    await browse(lab, ALL, "sync");
    const wait = await screen.findByRole("link", { name: /^1 处改动/ }, LONG);
    await act(async () => wait.click());
    const item = await pick(/claude-code-instructions/);
    await holds("改动会引用库以外的文件", item);
    await holds("决定以前，这里继续用原来的。", item);
    await holds("@~/other/rules.md", item);
    await click("换成新的", item);
    const dialog = await screen.findByRole("dialog", {}, LONG);
    expect(dialog.textContent).toContain(
      "claude-code:always:claude-code-instructions",
    );
    expect(sent("sync.decide")[0].params.decision).toBe("accept");
    await dismiss();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(lab.read(LIVE)).not.toContain("other/rules");

    // 这期间别处又改了：给去终端的那行命令，带的还是看过的那一版，到了那里不算数。
    save(NOTE, "# Paper rules\n\nWrite no test.\n\n@~/other/rules.md\n");
    lab.cli("sync");
    await click("换成新的", item);
    const again = await screen.findByRole("dialog", {}, LONG);
    const [seen, late] = sent("sync.decide").map((s) => s.params.version);
    expect(late).toBe(seen);
    expect(again.textContent).toContain(`--version ${seen}`);
    expect(lab.cli("call", "sync.held").held[0].version).not.toBe(seen);
    expect(lab.read(LIVE)).not.toContain("other/rules");
  },
);

confirming("检查出来的说是哪一条、为什么、怎么办", async () => {
  lab.use("imported");
  save(
    "library/notes/paths.md",
    "Look in /Users/somebody/secret-place/notes.txt first.\n",
  );
  await browse(lab, ALL, "sync");
  await menu(/^只检查，不推送/);
  await says("有内容不该进仓库，已经拦下，没有推送");
  const alert = screen.getByRole("alert");
  expect(alert.textContent).toContain("提示词 paths");
  expect(alert.textContent).toContain("完整路径");
  expect(alert.textContent).toContain("notes/paths.md");
  // 它在没推送过的历史里，又没有干净的版本可以重建。
  expect(alert.textContent).toContain("光改文件不够");
  await says(/没有干净的版本可以用来重建/);
  expect(screen.queryByRole("button", { name: "从私有仓库重建" })).toBeNull();
});

confirming("答复丢了说不知道，不再来一次；重新读就看得到", async () => {
  lab.use("imported");
  await browse(lab, ALL, "sync");
  await says("改动只在这台电脑上");
  lab.lose = "sync.run";
  await click(/^立即同步|^再试一次/);
  await says("还不知道同步到了哪一步");
  expect(sent("sync.run")).toHaveLength(1);
  // 其实做成了，记录里有。
  await newest();
  expect(document.querySelector(".records")!.textContent).toContain("自动");
  expect(sent("sync.run")).toHaveLength(1);
});

confirming("不是从这里改的，说有几处还没存进库", async () => {
  lab.use("imported");
  lab.put(NOTE, "# Paper rules\n\nSomeone else wrote here.\n");
  await browse(lab, ALL, "sync");
  await says("查看直接改过的 1 处内容");
});

confirming("密钥在这里只起名字，值不从网页里填", async () => {
  lab.use("imported");
  await browse(lab, ALL, "settings/secrets");
  await says("还没有密钥");
  await click(/^填一个新密钥/);
  await fill("新密钥的名字", "github-token");
  await click(/^填写密钥/);
  expect((await screen.findByRole("dialog", {}, LONG)).textContent).toContain(
    "continuo call secret.set",
  );
  await dismiss();
  expect(lab.cli("call", "secret.list").drafts).toEqual([]);
});

confirming("只能看的网页说清没开什么，不给点了会失败的按钮", async () => {
  lab.use("synced");
  await browse(lab, {}, "sync");
  await holds("网页没有开启");
  for (const name of ["立即同步", "再试一次", "都看过了", "撤回…"])
    expect(screen.queryByRole("button", { name })).toBeNull();
  await act(async () => window.location.assign("#/settings/secrets"));
  await waitFor(
    () => expect(sent("secret.list").length).toBeGreaterThan(0),
    LONG,
  );
  expect(screen.queryByRole("button", { name: /^填一个新密钥/ })).toBeNull();
  const main = within(screen.getByRole("main"));
  expect(main.queryByRole("button", { name: /发布|移除/ })).toBeNull();
  // 只问过能看的那几样。
  const allowed = ["system.describe", "system.version", "sync.status"];
  expect(
    lab.sent
      .map((c) => c.method)
      .filter((m) => !allowed.includes(m) && !/list|read/.test(m)),
  ).toEqual([]);
});
