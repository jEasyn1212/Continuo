import { chmodSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import { App } from "../../shell/App";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
vi.setConfig({ testTimeout: 180000, hookTimeout: 90000 });
const long = { timeout: 30000 };
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});
async function click(name: string) {
  await waitFor(
    () =>
      expect(
        (screen.getByRole("button", { name }) as HTMLButtonElement).disabled,
      ).toBe(false),
    long,
  );
  await act(
    async () => void fireEvent.click(screen.getByRole("button", { name })),
  );
}
function open(where: string) {
  history.replaceState(null, "", "/#/connections/" + where);
  render(<App />);
}
test.runIf(ownerDouble())("在新外壳里存网址，单家设置原样保留", async () => {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
  lab.shelves();
  const own = "[x.codex]\nstartup_timeout_sec = 30\n";
  const source =
    'transport = "http"\nurl = "https://paper.invalid/mcp"\n\n' + own;
  lab.reviewed({ "mcp/press.toml": source });
  open("press");
  const input = await screen.findByLabelText("网址", {}, long);
  await act(
    async () =>
      void fireEvent.change(input, {
        target: { value: "https://other.invalid/mcp" },
      }),
  );
  await click("保存");
  await click("去确认");
  await waitFor(
    () =>
      expect(lab.read("library/mcp/press.toml")).toBe(
        source.replace("paper.invalid", "other.invalid"),
      ),
    long,
  );
});
type Json = Record<string, any>;
const CONFIG = ".codex/config.toml";
const VALUE = "paper-crane-0123456789-value";

/** The connection of Codex and its secret are in the library, and still in its own file. */
async function stored() {
  lab = new Lab();
  invoke.mockImplementation(lab.invoke);
  lab.codex();
  for (const profile of ["work", "personal"])
    lab.put(`.codex/${profile}.config.toml`, 'model = "x"\n');
  lab.put(
    CONFIG,
    `[mcp_servers.fold]\ncommand = "fold-mcp"\n\n[mcp_servers.fold.env]\nPAPER_TOKEN = "${VALUE}"\n`,
  );
  lab.privateLibrary();
  program("fold");
  const sources = [{ agent: "codex", root: "~/.codex" }];
  const preview = async (params: Json) =>
    ((await lab.invoke("api_call", { method: "import.batch_preview", params }))
      .data as Json)!;
  const { items } = await preview({ sources });
  const fold = items.find((i: Json) => i.kind === "mcp");
  const secrets = Object.fromEntries(
    fold.secrets.map((field: Json) => [field.key, "encrypted"]),
  );
  const params = {
    sources,
    choices: { [fold.key]: { id: "fold", set: "work", secrets } },
  };
  await lab.confirmed("import.batch_commit", {
    ...params,
    preview: (await preview(params)).digest,
  });
}
/** The work profile has the connection; Codex itself and the personal one only read the file. */
async function desk() {
  await stored();
  lab.reviewed({
    "sets/personal.toml": 'title = "个人"\n',
    "layouts/default.toml":
      'title = "纸馆"\n\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\nnative_profiles = { work = "work", personal = "personal" }\n',
  });
  // A machine without the connection yet.
  lab.put(CONFIG, 'model = "paper"\n');
  lab.cli("sync");
}
/** Which program `fold-mcp` is on this machine, for every Codex landing. */
function program(name: string) {
  lab.put(`bin/${name}`, "#!/bin/sh\n");
  const at = path.join(lab.home, "bin", name);
  chmodSync(at, 0o700);
  lab.put(
    ".config/continuo/programs.toml",
    ["codex", "codex/work", "codex/personal"]
      .map((id) => `[programs."${id}"]\nfold-mcp = ${JSON.stringify(at)}\n`)
      .join(""),
  );
}
test.runIf(ownerDouble())(
  "共用配置文件的程序在本机核对后才能拿到密钥，收回后再读文件核实",
  async () => {
    await desk();
    lab.confirm("apply", "--target", "codex/work");
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    open("fold/allow");
    await click("允许用密钥");
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    await click("去确认");
    await waitFor(() => expect(lab.read(CONFIG)).toContain(VALUE), long);
    await screen.findByText(/已写进.*配置文件/, {}, long);
    cleanup();
    open("fold/revoke");
    await click("收回");
    await click("去确认");
    await waitFor(() => expect(lab.read(CONFIG)).not.toContain(VALUE), long);
    await screen.findByText(/文件里没有它的密钥了/, {}, long);
  },
);
