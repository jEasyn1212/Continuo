// 从 GitHub 添加别人写的技能，接真实服务：每一步确认过才写进 agent，以后还能更新。仓库在本机，
// 由一个假的 `ssh` 应答，地址不存在。
import { existsSync } from "node:fs";
import path from "node:path";
import { cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  choose,
  click,
  fill,
  holds,
  LONG,
  menu,
  open,
  pick,
} from "../../common/real.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const PAGE = "https://source.invalid/art/paper-kit";
const LIVE = ".claude/skills/fold/SKILL.md";
const fold = (body: string) => ({
  "skills/fold/SKILL.md": `---\nname: fold\ndescription: 折一只纸鹤\n---\n${body}\n`,
});
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});

test.runIf(ownerDouble())(
  "贴一个地址，每一步确认过才进 agent；作者改了以后能更新",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.library();
    lab.confirm("apply", "--target", "claude-code");
    lab.author(PAGE, {
      LICENSE: "MIT License\n",
      ...fold("先对折。"),
      "skills/fold/scripts/fold.sh": "#!/bin/sh\necho fold\n",
      "skills/cut/SKILL.md":
        "---\nname: cut\ndescription: 裁纸\n---\n裁一刀。\n",
    });
    open("skills");
    await click("从 GitHub 添加");
    await fill("GitHub 地址", `${PAGE}/tree/main/skills`);
    await click("看看里面有什么");
    await holds("art/paper-kit");
    await choose("checkbox", /^要 fold/);
    await holds("scripts/fold.sh");
    // 新的先给全部配置，不要的自己去掉。
    await holds("加好以后给 1 份配置，里面有 1 个脚本");
    await click("添加");
    await answer("去确认");
    await waitFor(
      () =>
        expect(lab.read("library/vendor/fold/lock.toml")).toContain(
          `${PAGE}.git`,
        ),
      LONG,
    );
    await holds("份等你决定");
    expect(existsSync(path.join(lab.home, LIVE))).toBe(false);

    open("todo");
    await click("换成新的", await pick(/fold/));
    await answer("去确认");
    await waitFor(() => expect(lab.read(LIVE)).toContain("对折"), LONG);

    lab.author(PAGE, fold("先对折两次。"));
    open("skills/fold");
    await menu(/^来源和更新/);
    await click(
      "看有没有新版本",
      await screen.findByRole("dialog", { name: /的来源$/ }, LONG),
    );
    await holds("+先对折两次。");
    await click("更新");
    await answer("去确认");
    await waitFor(() => expect(lab.read(LIVE)).toContain("两次"), LONG);
  },
);
