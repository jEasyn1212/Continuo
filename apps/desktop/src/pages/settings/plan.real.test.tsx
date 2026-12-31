// 换一套配置和填这台电脑自己的文件夹，接真实服务：换了以后要写的、要拿掉的都先问，搬走以后留下的能收拾。
import { existsSync, lstatSync, renameSync, symlinkSync } from "node:fs";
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
import { Lab, mayConfirm, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  choose,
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

/** 写进去的里面有连接，要机主验证。 */
const confirming = test.runIf(ownerDouble());
const claude = (id: string, home: string) =>
  `\n[[targets]]\nid = "${id}"\nagent = "claude-code"\nhome = "${home}"\nset = "work"\n`;
const layout = (title: string, ...targets: string[]) =>
  `title = "${title}"\n\n[skills]\ninstall = "copy"\n${targets.join("")}`;
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});
const start = () => {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
};
/** 工作的提示词、一个技能和一条连接写进了 `~/.claude`；另有两套指着别的文件夹。 */
function written() {
  start();
  lab.put(".claude-new/CLAUDE.md", "# new\n");
  lab.shelves();
  lab.reviewed({
    "layouts/moved.toml": layout(
      "搬家",
      claude("claude-code", "~/.claude-new"),
    ),
    "layouts/other.toml": layout("另一处", claude("second", "~/.claude-new")),
  });
  lab.confirm("apply", "--target", "claude-code");
}
const LIVE = ".claude/CLAUDE.md";
const NEW = ".claude-new/CLAUDE.md";
const FOLD = "skills/fold/SKILL.md";
const GOING = /要拿掉 编目 等 5 条/;
async function switchTo(name: string) {
  open("settings/plan");
  await click(`预览换成 ${name}`);
  const preview = await region("切换预览");
  await within(preview).findByText(/^同意以后会移除 \d+ 处/, {}, LONG);
  await click("换成这套", preview);
  await answer("去确认");
  await says(`已换成「${name}」，agent 的文件还没有动`);
}

confirming("同一份配置换了文件夹：决定一次，新的写好，旧的拿掉", async () => {
  written();
  const before = lab.read(LIVE);
  await switchTo("搬家");
  expect(lab.read(LIVE)).toBe(before);

  await click("去决定");
  // 五条写在同一处，合成一件，选哪一条都是一起换。
  const fold = await pick(/编目 等 5 条要换到新位置/);
  await choose("radio", /^fold · Claude Code/);
  await holds("会写到新位置，内容没变。原来那里的会移除。", fold);
  await holds("换成新的还会一起换掉", fold);
  await click("换成新的", fold);
  await answer("去确认");
  await holds("已经写到本机");
  await says("没有要你处理的事");
  expect(lab.read(NEW)).toContain("先编号，再上架。");
  expect(lab.read(`.claude-new/${FOLD}`)).toContain("先对折。");
  expect(lab.read(LIVE)).not.toContain("先编号");
  expect(existsSync(path.join(lab.home, `.claude/${FOLD}`))).toBe(false);
});

confirming("一份走了、另一份来了：走的决定一次，来的自己写", async () => {
  written();
  await switchTo("另一处");
  await click("去决定");
  // 等着决定的只有要拿掉的，新来的那份要人自己写进去。
  const going = await pick(GOING);
  await holds("会从这份配置里拿掉。库里还有。", going);
  await holds("拿掉它还会一起拿掉", going);
  // 库里的文件一个都不删，不能写成删除。
  expect(going.textContent).not.toContain("删除 notes/catalog.md");
  await click("拿掉", going);
  await answer("去确认");
  await holds("已经写到本机");
  expect(lab.read(LIVE)).not.toContain("先编号");
  expect(existsSync(path.join(lab.home, `.claude/${FOLD}`))).toBe(false);
  expect(lab.read("library/notes/catalog.md")).toContain("先编号");
  expect(lab.read(NEW)).toBe("# new\n");

  open("agents/second/left");
  await click("写进去");
  await answer("去确认");
  await says(/^写了 \d+ 个文件/);
  expect(lab.read(NEW)).toContain("先编号，再上架。");
});

confirming("留下的文件夹后来换成了链接：可以不再管它，链接不动", async () => {
  written();
  const fold = path.join(lab.home, ".claude/skills/fold");
  lab.put(".claude/skills/fold/mine.txt", "mine\n");
  await switchTo("另一处");
  await click("去决定");
  await click("拿掉", await pick(GOING));
  await answer("去确认");
  await holds("已经写到本机");
  renameSync(fold, path.join(lab.home, "aside"));
  symlinkSync(path.join(lab.home, "aside"), fold);

  open("agents/removed");
  const left = await region("claude-code 留下的内容");
  const list = await within(left).findByRole(
    "list",
    { name: "现在看不到的" },
    LONG,
  );
  expect(list.children).toHaveLength(1);
  expect(left.textContent).not.toContain("手改过");
  await click("不再管理这一处", list);
  await within(list).findByText(/文件和链接都不动/, {}, LONG);
  // 点开以后，那个按钮写着「收起」，剩下的一个是真的去做。
  await click("不再管理这一处", list);
  await answer("去确认");
  await says(/以后不归 Continuo 管/);
  expect(lstatSync(fold).isSymbolicLink()).toBe(true);
  expect(lab.read("aside/mine.txt")).toBe("mine\n");
  expect(lab.read("aside/SKILL.md")).toContain("先对折。");
  await waitFor(
    () => expect(screen.queryByText(/现在看不到/)).toBeNull(),
    LONG,
  );
});

confirming("文件夹里有自己的文件就留着，挪走以后才拿掉，还能退回", async () => {
  written();
  const own = path.join(lab.home, ".claude/skills/fold/mine.txt");
  lab.put(".claude/skills/fold/mine.txt", "mine\n");
  await switchTo("另一处");
  await click("去决定");
  const going = await pick(GOING);
  await holds("mine.txt", going);
  await click("拿掉", going);
  await answer("去确认");
  await holds("已经写到本机");
  open("agents/removed");
  const left = await region("claude-code 留下的内容");
  await holds("整个文件夹都会留下", left);
  expect(left.textContent).toContain("mine.txt 不是 Continuo 写的");
  expect(screen.queryByRole("button", { name: "移除这些内容" })).toBeNull();

  renameSync(own, path.join(lab.home, "mine.txt"));
  open("todo");
  const rest = await pick(/旧文件夹里还留着东西/);
  await click("移除这些内容", rest);
  await answer("取消");
  expect(lab.read(`.claude/${FOLD}`)).toContain("先对折。");
  await click("移除这些内容", rest);
  await answer("去确认");
  await says("已移除，原来的内容有备份");
  expect(existsSync(path.dirname(own))).toBe(false);
  expect(lab.read("mine.txt")).toBe("mine\n");

  open("agents/removed");
  const past = await region("最近移除的");
  expect(
    screen.queryByRole("region", { name: "claude-code 留下的内容" }),
  ).toBeNull();
  await click("预览退回", past);
  // 只是普通文字，但那份配置已经不在这一套里，所以还是要问。
  await click("退回这次移除", past);
  await answer("去确认");
  await says(/^已退回，写回了/);
  expect(lab.read(`.claude/${FOLD}`)).toContain("先对折。");
  await region("claude-code 留下的内容");
});

test.runIf(mayConfirm())(
  "没填的文件夹在这里填：密钥不收，填好以后那份配置才能写",
  async () => {
    start();
    lab.library();
    lab.put("away/.claude/CLAUDE.md", "# away\n");
    lab.reviewed({
      "layouts/default.toml": lab
        .read("library/layouts/default.toml")
        .replace('"~/.claude"', '"${var:trip}/.claude"'),
    });
    open("agents");
    await says("要先设置 trip");
    open("settings/plan");
    await says(/还没有值，用到它的配置写不了/);
    const type = (value: string) =>
      act(
        async () =>
          void fireEvent.change(screen.getByLabelText(/^trip/), {
            target: { value },
          }),
      );

    // 不留在普通文件里，也不念出来。
    const secret = `ghp_${"a1B2c3D4e5F6".repeat(3)}`;
    await type(secret);
    await click("预览影响");
    await screen.findByRole("button", { name: "重新预览" }, LONG);
    const LOCAL = ".config/continuo/local.toml";
    expect(lab.read(LOCAL)).not.toContain("[vars]");
    expect(page()).not.toContain(secret);

    await type("~/away");
    await click("预览影响");
    const preview = await region("改动预览");
    // 还没写进去过，填好不会改任何文件，接下来带去看差异。
    await within(preview).findByText(/^还没有写进这个 agent/, {}, LONG);
    await click("设成这些值", preview);
    await answer("去确认");
    await says("已经设好，agent 的文件还没有动");
    expect(lab.read(LOCAL)).toContain('[vars]\ntrip = "~/away"\n');
    expect(lab.read("away/.claude/CLAUDE.md")).toBe("# away\n");

    open("agents/claude-code/left");
    await click("写进去");
    await answer("去确认");
    await says(/^写了 \d+ 个文件/);
    expect(lab.read("away/.claude/CLAUDE.md")).toContain(
      "Write the test first.",
    );
  },
);
