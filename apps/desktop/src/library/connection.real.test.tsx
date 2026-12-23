// Editing and adding a connection in the App against the real service.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { Lab, ownerDouble } from "../common/lab.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
vi.setConfig({ testTimeout: 400_000, hookTimeout: 300_000 });

const LONG = { timeout: 90_000 };
let lab: Lab;
afterEach(() => {
  cleanup();
  return lab.close();
});
async function click(name: string | RegExp) {
  const button = await screen.findByRole("button", { name }, LONG);
  await waitFor(
    () => expect((button as HTMLButtonElement).disabled).toBe(false),
    LONG,
  );
  await act(async () => fireEvent.click(button));
}
const fill = async (label: string, value: string) => {
  const field = await screen.findByLabelText(label, {}, LONG);
  await act(async () => fireEvent.change(field, { target: { value } }));
};
const says = (text: string | RegExp) => screen.findByText(text, {}, LONG);
const sample = (file: string) =>
  readFileSync(
    path.resolve(
      import.meta.dirname,
      "../../../../fixtures/format-v1/sample-repo/secrets",
      file,
    ),
  );

test.runIf(ownerDouble())(
  "A connection gets another address, and a new one is stored and then put to use",
  async () => {
    lab = new Lab();
    invoke.mockImplementation(lab.invoke);
    lab.shelves();
    const cipher = sample("archive-pass.age");
    const own = "[x.codex]\nstartup_timeout_sec = 30\n";
    lab.reviewed({
      "secrets/archive-pass.age": cipher,
      "secrets/manifest.toml": `[[files]]\npath = "secrets/archive-pass.age"\ngeneration = 1\nsha256 = "${createHash("sha256").update(cipher).digest("hex")}"\n`,
      "secrets/recipients.toml": sample("recipients.toml"),
      "secrets/recovery-key.age": sample("recovery-key.age"),
      "mcp/press.toml": `transport = "http"\nurl = "https://press.paper.invalid/mcp"\n\n[headers]\nAuthorization = "Bearer \${secret:archive-pass}"\n\n${own}`,
    });
    render(<App />);
    await click("知识库");
    await click(/^press/);
    await fill("地址", "https://new.paper.invalid/mcp");
    await says("地址换了，密钥没换：密钥会交给新的地址");
    await click("保存");
    await click("去确认");
    await says("「press」改好了");
    expect(lab.read("library/mcp/press.toml")).toBe(
      `transport = "http"\nurl = "https://new.paper.invalid/mcp"\n\n[headers]\nAuthorization = "Bearer \${secret:archive-pass}"\n\n${own}`,
    );

    await click("新建");
    await fill("种类", "mcp");
    await fill("编号（英文，用作文件名）", "shop");
    await fill("地址", "https://shop.paper.invalid/${secret:archive-pass}");
    await screen.findByText(
      /要写完整的 http 或 https 地址/,
      { selector: ".library-why" },
      LONG,
    );
    await fill("地址", "https://shop.paper.invalid/mcp");
    await click("存进知识库");
    await click("去确认");
    await says(/还差一步：在下面「用在哪」里放进组合/);
    expect(lab.read("library/sets/work.toml")).not.toContain("shop");
    await click("放进组合");
    await fill("组合", "work");
    await click("放进「工作」");
    await click("去确认");
    await waitFor(
      () => expect(lab.read("library/sets/work.toml")).toContain('"shop"'),
      LONG,
    );
  },
);
