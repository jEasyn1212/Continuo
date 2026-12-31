// The App's side of 知识库: confirming, cancelling, out-of-date previews, encryption. Only the
// Tauri bridge is replaced; answers have the shape core gives (docs/m1-interfaces.md §12.14).
// What a browser can do runs for real in `library.test.tsx`.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  AgentRegistry,
  ConnectionProvider,
  DraftGuard,
  LocalConfirmation,
  OPERATIONS,
  ShellContext,
  type SyncStatus,
} from "../common";
import { LibraryPage } from ".";
import type { Row } from "../common/entry/types";
import {
  including,
  join,
  limited,
  split,
  validId,
  without,
  type SetFields,
  reasonTexts,
} from "../common/entry/words";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

type Params = Record<string, unknown>;
type Answer = { ok: boolean; data?: unknown; error?: unknown };
const ok = (data: unknown): Answer => ({ ok: true, data });
const no = (
  code: string,
  details: object = {},
  message = "words of the service",
): Answer => ({ ok: false, error: { code, message, details } });
const needs = (method: string) => () =>
  no("needs_local_confirmation", {
    method,
    binding: "ab12cd34" + "0".repeat(56),
    code: "AB12-CD34",
    assurance: "presence",
    summary: ["what core computed"],
    effects: [],
  });

const row = (kind: Row["kind"], id: string, more: Partial<Row> = {}): Row => ({
  kind,
  id,
  title: id,
  version: `${id}-1`,
  sets: [],
  layouts: [],
  encrypted: false,
  vendor: false,
  ...more,
});
const landing = (target: string, more: object = {}) => ({
  target,
  title: `Desk · ${target}`,
  agent: "desk",
  items: [`${target}:always:rules`],
  class: "auto",
  reasons: [],
  effects: [],
  budget: {
    before: { resident_chars: 10, index_chars: 0 },
    after: { resident_chars: 14, index_chars: 0 },
  },
  files: [
    {
      path: `/Users/paper/.${target}/RULES.md`,
      locator: null,
      change: "modify",
      diff: "@@ -1 +1 @@\n-old\n+new\n",
    },
  ],
  ...more,
});

let rows: Row[];
let texts: Record<string, string | null>;
let reaches: object[];
let plans: number;
let blocked: string[];
let unresolved: object[];
let answers: Record<string, (params: Params) => Answer>;
let confirmed: (method: string, params: Params) => Answer;
let sent: { command: string; method: string; params: Params }[];
const openPage = vi.fn();
const calls = (method: string, command = "api_call") =>
  sent.filter((s) => s.method === method && s.command === command);
const written = (more: object = {}) =>
  ok({
    written: true,
    version: "next",
    changes: [],
    apply: { applied: [], held: [] },
    ...more,
  });

beforeEach(() => {
  localStorage.clear();
  sent = [];
  plans = 0;
  blocked = [];
  openPage.mockReset();
  reaches = [landing("one")];
  unresolved = [];
  rows = [
    row("set", "common", { title: "共用", common: true, layouts: ["main"] }),
    row("note", "rules", {
      title: "规矩",
      sets: [{ id: "common", use: "always" }],
      layouts: ["main"],
    }),
    row("note", "spare", { title: "备用" }),
    row("layout", "main", { title: "书桌" }),
  ];
  texts = {
    rules: "---\ntitle: 规矩\n---\nold\n",
    spare: "---\ntitle: 备用\n---\nspare\n",
  };
  answers = {
    "local.scan": () => ok({ instances: [] }),
    "layout.list": () =>
      ok({
        layouts: [
          {
            id: "main",
            selected: true,
            targets: [{ id: "one", agent: "desk", status: { state: "ready" } }],
            needs: [],
          },
        ],
      }),
    "library.list": () => ok({ head: "h1", entries: rows }),
    "library.read": ({ kind, id }) => {
      const found = rows.find((r) => r.kind === kind && r.id === id);
      return found
        ? ok({
            ...found,
            path: `${kind}/${id}`,
            content: texts[id as string] ?? null,
            unavailable: found.encrypted ? "encrypted" : undefined,
            fields: { title: "共用", always: ["rules"] },
          })
        : no("not_found");
    },
    "library.preview": () =>
      ok({
        plan: `plan-${++plans}`,
        version: "1",
        unchanged: false,
        assurance: null,
        effects: [],
        changes: [],
        sets: [],
        layouts: [],
        targets: reaches,
        unresolved,
      }),
    "compose.preview": () =>
      ok({
        layout: "main",
        targets: [
          {
            target: "one",
            agent: "desk",
            always: ["rules"],
            on_demand: [],
            manual: [],
            skills: [],
            mcp: [],
            budget: { resident_chars: 10, index_chars: 0 },
            sources: [{ kind: "note", id: "rules", set: "common" }],
          },
          ...blocked.map((target) => ({
            target,
            error: { code: "blocked", message: "no copy" },
          })),
        ],
      }),
  };
  confirmed = () => no("internal_error");
  invoke.mockImplementation(
    async (
      command: string,
      { method, params }: { method: string; params: Params },
    ) => {
      sent.push({ command, method, params });
      const answer =
        command === "api_confirm"
          ? confirmed(method, params)
          : (answers[method]?.(params) ?? no("not_found"));
      return { api_version: "2", ...answer };
    },
  );
});
afterEach(cleanup);

async function open(off: string[] = []) {
  render(
    <ConnectionProvider
      connection={{
        mode: "app",
        version: "0",
        permissions: { write: true, network: true, admin: true },
        operations: new Map(
          Object.keys(OPERATIONS).map((method) => [
            method,
            {
              method,
              write: false,
              network: false,
              admin: true,
              confirm: "never",
              implemented: !off.includes(method),
            },
          ]),
        ),
      }}
    >
      <DraftGuard>
        <LocalConfirmation>
          <AgentRegistry library>
            <ShellContext.Provider
              value={{
                sync: {
                  head: "h1",
                  applied: "h1",
                  held: [],
                } as unknown as SyncStatus,
                syncError: null,
                refreshing: false,
                refresh: () => {},
                openPage,
                openEntry: () => {},
              }}
            >
              <LibraryPage />
            </ShellContext.Provider>
          </AgentRegistry>
        </LocalConfirmation>
      </DraftGuard>
    </ConnectionProvider>,
  );
  await screen.findByRole("region", { name: "用在哪" });
}
const click = async (name: string | RegExp, where?: HTMLElement) => {
  const button = await (where ? within(where) : screen).findByRole("button", {
    name,
  });
  await act(async () => fireEvent.click(button));
};
const type = async (label: string, value: string) => {
  const field = await screen.findByLabelText(label);
  await act(async () => fireEvent.change(field, { target: { value } }));
};
const text = () => document.body.textContent!;
const save = async () => {
  const button = await screen.findByRole("button", { name: "保存" });
  await waitFor(() =>
    expect((button as HTMLButtonElement).disabled).toBe(false),
  );
  await act(async () => fireEvent.click(button));
};
const manage = () => screen.findByRole("region", { name: "管理" });
const toast = (name: string) => screen.findByText(name);

test("The impact follows the text, and only what was previewed can be saved", async () => {
  await open();
  await type("「规矩」的正文", "new\n");
  const button = screen.getByRole("button", { name: "保存" });
  expect((button as HTMLButtonElement).disabled).toBe(true);
  await screen.findByText("还没保存 · 影响 1 处，涉及 1 个落点");
  expect(text()).toContain("常驻 10 → 14 字");
  expect(text()).toContain("~/.one/RULES.md");
  await type("「规矩」的正文", "newer\n");
  // The old answer stays readable, but is not one to save with.
  expect((button as HTMLButtonElement).disabled).toBe(true);
  expect(text()).toContain("正在重新算影响");
  answers["library.write"] = () =>
    written({
      apply: {
        applied: [{ target: "one", slot: "always", id: "rules" }],
        held: [],
      },
    });
  await save();
  const receipt = (await toast("「规矩」改好了")).parentElement!;
  expect(receipt.textContent).toContain("已写进 agentDesk · one");
  expect(calls("library.write")[0].params).toEqual({
    kind: "note",
    id: "rules",
    content: "---\ntitle: 规矩\n---\nnewer\n",
    expected: "rules-1",
    plan: "plan-2",
  });
  await click("去推送", receipt);
  expect(openPage).toHaveBeenCalledWith("sync");
});

test("Saving to the library does not promise an abandoned landing was updated", async () => {
  reaches = [
    landing("one", {
      class: "pause",
      reasons: [{ reason: "abandoned" }],
      files: [],
    }),
  ];
  await open();
  await type("「规矩」的正文", "new\n");
  answers["library.write"] = () =>
    written({
      apply: {
        applied: [],
        unreachable: [{ target: "one", reason: "要重新接管" }],
      },
    });
  await save();
  const receipt = (await toast("「规矩」改好了")).parentElement!;
  expect(receipt.textContent).toContain("Desk · one 已放弃过，要重新接管");
  expect(receipt.textContent).not.toContain("已写进 agent");
  await click("看本机应用", receipt);
  expect(openPage).toHaveBeenCalledWith("machine");
});

test("What waits, what failed to be written and what is not pushed are told apart", async () => {
  await open();
  await type("「规矩」的正文", "new\n");
  answers["library.write"] = () =>
    written({
      apply: {
        applied: [],
        held: [{ key: { target: "one", slot: "always", id: "rules" } }],
      },
    });
  await save();
  let receipt = (await toast("「规矩」改好了")).parentElement!;
  expect(receipt.textContent).toContain("还没写进 Desk · one");
  expect(receipt.textContent).not.toContain("已写进 agent");
  texts.rules = "---\ntitle: 规矩\n---\nnew\n";
  await click("刷新");

  await type("「规矩」的正文", "again\n");
  answers["library.write"] = () =>
    written({ apply: { error: { code: "blocked", message: "x" } } });
  await save();
  receipt = (await toast("「规矩」改好了")).parentElement!;
  expect(receipt.textContent).toContain("写入那一步没有完成");
  await click("看本机应用", receipt);
  expect(openPage).toHaveBeenCalledWith("machine");
});

test("Older changes still waiting are not blamed on this save", async () => {
  await open();
  await type("「规矩」的正文", "new\n");
  answers["library.write"] = () =>
    written({
      apply: {
        applied: [
          { target: "one", slot: "always", id: "rules" },
          { target: "one", slot: "always", id: "late" },
        ],
        held: [{ key: { target: "one", slot: "always", id: "old" } }],
      },
    });
  await save();
  const receipt = (await toast("「规矩」改好了")).parentElement!;
  expect(receipt.textContent).toContain("已写进 agentDesk · one");
  expect(receipt.textContent).not.toContain("还没写进 Desk");
  expect(receipt.textContent).toContain(
    "之前还没生效的 1 项也一起写进了 agent",
  );
  expect(receipt.textContent).toContain("还有 1 项在等你确认，和这次保存无关");
});

test("Cancelling a confirmation keeps the text; confirming saves it", async () => {
  answers["library.write"] = needs("library.write");
  await open();
  await type("「规矩」的正文", "new\n");
  await save();
  let dialog = await screen.findByRole("dialog");
  await click("取消", dialog);
  expect(calls("library.write", "api_confirm")).toHaveLength(0);
  expect(
    (screen.getByLabelText("「规矩」的正文") as HTMLTextAreaElement).value,
  ).toBe("new\n");
  confirmed = () => written();
  await save();
  dialog = await screen.findByRole("dialog");
  await act(async () =>
    fireEvent.click(within(dialog).getAllByRole("button").at(-1)!),
  );
  await toast("「规矩」改好了");
  expect(calls("library.write", "api_confirm")).toHaveLength(1);
});

test("An out-of-date preview is worked out again and has to be looked at", async () => {
  answers["library.write"] = () => no("plan_changed");
  await open();
  await type("「规矩」的正文", "new\n");
  await save();
  const dialog = await screen.findByRole("alertdialog");
  await click("重新预览", dialog);
  await waitFor(() => expect(plans).toBe(2));
  answers["library.write"] = () => written();
  await save();
  await toast("「规矩」改好了");
  expect(calls("library.write").map((c) => c.params.plan)).toEqual([
    "plan-1",
    "plan-2",
  ]);
});

test("A refused save keeps the text and says why; an impact that fails blocks saving", async () => {
  answers["library.write"] = () => no("scan_rejected");
  await open();
  await type("「规矩」的正文", "new\n");
  await save();
  await screen.findByText("检查发现不该进仓库的内容，已经拦下");
  expect(
    (screen.getByLabelText("「规矩」的正文") as HTMLTextAreaElement).value,
  ).toBe("new\n");
  answers["library.preview"] = () => no("blocked");
  await type("「规矩」的正文", "newer\n");
  await screen.findByText("影响算不出来，现在不能保存");
  expect(
    (screen.getByRole("button", { name: "保存" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
});

test("An entry deleted elsewhere leaves the text on screen", async () => {
  await open();
  await type("「规矩」的正文", "new\n");
  rows = rows.filter((r) => r.id !== "rules");
  await click("刷新");
  await screen.findByText("这一条已经在别处删除或改名了");
  expect(
    (screen.getByLabelText("「规矩」的正文") as HTMLTextAreaElement).value,
  ).toBe("new\n");
});

test("An entry deleted elsewhere offers nothing that can no longer work", async () => {
  await open();
  await screen.findByLabelText("「规矩」的正文");
  rows = rows.filter((r) => r.id !== "rules");
  await click("刷新");
  await screen.findByText(/这一条已经不在库里了/);
  expect(screen.queryByLabelText("「规矩」的正文")).toBeNull();
  for (const name of ["放进组合", "移出", "改编号", "删除", "保存"])
    expect(screen.queryByRole("button", { name })).toBeNull();
});

test("Deleting and renaming go through the confirmation and show what is left", async () => {
  answers["library.rename_id"] = needs("library.rename_id");
  answers["library.delete"] = needs("library.delete");
  confirmed = (method, params) => {
    if (method === "library.delete")
      rows = rows.filter((r) => r.id !== params.id);
    else {
      texts.house = texts.rules;
      rows = rows.map((r) =>
        r.id === params.id ? { ...r, id: params.new_id as string } : r,
      );
    }
    return written();
  };
  await open();
  await click("改编号", await manage());
  await type("新编号（现在是 rules）", "house");
  const proposal = await manage();
  await waitFor(() => expect(plans).toBe(1));
  await click("改编号", proposal);
  await act(async () =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getAllByRole("button").at(-1)!,
    ),
  );
  await toast("「规矩」的编号改成了 house");
  await screen.findByText(/编号 house/);

  await click("删除", await manage());
  await waitFor(() => expect(plans).toBe(2));
  await click("删除「规矩」", await manage());
  await act(async () =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getAllByRole("button").at(-1)!,
    ),
  );
  await toast("「规矩」已经从知识库删除");
  await screen.findByRole("region", { name: "备用" });
  expect(calls("library.delete", "api_confirm")[0].params).toEqual({
    kind: "note",
    id: "house",
    expected: "rules-1",
    plan: "plan-2",
  });
});

const PRESS = `# the printer
description = "打印队列"
transport = "http"
url = "https://press.invalid/mcp"

[headers]
Authorization = "Bearer \${secret:press-token}"

[x.codex]
startup_timeout_sec = 30
`;
function connection() {
  rows.push(row("mcp", "press", { title: "press" }));
  const read = answers["library.read"];
  answers["library.read"] = (params) =>
    params.id === "press"
      ? ok({
          ...rows.find((r) => r.id === "press"),
          path: "mcp/press.toml",
          content: PRESS,
          fields: {
            description: "打印队列",
            transport: "http",
            url: "https://press.invalid/mcp",
            headers: { Authorization: "Bearer ${secret:press-token}" },
            x: { codex: { startup_timeout_sec: 30 } },
          },
        })
      : read(params);
  secrets = {
    published: ["press-token", "other"],
    local_only: [],
    drafts: ["fresh"],
  };
  answers["secret.list"] = () => ok(secrets);
}
let secrets: { published: string[]; local_only: string[]; drafts: string[] };
const fill = (label: string, value: string) =>
  act(async () =>
    fireEvent.change(await screen.findByLabelText(label), {
      target: { value },
    }),
  );

test("Another address with the same secret says where the secret goes, then saves the whole file", async () => {
  connection();
  answers["library.write"] = needs("library.write");
  confirmed = () =>
    written({
      apply: {
        applied: [],
        held: [{ key: { target: "one", slot: "mcp", id: "press" } }],
      },
    });
  await open();
  await click(/^press/);
  // Only names, never a value; what one agent alone has stays as it is.
  expect(
    (
      (await screen.findByLabelText(
        "Authorization用哪个密钥",
      )) as HTMLSelectElement
    ).value,
  ).toBe("press-token");
  expect(text()).toContain("注释会去掉");
  expect(calls("library.preview")).toHaveLength(0);
  await fill("地址", "https://new.invalid/mcp");
  await screen.findByText("地址换了，密钥没换：密钥会交给新的地址");
  expect(text()).toContain("press-token 会交给 https://new.invalid/mcp");
  await act(async () => fireEvent.click(await screen.findByLabelText(/Desk$/)));
  await waitFor(() =>
    expect(
      (screen.getByRole("button", { name: "保存" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false),
  );
  await click("保存");
  await click("去确认");
  await screen.findByText("「press」改好了");
  expect(calls("library.write", "api_confirm")[0].params).toMatchObject({
    kind: "mcp",
    id: "press",
    expected: "press-1",
    content: PRESS.replace("# the printer\n", "")
      .replace("press.invalid", "new.invalid")
      .replace("[x.codex]", '[targets]\nexclude = ["desk"]\n\n[x.codex]'),
  });
});

test("A connection that is not complete cannot be saved, and typing back changes nothing", async () => {
  connection();
  await open();
  await click(/^press/);
  await fill("地址", "press.invalid");
  await screen.findByText("地址写得不对，要以 https:// 或 http:// 开头。");
  expect(text()).toContain("还没填好，现在不能保存");
  expect(calls("library.preview")).toHaveLength(0);
  await fill("地址", "https://press.invalid/mcp");
  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
});

test("What the service refuses is marked on its field, in an open connection and in a new one", async () => {
  connection();
  const refuse = (field: string, why: string) => () =>
    no(
      "invalid_format_v1",
      { path: "mcp/press.toml", field },
      `mcp/press.toml: ${field}：${why}`,
    );
  answers["library.preview"] = refuse("url", "要写完整的地址");
  await open();
  await click(/^press/);
  const marked = () =>
    [...document.querySelectorAll('[aria-invalid="true"]')].map((e) =>
      e.getAttribute("aria-label"),
    );
  await fill("地址", "https://new.invalid/mcp");
  const said = await screen.findByText("要写完整的地址", {
    selector: ".library-why",
  });
  const address = screen.getByLabelText("地址") as HTMLInputElement;
  expect(address.getAttribute("aria-describedby")).toBe(said.id);
  expect(address.value).toBe("https://new.invalid/mcp");
  expect(text()).toContain("有一处填得不对，还不能保存");
  answers["library.preview"] = refuse("headers.Authorization", "名字不能重复");
  await fill("地址", "https://newer.invalid/mcp");
  await screen.findByText("名字不能重复", { selector: ".library-why" });
  expect(marked()).toEqual(["第 1 个请求头的名字", "Authorization用哪个密钥"]);
  expect(text()).toContain("还没填好，现在不能保存");
  await click("放弃修改");
  await click("放弃修改", await screen.findByRole("alertdialog"));

  answers["library.preview"] = refuse("args", "不能引用密钥");
  await click("新建");
  await fill("种类", "mcp");
  await fill("编号（英文，用作文件名）", "shop");
  await act(async () =>
    fireEvent.click(screen.getByLabelText("在这台电脑上启动程序")),
  );
  await fill("启动命令（只写程序本身）", "npx");
  await screen.findByText("不能引用密钥", { selector: ".library-why" });
  expect(
    (screen.getByRole("button", { name: "存进知识库" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
});

test("A new secret is named here, typed elsewhere, and usable once published", async () => {
  connection();
  answers["secret.set"] = () => {
    secrets.drafts.push("added");
    return ok({});
  };
  answers["secret.publish"] = () => {
    secrets.published.push(...secrets.drafts.splice(0));
    return ok({});
  };
  await open();
  await click(/^press/);
  const select = (await screen.findByLabelText(
    "Authorization用哪个密钥",
  )) as HTMLSelectElement;
  await fill("新密钥的名字", "press-token");
  expect(text()).toContain("已经有这个名字了");
  await fill("新密钥的名字", "added");
  await click("填写新密钥");
  await screen.findByText(/fresh、added 填好了，但还没发布/);
  expect(calls("secret.set")[0].params).toEqual({ id: "added" });
  const option = (id: string) =>
    [...select.options].find((o) => o.value === id)!;
  expect(option("added").disabled).toBe(true);
  await click("发布");
  await waitFor(() => expect(option("added").disabled).toBe(false));
});

test("A new connection says that one more step puts it to use", async () => {
  connection();
  answers["library.write"] = () => written();
  await open();
  await click("新建");
  await fill("种类", "mcp");
  await fill("编号（英文，用作文件名）", "shop");
  await fill("地址", "https://shop.invalid/mcp");
  expect(text()).toContain("各确认一次");
  await waitFor(() =>
    expect(
      (screen.getByRole("button", { name: "存进知识库" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false),
  );
  rows.push(row("mcp", "shop"));
  await click("存进知识库");
  await screen.findByText(/还差一步：在下面「用在哪」里放进组合/);
  expect(calls("library.write")[0].params).toMatchObject({
    kind: "mcp",
    id: "shop",
    content: 'transport = "http"\nurl = "https://shop.invalid/mcp"\n',
  });
});

/** What `library.preview` says of an encryption: no plan, and no text. */
const sealing =
  (more: object = {}) =>
  ({ action }: Params) =>
    action === "encrypt"
      ? ok({
          plan: null,
          version: "rules-1",
          next_version: null,
          unchanged: false,
          assurance: "owner",
          effects: [],
          changes: [],
          sets: [],
          layouts: [],
          targets: [],
          unresolved: [],
          notice: LEFT_PLAIN,
          readers: ["one"],
          ...more,
        })
      : no("invalid_params");

const LEFT_PLAIN =
  "历史里的明文仍然看得到，这台电脑和私有仓的 Git 历史里都有。备份里也还有";
test("Encryption names who reads it and warns about history, then hides the text", async () => {
  const key = { target: "one", slot: "skill", id: "fold" };
  const round = { applied: [], held: [{ key, new: true }] };
  answers["library.preview"] = sealing();
  answers["library.encrypt"] = needs("library.encrypt");
  confirmed = () => {
    rows = rows.map((r) =>
      r.id === "rules" ? { ...r, encrypted: true, title: "rules" } : r,
    );
    texts.rules = null;
    return ok({ commit: "c", notice: LEFT_PLAIN, apply: round });
  };
  await open();
  await click("加密", await manage());
  const readers = await screen.findByRole("list", { name: "在用它的落点" });
  expect(readers.textContent).toContain("one");
  const form = await manage();
  expect(form.textContent).toContain("加密以后照样能读到");
  const know = within(form).getByRole("list", { name: "加密前要知道" });
  expect([...know.children].map((li) => li.textContent)).toEqual([
    expect.stringContaining("不能在这里改、删除，或者改回明文"),
    expect.stringContaining("要先在设备名单里"),
    expect.stringContaining("设备钥匙和恢复口令都丢了"),
  ]);
  expect(form.textContent).toContain(LEFT_PLAIN);
  expect(
    within(form).getByText("更多").closest("details")!.textContent,
  ).toContain("用到它的布局：书桌");
  expect(form.textContent).toContain("写给 agent 的内容不变");
  expect(calls("library.preview").at(-1)!.params).toEqual({
    action: "encrypt",
    kind: "note",
    id: "rules",
    expected: "rules-1",
  });
  await click("看确认内容，然后加密", form);
  await act(async () =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getAllByRole("button").at(-1)!,
    ),
  );
  await toast("「规矩」已经加密，并推送到私有仓");
  expect(calls("library.encrypt", "api_confirm")[0].params).toEqual({
    kind: "note",
    id: "rules",
  });
  await screen.findByText(/整份加密了/);
  expect(document.querySelector("textarea")).toBeNull();
  // Neither works on an encrypted entry, so neither is offered.
  for (const name of ["改编号", "删除", "加密"])
    expect(within(await manage()).queryByRole("button", { name })).toBeNull();
  // The round ran with it: what is left is a decision, not another sync.
  const receipt = (await toast("「规矩」已经加密，并推送到私有仓"))
    .parentElement!;
  expect(receipt.textContent).toContain(LEFT_PLAIN);
  expect(receipt.textContent).toContain("的文件要换，先等你确认");
  await click("去同步页确认", receipt);
  expect(openPage).toHaveBeenCalledWith("sync", "waiting");
});

test.each([
  ["git_failed", { publication: "unknown" }, "还不能确定有没有推上去"],
  ["cancelled", { publication: "unknown" }, "已取消；还不能确定有没有推上去"],
  ["connection_lost", {}, "结果未知"],
  // It is encrypted there; only the rest of it here is not known.
  ["external_change", { published: true }, "结果未知"],
])(
  "An encryption nobody knows the end of (%s) is not called undone",
  async (code, details, says) => {
    answers["library.preview"] = sealing();
    answers["library.encrypt"] = () => no(code, details);
    await open();
    await click("加密", await manage());
    await click("看确认内容，然后加密", await manage());
    await screen.findByText(new RegExp(says));
    expect(text()).not.toMatch(/没有提交改动|已经加密|没有覆盖它/);
    expect(calls("library.encrypt")).toHaveLength(1);
  },
);

const TWICE = "这个文件在别处还有一个硬链接";
test("Files others may read are made private with the encryption, and one that was not says why", async () => {
  const at = (name: string) => `/Users/paper/.${name}/RULES.md`;
  answers["library.preview"] = sealing({
    tightens: [
      ...["one", "two", "six"].map((n) => ({ path: at(n), from: "0644" })),
      { path: at("ten"), from: "0644", why: TWICE },
    ],
  });
  answers["library.encrypt"] = () =>
    ok({
      tightened: [at("one")],
      not_tightened: [
        { path: at("two"), reason: "edited" },
        { path: at("six"), reason: "something_new" },
        { path: at("ten"), reason: "hard_link", why: TWICE },
      ],
    });
  await open();
  await click("加密", await manage());
  const list = (name: string) => screen.findByRole("list", { name });
  expect((await list("会改成只有你能读的文件")).textContent).toContain(
    "~/.two/RULES.md",
  );
  expect((await list("会改成只有你能读的文件")).textContent).not.toContain(
    "~/.ten",
  );
  expect((await list("收不紧的文件")).textContent).toBe(
    `~/.ten/RULES.md ${TWICE}`,
  );
  // Nothing is left to do by hand any more.
  expect((await manage()).textContent).not.toContain("里写入一次");
  await click("看确认内容，然后加密", await manage());
  expect((await list("已经改成只有你能读的文件")).textContent).toBe(
    "~/.one/RULES.md",
  );
  const open_ = (await list("别的账户还能读的文件")).textContent;
  expect(open_).toContain("~/.two/RULES.md 确认以后它变了，所以没有动");
  expect(open_).toContain("~/.six/RULES.md 没有成功");
  expect(open_).toContain(`~/.ten/RULES.md ${TWICE}`);
});

test("What became of the files is also said when only the plain text here could not be removed", async () => {
  answers["library.preview"] = sealing();
  answers["library.encrypt"] = () =>
    no("external_change", {
      published: true,
      tightened: ["/Users/paper/.one/RULES.md"],
      not_tightened: [{ path: "/Users/paper/.two/RULES.md", reason: "denied" }],
    });
  await open();
  await click("加密", await manage());
  await click("看确认内容，然后加密", await manage());
  const list = async (name: string) =>
    (await screen.findByRole("list", { name })).textContent;
  expect(await list("已经改成只有你能读的文件")).toBe("~/.one/RULES.md");
  expect(await list("别的账户还能读的文件")).toBe(
    "~/.two/RULES.md 没有权限改它",
  );
});

test("Encryption says which files are replaced, and that this waits for a decision", async () => {
  answers["library.preview"] = sealing({
    targets: [
      landing("one", {
        class: "confirm",
        reasons: [{ reason: "effect", kind: "layout_change" }],
        files: [{ path: "~/.one/skills/fold", change: "modify" }],
      }),
    ],
  });
  const key = { target: "one", slot: "skill", id: "fold" };
  answers["library.encrypt"] = () =>
    ok({
      commit: "c",
      apply: {
        held: [
          { key, new: true },
          { key: { ...key, target: "two" }, new: false },
        ],
      },
    });
  await open();
  await click("加密", await manage());
  const files = await screen.findByRole("list", { name: "要换的文件" });
  expect(files.textContent).toContain("~/.one/skills/fold");
  expect((await manage()).textContent).toContain("先等你在同步页确认");
  expect((await manage()).textContent).not.toContain("内容不变");
  await click("看确认内容，然后加密", await manage());
  // What waited before is not of this encryption.
  const asked = await screen.findByText(/的文件要换，先等你确认/);
  expect(asked.textContent).toContain("one");
  expect(asked.textContent).not.toContain("two");
});

test("An encryption that could not reach the agents says so with its own words", async () => {
  answers["library.preview"] = sealing();
  const notice = "库工作目录里的原文这次没清掉（写不进去）";
  answers["library.encrypt"] = () =>
    ok({ notice, apply: { error: { code: "io_error", message: "raw" } } });
  await open();
  await click("加密", await manage());
  await click("看确认内容，然后加密", await manage());
  await screen.findByText(/写进 agent 那一步没有完成，下次同步会再试/);
  expect(text()).toContain(notice);
  await click("去同步");
  expect(openPage).toHaveBeenCalledWith("sync");
});

test("Encryption of a text no landing reads says so, and one that cannot be told says that", async () => {
  answers["library.preview"] = sealing({ readers: [] });
  await open();
  await click("加密", await manage());
  await screen.findByText(/没有落点在用它/);
  cleanup();
  answers["library.preview"] = sealing({
    readers: [],
    unresolved: [{ target: "two", title: null, code: "blocked", message: "" }],
  });
  await open();
  await click("加密", await manage());
  await screen.findByRole("list", { name: "暂时算不出影响的落点" });
  expect(text()).not.toContain("没有落点在用它");
});

test("Encryption waits for its preview, and one that failed can be asked for again", async () => {
  answers["library.preview"] = () => no("probe_failed");
  await open();
  await click("加密", await manage());
  await screen.findByText(/没有回答自己的版本/);
  const button = () =>
    screen.getByRole("button", { name: /然后加密/ }) as HTMLButtonElement;
  expect(button().disabled).toBe(true);
  answers["library.preview"] = sealing();
  await click("重试", await manage());
  await waitFor(() => expect(button().disabled).toBe(false));
});

test.each([
  ["no_recipients", /还不在设备名单里/],
  ["not_recipient", /还不在设备名单里/],
  ["recipient_confirmation", /设备名单还没在这台电脑上核对过/],
])(
  "A machine that cannot encrypt yet (%s) is led to the sync page",
  async (reason, words) => {
    answers["library.preview"] = () => no("blocked", { reason });
    await open();
    await click("加密", await manage());
    await screen.findByText(words);
    expect(screen.queryByRole("button", { name: /然后加密/ })).toBeNull();
    await click("去同步页", await manage());
    expect(openPage).toHaveBeenCalledWith("sync");
  },
);

test("Encryption that is not provided has no button", async () => {
  await open(["library.encrypt"]);
  await click("备用");
  await click("加密", await manage());
  expect((await manage()).textContent).toContain("这个功能尚未提供");
  expect(
    within(await manage()).queryByRole("button", { name: /然后加密/ }),
  ).toBeNull();
});

test("Landings that cannot be worked out are never counted as unaffected", async () => {
  blocked = ["two", "three"];
  reaches = [];
  await open();
  await screen.findByText(/有 2 个落点现在算不出内容/);
  unresolved = [
    {
      target: "two",
      title: "Desk · two",
      code: "blocked",
      message: "words",
      details: { variable: "desk" },
    },
    { target: "three", title: null, code: "not_found", message: "words" },
  ];
  await type("「规矩」的正文", "new\n");
  await screen.findByText(/有 2 个落点暂时算不出影响/, {
    selector: ".library-bar span",
  });
  expect(text()).not.toContain("没有落点会受影响");
  expect(text()).toContain("Desk · two现在写不了：缺变量「desk」");
  answers["library.write"] = () =>
    written({ apply: { applied: [], held: [] } });
  await save();
  const receipt = (await toast("「规矩」改好了")).parentElement!;
  expect(receipt.textContent).toContain("有 2 个落点暂时算不出影响");
});

test("What waits because of this save is told by the service", async () => {
  await open();
  await type("「规矩」的正文", "new\n");
  const key = (id: string) => ({ target: "one", slot: "always", id });
  answers["library.write"] = () =>
    written({
      apply: {
        held: [
          { key: key("rules"), new: false },
          { key: key("moved"), new: true },
        ],
      },
    });
  await save();
  const receipt = (await toast("「规矩」改好了")).parentElement!;
  expect(receipt.textContent).toContain("还没写进 Desk · one");
  expect(receipt.textContent).toContain("还有 1 项在等你确认，和这次保存无关");
});

test("One file read by several landings is one place; what waits says why", async () => {
  const file = landing("one").files;
  reaches = [
    landing("one", { files: file }),
    landing("two", {
      files: file,
      class: "confirm",
      reasons: [{ reason: "effect", kind: "dynamic_command" }],
      waiting: ["two:always:rules"],
    }),
    landing("three", { items: [], also: [{ item: "three:skill:fold" }] }),
  ];
  await open();
  await type("「规矩」的正文", "bad \u202e order\n");
  await screen.findByText("还没保存 · 影响 1 处，涉及 2 个落点");
  expect(text()).toContain("读它的落点：Desk · one、Desk · two");
  expect(text()).toContain("先等你在同步页确认涉及会运行的命令");
  expect(text()).toContain("还有 1 项以前的内容没写进去");
});

test("Settings and sets are kept as they are", () => {
  const source = "---\r\ntitle: a # mine\r\n---\r\nbody\r\n";
  const { meta, body } = split(source);
  expect([meta, body]).toEqual(["title: a # mine", "body\r\n"]);
  expect(join(source, meta, body)).toBe(source);
  expect(join("plain\n", "", "plain\n")).toBe("plain\n");
  expect(join("plain\n", "title: a", "plain\n")).toBe(
    "---\ntitle: a\n---\nplain\n",
  );
  expect(validId("a-1")).toBe(true);
  for (const id of ["A", "-a", "a--b", "a-", "1a", "a".repeat(65)])
    expect(validId(id)).toBe(false);

  const set: SetFields = {
    title: "a",
    always: ["x"],
    on_demand: [{ note: "y" }],
    only: { notes: { x: ["desk"] }, skills: { x: ["lamp"] } },
  };
  // A set goes back with everything it had: who an entry is for survives a change of its use.
  expect(including(set, "note", "x", "on_demand", " 用时 ")).toEqual({
    ...set,
    always: [],
    on_demand: [{ note: "y" }, { note: "x", when: "用时" }],
  });
  expect(without(set, "note", "y")).toEqual({ ...set, on_demand: [] });
  expect(limited(set, "note", "y", ["lamp"]).only).toEqual({
    notes: { x: ["desk"], y: ["lamp"] },
    skills: { x: ["lamp"] },
  });
  expect(limited(set, "note", "x", null).only).toEqual({
    notes: {},
    skills: { x: ["lamp"] },
  });
});

test("Who a set gives an entry to is changed after its impact, and the rest of the set stays", async () => {
  rows[1].sets = [{ id: "common", use: "always", only: ["desk"] }];
  const fields = {
    title: "共用",
    always: ["rules"],
    only: { notes: { rules: ["desk"] }, mcp: { press: ["lamp"] } },
  };
  answers["library.read"] = ({ kind, id }) =>
    ok({
      ...rows.find((r) => r.kind === kind && r.id === id),
      content: texts[id as string] ?? null,
      fields,
    });
  answers["local.scan"] = () =>
    ok({ instances: [{ agent: "desk" }, { agent: "lamp" }] });
  answers["library.write"] = () => written();
  await open();
  const uses = await screen.findByRole("region", { name: "用在哪" });
  expect(uses.textContent).toContain("只给 Desk");
  await click("改「共用」把它给哪些 agent");
  await click("取消", uses);

  await click("改「共用」把它给哪些 agent");
  const box = (name: string | RegExp) =>
    within(uses).getByLabelText(name) as HTMLInputElement;
  expect(box(/只给选中的 agent/).checked).toBe(true);
  expect(box("Desk").checked).toBe(true);
  // Nobody at all is not a scope.
  await act(async () => fireEvent.click(box("Desk")));
  expect(uses.textContent).toContain("至少选一个");
  const button = within(uses).getByRole("button", {
    name: "保存范围",
  }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  await act(async () => fireEvent.click(box("Lamp")));
  expect(button.disabled).toBe(true);
  await waitFor(() => expect(button.disabled).toBe(false));
  expect(uses.textContent).toContain("影响 1 处");
  await act(async () => fireEvent.click(button));
  await toast("「共用」现在只把「规矩」给 Lamp");
  expect(calls("library.write")[0].params).toEqual({
    kind: "set",
    id: "common",
    fields: {
      ...fields,
      only: { notes: { rules: ["lamp"] }, mcp: { press: ["lamp"] } },
    },
    expected: "common-1",
    plan: `plan-${plans}`,
  });

  await click("改「共用」把它给哪些 agent");
  await act(async () => fireEvent.click(box(/所有 agent/)));
  const again = within(uses).getByRole("button", {
    name: "保存范围",
  }) as HTMLButtonElement;
  await waitFor(() => expect(again.disabled).toBe(false));
  await act(async () => fireEvent.click(again));
  await toast("「共用」现在把「规矩」给所有 agent");
  expect(calls("library.write")[1].params.fields).toMatchObject({
    only: { notes: {}, mcp: { press: ["lamp"] } },
  });
});

const PIN = {
  variant: "default",
  repo: "https://source.invalid/paper-kit.git",
  commit: "a".repeat(40),
  subdir: "claude/fold",
  license: "MIT",
};
const NEXT = "b".repeat(40);
/** A third-party skill on screen, and what looking for a newer version answers. */
async function skill(more: object = {}, pin: object = PIN) {
  rows = [
    ...rows,
    row("skill", "fold", {
      vendor: true,
      sets: [{ id: "common", use: "skill" }],
      ...more,
    }),
  ];
  texts.fold = "---\nname: fold\n---\nFold twice.\n";
  const read = answers["library.read"];
  answers["library.read"] = (params) => {
    const answer = read(params);
    return params.id === "fold"
      ? ok({ ...(answer.data as object), pins: [pin] })
      : answer;
  };
  answers["vendor.preview_update"] = () => {
    const { data } = answers["library.preview"]({});
    return ok({
      ...(data as object),
      assurance: "presence",
      source: {
        repo: PIN.repo,
        license: "MIT",
        from_commit: PIN.commit,
        commit: NEXT,
        binaries: ["default/crease.png"],
      },
    });
  };
  await open();
  await click(/^fold/);
  return screen.findByRole("region", { name: "来源和更新" });
}

test("A third-party skill says where it comes from, and a newer version is looked at first", async () => {
  answers["vendor.update"] = needs("vendor.update");
  confirmed = () => written();
  const source = await skill();
  expect(source.textContent).toContain(PIN.repo);
  expect(source.textContent).toContain("claude/fold");
  expect(source.textContent).toContain("提交 aaaaaaaaaaaa");
  expect(calls("vendor.preview_update")).toHaveLength(0);

  await type("看哪个分支", " paper ");
  await click("看有没有新版本", source);
  await within(source).findByText(/来源的「paper」分支上有不一样的版本/);
  expect(calls("vendor.preview_update")[0].params).toEqual({
    id: "fold",
    branch: "paper",
  });
  expect(source.textContent).toContain("default/crease.png");
  expect(source.textContent).toContain("~/.one/RULES.md");
  expect(calls("vendor.update")).toHaveLength(0);

  await click("更新到这一版", source);
  await act(async () =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getAllByRole("button").at(-1)!,
    ),
  );
  await toast("「fold」换成了来源上的 bbbbbbbbbbbb");
  // The commit that was shown, not whatever the branch holds by now.
  expect(calls("vendor.update", "api_confirm")[0].params).toEqual({
    id: "fold",
    commit: NEXT,
    branch: "paper",
    plan: "plan-1",
  });
});

test("The recorded branch is looked at without typing it, and leaving it is confirmed alone", async () => {
  answers["vendor.update"] = needs("vendor.update");
  confirmed = () => written();
  const source = await skill({}, { ...PIN, branch: "next" });
  expect(source.textContent).toContain("跟哪个分支next");
  const input = within(source).getByLabelText<HTMLInputElement>("看哪个分支");
  expect(input.value).toBe("next");
  const newer = answers["vendor.preview_update"];
  answers["vendor.preview_update"] = (params) => {
    const data = newer(params).data as { source: object };
    return ok({ ...data, source: { ...data.source, commit: PIN.commit } });
  };
  await click("看有没有新版本", source);
  expect(calls("vendor.preview_update")[0].params).toEqual({ id: "fold" });

  await type("看哪个分支", "");
  await click("看有没有新版本", source);
  await within(source).findByText(/原来跟的是「next」分支/);
  expect(source.textContent).toContain("版本没有变");
  expect(calls("vendor.preview_update")[1].params).toEqual({
    id: "fold",
    branch: "",
  });
  await click("以后跟这个分支", source);
  await act(async () =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getAllByRole("button").at(-1)!,
    ),
  );
  await toast("「fold」以后跟来源的默认分支");
  expect(calls("vendor.update", "api_confirm")[0].params).toEqual({
    id: "fold",
    commit: PIN.commit,
    branch: "",
    plan: "plan-2",
  });
});

test("A source that cannot be reached leaves the stored snapshot, and says so", async () => {
  const source = await skill();
  const newer = answers["vendor.preview_update"];
  answers["vendor.preview_update"] = () => no("git_failed");
  await click("看有没有新版本", source);
  let notice = await within(source).findByRole("alert");
  expect(notice.textContent).toContain("拉不到来源");
  expect(notice.textContent).toContain("快照没有动，照常可用");
  expect(calls("vendor.preview_update")[0].params).toEqual({ id: "fold" });
  answers["vendor.preview_update"] = () => no("not_found");
  await click("再试一次", notice);
  notice = await within(source).findByText("来源上没有这个技能了");
  expect(source.textContent).toContain("快照没有动，照常可用");

  answers["vendor.preview_update"] = (params) =>
    ok({ ...(newer(params).data as object), unchanged: true });
  await click("再试一次", source);
  await within(source).findByText(/默认分支上没有新内容/);
  expect(
    within(source).queryByRole("button", { name: "更新到这一版" }),
  ).toBeNull();
});

test("An update that no longer matches what was shown has to be looked at again", async () => {
  answers["vendor.update"] = () => no("plan_changed");
  const source = await skill();
  await click("看有没有新版本", source);
  await click("更新到这一版", source);
  await click("重新预览", await screen.findByRole("alertdialog"));
  await waitFor(() =>
    expect(
      within(source).queryByRole("button", { name: "更新到这一版" }),
    ).toBeNull(),
  );
});

test("What waits for a version is written by itself only when nothing else asks", () => {
  const version = { reason: "version_unknown" };
  expect(reasonTexts([version])).toEqual([
    "认不出 agent 的版本，版本对了以后，同步时自动写入",
  ]);
  const asks = reasonTexts([version, { reason: "not_granted" }]);
  expect(asks[0]).toBe("认不出 agent 的版本，版本对了以后会先问你");
  expect(asks.join()).not.toContain("自动写入");
});

const RUN = "#!/bin/sh\necho one\n";
/** A skill with a script, a text and a picture. `package_` is what the library has of it. */
let package_: Record<string, { text: string | null; executable?: boolean }>;
function packaged(more: Partial<Row> = {}) {
  package_ = {
    "SKILL.md": { text: "---\nname: fold\n---\nFold.\n" },
    "assets/crane.png": { text: null },
    "notes.md": { text: "Thin.\n" },
    "scripts/run.sh": { text: RUN, executable: true },
  };
  rows.push(row("skill", "fold", { title: "折纸", ...more }));
  localStorage.setItem("continuo.library.open", "skill/fold");
  const read = answers["library.read"];
  answers["library.read"] = (params) => {
    if (params.id !== "fold") return read(params);
    const path = (params.path as string | undefined) ?? "SKILL.md";
    const file = package_[path];
    if (!file) return no("not_found");
    return ok({
      ...rows.find((r) => r.id === "fold"),
      path: `skills/fold/${path}`,
      content: file.text,
      unavailable: file.text === null ? "binary" : undefined,
      files: Object.entries(package_).map(([path, { executable }]) => ({
        path,
        sha256: "",
        executable: !!executable,
        len: 1,
      })),
    });
  };
}
/** Another version of the skill, as an edit somewhere else leaves it. */
const moved = (version: string) => {
  rows = rows.map((r) => (r.id === "fold" ? { ...r, version } : r));
};
const filesOf = () => screen.findByRole("region", { name: "技能里的文件" });
const pathsShown = async () =>
  within(await filesOf())
    .getAllByRole("listitem")
    .flatMap((li) => li.querySelector(":scope > code")?.textContent ?? []);
const field = (label: string) =>
  screen.findByLabelText(label) as Promise<HTMLTextAreaElement>;
const tick = async () =>
  act(async () => fireEvent.click(await screen.findByLabelText(/^可执行/)));

test("A script is added to a skill with its name, its text and that it can be run", async () => {
  packaged();
  await open();
  expect(await pathsShown()).toEqual(Object.keys(package_));
  const panel = await filesOf();
  // The skill's own text has its editor above.
  expect(within(panel).queryByRole("button", { name: /SKILL\.md/ })).toBeNull();
  await click("新增文件", panel);
  expect(document.activeElement).toBe(await field("文件名"));
  await type("新文件的内容", RUN);
  await screen.findByText("先写上文件名。", { selector: "[role=status]" });
  await type("文件名", "notes.md");
  await screen.findByText(/技能里已经有这个文件了。要改它，在下面打开/, {
    selector: "[role=alert]",
  });
  expect(plans).toBe(0);
  await type("文件名", " bin/fold.sh ");
  await tick();
  answers["library.write"] = (params) => {
    package_[params.path as string] = { text: RUN, executable: true };
    moved("fold-2");
    return written({ version: "fold-2" });
  };
  await save();
  await toast("bin/fold.sh 加进「折纸」了");
  expect(calls("library.write")[0].params).toEqual({
    kind: "skill",
    id: "fold",
    path: "bin/fold.sh",
    content: RUN,
    executable: true,
    expected: "fold-1",
    plan: `plan-${plans}`,
  });
  // It stays open, now as a file of the library with nothing left to save.
  expect((await field("bin/fold.sh 的内容")).value).toBe(RUN);
  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
});

test("Another name, another text and the execute bit are saved together or alone", async () => {
  packaged();
  await open();
  await click("打开 scripts/run.sh");
  expect((await field("scripts/run.sh 的内容")).value).toBe(RUN);
  await tick();
  answers["library.write"] = (params) => {
    const { from, path, content, executable } = params as Record<string, never>;
    const old = package_[from ?? path];
    delete package_[from];
    package_[path] = {
      text: content,
      executable: executable ?? old.executable,
    };
    moved(`${rows.find((r) => r.id === "fold")!.version}+`);
    return written({ version: rows.find((r) => r.id === "fold")!.version });
  };
  await save();
  await toast("scripts/run.sh 改好了");
  expect(calls("library.write")[0].params).toMatchObject({
    path: "scripts/run.sh",
    content: RUN,
    executable: false,
  });
  expect(calls("library.write")[0].params).not.toHaveProperty("from");
  expect(
    (await screen.findByLabelText(/^可执行/)) as HTMLInputElement,
  ).toHaveProperty("checked", false);

  await type("文件名", "scripts/fold.sh");
  await type("scripts/run.sh 的内容", "#!/bin/sh\necho two\n");
  await screen.findByText(/写着旧名字的地方不会跟着改/);
  await save();
  await toast("scripts/run.sh 改名为 scripts/fold.sh 了");
  const { params } = calls("library.write")[1];
  expect(params).toMatchObject({
    from: "scripts/run.sh",
    path: "scripts/fold.sh",
    content: "#!/bin/sh\necho two\n",
    expected: "fold-1+",
  });
  // The bit goes along by itself.
  expect(params).not.toHaveProperty("executable");
  await field("scripts/fold.sh 的内容");
  expect(await pathsShown()).not.toContain("scripts/run.sh");
});

test("Leaving a file asks about that file only; leaving the skill about everything", async () => {
  packaged();
  await open();
  await type("「折纸」的正文", "Fold twice.\n");
  await click("打开 notes.md");
  await type("notes.md 的内容", "Thick.\n");
  // What is done with the whole skill waits for both.
  expect((await manage()).textContent).toContain("先保存或放弃正在改的内容");

  await click("打开 scripts/run.sh");
  let asked = await screen.findByRole("alertdialog");
  expect(asked.textContent).toContain("离开后，「折纸」的 notes.md里没保存");
  await click("继续编辑", asked);
  expect((await field("notes.md 的内容")).value).toBe("Thick.\n");
  await click(/^规矩/);
  asked = await screen.findByRole("alertdialog");
  expect(asked.textContent).toMatch(/「折纸」.*notes\.md/);
  await click("继续编辑", asked);

  await click("收起 notes.md");
  await click("放弃修改", await screen.findByRole("alertdialog"));
  await waitFor(() =>
    expect(screen.queryByLabelText("notes.md 的内容")).toBeNull(),
  );
  // The editor above never went away.
  expect((await field("「折纸」的正文")).value).toBe("Fold twice.\n");
  await click("打开 notes.md");
  expect((await field("notes.md 的内容")).value).toBe("Thin.\n");
});

test("What somebody else did to the skill meanwhile never costs what is typed", async () => {
  packaged();
  await open();
  await click("打开 notes.md");
  await type("notes.md 的内容", "Mine.\n");
  // Another file: this one goes on against the new version.
  package_["scripts/run.sh"].text = "#!/bin/sh\necho two\n";
  moved("fold-2");
  await click("刷新");
  await waitFor(() =>
    expect(calls("library.preview").at(-1)?.params).toMatchObject({
      path: "notes.md",
      content: "Mine.\n",
      expected: "fold-2",
    }),
  );
  expect(screen.queryByText(/在别处改过了/)).toBeNull();

  // The same file: both are shown, and one is chosen.
  package_["notes.md"].text = "Theirs.\n";
  moved("fold-3");
  await click("刷新");
  await screen.findByText("你编辑的时候，这个文件在别处改过了");
  await click("留我写的，接着改");
  await waitFor(() =>
    expect(calls("library.preview").at(-1)?.params).toMatchObject({
      content: "Mine.\n",
      expected: "fold-3",
    }),
  );

  // Gone: the row and the text stay until the person lets them go.
  delete package_["notes.md"];
  moved("fold-4");
  await click("刷新");
  await screen.findByText("这个文件已经在别处删掉或改名了");
  expect((await field("notes.md 的内容")).value).toBe("Mine.\n");
  expect(
    ((await screen.findByRole("button", { name: "保存" })) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  await click("放弃修改");
  await click("放弃修改", await screen.findByRole("alertdialog"));
  await waitFor(async () =>
    expect(await pathsShown()).not.toContain("notes.md"),
  );
});

test("What is no text can only be deleted, after its impact was shown", async () => {
  packaged();
  await open();
  await click("打开 assets/crane.png");
  await screen.findByText(/这不是文字文件，这里不显示，也不能改，只能删掉/);
  expect(screen.queryByLabelText("文件名")).toBeNull();
  await click("删除这个文件");
  await screen.findByText(/从技能「折纸」里删掉 assets\/crane\.png/);
  answers["library.delete"] = needs("library.delete");
  confirmed = () => {
    delete package_["assets/crane.png"];
    moved("fold-2");
    return written();
  };
  await waitFor(() => expect(plans).toBe(1));
  await click("删除 assets/crane.png");
  await act(async () =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getAllByRole("button").at(-1)!,
    ),
  );
  await toast("assets/crane.png 已经从「折纸」里删掉");
  expect(calls("library.delete", "api_confirm")[0].params).toEqual({
    kind: "skill",
    id: "fold",
    path: "assets/crane.png",
    expected: "fold-1",
    plan: "plan-1",
  });
  await waitFor(async () =>
    expect(await pathsShown()).not.toContain("assets/crane.png"),
  );
});

test("A name the library does not take says why, and cannot be saved", async () => {
  packaged();
  await open();
  await click("新增文件");
  answers["library.preview"] = () =>
    no(
      "out_of_scope",
      { reason: "skill_file", next: "从技能目录开始写" },
      "这个位置不在技能自己的目录里",
    );
  await type("文件名", "../run.sh");
  const why = await screen.findByText(/这个位置不在技能自己的目录里/);
  expect(why.getAttribute("role")).toBe("alert");
  expect(why.textContent).toBe(
    "这个位置不在技能自己的目录里。从技能目录开始写。",
  );
  // The same question again would get the same answer.
  expect(screen.queryByRole("button", { name: "重试" })).toBeNull();
  await screen.findByText("还没填好，现在不能保存");
  expect(
    (screen.getByRole("button", { name: "保存" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  await click("不加了");
  await click("放弃修改", await screen.findByRole("alertdialog"));
  await waitFor(() => expect(screen.queryByLabelText("文件名")).toBeNull());
  expect(document.activeElement?.textContent).toBe("新增文件");
});

test("Only the execute bit changes: the impact says so instead of an empty difference", async () => {
  packaged();
  await open();
  answers["library.preview"] = () =>
    ok({
      plan: "p",
      version: "1",
      unchanged: false,
      assurance: "owner",
      effects: [],
      changes: [
        {
          path: "skills/fold/notes.md",
          change: "modify",
          executable: true,
        },
      ],
      sets: [],
      layouts: [],
      targets: [],
    });
  await click("打开 notes.md");
  await tick();
  const files = await screen.findByRole("list", {
    name: "知识库里改的文件",
    hidden: true,
  });
  expect(files.textContent).toContain("以后可以直接运行。");
  expect(files.textContent).not.toContain("没有可以显示的差异");
});

test("The files of somebody else's skill are only looked at", async () => {
  packaged({ vendor: true });
  await open();
  const panel = await filesOf();
  expect(panel.textContent).toContain("第三方技能要和来源一致");
  expect(within(panel).queryByRole("button", { name: "新增文件" })).toBeNull();
  await click("看 scripts/run.sh", panel);
  await waitFor(() => expect(panel.textContent).toContain("echo one"));
  expect(within(panel).queryByRole("textbox")).toBeNull();
});

const KIT = {
  repo: "https://github.com/art/paper-kit.git",
  host: "github.com",
  name: "art/paper-kit",
  branch: null,
  tag: null,
  commit: "c".repeat(40),
  date: "2026-12-20",
  folder: ".",
};
const offer = (id: string, more: object = {}) => ({
  path: `skills/${id}`,
  id,
  name: id,
  description: `${id} 的说明`,
  files: [{ path: "SKILL.md", size: 120, kind: "text" }],
  size: 120,
  programs: 0,
  binaries: 0,
  license: "MIT",
  needs: [],
  left_out: [],
  pointers: [],
  problem: null,
  stored_as: null,
  taken: null,
  ...more,
});
/** What an address leads to, and the place to paste it, already looked at. */
async function pasted(skills: object[], source: object = {}) {
  answers["vendor.preview_add"] = (params) =>
    params.skills
      ? ok({
          ...(answers["library.preview"]({}).data as object),
          assurance: "owner",
        })
      : ok({ source: { ...KIT, ...source }, skills, more: 0 });
  await open();
  await click("从链接添加");
  const panel = await screen.findByRole("region", { name: "从链接添加技能" });
  await type("链接", " https://github.com/art/paper-kit ");
  await click("看一看", panel);
  await within(panel).findByText("art/paper-kit");
  return panel;
}
const FOLD = offer("fold", {
  files: [
    { path: "SKILL.md", size: 900, kind: "text" },
    { path: "scripts/fold.sh", size: 20_000, kind: "program" },
    { path: "crease.png", size: 2_000_000, kind: "binary" },
  ],
  size: 2_020_900,
  programs: 1,
  binaries: 1,
  needs: [{ what: "environment", text: "Needs macOS" }],
  left_out: [".gitignore"],
});

test("Skills behind a pasted link are looked at, chosen and added where the person says", async () => {
  answers["vendor.add"] = needs("vendor.add");
  confirmed = () => written();
  const panel = await pasted([
    offer("cut"),
    FOLD,
    offer("keyed", { problem: "「notes.md」里有像密钥的内容" }),
  ]);
  expect(calls("vendor.preview_add").map((c) => c.params)).toEqual([
    { link: "https://github.com/art/paper-kit" },
  ]);
  expect(panel.textContent).toContain("c".repeat(40));
  expect(panel.textContent).toContain("不能添加：「notes.md」里有像密钥的内容");
  const box = (name: RegExp) =>
    within(panel).getByRole<HTMLInputElement>("checkbox", { name });
  expect(box(/^keyed/).disabled).toBe(true);
  // Nothing is chosen for the person.
  const add = within(panel).getByRole<HTMLButtonElement>("button", {
    name: "添加",
  });
  expect(add.disabled).toBe(true);

  await act(async () => fireEvent.click(box(/^fold/)));
  const inside = within(panel).getByRole("region", { name: "fold" });
  expect(inside.textContent).toContain(
    "有 1 个，agent 用这个技能时可能会运行：scripts/fold.sh",
  );
  expect(inside.textContent).toContain("1 个不是文字：crease.png");
  expect(inside.textContent).toContain("环境：Needs macOS");
  expect(inside.textContent).toContain("3 个文件，共 2.0 MB");
  await act(async () => fireEvent.click(box(/^cut/)));
  await type("放进哪个组合", "common");
  await act(async () =>
    fireEvent.click(
      within(panel).getByRole("radio", { name: /只给选中的 agent/ }),
    ),
  );
  expect(panel.textContent).toContain("至少选一个");
  await act(async () => fireEvent.click(box(/desk/i)));
  const button = await within(panel).findByRole<HTMLButtonElement>("button", {
    name: "添加这 2 个技能",
  });
  await waitFor(() => expect(button.disabled).toBe(false));
  await act(async () => fireEvent.click(button));
  await act(async () =>
    fireEvent.click(
      within(await screen.findByRole("dialog"))
        .getAllByRole("button")
        .at(-1)!,
    ),
  );
  await toast("「cut」「fold」存进了知识库，也放进了「共用」");
  const params = {
    link: KIT.repo,
    branch: "",
    commit: KIT.commit,
    skills: [
      { path: "skills/cut", id: "cut" },
      { path: "skills/fold", id: "fold" },
    ],
    set: "common",
    only: ["desk"],
  };
  expect(calls("vendor.preview_add").at(-1)!.params).toEqual(params);
  expect(calls("vendor.add", "api_confirm")[0].params).toEqual({
    ...params,
    plan: `plan-${plans}`,
  });
});

test("The only skill of a link is chosen already; a name that is taken is changed first", async () => {
  answers["vendor.add"] = () => written();
  rows = [...rows, row("skill", "fold")];
  const panel = await pasted([{ ...FOLD, taken: "used" }], { branch: "next" });
  expect(panel.textContent).toContain("跟「next」分支");
  expect(within(panel).queryByRole("checkbox")).toBeNull();
  expect(panel.textContent).toContain("知识库里已经有叫这个的技能");
  expect(calls("vendor.preview_add")).toHaveLength(1);
  await type("在知识库里叫什么（英文，用作文件夹名）", "Paper");
  expect(panel.textContent).toContain("只能用小写字母");
  await type("在知识库里叫什么（英文，用作文件夹名）", "paper-fold");
  await waitFor(() => expect(calls("vendor.preview_add")).toHaveLength(2));
  await waitFor(() =>
    expect(
      within(panel).getByRole<HTMLButtonElement>("button", { name: "添加" })
        .disabled,
    ).toBe(false),
  );
  await click("添加", panel);
  await screen.findByText(/^「paper-fold」存进了知识库，还没有 agent 在用/);
  expect(calls("vendor.add")[0].params).toEqual({
    link: KIT.repo,
    branch: "next",
    commit: KIT.commit,
    skills: [{ path: "skills/fold", id: "paper-fold" }],
    plan: `plan-${plans}`,
  });
});

test("A skill that is there already leads to where it is updated", async () => {
  rows = [...rows, row("skill", "old-fold", { vendor: true })];
  const panel = await pasted([{ ...FOLD, stored_as: "old-fold" }]);
  expect(panel.textContent).toContain("已经在知识库里了，叫「old-fold」");
  await click("打开它", panel);
  await screen.findByRole("region", { name: "old-fold" });

  // What was chosen and not added yet is not lost by a click elsewhere.
  await click("从链接添加");
  answers["vendor.preview_add"] = () =>
    ok({ source: KIT, skills: [offer("cut")], more: 0 });
  await type("链接", KIT.repo);
  await click("看一看");
  await type("在知识库里叫什么（英文，用作文件夹名）", "snip");
  await click(/^规矩/);
  await click("继续编辑", await screen.findByRole("alertdialog"));
  expect(
    screen.getByLabelText<HTMLInputElement>(
      "在知识库里叫什么（英文，用作文件夹名）",
    ).value,
  ).toBe("snip");
});

test("What is wrong with a link is said in the service's own words, and looking can be stopped", async () => {
  await open();
  await click("从链接添加");
  const panel = await screen.findByRole("region", { name: "从链接添加技能" });
  answers["vendor.preview_add"] = () =>
    no(
      "git_failed",
      { reason: "link", next: "检查网络，过几分钟再试一次" },
      "连不上来源",
    );
  await type("链接", "https://github.com/art/paper-kit");
  await click("看一看", panel);
  const alert = await within(panel).findByRole("alert");
  expect(alert.textContent).toContain("连不上来源");
  expect(alert.textContent).toContain("检查网络，过几分钟再试一次。");

  const before = invoke.getMockImplementation()!;
  let stop = (_: unknown) => {};
  invoke.mockImplementation(async (command: string, args) => {
    if (command === "api_cancel") return stop(args.ticket);
    if (args.method !== "vendor.preview_add") return before(command, args);
    return new Promise((resolve) => {
      stop = (ticket) => {
        expect(ticket).toBe(args.ticket);
        resolve({ api_version: "2", ...no("cancelled") });
      };
    });
  });
  await click("重试", alert);
  await within(panel).findByText(/正在从来源拉取/);
  await click("停下", panel);
  await within(panel).findByRole("button", { name: "看一看" });
  expect(within(panel).queryByRole("alert")).toBeNull();
  expect(
    within(panel).getByLabelText<HTMLInputElement>("链接").value,
  ).toContain("paper-kit");
});
