import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, it, expect, vi } from "vitest";
import { App } from "../../shell/App";
import { Fake, no, ok } from "../../shell/fake.testing";
import {
  toFile,
  toForm,
  type ConnectionFields,
} from "../../common/entry/connection";
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
let fake: Fake;
const fields: ConnectionFields = {
  transport: "http",
  url: "https://paper.invalid/mcp",
  headers: { Authorization: "Bearer ${secret:paper-key}" },
  x: { codex: { own: true } },
};
const own = "[x.codex]\nown = true\n";
const original = "# keep this\n" + toFile(toForm(fields), own);
const server = {
  kind: "mcp" as const,
  id: "paper",
  title: "paper",
  content: original,
};
const program = {
  command: "npx",
  args: ["-y", "toolkit", "https://search.invalid"],
  warnings: ["npx 会下载并运行代码", "以后变了不会再问你"],
  candidates: ["/tools/npx", "/bin/npx"],
  selected: null,
  needs_choice: true,
  fixed: false,
  error: null,
};
const use = {
  id: "paper-key",
  target: "codex",
  entry: "paper",
  status: "pending",
  program,
  with: ["claude-work", "claude-personal"],
};
const place = {
  target: "codex",
  entry: "paper",
  ids: ["paper-key"],
  program,
  with: use.with,
  only_read: ["claude-personal"],
  writes: ["密钥写进配置文件 settings.toml，只有你的账户能读"],
  message: "要先允许",
  before: false,
};
function needs() {
  Object.assign(fake.secrets, {
    first: [place],
    again: [],
    alone: [],
    uses: [
      use,
      { ...use, target: "claude-work", with: ["codex", "claude-personal"] },
      { ...use, entry: "also" },
    ],
  });
}
beforeEach(() => {
  localStorage.clear();
  fake = new Fake();
  invoke.mockImplementation(fake.invoke);
  fake.entries = [{ ...server }];
  fake.sets.common.mcp = ["paper"];
  fake.secrets.published = ["paper-key"];
  fake.answers["library.read"] = ({ kind, id }) => {
    if (kind !== "mcp") return;
    const row = fake.entries.find((e) => e.id === id);
    if (!row) return no("not_found");
    return ok({
      ...row,
      version: id + "-" + row.content.length + "-",
      fields,
      path: "mcp/" + id + ".toml",
    });
  };
});
afterEach(cleanup);
function open(id = "paper") {
  history.replaceState(null, "", "/#/connections/" + id);
  render(<App />);
}
async function click(name: string | RegExp) {
  const node = await screen.findByRole("button", { name });
  await act(async () => void fireEvent.click(node));
}
/** 下拉框要等选项读到了才选得上，人也一样。 */
const fill = async (name: string, value: string) => {
  const field = await screen.findByLabelText(name);
  if (field instanceof HTMLSelectElement)
    await waitFor(() =>
      expect([...field.options].map((o) => o.value)).toContain(value),
    );
  fireEvent.change(field, { target: { value } });
};
async function ready(label: string) {
  await waitFor(
    () => {
      expect(
        (screen.getByRole("button", { name: label }) as HTMLButtonElement)
          .disabled,
      ).toBe(false);
      expect(screen.queryByText(/正在算/)).toBeNull();
    },
    { timeout: 3000 },
  );
}
async function accept(method: string, params: object) {
  await screen.findByText("AB12-CD34");
  expect(fake.calls(method).at(-1)).toMatchObject({
    command: "api_call",
    params,
  });
  await click("去确认");
  expect(
    fake.calls(method).find((c) => c.command === "api_confirm"),
  ).toMatchObject({
    command: "api_confirm",
    params,
  });
}
it("按要允许、待决定、写入状态排序，按网址筛选，读不到不报成功", async () => {
  needs();
  fake.entries.push(
    { ...server, id: "web", title: "web" },
    { ...server, id: "other", title: "other" },
  );
  fake.sync.conflicts = ["mcp/web"];
  open();
  await screen.findByText("要先允许用密钥");
  const list = screen.getByRole("region", { name: "MCP 连接" });
  await waitFor(() =>
    expect(
      within(list)
        .getAllByRole("link")
        .map((x) => x.getAttribute("href")),
    ).toEqual([
      "#/connections/paper",
      "#/connections/web",
      "#/connections/other",
    ]),
  );
  await fill("找名字、用途或网址", "paper.invalid");
  await waitFor(() =>
    expect(within(list).getAllByRole("link")).toHaveLength(3),
  );
  cleanup();
  fake.answers["secret.list"] = () => no("internal_error");
  open();
  await screen.findAllByText(/现在读不到/);
  expect(screen.queryByText("写进去了")).toBeNull();
});
it("换网址要说明密钥的新去向，Bearer 引用、单家设置、排除和预览版本随保存一起提交", async () => {
  fake.confirming.add("library.write");
  open();
  await fill("网址", "https://next.invalid/mcp");
  await screen.findByText(/网址换了，密钥没换/);
  screen.getByText(/保存会去掉注释/);
  fireEvent.click(screen.getByText("不给哪些 agent 用"));
  fireEvent.click(screen.getByRole("checkbox", { name: "Codex" }));
  await ready("保存");
  await click("保存");
  const content = toFile(
    toForm({
      ...fields,
      url: "https://next.invalid/mcp",
      targets: { exclude: ["codex"] },
    }),
    own,
  );
  await accept("library.write", {
    id: "paper",
    kind: "mcp",
    expected: "paper-" + original.length + "-",
    content,
    plan: fake.calls("library.write")[0].params.plan,
  });
});
it("写回原样不触发保存，未保存离开先问", async () => {
  open();
  await fill("网址", "https://next.invalid");
  await fill("网址", fields.url!);
  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
  await fill("网址", "https://other.invalid");
  await click("新建连接");
  await screen.findByRole("alertdialog");
  expect(fake.calls("library.write")).toHaveLength(0);
});
it("命令、含变量的参数、工作目录、环境变量可以一起新建，连接先存再给配置", async () => {
  fake.confirming.add("library.write");
  open("+new");
  await fill("英文名", "tools");
  fireEvent.click(await screen.findByRole("radio", { name: "启动一个程序" }));
  await fill("程序", "runner");
  await fill("参数", "--home\n${home}/store");
  fireEvent.click(screen.getByText("在哪个文件夹启动"));
  await fill("在哪个文件夹启动", "${home}");
  await click("加一个环境变量");
  await fill("第 1 个环境变量的名字", "API_TOKEN");
  await fill("API_TOKEN用哪个密钥", "paper-key");
  await ready("建好");
  await click("建好");
  await accept("library.write", {
    kind: "mcp",
    id: "tools",
    content: toFile(
      toForm({
        transport: "stdio",
        command: "runner",
        args: ["--home", "${home}/store"],
        cwd: "${home}",
        env: { API_TOKEN: "${secret:paper-key}" },
      }),
    ),
  });
  await screen.findByText("AB12-CD34");
  expect(fake.calls("library.write").at(-1)?.params.kind).toBe("set");
  await click("取消");
  await screen.findByText(/还没给 agent/);
});
it("敏感字段不用普通文字，服务拒绝的字段就地标明", async () => {
  fake.answers["library.preview"] = () =>
    no("invalid_format_v1", { field: "url" }, "url：这个网址不对");
  open();
  await fill("Authorization用哪个密钥", "+text");
  await screen.findAllByText(/不能把内容直接写在这里/);
  expect(fake.calls("library.preview")).toHaveLength(0);
  await click("改用密钥");
  await fill("Authorization用哪个密钥", "paper-key");
  await fill("网址", "https://else.invalid");
  await waitFor(
    () =>
      expect(screen.getByLabelText("网址").getAttribute("aria-invalid")).toBe(
        "true",
      ),
    { timeout: 3000 },
  );
});
it("填新密钥只传名字，发布另行确认", async () => {
  fake.confirming.add("secret.set");
  fake.confirming.add("secret.publish");
  fake.answers["secret.set"] = () => {
    fake.secrets.drafts = ["new-key"];
    return ok({});
  };
  fake.answers["secret.publish"] = () => ok({});
  open();
  await fill("Authorization用哪个密钥", "+new");
  await fill("新密钥的名字", "new-key");
  await ready("下一步");
  await click("下一步");
  await accept("secret.set", { id: "new-key" });
  expect(fake.calls("secret.set")[0].params).toEqual({ id: "new-key" });
  await click("发布");
  await accept("secret.publish", {});
});
it("同一份文件只核对一次，程序、参数、下载风险、共用程序和只读的人都列出来", async () => {
  needs();
  fake.confirming.add("secret.grant");
  fake.answers["secret.grant"] = () => ok({ status: "已记下" });
  open("paper/allow");
  await screen.findByText(/also 也用/);
  screen.getByText(/也读得到密钥/);
  screen.getByText(/settings.toml/);
  screen.getByText(/运行的代码也能看到/);
  expect(
    (screen.getByRole("button", { name: "允许用密钥" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  fireEvent.click(screen.getByRole("radio", { name: "/tools/npx" }));
  await click("允许用密钥");
  await accept("secret.grant", {
    target: "codex",
    entry: "paper",
    id: "paper-key",
    program_path: "/tools/npx",
  });
  await screen.findByText(/已记下，没改文件/);
});
it("手写路径必须完整，取消后不自动重试，其他密钥缺失不说已写入", async () => {
  needs();
  fake.confirming.add("secret.grant");
  fake.answers["secret.grant"] = () => ok({ status: "待配置" });
  open("paper/allow");
  fireEvent.click(
    await screen.findByRole("radio", { name: "都不是，自己填路径" }),
  );
  await fill("填 npx 的完整路径", "local/npx");
  screen.getByText(/要写完整路径/);
  await fill("填 npx 的完整路径", "/local/npx");
  await click("允许用密钥");
  await click("取消");
  expect(fake.calls("secret.grant")).toHaveLength(1);
  await click("允许用密钥");
  await accept("secret.grant", { program_path: "/local/npx" });
  await screen.findByText(/还缺别的密钥/);
});
it("已允许后改程序必须重新确认，不得用原来的路径", async () => {
  fake.secrets.uses = [
    {
      ...use,
      status: "granted",
      program: { ...program, selected: "/bin/npx" },
    },
  ];
  fake.confirming.add("secret.grant");
  open("paper/allow");
  await click("换成别的程序");
  expect(screen.queryByRole("button", { name: "允许用密钥" })).toBeNull();
  fireEvent.click(screen.getByRole("radio", { name: "/tools/npx" }));
  await click("允许用密钥");
  await screen.findByText("AB12-CD34");
  expect(fake.calls("secret.grant")[0].params.program_path).toBe("/tools/npx");
});
it("参数有问题时不能靠换程序解决，未知状态只让收回", async () => {
  fake.secrets.uses = [
    {
      ...use,
      program: { ...program, error: "不认识这个参数", error_in: "arguments" },
    },
  ];
  open("paper/allow");
  await screen.findByText("不认识这个参数");
  expect(screen.queryByRole("radio")).toBeNull();
  expect(screen.queryByRole("button", { name: "允许用密钥" })).toBeNull();
  cleanup();
  fake.secrets.uses = [
    { ...use, status: "unknown", manual_steps: ["旧密钥还在这里"] },
  ];
  open("paper/allow");
  await screen.findByText("旧密钥还在这里");
  expect(screen.queryByRole("button", { name: "允许用密钥" })).toBeNull();
});
it.each([
  ["no", "文件里没有它的密钥了"],
  ["yes", "相同内容还留在文件里"],
  ["unknown", "没法确认文件里还有没有"],
])("收回后按文件结果说明 %s", async (remains, said) => {
  fake.secrets.uses = [{ ...use, status: "granted" }];
  fake.confirming.add("secret.revoke");
  fake.answers["secret.revoke"] = () =>
    ok({ changed: true, remains, notice: "还要重启" });
  open("paper/revoke");
  await click("收回");
  await accept("secret.revoke", {
    id: "paper-key",
    target: "codex",
    entry: "paper",
  });
  await screen.findByText(new RegExp(said));
  screen.getByText(/还要重启/);
});
it("必须先同步、名单暂停、读取失败时不提交授权", async () => {
  needs();
  fake.secrets.sync_first = true;
  open("paper/allow");
  await screen.findByText("先同步");
  fireEvent.click(screen.getByRole("radio", { name: "/tools/npx" }));
  await click("允许用密钥");
  expect(fake.calls("secret.grant")).toHaveLength(0);
  cleanup();
  fake.secrets.sync_first = false;
  fake.secrets.paused = true;
  open("paper/allow");
  await screen.findByText(/密钥暂停更新/);
  expect(
    (screen.getByRole("button", { name: "允许用密钥" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  cleanup();
  fake.answers["secret.list"] = () => no("internal_error");
  open("paper/allow");
  await screen.findByText(/内部出错/);
  expect(screen.queryByRole("button", { name: "允许用密钥" })).toBeNull();
});
it("两边都改了，选择留我写的后，表单和将要保存的内容一致", async () => {
  open();
  const mine = "https://mine.invalid";
  await fill("网址", mine);
  const theirs = { ...fields, url: "https://there.invalid/server" };
  fake.head++;
  fake.entries[0].content = toFile(toForm(theirs), own);
  fake.answers["library.read"] = ({ kind }) =>
    kind === "mcp"
      ? ok({
          ...fake.entries[0],
          fields: theirs,
          version: "from-elsewhere",
          path: "mcp/paper.toml",
        })
      : undefined;
  await act(
    async () => void window.dispatchEvent(new Event("continuo:checked")),
  );
  await click("留我写的，接着改");
  expect(
    ((await screen.findByLabelText("网址")) as HTMLInputElement).value,
  ).toBe(mine);
  await ready("保存");
  expect(fake.calls("library.preview").at(-1)?.params).toMatchObject({
    expected: "from-elsewhere",
    content: toFile(toForm({ ...fields, url: mine }), own),
  });
});
it("只写进一部分，逐份说明版本为什么不支持及下一步", async () => {
  fake.machine.targets = [
    {
      target: "codex",
      agent: "codex",
      regions: [
        {
          status: "clean",
          actions: [],
          other_targets: [],
          region: { target: "codex", path: "~/demo", locator: null },
          candidates: [{ id: "paper", kind: "mcp" }],
        },
      ],
    },
    {
      target: "claude-work",
      agent: "claude-code",
      regions: [],
      stopped: {
        agent: "claude-code",
        reason: "version_unsupported",
        what: "这个版本不支持",
        next: "换版本",
      },
    },
  ];
  open();
  await screen.findByText("只写进一部分");
  await screen.findByText(/这个版本不支持。换版本/);
});
it("允许时确认过期，重读后不自动重试", async () => {
  needs();
  fake.confirming.add("secret.grant");
  fake.answers["secret.grant"] = () => no("confirmation_stale");
  open("paper/allow");
  fireEvent.click(await screen.findByRole("radio", { name: "/tools/npx" }));
  await click("允许用密钥");
  await accept("secret.grant", { program_path: "/tools/npx" });
  await click("关闭");
  await screen.findByText(/已经重新读取，请再看一遍/);
  await waitFor(() =>
    expect(fake.calls("secret.list").length).toBeGreaterThan(1),
  );
  expect(fake.calls("secret.grant")).toHaveLength(2);
});
it("同一条多个密钥一起确认，写不进去的原因原样留下", async () => {
  needs();
  fake.secrets.first = [{ ...place, ids: ["paper-key", "other"] }];
  fake.confirming.add("secret.grant_again");
  fake.answers["secret.grant_again"] = () =>
    ok({
      results: [
        {
          entry: "paper",
          target: "codex",
          status: "待配置",
          message: "还缺另外一个密钥",
        },
      ],
    });
  open("paper/allow");
  fireEvent.click(await screen.findByRole("radio", { name: "/tools/npx" }));
  await click("允许这条连接");
  await accept("secret.grant_again", {
    items: [{ entry: "paper", target: "codex", program_path: "/tools/npx" }],
  });
  await screen.findByText(/还缺另外一个密钥/);
  expect(fake.calls("secret.grant")).toHaveLength(0);
});
it.each(["改英文名…", "加密…", "删掉…"])(
  "从更多打开共用的%s，打开不会提交",
  async (name) => {
    open();
    await screen.findByLabelText("网址");
    await click("更多");
    fireEvent.click(await screen.findByText(name));
    await screen.findByRole("dialog");
    expect(fake.calls("library.write")).toHaveLength(0);
  },
);
it("加密过的不读正文，仍能改给谁用和收回允许", async () => {
  fake.entries[0] = { ...server, id: "sealed", encrypted: true };
  fake.sets.common.mcp = ["sealed"];
  fake.secrets.uses = [{ ...use, entry: "sealed", status: "granted" }];
  open("sealed");
  await screen.findByText("加密过了，这里看不到内容");
  await screen.findByRole("link", { name: "不再允许用密钥" });
  expect(
    fake
      .calls("library.read")
      .some((c) => c.params.kind === "mcp" && c.params.id === "sealed"),
  ).toBe(false);
  await click(/给全部 4 份配置/);
  fireEvent.click(await screen.findByRole("radio", { name: "都不给" }));
  await ready("改好了");
  await click("改好了");
  await waitFor(() => expect(fake.sets.common.mcp).toEqual([]));
});
it("改过的文件写法不能用表单完整表达时只展示原文", async () => {
  const content =
    'transport = "stdio"\ncommand = "run"\nargs = ["""two\nlines"""]\n';
  fake.answers["library.read"] = ({ kind }) =>
    kind === "mcp"
      ? ok({
          ...server,
          version: "new",
          fields: { transport: "stdio", command: "run", args: ["two\nlines"] },
          content,
        })
      : undefined;
  open();
  await screen.findByText(/从表单保存会丢内容/);
  fireEvent.click(screen.getByText("完整设置"));
  expect(screen.queryByLabelText("参数")).toBeNull();
  expect(document.querySelector("pre")?.textContent).toContain("lines");
});
it("新请求头只有 Authorization 默认加 Bearer，普通文字与引用互换不沿用旧值", async () => {
  open();
  await click("加一个请求头");
  await fill("第 2 个请求头的名字", "X-Key");
  await fill("X-Key用哪个密钥", "paper-key");
  const checks = screen.getAllByRole("checkbox", {
    name: "密钥前面加 Bearer",
  }) as HTMLInputElement[];
  expect(checks.map((c) => c.checked)).toEqual([true, false]);
  await fill("X-Key用哪个密钥", "+text");
  expect((screen.getByLabelText("X-Key的内容") as HTMLInputElement).value).toBe(
    "",
  );
});
it("读全以前照上次的分组摆，读到了不跳；第一次打开等读全了再分", async () => {
  fake.entries.push({ ...server, id: "atlas", title: "atlas" });
  const at = () =>
    within(screen.getByRole("region", { name: "MCP 连接" }))
      .getAllByRole("link")
      .map((a) => a.getAttribute("href"));
  const titles = () =>
    [...document.querySelectorAll(".group")].map((g) => g.textContent);
  fake.slow.add("local.status");
  open();
  await screen.findByTitle("atlas");
  expect(titles()).toEqual(["正在读取…2"]);
  fake.slow.clear();
  await waitFor(() => expect(titles()).not.toContain("正在读取…2"));
  await waitFor(() =>
    expect(localStorage.getItem("continuo.connections")).toBeTruthy(),
  );
  const [first, groups] = [at(), titles()];
  cleanup();
  fake.slow.add("local.status");
  open();
  await screen.findByTitle("atlas");
  expect([at(), titles()]).toEqual([first, groups]);
  fake.slow.clear();
});
it("长说明不替换连接名，名称、说明和命令都有原文可看", async () => {
  const description = "一段很长的说明".repeat(80);
  fake.answers["library.read"] = ({ kind }) =>
    kind === "mcp"
      ? ok({ ...server, fields: { ...fields, description }, version: "v1" })
      : undefined;
  open();
  const list = within(await screen.findByRole("region", { name: "MCP 连接" }));
  await list.findByTitle(description);
  expect(list.getByTitle("paper").textContent).toBe("paper");
  expect(list.getByTitle(fields.url!).textContent).toBe(fields.url);
});
it("路线图把文件路径与用途分开，额外读者和权限变化另行提醒", async () => {
  needs();
  fake.secrets.first = [
    {
      ...place,
      writes: [
        "放在环境变量 AUTH_HEADER；密钥写进 ~/.claude.json，这个文件只有你的账户能读",
      ],
      message: "这台电脑上没有放行它的记录",
      beside: ["另一个 agent 也能读取"],
    },
  ];
  open("paper/allow");
  await screen.findByText("这台电脑还没允许过它");
  const file = screen.getByText("~/.claude.json").closest("li")!;
  expect(file.querySelector(".stop")?.textContent).toBe("~/.claude.json");
  expect(file.querySelector(".what")?.textContent).toContain(
    "放在 AUTH_HEADER 里，只有你的账户能读",
  );
  expect(
    within(file)
      .getByText(/也读得到密钥/)
      .classList.contains("mark"),
  ).toBe(true);
  expect(
    within(file)
      .getByText(/另一个 agent/)
      .classList.contains("mark"),
  ).toBe(true);
  cleanup();
  fake.secrets.first = [
    {
      ...place,
      writes: [
        "放在请求头 Authorization；~/file 里只写环境变量名 CODE，不写密钥",
      ],
      message: "配置文件的权限不再是只有你能读",
    },
  ];
  open("paper/allow");
  const risk = await screen.findByText(/权限不再是只有你能读/);
  expect(risk.closest(".mark")).not.toBeNull();
  expect(screen.getByText("~/file").closest("li")?.textContent).toContain(
    "只写环境变量名 CODE，不写密钥",
  );
});

it.each([
  ["这台电脑上没有放行它的记录", "这台电脑还没允许过它"],
  ["这台电脑还没允许过它", "这台电脑还没允许过它"],
  [
    "以前允许过，但连接用的程序或脚本换过",
    "以前允许过，但连接用的程序或脚本换过",
  ],
])("首次允许的说明逐字匹配，保留其他原因 %s", async (message, shown) => {
  needs();
  fake.secrets.first = [{ ...place, message }];
  open("paper/allow");
  await screen.findByText(shown);
});

it("权限提醒优先认原因标识，即使后端没有用旧句子", async () => {
  needs();
  const renewal = {
    ...place,
    because: ["permissions"],
    new_value: false,
    message: "其他账户现在也可以读取配置文件",
  };
  Object.assign(fake.secrets, { first: [], again: [renewal] });
  open("paper/allow");
  const warning = await screen.findByText(/其他账户现在也可以读取配置文件/);
  expect(warning.closest(".mark")).not.toBeNull();
});

it("改连接后趁预览还没算完就点保存：当场说算完就存，算完接着存", async () => {
  open();
  await screen.findByLabelText("网址");
  fake.slow.add("library.preview");
  await fill("网址", "https://fast.invalid/mcp");
  await click(/^保存/);
  screen.getByText("算完就存");
  fake.slow.clear();
  await screen.findByText("存好了");
  expect(fake.calls("library.write")).toHaveLength(1);
});
