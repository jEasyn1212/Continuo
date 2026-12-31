// 技能页在浏览器里，接真实服务：脚本存不了要去别处确认、别人写的只能看、来源拉不到不影响现有的。
import { existsSync } from "node:fs";
import path from "node:path";
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { Lab } from "../../common/lab.testing";
import {
  browse,
  click,
  fill,
  holds,
  LONG,
  menu,
  page,
  says,
} from "../../common/real.testing";

const ALL = { admin: true, writes: true };
let lab: Lab;
beforeEach(() => {
  localStorage.clear();
  lab = new Lab();
});
afterEach(async () => {
  cleanup();
  await lab.close();
});
const calls = (method: string) => lab.sent.filter((s) => s.method === method);

test("脚本在浏览器里也存不了，写的还在；别处确认过以后不会盖掉那一份", async () => {
  lab.shelves();
  await browse(lab, ALL, "skills/fold");
  await says("先对折。");
  await click("加一个文件");
  const naming = await screen.findByRole(
    "dialog",
    { name: "加一个文件" },
    LONG,
  );
  await fill("文件名", "scripts/run.sh", naming);
  await click("去写内容", naming);
  const script = "#!/bin/sh\necho one\n";
  await fill("scripts/run.sh 的内容", script);
  await says(/保存时要按指纹/);
  await click(/^加上/);
  const dialog = await screen.findByRole("dialog", {}, LONG);
  expect(dialog.textContent).toContain("还没有做任何改动");
  await click("知道了", dialog);
  const there = path.join(lab.home, "library/skills/fold/scripts");
  expect(existsSync(there)).toBe(false);
  const typed = () =>
    screen.getByLabelText<HTMLTextAreaElement>("scripts/run.sh 的内容").value;
  expect(typed()).toBe(script);

  const other = "#!/bin/sh\necho two\n";
  lab.reviewed({ "skills/fold/scripts/run.sh": other });
  await act(async () => window.dispatchEvent(new Event("continuo:checked")));
  await waitFor(
    () =>
      expect(
        screen.queryByText("还没存") === null || page().includes("别处"),
        page(),
      ).toBe(true),
    LONG,
  );
  expect(page()).toContain("echo one");
  expect(lab.read("library/skills/fold/scripts/run.sh")).toBe(other);
});

test("别人写的只能看，被用着的删不掉，来源拉不到时照样用现在的", async () => {
  lab.shelves();
  await browse(lab, { ...ALL, network: true }, "skills/swatches");
  await holds("版本 4fd7dc1");
  await holds("没写许可");
  expect(document.querySelector("textarea")).toBeNull();
  const files = await screen.findByRole(
    "navigation",
    { name: "这个技能的文件" },
    LONG,
  );
  within(files).getByRole("link", { name: /pairs/ }).click();
  await waitFor(
    () => expect(document.querySelector(".doc")?.textContent).toBeTruthy(),
    LONG,
  );
  expect(document.querySelector("textarea")).toBeNull();

  const stored = lab.read("library/vendor/swatches/lock.toml");
  await menu(/^来源和更新/);
  const source = await screen.findByRole("dialog", { name: /的来源$/ }, LONG);
  expect(source.textContent).toContain("press.paper.invalid/color-kit");
  await fill("分支", "paper", source);
  await click("看有没有新版本", source);
  const notice = await within(source).findByRole("alert", {}, LONG);
  expect(notice.textContent).toContain("或者那边没有「paper」分支");
  expect(notice.textContent).toContain("现在用的版本没有动，照常能用");
  expect(calls("vendor.preview_update").at(-1)!.params).toEqual({
    id: "swatches",
    branch: "paper",
  });
  expect(lab.read("library/vendor/swatches/lock.toml")).toBe(stored);
  await click("关掉", source);

  await menu(/^删掉/);
  const remove = await screen.findByRole("dialog", { name: /^删掉/ }, LONG);
  expect(remove.textContent).toContain("技能 fold 还要用它");
  expect(
    within(remove).getByRole<HTMLButtonElement>("button", { name: "删掉" })
      .disabled,
  ).toBe(true);
});
