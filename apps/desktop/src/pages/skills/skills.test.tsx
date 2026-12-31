// 技能页：找、看、写、文件、给谁用、新建、从 GitHub 添加、看新版本再更新。
import { readFileSync } from "node:fs";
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
import type { Offer, Seen } from "../../common/entry/types";
import { App } from "../../shell/App";
import { Fake, no, ok, skill } from "../../shell/fake.testing";
import { forget } from "./updates";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const PIN = {
  variant: "default",
  repo: "https://github.com/tidewater/office-skills.git",
  branch: null,
  commit: "1111111aaaa",
  subdir: "skills/pdf",
  license: "MIT",
};
let fake: Fake;
beforeEach(() => {
  fake = new Fake();
  fake.entries.push(
    skill("release-check", "准备发布时", {
      files: {
        "scripts/check.sh": {
          content: "#!/bin/sh\necho 1\n",
          executable: true,
        },
        "references/list.md": { content: "- 一条\n" },
        "logo.png": { content: null },
      },
    }),
    skill("pdf-tools", "读取和拆分 PDF 时", {
      vendor: true,
      pins: [PIN],
      files: {
        "default/scripts/a.py": { content: "print(1)\n", executable: true },
      },
    }),
  );
  fake.sets.common.skills = ["pdf-tools"];
  fake.sets.work.skills = ["release-check"];
  invoke.mockImplementation(fake.invoke);
  localStorage.clear();
  forget();
});
afterEach(cleanup);

const open = async (path = "") => {
  history.replaceState(null, "", `#/skills${path}`);
  render(<App />);
  await screen.findByRole("heading", { level: 1 });
};
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const click = (element: HTMLElement) =>
  act(async () => void fireEvent.click(element));
const type = (label: string | RegExp, value: string) =>
  act(
    async () =>
      void fireEvent.change(
        screen.getByLabelText(label, { selector: "input, textarea" }),
        { target: { value } },
      ),
  );
const ready = (name: string | RegExp) =>
  waitFor(
    () => expect((button(name) as HTMLButtonElement).disabled).toBe(false),
    { timeout: 3000 },
  );
const menu = async (item: RegExp, of = "更多") => {
  await click(button(of));
  return screen.getByRole("menuitem", { name: item });
};
const tree = () =>
  within(screen.getByRole("navigation", { name: "这个技能的文件" }));
const at = (id: string) => fake.entries.find((e) => e.id === id)!;
const rows = () =>
  [...document.querySelectorAll<HTMLElement>("a.tr")].map((a) => a.dataset.id);
const dialog = () => within(screen.getByRole("dialog"));

it("列表：按给谁用分组，能只看自己写的，搜得到用途和作者", async () => {
  await open();
  await screen.findByText("只在工作用");
  expect(rows()).toEqual(["pdf-tools", "release-check"]);
  await screen.findByText("tidewater/office-skills");
  await click(screen.getByRole("radio", { name: /自己写的/ }));
  expect(rows()).toEqual(["release-check"]);
  await click(screen.getByRole("radio", { name: /全部/ }));
  await type("找名字、用途或作者", "tidewater");
  expect(rows()).toEqual(["pdf-tools"]);
  await type("找名字、用途或作者", "准备发布");
  expect(rows()).toEqual(["release-check"]);
  await type("找名字、用途或作者", "没有这种字");
  screen.getByText("没有找到「没有这种字」。");
  await type("找名字、用途或作者", "");
});

it("说明特别长时，名字还是整个写着，说明只占自己那一列", async () => {
  const about = "一段很长的说明".repeat(60);
  fake.entries.push(skill("long-story", about));
  await open();
  const name = await screen.findByTitle("long-story");
  const row = name.closest("a")!;
  expect(name.textContent).toBe("long-story");
  // 名字自己一列、宽度写死；说明在下一列，放不下就截，悬停看全。
  expect(row.children[0].contains(name)).toBe(true);
  expect(row.children[1].getAttribute("title")).toBe(about);
  const css = readFileSync("src/pages/skills/skills.css", "utf8");
  for (const [, first, second] of css.matchAll(
    /--cols: (\S+) (minmax\(0, 1fr\)|\S+)/g,
  ))
    expect([first, second]).toEqual([
      expect.stringMatching(/^\d+px$/),
      "minmax(0, 1fr)",
    ]);
});

it("配置还没读到时先画出来，不说没给", async () => {
  localStorage.setItem(
    "continuo.seen",
    JSON.stringify(
      ["work", "personal"].map((set) => ({ agent: "claude-code", set })),
    ),
  );
  for (const method of ["local.status", "adapter.list", "layout.list"])
    fake.slow.add(method);
  await open();
  await screen.findByText("只在工作用");
  expect(rows()).toEqual(["pdf-tools", "release-check"]);
  expect(document.querySelector("a.tr")!.textContent).not.toContain("没给");
  fake.slow.clear();
  await waitFor(() =>
    expect(document.querySelector("a.tr")!.textContent).toContain("Codex"),
  );
  expect(rows()).toEqual(["pdf-tools", "release-check"]);
});

it("自己写的：改说明和什么时候用，一起存，能撤销", async () => {
  await open("/release-check");
  await click(await screen.findByRole("radio", { name: "写" }));
  await type("什么时候用", "");
  await screen.findByText("写上什么时候用它");
  await type("什么时候用", "要发布时");
  await type("说明的正文", "# 步骤\n\n1. 改了。\n");
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(at("release-check").content).toBe(
    '---\nname: release-check\ndescription: "要发布时"\n---\n# 步骤\n\n1. 改了。\n',
  );
  await click(button("撤销这次保存"));
  await screen.findByText("改回去了");
  expect(at("release-check").content).toContain("准备发布时");
});

it("文件：打开脚本改了存，存的是那一个文件；地址能直接打开", async () => {
  await open("/release-check/scripts/check.sh");
  await screen.findByText("agent 能直接运行");
  await type("scripts/check.sh 的内容", "#!/bin/sh\necho 2\n");
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(fake.calls("library.write")[0].params).toMatchObject({
    ...{ kind: "skill", id: "release-check", path: "scripts/check.sh" },
    content: "#!/bin/sh\necho 2\n",
  });
  expect(at("release-check").files!["scripts/check.sh"].executable).toBe(true);
});

it("文件改到一半换另一个文件，先问；换过去以后就是那个文件", async () => {
  await open("/release-check/scripts/check.sh");
  await screen.findByLabelText("scripts/check.sh 的内容");
  await type("scripts/check.sh 的内容", "改了");
  await click(tree().getByRole("link", { name: "list.md" }));
  await click(button("继续编辑"));
  screen.getByDisplayValue("改了");
  await click(tree().getByRole("link", { name: "list.md" }));
  await click(button("放弃修改"));
  await screen.findByText("一条");
  expect(location.hash).toBe("#/skills/release-check/references/list.md");
  expect(fake.calls("library.write")).toEqual([]);
});

it("写的时候别处也改了这个技能：别的文件变了接着写，同一个文件选一份，没了的写的还在", async () => {
  await open("/release-check/references/list.md");
  await click(await screen.findByRole("radio", { name: "写" }));
  await type("references/list.md 的内容", "- 我写的\n");
  const again = async () => {
    fake.head++;
    await act(
      async () => void fireEvent.keyDown(window, { key: "r", metaKey: true }),
    );
  };
  const asked = () => fake.calls("library.preview").at(-1)?.params;
  const { files } = at("release-check");
  files!["scripts/check.sh"].content = "#!/bin/sh\necho 别处改的\n";
  await again();
  await waitFor(() =>
    expect(asked()).toMatchObject({
      ...{ path: "references/list.md", content: "- 我写的\n" },
      expected: expect.stringContaining(String(JSON.stringify(files).length)),
    }),
  );
  expect(screen.queryByText("你写的时候，它在别处也改过了")).toBeNull();

  files!["references/list.md"].content = "- 别处写的，长一点\n";
  await again();
  await screen.findByText("你写的时候，它在别处也改过了");
  await click(button("留我写的，接着改"));
  await ready(/^保存/);
  expect(asked()).toMatchObject({ content: "- 我写的\n" });

  delete files!["references/list.md"];
  await again();
  await screen.findByText("它已经在别处删掉或改名了。");
  screen.getByDisplayValue("- 我写的");
  expect((button(/^保存/) as HTMLButtonElement).disabled).toBe(true);
  expect(fake.calls("library.write")).toEqual([]);
});

it("加一个文件：起好名字去写，写好一起存，只存一次", async () => {
  await open("/release-check");
  await waitFor(() => tree().getByText("加一个文件"));
  await click(tree().getByRole("button", { name: "加一个文件" }));
  await type("文件名", "scripts/check.sh");
  dialog().getByText("已经有这个文件了，换个名字。");
  await type("文件名", "scripts/open.sh");
  await click(dialog().getByRole("checkbox"));
  await ready("去写内容");
  await click(button("去写内容"));
  await tree().findByText("还没存");
  expect(fake.calls("library.write")).toEqual([]);
  await type("scripts/open.sh 的内容", "echo hi\n");
  await ready(/^加上/);
  await click(button(/^加上/));
  await screen.findByText(/^加好了/);
  expect(fake.calls("library.write")).toHaveLength(1);
  expect(at("release-check").files!["scripts/open.sh"]).toEqual({
    content: "echo hi\n",
    executable: true,
  });
  expect(screen.queryByText("还没存")).toBeNull();
  expect(screen.queryByText("撤销这次保存")).toBeNull();
});

it("加到一半不要了：先问，什么都没存，回到说明", async () => {
  await open("/release-check");
  await click(await screen.findByRole("button", { name: "加一个文件" }));
  await type("文件名", "a.md");
  await ready("去写内容");
  await click(button("去写内容"));
  await click(await screen.findByRole("button", { name: "不加了" }));
  await click(button("放弃修改"));
  await waitFor(() => expect(location.hash).toBe("#/skills/release-check"));
  expect(tree().queryByText("a.md")).toBeNull();
  expect(fake.calls("library.write")).toEqual([]);
});

it("文件名本机服务不收时，说为什么，去不了下一步", async () => {
  fake.answers["library.preview"] = ({ path }) =>
    path === "skill.md"
      ? no("invalid", { reason: "skill_file", next: "换个名字" }, "只差大小写")
      : undefined;
  await open("/release-check");
  await click(await screen.findByRole("button", { name: "加一个文件" }));
  await type("文件名", "skill.md");
  await screen.findByText(/只差大小写/);
  expect((button("去写内容") as HTMLButtonElement).disabled).toBe(true);
});

it("文件的「⋯」：改成只能看、改名、删掉", async () => {
  await open("/release-check/scripts/check.sh");
  await screen.findByLabelText("scripts/check.sh 的内容");
  await click(await menu(/改成只能看/, "这个文件"));
  await screen.findByText("改成只能看了");
  expect(at("release-check").files!["scripts/check.sh"].executable).toBe(false);
  await click(await menu(/改名/, "这个文件"));
  await type("文件名", "bin/check.sh");
  await ready("改名");
  await click(button("改名"));
  await screen.findByText("名字改好了");
  expect(location.hash).toBe("#/skills/release-check/bin/check.sh");
  expect(Object.keys(at("release-check").files!)).toContain("bin/check.sh");
  expect(Object.keys(at("release-check").files!)).not.toContain(
    "scripts/check.sh",
  );
  await screen.findByLabelText("bin/check.sh 的内容");
  await click(await menu(/删掉这个文件/, "这个文件"));
  await ready("删掉");
  await click(button("删掉"));
  await screen.findByText("bin/check.sh 删掉了");
  expect(location.hash).toBe("#/skills/release-check");
  expect(Object.keys(at("release-check").files!)).not.toContain("bin/check.sh");
});

it("不是文字的文件：不显示，不能改，只能删掉", async () => {
  await open("/release-check/logo.png");
  await screen.findByText(/这不是文字文件/);
  await click(button("这个文件"));
  expect(screen.getAllByRole("menuitem").map((m) => m.textContent)).toEqual([
    "删掉这个文件…",
  ]);
});

it("别人写的：只能看，说清楚谁写的；加密收起来", async () => {
  await open("/pdf-tools");
  await screen.findByText(/MIT 许可/);
  await screen.findByText("别人写的，这里只能看，里面有 1 个脚本");
  expect(screen.queryByRole("radio", { name: "写" })).toBeNull();
  expect(screen.queryByText("加一个文件")).toBeNull();
  await click(button("更多"));
  expect(screen.getAllByRole("menuitem").map((m) => m.textContent)).toEqual([
    "来源和更新…",
    "改英文名…",
    "删掉…",
  ]);
});

it("别人写的：文件放在哪个文件夹里不写出来，直接打开也读得到", async () => {
  await open("/pdf-tools/scripts/a.py");
  await screen.findByText("print(1)");
  const tree = screen.getByRole("navigation", { name: "这个技能的文件" });
  expect(
    [...tree.querySelectorAll(".row, .dir")].map((e) => e.textContent),
  ).toEqual(["说明", "scripts", "a.py（脚本）"]);
  expect(fake.calls("library.read").at(-1)!.params).toEqual({
    ...{ kind: "skill", id: "pdf-tools", path: "default/scripts/a.py" },
  });
  await click(within(tree).getByRole("link", { name: "说明" }));
  await screen.findByText("什么时候用");
});

const update = (over: object = {}) => ({
  ...{ plan: "u-plan", version: "v", unchanged: false, assurance: "owner" },
  ...{ effects: [], sets: [], layouts: [], targets: [] },
  changes: [
    { path: "vendor/pdf-tools/lock.toml", change: "modify", diff: "-a\n+b" },
    {
      path: "vendor/pdf-tools/default/SKILL.md",
      change: "modify",
      diff: " x\n-旧的一行\n+新的一行",
    },
    {
      path: "vendor/pdf-tools/default/scripts/a.py",
      change: "modify",
      diff: "-print(1)\n+print(2)\n+print(3)",
    },
  ],
  source: {
    ...{ repo: PIN.repo, license: "MIT", from_branch: null, branch: null },
    ...{ from_commit: PIN.commit, commit: "2222222bbbb", binaries: [] },
  },
  ...over,
});

it("看有没有新版本：没去看过不写 0；看完写有几个、哪几个没看成", async () => {
  fake.entries.push(skill("broken", "坏的", { vendor: true, pins: [PIN] }));
  fake.answers["vendor.preview_update"] = ({ id }) =>
    id === "broken" ? no("git_failed") : ok(update());
  await open();
  await screen.findByText("只在工作用");
  expect(screen.getByRole("radio", { name: /有新版本/ }).textContent).toBe(
    "有新版本",
  );
  await click(screen.getByRole("radio", { name: /有新版本/ }));
  screen.getByText(/还没去看过/);
  expect(fake.calls("vendor.preview_update")).toEqual([]);
  await click(button("现在去看"));
  await screen.findByText(/有 1 个没看成：broken/);
  expect(rows()).toEqual(["pdf-tools"]);
  expect(screen.getByRole("radio", { name: /有新版本/ }).textContent).toBe(
    "有新版本1",
  );
});

it("看过改了什么才更新：先看脚本，存的是看过的那一版", async () => {
  fake.answers["vendor.preview_update"] = () => ok(update());
  fake.answers["vendor.update"] = () => {
    at("pdf-tools").content += "新";
    fake.head++;
    return ok({ written: true, version: "v", apply: { applied: [] } });
  };
  await open("/pdf-tools");
  await screen.findByText(/MIT 许可/);
  await click(await menu(/来源和更新/));
  await click(button("看有没有新版本"));
  await screen.findByRole("heading", { name: "新版本改了 2 个文件" });
  screen.getByText("这是脚本，agent 会运行它");
  screen.getByText("改了 2 行");
  screen.getByText(/更新时要按指纹/);
  await click(button("更新"));
  await screen.findByText("换成 2222222 了");
  expect(fake.calls("vendor.update")[0].params).toEqual({
    ...{ id: "pdf-tools", commit: "2222222bbbb", plan: "u-plan" },
  });
  expect(location.hash).toBe("#/skills/pdf-tools");
  // 换过以后，看过的那份就不算了。
  expect(screen.queryByText("看看新版本")).toBeNull();
});

it("看过以后又变了：不更新，要重新看一遍", async () => {
  fake.answers["vendor.preview_update"] = () => ok(update());
  fake.answers["vendor.update"] = () => no("plan_changed");
  await open("/pdf-tools");
  await screen.findByText(/MIT 许可/);
  await click(await menu(/来源和更新/));
  await click(button("看有没有新版本"));
  await click(await screen.findByRole("button", { name: "更新" }));
  await click(await screen.findByRole("button", { name: "重新预览" }));
  await screen.findByRole("button", { name: "现在去看" });
  screen.getByText(/刚才没有更新/);
  expect(at("pdf-tools").pins![0].commit).toBe(PIN.commit);
});

it("换一个分支：看的、存的都是那个分支，说清楚以后跟它", async () => {
  fake.answers["vendor.preview_update"] = ({ branch }) =>
    ok(
      branch === "next"
        ? update({ source: { ...update().source, branch: "next" } })
        : update({ unchanged: true }),
    );
  fake.answers["vendor.update"] = () =>
    ok({ written: true, version: "v", apply: { applied: [] } });
  await open("/pdf-tools");
  await screen.findByText(/MIT 许可/);
  await click(await menu(/来源和更新/));
  await click(button("看有没有新版本"));
  await screen.findByText(/没有新的/);
  await type("分支", "next");
  await click(button("看有没有新版本"));
  await screen.findByText(/以后看新版本就跟作者的「next」分支/);
  await click(button("更新"));
  await screen.findByText("换成 2222222 了");
  expect(fake.calls("vendor.update")[0].params.branch).toBe("next");
});

it("自己写一个：存技能，再给 agent，直接打开写", async () => {
  await open();
  await click(await screen.findByRole("button", { name: "自己写一个" }));
  await type("英文名", "pdf-tools");
  screen.getByText("已经有这个名字了，换一个。");
  await type("英文名", "weekly-report");
  await type("什么时候用", "写周报时");
  await ready("建好，去写步骤");
  await click(button("建好，去写步骤"));
  await screen.findByText("建好了，写下它的步骤");
  expect(at("weekly-report").content).toBe(
    '---\nname: weekly-report\ndescription: "写周报时"\n---\n# weekly-report\n\n1. \n',
  );
  expect(fake.sets.common.skills).toEqual(["pdf-tools", "weekly-report"]);
  await screen.findByLabelText("说明的正文");
  // 这一次直接写，不算上次用的。
  expect(localStorage.getItem("continuo.view")).toBeNull();
});

const offer = (id: string, over: Partial<Offer> = {}): Offer => ({
  ...{ path: `skills/${id}`, id, name: id, description: `${id} 的用途` },
  files: [{ path: "SKILL.md", size: 900, kind: "text" }],
  ...{ size: 900, programs: 0, binaries: 0, license: "MIT", needs: [] },
  ...{ left_out: [], pointers: [], problem: null, stored_as: null },
  taken: null,
  ...over,
});
const seen: Seen = {
  source: {
    ...{ repo: PIN.repo, host: "github.com", name: "tidewater" },
    ...{ branch: null, tag: "v1.4", commit: "a81be02ffff", date: "12-23" },
    folder: "",
  },
  skills: [
    offer("notes"),
    offer("audio", {
      programs: 1,
      files: [{ path: "convert.py", size: 2000, kind: "program" }],
      needs: [{ what: "software", text: "ffmpeg" }],
    }),
    offer("pdf-tools", { stored_as: "pdf-tools", taken: "used" }),
  ],
  more: 0,
};
/** 贴地址，看到里面有什么。 */
const look = async () => {
  await open("/+add");
  await type("GitHub 地址", " https://github.com/tidewater/office-skills ");
  await click(button("看看里面有什么"));
  await screen.findByText(/里面有 3 个技能/);
};

it("从 GitHub 添加：先看，勾上要的，一次存好并给 agent", async () => {
  fake.answers["vendor.preview_add"] = ({ skills }) =>
    ok(skills ? { ...update(), plan: "add-plan" } : seen);
  fake.answers["vendor.add"] = ({ skills, set }) => {
    for (const { id } of skills as { id: string }[]) {
      fake.entries.push(skill(id, "新的", { vendor: true, pins: [PIN] }));
      fake.sets[set as string].skills!.push(id);
    }
    fake.head++;
    return ok({ written: true, version: "v", apply: { applied: [] } });
  };
  await look();
  expect(fake.calls("vendor.preview_add")[0].params).toEqual({
    link: "https://github.com/tidewater/office-skills",
  });
  expect(
    (screen.getByLabelText("要 pdf-tools") as HTMLInputElement).disabled,
  ).toBe(true);
  screen.getByText("先勾上要的技能");
  await click(screen.getByLabelText("要 notes"));
  await click(screen.getByLabelText("要 audio"));
  screen.getByText(/ffmpeg（软件）/);
  await type("audio 的英文名", "pdf-tools");
  screen.getByText("audio 和你已有的重名");
  await type("audio 的英文名", "audio-text");
  await ready("添加 2 个");
  await click(button("添加 2 个"));
  await screen.findByText("2 个技能加好了");
  expect(fake.calls("vendor.add")[0].params).toEqual({
    ...{ link: PIN.repo, branch: "", commit: "a81be02ffff", set: "common" },
    skills: [
      { path: "skills/notes", id: "notes" },
      { path: "skills/audio", id: "audio-text" },
    ],
    plan: "add-plan",
  });
  expect(location.hash).toBe("#/skills/notes");
});

it("添加时只给一部分：放进对应的组合，要确认，取消了什么都没存", async () => {
  fake.answers["vendor.preview_add"] = ({ skills }) =>
    ok(skills ? { ...update(), plan: "add-plan" } : seen);
  fake.confirming.add("vendor.add");
  await look();
  await click(screen.getByLabelText("要 notes"));
  await click(screen.getByRole("radio", { name: "只工作" }));
  await ready("添加");
  await click(button("添加"));
  const asked = within(await screen.findByRole("dialog"));
  asked.getByText("AB12-CD34");
  await click(asked.getByText("取消"));
  expect(fake.calls("vendor.add")[0].params.set).toBe("work");
  expect(fake.entries.some((e) => e.id === "notes")).toBe(false);
  // 选好的还在。
  await ready("添加");
});

it("地址读不到时说清楚，能再试；离开前没存的要问", async () => {
  fake.answers["vendor.preview_add"] = () => no("git_failed");
  await open("/+add");
  await type("GitHub 地址", "https://github.com/a/b");
  await click(button("看看里面有什么"));
  await screen.findByRole("alert");
  fake.answers["vendor.preview_add"] = ({ skills }) =>
    ok(skills ? update() : seen);
  await click(button("看看里面有什么"));
  await click(await screen.findByLabelText("要 notes"));
  await click(button("不加了"));
  await click(button("继续编辑"));
  expect(location.hash).toBe("#/skills/+add");
  await click(button("不加了"));
  await click(button("放弃修改"));
  await waitFor(() => expect(location.hash).toBe("#/skills"));
});

it("作者那边拉不到、没有这个技能了：各说各的，都说现在用的没有动，能再看一次", async () => {
  fake.answers["vendor.preview_update"] = () => no("git_failed");
  await open("/pdf-tools");
  await screen.findByText(/MIT 许可/);
  await click(await menu(/来源和更新/));
  await click(button("看有没有新版本"));
  const said = async () => (await screen.findByRole("alert")).textContent!;
  expect(await said()).toMatch(/拉不到/);
  expect(await said()).toContain("现在用的版本没有动，照常能用");
  expect(fake.calls("vendor.preview_update")[0].params).toEqual({
    id: "pdf-tools",
  });
  fake.answers["vendor.preview_update"] = () => no("not_found");
  await click(button("看有没有新版本"));
  expect(await said()).toMatch(/没有这个技能了/);
  expect(await said()).toContain("现在用的版本没有动，照常能用");
  fake.answers["vendor.preview_update"] = () => ok(update({ unchanged: true }));
  await click(button("看有没有新版本"));
  await screen.findByText(/没有新的，作者的默认分支上就是这一版/);
  expect(screen.queryByRole("button", { name: "更新" })).toBeNull();
});

/** 贴一个地址，里面有这几个。 */
const paste = async (...skills: Offer[]) => {
  fake.answers["vendor.preview_add"] = (params) =>
    ok(params.skills ? { ...update(), plan: "p" } : { ...seen, skills });
  fake.answers["vendor.add"] = () =>
    ok({ written: true, version: "v", apply: { applied: [] } });
  await open("/+add");
  await type("GitHub 地址", PIN.repo);
  await click(button("看看里面有什么"));
};

it("地址里只有一个：已经替你勾上。名字被占、写法不对、以前删过的，都要先换", async () => {
  await paste(offer("pdf-tools", { taken: "used" }));
  const name = "pdf-tools 的英文名";
  expect(
    (await screen.findByLabelText<HTMLInputElement>("要 pdf-tools")).checked,
  ).toBe(true);
  screen.getByText("已经有这个名字了，换一个。");
  // 名字没起好以前，不去算会改到哪。
  expect(fake.calls("vendor.preview_add")).toHaveLength(1);
  await type(name, "Paper");
  expect(screen.getByLabelText(name).getAttribute("aria-invalid")).toBe("true");
  expect((button("添加") as HTMLButtonElement).disabled).toBe(true);
  await type(name, "paper-fold");
  await ready("添加");
  await click(button("添加"));
  await waitFor(() => expect(fake.calls("vendor.add")).toHaveLength(1));
  expect(fake.calls("vendor.add")[0].params.skills).toEqual([
    { path: "skills/pdf-tools", id: "paper-fold" },
  ]);
  cleanup();
  await paste(offer("snip", { taken: "deleted" }));
  await screen.findByText("库里删掉过叫这个的，不能再用，换一个。");
});

it("已经有的不能再加一份，带去它那里更新；不能加的说为什么", async () => {
  await paste(
    offer("fold", { stored_as: "pdf-tools" }),
    offer("keyed", { problem: "「notes.md」里有像密钥的内容" }),
  );
  await screen.findByText("不能添加：「notes.md」里有像密钥的内容");
  for (const one of ["fold", "keyed"]) {
    const box = screen.getByLabelText<HTMLInputElement>(`要 ${one}`);
    expect([box.disabled, box.checked]).toEqual([true, false]);
  }
  expect(document.body.textContent).toContain("你已经有它了，叫「pdf-tools」");
  await click(screen.getByRole("link", { name: "打开它" }));
  await waitFor(() => expect(location.hash).toBe("#/skills/pdf-tools"));
});

it("地址哪里不对，用本机服务的原话说；正在拉取时能停下，地址还在", async () => {
  fake.answers["vendor.preview_add"] = () =>
    no(
      "git_failed",
      { reason: "link", next: "检查网络，过几分钟再试一次" },
      "连不上来源",
    );
  await open("/+add");
  await type("GitHub 地址", PIN.repo);
  await click(button("看看里面有什么"));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("连不上来源");
  expect(alert.textContent).toContain("检查网络，过几分钟再试一次。");

  const before = invoke.getMockImplementation()!;
  let stop = (_: unknown) => {};
  invoke.mockImplementation(async (command: string, args) => {
    if (command === "api_cancel") return stop(args.ticket);
    if (args?.method !== "vendor.preview_add") return before(command, args);
    return new Promise((resolve) => {
      stop = (ticket) => {
        expect(ticket).toBe(args.ticket);
        resolve({ api_version: "2", ...no("cancelled") });
      };
    });
  });
  await click(within(alert).getByRole("button", { name: "重试" }));
  await screen.findByText(/正在拉取，慢的时候要几分钟/);
  await click(button("停下"));
  await screen.findByRole("button", { name: "看看里面有什么" });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByLabelText<HTMLInputElement>("GitHub 地址").value).toBe(
    PIN.repo,
  );
});

it("开头写坏了的，列表和里面都说；地址里的不在了也说", async () => {
  at("release-check").unreadable = "开头少了 name";
  await open();
  await click(await screen.findByRole("radio", { name: /全部/ }));
  await screen.findByText("开头写坏了，先不写进 agent");
  cleanup();
  await open("/release-check");
  await screen.findByText("开头少了 name。");
  cleanup();
  await open("/nothing");
  await screen.findByRole("heading", { name: "没有这个技能" });
});

it("改脚本按早了 ⌘S：当场说算完就存，预览算完接着存", async () => {
  await open("/release-check/scripts/check.sh");
  await screen.findByText("agent 能直接运行");
  fake.slow.add("library.preview");
  await type("scripts/check.sh 的内容", "#!/bin/sh\necho 3\n");
  await act(
    async () => void fireEvent.keyDown(window, { key: "s", metaKey: true }),
  );
  screen.getByText("算完就存");
  fake.slow.clear();
  await screen.findByText("存好了");
  expect(at("release-check").files!["scripts/check.sh"].content).toBe(
    "#!/bin/sh\necho 3\n",
  );
});

it("从 GitHub 添加：重名时页脚说和你已有的重名；撞名 blocked 直接说原因；取消勾选切到已选且给谁用写清对象", async () => {
  fake.answers["vendor.preview_add"] = ({ skills }) =>
    skills
      ? no(
          "blocked",
          {
            targets: [
              {
                target: "claude-work",
                code: "blocked",
                message: "same skill name has different content",
              },
            ],
          },
          "this machine could not render these targets after the edit; nothing was written",
        )
      : ok(seen);
  await look();
  await click(screen.getByLabelText("要 notes"));
  await click(screen.getByLabelText("要 audio"));
  // 给谁用标题明确写着已勾的技能
  expect(
    screen.getByRole("heading", { level: 2, name: /notes.*audio.*给谁用/ }),
  ).toBeTruthy();
  // 重名时页脚说「和你已有的重名」
  await type("audio 的英文名", "pdf-tools");
  screen.getByText("audio 和你已有的重名");
  // 取消勾选 audio 后，右边切回还勾着的 notes，给谁用明确说 notes
  await click(screen.getByLabelText("要 audio"));
  expect(screen.getByRole("heading", { level: 2, name: "notes" })).toBeTruthy();
  expect(
    screen.getByRole("heading", { level: 2, name: /notes.*给谁用/ }),
  ).toBeTruthy();
  // 预览返回 targets[].message 的 blocked 时，直接用人话写出原因和涉及配置
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("同名");
  expect(alert.textContent).toContain("Claude Code · 工作");
  expect(alert.textContent).not.toContain("通常是有改动在等你决定");
});
