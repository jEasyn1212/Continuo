// 提示词页：看和写、保存、撤销、给谁用、确认、出错、没保存就离开、新建、改名、加密、删掉。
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
import { App } from "../../shell/App";
import { Fake, no, ok } from "../../shell/fake.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let fake: Fake;
beforeEach(() => {
  fake = new Fake();
  invoke.mockImplementation(fake.invoke);
  localStorage.clear();
});
afterEach(cleanup);

const open = async (path = "/rules") => {
  history.replaceState(null, "", `#/prompts${path}`);
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "提示词" });
};
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const click = (element: HTMLElement) =>
  act(async () => void fireEvent.click(element));
const type = (label: string, value: string) =>
  act(
    async () =>
      void fireEvent.change(
        screen.getByLabelText(label, { selector: "input, textarea" }),
        {
          target: { value },
        },
      ),
  );
const key = (name: string) =>
  act(async () => void fireEvent.keyDown(window, { key: name, metaKey: true }));
/** 存得了了（影响算好了）。 */
const ready = (name: string | RegExp) =>
  waitFor(
    () => expect((button(name) as HTMLButtonElement).disabled).toBe(false),
    { timeout: 3000 },
  );
const menu = async (item: RegExp) => {
  const [, more] = screen.getAllByRole("button", { name: "更多" });
  await click(more);
  return screen.getByRole("menuitem", { name: item });
};
const pane = () => within(screen.getByRole("region", { name: "正文" }));
const list = () => within(screen.getByRole("region", { name: "提示词" }));
const written = () =>
  fake.sent
    .filter((s) => s.method === "library.write")
    .map(({ params: { kind, id, content, fields } }) => [
      `${kind}/${id}`,
      content ?? fields,
    ]);
const rules = () => fake.entries.find((e) => e.id === "rules")?.content;
/** 打开一条，改了正文，等影响算好。 */
const change = async (text = "先问再做，急事也一样。") => {
  await click(await screen.findByRole("radio", { name: "写" }));
  await type("正文", text);
  await ready(/^保存/);
};

it("第一次打开是排好版的看，⌘E 换成写，下次记得", async () => {
  await open("/weekly");
  await pane().findByRole("list");
  expect(screen.queryByLabelText("正文", { selector: "textarea" })).toBeNull();
  await key("e");
  screen.getByLabelText("正文", { selector: "textarea" });
  cleanup();
  await open("/rules");
  await screen.findByLabelText("正文", { selector: "textarea" });
});

it("列表按给谁用分组，每次读的在前，用到再读的写着什么时候", async () => {
  await open();
  await list().findByText("只在工作用");
  const groups = list()
    .getAllByRole("heading", { level: 2 })
    .map((h) => h.textContent);
  expect(groups).toEqual([
    "工作和个人都用1",
    "只在工作用1",
    "只在个人用1",
    "没给 agent1",
  ]);
  const row = list().getByRole("link", { name: /周报怎么写/ });
  expect(row.textContent).toContain("写周报时");
  await waitFor(() => expect(row.textContent).toContain("Claude Code（工作）"));
});

it("慢的几样还没答时，列表和正文先画出来，后到的补上时行不跳", async () => {
  const late = [
    "local.status",
    "sync.held",
    "device.list",
    "secret.list",
    "adapter.list",
    "local.scan",
    "layout.list",
  ];
  late.forEach((method) => fake.slow.add(method));
  localStorage.setItem(
    "continuo.seen",
    JSON.stringify(
      ["work", "personal"].map((set) => ({ agent: "claude-code", set })),
    ),
  );
  await open();
  await pane().findByText("先问再做。");
  const rows = () =>
    list()
      .getAllByRole("link")
      .map((a) => a.getAttribute("href"));
  const before = rows();
  expect(before).toHaveLength(4);
  // 慢的排在列表和打开的那一条后面问。
  const asked = fake.sent.map((s) => s.method);
  expect(asked).not.toContain("local.status");
  // 还不知道有哪几份配置时，不说「没给」，也先不让改。
  const who = pane().getByRole("button", { name: "每次对话都读" });
  expect((who as HTMLButtonElement).disabled).toBe(true);
  fake.slow.clear();
  await pane().findByRole("button", { name: /给全部 4 份配置/ });
  expect(rows()).toEqual(before);
});

it("第一次打开还不知道几种用途谁先谁后：等读到了再画，不画了又换", async () => {
  fake.slow.add("layout.list");
  await open();
  await waitFor(() => expect(fake.calls("library.list")).toHaveLength(1));
  await pane().findByText("先问再做。");
  expect(list().queryAllByRole("link")).toEqual([]);
  fake.slow.clear();
  await waitFor(() => expect(list().getAllByRole("link")).toHaveLength(4));
});

it("什么时候读写得特别长时，名字还是整个写着", async () => {
  const when = "写一段很长的话来说明什么时候读它".repeat(30);
  fake.sets.common.on_demand = [{ note: "weekly", when }];
  await open();
  const hint = await list().findByText(when);
  const [name] = hint.parentElement!.children;
  expect(name.textContent).toBe("周报怎么写");
  expect(name.getAttribute("title")).toBe("周报怎么写");
  // 放不下时整句换到下一行，那一行不显示；名字不跟它分宽度。
  const css = readFileSync("src/pages/prompts/prompts.css", "utf8");
  const rule = (of: string) => css.split(`${of} {`)[1].split("}")[0];
  expect(rule(".prompt-row .fit")).toMatch(
    /flex-wrap: wrap[\s\S]*overflow: hidden/,
  );
  expect(rule(".prompt-row .hint")).toContain("flex: none");
});

it("改了先看影响，算好才能存；存完说到哪了，能撤销", async () => {
  await open();
  await click(await screen.findByRole("radio", { name: "写" }));
  await type("正文", "改过。");
  // 等影响算好后看改动再保存。
  await ready(/^保存/);
  await click(button(/看改了哪 \d 行/));
  screen.getByLabelText("改动");
  await key("s");
  await screen.findByText("存好了");
  expect(rules()).toBe('---\ntitle: "规矩"\n---\n改过。');
  await click(await screen.findByRole("button", { name: "撤销这次保存" }));
  await screen.findByText("改回去了");
  expect(rules()).toBe('---\ntitle: "规矩"\n---\n先问再做。\n');
  expect(
    (
      screen.getByLabelText("正文", {
        selector: "textarea",
      }) as HTMLTextAreaElement
    ).value,
  ).toBe("先问再做。\n");
});

it("能复制正文，不带开头的设置；复制不了就说怎么办", async () => {
  const writeText = vi.fn((_: string) => Promise.resolve());
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  try {
    await open();
    await screen.findByRole("radio", { name: "写" });
    await click(await menu(/^复制正文/));
    await screen.findByText("正文复制好了");
    expect(writeText.mock.calls).toHaveLength(1);
    expect(writeText.mock.calls[0][0]).toContain("先问再做");
    expect(writeText.mock.calls[0][0]).not.toContain("---");
    writeText.mockRejectedValueOnce(new Error("no"));
    await click(await menu(/^复制正文/));
    await screen.findByText("复制不了，选中以后按 ⌘C");
  } finally {
    vi.unstubAllGlobals();
  }
});

it("标题就是一个输入框，开头别的设置不动；标题不能空着", async () => {
  await open("/weekly");
  await click(await screen.findByRole("radio", { name: "写" }));
  await type("标题", "");
  await screen.findByText("标题不能空着");
  await type("标题", '周报："新"写法');
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(fake.entries[1].content).toBe(
    '---\ntitle: "周报：\\"新\\"写法"\ndescription: "写周报时"\n---\n先写结果。\n\n- 一件事一行\n',
  );
});

it("开头的设置能改原文", async () => {
  await open("/weekly");
  await screen.findByRole("radio", { name: "写" });
  await click(await menu(/改开头的设置/));
  await type("开头的设置", 'title: "周报"\ndescription: "周五"');
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(fake.entries[1].content).toMatch(
    /^---\ntitle: "周报"\ndescription: "周五"\n---\n/,
  );
});

it("没保存就换一条，先问；继续编辑时写的还在", async () => {
  await open();
  await change();
  await click(list().getByRole("link", { name: /出门的偏好/ }));
  const asked = screen.getByRole("alertdialog", { name: "放弃没保存的修改？" });
  within(asked).getByText(/「规矩」/);
  await click(button("继续编辑"));
  expect(location.hash).toBe("#/prompts/rules");
  screen.getByDisplayValue("先问再做，急事也一样。");
  await click(button("放弃"));
  await click(button("放弃修改"));
  screen.getByDisplayValue("先问再做。");
  expect(written()).toEqual([]);
});

it("要确认的：取消了什么都没存，确认了才存", async () => {
  fake.confirming.add("library.write");
  await open();
  await change();
  await click(button(/^保存/));
  await click(within(await screen.findByRole("dialog")).getByText("取消"));
  expect(rules()).toContain("先问再做。");
  await ready(/^保存/);
  await click(button(/^保存/));
  const asked = await screen.findByRole("dialog");
  within(asked).getByText("AB12-CD34");
  within(asked).getByText("本机服务算出来的说明");
  await click(within(asked).getByText("去确认"));
  await screen.findByText("存好了");
  expect(fake.sent.filter((s) => s.command === "api_confirm")).toHaveLength(1);
});

it("存的时候出错：写的还在，说清楚，改了能再存", async () => {
  fake.answers["library.write"] = () => no("storage_full");
  await open();
  await change();
  await click(button(/^保存/));
  await screen.findByText(/已经重新读过/);
  screen.getByDisplayValue("先问再做，急事也一样。");
  delete fake.answers["library.write"];
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
});

it("影响算不出来就存不了，能再算一次", async () => {
  fake.answers["library.preview"] = () => no("internal_error");
  await open();
  await click(await screen.findByRole("radio", { name: "写" }));
  await type("正文", "改过。");
  await screen.findByText("算不出会改到哪，先存不了");
  expect((button(/^保存/) as HTMLButtonElement).disabled).toBe(true);
  delete fake.answers["library.preview"];
  await click(button("再算一次"));
  await ready(/^保存/);
});

it("写的时候别处也改了：两份都在，留我写的才接着存", async () => {
  await open();
  await change("我写的。");
  fake.entries[0].content = '---\ntitle: "规矩"\n---\n别处写的，更长一些。\n';
  fake.head++;
  await click(screen.getAllByRole("button", { name: "更多" })[0]);
  await click(screen.getByRole("menuitem", { name: "重新读一遍" }));
  const both = within(await screen.findByRole("alert"));
  both.getByText(/别处写的，更长一些/);
  both.getByText(/我写的。/);
  expect((button(/^保存/) as HTMLButtonElement).disabled).toBe(true);
  await click(button("留我写的，接着改"));
  await ready(/^保存/);
  await click(button(/^保存/));
  await screen.findByText("存好了");
  expect(rules()).toContain("我写的。");
});

it("写的时候别处删掉了：写的还在，不能存回去", async () => {
  await open();
  await change();
  fake.entries.shift();
  fake.head++;
  await click(screen.getAllByRole("button", { name: "更多" })[0]);
  await click(screen.getByRole("menuitem", { name: "重新读一遍" }));
  await screen.findByText("它已经在别处删掉或改名了。");
  screen.getByDisplayValue("先问再做，急事也一样。");
  expect((button(/^保存/) as HTMLButtonElement).disabled).toBe(true);
});

it("改给谁用：点一格，存的是对应的那一份组合", async () => {
  await open("/weekly");
  await click(
    await screen.findByRole("button", {
      name: "写周报时读，给工作的 Claude Code",
    }),
  );
  const form = within(screen.getByRole("dialog", { name: "给谁用" }));
  await click(form.getByRole("checkbox", { name: "Codex 工作" }));
  form.getByText("多写进 1 份");
  await ready("改好了");
  await click(button("改好了"));
  await pane().findByRole("button", {
    name: "写周报时读，给工作的 Claude Code、Codex",
  });
  expect(fake.sets.work.only?.notes).toEqual({});
  expect(fake.sets.work.on_demand).toEqual([
    { note: "weekly", when: "写周报时" },
  ]);
  await screen.findByText("撤销这次保存");
  await click(button("撤销这次保存"));
  await screen.findByText("改回去了");
  expect(fake.sets.work.only?.notes).toEqual({ weekly: ["claude-code"] });
});

it("用到再读要写什么时候；只改读法也存得了", async () => {
  await open();
  await click(await screen.findByRole("button", { name: /给全部 4 份配置/ }));
  await click(screen.getByRole("radio", { name: /用到再读/ }));
  screen.getByText("写上什么时候读");
  await type("什么时候读", "动手以前");
  await ready("改好了");
  await click(button("改好了"));
  await screen.findByRole("button", { name: /动手以前读，给全部 4 份配置/ });
  expect(fake.sets.common.on_demand).toEqual([
    { note: "rules", when: "动手以前" },
  ]);
  expect(fake.sets.common.always).toEqual([]);
});

it("要改两份组合的，先给后拿；第二份没确认就说改了一半，能接着改", async () => {
  await open("/travel");
  await click(
    await screen.findByRole("button", { name: /给个人的 Claude Code/ }),
  );
  await click(screen.getByRole("radio", { name: "只工作" }));
  screen.getByText(/分 2 次存/);
  fake.confirming.add("library.write");
  await ready("改好了");
  await click(button("改好了"));
  await click(
    within(await screen.findByRole("dialog", { name: /保存/ })).getByText(
      "去确认",
    ),
  );
  await waitFor(() => expect(fake.sets.work.always).toEqual(["travel"]));
  await click(
    within(await screen.findByRole("dialog", { name: /保存/ })).getByText(
      "取消",
    ),
  );
  await screen.findByText("改了一半。");
  expect(fake.sets.personal.always).toEqual(["travel"]);
  await ready("接着改");
  await click(button("接着改"));
  await click(
    within(await screen.findByRole("dialog", { name: /保存/ })).getByText(
      "去确认",
    ),
  );
  await waitFor(() => expect(fake.sets.personal.always).toEqual([]));
});

it("正文没存时，先不让改给谁用，也不让改名、加密、删掉", async () => {
  await open();
  await change();
  await click(button(/给全部 4 份配置/));
  screen.getByText(/先保存或放弃正在改的内容/);
  await click(button("知道了"));
  for (const item of [/改英文名/, /加密/, /删掉/]) {
    expect(((await menu(item)) as HTMLButtonElement).disabled).toBe(true);
    await act(
      async () => void fireEvent.mouseDown(document.querySelector(".veil")!),
    );
  }
});

it("新建：先存条目，再给 agent，存完就打开它", async () => {
  await open();
  await click(await screen.findByRole("button", { name: "新建提示词" }));
  screen.getByText("先写标题");
  await type("标题", "写邮件");
  await type("英文名", "rules");
  await type("正文", "先说结论。");
  screen.getByText("已经有这个名字了，换一个。", { selector: ".foot-bar *" });
  await type("英文名", "mail");
  await ready(/^建好/);
  await click(button(/^建好/));
  await screen.findByText("建好了");
  expect(written()).toEqual([
    ["note/mail", '---\ntitle: "写邮件"\n---\n先说结论。\n'],
    ["set/common", expect.objectContaining({ always: ["rules", "mail"] })],
  ]);
  expect(location.hash).toBe("#/prompts/mail");
  await list().findByRole("link", { name: /写邮件/ });
});

it("新建时第二步没确认：条目还在，说还没给 agent", async () => {
  await open("/+new");
  await screen.findByRole("button", { name: /每次对话都读，给全部 4 份配置/ });
  await type("标题", "写邮件");
  await type("英文名", "mail");
  await type("正文", "先说结论。");
  await ready(/^建好/);
  fake.answers["library.write"] = ({ kind }) => {
    if (kind === "set") fake.confirming.add("library.write");
    return undefined;
  };
  fake.confirming.add("library.write");
  await click(button(/^建好/));
  await click(
    within(await screen.findByRole("dialog", { name: /保存/ })).getByText(
      "去确认",
    ),
  );
  await waitFor(() => expect(fake.entries).toHaveLength(5));
  await click(
    within(await screen.findByRole("dialog", { name: /保存/ })).getByText(
      "取消",
    ),
  );
  await screen.findByText("还没给 agent");
  expect(location.hash).toBe("#/prompts/mail");
  expect(fake.sets.common.always).toEqual(["rules"]);
});

it("改英文名：旧名字不能再用，改完打开新的", async () => {
  fake.answers["library.rename_id"] = ({ id, new_id, plan }) => {
    expect(plan).toBeTruthy();
    fake.entries.find((e) => e.id === id)!.id = new_id as string;
    fake.sets.common.always = [new_id as string];
    fake.head++;
    return ok({ written: true, version: "v", apply: { applied: [] } });
  };
  await open();
  await screen.findByRole("radio", { name: "写" });
  await click(await menu(/改英文名/));
  await type("新的英文名", "weekly");
  screen.getByText("已经有这个名字了，换一个。");
  expect((button("改名") as HTMLButtonElement).disabled).toBe(true);
  await type("新的英文名", "house-rules");
  await ready("改名");
  await click(button("改名"));
  await screen.findByText("英文名改成了 house-rules");
  expect(location.hash).toBe("#/prompts/house-rules");
});

it("删掉：先说清楚，取消不删；删完打开别的", async () => {
  await open();
  await screen.findByRole("radio", { name: "写" });
  await click(await menu(/删掉/));
  screen.getByText(/rules 不能再用/);
  await click(button("取消"));
  expect(fake.calls("library.delete")).toEqual([]);
  await click(await menu(/删掉/));
  await ready("删掉");
  await click(button("删掉"));
  await screen.findByText("「规矩」删掉了");
  await waitFor(() => expect(list().queryByText("规矩")).toBeNull());
  expect(location.hash).toBe("#/prompts");
  await pane().findByRole("heading", { level: 1 });
});

it("加密：说清楚改不回来，加密完看不到内容，还能改给谁用", async () => {
  fake.answers["library.encrypt"] = ({ id }) => {
    fake.entries.find((e) => e.id === id)!.encrypted = true;
    fake.head++;
    return ok({ notice: "Git 历史里还有。" });
  };
  await open();
  await screen.findByRole("radio", { name: "写" });
  await click(await menu(/加密/));
  screen.getByText("改不回来");
  await ready("加密");
  await click(button("加密"));
  await screen.findByText("「规矩」加密好了，推到仓库了");
  await pane().findByText("Git 历史里还有。");
  pane().getByRole("heading", { level: 1, name: "rules" });
  expect(pane().queryByText("先问再做。")).toBeNull();
  await click(button(/给全部 4 份配置/));
  await click(screen.getByRole("radio", { name: "都不给" }));
  await ready("改好了");
  await click(button("改好了"));
  await waitFor(() => expect(fake.sets.common.always).toEqual([]));
});

it("搜索看标题、什么时候读、英文名和正文；没找到就说没找到", async () => {
  await open();
  await list().findByText("规矩");
  await type("找标题或正文", "靠窗");
  await waitFor(() =>
    expect(
      list()
        .getAllByRole("link")
        .map((a) => a.getAttribute("href")),
    ).toEqual(["#/prompts/travel"]),
  );
  await type("找标题或正文", "写周报时");
  list().getByText("周报怎么写");
  await type("找标题或正文", "没有这种字");
  await list().findByText("没有找到「没有这种字」。");
});

it("空的、读不出来、地址里的已经不在：都说得清楚", async () => {
  fake.entries = [];
  await open("");
  await screen.findByRole("heading", { name: "还没有提示词" });
  button("从这台电脑收进来");
  cleanup();
  fake = new Fake();
  invoke.mockImplementation(fake.invoke);
  await open("/nothing");
  await screen.findByRole("heading", { name: "没有这一条提示词" });
  cleanup();
  fake.answers["library.list"] = () => no("internal_error");
  await open("");
  await pane().findByRole("button", { name: /再试|重试|重新/ });
  expect(screen.queryByText("还没有提示词")).toBeNull();
});

it("影响还没算完就按 ⌘S 或点保存：页脚当场说算完就存，算完接着存；内容又变或算不出就不替人存", async () => {
  await open();
  await click(await screen.findByRole("radio", { name: "写" }));
  fake.slow.add("library.preview");
  await type("正文", "先写一句。");
  // 正在算影响时按 ⌘S：记住按键，页脚当场说「算完就存」，放行预览后自动存。
  await key("s");
  screen.getByText("算完就存");
  expect(written()).toEqual([]);
  fake.slow.clear();
  await screen.findByText("存好了");
  expect(rules()).toBe('---\ntitle: "规矩"\n---\n先写一句。');

  // 点「保存」按钮也一样；但算完前内容又变了，就不能替人存。
  fake.slow.add("library.preview");
  await type("正文", "再写一句。");
  await click(button(/^保存/));
  screen.getByText("算完就存");
  await type("正文", "再写一句，又改了。");
  expect(screen.queryByText("算完就存")).toBeNull();
  fake.slow.clear();
  await ready(/^保存/);
  expect(written()).toHaveLength(1);

  // 算不出来也不能替人存。
  fake.answers["library.preview"] = () => no("blocked", { reason: "behind" });
  await type("正文", "算不出的那句。");
  await key("s");
  screen.getByText("算完就存");
  await screen.findByText("算不出会改到哪，先存不了");
  expect(screen.queryByText("算完就存")).toBeNull();
  expect(written()).toHaveLength(1);
});
